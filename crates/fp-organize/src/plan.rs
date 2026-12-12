//! Planning. A plan holds the exact changes previewed plus what each file
//! looked like then (size, modified time), so apply can refuse if anything
//! changed in between.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fp_core::dto::{
    ActionKind, CategorizePreviewRequest, ConflictPolicy, FileKind, Plan, PlanKind, PlannedAction,
    PlannedConflict,
};
use fp_core::{ids, time, AppError, ErrorCode};
use fp_store::ops::PlanRecord;
use fp_store::Store;
use serde::{Deserialize, Serialize};

/// How long a preview stays valid.
pub const PLAN_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanItem {
    pub action_id: String,
    pub file_id: String,
    pub action: ActionKind,
    pub src: PathBuf,
    pub dst: Option<PathBuf>,
    /// What to do if `dst` exists at apply time.
    pub policy: ConflictPolicy,
    pub size: u64,
    pub mtime: Option<String>,
}

/// The plan as stored: the DTO shown to the user, plus what apply needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredPlan {
    pub plan: Plan,
    pub items: Vec<PlanItem>,
    /// Granted folders this plan may touch, by id (checked again on apply).
    pub folder_ids: Vec<String>,
    /// Scan whose records follow the moves.
    pub scan_id: Option<String>,
    /// Canonical root of that scan's folder.
    pub scan_root: Option<PathBuf>,
}

impl StoredPlan {
    pub fn save(&self, store: &Store) -> Result<(), AppError> {
        store.plan_insert(&PlanRecord {
            id: self.plan.plan_id.clone(),
            kind: self.plan.kind,
            created_at: self.plan.created_at.clone(),
            expires_at: self.plan.expires_at.clone(),
            status: "open".into(),
            payload: serde_json::to_string(self).map_err(|e| AppError::internal(e.to_string()))?,
        })?;
        Ok(())
    }

    /// Load an open, unexpired plan.
    pub fn load(store: &Store, plan_id: &str) -> Result<Self, AppError> {
        let gone = || AppError::not_found("This preview has expired. Preview the changes again.");
        let rec = store.plan_get(plan_id)?.ok_or_else(gone)?;
        if rec.status != "open" {
            return Err(AppError::invalid_input(
                "These changes were already applied.",
            ));
        }
        let expired = time::parse(&rec.expires_at).is_none_or(|t| t < SystemTime::now());
        if expired {
            return Err(gone());
        }
        serde_json::from_str(&rec.payload).map_err(|e| AppError::internal(e.to_string()))
    }
}

pub const ALL_KINDS: [FileKind; 7] = [
    FileKind::Document,
    FileKind::Image,
    FileKind::Video,
    FileKind::Audio,
    FileKind::Archive,
    FileKind::Code,
    FileKind::Other,
];

/// Folder name each kind is sorted into.
pub fn category_folder(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Document => "Documents",
        FileKind::Image => "Images",
        FileKind::Video => "Videos",
        FileKind::Audio => "Audio",
        FileKind::Archive => "Archives",
        FileKind::Code => "Code",
        FileKind::Other => "Other",
    }
}

fn key(p: &Path) -> String {
    fp_core::text::name_key(&p.to_string_lossy())
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Plan moving every scanned file into a category folder.
pub fn categorize(store: &Store, req: &CategorizePreviewRequest) -> Result<StoredPlan, AppError> {
    let scan = store
        .scan_get(&req.scan_id)?
        .filter(|s| s.status == "completed")
        .ok_or_else(|| {
            AppError::not_found("That scan is no longer available. Scan the folder again.")
        })?;
    let root = std::fs::canonicalize(&scan.folder.path).map_err(|e| AppError::from_io(&e))?;
    let mut folder_ids = vec![scan.folder.id.clone()];
    let dest_root = match &req.dest_folder_id {
        Some(id) if *id != scan.folder.id => {
            let f = store.folder_get(id)?.ok_or_else(|| {
                AppError::new(
                    ErrorCode::PathNotAllowed,
                    "Choose a destination folder you've given FilePorter access to.",
                )
            })?;
            folder_ids.push(f.id);
            std::fs::canonicalize(&f.path).map_err(|_| {
                AppError::new(ErrorCode::DestUnavailable, "The destination folder isn't available. Reconnect the drive or pick another folder.")
            })?
        }
        _ => root.clone(),
    };
    let policy = req.conflict_policy.unwrap_or(ConflictPolicy::KeepBoth);

    let mut taken: HashSet<String> = HashSet::new();
    let (mut actions, mut items) = (Vec::new(), Vec::new());
    let (mut conflicts, mut total, mut needs_replace) = (0u32, 0u64, false);

    for f in store.files_for_scan(&req.scan_id)? {
        let kind = f.item.file_kind;
        if f.item.is_symlink || req.kinds.as_ref().is_some_and(|k| !k.contains(&kind)) {
            continue;
        }
        let src = fp_fs::scan::rel_to_path(&root, &f.rel_path);
        let folder = dest_root.join(category_folder(kind));
        // Already sorted.
        if src.parent().is_some_and(|p| key(p) == key(&folder)) {
            continue;
        }
        let mut dst = folder.join(&f.item.name);
        let mut conflict = None;
        let clash = |p: &Path, taken: &HashSet<String>| exists(p) || taken.contains(&key(p));
        if clash(&dst, &taken) {
            conflicts += 1;
            // Two files in this plan can't replace each other: keep both.
            let effective = match policy {
                ConflictPolicy::Replace
                    if taken.contains(&key(&dst))
                        || std::fs::metadata(&dst).is_ok_and(|m| m.is_dir()) =>
                {
                    ConflictPolicy::KeepBoth
                }
                p => p,
            };
            match effective {
                ConflictPolicy::KeepBoth => {
                    dst = fp_fs::ops::unique_name(&dst, 2, &|c| taken.contains(&key(c)));
                    conflict = Some(PlannedConflict {
                        policy: ConflictPolicy::KeepBoth,
                        resolved_name: dst.file_name().map(|n| n.to_string_lossy().into_owned()),
                    });
                }
                ConflictPolicy::Skip => {
                    conflict = Some(PlannedConflict {
                        policy: ConflictPolicy::Skip,
                        resolved_name: None,
                    })
                }
                ConflictPolicy::Replace => {
                    needs_replace = true;
                    conflict = Some(PlannedConflict {
                        policy: ConflictPolicy::Replace,
                        resolved_name: None,
                    });
                }
            }
        }
        let item_policy = conflict
            .as_ref()
            .map(|c| c.policy)
            .unwrap_or(ConflictPolicy::KeepBoth);
        if item_policy != ConflictPolicy::Skip {
            taken.insert(key(&dst));
            total += f.item.size_bytes;
        }
        let action_id = format!("a{}", items.len() + 1);
        actions.push(PlannedAction {
            action_id: action_id.clone(),
            action: ActionKind::Move,
            file_id: f.item.id.clone(),
            name: f.item.name.clone(),
            from: src.to_string_lossy().into_owned(),
            to: Some(dst.to_string_lossy().into_owned()),
            size_bytes: f.item.size_bytes,
            conflict,
        });
        items.push(PlanItem {
            action_id,
            file_id: f.item.id.clone(),
            action: ActionKind::Move,
            src,
            dst: Some(dst),
            policy: item_policy,
            size: f.item.size_bytes,
            mtime: f.item.modified_at.clone(),
        });
    }

    let now = SystemTime::now();
    let plan = Plan {
        plan_id: ids::new_id(ids::PLAN),
        kind: PlanKind::Categorize,
        title: format!("Organize {} by type", scan.folder.display_name),
        action_count: actions.len() as u32,
        actions,
        conflict_count: conflicts,
        total_bytes: total,
        needs_replace_confirmation: needs_replace,
        created_at: time::to_rfc3339(now),
        expires_at: time::to_rfc3339(now + PLAN_TTL),
    };
    let stored = StoredPlan {
        plan,
        items,
        folder_ids,
        scan_id: Some(req.scan_id.clone()),
        scan_root: Some(root),
    };
    stored.save(store)?;
    Ok(stored)
}

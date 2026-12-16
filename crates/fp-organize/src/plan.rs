//! Planning. A plan holds the exact changes previewed plus what each file
//! looked like then (size, modified time), so apply can refuse if anything
//! changed in between.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fp_core::dto::{
    ActionKind, CategorizePreviewRequest, ConflictPolicy, FileKind, OrganizeLayout, Page, Plan,
    PlanActionsRequest, PlanKind, PlannedAction, PlannedConflict, PLAN_PREVIEW_ACTIONS,
};
use fp_core::{ids, time, AppError, ErrorCode};
use fp_store::files::FileRecord;
use fp_store::ops::PlanRecord;
use fp_store::scans::ScanRecord;
use fp_store::Store;
use serde::{Deserialize, Serialize};

/// How long a preview stays valid.
pub const PLAN_TTL: Duration = Duration::from_secs(30 * 60);
pub(crate) const INSIGHT_CLEANUP_POLICY_VERSION: u32 = 1;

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
    /// Past-tense summary verb, e.g. "moved into category folders".
    #[serde(default)]
    pub verb: String,
    /// Files that must still exist, unchanged in size, for the plan to be
    /// safe (the copies kept when removing duplicates).
    #[serde(default)]
    pub keepers: Vec<(PathBuf, u64)>,
    /// Folders that must still exist (the copy kept of a duplicate folder).
    #[serde(default)]
    pub folder_keepers: Vec<PathBuf>,
    /// Other scans whose records follow the changes (cross-folder
    /// duplicates): `(scan id, canonical root)`.
    #[serde(default)]
    pub extra_scans: Vec<(String, PathBuf)>,
    /// What one item is called in summaries: "file" (default) or "folder".
    #[serde(default)]
    pub noun: String,
    /// Canonical insight locations restricting sources in an insight cleanup.
    #[serde(default)]
    pub insight_roots: Vec<PathBuf>,
    /// Invalidates insight cleanup plans after eligibility rules change.
    #[serde(default)]
    pub insight_policy_version: u32,
}

impl StoredPlan {
    /// Restrict a categorization plan to the exact actions approved by the user.
    pub fn select_actions(mut self, action_ids: &[String]) -> Result<Self, AppError> {
        if self.plan.kind != PlanKind::Categorize || action_ids.is_empty() {
            return Err(AppError::invalid_input(
                "Select at least one categorization suggestion.",
            ));
        }
        let selected: HashSet<&str> = action_ids.iter().map(String::as_str).collect();
        let known: HashSet<&str> = self
            .items
            .iter()
            .map(|item| item.action_id.as_str())
            .collect();
        let shown: HashSet<&str> = self
            .plan
            .actions
            .iter()
            .map(|action| action.action_id.as_str())
            .collect();
        if selected.len() != action_ids.len()
            || known.len() != self.items.len()
            || shown.len() != self.plan.actions.len()
            || known != shown
            || !selected.is_subset(&known)
        {
            return Err(AppError::invalid_input(
                "The selected suggestions are invalid. Preview again.",
            ));
        }
        self.items
            .retain(|item| selected.contains(item.action_id.as_str()));
        self.plan
            .actions
            .retain(|action| selected.contains(action.action_id.as_str()));
        if self
            .items
            .iter()
            .all(|item| item.policy == ConflictPolicy::Skip)
        {
            return Err(AppError::invalid_input(
                "Select at least one suggestion that changes a file.",
            ));
        }
        self.plan.action_count = self.items.len() as u32;
        self.plan.conflict_count = self
            .plan
            .actions
            .iter()
            .filter(|action| action.conflict.is_some())
            .count() as u32;
        self.plan.total_bytes = self
            .items
            .iter()
            .filter(|item| item.policy != ConflictPolicy::Skip)
            .map(|item| item.size)
            .sum();
        self.plan.needs_replace_confirmation = self
            .items
            .iter()
            .any(|item| item.policy == ConflictPolicy::Replace);
        Ok(self)
    }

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

    /// The plan as a preview response: only the first
    /// [`PLAN_PREVIEW_ACTIONS`] actions (`actionCount` stays the total).
    pub fn into_preview(self) -> Plan {
        let mut p = self.plan;
        if p.actions.len() > PLAN_PREVIEW_ACTIONS {
            p.actions.truncate(PLAN_PREVIEW_ACTIONS);
            p.next_actions_cursor = Some(format!("o{PLAN_PREVIEW_ACTIONS}"));
        }
        p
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

pub(crate) fn key(p: &Path) -> String {
    fp_core::text::name_key(&p.to_string_lossy())
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// A completed, still-granted scan and its folder's canonical root.
pub(crate) fn completed_scan(
    store: &Store,
    scan_id: &str,
) -> Result<(ScanRecord, PathBuf), AppError> {
    let scan = store
        .scan_get(scan_id)?
        .filter(|s| s.status == "completed")
        .ok_or_else(|| {
            AppError::not_found("That scan is no longer available. Scan the folder again.")
        })?;
    let root = std::fs::canonicalize(&scan.folder.path).map_err(|_| {
        AppError::new(
            ErrorCode::PathNotFound,
            format!(
                "“{}” isn't available. Reconnect the drive or grant the folder again.",
                scan.folder.display_name
            ),
        )
    })?;
    Ok((scan, root))
}

/// A granted folder's canonical path, for use as a destination.
pub(crate) fn dest_folder(store: &Store, id: &str) -> Result<PathBuf, AppError> {
    let f = store.folder_get(id)?.ok_or_else(|| {
        AppError::new(
            ErrorCode::PathNotAllowed,
            "Choose a destination folder you've given FilePorter access to.",
        )
    })?;
    std::fs::canonicalize(&f.path).map_err(|_| {
        AppError::new(
            ErrorCode::DestUnavailable,
            "The destination folder isn't available. Reconnect the drive or pick another folder.",
        )
    })
}

/// Builds a plan's actions, resolving name clashes with existing files and
/// with other files in the same plan.
pub(crate) struct Builder {
    policy: ConflictPolicy,
    taken: HashSet<String>,
    /// Next "(n)" to try per destination name. Without it the 6,000th
    /// `index.js` moved into one folder retried names 2..6000 (each a disk
    /// check): an 84 s preview on a real Downloads folder.
    next_n: HashMap<String, u32>,
    actions: Vec<PlannedAction>,
    items: Vec<PlanItem>,
    conflicts: u32,
    total: u64,
    needs_replace: bool,
    pub folder_keepers: Vec<PathBuf>,
    pub extra_scans: Vec<(String, PathBuf)>,
    pub noun: &'static str,
    pub insight_roots: Vec<PathBuf>,
    pub insight_policy_version: u32,
}

impl Builder {
    pub fn new(policy: ConflictPolicy) -> Self {
        Self {
            policy,
            taken: HashSet::new(),
            next_n: HashMap::new(),
            actions: vec![],
            items: vec![],
            conflicts: 0,
            total: 0,
            needs_replace: false,
            folder_keepers: vec![],
            extra_scans: vec![],
            noun: "file",
            insight_roots: vec![],
            insight_policy_version: 0,
        }
    }

    /// Move a whole folder (`rel` inside the scanned folder, at `src`) to the
    /// Trash. `size` is what the scan saw inside it.
    pub fn add_folder(&mut self, rel: &str, src: PathBuf, size: u64) {
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let action_id = format!("a{}", self.items.len() + 1);
        self.total += size;
        self.actions.push(PlannedAction {
            action_id: action_id.clone(),
            action: ActionKind::TrashFolder,
            file_id: rel.to_string(),
            name,
            from: src.to_string_lossy().into_owned(),
            to: None,
            size_bytes: size,
            conflict: None,
        });
        self.items.push(PlanItem {
            action_id,
            file_id: rel.to_string(),
            action: ActionKind::TrashFolder,
            src,
            dst: None,
            policy: ConflictPolicy::KeepBoth,
            size,
            mtime: None,
        });
    }

    /// Add one change for `f` (at `src`). `dst` is required except for Trash.
    pub fn add(&mut self, f: &FileRecord, action: ActionKind, src: PathBuf, dst: Option<PathBuf>) {
        let mut conflict = None;
        let mut dst = dst;
        if let Some(d) = dst.as_mut() {
            let clash = exists(d) || self.taken.contains(&key(d));
            // Renaming to a name that differs only in case is the same file
            // on case-insensitive disks: not a clash.
            let same_file = key(d) == key(&src);
            if clash && !same_file {
                self.conflicts += 1;
                let effective = match self.policy {
                    // Two files in this plan can't replace each other.
                    ConflictPolicy::Replace
                        if self.taken.contains(&key(d))
                            || std::fs::metadata(&*d).is_ok_and(|m| m.is_dir()) =>
                    {
                        ConflictPolicy::KeepBoth
                    }
                    p => p,
                };
                match effective {
                    ConflictPolicy::KeepBoth => {
                        let taken = &self.taken;
                        let name_key = key(d);
                        let start = self.next_n.get(&name_key).copied().unwrap_or(2);
                        let (free, n) =
                            fp_fs::ops::unique_name_from(d, start, &|c| taken.contains(&key(c)));
                        self.next_n.insert(name_key, n + 1);
                        *d = free;
                        conflict = Some(PlannedConflict {
                            policy: ConflictPolicy::KeepBoth,
                            resolved_name: d.file_name().map(|n| n.to_string_lossy().into_owned()),
                        });
                    }
                    ConflictPolicy::Skip => {
                        conflict = Some(PlannedConflict {
                            policy: ConflictPolicy::Skip,
                            resolved_name: None,
                        })
                    }
                    ConflictPolicy::Replace => {
                        self.needs_replace = true;
                        conflict = Some(PlannedConflict {
                            policy: ConflictPolicy::Replace,
                            resolved_name: None,
                        });
                    }
                }
            }
        }
        let policy = conflict
            .as_ref()
            .map(|c| c.policy)
            .unwrap_or(ConflictPolicy::KeepBoth);
        if policy != ConflictPolicy::Skip {
            if let Some(d) = &dst {
                self.taken.insert(key(d));
            }
            self.total += f.item.size_bytes;
        }
        let action_id = format!("a{}", self.items.len() + 1);
        self.actions.push(PlannedAction {
            action_id: action_id.clone(),
            action,
            file_id: f.item.id.clone(),
            name: f.item.name.clone(),
            from: src.to_string_lossy().into_owned(),
            to: dst.as_ref().map(|d| d.to_string_lossy().into_owned()),
            size_bytes: f.item.size_bytes,
            conflict,
        });
        self.items.push(PlanItem {
            action_id,
            file_id: f.item.id.clone(),
            action,
            src,
            dst,
            policy,
            size: f.item.size_bytes,
            mtime: f.item.modified_at.clone(),
        });
    }

    /// Add one file to the zip at `zip` (same for every archive action; no
    /// clash handling: the zip's own name was chosen free).
    pub fn add_archive(&mut self, f: &FileRecord, src: PathBuf, zip: &Path) {
        let action_id = format!("a{}", self.items.len() + 1);
        self.total += f.item.size_bytes;
        self.actions.push(PlannedAction {
            action_id: action_id.clone(),
            action: ActionKind::Archive,
            file_id: f.item.id.clone(),
            name: f.item.name.clone(),
            from: src.to_string_lossy().into_owned(),
            to: Some(zip.to_string_lossy().into_owned()),
            size_bytes: f.item.size_bytes,
            conflict: None,
        });
        self.items.push(PlanItem {
            action_id,
            file_id: f.item.id.clone(),
            action: ActionKind::Archive,
            src,
            dst: Some(zip.to_path_buf()),
            policy: ConflictPolicy::KeepBoth,
            size: f.item.size_bytes,
            mtime: f.item.modified_at.clone(),
        });
    }

    /// Store and return the plan.
    #[allow(clippy::too_many_arguments)]
    pub fn finish(
        self,
        store: &Store,
        kind: PlanKind,
        title: String,
        verb: &str,
        folder_ids: Vec<String>,
        scan_id: &str,
        root: PathBuf,
        keepers: Vec<(PathBuf, u64)>,
    ) -> Result<StoredPlan, AppError> {
        self.finish_with_ttl(
            store, kind, title, verb, folder_ids, scan_id, root, keepers, PLAN_TTL,
        )
    }

    /// `finish` with a custom lifetime (automatic rule suggestions wait
    /// longer for the user than an interactive preview).
    #[allow(clippy::too_many_arguments)]
    pub fn finish_with_ttl(
        self,
        store: &Store,
        kind: PlanKind,
        title: String,
        verb: &str,
        folder_ids: Vec<String>,
        scan_id: &str,
        root: PathBuf,
        keepers: Vec<(PathBuf, u64)>,
        ttl: Duration,
    ) -> Result<StoredPlan, AppError> {
        let now = SystemTime::now();
        let plan = Plan {
            plan_id: ids::new_id(ids::PLAN),
            kind,
            title,
            action_count: self.actions.len() as u32,
            actions: self.actions,
            next_actions_cursor: None,
            conflict_count: self.conflicts,
            total_bytes: self.total,
            needs_replace_confirmation: self.needs_replace,
            created_at: time::to_rfc3339(now),
            expires_at: time::to_rfc3339(now + ttl),
            skipped_projects: None,
        };
        let stored = StoredPlan {
            plan,
            items: self.items,
            folder_ids,
            scan_id: Some(scan_id.to_string()),
            scan_root: Some(root),
            verb: verb.to_string(),
            keepers,
            folder_keepers: self.folder_keepers,
            extra_scans: self.extra_scans,
            noun: self.noun.to_string(),
            insight_roots: self.insight_roots,
            insight_policy_version: self.insight_policy_version,
        };
        stored.save(store)?;
        Ok(stored)
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Folder for files without a modified time in the date layout.
pub const UNDATED_FOLDER: &str = "Undated";

/// `2026/03 March` for a modified time (local time zone), or `Undated`.
pub fn date_folder(modified_at: Option<&str>) -> PathBuf {
    use chrono::{Datelike, Local};
    match modified_at.and_then(|m| chrono::DateTime::parse_from_rfc3339(m).ok()) {
        Some(t) => {
            let t = t.with_timezone(&Local);
            let m = t.month0() as usize;
            PathBuf::from(format!("{:04}", t.year())).join(format!("{:02} {}", m + 1, MONTHS[m]))
        }
        None => PathBuf::from(UNDATED_FOLDER),
    }
}

/// Whether `name` is a month folder the date layout creates (`03 March`).
pub(crate) fn is_month_folder(name: &str) -> bool {
    name.split_once(' ').is_some_and(|(n, m)| {
        n.len() == 2
            && n.parse::<usize>()
                .is_ok_and(|n| (1..=12).contains(&n) && MONTHS[n - 1] == m)
    })
}

/// Whether `name` is a year folder the date layout creates (`2026`).
pub(crate) fn is_year_folder(name: &str) -> bool {
    name.len() == 4 && name.bytes().all(|b| b.is_ascii_digit())
}

/// Files whose presence makes their folder a code project.
const PROJECT_MARKERS: &[&str] = &[
    "package.json",
    "go.mod",
    "cargo.toml",
    "pyproject.toml",
    "requirements.txt",
    "pom.xml",
    "build.gradle",
    "composer.json",
    "gemfile",
    "setup.py",
];

/// Folders that belong to the project around them (dependencies, build
/// output): files inside are never moved on their own.
const DEPENDENCY_FOLDERS: &[&str] = &[
    "node_modules",
    ".terraform",
    "vendor",
    "venv",
    ".venv",
    "site-packages",
    "__pycache__",
    "target",
    "build",
    "dist",
    ".git",
];

fn is_marker(name_lower: &str) -> bool {
    PROJECT_MARKERS.contains(&name_lower)
        || name_lower.ends_with(".sln")
        || name_lower.ends_with(".tf")
        || name_lower.ends_with(".xcodeproj")
}

/// Code projects inside a scanned folder, as `/`-separated relative paths
/// (outermost only). The scanned folder itself is never one: organising
/// "inside" it is what the user asked for.
pub(crate) struct Projects {
    roots: Vec<String>,
}

impl Projects {
    /// `rel_paths`: every file in the scan. `.git` folders are checked on
    /// disk (scans may skip hidden entries).
    pub fn detect<'a>(root: &Path, rel_paths: impl Iterator<Item = &'a str>) -> Self {
        let mut found: HashSet<String> = HashSet::new();
        let mut dirs: HashSet<String> = HashSet::new();
        for rel in rel_paths {
            let parts: Vec<&str> = rel.split('/').collect();
            let Some((name, parents)) = parts.split_last() else {
                continue;
            };
            // Every ancestor folder (not the root).
            for i in 1..=parents.len() {
                dirs.insert(parents[..i].join("/"));
            }
            if !parents.is_empty() && is_marker(&name.to_lowercase()) {
                found.insert(parents.join("/"));
            }
            // A dependency folder: its parent is the project (or, right
            // under the root, the folder itself is left alone).
            if let Some(i) = parents
                .iter()
                .position(|p| DEPENDENCY_FOLDERS.contains(&p.to_lowercase().as_str()))
            {
                found.insert(parents[..i.max(1)].join("/"));
            }
        }
        for d in &dirs {
            if root.join(d).join(".git").exists() || root.join(d).join(".terraform").is_dir() {
                found.insert(d.clone());
            }
        }
        let mut roots: Vec<String> = found.into_iter().collect();
        roots.sort();
        // Keep the outermost: drop any root inside an earlier one.
        let mut outer: Vec<String> = Vec::new();
        for r in roots {
            if !outer
                .iter()
                .any(|o| r.starts_with(o.as_str()) && r.as_bytes().get(o.len()) == Some(&b'/'))
            {
                outer.push(r);
            }
        }
        Self { roots: outer }
    }

    /// The project a file is in, if any.
    pub fn containing(&self, rel: &str) -> Option<&str> {
        self.roots
            .iter()
            .find(|r| rel.starts_with(r.as_str()) && rel.as_bytes().get(r.len()) == Some(&b'/'))
            .map(String::as_str)
    }
}

/// Normalised exclusions: `name_key` of each `/`-separated relative path.
pub(crate) fn exclusions(paths: Option<&[String]>) -> Result<Vec<String>, AppError> {
    let mut out = Vec::new();
    for p in paths.unwrap_or_default() {
        let parts: Vec<&str> = p
            .split(['/', '\\'])
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        // A leading `/` is read as "from the scanned folder"; drive paths
        // and `..` are refused.
        if parts.iter().any(|s| *s == ".." || s.contains(':')) {
            return Err(AppError::invalid_input(
                "Leave out folders by their path inside the scanned folder, like Work/Clients.",
            ));
        }
        if !parts.is_empty() {
            out.push(fp_core::text::name_key(&parts.join("/")));
        }
    }
    Ok(out)
}

pub(crate) fn excluded(rel: &str, excl: &[String]) -> bool {
    if excl.is_empty() {
        return false;
    }
    let k = fp_core::text::name_key(rel);
    excl.iter()
        .any(|e| k.starts_with(e.as_str()) && k.as_bytes().get(e.len()) == Some(&b'/'))
}

/// Plan moving every scanned file into a category (or date) folder.
pub fn categorize(store: &Store, req: &CategorizePreviewRequest) -> Result<StoredPlan, AppError> {
    let (scan, root) = completed_scan(store, &req.scan_id)?;
    let excl = exclusions(req.exclude_paths.as_deref())?;
    let layout = req.layout.unwrap_or_default();
    let mut folder_ids = vec![scan.folder.id.clone()];
    let dest_root = match &req.dest_folder_id {
        Some(id) if *id != scan.folder.id => {
            folder_ids.push(id.clone());
            dest_folder(store, id)?
        }
        _ => root.clone(),
    };
    // Project detection needs every path first: one light pass for paths
    // only, then the real one (the file list can be 500K rows).
    let projects = if req.include_projects.unwrap_or(false) {
        None
    } else {
        let mut rels = Vec::new();
        for f in store.files_iter(&req.scan_id) {
            rels.push(f?.rel_path);
        }
        Some(Projects::detect(&root, rels.iter().map(String::as_str)))
    };
    let mut skipped: HashSet<String> = HashSet::new();
    let mut b = Builder::new(req.conflict_policy.unwrap_or(ConflictPolicy::KeepBoth));
    for f in store.files_iter(&req.scan_id) {
        let f = &f?;
        let kind = f.item.file_kind;
        if f.item.is_symlink
            || req.kinds.as_ref().is_some_and(|k| !k.contains(&kind))
            || excluded(&f.rel_path, &excl)
        {
            continue;
        }
        if let Some(p) = projects.as_ref().and_then(|p| p.containing(&f.rel_path)) {
            if !skipped.contains(p) {
                skipped.insert(p.to_string());
            }
            continue;
        }
        let src = fp_fs::scan::rel_to_path(&root, &f.rel_path);
        let folder = match layout {
            OrganizeLayout::Type => dest_root.join(category_folder(kind)),
            OrganizeLayout::Date => dest_root.join(date_folder(f.item.modified_at.as_deref())),
        };
        // Already sorted.
        if src.parent().is_some_and(|p| key(p) == key(&folder)) {
            continue;
        }
        let dst = folder.join(&f.item.name);
        b.add(f, ActionKind::Move, src, Some(dst));
    }
    let (title, verb) = match layout {
        OrganizeLayout::Type => (
            format!("Organize {} by type", scan.folder.display_name),
            "moved into category folders",
        ),
        OrganizeLayout::Date => (
            format!("Organize {} by date", scan.folder.display_name),
            "moved into date folders",
        ),
    };
    let skipped_projects = skipped.len() as u32;
    let mut sp = b.finish(
        store,
        PlanKind::Categorize,
        title,
        verb,
        folder_ids,
        &req.scan_id,
        root,
        vec![],
    )?;
    if projects.is_some() {
        sp.plan.skipped_projects = Some(skipped_projects);
        // Saved before this field was set: store it again.
        store.plan_update_payload(&sp.plan.plan_id, &payload_json(&sp)?)?;
    }
    Ok(sp)
}

fn payload_json(sp: &StoredPlan) -> Result<String, AppError> {
    serde_json::to_string(sp).map_err(|e| AppError::internal(e.to_string()))
}

/// A page of an open plan's actions, for previews too big to send at once.
pub fn actions_page(
    store: &Store,
    req: &PlanActionsRequest,
) -> Result<Page<PlannedAction>, AppError> {
    let offset = fp_store::files::parse_cursor(req.page.cursor.as_deref())? as usize;
    let limit = req.page.limit.unwrap_or(100).clamp(1, 500) as usize;
    let sp = StoredPlan::load(store, &req.plan_id)?;
    let total = sp.plan.actions.len();
    let items = sp
        .plan
        .actions
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect();
    let next_cursor = (offset + limit < total).then(|| format!("o{}", offset + limit));
    Ok(Page {
        items,
        next_cursor,
        total: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_folders() {
        assert_eq!(date_folder(None), PathBuf::from("Undated"));
        assert_eq!(date_folder(Some("garbage")), PathBuf::from("Undated"));
        // Mid-month, so any time zone gives the same month.
        let p = date_folder(Some("2026-03-15T12:00:00Z"));
        assert_eq!(p, PathBuf::from("2026").join("03 March"));
        assert!(is_month_folder("03 March"));
        assert!(!is_month_folder("13 March"));
        assert!(!is_month_folder("03 April"));
        assert!(is_year_folder("2026"));
        assert!(!is_year_folder("Docs"));
    }

    #[test]
    fn projects_and_exclusions() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let files = [
            "package.json", // at the root: the root is never a project
            "notes.txt",
            "web/package.json",
            "web/src/app.js",
            "web/sub/go.mod", // nested inside web: web wins
            "repo/readme.md",
            "loose/node_modules/x/index.js",
            "infra/main.tf",
            "photos/a.jpg",
        ];
        let p = Projects::detect(dir.path(), files.iter().copied());
        assert_eq!(p.roots, ["infra", "loose", "repo", "web"]);
        assert_eq!(p.containing("web/src/app.js"), Some("web"));
        assert_eq!(p.containing("notes.txt"), None);
        assert_eq!(p.containing("photos/a.jpg"), None);
        assert_eq!(p.containing("webby/a.txt"), None);

        let ex = exclusions(Some(&["/Work/Clients/".into(), "".into()])).unwrap();
        assert!(excluded("work/clients/a.pdf", &ex));
        assert!(excluded("Work/Clients/deep/a.pdf", &ex));
        assert!(!excluded("Work/ClientsOld/a.pdf", &ex));
        assert!(!excluded("Work/a.pdf", &ex));
        assert!(exclusions(Some(&["../x".into()])).is_err());
        assert!(exclusions(Some(&["C:\\Users".into()])).is_err());
    }
}

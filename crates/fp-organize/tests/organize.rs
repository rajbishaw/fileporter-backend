//! Plan → apply → history → undo against a real temp folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fp_core::dto::*;
use fp_core::events::{Recorder, OP_COMPLETED};
use fp_core::ErrorCode;
use fp_organize::apply::{self, Env};
use fp_organize::{history, plan, recover, undo};
use fp_store::ops::{JournalRow, OperationRecord};
use fp_store::scans::ScanCounts;
use fp_store::Store;
use tokio_util::sync::CancellationToken;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: Store,
    scan_id: String,
    rec: Recorder,
    trashed: Mutex<Vec<PathBuf>>,
}

fn write(root: &Path, rel: &str, body: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn fixture(files: &[(&str, &[u8])]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    for (rel, body) in files {
        write(&root, rel, body);
    }
    let store = Store::open_in_memory().unwrap();
    let scan_id = rescan(&store, &root);
    Fixture {
        _dir: dir,
        root,
        store,
        scan_id,
        rec: Recorder::default(),
        trashed: Mutex::new(vec![]),
    }
}

fn rescan(store: &Store, root: &Path) -> String {
    let folder = match store.folders_list().unwrap().into_iter().next() {
        Some(f) => f,
        None => store.folder_grant(root, "Downloads").unwrap(),
    };
    let scan_id = fp_core::ids::new_id("scan");
    store
        .scan_create(&scan_id, "op-scan", &folder.id, false)
        .unwrap();
    let mut found = vec![];
    fp_fs::scan(
        root,
        &Default::default(),
        &|| false,
        &mut |f| found.push(f),
        &mut |_| {},
    )
    .unwrap();
    store.files_insert(&scan_id, &found).unwrap();
    store
        .scan_complete(
            &scan_id,
            ScanCounts {
                files: found.len() as u32,
                folders: 0,
                bytes: 0,
                skipped: 0,
            },
        )
        .unwrap();
    scan_id
}

impl Fixture {
    fn preview(&self, policy: ConflictPolicy) -> plan::StoredPlan {
        plan::categorize(
            &self.store,
            &CategorizePreviewRequest {
                scan_id: self.scan_id.clone(),
                dest_folder_id: None,
                kinds: None,
                conflict_policy: Some(policy),
            },
        )
        .unwrap()
    }

    fn run<T>(&self, f: impl FnOnce(&Env<'_>) -> T) -> T {
        let trash = |p: &Path| {
            self.trashed.lock().unwrap().push(p.to_path_buf());
            fs::remove_file(p).map_err(|e| e.to_string())
        };
        let env = Env {
            store: &self.store,
            sink: &self.rec,
            trash: &trash,
        };
        f(&env)
    }

    fn apply(
        &self,
        plan_id: &str,
        confirm: bool,
    ) -> Result<fp_core::events::OpCompleted, fp_core::AppError> {
        let sp = plan::StoredPlan::load(&self.store, plan_id)?;
        apply::check_ready(&self.store, &sp, confirm)?;
        assert!(self.store.plan_take(plan_id).unwrap());
        Ok(self.run(|env| apply::apply(env, "op-1", &sp, &CancellationToken::new())))
    }

    fn exists(&self, rel: &str) -> bool {
        self.root.join(rel).exists()
    }
}

#[test]
fn preview_apply_history_undo_round_trip() {
    let fx = fixture(&[
        ("Work/Q3 Deck.pptx", b"deck"),
        ("IMG_1.HEIC", b"img"),
        ("song.mp3", b"mp3"),
        ("Documents/already.pdf", b"pdf"),
    ]);
    let sp = fx.preview(ConflictPolicy::KeepBoth);
    let p = &sp.plan;
    assert_eq!(p.kind, PlanKind::Categorize);
    assert_eq!(
        p.action_count, 3,
        "already-sorted file isn't moved: {:?}",
        p.actions
    );
    assert_eq!(p.conflict_count, 0);
    assert!(!p.needs_replace_confirmation);
    assert!(!fx.exists("Images"), "preview changes nothing");

    let done = fx.apply(&p.plan_id, false).unwrap();
    assert_eq!(done.status, OperationStatus::Completed);
    assert_eq!(done.succeeded, 3);
    assert_eq!(
        fx.rec.names().last().map(String::as_str),
        Some(OP_COMPLETED)
    );
    assert!(
        fx.exists("Documents/Q3 Deck.pptx")
            && fx.exists("Images/IMG_1.HEIC")
            && fx.exists("Audio/song.mp3")
    );
    assert!(!fx.exists("IMG_1.HEIC"));

    // The scan follows the files.
    let recs = fx.store.files_for_scan(&fx.scan_id).unwrap();
    assert!(recs.iter().any(|r| r.rel_path == "Images/IMG_1.HEIC"));

    // A plan runs once.
    assert_eq!(
        plan::StoredPlan::load(&fx.store, &p.plan_id)
            .unwrap_err()
            .code,
        ErrorCode::InvalidInput
    );

    let page = history::list(&fx.store, &HistoryListRequest::default()).unwrap();
    assert_eq!(page.items.len(), 1);
    let row = &page.items[0];
    assert_eq!((row.item_count, row.succeeded, row.undoable), (3, 3, true));
    assert_eq!(row.detail, "3 files moved into category folders.");
    let det = history::detail(&fx.store, "op-1").unwrap();
    assert_eq!(det.items.len(), 3);
    assert!(det.items.iter().all(|i| i.outcome == ItemOutcome::Done));

    let chk = undo::check(&fx.store, "op-1").unwrap();
    let u = fx.run(|env| undo::undo(env, "op-undo", &chk, &CancellationToken::new()));
    assert_eq!(u.status, OperationStatus::Completed, "{u:?}");
    assert_eq!(u.succeeded, 3);
    assert!(fx.exists("Work/Q3 Deck.pptx") && fx.exists("IMG_1.HEIC") && fx.exists("song.mp3"));
    assert!(
        !fx.exists("Images") && !fx.exists("Audio"),
        "empty category folders removed"
    );
    assert!(
        fx.exists("Documents/already.pdf"),
        "pre-existing folder with files kept"
    );
    let recs = fx.store.files_for_scan(&fx.scan_id).unwrap();
    assert!(recs.iter().any(|r| r.rel_path == "IMG_1.HEIC"));

    let page = history::list(&fx.store, &HistoryListRequest::default()).unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].kind, OperationKind::Undo);
    assert!(!page.items[0].undoable);
    let orig = page
        .items
        .iter()
        .find(|o| o.operation_id == "op-1")
        .unwrap();
    assert_eq!(orig.status, OperationStatus::Undone);
    assert_eq!(
        undo::check(&fx.store, "op-1").unwrap_err().code,
        ErrorCode::UndoUnavailable
    );
}

#[test]
fn conflicts_keep_both_skip_and_replace() {
    let files: &[(&str, &[u8])] = &[
        ("a/IMG.HEIC", b"new-1"),
        ("b/IMG.HEIC", b"new-2"),
        ("Images/IMG.HEIC", b"old"),
    ];

    // Keep both: two incoming files with the same name plus an existing one.
    let fx = fixture(files);
    let sp = fx.preview(ConflictPolicy::KeepBoth);
    assert_eq!(sp.plan.conflict_count, 2);
    let names: Vec<_> = sp
        .plan
        .actions
        .iter()
        .filter_map(|a| a.conflict.as_ref()?.resolved_name.clone())
        .collect();
    assert_eq!(names, ["IMG (2).HEIC", "IMG (3).HEIC"]);
    fx.apply(&sp.plan.plan_id, false).unwrap();
    assert_eq!(fs::read(fx.root.join("Images/IMG.HEIC")).unwrap(), b"old");
    assert!(fx.exists("Images/IMG (2).HEIC") && fx.exists("Images/IMG (3).HEIC"));

    // Skip.
    let fx = fixture(files);
    let sp = fx.preview(ConflictPolicy::Skip);
    let done = fx.apply(&sp.plan.plan_id, false).unwrap();
    assert_eq!((done.succeeded, done.skipped), (0, 2));
    assert_eq!(done.status, OperationStatus::Completed);
    assert!(fx.exists("a/IMG.HEIC"));

    // Replace: needs confirmation; the second same-named file keeps both.
    let fx = fixture(files);
    let sp = fx.preview(ConflictPolicy::Replace);
    assert!(sp.plan.needs_replace_confirmation);
    let err = fx.apply(&sp.plan.plan_id, false).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    let done = fx.apply(&sp.plan.plan_id, true).unwrap();
    assert_eq!(done.succeeded, 2, "{done:?}");
    assert_eq!(fs::read(fx.root.join("Images/IMG.HEIC")).unwrap(), b"new-1");
    assert_eq!(
        fs::read(fx.root.join("Images/IMG (2).HEIC")).unwrap(),
        b"new-2"
    );
    assert_eq!(
        fx.trashed.lock().unwrap().len(),
        1,
        "the old file went to the Trash"
    );
    let det = history::detail(&fx.store, "op-1").unwrap();
    assert_eq!(
        det.items
            .iter()
            .filter(|i| i.action == ActionKind::Trash)
            .count(),
        1
    );
    // Undo puts the moved files back and says the replaced one is in the Trash.
    let chk = undo::check(&fx.store, "op-1").unwrap();
    let u = fx.run(|env| undo::undo(env, "op-u", &chk, &CancellationToken::new()));
    assert!(u.detail.contains("still in the Trash"), "{}", u.detail);
}

#[test]
fn stale_plan_changes_nothing() {
    let fx = fixture(&[("a.pdf", b"one"), ("b.jpg", b"two")]);
    let sp = fx.preview(ConflictPolicy::KeepBoth);
    write(&fx.root, "b.jpg", b"edited after preview");
    let err = fx.apply(&sp.plan.plan_id, false).unwrap_err();
    assert_eq!(err.code, ErrorCode::PlanStale);
    assert!(
        fx.exists("a.pdf") && !fx.exists("Documents"),
        "all or nothing"
    );

    // Missing file is stale too.
    let fx = fixture(&[("a.pdf", b"one")]);
    let sp = fx.preview(ConflictPolicy::KeepBoth);
    fs::remove_file(fx.root.join("a.pdf")).unwrap();
    assert_eq!(
        fx.apply(&sp.plan.plan_id, false).unwrap_err().code,
        ErrorCode::PlanStale
    );
}

#[test]
fn unknown_and_revoked_are_refused() {
    let fx = fixture(&[("a.pdf", b"one")]);
    assert_eq!(
        plan::StoredPlan::load(&fx.store, "plan-nope")
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    let err = plan::categorize(
        &fx.store,
        &CategorizePreviewRequest {
            scan_id: "scan-nope".into(),
            dest_folder_id: None,
            kinds: None,
            conflict_policy: None,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);

    let sp = fx.preview(ConflictPolicy::KeepBoth);
    let folder = fx.store.folders_list().unwrap()[0].id.clone();
    fx.store.folder_revoke(&folder).unwrap();
    let sp2 = plan::StoredPlan::load(&fx.store, &sp.plan.plan_id).unwrap();
    assert_eq!(
        apply::check_ready(&fx.store, &sp2, false).unwrap_err().code,
        ErrorCode::PathNotAllowed
    );
}

#[test]
fn kinds_filter_and_dest_folder() {
    let fx = fixture(&[("a.pdf", b"1"), ("b.jpg", b"2")]);
    let other = tempfile::tempdir().unwrap();
    let dest = fx
        .store
        .folder_grant(&fs::canonicalize(other.path()).unwrap(), "Sorted")
        .unwrap();
    let sp = plan::categorize(
        &fx.store,
        &CategorizePreviewRequest {
            scan_id: fx.scan_id.clone(),
            dest_folder_id: Some(dest.id),
            kinds: Some(vec![FileKind::Image]),
            conflict_policy: None,
        },
    )
    .unwrap();
    assert_eq!(sp.plan.action_count, 1);
    fx.apply(&sp.plan.plan_id, false).unwrap();
    assert!(other.path().join("Images/b.jpg").exists());
    assert!(fx.exists("a.pdf"));
    // Left the scanned folder: no longer in the scan's list.
    assert_eq!(fx.store.files_for_scan(&fx.scan_id).unwrap().len(), 1);
}

#[test]
fn undo_refused_when_a_file_changed() {
    let fx = fixture(&[("a.pdf", b"one"), ("b.jpg", b"two")]);
    let sp = fx.preview(ConflictPolicy::KeepBoth);
    fx.apply(&sp.plan.plan_id, false).unwrap();
    write(&fx.root, "Images/b.jpg", b"edited later on");
    let err = undo::check(&fx.store, "op-1").unwrap_err();
    assert_eq!(err.code, ErrorCode::UndoUnavailable);
    let row = &history::list(&fx.store, &HistoryListRequest::default())
        .unwrap()
        .items[0];
    assert!(!row.undoable);
    assert!(row
        .undo_unavailable_reason
        .as_deref()
        .unwrap()
        .contains("1 file has been"));
}

#[test]
fn cancel_stops_between_files() {
    let fx = fixture(&[("a.pdf", b"1"), ("b.jpg", b"2")]);
    let sp = fx.preview(ConflictPolicy::KeepBoth);
    let s = plan::StoredPlan::load(&fx.store, &sp.plan.plan_id).unwrap();
    let t = CancellationToken::new();
    t.cancel();
    let done = fx.run(|env| apply::apply(env, "op-c", &s, &t));
    assert_eq!(done.status, OperationStatus::Cancelled);
    assert_eq!(done.succeeded, 0);
}

#[test]
fn crash_mid_apply_is_recovered() {
    let fx = fixture(&[("done.pdf", b"1"), ("todo.jpg", b"2"), ("linked.mp3", b"3")]);
    let r = &fx.root;
    fs::create_dir_all(r.join("Documents")).unwrap();
    fs::create_dir_all(r.join("Audio")).unwrap();
    // State a crash could leave: one move finished, one not started, one
    // half-done (new name linked, old not yet removed).
    fs::rename(r.join("done.pdf"), r.join("Documents/done.pdf")).unwrap();
    fs::hard_link(r.join("linked.mp3"), r.join("Audio/linked.mp3")).unwrap();
    fx.store
        .operation_insert(&OperationRecord {
            id: "op-x".into(),
            plan_id: None,
            kind: OperationKind::Categorize,
            title: "Organize".into(),
            status: OperationStatus::Running,
            started_at: fp_core::time::now(),
            finished_at: None,
            undo_of: None,
            detail: String::new(),
        })
        .unwrap();
    for (seq, (src, dst)) in [
        ("done.pdf", "Documents/done.pdf"),
        ("todo.jpg", "Images/todo.jpg"),
        ("linked.mp3", "Audio/linked.mp3"),
    ]
    .iter()
    .enumerate()
    {
        fx.store
            .journal_begin(
                "op-x",
                &JournalRow {
                    seq: seq as u32,
                    action: ActionKind::Move,
                    src: r.join(src).to_string_lossy().into(),
                    dst: Some(r.join(dst).to_string_lossy().into()),
                    size: 1,
                    mtime: None,
                    status: ItemOutcome::Pending,
                    error_code: None,
                },
            )
            .unwrap();
    }
    assert_eq!(recover::recover(&fx.store), 1);
    let det = history::detail(&fx.store, "op-x").unwrap();
    let outcomes: Vec<_> = det.items.iter().map(|i| i.outcome).collect();
    assert_eq!(
        outcomes,
        [ItemOutcome::Done, ItemOutcome::Failed, ItemOutcome::Failed]
    );
    assert_eq!(det.summary.status, OperationStatus::Partial);
    assert!(det.summary.detail.contains("Interrupted"));
    assert!(
        fx.exists("linked.mp3") && !fx.exists("Audio/linked.mp3"),
        "half-done move rolled back"
    );
    assert!(fx.exists("todo.jpg"));
    // The finished move can be undone.
    assert!(
        det.summary.undoable,
        "{:?}",
        det.summary.undo_unavailable_reason
    );
    assert_eq!(recover::recover(&fx.store), 0, "settled once");
}

#[test]
fn rescan_after_apply_matches_disk() {
    let fx = fixture(&[("a.pdf", b"1")]);
    let sp = fx.preview(ConflictPolicy::KeepBoth);
    fx.apply(&sp.plan.plan_id, false).unwrap();
    let new_scan = rescan(&fx.store, &fx.root);
    let recs = fx.store.files_for_scan(&new_scan).unwrap();
    assert_eq!(recs[0].rel_path, "Documents/a.pdf");
}

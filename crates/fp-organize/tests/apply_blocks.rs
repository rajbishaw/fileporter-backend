//! Timing of the Organise path against an on-disk store (ignored by
//! default), and crash recovery of a half-applied block.
//!
//! Run the timing with:
//! `cargo test -p fp-organize --test apply_blocks -- --ignored --nocapture`

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fp_core::dto::*;
use fp_core::events::{Recorder, OP_PROGRESS};
use fp_organize::apply::{self, Env};
use fp_organize::{plan, undo};
use fp_store::scans::ScanCounts;
use fp_store::Store;
use tokio_util::sync::CancellationToken;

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
                ..Default::default()
            },
        )
        .unwrap();
    scan_id
}

fn trash_into(bin: &Path) -> impl Fn(&Path) -> Result<Option<PathBuf>, String> + Send + Sync + '_ {
    move |p: &Path| fp_fs::trash::move_to_folder(bin, p)
}

#[test]
#[ignore = "timing; run by hand"]
fn time_apply_and_undo_5000_files() {
    const N: usize = 5_000;
    let dir = tempfile::tempdir().unwrap();
    let base = fp_fs::paths::canonicalize(dir.path()).unwrap();
    let root = base.join("files");
    let bin = base.join("bin");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let exts = ["pdf", "jpg", "mp3", "zip", "rs", "mp4", "xyz"];
    for i in 0..N {
        fs::write(root.join(format!("f{i}.{}", exts[i % exts.len()])), b"x").unwrap();
    }
    let store = Store::open(&base.join("db.sqlite")).unwrap();
    let scan_id = rescan(&store, &root);
    let sp = plan::categorize(
        &store,
        &CategorizePreviewRequest {
            scan_id: scan_id.clone(),
            dest_folder_id: None,
            kinds: None,
            conflict_policy: Some(ConflictPolicy::KeepBoth),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(sp.plan.action_count as usize, N);

    // Paging the preview ("show more actions"), 50 pages of 100.
    let t = Instant::now();
    for p in 0..50 {
        let req = PlanActionsRequest {
            plan_id: sp.plan.plan_id.clone(),
            page: PageRequest {
                cursor: (p > 0).then(|| format!("o{}", p * 100)),
                limit: Some(100),
            },
        };
        plan::actions_page(&store, &req).unwrap();
    }
    let paging = t.elapsed();

    let sp = plan::StoredPlan::load(&store, &sp.plan.plan_id).unwrap();
    apply::check_ready(&store, &sp, false).unwrap();
    assert!(store.plan_take(&sp.plan.plan_id).unwrap());
    let rec = Recorder::default();
    let trash = trash_into(&bin);
    let env = Env {
        store: &store,
        sink: &rec,
        trash: &trash,
    };
    let t = Instant::now();
    let done = apply::apply(&env, "op-bench", &sp, &CancellationToken::new());
    let applied = t.elapsed();
    assert_eq!(done.succeeded as usize, N, "{:?}", done.error);
    let apply_events = rec.names().len();

    let chk = undo::check(&store, "op-bench").unwrap();
    let rec2 = Recorder::default();
    let env = Env {
        store: &store,
        sink: &rec2,
        trash: &trash,
    };
    let t = Instant::now();
    let done = undo::undo(&env, "op-bench-undo", &chk, &CancellationToken::new());
    let undone = t.elapsed();
    assert_eq!(done.succeeded as usize, N, "{:?}", done.error);
    println!(
        "paging 50 pages: {paging:?}; apply {N} files: {applied:?} ({apply_events} events); undo: {undone:?} ({} events)",
        rec2.names().len()
    );
    drop(store);
}

#[test]
#[ignore = "timing; run by hand"]
fn time_trash_and_undo_5000_files() {
    const N: usize = 5_000;
    let dir = tempfile::tempdir().unwrap();
    let base = fp_fs::paths::canonicalize(dir.path()).unwrap();
    let root = base.join("files");
    let bin = base.join("bin");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&bin).unwrap();
    for i in 0..N {
        fs::write(root.join(format!("f{i}.pdf")), b"x").unwrap();
    }
    let store = Store::open(&base.join("db.sqlite")).unwrap();
    let scan_id = rescan(&store, &root);
    let mut sp = plan::categorize(
        &store,
        &CategorizePreviewRequest {
            scan_id,
            dest_folder_id: None,
            kinds: None,
            conflict_policy: Some(ConflictPolicy::KeepBoth),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(store.plan_take(&sp.plan.plan_id).unwrap());
    // The same files, each to the Trash instead.
    for it in &mut sp.items {
        it.action = ActionKind::Trash;
        it.dst = None;
    }
    let rec = Recorder::default();
    let trash = trash_into(&bin);
    let env = Env {
        store: &store,
        sink: &rec,
        trash: &trash,
    };
    let t = Instant::now();
    let done = apply::apply(&env, "op-trash", &sp, &CancellationToken::new());
    let trashed = t.elapsed();
    assert_eq!(done.succeeded as usize, N, "{:?}", done.error);
    let chk = undo::check(&store, "op-trash").unwrap();
    assert_eq!(chk.restores.len(), N);
    let t = Instant::now();
    let done = undo::undo(&env, "op-trash-undo", &chk, &CancellationToken::new());
    let undone = t.elapsed();
    assert_eq!(done.succeeded as usize, N, "{:?}", done.error);
    println!("trash {N} files: {trashed:?}; undo: {undone:?}");
    drop(store);
}

/// Nine files to sort into Documents, the fifth clashing with a file
/// already there (Replace sends that one to the Trash).
fn clash_fixture() -> (tempfile::TempDir, PathBuf, Store, plan::StoredPlan) {
    let dir = tempfile::tempdir().unwrap();
    let root = fp_fs::paths::canonicalize(dir.path())
        .unwrap()
        .join("files");
    fs::create_dir_all(root.join("Documents")).unwrap();
    for i in 1..=9 {
        fs::write(root.join(format!("0{i}.pdf")), b"new").unwrap();
    }
    fs::write(root.join("Documents/05.pdf"), b"old!").unwrap();
    let store = Store::open_in_memory().unwrap();
    let scan_id = rescan(&store, &root);
    let sp = plan::categorize(
        &store,
        &CategorizePreviewRequest {
            scan_id,
            dest_folder_id: None,
            kinds: None,
            conflict_policy: Some(ConflictPolicy::Replace),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(sp.items.len(), 9);
    assert!(sp.items[4].src.ends_with("05.pdf"), "plan order");
    assert!(store.plan_take(&sp.plan.plan_id).unwrap());
    (dir, root, store, sp)
}

#[test]
fn crash_mid_block_is_recovered() {
    let (_dir, root, store, sp) = clash_fixture();
    // The app dies when it gets to the clash: four files moved, the fifth's
    // rows journalled (its own and the Trash's) and the rest not started.
    let trash = |_: &Path| -> Result<Option<PathBuf>, String> { panic!("simulated crash") };
    let rec = Recorder::default();
    let env = Env {
        store: &store,
        sink: &rec,
        trash: &trash,
    };
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        apply::apply(&env, "op-crash", &sp, &CancellationToken::new())
    }));
    assert!(crashed.is_err());
    let rows = store.journal_rows("op-crash").unwrap();
    // Every row of the block was journalled before its file was touched.
    assert_eq!(rows.len(), 10, "{rows:?}");
    assert!(rows
        .iter()
        .skip(4)
        .all(|r| r.status == ItemOutcome::Pending));
    for i in 1..=4 {
        assert!(root.join(format!("Documents/0{i}.pdf")).exists());
    }

    assert_eq!(fp_organize::recover::recover(&store), 1);
    let rows = store.journal_rows("op-crash").unwrap();
    let primary: Vec<_> = (0..rows.len())
        .filter(|&i| fp_store::ops::JournalRow::is_item(&rows, i))
        .map(|i| &rows[i])
        .collect();
    let outcomes: Vec<_> = primary.iter().map(|r| r.status).collect();
    assert_eq!(
        outcomes,
        [
            [ItemOutcome::Done; 4].as_slice(),
            [ItemOutcome::Failed; 5].as_slice()
        ]
        .concat()
    );
    assert!(rows.iter().all(|r| r.status != ItemOutcome::Pending));
    // The clashing file wasn't touched; nothing else moved.
    assert_eq!(fs::read(root.join("Documents/05.pdf")).unwrap(), b"old!");
    for i in 5..=9 {
        assert!(root.join(format!("0{i}.pdf")).exists());
    }
    let op = store.operation_get("op-crash").unwrap().unwrap();
    assert_eq!(op.status, OperationStatus::Partial);
    assert!(op.detail.contains("Interrupted"), "{}", op.detail);

    // The four moves that happened can be undone.
    let chk = undo::check(&store, "op-crash").unwrap();
    assert_eq!(chk.changes.len(), 4);
    let bin = tempfile::tempdir().unwrap();
    let trash = trash_into(bin.path());
    let rec = Recorder::default();
    let env = Env {
        store: &store,
        sink: &rec,
        trash: &trash,
    };
    let done = undo::undo(&env, "op-crash-undo", &chk, &CancellationToken::new());
    assert_eq!(done.succeeded, 4, "{:?}", done.error);
    // Progress is throttled, but the first and last always go.
    let progress = rec.names().iter().filter(|n| *n == OP_PROGRESS).count();
    assert!((2..=3).contains(&progress), "{progress} progress events");
    assert_eq!(rec.last(OP_PROGRESS).unwrap()["completed"], 4);
    for i in 1..=9 {
        assert!(root.join(format!("0{i}.pdf")).exists());
    }
    let rows = store.journal_rows("op-crash").unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r.status == ItemOutcome::Undone)
            .count(),
        4
    );
}

#[test]
fn cancel_mid_block_drops_rows_never_started() {
    let (_dir, root, store, sp) = clash_fixture();
    let bin = tempfile::tempdir().unwrap();
    let token = CancellationToken::new();
    // Cancelled while the fifth file's clash is being cleared.
    let trash = |p: &Path| {
        token.cancel();
        fp_fs::trash::move_to_folder(bin.path(), p)
    };
    let rec = Recorder::default();
    let env = Env {
        store: &store,
        sink: &rec,
        trash: &trash,
    };
    let done = apply::apply(&env, "op-cancel", &sp, &token);
    assert_eq!(done.status, OperationStatus::Cancelled);
    assert_eq!(done.succeeded, 5);
    let rows = store.journal_rows("op-cancel").unwrap();
    // Five moves and the replaced file's trashing; no row for the rest.
    assert_eq!(rows.len(), 6, "{rows:?}");
    assert!(rows.iter().all(|r| r.status == ItemOutcome::Done));
    assert_eq!(rows[5].action, ActionKind::Trash);
    assert_eq!(rows[5].seq, rows[4].seq + 1, "a Replace's trash follows it");
    assert_eq!(fs::read(root.join("Documents/05.pdf")).unwrap(), b"new");
    assert!(root.join("06.pdf").exists());
    // The scan follows the files that moved.
    let recs = store
        .files_for_scan(sp.scan_id.as_deref().unwrap())
        .unwrap();
    assert!(recs.iter().any(|r| r.rel_path == "Documents/01.pdf"));
    assert!(recs.iter().any(|r| r.rel_path == "06.pdf"));
    // The applied plan keeps only what undo needs.
    let kept = store.plan_get(&sp.plan.plan_id).unwrap().unwrap();
    let kept: plan::StoredPlan = serde_json::from_str(&kept.payload).unwrap();
    assert!(kept.items.is_empty() && kept.plan.actions.is_empty());
    assert_eq!(kept.scan_id, sp.scan_id);
}

#[test]
fn parsed_plans_are_cached_until_a_plan_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
    fs::write(root.join("a.pdf"), b"a").unwrap();
    fs::write(root.join("b.jpg"), b"b").unwrap();
    let store = Store::open_in_memory().unwrap();
    let scan_id = rescan(&store, &root);
    let req = CategorizePreviewRequest {
        scan_id,
        dest_folder_id: None,
        kinds: None,
        conflict_policy: Some(ConflictPolicy::KeepBoth),
        ..Default::default()
    };
    let id = plan::categorize(&store, &req).unwrap().plan.plan_id;
    let a = plan::load_shared(&store, &id).unwrap();
    // Any plan written meanwhile (other tests run alongside) empties the
    // cache, so allow a few tries.
    let cached = (0..50).any(|_| {
        let x = plan::load_shared(&store, &id).unwrap();
        std::sync::Arc::ptr_eq(&x, &plan::load_shared(&store, &id).unwrap())
    });
    assert!(cached, "a second load comes from the cache");

    // A changed payload is read again.
    let mut changed = (*a).clone();
    changed.verb = "sorted".into();
    store
        .plan_update_payload(&id, &serde_json::to_string(&changed).unwrap())
        .unwrap();
    let c = plan::load_shared(&store, &id).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&a, &c));
    assert_eq!(c.verb, "sorted");

    // Taken or expired: no longer served.
    assert!(store.plan_take(&id).unwrap());
    assert_eq!(
        plan::load_shared(&store, &id).unwrap_err().code,
        fp_core::ErrorCode::InvalidInput
    );
    let other = plan::categorize(&store, &req).unwrap().plan.plan_id;
    plan::load_shared(&store, &other).unwrap();
    store.plan_expire(&other).unwrap();
    assert!(plan::load_shared(&store, &other).is_err());
}

#[test]
fn trash_location_survives_a_crash_right_after_the_trash() {
    let (_dir, root, store, mut sp) = clash_fixture();
    for it in &mut sp.items {
        it.action = ActionKind::Trash;
        it.dst = None;
        it.policy = ConflictPolicy::KeepBoth;
    }
    let bin = tempfile::tempdir().unwrap();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    // The first file reaches the Trash, then the app dies before the next.
    let trash = |p: &Path| {
        if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
            panic!("simulated crash");
        }
        fp_fs::trash::move_to_folder(bin.path(), p)
    };
    let rec = Recorder::default();
    let env = Env {
        store: &store,
        sink: &rec,
        trash: &trash,
    };
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        apply::apply(&env, "op-trash-crash", &sp, &CancellationToken::new())
    }));
    assert!(crashed.is_err());
    assert!(!root.join("01.pdf").exists());

    assert_eq!(fp_organize::recover::recover(&store), 1);
    let rows = store.journal_rows("op-trash-crash").unwrap();
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[0].status, ItemOutcome::Done);
    let at = PathBuf::from(rows[0].dst.as_deref().expect("Trash location kept"));
    assert!(at.starts_with(bin.path()) && at.exists());
    assert!(rows[1..].iter().all(|r| r.status == ItemOutcome::Failed));

    // Undo puts it back from where it went.
    let chk = undo::check(&store, "op-trash-crash").unwrap();
    assert_eq!((chk.restores.len(), chk.unrestorable), (1, 0));
    let trash = trash_into(bin.path());
    let env = Env {
        store: &store,
        sink: &rec,
        trash: &trash,
    };
    let done = undo::undo(&env, "op-trash-crash-undo", &chk, &CancellationToken::new());
    assert_eq!(done.succeeded, 1, "{:?}", done.error);
    assert_eq!(fs::read(root.join("01.pdf")).unwrap(), b"new");
    assert!(!at.exists());
}

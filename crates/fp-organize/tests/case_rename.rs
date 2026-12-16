//! Case-only renames (`report.txt` → `Report.txt`) on case-insensitive
//! disks: planned and applied as a rename of the one file, and settled by
//! crash recovery without ever deleting it. Skipped where the temp folder
//! is on a case-sensitive disk.

use std::fs;
use std::path::{Path, PathBuf};

use fp_core::dto::*;
use fp_core::events::Recorder;
use fp_organize::apply::{self, Env};
use fp_organize::{plan, recover, rules};
use fp_store::ops::{JournalRow, OperationRecord};
use fp_store::scans::ScanCounts;
use fp_store::Store;
use tokio_util::sync::CancellationToken;

fn case_insensitive(dir: &Path) -> bool {
    let probe = dir.join("case-probe.txt");
    fs::write(&probe, b"").unwrap();
    let yes = dir.join("CASE-PROBE.TXT").exists();
    fs::remove_file(probe).unwrap();
    yes
}

/// Entries of `dir`, spelled as on disk.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// A temp folder on a case-insensitive disk, or `None` (test skipped).
fn folder() -> Option<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir().unwrap();
    let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
    if !case_insensitive(&root) {
        eprintln!("skipped: temp dir is case-sensitive");
        return None;
    }
    Some((dir, root))
}

fn rescan(store: &Store, root: &Path) -> String {
    let folder = store.folder_grant(root, "Downloads").unwrap();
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

#[test]
fn rule_renaming_only_the_case_gives_the_new_name_not_a_copy_name() {
    for policy in [ConflictPolicy::KeepBoth, ConflictPolicy::Replace] {
        let Some((_dir, root)) = folder() else {
            return;
        };
        fs::write(root.join("Trip_1.jpg"), b"photo").unwrap();
        let store = Store::open_in_memory().unwrap();
        let scan_id = rescan(&store, &root);
        let rule = rules::validate(
            &store,
            &Rule {
                id: None,
                name: "Lower case".into(),
                enabled: true,
                match_mode: RuleMatch::All,
                conditions: vec![RuleCondition::NameStartsWith {
                    values: vec!["Trip_".into()],
                }],
                action: RuleAction::Rename {
                    pattern: "trip_{n}".into(),
                },
                trigger: RuleTrigger::Manual,
                order: 0,
            },
        )
        .unwrap();
        let id = store.rule_save(&rule).unwrap().unwrap().id.unwrap();
        let sp = rules::preview(
            &store,
            &RulePreviewRequest {
                rule_id: id,
                scan_id,
                conflict_policy: Some(policy),
            },
        )
        .unwrap();
        let to: Vec<_> = sp.plan.actions.iter().map(|a| a.to.clone()).collect();
        assert_eq!(to.len(), 1);
        assert!(
            to[0].as_deref().unwrap().ends_with("trip_1.jpg"),
            "{policy:?}: {to:?}"
        );
        assert!(sp.plan.actions[0].conflict.is_none());

        let sp = plan::StoredPlan::load(&store, &sp.plan.plan_id).unwrap();
        apply::check_ready(&store, &sp, true).unwrap();
        assert!(store.plan_take(&sp.plan.plan_id).unwrap());
        let trash = |p: &Path| -> Result<Option<PathBuf>, String> {
            panic!("nothing should be trashed: {}", p.display())
        };
        let env = Env {
            store: &store,
            sink: &Recorder::default(),
            trash: &trash,
        };
        let done = apply::apply(&env, "op-1", &sp, &CancellationToken::new());
        assert_eq!(done.succeeded, 1, "{policy:?}");
        assert_eq!(names(&root), ["trip_1.jpg"], "{policy:?}");
        assert_eq!(fs::read(root.join("trip_1.jpg")).unwrap(), b"photo");
    }
}

fn interrupted(store: &Store, src: &Path, dst: &Path) {
    store
        .operation_insert(&OperationRecord {
            id: "op-x".into(),
            plan_id: None,
            kind: OperationKind::Rule,
            title: "Rename".into(),
            status: OperationStatus::Running,
            started_at: fp_core::time::now(),
            finished_at: None,
            undo_of: None,
            detail: String::new(),
        })
        .unwrap();
    store
        .journal_begin(
            "op-x",
            &JournalRow {
                seq: 0,
                action: ActionKind::Rename,
                src: src.to_string_lossy().into(),
                dst: Some(dst.to_string_lossy().into()),
                size: 4,
                mtime: None,
                status: ItemOutcome::Pending,
                error_code: None,
            },
        )
        .unwrap();
}

fn outcome(store: &Store) -> ItemOutcome {
    store.journal_rows("op-x").unwrap()[0].status
}

#[test]
fn crash_between_the_two_renames_is_finished_at_startup() {
    let Some((_dir, root)) = folder() else {
        return;
    };
    let (src, dst) = (root.join("report.txt"), root.join("Report.txt"));
    // State a crash leaves after the first of the two renames.
    fs::write(fp_fs::ops::case_temp(&dst), b"data").unwrap();
    let store = Store::open_in_memory().unwrap();
    interrupted(&store, &src, &dst);
    assert_eq!(recover::recover(&store), 1);
    assert_eq!(outcome(&store), ItemOutcome::Done);
    assert_eq!(names(&root), ["Report.txt"]);
    assert_eq!(fs::read(&dst).unwrap(), b"data");
}

#[test]
fn recovery_never_deletes_a_file_renamed_only_in_case() {
    let Some((_dir, root)) = folder() else {
        return;
    };
    let (src, dst) = (root.join("report.txt"), root.join("Report.txt"));

    // Not started: "both exist, same file" but it's one file. Kept.
    fs::write(&src, b"data").unwrap();
    let store = Store::open_in_memory().unwrap();
    interrupted(&store, &src, &dst);
    assert_eq!(recover::recover(&store), 1);
    assert_eq!(outcome(&store), ItemOutcome::Failed);
    assert_eq!(names(&root), ["report.txt"]);
    assert_eq!(fs::read(&src).unwrap(), b"data");

    // Finished before the crash: done, still one file.
    fp_fs::ops::move_file(&src, &dst).unwrap();
    let store = Store::open_in_memory().unwrap();
    interrupted(&store, &src, &dst);
    assert_eq!(recover::recover(&store), 1);
    assert_eq!(outcome(&store), ItemOutcome::Done);
    assert_eq!(names(&root), ["Report.txt"]);
    assert_eq!(fs::read(&dst).unwrap(), b"data");
}

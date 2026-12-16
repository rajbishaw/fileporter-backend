//! Scan job: walks a granted folder, stores file rows in batches and emits
//! `scan://progress`, then `scan://completed` or `op://completed`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fp_core::dto::OperationStatus;
use fp_core::events::{self, OpCompleted, ScanCompleted, ScanProgress};
use fp_core::{AppError, ErrorCode};
use fp_fs::scan::{ScanError, ScanOptions, ScanStats, ScannedFile};
use fp_store::scans::{ScanCounts, ScanStatus};
use fp_store::Store;
use tokio_util::sync::CancellationToken;

use crate::events::{emit, EventSink};
use crate::jobs::{JobRegistry, Throttle};

/// Rows written per database transaction. Benchmarked in `scan_bench`.
pub(crate) static BATCH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(5000);

fn batch_size() -> usize {
    BATCH.load(std::sync::atomic::Ordering::Relaxed)
}

pub struct ScanJob<'a> {
    pub scan_id: &'a str,
    pub operation_id: &'a str,
    pub root: &'a Path,
    pub include_hidden: bool,
    /// Extension → kind with the user's category overrides.
    pub classifier: fp_fs::Classifier,
}

/// Run a scan to the end (blocking). The scan row must already exist.
pub fn run(store: &Store, sink: &dyn EventSink, job: ScanJob<'_>, token: &CancellationToken) {
    let started = Instant::now();
    let opts = ScanOptions {
        include_hidden: job.include_hidden,
        classifier: job.classifier.clone(),
        ..Default::default()
    };
    let batch_len = batch_size();
    let mut throttle = Throttle::default();

    let progress = |stats: &ScanStats| ScanProgress {
        operation_id: job.operation_id.to_string(),
        scan_id: job.scan_id.to_string(),
        files_scanned: stats.files,
        folders_scanned: stats.folders,
        total: None,
    };

    // Two-stage pipeline: this thread writes batches to the database while a
    // walker thread reads the next ones from disk. The channel holds at most
    // two batches, so memory stays bounded (a few thousand rows) whichever
    // side is slower. A database error stops the walker.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<ScannedFile>>(2);
    let stop = AtomicBool::new(false);
    let mut store_err: Option<fp_store::StoreError> = None;
    let result = std::thread::scope(|scope| {
        let (stop, progress, opts) = (&stop, &progress, &opts);
        let walker = scope.spawn(move || {
            let is_cancelled = || token.is_cancelled() || stop.load(Ordering::Relaxed);
            let mut batch: Vec<ScannedFile> = Vec::with_capacity(batch_len);
            let mut on_file = |f: ScannedFile| {
                batch.push(f);
                if batch.len() >= batch_len {
                    let full = std::mem::replace(&mut batch, Vec::with_capacity(batch_len));
                    // Fails only if the writer stopped; `stop` ends the walk.
                    let _ = tx.send(full);
                }
            };
            let mut on_progress = |stats: &ScanStats| {
                if throttle.ready() {
                    emit(sink, events::SCAN_PROGRESS, &progress(stats));
                }
            };
            let result = fp_fs::scan(
                job.root,
                opts,
                &is_cancelled,
                &mut on_file,
                &mut on_progress,
            );
            if result.is_ok() && !batch.is_empty() {
                let _ = tx.send(batch);
            }
            result
        });
        for batch in rx {
            if store_err.is_some() {
                continue; // drain so the walker never blocks
            }
            if let Err(e) = store.files_insert(job.scan_id, &batch) {
                store_err = Some(e);
                stop.store(true, Ordering::Relaxed);
            }
        }
        walker
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    });

    let elapsed_ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
    match (result, store_err) {
        (Ok(stats), None) => {
            // Asked before completing: completing deletes the older scan.
            let recheck = previous_scan_was_checked(store, job.scan_id);
            let counts = ScanCounts {
                files: stats.files,
                folders: stats.folders,
                bytes: stats.bytes,
                skipped: stats.skipped,
                skipped_protected: stats.skipped_protected.clone(),
                skipped_protected_count: stats.skipped_protected_count,
            };
            // Completing replaces the folder's previous scan at once; its
            // rows are deleted below, after the event, in batches.
            let summary = store
                .scan_finish(job.scan_id, counts)
                .and_then(|()| store.scan_summary(job.scan_id));
            match summary {
                Ok(Some(summary)) => {
                    emit(sink, events::SCAN_PROGRESS, &progress(&stats));
                    tracing::info!(
                        files = stats.files,
                        folders = stats.folders,
                        skipped = stats.skipped,
                        elapsed_ms,
                        "scan completed"
                    );
                    emit(
                        sink,
                        events::SCAN_COMPLETED,
                        &ScanCompleted {
                            operation_id: job.operation_id.to_string(),
                            summary,
                            elapsed_ms,
                            skipped_entries: stats.skipped,
                        },
                    );
                    if recheck {
                        auto_duplicate_check(store, job.scan_id);
                    }
                    purge_replaced(store);
                }
                Ok(None) => fail(
                    store,
                    sink,
                    &job,
                    AppError::not_found("The folder was removed while scanning."),
                ),
                Err(e) => fail(store, sink, &job, e.into()),
            }
        }
        (Err(ScanError::Cancelled), None) => {
            let _ = store.scan_mark_aborted(job.scan_id, ScanStatus::Cancelled);
            tracing::info!(elapsed_ms, "scan cancelled");
            emit(
                sink,
                events::OP_COMPLETED,
                &OpCompleted {
                    operation_id: job.operation_id.to_string(),
                    status: OperationStatus::Cancelled,
                    succeeded: 0,
                    failed: 0,
                    skipped: 0,
                    detail: "Scan cancelled. Nothing was changed.".into(),
                    error: None,
                },
            );
            purge_replaced(store);
        }
        (Err(ScanError::Root(io)), None) => fail(store, sink, &job, root_error(&io)),
        (_, Some(e)) => fail(store, sink, &job, e.into()),
    }
}

/// Delete the rows of the scan just replaced or aborted (and of any other
/// old scan), a batch at a time so other writes get in between. A failure
/// is only logged: the next start's maintenance finishes the job.
fn purge_replaced(store: &Store) {
    match store.scans_purge() {
        Ok(0) => {}
        Ok(rows) => tracing::debug!(rows, "old scan rows deleted"),
        Err(e) => tracing::warn!(error = %e, "old scan rows not deleted yet"),
    }
}

/// Was the folder's previous completed scan (the one `scan_id` replaces)
/// checked for duplicates? Call before `scan_finish`, which replaces it.
fn previous_scan_was_checked(store: &Store, scan_id: &str) -> bool {
    let Ok(Some(rec)) = store.scan_get(scan_id) else {
        return false;
    };
    match store.scan_latest_for(&rec.folder.id) {
        Ok(Some(prev)) if prev.scan_id != scan_id => store
            .scan_dupes_checked_at(&prev.scan_id)
            .is_ok_and(|at| at.is_some()),
        _ => false,
    }
}

/// What a finished scan needs to start a duplicate check in the background.
struct AutoCheck {
    store: Arc<Store>,
    jobs: Arc<JobRegistry>,
    sink: Arc<dyn EventSink>,
}

static AUTO_CHECK: Mutex<Option<AutoCheck>> = Mutex::new(None);

/// Let completed scans re-check duplicates by themselves when the folder's
/// previous scan had been checked (see [`run`]). Called once by the app
/// (`WatchService::start`); without it (tests) scans never start a check.
pub fn enable_auto_duplicate_check(
    store: Arc<Store>,
    jobs: Arc<JobRegistry>,
    sink: Arc<dyn EventSink>,
) {
    *AUTO_CHECK.lock().unwrap_or_else(|p| p.into_inner()) = Some(AutoCheck { store, jobs, sink });
}

/// Start the duplicate check of a freshly completed scan, through the same
/// registry as `duplicates_find`, so the Duplicates screen follows it.
/// Hashes of unchanged files carried over, so it's quick.
fn auto_duplicate_check(store: &Store, scan_id: &str) {
    let ctx = {
        let guard = AUTO_CHECK.lock().unwrap_or_else(|p| p.into_inner());
        match guard.as_ref() {
            // Only for the store the app registered (tests use their own).
            Some(c) if std::ptr::eq(Arc::as_ptr(&c.store), store) => {
                (c.store.clone(), c.jobs.clone(), c.sink.clone())
            }
            _ => return,
        }
    };
    let ex = store
        .settings_get(&fp_core::dto::Settings::defaults(""))
        .map(|s| s.duplicate_exclusions)
        .unwrap_or_default();
    match crate::jobs::start_duplicate_check(
        ctx.0,
        ctx.1,
        ctx.2,
        scan_id,
        fp_core::dto::DuplicateScope::Scan,
        ex,
    ) {
        Ok((op, _)) => {
            tracing::info!(operation_id = %op, "duplicate check started after rescan")
        }
        Err(e) => tracing::warn!(code = %e.code, "duplicate check after rescan not started"),
    }
}

/// The scan settings the user chose: category overrides.
pub fn classifier(store: &Store) -> fp_fs::Classifier {
    let defaults = fp_core::dto::Settings::defaults("");
    store
        .settings_get(&defaults)
        .map(|s| fp_fs::Classifier::new(&s.category_extensions))
        .unwrap_or_default()
}

/// Scan a granted folder now, on this thread (triggered rules). Emits the
/// usual scan events and can be cancelled by its operation ID. `Ok(None)`
/// if a scan of it is already running or this one didn't complete.
pub(super) fn rescan_blocking(
    store: &Store,
    sink: &dyn EventSink,
    jobs: &JobRegistry,
    watch: &super::watch::Ctx,
    folder_id: &str,
) -> Result<Option<String>, AppError> {
    let folder = store
        .folder_get(folder_id)?
        .ok_or_else(|| AppError::not_found("That folder is no longer in FilePorter."))?;
    if store.scan_running_for(folder_id)?.is_some() {
        return Ok(None);
    }
    // Scan the way the user last scanned this folder (hidden files or
    // not): this scan replaces that one.
    let include_hidden = store.scan_include_hidden_for(folder_id)?.unwrap_or(false);
    let scan_id = fp_core::ids::new_id(fp_core::ids::SCAN);
    let op = fp_core::ids::new_id(fp_core::ids::OPERATION);
    watch.create_scan(&scan_id, &op, folder_id, include_hidden)?;
    let token = jobs.start(&op);
    run(
        store,
        sink,
        ScanJob {
            scan_id: &scan_id,
            operation_id: &op,
            root: &folder.path,
            include_hidden,
            classifier: classifier(store),
        },
        &token,
    );
    jobs.finish(&op);
    let done = store
        .scan_get(&scan_id)?
        .is_some_and(|s| s.status == "completed");
    Ok(done.then_some(scan_id))
}

/// User-facing error for a folder that can't be read at all.
pub fn root_error(io: &std::io::Error) -> AppError {
    match io.kind() {
        std::io::ErrorKind::PermissionDenied => AppError::new(
            ErrorCode::PermissionDenied,
            if cfg!(target_os = "macos") {
                "macOS hasn't given FilePorter access to this folder. Allow it in System Settings › Privacy & Security › Files and Folders, then try again."
            } else if cfg!(windows) {
                "Windows blocked FilePorter from reading this folder. Allow FilePorter in Windows Security › Ransomware protection, then try again."
            } else {
                "FilePorter doesn't have permission to read this folder."
            },
        )
        .with_details(serde_json::json!({ "os": io.to_string() })),
        std::io::ErrorKind::NotFound => AppError::new(ErrorCode::PathNotFound, "This folder no longer exists or its drive is disconnected."),
        _ => AppError::from_io(io),
    }
}

fn fail(store: &Store, sink: &dyn EventSink, job: &ScanJob<'_>, error: AppError) {
    let _ = store.scan_mark_aborted(job.scan_id, ScanStatus::Failed);
    tracing::warn!(code = %error.code, "scan failed");
    emit(
        sink,
        events::OP_COMPLETED,
        &OpCompleted {
            operation_id: job.operation_id.to_string(),
            status: OperationStatus::Failed,
            succeeded: 0,
            failed: 0,
            skipped: 0,
            detail: error.message.clone(),
            error: Some(error),
        },
    );
    purge_replaced(store);
}

#[cfg(test)]
mod tests {
    use fp_core::dto::{FileListRequest, PageRequest};

    use super::*;
    use crate::events::testing::Recorder;

    fn setup(n_files: usize) -> (tempfile::TempDir, Store, String) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        for i in 0..n_files {
            std::fs::write(dir.path().join("sub").join(format!("f{i}.txt")), b"hello").unwrap();
        }
        let store = Store::open_in_memory().unwrap();
        let folder = store.folder_grant(dir.path(), "Test").unwrap();
        (dir, store, folder.id)
    }

    fn list_all(store: &Store, scan_id: &str) -> usize {
        let req = FileListRequest {
            scan_id: scan_id.into(),
            kind: None,
            query: None,
            sort: None,
            direction: None,
            page: PageRequest {
                cursor: None,
                limit: Some(500),
            },
            ..Default::default()
        };
        let mut n = 0;
        let mut page = store.files_list(&req).unwrap().unwrap();
        loop {
            n += page.items.len();
            let Some(c) = page.next_cursor.clone() else {
                break;
            };
            let mut r = req.clone();
            r.page.cursor = Some(c);
            page = store.files_list(&r).unwrap().unwrap();
        }
        n
    }

    #[test]
    fn completed_scan_stores_files_in_batches_and_emits_summary() {
        let (dir, store, folder) = setup(1203); // > 2 batches
        store.scan_create("scan-a", "op-a", &folder, false).unwrap();
        let rec = Recorder::default();
        run(
            &store,
            &rec,
            ScanJob {
                scan_id: "scan-a",
                operation_id: "op-a",
                root: dir.path(),
                include_hidden: false,
                classifier: Default::default(),
            },
            &CancellationToken::new(),
        );

        let done = rec.last(events::SCAN_COMPLETED).expect("scan://completed");
        assert_eq!(done["operationId"], "op-a");
        assert_eq!(done["summary"]["filesScanned"], 1203);
        assert_eq!(done["summary"]["foldersScanned"], 1);
        assert_eq!(done["summary"]["totalBytes"], 1203 * 5);
        assert_eq!(
            rec.last(events::SCAN_PROGRESS).unwrap()["filesScanned"],
            1203,
            "final progress is exact"
        );
        assert!(rec.last(events::OP_COMPLETED).is_none());
        assert_eq!(list_all(&store, "scan-a"), 1203);
        assert_eq!(store.scan_latest().unwrap().unwrap().scan_id, "scan-a");
    }

    #[test]
    fn cancelled_scan_keeps_nothing_and_reports_cancelled() {
        let (dir, store, folder) = setup(10);
        store.scan_create("scan-b", "op-b", &folder, false).unwrap();
        let token = CancellationToken::new();
        token.cancel();
        let rec = Recorder::default();
        run(
            &store,
            &rec,
            ScanJob {
                scan_id: "scan-b",
                operation_id: "op-b",
                root: dir.path(),
                include_hidden: false,
                classifier: Default::default(),
            },
            &token,
        );

        let done = rec.last(events::OP_COMPLETED).unwrap();
        assert_eq!(done["status"], "cancelled");
        assert!(rec.last(events::SCAN_COMPLETED).is_none());
        assert_eq!(store.files_count("scan-b").unwrap(), 0);
        assert!(store.scan_latest().unwrap().is_none());
    }

    #[test]
    fn missing_folder_fails_with_path_not_found() {
        let (dir, store, folder) = setup(1);
        store.scan_create("scan-c", "op-c", &folder, false).unwrap();
        let rec = Recorder::default();
        let gone = dir.path().join("gone");
        run(
            &store,
            &rec,
            ScanJob {
                scan_id: "scan-c",
                operation_id: "op-c",
                root: &gone,
                include_hidden: false,
                classifier: Default::default(),
            },
            &CancellationToken::new(),
        );

        let done = rec.last(events::OP_COMPLETED).unwrap();
        assert_eq!(done["status"], "failed");
        assert_eq!(done["error"]["code"], "E_PATH_NOT_FOUND");
        assert_eq!(
            rec.names(),
            vec![events::OP_COMPLETED.to_string()],
            "no progress before a root failure"
        );
    }

    #[test]
    fn rescan_of_a_checked_folder_rechecks_duplicates_in_the_background() {
        use fp_core::dto::DuplicateScope;
        let dir = tempfile::tempdir().unwrap();
        let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.bin"), vec![7u8; 70_000]).unwrap();
        std::fs::write(root.join("b.bin"), vec![7u8; 70_000]).unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Dupes").unwrap();
        let jobs = Arc::new(JobRegistry::default());
        let watcher = super::super::watch::WatchService::new(store.clone(), jobs.clone());
        let rec = Arc::new(Recorder::default());
        let sink: Arc<dyn EventSink> = rec.clone();
        enable_auto_duplicate_check(store.clone(), jobs.clone(), sink.clone());
        let completed = || -> Vec<String> {
            rec.all(events::OP_COMPLETED)
                .iter()
                .map(|e| e["operationId"].as_str().unwrap().to_string())
                .collect()
        };
        let wait = |n: usize| {
            let deadline = Instant::now() + std::time::Duration::from_secs(30);
            while completed().len() < n {
                assert!(Instant::now() < deadline, "duplicate check didn't finish");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };

        // Never checked before: the scan starts no check.
        let first = rescan_blocking(&store, &*rec, &jobs, &watcher.ctx, &folder.id)
            .unwrap()
            .unwrap();
        assert!(jobs
            .dup_checks
            .status(&first, DuplicateScope::Scan)
            .is_none());
        assert!(completed().is_empty());
        let (op, started) = crate::jobs::start_duplicate_check(
            store.clone(),
            jobs.clone(),
            sink.clone(),
            &first,
            DuplicateScope::Scan,
            Default::default(),
        )
        .unwrap();
        assert!(started);
        wait(1);
        assert!(store.scan_dupes_checked(&first).unwrap());

        // Rescan of a checked folder: the new scan is checked by itself.
        let second = rescan_blocking(&store, &*rec, &jobs, &watcher.ctx, &folder.id)
            .unwrap()
            .unwrap();
        wait(2);
        let ops = completed();
        assert_ne!(ops[1], op, "a new check, for the new scan");
        assert_eq!(rec.all(events::OP_COMPLETED)[1]["status"], "completed");
        assert!(store.scan_dupes_checked(&second).unwrap());
        assert!(jobs
            .dup_checks
            .status(&second, DuplicateScope::Scan)
            .is_none());
        *AUTO_CHECK.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// A rescan nobody asked for (watcher, triggered rules) scans the way
    /// the user last did: hidden files stay in if they were scanned.
    #[test]
    fn automatic_rescan_keeps_the_hidden_files_choice() {
        let dir = tempfile::tempdir().unwrap();
        let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("visible.txt"), b"a").unwrap();
        std::fs::write(root.join(".hidden.txt"), b"b").unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Docs").unwrap();
        let jobs = Arc::new(JobRegistry::default());
        let watcher = super::super::watch::WatchService::new(store.clone(), jobs.clone());
        let rec = Recorder::default();
        // Never scanned: hidden files off.
        let first = rescan_blocking(&store, &rec, &jobs, &watcher.ctx, &folder.id)
            .unwrap()
            .unwrap();
        assert_eq!(store.files_count(&first).unwrap(), 1);
        // The user scans with hidden files on.
        store
            .scan_create("scan-h", "op-h", &folder.id, true)
            .unwrap();
        run(
            &store,
            &rec,
            ScanJob {
                scan_id: "scan-h",
                operation_id: "op-h",
                root: &root,
                include_hidden: true,
                classifier: Default::default(),
            },
            &CancellationToken::new(),
        );
        assert_eq!(store.files_count("scan-h").unwrap(), 2);
        // A change in the folder: the rescan keeps them.
        let again = rescan_blocking(&store, &rec, &jobs, &watcher.ctx, &folder.id)
            .unwrap()
            .unwrap();
        assert_eq!(store.files_count(&again).unwrap(), 2);
        assert_eq!(
            store.scan_include_hidden_for(&folder.id).unwrap(),
            Some(true)
        );
        assert_eq!(
            store.scan_latest_for(&folder.id).unwrap().unwrap().scan_id,
            again
        );
    }

    #[test]
    fn permission_error_message_is_platform_specific_and_retryable() {
        let e = root_error(&std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        assert!(e.retryable);
        assert!(!e.message.contains('/'), "no paths in the message");
    }
}

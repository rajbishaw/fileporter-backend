//! Folder watching and triggered rules.
//!
//! - Granted folders are watched (debounced) while Settings `watchFolders`
//!   is on. A change marks the folder's latest scan stale and emits
//!   `folder://changed`.
//! - `onChange` rules: after a change the folder is rescanned and each such
//!   rule previews the fresh scan. `daily` rules do the same once a day at
//!   their time, for every granted folder.
//! - Triggered rules never change files: a non-empty preview is stored as a
//!   suggestion and announced with `rule://suggested`.
//! - FilePorter's own applies and undos pause the watcher (see
//!   [`WatchService::pause`]) so they don't count as outside changes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use fp_core::dto::{Rule, RuleTrigger};
use fp_core::events::{self, FolderChanged, RuleSuggested, FOLDER_CHANGED_PATHS};
use fp_store::Store;
use notify_debouncer_mini::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};

use crate::events::{emit, EventSink};
use crate::jobs::JobRegistry;

/// Changes closer together than this arrive as one batch.
const DEBOUNCE: Duration = Duration::from_secs(2);
/// After an apply or undo ends, events this long after are still ours.
const QUIET_AFTER_PAUSE: Duration = Duration::from_secs(3);
/// At most one `onChange` run per folder this often.
const ON_CHANGE_COOLDOWN: Duration = Duration::from_secs(10);
/// How often daily rules are checked.
const DAILY_TICK: Duration = Duration::from_secs(30);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Which rules a run is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKind {
    OnChange,
    Daily,
}

fn is_triggered(r: &Rule) -> bool {
    r.enabled && r.trigger != RuleTrigger::Manual
}

#[derive(Default)]
struct FolderRun {
    running: bool,
    dirty: bool,
}

pub(super) struct Ctx {
    store: Arc<Store>,
    jobs: Arc<JobRegistry>,
    sink: Mutex<Option<Arc<dyn EventSink>>>,
    /// (folder id, canonical root), watched now.
    roots: Mutex<Vec<(String, PathBuf)>>,
    paused: AtomicUsize,
    quiet_until: Mutex<Option<Instant>>,
    runs: Mutex<HashMap<String, FolderRun>>,
}

impl Ctx {
    pub(super) fn create_scan(
        &self,
        scan_id: &str,
        operation_id: &str,
        folder_id: &str,
        include_hidden: bool,
    ) -> fp_store::StoreResult<()> {
        let roots = lock(&self.roots);
        let enabled = self
            .store
            .settings_get(&fp_core::dto::Settings::defaults(""))?
            .watch_folders;
        self.store
            .scan_create(scan_id, operation_id, folder_id, include_hidden)?;
        if !enabled || !roots.iter().any(|(id, _)| id == folder_id) {
            if let Err(error) = self.store.scans_mark_unverified(folder_id) {
                if let Err(abort_error) = self
                    .store
                    .scan_abort(scan_id, fp_store::scans::ScanStatus::Failed)
                {
                    tracing::error!(%abort_error, %scan_id, "couldn't abort unverified scan");
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn sink(&self) -> Option<Arc<dyn EventSink>> {
        lock(&self.sink).clone()
    }

    fn ignoring(&self) -> bool {
        self.paused.load(Ordering::SeqCst) > 0
            || lock(&self.quiet_until).is_some_and(|t| Instant::now() < t)
    }

    /// A debounced batch from the OS.
    fn on_events(self: &Arc<Self>, res: DebounceEventResult) {
        let paths: Vec<PathBuf> = match res {
            Ok(evs) => evs.into_iter().map(|e| e.path).collect(),
            Err(e) => {
                tracing::warn!(error = %e, "folder watch error");
                let mut roots = lock(&self.roots);
                for (id, _) in roots.iter() {
                    if let Err(error) = self.store.scans_mark_unverified(id) {
                        tracing::warn!(%error, "couldn't mark the scan unverified");
                    }
                }
                roots.clear();
                return;
            }
        };
        if paths.is_empty() || self.ignoring() {
            return;
        }
        let roots = lock(&self.roots).clone();
        let mut by_folder: HashMap<String, Vec<String>> = HashMap::new();
        let mut ancestors: HashMap<String, Vec<String>> = HashMap::new();
        for p in &paths {
            // Longest root first, so a folder granted inside another wins.
            let best = roots
                .iter()
                .filter(|(_, r)| p.starts_with(r))
                .max_by_key(|(_, r)| r.as_os_str().len());
            if let Some((id, root)) = best {
                by_folder.entry(id.clone()).or_default().push(rel(root, p));
                for (other_id, other_root) in roots
                    .iter()
                    .filter(|(other_id, r)| other_id != id && p.starts_with(r))
                {
                    ancestors
                        .entry(other_id.clone())
                        .or_default()
                        .push(rel(other_root, p));
                }
            }
        }
        for (folder_id, mut rels) in by_folder {
            rels.sort();
            rels.dedup();
            rels.retain(|r| !r.is_empty());
            self.folder_changed(&folder_id, rels);
        }
        for (folder_id, mut rels) in ancestors {
            rels.sort();
            rels.dedup();
            rels.retain(|r| !r.is_empty());
            if let Err(e) = self
                .store
                .scans_mark_changed(&folder_id, rels.len().max(1) as u32)
            {
                tracing::warn!(error = %e, "couldn't mark the scan stale");
            }
        }
    }

    fn folder_changed(self: &Arc<Self>, folder_id: &str, rels: Vec<String>) {
        let count = rels.len().max(1) as u32;
        if let Err(e) = self.store.scans_mark_changed(folder_id, count) {
            tracing::warn!(error = %e, "couldn't mark the scan stale");
        }
        if let Some(sink) = self.sink() {
            let paths =
                (!rels.is_empty()).then(|| rels.into_iter().take(FOLDER_CHANGED_PATHS).collect());
            emit(
                &*sink,
                events::FOLDER_CHANGED,
                &FolderChanged {
                    folder_id: folder_id.to_string(),
                    paths,
                    count,
                    changed_at: fp_core::time::now(),
                },
            );
        }
        let wanted = self.store.rules_list().is_ok_and(|rules| {
            rules
                .iter()
                .any(|r| r.enabled && r.trigger == RuleTrigger::OnChange)
        });
        if wanted {
            self.schedule_on_change(folder_id);
        }
    }

    /// One `onChange` run per folder at a time; changes during a run cause
    /// one more run after it.
    fn schedule_on_change(self: &Arc<Self>, folder_id: &str) {
        {
            let mut runs = lock(&self.runs);
            let st = runs.entry(folder_id.to_string()).or_default();
            if st.running {
                st.dirty = true;
                return;
            }
            st.running = true;
        }
        let (ctx, id) = (self.clone(), folder_id.to_string());
        std::thread::spawn(move || loop {
            let started = Instant::now();
            ctx.run_rules(&id, TriggerKind::OnChange, None);
            let again = {
                let mut runs = lock(&ctx.runs);
                let st = runs.entry(id.clone()).or_default();
                let again = std::mem::take(&mut st.dirty);
                st.running = again;
                again
            };
            if !again {
                break;
            }
            if let Some(wait) = ON_CHANGE_COOLDOWN.checked_sub(started.elapsed()) {
                std::thread::sleep(wait);
            }
        });
    }

    /// Rescan a folder and preview its triggered rules of `kind` (only
    /// `only` if given). Blocking.
    fn run_rules(&self, folder_id: &str, kind: TriggerKind, only: Option<&HashSet<String>>) {
        let Some(sink) = self.sink() else { return };
        let rules = match self.store.rules_list() {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "rules not read");
                return;
            }
        };
        let picked: Vec<&Rule> = rules
            .iter()
            .filter(|r| is_triggered(r))
            .filter(|r| {
                matches!(
                    (&r.trigger, kind),
                    (RuleTrigger::OnChange, TriggerKind::OnChange)
                        | (RuleTrigger::Daily { .. }, TriggerKind::Daily)
                )
            })
            .filter(|r| only.is_none_or(|o| r.id.as_ref().is_some_and(|id| o.contains(id))))
            .collect();
        if picked.is_empty() {
            return;
        }
        let scan_id =
            match super::scan::rescan_blocking(&self.store, &*sink, &self.jobs, self, folder_id) {
                Ok(Some(id)) => id,
                Ok(None) => return,
                Err(e) => {
                    tracing::info!(code = %e.code, "triggered rules skipped: folder not scanned");
                    return;
                }
            };
        suggest(&self.store, &*sink, folder_id, &scan_id, &rules, &picked);
    }
}

/// Preview each picked rule on `scan_id` and store or clear its suggestion.
/// Earlier triggered rules (by order) keep the files they match.
pub(crate) fn suggest(
    store: &Store,
    sink: &dyn EventSink,
    folder_id: &str,
    scan_id: &str,
    all: &[Rule],
    picked: &[&Rule],
) {
    for rule in picked {
        let Some(rule_id) = rule.id.as_deref() else {
            continue;
        };
        let earlier: Vec<Rule> = all
            .iter()
            .filter(|r| is_triggered(r) && r.order < rule.order)
            .cloned()
            .collect();
        let replaced = match fp_organize::rules::preview_triggered(store, rule, scan_id, &earlier) {
            Ok(Some(sp)) => {
                let n = sp.plan.action_count;
                let old = store.rule_suggestion_put(rule_id, folder_id, &sp.plan.plan_id, n);
                tracing::info!(rule = rule_id, actions = n, "rule suggestion ready");
                emit(
                    sink,
                    events::RULE_SUGGESTED,
                    &RuleSuggested {
                        rule_id: rule_id.to_string(),
                        rule_name: rule.name.clone(),
                        folder_id: folder_id.to_string(),
                        plan_id: sp.plan.plan_id.clone(),
                        action_count: n,
                    },
                );
                old
            }
            Ok(None) => store.rule_suggestion_clear(rule_id, folder_id),
            Err(e) => {
                tracing::info!(rule = rule_id, code = %e.code, "triggered rule not previewed");
                continue;
            }
        };
        match replaced {
            Ok(Some(old)) => {
                let _ = store.plan_expire(&old);
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "suggestion not saved"),
        }
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .map(|r| {
            r.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

/// Ends a pause when dropped.
pub struct PauseGuard(Arc<Ctx>);

impl Drop for PauseGuard {
    fn drop(&mut self) {
        *lock(&self.0.quiet_until) = Some(Instant::now() + DEBOUNCE + QUIET_AFTER_PAUSE);
        self.0.paused.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct WatchService {
    ctx: Arc<Ctx>,
    debouncer: Mutex<Option<Debouncer<RecommendedWatcher>>>,
}

impl WatchService {
    pub fn new(store: Arc<Store>, jobs: Arc<JobRegistry>) -> Self {
        Self {
            ctx: Arc::new(Ctx {
                store,
                jobs,
                sink: Mutex::new(None),
                roots: Mutex::new(Vec::new()),
                paused: AtomicUsize::new(0),
                quiet_until: Mutex::new(None),
                runs: Mutex::new(HashMap::new()),
            }),
            debouncer: Mutex::new(None),
        }
    }

    pub fn create_scan(
        &self,
        scan_id: &str,
        operation_id: &str,
        folder_id: &str,
        include_hidden: bool,
    ) -> fp_store::StoreResult<()> {
        self.ctx
            .create_scan(scan_id, operation_id, folder_id, include_hidden)
    }

    /// Start watching and the daily-rule clock. Until then (tests) nothing
    /// is watched and no rule runs on its own.
    pub fn start(&self, sink: Arc<dyn EventSink>) {
        *lock(&self.ctx.sink) = Some(sink);
        let ctx = self.ctx.clone();
        match new_debouncer(DEBOUNCE, move |res| ctx.on_events(res)) {
            Ok(d) => *lock(&self.debouncer) = Some(d),
            Err(e) => tracing::warn!(error = %e, "folder watching unavailable"),
        }
        self.refresh();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || daily_clock(ctx));
    }

    /// Watch exactly the granted folders (none while `watchFolders` is
    /// off). Call after granting, revoking or changing settings.
    pub fn refresh(&self) {
        let mut guard = lock(&self.debouncer);
        let Some(deb) = guard.as_mut() else { return };
        let store = &self.ctx.store;
        let on = store
            .settings_get(&fp_core::dto::Settings::defaults(""))
            .map(|s| s.watch_folders)
            .unwrap_or(true);
        let wanted: Vec<(String, PathBuf)> = if on {
            store
                .folders_list()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|f| Some((f.id, std::fs::canonicalize(&f.path).ok()?)))
                .collect()
        } else {
            Vec::new()
        };
        let mut roots = lock(&self.ctx.roots);
        for (id, path) in roots.iter() {
            if !wanted.iter().any(|(w, p)| w == id && p == path) {
                if let Err(error) = store.scans_mark_unverified(id) {
                    tracing::warn!(%error, "couldn't mark the scan unverified");
                }
                let _ = deb.watcher().unwatch(path);
            }
        }
        let mut now_watched = Vec::new();
        for (id, path) in wanted {
            let already = roots.iter().any(|(w, p)| *w == id && *p == path);
            if already || deb.watcher().watch(&path, RecursiveMode::Recursive).is_ok() {
                now_watched.push((id, path));
            } else {
                tracing::warn!(folder_id = %id, "folder can't be watched");
            }
        }
        tracing::debug!(folders = now_watched.len(), "watching folders");
        *roots = now_watched;
    }

    /// Ignore changes until the guard drops (and a little after): our own
    /// applies and undos.
    pub fn pause(&self) -> PauseGuard {
        self.ctx.paused.fetch_add(1, Ordering::SeqCst);
        PauseGuard(self.ctx.clone())
    }
}

/// Minutes after local midnight, and today's date.
fn local_now() -> (u32, chrono::NaiveDate) {
    use chrono::Timelike;
    let now = chrono::Local::now();
    (now.hour() * 60 + now.minute(), now.date_naive())
}

/// Rule IDs due now: time reached today and not run yet today. A rule
/// whose time passed while the app was closed runs once at startup.
pub(crate) fn due_daily(
    rules: &[Rule],
    minutes: u32,
    today: chrono::NaiveDate,
    last: &HashMap<String, chrono::NaiveDate>,
) -> HashSet<String> {
    rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match (&r.trigger, &r.id) {
            (RuleTrigger::Daily { time }, Some(id)) => {
                let at = fp_organize::rules::parse_hhmm(time)?;
                (minutes >= at && last.get(id) != Some(&today)).then(|| id.clone())
            }
            _ => None,
        })
        .collect()
}

fn daily_clock(ctx: Arc<Ctx>) {
    let mut last: HashMap<String, chrono::NaiveDate> = HashMap::new();
    loop {
        let (minutes, today) = local_now();
        let rules = ctx.store.rules_list().unwrap_or_default();
        let due = due_daily(&rules, minutes, today, &last);
        if !due.is_empty() {
            for id in &due {
                last.insert(id.clone(), today);
            }
            for f in ctx.store.folders_list().unwrap_or_default() {
                ctx.run_rules(&f.id, TriggerKind::Daily, Some(&due));
            }
        }
        std::thread::sleep(DAILY_TICK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fp_core::dto::{RuleAction, RuleCondition, RuleMatch};

    fn rule(id: &str, trigger: RuleTrigger, enabled: bool) -> Rule {
        Rule {
            id: Some(id.into()),
            name: id.into(),
            enabled,
            match_mode: RuleMatch::All,
            conditions: vec![RuleCondition::Extension {
                values: vec!["pdf".into()],
            }],
            action: RuleAction::Rename {
                pattern: "{n} {name}".into(),
            },
            trigger,
            order: 1,
        }
    }

    #[test]
    fn daily_rules_run_once_a_day_after_their_time() {
        let daily = |t: &str| RuleTrigger::Daily { time: t.into() };
        let rules = vec![
            rule("r-9", daily("09:00"), true),
            rule("r-18", daily("18:00"), true),
            rule("r-off", daily("08:00"), false),
            rule("r-change", RuleTrigger::OnChange, true),
        ];
        let today = chrono::NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let mut last = HashMap::new();
        assert!(due_daily(&rules, 8 * 60 + 59, today, &last).is_empty());
        let due = due_daily(&rules, 9 * 60, today, &last);
        assert_eq!(due, HashSet::from(["r-9".to_string()]));
        last.insert("r-9".to_string(), today);
        assert!(due_daily(&rules, 12 * 60, today, &last).is_empty());
        let late = due_daily(&rules, 23 * 60, today, &last);
        assert_eq!(late, HashSet::from(["r-18".to_string()]));
        let tomorrow = today.succ_opt().unwrap();
        assert_eq!(due_daily(&rules, 9 * 60 + 1, tomorrow, &last).len(), 1);
    }

    #[test]
    fn nested_changes_mark_ancestors_stale_without_extra_triggers() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(root.join("inner")).unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let outer = store.folder_grant(&root, "Outer").unwrap();
        let inner = store.folder_grant(&root.join("inner"), "Inner").unwrap();
        for (scan, f) in [("scan-o", &outer.id), ("scan-i", &inner.id)] {
            store.scan_create(scan, "op", f, false).unwrap();
            store
                .scan_complete(scan, fp_store::scans::ScanCounts::default())
                .unwrap();
        }
        let svc = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));
        let rec = Arc::new(fp_core::events::Recorder::default());
        *lock(&svc.ctx.sink) = Some(rec.clone());
        *lock(&svc.ctx.roots) = vec![
            (outer.id.clone(), root.clone()),
            (inner.id.clone(), root.join("inner")),
        ];
        let ev = |p: PathBuf| {
            notify_debouncer_mini::DebouncedEvent::new(
                p,
                notify_debouncer_mini::DebouncedEventKind::Any,
            )
        };
        svc.ctx.on_events(Ok(vec![
            ev(root.join("inner/a.txt")),
            ev(root.join("inner/b.txt")),
            ev(root.join("inner/a.txt")),
            ev(PathBuf::from("/elsewhere/x")),
        ]));
        let i = store.scan_latest_for(&inner.id).unwrap().unwrap();
        assert!(i.stale);
        assert_eq!(i.changed_since_scan, 2);
        let o = store.scan_latest_for(&outer.id).unwrap().unwrap();
        assert!(o.stale);
        assert_eq!(o.changed_since_scan, 2);
        let sent = rec.all(events::FOLDER_CHANGED);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["folderId"], inner.id.as_str());
        assert_eq!(sent[0]["count"], 2);
        assert_eq!(sent[0]["paths"], serde_json::json!(["a.txt", "b.txt"]));

        // Our own changes are ignored while paused and just after.
        let guard = svc.pause();
        svc.ctx.on_events(Ok(vec![ev(root.join("c.txt"))]));
        drop(guard);
        svc.ctx.on_events(Ok(vec![ev(root.join("d.txt"))]));
        assert_eq!(
            store
                .scan_latest_for(&outer.id)
                .unwrap()
                .unwrap()
                .changed_since_scan,
            2
        );
        assert_eq!(rec.all(events::FOLDER_CHANGED).len(), 1);
    }

    #[test]
    fn scan_creation_propagates_settings_errors_without_creating_a_scan() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("store.db");
        let store = Arc::new(Store::open(&db_path).unwrap());
        let folder = store.folder_grant(dir.path(), "Docs").unwrap();
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute("INSERT INTO settings (key, value) VALUES ('app', '{')", [])
            .unwrap();
        let watcher = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));

        assert!(matches!(
            watcher.create_scan("scan-error", "op-error", &folder.id, false),
            Err(fp_store::StoreError::Json(_))
        ));
        assert!(store.scan_get("scan-error").unwrap().is_none());
        assert!(store.scan_running_for(&folder.id).unwrap().is_none());
    }

    #[test]
    fn unmonitored_scan_is_unverified_in_store_and_completion_event() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("file.txt"), b"data").unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Docs").unwrap();
        let jobs = Arc::new(JobRegistry::default());
        let watcher = WatchService::new(store.clone(), jobs.clone());
        let rec = fp_core::events::Recorder::default();

        // No debouncer is also the state after watcher setup fails.
        let id = super::super::scan::rescan_blocking(&store, &rec, &jobs, &watcher.ctx, &folder.id)
            .unwrap()
            .unwrap();
        let summary = store.scan_summary(&id).unwrap().unwrap();
        assert!(summary.stale);
        assert_eq!(summary.changed_since_scan, 0);
        let event = rec.last(events::SCAN_COMPLETED).unwrap();
        assert_eq!(event["summary"]["stale"], true);
        assert_eq!(event["summary"]["changedSinceScan"], 0);

        // An established watch before scan creation retains normal behavior.
        *lock(&watcher.ctx.roots) = vec![(folder.id.clone(), root)];
        let id = super::super::scan::rescan_blocking(&store, &rec, &jobs, &watcher.ctx, &folder.id)
            .unwrap()
            .unwrap();
        assert!(!store.scan_summary(&id).unwrap().unwrap().stale);
    }

    #[test]
    fn watcher_error_invalidates_running_and_completed_scans() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Docs").unwrap();
        let watcher = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));
        *lock(&watcher.ctx.roots) = vec![(folder.id.clone(), root)];
        watcher
            .create_scan("completed", "op-1", &folder.id, false)
            .unwrap();
        store
            .scan_complete("completed", fp_store::scans::ScanCounts::default())
            .unwrap();
        watcher
            .create_scan("running", "op-2", &folder.id, false)
            .unwrap();

        watcher
            .ctx
            .on_events(Err(notify_debouncer_mini::notify::Error::generic(
                "watch failed",
            )));
        let previous = store.scan_summary("completed").unwrap().unwrap();
        assert!(previous.stale);
        assert_eq!(previous.changed_since_scan, 0);
        assert!(lock(&watcher.ctx.roots).is_empty());
        store
            .scan_complete("running", fp_store::scans::ScanCounts::default())
            .unwrap();
        let running = store.scan_summary("running").unwrap().unwrap();
        assert!(running.stale);
        assert_eq!(running.changed_since_scan, 0);
    }

    #[test]
    fn disabling_watching_invalidates_completed_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Docs").unwrap();
        let watcher = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));
        *lock(&watcher.ctx.roots) = vec![(folder.id.clone(), root)];
        *lock(&watcher.debouncer) = Some(new_debouncer(DEBOUNCE, |_| {}).unwrap());
        watcher
            .create_scan("completed", "op", &folder.id, false)
            .unwrap();
        store
            .scan_complete("completed", fp_store::scans::ScanCounts::default())
            .unwrap();
        store
            .settings_update(
                &fp_core::dto::Settings::defaults("test"),
                fp_core::dto::SettingsPatch {
                    watch_folders: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        // The setting can change before refresh removes the old watch.
        watcher
            .create_scan("during", "op-during", &folder.id, false)
            .unwrap();
        watcher.refresh();
        let summary = store.scan_summary("completed").unwrap().unwrap();
        assert!(summary.stale);
        assert_eq!(summary.changed_since_scan, 0);
        store
            .scan_complete("during", fp_store::scans::ScanCounts::default())
            .unwrap();
        let summary = store.scan_summary("during").unwrap().unwrap();
        assert!(summary.stale);
        assert_eq!(summary.changed_since_scan, 0);
        watcher
            .create_scan("after", "op-after", &folder.id, false)
            .unwrap();
        store
            .scan_complete("after", fp_store::scans::ScanCounts::default())
            .unwrap();
        let summary = store.scan_summary("after").unwrap().unwrap();
        assert!(summary.stale);
        assert_eq!(summary.changed_since_scan, 0);
    }
}

#[cfg(test)]
mod suggest_tests {
    use super::*;
    use fp_core::dto::{RuleAction, RuleCondition, RuleMatch};

    #[test]
    fn triggered_rules_store_suggestions_in_order_and_replace_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.pdf"), b"a").unwrap();
        std::fs::write(root.join("b.txt"), b"b").unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Docs").unwrap();
        let jobs = JobRegistry::default();
        let watcher = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));
        let rec = fp_core::events::Recorder::default();
        let scan =
            super::super::scan::rescan_blocking(&store, &rec, &jobs, &watcher.ctx, &folder.id)
                .unwrap()
                .unwrap();
        let save = |name: &str, exts: &[&str]| {
            store
                .rule_save(&Rule {
                    id: None,
                    name: name.into(),
                    enabled: true,
                    match_mode: RuleMatch::All,
                    conditions: vec![RuleCondition::Extension {
                        values: exts.iter().map(|e| e.to_string()).collect(),
                    }],
                    action: RuleAction::Move {
                        dest_folder_id: folder.id.clone(),
                        destination: vec![name.into()],
                    },
                    trigger: RuleTrigger::OnChange,
                    order: 0,
                })
                .unwrap()
                .unwrap()
        };
        let pdfs = save("Pdfs", &["pdf"]);
        let all = save("All", &["pdf", "txt"]);
        let rules = store.rules_list().unwrap();
        let picked: Vec<&Rule> = rules.iter().collect();
        suggest(&store, &rec, &folder.id, &scan, &rules, &picked);
        let list = store.rule_suggestions_list().unwrap();
        assert_eq!(list.len(), 2);
        let of = |id: &Option<String>| {
            list.iter()
                .find(|s| Some(&s.rule_id) == id.as_ref())
                .unwrap()
                .clone()
        };
        assert_eq!(of(&pdfs.id).action_count, 1);
        assert_eq!(
            of(&all.id).action_count,
            1,
            "a.pdf is left to the earlier rule"
        );
        assert_eq!(rec.all(events::RULE_SUGGESTED).len(), 2);
        let old_plan = of(&all.id).plan_id;

        // Again: the old plan is replaced and expired.
        suggest(&store, &rec, &folder.id, &scan, &rules, &picked[1..]);
        let new_plan = store
            .rule_suggestions_list()
            .unwrap()
            .into_iter()
            .find(|s| Some(&s.rule_id) == all.id.as_ref())
            .unwrap()
            .plan_id;
        assert_ne!(old_plan, new_plan);
        assert!(fp_organize::plan::StoredPlan::load(&store, &old_plan).is_err());

        // Nothing left to do: the suggestion goes away.
        std::fs::remove_file(root.join("b.txt")).unwrap();
        let scan2 =
            super::super::scan::rescan_blocking(&store, &rec, &jobs, &watcher.ctx, &folder.id)
                .unwrap()
                .unwrap();
        suggest(&store, &rec, &folder.id, &scan2, &rules, &picked[1..]);
        assert_eq!(store.rule_suggestions_list().unwrap().len(), 1);
    }
}

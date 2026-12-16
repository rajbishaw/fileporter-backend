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
//! - When the OS reports that it dropped changes (its event buffer
//!   overflowed: FSEvents "must scan subdirs", inotify queue overflow) or
//!   the watcher reports an error, the folder is marked stale and rescanned.
//!   Events are batched here rather than by `notify-debouncer-mini`, which
//!   drops those "rescan needed" events.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use fp_core::dto::{Rule, RuleTrigger};
use fp_core::events::{self, FolderChanged, RuleSuggested, FOLDER_CHANGED_PATHS};
use fp_store::Store;
use notify_debouncer_mini::notify::{self, RecommendedWatcher, RecursiveMode, Watcher};

use crate::events::{emit, EventSink};
use crate::jobs::JobRegistry;

/// Changes closer together than this arrive as one batch.
const DEBOUNCE: Duration = Duration::from_secs(2);
/// A batch is handled after this long even while changes keep coming.
const MAX_BATCH_AGE: Duration = Duration::from_secs(20);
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
    /// The next run rescans even without `onChange` rules (changes lost).
    rescan: bool,
}

/// Raw watcher events gathered over one debounce period.
#[derive(Default)]
struct Batch {
    paths: Vec<PathBuf>,
    /// Folders whose changes the OS couldn't all report.
    lost: Vec<PathBuf>,
    /// Lost changes without a path: every watched folder.
    lost_all: bool,
    errors: Vec<PathBuf>,
    error_all: bool,
}

impl Batch {
    fn add(&mut self, res: notify::Result<notify::Event>) {
        match res {
            Ok(ev) if ev.need_rescan() => {
                tracing::warn!(info = ?ev.info(), "folder watch dropped changes");
                if ev.paths.is_empty() {
                    self.lost_all = true;
                } else {
                    self.lost.extend(ev.paths);
                }
            }
            Ok(ev) => self.paths.extend(ev.paths),
            Err(e) => {
                tracing::warn!(error = %e, "folder watch error; changes may have been missed");
                if e.paths.is_empty() {
                    self.error_all = true;
                } else {
                    self.errors.extend(e.paths);
                }
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.paths.is_empty()
            && self.lost.is_empty()
            && !self.lost_all
            && self.errors.is_empty()
            && !self.error_all
    }
}

/// Collect events until none came for [`DEBOUNCE`] (or the batch is
/// [`MAX_BATCH_AGE`] old), then hand the batch over. Ends with the watcher.
fn batch_events(ctx: Arc<Ctx>, rx: mpsc::Receiver<notify::Result<notify::Event>>) {
    let mut batch = Batch::default();
    let mut started: Option<Instant> = None;
    let mut last = Instant::now();
    loop {
        let next = match started {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(t0) if t0.elapsed() >= MAX_BATCH_AGE => Err(RecvTimeoutError::Timeout),
            Some(t0) => rx.recv_timeout(
                DEBOUNCE
                    .saturating_sub(last.elapsed())
                    .min(MAX_BATCH_AGE.saturating_sub(t0.elapsed())),
            ),
        };
        match next {
            Ok(res) => {
                batch.add(res);
                last = Instant::now();
                started.get_or_insert(last);
            }
            Err(RecvTimeoutError::Timeout) => {
                started = None;
                ctx.on_batch(std::mem::take(&mut batch));
            }
            Err(RecvTimeoutError::Disconnected) => {
                ctx.on_batch(batch);
                return;
            }
        }
    }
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
    fn on_batch(self: &Arc<Self>, mut batch: Batch) {
        if batch.is_empty() {
            return;
        }
        if self.ignoring() {
            batch.paths.clear();
        }
        let mut watched = lock(&self.roots);
        let roots = watched.clone();
        let errors: HashSet<String> = roots
            .iter()
            .filter(|(_, root)| {
                batch.error_all
                    || batch
                        .errors
                        .iter()
                        .any(|path| path.starts_with(root) || root.starts_with(path))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in &errors {
            if let Err(error) = self.store.scans_mark_unverified(id) {
                tracing::warn!(%error, "couldn't mark the scan unverified");
            }
        }
        watched.retain(|(id, _)| !errors.contains(id));
        drop(watched);
        // Longest root first, so a folder granted inside another wins.
        let best = |p: &Path| {
            roots
                .iter()
                .filter(|(_, r)| p.starts_with(r))
                .max_by_key(|(_, r)| r.as_os_str().len())
        };
        let mut lost: HashSet<String> = errors.clone();
        if batch.lost_all {
            lost.extend(roots.iter().map(|(id, _)| id.clone()));
        }
        for p in &batch.lost {
            lost.extend(
                roots
                    .iter()
                    .filter(|(_, r)| p.starts_with(r) || r.starts_with(p))
                    .map(|(id, _)| id.clone()),
            );
        }
        let mut by_folder: HashMap<String, Vec<String>> = HashMap::new();
        let mut ancestors: HashMap<String, Vec<String>> = HashMap::new();
        for p in &batch.paths {
            if let Some((id, root)) = best(p) {
                let relative = rel(root, p);
                if is_temporary(&relative) {
                    continue;
                }
                by_folder.entry(id.clone()).or_default().push(relative);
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
            if lost.contains(&folder_id) {
                continue;
            }
            rels.sort();
            rels.dedup();
            rels.retain(|r| !r.is_empty());
            self.folder_changed(&folder_id, rels, false, false);
        }
        for folder_id in &lost {
            tracing::warn!(folder_id = %folder_id, "not every change was reported: rescanning the folder");
            self.folder_changed(folder_id, Vec::new(), true, errors.contains(folder_id));
        }
        for (folder_id, mut rels) in ancestors {
            if lost.contains(&folder_id) {
                continue;
            }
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

    /// `rescan`: changes were lost, so rescan even without `onChange` rules
    /// (only a folder that has been scanned before).
    fn folder_changed(
        self: &Arc<Self>,
        folder_id: &str,
        rels: Vec<String>,
        rescan: bool,
        unverified: bool,
    ) {
        let count = rels.len().max(1) as u32;
        let marked = if unverified {
            self.store.scans_mark_unverified(folder_id)
        } else {
            self.store.scans_mark_changed(folder_id, count)
        };
        if let Err(e) = marked {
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
        let rescan = rescan
            && self
                .store
                .scan_latest_for(folder_id)
                .is_ok_and(|s| s.is_some());
        if wanted || rescan {
            self.schedule_on_change(folder_id, rescan);
        }
    }

    /// One `onChange` run per folder at a time; changes during a run cause
    /// one more run after it.
    fn schedule_on_change(self: &Arc<Self>, folder_id: &str, rescan: bool) {
        {
            let mut runs = lock(&self.runs);
            let st = runs.entry(folder_id.to_string()).or_default();
            st.rescan |= rescan;
            if st.running {
                st.dirty = true;
                return;
            }
            st.running = true;
        }
        let (ctx, id) = (self.clone(), folder_id.to_string());
        std::thread::spawn(move || loop {
            let started = Instant::now();
            let rescan = std::mem::take(&mut lock(&ctx.runs).entry(id.clone()).or_default().rescan);
            ctx.run_rules(&id, TriggerKind::OnChange, None, rescan);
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
    /// `only` if given). With `rescan`, rescans even if no rule applies.
    /// Blocking.
    fn run_rules(
        &self,
        folder_id: &str,
        kind: TriggerKind,
        only: Option<&HashSet<String>>,
        rescan: bool,
    ) {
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
        if picked.is_empty() && !rescan {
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
        if !picked.is_empty() {
            suggest(&self.store, &*sink, folder_id, &scan_id, &rules, &picked);
        }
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

/// File names that are being written or are system clutter: a browser's
/// partial download, our own temporary copies, editor lock files. Changes to
/// them alone don't count (a download in progress would otherwise mark the
/// folder changed and trigger rescans every few seconds). The finished file
/// appears under its real name, which does count.
const TEMP_SUFFIXES: &[&str] = &[
    ".crdownload",
    ".part",
    ".partial",
    ".download",
    ".tmp",
    ".fporter-part",
    ".fporter-tmp",
];
const TEMP_NAMES: &[&str] = &[".ds_store", "thumbs.db", "desktop.ini"];
const TEMP_PREFIXES: &[&str] = &["~$", ".~lock."];

/// Is this path (relative to its root, `/`-separated) a temporary file or
/// inside one (Safari's `.download` bundles are folders)?
pub(crate) fn is_temporary(rel: &str) -> bool {
    rel.split('/').filter(|c| !c.is_empty()).any(|name| {
        let lower = name.to_lowercase();
        TEMP_NAMES.contains(&lower.as_str())
            || TEMP_SUFFIXES.iter().any(|s| lower.ends_with(s))
            || TEMP_PREFIXES.iter().any(|p| name.starts_with(p))
    })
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
    pub(super) ctx: Arc<Ctx>,
    watcher: Mutex<Option<RecommendedWatcher>>,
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
            watcher: Mutex::new(None),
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
        super::scan::enable_auto_duplicate_check(
            self.ctx.store.clone(),
            self.ctx.jobs.clone(),
            sink.clone(),
        );
        *lock(&self.ctx.sink) = Some(sink);
        let (tx, rx) = mpsc::channel();
        match RecommendedWatcher::new(tx, notify::Config::default()) {
            Ok(w) => {
                let ctx = self.ctx.clone();
                std::thread::Builder::new()
                    .name("folder-watch".into())
                    .spawn(move || batch_events(ctx, rx))
                    .map(|_| *lock(&self.watcher) = Some(w))
                    .unwrap_or_else(|e| tracing::warn!(error = %e, "folder watching unavailable"));
            }
            Err(e) => tracing::warn!(error = %e, "folder watching unavailable"),
        }
        self.refresh();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || daily_clock(ctx));
    }

    /// Watch exactly the granted folders (none while `watchFolders` is
    /// off). Call after granting, revoking or changing settings.
    pub fn refresh(&self) {
        let mut guard = lock(&self.watcher);
        let Some(watcher) = guard.as_mut() else {
            return;
        };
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
                .filter_map(|f| Some((f.id, fp_fs::paths::canonicalize(&f.path).ok()?)))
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
                let _ = watcher.unwatch(path);
            }
        }
        let mut now_watched = Vec::new();
        for (id, path) in wanted {
            let already = roots.iter().any(|(w, p)| *w == id && *p == path);
            if already || watcher.watch(&path, RecursiveMode::Recursive).is_ok() {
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
                ctx.run_rules(&f.id, TriggerKind::Daily, Some(&due), false);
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
    fn temporary_and_partial_files_are_ignored() {
        for p in [
            "video.mp4.crdownload",
            "Big.ISO.PART",
            "a/b/file.partial",
            "song.mp3.download",
            "photo.jpg.download/photo.jpg",
            "x.tmp",
            "sub/copy.fporter-part",
            "copy.fporter-tmp",
            ".DS_Store",
            "pics/Thumbs.db",
            "desktop.ini",
            "~$report.docx",
            "docs/.~lock.sheet.ods#",
        ] {
            assert!(is_temporary(p), "{p} should be ignored");
        }
        for p in [
            "video.mp4",
            "partial notes.txt",
            "Downloads/report.pdf",
            "template.dotx",
            "a~$b.txt",
            "my.download.folder/x.txt",
            "",
        ] {
            assert!(!is_temporary(p), "{p} should count");
        }
    }

    fn paths(paths: Vec<PathBuf>) -> Batch {
        Batch {
            paths,
            ..Batch::default()
        }
    }

    #[test]
    fn dropped_changes_mark_the_folder_stale_and_rescan_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.txt"), b"a").unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Docs").unwrap();
        let other = store
            .folder_grant(&root.join("never-scanned"), "Other")
            .unwrap();
        store
            .scan_create("scan-1", "op", &folder.id, false)
            .unwrap();
        store
            .scan_complete("scan-1", fp_store::scans::ScanCounts::default())
            .unwrap();
        let svc = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));
        let rec = Arc::new(fp_core::events::Recorder::default());
        *lock(&svc.ctx.sink) = Some(rec.clone());
        *lock(&svc.ctx.roots) = vec![
            (folder.id.clone(), root.clone()),
            (other.id.clone(), root.join("never-scanned")),
        ];

        // What FSEvents / inotify send on overflow: no path, "rescan".
        let mut batch = Batch::default();
        batch.add(Ok(
            notify::Event::new(notify::EventKind::Other).set_flag(notify::event::Flag::Rescan)
        ));
        batch.add(Ok(
            notify::Event::new(notify::EventKind::Any).add_path(root.join("b.txt"))
        ));
        assert!(batch.lost_all);
        svc.ctx.on_batch(batch);

        assert!(store.scan_latest_for(&folder.id).unwrap().unwrap().stale);
        let sent = rec.all(events::FOLDER_CHANGED);
        assert_eq!(sent.len(), 2, "both watched folders reported changed");
        // No rules, but the scanned folder is rescanned anyway.
        let deadline = Instant::now() + Duration::from_secs(10);
        let rescanned = loop {
            let latest = store.scan_latest_for(&folder.id).unwrap().unwrap();
            if latest.scan_id != "scan-1" {
                break true;
            }
            if Instant::now() > deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(rescanned, "a new scan replaced the stale one");
        // The never-scanned folder isn't scanned on its own.
        assert!(store.scan_latest_for(&other.id).unwrap().is_none());

        // A watcher error naming a path counts for that folder only.
        let mut batch = Batch::default();
        batch.add(Err(
            notify::Error::generic("overflow").add_path(root.join("x"))
        ));
        assert_eq!(batch.errors, vec![root.join("x")]);
        assert!(!batch.error_all);
    }

    #[test]
    fn nested_changes_mark_ancestors_stale_without_extra_triggers() {
        let dir = tempfile::tempdir().unwrap();
        let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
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
        svc.ctx.on_batch(paths(vec![
            root.join("inner/a.txt"),
            root.join("inner/b.txt"),
            root.join("inner/a.txt"),
            PathBuf::from("/elsewhere/x"),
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

        // A batch of only temporary files (a download in progress) does nothing.
        svc.ctx.on_batch(paths(vec![
            root.join("report.pdf.crdownload"),
            root.join(".DS_Store"),
            root.join("inner/~$budget.xlsx"),
        ]));
        assert_eq!(
            store
                .scan_latest_for(&outer.id)
                .unwrap()
                .unwrap()
                .changed_since_scan,
            2
        );
        assert_eq!(rec.all(events::FOLDER_CHANGED).len(), 1);

        // Our own changes are ignored while paused and just after.
        let guard = svc.pause();
        svc.ctx.on_batch(paths(vec![root.join("c.txt")]));
        drop(guard);
        svc.ctx.on_batch(paths(vec![root.join("d.txt")]));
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

        // No watcher is also the state after watcher setup fails.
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

        let pause = watcher.pause();
        let mut batch = Batch::default();
        batch.add(Err(notify::Error::generic("watch failed")));
        watcher.ctx.on_batch(batch);
        drop(pause);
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
    fn scoped_watch_error_invalidates_nested_roots_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(root.join("inner")).unwrap();
        std::fs::create_dir(root.join("other")).unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let outer = store.folder_grant(&root, "Outer").unwrap();
        let inner = store.folder_grant(&root.join("inner"), "Inner").unwrap();
        let other = store.folder_grant(&root.join("other"), "Other").unwrap();
        let watcher = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));
        *lock(&watcher.ctx.roots) = vec![
            (outer.id.clone(), root.clone()),
            (inner.id.clone(), root.join("inner")),
            (other.id.clone(), root.join("other")),
        ];
        for folder in [&outer, &inner, &other] {
            watcher
                .create_scan(&folder.id, &folder.id, &folder.id, false)
                .unwrap();
            store
                .scan_complete(&folder.id, fp_store::scans::ScanCounts::default())
                .unwrap();
        }

        let mut batch = Batch::default();
        batch.add(Err(
            notify::Error::generic("watch failed").add_path(root.join("inner/file"))
        ));
        watcher.ctx.on_batch(batch);
        for folder in [&outer, &inner] {
            let summary = store.scan_summary(&folder.id).unwrap().unwrap();
            assert!(summary.stale);
            assert_eq!(summary.changed_since_scan, 0);
        }
        assert!(!store.scan_summary(&other.id).unwrap().unwrap().stale);
        assert_eq!(lock(&watcher.ctx.roots).len(), 1);
        assert_eq!(lock(&watcher.ctx.roots)[0].0, other.id);
    }

    #[test]
    fn disabling_watching_invalidates_completed_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = store.folder_grant(&root, "Docs").unwrap();
        let watcher = WatchService::new(store.clone(), Arc::new(JobRegistry::default()));
        *lock(&watcher.ctx.roots) = vec![(folder.id.clone(), root)];
        *lock(&watcher.watcher) =
            Some(RecommendedWatcher::new(|_| {}, notify::Config::default()).unwrap());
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
        let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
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

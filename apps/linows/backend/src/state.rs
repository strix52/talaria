use look_engine::BootstrapScope;
use look_engine::QueryEngine;
use look_engine::QuickFiles;
use look_engine::config::RuntimeConfig;
use look_engine::{FileChanges, FileScope, file_changes};
use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const WATCHER_DEBOUNCE_SECS: u64 = 2;
const WATCHER_POLL_MS: u64 = 500;
/// Minimum gap, in milliseconds, between two watcher-triggered refreshes.
/// Bounds CPU/IO when something (sync client, active downloader, package
/// manager) keeps re-dirtying the index. Explicit user-driven refreshes
/// (window show, force_index_refresh) deliberately bypass this gate.
const WATCHER_REFRESH_COOLDOWN_MS: u64 = 10_000;
/// How long the watcher gathers file paths before it writes them, so a burst
/// (an unzip, a move of many files) lands as one write.
const APPLY_DEBOUNCE_MS: u64 = 300;
/// A burst with more paths than this is walked instead: past this many, one
/// walk costs less than looking at each path. Only paths the walk could list
/// count, so a build churning under `node_modules` or `target` never gets
/// here.
const MAX_APPLIED_PATHS: usize = 256;
/// A summon walks the files again once the last walk is older than this, even
/// with the watcher running. The watch can stop without a word: Windows drops
/// events when a burst overflows its buffer, and notify can end a watch on an
/// error it doesn't report. This walk is the net under all of that.
const FULL_WALK_EVERY_MS: u64 = 10 * 60 * 1000;
/// For [`FULL_WALK_EVERY_MS`] after a burst too big to apply, the likeliest
/// time for a dropped buffer, a summon walks once the last walk is this old.
const WALK_SOON_MS: u64 = 2 * 60 * 1000;
/// How often the watcher checks that its roots are still there: a watched
/// folder that is deleted ends its watch silently.
const ROOT_CHECK_EVERY: Duration = Duration::from_secs(5);

/// Exact filenames that the watcher should ignore - OS metadata droppings
/// that file managers create as a side effect of normal directory access.
/// `.DS_Store` stays: folders copied from a Mac carry one.
const NOISY_NAMES: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

/// Filename prefixes that signal a transient atomic-save artifact: Office
/// lockfile (`~$`), Emacs autosave (`.#`), and the vim `.~` family.
const NOISY_PREFIXES: &[&str] = &["~$", ".~", ".#"];

/// Lowercased filename suffixes that signal transient files: editor swaps,
/// browser partial downloads, generic tmp/lock/bak artifacts.
const NOISY_SUFFIXES: &[&str] = &[
    ".swp",
    ".swo",
    ".swn",
    ".swx",
    ".tmp",
    ".temp",
    ".crdownload",
    ".part",
    ".partial",
    ".download",
    ".lock",
    ".lck",
    ".bak",
    ".cache",
];

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn extra_apps_roots() -> Vec<String> {
    Vec::new()
}

/// Resets the `in_progress` flag on drop, so a panic inside the refresh worker
/// can't leak it as permanently `true` (which would silently disable all
/// further auto-refreshes for the rest of the session).
struct RefreshSlotGuard<'a> {
    flag: &'a AtomicBool,
}

impl Drop for RefreshSlotGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

/// Bundle of `AppState` field addresses shared with the watcher loop and each
/// reindex worker it spawns. Stored as `usize` because raw pointers are not
/// `Send`, and Rust 2021's disjoint closure capture would otherwise see each
/// captured field as the underlying `*const T` regardless of any wrapper impl.
/// `AppState` is owned by the shell and outlives every thread the watcher spawns,
/// so the casts back to references in `unsafe` blocks are valid for the
/// program's lifetime.
#[derive(Clone, Copy)]
struct WatcherStatePtrs {
    change_version: usize,
    cleared_version: usize,
    in_progress: usize,
    pending_full: usize,
    engine_lock: usize,
    last_refresh_at: usize,
    last_files_walk: usize,
    last_big_burst: usize,
    watching: usize,
    generation: usize,
}

pub struct AppState {
    engine: RwLock<QueryEngine>,
    index_change_version: AtomicU64,
    index_cleared_version: AtomicU64,
    index_refresh_in_progress: AtomicBool,
    /// A full refresh asked for while another refresh held the slot. Runs
    /// when that one ends, so a reload is never dropped.
    full_refresh_pending: AtomicBool,
    /// UNIX millis at which the most recent refresh (of any source) completed.
    /// Read by the watcher loop to enforce `WATCHER_REFRESH_COOLDOWN_MS`.
    /// `0` means "no refresh has completed yet" - first run is always allowed.
    last_refresh_completed_unix_ms: AtomicU64,
    /// UNIX millis of the last refresh that walked the files, `0` for none.
    last_files_walk_unix_ms: AtomicU64,
    /// UNIX millis of the last burst too big to apply, `0` for none.
    last_big_burst_unix_ms: AtomicU64,
    /// The watchers are up on every root, so the files stay current between
    /// walks. Off, every summon walks again, as before the watcher applied
    /// events.
    watching: AtomicBool,
    /// Bumped each time the watchers start, so a thread that is winding down
    /// after a config reload can't turn `watching` off under its successor.
    watcher_generation: AtomicU64,
    watcher_control: Mutex<Option<mpsc::Sender<()>>>,
    /// Where plain search may show files from, built from the config on the
    /// first search after a load and kept until the config is read again.
    quick_files: RwLock<Option<Arc<QuickFiles>>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// Opens the index and starts its watchers, so there is one per process.
    pub fn new() -> Self {
        let path = default_db_path();
        let engine = QueryEngine::from_sqlite(&path).unwrap_or_else(|_| QueryEngine::new(vec![]));

        let state = Self {
            engine: RwLock::new(engine),
            index_change_version: AtomicU64::new(0),
            index_cleared_version: AtomicU64::new(0),
            index_refresh_in_progress: AtomicBool::new(false),
            full_refresh_pending: AtomicBool::new(false),
            last_refresh_completed_unix_ms: AtomicU64::new(0),
            last_files_walk_unix_ms: AtomicU64::new(0),
            last_big_burst_unix_ms: AtomicU64::new(0),
            watching: AtomicBool::new(false),
            watcher_generation: AtomicU64::new(0),
            watcher_control: Mutex::new(None),
            quick_files: RwLock::new(None),
        };

        state.start_index_watchers();
        state
    }

    /// Call after `host::install`, so the finished bootstrap can tell the UI.
    pub fn start_bootstrap(&self) {
        self.start_background_bootstrap();
    }

    /// The folders plain search may show files from, read from the config
    /// once and kept until [`forget_quick_files`](Self::forget_quick_files).
    pub fn quick_files(&self) -> Arc<QuickFiles> {
        if let Some(files) = self
            .quick_files
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            return Arc::clone(files);
        }
        let mut guard = self.quick_files.write().unwrap_or_else(|p| p.into_inner());
        Arc::clone(guard.get_or_insert_with(|| {
            Arc::new(QuickFiles::from_config(&RuntimeConfig::load_cached()))
        }))
    }

    /// The config changed: the next search reads the folders again.
    pub fn forget_quick_files(&self) {
        *self.quick_files.write().unwrap_or_else(|p| p.into_inner()) = None;
    }

    pub fn with_engine<T>(&self, f: impl FnOnce(&QueryEngine) -> T) -> T {
        let guard = self
            .engine
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    pub fn with_engine_mut<T>(&self, f: impl FnOnce(&mut QueryEngine) -> T) -> T {
        let mut guard = self
            .engine
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }

    pub fn request_index_refresh(&self) -> bool {
        // A dead connector comes back on the next open.
        crate::connectors::restart_dead();
        if !self.try_acquire_refresh_slot() {
            // Whoever holds the slot runs this after their pass. The second
            // try covers a holder that let go between the first and the flag.
            self.full_refresh_pending.store(true, Ordering::Release);
            if !self.try_acquire_refresh_slot() {
                return false;
            }
            self.full_refresh_pending.store(false, Ordering::Release);
        }
        let dirty_snapshot = self.index_change_version.load(Ordering::Acquire);
        spawn_refresh_worker(
            self.ptrs(),
            BootstrapScope::ALL,
            Some(dirty_snapshot),
            true,
            true,
            "look: index refresh",
        );
        true
    }

    /// The refresh a summon asks for. While the watchers keep files and apps
    /// current, only the declared sources are read again. Everything is, as
    /// before, when a change still waits for a walk, when the watchers are
    /// off, or when the files were last walked [`FULL_WALK_EVERY_MS`] ago.
    pub fn refresh_on_open(&self) -> bool {
        let dirty = self.index_change_version.load(Ordering::Acquire)
            != self.index_cleared_version.load(Ordering::Acquire);
        if dirty
            || !self.watching.load(Ordering::Acquire)
            || walk_due(
                self.last_files_walk_unix_ms.load(Ordering::Acquire),
                self.last_big_burst_unix_ms.load(Ordering::Acquire),
                now_unix_ms(),
            )
        {
            return self.request_index_refresh();
        }
        crate::connectors::restart_dead();
        // A refresh already running reads the sources too.
        if !self.try_acquire_refresh_slot() {
            return false;
        }
        spawn_refresh_worker(
            self.ptrs(),
            BootstrapScope::SOURCES_ONLY,
            None,
            true,
            true,
            "look: open refresh",
        );
        true
    }

    /// Re-reads the declared sources only, for rows a connector pushed.
    /// `false` when another refresh holds the slot, so the caller retries
    /// rather than drops the rows. Dirtiness is left alone: this pass never
    /// looked at apps or files.
    pub fn refresh_sources_now(&self) -> bool {
        if !self.try_acquire_refresh_slot() {
            return false;
        }
        // Inline, so the answer is whether the rows were read, not whether a
        // worker was spawned.
        run_refresh(
            self.ptrs(),
            BootstrapScope::SOURCES_ONLY,
            None,
            true,
            true,
            "look: sources refresh",
        )
    }

    fn start_background_bootstrap(&self) {
        // Holds the slot like any other refresh: a connector can push while
        // this still runs, and its pass must not publish an engine under it.
        if !self.try_acquire_refresh_slot() {
            return;
        }
        let dirty_snapshot = self.index_change_version.load(Ordering::Acquire);
        spawn_refresh_worker(
            self.ptrs(),
            BootstrapScope::ALL,
            Some(dirty_snapshot),
            true,
            true, // the UI re-runs its query on index_ready
            "look: bootstrap",
        );
    }

    fn ptrs(&self) -> WatcherStatePtrs {
        WatcherStatePtrs {
            change_version: &self.index_change_version as *const AtomicU64 as usize,
            cleared_version: &self.index_cleared_version as *const AtomicU64 as usize,
            in_progress: &self.index_refresh_in_progress as *const AtomicBool as usize,
            pending_full: &self.full_refresh_pending as *const AtomicBool as usize,
            engine_lock: &self.engine as *const RwLock<QueryEngine> as usize,
            last_refresh_at: &self.last_refresh_completed_unix_ms as *const AtomicU64 as usize,
            last_files_walk: &self.last_files_walk_unix_ms as *const AtomicU64 as usize,
            last_big_burst: &self.last_big_burst_unix_ms as *const AtomicU64 as usize,
            watching: &self.watching as *const AtomicBool as usize,
            generation: &self.watcher_generation as *const AtomicU64 as usize,
        }
    }

    /// The config was read again: watch its roots now, with its skip rules.
    pub fn restart_watchers(&self) {
        self.start_index_watchers();
    }

    fn start_index_watchers(&self) {
        // The previous watchers stop first; from here only this start's
        // thread may say whether the roots are watched.
        if let Some(stop) = self
            .watcher_control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            let _ = stop.send(());
        }
        let generation = self.watcher_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.watching.store(false, Ordering::Release);
        let config = RuntimeConfig::load_cached();
        if !config.lazy_indexing_enabled {
            return;
        }
        let scope = FileScope::new(&config);

        // Apps roots: small directories holding Start menu shortcuts. Safe to
        // watch recursively - inode budget is tiny.
        let mut apps_roots: Vec<String> = config.app_scan_roots.clone();
        apps_roots.extend(extra_apps_roots());

        // File roots: Documents / Downloads / Desktop and any extras. Watched
        // recursively: on Windows that is one handle per root, however deep.
        // Each path an event names is looked at again and written as the
        // walk would list it, so a download shows up without a walk.
        let mut file_roots: Vec<String> = config.file_scan_roots.clone();
        file_roots.extend(config.file_scan_extra_roots);

        let normalize_roots = |mut v: Vec<String>| -> Vec<String> {
            v.sort();
            v.dedup();
            v.into_iter()
                .filter(|root| !root.trim().is_empty() && Path::new(root).exists())
                .collect()
        };
        let apps_roots = normalize_roots(apps_roots);
        let file_roots = normalize_roots(file_roots);

        if apps_roots.is_empty() && file_roots.is_empty() {
            return;
        }

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        {
            let mut guard = self
                .watcher_control
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(stop_tx);
        }

        let ptrs = self.ptrs();

        // SAFETY: AppState lives for the app's lifetime, so the addresses
        // remain valid for the watcher thread and any reindex worker it spawns.
        thread::spawn(move || {
            let (change_version, in_progress, last_refresh_at, last_big_burst, watching, current) = unsafe {
                (
                    &*(ptrs.change_version as *const AtomicU64),
                    &*(ptrs.in_progress as *const AtomicBool),
                    &*(ptrs.last_refresh_at as *const AtomicU64),
                    &*(ptrs.last_big_burst as *const AtomicU64),
                    &*(ptrs.watching as *const AtomicBool),
                    &*(ptrs.generation as *const AtomicU64),
                )
            };
            // Only the newest start's thread speaks for the watch.
            let set_watching = |on: bool| {
                if current.load(Ordering::Acquire) == generation {
                    watching.store(on, Ordering::Release);
                }
            };

            let (event_tx, event_rx) = mpsc::channel::<notify::Result<Event>>();
            let mut watcher = match RecommendedWatcher::new(
                move |result| {
                    let _ = event_tx.send(result);
                },
                notify::Config::default(),
            ) {
                Ok(w) => w,
                Err(_) => return,
            };

            let mut armed = true;
            for (kind, root) in apps_roots
                .iter()
                .map(|root| ("apps", root))
                .chain(file_roots.iter().map(|root| ("files", root)))
            {
                match watcher.watch(Path::new(root), RecursiveMode::Recursive) {
                    Ok(()) => eprintln!("[watcher] watching {kind}: {root}"),
                    Err(e) => {
                        armed = false;
                        eprintln!("[watcher] failed to watch {kind} {root}: {e}");
                    }
                }
            }
            // A root left unwatched would go stale between walks.
            set_watching(armed);

            let apps_roots_paths: Vec<PathBuf> = apps_roots.iter().map(PathBuf::from).collect();
            let all_roots: Vec<PathBuf> = apps_roots
                .iter()
                .chain(&file_roots)
                .map(PathBuf::from)
                .collect();

            let debounce = Duration::from_secs(WATCHER_DEBOUNCE_SECS);
            let mut last_dirty_at: Option<Instant> = None;
            let mut apps_dirty = false;
            let mut files_dirty = false;
            let mut burst = Burst::default();
            let mut roots_checked_at = Instant::now();
            let mut roots_gone = false;
            let mark_dirty = |label: &str| {
                let v = change_version.fetch_add(1, Ordering::AcqRel);
                eprintln!("[watcher] dirty! v={} {label}", v + 1);
                Instant::now()
            };

            loop {
                if stop_rx.try_recv().is_ok() {
                    break;
                }

                let mut step = BurstStep::Wait;
                match event_rx.recv_timeout(Duration::from_millis(WATCHER_POLL_MS)) {
                    Ok(Ok(event)) => {
                        // Only relevant events update dirty state, but we always
                        // fall through to the debounce check below - otherwise a
                        // steady stream of ignored events (e.g. `Modify(Data)`
                        // during a long save/download) would starve the debounce
                        // timer and leave the index stale until the stream stops.
                        if should_mark_dirty(&event)
                            && event
                                .paths
                                .iter()
                                .any(|path| path_under_any(path, &apps_roots_paths))
                        {
                            apps_dirty = true;
                            last_dirty_at = Some(mark_dirty(&format!(
                                "apps {:?} {:?}",
                                event.kind, event.paths
                            )));
                        }
                        burst.add(file_paths_to_check(&event, &scope), Instant::now());
                    }
                    // A watch broke: walk to catch up, and walk on every
                    // summon from here, as the watch may be gone.
                    Ok(Err(err)) => {
                        eprintln!("[watcher] error: {err}");
                        set_watching(false);
                        apps_dirty = true;
                        step = burst.broke();
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }

                // A deleted root ends its watch without an error.
                if !roots_gone && roots_checked_at.elapsed() >= ROOT_CHECK_EVERY {
                    roots_checked_at = Instant::now();
                    if let Some(gone) = all_roots.iter().find(|root| !root.exists()) {
                        eprintln!("[watcher] root went: {}", gone.display());
                        roots_gone = true;
                        set_watching(false);
                        apps_dirty = true;
                        step = BurstStep::Walk { big: false };
                    }
                }

                // The burst is over: write the paths it named, or walk if it
                // named too many. A refresh holding the slot is waited out.
                if matches!(step, BurstStep::Wait) {
                    step = burst.step(Instant::now(), || {
                        in_progress
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    });
                }
                match step {
                    BurstStep::Wait => {}
                    BurstStep::Walk { big } => {
                        if big {
                            last_big_burst.store(now_unix_ms(), Ordering::Release);
                        }
                        files_dirty = true;
                        last_dirty_at = Some(mark_dirty("files, a walk settles it"));
                    }
                    BurstStep::Apply(paths) => {
                        if apply_file_paths(ptrs, &scope, &paths) {
                            files_dirty = true;
                            last_dirty_at = Some(mark_dirty("files, a folder came in"));
                        }
                    }
                }

                // Debounce expired and something is dirty: spawn a worker so the
                // watcher loop keeps draining the event channel while the
                // (potentially slow) reindex runs. The cooldown gate bounds
                // refresh frequency when a noisy producer (sync client, package
                // manager, active downloader) keeps re-dirtying the index - we
                // still defer the refresh but don't fire it until enough time
                // has passed since the last completion.
                let cooldown_ok = {
                    let last = last_refresh_at.load(Ordering::Acquire);
                    last == 0 || now_unix_ms().saturating_sub(last) >= WATCHER_REFRESH_COOLDOWN_MS
                };
                if let Some(t) = last_dirty_at
                    && t.elapsed() >= debounce
                    && cooldown_ok
                    && (apps_dirty || files_dirty)
                    && in_progress
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    let scope = BootstrapScope {
                        apps: apps_dirty,
                        files: files_dirty,
                        settings: false,
                        sources: false,
                    };
                    last_dirty_at = None;
                    apps_dirty = false;
                    files_dirty = false;
                    let dirty_snapshot = change_version.load(Ordering::Acquire);

                    eprintln!("[watcher] auto-refresh start scope={scope:?}");
                    spawn_refresh_worker(
                        ptrs,
                        scope,
                        Some(dirty_snapshot),
                        true, // outer loop already CAS-acquired in_progress
                        true, // watcher refreshes are async; frontend needs the signal
                        "[watcher] auto-refresh",
                    );
                }
            }
            set_watching(false);
        });
    }

    pub fn force_index_refresh(&self) -> bool {
        // Mark dirty so lazy indexing check passes
        self.index_change_version.fetch_add(1, Ordering::AcqRel);
        self.request_index_refresh()
    }

    fn try_acquire_refresh_slot(&self) -> bool {
        self.index_refresh_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

/// Spawns the background thread that runs a single index refresh and folds the
/// result back into `AppState`. Used by all three callers: the initial
/// bootstrap, the user-triggered window-show refresh, and the watcher's
/// debounced auto-refresh. Each caller passes its own knobs:
///
/// - `scope`: `ALL` for full bootstrap, `APPS_ONLY`/`FILES_ONLY` for scoped.
/// - `dirty_snapshot`: captured by the caller *before* spawning so that
///   events arriving during the refresh keep the cleared_version stale.
///   `None` leaves the dirty state alone.
/// - `holds_slot`: `true` if the caller already CAS-acquired `in_progress` and
///   wants this worker to release it via `RefreshSlotGuard` on drop.
/// - `emit_ready`: `true` for async refreshes that the frontend can't otherwise
///   know about (bootstrap, watcher auto-refresh). `false` for user-initiated
///   refreshes - the frontend already knows it issued the command.
/// - `log_label`: prefix for stdout log lines (kept distinct so grep-by-source
///   still works: `look: …` vs `[watcher] …`).
fn spawn_refresh_worker(
    ptrs: WatcherStatePtrs,
    scope: BootstrapScope,
    dirty_snapshot: Option<u64>,
    holds_slot: bool,
    emit_ready: bool,
    log_label: &'static str,
) {
    thread::spawn(move || {
        run_refresh(
            ptrs,
            scope,
            dirty_snapshot,
            holds_slot,
            emit_ready,
            log_label,
        );
    });
}

/// One refresh, on the calling thread. `true` when the rows were read.
fn run_refresh(
    ptrs: WatcherStatePtrs,
    scope: BootstrapScope,
    dirty_snapshot: Option<u64>,
    holds_slot: bool,
    emit_ready: bool,
    log_label: &'static str,
) -> bool {
    let db_path = default_db_path();
    // SAFETY: `AppState` is owned by the shell and outlives every worker thread,
    // so the addresses smuggled through `WatcherStatePtrs` stay valid.
    let read = {
        let (
            engine_lock,
            change_version,
            cleared_version,
            in_progress,
            last_refresh_at,
            last_files_walk,
        ) = unsafe {
            (
                &*(ptrs.engine_lock as *const RwLock<QueryEngine>),
                &*(ptrs.change_version as *const AtomicU64),
                &*(ptrs.cleared_version as *const AtomicU64),
                &*(ptrs.in_progress as *const AtomicBool),
                &*(ptrs.last_refresh_at as *const AtomicU64),
                &*(ptrs.last_files_walk as *const AtomicU64),
            )
        };
        // RAII slot release. A panic inside the engine/storage layer would
        // otherwise leave `in_progress` stuck `true` and silently disable all
        // further auto-refreshes for the rest of the session.
        let _slot = holds_slot.then(|| RefreshSlotGuard { flag: in_progress });

        let started_at = Instant::now();
        let result = if scope.is_all() {
            QueryEngine::bootstrap_sqlite(&db_path)
        } else {
            QueryEngine::bootstrap_sqlite_scoped(&db_path, scope)
        };
        let read = result.is_ok();
        match result {
            Ok(()) => {
                if let Ok(new_engine) = QueryEngine::from_sqlite(&db_path) {
                    let mut guard = engine_lock
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    *guard = new_engine;
                }
                // Only clear the dirty version if no new events landed during
                // the refresh; otherwise the next loop tick picks them up.
                if let Some(snapshot) = dirty_snapshot
                    && change_version.load(Ordering::Acquire) == snapshot
                {
                    cleared_version.store(snapshot, Ordering::Release);
                }
                if scope.files {
                    last_files_walk.store(now_unix_ms(), Ordering::Release);
                }
                if scope.is_all() {
                    eprintln!(
                        "{log_label} ok elapsed_ms={}",
                        started_at.elapsed().as_millis()
                    );
                } else {
                    eprintln!(
                        "{log_label} ok scope={scope:?} elapsed_ms={}",
                        started_at.elapsed().as_millis()
                    );
                }
                if emit_ready && let Some(host) = crate::host::host() {
                    host.index_ready();
                }
            }
            Err(err) => {
                change_version.fetch_add(1, Ordering::AcqRel);
                eprintln!("{log_label} failed: {err}");
            }
        }
        // The watcher's cooldown is about apps and files; a sources pass
        // must not keep pushing it back.
        if scope.apps || scope.files {
            last_refresh_at.store(now_unix_ms(), Ordering::Release);
        }
        read
    };
    if holds_slot {
        run_pending_full(ptrs);
    }
    read
}

/// Writes what the watcher saw to the store and the engine, in place of a
/// walk. The caller has taken the slot; it is let go here. `true` when a walk
/// is still needed: a folder came in with something inside it, or the store
/// refused the write.
fn apply_file_paths(ptrs: WatcherStatePtrs, scope: &FileScope, paths: &[PathBuf]) -> bool {
    let needs_walk = {
        // SAFETY: as in `run_refresh`.
        let (engine_lock, in_progress) = unsafe {
            (
                &*(ptrs.engine_lock as *const RwLock<QueryEngine>),
                &*(ptrs.in_progress as *const AtomicBool),
            )
        };
        let _slot = RefreshSlotGuard { flag: in_progress };
        let started_at = Instant::now();
        let mut changes = file_changes(scope, paths);
        engine_lock
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .trim_to_walk_cut(&mut changes, scope);
        if changes.is_empty() {
            changes.needs_walk
        } else {
            apply_changes(engine_lock, &changes, started_at)
        }
    };
    run_pending_full(ptrs);
    needs_walk
}

fn apply_changes(
    engine_lock: &RwLock<QueryEngine>,
    changes: &FileChanges,
    started_at: Instant,
) -> bool {
    if let Err(err) = QueryEngine::store_file_changes(default_db_path(), changes) {
        eprintln!("[watcher] apply failed: {err}");
        return true;
    }
    engine_lock
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .apply_file_changes(changes);
    eprintln!(
        "[watcher] applied rows={} gone={} elapsed_ms={}",
        changes.rows.len(),
        changes.gone.len(),
        started_at.elapsed().as_millis()
    );
    if let Some(host) = crate::host::host() {
        host.index_ready();
    }
    changes.needs_walk
}

/// Whether a summon should walk the files again, the last walk having ended
/// at `last_walk` and the last burst too big to apply at `last_big_burst`
/// (`0`: never, for either).
fn walk_due(last_walk: u64, last_big_burst: u64, now: u64) -> bool {
    let since_walk = now.saturating_sub(last_walk);
    let after_big_burst =
        last_big_burst != 0 && now.saturating_sub(last_big_burst) < FULL_WALK_EVERY_MS;
    last_walk == 0
        || since_walk >= FULL_WALK_EVERY_MS
        || (after_big_burst && since_walk >= WALK_SOON_MS)
}

/// What the watcher does with the file paths a burst named. Kept apart from
/// the thread, so the debounce, the wait for the refresh slot, the switch to
/// a walk past [`MAX_APPLIED_PATHS`] and a broken watch can be tested.
#[derive(Default)]
struct Burst {
    paths: Vec<PathBuf>,
    /// The burst named more paths than are worth applying one by one: a walk
    /// settles it, and no more paths are kept until it ends.
    overflowed: bool,
    last_at: Option<Instant>,
}

#[derive(Debug, PartialEq)]
enum BurstStep {
    Wait,
    /// Write these paths' rows; the refresh slot is taken.
    Apply(Vec<PathBuf>),
    /// Walk the files; `big` when the burst outgrew applying.
    Walk {
        big: bool,
    },
}

impl Burst {
    fn add(&mut self, paths: Vec<PathBuf>, now: Instant) {
        if paths.is_empty() {
            return;
        }
        self.last_at = Some(now);
        if self.overflowed {
            return;
        }
        self.paths.extend(paths);
        if self.paths.len() > MAX_APPLIED_PATHS {
            self.paths = Vec::new();
            self.overflowed = true;
        }
    }

    /// Once the burst has been quiet for [`APPLY_DEBOUNCE_MS`]: a walk if it
    /// overflowed, else its paths if `take_slot` gets the refresh slot. A
    /// held slot is waited out with the paths kept.
    fn step(&mut self, now: Instant, take_slot: impl FnOnce() -> bool) -> BurstStep {
        let Some(last_at) = self.last_at else {
            return BurstStep::Wait;
        };
        if now.saturating_duration_since(last_at) < Duration::from_millis(APPLY_DEBOUNCE_MS) {
            return BurstStep::Wait;
        }
        if self.overflowed {
            *self = Self::default();
            return BurstStep::Walk { big: true };
        }
        if !take_slot() {
            return BurstStep::Wait;
        }
        let paths = std::mem::take(&mut self.paths);
        *self = Self::default();
        BurstStep::Apply(paths)
    }

    /// A watch broke: what was gathered may be partial, so a walk catches up.
    fn broke(&mut self) -> BurstStep {
        *self = Self::default();
        BurstStep::Walk { big: false }
    }
}

/// The paths of an event to look at again: only ones the walk could list
/// (under a file root, not hidden, skipped or too deep), so churn the walk
/// passes over never counts. A path that
/// appeared counts unless it is noise (a swap file, a partial download); one
/// that went counts even then, so a row the walk once listed for it goes too.
/// Content and attribute edits change no row.
fn file_paths_to_check(event: &Event, scope: &FileScope) -> Vec<PathBuf> {
    let structural = matches!(
        event.kind,
        EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Any
            | EventKind::Modify(ModifyKind::Name(_))
    );
    if !structural {
        return Vec::new();
    }
    let went = |index: usize| match event.kind {
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => true,
        // From, then to.
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => index == 0,
        _ => false,
    };
    event
        .paths
        .iter()
        .enumerate()
        .filter(|(index, path)| {
            scope.place(path).is_some() && (went(*index) || !is_noisy_path(path))
        })
        .map(|(_, path)| path.clone())
        .collect()
}

/// Runs the full refresh that `request_index_refresh` queued while the slot was
/// taken. Checked by every pass as it lets go of the slot, so the request
/// waits at most one pass.
fn run_pending_full(ptrs: WatcherStatePtrs) {
    let (in_progress, pending, change_version) = unsafe {
        (
            &*(ptrs.in_progress as *const AtomicBool),
            &*(ptrs.pending_full as *const AtomicBool),
            &*(ptrs.change_version as *const AtomicU64),
        )
    };
    if !claim_pending_full(in_progress, pending) {
        return;
    }
    spawn_refresh_worker(
        ptrs,
        BootstrapScope::ALL,
        Some(change_version.load(Ordering::Acquire)),
        true,
        true,
        "look: index refresh",
    );
}

/// Takes the slot for the queued full refresh. `false` when nothing is queued
/// or another pass got the slot first: that one checks again when it ends.
fn claim_pending_full(in_progress: &AtomicBool, pending: &AtomicBool) -> bool {
    if !pending.load(Ordering::Acquire) {
        return false;
    }
    if in_progress
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    pending.store(false, Ordering::Release);
    true
}

pub const ENV_DB_PATH: &str = "TALARIA_DB_PATH";
pub(crate) const DB_FILE: &str = "talaria.db";

pub fn default_db_path() -> PathBuf {
    if let Ok(custom) = env::var(ENV_DB_PATH) {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    crate::startup::data_dir().join(DB_FILE)
}

fn should_mark_dirty(event: &Event) -> bool {
    if event.paths.is_empty() {
        return false;
    }

    let kind_relevant = matches!(
        event.kind,
        EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Any
            | EventKind::Modify(ModifyKind::Name(_))
    );
    if !kind_relevant {
        return false;
    }

    // Suppress events that only touch noisy synthetic files (vim swaps, browser
    // partial downloads, OS metadata droppings, office lockfiles). These can
    // fire dozens of times per second during normal use and force a needless
    // full reindex without changing anything a user would search for.
    if event.paths.iter().all(|p| is_noisy_path(p)) {
        return false;
    }

    true
}

fn is_noisy_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if NOISY_NAMES.contains(&name) {
        return true;
    }
    if NOISY_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    NOISY_SUFFIXES.iter().any(|ext| lower.ends_with(ext))
}

fn path_under_any(path: &Path, roots: &[PathBuf]) -> bool {
    roots
        .iter()
        .any(|root| path == root.as_path() || path.starts_with(root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, EventAttributes, ModifyKind, RemoveKind, RenameMode};

    fn ev(kind: EventKind, paths: &[&str]) -> Event {
        Event {
            kind,
            paths: paths.iter().map(PathBuf::from).collect(),
            attrs: EventAttributes::default(),
        }
    }

    #[test]
    fn should_mark_dirty_accepts_create_and_remove_and_rename() {
        assert!(should_mark_dirty(&ev(
            EventKind::Create(CreateKind::File),
            &["/home/u/Documents/report.pdf"],
        )));
        assert!(should_mark_dirty(&ev(
            EventKind::Remove(RemoveKind::File),
            &["/home/u/Downloads/old.zip"],
        )));
        assert!(should_mark_dirty(&ev(
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            &["C:/ProgramData/Microsoft/Windows/Start Menu/Programs/Firefox.lnk"],
        )));
    }

    #[test]
    fn should_mark_dirty_rejects_data_and_metadata_modifies() {
        // Pure content edits (e.g. saving a text file in place) must not
        // trigger a reindex - only structural changes do.
        assert!(!should_mark_dirty(&ev(
            EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Content)),
            &["/home/u/Documents/report.pdf"],
        )));
        assert!(!should_mark_dirty(&ev(
            EventKind::Modify(ModifyKind::Metadata(
                notify::event::MetadataKind::Permissions
            )),
            &["/home/u/Documents/report.pdf"],
        )));
    }

    #[test]
    fn should_mark_dirty_suppresses_events_whose_paths_are_all_noise() {
        // Vim's swap file create - must not wake the indexer.
        assert!(!should_mark_dirty(&ev(
            EventKind::Create(CreateKind::File),
            &["/home/u/Documents/.notes.txt.swp"],
        )));
        // Browser partial download - only noisy paths in the event.
        assert!(!should_mark_dirty(&ev(
            EventKind::Create(CreateKind::File),
            &["/home/u/Downloads/big.iso.crdownload"],
        )));
    }

    #[test]
    fn should_mark_dirty_passes_through_mixed_noise_and_real_paths() {
        // A rename pair: from a swap file to the real file (atomic save). We
        // want the indexer to run because the real file changed.
        assert!(should_mark_dirty(&ev(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[
                "/home/u/Documents/.notes.txt.swp",
                "/home/u/Documents/notes.txt",
            ],
        )));
    }

    #[test]
    fn should_mark_dirty_requires_at_least_one_path() {
        assert!(!should_mark_dirty(&ev(
            EventKind::Create(CreateKind::File),
            &[],
        )));
    }

    #[test]
    fn is_noisy_path_recognizes_editor_swaps_and_office_locks() {
        for name in [
            ".notes.txt.swp",
            ".notes.txt.swo",
            ".notes.txt.swx",
            "report.tmp",
            "data.temp",
            "movie.mkv.part",
            "iso.crdownload",
            ".#emacs-lockfile",
            "~$report.docx",
            ".DS_Store",
            "Thumbs.db",
            "desktop.ini",
        ] {
            let p = PathBuf::from(format!("/home/u/Documents/{name}"));
            assert!(is_noisy_path(&p), "expected noisy: {name}");
        }
    }

    #[test]
    fn is_noisy_path_does_not_match_real_documents() {
        for name in [
            "report.pdf",
            "thesis.docx",
            "photo.jpg",
            "archive.tar.gz",
            "script.sh",
        ] {
            let p = PathBuf::from(format!("/home/u/Documents/{name}"));
            assert!(!is_noisy_path(&p), "must not flag user file: {name}");
        }
    }

    #[test]
    fn is_noisy_path_is_case_insensitive_on_suffixes() {
        // Some apps use upper-case suffixes; we still want them filtered.
        let p = PathBuf::from("/home/u/Documents/notes.SWP");
        assert!(is_noisy_path(&p));
    }

    #[test]
    fn path_under_any_matches_root_and_descendants() {
        let roots = vec![
            PathBuf::from("/home/u/Documents"),
            PathBuf::from("C:/ProgramData/Microsoft/Windows/Start Menu/Programs"),
        ];
        assert!(path_under_any(
            Path::new("/home/u/Documents/report.pdf"),
            &roots
        ));
        assert!(path_under_any(
            Path::new("C:/ProgramData/Microsoft/Windows/Start Menu/Programs/Firefox.lnk"),
            &roots
        ));
        // The root itself counts as "under" (e.g. an event on the watched dir).
        assert!(path_under_any(Path::new("/home/u/Documents"), &roots));
    }

    #[test]
    fn path_under_any_is_boundary_aware() {
        let roots = vec![PathBuf::from("/home/u/Down")];
        // `/home/u/Downloads` must NOT count as being under `/home/u/Down` -
        // PathBuf::starts_with compares whole components, so this is a property
        // of the helper we explicitly rely on.
        assert!(!path_under_any(
            Path::new("/home/u/Downloads/foo.zip"),
            &roots,
        ));
    }

    #[test]
    fn path_under_any_returns_false_when_no_root_matches() {
        let roots = vec![PathBuf::from("/home/u/Documents")];
        assert!(!path_under_any(Path::new("/tmp/scratch.txt"), &roots));
    }

    fn downloads_scope() -> FileScope {
        FileScope::new(&RuntimeConfig {
            file_scan_roots: vec!["C:/Users/u/Downloads".into()],
            file_scan_extra_roots: Vec::new(),
            file_scan_depth: 3,
            ..Default::default()
        })
    }

    #[test]
    fn file_events_name_the_paths_to_look_at_again() {
        let scope = downloads_scope();
        let paths = |kind: EventKind, paths: &[&str]| -> Vec<String> {
            file_paths_to_check(&ev(kind, paths), &scope)
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect()
        };
        // A download landing, as Windows reports it: the partial file renamed.
        assert_eq!(
            paths(
                EventKind::Modify(ModifyKind::Name(RenameMode::From)),
                &["C:/Users/u/Downloads/a.zip.crdownload"],
            ),
            ["C:/Users/u/Downloads/a.zip.crdownload"],
        );
        assert_eq!(
            paths(
                EventKind::Modify(ModifyKind::Name(RenameMode::To)),
                &["C:/Users/u/Downloads/a.zip"],
            ),
            ["C:/Users/u/Downloads/a.zip"],
        );
        // A partial file appearing changes nothing yet.
        assert!(
            paths(
                EventKind::Create(CreateKind::File),
                &["C:/Users/u/Downloads/b.zip.part"],
            )
            .is_empty()
        );
        assert_eq!(
            paths(
                EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
                &["C:/Users/u/Downloads/c.tmp", "C:/Users/u/Downloads/d.tmp"],
            ),
            ["C:/Users/u/Downloads/c.tmp"],
        );
        // Writes inside a file, and paths outside the roots, name nothing.
        assert!(
            paths(
                EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Content)),
                &["C:/Users/u/Downloads/a.zip"],
            )
            .is_empty()
        );
        assert!(paths(EventKind::Create(CreateKind::File), &["C:/Temp/x.txt"]).is_empty());
        // Nor do the folders the walk skips, or anything below its depth.
        for skipped in [
            "C:/Users/u/Downloads/repo/node_modules/pkg/index.js",
            "C:/Users/u/Downloads/repo/.git/index",
            "C:/Users/u/Downloads/repo/target/debug/app.exe",
            "C:/Users/u/Downloads/a/b/c/too-deep.txt",
        ] {
            assert!(
                paths(EventKind::Remove(RemoveKind::File), &[skipped]).is_empty(),
                "{skipped}"
            );
        }
    }

    /// 300 paths under `repo/node_modules` during a build: none reaches the
    /// burst, so they ask for no walk and no write.
    #[test]
    fn a_build_under_node_modules_asks_for_no_walk_and_no_write() {
        let scope = downloads_scope();
        let start = Instant::now();
        let mut burst = Burst::default();
        for i in 0..300 {
            let event = ev(
                EventKind::Create(CreateKind::File),
                &[&format!("C:/Users/u/Downloads/repo/node_modules/p/f{i}.js")],
            );
            burst.add(file_paths_to_check(&event, &scope), start);
        }
        let later = start + Duration::from_secs(5);
        let mut slot_asked = false;
        let step = burst.step(later, || {
            slot_asked = true;
            true
        });
        assert_eq!(step, BurstStep::Wait);
        assert!(!slot_asked, "nothing to write, so the slot isn't taken");
    }

    #[test]
    fn a_burst_waits_for_quiet_and_the_slot_then_applies_or_walks() {
        let start = Instant::now();
        let quiet = start + Duration::from_millis(APPLY_DEBOUNCE_MS);
        let path = |i: usize| PathBuf::from(format!("C:/Users/u/Downloads/f{i}.txt"));

        let mut burst = Burst::default();
        burst.add(vec![path(0), path(1)], start);
        let too_soon = start + Duration::from_millis(APPLY_DEBOUNCE_MS - 1);
        assert_eq!(burst.step(too_soon, || true), BurstStep::Wait);
        // A refresh holds the slot: the paths wait with it.
        assert_eq!(burst.step(quiet, || false), BurstStep::Wait);
        assert_eq!(
            burst.step(quiet, || true),
            BurstStep::Apply(vec![path(0), path(1)])
        );
        assert_eq!(burst.step(quiet, || true), BurstStep::Wait, "nothing left");

        // Past the cap the burst stops keeping paths and walks once.
        let mut burst = Burst::default();
        for i in 0..=MAX_APPLIED_PATHS {
            burst.add(vec![path(i)], start);
        }
        assert!(burst.overflowed && burst.paths.is_empty());
        burst.add(vec![path(9999)], start);
        assert!(burst.paths.is_empty(), "no more paths are kept");
        assert_eq!(
            burst.step(quiet, || panic!("a walk takes its own slot")),
            BurstStep::Walk { big: true }
        );
        assert_eq!(burst.step(quiet, || true), BurstStep::Wait);

        // A broken watch drops what was gathered and walks.
        let mut burst = Burst::default();
        burst.add(vec![path(0)], start);
        assert_eq!(burst.broke(), BurstStep::Walk { big: false });
        assert_eq!(burst.step(quiet, || true), BurstStep::Wait);
    }

    #[test]
    fn a_summon_walks_again_only_when_the_last_walk_is_old() {
        assert!(walk_due(0, 0, 5), "never walked");
        assert!(!walk_due(1_000, 0, 1_000 + FULL_WALK_EVERY_MS - 1));
        assert!(walk_due(1_000, 0, 1_000 + FULL_WALK_EVERY_MS));
        // After a burst too big to apply, the walk comes round sooner.
        let burst = 1_000;
        let walked = burst + 100;
        assert!(!walk_due(walked, burst, walked + WALK_SOON_MS - 1));
        assert!(walk_due(walked, burst, walked + WALK_SOON_MS));
        let long_after = burst + FULL_WALK_EVERY_MS;
        assert!(!walk_due(long_after, burst, long_after + WALK_SOON_MS));
    }

    #[test]
    fn a_full_refresh_asked_during_another_pass_is_queued_not_dropped() {
        let state = AppState {
            engine: RwLock::new(QueryEngine::new(vec![])),
            index_change_version: AtomicU64::new(0),
            index_cleared_version: AtomicU64::new(0),
            index_refresh_in_progress: AtomicBool::new(true),
            full_refresh_pending: AtomicBool::new(false),
            last_refresh_completed_unix_ms: AtomicU64::new(0),
            last_files_walk_unix_ms: AtomicU64::new(0),
            last_big_burst_unix_ms: AtomicU64::new(0),
            watching: AtomicBool::new(false),
            watcher_generation: AtomicU64::new(0),
            watcher_control: Mutex::new(None),
            quick_files: RwLock::new(None),
        };
        assert!(!state.request_index_refresh());
        assert!(state.full_refresh_pending.load(Ordering::Acquire));
        assert!(state.index_refresh_in_progress.load(Ordering::Acquire));
    }

    #[test]
    fn the_queued_full_refresh_is_claimed_once_the_slot_is_free() {
        let in_progress = AtomicBool::new(true);
        let pending = AtomicBool::new(true);
        // Still held: the holder tries again when it ends.
        assert!(!claim_pending_full(&in_progress, &pending));
        assert!(pending.load(Ordering::Acquire));

        in_progress.store(false, Ordering::Release);
        assert!(claim_pending_full(&in_progress, &pending));
        assert!(in_progress.load(Ordering::Acquire));
        assert!(!pending.load(Ordering::Acquire));

        // Nothing queued leaves the slot alone.
        in_progress.store(false, Ordering::Release);
        assert!(!claim_pending_full(&in_progress, &pending));
        assert!(!in_progress.load(Ordering::Acquire));
    }

    #[test]
    fn refresh_slot_guard_releases_flag_on_drop() {
        let flag = AtomicBool::new(true);
        {
            let _guard = RefreshSlotGuard { flag: &flag };
            assert!(flag.load(Ordering::Acquire));
        }
        // After the guard goes out of scope (or after a panic unwinds through
        // it), the slot must be released so the watcher can fire again.
        assert!(!flag.load(Ordering::Acquire));
    }
}

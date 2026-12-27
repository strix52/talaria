use crate::config::RuntimeConfig;
use crate::index::{FILE_CANDIDATE_ID_PREFIX, FOLDER_CANDIDATE_ID_PREFIX};
use crate::platform::paths::{
    PathPolicy, candidate_id_path_component, compile_ignore_glob, path_is_same_or_child,
};
use crate::search::is_quick_root;
use globset::{GlobSet, GlobSetBuilder};
use ignore::{WalkBuilder, WalkState};
use look_indexing::{Candidate, CandidateKind};
use std::collections::{BinaryHeap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::UNIX_EPOCH;

// One `GlobSet` per path policy: a candidate is normalized once per distinct
// policy and matched against all patterns of that policy in a single pass.
type IgnoredFileMatchers = Vec<(PathPolicy, GlobSet)>;

fn modified_unix_s(metadata: Option<&std::fs::Metadata>) -> Option<i64> {
    metadata?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}

const FOLDER_BUDGET_FACTOR: usize = 4;
const MAX_WALK_THREADS: usize = 4;
/// How many entries one root's walk may look at, as a multiple of what it
/// may keep, before it stops.
const WALK_CEILING_FACTOR: usize = 10;

/// Kind and mtime for one walked entry. On Windows the walker already holds
/// these from the directory listing, so asking it costs no extra call per
/// entry. A link describes itself there and not what it points to, so a
/// symlink or a junction (`Documents\My Music` points at `~\Music`) is
/// followed with `fs::metadata`, as every entry was before.
fn entry_metadata(entry: &ignore::DirEntry) -> Option<std::fs::Metadata> {
    if entry.path_is_symlink() {
        std::fs::metadata(entry.path()).ok()
    } else {
        entry.metadata().ok()
    }
}

pub fn discover_local_files_and_folders(
    config: &RuntimeConfig,
    tx: mpsc::SyncSender<Candidate>,
) -> Vec<String> {
    let mut incomplete_roots = Vec::new();
    let mut roots = config.file_scan_roots.clone();
    roots.extend(config.file_scan_extra_roots.iter().cloned());
    roots.retain(|root| !root.trim().is_empty());
    roots.sort();
    roots.dedup();
    // Desktop and Downloads first: plain search shows files from them, so a
    // big Documents must not use up the limit before they are walked.
    roots.sort_by_key(|root| !is_quick_root(root));

    // Compile the ignore matchers once, not once per root.
    let ignored_file_matchers = build_ignored_matchers(&config.ignored_file_patterns);

    let mut files_left = config.file_scan_limit;
    // Folders don't count toward the file limit; they get their own.
    let mut folders_left = config.file_scan_limit.saturating_mul(FOLDER_BUDGET_FACTOR);
    for root in &roots {
        if files_left == 0 {
            break;
        }
        let kept = walk_files(
            root,
            config,
            &ignored_file_matchers,
            files_left,
            folders_left,
        );
        incomplete_roots.extend(kept.unread_paths);
        files_left -= kept.files.len();
        folders_left -= kept.folders.len();
        for candidate in kept.folders.into_iter().chain(kept.files) {
            if tx.send(candidate).is_err() {
                return incomplete_roots;
            }
        }
    }
    incomplete_roots
}

/// One walked file or folder, ordered shallowest first, then by path.
struct Found {
    depth: usize,
    path: String,
    candidate: Candidate,
}

impl Found {
    fn key(&self) -> (usize, &str) {
        (self.depth, &self.path)
    }
}

impl PartialEq for Found {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Found {}

impl PartialOrd for Found {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Found {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

/// The `limit` shallowest entries seen so far, ties broken by path. The walk
/// runs on several threads in no fixed order, but this set depends only on
/// what is on disk, so the same folder always gives the same index.
struct Shallowest {
    heap: BinaryHeap<Found>,
    limit: usize,
}

impl Shallowest {
    fn new(limit: usize) -> Self {
        Self {
            heap: BinaryHeap::new(),
            limit,
        }
    }

    /// Whether nothing at `depth` or deeper can get in any more.
    fn closed_at(&self, depth: usize) -> bool {
        self.heap.len() >= self.limit && self.heap.peek().is_none_or(|top| top.depth < depth)
    }

    fn offer(&mut self, found: Found) {
        if self.heap.len() < self.limit {
            self.heap.push(found);
        } else if self.heap.peek().is_some_and(|top| found < *top) {
            self.heap.pop();
            self.heap.push(found);
        }
    }

    fn into_sorted(self) -> Vec<Candidate> {
        self.heap
            .into_sorted_vec()
            .into_iter()
            .map(|found| found.candidate)
            .collect()
    }
}

struct Kept {
    unread_paths: Vec<String>,
    files: Vec<Candidate>,
    folders: Vec<Candidate>,
}

/// A [`Shallowest`] the walker threads share. `closed_from` mirrors
/// `closed_at` without the lock, so most entries never take it.
struct Shared {
    set: Mutex<Shallowest>,
    closed_from: AtomicUsize,
}

impl Shared {
    fn new(limit: usize) -> Self {
        let set = Shallowest::new(limit);
        let closed_from = if set.closed_at(0) { 0 } else { usize::MAX };
        Self {
            set: Mutex::new(set),
            closed_from: AtomicUsize::new(closed_from),
        }
    }

    fn closed_at(&self, depth: usize) -> bool {
        depth >= self.closed_from.load(Ordering::Relaxed)
    }

    fn offer(&self, found: Found) {
        let mut set = self
            .set
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if set.closed_at(found.depth) {
            return;
        }
        set.offer(found);
        if let Some(top) = set.heap.peek().filter(|_| set.heap.len() >= set.limit) {
            self.closed_from.store(top.depth + 1, Ordering::Relaxed);
        }
    }

    fn into_sorted(self) -> Vec<Candidate> {
        self.set
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .into_sorted()
    }
}

/// One root's walk: what it keeps, and how far it has looked.
struct RootWalk {
    unread_paths: Mutex<Vec<String>>,
    files: Shared,
    folders: Shared,
    visited: AtomicUsize,
    ceiling: usize,
}

/// Up to four walker threads: most of the walk is waiting on the disk, and
/// indexing runs beside the launcher, so it shouldn't take every core.
fn walk_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(MAX_WALK_THREADS)
}

fn walk_files(
    path: &str,
    config: &RuntimeConfig,
    ignored_file_matchers: &IgnoredFileMatchers,
    files_left: usize,
    folders_left: usize,
) -> Kept {
    if should_exclude_path(path, &config.file_exclude_paths) {
        return Kept {
            unread_paths: Vec::new(),
            files: Vec::new(),
            folders: Vec::new(),
        };
    }

    if !Path::new(path).is_dir() {
        return Kept {
            unread_paths: vec![path.to_owned()],
            files: Vec::new(),
            folders: Vec::new(),
        };
    }

    let mut walker = WalkBuilder::new(path);
    let root_path = path.to_string();
    let exclude_paths = config.file_exclude_paths.clone();
    let skip_dir_names = config.skip_dir_names.clone();
    walker
        .hidden(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .parents(false)
        .max_depth(Some(config.file_scan_depth))
        .threads(walk_threads())
        .filter_entry(move |entry| {
            let path_buf = entry.path();
            let Some(path_str) = path_buf.to_str() else {
                return false;
            };

            if path_str == root_path {
                return true;
            }

            if should_exclude_path(path_str, &exclude_paths) {
                return false;
            }

            let Some(name) = path_buf.file_name().and_then(|value| value.to_str()) else {
                return false;
            };

            if name.starts_with('.') {
                return false;
            }

            // Name-based skip applies to anything (dir, file, junction).
            // walkdir's `file_type` doesn't follow Windows reparse points, so
            // gating on `is_dir()` here lets `Documents\My Music` (a junction
            // to `~\Music`) leak through and become a duplicate folder result.
            if should_skip_dir(name, &skip_dir_names) {
                return false;
            }

            true
        });

    let walk = RootWalk {
        unread_paths: Mutex::new(Vec::new()),
        files: Shared::new(files_left),
        folders: Shared::new(folders_left),
        visited: AtomicUsize::new(0),
        ceiling: files_left
            .saturating_add(folders_left)
            .saturating_mul(WALK_CEILING_FACTOR),
    };
    walker.build_parallel().run(|| {
        Box::new(|entry| match entry {
            Ok(entry) => visit_entry(&entry, path, ignored_file_matchers, &walk),
            Err(err) => {
                let failed_path = walk_error_path(&err).and_then(Path::to_str).unwrap_or(path);
                walk.unread_paths
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .push(failed_path.to_owned());
                WalkState::Continue
            }
        })
    });

    Kept {
        unread_paths: walk
            .unread_paths
            .into_inner()
            .unwrap_or_else(|err| err.into_inner()),
        files: walk.files.into_sorted(),
        folders: walk.folders.into_sorted(),
    }
}

fn walk_error_path(err: &ignore::Error) -> Option<&Path> {
    match err {
        ignore::Error::WithPath { path, .. } => Some(path),
        ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
            walk_error_path(err)
        }
        ignore::Error::Loop { child, .. } => Some(child),
        _ => None,
    }
}

fn visit_entry(
    entry: &ignore::DirEntry,
    root: &str,
    ignored_file_matchers: &IgnoredFileMatchers,
    walk: &RootWalk,
) -> WalkState {
    // A hard stop for a root far bigger than the limits, so one huge folder
    // can't hold up indexing. Only past it does thread timing pick the set.
    if walk.visited.fetch_add(1, Ordering::Relaxed) >= walk.ceiling {
        return WalkState::Quit;
    }

    let path_buf = entry.path();
    let Some(path_str) = path_buf.to_str() else {
        return WalkState::Continue;
    };
    if path_str == root {
        return WalkState::Continue;
    }
    let depth = entry.depth();

    // Once everything kept is shallower than `depth`, nothing at that depth
    // or below can get in: such an entry is skipped, and a folder isn't
    // listed.
    let closed = |depth: usize| walk.files.closed_at(depth) && walk.folders.closed_at(depth);
    if closed(depth) {
        return WalkState::Skip;
    }

    let Some(name) = path_buf.file_name().and_then(|s| s.to_str()) else {
        return WalkState::Continue;
    };

    let Some(metadata) = entry_metadata(entry) else {
        return WalkState::Continue;
    };
    let modified_at = modified_unix_s(Some(&metadata));

    let found = |is_dir: bool| Found {
        depth,
        path: path_str.to_string(),
        candidate: walker_row(path_str, name, is_dir, modified_at),
    };

    if metadata.is_dir() {
        if !walk.folders.closed_at(depth) {
            walk.folders.offer(found(true));
        }
        if closed(depth + 1) {
            return WalkState::Skip;
        }
        return WalkState::Continue;
    }

    if metadata.is_file() {
        // Normalize the candidate with the same policy used for the
        // pattern. Without this, a Windows pattern like `C:\tmp\*.log`
        // becomes lowercase `c:/...`, while walker output like
        // `C:/tmp/debug.log` can keep its original case and miss the glob.
        if ignored_file_matchers
            .iter()
            .any(|(policy, glob_set)| glob_set.is_match(&*policy.normalize_for_matching(path_str)))
        {
            return WalkState::Continue;
        }

        if !walk.files.closed_at(depth) {
            walk.files.offer(found(false));
        }
    }
    WalkState::Continue
}

/// The row the walk makes for one entry. The watcher builds its rows here
/// too, so a file it adds is the same row a later walk finds.
fn walker_row(path: &str, name: &str, is_dir: bool, modified_at: Option<i64>) -> Candidate {
    let (kind, prefix) = if is_dir {
        (CandidateKind::Folder, FOLDER_CANDIDATE_ID_PREFIX)
    } else {
        (CandidateKind::File, FILE_CANDIDATE_ID_PREFIX)
    };
    let key = format!("{prefix}{}", candidate_id_path_component(path));
    let mut candidate = Candidate::new(&key, kind.clone(), name, path);
    candidate.subtitle = Some(kind.as_str().into());
    candidate.fs_modified_at_unix_s = modified_at;
    candidate
}

/// What some changed paths come to, as the walk would see them now.
#[derive(Debug, Default)]
pub struct FileChanges {
    /// A row for each path that is there and that the walk would list.
    pub rows: Vec<Candidate>,
    /// Paths to forget along with every row under them: a path the walk
    /// could list that is no longer there.
    pub gone: Vec<String>,
    /// A folder came in with something inside it. Its row is in `rows`, but
    /// only a walk lists what it holds.
    pub needs_walk: bool,
}

impl FileChanges {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.gone.is_empty()
    }
}

/// Where the walk looks and what it passes over, read once from the config,
/// so the watcher can drop a path the walk would never list before it counts
/// it: a build writing thousands of files under `node_modules` or `.git`
/// must not ask for a walk or a write.
pub struct FileScope {
    /// The deepest root first, where roots nest: (raw root, canonical path).
    roots: Vec<(String, String)>,
    excluded: Vec<String>,
    skipped: Vec<String>,
    depth: usize,
    ignored: IgnoredFileMatchers,
    /// What the walk keeps at most: files, and folders on their own budget.
    pub file_limit: usize,
    pub folder_limit: usize,
}

impl FileScope {
    pub fn new(config: &RuntimeConfig) -> Self {
        let mut roots: Vec<(String, String)> = config
            .file_scan_roots
            .iter()
            .chain(&config.file_scan_extra_roots)
            .filter(|root| !root.trim().is_empty())
            .map(|root| (root.clone(), candidate_id_path_component(root)))
            .collect();
        roots.sort_by(|(_, a), (_, b)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        roots.dedup_by(|(_, a), (_, b)| a == b);
        Self {
            roots,
            excluded: config.file_exclude_paths.clone(),
            skipped: config.skip_dir_names.clone(),
            depth: config.file_scan_depth,
            ignored: build_ignored_matchers(&config.ignored_file_patterns),
            file_limit: config.file_scan_limit,
            folder_limit: config.file_scan_limit.saturating_mul(FOLDER_BUDGET_FACTOR),
        }
    }

    /// Which root `path` is under (its place in the deepest-first list) and
    /// how deep below it, when the walk could list it: under a root and not
    /// the root itself, no hidden or skipped name on the way, no deeper than
    /// the scan depth, not excluded. Says nothing about whether it is there.
    pub fn place(&self, path: &Path) -> Option<(usize, usize)> {
        let path_str = path.to_str()?;
        let normalized_path = candidate_id_path_component(path_str);
        let (root_index, root, below) =
            self.roots
                .iter()
                .enumerate()
                .find_map(|(index, (root, norm_root))| {
                    let below = if norm_root == "/" {
                        normalized_path.strip_prefix('/')?
                    } else {
                        normalized_path
                            .strip_prefix(norm_root.as_str())?
                            .strip_prefix('/')?
                    };
                    Some((index, root, below))
                })?;
        let mut depth = 0usize;
        for name in below.split('/').filter(|part| !part.is_empty()) {
            if name.starts_with('.') || should_skip_dir(name, &self.skipped) {
                return None;
            }
            depth += 1;
        }
        (depth > 0
            && depth <= self.depth
            && !should_exclude_path(root, &self.excluded)
            && !should_exclude_path(path_str, &self.excluded))
        .then_some((root_index, depth))
    }

    fn ignores(&self, path: &str) -> bool {
        self.ignored
            .iter()
            .any(|(policy, glob_set)| glob_set.is_match(&*policy.normalize_for_matching(path)))
    }
}

/// What some changed paths come to: a row for each that is there now and
/// that the walk would list, by the walk's own rules, and each path that went
/// to forget. A path the walk could never list (outside every root, hidden,
/// skipped, too deep, excluded, an ignored file) is left out: it has no row
/// to add or drop. Each path is looked at as it is now, so the kind of event
/// doesn't matter. The limits are not counted here; see
/// [`crate::QueryEngine::trim_to_walk_cut`].
pub fn file_changes(scope: &FileScope, paths: &[PathBuf]) -> FileChanges {
    let mut changes = FileChanges::default();
    let mut seen = HashSet::new();
    for path in paths {
        let (Some(path_str), Some((_, depth))) = (path.to_str(), scope.place(path)) else {
            continue;
        };
        if !seen.insert(candidate_id_path_component(path_str)) {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => {
                changes.rows.push(walker_row(
                    path_str,
                    name,
                    true,
                    modified_unix_s(Some(&metadata)),
                ));
                let has_inside = depth < scope.depth
                    && std::fs::read_dir(path).map_or(true, |mut inside| inside.next().is_some());
                changes.needs_walk |= has_inside;
            }
            Ok(metadata) if metadata.is_file() => {
                if !scope.ignores(path_str) {
                    changes.rows.push(walker_row(
                        path_str,
                        name,
                        false,
                        modified_unix_s(Some(&metadata)),
                    ));
                }
            }
            // A link to nowhere, or something neither file nor folder: the
            // walk lists neither, so a row it once had for the path goes.
            Ok(_) => changes.gone.push(path_str.to_string()),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                changes.gone.push(path_str.to_string());
            }
            Err(_) => changes.needs_walk = true,
        }
    }
    changes
}

fn build_ignored_matchers(patterns: &[String]) -> IgnoredFileMatchers {
    let mut groups: Vec<(PathPolicy, GlobSetBuilder)> = Vec::new();
    for (policy, glob) in patterns
        .iter()
        .filter_map(|pattern| compile_ignore_glob(pattern))
    {
        match groups.iter_mut().find(|(existing, _)| *existing == policy) {
            Some((_, builder)) => {
                builder.add(glob);
            }
            None => {
                let mut builder = GlobSetBuilder::new();
                builder.add(glob);
                groups.push((policy, builder));
            }
        }
    }
    groups
        .into_iter()
        .filter_map(|(policy, builder)| builder.build().ok().map(|set| (policy, set)))
        .collect()
}

fn should_skip_dir(name: &str, skip_dir_names: &[String]) -> bool {
    let lower = name.to_lowercase();
    skip_dir_names.iter().any(|entry| entry == &lower)
}

fn should_exclude_path(path: &str, file_exclude_paths: &[String]) -> bool {
    file_exclude_paths.iter().any(|entry| {
        let normalized_exclude = entry.trim();
        if normalized_exclude.is_empty() {
            return false;
        }
        path_is_same_or_child(path, normalized_exclude)
    })
}

#[cfg(test)]
mod tests {
    use super::{
        FOLDER_BUDGET_FACTOR, FileScope, discover_local_files_and_folders, file_changes,
        should_exclude_path, walk_error_path,
    };
    use crate::config::RuntimeConfig;
    use crate::platform::paths::compile_ignore_matcher;
    use look_indexing::{Candidate, CandidateKind};
    use std::sync::mpsc;

    fn temp_path(prefix: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "look-files-test-{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system time should be after epoch")
                .as_nanos()
        ))
    }

    fn windows_style_ignored_pattern_matches(pattern: &str, path: &str) -> bool {
        let Some((policy, matcher)) = compile_ignore_matcher(pattern) else {
            return false;
        };
        let normalized_path = policy.normalize_for_matching(path);
        matcher.is_match(&*normalized_path)
    }

    #[test]
    fn a_missing_root_is_reported_as_incomplete() {
        let dir = temp_path("missing-root");
        std::fs::create_dir_all(&dir).expect("create test directory");
        let root = dir.join("missing").to_string_lossy().into_owned();
        let excluded_missing = dir.join("excluded-missing").to_string_lossy().into_owned();
        let config = RuntimeConfig {
            file_scan_roots: vec![root.clone(), "   ".to_string()],
            file_scan_extra_roots: vec![excluded_missing.clone()],
            file_exclude_paths: vec![excluded_missing],
            ..Default::default()
        };
        let (tx, _rx) = std::sync::mpsc::sync_channel(1);
        assert_eq!(discover_local_files_and_folders(&config, tx), [root]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn file_scope_and_changes_match_case_and_separator_variants() {
        let root = temp_path("case-dedup");
        std::fs::create_dir_all(&root).expect("create test directory");
        let file = root.join("Notes.md");
        std::fs::write(&file, "hello").expect("write file");
        let root_str = root.to_string_lossy().into_owned();
        let scope = FileScope::new(&RuntimeConfig {
            file_scan_roots: vec![root_str.clone()],
            file_scan_extra_roots: vec![root_str.replace('\\', "/").to_lowercase()],
            file_scan_depth: 3,
            ..Default::default()
        });

        let slash_variant = std::path::PathBuf::from(file.to_string_lossy().replace('\\', "/"));
        let lower_variant =
            std::path::PathBuf::from(slash_variant.to_string_lossy().to_lowercase());
        assert_eq!(scope.place(&file), Some((0, 1)));
        assert_eq!(scope.place(&slash_variant), Some((0, 1)));
        assert_eq!(scope.place(&lower_variant), Some((0, 1)));
        assert_eq!(
            scope.place(&std::path::PathBuf::from(format!("{root_str}2/a.txt"))),
            None
        );

        let changes = file_changes(&scope, &[file, slash_variant, lower_variant]);
        assert_eq!(changes.rows.len(), 1);
        assert!(changes.gone.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn excludes_nested_paths_and_exact_matches() {
        let excludes = vec!["/Users/demo/Downloads/tmp".to_string()];
        assert!(should_exclude_path("/Users/demo/Downloads/tmp", &excludes));
        assert!(should_exclude_path(
            "/Users/demo/Downloads/tmp/cache/file.txt",
            &excludes
        ));
    }

    #[test]
    fn does_not_exclude_unrelated_paths() {
        let excludes = vec!["/Users/demo/Downloads/tmp".to_string()];
        assert!(!should_exclude_path(
            "/Users/demo/Downloads/template",
            &excludes
        ));
        assert!(!should_exclude_path(
            "/Users/demo/Documents/report.md",
            &excludes
        ));
    }

    #[test]
    fn handles_trailing_slashes_and_blank_entries() {
        let excludes = vec!["/Users/demo/Downloads/tmp/".to_string(), " ".to_string()];
        assert!(should_exclude_path("/Users/demo/Downloads/tmp", &excludes));
        assert!(should_exclude_path(
            "/Users/demo/Downloads/tmp/cache/a.txt",
            &excludes
        ));
    }

    #[test]
    fn path_prefix_is_boundary_aware() {
        let excludes = vec!["/Users/demo/Down".to_string()];
        assert!(!should_exclude_path("/Users/demo/Downloads", &excludes));
    }

    #[test]
    fn exclude_path_matching_supports_windows_style_separators() {
        let excludes = vec!["C:\\Users\\demo\\Downloads".to_string()];
        assert!(should_exclude_path(
            "C:/Users/demo/Downloads/cache/a.txt",
            &excludes
        ));
    }

    #[test]
    fn ignored_patterns_skip_matching_files_but_keep_other_entries() {
        let root = temp_path("ignored-patterns");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).expect("should create test directories");
        std::fs::write(root.join("debug.log"), "log").expect("should write log file");
        std::fs::write(root.join("notes.md"), "notes").expect("should write notes file");
        std::fs::write(nested.join("state.db-wal"), "wal").expect("should write wal file");

        let config = RuntimeConfig {
            file_scan_roots: vec![root.to_string_lossy().into_owned()],
            file_scan_depth: 4,
            file_scan_limit: 100,
            ignored_file_patterns: vec![
                root.join("*.log").to_string_lossy().into_owned(),
                root.join("**")
                    .join("*.db-wal")
                    .to_string_lossy()
                    .into_owned(),
            ],
            ..Default::default()
        };

        let (tx, rx) = mpsc::sync_channel(128);
        discover_local_files_and_folders(&config, tx);
        let candidates = rx.try_iter().collect::<Vec<_>>();

        assert!(candidates.iter().any(|candidate| {
            candidate.kind == CandidateKind::File && candidate.title.as_ref() == "notes.md"
        }));
        assert!(candidates.iter().any(|candidate| {
            candidate.kind == CandidateKind::Folder && candidate.title.as_ref() == "nested"
        }));
        assert!(
            !candidates
                .iter()
                .any(|candidate| candidate.title.as_ref() == "debug.log")
        );
        assert!(
            !candidates
                .iter()
                .any(|candidate| candidate.title.as_ref() == "state.db-wal")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn discover_in(root: &std::path::Path, file_scan_limit: usize) -> Vec<Candidate> {
        let config = RuntimeConfig {
            file_scan_roots: vec![root.to_string_lossy().into_owned()],
            file_scan_depth: 4,
            file_scan_limit,
            ..Default::default()
        };
        let (tx, rx) = mpsc::sync_channel(1024);
        discover_local_files_and_folders(&config, tx);
        rx.try_iter().collect()
    }

    #[test]
    fn a_changed_path_becomes_the_row_the_walk_makes() {
        let root = temp_path("file-changes");
        std::fs::create_dir_all(root.join("full")).expect("should create folder");
        std::fs::create_dir_all(root.join("empty")).expect("should create folder");
        std::fs::create_dir_all(root.join("a/b/c/d")).expect("should create deep folders");
        std::fs::write(root.join("notes.md"), "notes").expect("should write file");
        std::fs::write(root.join("full/inside.txt"), "x").expect("should write file");
        std::fs::write(root.join(".hidden"), "x").expect("should write file");
        std::fs::write(root.join("debug.log"), "x").expect("should write file");
        std::fs::write(root.join("a/b/c/d/deep.txt"), "x").expect("should write file");
        let config = RuntimeConfig {
            file_scan_roots: vec![root.to_string_lossy().into_owned()],
            file_scan_depth: 4,
            file_scan_limit: 100,
            ignored_file_patterns: vec![root.join("*.log").to_string_lossy().into_owned()],
            ..Default::default()
        };
        let walked = discover_in(&root, 100);
        let walked_row = |name: &str| {
            walked
                .iter()
                .find(|row| row.title.as_ref() == name)
                .cloned()
                .expect("the walk lists it")
        };

        let scope = FileScope::new(&config);
        let changes = file_changes(
            &scope,
            &[
                root.join("notes.md"),
                root.join("empty"),
                root.join("notes.md"),
                root.join(".hidden"),
                root.join("debug.log"),
                root.join("a/b/c/d/deep.txt"),
                root.join("missing.txt"),
                std::path::PathBuf::from("/somewhere/else.txt"),
            ],
        );
        // Candidate has no PartialEq; its Debug shows every field.
        let same = |rows: &[Candidate]| format!("{rows:?}");
        assert_eq!(
            same(&changes.rows),
            same(&[walked_row("notes.md"), walked_row("empty")])
        );
        let gone = |name: &str| root.join(name).to_string_lossy().into_owned();
        // Hidden, ignored and too deep were never listed: nothing to drop.
        assert_eq!(changes.gone, vec![gone("missing.txt")]);
        assert!(!changes.needs_walk, "an empty folder lists nothing more");

        let full = file_changes(&scope, &[root.join("full")]);
        assert_eq!(same(&full.rows), same(&[walked_row("full")]));
        assert!(full.needs_walk, "only a walk lists what a folder holds");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A build churning under `node_modules`, `.git` or `target`, or below
    /// the scan depth, is nothing the walk lists: no row, no drop, no walk.
    #[test]
    fn paths_the_walk_skips_come_to_nothing() {
        let root = temp_path("skipped-churn");
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("node_modules/pkg")).expect("should create folders");
        let config = RuntimeConfig {
            file_scan_roots: vec![root.to_string_lossy().into_owned()],
            file_scan_depth: 3,
            file_scan_limit: 100,
            skip_dir_names: vec!["node_modules".into(), "target".into()],
            ..Default::default()
        };
        let scope = FileScope::new(&config);
        let mut paths: Vec<std::path::PathBuf> = (0..300)
            .map(|i| repo.join("node_modules/pkg").join(format!("f{i}.js")))
            .collect();
        for path in &paths {
            std::fs::write(path, "x").expect("should write file");
        }
        paths.push(repo.join(".git/index"));
        paths.push(repo.join("target/debug/app.exe"));
        paths.push(repo.join("a/b/c/too-deep.txt"));
        assert!(paths.iter().all(|path| scope.place(path).is_none()));
        let changes = file_changes(&scope, &paths);
        assert!(changes.is_empty(), "{changes:?}");
        assert!(!changes.needs_walk);
        assert_eq!(scope.place(&repo.join("notes.md")), Some((0, 2)));
        assert_eq!(scope.place(&root), None, "the root itself has no row");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn walked_entries_carry_their_kind_and_modified_time() {
        let root = temp_path("kinds");
        std::fs::create_dir_all(root.join("Projects")).expect("should create test directories");
        std::fs::write(root.join("Projects").join("plan.txt"), "plan").expect("should write file");

        let candidates = discover_in(&root, 100);
        let kind_of = |title: &str| {
            let found = candidates
                .iter()
                .find(|candidate| candidate.title.as_ref() == title)
                .unwrap_or_else(|| panic!("{title} was not listed: {candidates:?}"));
            assert!(
                found.fs_modified_at_unix_s.is_some(),
                "{title} has no mtime"
            );
            found.kind.clone()
        };
        assert_eq!(kind_of("Projects"), CandidateKind::Folder);
        assert_eq!(kind_of("plan.txt"), CandidateKind::File);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_file_and_folder_limits_hold_across_walker_threads() {
        let root = temp_path("budget");
        for folder in 0..8 {
            let dir = root.join(format!("folder{folder}"));
            std::fs::create_dir_all(&dir).expect("should create test directories");
            for file in 0..10 {
                std::fs::write(dir.join(format!("file{file}.txt")), "x")
                    .expect("should write file");
            }
        }

        let candidates = discover_in(&root, 5);
        let count = |kind: CandidateKind| {
            candidates
                .iter()
                .filter(|candidate| candidate.kind == kind)
                .count()
        };
        assert_eq!(count(CandidateKind::File), 5);
        assert!(count(CandidateKind::Folder) <= 5 * FOLDER_BUDGET_FACTOR);

        let everything = discover_in(&root, 1_000);
        assert_eq!(
            everything
                .iter()
                .filter(|candidate| candidate.kind == CandidateKind::File)
                .count(),
            80
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_over_limit_folder_gives_the_same_shallowest_files_every_time() {
        let root = temp_path("same-set");
        std::fs::create_dir_all(&root).expect("should create the root");
        for file in 0..6 {
            std::fs::write(root.join(format!("top{file}.txt")), "x").expect("should write file");
        }
        for folder in 0..6 {
            let dir = root.join(format!("f{folder}")).join("deeper");
            std::fs::create_dir_all(&dir).expect("should create test directories");
            for file in 0..20 {
                std::fs::write(dir.join(format!("n{file}.txt")), "x").expect("should write file");
                std::fs::write(dir.parent().unwrap().join(format!("m{file}.txt")), "x")
                    .expect("should write file");
            }
        }

        let files = |candidates: Vec<Candidate>| {
            candidates
                .into_iter()
                .filter(|candidate| candidate.kind == CandidateKind::File)
                .map(|candidate| candidate.path.to_string())
                .collect::<Vec<_>>()
        };
        let first = files(discover_in(&root, 10));
        for _ in 0..5 {
            assert_eq!(files(discover_in(&root, 10)), first);
        }
        assert_eq!(first.len(), 10);
        // The six at the top, then the first four one level down by path.
        let top = first.iter().filter(|path| path.contains("top")).count();
        assert_eq!(top, 6, "{first:?}");
        let mut deeper: Vec<String> = first
            .iter()
            .filter(|path| !path.contains("top"))
            .cloned()
            .collect();
        deeper.sort();
        let mut expected: Vec<String> = ["m0", "m1", "m10", "m11"]
            .iter()
            .map(|name| {
                root.join("f0")
                    .join(format!("{name}.txt"))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        expected.sort();
        assert_eq!(deeper, expected);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn desktop_and_downloads_are_walked_before_documents() {
        let home = temp_path("quick-first");
        let documents = home.join("Documents");
        let downloads = home.join("Downloads");
        std::fs::create_dir_all(&documents).expect("should create Documents");
        std::fs::create_dir_all(&downloads).expect("should create Downloads");
        for file in 0..20 {
            std::fs::write(documents.join(format!("doc{file}.txt")), "x").expect("should write");
        }
        std::fs::write(downloads.join("setup.exe"), "x").expect("should write");

        let config = RuntimeConfig {
            file_scan_roots: vec![
                documents.to_string_lossy().into_owned(),
                downloads.to_string_lossy().into_owned(),
            ],
            file_scan_depth: 4,
            file_scan_limit: 5,
            ..Default::default()
        };
        let (tx, rx) = mpsc::sync_channel(1024);
        discover_local_files_and_folders(&config, tx);
        let titles = rx
            .try_iter()
            .filter(|candidate| candidate.kind == CandidateKind::File)
            .map(|candidate| candidate.title.to_string())
            .collect::<Vec<_>>();
        assert_eq!(titles.len(), 5);
        assert!(
            titles.iter().any(|title| title == "setup.exe"),
            "{titles:?}"
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    // A junction reports itself, not its target, in the directory listing; it
    // must still be listed as the folder it points to.
    #[cfg(windows)]
    #[test]
    fn a_junction_to_a_folder_is_listed_as_a_folder() {
        let root = temp_path("junction");
        let target = temp_path("junction-target");
        std::fs::create_dir_all(&root).expect("should create the root");
        std::fs::create_dir_all(&target).expect("should create the target");
        let link = root.join("Linked");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .expect("should run mklink");
        assert!(made.status.success(), "mklink /J failed: {made:?}");

        let candidates = discover_in(&root, 100);
        assert!(
            candidates.iter().any(|candidate| {
                candidate.kind == CandidateKind::Folder && candidate.title.as_ref() == "Linked"
            }),
            "{candidates:?}"
        );

        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn ignored_patterns_do_not_consume_file_scan_limit() {
        let root = temp_path("ignored-pattern-limit");
        std::fs::create_dir_all(&root).expect("should create test directory");
        std::fs::write(root.join("debug.log"), "log").expect("should write ignored file");
        std::fs::write(root.join("notes.md"), "notes").expect("should write kept file");

        let config = RuntimeConfig {
            file_scan_roots: vec![root.to_string_lossy().into_owned()],
            file_scan_depth: 2,
            file_scan_limit: 1,
            ignored_file_patterns: vec![root.join("*.log").to_string_lossy().into_owned()],
            ..Default::default()
        };

        let (tx, rx) = mpsc::sync_channel(32);
        discover_local_files_and_folders(&config, tx);
        let candidates = rx.try_iter().collect::<Vec<_>>();

        let file_titles = candidates
            .iter()
            .filter(|candidate| candidate.kind == CandidateKind::File)
            .map(|candidate| candidate.title.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(file_titles, vec!["notes.md"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ignored_patterns_folder_scoped_glob_only_matches_direct_children() {
        // Case:
        // - root/direct.tmp
        // - root/nested/child.tmp
        // - ignored_file_patterns = [root/*.tmp]
        let root = temp_path("ignored-pattern-direct-children");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).expect("should create test directories");
        std::fs::write(root.join("direct.tmp"), "tmp").expect("should write direct file");
        std::fs::write(nested.join("child.tmp"), "tmp").expect("should write nested file");

        let config = RuntimeConfig {
            file_scan_roots: vec![root.to_string_lossy().into_owned()],
            file_scan_depth: 4,
            file_scan_limit: 10,
            ignored_file_patterns: vec![root.join("*.tmp").to_string_lossy().into_owned()],
            ..Default::default()
        };

        let (tx, rx) = mpsc::sync_channel(32);
        discover_local_files_and_folders(&config, tx);
        let candidates = rx.try_iter().collect::<Vec<_>>();

        assert!(
            !candidates
                .iter()
                .any(|candidate| candidate.title.as_ref() == "direct.tmp")
        );
        assert!(
            candidates
                .iter()
                .any(|candidate| candidate.title.as_ref() == "child.tmp")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ignored_patterns_windows_style_paths_match_consistently() {
        // Case:
        // - pattern = C:\Users\me\AppData\Local\Temp\**\*.etl
        // - path = C:/Users/me/AppData/Local/Temp/nested/trace.etl
        // - unrelated = C:/Users/me/AppData/Local/Temp/nested/trace.log
        assert!(windows_style_ignored_pattern_matches(
            r"C:\Users\me\AppData\Local\Temp\**\*.etl",
            "C:/Users/me/AppData/Local/Temp/nested/trace.etl"
        ));
        assert!(!windows_style_ignored_pattern_matches(
            r"C:\Users\me\AppData\Local\Temp\**\*.etl",
            "C:/Users/me/AppData/Local/Temp/nested/trace.log"
        ));
    }

    #[test]
    fn ignored_patterns_match_windows_backslash_pattern_against_slash_candidate() {
        let pattern = r"C:\Users\me\Temp\*.log";
        let (policy, matcher) = compile_ignore_matcher(pattern).expect("pattern should compile");

        assert!(matcher.is_match(&*policy.normalize_for_matching("C:/Users/me/Temp/debug.log")));
        assert!(!matcher.is_match(&*policy.normalize_for_matching("C:/Users/me/Temp/debug.txt")));
    }

    #[test]
    fn a_nested_walk_error_keeps_the_failed_path() {
        let path = std::path::PathBuf::from("root/nested/unreadable");
        let err = ignore::Error::WithDepth {
            depth: 2,
            err: Box::new(ignore::Error::WithPath {
                path: path.clone(),
                err: Box::new(ignore::Error::Io(
                    std::io::ErrorKind::PermissionDenied.into(),
                )),
            }),
        };
        assert_eq!(walk_error_path(&err), Some(path.as_path()));
    }
}

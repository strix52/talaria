use crate::config::RuntimeConfig;
use crate::index::{FILE_CANDIDATE_ID_PREFIX, FOLDER_CANDIDATE_ID_PREFIX};
use crate::platform::paths::{
    PathPolicy, candidate_id_path_component, compile_ignore_glob, path_is_same_or_child,
};
use globset::{GlobSet, GlobSetBuilder};
use ignore::{WalkBuilder, WalkState};
use look_indexing::{Candidate, CandidateKind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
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

pub fn discover_local_files_and_folders(config: &RuntimeConfig, tx: mpsc::SyncSender<Candidate>) {
    let mut roots = config.file_scan_roots.clone();
    roots.extend(config.file_scan_extra_roots.iter().cloned());
    roots.sort();
    roots.dedup();

    // Compile the ignore matchers once, not once per root.
    let ignored_file_matchers = build_ignored_matchers(&config.ignored_file_patterns);

    let budget = WalkBudget::new(config);
    for root in &roots {
        walk_files(root, config, &ignored_file_matchers, &tx, &budget);
        if budget.files_spent() {
            break;
        }
    }
}

/// The walk runs on several threads, so the file and folder limits are
/// shared counters. A slot is taken before a candidate is sent, so neither
/// limit is ever passed.
struct WalkBudget {
    files: AtomicUsize,
    folders: AtomicUsize,
    file_limit: usize,
    folder_limit: usize,
}

impl WalkBudget {
    fn new(config: &RuntimeConfig) -> Self {
        Self {
            files: AtomicUsize::new(0),
            folders: AtomicUsize::new(0),
            file_limit: config.file_scan_limit,
            // Folders don't count toward the file limit; they get their own.
            folder_limit: config.file_scan_limit.saturating_mul(FOLDER_BUDGET_FACTOR),
        }
    }

    fn take(counter: &AtomicUsize, limit: usize) -> bool {
        counter
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < limit).then_some(n + 1)
            })
            .is_ok()
    }

    fn take_file(&self) -> bool {
        Self::take(&self.files, self.file_limit)
    }

    fn take_folder(&self) -> bool {
        Self::take(&self.folders, self.folder_limit)
    }

    fn files_spent(&self) -> bool {
        self.files.load(Ordering::Relaxed) >= self.file_limit
    }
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
    tx: &mpsc::SyncSender<Candidate>,
    budget: &WalkBudget,
) {
    if should_exclude_path(path, &config.file_exclude_paths) {
        return;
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

    walker.build_parallel().run(|| {
        let tx = tx.clone();
        Box::new(move |entry| {
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            visit_entry(&entry, path, ignored_file_matchers, &tx, budget)
        })
    });
}

fn visit_entry(
    entry: &ignore::DirEntry,
    root: &str,
    ignored_file_matchers: &IgnoredFileMatchers,
    tx: &mpsc::SyncSender<Candidate>,
    budget: &WalkBudget,
) -> WalkState {
    if budget.files_spent() {
        return WalkState::Quit;
    }

    let path_buf = entry.path();
    let Some(path_str) = path_buf.to_str() else {
        return WalkState::Continue;
    };
    if path_str == root {
        return WalkState::Continue;
    }

    let Some(name) = path_buf.file_name().and_then(|s| s.to_str()) else {
        return WalkState::Continue;
    };

    let Some(metadata) = entry_metadata(entry) else {
        return WalkState::Continue;
    };
    let modified_at = modified_unix_s(Some(&metadata));

    if metadata.is_dir() {
        if !budget.take_folder() {
            return WalkState::Continue;
        }
        let key = format!(
            "{FOLDER_CANDIDATE_ID_PREFIX}{}",
            candidate_id_path_component(path_str)
        );
        let mut candidate = Candidate::new(&key, CandidateKind::Folder, name, path_str);
        candidate.subtitle = Some(CandidateKind::Folder.as_str().into());
        candidate.fs_modified_at_unix_s = modified_at;
        let _ = tx.send(candidate);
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

        if !budget.take_file() {
            return WalkState::Quit;
        }
        let key = format!(
            "{FILE_CANDIDATE_ID_PREFIX}{}",
            candidate_id_path_component(path_str)
        );
        let mut candidate = Candidate::new(&key, CandidateKind::File, name, path_str);
        candidate.subtitle = Some(CandidateKind::File.as_str().into());
        candidate.fs_modified_at_unix_s = modified_at;
        let _ = tx.send(candidate);
    }
    WalkState::Continue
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
    use super::{FOLDER_BUDGET_FACTOR, discover_local_files_and_folders, should_exclude_path};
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
}

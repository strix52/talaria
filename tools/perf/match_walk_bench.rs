//! Matcher and file-walk timings, for before-and-after comparisons.
//!
//! `cargo run --release --bin match_walk_bench -- [folder]`
//!
//! Scores a fixed set of queries against up to 50,000 file names from
//! `folder` (your home folder when left out), then walks `folder` with the
//! indexer's file walk, once with no limit and once at the default limit,
//! and says whether the limited walk kept the same files every time.

use look_engine::BootstrapScope;
use look_engine::config::RuntimeConfig;
use look_engine::index::discover_candidates_stream_scoped;
use look_matching::{fuzzy_score_prepared, prepare_query};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

const NAME_LIMIT: usize = 50_000;
const QUERIES: [&str; 6] = ["ch", "chrome", "readme", "scrn shot", "vscode", "xyzq"];
const MATCH_RUNS: usize = 15;
const WALK_RUNS: usize = 5;
const FILES_ONLY: BootstrapScope = BootstrapScope {
    apps: false,
    files: true,
    settings: false,
    sources: false,
};

fn main() {
    let folder = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    println!("folder: {}", folder.display());

    let names = names_under(&folder, NAME_LIMIT);
    println!(
        "\nmatcher over {} names (median of {MATCH_RUNS})",
        names.len()
    );
    for query in QUERIES {
        let prepared = prepare_query(query);
        let mut hits = 0;
        let ms = median_ms(MATCH_RUNS, || {
            hits = names
                .iter()
                .filter(|name| black_box(fuzzy_score_prepared(&prepared, name)).is_some())
                .count();
        });
        println!("  {query:<10} {ms:>7.2} ms  {hits} hits");
    }

    let root = folder.to_string_lossy().into_owned();
    let unlimited = RuntimeConfig {
        file_scan_roots: vec![root.clone()],
        file_scan_limit: usize::MAX / 8,
        ..Default::default()
    };
    let mut entries = 0;
    let ms = median_ms(WALK_RUNS, || entries = walk(&unlimited).len());
    println!("\nfile walk, no limit: {ms:.0} ms, {entries} entries (median of {WALK_RUNS})");

    let limited = RuntimeConfig {
        file_scan_roots: vec![root],
        ..Default::default()
    };
    let mut sets = Vec::new();
    let ms = median_ms(WALK_RUNS, || sets.push(walk(&limited)));
    let same = sets.windows(2).all(|pair| pair[0] == pair[1]);
    println!(
        "file walk, limit {}: {ms:.0} ms, {} entries, same set every run: {same}",
        limited.file_scan_limit,
        sets[0].len()
    );
}

/// Every path the indexer's file walk lists for `config`, sorted.
fn walk(config: &RuntimeConfig) -> Vec<String> {
    let stream = discover_candidates_stream_scoped(config, FILES_ONLY);
    let mut paths: Vec<String> = stream.rx.iter().map(|c| c.path.to_string()).collect();
    paths.sort();
    paths
}

fn names_under(root: &Path, limit: usize) -> Vec<String> {
    let mut names = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                names.push(name.to_lowercase());
            }
            if names.len() >= limit {
                return names;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(entry.path());
            }
        }
    }
    names
}

fn median_ms(runs: usize, mut f: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            f();
            started.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

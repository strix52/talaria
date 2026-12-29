//! Repeatable search benchmark against a fixed synthetic index.
//!
//! Run in release mode from the repository root:
//!
//! ```text
//! cargo run --locked --release --manifest-path core/Cargo.toml -p look-engine --example search_bench
//! cargo run --locked --release --manifest-path core/Cargo.toml -p look-engine --example search_bench -- --json bench.json
//! ```

use look_engine::config::RuntimeConfig;
use look_engine::{QueryEngine, QuickFiles};
use look_indexing::{Candidate, CandidateKind};
use serde::Serialize;
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::process;
use std::time::Instant;

const BENCH_SEED: u64 = 0x5441_4C41_5249_4101;
const BENCH_NOW_UNIX_S: i64 = 1_750_000_000;

const NUM_FILES: usize = 30_000;
const NUM_FOLDERS: usize = 800;
const NUM_APPS: usize = 150;
const NUM_SETTINGS: usize = 60;

const DEFAULT_ITERATIONS: usize = 40;
const DEFAULT_WARMUP: usize = 5;
const DEFAULT_BUILD_ITERATIONS: usize = 5;
const DEFAULT_LIMIT: usize = 20;

const QUICK_ROOTS: [&str; 2] = ["C:/Users/bench/Desktop", "C:/Users/bench/Downloads"];

struct CliOptions {
    json_path: Option<PathBuf>,
    iterations: usize,
    warmup: usize,
    build_iterations: usize,
    limit: usize,
}

#[derive(Clone, Copy)]
enum SearchApi {
    Search,
    SearchScored,
    SearchQuick,
}

impl SearchApi {
    fn as_str(self) -> &'static str {
        match self {
            SearchApi::Search => "search",
            SearchApi::SearchScored => "search_scored",
            SearchApi::SearchQuick => "search_quick",
        }
    }
}

struct QueryCase {
    name: &'static str,
    api: SearchApi,
    query: &'static str,
}

#[derive(Serialize)]
struct BenchReport {
    schema_version: u32,
    index: IndexSummary,
    config: BenchConfig,
    engine_build: TimingSummary,
    queries: Vec<QueryReport>,
}

#[derive(Serialize)]
struct IndexSummary {
    total_candidates: usize,
    files: usize,
    folders: usize,
    apps: usize,
    settings: usize,
}

#[derive(Serialize)]
struct BenchConfig {
    iterations: usize,
    warmup: usize,
    build_iterations: usize,
    limit: usize,
}

#[derive(Serialize)]
struct TimingSummary {
    median_us: f64,
    p95_us: f64,
}

#[derive(Serialize)]
struct QueryReport {
    name: String,
    api: String,
    query: String,
    median_us: f64,
    p95_us: f64,
    hits: usize,
    first_result: Option<String>,
}

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = (self.next_u64() as usize) % items.len();
        &items[idx]
    }

    fn range(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }
}

fn main() {
    let options = match parse_args() {
        Ok(Some(opts)) => opts,
        Ok(None) => return,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_usage();
            process::exit(2);
        }
    };

    isolate_from_user_data();

    let candidates = build_synthetic_candidates();
    let index_summary = IndexSummary {
        total_candidates: candidates.len(),
        files: NUM_FILES,
        folders: NUM_FOLDERS,
        apps: NUM_APPS,
        settings: NUM_SETTINGS,
    };

    let runtime_config = RuntimeConfig::default();

    // Warmup engine build once before timing.
    let _ = black_box(QueryEngine::new_with_config(
        candidates.clone(),
        &runtime_config,
    ));

    let mut build_samples = Vec::with_capacity(options.build_iterations);
    let mut engine = None;
    for _ in 0..options.build_iterations {
        let input = candidates.clone();
        let start = Instant::now();
        let built = QueryEngine::new_with_config(input, &runtime_config);
        let elapsed_us = start.elapsed().as_nanos() as f64 / 1_000.0;
        build_samples.push(elapsed_us);
        engine = Some(black_box(built));
    }
    let engine = engine.expect("at least one build iteration");
    let engine_build = summarize_samples(&mut build_samples);

    let quick_files = QuickFiles::from_roots(&QUICK_ROOTS);
    let cases = query_cases();

    let mut query_reports = Vec::with_capacity(cases.len());
    for case in &cases {
        for _ in 0..options.warmup {
            let (hits, first) = run_query(&engine, case, options.limit, &quick_files);
            black_box((hits, first));
        }

        let mut samples = Vec::with_capacity(options.iterations);
        let mut last_hits = 0usize;
        let mut last_first = None;
        for _ in 0..options.iterations {
            let start = Instant::now();
            let (hits, first) = run_query(&engine, case, options.limit, &quick_files);
            let elapsed_us = start.elapsed().as_nanos() as f64 / 1_000.0;
            black_box(hits);
            samples.push(elapsed_us);
            last_hits = hits;
            last_first = first;
        }

        let timing = summarize_samples(&mut samples);
        query_reports.push(QueryReport {
            name: case.name.to_string(),
            api: case.api.as_str().to_string(),
            query: case.query.to_string(),
            median_us: timing.median_us,
            p95_us: timing.p95_us,
            hits: last_hits,
            first_result: last_first,
        });
    }

    let report = BenchReport {
        schema_version: 1,
        index: index_summary,
        config: BenchConfig {
            iterations: options.iterations,
            warmup: options.warmup,
            build_iterations: options.build_iterations,
            limit: options.limit,
        },
        engine_build,
        queries: query_reports,
    };

    print_report(&report);

    if let Some(path) = options.json_path {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(err) = fs::create_dir_all(parent)
        {
            eprintln!("error: failed to create {}: {err}", parent.display());
            process::exit(1);
        }
        let json = serde_json::to_string_pretty(&report).expect("serialize benchmark report");
        if let Err(err) = fs::write(&path, format!("{json}\n")) {
            eprintln!("error: failed to write {}: {err}", path.display());
            process::exit(1);
        }
    }
}

/// Point Talaria data/source/connector env vars at a nonexistent synthetic path
/// so `QueryEngine::new_with_config` never reads the host user's files.
fn isolate_from_user_data() {
    let isolated = env::temp_dir().join("talaria-search-bench-nonexistent");
    // SAFETY: Called once at the start of `main` before any threads exist.
    unsafe {
        env::set_var("TALARIA_DATA_DIR", &isolated);
        env::set_var("TALARIA_SOURCES_DIR", isolated.join("sources"));
        env::set_var("TALARIA_CONNECTORS_DIR", isolated.join("connectors"));
    }
}

fn parse_args() -> Result<Option<CliOptions>, String> {
    let mut json_path = None;
    let mut iterations = DEFAULT_ITERATIONS;
    let mut warmup = DEFAULT_WARMUP;
    let mut build_iterations = DEFAULT_BUILD_ITERATIONS;
    let mut limit = DEFAULT_LIMIT;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--json" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--json requires a path".to_string())?;
                json_path = Some(PathBuf::from(value));
            }
            "--iterations" => {
                iterations = parse_positive_usize(&mut args, "--iterations")?;
            }
            "--warmup" => {
                warmup = parse_usize(&mut args, "--warmup")?;
            }
            "--build-iterations" => {
                build_iterations = parse_positive_usize(&mut args, "--build-iterations")?;
            }
            "--limit" => {
                limit = parse_positive_usize(&mut args, "--limit")?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(Some(CliOptions {
        json_path,
        iterations,
        warmup,
        build_iterations,
        limit,
    }))
}

fn parse_usize(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<usize, String> {
    let raw = args
        .next()
        .ok_or_else(|| format!("{flag} requires an integer"))?;
    raw.parse::<usize>()
        .map_err(|_| format!("{flag} expects a non-negative integer, got '{raw}'"))
}

fn parse_positive_usize(
    args: &mut impl Iterator<Item = String>,
    flag: &str,
) -> Result<usize, String> {
    let value = parse_usize(args, flag)?;
    if value == 0 {
        return Err(format!("{flag} must be at least 1"));
    }
    Ok(value)
}

fn print_usage() {
    println!(
        "Usage: search_bench [--json PATH] [--iterations N] [--warmup N] [--build-iterations N] [--limit N]"
    );
}

fn query_cases() -> Vec<QueryCase> {
    vec![
        QueryCase {
            name: "empty",
            api: SearchApi::Search,
            query: "",
        },
        QueryCase {
            name: "one_letter",
            api: SearchApi::Search,
            query: "a",
        },
        QueryCase {
            name: "common_word",
            api: SearchApi::Search,
            query: "report",
        },
        QueryCase {
            name: "rare_word",
            api: SearchApi::Search,
            query: "zephyrite",
        },
        QueryCase {
            name: "no_match",
            api: SearchApi::Search,
            query: "xqzvjkmpw",
        },
        QueryCase {
            name: "one_typo",
            api: SearchApi::Search,
            query: "firefpx",
        },
        QueryCase {
            name: "two_words",
            api: SearchApi::Search,
            query: "quarterly report",
        },
        QueryCase {
            name: "path_query",
            api: SearchApi::Search,
            query: "atlas/docs",
        },
        QueryCase {
            name: "files_mode",
            api: SearchApi::Search,
            query: ":files report",
        },
        QueryCase {
            name: "scored_two_words",
            api: SearchApi::SearchScored,
            query: "quarterly report",
        },
        QueryCase {
            name: "quick_common_word",
            api: SearchApi::SearchQuick,
            query: "report",
        },
        QueryCase {
            name: "quick_one_typo",
            api: SearchApi::SearchQuick,
            query: "firefpx",
        },
    ]
}

fn run_query(
    engine: &QueryEngine,
    case: &QueryCase,
    limit: usize,
    quick_files: &QuickFiles,
) -> (usize, Option<String>) {
    match case.api {
        SearchApi::Search => {
            let results = engine.search(case.query, limit);
            let first = results.first().map(|r| r.title.clone());
            (results.len(), first)
        }
        SearchApi::SearchScored => {
            let results = engine.search_scored(case.query, limit);
            let first = results.first().map(|(c, _)| c.title.to_string());
            (results.len(), first)
        }
        SearchApi::SearchQuick => {
            let results = engine.search_quick(case.query, limit, quick_files);
            let first = results.first().map(|(c, _)| c.title.to_string());
            (results.len(), first)
        }
    }
}

fn summarize_samples(samples: &mut [f64]) -> TimingSummary {
    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    let median_us = if n % 2 == 1 {
        samples[n / 2]
    } else {
        (samples[n / 2 - 1] + samples[n / 2]) / 2.0
    };
    let p95_idx = ((n as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1);
    let p95_us = samples[p95_idx];
    TimingSummary {
        median_us: round1(median_us),
        p95_us: round1(p95_us),
    }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn print_report(report: &BenchReport) {
    println!(
        "Synthetic index: {} candidates ({} files, {} folders, {} apps, {} settings)",
        report.index.total_candidates,
        report.index.files,
        report.index.folders,
        report.index.apps,
        report.index.settings
    );
    println!(
        "Config: {} iterations (warmup {}), {} build iterations, limit {}",
        report.config.iterations,
        report.config.warmup,
        report.config.build_iterations,
        report.config.limit
    );
    println!(
        "Engine build: median {:.1} us, p95 {:.1} us",
        report.engine_build.median_us, report.engine_build.p95_us
    );
    println!();
    println!(
        "{:<18} {:<14} {:<18} {:>11} {:>10} {:>5}  First Result",
        "Name", "API", "Query", "Median (us)", "P95 (us)", "Hits"
    );
    println!("{}", "-".repeat(104));
    for row in &report.queries {
        let query_display = format!("\"{}\"", row.query);
        let first = row.first_result.as_deref().unwrap_or("-");
        println!(
            "{:<18} {:<14} {:<18} {:>11.1} {:>10.1} {:>5}  {}",
            row.name, row.api, query_display, row.median_us, row.p95_us, row.hits, first
        );
    }
}

fn build_synthetic_candidates() -> Vec<Candidate> {
    let mut rng = SplitMix64::new(BENCH_SEED);
    let mut out = Vec::with_capacity(NUM_FILES + NUM_FOLDERS + NUM_APPS + NUM_SETTINGS);

    append_apps(&mut out, &mut rng);
    append_settings(&mut out, &mut rng);
    let folders = append_folders(&mut out, &mut rng);
    append_files(&mut out, &folders, &mut rng);

    out
}

fn append_apps(out: &mut Vec<Candidate>, rng: &mut SplitMix64) {
    const CORE_APPS: [(&str, &str); 30] = [
        ("Visual Studio Code", "C:/Program Files/VSCode/Code.exe"),
        ("Firefox", "C:/Program Files/Mozilla Firefox/firefox.exe"),
        ("Terminal", "C:/Program Files/WindowsApps/Terminal/wt.exe"),
        ("Calculator", "C:/Windows/System32/calc.exe"),
        ("Notepad", "C:/Windows/System32/notepad.exe"),
        (
            "Spotify",
            "C:/Users/bench/AppData/Roaming/Spotify/Spotify.exe",
        ),
        ("Slack", "C:/Users/bench/AppData/Local/slack/slack.exe"),
        (
            "Discord",
            "C:/Users/bench/AppData/Local/Discord/Discord.exe",
        ),
        (
            "Obsidian",
            "C:/Users/bench/AppData/Local/Obsidian/Obsidian.exe",
        ),
        (
            "Docker Desktop",
            "C:/Program Files/Docker/Docker Desktop.exe",
        ),
        ("Git Bash", "C:/Program Files/Git/git-bash.exe"),
        ("PowerShell", "C:/Program Files/PowerShell/7/pwsh.exe"),
        ("Task Manager", "C:/Windows/System32/Taskmgr.exe"),
        ("File Explorer", "C:/Windows/explorer.exe"),
        ("Blender", "C:/Program Files/Blender Foundation/blender.exe"),
        ("Audacity", "C:/Program Files/Audacity/Audacity.exe"),
        ("VLC Media Player", "C:/Program Files/VideoLAN/VLC/vlc.exe"),
        (
            "PostgreSQL",
            "C:/Program Files/PostgreSQL/16/bin/pgAdmin4.exe",
        ),
        (
            "Postman",
            "C:/Users/bench/AppData/Local/Postman/Postman.exe",
        ),
        ("Figma", "C:/Users/bench/AppData/Local/Figma/Figma.exe"),
        (
            "Notion",
            "C:/Users/bench/AppData/Local/Programs/Notion/Notion.exe",
        ),
        ("Zoom", "C:/Users/bench/AppData/Roaming/Zoom/bin/Zoom.exe"),
        ("OneNote", "C:/Program Files/Microsoft Office/ONENOTE.EXE"),
        ("Excel", "C:/Program Files/Microsoft Office/EXCEL.EXE"),
        ("Word", "C:/Program Files/Microsoft Office/WINWORD.EXE"),
        (
            "PowerPoint",
            "C:/Program Files/Microsoft Office/POWERPNT.EXE",
        ),
        ("Paint", "C:/Windows/System32/mspaint.exe"),
        ("Snipping Tool", "C:/Windows/System32/SnippingTool.exe"),
        ("Clock", "C:/Program Files/WindowsApps/Clock/Clock.exe"),
        (
            "Calendar",
            "C:/Program Files/WindowsApps/Calendar/Calendar.exe",
        ),
    ];

    for (idx, &(title, path)) in CORE_APPS.iter().enumerate() {
        let slug = title.to_lowercase().replace(' ', "_");
        let mut candidate = Candidate::new(&format!("app:{slug}"), CandidateKind::App, title, path);
        if idx < 15 {
            candidate.use_count = (25 - idx) as u64;
            candidate.last_used_at_unix_s = Some(BENCH_NOW_UNIX_S - (idx as i64) * 3_600);
        }
        out.push(candidate);
    }

    const VENDORS: [&str; 15] = [
        "Apex", "Cobalt", "Nimbus", "Vertex", "Helios", "Kestrel", "Boreal", "Cinder", "Strata",
        "Vector", "Lumen", "Quartz", "Signal", "Harbor", "Prism",
    ];
    const TOOLS: [&str; 16] = [
        "Studio", "Monitor", "Editor", "Viewer", "Sync", "Builder", "Console", "Manager",
        "Profiler", "Reader", "Runner", "Planner", "Tracker", "Client", "Launcher", "Designer",
    ];

    for i in CORE_APPS.len()..NUM_APPS {
        let vendor = rng.pick(&VENDORS);
        let tool = rng.pick(&TOOLS);
        let num = i - CORE_APPS.len() + 1;
        let title = format!("{vendor} {tool} {num}");
        let slug = format!("{}_{}_{}", vendor.to_lowercase(), tool.to_lowercase(), num);
        let path = format!("C:/Program Files/{vendor}/{tool}{num}/{slug}.exe");
        let mut candidate =
            Candidate::new(&format!("app:{slug}"), CandidateKind::App, &title, &path);
        if i % 7 == 0 {
            candidate.use_count = (rng.range(8) + 1) as u64;
            candidate.last_used_at_unix_s =
                Some(BENCH_NOW_UNIX_S - (rng.range(30) as i64) * 86_400);
        }
        out.push(candidate);
    }
}

fn append_settings(out: &mut Vec<Candidate>, rng: &mut SplitMix64) {
    const CORE_SETTINGS: [(&str, &str, &str); 12] = [
        ("display", "Display", "monitor resolution brightness scale"),
        (
            "bluetooth",
            "Bluetooth & devices",
            "wireless headphones mouse",
        ),
        ("network", "Network & internet", "ethernet proxy vpn"),
        ("wifi", "Wi-Fi", "wireless network ssid"),
        ("sound", "Sound", "audio volume microphone speakers"),
        (
            "privacy",
            "Privacy & security",
            "permissions camera microphone",
        ),
        ("update", "Windows Update", "patches upgrades restart"),
        ("power", "Power & battery", "sleep screen timeout energy"),
        ("storage", "Storage", "disk space cleanup drives"),
        ("notifications", "Notifications", "alerts focus assist"),
        ("keyboard", "Keyboard", "typing shortcuts layout"),
        (
            "accessibility",
            "Accessibility",
            "contrast narrator magnifier",
        ),
    ];

    for &(slug, title, aliases) in &CORE_SETTINGS {
        let mut candidate = Candidate::new(
            &format!("setting:{slug}"),
            CandidateKind::App,
            title,
            &format!("ms-settings:{slug}"),
        );
        candidate.subtitle = Some(aliases.into());
        out.push(candidate);
    }

    const AREAS: [&str; 12] = [
        "System",
        "Devices",
        "Network",
        "Accounts",
        "Time",
        "Gaming",
        "Personalization",
        "Apps",
        "Security",
        "Backup",
        "Developer",
        "Language",
    ];
    const TOPICS: [&str; 10] = [
        "Defaults",
        "Permissions",
        "History",
        "Sync",
        "Profiles",
        "Options",
        "Preferences",
        "Diagnostics",
        "Policies",
        "Controls",
    ];

    for i in CORE_SETTINGS.len()..NUM_SETTINGS {
        let area = rng.pick(&AREAS);
        let topic = rng.pick(&TOPICS);
        let num = i - CORE_SETTINGS.len() + 1;
        let title = format!("{area} {topic} {num}");
        let slug = format!("{}-{}-{}", area.to_lowercase(), topic.to_lowercase(), num);
        let mut candidate = Candidate::new(
            &format!("setting:{slug}"),
            CandidateKind::App,
            &title,
            &format!("ms-settings:{slug}"),
        );
        candidate.subtitle =
            Some(format!("{} {} settings", area.to_lowercase(), topic.to_lowercase()).into());
        out.push(candidate);
    }
}

fn append_folders(out: &mut Vec<Candidate>, rng: &mut SplitMix64) -> Vec<String> {
    const ROOTS: [&str; 7] = [
        "C:/Users/bench/Desktop",
        "C:/Users/bench/Downloads",
        "C:/Users/bench/Documents",
        "C:/Users/bench/Projects",
        "C:/Users/bench/Pictures",
        "C:/Users/bench/Music",
        "C:/Users/bench/Videos",
    ];
    const SEGMENTS: [&str; 24] = [
        "alpha", "archive", "assets", "atlas", "backend", "billing", "clients", "configs", "data",
        "design", "docs", "drafts", "exports", "finance", "frontend", "images", "infra", "lab",
        "notes", "ops", "reports", "scripts", "shared", "specs",
    ];

    let mut folders = Vec::with_capacity(NUM_FOLDERS);

    // Fixed anchor folders for deterministic path queries.
    let anchors = [
        ("atlas", "C:/Users/bench/Projects/atlas"),
        ("docs", "C:/Users/bench/Projects/atlas/docs"),
        ("lab", "C:/Users/bench/Documents/lab"),
        ("Desktop", "C:/Users/bench/Desktop"),
        ("Downloads", "C:/Users/bench/Downloads"),
    ];
    for &(title, path) in &anchors {
        let mut candidate = Candidate::new(
            &format!("folder:{path}"),
            CandidateKind::Folder,
            title,
            path,
        );
        candidate.fs_modified_at_unix_s = Some(BENCH_NOW_UNIX_S - 86_400);
        out.push(candidate);
        folders.push(path.to_string());
    }

    for i in anchors.len()..NUM_FOLDERS {
        let root = if i % 10 == 0 {
            ROOTS[0]
        } else if i % 10 == 1 {
            ROOTS[1]
        } else {
            ROOTS[2 + (i % (ROOTS.len() - 2))]
        };
        let depth = 1 + rng.range(3);
        let mut path = String::from(root);
        let mut last_name = String::new();
        for level in 0..depth {
            let seg = rng.pick(&SEGMENTS);
            let name = if level + 1 == depth {
                format!("{seg}_{i:03}")
            } else {
                (*seg).to_string()
            };
            path.push('/');
            path.push_str(&name);
            last_name = name;
        }
        let mut candidate = Candidate::new(
            &format!("folder:{path}"),
            CandidateKind::Folder,
            &last_name,
            &path,
        );
        candidate.fs_modified_at_unix_s = Some(BENCH_NOW_UNIX_S - (rng.range(180) as i64) * 86_400);
        out.push(candidate);
        folders.push(path);
    }

    folders
}

fn append_files(out: &mut Vec<Candidate>, folders: &[String], rng: &mut SplitMix64) {
    const ADJECTIVES: [&str; 24] = [
        "annual",
        "archived",
        "baseline",
        "client",
        "compact",
        "current",
        "daily",
        "draft",
        "final",
        "internal",
        "legacy",
        "local",
        "master",
        "monthly",
        "primary",
        "public",
        "quarterly",
        "release",
        "review",
        "sample",
        "shared",
        "staging",
        "weekly",
        "working",
    ];
    const NOUNS: [&str; 28] = [
        "agenda",
        "analysis",
        "audit",
        "backup",
        "benchmark",
        "budget",
        "catalog",
        "changelog",
        "checklist",
        "config",
        "contract",
        "dashboard",
        "diagram",
        "export",
        "guide",
        "index",
        "invoice",
        "journal",
        "ledger",
        "manifest",
        "metrics",
        "notes",
        "outline",
        "plan",
        "proposal",
        "report",
        "roadmap",
        "summary",
    ];
    const EXTENSIONS: [&str; 14] = [
        "pdf", "md", "txt", "rs", "toml", "json", "csv", "xlsx", "docx", "png", "svg", "ts", "py",
        "log",
    ];

    let anchors = [
        (
            "zephyrite_calibration_report.pdf",
            "C:/Users/bench/Documents/lab/zephyrite_calibration_report.pdf",
        ),
        (
            "zephyrite_notes.md",
            "C:/Users/bench/Downloads/zephyrite_notes.md",
        ),
        (
            "architecture.md",
            "C:/Users/bench/Projects/atlas/docs/architecture.md",
        ),
        (
            "migration_guide.md",
            "C:/Users/bench/Projects/atlas/docs/migration_guide.md",
        ),
        (
            "quarterly_report_2026.pdf",
            "C:/Users/bench/Desktop/quarterly_report_2026.pdf",
        ),
    ];

    for (idx, &(title, path)) in anchors.iter().enumerate() {
        let mut candidate =
            Candidate::new(&format!("file:{path}"), CandidateKind::File, title, path);
        candidate.fs_modified_at_unix_s = Some(BENCH_NOW_UNIX_S - (idx as i64 + 1) * 3_600);
        out.push(candidate);
    }

    for i in anchors.len()..NUM_FILES {
        let folder = &folders[i % folders.len()];
        let adj = rng.pick(&ADJECTIVES);
        let noun = rng.pick(&NOUNS);
        let ext = rng.pick(&EXTENSIONS);
        let title = format!("{adj}_{noun}_{i:05}.{ext}");
        let path = format!("{folder}/{title}");
        let mut candidate =
            Candidate::new(&format!("file:{path}"), CandidateKind::File, &title, &path);
        candidate.fs_modified_at_unix_s = Some(BENCH_NOW_UNIX_S - (rng.range(180) as i64) * 86_400);
        out.push(candidate);
    }
}

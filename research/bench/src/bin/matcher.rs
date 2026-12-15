use std::hint::black_box;
use std::time::Instant;
use talaria_research_bench::look_matching::{normalize_for_search, prepare_query, fuzzy_score_prepared};
use talaria_research_bench::fuzzy_score_prefiltered;
use nucleo_matcher::{Config, Matcher, Utf32Str, pattern::{Pattern, CaseMatching, Normalization}};

fn corpus(root: &str, cap: usize) -> Vec<String> {
    let mut v = Vec::new();
    for e in walkdir::WalkDir::new(root).into_iter().flatten() {
        if let Some(n) = e.file_name().to_str() { v.push(normalize_for_search(n)); }
        if v.len() >= cap { break; }
    }
    v
}

fn time<F: FnMut() -> usize>(reps: usize, mut f: F) -> (f64, usize) {
    let mut best = f64::MAX; let mut hits = 0;
    for _ in 0..reps { let t = Instant::now(); hits = f(); best = best.min(t.elapsed().as_secs_f64() * 1e3); }
    (best, hits)
}

fn main() {
    let queries = ["c", "ch", "chr", "chrome", "invoice", "readme", "pyth", "ntdll", "scrn shot", "zzqx"];
    for &n in &[8_000usize, 50_000, 200_000] {
        let titles = corpus("/", n);
        // A launcher row has title + subtitle + keywords: the hot loop calls the DP up to 3x.
        println!("\n== {} candidates (file names from this box) ==", titles.len());
        println!("{:<10} {:>10} {:>12} {:>10} {:>8}", "query", "current ms", "prefilter ms", "nucleo ms", "hits");
        let mut m = Matcher::new(Config::DEFAULT.match_paths());
        let hay32: Vec<Vec<char>> = titles.iter().map(|t| t.chars().collect()).collect();
        for q in queries {
            let pq = prepare_query(q);
            let (a, ha) = time(5, || titles.iter().filter(|t| black_box(fuzzy_score_prepared(&pq, t)).is_some()).count());
            let (b, hb) = time(5, || titles.iter().filter(|t| black_box(fuzzy_score_prefiltered(&pq, q, t)).is_some()).count());
            assert_eq!(ha, hb, "prefilter must not change results");
            let pat = Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart);
            let (c, _hc) = time(5, || hay32.iter().filter(|h| black_box(pat.score(Utf32Str::Unicode(h), &mut m)).is_some()).count());
            println!("{:<10} {:>10.3} {:>12.3} {:>10.3} {:>8}", q, a, b, c, ha);
        }
    }
}

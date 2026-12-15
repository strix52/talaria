use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

fn best<F: FnMut() -> usize>(reps: usize, mut f: F) -> (f64, usize) {
    let mut b = f64::MAX; let mut n = 0;
    for _ in 0..reps { let t = Instant::now(); n = f(); b = b.min(t.elapsed().as_secs_f64() * 1e3); }
    (b, n)
}

fn main() {
    let root = std::env::args().nth(1).unwrap_or("/usr".into());
    // 1. What Talaria does: ignore::WalkBuilder serial, then std::fs::metadata on every entry.
    let (a, na) = best(3, || {
        let mut n = 0;
        for e in ignore::WalkBuilder::new(&root).hidden(false).git_ignore(false).git_global(false).git_exclude(false).parents(false).build().flatten() {
            if let Ok(m) = std::fs::metadata(e.path()) { n += (m.is_file() || m.is_dir()) as usize; let _ = m.modified(); }
        }
        n
    });
    // 2. Same walk, metadata from the directory entry (free on Windows: FindNextFileW already returned it).
    let (b, nb) = best(3, || {
        let mut n = 0;
        for e in ignore::WalkBuilder::new(&root).hidden(false).git_ignore(false).git_global(false).git_exclude(false).parents(false).build().flatten() {
            if let Ok(m) = e.metadata() { n += (m.is_file() || m.is_dir()) as usize; let _ = m.modified(); }
        }
        n
    });
    // 3. The parallel walker the `ignore` crate already ships, with entry metadata.
    let (c, nc) = best(3, || {
        let n = AtomicUsize::new(0);
        ignore::WalkBuilder::new(&root).hidden(false).git_ignore(false).git_global(false).git_exclude(false).parents(false).build_parallel().run(|| {
            let n = &n;
            Box::new(move |e| {
                if let Ok(e) = e { if let Ok(m) = e.metadata() { if m.is_file() || m.is_dir() { n.fetch_add(1, Ordering::Relaxed); } let _ = m.modified(); } }
                ignore::WalkState::Continue
            })
        });
        n.into_inner()
    });
    println!("root {root}, warm cache, best of 3, {} threads", std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
    println!("current (serial + fs::metadata): {a:>8.1} ms  {na} entries");
    println!("serial + entry metadata:         {b:>8.1} ms  {nb} entries");
    println!("parallel + entry metadata:       {c:>8.1} ms  {nc} entries");
}

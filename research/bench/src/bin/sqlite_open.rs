use std::time::Instant;
fn main() {
    let dir = std::env::temp_dir().join("talaria-bench-db");
    let _ = std::fs::remove_dir_all(&dir);
    let db = dir.join("talaria.db");
    // Seed the schema once, as the real app has.
    let warm = look_storage::SqliteStore::open(&db).unwrap();
    let n = 300;
    let t = Instant::now();
    for i in 0..n { let s = look_storage::SqliteStore::open(&db).unwrap(); let _ = s.recent_urls(if i % 2 == 0 { "git" } else { "gi" }, 5).unwrap(); }
    let per_open = t.elapsed().as_secs_f64() * 1e3 / n as f64;
    let t = Instant::now();
    for i in 0..n { let _ = warm.recent_urls(if i % 2 == 0 { "git" } else { "gi" }, 5).unwrap(); }
    let per_reuse = t.elapsed().as_secs_f64() * 1e3 / n as f64;
    println!("open + migrate + query per keystroke: {per_open:.3} ms");
    println!("kept connection, query only:          {per_reuse:.3} ms");
}

//! One SQLite connection kept for the small reads and writes the shell makes
//! while someone types or picks a row: URL history and usage. Opening the
//! database also runs its migrations, so opening it afresh on every keystroke
//! cost several times the query it served.

use crate::state::default_db_path;
use look_storage::{SqliteStore, StorageResult};
use std::path::PathBuf;
use std::sync::Mutex;

static KEPT: Mutex<Option<(PathBuf, SqliteStore)>> = Mutex::new(None);

/// Runs `f` on the kept connection, opening it first when there is none yet or
/// the database path has changed. A failed call drops the connection, so the
/// next one opens the file again. `None` when the store can't be opened or `f`
/// failed.
pub(crate) fn with_store<R>(f: impl FnOnce(&SqliteStore) -> StorageResult<R>) -> Option<R> {
    let path = default_db_path();
    with_store_at(path, f)
}

fn with_store_at<R>(path: PathBuf, f: impl FnOnce(&SqliteStore) -> StorageResult<R>) -> Option<R> {
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if kept.as_ref().is_none_or(|(at, _)| *at != path) {
        *kept = None;
        let store = SqliteStore::open(&path).ok()?;
        *kept = Some((path, store));
    }
    let result = f(&kept.as_ref()?.1);
    if result.is_err() {
        *kept = None;
    }
    result.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_connection_is_kept_and_follows_a_new_path() {
        let dir = std::env::temp_dir().join(format!("talaria-kept-{}", std::process::id()));
        let first = dir.join("first.db");
        let second = dir.join("second.db");

        assert_eq!(
            with_store_at(first.clone(), |s| s.record_url_hit("https://a.example")),
            Some(())
        );
        let hits = |path: &PathBuf| {
            with_store_at(path.clone(), |s| s.recent_urls("example", 5))
                .map(|rows| rows.len())
                .unwrap_or_default()
        };
        assert_eq!(hits(&first), 1);
        assert_eq!(hits(&second), 0, "a new path opens its own database");
        assert_eq!(hits(&first), 1, "and the first is still there");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

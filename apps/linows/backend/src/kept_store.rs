//! SQLite connections kept for the small reads and writes the shell makes
//! while someone types or picks a row: URL history and usage. Opening the
//! database also runs its migrations, so opening it afresh on every keystroke
//! cost several times the query it served.
//!
//! Reads and writes keep separate connections, so a URL lookup never waits
//! behind a usage write that is itself waiting for the index to finish
//! writing.

use crate::state::default_db_path;
use look_storage::{SqliteStore, StorageResult};
use std::path::PathBuf;
use std::sync::Mutex;

static READS: Kept = Kept::new();
static WRITES: Kept = Kept::new();

/// Runs a read on the kept read connection. `None` when the store can't be
/// opened or the read failed.
pub(crate) fn read<R>(f: impl FnOnce(&SqliteStore) -> StorageResult<R>) -> Option<R> {
    READS.with(default_db_path(), f)
}

/// Runs a write on the kept write connection. `None` when the store can't be
/// opened or the write failed.
pub(crate) fn write<R>(f: impl FnOnce(&SqliteStore) -> StorageResult<R>) -> Option<R> {
    WRITES.with(default_db_path(), f)
}

/// One kept connection, opened on first use and again when the database
/// path changes or a call fails.
struct Kept(Mutex<Option<(PathBuf, SqliteStore)>>);

impl Kept {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn with<R>(
        &self,
        path: PathBuf,
        f: impl FnOnce(&SqliteStore) -> StorageResult<R>,
    ) -> Option<R> {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_connection_follows_a_new_path_and_sees_the_other_writes() {
        let dir = std::env::temp_dir().join(format!("talaria-kept-{}", std::process::id()));
        let first = dir.join("first.db");
        let second = dir.join("second.db");
        {
            let (reads, writes) = (Kept::new(), Kept::new());
            assert_eq!(
                writes.with(first.clone(), |s| s.record_url_hit("https://a.example")),
                Some(())
            );
            let hits = |path: &PathBuf| {
                reads
                    .with(path.clone(), |s| s.recent_urls("example", 5))
                    .map(|rows| rows.len())
                    .unwrap_or_default()
            };
            assert_eq!(hits(&first), 1, "the read connection sees the write");
            assert_eq!(hits(&second), 0, "a new path opens its own database");
            assert_eq!(hits(&first), 1, "and the first is still there");
        }
        // Both connections are closed here, so Windows can delete the files.
        std::fs::remove_dir_all(&dir).expect("the test databases are closed");
    }
}

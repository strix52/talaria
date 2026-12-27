//! The query path: ranked results from the engine, usage recording, and the
//! reload that refreshes everything the config feeds.

use crate::state::AppState;
use look_engine::config::RuntimeConfig;
use serde::Serialize;
use std::sync::{OnceLock, mpsc};
use std::time::{SystemTime, UNIX_EPOCH};

/// camelCase for the frontend. Every field predating it is one lowercase word,
/// so the rename only reaches the ones added since.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub path: String,
    pub score: i64,
    /// What the row declared, which beats its block's icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// When the row was last opened through Talaria, for the preview's "Last used".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_at_unix_s: Option<i64>,
}

#[derive(Serialize)]
pub struct SearchPayload {
    pub count: usize,
    pub results: Vec<SearchResult>,
}

#[derive(Serialize)]
pub struct UsageResult {
    pub ok: bool,
    pub error: Option<String>,
}

const DEFAULT_SEARCH_LIMIT: u32 = 40;
const MAX_SEARCH_LIMIT: u32 = 100;
pub fn search(state: &AppState, query: &str, limit: u32) -> SearchPayload {
    let max = if limit == 0 {
        DEFAULT_SEARCH_LIMIT
    } else {
        limit.min(MAX_SEARCH_LIMIT)
    } as usize;

    // Kept until a save or reload drops it, so the Settings switch applies
    // without a restart and a keystroke does not walk the config.
    let files = state.quick_files();
    let scored = state.with_engine(|engine| engine.search_quick(query, max, &files));

    let results: Vec<SearchResult> = scored
        .into_iter()
        .map(|(candidate, score)| SearchResult {
            id: candidate.id.to_string(),
            kind: candidate.kind.as_str().to_string(),
            title: candidate.title.to_string(),
            subtitle: candidate.subtitle.as_deref().map(str::to_string),
            path: candidate.path.to_string(),
            score,
            icon: candidate.icon.as_deref().map(str::to_string),
            last_used_at_unix_s: candidate.last_used_at_unix_s,
        })
        .collect();

    SearchPayload {
        count: results.len(),
        results,
    }
}
#[derive(Debug, PartialEq, Eq)]
struct UsageWrite {
    candidate_id: String,
    action: String,
    pick_key: Option<String>,
}

enum UsageMessage {
    Write(UsageWrite),
    Flush(mpsc::Sender<()>),
}

static USAGE_WRITER: OnceLock<UsageWriter> = OnceLock::new();

/// Serialises usage and query-pick persistence onto one background thread so
/// launches update in-memory ranking immediately without stalling the UI on
/// SQLite locks or disk I/O.
struct UsageWriter {
    tx: Option<mpsc::Sender<UsageMessage>>,
}

impl UsageWriter {
    fn spawn(mut write_fn: impl FnMut(UsageWrite) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("look-usage-writer".into())
            .spawn(move || {
                while let Ok(message) = rx.recv() {
                    match message {
                        UsageMessage::Write(item) => write_fn(item),
                        UsageMessage::Flush(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            }) {
            Ok(_) => Self { tx: Some(tx) },
            Err(err) => {
                eprintln!("usage writer thread failed to start: {err}");
                Self { tx: None }
            }
        }
    }

    fn enqueue(&self, item: UsageWrite) {
        if let Some(tx) = &self.tx
            && tx.send(UsageMessage::Write(item)).is_err()
        {
            eprintln!("usage writer stopped before accepting a write");
        }
    }
}

fn persist_usage(item: UsageWrite) {
    if crate::kept_store::write(|store| {
        let usage = store.record_usage_event(&item.candidate_id, &item.action);
        let pick = item.pick_key.as_deref().map_or(Ok(()), |key| {
            store.record_query_pick(key, &item.candidate_id)
        });
        usage.and(pick)
    })
    .is_none()
    {
        eprintln!("could not persist launch history");
    }
}

fn enqueue_usage_write(item: UsageWrite) {
    USAGE_WRITER
        .get_or_init(|| UsageWriter::spawn(persist_usage))
        .enqueue(item);
}

/// Finish queued usage writes after the UI event loop has stopped.
pub fn flush_usage_writes() {
    if let Some(tx) = USAGE_WRITER.get().and_then(|writer| writer.tx.as_ref()) {
        let (done, result) = mpsc::channel();
        if tx.send(UsageMessage::Flush(done)).is_ok() {
            let _ = result.recv();
        }
    }
}

pub fn record_usage(state: &AppState, candidate_id: &str, action: &str) -> UsageResult {
    record_usage_for_query(state, candidate_id, action, "")
}

/// `record_usage`, plus the line typed before the launch, so the same query
/// (or a prefix of it) ranks this row first next time. An empty `query`
/// records the launch alone.
pub fn record_usage_for_query(
    state: &AppState,
    candidate_id: &str,
    action: &str,
    query: &str,
) -> UsageResult {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    if action.parse::<look_engine::UsageAction>().is_err() {
        return UsageResult {
            ok: false,
            error: Some(format!("Invalid action: {action}")),
        };
    }

    // A drilled row is never written to `candidates`, which the `usage_events`
    // foreign key requires, so there is nothing to record. Reporting a failure
    // would show a storage error for behaving as designed.
    if look_engine::sources::is_drilled_row(candidate_id) {
        return UsageResult {
            ok: true,
            error: None,
        };
    }

    let (found, pick_key) = state.with_engine_mut(|engine| {
        let found = engine.record_usage_in_memory(candidate_id, now);
        let key = found
            .then(|| engine.record_query_pick_in_memory(query, candidate_id, now))
            .flatten();
        (found, key)
    });

    if found {
        enqueue_usage_write(UsageWrite {
            candidate_id: candidate_id.to_owned(),
            action: action.to_owned(),
            pick_key,
        });
    }

    UsageResult {
        ok: found,
        error: if found {
            None
        } else {
            Some(format!("Candidate not found: {candidate_id}"))
        },
    }
}

/// Reload is the one refresh gesture: config, then the `run` blocks, then the
/// index.
///
/// A user's `run` block is a process, so the shell keeps this off its request
/// thread. Returns what the blocks did, so a script that broke says so rather
/// than quietly producing no rows. `rebind` re-binds the shell's hotkey, in
/// case the config moved it: it runs as soon as the fresh config is readable,
/// not after the blocks, which can take seconds. A shell whose binding must
/// happen on its UI thread passes a no-op and re-binds when this returns.
pub fn reload_config(
    state: &'static AppState,
    rebind: impl FnOnce(),
) -> look_engine::sources::RefreshOutcome {
    // The engine caches the parsed `~/.talaria/config` across calls (skips a disk
    // read on every refresh). When the user explicitly reloads, drop the cache
    // so the next bootstrap picks up their edits.
    RuntimeConfig::invalidate_cache();
    crate::config::invalidate_cache();
    state.forget_quick_files();
    // The roots and skip rules may have moved.
    state.restart_watchers();
    rebind();
    crate::connectors::start(state);
    // Before the index pass, never after: the pass reads the rows these blocks
    // write, and the other order indexes the previous run's.
    let sources = look_engine::sources::refresh_run_blocks();
    // Run rows land where no watcher covers, so nothing else marks them dirty.
    if sources.changed {
        state.force_index_refresh();
    } else {
        state.request_index_refresh();
    }
    sources
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn usage_writer_persists_in_fifo_order_off_the_calling_thread() {
        let caller = std::thread::current().id();
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let (out_tx, out_rx) = mpsc::channel();
        let mut first = true;
        let writer = UsageWriter::spawn(move |item| {
            if first {
                first = false;
                let _ = gate_rx.recv();
            }
            let _ = out_tx.send((std::thread::current().id(), item));
        });

        let a = UsageWrite {
            candidate_id: "app:a".into(),
            action: "open_app".into(),
            pick_key: Some("a".into()),
        };
        let b = UsageWrite {
            candidate_id: "app:b".into(),
            action: "open_app".into(),
            pick_key: None,
        };

        // Enqueueing returns immediately even while the worker is blocked on
        // an earlier write.
        writer.enqueue(UsageWrite {
            candidate_id: a.candidate_id.clone(),
            action: a.action.clone(),
            pick_key: a.pick_key.clone(),
        });
        writer.enqueue(UsageWrite {
            candidate_id: b.candidate_id.clone(),
            action: b.action.clone(),
            pick_key: b.pick_key.clone(),
        });
        gate_tx.send(()).unwrap();

        let (thread_a, got_a) = out_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let (thread_b, got_b) = out_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(thread_a, caller);
        assert_eq!(thread_a, thread_b);
        assert_eq!(got_a, a);
        assert_eq!(got_b, b);
    }
}

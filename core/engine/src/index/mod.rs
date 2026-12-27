use crate::BootstrapScope;
use crate::config::RuntimeConfig;
mod apps;
mod files;
mod run_cache;
mod settings;
mod sources;

pub use files::{FileChanges, FileScope, file_changes};
pub use run_cache::{
    CACHE_DIR_ENV as ROWS_CACHE_DIR_ENV, clear as clear_run_rows, holds as run_cache_holds,
    sweep as sweep_run_cache, write as store_run_rows, write_counted as store_counted_rows,
};
pub use sources::declared_blocks;

use look_indexing::{Candidate, CandidateIdKind};
use std::collections::HashSet;
use std::sync::mpsc;
use std::thread;

const INDEX_CHANNEL_CAPACITY: usize = 2048;

pub(super) const APP_CANDIDATE_ID_PREFIX: &str = CandidateIdKind::PREFIX_APP;
pub(super) const FILE_CANDIDATE_ID_PREFIX: &str = CandidateIdKind::PREFIX_FILE;
pub(super) const FOLDER_CANDIDATE_ID_PREFIX: &str = CandidateIdKind::PREFIX_FOLDER;
pub(super) const SETTINGS_CANDIDATE_ID_PREFIX: &str = CandidateIdKind::PREFIX_SETTING;

pub struct CandidateDiscoveryStream {
    pub rx: mpsc::Receiver<Candidate>,
    producer_handle: thread::JoinHandle<Result<Vec<String>, String>>,
}

pub fn discover_candidates_stream(config: &RuntimeConfig) -> CandidateDiscoveryStream {
    discover_candidates_stream_scoped(config, BootstrapScope::ALL)
}

/// Like `discover_candidates_stream`, but only spawns the sub-discoveries selected
/// by `scope`. Sources whose flag is `false` are skipped entirely - no walker is
/// spawned and no candidates are emitted for them.
pub fn discover_candidates_stream_scoped(
    config: &RuntimeConfig,
    scope: BootstrapScope,
) -> CandidateDiscoveryStream {
    let (tx, rx) = mpsc::sync_channel(INDEX_CHANNEL_CAPACITY);
    let config = config.clone();
    let producer_handle = thread::spawn(move || {
        let files_handle = if scope.files {
            let files_config = config.clone();
            let files_tx = tx.clone();
            Some(thread::spawn(move || {
                files::discover_local_files_and_folders(&files_config, files_tx)
            }))
        } else {
            None
        };

        if scope.apps {
            apps::discover_installed_apps(&config, tx.clone());
        }
        if scope.settings {
            settings::discover_system_settings_entries(config.localized_app_names, tx.clone());
        }
        if scope.sources {
            sources::discover_user_sources(tx.clone());
        }
        drop(tx);

        match files_handle {
            Some(handle) => handle
                .join()
                .map_err(|err| format!("file worker panicked: {err:?}")),
            None => Ok(Vec::new()),
        }
    });

    CandidateDiscoveryStream {
        rx,
        producer_handle,
    }
}

impl CandidateDiscoveryStream {
    pub fn into_parts(
        self,
    ) -> (
        mpsc::Receiver<Candidate>,
        thread::JoinHandle<Result<Vec<String>, String>>,
    ) {
        (self.rx, self.producer_handle)
    }

    pub fn finish(self) {
        drop(self.rx);
        let _ = finish_discovery(self.producer_handle);
    }
}

pub fn discover_candidates(config: &RuntimeConfig) -> Vec<Candidate> {
    let (rx, producer_handle) = discover_candidates_stream(config).into_parts();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    // Deduplicate centrally while receiving streamed candidates from all sources.
    for candidate in rx {
        if seen.insert(candidate.id.clone()) {
            out.push(candidate);
        }
    }

    let _ = finish_discovery(producer_handle);

    out
}

pub(super) fn finish_discovery(
    producer: thread::JoinHandle<Result<Vec<String>, String>>,
) -> Result<Vec<String>, String> {
    let result = producer
        .join()
        .map_err(|err| format!("index producer panicked: {err:?}"))
        .and_then(|result| result);
    if let Err(err) = &result {
        eprintln!("look index: {err}");
    }
    result
}

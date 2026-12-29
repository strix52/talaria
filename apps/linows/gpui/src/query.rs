//! One query in, the rows out. Plain search is the engine, the pinned
//! folders, the inline calculator and the URL rows, in the order the
//! launcher displays them. Runs off the UI thread because search reads SQLite.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use linows_backend::look_engine::{QueryEngine, QuickFiles, config::RuntimeConfig};
use linows_backend::look_storage::SqliteStore;
use linows_backend::{calc, files, search, weburl};

use crate::modes::{self, Mode};
use crate::rows::{self, Row};
use crate::{actions, blocks, state};

/// The engine's cap; the list scrolls past the first screenful.
const SEARCH_LIMIT: u32 = 40;
const RECENT_URL_LIMIT: u32 = 5;

pub fn explain(query: &str) -> Result<(), String> {
    if query.trim().is_empty() {
        return Err("Enter a nonempty query. Usage: talaria --explain \"<query>\"".into());
    }
    if Mode::of(query).0.is_menu() || crate::commands::inline_command(query).is_some() {
        return Err("This query takes a launcher menu or command path.".into());
    }

    let path = linows_backend::state::default_db_path();
    if !path.try_exists().map_err(|err| err.to_string())? {
        return Err(format!("No saved search index at {}.", path.display()));
    }
    let (candidates, picks) = SqliteStore::read_search_index(&path).map_err(|err| {
        format!(
            "Could not read the search index at {}: {err}",
            path.display()
        )
    })?;
    if candidates.is_empty() {
        return Err(format!(
            "The saved search index at {} is empty.",
            path.display()
        ));
    }
    let config = RuntimeConfig::load_read_only();
    let files = QuickFiles::from_config(&config);
    let mut engine = QueryEngine::new_with_config(candidates, &config);
    engine.load_query_picks(&picks);
    let matches = engine.explain_quick(query, SEARCH_LIMIT as usize, 10, &files)?;

    println!("Launcher quick search for {query:?} (saved index, indexed rows only)");
    if matches.is_empty() {
        println!("No indexed matches.");
    }
    for (index, row) in matches.iter().enumerate() {
        println!(
            "{}. {} [{}]  score={}  tier={}",
            index + 1,
            row.candidate.title,
            row.candidate.id,
            row.score,
            row.tier,
        );
        println!(
            "   {}={:+} ranking={:+} kind={:+} source={:+} query-kind={:+} path-depth={:+} pick={:+} rerank={:+} quick-file={:+}",
            row.text_match,
            row.base,
            row.ranking,
            row.kind_bias,
            row.source_bias,
            row.query_kind_penalty,
            row.path_depth_penalty,
            row.pick_boost,
            row.rerank_bonus,
            row.quick_file_adjustment,
        );
    }
    Ok(())
}

/// The home folders the search pins, read once: they do not move while the
/// launcher runs.
fn quick_folders() -> &'static [(String, String)] {
    static FOLDERS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    FOLDERS.get_or_init(|| {
        files::get_quick_folders()
            .into_iter()
            .map(|f| (f.title, f.path))
            .collect()
    })
}

/// The ticket of the newest search asked for.
static NEWEST: AtomicU64 = AtomicU64::new(0);
/// Held by the one search running. A search costs a few ms and cannot be
/// stopped once it starts, so at a short typing debounce overlapping ones
/// would only queue up on SQLite and the CPU.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A place in line for a search; asking for one makes every older ticket
/// stale.
pub fn ticket() -> u64 {
    NEWEST.fetch_add(1, Ordering::SeqCst) + 1
}

/// [`run`], one search at a time. A search whose ticket went stale while it
/// waited for its turn returns `None` without running: a newer one answers.
pub fn run_newest(ticket: u64, query: &str) -> Option<Vec<Row>> {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    (NEWEST.load(Ordering::SeqCst) == ticket).then(|| run(query))
}

pub fn run(query: &str) -> Vec<Row> {
    // Only asked where the empty query lists the index: the engine's ranking
    // of everything, as the webview's `performSearch('')`.
    if query.trim().is_empty() {
        return search::search(state(), "", SEARCH_LIMIT)
            .results
            .into_iter()
            .map(dress)
            .collect();
    }
    let (mode, term) = Mode::of(query);
    match mode {
        Mode::PrefixMenu => modes::prefix_rows(term),
        Mode::CommandMenu => modes::command_rows(term),
        Mode::Recent => search::search(state(), query, SEARCH_LIMIT)
            .results
            .into_iter()
            .map(Row::from_engine)
            .collect(),
        Mode::Search => plain(query),
    }
}

/// A block's row says which block, and wears what it declared.
fn dress(mut result: linows_backend::search::SearchResult) -> Row {
    let own_icon = result.icon.take();
    let mut row = Row::from_engine(result);
    if let Some(block) = actions::block_id_of(&row.id).map(str::to_string) {
        let catalog = blocks::get();
        row.dress_source(
            catalog.name(&block),
            own_icon.as_deref(),
            catalog.icon(&block),
            catalog.home.as_deref(),
        );
    }
    row
}

fn plain(query: &str) -> Vec<Row> {
    let local: Vec<Row> = search::search(state(), query, SEARCH_LIMIT)
        .results
        .into_iter()
        .map(dress)
        .collect();
    let mut rows = rows::prepend_quick_folders(local, query, quick_folders());
    // The engine's own scopes (`a"`, `f"`, `d"`, `r"`, `:files`) asked for one
    // kind of thing: no URL or calc rows.
    if query.trim_start().contains('"') || modes::is_files_command(query.trim_start()) {
        return rows;
    }

    rows = rows::merge_by_score(rows, modes::search_command_rows(query));

    let trimmed = query.trim();
    let live = weburl::classify_url(query);
    let recents: Vec<Row> = weburl::recent_urls(trimmed, RECENT_URL_LIMIT)
        .into_iter()
        .filter(|e| live.as_ref().is_none_or(|m| m.url != e.url))
        .map(|e| Row::url(&e.url, rows::WEB_URL_RECENT_SUBTITLE, e.score))
        .collect();
    rows = rows::merge_by_score(rows, recents);
    if let Some(m) = live {
        rows = rows::place_url_row(
            Row::url(&m.url, rows::WEB_URL_OPEN_SUBTITLE, 0),
            m.tier,
            rows,
        );
    }
    // Above everything and takes the selection: an expression is a question,
    // and the answer outranks a file that fuzzy-matched some of its digits.
    if let Some(answer) = calc::calc_inline(query) {
        rows.insert(0, Row::calc(trimmed, answer));
    }
    prepend_settings(&mut rows, trimmed);
    rows
}

fn prepend_settings(rows: &mut Vec<Row>, query: &str) {
    if ["settings", "talaria settings", "preferences", "config"]
        .iter()
        .any(|alias| query.eq_ignore_ascii_case(alias))
    {
        rows.insert(0, Row::settings());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_aliases_put_talaria_settings_first() {
        for alias in ["settings", "Talaria Settings", "preferences", "config"] {
            let mut rows = vec![Row::url("https://example.com", "", i64::MAX)];
            prepend_settings(&mut rows, alias);
            assert_eq!(rows[0].title, "Settings");
            assert_eq!(rows[0].kind_label, "Talaria");
            assert!(matches!(rows[0].open, crate::rows::Open::Settings));
        }

        let mut rows = Vec::new();
        prepend_settings(&mut rows, "network settings");
        assert!(rows.is_empty());
    }

    #[test]
    fn a_search_that_went_stale_before_its_turn_never_runs() {
        let older = ticket();
        let _newer = ticket();
        assert!(run_newest(older, "anything").is_none());
    }
}

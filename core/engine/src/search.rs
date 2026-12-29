use crate::config::*;
use crate::query::ParsedQuery;
use crate::scoring::{
    ScoredMatch, contains_match_score, contains_query_terms, default_browse_score, finalize_top_k,
    kind_bias, looks_like_settings_query, path_depth_penalty, path_match_score, push_top_k,
    query_kind_penalty_with_settings_flag,
};
use crate::{IndexedCandidate, QueryEngine, search_letters};
use look_indexing::{Candidate, CandidateIdKind, CandidateKind};
use look_matching::{
    PreparedQuery, TypoMatch, fuzzy_quality_bonus_prepared, fuzzy_score_prepared, prepare_query,
    typo_match_prepared,
};
use look_ranking::rank_score;
use regex::RegexBuilder;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

const RERANK_POOL_MULTIPLIER: usize = 4;
const RERANK_TOP_N: usize = 80;
const RERANK_MIN_QUERY_CHARS: usize = 3;
const REGEX_SIZE_LIMIT_BYTES: usize = 1024 * 1024;
const SCORE_ALIAS_TITLE_MATCH: i64 = 1_520;
const SCORE_ALIAS_SUBTITLE_MATCH: i64 = 1_260;
/// How much wider than `limit` to search when source rows may shadow walker
/// rows. Only source blocks pointed inside a scan root can shadow anything, so
/// every row being a duplicate is not a real shape; 2x absorbs it and costs one
/// extra pass over an already-bounded heap.
const SHADOW_OVERFETCH: usize = 2;

/// How many files plain search shows at most, all of them below every other
/// row.
pub const QUICK_FILE_LIMIT: usize = 3;
/// The folders plain search takes its few files from.
const QUICK_FILE_FOLDERS: [&str; 2] = ["Desktop", "Downloads"];

/// What plain search may show of the file walker's rows. Apps, shortcuts,
/// settings and a block's own rows rank as they always did; a file or folder
/// the walker found shows only from these folders, at most
/// [`QUICK_FILE_LIMIT`] of them, and never above another row. `:files`, `f"`
/// and `d"` are where every indexed file is searched.
#[derive(Clone, Debug, Default)]
pub struct QuickFiles {
    /// Lowercase, `/`-separated, each ending in `/`. Empty: no files.
    roots: Vec<String>,
}

impl QuickFiles {
    /// Files from inside these folders, and their subfolders.
    pub fn from_roots<S: AsRef<str>>(roots: &[S]) -> Self {
        let mut roots: Vec<String> = roots
            .iter()
            .map(|root| {
                let mut root = comparable_path(root.as_ref());
                if !root.ends_with('/') {
                    root.push('/');
                }
                root
            })
            .collect();
        roots.sort();
        roots.dedup();
        Self { roots }
    }

    /// Desktop and Downloads, wherever the config's scan roots put them (a
    /// OneDrive-backed Desktop included), unless the config turned files off.
    pub fn from_config(config: &RuntimeConfig) -> Self {
        if !config.quick_search_files {
            return Self::default();
        }
        let mut roots: Vec<String> = config
            .file_scan_roots
            .iter()
            .filter(|root| is_quick_root(root))
            .cloned()
            .collect();
        if let Some(home) = user_home_dir() {
            roots.extend(QUICK_FILE_FOLDERS.iter().map(|folder| {
                std::path::Path::new(&home)
                    .join(folder)
                    .to_string_lossy()
                    .into_owned()
            }));
        }
        Self::from_roots(&roots)
    }

    /// Whether plain search may score `candidate` at all.
    fn admits(&self, candidate: &IndexedCandidate) -> bool {
        let Some(path) = &candidate.walker_path else {
            return true;
        };
        self.roots
            .iter()
            .any(|root| path.starts_with(root.as_str()))
    }
}

/// Whether a scan root is a Desktop or Downloads folder, wherever it is.
pub(crate) fn is_quick_root(root: &str) -> bool {
    let root = comparable_path(root);
    let name = root.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    QUICK_FILE_FOLDERS
        .iter()
        .any(|folder| folder.eq_ignore_ascii_case(name))
}

/// A file or folder the file walker found, as opposed to an app, a setting or
/// a row a block declared.
pub(crate) fn is_walker_row(candidate: &Candidate) -> bool {
    matches!(candidate.kind, CandidateKind::File | CandidateKind::Folder)
        && !QueryEngine::is_source_row(candidate)
}

pub(super) fn comparable_path(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// The walker rows quick search keeps before the shadow drop: the cap, with
/// room for a file a source row stands in for.
const QUICK_FILE_POOL: usize = QUICK_FILE_LIMIT * SHADOW_OVERFETCH;

/// The ranked rows, then quick search's own pool of files.
fn with_files(mut ranked: Vec<(u32, i64)>, files: Vec<(u32, i64)>) -> Vec<(u32, i64)> {
    ranked.extend(files);
    ranked
}

fn top_limit(mut ranked: Vec<(u32, i64)>, limit: usize) -> Vec<(u32, i64)> {
    ranked.truncate(limit);
    ranked
}

/// Score contributions for one indexed result in launcher quick search.
#[derive(Debug)]
pub struct ExplainedMatch<'a> {
    pub candidate: &'a Candidate,
    pub score: i64,
    pub tier: &'static str,
    pub text_match: &'static str,
    pub base: i64,
    pub ranking: i64,
    pub kind_bias: i64,
    pub source_bias: i64,
    pub query_kind_penalty: i64,
    pub path_depth_penalty: i64,
    pub pick_boost: i64,
    pub rerank_bonus: i64,
    pub quick_file_adjustment: i64,
}

struct TextQuery<'a> {
    prepared: PreparedQuery<'a>,
    has_path_hint: bool,
    query_letters: u64,
    contains_terms: Vec<&'a str>,
    settings_query: bool,
    alias_terms: Option<&'a Vec<String>>,
    pick_boosts: HashMap<u32, i64>,
}

impl TextQuery<'_> {
    #[inline]
    fn admits_mask(&self, mask: u64) -> bool {
        mask >> 32 != 0 || mask & self.query_letters == self.query_letters
    }

    #[inline]
    fn pick_boost(&self, idx: usize) -> i64 {
        self.pick_boosts.get(&(idx as u32)).copied().unwrap_or(0)
    }
}

struct TextMatches([Option<i64>; 6]);

impl TextMatches {
    #[inline]
    fn base(&self) -> Option<i64> {
        self.0.into_iter().flatten().max()
    }

    #[inline]
    fn literal(&self, candidate: &IndexedCandidate, query: &str) -> bool {
        self.0[2].is_some()
            || self.0[4].is_some()
            || candidate
                .keywords_search
                .as_deref()
                .is_some_and(|keywords| keywords.contains(query))
    }

    fn winner(&self, score: i64) -> &'static str {
        const LABELS: [&str; 6] = ["title", "subtitle", "contains", "path", "alias", "keywords"];
        // max() chooses the last tied match.
        let index = self
            .0
            .iter()
            .rposition(|part| *part == Some(score))
            .unwrap();
        LABELS[index]
    }
}

fn typo_base(typo: TypoMatch) -> i64 {
    match typo {
        TypoMatch::Title => 1_100,
        TypoMatch::Word => 1_025,
        TypoMatch::Prefix => 950,
    }
}

impl QueryEngine {
    fn has_term_boundary_match(haystack: &str, term: &str) -> bool {
        if term.is_empty() {
            return false;
        }

        for (start, _) in haystack.match_indices(term) {
            let end = start + term.len();
            let left_ok = haystack[..start]
                .chars()
                .next_back()
                .is_none_or(|ch| !ch.is_alphanumeric());
            let right_ok = haystack[end..]
                .chars()
                .next()
                .is_none_or(|ch| !ch.is_alphanumeric());
            if left_ok && right_ok {
                return true;
            }
        }

        false
    }
    fn alias_terms_for_query<'a>(
        &'a self,
        normalized_query: &str,
        kind_filter: Option<&CandidateKind>,
    ) -> Option<&'a Vec<String>> {
        if normalized_query.is_empty() {
            return None;
        }

        if let Some(kind) = kind_filter
            && *kind != CandidateKind::App
        {
            return None;
        }

        self.search_aliases.get(normalized_query)
    }

    fn alias_match_score(
        alias_terms: &[String],
        title_search: &str,
        subtitle_search: Option<&str>,
    ) -> Option<i64> {
        let mut best = None;
        for term in alias_terms {
            if Self::has_term_boundary_match(title_search, term) {
                best = Some(best.unwrap_or(0).max(SCORE_ALIAS_TITLE_MATCH));
            }

            if subtitle_search.is_some_and(|subtitle| Self::has_term_boundary_match(subtitle, term))
            {
                best = Some(best.unwrap_or(0).max(SCORE_ALIAS_SUBTITLE_MATCH));
            }
        }
        best
    }

    /// Both narrowings a query can carry, checked before a candidate is scored
    /// rather than after. A scope that filtered the ranked list instead would
    /// lose its block's rows to the cutoff on any common word.
    fn passes(
        candidate: &crate::IndexedCandidate,
        kind_filter: Option<&CandidateKind>,
        scope: Option<&str>,
    ) -> bool {
        kind_filter.is_none_or(|kind| &candidate.candidate.kind == kind)
            && scope.is_none_or(|block| {
                CandidateIdKind::source_id_of(&candidate.candidate.id) == Some(block)
            })
    }

    fn search_empty_query(
        &self,
        kind_filter: Option<&CandidateKind>,
        scope: Option<&str>,
        limit: usize,
    ) -> Vec<(u32, i64)> {
        // Empty-query mode is a browse ranking pass: usage + recency, no text matching.
        let now_unix_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let mut top = BinaryHeap::new();
        for (idx, candidate) in self.candidates.iter().enumerate() {
            if !Self::passes(candidate, kind_filter, scope) {
                continue;
            }
            let score = default_browse_score(&candidate.candidate, now_unix_s);
            push_top_k(
                &mut top,
                ScoredMatch::new(idx as u32, score, &candidate.candidate.title),
                limit,
            );
        }

        finalize_top_k(top)
    }

    pub(crate) fn search_files_indices(
        &self,
        filter: &crate::FileFilter,
        limit: usize,
    ) -> Vec<(u32, i64)> {
        if limit == 0 {
            return vec![];
        }
        let exts = extensions_for(&filter.categories);
        let want_folder = filter.categories.iter().any(|c| c == "folder");
        let only_folder = want_folder && filter.categories.iter().all(|c| c == "folder");
        let want_screenshot = filter.categories.iter().any(|c| c == "screenshot");
        // Extensions of every OTHER requested category, so a candidate that
        // satisfies one of them is not also forced through the screenshot gate.
        let other_exts: Vec<&'static str> = if want_screenshot {
            let others: Vec<String> = filter
                .categories
                .iter()
                .filter(|c| *c != "screenshot")
                .cloned()
                .collect();
            extensions_for(&others)
        } else {
            Vec::new()
        };
        let type_gated = !filter.categories.is_empty();
        let terms = filter.terms.trim().to_lowercase();

        let mut matches: Vec<(u32, i64)> = Vec::new();
        for (idx, c) in self.candidates.iter().enumerate() {
            let cand = &c.candidate;
            let is_file = cand.kind == CandidateKind::File;
            let is_folder = cand.kind == CandidateKind::Folder;
            if !is_file && !is_folder {
                continue; // apps and processes are never file-recall results
            }
            if only_folder && !is_folder {
                continue;
            }
            // A type-named query ("pdfs", "screenshots") means files, not folders.
            if type_gated && !want_folder && is_folder {
                continue;
            }
            if is_file && !exts.is_empty() && !exts.contains(&ext_of(&cand.path).as_str()) {
                continue;
            }
            // "screenshots" is a PATH heuristic, not an extension, so it must
            // gate only its own category: asking for "screenshots and pdfs"
            // must not drop every pdf whose path lacks the word.
            if want_screenshot && is_file {
                let p = cand.path.to_lowercase();
                let looks_like_screenshot = p.contains("screenshot") || p.contains("screen shot");
                let matches_other_category =
                    !other_exts.is_empty() && other_exts.contains(&ext_of(&cand.path).as_str());
                if !looks_like_screenshot && !matches_other_category {
                    continue;
                }
            }
            let recency = cand.fs_modified_at_unix_s.unwrap_or(0);
            if let (Some(start), Some(end)) = (filter.start, filter.end)
                && (recency < start || recency > end)
            {
                continue;
            }
            if !filter.locations.is_empty() {
                let path = cand.path.to_lowercase();
                let in_location = filter
                    .locations
                    .iter()
                    .any(|loc| location_folder(loc).is_some_and(|f| path.contains(f)));
                if !in_location {
                    continue;
                }
            }
            if !terms.is_empty()
                && !c.title_search.contains(&terms)
                && !cand.path.to_lowercase().contains(&terms)
            {
                continue;
            }
            matches.push((idx as u32, recency));
        }

        // Most-recent first; stable tie-break by title.
        matches.sort_by(|a, b| {
            b.1.cmp(&a.1).then_with(|| {
                self.candidates[a.0 as usize]
                    .candidate
                    .title
                    .cmp(&self.candidates[b.0 as usize].candidate.title)
            })
        });
        matches.truncate(limit);
        matches
    }

    fn search_recent_query(
        &self,
        normalized_query: &str,
        scope: Option<&str>,
        limit: usize,
    ) -> Vec<(u32, i64)> {
        // Recent view: files/folders the user has actually opened (last_used_at
        // set), most-recently-opened first. Apps and never-opened items are
        // excluded. Optional filter text narrows by title/path substring.
        let mut matches: Vec<(u32, i64)> = Vec::new();
        for (idx, candidate) in self.candidates.iter().enumerate() {
            if !Self::passes(candidate, None, scope) {
                continue;
            }
            let kind = &candidate.candidate.kind;
            if *kind != CandidateKind::File && *kind != CandidateKind::Folder {
                continue;
            }
            // Recency blends "opened through Look" (last_used) with "appeared/
            // changed on disk" (fs_modified) so freshly downloaded/captured files
            // surface even before the user opens them. Items with neither are out.
            let recency = match (
                candidate.candidate.last_used_at_unix_s,
                candidate.candidate.fs_modified_at_unix_s,
            ) {
                (Some(a), Some(b)) => a.max(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => continue,
            };
            if !normalized_query.is_empty()
                && !candidate.title_search.contains(normalized_query)
                && !candidate.path_search.contains(normalized_query)
            {
                continue;
            }
            matches.push((idx as u32, recency));
        }

        // Most recent first; tie-break by title for a stable order.
        matches.sort_by(|a, b| {
            b.1.cmp(&a.1).then_with(|| {
                let title_a = &self.candidates[a.0 as usize].candidate.title;
                let title_b = &self.candidates[b.0 as usize].candidate.title;
                title_a.cmp(title_b)
            })
        });
        matches.truncate(limit);
        matches
    }

    fn search_regex_query(
        &self,
        raw_query: Option<&String>,
        kind_filter: Option<&CandidateKind>,
        scope: Option<&str>,
        limit: usize,
    ) -> Vec<(u32, i64)> {
        // Invalid or oversized regex patterns fail closed to an empty result set.
        let Some(regex) = raw_query.and_then(|pattern| {
            RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(REGEX_SIZE_LIMIT_BYTES)
                .build()
                .ok()
        }) else {
            return vec![];
        };

        let mut top = BinaryHeap::new();
        for (idx, candidate) in self.candidates.iter().enumerate() {
            if !Self::passes(candidate, kind_filter, scope) {
                continue;
            }
            let title_match = regex.is_match(&candidate.candidate.title);
            let path_match = regex.is_match(&candidate.candidate.path);
            let subtitle_match = candidate
                .candidate
                .subtitle
                .as_ref()
                .is_some_and(|subtitle| regex.is_match(subtitle));

            if !(title_match || path_match || subtitle_match) {
                continue;
            }

            let regex_score = match (title_match, path_match, subtitle_match) {
                (true, true, _) => SCORE_REGEX_TITLE_AND_PATH,
                (true, false, _) => SCORE_REGEX_TITLE_ONLY,
                (false, true, _) => SCORE_REGEX_PATH_ONLY,
                (false, false, true) => SCORE_REGEX_SUBTITLE_ONLY,
                _ => SCORE_REGEX_PATH_ONLY,
            };

            let final_score = regex_score
                + kind_bias(&candidate.candidate)
                + self.source_bias(&candidate.candidate)
                + path_depth_penalty(&candidate.candidate);
            push_top_k(
                &mut top,
                ScoredMatch::new(idx as u32, final_score, &candidate.candidate.title),
                limit,
            );
        }

        finalize_top_k(top)
    }

    fn search_text_query(
        &self,
        normalized_query: &str,
        kind_filter: Option<&CandidateKind>,
        scope: Option<&str>,
        quick: Option<&QuickFiles>,
        limit: usize,
    ) -> Vec<(u32, i64)> {
        let query = self.text_query(normalized_query, kind_filter);
        let typos = self.text_typos(&query, kind_filter, scope);
        self.rank_text_query(&query, kind_filter, scope, quick, limit, &typos)
            .0
    }

    fn text_query<'a>(
        &'a self,
        normalized_query: &'a str,
        kind_filter: Option<&CandidateKind>,
    ) -> TextQuery<'a> {
        let has_path_hint = normalized_query.contains('/');
        TextQuery {
            prepared: prepare_query(normalized_query),
            has_path_hint,
            query_letters: if has_path_hint {
                0
            } else {
                u64::from(search_letters(normalized_query))
            },
            contains_terms: contains_query_terms(normalized_query),
            settings_query: looks_like_settings_query(normalized_query),
            alias_terms: self.alias_terms_for_query(normalized_query, kind_filter),
            pick_boosts: if self.query_picks.is_empty() {
                Default::default()
            } else {
                let now_unix_s = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                self.pick_boosts(normalized_query, now_unix_s)
            },
        }
    }

    fn text_typos(
        &self,
        query: &TextQuery<'_>,
        kind_filter: Option<&CandidateKind>,
        scope: Option<&str>,
    ) -> Vec<(usize, TypoMatch)> {
        let prepared_query = &query.prepared;
        let normalized_query = prepared_query.raw();
        let mut typos = Vec::new();
        if !query.has_path_hint
            && let Some(filter) = prepared_query.typo_filter()
        {
            for (idx, &mask) in self.search_masks.iter().enumerate() {
                if !filter.admits(mask) {
                    continue;
                }
                let candidate = &self.candidates[idx];
                if Self::passes(candidate, kind_filter, scope)
                    && !candidate.title_search.contains(normalized_query)
                    && let Some(typo) = typo_match_prepared(prepared_query, &candidate.title_search)
                {
                    typos.push((idx, typo));
                }
            }
        }

        typos
    }

    fn rank_text_query(
        &self,
        query: &TextQuery<'_>,
        kind_filter: Option<&CandidateKind>,
        scope: Option<&str>,
        quick: Option<&QuickFiles>,
        limit: usize,
        typos: &[(usize, TypoMatch)],
    ) -> (Vec<(u32, i64)>, bool) {
        // Keep typo scoring out of the main loop for queries without corrections.
        if typos.is_empty() {
            self.score_text_query::<false>(query, kind_filter, scope, quick, limit, typos)
        } else {
            self.score_text_query::<true>(query, kind_filter, scope, quick, limit, typos)
        }
    }

    fn score_text_query<const TYPOS: bool>(
        &self,
        query: &TextQuery<'_>,
        kind_filter: Option<&CandidateKind>,
        scope: Option<&str>,
        quick: Option<&QuickFiles>,
        limit: usize,
        typos: &[(usize, TypoMatch)],
    ) -> (Vec<(u32, i64)>, bool) {
        // Stage 1: fast retrieval over all candidates into a bounded top-K pool.
        let normalized_query = query.prepared.raw();
        let mut typos = typos.iter().copied().peekable();
        let mut top = BinaryHeap::new();
        let mut strong_top = BinaryHeap::new();
        let mut typo_top = BinaryHeap::new();
        // Quick search keeps the walker's rows in a pool of their own, so a
        // folder of matching files cannot crowd every app out of `top`.
        let mut files_top = BinaryHeap::new();
        let pool_limit = (limit.saturating_mul(RERANK_POOL_MULTIPLIER)).max(RERANK_TOP_N);

        for (idx, &mask) in self.search_masks.iter().enumerate() {
            if !query.admits_mask(mask) {
                continue;
            }
            let candidate = &self.candidates[idx];
            if !Self::passes(candidate, kind_filter, scope)
                || quick.is_some_and(|quick| !quick.admits(candidate))
            {
                continue;
            }
            let matches = Self::text_matches(query, candidate);
            let base = matches.base();
            // Learned: picked before after typing this (or a related) query.
            let pick_boost = query.pick_boost(idx);
            // Keep literal matches and learned picks ahead of corrections, even
            // when usage or source bias outweighs their text score difference.
            let literal = TYPOS && matches.literal(candidate, normalized_query);
            let strong = literal || (TYPOS && pick_boost > 0);
            let typo_score = if TYPOS {
                typos
                    .next_if(|&(index, _)| index == idx)
                    .filter(|_| !literal)
                    .map(|(_, typo)| typo_base(typo))
            } else {
                None
            };
            let Some(base) = typo_score.or(base) else {
                continue;
            };

            let ranked = rank_score(
                base,
                normalized_query,
                &candidate.candidate,
                &candidate.title_search,
            );
            let [kind, source, query_kind, depth] = self.text_biases(query, &candidate.candidate);
            let final_score = ranked + kind + source + query_kind + depth + pick_boost;
            let scored = ScoredMatch::new(idx as u32, final_score, &candidate.candidate.title);
            if quick.is_some() && is_walker_row(&candidate.candidate) {
                push_top_k(&mut files_top, scored, QUICK_FILE_POOL);
            } else if strong {
                push_top_k(&mut strong_top, scored, pool_limit);
            } else if typo_score.is_some() {
                push_top_k(&mut typo_top, scored, pool_limit);
            } else {
                push_top_k(&mut top, scored, pool_limit);
            }
        }

        let files = finalize_top_k(files_top);
        if typo_top.is_empty() {
            // Use the ordinary score order when there are no corrections.
            top.append(&mut strong_top);
            while top.len() > pool_limit {
                top.pop();
            }
            let mut ranked = finalize_top_k(top);
            self.rerank_text_matches(&query.prepared, &mut ranked, RERANK_TOP_N);
            return (with_files(top_limit(ranked, limit), files), false);
        }

        let mut ranked = finalize_top_k(strong_top);
        self.rerank_text_matches(&query.prepared, &mut ranked, RERANK_TOP_N);
        let remaining = RERANK_TOP_N.saturating_sub(ranked.len());
        ranked.extend(finalize_top_k(typo_top));
        let mut loose = finalize_top_k(top);
        self.rerank_text_matches(&query.prepared, &mut loose, remaining);
        ranked.extend(loose);
        (with_files(top_limit(ranked, limit), files), true)
    }

    #[inline]
    fn text_matches(query: &TextQuery<'_>, candidate: &IndexedCandidate) -> TextMatches {
        let normalized_query = query.prepared.raw();
        // Use precomputed normalized strings from IndexedCandidate.
        // This avoids normalize_for_search allocations in the hot loop.
        let title_score = fuzzy_score_prepared(&query.prepared, &candidate.title_search);
        // Settings subtitles carry the pane's aliases, and they used to be
        // scored only for settings-shaped queries. That left every alias
        // unreachable otherwise: `wifi` could not find Wi-Fi, because the
        // title normalizes to `wi-fi` and only the alias spells it joined.
        // The penalty in `query_kind_penalty_with_settings_flag` is what
        // keeps panes off unrelated queries, so the suppression only ever
        // cost reachability. The regex path never had it either.
        let subtitle_search = candidate.subtitle_search.as_deref();
        let subtitle_score = subtitle_search
            .as_ref()
            .and_then(|subtitle| fuzzy_score_prepared(&query.prepared, subtitle))
            .map(|value| value / 2);
        let contains_score = contains_match_score(
            normalized_query,
            &query.contains_terms,
            &candidate.title_search,
            subtitle_search,
        );
        // Scored like a subtitle, and for the same reason: it says where the
        // row came from, not what the row is.
        let keywords_score = candidate
            .keywords_search
            .as_deref()
            .and_then(|keywords| fuzzy_score_prepared(&query.prepared, keywords))
            .map(|value| value / 2);
        let path_score = if query.has_path_hint {
            path_match_score(normalized_query, &candidate.path_search)
        } else {
            None
        };
        let alias_score = query.alias_terms.and_then(|terms| {
            if candidate.candidate.kind == CandidateKind::App {
                // Alias boosts are app-only to avoid distorting file/folder
                // ranking.
                return Self::alias_match_score(terms, &candidate.title_search, subtitle_search);
            }
            // Except for a block's own rows, which is what a declared
            // `aliases` names. It reaches them through their keywords, so no
            // file's text is involved and no file's ranking moves.
            let keywords = candidate.keywords_search.as_deref()?;
            Self::alias_match_score(terms, keywords, None)
        });

        TextMatches([
            title_score,
            subtitle_score,
            contains_score,
            path_score,
            alias_score,
            keywords_score,
        ])
    }

    #[inline]
    fn text_biases(&self, query: &TextQuery<'_>, candidate: &Candidate) -> [i64; 4] {
        [
            kind_bias(candidate),
            self.source_bias(candidate),
            query_kind_penalty_with_settings_flag(query.settings_query, candidate),
            path_depth_penalty(candidate),
        ]
    }

    fn rerank_text_matches(
        &self,
        prepared_query: &PreparedQuery<'_>,
        ranked: &mut [(u32, i64)],
        budget: usize,
    ) {
        if prepared_query.len() < RERANK_MIN_QUERY_CHARS || budget == 0 {
            return;
        }
        // Stage 2: quality rerank only the leading window to keep latency bounded.
        // Two-stage retrieval:
        // 1) fast scorer over full candidate set
        // 2) quality rerank only on top-N candidates to keep latency predictable
        for entry in ranked.iter_mut().take(budget) {
            // Reuse the precomputed normalized title from IndexedCandidate rather
            // than re-normalizing here on every rerank.
            let title_search = &self.candidates[entry.0 as usize].title_search;
            entry.1 += fuzzy_quality_bonus_prepared(prepared_query, title_search);
        }

        ranked.sort_by(|a, b| {
            b.1.cmp(&a.1).then_with(|| {
                let title_a = &self.candidates[a.0 as usize].candidate.title;
                let title_b = &self.candidates[b.0 as usize].candidate.title;
                title_a.cmp(title_b)
            })
        });
    }

    /// Every match, ranked: what `f"`, `d"`, `r"` and the tests see.
    pub fn search_scored(&self, query: &str, limit: usize) -> Vec<(Candidate, i64)> {
        self.search_ranked(query, limit, None)
    }

    /// What the launcher's plain search shows: [`search_scored`], with the
    /// file walker's rows held to what `files` allows. A prefixed, scoped,
    /// regex or empty query is not plain search and ranks as it always did.
    ///
    /// [`search_scored`]: Self::search_scored
    pub fn search_quick(
        &self,
        query: &str,
        limit: usize,
        files: &QuickFiles,
    ) -> Vec<(Candidate, i64)> {
        self.search_ranked(query, limit, Some(files))
    }

    fn search_ranked(
        &self,
        query: &str,
        limit: usize,
        quick: Option<&QuickFiles>,
    ) -> Vec<(Candidate, i64)> {
        if limit == 0 {
            return vec![];
        }

        // `obsnote inv` searches obsnote's rows for `inv`. The rest of the
        // line is the query from here on, so everything below ranks it the
        // ordinary way and only the final filter knows a scope was named.
        let scoped = self.scoped(query);
        let query = scoped.map_or(query, |(_, rest)| rest);

        let parsed_query = ParsedQuery::from_input(query);
        let kind_filter = parsed_query.kind_filter.as_ref();

        // Shadowed rows are dropped AFTER ranking, so asking for exactly `limit`
        // and then filtering would return fewer rows than the caller asked for
        // and leave matches below the cutoff unshown. Over-fetch enough to
        // absorb the drops, filter, then truncate.
        let fetch = limit.saturating_mul(SHADOW_OVERFETCH).max(limit);
        let block = scoped.map(|(block, _)| block);
        // Only a plain line is quick search. A scope names a block, whose
        // own rows a cap on files would cut.
        let quick = quick.filter(|_| {
            kind_filter.is_none()
                && block.is_none()
                && !parsed_query.is_recent
                && !parsed_query.is_regex
                && !parsed_query.normalized_query.is_empty()
        });
        let indices = if parsed_query.is_recent {
            self.search_recent_query(&parsed_query.normalized_query, block, fetch)
        } else if parsed_query.normalized_query.is_empty() && !parsed_query.is_regex {
            self.search_empty_query(kind_filter, block, fetch)
        } else if parsed_query.is_regex {
            self.search_regex_query(parsed_query.raw_query.as_ref(), kind_filter, block, fetch)
        } else {
            self.search_text_query(
                &parsed_query.normalized_query,
                kind_filter,
                block,
                quick,
                fetch,
            )
        };

        // A line opening with an argument-taking block's word names that row
        // outright, so it leads whatever the text score made of the rest.
        // Not inside a scope: the rest of the line is what to match, and
        // pinning another block's row would put it above the scoped results.
        let named = scoped.is_none().then(|| self.arg_row(query)).flatten();
        let indices = match named.as_ref() {
            Some((named, _)) => {
                let named = *named;
                let mut pinned = vec![(named, crate::config::PIN_ARG_ROW)];
                pinned.extend(indices.into_iter().filter(|(idx, _)| *idx != named));
                pinned
            }
            None => indices,
        };

        // Shadowed rows go first, so a dropped file leaves its place to the
        // next file; then the files go last, after any pinned row too.
        // Materialize Candidates only for the final top-K - the hot scoring loop
        // kept everything as (index, score) pairs to avoid per-push clones.
        self.finish_ranked(indices, limit, quick.is_some())
            .into_iter()
            .map(|(idx, score)| {
                let mut candidate = self.candidates[idx as usize].candidate.clone();
                // The row says what it will do with the line, so Enter is not
                // a guess. Here, not in `search`: the compact payload the
                // shells read builds its rows straight from this.
                if let Some((named, arg)) = named.as_ref()
                    && *named == idx
                {
                    candidate.subtitle = Some(arg.clone().into());
                }
                (candidate, score)
            })
            .collect()
    }

    /// Explain the first `count` indexed rows from plain search at the live
    /// search `limit`. The limit affects the rerank pool and the file cap.
    pub fn explain_quick(
        &self,
        input: &str,
        limit: usize,
        count: usize,
        files: &QuickFiles,
    ) -> Result<Vec<ExplainedMatch<'_>>, &'static str> {
        let parsed = ParsedQuery::from_input(input);
        if parsed.is_regex {
            return Err("This query takes the regex search path.");
        }
        if parsed.is_recent {
            return Err("This query takes the recent files path.");
        }
        if parsed.kind_filter.is_some() {
            return Err("This query takes a filtered search path.");
        }
        if self.scoped(input).is_some() || self.arg_row(input).is_some() {
            return Err("This query takes a source scope or argument path.");
        }
        if parsed.normalized_query.is_empty() {
            return Err("Enter a nonempty search query.");
        }
        if limit == 0 || count == 0 {
            return Ok(Vec::new());
        }

        let query = self.text_query(&parsed.normalized_query, None);
        let typos = self.text_typos(&query, None, None);
        let (indices, tiered) = self.rank_text_query(
            &query,
            None,
            None,
            Some(files),
            limit.saturating_mul(SHADOW_OVERFETCH),
            &typos,
        );
        // The scoring loop walks the corrections in index order. If a row
        // fails admission before next_if, that correction stays at the head.
        let admitted_typos = typos
            .iter()
            .position(|&(idx, _)| {
                !query.admits_mask(self.search_masks[idx]) || !files.admits(&self.candidates[idx])
            })
            .unwrap_or(typos.len());
        let typos = &typos[..admitted_typos];

        self.finish_ranked(indices, limit, true)
            .into_iter()
            .take(count)
            .map(|(idx, score)| {
                let indexed = &self.candidates[idx as usize];
                let candidate = &indexed.candidate;
                let normalized = query.prepared.raw();
                let matches = Self::text_matches(&query, indexed);
                let literal = matches.literal(indexed, normalized);
                let typo = typos
                    .binary_search_by_key(&(idx as usize), |&(index, _)| index)
                    .ok()
                    .filter(|_| !literal)
                    .map(|at| typo_base(typos[at].1));
                let (text_match, base) = if let Some(base) = typo {
                    ("typo", base)
                } else {
                    let base = matches.base().ok_or("Could not explain the text score.")?;
                    (matches.winner(base), base)
                };
                let pick_boost = query.pick_boost(idx as usize);
                let is_file = is_walker_row(candidate);
                let tier = if is_file {
                    "quick file"
                } else if tiered && (literal || pick_boost > 0) {
                    "strong"
                } else if typo.is_some() {
                    "typo"
                } else {
                    "ordinary"
                };
                let ranked = rank_score(base, normalized, candidate, &indexed.title_search);
                let [
                    kind_bias,
                    source_bias,
                    query_kind_penalty,
                    path_depth_penalty,
                ] = self.text_biases(&query, candidate);
                // Quick files skip stage 2 and can only lose points in files_last.
                // For other rows, only stage 2 can change the first-stage score.
                let adjustment = score
                    - (ranked
                        + kind_bias
                        + source_bias
                        + query_kind_penalty
                        + path_depth_penalty
                        + pick_boost);
                Ok(ExplainedMatch {
                    candidate,
                    score,
                    tier,
                    text_match,
                    base,
                    ranking: ranked - base,
                    kind_bias,
                    source_bias,
                    query_kind_penalty,
                    path_depth_penalty,
                    pick_boost,
                    rerank_bonus: if is_file { 0 } else { adjustment },
                    quick_file_adjustment: if is_file { adjustment } else { 0 },
                })
            })
            .collect()
    }

    fn finish_ranked(
        &self,
        indices: Vec<(u32, i64)>,
        limit: usize,
        quick: bool,
    ) -> Vec<(u32, i64)> {
        let indices = self.drop_source_shadowed(indices);
        if quick {
            top_limit(self.files_last(indices, limit), limit)
        } else {
            top_limit(indices, limit)
        }
    }

    /// A folder source pointed inside a scan root produces a row for a path the
    /// file walker already indexed. Both are the same thing to the user, so only
    /// one may appear, and the source's row is the one that carries the source's
    /// name and its actions.
    pub(crate) fn drop_source_shadowed(&self, ranked: Vec<(u32, i64)>) -> Vec<(u32, i64)> {
        let source_paths: HashSet<&str> = ranked
            .iter()
            .map(|(idx, _)| &self.candidates[*idx as usize].candidate)
            .filter(|candidate| Self::is_source_row(candidate))
            .map(|candidate| candidate.path.as_ref())
            .collect();

        if source_paths.is_empty() {
            return ranked;
        }

        ranked
            .into_iter()
            .filter(|(idx, _)| {
                let candidate = &self.candidates[*idx as usize].candidate;
                Self::is_source_row(candidate) || !source_paths.contains(candidate.path.as_ref())
            })
            .collect()
    }

    /// The file walker's rows after every other row, [`QUICK_FILE_LIMIT`] at
    /// most and never more than half of `limit`, each scored below the row
    /// above it so a later merge by score (the shell's URL and command rows)
    /// cannot lift one back up.
    fn files_last(&self, ranked: Vec<(u32, i64)>, limit: usize) -> Vec<(u32, i64)> {
        let (files, mut rows): (Vec<_>, Vec<_>) = ranked
            .into_iter()
            .partition(|(idx, _)| is_walker_row(&self.candidates[*idx as usize].candidate));
        // Half the list at most, so a short list still ends on a file.
        let files = &files[..files.len().min(QUICK_FILE_LIMIT).min(limit / 2)];
        rows.truncate(limit.saturating_sub(files.len()));
        let mut floor = rows.last().map_or(i64::MAX, |(_, score)| *score);
        for &(idx, score) in files {
            floor = score.min(floor.saturating_sub(1));
            rows.push((idx, floor));
        }
        rows
    }

    pub(crate) fn is_source_row(candidate: &Candidate) -> bool {
        candidate.id.starts_with(CandidateIdKind::PREFIX_SOURCE)
    }
}

/// File extensions for each file-recall category (empty for `folder`).
fn extensions_for(categories: &[String]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for c in categories {
        let exts: &[&str] = match c.as_str() {
            "pdf" => &["pdf"],
            "image" | "screenshot" => &["png", "jpg", "jpeg", "heic", "gif", "tiff", "bmp", "webp"],
            "movie" => &["mp4", "mov", "m4v", "avi", "mkv", "webm"],
            "audio" => &["mp3", "m4a", "wav", "aac", "flac", "aiff"],
            "document" => &["doc", "docx", "pages", "txt", "rtf", "md", "odt"],
            "spreadsheet" => &["xls", "xlsx", "numbers", "csv", "ods"],
            "presentation" => &["ppt", "pptx", "key", "odp"],
            "archive" => &["zip", "tar", "gz", "rar", "7z", "dmg"],
            _ => &[],
        };
        out.extend_from_slice(exts);
    }
    out
}

/// Lowercased extension of the filename in `path` (empty when none).
fn ext_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, ext)) => ext.to_lowercase(),
        None => String::new(),
    }
}

/// Path fragment a location hint scopes to.
fn location_folder(loc: &str) -> Option<&'static str> {
    match loc {
        "downloads" => Some("/downloads/"),
        "desktop" => Some("/desktop/"),
        "documents" => Some("/documents/"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{QUICK_FILE_LIMIT, QueryEngine, QuickFiles};
    use crate::{FileChanges, config::RuntimeConfig};
    use look_indexing::{Candidate, CandidateKind};

    #[test]
    fn file_fingerprints_preserve_results_and_follow_file_changes() {
        let mut config = RuntimeConfig::default();
        config
            .search_aliases
            .insert("shortcut".into(), vec!["terminal".into()]);
        config
            .search_aliases
            .insert("switchboard".into(), vec!["aurorawork".into()]);
        let mut report = Candidate::new(
            "file:/desktop/report.txt",
            CandidateKind::File,
            "Café Quartz Report.txt",
            "/desktop/report.txt",
        );
        report.subtitle = Some("Ledger".into());
        let mut terminal = Candidate::new("app:terminal", CandidateKind::App, "", "");
        terminal.subtitle = Some("Terminal".into());
        let mut engine = QueryEngine::new_with_config(
            vec![
                report.clone(),
                Candidate::new(
                    "file:/desktop/vault/deep/clients/data.txt",
                    CandidateKind::File,
                    "Data.txt",
                    "/desktop/vault/deep/clients/data.txt",
                ),
                terminal,
                Candidate::new("app:opencode", CandidateKind::App, "OpenCode", ""),
                Candidate::new("src:aurorawork:alpha", CandidateKind::Action, "Alpha", ""),
                Candidate::new(
                    "folder:/archive/tokyo",
                    CandidateKind::Folder,
                    "東京ＡＢ",
                    "/archive/tokyo",
                ),
            ],
            &config,
        );
        for query in ["ledger", "quasar"] {
            engine.record_query_pick_in_memory(query, &report.id, now() + 60);
        }
        let quick = QuickFiles::from_roots(&["/desktop"]);
        let queries = [
            "",
            " ",
            "r",
            "z",
            ".",
            "CAFe",
            "cafe\u{301}",
            "LEDGER",
            "crr",
            "quartz ledger",
            "ledger quartz",
            "quartz\u{2003}ledger",
            "東京",
            "東京ab",
            "東京z",
            "f\"CAFE",
            "d\"東京",
            "a\"shortcut",
            "r\"(?i)quartz",
            "rc\"Quartz",
            ":files ledger",
            "/vault/clients/",
            "/desktop//vault/data",
            "quasar",
            "shortcut",
            "switchboard",
            "aurorawork",
            "opnecode",
            "opemcode",
            "quartz/ledger",
            "Renamed",
            "Zephyr",
        ];
        for (query, id) in [
            ("CAFe", &*report.id),
            ("ledger", &*report.id),
            ("quartz ledger", &*report.id),
            (
                "/vault/clients/",
                "file:/desktop/vault/deep/clients/data.txt",
            ),
            ("東京ab", "folder:/archive/tokyo"),
            ("shortcut", "app:terminal"),
            ("switchboard", "src:aurorawork:alpha"),
            ("aurorawork", "src:aurorawork:alpha"),
            ("opnecode", "app:opencode"),
        ] {
            assert!(
                engine
                    .search_scored(query, 20)
                    .iter()
                    .any(|(row, _)| &*row.id == id),
                "{query:?} should find {id}"
            );
        }
        assert!(engine.search_scored("quasar", 20).is_empty());
        assert_file_fingerprint_parity(&mut engine, &quick, &queries);

        report.title = "Renamed.txt".into();
        report.subtitle = None;
        engine.apply_file_changes(&FileChanges {
            rows: vec![
                report,
                Candidate::new(
                    "file:/desktop/new.txt",
                    CandidateKind::File,
                    "Zephyr.txt",
                    "/desktop/new.txt",
                ),
            ],
            ..Default::default()
        });
        assert_file_fingerprint_parity(&mut engine, &quick, &queries);
        engine.apply_file_changes(&FileChanges {
            gone: vec!["/desktop/report.txt".into()],
            ..Default::default()
        });
        assert_eq!(
            &*engine.search_scored("Zephyr", 20)[0].0.id,
            "file:/desktop/new.txt"
        );
        assert!(engine.search_scored("Renamed", 20).is_empty());
        assert_file_fingerprint_parity(&mut engine, &quick, &queries);
    }

    fn assert_file_fingerprint_parity(
        engine: &mut QueryEngine,
        quick: &QuickFiles,
        queries: &[&str],
    ) {
        let masks = engine.search_masks.clone();
        assert_eq!(
            masks,
            engine
                .candidates
                .iter()
                .map(super::IndexedCandidate::search_mask)
                .collect::<Vec<_>>()
        );
        let results = |engine: &QueryEngine, query, quick| {
            engine
                .search_ranked(query, 20, quick)
                .into_iter()
                .map(|(row, score)| (row.id, score))
                .collect::<Vec<_>>()
        };
        let filtered: Vec<_> = queries
            .iter()
            .map(|&query| {
                (
                    results(engine, query, None),
                    results(engine, query, Some(quick)),
                )
            })
            .collect();
        // Admit all text rows while keeping the original typo checks.
        for mask in &mut engine.search_masks {
            if *mask >> 32 == 0 {
                *mask = u64::from(u32::MAX);
            }
        }
        for (&query, (scored, quick_scored)) in queries.iter().zip(filtered) {
            assert_eq!(scored, results(engine, query, None), "{query:?}");
            assert_eq!(
                quick_scored,
                results(engine, query, Some(quick)),
                "quick {query:?}"
            );
        }
        engine.search_masks = masks;
    }

    fn typo_engine() -> QueryEngine {
        let mut shared = Candidate::new(
            "setting:shared",
            CandidateKind::App,
            "Shared experiences",
            "",
        );
        shared.subtitle = Some("System Settings open network control device".into());
        let mut about = Candidate::new("setting:about", CandidateKind::App, "About", "");
        about.subtitle = Some("System Settings settings info groups".into());
        QueryEngine::new(vec![
            Candidate::new("app:opencode", CandidateKind::App, "OpenCode", ""),
            Candidate::new("app:opencode-ui", CandidateKind::App, "OpenCode UI", ""),
            Candidate::new("app:settings", CandidateKind::App, "Settings", ""),
            Candidate::new("setting:theme", CandidateKind::App, "Theme Settings", ""),
            shared,
            about,
        ])
    }

    #[test]
    fn one_typo_in_a_name_beats_scattered_subtitle_matches() {
        let engine = typo_engine();
        for (query, title) in [
            ("opnecode", "OpenCode"),
            ("opncode", "OpenCode"),
            ("settigns", "Settings"),
            ("setings", "Settings"),
        ] {
            let results = engine.search_quick(query, 10, &QuickFiles::default());
            assert_eq!(results[0].0.title.as_ref(), title, "{query}");
        }
    }

    #[test]
    fn one_typo_keeps_correct_query_order() {
        let engine = typo_engine();
        for (query, first, second) in [
            ("opencode", "OpenCode", "OpenCode UI"),
            ("settings", "Settings", "Theme Settings"),
        ] {
            let results = engine.search_quick(query, 10, &QuickFiles::default());
            assert_eq!(results[0].0.title.as_ref(), first);
            assert_eq!(results[1].0.title.as_ref(), second);
        }
    }

    #[test]
    fn one_typo_ranks_below_literal_prefix_and_substring() {
        let engine = QueryEngine::new(vec![
            Candidate::new("app:opencode", CandidateKind::App, "OpenCode", ""),
            Candidate::new("app:prefix", CandidateKind::App, "Opnecode Tools", ""),
            Candidate::new("app:substring", CandidateKind::App, "Myopnecode", ""),
        ]);
        let results = engine.search_quick("opnecode", 10, &QuickFiles::default());
        let titles: Vec<_> = results.iter().map(|(row, _)| row.title.as_ref()).collect();
        assert_eq!(titles, ["Opnecode Tools", "Myopnecode", "OpenCode"]);
    }

    #[test]
    fn one_typo_ranks_below_a_configured_alias_unless_picked() {
        let mut config = RuntimeConfig::default();
        config
            .search_aliases
            .insert("opnecode".into(), vec!["terminal".into()]);
        let mut engine = QueryEngine::new_with_config(
            vec![
                Candidate::new("app:terminal", CandidateKind::App, "Terminal", ""),
                Candidate::new("app:opencode", CandidateKind::App, "OpenCode", ""),
                Candidate::new("app:opencode-ui", CandidateKind::App, "OpenCode UI", ""),
            ],
            &config,
        );
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        for _ in 0..10 {
            engine.record_query_pick_in_memory("opnecode", "app:opencode-ui", now);
        }
        let results = engine.search_scored("opnecode", 10);
        let titles: Vec<_> = results.iter().map(|(row, _)| row.title.as_ref()).collect();
        assert_eq!(titles, ["OpenCode UI", "Terminal", "OpenCode"]);
    }

    #[test]
    fn one_pick_still_beats_a_typo_match_nobody_picked() {
        let mut engine = typo_engine();
        engine.record_query_pick_in_memory("opnecode", "setting:shared", now());
        let results = engine.search_quick("opnecode", 10, &QuickFiles::default());
        assert_eq!(results[0].0.id.as_ref(), "setting:shared");
        assert_eq!(results[1].0.id.as_ref(), "app:opencode");
    }

    #[test]
    fn one_typo_ranks_below_the_rows_of_a_source_typed_by_name() {
        let engine = QueryEngine::new(vec![
            Candidate::new(
                "app:project",
                CandidateKind::App,
                "Project",
                "/apps/project",
            ),
            Candidate::new(
                "src:projects:alpha",
                CandidateKind::Folder,
                "Alpha",
                "/code/alpha",
            ),
        ]);
        let results = engine.search_quick("projects", 10, &QuickFiles::default());
        let titles: Vec<_> = results.iter().map(|(row, _)| row.title.as_ref()).collect();
        assert_eq!(titles, ["Alpha", "Project"]);
    }

    #[test]
    fn one_typo_leaves_unrelated_short_words_and_walker_rows_out() {
        let engine = QueryEngine::new(vec![
            Candidate::new("app:node", CandidateKind::App, "Node", ""),
            Candidate::new(
                "file:opencode",
                CandidateKind::File,
                "opencode.txt",
                "/Downloads/opencode.txt",
            ),
            Candidate::new(
                "src:projects:opencode",
                CandidateKind::Folder,
                "OpenCode",
                "/code/opencode",
            ),
        ]);
        assert!(engine.search_scored("note", 10).is_empty());
        let results = engine.search_scored("opnecode", 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0.id.as_ref(), "src:projects:opencode");
        assert!(engine.search_scored("f\"opnecode", 10).is_empty());
        assert!(engine.search_scored(":files opnecode", 10).is_empty());
        assert!(engine.search_scored("r\"opnecode", 10).is_empty());
    }

    #[test]
    fn a_source_row_hides_the_file_walker_row_for_the_same_path() {
        // A folder source pointed inside a scan root indexes paths the file
        // walker already has. The user sees one project, not two, and the row
        // they get is the source's, which knows its name and its actions.
        let walked = Candidate::new(
            "folder:/u/dev/look",
            CandidateKind::Folder,
            "look",
            "/u/dev/look",
        );
        let from_source = Candidate::new(
            "src:projects:/u/dev/look",
            CandidateKind::Folder,
            "look",
            "/u/dev/look",
        );
        let unrelated = Candidate::new(
            "folder:/u/dev/other",
            CandidateKind::Folder,
            "look-alike",
            "/u/dev/other",
        );
        let engine = QueryEngine::new(vec![walked, from_source, unrelated]);

        let ids: Vec<String> = engine
            .search_scored("look", 10)
            .into_iter()
            .map(|(candidate, _)| candidate.id.to_string())
            .collect();

        assert!(ids.contains(&"src:projects:/u/dev/look".to_string()));
        assert!(
            !ids.contains(&"folder:/u/dev/look".to_string()),
            "the walker row is shadowed by the source row: {ids:?}"
        );
        assert!(
            ids.contains(&"folder:/u/dev/other".to_string()),
            "a different path is untouched: {ids:?}"
        );
    }

    #[test]
    fn a_row_that_declares_its_own_subtitle_is_still_found_by_its_block() {
        // The block name used to reach its rows only because it sat in their
        // subtitle. A row declaring one (`format = "json"`) would otherwise
        // become unreachable by the word the user typed to build it.
        let mut declared = Candidate::new("src:branches:main", CandidateKind::Action, "main", "");
        declared.subtitle = Some("3 months ago, someone".into());

        let engine = QueryEngine::new(vec![declared]);
        let ids: Vec<String> = engine
            .search_scored("branches", 10)
            .into_iter()
            .map(|(candidate, _)| candidate.id.to_string())
            .collect();

        assert_eq!(ids, ["src:branches:main"]);
    }

    #[test]
    fn a_shadowed_pair_does_not_cost_the_caller_a_row() {
        // Filtering after the limit would return 1 row for limit=2, hiding a
        // match that was ranked below the cutoff.
        let engine = QueryEngine::new(vec![
            Candidate::new(
                "folder:/u/dev/look",
                CandidateKind::Folder,
                "look",
                "/u/dev/look",
            ),
            Candidate::new(
                "src:projects:/u/dev/look",
                CandidateKind::Folder,
                "look",
                "/u/dev/look",
            ),
            Candidate::new(
                "folder:/u/dev/look-alike",
                CandidateKind::Folder,
                "look-alike",
                "/u/dev/look-alike",
            ),
        ]);

        let ids: Vec<String> = engine
            .search_scored("look", 2)
            .into_iter()
            .map(|(candidate, _)| candidate.id.to_string())
            .collect();

        assert_eq!(ids.len(), 2, "the limit is still filled: {ids:?}");
        assert!(ids.contains(&"src:projects:/u/dev/look".to_string()));
        assert!(ids.contains(&"folder:/u/dev/look-alike".to_string()));
    }

    #[test]
    fn without_a_source_row_nothing_is_dropped() {
        let engine = QueryEngine::new(vec![
            Candidate::new(
                "folder:/u/dev/look",
                CandidateKind::Folder,
                "look",
                "/u/dev/look",
            ),
            Candidate::new(
                "file:/u/dev/look.md",
                CandidateKind::File,
                "look.md",
                "/u/dev/look.md",
            ),
        ]);
        assert_eq!(engine.search_scored("look", 10).len(), 2);
    }

    fn quick_engine() -> QueryEngine {
        let file = |name: &str, folder: &str| {
            Candidate::new(
                &format!("file:{folder}/{name}"),
                CandidateKind::File,
                name,
                &format!("C:\\Users\\u\\{folder}\\{name}"),
            )
        };
        let mut candidates = vec![
            Candidate::new(
                "app:report-builder",
                CandidateKind::App,
                "Report Builder",
                "C:/ProgramData/Microsoft/Windows/Start Menu/Programs/Report Builder.lnk",
            ),
            file("Report draft.docx", "Documents"),
            file("report.pdf", "Documents"),
        ];
        for i in 0..5 {
            candidates.push(file(&format!("report {i}.txt"), "Downloads"));
        }
        candidates.push(file("report.png", "Desktop"));
        QueryEngine::new(candidates)
    }

    fn quick_files() -> QuickFiles {
        QuickFiles::from_roots(&["C:\\Users\\u\\Desktop", "C:/Users/u/Downloads"])
    }

    #[test]
    fn explanations_match_launcher_order_and_scores() {
        let files = quick_files();
        let mut config = RuntimeConfig::default();
        config
            .search_aliases
            .insert("opnecode".into(), vec!["terminal".into()]);
        let mut engine = QueryEngine::new_with_config(
            vec![
                Candidate::new("app:terminal", CandidateKind::App, "Terminal", ""),
                Candidate::new("app:opencode", CandidateKind::App, "OpenCode", ""),
                Candidate::new("app:opencode-ui", CandidateKind::App, "OpenCode UI", ""),
                Candidate::new("app:tools", CandidateKind::App, "Opnecode Tools", ""),
                Candidate::new(
                    "app:report-builder",
                    CandidateKind::App,
                    "Report Builder",
                    "C:/Programs/Report Builder.lnk",
                ),
                Candidate::new("app:budget", CandidateKind::App, "Budget Report", ""),
                Candidate::new(
                    "file:report",
                    CandidateKind::File,
                    "Report",
                    "C:/Users/u/Downloads/Report.txt",
                ),
                Candidate::new(
                    "file:docs",
                    CandidateKind::File,
                    "Report",
                    "C:/Users/u/Documents/Report.txt",
                ),
            ],
            &config,
        );
        // Use a future timestamp so decay cannot change between the two passes.
        engine.record_query_pick_in_memory("opnecode", "app:opencode-ui", i64::MAX);

        for (query, expected_match, expected_tier) in [
            ("terminal", "title", "ordinary"),
            ("opnecode", "alias", "strong"),
            ("opnecode", "typo", "typo"),
            ("report builder", "title", "ordinary"),
            ("downloads/report", "path", "quick file"),
            ("report", "title", "quick file"),
        ] {
            let ranked = engine.search_quick(query, 40, &files);
            let explained = engine.explain_quick(query, 40, 10, &files).unwrap();
            assert_eq!(explained.len(), ranked.len().min(10), "{query}");
            assert!(
                explained
                    .iter()
                    .any(|row| row.text_match == expected_match && row.tier == expected_tier),
                "{query}: {explained:?}"
            );
            for (row, (candidate, score)) in explained.iter().zip(ranked) {
                assert_eq!(
                    (&row.candidate.id, row.score),
                    (&candidate.id, score),
                    "{query}"
                );
                assert_eq!(
                    row.base
                        + row.ranking
                        + row.kind_bias
                        + row.source_bias
                        + row.query_kind_penalty
                        + row.path_depth_penalty
                        + row.pick_boost
                        + row.rerank_bonus
                        + row.quick_file_adjustment,
                    score,
                    "{query}: {row:?}",
                );
            }
            if query == "opnecode" {
                assert!(explained.iter().any(|row| row.pick_boost == 500));
            }
            if query == "report" {
                assert!(explained.iter().any(|row| row.quick_file_adjustment < 0));
                assert!(explained.iter().any(|row| row.rerank_bonus > 0));
            }
        }
        for query in ["", "a\"report", "r\"report", "rc\"report", ":files report"] {
            assert!(
                engine.explain_quick(query, 40, 10, &files).is_err(),
                "{query}"
            );
        }
    }

    #[test]
    fn plain_search_ranks_every_app_above_every_file() {
        let engine = quick_engine();
        // Without the quick rules an exact file name outranks a prefix app match.
        let everything = engine.search_scored("report.pdf", 20);
        assert_eq!(everything[0].0.title.as_ref(), "report.pdf");

        let quick = engine.search_quick("report", 20, &quick_files());
        assert_eq!(quick[0].0.kind, CandidateKind::App);
        let first_file = quick
            .iter()
            .position(|(c, _)| c.kind == CandidateKind::File)
            .expect("a file");
        assert!(
            quick[first_file..]
                .iter()
                .all(|(c, _)| c.kind == CandidateKind::File)
        );
        assert!(quick.windows(2).all(|pair| pair[0].1 > pair[1].1));
    }

    #[test]
    fn plain_search_shows_at_most_three_files_and_only_from_desktop_and_downloads() {
        let quick = quick_engine().search_quick("report", 20, &quick_files());
        let files: Vec<&str> = quick
            .iter()
            .filter(|(c, _)| c.kind == CandidateKind::File)
            .map(|(c, _)| c.path.as_ref())
            .collect();
        assert_eq!(files.len(), QUICK_FILE_LIMIT);
        assert!(
            files
                .iter()
                .all(|path| path.contains("\\Desktop\\") || path.contains("\\Downloads\\")),
            "{files:?}"
        );
    }

    #[test]
    fn with_files_off_plain_search_shows_none() {
        let quick = quick_engine().search_quick("report", 20, &QuickFiles::default());
        assert_eq!(quick.len(), 1);
        assert_eq!(quick[0].0.kind, CandidateKind::App);
    }

    #[test]
    fn the_files_command_still_searches_every_file() {
        let engine = quick_engine();
        for query in [":files report", "f\"report"] {
            let deep = engine.search_quick(query, 20, &QuickFiles::default());
            assert_eq!(deep.len(), 8, "{query}");
            assert!(deep.iter().all(|(c, _)| c.kind == CandidateKind::File));
        }
    }

    #[test]
    fn a_folder_full_of_matching_files_cannot_push_out_a_weaker_app() {
        let mut candidates = vec![Candidate::new(
            "app:quarterly",
            CandidateKind::App,
            "Quarterly Report Viewer",
            "C:/ProgramData/Microsoft/Windows/Start Menu/Programs/Quarterly Report Viewer.lnk",
        )];
        for i in 0..200 {
            let name = format!("report {i}.txt");
            candidates.push(Candidate::new(
                &format!("file:{name}"),
                CandidateKind::File,
                &name,
                &format!("C:\\Users\\u\\Downloads\\{name}"),
            ));
        }
        let engine = QueryEngine::new(candidates);
        // Ranked as one pool, the files fill every place and the app is lost.
        let everything = engine.search_scored("report", 20);
        assert!(
            everything
                .iter()
                .all(|(c, _)| c.kind == CandidateKind::File)
        );

        let quick = engine.search_quick("report", 20, &quick_files());
        assert_eq!(quick.len(), 1 + QUICK_FILE_LIMIT);
        assert_eq!(quick[0].0.title.as_ref(), "Quarterly Report Viewer");
        assert!(
            quick[1..]
                .iter()
                .all(|(c, _)| c.kind == CandidateKind::File)
        );
    }

    #[test]
    fn the_cap_keeps_room_for_the_files_at_a_small_limit() {
        let quick = quick_engine().search_quick("report", 2, &quick_files());
        assert_eq!(quick.len(), 2);
        assert_eq!(quick[0].0.kind, CandidateKind::App);
        assert_eq!(quick[1].0.kind, CandidateKind::File);
    }

    #[test]
    fn quick_files_come_from_the_desktop_and_downloads_scan_roots() {
        let config = RuntimeConfig {
            file_scan_roots: vec![
                "C:\\Users\\u\\OneDrive\\Desktop".to_string(),
                "C:\\Users\\u\\Documents".to_string(),
            ],
            ..RuntimeConfig::default()
        };
        let quick = QuickFiles::from_config(&config);
        let names = Default::default();
        let file = |path: &str| {
            crate::IndexedCandidate::new(
                Candidate::new("file:x", CandidateKind::File, "x", path),
                &names,
            )
        };
        assert!(quick.admits(&file("C:\\Users\\u\\OneDrive\\Desktop\\x.txt")));
        assert!(quick.admits(&file("c:/USERS/u/onedrive/desktop/x.txt")));
        assert!(!quick.admits(&file("C:/Users/u/OneDrive/Desktop Backup/x.txt")));
        assert!(!quick.admits(&file("C:\\Users\\u\\Documents\\x.txt")));
        // A row that is no file is never held back.
        let app = Candidate::new(
            "app:x",
            CandidateKind::App,
            "x",
            "C:\\Users\\u\\Documents\\x.lnk",
        );
        assert!(quick.admits(&crate::IndexedCandidate::new(app, &names)));

        let off = RuntimeConfig {
            quick_search_files: false,
            ..config
        };
        assert!(
            !QuickFiles::from_config(&off).admits(&file("C:\\Users\\u\\OneDrive\\Desktop\\x.txt"))
        );
    }

    fn recent_engine() -> QueryEngine {
        let mut older = Candidate::new("file:old", CandidateKind::File, "old.txt", "/x/old.txt");
        older.last_used_at_unix_s = Some(100);
        let mut newer = Candidate::new("file:new", CandidateKind::File, "new.txt", "/x/new.txt");
        newer.last_used_at_unix_s = Some(200);
        let mut folder = Candidate::new(
            "folder:proj",
            CandidateKind::Folder,
            "project",
            "/x/project",
        );
        folder.last_used_at_unix_s = Some(150);
        // Never opened - must be excluded.
        let never = Candidate::new(
            "file:never",
            CandidateKind::File,
            "never.txt",
            "/x/never.txt",
        );
        // An app, even if recently used, must be excluded from recent files/folders.
        let mut app = Candidate::new(
            "app:safari",
            CandidateKind::App,
            "Safari",
            "/Applications/Safari.app",
        );
        app.last_used_at_unix_s = Some(999);
        QueryEngine::new(vec![older, newer, folder, never, app])
    }

    #[test]
    fn recent_orders_by_last_used_descending() {
        let engine = recent_engine();
        let results = engine.search_scored("rc\"", 10);
        let ids: Vec<&str> = results.iter().map(|(c, _)| c.id.as_ref()).collect();
        assert_eq!(ids, vec!["file:new", "folder:proj", "file:old"]);
    }

    #[test]
    fn recent_excludes_apps_and_never_opened() {
        let engine = recent_engine();
        let results = engine.search_scored("rc\"", 10);
        assert!(results.iter().all(|(c, _)| c.kind != CandidateKind::App));
        assert!(results.iter().all(|(c, _)| c.last_used_at_unix_s.is_some()));
        assert_eq!(results.len(), 3);
    }

    #[test]
    fn recent_includes_newly_modified_files_not_yet_opened() {
        // A just-downloaded/screenshotted file: fs_modified set, never opened.
        let mut downloaded =
            Candidate::new("file:dl", CandidateKind::File, "shot.png", "/x/shot.png");
        downloaded.fs_modified_at_unix_s = Some(500);
        // Opened a while ago.
        let mut opened = Candidate::new("file:old", CandidateKind::File, "old.txt", "/x/old.txt");
        opened.last_used_at_unix_s = Some(100);
        // Recently opened but old on disk → ranks by the opened time (the max).
        let mut both = Candidate::new("file:both", CandidateKind::File, "both.txt", "/x/both.txt");
        both.last_used_at_unix_s = Some(700);
        both.fs_modified_at_unix_s = Some(50);
        let engine = QueryEngine::new(vec![downloaded, opened, both]);

        let results = engine.search_scored("rc\"", 10);
        let ids: Vec<&str> = results.iter().map(|(c, _)| c.id.as_ref()).collect();
        assert_eq!(ids, vec!["file:both", "file:dl", "file:old"]);
    }

    #[test]
    fn recent_filter_text_narrows_the_set() {
        let engine = recent_engine();
        let results = engine.search_scored("rc\"new", 10);
        let ids: Vec<&str> = results.iter().map(|(c, _)| c.id.as_ref()).collect();
        assert_eq!(ids, vec!["file:new"]);
    }

    fn edge_engine() -> QueryEngine {
        QueryEngine::new(vec![
            Candidate::new(
                "app:envvars",
                CandidateKind::App,
                "Edit the system environment variables",
                "C:/Windows/System32/SystemPropertiesAdvanced.exe",
            ),
            Candidate::new(
                "app:edge",
                CandidateKind::App,
                "Microsoft Edge",
                "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
            ),
            Candidate::new("app:excel", CandidateKind::App, "Excel", "C:/x/excel.exe"),
        ])
    }

    fn first_id(engine: &QueryEngine, query: &str) -> String {
        engine.search_scored(query, 10)[0].0.id.to_string()
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    #[test]
    fn without_memory_the_title_prefix_wins() {
        let engine = edge_engine();
        assert_eq!(first_id(&engine, "ed"), "app:envvars");
    }

    #[test]
    fn one_pick_for_a_query_ranks_that_result_first() {
        let mut engine = edge_engine();
        assert_eq!(
            engine.record_query_pick_in_memory("ed", "app:edge", now()),
            Some("ed".into())
        );
        assert_eq!(first_id(&engine, "ed"), "app:edge");
        assert_eq!(
            first_id(&engine, "Ed "),
            "app:edge",
            "normalized like search"
        );
    }

    #[test]
    fn a_pick_carries_to_longer_and_shorter_queries() {
        let mut engine = edge_engine();
        engine.record_query_pick_in_memory("e", "app:edge", now());
        assert_eq!(
            first_id(&engine, "ed"),
            "app:edge",
            "typed more than before"
        );

        // Typing less says less, so it takes a habit, not one pick.
        let mut engine = edge_engine();
        engine.record_query_pick_in_memory("edg", "app:edge", now());
        engine.record_query_pick_in_memory("edg", "app:edge", now());
        assert_eq!(first_id(&engine, "e"), "app:edge", "typed less than before");
    }

    #[test]
    fn a_pick_never_shows_a_row_that_does_not_match() {
        let mut engine = edge_engine();
        engine.record_query_pick_in_memory("e", "app:excel", now());
        let ids: Vec<String> = engine
            .search_scored("ed", 10)
            .into_iter()
            .map(|(c, _)| c.id.to_string())
            .collect();
        assert!(!ids.contains(&"app:excel".to_string()), "{ids:?}");
    }

    #[test]
    fn the_more_recent_habit_wins() {
        let mut engine = edge_engine();
        let old = now() - 90 * 24 * 3600;
        for _ in 0..3 {
            engine.record_query_pick_in_memory("ed", "app:envvars", old);
        }
        engine.record_query_pick_in_memory("ed", "app:edge", now());
        assert_eq!(first_id(&engine, "ed"), "app:edge");
    }

    #[test]
    fn picks_load_by_candidate_id_and_skip_unknown_rows() {
        let mut engine = edge_engine();
        engine.load_query_picks(&[
            look_storage::QueryPick {
                query: "ed".into(),
                candidate_id: "app:edge".into(),
                count: 2,
                last_used_at_unix_s: now(),
            },
            look_storage::QueryPick {
                query: "ed".into(),
                candidate_id: "app:gone".into(),
                count: 9,
                last_used_at_unix_s: now(),
            },
        ]);
        assert_eq!(first_id(&engine, "ed"), "app:edge");
    }

    #[test]
    fn non_text_queries_are_not_remembered() {
        let engine = edge_engine();
        assert_eq!(engine.pick_key(""), None);
        assert_eq!(engine.pick_key("r\"^ed"), None);
        assert_eq!(engine.pick_key("rc\"ed"), None);
        assert_eq!(engine.pick_key("a\"Ed"), Some("ed".into()));
    }

    #[test]
    fn term_boundary_match_rejects_inner_substring() {
        assert!(!QueryEngine::has_term_boundary_match(
            "archive utility",
            "arc"
        ));
    }

    #[test]
    fn term_boundary_match_accepts_full_token() {
        assert!(QueryEngine::has_term_boundary_match("arc browser", "arc"));
        assert!(QueryEngine::has_term_boundary_match("arc-browser", "arc"));
    }
}

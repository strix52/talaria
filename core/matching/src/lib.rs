pub mod normalize;
pub use normalize::normalize_for_search;

pub struct PreparedQuery<'a> {
    raw: &'a str,
    chars: Vec<char>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypoMatch {
    Title,
    Word,
    Prefix,
}

pub struct TypoFilter {
    starts: u32,
    letters: u32,
    allowed_missing: u32,
}

impl TypoFilter {
    #[inline]
    pub fn admits(&self, title_mask: u64) -> bool {
        let missing = self.letters & !(title_mask as u32);
        (title_mask >> 32) as u32 & self.starts != 0 && missing.count_ones() <= self.allowed_missing
    }
}

const MAX_DP_QUERY_LEN: usize = 64;
const MATCH_BASE: i64 = 10;
const WORD_BOUNDARY_BONUS: i64 = 8;
const LEADING_BONUS_MAX_INDEX: usize = 5;
const LEADING_BONUS_STEP: i64 = 2;
const CONSECUTIVE_BONUS_STEP: i64 = 6;
const MAX_GAP_PENALTY: i64 = 20;

impl PreparedQuery<'_> {
    pub fn raw(&self) -> &str {
        self.raw
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn typo_filter(&self) -> Option<TypoFilter> {
        if self.len() < 4 {
            return None;
        }
        Some(TypoFilter {
            starts: letter_bit(self.chars[0]) | letter_bit(self.chars[1]),
            allowed_missing: u32::from(self.len() > 4),
            letters: self
                .chars
                .iter()
                .copied()
                .fold(0, |mask, ch| mask | letter_bit(ch)),
        })
    }
}

#[inline]
pub fn prepare_query(query: &str) -> PreparedQuery<'_> {
    PreparedQuery {
        raw: query,
        chars: query.chars().collect(),
    }
}

pub fn fuzzy_score(query: &str, title: &str) -> Option<i64> {
    let prepared = prepare_query(query);
    fuzzy_score_prepared(&prepared, title)
}

fn letter_bit(ch: char) -> u32 {
    1 << (ch as u32 % 32)
}

fn is_word_separator(ch: char) -> bool {
    !ch.is_alphanumeric()
}

/// Word initials above the mask of all characters. Collisions are harmless.
pub fn typo_title_mask(title: &str) -> u64 {
    let starts = title
        .split(is_word_separator)
        .chain(std::iter::once(title))
        .filter_map(|word| word.chars().next())
        .fold(0, |mask, ch| mask | letter_bit(ch));
    let letters = title.chars().fold(0, |mask, ch| mask | letter_bit(ch));
    (u64::from(starts) << 32) | u64::from(letters)
}

pub fn typo_match_prepared(query: &PreparedQuery<'_>, title: &str) -> Option<TypoMatch> {
    if query.len() < 4 {
        return None;
    }

    if query.raw().contains(is_word_separator) {
        return (one_edit(query, title) == Some(TypoMatch::Word)).then_some(TypoMatch::Title);
    }

    let mut prefix = None;
    for word in title.split(is_word_separator) {
        match one_edit(query, word) {
            Some(TypoMatch::Word) if word.len() == title.len() => return Some(TypoMatch::Title),
            Some(TypoMatch::Word) => return Some(TypoMatch::Word),
            Some(TypoMatch::Prefix) => prefix = Some(TypoMatch::Prefix),
            _ => {}
        }
    }
    prefix
}

fn one_edit(query: &PreparedQuery<'_>, word: &str) -> Option<TypoMatch> {
    // Even a one-byte character needs a byte in the title.
    if word.len() + 1 < query.len() {
        return None;
    }

    let mut typed = query.raw().chars();
    let mut target = word.chars();
    let mut first = true;
    loop {
        let typed_before = typed.as_str();
        let target_before = target.as_str();
        let a = typed.next();
        let b = target.next();
        if a == b {
            a?;
            first = false;
            continue;
        }

        let typed_tail = typed.as_str();
        let target_tail = target.as_str();
        if let (Some(a), Some(b)) = (a, b) {
            // The two crossed letters must both be present in the query.
            if typed.next() == Some(b) && target.next() == Some(a) {
                if typed.as_str() == target.as_str() {
                    return Some(TypoMatch::Word);
                }
                // Require most of the word before allowing a partial correction.
                if query.len() > 4
                    && let Some(suffix) = target.as_str().strip_prefix(typed.as_str())
                    && suffix.chars().take(query.len()).count() < query.len()
                {
                    return Some(TypoMatch::Prefix);
                }
            }
        }
        if !first
            && query.len() > 4
            && (typed_tail == target_tail
                || typed_tail == target_before
                || typed_before == target_tail)
        {
            return Some(TypoMatch::Word);
        }
        return None;
    }
}

#[inline]
pub fn fuzzy_score_prepared(query: &PreparedQuery<'_>, title: &str) -> Option<i64> {
    let q = query.raw();
    let t = title;

    if t == q {
        return Some(2_000);
    }

    if t.starts_with(q) {
        return Some(1_500 - (t.len() as i64 - q.len() as i64).max(0));
    }

    // Both scorers below accept a title only when the query's characters
    // appear in it in order, so most titles can be turned away here with a
    // byte scan before any per-character work. A character subsequence is
    // always a byte subsequence in UTF-8, so this never rejects a match.
    if !is_byte_subsequence(q.as_bytes(), t.as_bytes()) {
        return None;
    }

    // Bounded DP gives better alignment quality for normal launcher queries.
    // Very long queries fall back to greedy to keep worst-case CPU predictable.
    if query.len() > MAX_DP_QUERY_LEN {
        return greedy_subsequence_score(query, t);
    }

    fuzzy_score_dp_prepared(query, t)
}

/// True when every byte of `needle` occurs in `haystack` in order.
#[inline]
fn is_byte_subsequence(needle: &[u8], haystack: &[u8]) -> bool {
    let mut rest = haystack;
    for &byte in needle {
        match memchr::memchr(byte, rest) {
            Some(at) => rest = &rest[at + 1..],
            None => return false,
        }
    }
    true
}

fn greedy_subsequence_score(query: &PreparedQuery<'_>, title: &str) -> Option<i64> {
    let mut qi = 0usize;
    let mut score = 0i64;

    for ch in title.chars() {
        if qi < query.len() && ch == query.chars[qi] {
            qi += 1;
            score += MATCH_BASE;
        }
    }

    if qi == query.len() { Some(score) } else { None }
}

#[derive(Clone, Copy)]
struct MatchState {
    score: i64,
    last_match_idx: usize,
    consecutive: i64,
}

fn fuzzy_score_dp_prepared(query: &PreparedQuery<'_>, title: &str) -> Option<i64> {
    let q_len = query.len();
    if q_len == 0 {
        return Some(0);
    }

    // 1D DP where dp[i] stores the best way to match query[0..=i]
    // up to the current title position.
    let mut dp = [None::<MatchState>; MAX_DP_QUERY_LEN];
    let mut prev_char: Option<char> = None;

    for (ti, ch) in title.chars().enumerate() {
        let is_word_boundary = ti == 0 || matches!(prev_char, Some(' ' | '-' | '_' | '/' | '.'));
        let leading_bonus = if ti < LEADING_BONUS_MAX_INDEX {
            (LEADING_BONUS_MAX_INDEX - ti) as i64 * LEADING_BONUS_STEP
        } else {
            0
        };
        let position_bonus = if is_word_boundary {
            WORD_BOUNDARY_BONUS
        } else {
            0
        } + leading_bonus;

        // Iterate backwards so current character updates do not affect states
        // needed by larger qi in the same title position.
        for qi in (0..q_len).rev() {
            if ch != query.chars[qi] {
                continue;
            }

            let (new_score, new_consecutive) = if qi == 0 {
                (MATCH_BASE + position_bonus, 0)
            } else if let Some(prev) = dp[qi - 1] {
                let gap = (ti - prev.last_match_idx - 1) as i64;
                if gap == 0 {
                    let consecutive = prev.consecutive + 1;
                    (
                        prev.score
                            + MATCH_BASE
                            + position_bonus
                            + (consecutive * CONSECUTIVE_BONUS_STEP),
                        consecutive,
                    )
                } else {
                    (
                        prev.score + MATCH_BASE + position_bonus - gap.min(MAX_GAP_PENALTY),
                        0,
                    )
                }
            } else {
                continue;
            };

            if dp[qi].is_none_or(|existing| new_score > existing.score) {
                dp[qi] = Some(MatchState {
                    score: new_score,
                    last_match_idx: ti,
                    consecutive: new_consecutive,
                });
            }
        }

        prev_char = Some(ch);
    }

    dp[q_len - 1].map(|state| state.score.max(0))
}

#[inline]
pub fn fuzzy_quality_bonus_prepared(query: &PreparedQuery<'_>, title: &str) -> i64 {
    if query.is_empty() || title == query.raw() || title.starts_with(query.raw()) {
        return 0;
    }

    let mut qi = 0usize;
    let mut bonus = 0i64;
    let mut prev_match_idx: Option<usize> = None;
    let mut consecutive: i64 = 0;
    let mut prev_char: Option<char> = None;

    for (ti, ch) in title.chars().enumerate() {
        if qi >= query.len() {
            break;
        }

        if ch != query.chars[qi] {
            prev_char = Some(ch);
            continue;
        }

        qi += 1;

        if let Some(prev) = prev_match_idx {
            if prev + 1 == ti {
                consecutive += 1;
                bonus += consecutive * 8;
            } else {
                consecutive = 0;
                let gap = (ti - prev - 1) as i64;
                bonus -= gap.min(20);
            }
        }

        if ti == 0 || matches!(prev_char, Some(' ' | '-' | '_' | '/' | '.')) {
            bonus += 20;
        }

        if ti < 5 {
            bonus += (5 - ti as i64) * 3;
        }

        prev_match_idx = Some(ti);
        prev_char = Some(ch);
    }

    if qi == query.len() { bonus.max(0) } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_typo_accepts_each_edit_in_a_title_word() {
        let title = "run opencode now";
        for query in ["opnecode", "opemcode", "oppencode", "opncode"] {
            let query = prepare_query(query);
            assert!(query.typo_filter().unwrap().admits(typo_title_mask(title)));
            assert!(typo_match_prepared(&query, title).is_some());
        }
        let filter = prepare_query("opnecode").typo_filter().unwrap();
        assert!(!filter.admits(typo_title_mask("paint")));
        assert!(
            typo_match_prepared(&prepare_query("privcay settings"), "privacy settings").is_some()
        );
    }

    #[test]
    fn one_typo_checks_query_length_first_letter_and_word_boundaries() {
        for (query, title) in [
            ("ocd", "cod"),
            ("coda", "code"),
            ("codx", "cod"),
            ("cod", "code"),
            ("xetting", "setting"),
            ("pencode", "opencode"),
            ("xopencode", "opencode"),
            ("opnecxo", "opencode"),
            ("opnecode", "myopencode"),
            ("opencode", "opencode"),
            ("open", "opencode"),
            ("opnec", "opencltest"),
        ] {
            assert_eq!(
                typo_match_prepared(&prepare_query(query), title),
                None,
                "{query} in {title}"
            );
        }
        assert!(typo_match_prepared(&prepare_query("ocde"), "code").is_some());
        assert!(typo_match_prepared(&prepare_query("opnec"), "opencode").is_some());
    }

    #[test]
    fn one_typo_compares_unicode_characters() {
        for query in [
            "日語本入力器",
            "日本語出力器",
            "日本語力器",
            "日本語語入力器",
        ] {
            let query = prepare_query(query);
            let title = "日本語入力器";
            assert!(query.typo_filter().unwrap().admits(typo_title_mask(title)));
            assert!(typo_match_prepared(&query, title).is_some());
        }
        assert!(typo_match_prepared(&prepare_query("本日語入力"), "日本語入力").is_some());
        assert_eq!(
            typo_match_prepared(&prepare_query("月本語入力"), "日本語入力"),
            None
        );
    }

    #[test]
    fn exact_match_returns_max_score() {
        assert_eq!(fuzzy_score("safari", "safari"), Some(2_000));
    }

    #[test]
    fn prefix_match_returns_high_score() {
        let score = fuzzy_score("saf", "safari").unwrap();
        assert!(score > 1_000);
        assert!(score < 2_000);
    }

    #[test]
    fn prefix_score_penalizes_longer_titles() {
        let short = fuzzy_score("saf", "safari").unwrap();
        let long = fuzzy_score("saf", "safari browser extended").unwrap();
        assert!(short > long);
    }

    #[test]
    fn subsequence_match_returns_positive_score() {
        let score = fuzzy_score("vsc", "visual studio code").unwrap();
        assert!(score > 0);
    }

    #[test]
    fn no_match_returns_none() {
        assert_eq!(fuzzy_score("xyz", "safari"), None);
    }

    #[test]
    fn empty_query_matches_everything() {
        let score = fuzzy_score("", "safari").unwrap();
        assert!(score > 0);
    }

    #[test]
    fn empty_title_only_matches_empty_query() {
        assert_eq!(fuzzy_score("", ""), Some(2_000));
        assert_eq!(fuzzy_score("a", ""), None);
    }

    #[test]
    fn single_char_query() {
        assert!(fuzzy_score("s", "safari").is_some());
        assert!(fuzzy_score("z", "safari").is_none());
    }

    #[test]
    fn score_hierarchy_is_consistent() {
        let exact = fuzzy_score("safari", "safari").unwrap();
        let prefix = fuzzy_score("saf", "safari").unwrap();
        let subseq = fuzzy_score("sri", "safari").unwrap();

        assert!(exact > prefix, "exact ({exact}) > prefix ({prefix})");
        assert!(
            prefix > subseq,
            "prefix ({prefix}) > subsequence ({subseq})"
        );
    }

    #[test]
    fn prepared_query_matches_raw_behavior() {
        let prepared = prepare_query("vsc");
        assert_eq!(
            fuzzy_score_prepared(&prepared, "visual studio code"),
            fuzzy_score("vsc", "visual studio code")
        );
    }

    #[test]
    fn quality_bonus_prefers_compact_word_boundaries() {
        let prepared = prepare_query("vsc");
        let tight = fuzzy_quality_bonus_prepared(&prepared, "vs code");
        let loose = fuzzy_quality_bonus_prepared(&prepared, "visual studio code");
        assert!(tight > loose);
    }

    #[test]
    fn dp_base_score_prefers_dense_clusters_over_sparse_greedy_paths() {
        let prepared = prepare_query("app");
        let sparse = fuzzy_score_prepared(&prepared, "a_partial_app.rs").unwrap();
        let dense = fuzzy_score_prepared(&prepared, "my_app.rs").unwrap();
        assert!(
            dense > sparse,
            "dense ({dense}) should be > sparse ({sparse})"
        );
    }

    #[test]
    fn the_prefilter_never_turns_away_a_title_the_scorers_accept() {
        let titles = [
            "visual studio code",
            "Google Chrome",
            "README.md",
            "screenshot 2026-12-15.png",
            "café crème",
            "naïve résumé.docx",
            "東京タワー.jpg",
            "日本語入力",
            "aaab",
            "abba",
            "",
        ];
        let queries = [
            "vsc",
            "chrome",
            "rdme",
            "scrn shot",
            "cafe",
            "café",
            "crème",
            "résumé",
            "東京",
            "タワー",
            "日本",
            "本日",
            "aab",
            "aaab",
            "baa",
            "abab",
            "z",
            "é",
            "ée",
        ];
        for query in queries {
            let prepared = prepare_query(query);
            for title in titles {
                let unfiltered = if title == query {
                    Some(2_000)
                } else if title.starts_with(query) {
                    Some(1_500 - (title.len() as i64 - query.len() as i64).max(0))
                } else {
                    fuzzy_score_dp_prepared(&prepared, title)
                };
                assert_eq!(
                    fuzzy_score_prepared(&prepared, title),
                    unfiltered,
                    "{query:?} in {title:?}"
                );
            }
        }
    }

    /// The scorers without the prefilter, as they ran before it.
    fn unfiltered(query: &PreparedQuery<'_>, title: &str) -> Option<i64> {
        let q = query.raw();
        if title == q {
            Some(2_000)
        } else if title.starts_with(q) {
            Some(1_500 - (title.len() as i64 - q.len() as i64).max(0))
        } else if query.len() > MAX_DP_QUERY_LEN {
            greedy_subsequence_score(query, title)
        } else {
            fuzzy_score_dp_prepared(query, title)
        }
    }

    #[test]
    fn the_prefilter_changes_no_score_on_random_titles() {
        // A small alphabet with one- to three-byte characters, so queries
        // and titles share bytes often and multi-byte cases come up.
        const ALPHABET: [char; 9] = ['a', 'b', 'c', 'e', ' ', '.', 'é', 'è', '日'];
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let mut word = |max_len: usize| {
            let len = next(max_len + 1);
            (0..len)
                .map(|_| ALPHABET[next(ALPHABET.len())])
                .collect::<String>()
        };
        for _ in 0..50_000 {
            let query = word(5);
            let title = word(12);
            let prepared = prepare_query(&query);
            assert_eq!(
                fuzzy_score_prepared(&prepared, &title),
                unfiltered(&prepared, &title),
                "{query:?} in {title:?}"
            );
        }
    }

    #[test]
    fn the_prefilter_keeps_long_queries_on_the_greedy_path() {
        let title = "a".repeat(80) + "b";
        let query = "a".repeat(70);
        let prepared = prepare_query(&query);
        assert_eq!(
            fuzzy_score_prepared(&prepared, &format!("x{title}")),
            greedy_subsequence_score(&prepared, &format!("x{title}"))
        );
        assert_eq!(fuzzy_score_prepared(&prepared, &"a".repeat(69)), None);
    }

    #[test]
    fn byte_subsequence_needs_the_bytes_in_order() {
        assert!(is_byte_subsequence(b"", b""));
        assert!(is_byte_subsequence(b"ace", b"abcde"));
        assert!(!is_byte_subsequence(b"eca", b"abcde"));
        assert!(!is_byte_subsequence(b"aa", b"a"));
    }
}

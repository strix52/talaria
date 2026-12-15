#[path = "look_matching.rs"]
pub mod look_matching;

use look_matching::{PreparedQuery, fuzzy_score_prepared};

/// Byte-level subsequence check: every query byte must appear in order.
/// memchr jumps between hits, so a miss costs a few SIMD scans instead of the DP.
#[inline]
pub fn is_subsequence(query: &[u8], hay: &[u8]) -> bool {
    let mut rest = hay;
    for &b in query {
        match memchr::memchr(b, rest) {
            Some(i) => rest = &rest[i + 1..],
            None => return false,
        }
    }
    true
}

/// Same scores as `fuzzy_score_prepared`, but rejects non-matches first.
/// Exact for ASCII queries: the DP returns None exactly when the query is not a
/// subsequence (prefix/equal cases are subsequences too).
#[inline]
pub fn fuzzy_score_prefiltered(q: &PreparedQuery<'_>, raw: &str, title: &str) -> Option<i64> {
    if raw.is_ascii() && !is_subsequence(raw.as_bytes(), title.as_bytes()) {
        return None;
    }
    fuzzy_score_prepared(q, title)
}

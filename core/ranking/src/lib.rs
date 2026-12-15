use look_indexing::Candidate;

const USAGE_LOG_SCALE: f64 = 5.0;
const TITLE_PREFIX_BONUS: i64 = 200;
/// "ed" finds "Microsoft Edge" by its second word. Below the whole-title
/// prefix so a title that starts with the query still wins a tie.
const WORD_PREFIX_BONUS: i64 = 120;

/// One remembered pick for a query: 1 pick is worth this much, and each
/// doubling of the count adds it again.
const PICK_BOOST_PER_DOUBLING: f64 = 500.0;
/// The boost halves for every this-many seconds since the last pick.
const PICK_HALF_LIFE_S: f64 = 21.0 * 24.0 * 3600.0;
/// Upper bound on the summed boost, so learning reorders close matches but
/// a remembered pick cannot bury an exact title match of something else
/// forever.
pub const PICK_BOOST_CAP: i64 = 1_200;

/// How a remembered query relates to the one being typed now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickMatch {
    /// Typed exactly this before.
    Exact,
    /// Typed less before ("e"), more now ("ed").
    Extends,
    /// Typed more before ("edge"), less now ("ed").
    Shortens,
}

impl PickMatch {
    pub fn between(remembered: &str, typed: &str) -> Option<Self> {
        if remembered.is_empty() || typed.is_empty() {
            None
        } else if remembered == typed {
            Some(Self::Exact)
        } else if typed.starts_with(remembered) {
            Some(Self::Extends)
        } else if remembered.starts_with(typed) {
            Some(Self::Shortens)
        } else {
            None
        }
    }

    fn weight(self) -> f64 {
        match self {
            Self::Exact => 1.0,
            Self::Extends => 0.85,
            Self::Shortens => 0.6,
        }
    }
}

/// Score added to a candidate that was launched `count` times after typing a
/// query related to the current one by `relation`, last `age_s` seconds ago.
pub fn pick_boost(relation: PickMatch, count: u32, age_s: i64) -> i64 {
    if count == 0 {
        return 0;
    }
    let strength = PICK_BOOST_PER_DOUBLING * ((count as f64) + 1.0).log2();
    let decay = 0.5_f64.powf(age_s.max(0) as f64 / PICK_HALF_LIFE_S);
    ((strength * decay * relation.weight()) as i64).min(PICK_BOOST_CAP)
}

fn some_later_word_starts_with(title_lower: &str, query: &str) -> bool {
    title_lower
        .split(|c: char| !c.is_alphanumeric())
        .skip(1)
        .any(|word| word.starts_with(query))
}

pub fn rank_score(base_score: i64, query: &str, candidate: &Candidate, title_lower: &str) -> i64 {
    let mut score = base_score;

    if candidate.title.eq_ignore_ascii_case(query) {
        score += 500;
    }

    if title_lower.starts_with(query) {
        score += TITLE_PREFIX_BONUS;
    } else if !query.is_empty() && some_later_word_starts_with(title_lower, query) {
        score += WORD_PREFIX_BONUS;
    }

    // Log scaling keeps frequent items helpful without permanently dominating
    // weak textual matches.
    if candidate.use_count > 0 {
        score += ((candidate.use_count as f64).log2() * USAGE_LOG_SCALE) as i64;
    }

    if candidate.last_used_at_unix_s.is_some() {
        score += 25;
    }

    score
}

#[cfg(test)]
mod tests {
    use super::*;
    use look_indexing::CandidateKind;

    fn test_candidate(title: &str, use_count: u64, last_used: Option<i64>) -> Candidate {
        Candidate {
            id: "test".into(),
            kind: CandidateKind::App,
            title: title.into(),
            subtitle: None,
            path: "/test".into(),
            use_count,
            last_used_at_unix_s: last_used,
            ..Default::default()
        }
    }

    #[test]
    fn exact_match_gets_bonus() {
        let c = test_candidate("Safari", 0, None);
        let score = rank_score(100, "Safari", &c, "safari");
        assert!(score >= 100 + 500);
    }

    #[test]
    fn prefix_match_gets_bonus() {
        let c = test_candidate("Safari Browser", 0, None);
        let score = rank_score(100, "safari", &c, "safari browser");
        assert!(score >= 100 + 200);
    }

    #[test]
    fn word_start_gets_a_smaller_bonus() {
        let edge = test_candidate("Microsoft Edge", 0, None);
        let edit = test_candidate("Edit the system environment variables", 0, None);
        let middle = test_candidate("Credentials", 0, None);
        let s_edge = rank_score(100, "ed", &edge, "microsoft edge");
        let s_edit = rank_score(100, "ed", &edit, "edit the system environment variables");
        let s_mid = rank_score(100, "ed", &middle, "credentials");
        assert_eq!(s_edge, 100 + WORD_PREFIX_BONUS);
        assert_eq!(s_edit, 100 + TITLE_PREFIX_BONUS);
        assert_eq!(s_mid, 100, "a match inside a word is not a word start");
    }

    #[test]
    fn pick_relation() {
        assert_eq!(PickMatch::between("ed", "ed"), Some(PickMatch::Exact));
        assert_eq!(PickMatch::between("e", "ed"), Some(PickMatch::Extends));
        assert_eq!(PickMatch::between("edge", "ed"), Some(PickMatch::Shortens));
        assert_eq!(PickMatch::between("ex", "ed"), None);
        assert_eq!(PickMatch::between("", "ed"), None);
    }

    #[test]
    fn pick_boost_grows_with_count_and_fades_with_age() {
        let one = pick_boost(PickMatch::Exact, 1, 0);
        let three = pick_boost(PickMatch::Exact, 3, 0);
        assert_eq!(one, 500);
        assert!(three > one);
        assert!(pick_boost(PickMatch::Exact, 1_000, 0) <= PICK_BOOST_CAP);
        let three_weeks = 21 * 24 * 3600;
        assert_eq!(pick_boost(PickMatch::Exact, 1, three_weeks), 250);
        assert!(pick_boost(PickMatch::Extends, 1, 0) < one);
        assert!(pick_boost(PickMatch::Shortens, 1, 0) < pick_boost(PickMatch::Extends, 1, 0));
        assert_eq!(pick_boost(PickMatch::Exact, 0, 0), 0);
    }

    #[test]
    fn usage_count_boosts_score() {
        let no_usage = test_candidate("App", 0, None);
        let medium_usage = test_candidate("App", 10, None);
        let high_usage = test_candidate("App", 100, None);
        let s1 = rank_score(100, "app", &no_usage, "app");
        let s2 = rank_score(100, "app", &medium_usage, "app");
        let s3 = rank_score(100, "app", &high_usage, "app");
        assert!(s2 > s1);
        assert!(s3 > s2);
        assert!(s2 - s1 <= 20, "10 uses should stay bounded: {}", s2 - s1);
        assert!(s3 - s2 <= 20, "100 uses should flatten growth: {}", s3 - s2);
    }

    #[test]
    fn recent_usage_gives_bonus() {
        let never_used = test_candidate("App", 0, None);
        let recently_used = test_candidate("App", 0, Some(1_000_000));
        let s1 = rank_score(100, "x", &never_used, "app");
        let s2 = rank_score(100, "x", &recently_used, "app");
        assert!(s2 - s1 >= 25);
    }
}

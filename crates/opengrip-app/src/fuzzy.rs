/// Lightweight fuzzy subsequence scorer for Command Palette items.
/// Higher scores indicate stronger matches (prefix, word boundaries, consecutive runs).
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let q = query.trim();
    if q.is_empty() {
        return Some(0);
    }

    let q_chars: Vec<char> = q.chars().flat_map(char::to_lowercase).collect();
    let c_orig: Vec<char> = candidate.chars().collect();
    let c_lower: Vec<char> = c_orig
        .iter()
        .copied()
        .flat_map(char::to_lowercase)
        .collect();

    let mut score: i32 = 0;
    let mut qi = 0usize;
    let mut last_match: Option<usize> = None;

    for (ci, &ch) in c_lower.iter().enumerate() {
        if qi < q_chars.len() && ch == q_chars[qi] {
            score += 10;

            if ci == 0 {
                score += 18;
            } else {
                let prev = c_orig[ci - 1];
                let is_boundary = matches!(prev, '_' | '-' | '.' | '/' | ' ' | ':')
                    || (prev.is_lowercase() && c_orig[ci].is_uppercase());
                if is_boundary {
                    score += 14;
                }
            }

            if let Some(prev_idx) = last_match {
                if ci == prev_idx + 1 {
                    score += 12;
                } else {
                    score -= (ci - prev_idx - 1).min(8) as i32;
                }
            }

            last_match = Some(ci);
            qi += 1;
        }
    }

    if qi == q_chars.len() {
        // Mild preference for shorter exact candidates
        score -= (c_lower.len().saturating_sub(q_chars.len()) as i32) / 3;
        Some(score)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_word_boundary_and_prefix_matches_higher() {
        let exact = fuzzy_score("proj", "projects").unwrap();
        let boundary = fuzzy_score("apm", "active_project_metrics").unwrap();
        let loose = fuzzy_score("apm", "alpha_beta_pipe_gamma_map").unwrap();

        assert!(exact > 0);
        assert!(boundary > loose);
        assert!(fuzzy_score("zzz", "projects").is_none());
    }

    #[test]
    fn empty_and_whitespace_queries_return_zero() {
        assert_eq!(fuzzy_score("", "anything"), Some(0));
        assert_eq!(fuzzy_score("   \t\n ", "anything"), Some(0));
        assert_eq!(fuzzy_score("", ""), Some(0));
    }

    #[test]
    fn camel_case_and_delimiter_boundaries_boost_score() {
        let camel = fuzzy_score("cb", "camelBoundary").unwrap();
        let non_camel = fuzzy_score("cb", "camelsboundary").unwrap();
        assert!(camel > non_camel);

        for delim in ['_', '-', '.', '/', ' ', ':'] {
            let candidate = format!("foo{delim}bar");
            let boundary_score = fuzzy_score("fb", &candidate).unwrap();
            let plain_score = fuzzy_score("fb", "fooxbar").unwrap();
            assert!(
                boundary_score > plain_score,
                "delimiter {delim:?} should boost score"
            );
        }
    }

    #[test]
    fn consecutive_bonus_and_gap_penalty_clamp() {
        let consecutive = fuzzy_score("ab", "abxxxx").unwrap();
        let gapped = fuzzy_score("ab", "axxxxb").unwrap();
        assert!(consecutive > gapped);

        // Gap penalty is clamped at 8; verify a gap of 12 vs 8 only differs by the length penalty.
        // "a" + 8 'x' + "b" (len 10, diff=8, len_pen=8/3=2)
        // "a" + 11 'x' + "b" (len 13, diff=11, len_pen=11/3=3)
        let gap8 = fuzzy_score("ab", "axxxxxxxxb").unwrap();
        let gap11 = fuzzy_score("ab", "axxxxxxxxxxxb").unwrap();
        assert_eq!(gap8 - gap11, 1);
    }

    #[test]
    fn shorter_exact_candidates_win_tie_break() {
        let short = fuzzy_score("sql", "sql").unwrap();
        let medium = fuzzy_score("sql", "sql_tab").unwrap();
        let long = fuzzy_score("sql", "sql_very_long_command_title").unwrap();
        assert!(short > medium);
        assert!(medium > long);
    }

    #[test]
    fn unicode_case_folding_and_unmatched_queries() {
        assert!(fuzzy_score("ÜBER", "über_table").is_some());
        assert!(fuzzy_score("café", "CAFÉ_menu").is_some());
        assert!(fuzzy_score("abcdef", "abc").is_none());
        assert!(fuzzy_score("a", "").is_none());
    }
}

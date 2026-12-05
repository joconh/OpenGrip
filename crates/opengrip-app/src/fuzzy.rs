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
}

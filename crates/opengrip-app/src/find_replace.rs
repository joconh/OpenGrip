use regex::{Regex, RegexBuilder};
use std::ops::Range;

/// Search configuration shared by the in-editor and in-grid Find & Replace bars.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub in_selection: bool,
}

/// Byte span of a single match in the searched text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    pub start: usize,
    pub end: usize,
}

/// Compile search options into a `Regex`. Returns `None` when `query` is empty or invalid.
pub fn build_find_regex(query: &str, opts: &FindOptions) -> Result<Option<Regex>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    let core = if opts.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let pattern = if opts.whole_word {
        format!(r"\b(?:{core})\b")
    } else {
        core
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .build()
        .map(Some)
        .map_err(|e| format!("Invalid regex: {e}"))
}

/// Find all non-overlapping matches of `query` inside `text` (optionally restricted to `selection`).
pub fn find_matches(
    text: &str,
    query: &str,
    opts: &FindOptions,
    selection: Option<Range<usize>>,
) -> Result<Vec<FindMatch>, String> {
    let Some(re) = build_find_regex(query, opts)? else {
        return Ok(Vec::new());
    };
    let (base, slice) = if opts.in_selection
        && let Some(sel) = selection
    {
        let start = sel.start.min(text.len());
        let end = sel.end.min(text.len()).max(start);
        let start = floor_char_boundary(text, start);
        let end = floor_char_boundary(text, end);
        (start, &text[start..end])
    } else {
        (0, text)
    };

    Ok(re
        .find_iter(slice)
        .filter(|m| m.start() < m.end())
        .map(|m| FindMatch {
            start: base + m.start(),
            end: base + m.end(),
        })
        .collect())
}

/// Advance or rewind the active match index with wrap-around.
pub fn step_match_index(current: Option<usize>, total: usize, forward: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match current {
        None => {
            if forward {
                0
            } else {
                total - 1
            }
        }
        Some(idx) => {
            let cur = idx.min(total - 1);
            if forward {
                (cur + 1) % total
            } else {
                (cur + total - 1) % total
            }
        }
    })
}

/// Replace the single match at `target` inside `text`, expanding regex capture groups when enabled.
pub fn replace_single_match(
    text: &str,
    query: &str,
    replacement: &str,
    opts: &FindOptions,
    target: &FindMatch,
) -> Result<String, String> {
    if target.start > target.end || target.end > text.len() {
        return Ok(text.to_string());
    }
    let Some(re) = build_find_regex(query, opts)? else {
        return Ok(text.to_string());
    };
    let matched_slice = &text[target.start..target.end];
    let rep = if opts.regex {
        re.replace(matched_slice, replacement).into_owned()
    } else {
        replacement.to_string()
    };
    let mut out = String::with_capacity(text.len() + rep.len());
    out.push_str(&text[..target.start]);
    out.push_str(&rep);
    out.push_str(&text[target.end..]);
    Ok(out)
}

/// Replace all matches of `query` inside `text` (optionally scoped to `selection`).
/// Returns `(updated_text, replacement_count)`.
pub fn replace_all_matches(
    text: &str,
    query: &str,
    replacement: &str,
    opts: &FindOptions,
    selection: Option<Range<usize>>,
) -> Result<(String, usize), String> {
    let Some(re) = build_find_regex(query, opts)? else {
        return Ok((text.to_string(), 0));
    };
    let (start, end) = if opts.in_selection
        && let Some(sel) = selection
    {
        let s = floor_char_boundary(text, sel.start.min(text.len()));
        let e = floor_char_boundary(text, sel.end.min(text.len()).max(s));
        (s, e)
    } else {
        (0, text.len())
    };
    let target = &text[start..end];
    let count = re.find_iter(target).filter(|m| m.start() < m.end()).count();
    if count == 0 {
        return Ok((text.to_string(), 0));
    }
    let replaced = if opts.regex {
        re.replace_all(target, replacement).into_owned()
    } else {
        re.replace_all(target, regex::NoExpand(replacement))
            .into_owned()
    };
    let mut out = String::with_capacity(text.len() + replaced.len());
    out.push_str(&text[..start]);
    out.push_str(&replaced);
    out.push_str(&text[end..]);
    Ok((out, count))
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::{
        FindMatch, FindOptions, find_matches, replace_all_matches, replace_single_match,
        step_match_index,
    };

    #[test]
    fn literal_case_and_whole_word_search() {
        let sql = "SELECT user_id, User, user FROM users WHERE USER = 1;";
        let ci = find_matches(sql, "user", &FindOptions::default(), None).unwrap();
        assert_eq!(ci.len(), 5);

        let cs = find_matches(
            sql,
            "user",
            &FindOptions {
                case_sensitive: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(cs.len(), 3); // user_id, user, users

        let ww = find_matches(
            sql,
            "user",
            &FindOptions {
                whole_word: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(ww.len(), 3); // User, user, USER

        let cs_ww = find_matches(
            sql,
            "user",
            &FindOptions {
                case_sensitive: true,
                whole_word: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(cs_ww.len(), 1);
        assert_eq!(&sql[cs_ww[0].start..cs_ww[0].end], "user");
    }

    #[test]
    fn regex_selection_scope_and_invalid_pattern() {
        let sql = "SELECT id, email FROM users WHERE id = 42 AND code = 7;";
        let opts = FindOptions {
            regex: true,
            ..Default::default()
        };
        let all = find_matches(sql, r"\d+", &opts, None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(&sql[all[0].start..all[0].end], "42");
        assert_eq!(&sql[all[1].start..all[1].end], "7");

        let scoped_opts = FindOptions {
            regex: true,
            in_selection: true,
            ..Default::default()
        };
        let sel_start = sql.find("AND").unwrap();
        let scoped = find_matches(sql, r"\d+", &scoped_opts, Some(sel_start..sql.len())).unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(&sql[scoped[0].start..scoped[0].end], "7");

        assert!(find_matches(sql, "[unclosed", &opts, None).is_err());
        assert!(find_matches(sql, "", &opts, None).unwrap().is_empty());
    }

    #[test]
    fn replace_single_and_all_respect_regex_and_literal_mode() {
        let sql = "SELECT col_1, col_2 FROM t;";
        let regex_opts = FindOptions {
            regex: true,
            ..Default::default()
        };
        let (updated, count) =
            replace_all_matches(sql, r"col_(\d+)", "field_$1", &regex_opts, None).unwrap();
        assert_eq!(count, 2);
        assert_eq!(updated, "SELECT field_1, field_2 FROM t;");

        // Literal mode must not interpret `$1`
        let (lit, lcount) =
            replace_all_matches(sql, "col_1", "$1", &FindOptions::default(), None).unwrap();
        assert_eq!(lcount, 1);
        assert_eq!(lit, "SELECT $1, col_2 FROM t;");

        let start = sql.find("col_2").unwrap();
        let single = replace_single_match(
            sql,
            r"col_(\d+)",
            "x$1",
            &regex_opts,
            &FindMatch {
                start,
                end: start + 5,
            },
        )
        .unwrap();
        assert_eq!(single, "SELECT col_1, x2 FROM t;");
    }

    #[test]
    fn step_match_index_wraps_both_directions() {
        assert_eq!(step_match_index(None, 0, true), None);
        assert_eq!(step_match_index(None, 3, true), Some(0));
        assert_eq!(step_match_index(None, 3, false), Some(2));
        assert_eq!(step_match_index(Some(2), 3, true), Some(0));
        assert_eq!(step_match_index(Some(0), 3, false), Some(2));
    }
}

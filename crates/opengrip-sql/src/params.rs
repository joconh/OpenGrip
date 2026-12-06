use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryParam {
    /// Display name (e.g. `user_id`, `$1`, `?1`).
    pub name: String,
    /// Byte span in the original SQL where this parameter appears.
    pub start: usize,
    pub end: usize,
}

/// Detect bind parameters (`:name`, `$1`, `?`) in SQL while skipping single/double quoted strings,
/// `--` line comments, `/* ... */` block comments, `$tag$...$tag$` dollar quotes, and `::type` casts.
pub fn extract_query_params(sql: &str) -> Vec<QueryParam> {
    let bytes = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut qmark_index = 0usize;

    let mut in_single = false;
    let mut in_double = false;
    let mut in_line_comment = false;
    let mut block_comment_depth = 0usize;
    let mut dollar_tag: Option<Vec<u8>> = None;

    while i < bytes.len() {
        let b = bytes[i];

        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if block_comment_depth > 0 {
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                block_comment_depth += 1;
                i += 2;
                continue;
            }
            if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                block_comment_depth -= 1;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(ref tag) = dollar_tag {
            if bytes[i..].starts_with(tag) {
                i += tag.len();
                dollar_tag = None;
                continue;
            }
            i += 1;
            continue;
        }
        if in_single {
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    i += 2;
                    continue;
                }
                in_double = false;
            }
            i += 1;
            continue;
        }

        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            block_comment_depth = 1;
            i += 2;
            continue;
        }
        if b == b'\'' {
            in_single = true;
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = true;
            i += 1;
            continue;
        }

        // PostgreSQL dollar quote `$tag$` vs positional `$1`
        if b == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                out.push(QueryParam {
                    name: sql[start..i].to_string(),
                    start,
                    end: i,
                });
                continue;
            }
            if let Some(tag_len) = match_dollar_tag(&bytes[i..]) {
                dollar_tag = Some(bytes[i..i + tag_len].to_vec());
                i += tag_len;
                continue;
            }
        }

        // Named parameter `:param` (skip PostgreSQL `::cast` and `:=` assignment)
        if b == b':' {
            let prev_is_colon = i > 0 && bytes[i - 1] == b':';
            let next_is_colon_or_eq =
                i + 1 < bytes.len() && (bytes[i + 1] == b':' || bytes[i + 1] == b'=');
            if !prev_is_colon
                && !next_is_colon_or_eq
                && i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
            {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                out.push(QueryParam {
                    name: sql[start + 1..i].to_string(),
                    start,
                    end: i,
                });
                continue;
            }
        }

        // Positional `?` parameter
        if b == b'?' {
            qmark_index += 1;
            out.push(QueryParam {
                name: format!("?{qmark_index}"),
                start: i,
                end: i + 1,
            });
            i += 1;
            continue;
        }

        i += 1;
    }

    out
}

/// Unique parameter names in order of first appearance.
pub fn unique_param_names(sql: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for p in extract_query_params(sql) {
        if seen.insert(p.name.clone()) {
            names.push(p.name);
        }
    }
    names
}

/// Substitute parameter occurrences with formatted SQL literals.
/// Numeric values, booleans (`true`/`false`), `NULL`, and already single-quoted literals are
/// inserted directly; plain text values are safely single-quoted.
pub fn bind_query_params(sql: &str, values: &HashMap<String, String>) -> String {
    let params = extract_query_params(sql);
    if params.is_empty() {
        return sql.to_string();
    }
    let mut out = String::with_capacity(sql.len() + 32);
    let mut last = 0usize;
    for p in params {
        out.push_str(&sql[last..p.start]);
        let raw = values.get(&p.name).map(String::as_str).unwrap_or("");
        out.push_str(&format_param_literal(raw));
        last = p.end;
    }
    out.push_str(&sql[last..]);
    out
}

fn format_param_literal(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
        return "NULL".to_string();
    }
    if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
        return trimmed.to_ascii_uppercase();
    }
    if trimmed.parse::<i64>().is_ok() || trimmed.parse::<f64>().is_ok() {
        return trimmed.to_string();
    }
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        return trimmed.to_string();
    }
    format!("'{}'", trimmed.replace('\'', "''"))
}

fn match_dollar_tag(slice: &[u8]) -> Option<usize> {
    if slice.first() != Some(&b'$') {
        return None;
    }
    let mut j = 1;
    while j < slice.len() {
        let ch = slice[j];
        if ch == b'$' {
            return Some(j + 1);
        }
        if !(ch.is_ascii_alphanumeric() || ch == b'_') {
            return None;
        }
        j += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_binds_named_and_positional_params_safely() {
        let sql = "SELECT * FROM users WHERE org_id = :org_id AND email = :email AND created_at::date >= $1 -- :ignored\n AND note <> ':literal'";
        let names = unique_param_names(sql);
        assert_eq!(names, vec!["org_id", "email", "$1"]);

        let mut vals = HashMap::new();
        vals.insert("org_id".to_string(), "42".to_string());
        vals.insert("email".to_string(), "o'brien@acme.dev".to_string());
        vals.insert("$1".to_string(), "2026-01-01".to_string());

        let bound = bind_query_params(sql, &vals);
        assert!(bound.contains("org_id = 42"));
        assert!(bound.contains("email = 'o''brien@acme.dev'"));
        assert!(bound.contains("created_at::date >= '2026-01-01'"));
        assert!(bound.contains("note <> ':literal'"));
    }
}

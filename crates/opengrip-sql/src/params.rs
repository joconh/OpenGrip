use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryParam {
    /// Display name (e.g. `user_id`, `$1`, `?1`).
    pub name: String,
    /// Byte span in the original SQL where this parameter appears.
    pub start: usize,
    pub end: usize,
}

/// Detect bind parameters (`:name`, `@name`, `${name}`, `%(name)s`, `$1`, `?`) in SQL while skipping
/// single/double/backtick/bracket quoted strings/identifiers, `--` line comments, `/* ... */` block
/// comments, `$tag$...$tag$` dollar quotes, `::type` casts, `:=` assignments, `@@sysvar` globals,
/// and PostgreSQL JSONB `?`, `?|`, `?&` operators.
pub fn extract_query_params(sql: &str) -> Vec<QueryParam> {
    extract_query_params_from_qmark(sql, 0).0
}

fn extract_query_params_from_qmark(sql: &str, start_qmark: usize) -> (Vec<QueryParam>, usize) {
    let bytes = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut qmark_index = start_qmark;

    let mut in_single = false;
    let mut in_single_escape = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let mut in_bracket = false;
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
            if in_single_escape && b == b'\\' {
                i += 2.min(bytes.len() - i);
                continue;
            }
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
                in_single_escape = false;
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
        if in_backtick {
            if b == b'`' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'`' {
                    i += 2;
                    continue;
                }
                in_backtick = false;
            }
            i += 1;
            continue;
        }
        if in_bracket {
            if b == b']' {
                if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                    i += 2;
                    continue;
                }
                in_bracket = false;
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
        // PostgreSQL E'...' backslash-escaped string literal
        if (b == b'e' || b == b'E')
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'\''
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            in_single = true;
            in_single_escape = true;
            i += 2;
            continue;
        }
        if b == b'\'' {
            in_single = true;
            in_single_escape = false;
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = true;
            i += 1;
            continue;
        }
        if b == b'`' {
            in_backtick = true;
            i += 1;
            continue;
        }
        if b == b'[' {
            in_bracket = true;
            i += 1;
            continue;
        }

        // PostgreSQL dollar quote `$tag$`, `${name}` template param, vs positional `$1`
        if b == b'$' {
            if i + 1 < bytes.len()
                && bytes[i + 1] == b'{'
                && let Some(rel_end) = bytes[i + 2..].iter().position(|&c| c == b'}')
            {
                let name_bytes = &bytes[i + 2..i + 2 + rel_end];
                if !name_bytes.is_empty()
                    && (name_bytes[0].is_ascii_alphabetic() || name_bytes[0] == b'_')
                    && name_bytes
                        .iter()
                        .all(|&c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    let end = i + 2 + rel_end + 1;
                    out.push(QueryParam {
                        name: sql[i + 2..i + 2 + rel_end].to_string(),
                        start: i,
                        end,
                    });
                    i = end;
                    continue;
                }
            }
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

        // MSSQL/BigQuery/MySQL `@param` (skip `@@system_var` and PG `@>` operator)
        if b == b'@' {
            let prev_is_at = i > 0 && bytes[i - 1] == b'@';
            let next_is_at = i + 1 < bytes.len() && bytes[i + 1] == b'@';
            if !prev_is_at
                && !next_is_at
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

        // Python DB-API `%(name)s` named parameter
        if b == b'%'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'('
            && let Some(rel_close) = bytes[i + 2..].iter().position(|&c| c == b')')
        {
            let name_bytes = &bytes[i + 2..i + 2 + rel_close];
            let after_close = i + 2 + rel_close + 1;
            if !name_bytes.is_empty()
                && after_close < bytes.len()
                && bytes[after_close] == b's'
                && (name_bytes[0].is_ascii_alphabetic() || name_bytes[0] == b'_')
                && name_bytes
                    .iter()
                    .all(|&c| c.is_ascii_alphanumeric() || c == b'_')
            {
                let end = after_close + 1;
                out.push(QueryParam {
                    name: sql[i + 2..i + 2 + rel_close].to_string(),
                    start: i,
                    end,
                });
                i = end;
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

        // Positional `?` parameter (skip PostgreSQL JSONB `?`, `?|`, `?&` operators)
        if b == b'?' {
            if i + 1 < bytes.len() && (bytes[i + 1] == b'|' || bytes[i + 1] == b'&') {
                i += 2;
                continue;
            }
            // Heuristic: `expr ? 'key'` (PostgreSQL JSONB key-exists) has an expression char before
            // whitespace + `?` and a single-quoted string / array right after `?`.
            let prev_non_ws = bytes[..i]
                .iter()
                .rev()
                .find(|c| !c.is_ascii_whitespace())
                .copied();
            let next_non_ws = bytes[i + 1..]
                .iter()
                .find(|c| !c.is_ascii_whitespace())
                .copied();
            let looks_like_jsonb_exists = matches!(
                prev_non_ws,
                Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b')' | b'"')
            ) && next_non_ws == Some(b'\'')
                && i > 0
                && bytes[i - 1].is_ascii_whitespace()
                && i + 1 < bytes.len()
                && bytes[i + 1].is_ascii_whitespace();
            if looks_like_jsonb_exists {
                i += 1;
                continue;
            }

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

    (out, qmark_index)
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
/// Finite numeric values, booleans (`true`/`false`), and `NULL` are inserted directly;
/// all other values (including strings containing quotes or non-finite floats) are safely single-quoted.
pub fn bind_query_params(sql: &str, values: &HashMap<String, String>) -> String {
    bind_query_params_inner(sql, values, 0).0
}

/// Bind parameters across a batch of statements while keeping positional `?N` numbering
/// continuous across statement boundaries (matching `unique_param_names(&stmts.join(...))`).
pub fn bind_query_params_batch(stmts: &[String], values: &HashMap<String, String>) -> Vec<String> {
    let mut qmark = 0usize;
    let mut out = Vec::with_capacity(stmts.len());
    for s in stmts {
        let (bound, next_qmark) = bind_query_params_inner(s, values, qmark);
        qmark = next_qmark;
        out.push(bound);
    }
    out
}

fn bind_query_params_inner(
    sql: &str,
    values: &HashMap<String, String>,
    start_qmark: usize,
) -> (String, usize) {
    let (params, next_qmark) = extract_query_params_from_qmark(sql, start_qmark);
    if params.is_empty() {
        return (sql.to_string(), next_qmark);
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
    (out, next_qmark)
}

fn format_param_literal(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
        return "NULL".to_string();
    }
    if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
        return trimmed.to_ascii_uppercase();
    }
    if trimmed.parse::<i64>().is_ok() || trimmed.parse::<f64>().is_ok_and(f64::is_finite) {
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

    #[test]
    fn extracts_positional_dedup_and_skips_quotes_comments_and_casts() {
        let sql = r#"
            SELECT :id, :id, $1, $1, ?, ?, ?
            FROM ":not_a_param"
            WHERE a = 'it''s :not_here'
              AND b = "escaped "" :no"
              AND c = $tag$ :in_dollar $2 ? $tag$
              AND d = $$ :in_empty_dollar $$
              /* outer :x /* nested :y ? $3 */ still_comment :z */
              AND e::text = 'ok'
              AND f := 10
              AND g = $unclosed_tag
        "#;
        let params = extract_query_params(sql);
        let all_names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(all_names, vec!["id", "id", "$1", "$1", "?1", "?2", "?3"]);
        assert_eq!(unique_param_names(sql), vec!["id", "$1", "?1", "?2", "?3"]);

        // Span invariants
        for p in &params {
            assert!(p.start < p.end);
            assert!(p.end <= sql.len());
            assert!(sql.is_char_boundary(p.start));
            assert!(sql.is_char_boundary(p.end));
            let slice = &sql[p.start..p.end];
            if p.name.starts_with('?') {
                assert_eq!(slice, "?");
            } else if p.name.starts_with('$') {
                assert_eq!(slice, p.name);
            } else {
                assert_eq!(slice, format!(":{}", p.name));
            }
        }

        // SQL without params returns unchanged
        assert_eq!(bind_query_params("SELECT 1", &HashMap::new()), "SELECT 1");
    }

    #[test]
    fn formats_all_param_literal_branches_and_blocks_injection_and_non_finite_floats() {
        let sql = "SELECT :missing, :empty, :null_kw, :t, :f, :neg_int, :pos_float, :neg_float, :nan_val, :inf_val, :neg_inf, :infinity, :inject, :quoted_text";
        let mut vals = HashMap::new();
        vals.insert("empty".into(), "   ".into());
        vals.insert("null_kw".into(), "NuLl".into());
        vals.insert("t".into(), "true".into());
        vals.insert("f".into(), "False".into());
        vals.insert("neg_int".into(), "-42".into());
        vals.insert("pos_float".into(), "3.14".into());
        vals.insert("neg_float".into(), "-0.5".into());
        vals.insert("nan_val".into(), "NaN".into());
        vals.insert("inf_val".into(), "inf".into());
        vals.insert("neg_inf".into(), "-inf".into());
        vals.insert("infinity".into(), "infinity".into());
        vals.insert("inject".into(), "'a' OR '1'='1'".into());
        vals.insert("quoted_text".into(), "'hello'".into());

        let bound = bind_query_params(sql, &vals);
        assert_eq!(
            bound,
            "SELECT NULL, NULL, NULL, TRUE, FALSE, -42, 3.14, -0.5, 'NaN', 'inf', '-inf', 'infinity', '''a'' OR ''1''=''1''', '''hello'''"
        );
    }

    #[test]
    fn skips_jsonb_ops_dialect_quotes_and_binds_batch_qmarks() {
        let sql = "SELECT * FROM docs WHERE data ? 'k' AND data ?| array['a'] AND data ?& array['b'] AND `col:x` = 1 AND [col?y] = 2 AND note = E'it\\'s :nope'";
        assert!(
            extract_query_params(sql).is_empty(),
            "unexpected params: {:?}",
            extract_query_params(sql)
        );

        let batch = vec![
            "SELECT * FROM a WHERE x = ?".to_string(),
            "SELECT * FROM b WHERE y = ?".to_string(),
        ];
        let mut vals = HashMap::new();
        vals.insert("?1".to_string(), "10".to_string());
        vals.insert("?2".to_string(), "20".to_string());
        let bound = bind_query_params_batch(&batch, &vals);
        assert_eq!(bound[0], "SELECT * FROM a WHERE x = 10");
        assert_eq!(bound[1], "SELECT * FROM b WHERE y = 20");
    }

    #[test]
    fn extracts_and_binds_at_brace_and_python_params_and_skips_sysvars() {
        let sql = "SELECT @@VERSION, * FROM events WHERE org = @org_id AND env = ${env_name} AND tag = %(tag_name)s AND payload @> '{}';";
        let names = unique_param_names(sql);
        assert_eq!(names, vec!["org_id", "env_name", "tag_name"]);

        let mut vals = HashMap::new();
        vals.insert("org_id".to_string(), "99".to_string());
        vals.insert("env_name".to_string(), "prod".to_string());
        vals.insert("tag_name".to_string(), "v2".to_string());
        let bound = bind_query_params(sql, &vals);
        assert_eq!(
            bound,
            "SELECT @@VERSION, * FROM events WHERE org = 99 AND env = 'prod' AND tag = 'v2' AND payload @> '{}';"
        );
    }
}

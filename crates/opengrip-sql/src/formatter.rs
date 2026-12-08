use crate::split_statements;
use crate::tsql::is_go_line;

const MAJOR_SINGLE_CLAUSES: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "VALUES",
    "SET",
    "RETURNING",
    "UNION",
    "EXCEPT",
    "INTERSECT",
    "JOIN",
];

const UPPER_KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "FULL",
    "CROSS",
    "ON",
    "AS",
    "AND",
    "OR",
    "NOT",
    "IN",
    "IS",
    "NULL",
    "TRUE",
    "FALSE",
    "GROUP",
    "ORDER",
    "BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "DISTINCT",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "ASC",
    "DESC",
    "WITH",
    "RECURSIVE",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "RETURNING",
    "UNION",
    "ALL",
    "EXCEPT",
    "INTERSECT",
    "BETWEEN",
    "LIKE",
    "ILIKE",
    "EXISTS",
    "CREATE",
    "TABLE",
    "VIEW",
    "INDEX",
    "ALTER",
    "DROP",
    "PRIMARY",
    "KEY",
    "FOREIGN",
    "REFERENCES",
    "DEFAULT",
    "CONSTRAINT",
    "EXPLAIN",
    "ANALYZE",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
];

#[derive(Debug, Clone)]
enum FmtTok {
    Word(String),
    Literal(String),
    Comment(String),
    Punct(char),
}

fn lex_for_format(sql: &str) -> Vec<FmtTok> {
    let bytes = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push(FmtTok::Comment(sql[start..i].to_string()));
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(FmtTok::Comment(sql[start..i].to_string()));
            continue;
        }
        if b == b'\'' || b == b'"' {
            let quote = b;
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == quote {
                    if i + 1 < bytes.len() && bytes[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(FmtTok::Literal(sql[start..i].to_string()));
            continue;
        }
        if b.is_ascii_alphanumeric() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(FmtTok::Word(sql[start..i].to_string()));
            continue;
        }
        out.push(FmtTok::Punct(b as char));
        i += 1;
    }

    out
}

/// Format SQL queries with consistent uppercase keywords and clause line breaks.
pub fn format_sql(sql: &str) -> String {
    // `GO` lines separate SQL Server batches: format around them, never into them.
    if sql.lines().any(is_go_line) {
        let mut out: Vec<String> = Vec::new();
        let mut batch = String::new();
        for line in sql.lines() {
            if is_go_line(line) {
                if !batch.trim().is_empty() {
                    out.push(format_sql(&batch));
                }
                out.push(line.trim().to_string());
                batch.clear();
            } else {
                batch.push_str(line);
                batch.push('\n');
            }
        }
        if !batch.trim().is_empty() {
            out.push(format_sql(&batch));
        }
        return out.join("\n");
    }
    let stmts = split_statements(sql);
    if stmts.is_empty() {
        return sql.to_string();
    }

    stmts
        .into_iter()
        .map(format_single_statement)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn format_single_statement(stmt: &str) -> String {
    let toks = lex_for_format(stmt);
    let mut out = String::new();
    let mut paren_depth: usize = 0;
    let mut in_select_list = false;
    let mut idx = 0;

    while idx < toks.len() {
        match &toks[idx] {
            FmtTok::Comment(c) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(c);
                out.push('\n');
                idx += 1;
            }
            FmtTok::Punct(ch) => {
                match *ch {
                    '(' => {
                        let prev_word = idx.checked_sub(1).and_then(|p| match &toks[p] {
                            FmtTok::Word(w) => Some(w.to_ascii_uppercase()),
                            _ => None,
                        });
                        let attach = prev_word
                            .as_deref()
                            .is_some_and(|w| !UPPER_KEYWORDS.contains(&w));
                        if !attach && !out.is_empty() && !out.ends_with(['\n', ' ', '(']) {
                            out.push(' ');
                        }
                        out.push('(');
                        paren_depth += 1;
                    }
                    ')' => {
                        paren_depth = paren_depth.saturating_sub(1);
                        out.push(')');
                    }
                    ',' => {
                        out.push(',');
                        if paren_depth == 0 && in_select_list {
                            out.push_str("\n    ");
                        } else {
                            out.push(' ');
                        }
                    }
                    '.' => out.push('.'),
                    ';' => out.push(';'),
                    other => {
                        if !out.is_empty() && !out.ends_with(['\n', ' ', '(']) {
                            out.push(' ');
                        }
                        out.push(other);
                    }
                }
                idx += 1;
            }
            FmtTok::Literal(lit) => {
                append_spaced(&mut out, lit);
                idx += 1;
            }
            FmtTok::Word(raw) => {
                let up = raw.to_ascii_uppercase();
                let next_up = toks.get(idx + 1).and_then(|t| match t {
                    FmtTok::Word(w) => Some(w.to_ascii_uppercase()),
                    _ => None,
                });

                // Compound clauses at top level
                if paren_depth == 0 {
                    if matches!(
                        (up.as_str(), next_up.as_deref()),
                        ("LEFT", Some("JOIN"))
                            | ("RIGHT", Some("JOIN"))
                            | ("INNER", Some("JOIN"))
                            | ("CROSS", Some("JOIN"))
                            | ("FULL", Some("JOIN"))
                            | ("GROUP", Some("BY"))
                            | ("ORDER", Some("BY"))
                    ) {
                        in_select_list = false;
                        push_newline(&mut out);
                        out.push_str(&up);
                        out.push(' ');
                        out.push_str(next_up.as_deref().unwrap_or_default());
                        idx += 2;
                        continue;
                    }

                    if up == "SELECT" {
                        in_select_list = true;
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push_str("SELECT\n    ");
                        idx += 1;
                        continue;
                    }

                    if MAJOR_SINGLE_CLAUSES.contains(&up.as_str()) {
                        in_select_list = false;
                        push_newline(&mut out);
                        out.push_str(&up);
                        idx += 1;
                        continue;
                    }

                    if matches!(up.as_str(), "AND" | "OR") {
                        push_newline(&mut out);
                        out.push_str("    ");
                        out.push_str(&up);
                        idx += 1;
                        continue;
                    }
                }

                let rendered = if UPPER_KEYWORDS.contains(&up.as_str()) {
                    up.as_str()
                } else {
                    raw.as_str()
                };
                append_spaced(&mut out, rendered);
                idx += 1;
            }
        }
    }

    out.trim().to_string()
}

fn push_newline(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn append_spaced(out: &mut String, piece: &str) {
    if !out.is_empty() && !out.ends_with(['\n', ' ', '(', '.']) {
        out.push(' ');
    }
    out.push_str(piece);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_compact_sql_query() {
        let messy = "select u.id, u.email from users u left join organizations o on o.id = u.org_id where u.active = 1 and o.plan = 'pro' order by u.id desc limit 20;";
        let formatted = format_sql(messy);
        assert!(formatted.starts_with("SELECT\n    u.id,\n    u.email\nFROM users u"));
        assert!(formatted.contains("\nLEFT JOIN organizations o"));
        assert!(formatted.contains("\nWHERE u.active = 1\n    AND o.plan = 'pro'"));
        assert!(formatted.contains("\nORDER BY u.id DESC\nLIMIT 20;"));
    }
}

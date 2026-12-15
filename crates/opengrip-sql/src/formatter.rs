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
        let ch = sql[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            i += ch.len_utf8();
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
        if ch.is_alphanumeric() || ch == '_' {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let next_ch = sql[i..].chars().next().unwrap();
                if next_ch.is_alphanumeric() || next_ch == '_' {
                    i += next_ch.len_utf8();
                } else {
                    break;
                }
            }
            out.push(FmtTok::Word(sql[start..i].to_string()));
            continue;
        }
        out.push(FmtTok::Punct(ch));
        i += ch.len_utf8();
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

    #[test]
    fn preserves_multibyte_utf8_identifiers_literals_comments_and_punct() {
        let sql = "select u.año, u.café, '€10 🚀' as moneda -- ñoño\n /* résumé */ from naïve u where u.símbolo ≠ '—';";
        let formatted = format_sql(sql);
        assert!(formatted.contains("u.año"), "got: {formatted}");
        assert!(formatted.contains("u.café"), "got: {formatted}");
        assert!(formatted.contains("'€10 🚀'"), "got: {formatted}");
        assert!(formatted.contains("-- ñoño"), "got: {formatted}");
        assert!(formatted.contains("/* résumé */"), "got: {formatted}");
        assert!(formatted.contains("FROM naïve u"), "got: {formatted}");
        assert!(formatted.contains("u.símbolo ≠ '—'"), "got: {formatted}");
    }

    #[test]
    fn formats_tsql_go_batches_without_merging() {
        let sql =
            "select 1 from a\nGO\nselect 2 from b\ngo 2\nGO -- batch separator\nselect 3 from c";
        let formatted = format_sql(sql);
        let lines: Vec<&str> = formatted.lines().collect();
        assert!(lines.contains(&"GO"));
        assert!(lines.contains(&"go 2"));
        assert!(lines.contains(&"GO -- batch separator"));
        assert!(formatted.contains("FROM a\nGO\nSELECT"));
        assert!(formatted.contains("FROM b\ngo 2\nGO -- batch separator\nSELECT"));
    }

    #[test]
    fn handles_empty_whitespace_and_multi_statements() {
        assert_eq!(format_sql(""), "");
        assert_eq!(format_sql("   \n\t  "), "   \n\t  ");

        let multi = "select 1; select 2; select 3;";
        let formatted = format_sql(multi);
        assert_eq!(
            formatted,
            "SELECT\n    1;\n\nSELECT\n    2;\n\nSELECT\n    3;"
        );
    }

    #[test]
    fn formats_comments_parens_functions_and_subqueries() {
        let sql = "/* top */ select count(id), sum(amount) from orders where id in (select user_id from users where active = true) -- tail";
        let formatted = format_sql(sql);
        assert!(formatted.starts_with("/* top */\nSELECT\n    count(id),\n    sum(amount)"));
        assert!(formatted.contains("IN (SELECT user_id FROM users WHERE active = TRUE)"));
        assert!(formatted.contains("\n-- tail"));
    }

    #[test]
    fn formats_compound_clauses_dml_and_escaped_quotes() {
        let joins = "select a.id from a right join b on a.id = b.id inner join c on c.id = b.id cross join d full join e on e.id = d.id group by a.id having count(a.id) > 1 union select id from f except select id from g intersect select id from h offset 5;";
        let fj = format_sql(joins);
        for clause in [
            "\nRIGHT JOIN b",
            "\nINNER JOIN c",
            "\nCROSS JOIN d",
            "\nFULL JOIN e",
            "\nGROUP BY a.id",
            "\nHAVING count(a.id) > 1",
            "\nUNION\nSELECT",
            "\nEXCEPT\nSELECT",
            "\nINTERSECT\nSELECT",
            "\nOFFSET 5;",
        ] {
            assert!(fj.contains(clause), "missing {clause:?} in:\n{fj}");
        }

        let ins = "insert into \"my\"\"tbl\" (a, b) values ('o''brien', 'ok') returning id;";
        let fi = format_sql(ins);
        assert!(fi.contains("INSERT INTO \"my\"\"tbl\" (a, b)"));
        assert!(fi.contains("\nVALUES ('o''brien', 'ok')"));
        assert!(fi.contains("\nRETURNING id;"));

        let upd = "update users set active = false where id = 1 or id = 2 returning id;";
        let fu = format_sql(upd);
        assert!(fu.contains(
            "UPDATE users\nSET active = FALSE\nWHERE id = 1\n    OR id = 2\nRETURNING id;"
        ));

        let del = "delete from users where id = 1;";
        let fd = format_sql(del);
        assert!(fd.contains("DELETE\nFROM users\nWHERE id = 1;"));
    }

    #[test]
    fn format_sql_is_idempotent_across_query_corpus() {
        let corpus = [
            "select u.id, u.email from users u left join orgs o on o.id = u.org_id where u.active = 1 and o.plan = 'pro' order by u.id desc limit 20;",
            "select count(id), coalesce(name, 'anon') from users where id in (1, 2, 3) group by name having count(id) > 1;",
            "insert into users (id, name) values (1, 'O''Brien') returning id;",
            "update users set name = 'café' where id = 1 or id = 2;",
            "delete from users where active = false;",
            "select 1;\nselect 2;",
            "select 1 from a\nGO\nselect 2 from b",
            "/* header */\nselect a.año from tbl a -- inline\nwhere a.x = '€';",
        ];
        for sql in corpus {
            let once = format_sql(sql);
            let twice = format_sql(&once);
            assert_eq!(once, twice, "format_sql not idempotent for:\n{sql}");
        }
    }
}

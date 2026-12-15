//! SQL Server (T-SQL) specifics: batch splitting and statement classification.

use crate::{dialect_for, has_executable_sql};
use opengrip_core::EngineKind;
use sqlparser::ast::Statement;
use sqlparser::parser::Parser;
use std::ops::Range;

#[derive(Default)]
pub(crate) struct Scan {
    /// Byte offset just past each `;` outside strings, identifiers and comments.
    pub(crate) semicolons: Vec<usize>,
    /// Each `GO` separator line, including its newline.
    separators: Vec<Range<usize>>,
    /// Upper-cased bare words with their offsets.
    pub(crate) words: Vec<(usize, String)>,
}

/// Whether `line` is a `GO [count]` batch separator, as understood by SSMS and `sqlcmd`.
pub(crate) fn is_go_line(line: &str) -> bool {
    let code = line.split("--").next().unwrap_or_default();
    let mut parts = code.split_whitespace();
    parts
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("GO"))
        && parts
            .next()
            .is_none_or(|count| count.parse::<u32>().is_ok())
        && parts.next().is_none()
}

/// Bare words and semicolons of `sql`, skipping strings, quoted identifiers and comments.
pub(crate) fn scan_words(sql: &str) -> Scan {
    scan(sql)
}

fn scan(sql: &str) -> Scan {
    let bytes = sql.as_bytes();
    let mut out = Scan::default();
    let mut comment_depth = 0usize;
    // The closing delimiter of the string or quoted identifier being read.
    let mut quote: Option<u8> = None;
    let mut i = 0;
    let mut at_line_start = true;
    while i < bytes.len() {
        if at_line_start && quote.is_none() && comment_depth == 0 {
            let end = sql[i..].find('\n').map_or(sql.len(), |n| i + n + 1);
            if is_go_line(&sql[i..end]) {
                out.separators.push(i..end);
                i = end;
                continue;
            }
        }
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        at_line_start = b == b'\n';
        if let Some(close) = quote {
            if b == close {
                if next == Some(close) {
                    i += 1;
                } else {
                    quote = None;
                }
            }
        } else if b == b'/' && next == Some(b'*') {
            comment_depth += 1;
            i += 1;
        } else if comment_depth > 0 {
            if b == b'*' && next == Some(b'/') {
                comment_depth -= 1;
                i += 1;
            }
        } else if b == b'-' && next == Some(b'-') {
            i = sql[i..].find('\n').map_or(sql.len(), |n| i + n);
            continue;
        } else if b == b'\'' || b == b'"' || b == b'`' {
            quote = Some(b);
        } else if b == b'[' {
            quote = Some(b']');
        } else if b == b';' {
            out.semicolons.push(i + 1);
        } else if b.is_ascii_alphabetic() || b == b'_' || b == b'@' || b == b'#' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'@' | b'#'))
            {
                i += 1;
            }
            out.words.push((start, sql[start..i].to_ascii_uppercase()));
            continue;
        }
        i += 1;
    }
    out
}

/// Whether a batch has to be sent whole: it declares variables, has control flow, or defines a
/// routine, so cutting it at semicolons would change its meaning.
fn is_procedural(words: &[(usize, String)], semicolons: &[usize]) -> bool {
    words.iter().enumerate().any(|(ix, (at, word))| {
        let following = words.get(ix + 1).map(|(_, w)| w.as_str());
        let starts_statement =
            ix == 0 || semicolons.iter().any(|&s| s <= *at && s > words[ix - 1].0);
        match word.as_str() {
            "DECLARE" | "PROC" | "PROCEDURE" | "FUNCTION" | "TRIGGER" => true,
            "BEGIN" => !matches!(following, Some("TRAN" | "TRANSACTION" | "DISTRIBUTED")),
            "IF" | "WHILE" => starts_statement,
            _ => word.starts_with('@') && !word.starts_with("@@"),
        }
    })
}

/// Byte ranges of the pieces of a T-SQL script that are executed one at a time: batches separated
/// by `GO`, further split at `;` when that is safe.
pub(crate) fn statement_ranges(sql: &str) -> Vec<Range<usize>> {
    let scanned = scan(sql);
    let mut batches = Vec::new();
    let mut start = 0;
    for separator in &scanned.separators {
        batches.push(start..separator.start);
        start = separator.end;
    }
    batches.push(start..sql.len());

    let mut ranges = Vec::new();
    for batch in batches {
        let within = |at: &usize| *at >= batch.start && *at < batch.end;
        let words: Vec<(usize, String)> = scanned
            .words
            .iter()
            .filter(|(at, _)| within(at))
            .cloned()
            .collect();
        let semicolons: Vec<usize> = scanned
            .semicolons
            .iter()
            .copied()
            .filter(|&end| end > batch.start && end <= batch.end)
            .collect();
        let mut from = batch.start;
        if !is_procedural(&words, &semicolons) {
            for end in semicolons {
                if has_executable_sql(&sql[from..end]) {
                    ranges.push(from..end);
                }
                from = end;
            }
        }
        if from < batch.end && has_executable_sql(&sql[from..batch.end]) {
            ranges.push(from..batch.end);
        }
    }
    ranges
}

/// [`crate::is_read_only_sql`] for T-SQL. SQL Server has no read-only session mode, so this is
/// the only guard there.
pub fn is_read_only_tsql(sql: &str) -> bool {
    crate::is_read_only_sql(sql, EngineKind::MsSql)
}

/// Whether `sql` is exactly one `INSERT`, `UPDATE` or `DELETE` that returns no rows, so it can be
/// run for its affected-row count.
pub fn is_single_dml_without_output(sql: &str, engine: EngineKind) -> bool {
    if scan(sql).words.iter().any(|(_, word)| word == "OUTPUT") {
        return false;
    }
    let Ok(statements) = Parser::parse_sql(dialect_for(engine).as_ref(), sql) else {
        return false;
    };
    match statements.as_slice() {
        [Statement::Insert(insert)] => insert.returning.is_none(),
        [Statement::Update { returning, .. }] => returning.is_none(),
        [Statement::Delete(delete)] => delete.returning.is_none(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(sql: &str) -> Vec<&str> {
        statement_ranges(sql)
            .into_iter()
            .map(|r| sql[r].trim())
            .collect()
    }

    #[test]
    fn splits_on_go_and_semicolons() {
        assert_eq!(
            split("SELECT 1; SELECT 2;\nGO\nSELECT 3\n go 2 -- again\nSELECT 4"),
            ["SELECT 1;", "SELECT 2;", "SELECT 3", "SELECT 4"]
        );
    }

    #[test]
    fn go_and_semicolons_inside_quotes_or_comments_are_text() {
        let sql = "SELECT 'a;\nGO\nb', [x;y]]z] /*\nGO\n; */ FROM t";
        assert_eq!(split(sql), [sql]);
        // `go` as part of a longer line is an identifier, not a separator.
        assert_eq!(split("SELECT go\nFROM t"), ["SELECT go\nFROM t"]);
    }

    #[test]
    fn keeps_procedural_batches_whole() {
        let declared = "DECLARE @n int = 1; SELECT @n;";
        assert_eq!(split(declared), [declared]);
        let procedure = "CREATE PROCEDURE p AS\nSELECT 1;\nSELECT 2;";
        assert_eq!(
            split(&format!("{procedure}\nGO\nSELECT 3; SELECT 4")),
            [procedure, "SELECT 3;", "SELECT 4"]
        );
        let block = "IF 1 = 1 BEGIN PRINT 'a'; END;";
        assert_eq!(split(block), [block]);
        // Plain transaction statements and `DROP ... IF EXISTS` still split.
        assert_eq!(split("BEGIN TRAN; SELECT 1; COMMIT").len(), 3);
        assert_eq!(split("DROP TABLE IF EXISTS t; SELECT @@VERSION").len(), 2);
    }

    #[test]
    fn read_only_check_fails_closed() {
        for sql in [
            "SELECT 1",
            "SELECT TOP 5 * FROM [dbo].[delete] WHERE note = 'DROP TABLE x'",
            "WITH a AS (SELECT 1 AS n) SELECT n FROM a",
            "SELECT 1; SELECT 2",
        ] {
            assert!(is_read_only_tsql(sql), "{sql}");
        }
        for sql in [
            "DELETE FROM t",
            "SELECT * INTO copy FROM t",
            "EXEC sp_who",
            "sp_rename 't', 'u'",
            "SELECT 1 DELETE FROM t",
            "SELECT 1; UPDATE t SET a = 1",
            "WITH a AS (SELECT 1 AS n) DELETE FROM t",
            "DECLARE @x int",
        ] {
            assert!(!is_read_only_tsql(sql), "{sql}");
        }
    }

    #[test]
    fn detects_single_dml() {
        let dml = |sql| is_single_dml_without_output(sql, EngineKind::MsSql);
        assert!(dml("UPDATE t SET a = 1"));
        assert!(dml("INSERT INTO t (a) VALUES (N'output')"));
        assert!(dml("DELETE FROM t WHERE a = 1;"));
        assert!(!dml("DELETE FROM t OUTPUT deleted.a"));
        assert!(!dml("UPDATE t SET a = 1; SELECT 1"));
        assert!(!dml("SELECT 1"));
        assert!(!dml("CREATE TABLE t (a int)"));
    }

    #[test]
    fn is_go_line_handles_crlf_counts_comments_and_rejects_invalid() {
        assert!(is_go_line("GO"));
        assert!(is_go_line("go\r\n"));
        assert!(is_go_line("   Go   0  \r\n"));
        assert!(is_go_line("GO 5 -- repeat"));
        assert!(is_go_line("GO--comment"));
        assert!(is_go_line("\tGO\t2\r\n"));

        assert!(!is_go_line(""));
        assert!(!is_go_line("GO abc"));
        assert!(!is_go_line("GO 2 extra"));
        assert!(!is_go_line("GOTO label"));
        assert!(!is_go_line("-- GO"));
        assert!(!is_go_line("SELECT 1; GO"));
    }

    #[test]
    fn scanner_handles_nested_comments_and_escaped_delimiters() {
        let sql = "SELECT 'a''b;\nGO\nc', \"d\"\"e;\", `f``g;`, [x]]y;\nGO\nz] /* outer /* GO ; */ still comment\nGO\n*/ FROM t";
        assert_eq!(split(sql), [sql]);
    }

    #[test]
    fn classifies_procedural_vs_splittable_batches() {
        // Procedural batches stay intact
        for batch in [
            "CREATE PROC p AS SELECT 1; SELECT 2;",
            "CREATE FUNCTION f() RETURNS int AS BEGIN RETURN 1; END;",
            "CREATE TRIGGER tr ON t AFTER INSERT AS SELECT 1; SELECT 2;",
            "WHILE 1 = 1 SELECT 1; SELECT 2;",
            "BEGIN TRY SELECT 1; SELECT 2; END TRY BEGIN CATCH END CATCH;",
            "SET @x = 1; SELECT @x;",
        ] {
            assert_eq!(split(batch), [batch], "should stay whole: {batch}");
        }

        // Plain transaction / system variable batches split on semicolons
        assert_eq!(split("BEGIN TRANSACTION; SELECT 1; COMMIT;").len(), 3);
        assert_eq!(
            split("BEGIN DISTRIBUTED TRANSACTION; SELECT 1; COMMIT;").len(),
            3
        );
        assert_eq!(split("SELECT @@ROWCOUNT; SELECT @@VERSION;").len(), 2);
    }

    #[test]
    fn detects_single_dml_across_engines_including_returning_and_merge() {
        // Postgres
        assert!(is_single_dml_without_output(
            "INSERT INTO t (a) VALUES (1)",
            EngineKind::Postgres
        ));
        assert!(is_single_dml_without_output(
            "UPDATE t SET a = 2 WHERE id = 1",
            EngineKind::Postgres
        ));
        assert!(is_single_dml_without_output(
            "DELETE FROM t WHERE id = 1",
            EngineKind::Postgres
        ));
        assert!(!is_single_dml_without_output(
            "INSERT INTO t (a) VALUES (1) RETURNING id",
            EngineKind::Postgres
        ));
        assert!(!is_single_dml_without_output(
            "UPDATE t SET a = 2 RETURNING *",
            EngineKind::Postgres
        ));
        assert!(!is_single_dml_without_output(
            "DELETE FROM t WHERE id = 1 RETURNING id",
            EngineKind::Postgres
        ));

        // SQLite
        assert!(is_single_dml_without_output(
            "INSERT INTO t (a) VALUES (1)",
            EngineKind::Sqlite
        ));
        assert!(!is_single_dml_without_output(
            "INSERT INTO t (a) VALUES (1) RETURNING a",
            EngineKind::Sqlite
        ));

        // MsSql OUTPUT and MERGE and unparseable SQL
        assert!(!is_single_dml_without_output(
            "INSERT INTO t (a) OUTPUT inserted.a VALUES (1)",
            EngineKind::MsSql
        ));
        assert!(!is_single_dml_without_output(
            "UPDATE t SET a = 1 OUTPUT deleted.a",
            EngineKind::MsSql
        ));
        assert!(!is_single_dml_without_output(
            "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE;",
            EngineKind::MsSql
        ));
        assert!(!is_single_dml_without_output(
            "NOT VALID SQL ???",
            EngineKind::MsSql
        ));
    }
}

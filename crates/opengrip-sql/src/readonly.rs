//! A fail-closed check for read-only connections: SQL is allowed only if it is known to read.
//!
//! This is the client-side guard. Engines with a server-side read-only mode use that too, since
//! no text inspection can see what a function called from a `SELECT` does.

use crate::dialect_for;
use crate::tsql::scan_words;
use opengrip_core::EngineKind;
use sqlparser::ast::{Query, SetExpr, Statement};
use sqlparser::parser::Parser;

/// Reserved words that start or turn a statement into a write. They guard against the parser
/// accepting a write as, say, a column alias.
const WRITE_WORDS: &[&str] = &[
    "INSERT", "UPDATE", "DELETE", "MERGE", "DROP", "ALTER", "CREATE", "TRUNCATE", "INTO", "GRANT",
    "REVOKE", "EXEC", "EXECUTE",
];
const TSQL_WRITE_WORDS: &[&str] = &["DENY", "BACKUP", "RESTORE", "KILL", "SHUTDOWN", "DBCC"];

/// Pragmas that only report, even though they take an argument.
const READ_PRAGMAS: &[&str] = &[
    "TABLE_INFO",
    "TABLE_XINFO",
    "FOREIGN_KEY_LIST",
    "INDEX_LIST",
    "INDEX_INFO",
    "INDEX_XINFO",
];
/// Pragmas that act even without an argument.
const ACTING_PRAGMAS: &[&str] = &[
    "OPTIMIZE",
    "WAL_CHECKPOINT",
    "INCREMENTAL_VACUUM",
    "SHRINK_MEMORY",
];

/// Whether every statement in `sql` only reads. Anything not recognized counts as a write.
pub fn is_read_only_sql(sql: &str, engine: EngineKind) -> bool {
    let scanned = scan_words(sql);
    let words: Vec<&str> = scanned.words.iter().map(|(_, w)| w.as_str()).collect();
    let Some(&first) = words.first() else {
        return false;
    };
    // No words after a semicolon.
    let single = scanned
        .semicolons
        .iter()
        .all(|&end| scanned.words.iter().all(|(at, _)| *at < end));
    let sqlite = matches!(engine, EngineKind::Sqlite | EngineKind::LibSql);
    let tsql = engine == EngineKind::MsSql;

    // These statements are reads by nature, and their syntax varies too much to parse.
    if !tsql && single && matches!(first, "SHOW" | "DESCRIBE" | "DESC") {
        return true;
    }
    if sqlite && first == "PRAGMA" {
        let name = words.get(1).copied().unwrap_or_default();
        let name = match name {
            "MAIN" | "TEMP" => words.get(2).copied().unwrap_or_default(),
            other => other,
        };
        let has_argument = sql.contains('=') || sql.contains('(');
        return single
            && (READ_PRAGMAS.contains(&name) && !sql.contains('=')
                || !has_argument && !ACTING_PRAGMAS.contains(&name));
    }

    let writes = words
        .iter()
        .any(|word| WRITE_WORDS.contains(word) || tsql && TSQL_WRITE_WORDS.contains(word));
    if writes {
        return false;
    }
    // `EXPLAIN ANALYZE` runs the statement, so only a plain query may follow it.
    if first == "EXPLAIN" && single {
        return !words.contains(&"ANALYZE") || words.contains(&"SELECT");
    }

    match Parser::parse_sql(dialect_for(engine).as_ref(), sql) {
        Ok(statements) => {
            !statements.is_empty()
                && statements.iter().all(|statement| match statement {
                    Statement::Query(query) => query_reads(query),
                    Statement::Use(_) => !tsql,
                    _ => false,
                })
        }
        // Dialect syntax the parser lacks (`CONNECT BY`, `FINAL`, ...). One `SELECT` without
        // write words cannot modify data. T-SQL needs no `;` between statements, so not there.
        Err(_) => !tsql && single && first == "SELECT",
    }
}

fn query_reads(query: &Query) -> bool {
    fn body_reads(body: &SetExpr) -> bool {
        match body {
            SetExpr::Select(select) => select.into.is_none(),
            SetExpr::Query(query) => query_reads(query),
            SetExpr::SetOperation { left, right, .. } => body_reads(left) && body_reads(right),
            SetExpr::Values(_) | SetExpr::Table(_) => true,
            _ => false,
        }
    }
    query.locks.is_empty()
        && query
            .with
            .as_ref()
            .is_none_or(|with| with.cte_tables.iter().all(|cte| query_reads(&cte.query)))
        && body_reads(&query.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use EngineKind::{BigQuery, ClickHouse, LibSql, MySql, Oracle, Snowflake};

    #[test]
    fn allows_reads() {
        for (engine, sql) in [
            (MySql, "SELECT * FROM `delete` WHERE note = 'DROP TABLE x';"),
            (MySql, "-- list\nSHOW FULL PROCESSLIST"),
            (MySql, "SHOW CREATE TABLE t"),
            (MySql, "DESCRIBE t"),
            (MySql, "SELECT 1; SELECT 2"),
            (MySql, "EXPLAIN SELECT * FROM t"),
            (MySql, "USE shop"),
            (Oracle, "SELECT * FROM emp CONNECT BY PRIOR id = boss"),
            (
                Oracle,
                "WITH a AS (SELECT 1 AS n FROM dual) SELECT n FROM a",
            ),
            (ClickHouse, "SELECT * FROM t FINAL"),
            (LibSql, "PRAGMA table_info(\"t\")"),
            (LibSql, "PRAGMA foreign_keys"),
            (Snowflake, "SELECT 1"),
            (BigQuery, "SELECT * FROM `p.d.t` LIMIT 5"),
        ] {
            assert!(is_read_only_sql(sql, engine), "{engine:?} {sql}");
        }
    }

    #[test]
    fn rejects_writes_and_the_unknown() {
        for (engine, sql) in [
            (Oracle, "BEGIN DELETE FROM t; COMMIT; END;"),
            (Oracle, "DECLARE n NUMBER; BEGIN UPDATE t SET a = 1; END;"),
            (Oracle, "-- c\nBEGIN my_proc; END;"),
            (Oracle, "SELECT * FROM t FOR UPDATE"),
            (MySql, "LOAD DATA INFILE 'x' INTO TABLE t"),
            (MySql, "SELECT 1; OPTIMIZE TABLE t"),
            (MySql, "SELECT * FROM t INTO OUTFILE '/tmp/x'"),
            (MySql, "SET SESSION TRANSACTION READ WRITE"),
            (MySql, "CALL p()"),
            (MySql, "SHOW TABLES; DELETE FROM t"),
            (MySql, "SELECT 'a\\'; DELETE FROM t; -- '"),
            (MySql, "EXPLAIN ANALYZE DELETE FROM t"),
            (ClickHouse, "OPTIMIZE TABLE t FINAL"),
            (LibSql, "VACUUM"),
            (LibSql, "PRAGMA journal_mode = DELETE"),
            (LibSql, "PRAGMA journal_mode(WAL)"),
            (LibSql, "PRAGMA optimize"),
            (Snowflake, "COPY INTO t FROM @stage"),
            (BigQuery, "-- nothing"),
        ] {
            assert!(!is_read_only_sql(sql, engine), "{engine:?} {sql}");
        }
    }
}

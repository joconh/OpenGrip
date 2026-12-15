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

    #[test]
    fn fail_closed_corpus_across_all_ten_sql_engines() {
        use EngineKind::{DuckDb, MsSql, Postgres, Sqlite};

        let read_cases = [
            // Postgres
            (Postgres, "SELECT 1"),
            (Postgres, "WITH c AS (SELECT 1) SELECT * FROM c"),
            (Postgres, "EXPLAIN SELECT * FROM users"),
            (Postgres, "EXPLAIN ANALYZE SELECT * FROM users"),
            (Postgres, "VALUES (1, 'a'), (2, 'b')"),
            (Postgres, "SELECT * FROM users UNION TABLE admins"),
            (Postgres, "(SELECT 1)"),
            (Postgres, "SELECT 1 UNION SELECT 2"),
            // DuckDB
            (DuckDb, "SELECT * FROM read_parquet('a.parquet')"),
            (DuckDb, "DESCRIBE users"),
            (DuckDb, "SHOW TABLES"),
            // SQLite & LibSql PRAGMAs
            (Sqlite, "PRAGMA main.table_info(users)"),
            (Sqlite, "PRAGMA temp.table_xinfo(users)"),
            (Sqlite, "PRAGMA foreign_key_list(users)"),
            (Sqlite, "PRAGMA index_list(users)"),
            (Sqlite, "PRAGMA index_info(idx_u)"),
            (Sqlite, "PRAGMA index_xinfo(idx_u)"),
            (Sqlite, "PRAGMA foreign_keys"),
            (LibSql, "PRAGMA main.table_info('users')"),
            // MsSql
            (MsSql, "SELECT 1"),
            (MsSql, "EXPLAIN SELECT 1"),
            // MySQL / Oracle / ClickHouse / Snowflake / BigQuery
            (MySql, "DESC users"),
            (Oracle, "SELECT 1 FROM dual"),
            (ClickHouse, "SELECT 1"),
            (Snowflake, "SHOW TABLES"),
            (BigQuery, "SELECT 1"),
        ];
        for (engine, sql) in read_cases {
            assert!(
                is_read_only_sql(sql, engine),
                "expected read-only: {engine:?} {sql}"
            );
        }

        let write_cases = [
            // Postgres writable CTEs, locks in CTEs, EXPLAIN ANALYZE DML
            (
                Postgres,
                "WITH d AS (DELETE FROM users RETURNING *) SELECT * FROM d",
            ),
            (
                Postgres,
                "WITH u AS (UPDATE users SET a = 1 RETURNING *) SELECT * FROM u",
            ),
            (
                Postgres,
                "WITH c AS (SELECT * FROM users FOR UPDATE) SELECT * FROM c",
            ),
            (
                Postgres,
                "WITH c AS (SELECT * FROM users FOR SHARE) SELECT * FROM c",
            ),
            (Postgres, "SELECT * FROM users FOR SHARE"),
            (Postgres, "EXPLAIN ANALYZE DELETE FROM users"),
            (Postgres, "EXPLAIN ANALYZE INSERT INTO users VALUES (1)"),
            (Postgres, "EXPLAIN SELECT 1; DELETE FROM users"),
            (Postgres, "COPY users TO '/tmp/x'"),
            (Postgres, "GRANT SELECT ON users TO public"),
            (Postgres, "REVOKE SELECT ON users FROM public"),
            (Postgres, "TRUNCATE TABLE users"),
            (Postgres, "SELECT 1 UNION SELECT * INTO backup FROM users"),
            (Postgres, "(SELECT * INTO backup FROM users)"),
            // DuckDB writes
            (DuckDb, "COPY users TO 'out.csv'"),
            (DuckDb, "ATTACH 'other.db' AS other"),
            // SQLite acting pragmas & write pragmas
            (Sqlite, "PRAGMA wal_checkpoint"),
            (Sqlite, "PRAGMA main.wal_checkpoint"),
            (Sqlite, "PRAGMA incremental_vacuum"),
            (Sqlite, "PRAGMA shrink_memory"),
            (Sqlite, "PRAGMA optimize"),
            (Sqlite, "PRAGMA main.table_info = 1"),
            (Sqlite, "PRAGMA table_info(users); DELETE FROM users"),
            (LibSql, "PRAGMA wal_checkpoint"),
            // MsSql TSQL_WRITE_WORDS & disallowed USE/SHOW/DESCRIBE/DESC
            (MsSql, "DENY SELECT ON dbo.users TO guest"),
            (MsSql, "BACKUP DATABASE app TO DISK = 'a.bak'"),
            (MsSql, "RESTORE DATABASE app FROM DISK = 'a.bak'"),
            (MsSql, "KILL 55"),
            (MsSql, "SHUTDOWN"),
            (MsSql, "DBCC CHECKDB"),
            (MsSql, "USE master"),
            (MsSql, "SHOW TABLES"),
            (MsSql, "DESCRIBE users"),
            (MsSql, "DESC users"),
            // Empty / comments
            (Postgres, ""),
            (Sqlite, "   -- only comment"),
            (MsSql, "/* only block comment */"),
            // EXPLAIN ANALYZE without SELECT
            (MySql, "EXPLAIN ANALYZE CALL my_proc()"),
        ];
        for (engine, sql) in write_cases {
            assert!(
                !is_read_only_sql(sql, engine),
                "expected write/rejected: {engine:?} {sql}"
            );
        }
    }
}

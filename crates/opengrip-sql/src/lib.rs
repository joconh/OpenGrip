pub mod compare;
pub mod ddl;
pub mod er;
pub mod explain;
pub mod formatter;
pub mod intel;
pub mod params;
mod readonly;
pub mod refactor;
mod tsql;

pub use compare::{DataDiff, RowDiffEntry, RowDiffKind, compare_query_results};
pub use ddl::{
    AlterTableOp, DiffChange, SchemaDiff, diff_schemas, generate_add_column_sql,
    generate_alter_table_sql, generate_table_ddl,
};
pub use er::{ErDiagram, ErEdge, ErLayeredLayout, ErLayoutNode, ErNode, ErOrthogonalEdge};
pub use explain::{
    ExplainComparison, PlanNode, QueryPlan, build_explain_sql, compare_explain_plans,
    parse_explain_result,
};
pub use formatter::format_sql;
pub use intel::{
    CompletionKind, CompletionResult, DefinitionTarget, DiagSeverity, FoldRegion, ScriptUsage,
    SqlCompletion, SqlDiagnostic, SqlHover, complete_sql, detect_sql_fold_regions, diagnose_sql,
    extract_cte_columns, find_usages_in_sources, hover_sql, resolve_definition_at_offset,
};
pub use params::{QueryParam, bind_query_params, extract_query_params, unique_param_names};
pub use readonly::is_read_only_sql;
pub use refactor::{
    expand_select_star, extract_subquery_to_cte, qualify_columns, rename_sql_identifier,
};
pub use tsql::{is_read_only_tsql, is_single_dml_without_output};

use opengrip_core::EngineKind;
use sqlparser::ast::{GroupByExpr, SetExpr, Statement, TableFactor};
use sqlparser::dialect::{
    AnsiDialect, BigQueryDialect, ClickHouseDialect, Dialect, DuckDbDialect, MsSqlDialect,
    MySqlDialect, PostgreSqlDialect, SQLiteDialect, SnowflakeDialect,
};
use sqlparser::parser::Parser;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyWarning {
    DeleteWithoutWhere,
    UpdateWithoutWhere,
    DropObject(String),
    TruncateTable,
}

impl SafetyWarning {
    pub fn message(&self) -> String {
        match self {
            Self::DeleteWithoutWhere => "DELETE statement has no WHERE clause".to_string(),
            Self::UpdateWithoutWhere => "UPDATE statement has no WHERE clause".to_string(),
            Self::DropObject(obj) => format!("Destructive DROP statement ({obj})"),
            Self::TruncateTable => "Destructive TRUNCATE statement".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SqlAnalysis {
    pub statement_count: usize,
    pub is_write: bool,
    pub warnings: Vec<SafetyWarning>,
}

pub(crate) fn dialect_for(engine: EngineKind) -> Box<dyn Dialect> {
    match engine {
        EngineKind::Sqlite | EngineKind::LibSql => Box::new(SQLiteDialect {}),
        EngineKind::Postgres => Box::new(PostgreSqlDialect {}),
        EngineKind::MySql => Box::new(MySqlDialect {}),
        EngineKind::DuckDb => Box::new(DuckDbDialect {}),
        EngineKind::ClickHouse => Box::new(ClickHouseDialect {}),
        EngineKind::MsSql => Box::new(MsSqlDialect {}),
        EngineKind::Snowflake => Box::new(SnowflakeDialect {}),
        EngineKind::BigQuery => Box::new(BigQueryDialect {}),
        EngineKind::Oracle | EngineKind::Redis | EngineKind::MongoDb => Box::new(AnsiDialect {}),
    }
}

/// Inspect SQL text for write operations and potentially dangerous statements.
pub fn analyze_sql(sql: &str, engine: EngineKind) -> SqlAnalysis {
    let dialect = dialect_for(engine);
    let Ok(statements) = Parser::parse_sql(dialect.as_ref(), sql) else {
        let upper = sql.trim().to_uppercase();
        // What the parser cannot read (PL/SQL blocks, `DECLARE ...; UPDATE`) must not count
        // as a read, or manual-commit mode would run it outside a transaction.
        let is_write = !upper.is_empty()
            && match engine {
                // Not SQL: go by the leading word.
                EngineKind::Redis | EngineKind::MongoDb => [
                    "INSERT", "UPDATE", "DELETE", "DROP", "ALTER", "CREATE", "TRUNCATE", "REPLACE",
                ]
                .iter()
                .any(|kw| upper.starts_with(kw)),
                _ => has_executable_sql(sql) && !is_read_only_sql(sql, engine),
            };
        return SqlAnalysis {
            statement_count: usize::from(!upper.is_empty()),
            is_write,
            warnings: Vec::new(),
        };
    };

    let mut analysis = SqlAnalysis {
        statement_count: statements.len(),
        is_write: false,
        warnings: Vec::new(),
    };

    for stmt in &statements {
        match stmt {
            Statement::Query(_) | Statement::Explain { .. } | Statement::ShowTables { .. } => {}
            Statement::Delete(del) => {
                analysis.is_write = true;
                if del.selection.is_none() {
                    analysis.warnings.push(SafetyWarning::DeleteWithoutWhere);
                }
            }
            Statement::Update { selection, .. } => {
                analysis.is_write = true;
                if selection.is_none() {
                    analysis.warnings.push(SafetyWarning::UpdateWithoutWhere);
                }
            }
            Statement::Drop { object_type, .. } => {
                analysis.is_write = true;
                analysis
                    .warnings
                    .push(SafetyWarning::DropObject(object_type.to_string()));
            }
            Statement::Truncate { .. } => {
                analysis.is_write = true;
                analysis.warnings.push(SafetyWarning::TruncateTable);
            }
            _ => {
                analysis.is_write = true;
            }
        }
    }

    analysis
}

/// Locate byte ranges of each top-level SQL statement in `sql`, respecting strings,
/// quoted identifiers, `--` line comments, `/* ... */` block comments, and Postgres `$$` dollar quotes.
pub(crate) fn statement_ranges(sql: &str) -> Vec<Range<usize>> {
    let bytes = sql.as_bytes();
    let mut ranges = Vec::new();
    let mut start = 0usize;

    let mut in_single = false;
    let mut in_double = false;
    let mut in_line_comment = false;
    let mut block_comment_depth = 0usize;
    let mut dollar_tag: Option<Vec<u8>> = None;

    let mut i = 0;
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

        if b == b'$' {
            if let Some(tag_len) = match_dollar_tag(&bytes[i..]) {
                dollar_tag = Some(bytes[i..i + tag_len].to_vec());
                i += tag_len;
                continue;
            }
        }

        if b == b'\'' {
            in_single = true;
        } else if b == b'"' {
            in_double = true;
        } else if b == b';' {
            let end = i + 1;
            if has_executable_sql(&sql[start..end]) {
                ranges.push(start..end);
            }
            start = end;
        }

        i += 1;
    }

    if start < bytes.len() && has_executable_sql(&sql[start..]) {
        ranges.push(start..bytes.len());
    }

    ranges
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

fn has_executable_sql(chunk: &str) -> bool {
    let trimmed = chunk.trim();
    if trimmed.is_empty() || trimmed == ";" {
        return false;
    }
    // Ignore chunks consisting purely of `--` comments and whitespace
    trimmed.lines().any(|line| {
        let l = line.trim();
        !l.is_empty() && !l.starts_with("--")
    })
}

/// If `sql` is a single-table `SELECT` (no JOINs, no CTEs, no DISTINCT, no GROUP BY),
/// return `(optional_schema, table_name)` so query results can be edited/deleted in place.
pub fn extract_single_select_table(
    sql: &str,
    engine: EngineKind,
) -> Option<(Option<String>, String)> {
    let dialect = dialect_for(engine);
    let statements = Parser::parse_sql(dialect.as_ref(), sql).ok()?;
    if statements.len() != 1 {
        return None;
    }
    let Statement::Query(query) = &statements[0] else {
        return None;
    };
    if query.with.is_some() {
        return None;
    }
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    if select.distinct.is_some() {
        return None;
    }
    match &select.group_by {
        GroupByExpr::Expressions(exprs, _) if exprs.is_empty() => {}
        _ => return None,
    }
    if select.from.len() != 1 || !select.from[0].joins.is_empty() {
        return None;
    }
    let TableFactor::Table { name, .. } = &select.from[0].relation else {
        return None;
    };
    let parts: Vec<String> = name
        .0
        .iter()
        .filter_map(|p| p.as_ident().map(|id| id.value.clone()))
        .collect();
    match parts.as_slice() {
        [table] => Some((None, table.clone())),
        [.., schema, table] => Some((Some(schema.clone()), table.clone())),
        _ => None,
    }
}

/// Wrap a read-only `SELECT` / `WITH` query without an outer `LIMIT`/`FETCH` clause so it
/// fetches one page (`page_size + 1` rows at `page_index * page_size`) for DataGrip-style paging.
/// Returns `None` if the statement is not a single `SELECT` query or already specifies a limit.
pub fn wrap_paginated_select(
    sql: &str,
    engine: EngineKind,
    page_size: usize,
    page_index: usize,
) -> Option<String> {
    // Redis and MongoDB commands are not SQL and cannot be wrapped.
    if page_size == 0 || matches!(engine, EngineKind::Redis | EngineKind::MongoDb) {
        return None;
    }
    let dialect = dialect_for(engine);
    let statements = Parser::parse_sql(dialect.as_ref(), sql).ok()?;
    if statements.len() != 1 {
        return None;
    }
    let Statement::Query(query) = &statements[0] else {
        return None;
    };
    if query.limit_clause.is_some() || query.fetch.is_some() {
        return None;
    }

    let inner = sql.trim().trim_end_matches(';').trim();
    if inner.is_empty() {
        return None;
    }
    let limit = page_size.saturating_add(1);
    let offset = page_index.saturating_mul(page_size);

    match engine {
        EngineKind::MsSql => paginate_tsql(query, inner, limit, offset),
        EngineKind::Oracle => Some(format!(
            "SELECT * FROM (\n{inner}\n) OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"
        )),
        _ => Some(format!(
            "SELECT * FROM (\n{inner}\n) AS _og_page LIMIT {limit} OFFSET {offset}"
        )),
    }
}

/// Appends `OFFSET ... FETCH` to the query itself. Returns `None` where that is not valid T-SQL;
/// the driver's row limit still applies then.
fn paginate_tsql(
    query: &sqlparser::ast::Query,
    inner: &str,
    limit: usize,
    offset: usize,
) -> Option<String> {
    if query.for_clause.is_some() {
        return None;
    }
    let select = match query.body.as_ref() {
        SetExpr::Select(select) => Some(select),
        _ => None,
    };
    if select.is_some_and(|s| s.top.is_some() || s.into.is_some()) {
        return None;
    }
    let order_by = if query.order_by.is_some() {
        ""
    } else if select.is_some_and(|s| s.distinct.is_none()) {
        // OFFSET requires an ORDER BY; this one leaves the order as it comes.
        "ORDER BY (SELECT NULL) "
    } else {
        return None;
    };
    Some(format!(
        "{inner}\n{order_by}OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"
    ))
}

/// Statement ranges as `engine` executes them (SQL Server has `GO` batches and `[identifiers]`).
pub(crate) fn statement_ranges_for(sql: &str, engine: EngineKind) -> Vec<Range<usize>> {
    match engine {
        EngineKind::MsSql => tsql::statement_ranges(sql),
        _ => statement_ranges(sql),
    }
}

/// Split a multi-statement SQL script into individual executable SQL statements.
pub fn split_statements(sql: &str) -> Vec<&str> {
    trimmed_statements(sql, statement_ranges(sql))
}

/// [`split_statements`] following the rules of `engine`.
pub fn split_statements_for(sql: &str, engine: EngineKind) -> Vec<&str> {
    trimmed_statements(sql, statement_ranges_for(sql, engine))
}

fn trimmed_statements(sql: &str, ranges: Vec<Range<usize>>) -> Vec<&str> {
    ranges
        .into_iter()
        .map(|r| sql[r].trim())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Extract the trimmed byte range of the SQL statement at a given byte offset (cursor position)
/// in a multi-statement script. If the cursor sits past the final semicolon, falls back to the
/// last statement.
pub fn statement_range_at_offset(sql: &str, cursor_byte: usize) -> Option<std::ops::Range<usize>> {
    range_at_offset(sql, cursor_byte, statement_ranges(sql))
}

fn range_at_offset(
    sql: &str,
    cursor_byte: usize,
    ranges: Vec<Range<usize>>,
) -> Option<Range<usize>> {
    let trim_range = |r: std::ops::Range<usize>| -> Option<std::ops::Range<usize>> {
        let slice = &sql[r.clone()];
        let lead = slice.len() - slice.trim_start().len();
        let trimmed = slice.trim();
        if trimmed.is_empty() {
            return None;
        }
        let start = r.start + lead;
        Some(start..start + trimmed.len())
    };
    if ranges.is_empty() {
        return trim_range(0..sql.len());
    }
    let clamped = cursor_byte.min(sql.len());
    for range in &ranges {
        if clamped >= range.start && clamped <= range.end {
            if let Some(r) = trim_range(range.clone()) {
                return Some(r);
            }
        }
    }
    if let Some(prev) = ranges.iter().rev().find(|r| r.end <= clamped) {
        if let Some(r) = trim_range(prev.clone()) {
            return Some(r);
        }
    }
    trim_range(ranges[0].clone())
}

/// Extract the SQL statement at a given byte offset (cursor position) in a multi-statement script.
/// If the cursor sits past the final semicolon, falls back to the last statement.
pub fn statement_at_offset(sql: &str, cursor_byte: usize) -> &str {
    match statement_range_at_offset(sql, cursor_byte) {
        Some(range) => &sql[range],
        None => "",
    }
}

/// [`statement_at_offset`] following the rules of `engine`.
pub fn statement_at_offset_for(sql: &str, cursor_byte: usize, engine: EngineKind) -> &str {
    match range_at_offset(sql, cursor_byte, statement_ranges_for(sql, engine)) {
        Some(range) => &sql[range],
        None => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unparsed_tsql_counts_as_a_write() {
        let write = |sql| analyze_sql(sql, EngineKind::MsSql).is_write;
        assert!(write("DECLARE @x int = 1; UPDATE t SET a = @x"));
        assert!(write("IF 1 = 1 DELETE FROM t"));
        assert!(write("EXEC sp_who"));
        assert!(!write("SELECT TOP (10) * FROM dbo.t WITH (NOLOCK)"));
    }

    #[test]
    fn detects_delete_without_where() {
        let analysis = analyze_sql("DELETE FROM users;", EngineKind::Postgres);
        assert!(analysis.is_write);
        assert_eq!(analysis.warnings, vec![SafetyWarning::DeleteWithoutWhere]);
    }

    #[test]
    fn allows_safe_select() {
        let analysis = analyze_sql("SELECT * FROM users WHERE id = 1;", EngineKind::Sqlite);
        assert!(!analysis.is_write);
        assert!(analysis.warnings.is_empty());
    }

    #[test]
    fn extracts_statement_under_cursor() {
        let script = "SELECT 1;\nSELECT 2;\nSELECT 3;";
        assert_eq!(statement_at_offset(script, 14), "SELECT 2;");
        assert_eq!(statement_at_offset(script, script.len()), "SELECT 3;");
    }

    #[test]
    fn splits_multi_statements_with_comments_and_dollar_quotes() {
        let script = r#"
            -- header comment
            SELECT 'a;b' AS semi;
            /* multi-line ; comment */
            CREATE FUNCTION demo() RETURNS int AS $$
            BEGIN
                RETURN 42;
            END;
            $$ LANGUAGE plpgsql;
            SELECT 99;
        "#;
        let stmts = split_statements(script);
        assert_eq!(stmts.len(), 3);
        assert!(stmts[0].contains("'a;b'"));
        assert!(stmts[1].contains("RETURN 42;"));
        assert_eq!(stmts[2], "SELECT 99;");
    }

    #[test]
    fn detects_editable_single_table_select_and_rejects_joins() {
        assert_eq!(
            extract_single_select_table(
                "SELECT id, email FROM public.users WHERE active = 1 ORDER BY id;",
                EngineKind::Postgres,
            ),
            Some((Some("public".to_string()), "users".to_string()))
        );
        assert_eq!(
            extract_single_select_table("SELECT * FROM projects LIMIT 50;", EngineKind::Sqlite),
            Some((None, "projects".to_string()))
        );
        // Joins and GROUP BY queries are not directly row-editable.
        assert_eq!(
            extract_single_select_table(
                "SELECT * FROM projects p JOIN organizations o ON o.id = p.org_id;",
                EngineKind::Sqlite,
            ),
            None
        );
        assert_eq!(
            extract_single_select_table(
                "SELECT role, COUNT(*) FROM users GROUP BY role;",
                EngineKind::Sqlite,
            ),
            None
        );
    }

    #[test]
    fn wraps_unbounded_select_for_pagination_and_skips_limited_queries() {
        let wrapped = wrap_paginated_select(
            "SELECT * FROM users ORDER BY id;",
            EngineKind::Postgres,
            500,
            2,
        )
        .unwrap();
        assert!(wrapped.contains("LIMIT 501 OFFSET 1000"));
        assert!(wrapped.contains("SELECT * FROM users ORDER BY id"));

        let oracle =
            wrap_paginated_select("SELECT * FROM employees", EngineKind::Oracle, 500, 1).unwrap();
        assert!(oracle.contains("OFFSET 500 ROWS FETCH NEXT 501 ROWS ONLY"));

        // Explicit LIMIT must NOT be overridden
        assert_eq!(
            wrap_paginated_select("SELECT * FROM users LIMIT 10;", EngineKind::Sqlite, 500, 0),
            None
        );

        // Non-SELECT DML must NOT be wrapped
        assert_eq!(
            wrap_paginated_select(
                "DELETE FROM users WHERE id = 1;",
                EngineKind::Postgres,
                500,
                0
            ),
            None
        );
    }

    #[test]
    fn preserves_postgres_do_block_with_raise_notice() {
        let sql = r#"
DO $$
DECLARE v integer := 42;
BEGIN
  RAISE NOTICE 'Value: %', v;
END;
$$
"#;
        let stmts = split_statements(sql);
        assert_eq!(stmts.len(), 1);
        assert!(stmts[0].contains("RAISE NOTICE 'Value: %', v;"));
        assert!(stmts[0].trim_end().ends_with("$$"));
    }

    #[test]
    fn statement_range_at_offset_targets_second_statement() {
        let sql = "SELECT * FROM orders;\n\nSELECT * FROM users;";
        let second_pos = sql.find("users").unwrap();
        let range = statement_range_at_offset(sql, second_pos).unwrap();
        assert_eq!(&sql[range.clone()], "SELECT * FROM users;");
        let mut spliced = String::new();
        spliced.push_str(&sql[..range.start]);
        spliced.push_str("SELECT id, email FROM users;");
        spliced.push_str(&sql[range.end..]);
        assert_eq!(
            spliced,
            "SELECT * FROM orders;\n\nSELECT id, email FROM users;"
        );
    }
}

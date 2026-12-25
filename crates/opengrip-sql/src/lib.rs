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

pub use compare::{
    CompareDirection, CompareOptions, DataDiff, RowDiffEntry, RowDiffKind, compare_query_results,
    compare_query_results_with_options, generate_sync_sql_for_selection,
};
pub use ddl::{
    AlterTableOp, DiffChange, SchemaDiff, diff_schemas, generate_add_column_sql,
    generate_alter_table_sql, generate_sqlite_table_rebuild_sql, generate_table_ddl,
};
pub use er::{ErDiagram, ErEdge, ErLayeredLayout, ErLayoutNode, ErNode, ErOrthogonalEdge};
pub use explain::{
    ExplainComparison, PlanNode, QueryPlan, build_explain_analyze_sql, build_explain_sql,
    compare_explain_plans, is_explain_analyze_mutating, parse_explain_result,
    parse_explain_result_with_mode, supports_explain_analyze,
};
pub use formatter::format_sql;
pub use intel::{
    CompletionKind, CompletionResult, DefinitionTarget, DiagSeverity, ExtraDialectSymbols,
    FoldRegion, LiveTemplate, LiveTemplateExpansion, ScriptUsage, SqlCompletion, SqlDiagnostic,
    SqlHover, builtin_sql_live_templates, builtin_sql_live_templates_for, complete_sql,
    complete_sql_in_schema, complete_sql_with_extensions, detect_sql_fold_regions, diagnose_sql,
    diagnose_sql_in_schema, expand_live_template, extract_cte_columns, find_usages_in_sources,
    hover_sql, hover_sql_in_schema, hover_sql_with_extensions, resolve_definition_at_offset,
};
pub use params::{
    QueryParam, bind_query_params, bind_query_params_batch, extract_query_params,
    unique_param_names,
};
pub use readonly::is_read_only_sql;
pub use refactor::{
    QuickFixAction, expand_select_star, extract_subquery_to_cte, qualify_columns,
    quick_fix_actions, rename_sql_identifier,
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
        analyze_statement(stmt, &mut analysis);
    }

    analysis
}

fn explain_runs_statement(
    analyze: bool,
    options: Option<&[sqlparser::ast::UtilityOption]>,
) -> bool {
    if analyze {
        return true;
    }
    options.is_some_and(|opts| {
        opts.iter().any(|opt| {
            opt.name.value.eq_ignore_ascii_case("analyze")
                && match &opt.arg {
                    None => true,
                    Some(expr) => !matches!(
                        expr.to_string().to_ascii_lowercase().as_str(),
                        "false" | "0" | "off"
                    ),
                }
        })
    })
}

fn analyze_query(query: &sqlparser::ast::Query, analysis: &mut SqlAnalysis) {
    if let Some(with) = &query.with {
        for cte in &with.cte_tables {
            analyze_query(&cte.query, analysis);
        }
    }
    analyze_set_expr(&query.body, analysis);
}

fn analyze_set_expr(body: &SetExpr, analysis: &mut SqlAnalysis) {
    match body {
        SetExpr::Select(select) => {
            if select.into.is_some() {
                analysis.is_write = true;
            }
        }
        SetExpr::Query(q) => analyze_query(q, analysis),
        SetExpr::SetOperation { left, right, .. } => {
            analyze_set_expr(left, analysis);
            analyze_set_expr(right, analysis);
        }
        SetExpr::Insert(stmt)
        | SetExpr::Update(stmt)
        | SetExpr::Delete(stmt)
        | SetExpr::Merge(stmt) => {
            analyze_statement(stmt, analysis);
        }
        SetExpr::Values(_) | SetExpr::Table(_) => {}
    }
}

fn analyze_statement(stmt: &Statement, analysis: &mut SqlAnalysis) {
    match stmt {
        Statement::Query(query) => analyze_query(query, analysis),
        Statement::Explain {
            analyze,
            statement,
            options,
            ..
        } => {
            if explain_runs_statement(*analyze, options.as_deref()) {
                analyze_statement(statement, analysis);
            }
        }
        Statement::ShowTables { .. } => {}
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

        if b == b'$'
            && let Some(tag_len) = match_dollar_tag(&bytes[i..])
        {
            dollar_tag = Some(bytes[i..i + tag_len].to_vec());
            i += tag_len;
            continue;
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

/// Build a `SELECT COUNT(*)` query for a paginated `SELECT` / `WITH` statement.
/// Returns `None` for non-SELECT queries, multi-statement scripts, Redis, or MongoDB.
pub fn build_count_query(sql: &str, engine: EngineKind) -> Option<String> {
    if matches!(engine, EngineKind::Redis | EngineKind::MongoDb) {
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
    let inner = sql.trim().trim_end_matches(';').trim();
    if inner.is_empty() {
        return None;
    }
    // Strip outer ORDER BY when wrapping as a derived table (required by MSSQL/Oracle and faster elsewhere).
    let mut stripped = query.clone();
    if stripped.limit_clause.is_none() && stripped.fetch.is_none() {
        stripped.order_by = None;
    }
    let core = stripped.to_string();
    match engine {
        // MSSQL forbids WITH inside derived tables; handle simple CTEs by wrapping the final SELECT body.
        EngineKind::MsSql => {
            if let Some(with) = &stripped.with {
                let mut body_q = stripped.clone();
                body_q.with = None;
                let with_sql = with.to_string();
                let body_sql = body_q.to_string();
                Some(format!(
                    "{with_sql} SELECT COUNT(*) AS total_rows FROM ({body_sql}) AS _og_cnt"
                ))
            } else {
                Some(format!(
                    "SELECT COUNT(*) AS total_rows FROM ({core}) AS _og_cnt"
                ))
            }
        }
        EngineKind::Oracle => Some(format!(
            "SELECT COUNT(*) AS total_rows FROM ({core}) _og_cnt"
        )),
        _ => Some(format!(
            "SELECT COUNT(*) AS total_rows FROM ({core}) AS _og_cnt"
        )),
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
            "{inner}\nOFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"
        )),
        _ => Some(format!("{inner}\nLIMIT {limit} OFFSET {offset}")),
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
pub fn statement_ranges_for(sql: &str, engine: EngineKind) -> Vec<Range<usize>> {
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

/// [`statement_range_at_offset`] following the rules of `engine`.
pub fn statement_range_at_offset_for(
    sql: &str,
    cursor_byte: usize,
    engine: EngineKind,
) -> Option<std::ops::Range<usize>> {
    range_at_offset(sql, cursor_byte, statement_ranges_for(sql, engine))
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
        if clamped >= range.start
            && clamped <= range.end
            && let Some(r) = trim_range(range.clone())
        {
            return Some(r);
        }
    }
    if let Some(prev) = ranges.iter().rev().find(|r| r.end <= clamped)
        && let Some(r) = trim_range(prev.clone())
    {
        return Some(r);
    }
    trim_range(ranges[0].clone())
}

/// Parsed routine parameter (`IN` / `OUT` / `INOUT`) for Execute Routine dialogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineParam {
    pub name: String,
    pub data_type: String,
    pub default_value: Option<String>,
}

/// Parse a routine signature argument string (e.g. `p_id integer, p_active boolean DEFAULT true`)
/// into typed parameter descriptors. Skips `OUT`-only parameters.
pub fn parse_routine_parameters(args: &str) -> Vec<RoutineParam> {
    let trimmed = args.trim().trim_start_matches('(').trim_end_matches(')');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in trimmed.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(trimmed[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(trimmed[start..].trim());

    let mut params = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = part.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let mut cursor = 0usize;
        if matches!(
            tokens[0].to_ascii_uppercase().as_str(),
            "IN" | "OUT" | "INOUT" | "VARIADIC"
        ) {
            if tokens[0].eq_ignore_ascii_case("OUT") {
                continue;
            }
            cursor = 1;
        }
        let rest = &tokens[cursor..];
        if rest.is_empty() {
            continue;
        }
        let default_pos = rest
            .iter()
            .position(|t| t.eq_ignore_ascii_case("DEFAULT") || *t == "=");
        let (decl, default_value) = match default_pos {
            Some(pos) => {
                let d = rest[pos + 1..].join(" ");
                (&rest[..pos], (!d.is_empty()).then_some(d))
            }
            None => (rest, None),
        };
        if decl.is_empty() {
            continue;
        }
        let (name, data_type) = if decl.len() == 1 {
            (format!("arg{}", i + 1), decl[0].to_string())
        } else {
            (decl[0].to_string(), decl[1..].join(" "))
        };
        params.push(RoutineParam {
            name,
            data_type,
            default_value,
        });
    }
    params
}

/// Build a dialect-appropriate `SELECT` / `CALL` / `EXEC` invocation statement for a routine.
pub fn build_execute_routine_sql(
    schema: &str,
    name: &str,
    kind: &str,
    arg_literals: &[String],
    engine: EngineKind,
) -> String {
    let qname = opengrip_core::qualified_table(schema, name, engine);
    let args = arg_literals.join(", ");
    let is_proc = kind.eq_ignore_ascii_case("PROCEDURE");
    match engine {
        EngineKind::MsSql => {
            if is_proc {
                if args.is_empty() {
                    format!("EXEC {qname};")
                } else {
                    format!("EXEC {qname} {args};")
                }
            } else {
                format!("SELECT {qname}({args});")
            }
        }
        EngineKind::Oracle => {
            if is_proc {
                format!("BEGIN {qname}({args}); END;")
            } else {
                format!("SELECT {qname}({args}) FROM dual;")
            }
        }
        _ => {
            if is_proc {
                format!("CALL {qname}({args});")
            } else {
                format!("SELECT * FROM {qname}({args});")
            }
        }
    }
}

/// Extract the SQL statement at a given byte offset (cursor position) in a multi-statement script.
/// If the cursor sits past the final semicolon, falls back to the last statement.
pub fn statement_at_offset(sql: &str, cursor_byte: usize) -> &str {
    match statement_range_at_offset(sql, cursor_byte) {
        Some(range) => &sql[range],
        None => "",
    }
}

/// Transaction-control statement classification for per-console session state tracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxControlKind {
    Begin,
    Commit,
    Rollback,
    Savepoint,
    ReleaseSavepoint,
    RollbackToSavepoint,
}

/// Strip leading SQL whitespace, `-- ...` line comments, and `/* ... */` block comments.
fn strip_leading_sql_comments(sql: &str) -> &str {
    let mut rest = sql;
    loop {
        rest = rest.trim_start();
        if let Some(after_dash) = rest.strip_prefix("--") {
            rest = match after_dash.find('\n') {
                Some(idx) => &after_dash[idx + 1..],
                None => "",
            };
            continue;
        }
        if let Some(after_open) = rest.strip_prefix("/*") {
            rest = match after_open.find("*/") {
                Some(idx) => &after_open[idx + 2..],
                None => "",
            };
            continue;
        }
        return rest;
    }
}

/// Classify a single SQL statement as a transaction-control command, distinguishing
/// `ROLLBACK TO [SAVEPOINT] ...` from a full transaction `ROLLBACK`.
pub fn classify_tx_control(sql: &str) -> Option<TxControlKind> {
    let trimmed = strip_leading_sql_comments(sql)
        .trim_end()
        .trim_end_matches(';')
        .trim_end();
    if trimmed.is_empty() {
        return None;
    }
    let words: Vec<String> = trimmed
        .split_whitespace()
        .take(4)
        .map(|w| w.trim_end_matches(';').to_ascii_uppercase())
        .collect();
    let first = words.first()?.as_str();
    let second = words.get(1).map(String::as_str);
    match first {
        "BEGIN" => {
            if matches!(
                second,
                None | Some(
                    "TRANSACTION"
                        | "WORK"
                        | "IMMEDIATE"
                        | "DEFERRED"
                        | "EXCLUSIVE"
                        | "READ"
                        | "ISOLATION"
                )
            ) {
                Some(TxControlKind::Begin)
            } else {
                None
            }
        }
        "START" if second == Some("TRANSACTION") => Some(TxControlKind::Begin),
        "COMMIT" | "END" => {
            if matches!(second, None | Some("TRANSACTION" | "WORK")) {
                Some(TxControlKind::Commit)
            } else {
                None
            }
        }
        "ROLLBACK" => {
            if second == Some("TO") {
                Some(TxControlKind::RollbackToSavepoint)
            } else if matches!(second, None | Some("TRANSACTION" | "WORK")) {
                Some(TxControlKind::Rollback)
            } else {
                None
            }
        }
        "SAVEPOINT" => Some(TxControlKind::Savepoint),
        "RELEASE" => Some(TxControlKind::ReleaseSavepoint),
        _ => None,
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

    #[test]
    fn analyze_sql_covers_warnings_writes_explain_analyze_writable_ctes_and_nosql() {
        // SafetyWarning::message() for all 4 variants
        assert!(
            SafetyWarning::DeleteWithoutWhere
                .message()
                .contains("DELETE")
        );
        assert!(
            SafetyWarning::UpdateWithoutWhere
                .message()
                .contains("UPDATE")
        );
        assert!(
            SafetyWarning::DropObject("TABLE".into())
                .message()
                .contains("TABLE")
        );
        assert!(SafetyWarning::TruncateTable.message().contains("TRUNCATE"));

        // UPDATE without WHERE, DROP, TRUNCATE
        let upd_warn = analyze_sql("UPDATE users SET active = 0;", EngineKind::Postgres);
        assert!(upd_warn.is_write);
        assert_eq!(upd_warn.warnings, vec![SafetyWarning::UpdateWithoutWhere]);

        let drop_warn = analyze_sql("DROP TABLE users;", EngineKind::Postgres);
        assert!(drop_warn.is_write);
        assert_eq!(
            drop_warn.warnings,
            vec![SafetyWarning::DropObject("TABLE".to_string())]
        );

        let trunc_warn = analyze_sql("TRUNCATE TABLE users;", EngineKind::Postgres);
        assert!(trunc_warn.is_write);
        assert_eq!(trunc_warn.warnings, vec![SafetyWarning::TruncateTable]);

        // DELETE / UPDATE with WHERE -> write, no warning
        let safe_del = analyze_sql("DELETE FROM users WHERE id = 1;", EngineKind::Postgres);
        assert!(safe_del.is_write);
        assert!(safe_del.warnings.is_empty());

        let safe_upd = analyze_sql("UPDATE users SET a = 1 WHERE id = 1;", EngineKind::Postgres);
        assert!(safe_upd.is_write);
        assert!(safe_upd.warnings.is_empty());

        // Mixed read/write multi-statement script
        let mixed = analyze_sql(
            "SELECT 1; SHOW TABLES; INSERT INTO t VALUES (1); DELETE FROM t;",
            EngineKind::MySql,
        );
        assert_eq!(mixed.statement_count, 4);
        assert!(mixed.is_write);
        assert_eq!(mixed.warnings, vec![SafetyWarning::DeleteWithoutWhere]);

        // Regression test: EXPLAIN ANALYZE inspects inner statement
        let exp_plain = analyze_sql("EXPLAIN DELETE FROM users;", EngineKind::Postgres);
        assert!(!exp_plain.is_write);
        assert!(exp_plain.warnings.is_empty());

        let exp_select = analyze_sql("EXPLAIN ANALYZE SELECT * FROM users;", EngineKind::Postgres);
        assert!(!exp_select.is_write);

        let exp_del = analyze_sql("EXPLAIN ANALYZE DELETE FROM users;", EngineKind::Postgres);
        assert!(exp_del.is_write);
        assert_eq!(exp_del.warnings, vec![SafetyWarning::DeleteWithoutWhere]);

        let exp_opt_upd = analyze_sql(
            "EXPLAIN (ANALYZE) UPDATE users SET a = 1;",
            EngineKind::Postgres,
        );
        assert!(exp_opt_upd.is_write);
        assert_eq!(
            exp_opt_upd.warnings,
            vec![SafetyWarning::UpdateWithoutWhere]
        );

        let exp_opt_false = analyze_sql(
            "EXPLAIN (ANALYZE false) DELETE FROM users;",
            EngineKind::Postgres,
        );
        assert!(!exp_opt_false.is_write);

        let exp_opt_true_where = analyze_sql(
            "EXPLAIN (ANALYZE true) DELETE FROM users WHERE id = 1;",
            EngineKind::Postgres,
        );
        assert!(exp_opt_true_where.is_write);
        assert!(exp_opt_true_where.warnings.is_empty());

        // Regression test: Postgres writable CTEs and SELECT INTO / SetOperation
        let wcte_del = analyze_sql(
            "WITH d AS (DELETE FROM users RETURNING *) SELECT * FROM d;",
            EngineKind::Postgres,
        );
        assert!(wcte_del.is_write);
        assert_eq!(wcte_del.warnings, vec![SafetyWarning::DeleteWithoutWhere]);

        let wcte_upd = analyze_sql(
            "WITH u AS (UPDATE users SET a = 1 WHERE id = 1 RETURNING *) SELECT * FROM u;",
            EngineKind::Postgres,
        );
        assert!(wcte_upd.is_write);
        assert!(wcte_upd.warnings.is_empty());

        let wcte_ins = analyze_sql(
            "WITH ins AS (INSERT INTO logs VALUES (1) RETURNING *) SELECT * FROM ins;",
            EngineKind::Postgres,
        );
        assert!(wcte_ins.is_write);

        let sel_into = analyze_sql("SELECT * INTO backup FROM users;", EngineKind::Postgres);
        assert!(sel_into.is_write);

        let union_read = analyze_sql("(SELECT 1) UNION VALUES (2);", EngineKind::Postgres);
        assert!(!union_read.is_write);

        // Pure comment / empty input
        let comment = analyze_sql("-- just a comment\n   ", EngineKind::Postgres);
        assert!(!comment.is_write);
        assert_eq!(comment.statement_count, 0);

        // Redis / MongoDB fallback
        assert!(!analyze_sql("GET user:1", EngineKind::Redis).is_write);
        assert!(analyze_sql("DELETE user:1", EngineKind::Redis).is_write);
        assert!(!analyze_sql("db.users.find({})", EngineKind::MongoDb).is_write);
        assert!(analyze_sql("INSERT into docs", EngineKind::MongoDb).is_write);
        assert!(!analyze_sql("   ", EngineKind::Redis).is_write);
    }

    #[test]
    fn wrap_paginated_select_and_paginate_tsql_full_dialect_matrix() {
        // page_size == 0 and NoSQL engines -> None
        assert_eq!(
            wrap_paginated_select("SELECT 1", EngineKind::Postgres, 0, 0),
            None
        );
        assert_eq!(
            wrap_paginated_select("GET k", EngineKind::Redis, 10, 0),
            None
        );
        assert_eq!(
            wrap_paginated_select("db.t.find({})", EngineKind::MongoDb, 10, 0),
            None
        );

        // Multi-statement, invalid SQL, FETCH FIRST -> None
        assert_eq!(
            wrap_paginated_select("SELECT 1; SELECT 2", EngineKind::Postgres, 10, 0),
            None
        );
        assert_eq!(
            wrap_paginated_select("NOT SQL", EngineKind::Postgres, 10, 0),
            None
        );
        assert_eq!(
            wrap_paginated_select(
                "SELECT * FROM t FETCH FIRST 5 ROWS ONLY",
                EngineKind::Oracle,
                10,
                0
            ),
            None
        );

        // MsSql with ORDER BY, without ORDER BY, CTE, and rejections
        let ms_ord =
            wrap_paginated_select("SELECT id FROM users ORDER BY id", EngineKind::MsSql, 50, 2)
                .unwrap();
        assert_eq!(
            ms_ord,
            "SELECT id FROM users ORDER BY id\nOFFSET 100 ROWS FETCH NEXT 51 ROWS ONLY"
        );

        let ms_no_ord =
            wrap_paginated_select("SELECT id FROM users", EngineKind::MsSql, 25, 0).unwrap();
        assert_eq!(
            ms_no_ord,
            "SELECT id FROM users\nORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 26 ROWS ONLY"
        );

        let ms_cte = wrap_paginated_select(
            "WITH c AS (SELECT 1 AS a) SELECT a FROM c",
            EngineKind::MsSql,
            10,
            1,
        )
        .unwrap();
        assert!(ms_cte.contains("ORDER BY (SELECT NULL) OFFSET 10 ROWS FETCH NEXT 11 ROWS ONLY"));

        // MsSql rejections: TOP, INTO, DISTINCT (without ORDER BY), UNION (without ORDER BY), FOR JSON
        for rejected in [
            "SELECT TOP 10 * FROM users",
            "SELECT * INTO backup FROM users",
            "SELECT DISTINCT email FROM users",
            "SELECT 1 UNION SELECT 2",
            "SELECT id FROM users FOR JSON AUTO",
        ] {
            assert_eq!(
                wrap_paginated_select(rejected, EngineKind::MsSql, 10, 0),
                None,
                "expected None for MsSql: {rejected}"
            );
        }

        // CTEs and standard SQL engines
        for eng in [
            EngineKind::MySql,
            EngineKind::DuckDb,
            EngineKind::ClickHouse,
            EngineKind::Snowflake,
            EngineKind::BigQuery,
            EngineKind::LibSql,
        ] {
            let wrapped =
                wrap_paginated_select("WITH c AS (SELECT 1 AS n) SELECT * FROM c;", eng, 100, 1)
                    .unwrap();
            assert!(
                wrapped.contains("LIMIT 101 OFFSET 100") && !wrapped.contains("_og_page"),
                "{eng:?}: {wrapped}"
            );
        }

        // Joins with duplicate column names append LIMIT/OFFSET directly (no subquery wrap error).
        let dup_cols = wrap_paginated_select(
            "SELECT a.id, b.id FROM a JOIN b ON a.id = b.id;",
            EngineKind::Postgres,
            50,
            2,
        )
        .unwrap();
        assert_eq!(
            dup_cols,
            "SELECT a.id, b.id FROM a JOIN b ON a.id = b.id\nLIMIT 51 OFFSET 100"
        );
    }

    #[test]
    fn extract_single_select_table_rejects_complex_and_handles_three_part_names() {
        // 3-part name
        assert_eq!(
            extract_single_select_table("SELECT * FROM catalog.app.users;", EngineKind::Postgres),
            Some((Some("app".to_string()), "users".to_string()))
        );
        // Rejections: WITH, DISTINCT, UNION, subquery, comma join, multi-statement, non-SELECT
        for rejected in [
            "WITH c AS (SELECT 1) SELECT * FROM c;",
            "SELECT DISTINCT id FROM users;",
            "SELECT id FROM users UNION SELECT id FROM admins;",
            "SELECT * FROM (SELECT 1) sub;",
            "SELECT * FROM a, b;",
            "SELECT 1 FROM a; SELECT 2 FROM b;",
            "DELETE FROM users;",
            "INVALID SQL ???",
        ] {
            assert_eq!(
                extract_single_select_table(rejected, EngineKind::Postgres),
                None,
                "expected None for: {rejected}"
            );
        }
    }

    #[test]
    fn split_and_statement_at_offset_edge_cases_and_corpus_invariants() {
        // Named dollar tags, nested block comments, escaped quotes, T-SQL GO
        let pg_script = "/* outer /* ; */ still */ SELECT $tag$a;b$tag$, 'it''s;ok', \"q\"\"x;\", $not_a_tag; SELECT 2;";
        let stmts = split_statements_for(pg_script, EngineKind::Postgres);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].contains("$tag$a;b$tag$"));
        assert_eq!(stmts[1], "SELECT 2;");

        // T-SQL via split_statements_for & statement_at_offset_for
        let tsql_script = "SELECT 1\nGO\nSELECT 2";
        assert_eq!(
            split_statements_for(tsql_script, EngineKind::MsSql),
            vec!["SELECT 1", "SELECT 2"]
        );
        assert_eq!(
            statement_at_offset_for(tsql_script, 0, EngineKind::MsSql),
            "SELECT 1"
        );
        assert_eq!(
            statement_at_offset_for(tsql_script, tsql_script.len(), EngineKind::MsSql),
            "SELECT 2"
        );

        // Empty / pure comment / whitespace
        assert_eq!(statement_at_offset("", 0), "");
        assert_eq!(
            statement_at_offset("   -- comment only", 5),
            "-- comment only"
        );
        assert_eq!(statement_at_offset("   ", 1), "");
        assert_eq!(statement_at_offset_for("   ", 1, EngineKind::MsSql), "");

        // Deterministic property/corpus test across every byte offset 0..=sql.len()
        let corpus = [
            "SELECT 1; SELECT 2; SELECT 3;",
            "   SELECT 1;   \n\n   SELECT 'café;€';   ",
            "-- lead\nSELECT $fn$BEGIN; END;$fn$;\n/* /* ; */ */\nSELECT ñ;",
            "SELECT 1;\nGO\nDECLARE @x INT = 1; SELECT @x;\nGO\nSELECT 3;",
            ";;;  -- only semis and comments",
        ];
        for sql in corpus {
            for engine in [EngineKind::Postgres, EngineKind::MsSql] {
                let ranges = statement_ranges_for(sql, engine);
                let mut prev_end = 0usize;
                for r in &ranges {
                    assert!(r.start <= r.end && r.end <= sql.len());
                    assert!(sql.is_char_boundary(r.start));
                    assert!(sql.is_char_boundary(r.end));
                    assert!(r.start >= prev_end, "overlapping ranges in {sql:?}");
                    prev_end = r.end;
                }
                for offset in 0..=sql.len() + 2 {
                    let s = statement_at_offset_for(sql, offset, engine);
                    assert!(s.len() <= sql.len());
                    if engine == EngineKind::Postgres
                        && let Some(r) = statement_range_at_offset(sql, offset)
                    {
                        assert!(r.start < r.end && r.end <= sql.len());
                        assert!(sql.is_char_boundary(r.start));
                        assert!(sql.is_char_boundary(r.end));
                        assert_eq!(statement_at_offset(sql, offset), &sql[r]);
                    }
                }
            }
        }
    }

    #[test]
    fn build_count_query_handles_dialects_order_by_ctes_and_non_select() {
        assert_eq!(
            build_count_query(
                "SELECT id FROM users ORDER BY id DESC;",
                EngineKind::Postgres
            ),
            Some(
                "SELECT COUNT(*) AS total_rows FROM (SELECT id FROM users) AS _og_cnt".to_string()
            )
        );
        assert_eq!(
            build_count_query("SELECT id FROM users ORDER BY id;", EngineKind::Oracle),
            Some("SELECT COUNT(*) AS total_rows FROM (SELECT id FROM users) _og_cnt".to_string())
        );
        let mssql_cte = build_count_query(
            "WITH cte AS (SELECT id FROM users) SELECT * FROM cte ORDER BY id;",
            EngineKind::MsSql,
        )
        .unwrap();
        assert!(mssql_cte.starts_with("WITH cte AS"));
        assert!(
            mssql_cte.contains("SELECT COUNT(*) AS total_rows FROM (SELECT * FROM cte) AS _og_cnt")
        );
        assert_eq!(
            build_count_query("DELETE FROM users;", EngineKind::Postgres),
            None
        );
        assert_eq!(build_count_query("PING", EngineKind::Redis), None);
    }

    #[test]
    fn classify_tx_control_distinguishes_savepoints_and_comments() {
        assert_eq!(classify_tx_control("BEGIN"), Some(TxControlKind::Begin));
        assert_eq!(
            classify_tx_control("  -- lead\n/* blk */ begin work;"),
            Some(TxControlKind::Begin)
        );
        assert_eq!(
            classify_tx_control("START TRANSACTION;"),
            Some(TxControlKind::Begin)
        );
        assert_eq!(
            classify_tx_control("BEGIN IMMEDIATE"),
            Some(TxControlKind::Begin)
        );
        assert_eq!(classify_tx_control("BEGIN\nSELECT 1;"), None);
        assert_eq!(classify_tx_control("COMMIT;"), Some(TxControlKind::Commit));
        assert_eq!(
            classify_tx_control("END TRANSACTION"),
            Some(TxControlKind::Commit)
        );
        assert_eq!(
            classify_tx_control("ROLLBACK;"),
            Some(TxControlKind::Rollback)
        );
        assert_eq!(
            classify_tx_control("ROLLBACK WORK"),
            Some(TxControlKind::Rollback)
        );
        assert_eq!(
            classify_tx_control("ROLLBACK TO SAVEPOINT sp1;"),
            Some(TxControlKind::RollbackToSavepoint)
        );
        assert_eq!(
            classify_tx_control("rollback to sp_inner"),
            Some(TxControlKind::RollbackToSavepoint)
        );
        assert_eq!(
            classify_tx_control("SAVEPOINT sp1;"),
            Some(TxControlKind::Savepoint)
        );
        assert_eq!(
            classify_tx_control("RELEASE SAVEPOINT sp1;"),
            Some(TxControlKind::ReleaseSavepoint)
        );
        assert_eq!(
            classify_tx_control("RELEASE sp1"),
            Some(TxControlKind::ReleaseSavepoint)
        );
        assert_eq!(classify_tx_control("SELECT 1"), None);
        assert_eq!(classify_tx_control("   -- only comment"), None);
        assert_eq!(classify_tx_control("/* unclosed comment"), None);
    }

    #[test]
    fn parse_routine_parameters_and_build_execute_sql() {
        let params = parse_routine_parameters(
            "IN p_id integer, OUT p_msg text, p_amt numeric(10, 2) DEFAULT 0, boolean",
        );
        assert_eq!(params.len(), 3);
        assert_eq!(params[0].name, "p_id");
        assert_eq!(params[0].data_type, "integer");
        assert_eq!(params[1].name, "p_amt");
        assert_eq!(params[1].data_type, "numeric(10, 2)");
        assert_eq!(params[1].default_value.as_deref(), Some("0"));
        assert_eq!(params[2].name, "arg4");
        assert_eq!(params[2].data_type, "boolean");
        assert!(parse_routine_parameters("()").is_empty());

        assert_eq!(
            build_execute_routine_sql(
                "public",
                "calc_tax",
                "FUNCTION",
                &["10".into(), "'US'".into()],
                EngineKind::Postgres
            ),
            "SELECT * FROM \"public\".\"calc_tax\"(10, 'US');"
        );
        assert_eq!(
            build_execute_routine_sql(
                "public",
                "sync_users",
                "PROCEDURE",
                &["true".into()],
                EngineKind::Postgres
            ),
            "CALL \"public\".\"sync_users\"(true);"
        );
        assert_eq!(
            build_execute_routine_sql(
                "dbo",
                "sp_sync",
                "PROCEDURE",
                &["@id = 1".into()],
                EngineKind::MsSql
            ),
            "EXEC [dbo].[sp_sync] @id = 1;"
        );
        assert_eq!(
            build_execute_routine_sql("dbo", "sp_ping", "PROCEDURE", &[], EngineKind::MsSql),
            "EXEC [dbo].[sp_ping];"
        );
        assert_eq!(
            build_execute_routine_sql(
                "HR",
                "get_emp",
                "FUNCTION",
                &["1".into()],
                EngineKind::Oracle
            ),
            "SELECT \"HR\".\"get_emp\"(1) FROM dual;"
        );
        assert_eq!(
            build_execute_routine_sql("HR", "run_job", "PROCEDURE", &[], EngineKind::Oracle),
            "BEGIN \"HR\".\"run_job\"(); END;"
        );
    }
}

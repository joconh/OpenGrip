use crate::{analyze_sql, dialect_for, statement_at_offset_for, statement_ranges_for};
use opengrip_core::{EngineKind, SchemaInfo, TableInfo};
use sqlparser::ast::{
    AssignmentTarget, Expr, FunctionArg, FunctionArgExpr, FunctionArguments, GroupByExpr, Query,
    SelectItem, SetExpr, Statement, TableFactor, WindowSpec, WindowType,
};
use sqlparser::parser::Parser;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Column,
    Table,
    View,
    Schema,
    Cte,
    JoinSnippet,
    InsertSnippet,
    Keyword,
    Function,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlCompletion {
    pub label: String,
    pub insert_text: String,
    pub kind: CompletionKind,
    pub detail: String,
    pub documentation: Option<String>,
    pub sort_priority: u8,
}

#[derive(Debug, Clone)]
pub struct CompletionResult {
    pub replace_start: usize,
    pub items: Vec<SqlCompletion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlHover {
    pub markdown: String,
}

/// A user- or built-in SQL Live Template expanded during autocomplete.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LiveTemplate {
    pub trigger: String,
    pub body: String,
    #[serde(default)]
    pub description: String,
}

/// Result of expanding a Live Template body containing `$END$`, `$TABLE$`, `$COLUMN$`,
/// `$1`, or `${1:default}` tab-stop markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTemplateExpansion {
    pub text: String,
    pub cursor_offset: usize,
    pub tab_stops: Vec<std::ops::Range<usize>>,
}

/// Expand placeholder tokens (`$END$`, `$1`, `${1:default}`, `$TABLE$`, `$COLUMN$`) in a template
/// body into plain SQL text with computed cursor offset and tab-stop byte ranges.
pub fn expand_live_template(body: &str) -> LiveTemplateExpansion {
    let mut text = String::with_capacity(body.len());
    let mut end_offset: Option<usize> = None;
    let mut stops: Vec<(u32, std::ops::Range<usize>)> = Vec::new();
    let mut named_order = 100u32;
    let bytes = body.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'$' {
            // `${n:default}` syntax
            if bytes.get(i + 1) == Some(&b'{')
                && let Some(close_rel) = body[i + 2..].find('}')
            {
                let inner = &body[i + 2..i + 2 + close_rel];
                if let Some((num_s, def)) = inner.split_once(':')
                    && let Ok(num) = num_s.trim().parse::<u32>()
                {
                    let start = text.len();
                    text.push_str(def);
                    stops.push((num, start..text.len()));
                    i += 2 + close_rel + 1;
                    continue;
                }
            }
            // `$NAME$` syntax
            if let Some(next_rel) = body[i + 1..].find('$') {
                let token = &body[i + 1..i + 1 + next_rel];
                if !token.is_empty()
                    && token
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
                {
                    if token == "END" {
                        end_offset = Some(text.len());
                    } else if let Ok(num) = token.parse::<u32>() {
                        let start = text.len();
                        stops.push((num, start..start));
                    } else {
                        let start = text.len();
                        stops.push((named_order, start..start));
                        named_order += 1;
                    }
                    i += next_rel + 2;
                    continue;
                }
            }
            // Bare `$1` / `$2`
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1
                && let Ok(num) = body[i + 1..j].parse::<u32>()
            {
                let start = text.len();
                stops.push((num, start..start));
                i = j;
                continue;
            }
        }
        let ch = body[i..].chars().next().unwrap_or('\0');
        text.push(ch);
        i += ch.len_utf8();
    }

    stops.sort_by_key(|(ord, r)| (*ord, r.start));
    let tab_stops: Vec<std::ops::Range<usize>> = stops.into_iter().map(|(_, r)| r).collect();
    let cursor_offset = tab_stops
        .first()
        .map(|r| r.start)
        .or(end_offset)
        .unwrap_or(text.len());
    LiveTemplateExpansion {
        text,
        cursor_offset,
        tab_stops,
    }
}

/// Return the built-in SQL Live Templates shipped with OpenGrip.
pub fn builtin_sql_live_templates() -> Vec<LiveTemplate> {
    builtin_sql_live_templates_for(EngineKind::Postgres)
}

/// Return dialect-aware built-in SQL Live Templates for `engine`.
pub fn builtin_sql_live_templates_for(engine: EngineKind) -> Vec<LiveTemplate> {
    let crt_body = match engine {
        EngineKind::Postgres => {
            "CREATE TABLE $TABLE$ (\n    id BIGSERIAL PRIMARY KEY,\n    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,\n    $END$\n);"
        }
        EngineKind::MySql => {
            "CREATE TABLE $TABLE$ (\n    id BIGINT AUTO_INCREMENT PRIMARY KEY,\n    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,\n    $END$\n);"
        }
        EngineKind::Sqlite | EngineKind::LibSql => {
            "CREATE TABLE $TABLE$ (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,\n    $END$\n);"
        }
        EngineKind::MsSql => {
            "CREATE TABLE $TABLE$ (\n    id BIGINT IDENTITY(1,1) PRIMARY KEY,\n    created_at DATETIME2 NOT NULL DEFAULT SYSUTCDATETIME(),\n    $END$\n);"
        }
        EngineKind::Oracle => {
            "CREATE TABLE $TABLE$ (\n    id NUMBER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,\n    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL,\n    $END$\n);"
        }
        EngineKind::ClickHouse => {
            "CREATE TABLE $TABLE$ (\n    id UInt64,\n    created_at DateTime DEFAULT now(),\n    $END$\n) ENGINE = MergeTree()\nORDER BY id;"
        }
        EngineKind::DuckDb => {
            "CREATE TABLE $TABLE$ (\n    id INTEGER PRIMARY KEY,\n    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,\n    $END$\n);"
        }
        EngineKind::Snowflake | EngineKind::BigQuery => {
            "CREATE TABLE $TABLE$ (\n    id BIGINT,\n    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,\n    $END$\n);"
        }
        EngineKind::Redis | EngineKind::MongoDb => {
            "CREATE TABLE $TABLE$ (\n    id BIGINT PRIMARY KEY,\n    $END$\n);"
        }
    };
    let selw_body = match engine {
        EngineKind::MsSql => "SELECT TOP (500) *\nFROM $TABLE$\nWHERE $COLUMN$ = $END$;",
        EngineKind::Oracle => {
            "SELECT *\nFROM $TABLE$\nWHERE $COLUMN$ = $END$\nFETCH FIRST 500 ROWS ONLY;"
        }
        _ => "SELECT *\nFROM $TABLE$\nWHERE $COLUMN$ = $END$\nLIMIT 500;",
    };
    SQL_LIVE_TEMPLATES
        .iter()
        .map(|&(trigger, body, desc)| {
            let effective_body = match trigger {
                "crt" => crt_body,
                "selw" => selw_body,
                _ => body,
            };
            LiveTemplate {
                trigger: trigger.to_string(),
                body: effective_body.to_string(),
                description: desc.to_string(),
            }
        })
        .collect()
}

/// Additional engine-specific keywords, functions, and live templates supplied by user plugins/settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtraDialectSymbols {
    pub keywords: Vec<String>,
    /// `(function_name_or_signature, documentation_summary)`
    pub functions: Vec<(String, String)>,
    pub live_templates: Vec<LiveTemplate>,
}

impl ExtraDialectSymbols {
    pub fn is_empty(&self) -> bool {
        self.keywords.is_empty() && self.functions.is_empty() && self.live_templates.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlDiagnostic {
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub severity: DiagSeverity,
    pub message: String,
}

#[derive(Debug, Clone)]
struct BoundTable<'a> {
    alias: String,
    table: &'a TableInfo,
}

#[derive(Debug, Default)]
struct QueryScope<'a> {
    ctes: Vec<String>,
    cte_columns: HashMap<String, Vec<String>>,
    bound_tables: Vec<BoundTable<'a>>,
    raw_table_refs: Vec<(String, usize, usize)>,
    has_unresolvable_source: bool,
}

const SQL_LIVE_TEMPLATES: &[(&str, &str, &str)] = &[
    ("sel", "SELECT * FROM ", "Live template: SELECT * FROM ..."),
    (
        "selc",
        "SELECT COUNT(*) FROM ",
        "Live template: SELECT COUNT(*) FROM ...",
    ),
    (
        "selw",
        "SELECT *\nFROM \nWHERE  = \nLIMIT 500;",
        "Live template: SELECT ... WHERE ... LIMIT 500",
    ),
    (
        "ins",
        "INSERT INTO  ()\nVALUES ();",
        "Live template: INSERT INTO ... VALUES (...)",
    ),
    (
        "upd",
        "UPDATE \nSET  = \nWHERE id = ;",
        "Live template: UPDATE ... SET ... WHERE ...",
    ),
    (
        "del",
        "DELETE FROM \nWHERE id = ;",
        "Live template: DELETE FROM ... WHERE ...",
    ),
    (
        "cte",
        "WITH cte_name AS (\n    SELECT *\n    FROM \n)\nSELECT *\nFROM cte_name;",
        "Live template: WITH Common Table Expression",
    ),
    (
        "crt",
        "CREATE TABLE  (\n    id BIGSERIAL PRIMARY KEY,\n    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP\n);",
        "Live template: CREATE TABLE skeleton",
    ),
    (
        "idx",
        "CREATE INDEX idx_ ON  ();",
        "Live template: CREATE INDEX",
    ),
];

const RESERVED_NON_ALIAS: &[&str] = &[
    "WHERE",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "FULL",
    "CROSS",
    "ON",
    "GROUP",
    "ORDER",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "SET",
    "VALUES",
    "SELECT",
    "FROM",
    "AND",
    "OR",
    "RETURNING",
    "USING",
    "NATURAL",
    "WINDOW",
    "FETCH",
    "FOR",
];

#[derive(Debug, Clone)]
struct Tok<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn tokenize_sql(sql: &str) -> Vec<Tok<'_>> {
    let bytes = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        // Single-quoted string
        if b == b'\'' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Tok {
                text: &sql[start..i],
                start,
                end: i,
            });
            continue;
        }
        // Dollar-quoted string (`$$...$$` or `$tag$...$tag$`)
        if b == b'$' {
            let start = i;
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'$' {
                let tag = &sql[start..=j];
                if let Some(close_rel) = sql[j + 1..].find(tag) {
                    i = j + 1 + close_rel + tag.len();
                } else {
                    i = bytes.len();
                }
                out.push(Tok {
                    text: &sql[start..i],
                    start,
                    end: i,
                });
                continue;
            }
        }
        // Backtick-quoted identifier (MySQL / BigQuery)
        if b == b'`' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'`' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'`' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Tok {
                text: &sql[start..i],
                start,
                end: i,
            });
            continue;
        }
        // Bracket-quoted identifier (MSSQL / SQLite)
        if b == b'[' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b']' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Tok {
                text: &sql[start..i],
                start,
                end: i,
            });
            continue;
        }
        // Double-quoted identifier
        if b == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Tok {
                text: &sql[start..i],
                start,
                end: i,
            });
            continue;
        }
        // Identifier / keyword / number
        if b.is_ascii_alphanumeric() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(Tok {
                text: &sql[start..i],
                start,
                end: i,
            });
            continue;
        }
        // Single punctuation or non-ASCII UTF-8 character
        let start = i;
        let ch_len = sql[start..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
        out.push(Tok {
            text: &sql[start..i],
            start,
            end: i,
        });
    }

    out
}

fn unquote(ident: &str) -> &str {
    ident
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| ident.strip_prefix('`').and_then(|s| s.strip_suffix('`')))
        .or_else(|| ident.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
        .unwrap_or(ident)
}

fn active_schemas_slice<'a>(
    schemas: &'a [SchemaInfo],
    active_schema: Option<&str>,
) -> Vec<&'a SchemaInfo> {
    match active_schema.map(str::trim).filter(|s| !s.is_empty()) {
        Some(active) => schemas
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case(active))
            .collect(),
        None => schemas.iter().collect(),
    }
}

fn find_table_in_schema<'a>(
    schemas: &'a [SchemaInfo],
    active_schema: Option<&str>,
    schema_hint: Option<&str>,
    table_name: &str,
) -> Option<&'a TableInfo> {
    if let Some(sh) = schema_hint {
        for schema in schemas {
            if schema.name.eq_ignore_ascii_case(sh) {
                return schema
                    .tables
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(table_name));
            }
        }
        return None;
    }

    if let Some(active) = active_schema.map(str::trim).filter(|s| !s.is_empty()) {
        for schema in schemas {
            if schema.name.eq_ignore_ascii_case(active) {
                return schema
                    .tables
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(table_name));
            }
        }
        return None;
    }

    for schema in schemas {
        if let Some(tbl) = schema
            .tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(table_name))
        {
            return Some(tbl);
        }
    }
    None
}

fn extract_scope<'a>(
    sql: &str,
    schemas: &'a [SchemaInfo],
    active_schema: Option<&str>,
) -> QueryScope<'a> {
    let toks = tokenize_sql(sql);
    let mut scope = QueryScope::default();

    // 1. Extract CTE names (`WITH [RECURSIVE] name AS (` and `, name AS (`)
    let mut i = 0;
    while i + 2 < toks.len() {
        let up = toks[i].text.to_ascii_uppercase();
        if up == "WITH" || toks[i].text == "," {
            let mut next = i + 1;
            if next < toks.len() && toks[next].text.eq_ignore_ascii_case("RECURSIVE") {
                next += 1;
            }
            if next + 2 < toks.len()
                && toks[next + 1].text.eq_ignore_ascii_case("AS")
                && toks[next + 2].text == "("
            {
                let cte = unquote(toks[next].text).to_string();
                if !scope.ctes.iter().any(|c| c.eq_ignore_ascii_case(&cte)) {
                    scope.ctes.push(cte);
                }
            }
        }
        i += 1;
    }

    // 2. Extract table references after FROM / JOIN / UPDATE / INTO
    let mut idx = 0;
    while idx < toks.len() {
        let kw = toks[idx].text.to_ascii_uppercase();
        if matches!(kw.as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO") && idx + 1 < toks.len() {
            let mut cur = idx + 1;
            // Subquery `(SELECT ...)` — mark unresolvable source so column diagnostics skip false positives.
            if toks[cur].text == "(" {
                scope.has_unresolvable_source = true;
                idx += 1;
                continue;
            }
            let first = unquote(toks[cur].text);
            let ref_start = toks[cur].start;
            let mut ref_end = toks[cur].end;

            let (schema_hint, table_name) = if cur + 2 < toks.len() && toks[cur + 1].text == "." {
                let tbl = unquote(toks[cur + 2].text);
                ref_end = toks[cur + 2].end;
                cur += 3;
                (Some(first), tbl)
            } else {
                cur += 1;
                (None, first)
            };

            if is_ident_like(table_name)
                && !RESERVED_NON_ALIAS.contains(&table_name.to_ascii_uppercase().as_str())
            {
                let raw_name = if let Some(sh) = schema_hint {
                    format!("{sh}.{table_name}")
                } else {
                    table_name.to_string()
                };
                scope.raw_table_refs.push((raw_name, ref_start, ref_end));

                let mut alias = table_name.to_string();
                if cur < toks.len() {
                    if toks[cur].text.eq_ignore_ascii_case("AS") && cur + 1 < toks.len() {
                        let cand = unquote(toks[cur + 1].text);
                        if is_ident_like(cand) {
                            alias = cand.to_string();
                        }
                    } else {
                        let cand = unquote(toks[cur].text);
                        if is_ident_like(cand)
                            && !RESERVED_NON_ALIAS.contains(&cand.to_ascii_uppercase().as_str())
                        {
                            alias = cand.to_string();
                        }
                    }
                }

                if let Some(table_info) =
                    find_table_in_schema(schemas, active_schema, schema_hint, table_name)
                {
                    if !scope.bound_tables.iter().any(|b| {
                        b.alias.eq_ignore_ascii_case(&alias) && b.table.name == table_info.name
                    }) {
                        scope.bound_tables.push(BoundTable {
                            alias,
                            table: table_info,
                        });
                    }
                } else {
                    scope.has_unresolvable_source = true;
                }
            }
        }
        idx += 1;
    }

    if !scope.ctes.is_empty() {
        scope.cte_columns = extract_cte_columns(sql);
        if scope
            .ctes
            .iter()
            .any(|c| !scope.cte_columns.contains_key(c))
        {
            scope.has_unresolvable_source = true;
        }
    }

    scope
}

fn is_ident_like(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn format_column_detail(table: &TableInfo, col: &opengrip_core::ColumnInfo) -> String {
    let mut parts = vec![col.data_type.to_lowercase()];
    if col.is_primary_key {
        parts.push("PK".to_string());
    }
    if let Some(fk) = table.foreign_key_for_column(&col.name) {
        parts.push(format!("FK→{}.{}", fk.target_table, fk.target_column));
    }
    if !col.nullable {
        parts.push("NOT NULL".to_string());
    }
    parts.join(" · ")
}

/// Generate context-aware SQL completions at `cursor_byte`.
pub fn complete_sql(
    sql: &str,
    cursor_byte: usize,
    schemas: &[SchemaInfo],
    engine: EngineKind,
) -> CompletionResult {
    complete_sql_with_extensions(
        sql,
        cursor_byte,
        schemas,
        engine,
        &ExtraDialectSymbols::default(),
    )
}

/// Generate context-aware SQL completions at `cursor_byte`, merging optional
/// user-plugin keywords and functions.
pub fn complete_sql_with_extensions(
    sql: &str,
    cursor_byte: usize,
    schemas: &[SchemaInfo],
    engine: EngineKind,
    extra: &ExtraDialectSymbols,
) -> CompletionResult {
    complete_sql_in_schema(sql, cursor_byte, schemas, None, engine, extra)
}

/// Generate context-aware SQL completions scoped to `active_schema` (if set)
/// within the current database's loaded `schemas`. Explicit `other_schema.table`
/// references within `schemas` remain supported.
pub fn complete_sql_in_schema(
    sql: &str,
    cursor_byte: usize,
    schemas: &[SchemaInfo],
    active_schema: Option<&str>,
    engine: EngineKind,
    extra: &ExtraDialectSymbols,
) -> CompletionResult {
    let clamped = floor_char_boundary(sql, cursor_byte);
    if engine == EngineKind::Redis {
        let mut res = complete_redis(sql, clamped, schemas);
        append_extra_symbols_to_result(&mut res, sql, clamped, extra);
        return res;
    }
    if engine == EngineKind::MongoDb {
        let mut res = complete_mongodb(sql, clamped, schemas);
        append_extra_symbols_to_result(&mut res, sql, clamped, extra);
        return res;
    }
    let before = &sql[..clamped];

    // Find current word prefix
    let word_start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_'))
        .map(|(pos, c)| pos + c.len_utf8())
        .unwrap_or(0);
    let prefix = &before[word_start..];
    let prefix_lower = prefix.to_ascii_lowercase();

    let active_stmt = statement_at_offset_for(sql, clamped, engine);
    let scope = extract_scope(active_stmt, schemas, active_schema);

    // Check if we're right after a dot (`alias.` / `table.` / `schema.`)
    if word_start > 0 && before.as_bytes()[word_start - 1] == b'.' {
        let dot_pos = word_start - 1;
        let left_before_dot = &before[..dot_pos];
        let qual_start = left_before_dot
            .char_indices()
            .rev()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '"'))
            .map(|(p, c)| p + c.len_utf8())
            .unwrap_or(0);
        let qualifier = unquote(&left_before_dot[qual_start..]);

        let mut items = Vec::new();

        // 1. Check schema match (`public.`)
        let is_insert_into_dot = {
            let before_qual = tokenize_sql(&left_before_dot[..qual_start]);
            before_qual
                .last()
                .is_some_and(|t| t.text.eq_ignore_ascii_case("INTO"))
        };
        if let Some(schema) = schemas
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(qualifier))
        {
            for tbl in &schema.tables {
                if matches_prefix(&tbl.name, &prefix_lower) {
                    if is_insert_into_dot
                        && tbl.kind == opengrip_core::TableKind::Table
                        && !tbl.columns.is_empty()
                    {
                        items.push(build_insert_table_snippet(tbl));
                    }
                    items.push(SqlCompletion {
                        label: tbl.name.clone(),
                        insert_text: tbl.name.clone(),
                        kind: if tbl.kind == opengrip_core::TableKind::Table {
                            CompletionKind::Table
                        } else {
                            CompletionKind::View
                        },
                        detail: format!("{} ({} cols)", tbl.kind.badge(), tbl.columns.len()),
                        documentation: Some(table_hover_markdown(tbl)),
                        sort_priority: 1,
                    });
                }
            }
        }

        // 2. Check alias or direct table match (`u.` or `users.`)
        let target_table = scope
            .bound_tables
            .iter()
            .find(|b| b.alias.eq_ignore_ascii_case(qualifier))
            .map(|b| b.table)
            .or_else(|| find_table_in_schema(schemas, active_schema, None, qualifier));

        if let Some(tbl) = target_table {
            for col in &tbl.columns {
                if matches_prefix(&col.name, &prefix_lower) {
                    items.push(SqlCompletion {
                        label: col.name.clone(),
                        insert_text: col.name.clone(),
                        kind: CompletionKind::Column,
                        detail: format_column_detail(tbl, col),
                        documentation: Some(column_hover_markdown(tbl, col)),
                        sort_priority: 0,
                    });
                }
            }
        } else if let Some((cte_name, cols)) = scope
            .cte_columns
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(qualifier))
        {
            for col_name in cols {
                if matches_prefix(col_name, &prefix_lower) {
                    items.push(SqlCompletion {
                        label: col_name.clone(),
                        insert_text: col_name.clone(),
                        kind: CompletionKind::Column,
                        detail: format!("CTE · {cte_name}"),
                        documentation: None,
                        sort_priority: 0,
                    });
                }
            }
        }

        return CompletionResult {
            replace_start: word_start,
            items,
        };
    }

    // Determine SQL clause context before `word_start`
    let toks_before = tokenize_sql(&before[..word_start]);
    let prev_kw = toks_before
        .last()
        .map(|t| t.text.to_ascii_uppercase())
        .unwrap_or_default();

    let mut items = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 0. DataGrip-style INSERT INTO full-fields completions
    if let Some(insert_ctx) = detect_insert_context(&toks_before, schemas, active_schema) {
        match insert_ctx {
            InsertContext::AfterInto => {
                for schema in active_schemas_slice(schemas, active_schema) {
                    for tbl in &schema.tables {
                        if tbl.kind == opengrip_core::TableKind::Table
                            && !tbl.columns.is_empty()
                            && matches_prefix(&tbl.name, &prefix_lower)
                        {
                            let snippet = build_insert_table_snippet(tbl);
                            if seen
                                .insert(format!("insert:{}", tbl.qualified_name().to_lowercase()))
                            {
                                items.push(snippet);
                            }
                        }
                    }
                }
            }
            InsertContext::AfterTable(tbl) => {
                if !tbl.columns.is_empty() {
                    let cols_csv = join_col_names(&tbl.columns);
                    let vals_csv = join_col_placeholders(&tbl.columns);
                    let snippet = format!("({cols_csv}) VALUES ({vals_csv})");
                    if matches_prefix(&snippet, &prefix_lower) || prefix_lower.is_empty() {
                        items.push(SqlCompletion {
                            label: format!("({cols_csv}) VALUES (...)"),
                            insert_text: snippet,
                            kind: CompletionKind::InsertSnippet,
                            detail: format!("INSERT all {} fields", tbl.columns.len()),
                            documentation: Some(table_hover_markdown(tbl)),
                            sort_priority: 0,
                        });
                    }
                }
            }
            InsertContext::InColumnList { table, used_cols } => {
                let remaining: Vec<&opengrip_core::ColumnInfo> = table
                    .columns
                    .iter()
                    .filter(|c| !used_cols.contains(&c.name.to_ascii_lowercase()))
                    .collect();

                if !remaining.is_empty() && prefix_lower.is_empty() {
                    let rem_names: Vec<&str> = remaining.iter().map(|c| c.name.as_str()).collect();
                    let all_vals = join_col_placeholders(&table.columns);
                    let snippet = format!("{}) VALUES ({all_vals})", rem_names.join(", "));
                    items.push(SqlCompletion {
                        label: format!("{}) VALUES (...)", rem_names.join(", ")),
                        insert_text: snippet,
                        kind: CompletionKind::InsertSnippet,
                        detail: format!("Complete all {} remaining fields", remaining.len()),
                        documentation: Some(table_hover_markdown(table)),
                        sort_priority: 0,
                    });
                }

                for col in remaining {
                    if matches_prefix(&col.name, &prefix_lower)
                        && seen.insert(col.name.to_lowercase())
                    {
                        items.push(SqlCompletion {
                            label: col.name.clone(),
                            insert_text: col.name.clone(),
                            kind: CompletionKind::Column,
                            detail: format_column_detail(table, col),
                            documentation: Some(column_hover_markdown(table, col)),
                            sort_priority: 0,
                        });
                    }
                }

                items.sort_by(|a, b| {
                    a.sort_priority
                        .cmp(&b.sort_priority)
                        .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
                });
                items.truncate(40);
                return CompletionResult {
                    replace_start: word_start,
                    items,
                };
            }
        }
    }

    // ---- Context-aware clause detection (engine & grammar aware) ----
    let clause = detect_clause(&toks_before);
    let prev_text: &str = toks_before.last().map(|t| t.text).unwrap_or("");
    let operand = is_operand(prev_text, clause);
    let first_kw = statement_first_keyword(&toks_before);
    let pl = prefix_lower.as_str();

    match clause {
        Clause::Start => {
            push_keywords(
                &mut items,
                &mut seen,
                pl,
                &statement_starters(engine),
                "Statement",
                2,
            );
            push_live_templates(&mut items, &mut seen, pl, engine, extra, 0, 1);
        }
        Clause::Select | Clause::Returning => {
            if prev_kw == "AS" {
                // Alias name position: nothing to suggest.
            } else if operand {
                if clause == Clause::Select {
                    push_keywords(&mut items, &mut seen, pl, &["FROM", "AS"], "Next clause", 0);
                }
            } else {
                if prev_kw == "SELECT" {
                    push_keywords(
                        &mut items,
                        &mut seen,
                        pl,
                        &["DISTINCT", "ALL"],
                        "Modifier",
                        0,
                    );
                }
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_functions(&mut items, &mut seen, pl, engine);
                if !pl.is_empty() {
                    push_keywords(&mut items, &mut seen, pl, &["CASE"], "Expression", 4);
                }
            }
        }
        Clause::From | Clause::Join | Clause::Update | Clause::Into | Clause::Delete => {
            let after_comma = prev_text == "," && clause == Clause::From;
            let expecting_table =
                matches!(prev_kw.as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO") || after_comma;
            if clause == Clause::Delete {
                if prev_kw == "DELETE" {
                    push_keywords(&mut items, &mut seen, pl, &["FROM"], "Next keyword", 0);
                }
            } else if expecting_table {
                push_tables(&mut items, &mut seen, &scope, schemas, active_schema, pl);
            } else if operand {
                // FK-driven join condition right after `JOIN other_table alias`
                if clause == Clause::Join && scope.bound_tables.len() >= 2 {
                    push_fk_join_conditions(&mut items, &mut seen, &scope, pl, false);
                }
                let words: Vec<&str> = match clause {
                    Clause::Join => {
                        let mut v = vec!["ON", "USING"];
                        v.extend(join_keywords(engine));
                        v.extend(["WHERE", "GROUP BY", "WINDOW", "QUALIFY", "ORDER BY"]);
                        v.extend(limit_keywords(engine));
                        v
                    }
                    Clause::From => {
                        let mut v = vec!["AS"];
                        if matches!(
                            engine,
                            EngineKind::Postgres
                                | EngineKind::MySql
                                | EngineKind::DuckDb
                                | EngineKind::Snowflake
                                | EngineKind::Oracle
                        ) {
                            v.push("LATERAL");
                        }
                        v.extend(join_keywords(engine));
                        v.extend(["WHERE", "GROUP BY", "WINDOW", "QUALIFY", "ORDER BY"]);
                        v.extend(limit_keywords(engine));
                        v.push("UNION");
                        v
                    }
                    Clause::Update => vec!["SET", "AS"],
                    _ => Vec::new(),
                };
                push_keywords(&mut items, &mut seen, pl, &words, "Next clause", 3);
            }
        }
        Clause::On | Clause::Where | Clause::Having => {
            if clause == Clause::On && first_kw == "INSERT" && prev_kw == "ON" {
                push_keywords(&mut items, &mut seen, pl, &["CONFLICT"], "Upsert clause", 0);
            }
            if clause == Clause::On && prev_kw == "ON" && scope.bound_tables.len() >= 2 {
                push_fk_join_conditions(&mut items, &mut seen, &scope, pl, true);
            }
            if prev_kw == "IS" {
                push_keywords(
                    &mut items,
                    &mut seen,
                    pl,
                    &["NULL", "NOT NULL"],
                    "Predicate",
                    0,
                );
            } else if operand {
                let mut words = predicate_operators(engine);
                match clause {
                    Clause::On => {
                        words.extend(join_keywords(engine));
                        words.extend(["WHERE", "GROUP BY", "ORDER BY"]);
                        words.extend(limit_keywords(engine));
                    }
                    Clause::Where => {
                        words.extend(["GROUP BY", "ORDER BY"]);
                        words.extend(limit_keywords(engine));
                        words.push("UNION");
                    }
                    _ => {
                        words.push("ORDER BY");
                        words.extend(limit_keywords(engine));
                    }
                }
                push_keywords(
                    &mut items,
                    &mut seen,
                    pl,
                    &words,
                    "Operator / next clause",
                    3,
                );
            } else {
                if prev_kw == "NOT" {
                    push_keywords(
                        &mut items,
                        &mut seen,
                        pl,
                        &["IN", "LIKE", "BETWEEN", "EXISTS"],
                        "Predicate",
                        0,
                    );
                }
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_functions(&mut items, &mut seen, pl, engine);
                if !pl.is_empty() {
                    push_keywords(
                        &mut items,
                        &mut seen,
                        pl,
                        &["NOT", "EXISTS", "CASE"],
                        "Expression",
                        4,
                    );
                }
            }
        }
        Clause::GroupBy => {
            if prev_kw == "GROUP" {
                push_keywords(&mut items, &mut seen, pl, &["BY"], "Next keyword", 0);
            } else if operand {
                let mut words = vec!["HAVING", "ORDER BY"];
                words.extend(limit_keywords(engine));
                push_keywords(&mut items, &mut seen, pl, &words, "Next clause", 3);
            } else {
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_functions(&mut items, &mut seen, pl, engine);
            }
        }
        Clause::OrderBy => {
            if prev_kw == "ORDER" {
                push_keywords(&mut items, &mut seen, pl, &["BY"], "Next keyword", 0);
            } else if operand {
                let mut words: Vec<&str> = Vec::new();
                if !matches!(prev_kw.as_str(), "ASC" | "DESC") {
                    words.extend(["ASC", "DESC"]);
                }
                if engine != EngineKind::MySql {
                    words.extend(["NULLS FIRST", "NULLS LAST"]);
                }
                words.extend(limit_keywords(engine));
                push_keywords(&mut items, &mut seen, pl, &words, "Sort / next clause", 3);
            } else {
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_functions(&mut items, &mut seen, pl, engine);
            }
        }
        Clause::Limit => {
            if operand
                && engine != EngineKind::Oracle
                && prev_text.bytes().all(|b| b.is_ascii_digit())
            {
                push_keywords(&mut items, &mut seen, pl, &["OFFSET"], "Next clause", 3);
            }
        }
        Clause::Set => {
            if operand {
                push_keywords(&mut items, &mut seen, pl, &["WHERE"], "Next clause", 3);
            } else {
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_functions(&mut items, &mut seen, pl, engine);
            }
        }
        Clause::Values => {
            if first_kw == "INSERT" && prev_kw == "ON" {
                push_keywords(&mut items, &mut seen, pl, &["CONFLICT"], "Upsert clause", 0);
            } else if operand && first_kw == "INSERT" {
                let mut words = Vec::new();
                if matches!(
                    engine,
                    EngineKind::Postgres | EngineKind::Sqlite | EngineKind::DuckDb
                ) {
                    words.push("ON CONFLICT");
                }
                if matches!(
                    engine,
                    EngineKind::Postgres
                        | EngineKind::Sqlite
                        | EngineKind::DuckDb
                        | EngineKind::Oracle
                ) {
                    words.push("RETURNING");
                }
                push_keywords(&mut items, &mut seen, pl, &words, "Next clause", 2);
            } else {
                push_functions(&mut items, &mut seen, pl, engine);
            }
        }
        Clause::Paren => {
            if operand {
                let mut words = predicate_operators(engine);
                words.push("AS");
                push_keywords(&mut items, &mut seen, pl, &words, "Operator", 3);
            } else {
                let before_paren = toks_before
                    .iter()
                    .rposition(|t| t.text == "(")
                    .and_then(|pos| pos.checked_sub(1))
                    .and_then(|i| toks_before.get(i))
                    .map(|t| t.text.to_ascii_uppercase())
                    .unwrap_or_default();
                if before_paren == "OVER" {
                    push_keywords(
                        &mut items,
                        &mut seen,
                        pl,
                        &[
                            "PARTITION BY",
                            "ORDER BY",
                            "ROWS BETWEEN",
                            "RANGE BETWEEN",
                            "GROUPS BETWEEN",
                            "UNBOUNDED PRECEDING",
                            "CURRENT ROW",
                        ],
                        "Window",
                        0,
                    );
                }
                if prev_text == "(" && !pl.is_empty() {
                    push_keywords(&mut items, &mut seen, pl, &["DISTINCT"], "Modifier", 0);
                }
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_functions(&mut items, &mut seen, pl, engine);
                if !pl.is_empty() {
                    push_keywords(
                        &mut items,
                        &mut seen,
                        pl,
                        &["SELECT", "CASE", "NOT", "OVER"],
                        "Expression",
                        4,
                    );
                }
            }
        }
        Clause::Window => {
            if operand {
                push_keywords(
                    &mut items,
                    &mut seen,
                    pl,
                    &[
                        "AS",
                        "PARTITION BY",
                        "ORDER BY",
                        "QUALIFY",
                        "ROWS BETWEEN",
                        "RANGE BETWEEN",
                    ],
                    "Window",
                    2,
                );
            } else {
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_keywords(
                    &mut items,
                    &mut seen,
                    pl,
                    &["PARTITION BY", "ORDER BY", "OVER"],
                    "Window",
                    2,
                );
            }
        }
        Clause::Qualify => {
            if operand {
                let mut words = predicate_operators(engine);
                words.push("ORDER BY");
                words.extend(limit_keywords(engine));
                push_keywords(
                    &mut items,
                    &mut seen,
                    pl,
                    &words,
                    "Operator / next clause",
                    3,
                );
            } else {
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 1);
                push_functions(&mut items, &mut seen, pl, engine);
                push_keywords(&mut items, &mut seen, pl, &["OVER"], "Window", 2);
            }
        }
        Clause::Merge => {
            if matches!(prev_kw.as_str(), "INTO" | "USING") {
                push_tables(&mut items, &mut seen, &scope, schemas, active_schema, pl);
            } else {
                push_keywords(
                    &mut items,
                    &mut seen,
                    pl,
                    &[
                        "INTO",
                        "USING",
                        "ON",
                        "WHEN MATCHED THEN",
                        "WHEN NOT MATCHED THEN",
                        "UPDATE SET",
                        "INSERT",
                        "DELETE",
                    ],
                    "Merge clause",
                    2,
                );
                push_scope_columns(&mut items, &mut seen, &scope, schemas, active_schema, pl, 3);
            }
        }
        Clause::With => {
            if prev_kw == "WITH" {
                push_keywords(&mut items, &mut seen, pl, &["RECURSIVE"], "Modifier", 0);
            } else if prev_text == ")" {
                push_keywords(&mut items, &mut seen, pl, &["SELECT"], "Main query", 0);
            }
        }
        Clause::Other => {
            if prev_kw == "TABLE" && matches!(first_kw.as_str(), "ALTER" | "DROP" | "TRUNCATE") {
                push_tables(&mut items, &mut seen, &scope, schemas, active_schema, pl);
            }
        }
    }

    if clause != Clause::Start && !pl.is_empty() {
        push_live_templates(&mut items, &mut seen, pl, engine, extra, 3, 4);
    }

    if !extra.is_empty() {
        push_extra_dialect_symbols(&mut items, &mut seen, pl, extra);
    }

    items.sort_by(|a, b| {
        a.sort_priority
            .cmp(&b.sort_priority)
            .then_with(|| {
                let a_starts = a.label.to_ascii_lowercase().starts_with(pl);
                let b_starts = b.label.to_ascii_lowercase().starts_with(pl);
                b_starts.cmp(&a_starts)
            })
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    items.truncate(40);

    CompletionResult {
        replace_start: word_start,
        items,
    }
}

fn push_extra_dialect_symbols(
    items: &mut Vec<SqlCompletion>,
    seen: &mut HashSet<String>,
    prefix_lower: &str,
    extra: &ExtraDialectSymbols,
) {
    let func_priority = if prefix_lower.is_empty() { 4 } else { 2 };
    let kw_priority = if prefix_lower.is_empty() { 5 } else { 2 };

    for (func, doc) in &extra.functions {
        let trimmed = func.trim();
        if trimmed.is_empty() || !matches_prefix(trimmed, prefix_lower) {
            continue;
        }
        if seen.insert(trimmed.to_ascii_lowercase()) {
            let detail = if doc.trim().is_empty() {
                "Plugin function".to_string()
            } else {
                doc.trim().to_string()
            };
            let documentation = if doc.trim().is_empty() {
                Some(format!("`{trimmed}` — User dialect plugin function"))
            } else {
                Some(format!("`{trimmed}`\n\n{}", doc.trim()))
            };
            items.push(SqlCompletion {
                label: trimmed.to_string(),
                insert_text: trimmed.to_string(),
                kind: CompletionKind::Function,
                detail,
                documentation,
                sort_priority: func_priority,
            });
        }
    }

    for kw in &extra.keywords {
        let trimmed = kw.trim();
        if trimmed.is_empty() || !matches_prefix(trimmed, prefix_lower) {
            continue;
        }
        if seen.insert(trimmed.to_ascii_lowercase()) {
            items.push(SqlCompletion {
                label: trimmed.to_string(),
                insert_text: trimmed.to_string(),
                kind: CompletionKind::Keyword,
                detail: "Plugin keyword".to_string(),
                documentation: Some(format!("`{trimmed}` — User dialect plugin keyword")),
                sort_priority: kw_priority,
            });
        }
    }
}

fn append_extra_symbols_to_result(
    res: &mut CompletionResult,
    sql: &str,
    clamped_cursor: usize,
    extra: &ExtraDialectSymbols,
) {
    if extra.is_empty() {
        return;
    }
    let start = res.replace_start.min(clamped_cursor);
    let prefix_lower = sql[start..clamped_cursor].to_ascii_lowercase();
    let mut seen: HashSet<String> = res
        .items
        .iter()
        .map(|i| i.label.to_ascii_lowercase())
        .collect();
    push_extra_dialect_symbols(&mut res.items, &mut seen, &prefix_lower, extra);
    res.items.sort_by(|a, b| {
        a.sort_priority
            .cmp(&b.sort_priority)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    res.items.truncate(40);
}

// ---------------------------------------------------------------------------
// Clause detection & engine-aware suggestion helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clause {
    Start,
    Select,
    Returning,
    From,
    Join,
    On,
    Where,
    GroupBy,
    Having,
    OrderBy,
    Limit,
    Set,
    Update,
    Into,
    Values,
    Delete,
    Paren,
    With,
    Window,
    Qualify,
    Merge,
    Other,
}

fn statement_first_keyword(toks_before: &[Tok<'_>]) -> String {
    let stmt_start = toks_before
        .iter()
        .rposition(|t| t.text == ";")
        .map(|p| p + 1)
        .unwrap_or(0);
    toks_before
        .get(stmt_start)
        .map(|t| t.text.to_ascii_uppercase())
        .unwrap_or_default()
}

/// Determine which SQL clause the cursor sits in (innermost parenthesis level).
fn detect_clause(toks_before: &[Tok<'_>]) -> Clause {
    let stmt_start = toks_before
        .iter()
        .rposition(|t| t.text == ";")
        .map(|p| p + 1)
        .unwrap_or(0);
    let toks = &toks_before[stmt_start..];
    let mut stack: Vec<Clause> = vec![Clause::Start];

    for (i, tok) in toks.iter().enumerate() {
        let up = tok.text.to_ascii_uppercase();
        let top = *stack.last().unwrap_or(&Clause::Start);
        match up.as_str() {
            "(" => {
                let next = match top {
                    Clause::Values | Clause::Into => top,
                    _ => Clause::Paren,
                };
                stack.push(next);
                continue;
            }
            ")" => {
                if stack.len() > 1 {
                    stack.pop();
                }
                continue;
            }
            _ => {}
        }

        let new_clause = if top == Clause::Paren && up != "SELECT" {
            None
        } else {
            match up.as_str() {
                "SELECT" => Some(Clause::Select),
                "FROM" if top != Clause::Paren => Some(Clause::From),
                "JOIN" => Some(Clause::Join),
                "ON" if top != Clause::Other => Some(Clause::On),
                "WHERE" => Some(Clause::Where),
                "GROUP" => Some(Clause::GroupBy),
                "HAVING" => Some(Clause::Having),
                "ORDER" => Some(Clause::OrderBy),
                "LIMIT" | "OFFSET" | "FETCH" => Some(Clause::Limit),
                "SET" => Some(Clause::Set),
                "UPDATE" if i == 0 || top == Clause::Start => Some(Clause::Update),
                "INTO" => Some(Clause::Into),
                "VALUES" => Some(Clause::Values),
                "DELETE" => Some(Clause::Delete),
                "RETURNING" => Some(Clause::Returning),
                "WINDOW" => Some(Clause::Window),
                "QUALIFY" => Some(Clause::Qualify),
                "MERGE" if i == 0 || top == Clause::Start => Some(Clause::Merge),
                "WITH" if top == Clause::Start => Some(Clause::With),
                "UNION" | "INTERSECT" | "EXCEPT" => Some(Clause::Start),
                "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "GRANT" | "REVOKE"
                    if top == Clause::Start =>
                {
                    Some(Clause::Other)
                }
                "EXPLAIN" if top == Clause::Start => Some(Clause::Start),
                _ => None,
            }
        };
        if let Some(c) = new_clause
            && let Some(slot) = stack.last_mut()
        {
            *slot = c;
        }
    }
    *stack.last().unwrap_or(&Clause::Start)
}

/// True when the previous token completes an operand (identifier, literal, `)`),
/// meaning the next token is an operator or the start of the next clause.
fn is_operand(tok: &str, clause: Clause) -> bool {
    if tok.is_empty() {
        return false;
    }
    let first = tok.as_bytes()[0];
    if first == b'\'' || first == b'"' || first.is_ascii_digit() {
        return true;
    }
    if tok == ")" {
        return true;
    }
    if tok == "*" {
        return matches!(clause, Clause::Select | Clause::Returning);
    }
    if !is_ident_like(tok) {
        return false;
    }
    const NON_OPERAND: &[&str] = &[
        "SELECT",
        "FROM",
        "WHERE",
        "JOIN",
        "ON",
        "AND",
        "OR",
        "NOT",
        "IN",
        "IS",
        "LIKE",
        "ILIKE",
        "BETWEEN",
        "EXISTS",
        "ANY",
        "ALL",
        "SOME",
        "CASE",
        "WHEN",
        "THEN",
        "ELSE",
        "BY",
        "GROUP",
        "ORDER",
        "HAVING",
        "LIMIT",
        "OFFSET",
        "DISTINCT",
        "AS",
        "SET",
        "VALUES",
        "INTO",
        "UPDATE",
        "DELETE",
        "INSERT",
        "WITH",
        "RECURSIVE",
        "UNION",
        "INTERSECT",
        "EXCEPT",
        "INNER",
        "LEFT",
        "RIGHT",
        "FULL",
        "OUTER",
        "CROSS",
        "NATURAL",
        "USING",
        "RETURNING",
        "WINDOW",
        "QUALIFY",
        "MERGE",
        "LATERAL",
        "OVER",
        "CONFLICT",
        "TABLE",
        "FETCH",
        "FIRST",
        "NEXT",
        "CREATE",
        "ALTER",
        "DROP",
        "TRUNCATE",
        "EXPLAIN",
        "ANALYZE",
        "NULLS",
    ];
    !NON_OPERAND.contains(&tok.to_ascii_uppercase().as_str())
}

fn statement_starters(engine: EngineKind) -> Vec<&'static str> {
    let mut v = vec![
        "SELECT",
        "INSERT INTO",
        "UPDATE",
        "DELETE FROM",
        "WITH",
        "CREATE TABLE",
        "ALTER TABLE",
        "DROP TABLE",
        "TRUNCATE TABLE",
    ];
    match engine {
        EngineKind::Postgres | EngineKind::MySql | EngineKind::DuckDb => {
            v.push("MERGE INTO");
            v.push("EXPLAIN ANALYZE");
            v.push("EXPLAIN");
        }
        EngineKind::Sqlite | EngineKind::LibSql => v.push("EXPLAIN QUERY PLAN"),
        EngineKind::Oracle => {
            v.push("MERGE INTO");
            v.push("EXPLAIN PLAN FOR");
        }
        EngineKind::ClickHouse => v.push("EXPLAIN"),
        EngineKind::Snowflake | EngineKind::BigQuery => {
            v.push("MERGE INTO");
            v.push("EXPLAIN");
        }
        EngineKind::MsSql => {
            v.push("MERGE INTO");
            v.push("EXEC");
            v.push("DECLARE");
        }
        EngineKind::Redis => {
            v.clear();
            v.extend_from_slice(&[
                "GET", "SET", "DEL", "KEYS", "SCAN", "HGETALL", "LRANGE", "INFO", "PING",
            ]);
        }
        EngineKind::MongoDb => {
            v.clear();
            v.extend_from_slice(&[
                "{ \"find\": \"\", \"filter\": {} }",
                "{ \"listCollections\": 1 }",
                "{ \"ping\": 1 }",
            ]);
        }
    }
    v
}

fn join_keywords(engine: EngineKind) -> Vec<&'static str> {
    let mut v = vec![
        "JOIN",
        "INNER JOIN",
        "LEFT JOIN",
        "RIGHT JOIN",
        "CROSS JOIN",
    ];
    if engine != EngineKind::MySql {
        v.push("FULL OUTER JOIN");
    }
    v
}

fn limit_keywords(engine: EngineKind) -> Vec<&'static str> {
    match engine {
        EngineKind::Oracle => vec!["FETCH FIRST 10 ROWS ONLY"],
        _ => vec!["LIMIT"],
    }
}

fn predicate_operators(engine: EngineKind) -> Vec<&'static str> {
    let mut v = vec![
        "AND",
        "OR",
        "IN",
        "NOT",
        "LIKE",
        "BETWEEN",
        "IS NULL",
        "IS NOT NULL",
    ];
    if matches!(
        engine,
        EngineKind::Postgres | EngineKind::DuckDb | EngineKind::ClickHouse
    ) {
        v.push("ILIKE");
    }
    v
}

fn engine_functions(engine: EngineKind) -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&'static str, &'static str)> = vec![
        ("COUNT(*)", "Aggregate row count"),
        ("COUNT()", "Count non-NULL values"),
        ("SUM()", "Sum of numeric values"),
        ("AVG()", "Average of numeric values"),
        ("MIN()", "Minimum value"),
        ("MAX()", "Maximum value"),
        ("COALESCE()", "First non-NULL expression"),
        ("NULLIF()", "Returns NULL if two arguments are equal"),
        ("LOWER()", "Lowercase string"),
        ("UPPER()", "Uppercase string"),
        ("LENGTH()", "String length"),
        ("ABS()", "Absolute value"),
        ("ROUND()", "Round a number"),
        ("CAST()", "Convert a value to another type"),
        ("TRIM()", "Trim whitespace"),
        ("SUBSTR()", "Substring"),
        ("ROW_NUMBER()", "Sequential row number inside a window"),
        ("RANK()", "Rank with gaps inside a window"),
        ("DENSE_RANK()", "Rank without gaps inside a window"),
        ("LAG()", "Value from a preceding row in the window"),
        ("LEAD()", "Value from a following row in the window"),
        ("FIRST_VALUE()", "First value in the window frame"),
        ("LAST_VALUE()", "Last value in the window frame"),
        ("NTILE()", "Distribute rows into N buckets"),
    ];
    let extra: &[(&'static str, &'static str)] = match engine {
        EngineKind::Postgres => &[
            ("NOW()", "Current timestamp"),
            ("DATE_TRUNC()", "Truncate timestamp to precision"),
            ("JSONB_AGG()", "Aggregate values into a JSONB array"),
            ("STRING_AGG()", "Concatenate values with a separator"),
            ("ARRAY_AGG()", "Aggregate values into an array"),
            ("TO_CHAR()", "Format a value as text"),
            ("EXTRACT()", "Extract a date/time field"),
            ("GENERATE_SERIES()", "Generate a series of values"),
        ],
        EngineKind::MySql => &[
            ("NOW()", "Current timestamp"),
            ("IFNULL()", "Replace NULL with a value"),
            ("CONCAT()", "Concatenate strings"),
            ("DATE_FORMAT()", "Format a date"),
            ("CURDATE()", "Current date"),
            ("GROUP_CONCAT()", "Concatenate group values"),
            ("JSON_EXTRACT()", "Extract data from JSON"),
        ],
        EngineKind::Oracle => &[
            ("NVL()", "Replace NULL with a value"),
            ("SYSDATE", "Current date and time"),
            ("TO_CHAR()", "Convert to text"),
            ("TO_DATE()", "Convert text to date"),
            ("LISTAGG()", "Concatenate group values"),
            ("ROWNUM", "Row number pseudo-column"),
        ],
        EngineKind::Sqlite | EngineKind::LibSql => &[
            ("IFNULL()", "Replace NULL with a value"),
            ("DATETIME()", "Date and time value"),
            ("STRFTIME()", "Format a date/time"),
            ("GROUP_CONCAT()", "Concatenate group values"),
            ("JSON_EXTRACT()", "Extract data from JSON"),
        ],
        EngineKind::DuckDb => &[
            ("NOW()", "Current timestamp"),
            ("DATE_TRUNC()", "Truncate timestamp to precision"),
            ("STRING_AGG()", "Concatenate values with a separator"),
            ("LIST()", "Aggregate values into a list"),
            ("STRFTIME()", "Format a date/time"),
        ],
        EngineKind::ClickHouse => &[
            ("now()", "Current timestamp"),
            ("toDate()", "Convert to Date"),
            ("toStartOfDay()", "Round down to day start"),
            ("uniq()", "Approximate distinct count"),
            ("groupArray()", "Aggregate values into an array"),
            ("arrayJoin()", "Unfold an array into rows"),
        ],
        EngineKind::MsSql => &[
            ("GETDATE()", "Current SQL Server timestamp"),
            ("ISNULL()", "Replace NULL with fallback value"),
            ("STRING_AGG()", "Concatenate strings across rows"),
            ("DATEADD()", "Add interval to date"),
            ("TOP", "Limit result rows (T-SQL)"),
        ],
        EngineKind::Snowflake => &[
            ("CURRENT_TIMESTAMP()", "Current Snowflake timestamp"),
            ("PARSE_JSON()", "Parse JSON string into VARIANT"),
            ("FLATTEN()", "Explode semi-structured array/object"),
            ("IFF()", "Inline IF expression"),
            ("QUALIFY", "Filter window function results"),
        ],
        EngineKind::BigQuery => &[
            ("CURRENT_TIMESTAMP()", "Current UTC timestamp"),
            ("SAFE_DIVIDE()", "Divide returning NULL on zero"),
            ("ARRAY_AGG()", "Aggregate values into an ARRAY"),
            ("UNNEST()", "Flatten an ARRAY into rows"),
            ("FORMAT_TIMESTAMP()", "Format timestamp as string"),
        ],
        EngineKind::Redis | EngineKind::MongoDb => &[],
    };
    v.extend_from_slice(extra);
    v
}

fn push_keywords(
    items: &mut Vec<SqlCompletion>,
    seen: &mut HashSet<String>,
    prefix_lower: &str,
    words: &[&str],
    detail: &str,
    priority: u8,
) {
    for &kw in words {
        if kw.to_ascii_lowercase().starts_with(prefix_lower)
            && seen.insert(format!("kw:{}", kw.to_ascii_lowercase()))
        {
            items.push(SqlCompletion {
                label: kw.to_string(),
                insert_text: kw.to_string(),
                kind: CompletionKind::Keyword,
                detail: detail.to_string(),
                documentation: None,
                sort_priority: priority,
            });
        }
    }
}

fn push_functions(
    items: &mut Vec<SqlCompletion>,
    seen: &mut HashSet<String>,
    prefix_lower: &str,
    engine: EngineKind,
) {
    for (func, desc) in engine_functions(engine) {
        if func.to_ascii_lowercase().starts_with(prefix_lower)
            && seen.insert(format!("fn:{}", func.to_ascii_lowercase()))
        {
            items.push(SqlCompletion {
                label: func.to_string(),
                insert_text: func.to_string(),
                kind: CompletionKind::Function,
                detail: desc.to_string(),
                documentation: None,
                sort_priority: 3,
            });
        }
    }
}

fn push_scope_columns(
    items: &mut Vec<SqlCompletion>,
    seen: &mut HashSet<String>,
    scope: &QueryScope<'_>,
    schemas: &[SchemaInfo],
    active_schema: Option<&str>,
    prefix_lower: &str,
    priority: u8,
) {
    if scope.bound_tables.is_empty() {
        // No FROM yet: only offer columns from the active schema once the user typed a prefix.
        if prefix_lower.is_empty() {
            return;
        }
        for schema in active_schemas_slice(schemas, active_schema) {
            for tbl in &schema.tables {
                for col in &tbl.columns {
                    if col.name.to_ascii_lowercase().starts_with(prefix_lower)
                        && seen.insert(format!("col:{}", col.name.to_ascii_lowercase()))
                    {
                        items.push(SqlCompletion {
                            label: col.name.clone(),
                            insert_text: col.name.clone(),
                            kind: CompletionKind::Column,
                            detail: format!("{} · {}", tbl.name, format_column_detail(tbl, col)),
                            documentation: Some(column_hover_markdown(tbl, col)),
                            sort_priority: priority + 1,
                        });
                    }
                }
            }
        }
        return;
    }

    let multi = scope.bound_tables.len() > 1;
    for bound in &scope.bound_tables {
        for col in &bound.table.columns {
            let label = if multi {
                format!("{}.{}", bound.alias, col.name)
            } else {
                col.name.clone()
            };
            if (matches_prefix(&col.name, prefix_lower) || matches_prefix(&label, prefix_lower))
                && seen.insert(format!("col:{}", label.to_ascii_lowercase()))
            {
                items.push(SqlCompletion {
                    label: label.clone(),
                    insert_text: label,
                    kind: CompletionKind::Column,
                    detail: format_column_detail(bound.table, col),
                    documentation: Some(column_hover_markdown(bound.table, col)),
                    sort_priority: priority,
                });
            }
        }
    }
    for (cte_name, cols) in &scope.cte_columns {
        for col_name in cols {
            if matches_prefix(col_name, prefix_lower)
                && seen.insert(format!("col:{}", col_name.to_ascii_lowercase()))
            {
                items.push(SqlCompletion {
                    label: col_name.clone(),
                    insert_text: col_name.clone(),
                    kind: CompletionKind::Column,
                    detail: format!("CTE · {cte_name}"),
                    documentation: None,
                    sort_priority: priority,
                });
            }
        }
    }
}

fn push_tables(
    items: &mut Vec<SqlCompletion>,
    seen: &mut HashSet<String>,
    scope: &QueryScope<'_>,
    schemas: &[SchemaInfo],
    active_schema: Option<&str>,
    prefix_lower: &str,
) {
    for cte in &scope.ctes {
        if matches_prefix(cte, prefix_lower) && seen.insert(cte.to_lowercase()) {
            items.push(SqlCompletion {
                label: cte.clone(),
                insert_text: cte.clone(),
                kind: CompletionKind::Cte,
                detail: "CTE".to_string(),
                documentation: None,
                sort_priority: 1,
            });
        }
    }
    for schema in active_schemas_slice(schemas, active_schema) {
        for tbl in &schema.tables {
            if matches_prefix(&tbl.name, prefix_lower)
                && seen.insert(tbl.qualified_name().to_lowercase())
            {
                let rows_hint = tbl
                    .row_estimate
                    .map(|n| format!(" · ~{n} rows"))
                    .unwrap_or_default();
                items.push(SqlCompletion {
                    label: tbl.name.clone(),
                    insert_text: tbl.name.clone(),
                    kind: if tbl.kind == opengrip_core::TableKind::Table {
                        CompletionKind::Table
                    } else {
                        CompletionKind::View
                    },
                    detail: format!("{}{rows_hint}", tbl.kind.badge()),
                    documentation: Some(table_hover_markdown(tbl)),
                    sort_priority: 1,
                });
            }
        }
    }
    if schemas.len() > 1 {
        for schema in schemas {
            if matches_prefix(&schema.name, prefix_lower)
                && seen.insert(format!("schema:{}", schema.name.to_lowercase()))
            {
                items.push(SqlCompletion {
                    label: schema.name.clone(),
                    insert_text: schema.name.clone(),
                    kind: CompletionKind::Schema,
                    detail: format!("schema · {} objects", schema.tables.len()),
                    documentation: None,
                    sort_priority: 2,
                });
            }
        }
    }
}

fn push_fk_join_conditions(
    items: &mut Vec<SqlCompletion>,
    seen: &mut HashSet<String>,
    scope: &QueryScope<'_>,
    prefix_lower: &str,
    after_on: bool,
) {
    let Some(newest) = scope.bound_tables.last() else {
        return;
    };
    for other in &scope.bound_tables[..scope.bound_tables.len() - 1] {
        for (expr, desc) in fk_join_expressions(newest, other) {
            let insert = if after_on {
                expr.clone()
            } else {
                format!("ON {expr}")
            };
            if matches_prefix(&insert, prefix_lower) && seen.insert(insert.clone()) {
                items.push(SqlCompletion {
                    label: insert.clone(),
                    insert_text: insert,
                    kind: CompletionKind::JoinSnippet,
                    detail: desc,
                    documentation: None,
                    sort_priority: 0,
                });
            }
        }
    }
}

enum InsertContext<'a> {
    AfterInto,
    AfterTable(&'a TableInfo),
    InColumnList {
        table: &'a TableInfo,
        used_cols: HashSet<String>,
    },
}

fn detect_insert_context<'a>(
    toks_before: &[Tok<'_>],
    schemas: &'a [SchemaInfo],
    active_schema: Option<&str>,
) -> Option<InsertContext<'a>> {
    // Scan backwards from the end of tokens before cursor to find the most recent INSERT
    // within the current statement (stopping at ';').
    let stmt_start = toks_before
        .iter()
        .rposition(|t| t.text == ";")
        .map(|pos| pos + 1)
        .unwrap_or(0);
    let toks = &toks_before[stmt_start..];
    if toks.is_empty() {
        return None;
    }

    let insert_idx = toks
        .iter()
        .position(|t| t.text.eq_ignore_ascii_case("INSERT"))?;
    let into_idx = toks[insert_idx + 1..]
        .iter()
        .position(|t| t.text.eq_ignore_ascii_case("INTO"))
        .map(|rel| insert_idx + 1 + rel)?;

    let after_into = &toks[into_idx + 1..];
    if after_into.is_empty() {
        return Some(InsertContext::AfterInto);
    }

    // Parse optional schema.table right after INTO
    let (schema_hint, table_name, next_idx) = if after_into.len() >= 3 && after_into[1].text == "."
    {
        (
            Some(unquote(after_into[0].text)),
            unquote(after_into[2].text),
            3usize,
        )
    } else {
        (None, unquote(after_into[0].text), 1usize)
    };

    let table = find_table_in_schema(schemas, active_schema, schema_hint, table_name)?;
    let rest = &after_into[next_idx..];

    if rest.is_empty() {
        return Some(InsertContext::AfterTable(table));
    }

    if rest[0].text == "(" {
        // Check if closing ')' has not occurred yet
        let mut depth = 0i32;
        let mut used_cols = HashSet::new();
        for tok in rest {
            if tok.text == "(" {
                depth += 1;
            } else if tok.text == ")" {
                depth -= 1;
                if depth <= 0 {
                    return None;
                }
            } else if depth == 1 && tok.text != "," {
                used_cols.insert(unquote(tok.text).to_ascii_lowercase());
            }
        }
        if depth == 1 {
            return Some(InsertContext::InColumnList { table, used_cols });
        }
    }

    None
}

fn join_col_names(columns: &[opengrip_core::ColumnInfo]) -> String {
    columns
        .iter()
        .map(|c| c.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn placeholder_for_column(col: &opengrip_core::ColumnInfo) -> &'static str {
    let dt = col.data_type.to_ascii_uppercase();
    if dt.contains("BOOL") {
        "false"
    } else if dt.contains("INT")
        || dt.contains("SERIAL")
        || dt.contains("NUM")
        || dt.contains("DEC")
        || dt.contains("FLOAT")
        || dt.contains("DOUBLE")
        || dt.contains("REAL")
    {
        "0"
    } else if dt.contains("CHAR")
        || dt.contains("TEXT")
        || dt.contains("STR")
        || dt.contains("CLOB")
        || dt.contains("UUID")
        || dt.contains("DATE")
        || dt.contains("TIME")
    {
        "''"
    } else if col.nullable {
        "NULL"
    } else {
        "''"
    }
}

fn join_col_placeholders(columns: &[opengrip_core::ColumnInfo]) -> String {
    columns
        .iter()
        .map(placeholder_for_column)
        .collect::<Vec<_>>()
        .join(", ")
}

fn build_insert_table_snippet(tbl: &TableInfo) -> SqlCompletion {
    let cols_csv = join_col_names(&tbl.columns);
    let vals_csv = join_col_placeholders(&tbl.columns);
    SqlCompletion {
        label: format!("{} ({cols_csv}) VALUES (...)", tbl.name),
        insert_text: format!("{} ({cols_csv}) VALUES ({vals_csv})", tbl.name),
        kind: CompletionKind::InsertSnippet,
        detail: format!("INSERT snippet ({} fields)", tbl.columns.len()),
        documentation: Some(table_hover_markdown(tbl)),
        sort_priority: 0,
    }
}

fn fk_join_expressions(a: &BoundTable<'_>, b: &BoundTable<'_>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for fk in &a.table.foreign_keys {
        if fk.target_table.eq_ignore_ascii_case(&b.table.name) {
            out.push((
                format!(
                    "{}.{} = {}.{}",
                    a.alias, fk.column, b.alias, fk.target_column
                ),
                format!(
                    "FK: {}.{} → {}.{}",
                    a.table.name, fk.column, b.table.name, fk.target_column
                ),
            ));
        }
    }
    for fk in &b.table.foreign_keys {
        if fk.target_table.eq_ignore_ascii_case(&a.table.name) {
            out.push((
                format!(
                    "{}.{} = {}.{}",
                    a.alias, fk.target_column, b.alias, fk.column
                ),
                format!(
                    "FK: {}.{} → {}.{}",
                    b.table.name, fk.column, a.table.name, fk.target_column
                ),
            ));
        }
    }
    out
}

fn matches_prefix(candidate: &str, prefix_lower: &str) -> bool {
    if prefix_lower.is_empty() {
        return true;
    }
    let lower = candidate.to_ascii_lowercase();
    lower.starts_with(prefix_lower) || lower.contains(prefix_lower)
}

/// Produce rich Markdown hover documentation for a table, alias, or column under `cursor_byte`.
pub fn hover_sql(sql: &str, cursor_byte: usize, schemas: &[SchemaInfo]) -> Option<SqlHover> {
    hover_sql_with_extensions(sql, cursor_byte, schemas, &ExtraDialectSymbols::default())
}

/// Produce rich Markdown hover documentation for a table, alias, column, or
/// user-plugin dialect symbol under `cursor_byte`.
pub fn hover_sql_with_extensions(
    sql: &str,
    cursor_byte: usize,
    schemas: &[SchemaInfo],
    extra: &ExtraDialectSymbols,
) -> Option<SqlHover> {
    hover_sql_in_schema(sql, cursor_byte, schemas, None, extra)
}

/// Produce rich Markdown hover documentation scoped to `active_schema` (if set)
/// within the current database's loaded `schemas`.
pub fn hover_sql_in_schema(
    sql: &str,
    cursor_byte: usize,
    schemas: &[SchemaInfo],
    active_schema: Option<&str>,
    extra: &ExtraDialectSymbols,
) -> Option<SqlHover> {
    if sql.is_empty() || (schemas.is_empty() && extra.is_empty()) {
        return None;
    }
    let clamped = floor_char_boundary(sql, cursor_byte);
    let bytes = sql.as_bytes();

    // Find word around cursor
    let mut start = clamped;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    let mut end = clamped;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    if start == end {
        return None;
    }

    let word = &sql[start..end];
    let active_stmt = statement_at_offset_for(sql, clamped, EngineKind::Postgres);
    let scope = extract_scope(active_stmt, schemas, active_schema);

    // Check if preceded by `qualifier.`
    if start > 0 && bytes[start - 1] == b'.' {
        let mut q_start = start - 1;
        while q_start > 0
            && (bytes[q_start - 1].is_ascii_alphanumeric() || bytes[q_start - 1] == b'_')
        {
            q_start -= 1;
        }
        let qualifier = &sql[q_start..start - 1];
        if let Some(bound) = scope
            .bound_tables
            .iter()
            .find(|b| b.alias.eq_ignore_ascii_case(qualifier))
            && let Some(col) = bound
                .table
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(word))
        {
            return Some(SqlHover {
                markdown: column_hover_markdown(bound.table, col),
            });
        }
        if let Some(tbl) = find_table_in_schema(schemas, active_schema, Some(qualifier), word) {
            return Some(SqlHover {
                markdown: table_hover_markdown(tbl),
            });
        }
    }

    // Alias hover
    if let Some(bound) = scope
        .bound_tables
        .iter()
        .find(|b| b.alias.eq_ignore_ascii_case(word))
    {
        return Some(SqlHover {
            markdown: table_hover_markdown(bound.table),
        });
    }

    // Direct table hover
    if let Some(tbl) = find_table_in_schema(schemas, active_schema, None, word) {
        return Some(SqlHover {
            markdown: table_hover_markdown(tbl),
        });
    }

    // In-scope unqualified column hover
    for bound in &scope.bound_tables {
        if let Some(col) = bound
            .table
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(word))
        {
            return Some(SqlHover {
                markdown: column_hover_markdown(bound.table, col),
            });
        }
    }

    // Plugin function / keyword hover fallback
    if !extra.is_empty() {
        for (func, doc) in &extra.functions {
            let trimmed = func.trim();
            let base_name = trimmed.split('(').next().unwrap_or(trimmed).trim();
            if !base_name.is_empty() && base_name.eq_ignore_ascii_case(word) {
                let markdown = if doc.trim().is_empty() {
                    format!("**Plugin Function** `{trimmed}`")
                } else {
                    format!("**Plugin Function** `{trimmed}`\n\n{}", doc.trim())
                };
                return Some(SqlHover { markdown });
            }
        }
        for kw in &extra.keywords {
            let trimmed = kw.trim();
            if !trimmed.is_empty() && trimmed.eq_ignore_ascii_case(word) {
                return Some(SqlHover {
                    markdown: format!("**Plugin Keyword** `{trimmed}`"),
                });
            }
        }
    }

    None
}

fn table_hover_markdown(tbl: &TableInfo) -> String {
    let mut out = format!("**{}** `{}`", tbl.qualified_name(), tbl.kind.badge());
    if let Some(n) = tbl.row_estimate {
        out.push_str(&format!(" · ~{n} rows"));
    }
    out.push_str("\n\n");
    if let Some(c) = tbl.comment.as_deref().filter(|c| !c.trim().is_empty()) {
        out.push_str(&format!("_{c}_\n\n"));
    }
    for col in tbl.columns.iter().take(12) {
        let mut tags = Vec::new();
        if col.is_primary_key {
            tags.push("PK".to_string());
        }
        if let Some(fk) = tbl.foreign_key_for_column(&col.name) {
            tags.push(format!("FK → {}.{}", fk.target_table, fk.target_column));
        }
        if !col.nullable {
            tags.push("NOT NULL".to_string());
        }
        let suffix = if tags.is_empty() {
            String::new()
        } else {
            format!(" *({})*", tags.join(", "))
        };
        out.push_str(&format!(
            "- `{}` `{}`{suffix}\n",
            col.name,
            col.data_type.to_lowercase()
        ));
    }
    if tbl.columns.len() > 12 {
        out.push_str(&format!("\n*…and {} more columns*", tbl.columns.len() - 12));
    }
    out
}

fn column_hover_markdown(tbl: &TableInfo, col: &opengrip_core::ColumnInfo) -> String {
    let mut out = format!(
        "**{}.{}** `{}`\n\n",
        tbl.qualified_name(),
        col.name,
        col.data_type.to_lowercase()
    );
    let mut attrs = Vec::new();
    if col.is_primary_key {
        attrs.push("PRIMARY KEY".to_string());
    }
    attrs.push(if col.nullable {
        "NULLABLE".to_string()
    } else {
        "NOT NULL".to_string()
    });
    if let Some(def) = &col.default_value {
        attrs.push(format!("DEFAULT `{def}`"));
    }
    out.push_str(&attrs.join(" · "));

    if let Some(c) = col.comment.as_deref().filter(|c| !c.trim().is_empty()) {
        out.push_str(&format!("\n\n_{c}_"));
    }
    if let Some(fk) = tbl.foreign_key_for_column(&col.name) {
        out.push_str(&format!(
            "\n\nForeign Key: `{}.{}` → `{}.{}`",
            tbl.name, fk.column, fk.target_table, fk.target_column
        ));
    }
    let idxs = tbl.indexes_for_column(&col.name);
    if !idxs.is_empty() {
        let names: Vec<String> = idxs
            .iter()
            .map(|ix| {
                if ix.is_unique {
                    format!("`{}` (unique)", ix.name)
                } else {
                    format!("`{}`", ix.name)
                }
            })
            .collect();
        out.push_str(&format!("\n\nIndexes: {}", names.join(", ")));
    }
    out
}

/// Produce inline SQL diagnostics (syntax errors, safety warnings, and unknown table/column errors).
pub fn diagnose_sql(sql: &str, engine: EngineKind, schemas: &[SchemaInfo]) -> Vec<SqlDiagnostic> {
    diagnose_sql_in_schema(sql, engine, schemas, None)
}

fn is_system_catalog_ref(lower: &str) -> bool {
    lower.starts_with("pg_")
        || lower.starts_with("information_schema.")
        || lower.starts_with("sqlite_")
        || lower.starts_with("sys.")
        || lower.starts_with("mysql.")
        || lower.starts_with("performance_schema.")
}

fn is_sql_constant_or_pseudo_col(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "TRUE"
            | "FALSE"
            | "NULL"
            | "CURRENT_TIMESTAMP"
            | "CURRENT_DATE"
            | "CURRENT_TIME"
            | "LOCALTIME"
            | "LOCALTIMESTAMP"
            | "CURRENT_USER"
            | "SESSION_USER"
            | "SYSTEM_USER"
            | "USER"
            | "ROWID"
            | "ROWNUM"
            | "CTID"
            | "OID"
            | "EXCLUDED"
            | "NEW"
            | "OLD"
            | "DEFAULT"
    )
}

fn table_has_column(tbl: &TableInfo, col_name: &str) -> bool {
    tbl.columns
        .iter()
        .any(|c| c.name.eq_ignore_ascii_case(col_name))
}

fn find_ident_span(
    trimmed: &str,
    target: &str,
    used_spans: &mut HashSet<(usize, usize)>,
) -> (usize, usize) {
    let toks = tokenize_sql(trimmed);
    let mut skip_next_table = false;
    for tok in toks {
        let up = tok.text.to_ascii_uppercase();
        if matches!(up.as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO") {
            skip_next_table = true;
            continue;
        }
        if skip_next_table {
            if tok.text == "." {
                continue;
            }
            skip_next_table = false;
            continue;
        }
        if unquote(tok.text).eq_ignore_ascii_case(target) && used_spans.insert((tok.start, tok.end))
        {
            return (tok.start, tok.end);
        }
    }
    (0, target.len().min(trimmed.len()))
}

struct ColumnCheckCtx<'a> {
    bound_tables: &'a [BoundTable<'a>],
    schemas: &'a [SchemaInfo],
    select_aliases: HashSet<String>,
    allow_aliases: bool,
    issues: Vec<(String, String)>, // (highlight_token, message)
}

impl<'a> ColumnCheckCtx<'a> {
    fn check_ident(&mut self, name: &str) {
        if name.is_empty() || is_sql_constant_or_pseudo_col(name) {
            return;
        }
        if self.allow_aliases && self.select_aliases.contains(&name.to_ascii_lowercase()) {
            return;
        }
        if self
            .bound_tables
            .iter()
            .any(|b| table_has_column(b.table, name))
        {
            return;
        }
        let msg = if self.bound_tables.len() == 1 {
            format!(
                "Column '{name}' does not exist in table '{}'",
                self.bound_tables[0].table.qualified_name()
            )
        } else {
            format!("Column '{name}' does not exist in referenced tables")
        };
        self.issues.push((name.to_string(), msg));
    }

    fn check_compound(&mut self, idents: &[sqlparser::ast::Ident]) {
        if idents.len() < 2 {
            if let Some(first) = idents.first() {
                self.check_ident(&first.value);
            }
            return;
        }
        let qual = &idents[idents.len() - 2].value;
        let col = &idents[idents.len() - 1].value;
        if is_sql_constant_or_pseudo_col(qual) {
            return;
        }
        // Check if schema.table.col (3+ parts)
        if idents.len() >= 3 {
            let schema_q = &idents[idents.len() - 3].value;
            if let Some(bound) = self.bound_tables.iter().find(|b| {
                b.table.schema.eq_ignore_ascii_case(schema_q)
                    && (b.table.name.eq_ignore_ascii_case(qual)
                        || b.alias.eq_ignore_ascii_case(qual))
            }) {
                if !table_has_column(bound.table, col) {
                    self.issues.push((
                        col.to_string(),
                        format!(
                            "Column '{col}' does not exist in table '{}'",
                            bound.table.qualified_name()
                        ),
                    ));
                }
                return;
            }
        }
        // Match against bound table alias or name
        if let Some(bound) = self
            .bound_tables
            .iter()
            .find(|b| b.alias.eq_ignore_ascii_case(qual) || b.table.name.eq_ignore_ascii_case(qual))
        {
            if !table_has_column(bound.table, col) {
                self.issues.push((
                    col.to_string(),
                    format!(
                        "Column '{col}' does not exist in table '{}'",
                        bound.table.qualified_name()
                    ),
                ));
            }
            return;
        }
        // Skip JSON/composite field access (e.g. `payload.key`) where `qual` is actually a column name
        if self
            .bound_tables
            .iter()
            .any(|b| table_has_column(b.table, qual))
        {
            return;
        }
        // Skip explicit schema name prefix
        if self
            .schemas
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(qual))
        {
            return;
        }
        self.issues.push((
            qual.to_string(),
            format!("Table or alias '{qual}' does not exist in FROM clause"),
        ));
    }

    fn check_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Identifier(ident) => self.check_ident(&ident.value),
            Expr::CompoundIdentifier(idents) => self.check_compound(idents),
            Expr::BinaryOp { left, right, .. } => {
                self.check_expr(left);
                self.check_expr(right);
            }
            Expr::UnaryOp { expr, .. }
            | Expr::Nested(expr)
            | Expr::IsNull(expr)
            | Expr::IsNotNull(expr)
            | Expr::IsTrue(expr)
            | Expr::IsNotTrue(expr)
            | Expr::IsFalse(expr)
            | Expr::IsNotFalse(expr)
            | Expr::IsUnknown(expr)
            | Expr::IsNotUnknown(expr)
            | Expr::Cast { expr, .. }
            | Expr::Extract { expr, .. }
            | Expr::Ceil { expr, .. }
            | Expr::Floor { expr, .. }
            | Expr::Collate { expr, .. } => {
                self.check_expr(expr);
            }
            Expr::Between {
                expr, low, high, ..
            } => {
                self.check_expr(expr);
                self.check_expr(low);
                self.check_expr(high);
            }
            Expr::InList { expr, list, .. } => {
                self.check_expr(expr);
                for item in list {
                    self.check_expr(item);
                }
            }
            Expr::Like { expr, pattern, .. } | Expr::ILike { expr, pattern, .. } => {
                self.check_expr(expr);
                self.check_expr(pattern);
            }
            Expr::Case {
                operand,
                conditions,
                else_result,
                ..
            } => {
                if let Some(op) = operand {
                    self.check_expr(op);
                }
                for cw in conditions {
                    self.check_expr(&cw.condition);
                    self.check_expr(&cw.result);
                }
                if let Some(el) = else_result {
                    self.check_expr(el);
                }
            }
            Expr::Function(func) => {
                if let FunctionArguments::List(arg_list) = &func.args {
                    for arg in &arg_list.args {
                        match arg {
                            FunctionArg::Unnamed(FunctionArgExpr::Expr(e))
                            | FunctionArg::Named {
                                arg: FunctionArgExpr::Expr(e),
                                ..
                            }
                            | FunctionArg::ExprNamed {
                                arg: FunctionArgExpr::Expr(e),
                                ..
                            } => self.check_expr(e),
                            _ => {}
                        }
                    }
                }
                if let Some(filter) = &func.filter {
                    self.check_expr(filter);
                }
                if let Some(WindowType::WindowSpec(WindowSpec {
                    partition_by,
                    order_by,
                    ..
                })) = &func.over
                {
                    for e in partition_by {
                        self.check_expr(e);
                    }
                    for ob in order_by {
                        self.check_expr(&ob.expr);
                    }
                }
            }
            Expr::Substring {
                expr,
                substring_from,
                substring_for,
                ..
            } => {
                self.check_expr(expr);
                if let Some(f) = substring_from {
                    self.check_expr(f);
                }
                if let Some(t) = substring_for {
                    self.check_expr(t);
                }
            }
            Expr::Trim {
                expr,
                trim_what,
                trim_characters,
                ..
            } => {
                self.check_expr(expr);
                if let Some(w) = trim_what {
                    self.check_expr(w);
                }
                if let Some(chars) = trim_characters {
                    for c in chars {
                        self.check_expr(c);
                    }
                }
            }
            Expr::Position { expr, r#in } => {
                self.check_expr(expr);
                self.check_expr(r#in);
            }
            Expr::AnyOp { left, right, .. } | Expr::AllOp { left, right, .. } => {
                self.check_expr(left);
                self.check_expr(right);
            }
            Expr::Tuple(exprs) | Expr::Array(sqlparser::ast::Array { elem: exprs, .. }) => {
                for e in exprs {
                    self.check_expr(e);
                }
            }
            Expr::JsonAccess { value, .. } => {
                self.check_expr(value);
            }
            // Skip nested subqueries / literals / wildcards so outer scope doesn't false-positive.
            _ => {}
        }
    }
}

fn validate_statement_columns(
    stmt: &Statement,
    scope: &QueryScope<'_>,
    schemas: &[SchemaInfo],
) -> Vec<(String, String)> {
    if scope.has_unresolvable_source
        || scope.bound_tables.is_empty()
        || scope
            .bound_tables
            .iter()
            .any(|b| b.table.columns.is_empty())
    {
        return Vec::new();
    }

    let mut ctx = ColumnCheckCtx {
        bound_tables: &scope.bound_tables,
        schemas,
        select_aliases: HashSet::new(),
        allow_aliases: false,
        issues: Vec::new(),
    };

    match stmt {
        Statement::Query(query) => {
            if query.with.is_some() {
                return Vec::new();
            }
            if let SetExpr::Select(select) = query.body.as_ref() {
                // Skip if any FROM item is a subquery/derived table
                if select.from.iter().any(|twj| {
                    !matches!(twj.relation, TableFactor::Table { .. })
                        || twj
                            .joins
                            .iter()
                            .any(|j| !matches!(j.relation, TableFactor::Table { .. }))
                }) {
                    return Vec::new();
                }

                for item in &select.projection {
                    match item {
                        SelectItem::UnnamedExpr(e) => ctx.check_expr(e),
                        SelectItem::ExprWithAlias { expr, alias } => {
                            ctx.check_expr(expr);
                            ctx.select_aliases.insert(alias.value.to_ascii_lowercase());
                        }
                        SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _) => {}
                    }
                }
                for twj in &select.from {
                    for join in &twj.joins {
                        match &join.join_operator {
                            sqlparser::ast::JoinOperator::Join(jc)
                            | sqlparser::ast::JoinOperator::Inner(jc)
                            | sqlparser::ast::JoinOperator::Left(jc)
                            | sqlparser::ast::JoinOperator::LeftOuter(jc)
                            | sqlparser::ast::JoinOperator::Right(jc)
                            | sqlparser::ast::JoinOperator::RightOuter(jc)
                            | sqlparser::ast::JoinOperator::FullOuter(jc)
                            | sqlparser::ast::JoinOperator::Semi(jc)
                            | sqlparser::ast::JoinOperator::LeftSemi(jc)
                            | sqlparser::ast::JoinOperator::RightSemi(jc)
                            | sqlparser::ast::JoinOperator::Anti(jc)
                            | sqlparser::ast::JoinOperator::LeftAnti(jc)
                            | sqlparser::ast::JoinOperator::RightAnti(jc) => {
                                if let sqlparser::ast::JoinConstraint::On(e) = jc {
                                    ctx.check_expr(e);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(sel) = &select.selection {
                    ctx.check_expr(sel);
                }
                ctx.allow_aliases = true;
                if let GroupByExpr::Expressions(exprs, _) = &select.group_by {
                    for e in exprs {
                        ctx.check_expr(e);
                    }
                }
                if let Some(having) = &select.having {
                    ctx.check_expr(having);
                }
                if let Some(order_by) = &query.order_by
                    && let sqlparser::ast::OrderByKind::Expressions(exprs) = &order_by.kind
                {
                    for ob in exprs {
                        ctx.check_expr(&ob.expr);
                    }
                }
            } else if matches!(query.body.as_ref(), SetExpr::SetOperation { .. }) {
                return Vec::new();
            }
        }
        Statement::Update {
            assignments,
            selection,
            ..
        } => {
            for assign in assignments {
                match &assign.target {
                    AssignmentTarget::ColumnName(obj_name) => {
                        let idents: Vec<sqlparser::ast::Ident> = obj_name
                            .0
                            .iter()
                            .filter_map(|p| p.as_ident().cloned())
                            .collect();
                        ctx.check_compound(&idents);
                    }
                    AssignmentTarget::Tuple(objs) => {
                        for obj_name in objs {
                            let idents: Vec<sqlparser::ast::Ident> = obj_name
                                .0
                                .iter()
                                .filter_map(|p| p.as_ident().cloned())
                                .collect();
                            ctx.check_compound(&idents);
                        }
                    }
                }
                ctx.check_expr(&assign.value);
            }
            if let Some(sel) = selection {
                ctx.check_expr(sel);
            }
        }
        Statement::Delete(del) => {
            if let Some(sel) = &del.selection {
                ctx.check_expr(sel);
            }
        }
        Statement::Insert(ins) => {
            for col in &ins.columns {
                ctx.check_ident(&col.value);
            }
            if let Some(source) = &ins.source {
                if let SetExpr::Values(vals) = source.body.as_ref() {
                    for row in &vals.rows {
                        for expr in row {
                            ctx.check_expr(expr);
                        }
                    }
                }
                let _: &Query = source;
            }
        }
        _ => {}
    }

    ctx.issues
}

/// Produce inline SQL diagnostics scoped to `active_schema` (if set) within
/// the current database's loaded `schemas`. Missing tables and missing columns
/// are reported as `DiagSeverity::Error`.
pub fn diagnose_sql_in_schema(
    sql: &str,
    engine: EngineKind,
    schemas: &[SchemaInfo],
    active_schema: Option<&str>,
) -> Vec<SqlDiagnostic> {
    let mut diags = Vec::new();
    let dialect = dialect_for(engine);
    let ranges = statement_ranges_for(sql, engine);
    let normalized_active = active_schema.map(str::trim).filter(|s| !s.is_empty());

    for range in ranges {
        let stmt_slice = &sql[range.clone()];
        let trimmed = stmt_slice.trim();
        if trimmed.is_empty() {
            continue;
        }
        let leading_ws = stmt_slice.len() - stmt_slice.trim_start().len();
        let stmt_abs_start = range.start + leading_ws;

        // Non-SQL engines (Redis commands, MongoDB JSON/shell queries) are not SQL syntax.
        if matches!(engine, EngineKind::Redis | EngineKind::MongoDb) {
            continue;
        }

        // 1. Syntax check with sqlparser (skipping valid engine-specific procedural blocks
        //    such as PostgreSQL `DO $$ ... $$` that sqlparser-rs does not parse).
        let parsed_stmts = match Parser::parse_sql(dialect.as_ref(), trimmed) {
            Ok(stmts) => stmts,
            Err(err) => match check_dialect_procedural_statement(trimmed, engine) {
                ProceduralCheck::Valid => {
                    continue;
                }
                ProceduralCheck::SyntaxError(custom_msg) => {
                    let (base_line, base_col) = byte_to_line_col(sql, stmt_abs_start);
                    diags.push(SqlDiagnostic {
                        start_line: base_line,
                        start_col: base_col,
                        end_line: base_line,
                        end_col: base_col + 6,
                        severity: DiagSeverity::Error,
                        message: custom_msg,
                    });
                    continue;
                }
                ProceduralCheck::NotProcedural => {
                    let err_msg = err.to_string();
                    let (base_line, base_col) = byte_to_line_col(sql, stmt_abs_start);
                    let (err_line, err_col) = extract_parser_line_col(&err_msg)
                        .map(|(l, c)| {
                            if l == 0 {
                                (base_line, base_col + c)
                            } else {
                                (base_line + l, c)
                            }
                        })
                        .unwrap_or((base_line, base_col));

                    diags.push(SqlDiagnostic {
                        start_line: err_line,
                        start_col: err_col,
                        end_line: err_line,
                        end_col: err_col + 6,
                        severity: DiagSeverity::Error,
                        message: err_msg,
                    });
                    continue;
                }
            },
        };

        // 2. Safety warnings
        let analysis = analyze_sql(trimmed, engine);
        for warn in analysis.warnings {
            let (sl, sc) = byte_to_line_col(sql, stmt_abs_start);
            let (el, ec) = byte_to_line_col(sql, stmt_abs_start + trimmed.len().min(20));
            diags.push(SqlDiagnostic {
                start_line: sl,
                start_col: sc,
                end_line: el,
                end_col: ec.max(sc + 1),
                severity: DiagSeverity::Warning,
                message: warn.message(),
            });
        }

        // 3. Schema-scoped table and column existence checks (only when schemas are loaded)
        if !schemas.is_empty() {
            let scope = extract_scope(trimmed, schemas, normalized_active);
            let cte_set: HashSet<String> =
                scope.ctes.iter().map(|c| c.to_ascii_lowercase()).collect();
            for (raw_ref, rel_start, rel_end) in &scope.raw_table_refs {
                let lower = raw_ref.to_ascii_lowercase();
                if is_system_catalog_ref(&lower) {
                    continue;
                }
                let (schema_hint, table_name) = match raw_ref.split_once('.') {
                    Some((sh, tbl)) => (Some(sh), tbl),
                    None => (None, raw_ref.as_str()),
                };
                if schema_hint.is_none() && cte_set.contains(&table_name.to_ascii_lowercase()) {
                    continue;
                }
                if find_table_in_schema(schemas, normalized_active, schema_hint, table_name)
                    .is_some()
                {
                    continue;
                }

                let message = if let Some(sh) = schema_hint {
                    if !schemas.iter().any(|s| s.name.eq_ignore_ascii_case(sh)) {
                        format!("Schema '{sh}' does not exist in current database")
                    } else {
                        format!("Table or view '{table_name}' does not exist in schema '{sh}'")
                    }
                } else if let Some(active) = normalized_active {
                    if let Some(other) = schemas.iter().find(|s| {
                        s.tables
                            .iter()
                            .any(|t| t.name.eq_ignore_ascii_case(table_name))
                    }) {
                        format!(
                            "Table or view '{table_name}' does not exist in schema '{active}' (exists in '{}')",
                            other.name
                        )
                    } else {
                        format!("Table or view '{table_name}' does not exist in schema '{active}'")
                    }
                } else {
                    format!("Table or view '{raw_ref}' does not exist")
                };

                let (sl, sc) = byte_to_line_col(sql, stmt_abs_start + rel_start);
                let (el, ec) = byte_to_line_col(sql, stmt_abs_start + rel_end);
                diags.push(SqlDiagnostic {
                    start_line: sl,
                    start_col: sc,
                    end_line: el,
                    end_col: ec.max(sc + 1),
                    severity: DiagSeverity::Error,
                    message,
                });
            }

            // 4. Column / field existence check
            let mut used_spans = HashSet::new();
            for stmt in &parsed_stmts {
                for (tok_name, message) in validate_statement_columns(stmt, &scope, schemas) {
                    let (rel_start, rel_end) = find_ident_span(trimmed, &tok_name, &mut used_spans);
                    let (sl, sc) = byte_to_line_col(sql, stmt_abs_start + rel_start);
                    let (el, ec) = byte_to_line_col(sql, stmt_abs_start + rel_end);
                    diags.push(SqlDiagnostic {
                        start_line: sl,
                        start_col: sc,
                        end_line: el,
                        end_col: ec.max(sc + 1),
                        severity: DiagSeverity::Error,
                        message,
                    });
                }
            }
        }
    }

    diags
}

/// Context-aware autocomplete for Redis commands, live keys, and hash fields.
fn complete_redis(sql: &str, clamped: usize, schemas: &[SchemaInfo]) -> CompletionResult {
    const REDIS_COMMANDS: &[(&str, &str, &str)] = &[
        ("GET", "GET key", "Get the string value of a key"),
        (
            "SET",
            "SET key value [EX seconds]",
            "Set the string value of a key",
        ),
        (
            "MGET",
            "MGET key [key ...]",
            "Get the values of all given keys",
        ),
        (
            "MSET",
            "MSET key value [key value ...]",
            "Set multiple keys to multiple values",
        ),
        ("DEL", "DEL key [key ...]", "Delete one or more keys"),
        (
            "UNLINK",
            "UNLINK key [key ...]",
            "Delete keys asynchronously",
        ),
        (
            "EXISTS",
            "EXISTS key [key ...]",
            "Determine if a key exists",
        ),
        (
            "EXPIRE",
            "EXPIRE key seconds",
            "Set a key's time to live in seconds",
        ),
        (
            "PEXPIRE",
            "PEXPIRE key milliseconds",
            "Set a key's TTL in milliseconds",
        ),
        (
            "TTL",
            "TTL key",
            "Get the time to live for a key in seconds",
        ),
        (
            "PTTL",
            "PTTL key",
            "Get the time to live for a key in milliseconds",
        ),
        ("PERSIST", "PERSIST key", "Remove the expiration from a key"),
        ("TYPE", "TYPE key", "Determine the type stored at key"),
        ("RENAME", "RENAME key newkey", "Rename a key"),
        (
            "INCR",
            "INCR key",
            "Increment the integer value of a key by one",
        ),
        (
            "DECR",
            "DECR key",
            "Decrement the integer value of a key by one",
        ),
        (
            "INCRBY",
            "INCRBY key increment",
            "Increment the integer value of a key by the given amount",
        ),
        (
            "DECRBY",
            "DECRBY key decrement",
            "Decrement the integer value of a key by the given amount",
        ),
        ("APPEND", "APPEND key value", "Append a value to a key"),
        (
            "STRLEN",
            "STRLEN key",
            "Get the length of the value stored in a key",
        ),
        ("HGET", "HGET key field", "Get the value of a hash field"),
        (
            "HSET",
            "HSET key field value [field value ...]",
            "Set the value of a hash field",
        ),
        (
            "HMGET",
            "HMGET key field [field ...]",
            "Get values of multiple hash fields",
        ),
        (
            "HGETALL",
            "HGETALL key",
            "Get all the fields and values in a hash",
        ),
        (
            "HDEL",
            "HDEL key field [field ...]",
            "Delete one or more hash fields",
        ),
        (
            "HEXISTS",
            "HEXISTS key field",
            "Determine if a hash field exists",
        ),
        ("HKEYS", "HKEYS key", "Get all the fields in a hash"),
        ("HVALS", "HVALS key", "Get all the values in a hash"),
        ("HLEN", "HLEN key", "Get the number of fields in a hash"),
        (
            "HINCRBY",
            "HINCRBY key field increment",
            "Increment the integer value of a hash field",
        ),
        (
            "LPUSH",
            "LPUSH key element [element ...]",
            "Prepend one or multiple elements to a list",
        ),
        (
            "RPUSH",
            "RPUSH key element [element ...]",
            "Append one or multiple elements to a list",
        ),
        (
            "LPOP",
            "LPOP key [count]",
            "Remove and get the first elements in a list",
        ),
        (
            "RPOP",
            "RPOP key [count]",
            "Remove and get the last elements in a list",
        ),
        (
            "LRANGE",
            "LRANGE key start stop",
            "Get a range of elements from a list",
        ),
        ("LLEN", "LLEN key", "Get the length of a list"),
        (
            "LINDEX",
            "LINDEX key index",
            "Get an element from a list by its index",
        ),
        (
            "LSET",
            "LSET key index element",
            "Set the value of an element in a list by its index",
        ),
        (
            "SADD",
            "SADD key member [member ...]",
            "Add one or more members to a set",
        ),
        (
            "SREM",
            "SREM key member [member ...]",
            "Remove one or more members from a set",
        ),
        ("SMEMBERS", "SMEMBERS key", "Get all the members in a set"),
        (
            "SISMEMBER",
            "SISMEMBER key member",
            "Determine if a given value is a member of a set",
        ),
        ("SCARD", "SCARD key", "Get the number of members in a set"),
        ("SUNION", "SUNION key [key ...]", "Add multiple sets"),
        ("SINTER", "SINTER key [key ...]", "Intersect multiple sets"),
        ("SDIFF", "SDIFF key [key ...]", "Subtract multiple sets"),
        (
            "ZADD",
            "ZADD key score member [score member ...]",
            "Add members to a sorted set",
        ),
        (
            "ZREM",
            "ZREM key member [member ...]",
            "Remove members from a sorted set",
        ),
        (
            "ZRANGE",
            "ZRANGE key start stop [WITHSCORES]",
            "Return a range of members in a sorted set",
        ),
        (
            "ZREVRANGE",
            "ZREVRANGE key start stop [WITHSCORES]",
            "Return a range of members in reverse order",
        ),
        (
            "ZRANGEBYSCORE",
            "ZRANGEBYSCORE key min max",
            "Return members with scores between min and max",
        ),
        (
            "ZSCORE",
            "ZSCORE key member",
            "Get the score associated with a member in a sorted set",
        ),
        (
            "ZRANK",
            "ZRANK key member",
            "Determine the index of a member in a sorted set",
        ),
        (
            "ZCARD",
            "ZCARD key",
            "Get the number of members in a sorted set",
        ),
        (
            "ZINCRBY",
            "ZINCRBY key increment member",
            "Increment the score of a member in a sorted set",
        ),
        (
            "XADD",
            "XADD key * field value [...]",
            "Append a new entry to a stream",
        ),
        (
            "XRANGE",
            "XRANGE key start end [COUNT n]",
            "Return a range of elements in a stream",
        ),
        (
            "XLEN",
            "XLEN key",
            "Return the number of entries in a stream",
        ),
        (
            "KEYS",
            "KEYS pattern",
            "Find all keys matching the given pattern",
        ),
        (
            "SCAN",
            "SCAN cursor [MATCH pattern] [COUNT n]",
            "Incrementally iterate the keys space",
        ),
        (
            "DBSIZE",
            "DBSIZE",
            "Return the number of keys in the selected database",
        ),
        (
            "INFO",
            "INFO [section]",
            "Get information and statistics about the server",
        ),
        ("PING", "PING [message]", "Ping the server"),
        (
            "SELECT",
            "SELECT index",
            "Change the selected database for the current connection",
        ),
        (
            "CONFIG GET",
            "CONFIG GET parameter",
            "Get the value of a configuration parameter",
        ),
        (
            "CLIENT LIST",
            "CLIENT LIST",
            "Get the list of client connections",
        ),
        (
            "PUBLISH",
            "PUBLISH channel message",
            "Post a message to a channel",
        ),
        (
            "JSON.GET",
            "JSON.GET key [path]",
            "Return the value at path in JSON serialized form",
        ),
        (
            "JSON.SET",
            "JSON.SET key path value",
            "Set the JSON value at path in key",
        ),
        (
            "FT.SEARCH",
            "FT.SEARCH index query",
            "Search a RediSearch index",
        ),
    ];

    let before = &sql[..clamped];
    let line_start = before.rfind('\n').map(|p| p + 1).unwrap_or(0);
    let line = &before[line_start..];
    let word_start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() || *c == '"' || *c == '\'')
        .map(|(p, c)| p + c.len_utf8())
        .unwrap_or(line_start);
    let prefix = &before[word_start..];
    let prefix_lower = prefix.to_ascii_lowercase();

    let ends_with_ws = line.ends_with(char::is_whitespace);
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let arg_index = if ends_with_ws {
        tokens.len()
    } else {
        tokens.len().saturating_sub(1)
    };

    let mut items = Vec::new();
    let all_keys: Vec<&TableInfo> = schemas.iter().flat_map(|s| s.tables.iter()).collect();

    if arg_index == 0 {
        for &(cmd, sig, doc) in REDIS_COMMANDS {
            if prefix_lower.is_empty() || cmd.to_ascii_lowercase().starts_with(&prefix_lower) {
                items.push(SqlCompletion {
                    label: cmd.to_string(),
                    insert_text: cmd.to_string(),
                    kind: CompletionKind::Keyword,
                    detail: sig.to_string(),
                    documentation: Some(doc.to_string()),
                    sort_priority: 10,
                });
            }
        }
    } else if arg_index == 1 {
        // Key name completion from live Redis SCAN metadata
        for key in &all_keys {
            if prefix_lower.is_empty() || key.name.to_ascii_lowercase().contains(&prefix_lower) {
                let starts = key.name.to_ascii_lowercase().starts_with(&prefix_lower);
                items.push(SqlCompletion {
                    label: key.name.clone(),
                    insert_text: if key.name.contains(' ') {
                        format!("\"{}\"", key.name)
                    } else {
                        key.name.clone()
                    },
                    kind: CompletionKind::Table,
                    detail: key
                        .comment
                        .clone()
                        .unwrap_or_else(|| "Redis key".to_string()),
                    documentation: key
                        .row_estimate
                        .map(|n| format!("Schema: {} · {n} item(s)", key.schema)),
                    sort_priority: if starts { 5 } else { 15 },
                });
            }
        }
    } else if arg_index >= 2 {
        // Hash field completion for HGET/HSET/HDEL/HEXISTS/HINCRBY <key> <field>
        let cmd_upper = tokens[0].to_ascii_uppercase();
        if matches!(
            cmd_upper.as_str(),
            "HGET" | "HSET" | "HMGET" | "HDEL" | "HEXISTS" | "HINCRBY"
        ) {
            let key_arg = tokens[1].trim_matches(&['"', '\''][..]);
            if let Some(key_info) = all_keys.iter().find(|k| k.name == key_arg) {
                for col in &key_info.columns {
                    if prefix_lower.is_empty()
                        || col.name.to_ascii_lowercase().contains(&prefix_lower)
                    {
                        items.push(SqlCompletion {
                            label: col.name.clone(),
                            insert_text: col.name.clone(),
                            kind: CompletionKind::Column,
                            detail: format!("Hash field ({})", key_info.name),
                            documentation: None,
                            sort_priority: 5,
                        });
                    }
                }
            }
        }
    }

    items.sort_by(|a, b| {
        a.sort_priority
            .cmp(&b.sort_priority)
            .then_with(|| a.label.cmp(&b.label))
    });
    CompletionResult {
        replace_start: word_start,
        items,
    }
}

/// Context-aware autocomplete for MongoDB shell (`db.<collection>.<method>(...)`),
/// inferred BSON fields, and `$` query/update/aggregation operators.
fn complete_mongodb(sql: &str, clamped: usize, schemas: &[SchemaInfo]) -> CompletionResult {
    const MONGO_METHODS: &[(&str, &str, &str)] = &[
        ("find", "find({})", "Find documents matching a filter"),
        ("findOne", "findOne({})", "Find the first matching document"),
        ("aggregate", "aggregate([])", "Run an aggregation pipeline"),
        (
            "countDocuments",
            "countDocuments({})",
            "Count documents matching a filter",
        ),
        ("insertOne", "insertOne({})", "Insert a single document"),
        (
            "insertMany",
            "insertMany([{}])",
            "Insert multiple documents",
        ),
        (
            "updateOne",
            "updateOne({}, { \"$set\": {} })",
            "Update a single matching document",
        ),
        (
            "updateMany",
            "updateMany({}, { \"$set\": {} })",
            "Update all matching documents",
        ),
        (
            "deleteOne",
            "deleteOne({})",
            "Delete a single matching document",
        ),
        (
            "deleteMany",
            "deleteMany({})",
            "Delete all matching documents",
        ),
        (
            "distinct",
            "distinct(\"\")",
            "Return distinct values for a field",
        ),
        (
            "getIndexes",
            "getIndexes()",
            "List all indexes on the collection",
        ),
        ("drop", "drop()", "Drop the collection"),
    ];

    const MONGO_OPERATORS: &[(&str, &str)] = &[
        ("$eq", "Matches values equal to a specified value"),
        ("$ne", "Matches values not equal to a specified value"),
        ("$gt", "Matches values greater than a specified value"),
        (
            "$gte",
            "Matches values greater than or equal to a specified value",
        ),
        ("$lt", "Matches values less than a specified value"),
        (
            "$lte",
            "Matches values less than or equal to a specified value",
        ),
        ("$in", "Matches any of the values specified in an array"),
        ("$nin", "Matches none of the values specified in an array"),
        ("$and", "Joins query clauses with a logical AND"),
        ("$or", "Joins query clauses with a logical OR"),
        ("$nor", "Joins query clauses with a logical NOR"),
        ("$not", "Inverts the effect of a query expression"),
        ("$exists", "Matches documents that have the specified field"),
        (
            "$type",
            "Selects documents if a field is of the specified BSON type",
        ),
        (
            "$regex",
            "Selects documents where values match a regular expression",
        ),
        (
            "$elemMatch",
            "Matches array elements matching all conditions",
        ),
        (
            "$size",
            "Selects documents if the array field is a specified size",
        ),
        ("$all", "Matches arrays that contain all elements specified"),
        (
            "$set",
            "Replaces the value of a field with the specified value",
        ),
        ("$unset", "Deletes a particular field"),
        (
            "$inc",
            "Increments the value of the field by the specified amount",
        ),
        ("$push", "Appends a specified value to an array"),
        (
            "$pull",
            "Removes array elements matching a specified condition",
        ),
        (
            "$addToSet",
            "Adds elements to an array only if not already present",
        ),
        ("$match", "Aggregation stage: filters documents"),
        (
            "$group",
            "Aggregation stage: groups documents by an expression",
        ),
        ("$project", "Aggregation stage: reshapes each document"),
        ("$sort", "Aggregation stage: reorders documents"),
        ("$limit", "Aggregation stage: limits output documents"),
        ("$skip", "Aggregation stage: skips the first N documents"),
        ("$unwind", "Aggregation stage: deconstructs an array field"),
        ("$lookup", "Aggregation stage: performs a left outer join"),
        ("$count", "Aggregation stage: counts documents"),
        (
            "$addFields",
            "Aggregation stage: adds new fields to documents",
        ),
        ("$sum", "Accumulator: calculates the sum of numeric values"),
        (
            "$avg",
            "Accumulator: calculates the average of numeric values",
        ),
        ("$min", "Accumulator: returns the minimum value"),
        ("$max", "Accumulator: returns the maximum value"),
    ];

    let before = &sql[..clamped];
    let word_start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '$'))
        .map(|(p, c)| p + c.len_utf8())
        .unwrap_or(0);
    let prefix = &before[word_start..];
    let prefix_lower = prefix.to_ascii_lowercase();
    let all_colls: Vec<&TableInfo> = schemas.iter().flat_map(|s| s.tables.iter()).collect();
    let mut items = Vec::new();

    // 1. `$` operator completion anywhere in a MongoDB query or pipeline
    if prefix.starts_with('$') {
        for &(op, doc) in MONGO_OPERATORS {
            if op.to_ascii_lowercase().starts_with(&prefix_lower) {
                items.push(SqlCompletion {
                    label: op.to_string(),
                    insert_text: op.to_string(),
                    kind: CompletionKind::Keyword,
                    detail: "MongoDB operator".to_string(),
                    documentation: Some(doc.to_string()),
                    sort_priority: 5,
                });
            }
        }
        return CompletionResult {
            replace_start: word_start,
            items,
        };
    }

    // 2. Right after a dot: `db.` -> collections; `db.<coll>.` -> methods
    if word_start > 0 && before.as_bytes()[word_start - 1] == b'.' {
        let chain = &before[..word_start - 1];
        let chain_tail = chain
            .rsplit(|c: char| c.is_whitespace() || c == ';')
            .next()
            .unwrap_or(chain);

        if chain_tail.eq_ignore_ascii_case("db") {
            for coll in &all_colls {
                if prefix_lower.is_empty() || coll.name.to_ascii_lowercase().contains(&prefix_lower)
                {
                    let detail = match coll.row_estimate {
                        Some(n) => format!("Collection · {n} docs · {} fields", coll.columns.len()),
                        None => format!("Collection · {} fields", coll.columns.len()),
                    };
                    items.push(SqlCompletion {
                        label: coll.name.clone(),
                        insert_text: coll.name.clone(),
                        kind: CompletionKind::Table,
                        detail,
                        documentation: None,
                        sort_priority: 5,
                    });
                }
            }
            return CompletionResult {
                replace_start: word_start,
                items,
            };
        }

        if chain_tail.starts_with("db.") && chain_tail.matches('.').count() == 1 {
            for &(method, snippet, doc) in MONGO_METHODS {
                if prefix_lower.is_empty() || method.to_ascii_lowercase().starts_with(&prefix_lower)
                {
                    items.push(SqlCompletion {
                        label: method.to_string(),
                        insert_text: snippet.to_string(),
                        kind: CompletionKind::Function,
                        detail: snippet.to_string(),
                        documentation: Some(doc.to_string()),
                        sort_priority: 5,
                    });
                }
            }
            return CompletionResult {
                replace_start: word_start,
                items,
            };
        }
    }

    // 3. Inside `db.<coll>.<method>(...)`: suggest inferred BSON fields of `<coll>`
    if let Some(db_pos) = before.rfind("db.") {
        let after_db = &before[db_pos + 3..];
        if let Some((coll_name, rest)) = after_db.split_once('.')
            && rest.contains('(')
            && let Some(coll) = all_colls.iter().find(|c| c.name == coll_name)
        {
            for col in &coll.columns {
                if prefix_lower.is_empty() || col.name.to_ascii_lowercase().contains(&prefix_lower)
                {
                    items.push(SqlCompletion {
                        label: col.name.clone(),
                        insert_text: col.name.clone(),
                        kind: CompletionKind::Column,
                        detail: format!("{} ({})", col.data_type, coll.name),
                        documentation: None,
                        sort_priority: 4,
                    });
                }
            }
        }
    }

    // 4. Top-level shell commands & collection quick snippets
    for &(label, insert, detail) in &[
        ("db.", "db.", "Active MongoDB database"),
        ("show dbs", "show dbs", "List all MongoDB databases"),
        (
            "show collections",
            "show collections",
            "List all collections in active database",
        ),
    ] {
        if prefix_lower.is_empty() || label.to_ascii_lowercase().starts_with(&prefix_lower) {
            items.push(SqlCompletion {
                label: label.to_string(),
                insert_text: insert.to_string(),
                kind: CompletionKind::Keyword,
                detail: detail.to_string(),
                documentation: None,
                sort_priority: 10,
            });
        }
    }
    for coll in &all_colls {
        let snip = format!("db.{}.find({{}})", coll.name);
        if prefix_lower.is_empty()
            || coll.name.to_ascii_lowercase().contains(&prefix_lower)
            || snip.to_ascii_lowercase().starts_with(&prefix_lower)
        {
            items.push(SqlCompletion {
                label: snip.clone(),
                insert_text: snip,
                kind: CompletionKind::InsertSnippet,
                detail: format!("Query {} collection", coll.name),
                documentation: None,
                sort_priority: 15,
            });
        }
    }

    items.sort_by(|a, b| {
        a.sort_priority
            .cmp(&b.sort_priority)
            .then_with(|| a.label.cmp(&b.label))
    });
    CompletionResult {
        replace_start: word_start,
        items,
    }
}

enum ProceduralCheck {
    Valid,
    SyntaxError(String),
    NotProcedural,
}

fn strip_leading_sql_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("--") {
            match rest.find('\n') {
                Some(nl) => s = &rest[nl + 1..],
                None => return "",
            }
        } else if let Some(rest) = s.strip_prefix("/*") {
            match rest.find("*/") {
                Some(end) => s = &rest[end + 2..],
                None => return "",
            }
        } else {
            return s;
        }
    }
}

fn first_word_upper(s: &str) -> (&str, &str) {
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    (&s[..end], &s[end..])
}

/// Validate that the first dollar-quoted tag (`$$` or `$tag$`) in `s` has a matching closing tag.
fn validate_dollar_quoted_block(s: &str) -> Result<(), String> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'$' {
                let tag = &s[i..=j];
                let after_open = &s[j + 1..];
                if after_open.contains(tag) {
                    return Ok(());
                } else {
                    return Err(format!(
                        "Unclosed dollar-quoted block: missing closing {tag}"
                    ));
                }
            }
        }
        i += 1;
    }
    Ok(())
}

fn check_dialect_procedural_statement(trimmed: &str, engine: EngineKind) -> ProceduralCheck {
    let body = strip_leading_sql_comments(trimmed);
    if body.is_empty() {
        return ProceduralCheck::Valid;
    }
    let (kw_raw, rest) = first_word_upper(body);
    let kw = kw_raw.to_ascii_uppercase();

    match engine {
        EngineKind::Postgres => {
            if kw == "DO" {
                let rest_trim = rest.trim_start();
                if rest_trim.starts_with('$')
                    || rest_trim.starts_with('\'')
                    || rest_trim.to_ascii_uppercase().starts_with("LANGUAGE")
                {
                    return match validate_dollar_quoted_block(rest_trim) {
                        Ok(()) => ProceduralCheck::Valid,
                        Err(msg) => ProceduralCheck::SyntaxError(msg),
                    };
                }
            }
            if matches!(
                kw.as_str(),
                "LISTEN"
                    | "UNLISTEN"
                    | "NOTIFY"
                    | "REINDEX"
                    | "CLUSTER"
                    | "RESET"
                    | "DISCARD"
                    | "SECURITY"
                    | "LOCK"
                    | "REFRESH"
            ) {
                return ProceduralCheck::Valid;
            }
            if kw == "CREATE" || kw == "ALTER" {
                let upper = body.to_ascii_uppercase();
                if upper.contains("FUNCTION")
                    || upper.contains("PROCEDURE")
                    || upper.contains("TRIGGER")
                    || upper.contains("POLICY")
                    || upper.contains("EXTENSION")
                    || upper.contains("DOMAIN")
                    || upper.contains("DEFAULT PRIVILEGES")
                {
                    return match validate_dollar_quoted_block(body) {
                        Ok(()) => ProceduralCheck::Valid,
                        Err(msg) => ProceduralCheck::SyntaxError(msg),
                    };
                }
            }
            ProceduralCheck::NotProcedural
        }
        EngineKind::Oracle => {
            if matches!(kw.as_str(), "DECLARE" | "BEGIN") {
                return ProceduralCheck::Valid;
            }
            if kw == "CREATE" {
                let upper = body.to_ascii_uppercase();
                if upper.contains("PACKAGE")
                    || upper.contains("FUNCTION")
                    || upper.contains("PROCEDURE")
                    || upper.contains("TRIGGER")
                {
                    return ProceduralCheck::Valid;
                }
            }
            ProceduralCheck::NotProcedural
        }
        _ => ProceduralCheck::NotProcedural,
    }
}

fn push_live_templates(
    items: &mut Vec<SqlCompletion>,
    seen: &mut HashSet<String>,
    pl: &str,
    engine: EngineKind,
    extra: &ExtraDialectSymbols,
    custom_prio: u8,
    builtin_prio: u8,
) {
    if pl.is_empty() {
        return;
    }
    // User-defined custom Live Templates take priority and can override built-ins.
    for tpl in &extra.live_templates {
        let abbrev = tpl.trigger.trim();
        let abbrev_lower = abbrev.to_ascii_lowercase();
        if abbrev.is_empty() || tpl.body.trim().is_empty() {
            continue;
        }
        if abbrev_lower.starts_with(pl) && seen.insert(format!("tpl:{abbrev_lower}")) {
            let expanded = expand_live_template(&tpl.body);
            let first_line = expanded.text.lines().next().unwrap_or(&expanded.text);
            let desc = if tpl.description.trim().is_empty() {
                format!("Custom live template: {abbrev}")
            } else {
                tpl.description.trim().to_string()
            };
            items.push(SqlCompletion {
                label: format!("{abbrev}  →  {first_line}"),
                insert_text: expanded.text.clone(),
                kind: CompletionKind::InsertSnippet,
                detail: desc,
                documentation: Some(format!("```sql\n{}\n```", expanded.text)),
                sort_priority: custom_prio,
            });
        }
    }
    for tpl in builtin_sql_live_templates_for(engine) {
        let abbrev = tpl.trigger.as_str();
        if abbrev.starts_with(pl) && seen.insert(format!("tpl:{abbrev}")) {
            let expanded = expand_live_template(&tpl.body);
            let first_line = expanded.text.lines().next().unwrap_or(&expanded.text);
            items.push(SqlCompletion {
                label: format!("{abbrev}  →  {first_line}"),
                insert_text: expanded.text.clone(),
                kind: CompletionKind::InsertSnippet,
                detail: tpl.description,
                documentation: Some(format!("```sql\n{}\n```", expanded.text)),
                sort_priority: builtin_prio,
            });
        }
    }
}

fn byte_to_line_col(text: &str, byte_idx: usize) -> (u32, u32) {
    let clamped = byte_idx.min(text.len());
    let mut line = 0u32;
    let mut col = 0u32;
    for (idx, ch) in text.char_indices() {
        if idx >= clamped {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += ch.len_utf16() as u32;
        }
    }
    (line, col)
}

fn extract_parser_line_col(msg: &str) -> Option<(u32, u32)> {
    let line_pos = msg.find("Line: ")?;
    let rest = &msg[line_pos + 6..];
    let comma = rest.find(',')?;
    let line_1based: u32 = rest[..comma].trim().parse().ok()?;
    let col_pos = rest.find("Column: ")?;
    let col_rest = &rest[col_pos + 8..];
    let col_digits: String = col_rest
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let col_1based: u32 = col_digits.parse().ok()?;
    Some((line_1based.saturating_sub(1), col_1based.saturating_sub(1)))
}

/// Resolved schema definition target for Go to Definition (`⌘B` / `⌘Click`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinitionTarget {
    Table {
        schema: String,
        name: String,
    },
    Column {
        schema: String,
        table: String,
        column: String,
    },
    Routine {
        schema: String,
        name: String,
    },
    Sequence {
        schema: String,
        name: String,
    },
}

/// Occurrence of a SQL identifier across consoles and saved scripts (Find Usages).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptUsage {
    pub source_name: String,
    pub line: usize,
    pub col: usize,
    pub snippet: String,
}

/// Resolve the database object (table, column, routine, or sequence) under `cursor_byte`.
pub fn resolve_definition_at_offset(
    sql: &str,
    cursor_byte: usize,
    schemas: &[SchemaInfo],
) -> Option<DefinitionTarget> {
    if schemas.is_empty() || sql.is_empty() {
        return None;
    }
    let clamped = floor_char_boundary(sql, cursor_byte);
    let bytes = sql.as_bytes();

    let mut start = clamped;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    let mut end = clamped;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    if start == end {
        return None;
    }

    let word = &sql[start..end];
    let active_stmt = statement_at_offset_for(sql, clamped, EngineKind::Postgres);
    let scope = extract_scope(active_stmt, schemas, None);

    // 1. Qualified `alias.column` or `schema.table`
    if start > 0 && bytes[start - 1] == b'.' {
        let mut q_start = start - 1;
        while q_start > 0
            && (bytes[q_start - 1].is_ascii_alphanumeric() || bytes[q_start - 1] == b'_')
        {
            q_start -= 1;
        }
        let qualifier = &sql[q_start..start - 1];
        if let Some(bound) = scope
            .bound_tables
            .iter()
            .find(|b| b.alias.eq_ignore_ascii_case(qualifier))
            && let Some(col) = bound
                .table
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(word))
        {
            return Some(DefinitionTarget::Column {
                schema: bound.table.schema.clone(),
                table: bound.table.name.clone(),
                column: col.name.clone(),
            });
        }
        if let Some(s) = schemas
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(qualifier))
        {
            if let Some(t) = s.tables.iter().find(|t| t.name.eq_ignore_ascii_case(word)) {
                return Some(DefinitionTarget::Table {
                    schema: t.schema.clone(),
                    name: t.name.clone(),
                });
            }
            if let Some(r) = s
                .routines
                .iter()
                .find(|r| r.name.eq_ignore_ascii_case(word))
            {
                return Some(DefinitionTarget::Routine {
                    schema: s.name.clone(),
                    name: r.name.clone(),
                });
            }
        }
    }

    // 2. Bound table alias -> underlying table
    if let Some(bound) = scope
        .bound_tables
        .iter()
        .find(|b| b.alias.eq_ignore_ascii_case(word))
    {
        return Some(DefinitionTarget::Table {
            schema: bound.table.schema.clone(),
            name: bound.table.name.clone(),
        });
    }

    // 3. Direct table / view match
    for s in schemas {
        if let Some(t) = s.tables.iter().find(|t| t.name.eq_ignore_ascii_case(word)) {
            return Some(DefinitionTarget::Table {
                schema: t.schema.clone(),
                name: t.name.clone(),
            });
        }
    }

    // 4. Unqualified column in bound tables
    for bound in &scope.bound_tables {
        if let Some(col) = bound
            .table
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(word))
        {
            return Some(DefinitionTarget::Column {
                schema: bound.table.schema.clone(),
                table: bound.table.name.clone(),
                column: col.name.clone(),
            });
        }
    }

    // 5. Routine or Sequence
    for s in schemas {
        if let Some(r) = s
            .routines
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(word))
        {
            return Some(DefinitionTarget::Routine {
                schema: s.name.clone(),
                name: r.name.clone(),
            });
        }
        if let Some(seq) = s
            .sequences
            .iter()
            .find(|seq| seq.name.eq_ignore_ascii_case(word))
        {
            return Some(DefinitionTarget::Sequence {
                schema: s.name.clone(),
                name: seq.name.clone(),
            });
        }
    }

    None
}

/// Find whole-identifier usages of `ident` across named SQL sources (open consoles + saved scripts).
pub fn find_usages_in_sources(ident: &str, sources: &[(String, String)]) -> Vec<ScriptUsage> {
    let needle = ident.trim();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (source_name, text) in sources {
        for (line_idx, line_str) in text.lines().enumerate() {
            for tok in tokenize_sql(line_str) {
                if unquote(tok.text).eq_ignore_ascii_case(needle) {
                    out.push(ScriptUsage {
                        source_name: source_name.clone(),
                        line: line_idx + 1,
                        col: tok.start + 1,
                        snippet: line_str.trim().chars().take(120).collect(),
                    });
                }
            }
        }
    }
    out
}

/// Collapsible SQL block range (CTEs, subqueries, `CASE ... END`, `CREATE TABLE (...)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldRegion {
    pub start_line: usize,
    pub end_line: usize,
    pub label: String,
}

/// Detect multi-line foldable SQL regions (parenthesized CTE/subquery blocks & `CASE ... END`).
pub fn detect_sql_fold_regions(sql: &str) -> Vec<FoldRegion> {
    let mut regions = Vec::new();
    let mut paren_stack: Vec<(usize, String)> = Vec::new();
    let mut case_stack: Vec<usize> = Vec::new();

    for (line_idx, line) in sql.lines().enumerate() {
        let line_no = line_idx + 1;
        let trimmed = line.trim();
        for tok in tokenize_sql(line) {
            if tok.text == "(" {
                let label: String = trimmed.chars().take(48).collect();
                paren_stack.push((line_no, label));
            } else if tok.text == ")" {
                if let Some((start_line, label)) = paren_stack.pop()
                    && line_no > start_line
                {
                    regions.push(FoldRegion {
                        start_line,
                        end_line: line_no,
                        label,
                    });
                }
            } else if tok.text.eq_ignore_ascii_case("CASE") {
                case_stack.push(line_no);
            } else if tok.text.eq_ignore_ascii_case("END")
                && let Some(start_line) = case_stack.pop()
                && line_no > start_line
            {
                regions.push(FoldRegion {
                    start_line,
                    end_line: line_no,
                    label: "CASE ... END".to_string(),
                });
            }
        }
    }
    regions.sort_by_key(|r| (r.start_line, r.end_line));
    regions
}

/// Extract projected column names for CTEs (`WITH [RECURSIVE] cte [(c1, c2)] AS (SELECT a, b AS c FROM ...)`)
/// so autocomplete can resolve `cte.` columns accurately.
pub fn extract_cte_columns(sql: &str) -> HashMap<String, Vec<String>> {
    let mut map = HashMap::new();
    let toks = tokenize_sql(sql);
    let mut i = 0;
    while i + 3 < toks.len() {
        if toks[i].text.eq_ignore_ascii_case("WITH") || toks[i].text == "," {
            let mut name_idx = i + 1;
            if name_idx < toks.len() && toks[name_idx].text.eq_ignore_ascii_case("RECURSIVE") {
                name_idx += 1;
            }
            if name_idx + 2 >= toks.len() {
                break;
            }
            let cte_name = unquote(toks[name_idx].text).to_string();
            let mut as_idx = name_idx + 1;
            let mut explicit_cols = Vec::new();
            if toks[as_idx].text == "(" {
                // Optional explicit column list: `cte (a, b) AS (...)`
                let mut c = as_idx + 1;
                while c < toks.len() && toks[c].text != ")" {
                    if toks[c].text != "," {
                        let col = unquote(toks[c].text);
                        if !col.is_empty() {
                            explicit_cols.push(col.to_string());
                        }
                    }
                    c += 1;
                }
                as_idx = c + 1;
            }
            if as_idx + 1 < toks.len()
                && toks[as_idx].text.eq_ignore_ascii_case("AS")
                && toks[as_idx + 1].text == "("
            {
                let mut depth = 1usize;
                let mut j = as_idx + 2;
                let mut body_start = j;
                let mut body_end = j;
                while j < toks.len() && depth > 0 {
                    if toks[j].text == "(" {
                        depth += 1;
                    } else if toks[j].text == ")" {
                        depth -= 1;
                        if depth == 0 {
                            body_end = j;
                            break;
                        }
                    }
                    j += 1;
                }
                if !explicit_cols.is_empty() {
                    map.insert(cte_name, explicit_cols);
                } else if body_end > body_start
                    && toks[body_start].text.eq_ignore_ascii_case("SELECT")
                {
                    body_start += 1;
                    let mut cols = Vec::new();
                    let mut expr_tokens: Vec<&str> = Vec::new();
                    let mut p_depth = 0usize;
                    for tok in &toks[body_start..body_end] {
                        if tok.text == "(" {
                            p_depth += 1;
                        } else if tok.text == ")" {
                            p_depth = p_depth.saturating_sub(1);
                        }
                        if p_depth == 0
                            && (tok.text == ","
                                || tok.text.eq_ignore_ascii_case("FROM")
                                || tok.text.eq_ignore_ascii_case("UNION"))
                        {
                            if let Some(last) = expr_tokens.last() {
                                let col = unquote(last);
                                if !col.is_empty() && col != "*" {
                                    cols.push(col.to_string());
                                }
                            }
                            expr_tokens.clear();
                            if tok.text.eq_ignore_ascii_case("FROM")
                                || tok.text.eq_ignore_ascii_case("UNION")
                            {
                                break;
                            }
                        } else {
                            expr_tokens.push(tok.text);
                        }
                    }
                    if !expr_tokens.is_empty()
                        && let Some(last) = expr_tokens.last()
                    {
                        let col = unquote(last);
                        if !col.is_empty() && col != "*" {
                            cols.push(col.to_string());
                        }
                    }
                    if !cols.is_empty() {
                        map.insert(cte_name, cols);
                    }
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{ColumnInfo, ForeignKeyInfo, TableKind};

    fn sample_schemas() -> Vec<SchemaInfo> {
        vec![SchemaInfo {
            name: "main".to_string(),
            tables: vec![
                TableInfo {
                    schema: "main".to_string(),
                    name: "organizations".to_string(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "id".to_string(),
                            data_type: "INTEGER".to_string(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "name".to_string(),
                            data_type: "TEXT".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(3),
                    comment: None,
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "main".to_string(),
                    name: "projects".to_string(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "id".to_string(),
                            data_type: "INTEGER".to_string(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "org_id".to_string(),
                            data_type: "INTEGER".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "slug".to_string(),
                            data_type: "TEXT".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![ForeignKeyInfo {
                        column: "org_id".to_string(),
                        target_schema: "main".to_string(),
                        target_table: "organizations".to_string(),
                        target_column: "id".to_string(),
                    }],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(6),
                    comment: None,
                    check_constraints: Vec::new(),
                },
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }]
    }

    #[test]
    fn resolves_alias_dot_completions_even_mid_query() {
        let schemas = sample_schemas();
        let sql = "SELECT p. FROM projects p";
        let res = complete_sql(sql, 9, &schemas, EngineKind::Postgres);
        let labels: Vec<&str> = res.items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"slug"));
        assert!(labels.contains(&"org_id"));
        assert!(!labels.contains(&"name"));
    }

    #[test]
    fn suggests_fk_join_on_expression() {
        let schemas = sample_schemas();
        let sql = "SELECT * FROM projects p JOIN organizations o ON ";
        let res = complete_sql(sql, sql.len(), &schemas, EngineKind::Postgres);
        assert!(
            res.items
                .iter()
                .any(|i| i.kind == CompletionKind::JoinSnippet
                    && i.label.contains("o.id = p.org_id"))
        );
    }

    #[test]
    fn suggests_insert_with_all_fields_and_remaining_columns() {
        let schemas = sample_schemas();

        // 1. After `INSERT INTO `
        let sql1 = "INSERT INTO pro";
        let res1 = complete_sql(sql1, sql1.len(), &schemas, EngineKind::Postgres);
        assert!(res1.items.iter().any(|i| {
            i.kind == CompletionKind::InsertSnippet
                && i.insert_text == "projects (id, org_id, slug) VALUES (0, 0, '')"
        }));

        // 2. Right after `INSERT INTO projects `
        let sql2 = "INSERT INTO projects ";
        let res2 = complete_sql(sql2, sql2.len(), &schemas, EngineKind::Postgres);
        assert_eq!(res2.items[0].kind, CompletionKind::InsertSnippet);
        assert_eq!(
            res2.items[0].insert_text,
            "(id, org_id, slug) VALUES (0, 0, '')"
        );

        // 3. Inside column list `INSERT INTO projects (id, `
        let sql3 = "INSERT INTO projects (id, ";
        let res3 = complete_sql(sql3, sql3.len(), &schemas, EngineKind::Postgres);
        assert!(res3.items.iter().any(|i| {
            i.kind == CompletionKind::InsertSnippet
                && i.insert_text == "org_id, slug) VALUES (0, 0, '')"
        }));
        let col_labels: Vec<&str> = res3
            .items
            .iter()
            .filter(|i| i.kind == CompletionKind::Column)
            .map(|i| i.label.as_str())
            .collect();
        assert!(col_labels.contains(&"org_id"));
        assert!(col_labels.contains(&"slug"));
        assert!(!col_labels.contains(&"id"));
    }

    fn labels_of(sql: &str, engine: EngineKind) -> Vec<(String, CompletionKind)> {
        let schemas = sample_schemas();
        complete_sql(sql, sql.len(), &schemas, engine)
            .items
            .into_iter()
            .map(|i| (i.label, i.kind))
            .collect()
    }

    #[test]
    fn select_list_suggests_only_fields_and_functions() {
        let got = labels_of("SELECT  FROM projects", EngineKind::Postgres);
        // Cursor placed right after `SELECT ` (before FROM)
        let sql = "SELECT  FROM projects";
        let schemas = sample_schemas();
        let res = complete_sql(sql, 7, &schemas, EngineKind::Postgres);
        let kinds: Vec<CompletionKind> = res.items.iter().map(|i| i.kind).collect();
        assert!(kinds.contains(&CompletionKind::Column));
        assert!(
            !res.items
                .iter()
                .any(|i| i.label == "WHERE" || i.label == "JOIN")
        );
        assert!(!res.items.iter().any(|i| i.kind == CompletionKind::Table));
        drop(got);
    }

    #[test]
    fn keywords_only_appear_where_valid() {
        // After a completed select item only FROM / AS are valid keywords.
        let after_item = labels_of("SELECT id ", EngineKind::Postgres);
        assert!(after_item.iter().any(|(l, _)| l == "FROM"));
        assert!(
            !after_item
                .iter()
                .any(|(l, k)| *k == CompletionKind::Column && l == "id")
        );

        // After FROM only tables.
        let after_from = labels_of("SELECT * FROM ", EngineKind::Postgres);
        assert!(after_from.iter().any(|(l, _)| l == "projects"));
        assert!(
            !after_from
                .iter()
                .any(|(_, k)| *k == CompletionKind::Keyword)
        );

        // After a table: next-clause keywords, no tables.
        let after_table = labels_of("SELECT * FROM projects ", EngineKind::Postgres);
        assert!(after_table.iter().any(|(l, _)| l == "WHERE"));
        assert!(!after_table.iter().any(|(_, k)| *k == CompletionKind::Table));

        // WHERE expects columns, not tables/statement keywords.
        let in_where = labels_of("SELECT * FROM projects WHERE ", EngineKind::Postgres);
        assert!(in_where.iter().any(|(l, _)| l == "slug"));
        assert!(!in_where.iter().any(|(l, _)| l == "SELECT" || l == "FROM"));
    }

    #[test]
    fn suggestions_are_engine_specific() {
        let pg = labels_of("SELECT * FROM projects WHERE slug ", EngineKind::Postgres);
        assert!(pg.iter().any(|(l, _)| l == "ILIKE"));
        let my = labels_of("SELECT * FROM projects WHERE slug ", EngineKind::MySql);
        assert!(!my.iter().any(|(l, _)| l == "ILIKE"));

        let ora = labels_of("SELECT * FROM projects ", EngineKind::Oracle);
        assert!(!ora.iter().any(|(l, _)| l == "LIMIT"));
        assert!(ora.iter().any(|(l, _)| l.starts_with("FETCH FIRST")));

        let ora_fn = labels_of("SELECT n", EngineKind::Oracle);
        assert!(ora_fn.iter().any(|(l, _)| l == "NVL()"));
        let pg_fn = labels_of("SELECT n", EngineKind::Postgres);
        assert!(!pg_fn.iter().any(|(l, _)| l == "NVL()"));
    }

    #[test]
    fn statement_start_suggests_statement_keywords() {
        let start = labels_of("", EngineKind::Sqlite);
        assert!(start.iter().any(|(l, _)| l == "SELECT"));
        assert!(start.iter().any(|(l, _)| l == "EXPLAIN QUERY PLAN"));
        assert!(!start.iter().any(|(_, k)| *k == CompletionKind::Column));
    }

    #[test]
    fn hovers_column_with_fk_and_diagnoses_unknown_table() {
        let schemas = sample_schemas();
        let sql = "SELECT p.org_id FROM projects p;";
        let hover = hover_sql(sql, 11, &schemas).unwrap();
        assert!(hover.markdown.contains("organizations.id"));

        let bad_sql = "SELECT * FROM ghost_table;";
        let diags = diagnose_sql(bad_sql, EngineKind::Sqlite, &schemas);
        assert!(diags.iter().any(|d| d.message.contains("ghost_table")));
    }

    #[test]
    fn handles_multibyte_utf8_without_panicking_at_any_byte_offset() {
        let schemas = sample_schemas();
        let sql = "SELECT ñ, —, p.org_id, 'café € 🚀' FROM projects p WHERE p.slug = 'españa' · ";
        let toks = tokenize_sql(sql);
        assert!(!toks.is_empty());

        for offset in 0..=sql.len() + 2 {
            let _ = complete_sql(sql, offset, &schemas, EngineKind::Postgres);
            let _ = hover_sql(sql, offset, &schemas);
        }
        let _ = diagnose_sql(sql, EngineKind::Postgres, &schemas);
    }

    #[test]
    fn extracts_cte_columns_and_detects_fold_regions() {
        let sql = "WITH active_users AS (\n    SELECT id, email AS user_email\n    FROM users\n)\nSELECT * FROM active_users;";
        let ctes = extract_cte_columns(sql);
        assert_eq!(
            ctes.get("active_users").map(Vec::as_slice),
            Some(&["id".to_string(), "user_email".to_string()][..])
        );
        // Dot-completion on CTE exposes projected columns
        let dot_sql = "WITH active_users AS (SELECT id, email AS user_email FROM users) SELECT active_users. FROM active_users;";
        let cursor = dot_sql.find("active_users.").unwrap() + "active_users.".len();
        let dot_res = complete_sql(dot_sql, cursor, &sample_schemas(), EngineKind::Postgres);
        let dot_labels: Vec<&str> = dot_res.items.iter().map(|i| i.label.as_str()).collect();
        assert!(dot_labels.contains(&"id"), "got {dot_labels:?}");
        assert!(dot_labels.contains(&"user_email"), "got {dot_labels:?}");

        let folds = detect_sql_fold_regions(sql);
        assert_eq!(folds.len(), 1);
        assert_eq!(folds[0].start_line, 1);
        assert_eq!(folds[0].end_line, 4);
    }

    #[test]
    fn diagnoses_postgres_do_blocks_without_false_syntax_errors() {
        let schemas = sample_schemas();
        let do_loop = r#"
DO $$
BEGIN
  FOR i IN 1..15 LOOP
    RAISE NOTICE 'Iteration % at %', i, clock_timestamp();
    PERFORM pg_sleep(1);  -- sleeps 1 second
  END LOOP;
END;
$$;
"#;
        let diags = diagnose_sql(do_loop, EngineKind::Postgres, &schemas);
        assert!(
            diags.is_empty(),
            "Expected no diagnostics for valid Postgres DO block, got: {diags:?}"
        );

        let named_tag = "-- leading comment\nDO $body$ BEGIN RAISE NOTICE 'ok'; END; $body$;";
        let diags_named = diagnose_sql(named_tag, EngineKind::Postgres, &schemas);
        assert!(diags_named.is_empty());

        let unclosed = "DO $$\nBEGIN\n  RAISE NOTICE 'missing end tag';";
        let diags_unclosed = diagnose_sql(unclosed, EngineKind::Postgres, &schemas);
        assert_eq!(diags_unclosed.len(), 1);
        assert!(
            diags_unclosed[0]
                .message
                .contains("Unclosed dollar-quoted block")
        );

        let genuinely_bad = "SELECT FROM;";
        let diags_bad = diagnose_sql(genuinely_bad, EngineKind::Postgres, &schemas);
        assert!(!diags_bad.is_empty());
    }

    #[test]
    fn completes_redis_commands_keys_and_hash_fields() {
        let redis_schemas = vec![SchemaInfo {
            name: "db0".into(),
            tables: vec![TableInfo {
                schema: "db0".into(),
                name: "user:42".into(),
                kind: TableKind::Table,
                columns: vec![
                    ColumnInfo {
                        name: "email".into(),
                        data_type: "FIELD".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                    ColumnInfo {
                        name: "role".into(),
                        data_type: "FIELD".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                ],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: Some(2),
                comment: Some("HASH · TTL ∞".into()),
                check_constraints: Vec::new(),
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let cmds = complete_sql("HG", 2, &redis_schemas, EngineKind::Redis);
        assert!(cmds.items.iter().any(|i| i.label == "HGETALL"));

        let keys = complete_sql("HGETALL user:", 13, &redis_schemas, EngineKind::Redis);
        assert!(keys.items.iter().any(|i| i.label == "user:42"));

        let fields = complete_sql("HGET user:42 em", 15, &redis_schemas, EngineKind::Redis);
        assert!(fields.items.iter().any(|i| i.label == "email"));
    }

    #[test]
    fn completes_mongodb_collections_methods_fields_and_operators() {
        let mongo_schemas = vec![SchemaInfo {
            name: "app".into(),
            tables: vec![TableInfo {
                schema: "app".into(),
                name: "orders".into(),
                kind: TableKind::Table,
                columns: vec![
                    ColumnInfo {
                        name: "_id".into(),
                        data_type: "ObjectId".into(),
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                    ColumnInfo {
                        name: "total".into(),
                        data_type: "Double".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                ],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: Some(120),
                comment: Some("collection".into()),
                check_constraints: Vec::new(),
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let colls = complete_sql("db.ord", 6, &mongo_schemas, EngineKind::MongoDb);
        assert!(colls.items.iter().any(|i| i.label == "orders"));

        let methods = complete_sql("db.orders.fi", 12, &mongo_schemas, EngineKind::MongoDb);
        assert!(methods.items.iter().any(|i| i.label == "find"));

        let fields = complete_sql(
            "db.orders.find({ \"to",
            20,
            &mongo_schemas,
            EngineKind::MongoDb,
        );
        assert!(fields.items.iter().any(|i| i.label == "total"));

        let ops = complete_sql(
            "db.orders.find({ \"total\": { \"$g",
            30,
            &mongo_schemas,
            EngineKind::MongoDb,
        );
        assert!(ops.items.iter().any(|i| i.label == "$gte"));
    }

    fn rich_schemas() -> Vec<SchemaInfo> {
        use opengrip_core::{IndexInfo, RoutineInfo, SequenceInfo};

        let mut wide_cols = vec![
            ColumnInfo {
                name: "id".into(),
                data_type: "BIGSERIAL".into(),
                nullable: false,
                is_primary_key: true,
                default_value: Some("nextval('users_id_seq')".into()),
                comment: Some("Primary identifier".into()),
                enum_values: Vec::new(),
            },
            ColumnInfo {
                name: "active".into(),
                data_type: "BOOLEAN".into(),
                nullable: false,
                is_primary_key: false,
                default_value: Some("true".into()),
                comment: None,
                enum_values: Vec::new(),
            },
            ColumnInfo {
                name: "email".into(),
                data_type: "VARCHAR(255)".into(),
                nullable: false,
                is_primary_key: false,
                default_value: None,
                comment: Some("User email address".into()),
                enum_values: Vec::new(),
            },
            ColumnInfo {
                name: "meta".into(),
                data_type: "JSONB".into(),
                nullable: true,
                is_primary_key: false,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            },
            ColumnInfo {
                name: "raw_blob".into(),
                data_type: "BYTEA".into(),
                nullable: false,
                is_primary_key: false,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            },
        ];
        for i in 0..10 {
            wide_cols.push(ColumnInfo {
                name: format!("extra_{i}"),
                data_type: "TEXT".into(),
                nullable: true,
                is_primary_key: false,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            });
        }

        vec![
            SchemaInfo {
                name: "public".into(),
                tables: vec![
                    TableInfo {
                        schema: "public".into(),
                        name: "users".into(),
                        kind: TableKind::Table,
                        columns: wide_cols,
                        foreign_keys: vec![],
                        indexes: vec![
                            IndexInfo {
                                name: "idx_users_email".into(),
                                columns: vec!["email".into()],
                                is_unique: true,
                                is_primary: false,
                            },
                            IndexInfo {
                                name: "idx_users_email_active".into(),
                                columns: vec!["email".into(), "active".into()],
                                is_unique: false,
                                is_primary: false,
                            },
                        ],
                        triggers: vec![],
                        row_estimate: Some(1500),
                        comment: Some("Application user accounts".into()),
                        check_constraints: Vec::new(),
                    },
                    TableInfo {
                        schema: "public".into(),
                        name: "active_users_v".into(),
                        kind: TableKind::View,
                        columns: vec![ColumnInfo {
                            name: "id".into(),
                            data_type: "BIGINT".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        }],
                        foreign_keys: vec![],
                        indexes: vec![],
                        triggers: vec![],
                        row_estimate: None,
                        comment: None,
                        check_constraints: Vec::new(),
                    },
                ]
                .into(),
                routines: vec![RoutineInfo {
                    name: "calc_total".into(),
                    kind: "FUNCTION".into(),
                    return_type: Some("NUMERIC".into()),
                    arguments: "user_id bigint".into(),
                }]
                .into(),
                sequences: vec![SequenceInfo {
                    name: "users_id_seq".into(),
                }]
                .into(),
            },
            SchemaInfo {
                name: "billing".into(),
                tables: vec![TableInfo {
                    schema: "billing".into(),
                    name: "invoices".into(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "id".into(),
                            data_type: "INTEGER".into(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "user_id".into(),
                            data_type: "BIGINT".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![ForeignKeyInfo {
                        column: "user_id".into(),
                        target_schema: "public".into(),
                        target_table: "users".into(),
                        target_column: "id".into(),
                    }],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(42),
                    comment: None,
                    check_constraints: Vec::new(),
                }]
                .into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
        ]
    }

    #[test]
    fn resolves_all_definition_targets_and_none_cases() {
        let schemas = rich_schemas();

        // 1. alias.col -> Column
        let sql = "SELECT u.email FROM public.users u;";
        assert_eq!(
            resolve_definition_at_offset(sql, sql.find("email").unwrap() + 2, &schemas),
            Some(DefinitionTarget::Column {
                schema: "public".into(),
                table: "users".into(),
                column: "email".into(),
            })
        );

        // 2. schema.table -> Table
        assert_eq!(
            resolve_definition_at_offset(sql, sql.find("users").unwrap() + 2, &schemas),
            Some(DefinitionTarget::Table {
                schema: "public".into(),
                name: "users".into(),
            })
        );

        // 3. schema.routine -> Routine
        let rsql = "SELECT public.calc_total(1);";
        assert_eq!(
            resolve_definition_at_offset(rsql, rsql.find("calc_total").unwrap() + 2, &schemas),
            Some(DefinitionTarget::Routine {
                schema: "public".into(),
                name: "calc_total".into(),
            })
        );

        // 4. bound alias -> Table
        let alias_pos = sql.rfind('u').unwrap();
        assert_eq!(
            resolve_definition_at_offset(sql, alias_pos, &schemas),
            Some(DefinitionTarget::Table {
                schema: "public".into(),
                name: "users".into(),
            })
        );

        // 5. direct table -> Table
        let dsql = "SELECT * FROM invoices;";
        assert_eq!(
            resolve_definition_at_offset(dsql, dsql.find("invoices").unwrap() + 1, &schemas),
            Some(DefinitionTarget::Table {
                schema: "billing".into(),
                name: "invoices".into(),
            })
        );

        // 6. unqualified column in bound table -> Column
        let csql = "SELECT email FROM users;";
        assert_eq!(
            resolve_definition_at_offset(csql, csql.find("email").unwrap() + 1, &schemas),
            Some(DefinitionTarget::Column {
                schema: "public".into(),
                table: "users".into(),
                column: "email".into(),
            })
        );

        // 7. unqualified routine -> Routine
        let ursql = "SELECT calc_total(1);";
        assert_eq!(
            resolve_definition_at_offset(ursql, ursql.find("calc_total").unwrap() + 1, &schemas),
            Some(DefinitionTarget::Routine {
                schema: "public".into(),
                name: "calc_total".into(),
            })
        );

        // 8. unqualified sequence -> Sequence
        let ssql = "SELECT nextval(users_id_seq);";
        assert_eq!(
            resolve_definition_at_offset(ssql, ssql.find("users_id_seq").unwrap() + 2, &schemas),
            Some(DefinitionTarget::Sequence {
                schema: "public".into(),
                name: "users_id_seq".into(),
            })
        );

        // 9. None cases
        assert_eq!(resolve_definition_at_offset("", 0, &schemas), None);
        assert_eq!(resolve_definition_at_offset(sql, 0, &[]), None);
        assert_eq!(resolve_definition_at_offset("   ", 1, &schemas), None);
        assert_eq!(
            resolve_definition_at_offset("SELECT unknown_sym;", 10, &schemas),
            None
        );
    }

    #[test]
    fn finds_usages_across_sources_skipping_comments_and_strings() {
        let sources = vec![
            (
                "console1.sql".into(),
                "-- users in comment\nSELECT * FROM users;\nSELECT 'users', \"Users\" /* users */ FROM billing.invoices;".into(),
            ),
            (
                "report.sql".into(),
                "UPDATE USERS SET active = true;".into(),
            ),
        ];

        assert!(find_usages_in_sources("   ", &sources).is_empty());

        let usages = find_usages_in_sources("users", &sources);
        assert_eq!(usages.len(), 3);
        assert_eq!(usages[0].source_name, "console1.sql");
        assert_eq!(usages[0].line, 2);
        assert_eq!(usages[1].source_name, "console1.sql");
        assert_eq!(usages[1].line, 3);
        assert_eq!(usages[2].source_name, "report.sql");
        assert_eq!(usages[2].line, 1);
    }

    #[test]
    fn completes_all_clauses_live_templates_dot_schemas_and_engine_dialects() {
        let schemas = rich_schemas();
        let labels = |sql: &str, eng: EngineKind| -> Vec<String> {
            complete_sql(sql, sql.len(), &schemas, eng)
                .items
                .into_iter()
                .map(|i| i.label)
                .collect()
        };

        // Start + live templates
        let tpl = labels("sel", EngineKind::Postgres);
        assert!(tpl.iter().any(|l| l.starts_with("sel  →")));
        assert!(tpl.iter().any(|l| l.starts_with("selc  →")));
        assert!(tpl.iter().any(|l| l.starts_with("selw  →")));

        // Select: after SELECT -> DISTINCT/ALL; after AS -> empty; no FROM with prefix -> columns + CASE
        let after_sel = labels("SELECT ", EngineKind::Postgres);
        assert!(after_sel.iter().any(|l| l == "DISTINCT"));
        assert!(labels("SELECT id AS ", EngineKind::Postgres).is_empty());
        let no_from_pref = labels("SELECT em", EngineKind::Postgres);
        assert!(no_from_pref.iter().any(|l| l == "email"));
        let case_pref = labels("SELECT ca", EngineKind::Postgres);
        assert!(case_pref.iter().any(|l| l == "CASE"));

        // Returning clause
        let ret = labels(
            "DELETE FROM users WHERE id = 1 RETURNING ",
            EngineKind::Postgres,
        );
        assert!(ret.iter().any(|l| l == "email"));
        let ret_after = labels(
            "DELETE FROM users WHERE id = 1 RETURNING id ",
            EngineKind::Postgres,
        );
        assert!(!ret_after.iter().any(|l| l == "FROM"));

        // From + comma + multi-schema + CTE
        let from_cte = labels(
            "WITH active AS (SELECT 1) SELECT * FROM ",
            EngineKind::Postgres,
        );
        assert!(from_cte.iter().any(|l| l == "active"));
        assert!(from_cte.iter().any(|l| l == "public"));
        assert!(from_cte.iter().any(|l| l == "billing"));
        let from_comma = labels("SELECT * FROM users, ", EngineKind::Postgres);
        assert!(from_comma.iter().any(|l| l == "invoices"));

        // Join (before ON -> FK snippet with ON; after ON -> FK snippet without ON)
        let join_before_on = labels(
            "SELECT * FROM billing.invoices i JOIN public.users u ",
            EngineKind::Postgres,
        );
        assert!(
            join_before_on
                .iter()
                .any(|l| l.contains("ON u.id = i.user_id"))
        );
        let join_after_on = labels(
            "SELECT * FROM billing.invoices i JOIN public.users u ON ",
            EngineKind::Postgres,
        );
        assert!(join_after_on.iter().any(|l| l == "u.id = i.user_id"));
        let on_operand = labels(
            "SELECT * FROM billing.invoices i JOIN public.users u ON u.id = i.user_id ",
            EngineKind::Postgres,
        );
        assert!(on_operand.iter().any(|l| l == "WHERE"));

        // Where: IS -> NULL/NOT NULL; NOT -> IN/LIKE/BETWEEN/EXISTS; prefix CASE
        let is_kw = labels("SELECT * FROM users WHERE email IS ", EngineKind::Postgres);
        assert!(is_kw.iter().any(|l| l == "NOT NULL"));
        let not_kw = labels("SELECT * FROM users WHERE email NOT ", EngineKind::Postgres);
        assert!(not_kw.iter().any(|l| l == "IN"));
        let where_pref = labels("SELECT * FROM users WHERE ex", EngineKind::Postgres);
        assert!(where_pref.iter().any(|l| l == "EXISTS"));

        // GroupBy & Having
        assert!(
            labels("SELECT id FROM users GROUP ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "BY")
        );
        assert!(
            labels("SELECT id FROM users GROUP BY ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "email")
        );
        assert!(
            labels("SELECT id FROM users GROUP BY id ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "HAVING")
        );
        assert!(
            labels(
                "SELECT id FROM users GROUP BY id HAVING COUNT(*) > 1 ",
                EngineKind::Postgres
            )
            .iter()
            .any(|l| l == "ORDER BY")
        );

        // OrderBy (MySQL excludes NULLS FIRST/LAST; after ASC no ASC/DESC)
        assert!(
            labels("SELECT id FROM users ORDER ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "BY")
        );
        assert!(
            labels("SELECT id FROM users ORDER BY ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "email")
        );
        let pg_ord = labels("SELECT id FROM users ORDER BY id ", EngineKind::Postgres);
        assert!(pg_ord.iter().any(|l| l == "NULLS FIRST"));
        assert!(pg_ord.iter().any(|l| l == "DESC"));
        let pg_ord_asc = labels(
            "SELECT id FROM users ORDER BY id ASC ",
            EngineKind::Postgres,
        );
        assert!(!pg_ord_asc.iter().any(|l| l == "DESC"));
        let my_ord = labels("SELECT id FROM users ORDER BY id ", EngineKind::MySql);
        assert!(!my_ord.iter().any(|l| l == "NULLS FIRST"));

        // Limit (Postgres has OFFSET; Oracle excludes OFFSET)
        assert!(
            labels("SELECT * FROM users LIMIT 10 ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "OFFSET")
        );
        assert!(labels("SELECT * FROM users LIMIT 10 ", EngineKind::Oracle).is_empty());

        // Update / Set / Delete / Values
        assert!(
            labels("UPDATE ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "users")
        );
        assert!(
            labels("UPDATE users ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "SET")
        );
        assert!(
            labels("UPDATE users SET ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "email")
        );
        assert!(
            labels("UPDATE users SET active = true ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "WHERE")
        );
        assert!(
            labels("DELETE ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "FROM")
        );
        assert!(
            labels("INSERT INTO users (id) VALUES (", EngineKind::Postgres)
                .iter()
                .any(|l| l == "NOW()")
        );

        // Paren / CAST
        assert!(
            labels("SELECT (d", EngineKind::Postgres)
                .iter()
                .any(|l| l == "DISTINCT")
        );
        assert!(
            labels("SELECT (se", EngineKind::Postgres)
                .iter()
                .any(|l| l == "SELECT")
        );
        assert!(
            labels("SELECT CAST(id ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "AS")
        );

        // With & Other (ALTER/DROP/TRUNCATE TABLE)
        assert!(
            labels("WITH ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "RECURSIVE")
        );
        assert!(
            labels("WITH c AS (SELECT 1) ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "SELECT")
        );
        assert!(
            labels("DROP TABLE ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "users")
        );
        assert!(
            labels("ALTER TABLE ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "users")
        );
        assert!(
            labels("TRUNCATE TABLE ", EngineKind::Postgres)
                .iter()
                .any(|l| l == "users")
        );

        // Dot completion for schema. including INSERT INTO public. (also exercises all placeholder types)
        let dot_insert = complete_sql("INSERT INTO public.", 19, &schemas, EngineKind::Postgres);
        assert!(dot_insert.items.iter().any(|i| {
            i.kind == CompletionKind::InsertSnippet
                && i.insert_text.contains("VALUES (0, false, '', NULL, ''")
        }));
        assert!(
            dot_insert
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::View && i.label == "active_users_v")
        );
        // Qualified schema.table in INSERT INTO public.users (id)
        let ins_closed = complete_sql(
            "INSERT INTO public.users (id) ",
            30,
            &schemas,
            EngineKind::Postgres,
        );
        assert!(
            !ins_closed
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::InsertSnippet)
        );

        // Engine-specific functions & starters across DuckDB, ClickHouse, MsSql, Snowflake, BigQuery, MySql, LibSql
        assert!(
            labels("SELECT l", EngineKind::DuckDb)
                .iter()
                .any(|l| l == "LIST()")
        );
        assert!(
            labels("", EngineKind::DuckDb)
                .iter()
                .any(|l| l == "EXPLAIN ANALYZE")
        );
        assert!(
            labels("SELECT to", EngineKind::ClickHouse)
                .iter()
                .any(|l| l == "toDate()")
        );
        assert!(
            labels("", EngineKind::ClickHouse)
                .iter()
                .any(|l| l == "EXPLAIN")
        );
        assert!(
            labels("SELECT get", EngineKind::MsSql)
                .iter()
                .any(|l| l == "GETDATE()")
        );
        assert!(labels("", EngineKind::MsSql).iter().any(|l| l == "EXEC"));
        assert!(
            labels("SELECT par", EngineKind::Snowflake)
                .iter()
                .any(|l| l == "PARSE_JSON()")
        );
        assert!(
            labels("SELECT safe", EngineKind::BigQuery)
                .iter()
                .any(|l| l == "SAFE_DIVIDE()")
        );
        assert!(
            labels("SELECT cur", EngineKind::MySql)
                .iter()
                .any(|l| l == "CURDATE()")
        );
        assert!(
            labels("SELECT strf", EngineKind::LibSql)
                .iter()
                .any(|l| l == "STRFTIME()")
        );
    }

    #[test]
    fn hover_covers_table_truncation_comments_indexes_schema_alias_and_none() {
        let schemas = rich_schemas();

        // Table hover with comment, row_estimate, and >12 column truncation
        let sql_tbl = "SELECT * FROM public.users u;";
        let h_schema_tbl =
            hover_sql(sql_tbl, sql_tbl.find("users").unwrap() + 1, &schemas).unwrap();
        assert!(h_schema_tbl.markdown.contains("Application user accounts"));
        assert!(h_schema_tbl.markdown.contains("~1500 rows"));
        assert!(h_schema_tbl.markdown.contains("…and 3 more columns"));

        // Alias hover
        let h_alias = hover_sql(sql_tbl, sql_tbl.rfind('u').unwrap(), &schemas).unwrap();
        assert!(h_alias.markdown.contains("public.users"));

        // Direct table hover
        let h_direct = hover_sql("SELECT * FROM invoices;", 15, &schemas).unwrap();
        assert!(h_direct.markdown.contains("billing.invoices"));

        // Column hover with default, comment, unique & non-unique indexes
        let sql_col = "SELECT email, id FROM users;";
        let h_email = hover_sql(sql_col, sql_col.find("email").unwrap() + 1, &schemas).unwrap();
        assert!(h_email.markdown.contains("User email address"));
        assert!(h_email.markdown.contains("`idx_users_email` (unique)"));
        assert!(h_email.markdown.contains("`idx_users_email_active`"));

        let h_id = hover_sql(sql_col, sql_col.find("id").unwrap(), &schemas).unwrap();
        assert!(h_id.markdown.contains("PRIMARY KEY"));
        assert!(h_id.markdown.contains("DEFAULT `nextval('users_id_seq')`"));

        // None cases
        assert_eq!(hover_sql("", 0, &schemas), None);
        assert_eq!(hover_sql("SELECT 1", 0, &[]), None);
        assert_eq!(hover_sql("   ", 1, &schemas), None);
        assert_eq!(hover_sql("SELECT nope;", 8, &schemas), None);
    }

    #[test]
    fn diagnoses_safety_warnings_multiline_offsets_oracle_and_postgres_procedural_and_exemptions() {
        let schemas = rich_schemas();

        // Redis / MongoDB skipped
        assert!(diagnose_sql("GET user:1", EngineKind::Redis, &schemas).is_empty());
        assert!(diagnose_sql("db.orders.find({})", EngineKind::MongoDb, &schemas).is_empty());

        // Safety warnings -> DiagSeverity::Warning
        let warns = diagnose_sql("DELETE FROM users;", EngineKind::Postgres, &schemas);
        assert!(
            warns
                .iter()
                .any(|d| d.severity == DiagSeverity::Warning && d.message.contains("WHERE"))
        );

        // Multi-statement line/col offset accuracy
        let multi = "SELECT 1;\n\nSELECT FROM;";
        let diags = diagnose_sql(multi, EngineKind::Postgres, &schemas);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, DiagSeverity::Error);
        assert_eq!(diags[0].start_line, 2);

        // Oracle PL/SQL exemptions
        for ora_sql in [
            "DECLARE x NUMBER := 1; BEGIN NULL; END;",
            "BEGIN DBMS_OUTPUT.PUT_LINE('hi'); END;",
            "CREATE OR REPLACE PACKAGE pkg AS PROCEDURE p; END;",
            "CREATE OR REPLACE FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END;",
            "CREATE OR REPLACE PROCEDURE p IS BEGIN NULL; END;",
            "CREATE OR REPLACE TRIGGER tr BEFORE INSERT ON users BEGIN NULL; END;",
        ] {
            let d = diagnose_sql(ora_sql, EngineKind::Oracle, &schemas);
            assert!(
                d.is_empty(),
                "expected no Oracle diag for {ora_sql}, got {d:?}"
            );
        }

        // Postgres procedural & admin exemptions + unclosed dollar tag in CREATE FUNCTION
        for pg_ok in [
            "LISTEN events;",
            "NOTIFY events, 'payload';",
            "REFRESH MATERIALIZED VIEW active_users_v;",
            "/* block */ CREATE FUNCTION f() RETURNS int AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql;",
            "ALTER POLICY p ON users USING (true);",
        ] {
            let d = diagnose_sql(pg_ok, EngineKind::Postgres, &schemas);
            assert!(d.is_empty(), "expected no PG diag for {pg_ok}, got {d:?}");
        }
        let unclosed_fn = "CREATE FUNCTION f() RETURNS int AS $body$ BEGIN RETURN 1; END;";
        let d_unclosed = diagnose_sql(unclosed_fn, EngineKind::Postgres, &schemas);
        assert_eq!(d_unclosed.len(), 1);
        assert_eq!(d_unclosed[0].severity, DiagSeverity::Error);
        assert!(d_unclosed[0].message.contains("$body$"));

        // CTE and system schema/catalog exemptions (pg_*, information_schema.*, sqlite_*)
        let exempt_sql = "WITH my_cte AS (SELECT 1) SELECT * FROM my_cte JOIN pg_class ON true JOIN information_schema.tables ON true JOIN sqlite_master ON true;";
        let d_exempt = diagnose_sql(exempt_sql, EngineKind::Postgres, &schemas);
        assert!(d_exempt.is_empty(), "unexpected diags: {d_exempt:?}");
    }

    #[test]
    fn fold_regions_case_end_nested_parens_and_multi_cte_columns() {
        let sql = "\
WITH c1 AS (
    SELECT id,
           CASE
               WHEN active THEN 1
               ELSE 0
           END AS flag
    FROM users
),
c2 AS (
    SELECT *, COUNT(id) AS total_cnt, email
    FROM users
)
SELECT * FROM c1 JOIN c2 ON c1.id = c2.id;";

        let folds = detect_sql_fold_regions(sql);
        assert!(
            folds
                .iter()
                .any(|f| f.label == "CASE ... END" && f.start_line == 3 && f.end_line == 6)
        );
        assert!(folds.iter().any(|f| f.start_line == 1 && f.end_line == 8));
        assert!(folds.iter().any(|f| f.start_line == 9 && f.end_line == 12));

        let ctes = extract_cte_columns(sql);
        assert_eq!(
            ctes.get("c1").map(Vec::as_slice),
            Some(&["id".to_string(), "flag".to_string()][..])
        );
        assert_eq!(
            ctes.get("c2").map(Vec::as_slice),
            Some(&["total_cnt".to_string(), "email".to_string()][..])
        );
    }

    #[test]
    fn completes_redis_and_mongodb_edge_cases() {
        let redis_schemas = vec![SchemaInfo {
            name: "db0".into(),
            tables: vec![
                TableInfo {
                    schema: "db0".into(),
                    name: "my spaced key".into(),
                    kind: TableKind::Table,
                    columns: vec![],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "db0".into(),
                    name: "user:42".into(),
                    kind: TableKind::Table,
                    columns: vec![ColumnInfo {
                        name: "email".into(),
                        data_type: "FIELD".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    }],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(1),
                    comment: Some("HASH".into()),
                    check_constraints: Vec::new(),
                },
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        // Space-quoted Redis key
        let spaced = complete_sql("GET my", 6, &redis_schemas, EngineKind::Redis);
        assert!(
            spaced
                .items
                .iter()
                .any(|i| i.insert_text == "\"my spaced key\"")
        );

        // HGET with quoted key
        let quoted = complete_sql("HGET \"user:42\" ", 15, &redis_schemas, EngineKind::Redis);
        assert!(quoted.items.iter().any(|i| i.label == "email"));

        // Unknown key & non-hash command
        assert!(
            complete_sql("HGET ghost:99 ", 14, &redis_schemas, EngineKind::Redis)
                .items
                .is_empty()
        );
        assert!(
            complete_sql("GET user:42 ", 12, &redis_schemas, EngineKind::Redis)
                .items
                .is_empty()
        );

        // MongoDB edge cases: top-level `show dbs`, collection without row_estimate, cursor outside `(`
        let mongo_schemas = vec![SchemaInfo {
            name: "app".into(),
            tables: vec![TableInfo {
                schema: "app".into(),
                name: "logs".into(),
                kind: TableKind::Table,
                columns: vec![ColumnInfo {
                    name: "msg".into(),
                    data_type: "String".into(),
                    nullable: true,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                }],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: None,
                comment: None,
                check_constraints: Vec::new(),
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let top = complete_sql("show", 4, &mongo_schemas, EngineKind::MongoDb);
        assert!(top.items.iter().any(|i| i.label == "show dbs"));
        assert!(top.items.iter().any(|i| i.label == "show collections"));

        let no_count = complete_sql("db.", 3, &mongo_schemas, EngineKind::MongoDb);
        assert!(
            no_count
                .items
                .iter()
                .any(|i| i.label == "logs" && i.detail == "Collection · 1 fields")
        );

        // Cursor outside '(' does not suggest BSON fields, suggests top-level/snippets
        let outside = complete_sql("db.logs.find", 12, &mongo_schemas, EngineKind::MongoDb);
        assert!(
            !outside
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Column)
        );

        let empty_mongo = complete_sql("", 0, &mongo_schemas, EngineKind::MongoDb);
        assert!(
            empty_mongo
                .items
                .iter()
                .any(|i| i.label == "db.logs.find({})")
        );
    }

    #[test]
    fn extra_dialect_symbols_merge_into_completions_and_hover() {
        let extra = ExtraDialectSymbols {
            keywords: vec!["QUALIFY_CUSTOM".to_string(), "SELECT".to_string()],
            functions: vec![(
                "HLL_COUNT_DISTINCT()".to_string(),
                "HyperLogLog distinct estimate".to_string(),
            )],
            live_templates: vec![
                LiveTemplate {
                    trigger: "top10".to_string(),
                    body: "SELECT * FROM  LIMIT 10;".to_string(),
                    description: "Quick top-10 preview".to_string(),
                },
                LiveTemplate {
                    trigger: "sel".to_string(),
                    body: "SELECT id FROM ".to_string(),
                    description: "Custom override of sel".to_string(),
                },
            ],
        };

        let tpl_res = complete_sql_with_extensions("top", 3, &[], EngineKind::Postgres, &extra);
        let top10 = tpl_res
            .items
            .iter()
            .find(|i| i.label.starts_with("top10"))
            .expect("custom live template should be suggested");
        assert_eq!(top10.insert_text, "SELECT * FROM  LIMIT 10;");
        assert_eq!(top10.kind, CompletionKind::InsertSnippet);

        let override_res =
            complete_sql_with_extensions("sel", 3, &[], EngineKind::Postgres, &extra);
        let sel = override_res
            .items
            .iter()
            .find(|i| i.label.starts_with("sel  →"))
            .expect("overridden live template should be suggested");
        assert_eq!(sel.insert_text, "SELECT id FROM ");
        assert!(!builtin_sql_live_templates().is_empty());

        let sql = "SELECT hll_";
        let res = complete_sql_with_extensions(sql, sql.len(), &[], EngineKind::Postgres, &extra);
        let hll = res
            .items
            .iter()
            .find(|i| i.label == "HLL_COUNT_DISTINCT()")
            .expect("plugin function should be suggested");
        assert_eq!(hll.kind, CompletionKind::Function);
        assert_eq!(hll.detail, "HyperLogLog distinct estimate");

        let kw_sql = "SELECT * FROM t QUALIFY_";
        let kw_res =
            complete_sql_with_extensions(kw_sql, kw_sql.len(), &[], EngineKind::Postgres, &extra);
        assert!(
            kw_res
                .items
                .iter()
                .any(|i| i.label == "QUALIFY_CUSTOM" && i.kind == CompletionKind::Keyword)
        );

        let hover_fn =
            hover_sql_with_extensions("SELECT HLL_COUNT_DISTINCT(id) FROM t", 12, &[], &extra)
                .expect("hover for plugin function");
        assert!(hover_fn.markdown.contains("HyperLogLog distinct estimate"));

        let hover_kw = hover_sql_with_extensions("SELECT 1 QUALIFY_CUSTOM", 14, &[], &extra)
            .expect("hover for plugin keyword");
        assert!(hover_kw.markdown.contains("QUALIFY_CUSTOM"));
    }

    #[test]
    fn schema_scoped_autocomplete_hover_and_does_not_exist_errors() {
        let schemas = vec![
            SchemaInfo {
                name: "public".into(),
                tables: vec![TableInfo {
                    schema: "public".into(),
                    name: "users".into(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "id".into(),
                            data_type: "bigint".into(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "email".into(),
                            data_type: "text".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                }]
                .into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
            SchemaInfo {
                name: "billing".into(),
                tables: vec![TableInfo {
                    schema: "billing".into(),
                    name: "invoices".into(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "invoice_id".into(),
                            data_type: "bigint".into(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "amount".into(),
                            data_type: "numeric".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                }]
                .into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
        ];
        let extra = ExtraDialectSymbols::default();

        // 1. Unqualified FROM completion in `public` suggests `users`, NOT `invoices`
        let sql_from = "SELECT * FROM ";
        let res = complete_sql_in_schema(
            sql_from,
            sql_from.len(),
            &schemas,
            Some("public"),
            EngineKind::Postgres,
            &extra,
        );
        let labels: Vec<&str> = res.items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"users"));
        assert!(!labels.contains(&"invoices"), "got unexpected {labels:?}");
        // Schema names remain available for explicit qualification
        assert!(labels.contains(&"billing"));

        // 2. Explicit `billing.` completion still works when active schema is `public`
        let sql_qual = "SELECT * FROM billing.";
        let qual_res = complete_sql_in_schema(
            sql_qual,
            sql_qual.len(),
            &schemas,
            Some("public"),
            EngineKind::Postgres,
            &extra,
        );
        assert!(qual_res.items.iter().any(|i| i.label == "invoices"));

        // 3. Unqualified table from another schema is an Error ("does not exist in schema 'public'")
        let bad_tbl = diagnose_sql_in_schema(
            "SELECT * FROM invoices;",
            EngineKind::Postgres,
            &schemas,
            Some("public"),
        );
        assert_eq!(bad_tbl.len(), 1);
        assert_eq!(bad_tbl[0].severity, DiagSeverity::Error);
        assert!(
            bad_tbl[0]
                .message
                .contains("does not exist in schema 'public'")
        );
        assert!(bad_tbl[0].message.contains("billing"));

        // 4. Explicit schema-qualified table in current database passes with no errors
        let ok_qual = diagnose_sql_in_schema(
            "SELECT invoice_id, amount FROM billing.invoices;",
            EngineKind::Postgres,
            &schemas,
            Some("public"),
        );
        assert!(ok_qual.is_empty(), "unexpected diags: {ok_qual:?}");

        // 5. Missing schema produces error
        let bad_schema = diagnose_sql_in_schema(
            "SELECT * FROM ghost_schema.users;",
            EngineKind::Postgres,
            &schemas,
            Some("public"),
        );
        assert!(
            bad_schema
                .iter()
                .any(|d| d.severity == DiagSeverity::Error && d.message.contains("ghost_schema"))
        );

        // 6. Missing column (qualified and unqualified) produces Error
        let bad_col = diagnose_sql_in_schema(
            "SELECT u.id, u.nonexistent, missing_col FROM users u;",
            EngineKind::Postgres,
            &schemas,
            Some("public"),
        );
        assert_eq!(bad_col.len(), 2, "got {bad_col:?}");
        assert!(bad_col.iter().all(|d| d.severity == DiagSeverity::Error));
        assert!(bad_col.iter().any(|d| d.message.contains("nonexistent")));
        assert!(bad_col.iter().any(|d| d.message.contains("missing_col")));

        // 7. Valid aliases, ORDER BY alias, constants, and CTEs produce zero errors
        let valid_queries = [
            "SELECT id, email AS user_email FROM users ORDER BY user_email;",
            "SELECT id FROM users WHERE email IS NOT NULL AND id > 0 AND TRUE;",
            "WITH recent AS (SELECT id FROM users) SELECT * FROM recent;",
            "SELECT * FROM (SELECT id FROM users) sub;",
        ];
        for q in valid_queries {
            let diags = diagnose_sql_in_schema(q, EngineKind::Postgres, &schemas, Some("public"));
            assert!(diags.is_empty(), "false positive for `{q}`: {diags:?}");
        }

        // 8. Hover respects active_schema
        assert!(
            hover_sql_in_schema(
                "SELECT * FROM invoices;",
                16,
                &schemas,
                Some("public"),
                &extra
            )
            .is_none()
        );
        assert!(
            hover_sql_in_schema(
                "SELECT * FROM invoices;",
                16,
                &schemas,
                Some("billing"),
                &extra
            )
            .is_some()
        );
    }

    #[test]
    fn track3_lexer_cte_modern_clauses_utf16_and_live_templates() {
        // 1. Backticks, brackets, dollar-quoted strings
        let toks_my = tokenize_sql("SELECT `col``1` FROM `my_tbl`");
        assert_eq!(unquote(toks_my[1].text), "col``1");
        assert_eq!(unquote(toks_my[3].text), "my_tbl");

        let toks_ms = tokenize_sql("SELECT [col]]1] FROM [dbo].[users]");
        assert_eq!(unquote(toks_ms[1].text), "col]]1");
        assert_eq!(unquote(toks_ms[3].text), "dbo");

        let toks_pg = tokenize_sql("SELECT $fn$BEGIN; END;$fn$, $$hello$$");
        assert_eq!(toks_pg[1].text, "$fn$BEGIN; END;$fn$");
        assert_eq!(toks_pg[3].text, "$$hello$$");

        // 2. WITH RECURSIVE & explicit column list CTE extraction
        let rec_sql = "WITH RECURSIVE tree(node_id, parent_id) AS (SELECT 1, NULL UNION ALL SELECT node_id + 1, node_id FROM tree) SELECT * FROM tree";
        let cte_cols = extract_cte_columns(rec_sql);
        assert_eq!(
            cte_cols.get("tree"),
            Some(&vec!["node_id".to_string(), "parent_id".to_string()])
        );

        let rec_select = "WITH RECURSIVE nums AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM nums) SELECT n. FROM nums n";
        let cte_cols2 = extract_cte_columns(rec_select);
        assert_eq!(cte_cols2.get("nums"), Some(&vec!["n".to_string()]));

        // 3. UTF-16 byte_to_line_col for surrogate-pair emoji (2 UTF-16 code units, 4 UTF-8 bytes)
        let emoji_sql = "SELECT '🚀'x";
        let x_pos = emoji_sql.find('x').unwrap();
        assert_eq!(byte_to_line_col(emoji_sql, x_pos), (0, 11));

        // 4. Live template expansion with $END$, $1, ${1:default}, $TABLE$, $COLUMN$
        let exp1 = expand_live_template("SELECT * FROM $TABLE$ WHERE $COLUMN$ = $END$;");
        assert_eq!(exp1.text, "SELECT * FROM  WHERE  = ;");
        assert_eq!(exp1.tab_stops.len(), 2);
        assert_eq!(exp1.cursor_offset, 14);

        let exp2 = expand_live_template("SELECT ${1:id} FROM ${2:users}$END$");
        assert_eq!(exp2.text, "SELECT id FROM users");
        assert_eq!(exp2.tab_stops, vec![7..9, 15..20]);

        let exp3 = expand_live_template("BEGIN;$END$COMMIT;");
        assert_eq!(exp3.text, "BEGIN;COMMIT;");
        assert_eq!(exp3.cursor_offset, 6);

        let exp4 = expand_live_template("SELECT $1, $2");
        assert_eq!(exp4.text, "SELECT , ");
        assert_eq!(exp4.tab_stops, vec![7..7, 9..9]);

        // Dialect-aware built-in templates
        let pg_crt = builtin_sql_live_templates_for(EngineKind::Postgres)
            .into_iter()
            .find(|t| t.trigger == "crt")
            .unwrap();
        assert!(pg_crt.body.contains("BIGSERIAL"));
        let my_crt = builtin_sql_live_templates_for(EngineKind::MySql)
            .into_iter()
            .find(|t| t.trigger == "crt")
            .unwrap();
        assert!(my_crt.body.contains("AUTO_INCREMENT"));
        let sq_crt = builtin_sql_live_templates_for(EngineKind::Sqlite)
            .into_iter()
            .find(|t| t.trigger == "crt")
            .unwrap();
        assert!(sq_crt.body.contains("AUTOINCREMENT"));
        let ms_crt = builtin_sql_live_templates_for(EngineKind::MsSql)
            .into_iter()
            .find(|t| t.trigger == "crt")
            .unwrap();
        assert!(ms_crt.body.contains("IDENTITY(1,1)"));
        let or_crt = builtin_sql_live_templates_for(EngineKind::Oracle)
            .into_iter()
            .find(|t| t.trigger == "crt")
            .unwrap();
        assert!(or_crt.body.contains("GENERATED BY DEFAULT AS IDENTITY"));
        let ch_crt = builtin_sql_live_templates_for(EngineKind::ClickHouse)
            .into_iter()
            .find(|t| t.trigger == "crt")
            .unwrap();
        assert!(ch_crt.body.contains("MergeTree()"));

        // 5. Modern clause completions: OVER (PARTITION BY), WINDOW, QUALIFY, MERGE, LATERAL, sub-clause live templates
        let schemas = sample_schemas();
        let empty = ExtraDialectSymbols::default();

        let over_sql = "SELECT ROW_NUMBER() OVER (PAR";
        let over_res = complete_sql_in_schema(
            over_sql,
            over_sql.len(),
            &schemas,
            Some("main"),
            EngineKind::Postgres,
            &empty,
        );
        assert!(
            over_res.items.iter().any(|i| i.label == "PARTITION BY"),
            "expected PARTITION BY inside OVER(), got {:?}",
            over_res.items.iter().map(|i| &i.label).collect::<Vec<_>>()
        );

        let qual_sql = "SELECT id FROM organizations QUALIFY ROW";
        let qual_res = complete_sql_in_schema(
            qual_sql,
            qual_sql.len(),
            &schemas,
            Some("main"),
            EngineKind::Snowflake,
            &empty,
        );
        assert!(
            qual_res.items.iter().any(|i| i.label.contains("ROW")),
            "expected QUALIFY completions, got {:?}",
            qual_res.items.iter().map(|i| &i.label).collect::<Vec<_>>()
        );

        let merge_sql = "MERGE INTO ";
        let merge_res = complete_sql_in_schema(
            merge_sql,
            merge_sql.len(),
            &schemas,
            Some("main"),
            EngineKind::Postgres,
            &empty,
        );
        assert!(
            merge_res.items.iter().any(|i| i.label == "organizations"),
            "expected table after MERGE INTO"
        );

        let win_sql = "SELECT id FROM organizations WINDOW w AS (";
        let win_res = complete_sql_in_schema(
            win_sql,
            win_sql.len(),
            &schemas,
            Some("main"),
            EngineKind::Postgres,
            &empty,
        );
        assert!(!win_res.items.is_empty());

        let from_lat = "SELECT * FROM organizations o LAT";
        let lat_res = complete_sql_in_schema(
            from_lat,
            from_lat.len(),
            &schemas,
            Some("main"),
            EngineKind::Postgres,
            &empty,
        );
        assert!(
            lat_res.items.iter().any(|i| i.label == "LATERAL"),
            "expected LATERAL completion"
        );

        // Live template available inside sub-clause (not just Clause::Start)
        let sub_tpl = "SELECT * FROM (sel";
        let sub_res = complete_sql_in_schema(
            sub_tpl,
            sub_tpl.len(),
            &schemas,
            Some("main"),
            EngineKind::Postgres,
            &empty,
        );
        assert!(
            sub_res
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::InsertSnippet),
            "expected live template inside sub-clause, got {:?}",
            sub_res.items.iter().map(|i| &i.label).collect::<Vec<_>>()
        );

        // T-SQL GO separator respected by statement_at_offset_for in complete_sql_in_schema
        let tsql_multi = "SELECT 1\nGO\nSELECT o. FROM organizations o";
        let tsql_res = complete_sql_in_schema(
            tsql_multi,
            tsql_multi.find("o.").unwrap() + 2,
            &schemas,
            Some("main"),
            EngineKind::MsSql,
            &empty,
        );
        assert!(
            tsql_res.items.iter().any(|i| i.label == "id"),
            "expected T-SQL scoped completion after GO"
        );

        let ins_val = "INSERT INTO organizations (id) VALUES (1) ";
        let ins_res = complete_sql_in_schema(
            ins_val,
            ins_val.len(),
            &schemas,
            Some("main"),
            EngineKind::Postgres,
            &empty,
        );
        assert!(
            ins_res.items.iter().any(|i| i.label == "ON CONFLICT")
                && ins_res.items.iter().any(|i| i.label == "RETURNING"),
            "expected ON CONFLICT and RETURNING after INSERT VALUES, got {:?}",
            ins_res.items.iter().map(|i| &i.label).collect::<Vec<_>>()
        );
        let ins_on = "INSERT INTO organizations (id) VALUES (1) ON ";
        let ins_on_res = complete_sql_in_schema(
            ins_on,
            ins_on.len(),
            &schemas,
            Some("main"),
            EngineKind::Postgres,
            &empty,
        );
        assert!(
            ins_on_res.items.iter().any(|i| i.label == "CONFLICT"),
            "expected CONFLICT after INSERT VALUES ... ON, got {:?}",
            ins_on_res
                .items
                .iter()
                .map(|i| &i.label)
                .collect::<Vec<_>>()
        );
    }
}

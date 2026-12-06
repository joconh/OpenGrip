use crate::{analyze_sql, dialect_for, statement_at_offset, statement_ranges};
use opengrip_core::{EngineKind, SchemaInfo, TableInfo};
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
    bound_tables: Vec<BoundTable<'a>>,
    raw_table_refs: Vec<(String, usize, usize)>,
}

const SQL_KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "LEFT JOIN",
    "INNER JOIN",
    "RIGHT JOIN",
    "FULL OUTER JOIN",
    "ON",
    "AND",
    "OR",
    "NOT",
    "IN",
    "IS NULL",
    "IS NOT NULL",
    "GROUP BY",
    "ORDER BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "DISTINCT",
    "AS",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "WITH",
    "INSERT INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE FROM",
    "RETURNING",
    "UNION",
    "UNION ALL",
    "EXPLAIN ANALYZE",
    "CREATE TABLE",
    "ALTER TABLE",
    "ASC",
    "DESC",
];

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

const SQL_FUNCTIONS: &[(&str, &str)] = &[
    ("COUNT(*)", "Aggregate row count"),
    ("SUM()", "Sum of numeric values"),
    ("AVG()", "Average of numeric values"),
    ("MIN()", "Minimum value"),
    ("MAX()", "Maximum value"),
    ("COALESCE()", "First non-NULL expression"),
    ("NULLIF()", "Returns NULL if two arguments are equal"),
    ("LOWER()", "Lowercase string"),
    ("UPPER()", "Uppercase string"),
    ("LENGTH()", "String length"),
    ("NOW()", "Current timestamp"),
    ("DATE_TRUNC()", "Truncate timestamp to precision"),
    ("JSONB_AGG()", "Aggregate values into a JSONB array"),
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
        // Single punctuation char
        let start = i;
        i += 1;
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
        .unwrap_or(ident)
}

fn find_table<'a>(
    schemas: &'a [SchemaInfo],
    schema_hint: Option<&str>,
    table_name: &str,
) -> Option<&'a TableInfo> {
    for schema in schemas {
        if let Some(sh) = schema_hint {
            if !schema.name.eq_ignore_ascii_case(sh) {
                continue;
            }
        }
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

fn extract_scope<'a>(sql: &str, schemas: &'a [SchemaInfo]) -> QueryScope<'a> {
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
            // Skip subqueries `(SELECT ...)`
            if toks[cur].text == "(" {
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

                if let Some(table_info) = find_table(schemas, schema_hint, table_name) {
                    if !scope.bound_tables.iter().any(|b| {
                        b.alias.eq_ignore_ascii_case(&alias) && b.table.name == table_info.name
                    }) {
                        scope.bound_tables.push(BoundTable {
                            alias,
                            table: table_info,
                        });
                    }
                }
            }
        }
        idx += 1;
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
pub fn complete_sql(sql: &str, cursor_byte: usize, schemas: &[SchemaInfo]) -> CompletionResult {
    let clamped = cursor_byte.min(sql.len());
    let before = &sql[..clamped];

    // Find current word prefix
    let word_start = before
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map(|pos| pos + 1)
        .unwrap_or(0);
    let prefix = &before[word_start..];
    let prefix_lower = prefix.to_ascii_lowercase();

    let active_stmt = statement_at_offset(sql, clamped);
    let scope = extract_scope(active_stmt, schemas);

    // Check if we're right after a dot (`alias.` / `table.` / `schema.`)
    if word_start > 0 && before.as_bytes()[word_start - 1] == b'.' {
        let dot_pos = word_start - 1;
        let left_before_dot = &before[..dot_pos];
        let qual_start = left_before_dot
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '"'))
            .map(|p| p + 1)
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
            .or_else(|| find_table(schemas, None, qualifier));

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
    let prev2_kw = toks_before
        .iter()
        .rev()
        .nth(1)
        .map(|t| t.text.to_ascii_uppercase())
        .unwrap_or_default();

    let mut items = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 0. DataGrip-style INSERT INTO full-fields completions
    if let Some(insert_ctx) = detect_insert_context(&toks_before, schemas) {
        match insert_ctx {
            InsertContext::AfterInto => {
                for schema in schemas {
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

    // 1. Automatic Foreign-Key JOIN ON suggestions
    if prev_kw == "ON"
        || prev2_kw == "JOIN"
        || (prev_kw == "JOIN" && !scope.bound_tables.is_empty())
    {
        if scope.bound_tables.len() >= 2 {
            let newest = &scope.bound_tables[scope.bound_tables.len() - 1];
            for other in &scope.bound_tables[..scope.bound_tables.len() - 1] {
                for (expr, desc) in fk_join_expressions(newest, other) {
                    let insert = if prev_kw == "ON" {
                        expr.clone()
                    } else {
                        format!("ON {expr}")
                    };
                    if matches_prefix(&insert, &prefix_lower) && seen.insert(insert.clone()) {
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
    }

    // 2. FROM / JOIN table context
    let expecting_table = matches!(prev_kw.as_str(), "FROM" | "JOIN" | "INTO" | "UPDATE");
    if expecting_table {
        for cte in &scope.ctes {
            if matches_prefix(cte, &prefix_lower) && seen.insert(cte.to_lowercase()) {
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
        for schema in schemas {
            for tbl in &schema.tables {
                if matches_prefix(&tbl.name, &prefix_lower)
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
    }

    // 3. In-scope columns
    if !expecting_table {
        let multi = scope.bound_tables.len() > 1;
        for bound in &scope.bound_tables {
            for col in &bound.table.columns {
                let label = if multi {
                    format!("{}.{}", bound.alias, col.name)
                } else {
                    col.name.clone()
                };
                if (matches_prefix(&col.name, &prefix_lower)
                    || matches_prefix(&label, &prefix_lower))
                    && seen.insert(label.to_lowercase())
                {
                    items.push(SqlCompletion {
                        label: label.clone(),
                        insert_text: label,
                        kind: CompletionKind::Column,
                        detail: format_column_detail(bound.table, col),
                        documentation: Some(column_hover_markdown(bound.table, col)),
                        sort_priority: 1,
                    });
                }
            }
        }

        // Also offer tables & CTEs
        for cte in &scope.ctes {
            if matches_prefix(cte, &prefix_lower) && seen.insert(cte.to_lowercase()) {
                items.push(SqlCompletion {
                    label: cte.clone(),
                    insert_text: cte.clone(),
                    kind: CompletionKind::Cte,
                    detail: "CTE".to_string(),
                    documentation: None,
                    sort_priority: 2,
                });
            }
        }
        for schema in schemas {
            for tbl in &schema.tables {
                if matches_prefix(&tbl.name, &prefix_lower) && seen.insert(tbl.name.to_lowercase())
                {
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
                        sort_priority: 2,
                    });
                }
            }
        }
    }

    // 3b. SQL Live Templates (DataGrip-style abbreviations like `sel`, `cte`, `upd`, `crt`)
    if !prefix_lower.is_empty() && !expecting_table {
        for &(abbrev, body, desc) in SQL_LIVE_TEMPLATES {
            if matches_prefix(abbrev, &prefix_lower) && seen.insert(format!("tpl:{abbrev}")) {
                items.push(SqlCompletion {
                    label: format!("{abbrev}  →  {}", body.lines().next().unwrap_or(body)),
                    insert_text: body.to_string(),
                    kind: CompletionKind::InsertSnippet,
                    detail: desc.to_string(),
                    documentation: Some(format!("```sql\n{body}\n```")),
                    sort_priority: 2,
                });
            }
        }
    }

    // 4. SQL functions & keywords
    for &(func, desc) in SQL_FUNCTIONS {
        if matches_prefix(func, &prefix_lower) && seen.insert(func.to_lowercase()) {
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
    for &kw in SQL_KEYWORDS {
        if matches_prefix(kw, &prefix_lower) && seen.insert(kw.to_lowercase()) {
            items.push(SqlCompletion {
                label: kw.to_string(),
                insert_text: kw.to_string(),
                kind: CompletionKind::Keyword,
                detail: "SQL keyword".to_string(),
                documentation: None,
                sort_priority: 4,
            });
        }
    }

    items.sort_by(|a, b| {
        a.sort_priority
            .cmp(&b.sort_priority)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    items.truncate(40);

    CompletionResult {
        replace_start: word_start,
        items,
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

    let table = find_table(schemas, schema_hint, table_name)?;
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
    if schemas.is_empty() || sql.is_empty() {
        return None;
    }
    let clamped = cursor_byte.min(sql.len());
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
    let active_stmt = statement_at_offset(sql, clamped);
    let scope = extract_scope(active_stmt, schemas);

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
        {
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
        if let Some(tbl) = find_table(schemas, Some(qualifier), word) {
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
    if let Some(tbl) = find_table(schemas, None, word) {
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

    None
}

fn table_hover_markdown(tbl: &TableInfo) -> String {
    let mut out = format!("**{}** `{}`", tbl.qualified_name(), tbl.kind.badge());
    if let Some(n) = tbl.row_estimate {
        out.push_str(&format!(" · ~{n} rows"));
    }
    out.push_str("\n\n");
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

    if let Some(fk) = tbl.foreign_key_for_column(&col.name) {
        out.push_str(&format!(
            "\n\nForeign Key: `{}.{}` → `{}.{}`",
            tbl.name, fk.column, fk.target_table, fk.target_column
        ));
    }
    out
}

/// Produce inline SQL diagnostics (syntax errors, safety warnings, and unknown table warnings).
pub fn diagnose_sql(sql: &str, engine: EngineKind, schemas: &[SchemaInfo]) -> Vec<SqlDiagnostic> {
    let mut diags = Vec::new();
    let dialect = dialect_for(engine);
    let ranges = statement_ranges(sql);

    let known_tables: HashMap<String, &TableInfo> = schemas
        .iter()
        .flat_map(|s| s.tables.iter())
        .flat_map(|t| {
            vec![
                (t.name.to_ascii_lowercase(), t),
                (t.qualified_name().to_ascii_lowercase(), t),
            ]
        })
        .collect();

    for range in ranges {
        let stmt_slice = &sql[range.clone()];
        let trimmed = stmt_slice.trim();
        if trimmed.is_empty() {
            continue;
        }
        let leading_ws = stmt_slice.len() - stmt_slice.trim_start().len();
        let stmt_abs_start = range.start + leading_ws;

        // 1. Syntax check with sqlparser
        if let Err(err) = Parser::parse_sql(dialect.as_ref(), trimmed) {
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

        // 3. Unknown table reference check (only when schemas are loaded)
        if !known_tables.is_empty() {
            let scope = extract_scope(trimmed, schemas);
            let cte_set: HashSet<String> =
                scope.ctes.iter().map(|c| c.to_ascii_lowercase()).collect();
            for (raw_ref, rel_start, rel_end) in scope.raw_table_refs {
                let lower = raw_ref.to_ascii_lowercase();
                let bare = lower.rsplit('.').next().unwrap_or(&lower);
                if !known_tables.contains_key(&lower)
                    && !known_tables.contains_key(bare)
                    && !cte_set.contains(bare)
                    && !lower.starts_with("pg_")
                    && !lower.starts_with("information_schema.")
                    && !lower.starts_with("sqlite_")
                {
                    let (sl, sc) = byte_to_line_col(sql, stmt_abs_start + rel_start);
                    let (el, ec) = byte_to_line_col(sql, stmt_abs_start + rel_end);
                    diags.push(SqlDiagnostic {
                        start_line: sl,
                        start_col: sc,
                        end_line: el,
                        end_col: ec.max(sc + 1),
                        severity: DiagSeverity::Warning,
                        message: format!("Unknown table or view '{raw_ref}'"),
                    });
                }
            }
        }
    }

    diags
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
            col += 1;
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
                        },
                        ColumnInfo {
                            name: "name".to_string(),
                            data_type: "TEXT".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                        },
                    ],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(3),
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
                        },
                        ColumnInfo {
                            name: "org_id".to_string(),
                            data_type: "INTEGER".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                        },
                        ColumnInfo {
                            name: "slug".to_string(),
                            data_type: "TEXT".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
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
                },
            ],
            routines: vec![],
            sequences: vec![],
        }]
    }

    #[test]
    fn resolves_alias_dot_completions_even_mid_query() {
        let schemas = sample_schemas();
        let sql = "SELECT p. FROM projects p";
        let res = complete_sql(sql, 9, &schemas);
        let labels: Vec<&str> = res.items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"slug"));
        assert!(labels.contains(&"org_id"));
        assert!(!labels.contains(&"name"));
    }

    #[test]
    fn suggests_fk_join_on_expression() {
        let schemas = sample_schemas();
        let sql = "SELECT * FROM projects p JOIN organizations o ON ";
        let res = complete_sql(sql, sql.len(), &schemas);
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
        let res1 = complete_sql(sql1, sql1.len(), &schemas);
        assert!(res1.items.iter().any(|i| {
            i.kind == CompletionKind::InsertSnippet
                && i.insert_text == "projects (id, org_id, slug) VALUES (0, 0, '')"
        }));

        // 2. Right after `INSERT INTO projects `
        let sql2 = "INSERT INTO projects ";
        let res2 = complete_sql(sql2, sql2.len(), &schemas);
        assert_eq!(res2.items[0].kind, CompletionKind::InsertSnippet);
        assert_eq!(
            res2.items[0].insert_text,
            "(id, org_id, slug) VALUES (0, 0, '')"
        );

        // 3. Inside column list `INSERT INTO projects (id, `
        let sql3 = "INSERT INTO projects (id, ";
        let res3 = complete_sql(sql3, sql3.len(), &schemas);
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
}

use anyhow::Result;
use gpui_kit::component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_kit::component::input::{
    CompletionProvider, DocumentRangeSemanticTokensProvider, EditorState, FoldRange, HoverProvider,
    Rope,
};
use gpui_kit::*;
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    Documentation, Hover, HoverContents, MarkupContent, MarkupKind, Position, Range, SemanticToken,
    SemanticTokenType, SemanticTokens, SemanticTokensLegend, TextEdit,
};
use opengrip_core::{EngineKind, SchemaInfo};
use opengrip_sql::{
    CompletionKind, DiagSeverity, ExtraDialectSymbols, LiveTemplate, complete_sql_in_schema,
    detect_sql_fold_regions, hover_sql_in_schema, statement_ranges_for,
};
use opengrip_storage::OpenGripPlugin;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

pub type SharedSchemas = Arc<RwLock<Vec<SchemaInfo>>>;
pub type SharedActiveSchema = Arc<RwLock<Option<String>>>;
pub type SharedEngine = Arc<RwLock<EngineKind>>;
pub type SharedPlugins = Arc<RwLock<Vec<OpenGripPlugin>>>;
pub type SharedLiveTemplates = Arc<RwLock<Vec<LiveTemplate>>>;

#[derive(Clone)]
pub struct SqlLspProvider {
    schemas: SharedSchemas,
    active_schema: SharedActiveSchema,
    engine: SharedEngine,
    plugins: SharedPlugins,
    live_templates: SharedLiveTemplates,
}

impl SqlLspProvider {
    #[allow(dead_code)]
    pub fn new(schemas: SharedSchemas, engine: SharedEngine) -> Self {
        Self::with_plugins_and_templates(
            schemas,
            Arc::new(RwLock::new(None)),
            engine,
            Arc::new(RwLock::new(Vec::new())),
            Arc::new(RwLock::new(Vec::new())),
        )
    }

    #[allow(dead_code)]
    pub fn with_plugins(
        schemas: SharedSchemas,
        engine: SharedEngine,
        plugins: SharedPlugins,
    ) -> Self {
        Self::with_plugins_and_templates(
            schemas,
            Arc::new(RwLock::new(None)),
            engine,
            plugins,
            Arc::new(RwLock::new(Vec::new())),
        )
    }

    pub fn with_plugins_and_templates(
        schemas: SharedSchemas,
        active_schema: SharedActiveSchema,
        engine: SharedEngine,
        plugins: SharedPlugins,
        live_templates: SharedLiveTemplates,
    ) -> Self {
        Self {
            schemas,
            active_schema,
            engine,
            plugins,
            live_templates,
        }
    }

    /// Create a per-tab provider sharing schemas/plugins/templates while binding
    /// independent `active_schema` and `engine` locks for the tab.
    pub fn with_tab_context(
        &self,
        active_schema: SharedActiveSchema,
        engine: SharedEngine,
    ) -> Self {
        Self {
            schemas: Arc::clone(&self.schemas),
            active_schema,
            engine,
            plugins: Arc::clone(&self.plugins),
            live_templates: Arc::clone(&self.live_templates),
        }
    }
}

/// Convert a UTF-8 byte offset inside `text` to an LSP UTF-16 `(line, character)` `Position`.
pub fn byte_to_lsp_position(text: &str, byte_offset: usize) -> Position {
    let clamped = text.floor_char_boundary(byte_offset.min(text.len()));
    let mut line = 0u32;
    let mut col = 0u32;
    for ch in text[..clamped].chars() {
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += ch.len_utf16() as u32;
        }
    }
    Position::new(line, col)
}

/// Returns true if a plugin's `DialectExtension.engine` string applies to `engine`.
pub fn plugin_engine_matches(ext_engine: &str, engine: EngineKind) -> bool {
    let raw = ext_engine.trim().to_ascii_lowercase();
    if raw.is_empty() || raw == "*" || raw == "all" {
        return true;
    }
    if raw == engine.display_name().to_ascii_lowercase()
        || raw == engine.short_tag().to_ascii_lowercase()
    {
        return true;
    }
    match engine {
        EngineKind::Postgres => matches!(raw.as_str(), "postgres" | "postgresql" | "pg" | "psql"),
        EngineKind::MySql => matches!(raw.as_str(), "mysql" | "mariadb" | "mysql/mariadb"),
        EngineKind::Sqlite => matches!(raw.as_str(), "sqlite" | "sqlite3"),
        EngineKind::DuckDb => matches!(raw.as_str(), "duckdb" | "duck"),
        EngineKind::ClickHouse => matches!(raw.as_str(), "clickhouse" | "ch"),
        EngineKind::Oracle => matches!(raw.as_str(), "oracle" | "oracledb"),
        EngineKind::LibSql => matches!(raw.as_str(), "libsql" | "turso" | "libsql/turso"),
        EngineKind::MsSql => matches!(
            raw.as_str(),
            "mssql" | "sqlserver" | "sql server" | "tsql" | "t-sql"
        ),
        EngineKind::Snowflake => matches!(raw.as_str(), "snowflake"),
        EngineKind::BigQuery => matches!(raw.as_str(), "bigquery" | "google bigquery" | "bq"),
        EngineKind::Redis => matches!(raw.as_str(), "redis"),
        EngineKind::MongoDb => matches!(raw.as_str(), "mongodb" | "mongo" | "mongo_db"),
    }
}

/// Collect all plugin keywords and functions matching the active database engine.
pub fn collect_plugin_symbols_for_engine(
    plugins: &[OpenGripPlugin],
    engine: EngineKind,
) -> ExtraDialectSymbols {
    let mut symbols = ExtraDialectSymbols::default();
    for plugin in plugins {
        for ext in &plugin.dialect_extensions {
            if plugin_engine_matches(&ext.engine, engine) {
                symbols.keywords.extend(ext.extra_keywords.iter().cloned());
                symbols
                    .functions
                    .extend(ext.extra_functions.iter().cloned());
            }
        }
    }
    symbols
}

fn build_completion_items(
    items: Vec<opengrip_sql::SqlCompletion>,
    replace_range: Range,
) -> Vec<CompletionItem> {
    items
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let kind = match item.kind {
                CompletionKind::Column => CompletionItemKind::FIELD,
                CompletionKind::Table => CompletionItemKind::CLASS,
                CompletionKind::View => CompletionItemKind::INTERFACE,
                CompletionKind::Schema => CompletionItemKind::MODULE,
                CompletionKind::Cte => CompletionItemKind::STRUCT,
                CompletionKind::JoinSnippet | CompletionKind::InsertSnippet => {
                    CompletionItemKind::SNIPPET
                }
                CompletionKind::Function => CompletionItemKind::FUNCTION,
                CompletionKind::Keyword => CompletionItemKind::KEYWORD,
            };

            CompletionItem {
                label: item.label,
                kind: Some(kind),
                detail: Some(item.detail),
                documentation: item.documentation.map(|md| {
                    Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: md,
                    })
                }),
                sort_text: Some(format!("{:02}-{:03}", item.sort_priority, idx)),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    range: replace_range,
                    new_text: item.insert_text,
                })),
                ..Default::default()
            }
        })
        .collect()
}

impl CompletionProvider for SqlLspProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _trigger: CompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let schemas_arc = Arc::clone(&self.schemas);
        let active_schema_arc = Arc::clone(&self.active_schema);
        let engine_arc = Arc::clone(&self.engine);
        let plugins_arc = Arc::clone(&self.plugins);
        let live_templates_arc = Arc::clone(&self.live_templates);
        let sql = text.to_string();

        cx.background_executor().spawn(async move {
            let schemas = schemas_arc
                .read()
                .map(|guard| guard.clone())
                .unwrap_or_default();
            let active_schema = active_schema_arc
                .read()
                .map(|guard| guard.clone())
                .unwrap_or(None);
            let engine = engine_arc
                .read()
                .map(|guard| *guard)
                .unwrap_or(EngineKind::Postgres);
            let mut extra = plugins_arc
                .read()
                .map(|guard| collect_plugin_symbols_for_engine(&guard, engine))
                .unwrap_or_default();
            if let Ok(tpls) = live_templates_arc.read() {
                extra.live_templates = tpls.clone();
            }
            let result = complete_sql_in_schema(
                &sql,
                offset,
                &schemas,
                active_schema.as_deref(),
                engine,
                &extra,
            );
            let start_pos = byte_to_lsp_position(&sql, result.replace_start);
            let end_pos = byte_to_lsp_position(&sql, offset);
            let replace_range = Range::new(start_pos, end_pos);
            let items = build_completion_items(result.items, replace_range);
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        new_text == "."
            || new_text == " "
            || new_text == "("
            || new_text == ","
            || new_text
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    }
}

impl HoverProvider for SqlLspProvider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        let schemas_arc = Arc::clone(&self.schemas);
        let active_schema_arc = Arc::clone(&self.active_schema);
        let engine_arc = Arc::clone(&self.engine);
        let plugins_arc = Arc::clone(&self.plugins);
        let live_templates_arc = Arc::clone(&self.live_templates);
        let sql = text.to_string();

        cx.background_executor().spawn(async move {
            let schemas = schemas_arc
                .read()
                .map(|guard| guard.clone())
                .unwrap_or_default();
            let active_schema = active_schema_arc
                .read()
                .map(|guard| guard.clone())
                .unwrap_or(None);
            let engine = engine_arc
                .read()
                .map(|guard| *guard)
                .unwrap_or(EngineKind::Postgres);
            let mut extra = plugins_arc
                .read()
                .map(|guard| collect_plugin_symbols_for_engine(&guard, engine))
                .unwrap_or_default();
            if let Ok(tpls) = live_templates_arc.read() {
                extra.live_templates = tpls.clone();
            }
            let hover =
                hover_sql_in_schema(&sql, offset, &schemas, active_schema.as_deref(), &extra).map(
                    |h| Hover {
                        contents: HoverContents::Markup(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value: h.markdown,
                        }),
                        range: None,
                    },
                );
            Ok(hover)
        })
    }
}

fn is_redis_option_keyword(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "EX" | "PX"
            | "EXAT"
            | "PXAT"
            | "NX"
            | "XX"
            | "KEEPTTL"
            | "GET"
            | "COUNT"
            | "MATCH"
            | "TYPE"
            | "WITHSCORES"
            | "LIMIT"
            | "BYSCORE"
            | "BYLEX"
            | "REV"
            | "CH"
            | "INCR"
            | "GT"
            | "LT"
            | "BEFORE"
            | "AFTER"
            | "ASC"
            | "DESC"
            | "ALPHA"
            | "STORE"
            | "WEIGHTS"
            | "AGGREGATE"
            | "SUM"
            | "MIN"
            | "MAX"
            | "STREAMS"
            | "BLOCK"
            | "GROUP"
            | "NOACK"
            | "MKSTREAM"
            | "NOMKSTREAM"
            | "MAXLEN"
            | "MINID"
            | "ASYNC"
            | "SYNC"
            | "LIST"
            | "SETNAME"
            | "GETNAME"
            | "KILL"
            | "PAUSE"
            | "UNPAUSE"
            | "RESET"
            | "STAT"
            | "KEYSPACE"
            | "SERVER"
            | "CLIENTS"
            | "MEMORY"
            | "REPLICATION"
            | "CPU"
            | "MODULES"
    )
}

fn tokenize_redis_line(line: &str) -> Vec<(usize, usize, u32)> {
    // Legend indices:
    // 0 = keyword (command), 1 = string, 2 = number, 3 = property (key), 4 = comment, 5 = function (option/flag)
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut token_idx = 0usize;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        // Comments (`# ...` or `-- ...`)
        if bytes[i] == b'#' || (bytes[i] == b'-' && i + 1 < len && bytes[i + 1] == b'-') {
            tokens.push((i, len, 4));
            break;
        }
        // Quoted strings
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push((start, i, 1));
            token_idx += 1;
            continue;
        }
        // Bare word
        let start = i;
        while i < len && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let word = &line[start..i];
        let kind = if token_idx == 0 {
            0 // Redis command -> keyword
        } else if word.parse::<f64>().is_ok()
            || word.eq_ignore_ascii_case("+inf")
            || word.eq_ignore_ascii_case("-inf")
            || word.eq_ignore_ascii_case("inf")
        {
            2 // number
        } else if is_redis_option_keyword(word) {
            5 // option / flag -> function
        } else if token_idx == 1 || word.contains(':') || word.contains('*') {
            3 // key / pattern -> property
        } else {
            1 // argument value -> string
        };
        tokens.push((start, i, kind));
        token_idx += 1;
    }

    tokens
}

fn build_redis_semantic_tokens(content: &str) -> SemanticTokens {
    let mut data = Vec::new();
    let mut prev_line = 0u32;
    let mut prev_col = 0u32;

    for (line_idx, line) in content.lines().enumerate() {
        let line_u32 = line_idx as u32;
        for (start_byte, end_byte, token_type) in tokenize_redis_line(line) {
            let start_col = line[..start_byte].encode_utf16().count() as u32;
            let length = line[start_byte..end_byte].encode_utf16().count() as u32;
            if length == 0 {
                continue;
            }
            let delta_line = line_u32 - prev_line;
            let delta_start = if delta_line == 0 {
                start_col.saturating_sub(prev_col)
            } else {
                start_col
            };
            data.push(SemanticToken {
                delta_line,
                delta_start,
                length,
                token_type,
                token_modifiers_bitset: 0,
            });
            prev_line = line_u32;
            prev_col = start_col;
        }
    }

    SemanticTokens {
        result_id: None,
        data,
    }
}

impl DocumentRangeSemanticTokensProvider for SqlLspProvider {
    fn legend(&self) -> SemanticTokensLegend {
        SemanticTokensLegend {
            token_types: vec![
                SemanticTokenType::KEYWORD,
                SemanticTokenType::STRING,
                SemanticTokenType::NUMBER,
                SemanticTokenType::PROPERTY,
                SemanticTokenType::COMMENT,
                SemanticTokenType::FUNCTION,
            ],
            token_modifiers: vec![],
        }
    }

    fn semantic_tokens(
        &self,
        text: &Rope,
        _range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<SemanticTokens>> {
        let engine = self
            .engine
            .read()
            .map(|guard| *guard)
            .unwrap_or(EngineKind::Postgres);
        if engine != EngineKind::Redis {
            return Task::ready(Ok(SemanticTokens::default()));
        }

        let content = text.to_string();
        cx.background_executor()
            .spawn(async move { Ok(build_redis_semantic_tokens(&content)) })
    }
}

/// Apply precomputed SQL diagnostics onto an `EditorState` (safe to run after background analysis).
pub fn apply_editor_diagnostics(
    editor: &mut EditorState,
    sql: &str,
    diags: Vec<opengrip_sql::SqlDiagnostic>,
) {
    let rope = Rope::from(sql);
    if let Some(set) = editor.diagnostics_mut() {
        set.reset(&rope);
        for d in diags {
            let severity = match d.severity {
                DiagSeverity::Error => DiagnosticSeverity::Error,
                DiagSeverity::Warning => DiagnosticSeverity::Warning,
            };
            let start = Position::new(d.start_line, d.start_col);
            let end = Position::new(d.end_line, d.end_col);
            set.push(
                Diagnostic::new(start..end, d.message)
                    .with_severity(severity)
                    .with_source("opengrip-sql"),
            );
        }
    }
}

/// Update inline diagnostics (syntax errors, safety warnings, missing tables/columns) on a SQL `EditorState`.
#[cfg(test)]
pub fn sync_editor_diagnostics(
    editor: &mut EditorState,
    engine: EngineKind,
    schemas: &[SchemaInfo],
    active_schema: Option<&str>,
) {
    let sql = editor.value().to_string();
    let diags = opengrip_sql::diagnose_sql_in_schema(&sql, engine, schemas, active_schema);
    apply_editor_diagnostics(editor, &sql, diags);
}

fn byte_offset_to_zero_based_line(sql: &str, offset: usize) -> usize {
    let clamped = offset.min(sql.len());
    sql.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Convert detected SQL fold regions (CTEs, parenthesized subqueries, `CASE ... END`,
/// and multi-line SQL statements) into sorted, unique-start 0-based `FoldRange`s
/// for `gpui-kit`'s native editor gutter folding controls.
pub fn compute_sql_fold_ranges(sql: &str, engine: EngineKind) -> Vec<FoldRange> {
    let mut by_start: BTreeMap<usize, usize> = BTreeMap::new();

    for region in detect_sql_fold_regions(sql) {
        let start = region.start_line.saturating_sub(1);
        let end = region.end_line.saturating_sub(1);
        if end > start {
            by_start
                .entry(start)
                .and_modify(|cur| *cur = (*cur).max(end))
                .or_insert(end);
        }
    }

    for range in statement_ranges_for(sql, engine) {
        let stmt = &sql[range.clone()];
        let trimmed_start_delta = stmt.len() - stmt.trim_start().len();
        let trimmed_end_delta = stmt.len() - stmt.trim_end().len();
        let start_byte = range.start + trimmed_start_delta;
        let end_byte = range.end.saturating_sub(trimmed_end_delta);
        if end_byte <= start_byte {
            continue;
        }
        let start = byte_offset_to_zero_based_line(sql, start_byte);
        let end = byte_offset_to_zero_based_line(sql, end_byte.saturating_sub(1));
        if end > start {
            by_start
                .entry(start)
                .and_modify(|cur| *cur = (*cur).max(end))
                .or_insert(end);
        }
    }

    by_start
        .into_iter()
        .map(|(start, end)| FoldRange::new(start, end))
        .collect()
}

/// Sync detected SQL fold regions into a GPUI `EditorState`'s native fold gutter.
pub fn sync_editor_fold_regions(
    editor: &mut EditorState,
    engine: EngineKind,
    cx: &mut Context<EditorState>,
) {
    let sql = editor.value().to_string();
    let ranges = compute_sql_fold_ranges(&sql, engine);
    editor.apply_highlighter_fold_candidates(ranges, cx);
}

#[cfg(test)]
mod tests {
    extern crate gpui_kit as gpui;

    use super::{
        SqlLspProvider, build_completion_items, build_redis_semantic_tokens,
        is_redis_option_keyword, sync_editor_diagnostics, tokenize_redis_line,
    };
    use gpui_kit::component::input::{
        CompletionProvider as _, DocumentRangeSemanticTokensProvider as _, EditorState,
        HoverProvider as _, Rope,
    };
    use lsp_types::{
        CompletionContext, CompletionItemKind, CompletionResponse, CompletionTriggerKind, Position,
        Range, SemanticTokenType,
    };
    use opengrip_core::{ColumnInfo, EngineKind, SchemaInfo, TableInfo, TableKind};
    use opengrip_sql::{CompletionKind, SqlCompletion};
    use std::sync::{Arc, RwLock};

    fn sample_schemas() -> Vec<SchemaInfo> {
        vec![SchemaInfo {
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
                        comment: Some("User ID".into()),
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
                row_estimate: Some(100),
                comment: Some("Application users".into()),
                check_constraints: Vec::new(),
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }]
    }

    #[test]
    fn redis_option_keywords_match_case_insensitively() {
        for kw in [
            "EX",
            "px",
            "NX",
            "XX",
            "KEEPTTL",
            "WITHSCORES",
            "LIMIT",
            "STREAMS",
            "MEMORY",
            "MODULES",
        ] {
            assert!(is_redis_option_keyword(kw), "{kw} should be an option");
        }
        for non_kw in ["SET", "GETS", "users:1", "hello", ""] {
            assert!(
                !is_redis_option_keyword(non_kw),
                "{non_kw} should not match"
            );
        }
    }

    #[test]
    fn tokenize_redis_line_handles_all_token_classes() {
        // Empty / whitespace
        assert!(tokenize_redis_line("   \t  ").is_empty());

        // Comment lines (`#` and `--`)
        assert_eq!(tokenize_redis_line("# full comment"), vec![(0, 14, 4)]);
        assert_eq!(tokenize_redis_line("  -- sql style"), vec![(2, 14, 4)]);

        // Command, key, quoted string with escapes, option, number, trailing comment
        let line = r#"SET user:1 "hello \"world\"" EX 60 NX # ttl"#;
        let toks = tokenize_redis_line(line);
        let kinds: Vec<(&str, u32)> = toks.iter().map(|&(s, e, k)| (&line[s..e], k)).collect();
        assert_eq!(
            kinds,
            vec![
                ("SET", 0),
                ("user:1", 3),
                (r#""hello \"world\"""#, 1),
                ("EX", 5),
                ("60", 2),
                ("NX", 5),
                ("# ttl", 4),
            ]
        );

        // Numbers, +/-inf, wildcard key pattern, single quotes, and plain value
        let line2 = "ZRANGEBYSCORE scores -inf +INF LIMIT 0 10 pattern:* 'single\\'q' bareval";
        let toks2: Vec<(&str, u32)> = tokenize_redis_line(line2)
            .into_iter()
            .map(|(s, e, k)| (&line2[s..e], k))
            .collect();
        assert_eq!(
            toks2,
            vec![
                ("ZRANGEBYSCORE", 0),
                ("scores", 3),
                ("-inf", 2),
                ("+INF", 2),
                ("LIMIT", 5),
                ("0", 2),
                ("10", 2),
                ("pattern:*", 3),
                (r#"'single\'q'"#, 1),
                ("bareval", 1),
            ]
        );

        // Unclosed quote terminates at end of line
        let unclosed = r#"SET k "unterminated"#;
        let toks3 = tokenize_redis_line(unclosed);
        assert_eq!(toks3.last(), Some(&(6, unclosed.len(), 1)));
    }

    #[test]
    fn build_completion_items_and_redis_semantic_tokens() {
        let range = Range::new(Position::new(0, 7), Position::new(0, 9));
        let raw = vec![
            (CompletionKind::Column, CompletionItemKind::FIELD),
            (CompletionKind::Table, CompletionItemKind::CLASS),
            (CompletionKind::View, CompletionItemKind::INTERFACE),
            (CompletionKind::Schema, CompletionItemKind::MODULE),
            (CompletionKind::Cte, CompletionItemKind::STRUCT),
            (CompletionKind::JoinSnippet, CompletionItemKind::SNIPPET),
            (CompletionKind::InsertSnippet, CompletionItemKind::SNIPPET),
            (CompletionKind::Function, CompletionItemKind::FUNCTION),
            (CompletionKind::Keyword, CompletionItemKind::KEYWORD),
        ];
        let sql_items: Vec<SqlCompletion> = raw
            .iter()
            .enumerate()
            .map(|(i, (kind, _))| SqlCompletion {
                label: format!("item_{i}"),
                insert_text: format!("ins_{i}"),
                detail: "detail".into(),
                documentation: if i == 0 { Some("**doc**".into()) } else { None },
                kind: *kind,
                sort_priority: i as u8,
            })
            .collect();
        let built = build_completion_items(sql_items, range);
        assert_eq!(built.len(), raw.len());
        for (item, (_, expected_kind)) in built.iter().zip(raw.iter()) {
            assert_eq!(item.kind, Some(*expected_kind));
            assert!(item.text_edit.is_some());
        }
        assert!(built[0].documentation.is_some());
        assert!(built[1].documentation.is_none());

        // Multi-line Redis semantic tokens compute delta_line and delta_start properly
        let tokens = build_redis_semantic_tokens("SET k 1\nGET k");
        assert_eq!(tokens.data.len(), 5);
        // Line 0: SET (0,0,3), k (0,4,1), 1 (0,2,1)
        assert_eq!(
            (
                tokens.data[0].delta_line,
                tokens.data[0].delta_start,
                tokens.data[0].length
            ),
            (0, 0, 3)
        );
        assert_eq!(
            (
                tokens.data[1].delta_line,
                tokens.data[1].delta_start,
                tokens.data[1].length
            ),
            (0, 4, 1)
        );
        assert_eq!(
            (
                tokens.data[2].delta_line,
                tokens.data[2].delta_start,
                tokens.data[2].length
            ),
            (0, 2, 1)
        );
        // Line 1: GET (1,0,3), k (0,4,1)
        assert_eq!(
            (
                tokens.data[3].delta_line,
                tokens.data[3].delta_start,
                tokens.data[3].length
            ),
            (1, 0, 3)
        );
        assert_eq!(
            (
                tokens.data[4].delta_line,
                tokens.data[4].delta_start,
                tokens.data[4].length
            ),
            (0, 4, 1)
        );
    }

    #[gpui::test]
    fn lsp_provider_completions_hover_semantic_tokens_and_editor_diagnostics(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let schemas = Arc::new(RwLock::new(sample_schemas()));
        let engine = Arc::new(RwLock::new(EngineKind::Postgres));
        let provider = SqlLspProvider::new(schemas.clone(), engine.clone());

        // Legend check
        let legend = provider.legend();
        assert_eq!(
            legend.token_types,
            vec![
                SemanticTokenType::KEYWORD,
                SemanticTokenType::STRING,
                SemanticTokenType::NUMBER,
                SemanticTokenType::PROPERTY,
                SemanticTokenType::COMMENT,
                SemanticTokenType::FUNCTION,
            ]
        );

        // Trigger characters check
        cx.update(|cx| {
            for ch in [".", " ", "(", ",", "a", "Z", "0", "_"] {
                assert!(
                    provider.is_completion_trigger(0, ch, cx),
                    "{ch:?} should trigger completion"
                );
            }
            for ch in ["", ";", "\n", ")"] {
                assert!(
                    !provider.is_completion_trigger(0, ch, cx),
                    "{ch:?} should not trigger completion"
                );
            }
        });

        // Create a live EditorState inside a test window and exercise diagnostics + LSP providers
        let (comp_task, hover_task, pg_tok_task) = {
            let tasks_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let tasks_ref = tasks_slot.clone();
            let _ = cx.add_window_view(|window, cx| {
                let mut ed = EditorState::new(window, cx)
                    .language("sql")
                    .default_value("DELETE FROM users;");

                // 1. Sync diagnostics on a warning query (DELETE without WHERE)
                sync_editor_diagnostics(
                    &mut ed,
                    EngineKind::Postgres,
                    &sample_schemas(),
                    Some("public"),
                );
                let warn_count = ed.diagnostics().map(|d| d.len()).unwrap_or(0);
                assert!(
                    warn_count > 0,
                    "DELETE without WHERE should produce a warning diagnostic"
                );

                // 2. Completions provider returns table/column suggestions
                let rope = Rope::from("SELECT u. FROM public.users u");
                let ctx = CompletionContext {
                    trigger_kind: CompletionTriggerKind::TRIGGER_CHARACTER,
                    trigger_character: Some(".".into()),
                };
                let comp_task = provider.completions(&rope, 9, ctx, window, cx);

                // 3. Hover provider returns markdown documentation for `users`
                let hover_rope = Rope::from("SELECT id FROM users;");
                let hover_task = provider.hover(&hover_rope, 16, window, cx);

                // 4. Semantic tokens empty for Postgres
                let pg_tok_task =
                    provider.semantic_tokens(&Rope::from("SET k 1"), 0..7, window, cx);

                *tasks_ref.borrow_mut() = Some((comp_task, hover_task, pg_tok_task));
                ed
            });
            tasks_slot.borrow_mut().take().unwrap()
        };
        let resp = resolve_test_task(cx, comp_task).expect("completions ok");
        match resp {
            CompletionResponse::Array(items) => {
                assert!(
                    items.iter().any(|i| i.label == "email" || i.label == "id"),
                    "expected columns from users table, got {:?}",
                    items.iter().map(|i| &i.label).collect::<Vec<_>>()
                );
            }
            _ => panic!("expected CompletionResponse::Array"),
        }
        let hover = resolve_test_task(cx, hover_task).expect("hover ok");
        assert!(hover.is_some(), "expected hover info on `users`");
        let pg_tokens = resolve_test_task(cx, pg_tok_task).expect("pg semantic tokens");
        assert!(pg_tokens.data.is_empty());

        // 5. Semantic tokens populated for Redis (after Postgres background tasks complete)
        *engine.write().unwrap() = EngineKind::Redis;
        let redis_tok_task = {
            let task_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let task_ref = task_slot.clone();
            let _ = cx.add_window(|window, cx| {
                let t =
                    provider.semantic_tokens(&Rope::from("SET mykey 42 EX 10"), 0..18, window, cx);
                *task_ref.borrow_mut() = Some(t);
                EditorState::new(window, cx).language("sql")
            });
            task_slot.borrow_mut().take().unwrap()
        };
        let redis_tokens = resolve_test_task(cx, redis_tok_task).expect("redis semantic tokens");
        assert_eq!(redis_tokens.data.len(), 5);
        cx.run_until_parked();

        // Sync diagnostics with a syntax error and then clean SQL
        let _ = cx.add_window(|window, cx| {
            let mut ed = EditorState::new(window, cx).language("sql");
            ed.set_value("SELECT * FROM (;;", window, cx);
            sync_editor_diagnostics(
                &mut ed,
                EngineKind::Postgres,
                &sample_schemas(),
                Some("public"),
            );
            let err_count = ed.diagnostics().map(|d| d.len()).unwrap_or(0);
            assert!(err_count > 0, "syntax error should produce diagnostic");

            ed.set_value(
                "SELECT id, email FROM public.users WHERE id = 1;",
                window,
                cx,
            );
            sync_editor_diagnostics(
                &mut ed,
                EngineKind::Postgres,
                &sample_schemas(),
                Some("public"),
            );
            let clean_count = ed.diagnostics().map(|d| d.len()).unwrap_or(0);
            assert_eq!(clean_count, 0, "valid SQL should clear diagnostics");
            ed
        });
    }

    #[gpui::test]
    fn lsp_provider_surfaces_matching_plugin_dialect_extensions(cx: &mut gpui::TestAppContext) {
        use opengrip_storage::{DialectExtension, OpenGripPlugin};

        let plugin = OpenGripPlugin {
            id: "analytics".into(),
            name: "Analytics".into(),
            version: "1.0.0".into(),
            description: String::new(),
            export_templates: vec![],
            dialect_extensions: vec![
                DialectExtension {
                    engine: "postgresql".into(),
                    extra_keywords: vec!["TABLESAMPLE_CUSTOM".into()],
                    extra_functions: vec![(
                        "APPROX_QUANTILE()".into(),
                        "Approximate percentile estimator".into(),
                    )],
                },
                DialectExtension {
                    engine: "mysql".into(),
                    extra_keywords: vec!["MYSQL_ONLY_KW".into()],
                    extra_functions: vec![],
                },
            ],
        };

        assert!(super::plugin_engine_matches("*", EngineKind::Sqlite));
        assert!(super::plugin_engine_matches(
            "postgresql",
            EngineKind::Postgres
        ));
        assert!(super::plugin_engine_matches("sqlserver", EngineKind::MsSql));
        assert!(!super::plugin_engine_matches("mysql", EngineKind::Postgres));

        cx.update(gpui_kit::init);
        let schemas = Arc::new(RwLock::new(Vec::new()));
        let engine = Arc::new(RwLock::new(EngineKind::Postgres));
        let plugins = Arc::new(RwLock::new(vec![plugin]));
        let provider = SqlLspProvider::with_plugins(schemas, engine.clone(), plugins);

        let tasks_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let tasks_ref = tasks_slot.clone();
        let _ = cx.add_window(|window, cx| {
            let rope = Rope::from("SELECT APPROX_");
            let comp_task = provider.completions(
                &rope,
                rope.len(),
                CompletionContext {
                    trigger_kind: CompletionTriggerKind::INVOKED,
                    trigger_character: None,
                },
                window,
                cx,
            );

            let hover_rope = Rope::from("SELECT APPROX_QUANTILE(x) FROM t");
            let hover_task = provider.hover(&hover_rope, 10, window, cx);
            *tasks_ref.borrow_mut() = Some((comp_task, hover_task));

            let mut ed = EditorState::new(window, cx).language("sql").folding(true);
            ed.set_value(
                "WITH cte AS (\n  SELECT id,\n    CASE\n      WHEN id > 0 THEN 1\n      ELSE 0\n    END AS flag\n  FROM users\n)\nSELECT * FROM cte;",
                window,
                cx,
            );
            super::sync_editor_fold_regions(&mut ed, EngineKind::Postgres, cx);
            let folds = ed.fold_candidates();
            assert!(
                folds.len() >= 2,
                "expected CTE + CASE fold ranges, got {folds:?}"
            );
            assert!(ed.set_folded(folds[0].start_line, true, cx));
            ed.unfold_all(cx);
            ed
        });
        let (comp_task, hover_task) = tasks_slot.borrow_mut().take().unwrap();
        let resp = resolve_test_task(cx, comp_task).expect("plugin completions");
        let CompletionResponse::Array(items) = resp else {
            panic!("expected array");
        };
        assert!(items.iter().any(|i| i.label == "APPROX_QUANTILE()"));
        assert!(!items.iter().any(|i| i.label == "MYSQL_ONLY_KW"));

        let hover = resolve_test_task(cx, hover_task)
            .expect("plugin hover")
            .expect("should resolve plugin function hover");
        let lsp_types::HoverContents::Markup(m) = hover.contents else {
            panic!("expected markdown hover");
        };
        assert!(m.value.contains("Approximate percentile estimator"));
    }

    fn resolve_test_task<T: 'static>(cx: &mut gpui::TestAppContext, task: gpui_kit::Task<T>) -> T {
        let out = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out2 = out.clone();
        cx.spawn(async move |_| {
            *out2.borrow_mut() = Some(task.await);
        })
        .detach();
        cx.run_until_parked();
        out.borrow_mut()
            .take()
            .expect("background LSP task resolved")
    }
}

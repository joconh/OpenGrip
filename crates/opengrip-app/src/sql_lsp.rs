use anyhow::Result;
use gpui_kit::component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_kit::component::input::{
    CompletionProvider, DocumentRangeSemanticTokensProvider, EditorState, HoverProvider, Rope,
    RopeExt as _,
};
use gpui_kit::*;
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    Documentation, Hover, HoverContents, MarkupContent, MarkupKind, Position, Range, SemanticToken,
    SemanticTokenType, SemanticTokens, SemanticTokensLegend, TextEdit,
};
use opengrip_core::{EngineKind, SchemaInfo};
use opengrip_sql::{CompletionKind, DiagSeverity, complete_sql, diagnose_sql, hover_sql};
use std::sync::{Arc, RwLock};

pub type SharedSchemas = Arc<RwLock<Vec<SchemaInfo>>>;
pub type SharedEngine = Arc<RwLock<EngineKind>>;

#[derive(Clone)]
pub struct SqlLspProvider {
    schemas: SharedSchemas,
    engine: SharedEngine,
}

impl SqlLspProvider {
    pub fn new(schemas: SharedSchemas, engine: SharedEngine) -> Self {
        Self { schemas, engine }
    }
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
        _cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let schemas = self
            .schemas
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let engine = self
            .engine
            .read()
            .map(|guard| *guard)
            .unwrap_or(EngineKind::Postgres);
        let sql = text.to_string();
        let result = complete_sql(&sql, offset, &schemas, engine);

        let start_pos = text.offset_to_position(result.replace_start);
        let end_pos = text.offset_to_position(offset.min(sql.len()));
        let replace_range = Range::new(start_pos, end_pos);
        let items = build_completion_items(result.items, replace_range);

        Task::ready(Ok(CompletionResponse::Array(items)))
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
        _cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        let schemas = self
            .schemas
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let sql = text.to_string();
        let hover = hover_sql(&sql, offset, &schemas).map(|h| Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: h.markdown,
            }),
            range: None,
        });
        Task::ready(Ok(hover))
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
        _cx: &mut App,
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
        Task::ready(Ok(build_redis_semantic_tokens(&content)))
    }
}

/// Update inline diagnostics (syntax errors, safety warnings, unknown tables) on a SQL `EditorState`.
pub fn sync_editor_diagnostics(
    editor: &mut EditorState,
    engine: EngineKind,
    schemas: &[SchemaInfo],
) {
    let sql = editor.value().to_string();
    let diags = diagnose_sql(&sql, engine, schemas);
    let rope = Rope::from(sql.as_str());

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
                    },
                    ColumnInfo {
                        name: "email".into(),
                        data_type: "text".into(),
                        nullable: false,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                    },
                ],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: Some(100),
                comment: Some("Application users".into()),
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
        let (ed_entity, cx) = cx.add_window_view(|window, cx| {
            let mut ed = EditorState::new(window, cx)
                .language("sql")
                .default_value("DELETE FROM users;");

            // 1. Sync diagnostics on a warning query (DELETE without WHERE)
            sync_editor_diagnostics(&mut ed, EngineKind::Postgres, &sample_schemas());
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
            let task = provider.completions(&rope, 9, ctx, window, cx);
            let resp = futures_poll_ready(task).expect("completions ok");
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

            // 3. Hover provider returns markdown documentation for `users`
            let hover_rope = Rope::from("SELECT id FROM users;");
            let hover_task = provider.hover(&hover_rope, 16, window, cx);
            let hover = futures_poll_ready(hover_task).expect("hover ok");
            assert!(hover.is_some(), "expected hover info on `users`");

            // 4. Semantic tokens empty for Postgres, populated for Redis
            let pg_tokens = futures_poll_ready(provider.semantic_tokens(
                &Rope::from("SET k 1"),
                0..7,
                window,
                cx,
            ))
            .expect("pg semantic tokens");
            assert!(pg_tokens.data.is_empty());

            *engine.write().unwrap() = EngineKind::Redis;
            let redis_tokens = futures_poll_ready(provider.semantic_tokens(
                &Rope::from("SET mykey 42 EX 10"),
                0..18,
                window,
                cx,
            ))
            .expect("redis semantic tokens");
            assert_eq!(redis_tokens.data.len(), 5);

            ed
        });
        cx.run_until_parked();

        // Sync diagnostics with a syntax error and then clean SQL
        ed_entity.update_in(cx, |ed, window, cx| {
            ed.set_value("SELECT * FROM (;;", window, cx);
            sync_editor_diagnostics(ed, EngineKind::Postgres, &sample_schemas());
            let err_count = ed.diagnostics().map(|d| d.len()).unwrap_or(0);
            assert!(err_count > 0, "syntax error should produce diagnostic");

            ed.set_value(
                "SELECT id, email FROM public.users WHERE id = 1;",
                window,
                cx,
            );
            sync_editor_diagnostics(ed, EngineKind::Postgres, &sample_schemas());
            let clean_count = ed.diagnostics().map(|d| d.len()).unwrap_or(0);
            assert_eq!(clean_count, 0, "valid SQL should clear diagnostics");
        });
    }

    fn futures_poll_ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
        use std::future::Future as _;
        use std::pin::pin;
        use std::task::{Context, Poll, Waker};

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pinned = pin!(task);
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(val) => val,
            Poll::Pending => panic!("expected Task::ready to resolve immediately"),
        }
    }
}

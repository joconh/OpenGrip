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

        let items: Vec<CompletionItem> = result
            .items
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
            .collect();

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

        Task::ready(Ok(SemanticTokens {
            result_id: None,
            data,
        }))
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

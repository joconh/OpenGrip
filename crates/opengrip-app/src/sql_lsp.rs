use anyhow::Result;
use gpui_kit::component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_kit::component::input::{
    CompletionProvider, EditorState, HoverProvider, Rope, RopeExt as _,
};
use gpui_kit::*;
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    Documentation, Hover, HoverContents, MarkupContent, MarkupKind, Position, Range, TextEdit,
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

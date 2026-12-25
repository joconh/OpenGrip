use crate::assets::UiIcon;
use crate::results_table::QueryTableDelegate;
use crate::scratch::{CsvSemanticTokensProvider, ScratchLanguage};
use crate::sql_lsp::{SharedActiveSchema, SharedEngine, SqlLspProvider, sync_editor_fold_regions};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{
    EditorState, GutterDecorationCollection, InputState, LineDecoration, LineDecorationCollection,
    LineDecorationProvider, RangeDecorationCollection,
};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use opengrip_core::{
    CancelHandle, CellValue, ChangeSet, DatabaseDriver, EngineKind, QueryResult, TableInfo,
};
use opengrip_sql::{QueryPlan, SafetyWarning};
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use uuid::Uuid;

/// Renders clickable `▶` icons in the editor's `GutterColumn::Icons` column on each
/// top-level SQL statement start line.
pub struct StatementRunGutterProvider {
    pub lines: Rc<std::cell::RefCell<BTreeSet<usize>>>,
}

impl LineDecorationProvider for StatementRunGutterProvider {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let Ok(lines) = self.lines.try_borrow() else {
            return Vec::new();
        };
        let color = cx.theme().primary;
        rows.filter(|r| lines.contains(r))
            .map(|r| LineDecoration::new(r).with_gutter_icon(UiIcon::Play.path(), color))
            .collect()
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

/// Convert a UTF-8 byte offset inside `sql` to a 0-based line number.
pub fn byte_offset_to_line(sql: &str, offset: usize) -> usize {
    let clamped = offset.min(sql.len());
    sql.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Compute the 0-based start line of every non-empty trimmed statement range.
pub fn statement_start_lines(sql: &str, ranges: &[Range<usize>]) -> BTreeSet<usize> {
    let mut lines = BTreeSet::new();
    for range in ranges {
        if range.start >= range.end || range.end > sql.len() {
            continue;
        }
        let slice = &sql[range.clone()];
        let lead = slice.len() - slice.trim_start().len();
        if slice.trim().is_empty() {
            continue;
        }
        lines.insert(byte_offset_to_line(sql, range.start + lead));
    }
    lines
}

/// Return the trimmed SQL text of the statement whose first non-whitespace token sits on `target_row`.
pub fn statement_at_start_line(
    sql: &str,
    ranges: &[Range<usize>],
    target_row: usize,
) -> Option<String> {
    for range in ranges {
        if range.start >= range.end || range.end > sql.len() {
            continue;
        }
        let slice = &sql[range.clone()];
        let trimmed = slice.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lead = slice.len() - slice.trim_start().len();
        if byte_offset_to_line(sql, range.start + lead) == target_row {
            return Some(trimmed.to_string());
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultPageInfo {
    pub page_index: usize,
    pub page_size: usize,
    pub row_count: usize,
    pub has_next_page: bool,
    pub can_paginate: bool,
    pub total_rows: Option<u64>,
    pub is_counting: bool,
}

impl ResultPageInfo {
    pub fn has_prev(&self) -> bool {
        self.can_paginate && self.page_index > 0
    }

    pub fn has_next(&self) -> bool {
        self.can_paginate && self.has_next_page
    }

    pub fn row_offset(&self) -> usize {
        self.page_index.saturating_mul(self.page_size)
    }

    pub fn range_label(&self) -> String {
        if self.row_count == 0 {
            if self.page_index > 0 {
                format!("Page {} · 0 rows", self.page_index + 1)
            } else {
                "0 rows".to_string()
            }
        } else {
            let start = self.row_offset() + 1;
            let end = self.row_offset() + self.row_count;
            if let Some(total) = self.total_rows {
                format!("{start}–{end} of {total}")
            } else {
                let suffix = if self.has_next_page { "+" } else { "" };
                format!("{start}–{end}{suffix}")
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunningQueryInfo {
    pub sql: String,
    pub connection_name: String,
    pub engine: EngineKind,
    pub started_at: Instant,
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum OutputContent {
    Query {
        result: QueryResult,
        resolved_table: Option<TableInfo>,
        page_index: usize,
        page_size: usize,
        has_next_page: bool,
        can_paginate: bool,
        total_rows: Option<u64>,
        is_counting: bool,
    },
    Explain(QueryPlan),
}

#[derive(Debug, Clone)]
pub struct StatementResult {
    pub id: Uuid,
    pub label: String,
    pub source_sql: String,
    pub pinned: bool,
    pub content: OutputContent,
}

impl StatementResult {
    #[cfg(test)]
    pub fn new_query(
        label: impl Into<String>,
        source_sql: impl Into<String>,
        result: QueryResult,
        resolved_table: Option<TableInfo>,
    ) -> Self {
        let has_next_page = result.truncated;
        Self::new_query_paged(
            label,
            source_sql,
            result,
            resolved_table,
            0,
            500,
            has_next_page,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_query_paged(
        label: impl Into<String>,
        source_sql: impl Into<String>,
        result: QueryResult,
        resolved_table: Option<TableInfo>,
        page_index: usize,
        page_size: usize,
        has_next_page: bool,
        can_paginate: bool,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            label: label.into(),
            source_sql: source_sql.into(),
            pinned: false,
            content: OutputContent::Query {
                result,
                resolved_table,
                page_index,
                page_size,
                has_next_page,
                can_paginate,
                total_rows: None,
                is_counting: false,
            },
        }
    }

    pub fn new_explain(
        label: impl Into<String>,
        source_sql: impl Into<String>,
        plan: QueryPlan,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            label: label.into(),
            source_sql: source_sql.into(),
            pinned: false,
            content: OutputContent::Explain(plan),
        }
    }

    pub fn query_result(&self) -> Option<&QueryResult> {
        match &self.content {
            OutputContent::Query { result, .. } => Some(result),
            OutputContent::Explain(_) => None,
        }
    }

    pub fn resolved_table(&self) -> Option<&TableInfo> {
        match &self.content {
            OutputContent::Query { resolved_table, .. } => resolved_table.as_ref(),
            OutputContent::Explain(_) => None,
        }
    }

    pub fn explain_plan(&self) -> Option<&QueryPlan> {
        match &self.content {
            OutputContent::Explain(plan) => Some(plan),
            OutputContent::Query { .. } => None,
        }
    }

    pub fn page_info(&self) -> Option<ResultPageInfo> {
        match &self.content {
            OutputContent::Query {
                result,
                page_index,
                page_size,
                has_next_page,
                can_paginate,
                total_rows,
                is_counting,
                ..
            } => Some(ResultPageInfo {
                page_index: *page_index,
                page_size: *page_size,
                row_count: result.rows.len(),
                has_next_page: *has_next_page,
                can_paginate: *can_paginate,
                total_rows: *total_rows,
                is_counting: *is_counting,
            }),
            OutputContent::Explain(_) => None,
        }
    }

    pub fn is_explain(&self) -> bool {
        matches!(self.content, OutputContent::Explain(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabKind {
    Console,
    TableViewer,
    Scratch,
}

pub struct QueryTab {
    pub id: Uuid,
    pub title: String,
    pub kind: TabKind,
    pub pinned: bool,
    pub is_dirty: bool,
    pub scratch_language: ScratchLanguage,
    pub scratch_auto_detect: bool,
    pub file_path: Option<PathBuf>,
    pub connection_id: Uuid,
    pub bound_schema: Option<String>,
    pub tab_active_schema: SharedActiveSchema,
    pub tab_engine: SharedEngine,
    pub session_driver: Option<Arc<dyn DatabaseDriver>>,
    pub session_connection_id: Option<Uuid>,
    pub auto_commit: bool,
    pub in_transaction: bool,
    pub uncommitted_changes: usize,
    pub diag_generation: u64,
    pub table_info: Option<TableInfo>,
    pub changeset: Option<ChangeSet>,
    pub grid_undo: crate::grid_power::GridEditUndoStack,
    pub selected_cell: Option<(usize, usize)>,

    pub filter_where_input: Entity<InputState>,
    pub filter_order_input: Entity<InputState>,
    pub page_size: usize,
    pub page_index: usize,

    pub editor_state: Entity<EditorState>,
    pub table_state: Entity<TableState<QueryTableDelegate>>,
    pub results: Vec<StatementResult>,
    pub active_result_idx: usize,
    pub is_running: bool,
    pub running_query: Option<RunningQueryInfo>,
    pub active_cancel: Option<CancelHandle>,
    pub live_messages: Vec<String>,
    pub last_error: Option<String>,
    pub safety_warnings: Vec<SafetyWarning>,
    pub find_decorations: Option<RangeDecorationCollection>,
    pub find_ruler_decorations:
        Option<gpui_kit::component::input::OverviewRulerDecorationCollection>,
    pub active_stmt_range_decorations: Option<RangeDecorationCollection>,
    pub active_stmt_gutter_decorations: Option<GutterDecorationCollection>,
    pub gutter_run_lines: Rc<std::cell::RefCell<BTreeSet<usize>>>,
    pub gutter_run_decorations: Option<LineDecorationCollection>,
    cached_split_statements: std::cell::RefCell<(u64, EngineKind, Vec<String>)>,
    cached_statement_ranges: std::cell::RefCell<(u64, EngineKind, Vec<Range<usize>>)>,
}

impl QueryTab {
    pub fn statement_ranges_cached(&self, sql: &str, engine: EngineKind) -> Vec<Range<usize>> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        sql.hash(&mut hasher);
        let hash = hasher.finish();
        if let Ok(cache) = self.cached_statement_ranges.try_borrow()
            && cache.0 == hash
            && cache.1 == engine
        {
            return cache.2.clone();
        }
        let ranges = opengrip_sql::statement_ranges_for(sql, engine);
        if let Ok(mut cache) = self.cached_statement_ranges.try_borrow_mut() {
            *cache = (hash, engine, ranges.clone());
        }
        ranges
    }

    pub fn split_statements_cached(&self, sql: &str, engine: EngineKind) -> Vec<String> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        sql.hash(&mut hasher);
        let hash = hasher.finish();
        if let Ok(cache) = self.cached_split_statements.try_borrow()
            && cache.0 == hash
            && cache.1 == engine
        {
            return cache.2.clone();
        }
        let stmts: Vec<String> = opengrip_sql::split_statements_for(sql, engine)
            .into_iter()
            .map(str::to_string)
            .collect();
        if let Ok(mut cache) = self.cached_split_statements.try_borrow_mut() {
            *cache = (hash, engine, stmts.clone());
        }
        stmts
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        title: impl Into<String>,
        kind: TabKind,
        connection_id: Uuid,
        engine: EngineKind,
        initial_sql: impl Into<String>,
        file_path: Option<PathBuf>,
        table_info: Option<TableInfo>,
        sql_lsp: Rc<SqlLspProvider>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let sql_str = initial_sql.into();
        let tab_active_schema: SharedActiveSchema = Arc::new(RwLock::new(None));
        let tab_engine: SharedEngine = Arc::new(RwLock::new(engine));
        let tab_lsp = Rc::new(
            sql_lsp.with_tab_context(Arc::clone(&tab_active_schema), Arc::clone(&tab_engine)),
        );
        let gutter_run_lines = Rc::new(std::cell::RefCell::new(statement_start_lines(
            &sql_str,
            &opengrip_sql::statement_ranges_for(&sql_str, engine),
        )));
        let editor_state = cx.new(|cx| {
            let mut ed = EditorState::new(window, cx)
                .language("sql")
                .folding(true)
                .default_value(sql_str);
            ed.lsp_mut().completion_provider = Some(tab_lsp.clone());
            ed.lsp_mut().hover_provider = Some(tab_lsp.clone());
            ed.lsp_mut().semantic_tokens_provider = Some(tab_lsp);
            sync_editor_fold_regions(&mut ed, engine, cx);
            ed
        });
        let gutter_run_decorations = (kind != TabKind::TableViewer).then(|| {
            let provider = Rc::new(StatementRunGutterProvider {
                lines: Rc::clone(&gutter_run_lines),
            });
            editor_state.update(cx, |ed, cx| {
                ed.create_line_decorations_collection(provider, cx)
            })
        });
        let table_state = cx.new(|cx| {
            TableState::new(QueryTableDelegate::empty(), window, cx)
                .row_header(false)
                .cell_selectable(true)
                .row_selectable(true)
                .col_resizable(true)
                .col_movable(true)
        });
        let filter_where_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("WHERE filter (e.g. status = 'active')")
        });
        let filter_order_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("ORDER BY (e.g. id DESC)"));

        let changeset = table_info
            .as_ref()
            .map(|ti| ChangeSet::new(ti.schema.clone(), ti.name.clone()));

        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            kind,
            pinned: false,
            is_dirty: false,
            scratch_language: ScratchLanguage::Sql,
            scratch_auto_detect: false,
            file_path,
            connection_id,
            bound_schema: None,
            tab_active_schema,
            tab_engine,
            session_driver: None,
            session_connection_id: None,
            auto_commit: true,
            in_transaction: false,
            uncommitted_changes: 0,
            diag_generation: 0,
            table_info,
            changeset,
            grid_undo: crate::grid_power::GridEditUndoStack::new(40),
            selected_cell: None,
            filter_where_input,
            filter_order_input,
            page_size: 500,
            page_index: 0,
            editor_state,
            table_state,
            results: Vec::new(),
            active_result_idx: 0,
            is_running: false,
            running_query: None,
            active_cancel: None,
            live_messages: Vec::new(),
            last_error: None,
            safety_warnings: Vec::new(),
            find_decorations: None,
            find_ruler_decorations: None,
            active_stmt_range_decorations: None,
            active_stmt_gutter_decorations: None,
            gutter_run_lines,
            gutter_run_decorations,
            cached_split_statements: std::cell::RefCell::new((0, engine, Vec::new())),
            cached_statement_ranges: std::cell::RefCell::new((0, engine, Vec::new())),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_scratch(
        title: impl Into<String>,
        connection_id: Uuid,
        engine: EngineKind,
        language: ScratchLanguage,
        auto_detect: bool,
        initial_content: impl Into<String>,
        file_path: Option<PathBuf>,
        sql_lsp: Rc<SqlLspProvider>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let content_str = initial_content.into();
        let tab_active_schema: SharedActiveSchema = Arc::new(RwLock::new(None));
        let tab_engine: SharedEngine = Arc::new(RwLock::new(engine));
        let tab_lsp = Rc::new(
            sql_lsp.with_tab_context(Arc::clone(&tab_active_schema), Arc::clone(&tab_engine)),
        );
        let gutter_run_lines = Rc::new(std::cell::RefCell::new(
            if language == ScratchLanguage::Sql {
                statement_start_lines(
                    &content_str,
                    &opengrip_sql::statement_ranges_for(&content_str, engine),
                )
            } else {
                BTreeSet::new()
            },
        ));
        let editor_state = cx.new(|cx| {
            let mut ed = EditorState::new(window, cx)
                .language(language.highlighter_name())
                .folding(true)
                .default_value(content_str);
            if language == ScratchLanguage::Sql {
                ed.lsp_mut().completion_provider = Some(tab_lsp.clone());
                ed.lsp_mut().hover_provider = Some(tab_lsp.clone());
                ed.lsp_mut().semantic_tokens_provider = Some(tab_lsp);
                sync_editor_fold_regions(&mut ed, engine, cx);
            } else if language == ScratchLanguage::Csv {
                ed.lsp_mut().semantic_tokens_provider = Some(Rc::new(CsvSemanticTokensProvider));
            }
            ed
        });
        let gutter_run_decorations = (language == ScratchLanguage::Sql).then(|| {
            let provider = Rc::new(StatementRunGutterProvider {
                lines: Rc::clone(&gutter_run_lines),
            });
            editor_state.update(cx, |ed, cx| {
                ed.create_line_decorations_collection(provider, cx)
            })
        });
        let table_state = cx.new(|cx| {
            TableState::new(QueryTableDelegate::empty(), window, cx)
                .row_header(false)
                .cell_selectable(true)
                .row_selectable(true)
                .col_resizable(true)
                .col_movable(true)
        });
        let filter_where_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("WHERE filter (e.g. status = 'active')")
        });
        let filter_order_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("ORDER BY (e.g. id DESC)"));

        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            kind: TabKind::Scratch,
            pinned: false,
            is_dirty: false,
            scratch_language: language,
            scratch_auto_detect: auto_detect,
            file_path,
            connection_id,
            bound_schema: None,
            tab_active_schema,
            tab_engine,
            session_driver: None,
            session_connection_id: None,
            auto_commit: true,
            in_transaction: false,
            uncommitted_changes: 0,
            diag_generation: 0,
            table_info: None,
            changeset: None,
            grid_undo: crate::grid_power::GridEditUndoStack::new(40),
            selected_cell: None,
            filter_where_input,
            filter_order_input,
            page_size: 500,
            page_index: 0,
            editor_state,
            table_state,
            results: Vec::new(),
            active_result_idx: 0,
            is_running: false,
            running_query: None,
            active_cancel: None,
            live_messages: Vec::new(),
            last_error: None,
            safety_warnings: Vec::new(),
            find_decorations: None,
            find_ruler_decorations: None,
            active_stmt_range_decorations: None,
            active_stmt_gutter_decorations: None,
            gutter_run_lines,
            gutter_run_decorations,
            cached_split_statements: std::cell::RefCell::new((0, engine, Vec::new())),
            cached_statement_ranges: std::cell::RefCell::new((0, engine, Vec::new())),
        }
    }

    pub fn apply_scratch_language(
        &mut self,
        language: ScratchLanguage,
        auto_detect: bool,
        engine: EngineKind,
        sql_lsp: Rc<SqlLspProvider>,
        cx: &mut App,
    ) {
        let lang_changed = self.scratch_language != language;
        self.scratch_language = language;
        self.scratch_auto_detect = auto_detect;
        if lang_changed {
            let tab_lsp = Rc::new(sql_lsp.with_tab_context(
                Arc::clone(&self.tab_active_schema),
                Arc::clone(&self.tab_engine),
            ));
            self.editor_state.update(cx, |ed, cx| {
                ed.set_highlighter(language.highlighter_name(), cx);
                if language == ScratchLanguage::Sql {
                    ed.lsp_mut().completion_provider = Some(tab_lsp.clone());
                    ed.lsp_mut().hover_provider = Some(tab_lsp.clone());
                    ed.lsp_mut().semantic_tokens_provider = Some(tab_lsp);
                    sync_editor_fold_regions(ed, engine, cx);
                } else {
                    ed.lsp_mut().completion_provider = None;
                    ed.lsp_mut().hover_provider = None;
                    if language == ScratchLanguage::Csv {
                        ed.lsp_mut().semantic_tokens_provider =
                            Some(Rc::new(CsvSemanticTokensProvider));
                    } else {
                        ed.lsp_mut().semantic_tokens_provider = None;
                    }
                    let empty_rope = gpui_kit::component::input::Rope::from("");
                    if let Some(set) = ed.diagnostics_mut() {
                        set.reset(&empty_rope);
                    }
                    cx.notify();
                }
            });
            if language == ScratchLanguage::Sql {
                let provider = Rc::new(StatementRunGutterProvider {
                    lines: Rc::clone(&self.gutter_run_lines),
                });
                if let Some(ref coll) = self.gutter_run_decorations {
                    coll.set_provider(provider, cx);
                } else {
                    let coll = self.editor_state.update(cx, |ed, cx| {
                        ed.create_line_decorations_collection(provider, cx)
                    });
                    self.gutter_run_decorations = Some(coll);
                }
            } else if let Some(ref coll) = self.gutter_run_decorations {
                coll.clear(cx);
            }
        }
    }

    pub fn set_grid_font_size(&self, size: f32, cx: &mut App) {
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().set_font_size(size);
            table.refresh(cx);
        });
    }

    pub fn active_result(&self) -> Option<&QueryResult> {
        self.results
            .get(self.active_result_idx)
            .and_then(StatementResult::query_result)
    }

    pub fn active_explain(&self) -> Option<&QueryPlan> {
        self.results
            .get(self.active_result_idx)
            .and_then(StatementResult::explain_plan)
    }

    pub fn active_statement_result(&self) -> Option<&StatementResult> {
        self.results.get(self.active_result_idx)
    }

    /// Replace all unpinned output tabs with `incoming` while preserving pinned (`📌`) tabs.
    pub fn push_replacing_unpinned(&mut self, incoming: Vec<StatementResult>) {
        if incoming.is_empty() {
            return;
        }
        self.results.retain(|r| r.pinned);
        let first_new_idx = self.results.len();
        self.results.extend(incoming);
        self.active_result_idx = first_new_idx.min(self.results.len().saturating_sub(1));
        self.sync_editable_table_from_active_result();
    }

    pub fn toggle_pin_result(&mut self, ridx: usize) -> Option<bool> {
        let item = self.results.get_mut(ridx)?;
        item.pinned = !item.pinned;
        Some(item.pinned)
    }

    pub fn close_result_tab(&mut self, ridx: usize) {
        if ridx >= self.results.len() {
            return;
        }
        self.results.remove(ridx);
        if self.results.is_empty() {
            self.active_result_idx = 0;
        } else if self.active_result_idx >= self.results.len() {
            self.active_result_idx = self.results.len() - 1;
        } else if ridx < self.active_result_idx {
            self.active_result_idx -= 1;
        }
        self.sync_editable_table_from_active_result();
    }

    pub fn pending_edits_count(&self) -> usize {
        self.changeset
            .as_ref()
            .map(ChangeSet::pending_count)
            .unwrap_or(0)
    }

    /// True if the currently displayed result has an associated table whose PK columns
    /// are all present in the result set (so UPDATE/DELETE can target exact rows).
    pub fn has_editable_result(&self) -> bool {
        let Some(info) = self.table_info.as_ref() else {
            return false;
        };
        let pk_cols: Vec<&str> = info
            .columns
            .iter()
            .filter(|c| c.is_primary_key)
            .map(|c| c.name.as_str())
            .collect();
        if pk_cols.is_empty() {
            return false;
        }
        match self.active_result() {
            Some(res) => pk_cols
                .iter()
                .all(|pk| res.columns.iter().any(|c| c.name.eq_ignore_ascii_case(pk))),
            None => self.kind == TabKind::TableViewer,
        }
    }

    /// Keep `table_info` and `changeset` synced with the active result tab on Console tabs.
    pub fn sync_editable_table_from_active_result(&mut self) {
        if self.kind != TabKind::Console {
            return;
        }
        let next_table = self
            .results
            .get(self.active_result_idx)
            .and_then(StatementResult::resolved_table)
            .cloned();
        self.table_info = next_table.clone();
        self.changeset = next_table.map(|ti| ChangeSet::new(ti.schema, ti.name));
        self.grid_undo.clear();
    }

    pub fn extract_pk_values(&self, row_ix: usize) -> Option<Vec<(String, CellValue)>> {
        let info = self.table_info.as_ref()?;
        let res = self.active_result()?;
        let row = res.rows.get(row_ix)?;

        let mut pks = Vec::new();
        for pk_col in info.columns.iter().filter(|c| c.is_primary_key) {
            let col_idx = res
                .columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(&pk_col.name))?;
            let val = row.get(col_idx)?.clone();
            pks.push((pk_col.name.clone(), val));
        }

        if pks.is_empty() { None } else { Some(pks) }
    }

    pub fn sync_active_result_to_table(&self, cx: &mut App) {
        if let Some(res) = self.active_result().cloned() {
            let row_offset = if self.kind == TabKind::TableViewer {
                self.page_index.saturating_mul(self.page_size)
            } else {
                self.active_statement_result()
                    .and_then(StatementResult::page_info)
                    .map(|p| p.row_offset())
                    .unwrap_or(0)
            };
            let (dirty, deleted, inserted) = match &self.changeset {
                Some(cs) => {
                    let ins = cs
                        .inserted_rows
                        .iter()
                        .map(|ir| {
                            res.columns
                                .iter()
                                .map(|col| {
                                    ir.values
                                        .iter()
                                        .find(|(k, _)| k.eq_ignore_ascii_case(&col.name))
                                        .map(|(_, v)| v.clone())
                                        .unwrap_or(CellValue::Null)
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    (cs.dirty_cells_map(), cs.deleted_rows_set(), ins)
                }
                None => Default::default(),
            };
            let table_info = self.table_info.clone();
            self.table_state.update(cx, |table, cx| {
                table.delegate_mut().set_table_info(table_info);
                table.delegate_mut().set_result_with_offset(res, row_offset);
                table.delegate_mut().set_overlays(dirty, deleted);
                table.delegate_mut().set_inserted_rows(inserted);
                table.refresh(cx);
            });
        }
    }

    pub fn sync_overlays_to_table(&self, cx: &mut App) {
        let cols: Vec<String> = self
            .active_result()
            .map(|r| r.columns.iter().map(|c| c.name.clone()).collect())
            .unwrap_or_default();
        let (dirty, deleted, inserted) = match &self.changeset {
            Some(cs) => {
                let ins = cs
                    .inserted_rows
                    .iter()
                    .map(|ir| {
                        cols.iter()
                            .map(|cname| {
                                ir.values
                                    .iter()
                                    .find(|(k, _)| k.eq_ignore_ascii_case(cname))
                                    .map(|(_, v)| v.clone())
                                    .unwrap_or(CellValue::Null)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect();
                (cs.dirty_cells_map(), cs.deleted_rows_set(), ins)
            }
            None => Default::default(),
        };
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().set_overlays(dirty, deleted);
            table.delegate_mut().set_inserted_rows(inserted);
            table.refresh(cx);
        });
    }

    pub fn next_page_size(&mut self) {
        self.page_size = match self.page_size {
            50 => 200,
            200 => 500,
            500 => 1000,
            _ => 50,
        };
        self.page_index = 0;
    }
}

#[cfg(test)]
mod tests {
    extern crate gpui_kit as gpui;

    use super::{OutputContent, QueryTab, ResultPageInfo, StatementResult, TabKind};
    use crate::sql_lsp::SqlLspProvider;
    use opengrip_core::{
        CellEdit, CellValue, ColumnInfo, ColumnMeta, EngineKind, QueryResult, TableInfo, TableKind,
    };
    use opengrip_sql::parse_explain_result;
    use std::rc::Rc;
    use std::sync::{Arc, RwLock};
    use uuid::Uuid;

    fn make_table_with_pks(name: &str, pks: &[&str], others: &[&str]) -> TableInfo {
        let mut cols: Vec<ColumnInfo> = pks
            .iter()
            .map(|c| ColumnInfo {
                name: (*c).into(),
                data_type: "bigint".into(),
                nullable: false,
                is_primary_key: true,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            })
            .collect();
        for c in others {
            cols.push(ColumnInfo {
                name: (*c).into(),
                data_type: "text".into(),
                nullable: true,
                is_primary_key: false,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            });
        }
        TableInfo {
            schema: "public".into(),
            name: name.into(),
            kind: TableKind::Table,
            columns: cols,
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        }
    }

    fn make_query_result(cols: &[&str], rows: Vec<Vec<CellValue>>) -> QueryResult {
        QueryResult {
            columns: cols
                .iter()
                .map(|c| ColumnMeta {
                    name: (*c).into(),
                    type_name: "text".into(),
                    nullable: Some(true),
                })
                .collect(),
            rows,
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn computes_result_page_ranges_and_nav_flags() {
        let p0 = ResultPageInfo {
            page_index: 0,
            page_size: 500,
            row_count: 500,
            has_next_page: true,
            can_paginate: true,
            total_rows: None,
            is_counting: false,
        };
        assert!(!p0.has_prev());
        assert!(p0.has_next());
        assert_eq!(p0.row_offset(), 0);
        assert_eq!(p0.range_label(), "1–500+");

        let p1 = ResultPageInfo {
            page_index: 1,
            page_size: 500,
            row_count: 142,
            has_next_page: false,
            can_paginate: true,
            total_rows: None,
            is_counting: false,
        };
        assert!(p1.has_prev());
        assert!(!p1.has_next());
        assert_eq!(p1.row_offset(), 500);
        assert_eq!(p1.range_label(), "501–642");

        let single_small = ResultPageInfo {
            page_index: 0,
            page_size: 500,
            row_count: 6,
            has_next_page: false,
            can_paginate: true,
            total_rows: Some(6),
            is_counting: false,
        };
        assert!(!single_small.has_prev());
        assert!(!single_small.has_next());
        assert_eq!(single_small.range_label(), "1–6 of 6");

        // Empty page 0 vs empty later page
        let empty_p0 = ResultPageInfo {
            page_index: 0,
            page_size: 50,
            row_count: 0,
            has_next_page: false,
            can_paginate: true,
            total_rows: None,
            is_counting: false,
        };
        assert_eq!(empty_p0.range_label(), "0 rows");

        let empty_p2 = ResultPageInfo {
            page_index: 2,
            page_size: 50,
            row_count: 0,
            has_next_page: false,
            can_paginate: true,
            total_rows: None,
            is_counting: false,
        };
        assert!(empty_p2.has_prev());
        assert_eq!(empty_p2.row_offset(), 100);
        assert_eq!(empty_p2.range_label(), "Page 3 · 0 rows");

        // Non-paginatable disables both nav flags regardless of page_index / has_next_page
        let non_paginatable = ResultPageInfo {
            page_index: 3,
            page_size: 100,
            row_count: 100,
            has_next_page: true,
            can_paginate: false,
            total_rows: None,
            is_counting: false,
        };
        assert!(!non_paginatable.has_prev());
        assert!(!non_paginatable.has_next());
    }

    #[test]
    fn statement_result_accessors_for_query_and_explain() {
        let tbl = make_table_with_pks("users", &["id"], &["name"]);
        let res = make_query_result(
            &["id", "name"],
            vec![vec![CellValue::Int(1), CellValue::Text(Arc::from("A"))]],
        );
        let stmt = StatementResult::new_query_paged(
            "users",
            "SELECT * FROM users;",
            res,
            Some(tbl),
            2,
            50,
            true,
            true,
        );
        assert!(!stmt.is_explain());
        assert!(stmt.query_result().is_some());
        assert_eq!(
            stmt.resolved_table().map(|t| t.name.as_str()),
            Some("users")
        );
        assert!(stmt.explain_plan().is_none());
        let pi = stmt.page_info().expect("page info");
        assert_eq!(pi.page_index, 2);
        assert_eq!(pi.page_size, 50);
        assert_eq!(pi.row_count, 1);
        assert!(pi.has_prev());
        assert!(pi.has_next());

        let plan = parse_explain_result(
            "SELECT * FROM users;",
            EngineKind::Sqlite,
            &QueryResult::empty(1),
        );
        let explain = StatementResult::new_explain("Explain · users", "SELECT * FROM users;", plan);
        assert!(explain.is_explain());
        assert!(explain.query_result().is_none());
        assert!(explain.resolved_table().is_none());
        assert!(explain.explain_plan().is_some());
        assert!(explain.page_info().is_none());
    }

    #[test]
    fn replacing_unpinned_preserves_pinned_results_and_explains() {
        let plan = parse_explain_result(
            "SELECT * FROM users;",
            EngineKind::Sqlite,
            &QueryResult::empty(1),
        );
        let mut list = vec![
            StatementResult::new_query(
                "users",
                "SELECT * FROM users;",
                QueryResult::empty(1),
                None,
            ),
            StatementResult::new_explain("Explain · users", "SELECT * FROM users;", plan),
        ];

        // Pin the Explain tab, leave Query tab unpinned.
        list[1].pinned = true;

        // Simulate push_replacing_unpinned behavior.
        list.retain(|r| r.pinned);
        list.push(StatementResult::new_query(
            "projects",
            "SELECT * FROM projects;",
            QueryResult::empty(2),
            None,
        ));

        assert_eq!(list.len(), 2);
        assert!(list[0].pinned);
        assert!(matches!(list[0].content, OutputContent::Explain(_)));
        assert!(!list[1].pinned);
        assert_eq!(list[1].label, "projects");
    }

    struct DummyView;

    impl gpui::Render for DummyView {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    #[gpui::test]
    fn query_tab_results_pinning_closing_editing_pks_and_table_sync(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let lsp = Rc::new(SqlLspProvider::new(
            Arc::new(RwLock::new(Vec::new())),
            Arc::new(RwLock::new(EngineKind::Postgres)),
        ));

        let (_view, cx) = cx.add_window_view(|window, cx| {
            let conn_id = Uuid::new_v4();
            let users_tbl = make_table_with_pks("users", &["id"], &["name"]);
            let comp_tbl = make_table_with_pks("memberships", &["org_id", "user_id"], &["role"]);
            let no_pk_tbl = make_table_with_pks("logs", &[], &["msg"]);

            // --- Console tab ---
            let mut tab = QueryTab::new(
                "Console 1",
                TabKind::Console,
                conn_id,
                EngineKind::Postgres,
                "SELECT * FROM users;",
                None,
                None,
                lsp.clone(),
                window,
                cx,
            );
            assert_eq!(tab.pending_edits_count(), 0);
            assert!(!tab.has_editable_result());
            assert!(tab.active_result().is_none());
            assert!(tab.active_explain().is_none());
            assert!(tab.extract_pk_values(0).is_none());

            // Empty push is a no-op
            tab.push_replacing_unpinned(vec![]);
            assert!(tab.results.is_empty());

            // Push initial query + explain
            let plan = parse_explain_result(
                "SELECT * FROM users;",
                EngineKind::Sqlite,
                &QueryResult::empty(1),
            );
            let users_res = make_query_result(
                &["ID", "name"], // uppercase "ID" tests case-insensitive PK lookup
                vec![
                    vec![CellValue::Int(101), CellValue::Text(Arc::from("Alice"))],
                    vec![CellValue::Int(102), CellValue::Text(Arc::from("Bob"))],
                ],
            );
            tab.push_replacing_unpinned(vec![
                StatementResult::new_query_paged(
                    "users",
                    "SELECT * FROM users;",
                    users_res,
                    Some(users_tbl.clone()),
                    1,
                    50,
                    false,
                    true,
                ),
                StatementResult::new_explain("Explain", "SELECT 1;", plan),
            ]);
            assert_eq!(tab.results.len(), 2);
            assert_eq!(tab.active_result_idx, 0);
            assert!(tab.has_editable_result());
            assert_eq!(
                tab.extract_pk_values(0),
                Some(vec![("id".to_string(), CellValue::Int(101))])
            );
            assert_eq!(tab.extract_pk_values(99), None);

            // Stage an edit and sync to table_state
            if let Some(cs) = tab.changeset.as_mut() {
                cs.set_cell_edit(CellEdit {
                    row_ix: 0,
                    col_ix: 1,
                    column: "name".into(),
                    pk_values: vec![("id".into(), CellValue::Int(101))],
                    old_value: CellValue::Text(Arc::from("Alice")),
                    new_value: CellValue::Text(Arc::from("Alicia")),
                });
            }
            assert_eq!(tab.pending_edits_count(), 1);
            tab.sync_active_result_to_table(cx);
            tab.sync_overlays_to_table(cx);
            tab.set_grid_font_size(14.0, cx);
            tab.table_state.read_with(cx, |table, _| {
                assert_eq!(table.delegate().current_result().rows.len(), 2);
                assert_eq!(
                    table.delegate().display_value(0, 1),
                    Some(&CellValue::Text(Arc::from("Alicia")))
                );
            });

            // Pin Explain tab (index 1), verify toggle_pin_result + out-of-bounds
            assert_eq!(tab.toggle_pin_result(1), Some(true));
            assert_eq!(tab.toggle_pin_result(99), None);

            // Push new results: pinned Explain preserved at index 0, new results appended starting at index 1
            let comp_res = make_query_result(
                &["ORG_ID", "user_id", "role"],
                vec![vec![
                    CellValue::Int(7),
                    CellValue::Int(42),
                    CellValue::Text(Arc::from("admin")),
                ]],
            );
            let missing_pk_res =
                make_query_result(&["role"], vec![vec![CellValue::Text(Arc::from("x"))]]);
            tab.push_replacing_unpinned(vec![
                StatementResult::new_query(
                    "memberships",
                    "SELECT * FROM memberships;",
                    comp_res,
                    Some(comp_tbl.clone()),
                ),
                StatementResult::new_query(
                    "partial",
                    "SELECT role FROM memberships;",
                    missing_pk_res,
                    Some(comp_tbl),
                ),
                StatementResult::new_query(
                    "logs",
                    "SELECT * FROM logs;",
                    make_query_result(&["msg"], vec![]),
                    Some(no_pk_tbl),
                ),
            ]);
            assert_eq!(tab.results.len(), 4);
            assert!(tab.results[0].is_explain() && tab.results[0].pinned);
            assert_eq!(tab.active_result_idx, 1);

            // Composite PK extraction works case-insensitively
            assert!(tab.has_editable_result());
            assert_eq!(
                tab.extract_pk_values(0),
                Some(vec![
                    ("org_id".to_string(), CellValue::Int(7)),
                    ("user_id".to_string(), CellValue::Int(42)),
                ])
            );

            // Result missing PK columns is not editable and extract_pk_values returns None
            tab.active_result_idx = 2;
            tab.sync_editable_table_from_active_result();
            assert!(!tab.has_editable_result());
            assert_eq!(tab.extract_pk_values(0), None);

            // Table with no PK is not editable
            tab.active_result_idx = 3;
            tab.sync_editable_table_from_active_result();
            assert!(!tab.has_editable_result());

            // Explain tab active -> active_explain() is Some
            tab.active_result_idx = 0;
            assert!(tab.active_explain().is_some());

            // close_result_tab: out-of-bounds is no-op
            tab.close_result_tab(99);
            assert_eq!(tab.results.len(), 4);

            // Close before active shifts active_result_idx down
            tab.active_result_idx = 2;
            tab.close_result_tab(1);
            assert_eq!(tab.active_result_idx, 1);
            assert_eq!(tab.results.len(), 3);

            // Close at end clamps active_result_idx
            tab.active_result_idx = 2;
            tab.close_result_tab(2);
            assert_eq!(tab.active_result_idx, 1);

            // Close remaining tabs resets to 0
            tab.close_result_tab(1);
            tab.close_result_tab(0);
            assert!(tab.results.is_empty());
            assert_eq!(tab.active_result_idx, 0);

            // Unpin / next_page_size cycling: 500 -> 1000 -> 50 -> 200 -> 500, resets page_index
            tab.page_index = 4;
            assert_eq!(tab.page_size, 500);
            tab.next_page_size();
            assert_eq!(tab.page_size, 1000);
            assert_eq!(tab.page_index, 0);
            tab.next_page_size();
            assert_eq!(tab.page_size, 50);
            tab.next_page_size();
            assert_eq!(tab.page_size, 200);
            tab.next_page_size();
            assert_eq!(tab.page_size, 500);

            // --- TableViewer tab ---
            let mut tv = QueryTab::new(
                "users",
                TabKind::TableViewer,
                conn_id,
                EngineKind::Postgres,
                "",
                None,
                Some(users_tbl.clone()),
                lsp,
                window,
                cx,
            );
            // Statement gutter & range caching helpers
            let multi_sql = "-- header\nSELECT 1;\n\nSELECT 2;\n";
            let cached_r = tv.statement_ranges_cached(multi_sql, EngineKind::Postgres);
            assert_eq!(cached_r.len(), 2);
            assert_eq!(
                tv.statement_ranges_cached(multi_sql, EngineKind::Postgres),
                cached_r
            );
            let starts = super::statement_start_lines(multi_sql, &cached_r);
            assert_eq!(starts.into_iter().collect::<Vec<_>>(), vec![0, 3]);
            assert_eq!(
                super::statement_at_start_line(multi_sql, &cached_r, 3),
                Some("SELECT 2;".to_string())
            );
            assert_eq!(
                super::statement_at_start_line(multi_sql, &cached_r, 2),
                None
            );
            // TableViewer with PK table is editable even before results load
            assert!(tv.has_editable_result());
            // sync_editable_table_from_active_result is a no-op for TableViewer
            tv.sync_editable_table_from_active_result();
            assert!(tv.table_info.is_some());

            tv.page_index = 2;
            tv.page_size = 50;
            tv.results.push(StatementResult::new_query(
                "users",
                "SELECT * FROM users;",
                make_query_result(
                    &["id", "name"],
                    vec![vec![CellValue::Int(1), CellValue::Text(Arc::from("A"))]],
                ),
                Some(users_tbl),
            ));
            tv.sync_active_result_to_table(cx);

            DummyView
        });
        cx.run_until_parked();
    }
}

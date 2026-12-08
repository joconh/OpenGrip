use crate::results_table::QueryTableDelegate;
use crate::sql_lsp::SqlLspProvider;
use gpui_kit::component::input::{EditorState, InputState};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use opengrip_core::{CancelHandle, CellValue, ChangeSet, EngineKind, QueryResult, TableInfo};
use opengrip_sql::{QueryPlan, SafetyWarning};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultPageInfo {
    pub page_index: usize,
    pub page_size: usize,
    pub row_count: usize,
    pub has_next_page: bool,
    pub can_paginate: bool,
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
            let suffix = if self.has_next_page { "+" } else { "" };
            format!("{start}–{end}{suffix}")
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
pub enum OutputContent {
    Query {
        result: QueryResult,
        resolved_table: Option<TableInfo>,
        page_index: usize,
        page_size: usize,
        has_next_page: bool,
        can_paginate: bool,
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
                ..
            } => Some(ResultPageInfo {
                page_index: *page_index,
                page_size: *page_size,
                row_count: result.rows.len(),
                has_next_page: *has_next_page,
                can_paginate: *can_paginate,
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
}

pub struct QueryTab {
    pub id: Uuid,
    pub title: String,
    pub kind: TabKind,
    pub file_path: Option<PathBuf>,
    pub connection_id: Uuid,
    pub table_info: Option<TableInfo>,
    pub changeset: Option<ChangeSet>,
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
}

impl QueryTab {
    pub fn new(
        title: impl Into<String>,
        kind: TabKind,
        connection_id: Uuid,
        initial_sql: impl Into<String>,
        file_path: Option<PathBuf>,
        table_info: Option<TableInfo>,
        sql_lsp: Rc<SqlLspProvider>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let sql_str = initial_sql.into();
        let editor_state = cx.new(|cx| {
            let mut ed = EditorState::new(window, cx)
                .language("sql")
                .default_value(sql_str);
            ed.lsp_mut().completion_provider = Some(sql_lsp.clone());
            ed.lsp_mut().hover_provider = Some(sql_lsp.clone());
            ed.lsp_mut().semantic_tokens_provider = Some(sql_lsp);
            ed
        });
        let table_state = cx.new(|cx| {
            TableState::new(QueryTableDelegate::empty(), window, cx)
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
            file_path,
            connection_id,
            table_info,
            changeset,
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
            let (dirty, deleted) = match &self.changeset {
                Some(cs) => (cs.dirty_cells_map(), cs.deleted_rows_set()),
                None => Default::default(),
            };
            let table_info = self.table_info.clone();
            self.table_state.update(cx, |table, cx| {
                table.delegate_mut().set_table_info(table_info);
                table.delegate_mut().set_result_with_offset(res, row_offset);
                table.delegate_mut().set_overlays(dirty, deleted);
                table.refresh(cx);
            });
        }
    }

    pub fn sync_overlays_to_table(&self, cx: &mut App) {
        let (dirty, deleted) = match &self.changeset {
            Some(cs) => (cs.dirty_cells_map(), cs.deleted_rows_set()),
            None => Default::default(),
        };
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().set_overlays(dirty, deleted);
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
    use super::{OutputContent, ResultPageInfo, StatementResult};
    use opengrip_core::{EngineKind, QueryResult};
    use opengrip_sql::parse_explain_result;

    #[test]
    fn computes_result_page_ranges_and_nav_flags() {
        let p0 = ResultPageInfo {
            page_index: 0,
            page_size: 500,
            row_count: 500,
            has_next_page: true,
            can_paginate: true,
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
        };
        assert!(!single_small.has_prev());
        assert!(!single_small.has_next());
        assert_eq!(single_small.range_label(), "1–6");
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
}

use crate::results_table::QueryTableDelegate;
use crate::sql_lsp::SqlLspProvider;
use gpui_kit::component::input::{EditorState, InputState};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use opengrip_core::{CancelHandle, CellValue, ChangeSet, QueryResult, TableInfo};
use opengrip_sql::{QueryPlan, SafetyWarning};
use std::path::PathBuf;
use std::rc::Rc;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct StatementResult {
    pub label: String,
    pub source_sql: String,
    pub result: QueryResult,
    pub resolved_table: Option<TableInfo>,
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
    pub active_cancel: Option<CancelHandle>,
    pub last_error: Option<String>,
    pub last_plan: Option<QueryPlan>,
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
            ed.lsp_mut().hover_provider = Some(sql_lsp);
            ed
        });
        let table_state = cx.new(|cx| {
            TableState::new(QueryTableDelegate::empty(), window, cx)
                .cell_selectable(true)
                .row_selectable(true)
                .col_resizable(true)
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
            page_size: 200,
            page_index: 0,
            editor_state,
            table_state,
            results: Vec::new(),
            active_result_idx: 0,
            is_running: false,
            active_cancel: None,
            last_error: None,
            last_plan: None,
            safety_warnings: Vec::new(),
        }
    }

    pub fn active_result(&self) -> Option<&QueryResult> {
        self.results.get(self.active_result_idx).map(|r| &r.result)
    }

    pub fn active_statement_result(&self) -> Option<&StatementResult> {
        self.results.get(self.active_result_idx)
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
            .and_then(|r| r.resolved_table.clone());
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
            let (dirty, deleted) = match &self.changeset {
                Some(cs) => (cs.dirty_cells_map(), cs.deleted_rows_set()),
                None => Default::default(),
            };
            self.table_state.update(cx, |table, cx| {
                table.delegate_mut().set_result(res);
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

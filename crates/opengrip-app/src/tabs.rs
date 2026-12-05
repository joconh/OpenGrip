use crate::results_table::QueryTableDelegate;
use gpui_kit::component::input::EditorState;
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use opengrip_core::{CancelHandle, QueryResult};
use opengrip_sql::SafetyWarning;
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct StatementResult {
    pub label: String,
    pub result: QueryResult,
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
    pub editor_state: Entity<EditorState>,
    pub table_state: Entity<TableState<QueryTableDelegate>>,
    pub results: Vec<StatementResult>,
    pub active_result_idx: usize,
    pub is_running: bool,
    pub active_cancel: Option<CancelHandle>,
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
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let sql_str = initial_sql.into();
        let editor_state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .default_value(sql_str)
        });
        let table_state = cx.new(|cx| {
            TableState::new(QueryTableDelegate::empty(), window, cx)
                .cell_selectable(true)
                .row_selectable(true)
                .col_resizable(true)
        });

        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            kind,
            file_path,
            connection_id,
            editor_state,
            table_state,
            results: Vec::new(),
            active_result_idx: 0,
            is_running: false,
            active_cancel: None,
            last_error: None,
            safety_warnings: Vec::new(),
        }
    }

    pub fn active_result(&self) -> Option<&QueryResult> {
        self.results.get(self.active_result_idx).map(|r| &r.result)
    }

    pub fn sync_active_result_to_table(&self, cx: &mut App) {
        if let Some(res) = self.active_result().cloned() {
            self.table_state.update(cx, |table, cx| {
                table.delegate_mut().set_result(res);
                table.refresh(cx);
            });
        }
    }
}

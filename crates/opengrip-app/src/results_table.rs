use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;
use opengrip_core::{CellValue, QueryResult};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

pub struct QueryTableDelegate {
    result: QueryResult,
    columns: Vec<Column>,
    sort_col: Option<usize>,
    sort_dir: ColumnSort,
    dirty_cells: HashMap<(usize, usize), CellValue>,
    deleted_rows: HashSet<usize>,
}

impl QueryTableDelegate {
    pub fn empty() -> Self {
        Self {
            result: QueryResult::empty(0),
            columns: Vec::new(),
            sort_col: None,
            sort_dir: ColumnSort::Default,
            dirty_cells: HashMap::new(),
            deleted_rows: HashSet::new(),
        }
    }

    pub fn set_result(&mut self, result: QueryResult) {
        self.columns = build_columns(&result);
        self.result = result;
        self.sort_col = None;
        self.sort_dir = ColumnSort::Default;
        self.dirty_cells.clear();
        self.deleted_rows.clear();
    }

    pub fn set_overlays(
        &mut self,
        dirty_cells: HashMap<(usize, usize), CellValue>,
        deleted_rows: HashSet<usize>,
    ) {
        self.dirty_cells = dirty_cells;
        self.deleted_rows = deleted_rows;
    }

    pub fn display_value(&self, row_ix: usize, col_ix: usize) -> Option<&CellValue> {
        if let Some(edited) = self.dirty_cells.get(&(row_ix, col_ix)) {
            return Some(edited);
        }
        self.result.rows.get(row_ix).and_then(|r| r.get(col_ix))
    }
}

fn build_columns(result: &QueryResult) -> Vec<Column> {
    result
        .columns
        .iter()
        .enumerate()
        .map(|(ix, col)| {
            let max_sample_len = result
                .rows
                .iter()
                .take(40)
                .filter_map(|r| r.get(ix))
                .map(|cell| cell.display_text().len())
                .max()
                .unwrap_or(0);
            let chars = col.name.len().max(max_sample_len).clamp(8, 36);
            let width = px((chars as f32) * 8.5 + 36.0);

            let mut column = Column::new(format!("col-{ix}"), col.name.clone())
                .width(width)
                .sortable();

            let is_numeric = result
                .rows
                .first()
                .and_then(|r| r.get(ix))
                .is_some_and(|v| {
                    matches!(
                        v,
                        CellValue::Int(_) | CellValue::Float(_) | CellValue::Decimal(_)
                    )
                });
            if is_numeric {
                column = column.text_right();
            }
            column
        })
        .collect()
}

fn compare_cells(a: &CellValue, b: &CellValue) -> Ordering {
    match (a, b) {
        (CellValue::Null, CellValue::Null) => Ordering::Equal,
        (CellValue::Null, _) => Ordering::Greater,
        (_, CellValue::Null) => Ordering::Less,
        (CellValue::Int(x), CellValue::Int(y)) => x.cmp(y),
        (CellValue::Float(x), CellValue::Float(y)) => {
            x.partial_cmp(y).unwrap_or(Ordering::Equal)
        }
        (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
        _ => a.display_text().cmp(&b.display_text()),
    }
}

impl TableDelegate for QueryTableDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.result.rows.len()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        self.columns.get(col_ix).cloned().unwrap_or_default()
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.sort_col = Some(col_ix);
        self.sort_dir = sort;
        for (i, col) in self.columns.iter_mut().enumerate() {
            col.sort = Some(if i == col_ix {
                sort
            } else {
                ColumnSort::Default
            });
        }

        match sort {
            ColumnSort::Ascending => {
                self.result.rows.sort_by(|a, b| {
                    let va = a.get(col_ix).unwrap_or(&CellValue::Null);
                    let vb = b.get(col_ix).unwrap_or(&CellValue::Null);
                    compare_cells(va, vb)
                });
            }
            ColumnSort::Descending => {
                self.result.rows.sort_by(|a, b| {
                    let va = a.get(col_ix).unwrap_or(&CellValue::Null);
                    let vb = b.get(col_ix).unwrap_or(&CellValue::Null);
                    compare_cells(vb, va)
                });
            }
            ColumnSort::Default => {}
        }

        cx.notify();
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(meta) = self.result.columns.get(col_ix) else {
            return h_flex().into_any_element();
        };

        h_flex()
            .w_full()
            .gap_1p5()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground)
                    .truncate()
                    .child(meta.name.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .truncate()
                    .child(meta.type_name.to_lowercase()),
            )
            .into_any_element()
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let is_deleted = self.deleted_rows.contains(&row_ix);
        let edited_val = self.dirty_cells.get(&(row_ix, col_ix));
        let is_dirty = edited_val.is_some();

        let cell = edited_val
            .or_else(|| self.result.rows.get(row_ix).and_then(|row| row.get(col_ix)))
            .unwrap_or(&CellValue::Null);

        let text = if is_dirty {
            format!("● {}", cell.display_text())
        } else {
            cell.display_text()
        };

        if is_deleted {
            return div()
                .w_full()
                .px_1()
                .rounded_sm()
                .bg(cx.theme().danger.opacity(0.22))
                .text_xs()
                .line_through()
                .text_color(cx.theme().danger)
                .truncate()
                .child(cell.display_text());
        }

        if is_dirty {
            return div()
                .w_full()
                .px_1()
                .rounded_sm()
                .bg(cx.theme().warning.opacity(0.22))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().warning)
                .truncate()
                .child(text);
        }

        match cell {
            CellValue::Null => div()
                .w_full()
                .text_xs()
                .italic()
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child("NULL"),
            CellValue::Bool(val) => div()
                .w_full()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if *val {
                    cx.theme().success
                } else {
                    cx.theme().warning
                })
                .truncate()
                .child(text),
            CellValue::Int(_) | CellValue::Float(_) | CellValue::Decimal(_) => div()
                .w_full()
                .text_xs()
                .text_color(cx.theme().info)
                .truncate()
                .child(text),
            CellValue::Json(_) | CellValue::Bytes(_) => div()
                .w_full()
                .text_xs()
                .text_color(cx.theme().accent_foreground)
                .truncate()
                .child(text),
            _ => div()
                .w_full()
                .text_xs()
                .text_color(cx.theme().foreground)
                .truncate()
                .child(text),
        }
    }
}

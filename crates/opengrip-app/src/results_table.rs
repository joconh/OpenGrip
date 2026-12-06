use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_core::{CellSelection, CellValue, QueryResult};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

pub struct QueryTableDelegate {
    result: QueryResult,
    row_offset: usize,
    columns: Vec<Column>,
    sort_col: Option<usize>,
    sort_dir: ColumnSort,
    dirty_cells: HashMap<(usize, usize), CellValue>,
    deleted_rows: HashSet<usize>,
    selection: CellSelection,
    is_dragging: bool,
    is_dragging_rows: bool,
}

impl QueryTableDelegate {
    pub fn empty() -> Self {
        Self {
            result: QueryResult::empty(0),
            row_offset: 0,
            columns: Vec::new(),
            sort_col: None,
            sort_dir: ColumnSort::Default,
            dirty_cells: HashMap::new(),
            deleted_rows: HashSet::new(),
            selection: CellSelection::default(),
            is_dragging: false,
            is_dragging_rows: false,
        }
    }

    pub fn set_result_with_offset(&mut self, result: QueryResult, row_offset: usize) {
        self.row_offset = row_offset;
        self.columns = build_columns(&result, row_offset);
        self.result = result;
        self.sort_col = None;
        self.sort_dir = ColumnSort::Default;
        self.dirty_cells.clear();
        self.deleted_rows.clear();
        self.selection.clear();
        self.is_dragging = false;
        self.is_dragging_rows = false;
    }

    pub fn selection(&self) -> &CellSelection {
        &self.selection
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.is_dragging = false;
        self.is_dragging_rows = false;
    }

    pub fn select_all(&mut self) {
        self.selection
            .select_all(self.result.rows.len(), self.result.columns.len());
        self.is_dragging = false;
        self.is_dragging_rows = false;
    }

    pub fn current_result(&self) -> &QueryResult {
        &self.result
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

fn build_columns(result: &QueryResult, row_offset: usize) -> Vec<Column> {
    if result.columns.is_empty() {
        return Vec::new();
    }

    let max_row_num = row_offset.saturating_add(result.rows.len()).max(1);
    let row_digits = max_row_num.to_string().len();
    let gutter_width = px(((row_digits.max(2) as f32) * 8.5 + 24.0).clamp(44.0, 88.0));
    let mut cols = Vec::with_capacity(result.columns.len() + 1);
    cols.push(Column::new("row-num", "#").width(gutter_width).text_right());

    for (ix, col) in result.columns.iter().enumerate() {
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
        cols.push(column);
    }

    cols
}

fn compare_cells(a: &CellValue, b: &CellValue) -> Ordering {
    match (a, b) {
        (CellValue::Null, CellValue::Null) => Ordering::Equal,
        (CellValue::Null, _) => Ordering::Greater,
        (_, CellValue::Null) => Ordering::Less,
        (CellValue::Int(x), CellValue::Int(y)) => x.cmp(y),
        (CellValue::Float(x), CellValue::Float(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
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
        if col_ix == 0 {
            return;
        }
        let data_col = col_ix - 1;
        self.sort_col = Some(data_col);
        self.sort_dir = sort;
        for (i, col) in self.columns.iter_mut().enumerate() {
            if i == 0 {
                continue;
            }
            col.sort = Some(if i == col_ix {
                sort
            } else {
                ColumnSort::Default
            });
        }

        match sort {
            ColumnSort::Ascending => {
                self.result.rows.sort_by(|a, b| {
                    let va = a.get(data_col).unwrap_or(&CellValue::Null);
                    let vb = b.get(data_col).unwrap_or(&CellValue::Null);
                    compare_cells(va, vb)
                });
            }
            ColumnSort::Descending => {
                self.result.rows.sort_by(|a, b| {
                    let va = a.get(data_col).unwrap_or(&CellValue::Null);
                    let vb = b.get(data_col).unwrap_or(&CellValue::Null);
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
        if col_ix == 0 {
            return h_flex()
                .w_full()
                .justify_end()
                .items_center()
                .pr_1()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|table, _, _, cx| {
                        table.delegate_mut().select_all();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child("#"),
                )
                .into_any_element();
        }

        let data_col = col_ix - 1;
        let Some(meta) = self.result.columns.get(data_col) else {
            return h_flex().into_any_element();
        };

        let row_count = self.result.rows.len();
        let col_fully_selected = row_count > 0
            && (0..row_count.min(3)).all(|r| self.selection.contains(r, data_col))
            && self.selection.contains(row_count - 1, data_col);

        h_flex()
            .w_full()
            .gap_1p5()
            .items_center()
            .overflow_hidden()
            .when(col_fully_selected, |el| {
                el.px_1().rounded_sm().bg(cx.theme().primary.opacity(0.18))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |table, ev: &MouseDownEvent, _, cx| {
                    if ev.modifiers.shift || ev.modifiers.platform || ev.modifiers.control {
                        let rc = table.delegate().result.rows.len();
                        let additive = ev.modifiers.platform || ev.modifiers.control;
                        table
                            .delegate_mut()
                            .selection
                            .select_column(data_col, rc, additive);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if col_fully_selected {
                        cx.theme().primary
                    } else {
                        cx.theme().foreground
                    })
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
        if col_ix == 0 {
            let is_deleted = self.deleted_rows.contains(&row_ix);
            let col_count = self.result.columns.len();
            let row_selected = col_count > 0 && self.selection.contains(row_ix, 0);
            return h_flex()
                .w_full()
                .h_full()
                .justify_end()
                .items_center()
                .pr_1p5()
                .rounded_sm()
                .cursor_pointer()
                .when(is_deleted, |el| el.bg(cx.theme().danger.opacity(0.18)))
                .when(!is_deleted && row_selected, |el| {
                    el.bg(cx.theme().primary.opacity(0.18))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |table, ev: &MouseDownEvent, _, cx| {
                        let del = table.delegate_mut();
                        let cc = del.result.columns.len();
                        if ev.modifiers.shift {
                            del.selection.select_row_range(row_ix, cc);
                            del.is_dragging_rows = true;
                        } else if ev.modifiers.platform || ev.modifiers.control {
                            del.selection.toggle_row(row_ix, cc);
                            del.is_dragging_rows = false;
                        } else {
                            del.selection.select_row(row_ix, cc, false);
                            del.is_dragging_rows = true;
                        }
                        del.is_dragging = false;
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(move |table, ev: &MouseMoveEvent, _, cx| {
                    if table.delegate().is_dragging_rows {
                        if ev.dragging() {
                            let cc = table.delegate().result.columns.len();
                            table.delegate_mut().selection.select_row_range(row_ix, cc);
                            cx.notify();
                        } else {
                            table.delegate_mut().is_dragging_rows = false;
                        }
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|table, _, _, _| {
                        table.delegate_mut().is_dragging_rows = false;
                    }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if is_deleted {
                            cx.theme().danger
                        } else if row_selected {
                            cx.theme().primary
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(format!("{}", self.row_offset + row_ix + 1)),
                )
                .into_any_element();
        }

        let data_col = col_ix - 1;
        let is_deleted = self.deleted_rows.contains(&row_ix);
        let edited_val = self.dirty_cells.get(&(row_ix, data_col));
        let is_dirty = edited_val.is_some();
        let is_selected = self.selection.contains(row_ix, data_col);

        let cell = edited_val
            .or_else(|| {
                self.result
                    .rows
                    .get(row_ix)
                    .and_then(|row| row.get(data_col))
            })
            .unwrap_or(&CellValue::Null);

        let text = if is_dirty {
            format!("● {}", cell.display_text())
        } else {
            cell.display_text()
        };

        let inner = if is_deleted {
            div()
                .w_full()
                .px_1()
                .rounded_sm()
                .bg(cx.theme().danger.opacity(0.22))
                .text_xs()
                .line_through()
                .text_color(cx.theme().danger)
                .truncate()
                .child(cell.display_text())
        } else if is_dirty {
            div()
                .w_full()
                .px_1()
                .rounded_sm()
                .bg(cx.theme().warning.opacity(0.22))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().warning)
                .truncate()
                .child(text)
        } else {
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
        };

        div()
            .w_full()
            .h_full()
            .px_0p5()
            .rounded_sm()
            .when(is_selected, |el| el.bg(cx.theme().primary.opacity(0.22)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |table, ev: &MouseDownEvent, _, cx| {
                    let del = table.delegate_mut();
                    if ev.modifiers.shift {
                        del.selection.select_range_to(row_ix, data_col);
                        del.is_dragging = true;
                    } else if ev.modifiers.platform || ev.modifiers.control {
                        del.selection.toggle_cell(row_ix, data_col);
                        del.is_dragging = false;
                    } else {
                        del.selection.select_single(row_ix, data_col);
                        del.is_dragging = true;
                    }
                    del.is_dragging_rows = false;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |table, ev: &MouseMoveEvent, _, cx| {
                if table.delegate().is_dragging {
                    if ev.dragging() {
                        table
                            .delegate_mut()
                            .selection
                            .select_range_to(row_ix, data_col);
                        cx.notify();
                    } else {
                        table.delegate_mut().is_dragging = false;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|table, _, _, _| {
                    table.delegate_mut().is_dragging = false;
                    table.delegate_mut().is_dragging_rows = false;
                }),
            )
            .child(inner)
            .into_any_element()
    }
}

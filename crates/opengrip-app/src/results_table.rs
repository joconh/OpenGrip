use crate::assets::{SchemaObjectIcon, UiIcon, render_object_icon, render_ui_icon};
use crate::themes::DataGripTokens;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_core::{CellSelection, CellValue, QueryResult, TableInfo};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct ColumnTooltipData {
    table_name: Option<String>,
    col_name: String,
    data_type: String,
    is_pk: bool,
    fk_target: Option<String>,
    nullable: Option<bool>,
    default_value: Option<String>,
    indexes: Vec<(String, bool)>,
    comment: Option<String>,
}

struct ColumnHeaderTooltip {
    data: ColumnTooltipData,
}

impl ColumnHeaderTooltip {
    fn build(data: ColumnTooltipData, cx: &mut App) -> AnyView {
        cx.new(|_| Self { data }).into()
    }
}

impl Render for ColumnHeaderTooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.data;
        let header_title = match &d.table_name {
            Some(tbl) => format!("{tbl}.{}", d.col_name),
            None => d.col_name.clone(),
        };

        v_flex()
            .max_w(px(340.))
            .p_2p5()
            .gap_1p5()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            // Column name + type
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().popover_foreground)
                            .child(header_title),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(d.data_type.clone()),
                    ),
            )
            // Key & constraint pills
            .when(
                d.is_pk
                    || d.fk_target.is_some()
                    || d.nullable.is_some()
                    || d.default_value.is_some(),
                |col| {
                    let mut badges = h_flex().flex_wrap().gap_1().items_center();
                    if d.is_pk {
                        badges = badges.child(
                            h_flex()
                                .px_1p5()
                                .py_0p5()
                                .gap_1()
                                .items_center()
                                .rounded_sm()
                                .bg(rgb(0xe0a526).opacity(0.18))
                                .border_1()
                                .border_color(rgb(0xe0a526).opacity(0.5))
                                .child(render_object_icon(
                                    SchemaObjectIcon::Key,
                                    10.,
                                    rgb(0xe0a526).into(),
                                ))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xe0a526))
                                        .child("PRIMARY KEY"),
                                ),
                        );
                    }
                    if let Some(fk) = &d.fk_target {
                        badges = badges.child(
                            h_flex()
                                .px_1p5()
                                .py_0p5()
                                .gap_1()
                                .items_center()
                                .rounded_sm()
                                .bg(cx.theme().info.opacity(0.16))
                                .border_1()
                                .border_color(cx.theme().info.opacity(0.45))
                                .child(render_ui_icon(UiIcon::ForeignKey, 10., cx.theme().info))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().info)
                                        .child(format!("FK → {fk}")),
                                ),
                        );
                    }
                    if let Some(nullable) = d.nullable {
                        badges = badges.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(if nullable { "NULLABLE" } else { "NOT NULL" }),
                        );
                    }
                    if let Some(def) = &d.default_value {
                        badges = badges.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("DEFAULT {def}")),
                        );
                    }
                    col.child(badges)
                },
            )
            // Indexes
            .when(!d.indexes.is_empty(), |col| {
                let idx_text = d
                    .indexes
                    .iter()
                    .map(|(name, uniq)| {
                        if *uniq {
                            format!("{name} (UNIQUE)")
                        } else {
                            name.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                col.child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(render_object_icon(
                            SchemaObjectIcon::Index,
                            10.,
                            cx.theme().muted_foreground,
                        ))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("Index: {idx_text}")),
                        ),
                )
            })
            // Column comment
            .when_some(d.comment.clone(), |col, comment| {
                col.child(
                    div()
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_size(px(11.))
                        .text_color(cx.theme().foreground)
                        .child(comment),
                )
            })
            // Hint
            .child(
                div()
                    .pt_0p5()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_size(px(10.))
                    .text_color(cx.theme().muted_foreground)
                    .child("Drag to reorder · Click to sort · Right-click to pin · ⇧+Right-click to hide"),
            )
    }
}

pub struct QueryTableDelegate {
    result: QueryResult,
    table_info: Option<TableInfo>,
    row_offset: usize,
    columns: Vec<Column>,
    col_order: Vec<usize>,
    visible_data_cols: Vec<usize>,
    frozen_cols: Vec<usize>,
    hidden_cols: HashSet<usize>,
    transposed: bool,
    sort_col: Option<usize>,
    sort_dir: ColumnSort,
    dirty_cells: HashMap<(usize, usize), CellValue>,
    deleted_rows: HashSet<usize>,
    selection: CellSelection,
    is_dragging: bool,
    is_dragging_rows: bool,
    font_size: f32,
}

impl QueryTableDelegate {
    pub fn empty() -> Self {
        Self {
            result: QueryResult::empty(0),
            table_info: None,
            row_offset: 0,
            columns: Vec::new(),
            col_order: Vec::new(),
            visible_data_cols: Vec::new(),
            frozen_cols: Vec::new(),
            hidden_cols: HashSet::new(),
            transposed: false,
            sort_col: None,
            sort_dir: ColumnSort::Default,
            dirty_cells: HashMap::new(),
            deleted_rows: HashSet::new(),
            selection: CellSelection::default(),
            is_dragging: false,
            is_dragging_rows: false,
            font_size: 12.0,
        }
    }

    pub fn set_table_info(&mut self, table_info: Option<TableInfo>) {
        self.table_info = table_info;
    }

    pub fn set_font_size(&mut self, size: f32) {
        self.font_size = size.clamp(10.0, 20.0);
        if !self.result.columns.is_empty() {
            self.rebuild_layout();
        }
    }

    pub fn set_result_with_offset(&mut self, result: QueryResult, row_offset: usize) {
        let same_schema = !self.result.columns.is_empty()
            && self.result.columns.len() == result.columns.len()
            && self
                .result
                .columns
                .iter()
                .zip(result.columns.iter())
                .all(|(a, b)| a.name == b.name);
        self.row_offset = row_offset;
        self.result = result;
        if !same_schema {
            self.col_order = (0..self.result.columns.len()).collect();
            self.hidden_cols.clear();
            self.frozen_cols.clear();
        }
        self.rebuild_layout();
        self.sort_col = None;
        self.sort_dir = ColumnSort::Default;
        self.dirty_cells.clear();
        self.deleted_rows.clear();
        self.selection.clear();
        self.is_dragging = false;
        self.is_dragging_rows = false;
    }

    pub fn is_transposed(&self) -> bool {
        self.transposed
    }

    pub fn set_transposed(&mut self, transposed: bool) {
        self.transposed = transposed;
        self.rebuild_layout();
    }

    pub fn toggle_freeze_col(&mut self, data_col: usize) {
        if let Some(pos) = self.frozen_cols.iter().position(|&c| c == data_col) {
            self.frozen_cols.remove(pos);
        } else if data_col < self.result.columns.len() {
            self.frozen_cols.push(data_col);
        }
        self.rebuild_layout();
    }

    pub fn hide_col(&mut self, data_col: usize) {
        if self.visible_data_cols.len() > 1 {
            self.hidden_cols.insert(data_col);
            self.frozen_cols.retain(|&c| c != data_col);
            self.rebuild_layout();
        }
    }

    pub fn show_all_cols(&mut self) {
        self.hidden_cols.clear();
        self.rebuild_layout();
    }

    pub fn hidden_col_count(&self) -> usize {
        self.hidden_cols.len()
    }

    pub fn visual_to_data_col(&self, visual_col_ix: usize) -> Option<usize> {
        if self.transposed || visual_col_ix == 0 {
            return None;
        }
        self.visible_data_cols.get(visual_col_ix - 1).copied()
    }

    pub fn reorder_visible_column(&mut self, col_ix: usize, to_ix: usize) -> bool {
        if self.transposed
            || col_ix == 0
            || to_ix == 0
            || col_ix >= self.columns.len()
            || to_ix >= self.columns.len()
            || col_ix == to_ix
        {
            return false;
        }
        let data_col = self.visible_data_cols.remove(col_ix - 1);
        self.visible_data_cols.insert(to_ix - 1, data_col);

        let col = self.columns.remove(col_ix);
        self.columns.insert(to_ix, col);

        // Keep frozen_cols and col_order in sync with the new visual order.
        let new_frozen: Vec<usize> = self
            .visible_data_cols
            .iter()
            .copied()
            .filter(|c| self.frozen_cols.contains(c))
            .collect();
        self.frozen_cols = new_frozen;

        let mut next_order = self.visible_data_cols.clone();
        for &c in &self.col_order {
            if !next_order.contains(&c) && c < self.result.columns.len() {
                next_order.push(c);
            }
        }
        for c in 0..self.result.columns.len() {
            if !next_order.contains(&c) {
                next_order.push(c);
            }
        }
        self.col_order = next_order;
        true
    }

    fn rebuild_layout(&mut self) {
        let scale = (self.font_size / 12.0).max(0.85);
        if self.transposed {
            self.visible_data_cols = (0..self.result.columns.len()).collect();
            self.columns = build_transposed_columns(&self.result, self.row_offset, scale);
        } else {
            if self.col_order.len() != self.result.columns.len() {
                self.col_order = (0..self.result.columns.len()).collect();
            }
            let mut ordered = Vec::with_capacity(self.result.columns.len());
            for &fc in &self.frozen_cols {
                if fc < self.result.columns.len() && !self.hidden_cols.contains(&fc) {
                    ordered.push(fc);
                }
            }
            for &c in &self.col_order {
                if c < self.result.columns.len()
                    && !self.hidden_cols.contains(&c)
                    && !ordered.contains(&c)
                {
                    ordered.push(c);
                }
            }
            self.visible_data_cols = ordered;
            self.columns = build_columns(
                &self.result,
                self.row_offset,
                &self.visible_data_cols,
                &self.frozen_cols,
                scale,
            );
        }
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

fn build_transposed_columns(result: &QueryResult, row_offset: usize, scale: f32) -> Vec<Column> {
    if result.columns.is_empty() {
        return Vec::new();
    }
    let max_col_name = result
        .columns
        .iter()
        .map(|c| c.name.len())
        .max()
        .unwrap_or(10)
        .clamp(10, 32);
    let shown_rows = result.rows.len().min(60);
    let mut cols = Vec::with_capacity(shown_rows + 1);
    cols.push(
        Column::new("tr-col-name", "Column")
            .width(px((max_col_name as f32) * 8.5 * scale + 36.0))
            .fixed_left()
            .movable(false),
    );
    for r in 0..shown_rows {
        cols.push(
            Column::new(format!("tr-row-{r}"), format!("Row {}", row_offset + r + 1))
                .width(px(180.0 * scale))
                .movable(false),
        );
    }
    cols
}

fn build_columns(
    result: &QueryResult,
    row_offset: usize,
    visible_cols: &[usize],
    frozen_cols: &[usize],
    scale: f32,
) -> Vec<Column> {
    if result.columns.is_empty() {
        return Vec::new();
    }

    let max_row_num = row_offset.saturating_add(result.rows.len()).max(1);
    let row_digits = max_row_num.to_string().len();
    let gutter_width = px(((row_digits.max(2) as f32) * 8.5 * scale + 24.0).clamp(44.0, 96.0));
    let mut cols = Vec::with_capacity(visible_cols.len() + 1);
    cols.push(
        Column::new("row-num", "#")
            .width(gutter_width)
            .text_right()
            .fixed_left()
            .movable(false),
    );

    for &ix in visible_cols {
        let Some(col) = result.columns.get(ix) else {
            continue;
        };
        let max_sample_len = result
            .rows
            .iter()
            .take(40)
            .filter_map(|r| r.get(ix))
            .map(|cell| cell.display_text().len())
            .max()
            .unwrap_or(0);
        let chars = col.name.len().max(max_sample_len).clamp(8, 36);
        let width = px((chars as f32) * 8.5 * scale + 36.0);

        let is_frozen = frozen_cols.contains(&ix);
        let title = if is_frozen {
            format!("📌 {}", col.name)
        } else {
            col.name.clone()
        };
        let mut column = Column::new(format!("col-{ix}"), title)
            .width(width)
            .sortable()
            .movable(true);
        if is_frozen {
            column = column.fixed_left();
        }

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
        if self.transposed {
            self.result.columns.len()
        } else {
            self.result.rows.len()
        }
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        self.columns.get(col_ix).cloned().unwrap_or_default()
    }

    fn move_column(
        &mut self,
        col_ix: usize,
        to_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        if self.reorder_visible_column(col_ix, to_ix) {
            cx.notify();
        }
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        if self.transposed || col_ix == 0 {
            return;
        }
        let Some(data_col) = self.visible_data_cols.get(col_ix - 1).copied() else {
            return;
        };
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
        let font_px = px(self.font_size);
        let badge_px = px((self.font_size - 2.0).max(9.0));
        if self.transposed {
            let label = if col_ix == 0 {
                "Column".to_string()
            } else {
                format!("Row {}", self.row_offset + col_ix)
            };
            return h_flex()
                .w_full()
                .items_center()
                .child(
                    div()
                        .text_size(font_px)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if col_ix == 0 {
                            cx.theme().primary
                        } else {
                            cx.theme().foreground
                        })
                        .truncate()
                        .child(label),
                )
                .into_any_element();
        }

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
                        .text_size(font_px)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child("#"),
                )
                .into_any_element();
        }

        let Some(data_col) = self.visible_data_cols.get(col_ix - 1).copied() else {
            return h_flex().into_any_element();
        };
        let Some(meta) = self.result.columns.get(data_col) else {
            return h_flex().into_any_element();
        };
        let is_frozen = self.frozen_cols.contains(&data_col);

        let row_count = self.result.rows.len();
        let col_fully_selected = row_count > 0
            && (0..row_count.min(3)).all(|r| self.selection.contains(r, data_col))
            && self.selection.contains(row_count - 1, data_col);

        let col_info = self.table_info.as_ref().and_then(|t| t.column(&meta.name));
        let fk_info = self
            .table_info
            .as_ref()
            .and_then(|t| t.foreign_key_for_column(&meta.name));
        let idx_infos = self
            .table_info
            .as_ref()
            .map(|t| t.indexes_for_column(&meta.name))
            .unwrap_or_default();
        let is_pk = col_info.is_some_and(|c| c.is_primary_key);
        let is_fk = fk_info.is_some();
        let is_indexed = !idx_infos.is_empty();

        let tooltip_data = ColumnTooltipData {
            table_name: self.table_info.as_ref().map(|t| t.qualified_name()),
            col_name: meta.name.clone(),
            data_type: col_info
                .map(|c| c.data_type.to_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| meta.type_name.to_lowercase()),
            is_pk,
            fk_target: fk_info.map(|fk| {
                if fk.target_schema.is_empty() || fk.target_schema == "main" {
                    format!("{}.{}", fk.target_table, fk.target_column)
                } else {
                    format!(
                        "{}.{}.{}",
                        fk.target_schema, fk.target_table, fk.target_column
                    )
                }
            }),
            nullable: col_info.map(|c| c.nullable),
            default_value: col_info.and_then(|c| c.default_value.clone()),
            indexes: idx_infos
                .iter()
                .map(|ix| (ix.name.clone(), ix.is_unique))
                .collect(),
            comment: col_info.and_then(|c| c.comment.clone()),
        };

        h_flex()
            .id(SharedString::from(format!(
                "res-th-{data_col}-{}",
                meta.name
            )))
            .w_full()
            .gap_1()
            .items_center()
            .overflow_hidden()
            .tooltip(move |_, cx| ColumnHeaderTooltip::build(tooltip_data.clone(), cx))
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
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |table, ev: &MouseDownEvent, _, cx| {
                    // Right-click header: Shift+Right-click hides column; Right-click toggles Freeze Left!
                    if ev.modifiers.shift {
                        table.delegate_mut().hide_col(data_col);
                    } else {
                        table.delegate_mut().toggle_freeze_col(data_col);
                    }
                    table.refresh(cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .when(is_frozen, |row| {
                row.child(render_ui_icon(UiIcon::PinFilled, 11., cx.theme().primary))
            })
            .when(is_pk, |row| {
                row.child(render_object_icon(
                    SchemaObjectIcon::Key,
                    11.,
                    rgb(0xe0a526).into(),
                ))
            })
            .when(is_fk, |row| {
                row.child(render_ui_icon(UiIcon::ForeignKey, 11., cx.theme().info))
            })
            .when(!is_pk && !is_fk && is_indexed, |row| {
                row.child(render_object_icon(
                    SchemaObjectIcon::Index,
                    10.,
                    cx.theme().muted_foreground,
                ))
            })
            .child(
                div()
                    .text_size(font_px)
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
                    .text_size(badge_px)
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
        let font_px = px(self.font_size);
        let badge_px = px((self.font_size - 2.0).max(9.0));
        if self.transposed {
            if col_ix == 0 {
                let col_meta = self.result.columns.get(row_ix);
                let cname = col_meta.map(|m| m.name.clone()).unwrap_or_default();
                let ctype = col_meta
                    .map(|m| m.type_name.to_lowercase())
                    .unwrap_or_default();
                return h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(font_px)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .truncate()
                            .child(cname),
                    )
                    .child(
                        div()
                            .text_size(badge_px)
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(ctype),
                    )
                    .into_any_element();
            }
            let src_row = col_ix - 1;
            let src_col = row_ix;
            let cell = self
                .dirty_cells
                .get(&(src_row, src_col))
                .or_else(|| self.result.rows.get(src_row).and_then(|r| r.get(src_col)))
                .unwrap_or(&CellValue::Null);
            return div()
                .w_full()
                .text_size(font_px)
                .text_color(if matches!(cell, CellValue::Null) {
                    cx.theme().muted_foreground
                } else {
                    cx.theme().foreground
                })
                .truncate()
                .child(cell.display_text())
                .into_any_element();
        }

        let tokens = DataGripTokens::for_theme(cx);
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
                .bg(if is_deleted {
                    cx.theme().danger.opacity(0.18)
                } else if row_selected {
                    tokens.selection_bg
                } else {
                    tokens.gutter_bg
                })
                .cursor_pointer()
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
                        .text_size(font_px)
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

        let Some(data_col) = self.visible_data_cols.get(col_ix - 1).copied() else {
            return div().into_any_element();
        };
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
                .text_size(font_px)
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
                .text_size(font_px)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().warning)
                .truncate()
                .child(text)
        } else {
            match cell {
                CellValue::Null => div().w_full().flex().items_center().child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .bg(tokens.null_badge_bg)
                        .text_size(badge_px)
                        .italic()
                        .text_color(cx.theme().muted_foreground)
                        .child("<null>"),
                ),
                CellValue::Bool(val) => div()
                    .w_full()
                    .text_size(font_px)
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
                    .flex()
                    .justify_end()
                    .text_size(font_px)
                    .text_color(cx.theme().info)
                    .truncate()
                    .child(text),
                CellValue::Json(_) | CellValue::Bytes(_) => div()
                    .w_full()
                    .text_size(font_px)
                    .text_color(cx.theme().accent_foreground)
                    .truncate()
                    .child(text),
                _ => div()
                    .w_full()
                    .text_size(font_px)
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
            .when(is_selected, |el| el.bg(tokens.selection_bg))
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

#[cfg(test)]
mod tests {
    use super::QueryTableDelegate;
    use opengrip_core::{CellValue, ColumnMeta, QueryResult};

    fn sample_result(names: &[&str]) -> QueryResult {
        QueryResult {
            columns: names
                .iter()
                .map(|n| ColumnMeta {
                    name: (*n).to_string(),
                    type_name: "text".to_string(),
                    nullable: Some(true),
                })
                .collect(),
            rows: vec![names.iter().map(|n| CellValue::Text((*n).into())).collect()],
            elapsed_ms: 1,
            rows_affected: None,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn moves_columns_and_preserves_order_across_same_schema_pages() {
        let mut del = QueryTableDelegate::empty();
        del.set_result_with_offset(sample_result(&["id", "name", "email"]), 0);
        assert_eq!(del.visible_data_cols, vec![0, 1, 2]);

        // Gutter column 0 cannot be moved or targeted
        assert!(!del.reorder_visible_column(0, 2));
        assert!(!del.reorder_visible_column(2, 0));

        // Drag "email" (visual index 3) before "id" (visual index 1)
        assert!(del.reorder_visible_column(3, 1));
        assert_eq!(del.visible_data_cols, vec![2, 0, 1]);
        assert_eq!(del.visual_to_data_col(1), Some(2));
        assert_eq!(del.visual_to_data_col(2), Some(0));
        assert_eq!(del.visual_to_data_col(3), Some(1));

        // Paging with the same schema preserves custom column order
        del.set_result_with_offset(sample_result(&["id", "name", "email"]), 500);
        assert_eq!(del.visible_data_cols, vec![2, 0, 1]);

        // Font size change rebuild also preserves custom column order
        del.set_font_size(14.0);
        assert_eq!(del.visible_data_cols, vec![2, 0, 1]);

        // Different query schema resets to default order
        del.set_result_with_offset(sample_result(&["org_id", "slug"]), 0);
        assert_eq!(del.visible_data_cols, vec![0, 1]);
    }
}

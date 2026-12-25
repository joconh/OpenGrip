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
    row_order: Vec<usize>,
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
    inserted_rows: Vec<Vec<CellValue>>,
    search_matches: HashSet<(usize, usize)>,
    selection: CellSelection,
    is_dragging: bool,
    is_dragging_rows: bool,
    font_size: f32,
}

impl QueryTableDelegate {
    pub fn empty() -> Self {
        Self {
            result: QueryResult::empty(0),
            row_order: Vec::new(),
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
            inserted_rows: Vec::new(),
            search_matches: HashSet::new(),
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
        self.row_order = (0..result.rows.len()).collect();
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

    pub fn is_col_hidden(&self, data_col: usize) -> bool {
        self.hidden_cols.contains(&data_col)
    }

    pub fn toggle_col_visibility(&mut self, data_col: usize) {
        if self.hidden_cols.contains(&data_col) {
            self.hidden_cols.remove(&data_col);
            self.rebuild_layout();
        } else {
            self.hide_col(data_col);
        }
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

    pub fn select_single_cell(&mut self, row: usize, data_col: usize) {
        self.selection.select_single(row, data_col);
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

    pub fn data_to_visual_row(&self, data_row: usize) -> Option<usize> {
        self.row_order.iter().position(|&d| d == data_row)
    }

    pub fn visual_to_data_row(&self, visual_row_ix: usize) -> Option<usize> {
        self.row_order.get(visual_row_ix).copied()
    }

    pub fn display_result(&self) -> std::borrow::Cow<'_, QueryResult> {
        if self.sort_col.is_none() || self.sort_dir == ColumnSort::Default {
            return std::borrow::Cow::Borrowed(&self.result);
        }
        let rows = self
            .row_order
            .iter()
            .filter_map(|&idx| self.result.rows.get(idx).cloned())
            .collect();
        std::borrow::Cow::Owned(QueryResult {
            columns: self.result.columns.clone(),
            rows,
            rows_affected: self.result.rows_affected,
            elapsed_ms: self.result.elapsed_ms,
            truncated: self.result.truncated,
            messages: self.result.messages.clone(),
        })
    }

    pub fn set_overlays(
        &mut self,
        dirty_cells: HashMap<(usize, usize), CellValue>,
        deleted_rows: HashSet<usize>,
    ) {
        self.dirty_cells = dirty_cells;
        self.deleted_rows = deleted_rows;
    }

    pub fn set_inserted_rows(&mut self, rows: Vec<Vec<CellValue>>) {
        self.inserted_rows = rows;
    }

    pub fn set_search_matches(&mut self, matches: HashSet<(usize, usize)>) {
        self.search_matches = matches;
    }

    pub fn display_value(&self, row_ix: usize, col_ix: usize) -> Option<&CellValue> {
        if let Some(edited) = self.dirty_cells.get(&(row_ix, col_ix)) {
            return Some(edited);
        }
        self.result.rows.get(row_ix).and_then(|r| r.get(col_ix))
    }

    pub fn sort_by_visual_col(&mut self, col_ix: usize, sort: ColumnSort) -> bool {
        if self.transposed || col_ix == 0 {
            return false;
        }
        let Some(data_col) = self.visible_data_cols.get(col_ix - 1).copied() else {
            return false;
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
                self.row_order.sort_by(|&a, &b| {
                    let va = self
                        .result
                        .rows
                        .get(a)
                        .and_then(|r| r.get(data_col))
                        .unwrap_or(&CellValue::Null);
                    let vb = self
                        .result
                        .rows
                        .get(b)
                        .and_then(|r| r.get(data_col))
                        .unwrap_or(&CellValue::Null);
                    compare_cells(va, vb)
                });
            }
            ColumnSort::Descending => {
                self.row_order.sort_by(|&a, &b| {
                    let va = self
                        .result
                        .rows
                        .get(a)
                        .and_then(|r| r.get(data_col))
                        .unwrap_or(&CellValue::Null);
                    let vb = self
                        .result
                        .rows
                        .get(b)
                        .and_then(|r| r.get(data_col))
                        .unwrap_or(&CellValue::Null);
                    compare_cells(vb, va)
                });
            }
            ColumnSort::Default => {
                self.sort_col = None;
                self.row_order = (0..self.result.rows.len()).collect();
            }
        }

        self.selection.clear();
        self.is_dragging = false;
        self.is_dragging_rows = false;
        true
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
            .map(|cell| cell.display_len_capped(36))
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
        (CellValue::Decimal(x), CellValue::Decimal(y)) => {
            match (x.parse::<f64>(), y.parse::<f64>()) {
                (Ok(fx), Ok(fy)) => fx.partial_cmp(&fy).unwrap_or(Ordering::Equal),
                _ => x.cmp(y),
            }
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
        if self.transposed {
            self.result.columns.len()
        } else {
            self.result.rows.len() + self.inserted_rows.len()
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
        if self.sort_by_visual_col(col_ix, sort) {
            cx.notify();
        }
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
            let src_row = self.visual_to_data_row(col_ix - 1).unwrap_or(col_ix - 1);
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
                .child(cell.grid_preview(256))
                .into_any_element();
        }

        let tokens = DataGripTokens::for_theme(cx);
        let base_rows = self.result.rows.len();
        if row_ix >= base_rows {
            let ins_idx = row_ix - base_rows;
            if col_ix == 0 {
                return h_flex()
                    .w_full()
                    .h_full()
                    .justify_end()
                    .items_center()
                    .pr_1p5()
                    .bg(cx.theme().success.opacity(0.18))
                    .child(
                        div()
                            .text_size(font_px)
                            .font_weight(FontWeight::BOLD)
                            .text_color(cx.theme().success)
                            .child("+"),
                    )
                    .into_any_element();
            }
            let Some(data_col) = self.visible_data_cols.get(col_ix - 1).copied() else {
                return div().into_any_element();
            };
            let cell = self
                .inserted_rows
                .get(ins_idx)
                .and_then(|r| r.get(data_col))
                .unwrap_or(&CellValue::Null);
            return div()
                .w_full()
                .h_full()
                .px_1()
                .flex()
                .items_center()
                .bg(cx.theme().success.opacity(0.12))
                .text_size(font_px)
                .text_color(cx.theme().foreground)
                .truncate()
                .child(cell.grid_preview(256))
                .into_any_element();
        }
        let data_row = self.visual_to_data_row(row_ix).unwrap_or(row_ix);
        if col_ix == 0 {
            let is_deleted = self.deleted_rows.contains(&data_row);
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
        let is_deleted = self.deleted_rows.contains(&data_row);
        let edited_val = self.dirty_cells.get(&(data_row, data_col));
        let is_dirty = edited_val.is_some();
        let is_selected = self.selection.contains(row_ix, data_col);
        let is_search_hit = self.search_matches.contains(&(data_row, data_col));

        let cell = edited_val
            .or_else(|| {
                self.result
                    .rows
                    .get(data_row)
                    .and_then(|row| row.get(data_col))
            })
            .unwrap_or(&CellValue::Null);

        let preview = cell.grid_preview(256);
        let text = if is_dirty {
            format!("● {preview}")
        } else {
            preview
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
                .child(text)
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
            .when(is_search_hit && !is_selected, |el| {
                el.bg(cx.theme().warning.opacity(0.22))
            })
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
    extern crate gpui_kit as gpui;

    use super::{QueryTableDelegate, build_columns, build_transposed_columns, compare_cells};
    use gpui_kit::component::table::{ColumnFixed, ColumnSort, TableDelegate as _, TableState};
    use gpui_kit::{TextAlign, px};
    use opengrip_core::{
        CellValue, ColumnInfo, ColumnMeta, ForeignKeyInfo, IndexInfo, QueryResult, TableInfo,
        TableKind,
    };
    use std::cmp::Ordering;
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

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

    fn typed_result() -> QueryResult {
        QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    type_name: "bigint".into(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "name".into(),
                    type_name: "text".into(),
                    nullable: Some(true),
                },
                ColumnMeta {
                    name: "score".into(),
                    type_name: "float8".into(),
                    nullable: Some(true),
                },
                ColumnMeta {
                    name: "active".into(),
                    type_name: "bool".into(),
                    nullable: Some(false),
                },
            ],
            rows: vec![
                vec![
                    CellValue::Int(30),
                    CellValue::Text(Arc::from("Charlie")),
                    CellValue::Float(1.5),
                    CellValue::Bool(true),
                ],
                vec![
                    CellValue::Int(10),
                    CellValue::Null,
                    CellValue::Float(9.25),
                    CellValue::Bool(false),
                ],
                vec![
                    CellValue::Int(20),
                    CellValue::Text(Arc::from("Alice")),
                    CellValue::Float(4.0),
                    CellValue::Bool(true),
                ],
            ],
            elapsed_ms: 3,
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
        assert!(!del.reorder_visible_column(1, 1));
        assert!(!del.reorder_visible_column(99, 1));

        // Drag "email" (visual index 3) before "id" (visual index 1)
        assert!(del.reorder_visible_column(3, 1));
        assert_eq!(del.visible_data_cols, vec![2, 0, 1]);
        assert_eq!(del.visual_to_data_col(0), None);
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

    #[test]
    fn freeze_hide_show_and_transpose_columns() {
        let mut del = QueryTableDelegate::empty();
        assert!(!del.is_transposed());
        assert_eq!(del.hidden_col_count(), 0);
        assert!(del.current_result().columns.is_empty());

        del.set_result_with_offset(sample_result(&["a", "b", "c"]), 0);
        // Font size clamps between 10 and 20
        del.set_font_size(4.0);
        assert_eq!(del.font_size, 10.0);
        del.set_font_size(99.0);
        assert_eq!(del.font_size, 20.0);

        // Freeze column 2 ("c") -> moves to first visual data slot with pin
        del.toggle_freeze_col(2);
        assert_eq!(del.visible_data_cols, vec![2, 0, 1]);
        assert!(del.columns[1].name.contains("📌"));
        assert_eq!(del.columns[1].fixed, Some(ColumnFixed::Left));

        // Out-of-bounds freeze is ignored
        del.toggle_freeze_col(99);
        assert_eq!(del.frozen_cols, vec![2]);

        // Hide frozen column 2 -> also unfreezes it
        del.hide_col(2);
        assert_eq!(del.hidden_col_count(), 1);
        assert!(del.frozen_cols.is_empty());
        assert_eq!(del.visible_data_cols, vec![0, 1]);

        // Hide column 0 -> 1 column remains
        del.hide_col(0);
        assert_eq!(del.hidden_col_count(), 2);
        assert_eq!(del.visible_data_cols, vec![1]);

        // Guard: cannot hide the last remaining visible column
        del.hide_col(1);
        assert_eq!(del.hidden_col_count(), 2);
        assert_eq!(del.visible_data_cols, vec![1]);

        // Show all restores every column
        del.show_all_cols();
        assert_eq!(del.hidden_col_count(), 0);
        assert_eq!(del.visible_data_cols.len(), 3);

        // Unfreezing a frozen column works
        del.toggle_freeze_col(1);
        assert_eq!(del.frozen_cols, vec![1]);
        del.toggle_freeze_col(1);
        assert!(del.frozen_cols.is_empty());

        // Transposed mode disables visual_to_data_col & reorder_visible_column, caps at 60 rows
        let mut many = sample_result(&["k", "v"]);
        many.rows = (0..80)
            .map(|i| vec![CellValue::Int(i), CellValue::Text(Arc::from("x"))])
            .collect();
        del.set_result_with_offset(many, 100);
        del.set_transposed(true);
        assert!(del.is_transposed());
        assert_eq!(del.visual_to_data_col(1), None);
        assert!(!del.reorder_visible_column(1, 2));
        // 1 header column ("Column") + 60 capped row columns
        assert_eq!(del.columns.len(), 61);
        assert_eq!(del.columns[1].name.as_ref(), "Row 101");
        assert_eq!(del.columns[60].name.as_ref(), "Row 160");

        assert!(build_transposed_columns(&QueryResult::empty(0), 0, 1.0).is_empty());
    }

    #[test]
    fn overlays_display_value_selection_and_table_info() {
        let mut del = QueryTableDelegate::empty();
        let info = TableInfo {
            schema: "public".into(),
            name: "users".into(),
            kind: TableKind::Table,
            columns: vec![ColumnInfo {
                name: "id".into(),
                data_type: "bigint".into(),
                nullable: false,
                is_primary_key: true,
                default_value: Some("nextval('id')".into()),
                comment: Some("Primary identifier".into()),
                enum_values: Vec::new(),
            }],
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };
        del.set_table_info(Some(info));
        assert!(del.table_info.is_some());

        del.set_result_with_offset(typed_result(), 0);
        assert_eq!(
            del.display_value(0, 1),
            Some(&CellValue::Text(Arc::from("Charlie")))
        );
        assert_eq!(del.display_value(99, 0), None);

        let mut dirty = HashMap::new();
        dirty.insert((0, 1), CellValue::Text(Arc::from("Edited")));
        let mut deleted = HashSet::new();
        deleted.insert(2);
        del.set_overlays(dirty, deleted);
        assert_eq!(
            del.display_value(0, 1),
            Some(&CellValue::Text(Arc::from("Edited")))
        );
        assert_eq!(
            del.display_value(2, 1),
            Some(&CellValue::Text(Arc::from("Alice")))
        );

        // Selection helpers
        assert!(del.selection().is_empty());
        del.select_all();
        assert!(!del.selection().is_empty());
        assert!(del.selection().contains(0, 0));
        assert!(del.selection().contains(2, 3));
        del.clear_selection();
        assert!(del.selection().is_empty());
    }

    #[test]
    fn compare_cells_and_build_columns_cover_all_types() {
        assert_eq!(
            compare_cells(&CellValue::Null, &CellValue::Null),
            Ordering::Equal
        );
        assert_eq!(
            compare_cells(&CellValue::Null, &CellValue::Int(1)),
            Ordering::Greater
        );
        assert_eq!(
            compare_cells(&CellValue::Int(1), &CellValue::Null),
            Ordering::Less
        );
        assert_eq!(
            compare_cells(&CellValue::Int(1), &CellValue::Int(2)),
            Ordering::Less
        );
        assert_eq!(
            compare_cells(&CellValue::Float(1.0), &CellValue::Float(2.0)),
            Ordering::Less
        );
        assert_eq!(
            compare_cells(&CellValue::Float(f64::NAN), &CellValue::Float(1.0)),
            Ordering::Equal
        );
        assert_eq!(
            compare_cells(&CellValue::Bool(false), &CellValue::Bool(true)),
            Ordering::Less
        );
        assert_eq!(
            compare_cells(
                &CellValue::Decimal(Arc::from("9.5")),
                &CellValue::Decimal(Arc::from("10.5"))
            ),
            Ordering::Less
        );
        assert_eq!(
            compare_cells(
                &CellValue::Decimal(Arc::from("10.5")),
                &CellValue::Decimal(Arc::from("20.5"))
            ),
            Ordering::Less
        );
        assert_eq!(
            compare_cells(
                &CellValue::Text(Arc::from("a")),
                &CellValue::Text(Arc::from("b"))
            ),
            Ordering::Less
        );

        // build_columns empty
        assert!(build_columns(&QueryResult::empty(0), 0, &[], &[], 1.0).is_empty());

        // Width clamp (8..=36), numeric right-align, frozen fixed_left
        let res = QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "x".into(),
                    type_name: "int".into(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "long_text".into(),
                    type_name: "text".into(),
                    nullable: Some(true),
                },
            ],
            rows: vec![vec![
                CellValue::Int(1),
                CellValue::Text(Arc::from("a".repeat(100))),
            ]],
            elapsed_ms: 1,
            rows_affected: None,
            truncated: false,
            messages: Vec::new(),
        };
        let cols = build_columns(&res, 1000, &[0, 1, 99], &[0], 1.0);
        // gutter + 2 valid cols (out-of-bounds 99 skipped)
        assert_eq!(cols.len(), 3);
        assert_eq!(cols[0].name.as_ref(), "#");
        assert_eq!(cols[1].fixed, Some(ColumnFixed::Left));
        assert_eq!(cols[1].align, TextAlign::Right);
        assert_eq!(cols[1].width, px(8.0 * 8.5 + 36.0)); // min clamp = 8 chars
        assert_eq!(cols[2].width, px(36.0 * 8.5 + 36.0)); // max clamp = 36 chars
    }

    #[test]
    fn sort_by_visual_col_handles_asc_desc_default_and_guards() {
        let mut del = QueryTableDelegate::empty();
        del.set_result_with_offset(typed_result(), 0);

        // Gutter col 0 and out-of-bounds return false
        assert!(!del.sort_by_visual_col(0, ColumnSort::Ascending));
        assert!(!del.sort_by_visual_col(99, ColumnSort::Ascending));

        // Sort by "id" (visual col 1) ascending -> 10, 20, 30
        assert!(del.sort_by_visual_col(1, ColumnSort::Ascending));
        let sorted = del.display_result();
        let ids: Vec<&CellValue> = sorted.rows.iter().map(|r| &r[0]).collect();
        assert_eq!(
            ids,
            vec![
                &CellValue::Int(10),
                &CellValue::Int(20),
                &CellValue::Int(30)
            ]
        );
        // Canonical rows remain untouched; visual_to_data_row maps back accurately.
        assert_eq!(del.current_result().rows[0][0], CellValue::Int(30));
        assert_eq!(del.visual_to_data_row(0), Some(1));
        assert_eq!(del.visual_to_data_row(1), Some(2));
        assert_eq!(del.visual_to_data_row(2), Some(0));
        assert_eq!(del.columns[1].sort, Some(ColumnSort::Ascending));
        assert_eq!(del.columns[2].sort, Some(ColumnSort::Default));

        // Sort by "name" (visual col 2) descending -> Null comes first in desc (compare_cells(Null, _) = Greater)
        assert!(del.sort_by_visual_col(2, ColumnSort::Descending));
        let desc = del.display_result();
        assert_eq!(desc.rows[0][1], CellValue::Null);
        assert_eq!(desc.rows[1][1], CellValue::Text(Arc::from("Charlie")));
        assert_eq!(desc.rows[2][1], CellValue::Text(Arc::from("Alice")));
        assert_eq!(del.visual_to_data_row(0), Some(1));
        assert_eq!(del.columns[1].sort, Some(ColumnSort::Default));
        assert_eq!(del.columns[2].sort, Some(ColumnSort::Descending));

        // ColumnSort::Default restores original row order [0, 1, 2]
        assert!(del.sort_by_visual_col(2, ColumnSort::Default));
        assert_eq!(del.columns[2].sort, Some(ColumnSort::Default));
        assert_eq!(del.visual_to_data_row(0), Some(0));
        assert_eq!(del.visual_to_data_row(1), Some(1));
        assert_eq!(del.visual_to_data_row(2), Some(2));
        assert_eq!(del.display_result().rows[0][0], CellValue::Int(30));

        // Transposed returns false
        del.set_transposed(true);
        assert!(!del.sort_by_visual_col(1, ColumnSort::Ascending));
    }

    #[gpui::test]
    fn table_delegate_renders_normal_and_transposed_cells_in_table_state(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (table_entity, cx) = cx.add_window_view(|window, cx| {
            let mut del = QueryTableDelegate::empty();
            del.set_table_info(Some(TableInfo {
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
                        comment: Some("pk".into()),
                        enum_values: Vec::new(),
                    },
                    ColumnInfo {
                        name: "org_id".into(),
                        data_type: "bigint".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                    ColumnInfo {
                        name: "name".into(),
                        data_type: "text".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                ],
                foreign_keys: vec![ForeignKeyInfo {
                    column: "org_id".into(),
                    target_schema: "public".into(),
                    target_table: "orgs".into(),
                    target_column: "id".into(),
                }],
                indexes: vec![IndexInfo {
                    name: "idx_users_name".into(),
                    columns: vec!["name".into()],
                    is_unique: true,
                    is_primary: false,
                }],
                triggers: vec![],
                row_estimate: None,
                comment: None,
                check_constraints: Vec::new(),
            }));

            let res = QueryResult {
                columns: vec![
                    ColumnMeta {
                        name: "id".into(),
                        type_name: "bigint".into(),
                        nullable: Some(false),
                    },
                    ColumnMeta {
                        name: "org_id".into(),
                        type_name: "bigint".into(),
                        nullable: Some(true),
                    },
                    ColumnMeta {
                        name: "name".into(),
                        type_name: "text".into(),
                        nullable: Some(true),
                    },
                    ColumnMeta {
                        name: "payload".into(),
                        type_name: "jsonb".into(),
                        nullable: Some(true),
                    },
                    ColumnMeta {
                        name: "active".into(),
                        type_name: "bool".into(),
                        nullable: Some(false),
                    },
                ],
                rows: vec![
                    vec![
                        CellValue::Int(1),
                        CellValue::Int(10),
                        CellValue::Text(Arc::from("Alice")),
                        CellValue::Json(Arc::from("{}")),
                        CellValue::Bool(true),
                    ],
                    vec![
                        CellValue::Int(2),
                        CellValue::Null,
                        CellValue::Text(Arc::from("Bob")),
                        CellValue::Bytes(Arc::from([0xde, 0xad])),
                        CellValue::Bool(false),
                    ],
                ],
                elapsed_ms: 1,
                rows_affected: None,
                truncated: false,
                messages: Vec::new(),
            };
            del.set_result_with_offset(res, 0);
            let mut dirty = HashMap::new();
            dirty.insert((0, 2), CellValue::Text(Arc::from("Alicia")));
            let mut deleted = HashSet::new();
            deleted.insert(1);
            del.set_overlays(dirty, deleted);
            TableState::new(del, window, cx)
        });
        cx.run_until_parked();

        table_entity.update(cx, |table, cx| {
            assert_eq!(table.delegate().columns_count(cx), 6);
            assert_eq!(table.delegate().rows_count(cx), 2);
            assert_eq!(table.delegate().column(0, cx).name.as_ref(), "#");
            table.delegate_mut().set_transposed(true);
            assert_eq!(table.delegate().rows_count(cx), 5);
            table.refresh(cx);
        });
        cx.run_until_parked();
    }

    #[test]
    fn wide_and_deep_result_grid_builds_columns_and_previews_efficiently() {
        let cols: Vec<ColumnMeta> = (0..200)
            .map(|i| ColumnMeta {
                name: format!("col_{i}"),
                type_name: "TEXT".into(),
                nullable: Some(true),
            })
            .collect();
        let big_blob: Arc<str> = Arc::from("x".repeat(64 * 1024));
        let rows: Vec<Vec<CellValue>> = (0..1_000)
            .map(|r| {
                (0..200)
                    .map(|c| {
                        if c == 0 {
                            CellValue::Int(r as i64)
                        } else if c % 50 == 0 {
                            CellValue::Text(Arc::clone(&big_blob))
                        } else {
                            CellValue::Text(Arc::from("val"))
                        }
                    })
                    .collect()
            })
            .collect();

        let res = QueryResult {
            columns: cols,
            rows,
            rows_affected: None,
            elapsed_ms: 5,
            truncated: false,
            messages: Vec::new(),
        };

        let mut del = QueryTableDelegate::empty();
        del.set_result_with_offset(res, 0);
        assert_eq!(del.columns.len(), 201);
        assert_eq!(del.result.rows.len(), 1_000);
        // Huge blob cells produce short bounded previews
        let preview = del.display_value(0, 50).unwrap().grid_preview(256);
        assert_eq!(preview.chars().count(), 257);
    }
}

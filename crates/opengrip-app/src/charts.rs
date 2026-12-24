use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;
use opengrip_core::{CellValue, QueryResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartKind {
    #[default]
    Bar,
    HorizontalBar,
    Line,
    Scatter,
}

impl ChartKind {
    pub const ALL: &'static [ChartKind] = &[
        ChartKind::Bar,
        ChartKind::HorizontalBar,
        ChartKind::Line,
        ChartKind::Scatter,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bar => "Bar",
            Self::HorizontalBar => "H-Bar",
            Self::Line => "Line",
            Self::Scatter => "Scatter",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChartPoint {
    pub label: String,
    pub value: f64,
}

#[derive(Debug, Clone)]
pub struct ChartSeries {
    pub x_col_name: String,
    pub y_col_name: String,
    pub y_col_ix: usize,
    pub numeric_columns: Vec<(usize, String)>,
    pub points: Vec<ChartPoint>,
    pub min_val: f64,
    pub max_val: f64,
}

fn cell_as_f64(cell: &CellValue) -> Option<f64> {
    match cell {
        CellValue::Int(v) => Some(*v as f64),
        CellValue::Float(v) if v.is_finite() => Some(*v),
        CellValue::Decimal(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

/// Extract plottable `(label, numeric_value)` points from a `QueryResult`.
/// Automatically detects numeric columns and picks a sensible label column.
pub fn extract_chart_series(
    result: &QueryResult,
    preferred_y_col: Option<usize>,
    max_points: usize,
) -> Option<ChartSeries> {
    if result.columns.is_empty() || result.rows.is_empty() {
        return None;
    }

    let sample_len = result.rows.len().min(64);
    let mut numeric_columns = Vec::new();
    for (ci, col) in result.columns.iter().enumerate() {
        let mut hits = 0usize;
        for row in result.rows.iter().take(sample_len) {
            if let Some(cell) = row.get(ci)
                && cell_as_f64(cell).is_some()
            {
                hits += 1;
            }
        }
        if hits > 0 {
            numeric_columns.push((ci, col.name.clone()));
        }
    }

    if numeric_columns.is_empty() {
        return None;
    }

    // Prefer the user-selected numeric column, or the first non-id numeric column.
    let (y_col_ix, y_col_name) = preferred_y_col
        .and_then(|pref| numeric_columns.iter().find(|(ci, _)| *ci == pref).cloned())
        .or_else(|| {
            numeric_columns
                .iter()
                .find(|(_, name)| !name.eq_ignore_ascii_case("id"))
                .cloned()
        })
        .unwrap_or_else(|| numeric_columns[0].clone());

    // Pick label column: first non-y column (preferring text/date over id), or row number.
    let x_col_ix = result
        .columns
        .iter()
        .enumerate()
        .find(|(ci, _)| *ci != y_col_ix && !numeric_columns.iter().any(|(nci, _)| nci == ci))
        .or_else(|| {
            result
                .columns
                .iter()
                .enumerate()
                .find(|(ci, _)| *ci != y_col_ix)
        })
        .map(|(ci, _)| ci);

    let x_col_name = x_col_ix
        .map(|ci| result.columns[ci].name.clone())
        .unwrap_or_else(|| "row".to_string());

    let mut points = Vec::new();
    let mut min_val = f64::INFINITY;
    let mut max_val = f64::NEG_INFINITY;

    for (ri, row) in result.rows.iter().take(max_points).enumerate() {
        let Some(val) = row.get(y_col_ix).and_then(cell_as_f64) else {
            continue;
        };
        let label = x_col_ix
            .and_then(|ci| row.get(ci))
            .map(|c| c.display_text())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("#{}", ri + 1));
        if val < min_val {
            min_val = val;
        }
        if val > max_val {
            max_val = val;
        }
        points.push(ChartPoint { label, value: val });
    }

    if points.is_empty() {
        return None;
    }

    Some(ChartSeries {
        x_col_name,
        y_col_name,
        y_col_ix,
        numeric_columns,
        points,
        min_val,
        max_val,
    })
}

fn fmt_val(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 && v.abs() < 1e12 {
        format!("{}", v.round() as i64)
    } else if v.abs() >= 1000.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Render a GPU-accelerated native GPUI chart element for a `ChartSeries`.
pub fn render_chart_canvas(series: &ChartSeries, kind: ChartKind, cx: &App) -> AnyElement {
    let fg = cx.theme().foreground;
    let muted = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let primary = cx.theme().primary;
    let info = cx.theme().info;
    let success = cx.theme().success;
    let card_bg = cx.theme().table;

    let range_min = series.min_val.min(0.0);
    let range_max = series.max_val.max(0.0);
    let span = (range_max - range_min).max(1e-9);
    let all_negative = series.max_val < 0.0;
    let zero_norm = ((0.0 - range_min) / span).clamp(0.0, 1.0) as f32;

    match kind {
        ChartKind::Bar => {
            let max_h = 180.0f32;
            let bar_w = if series.points.len() > 24 {
                px(18.)
            } else if series.points.len() > 12 {
                px(28.)
            } else {
                px(40.)
            };

            let bars = h_flex()
                .items_end()
                .gap_2()
                .h(px(max_h + 44.0))
                .px_3()
                .pt_4()
                .pb_2()
                .children(series.points.iter().enumerate().map(|(ix, pt)| {
                    let norm = if all_negative {
                        ((0.0 - pt.value) / span).clamp(0.03, 1.0) as f32
                    } else {
                        ((pt.value - range_min) / span).clamp(0.03, 1.0) as f32
                    };
                    let h = (norm * max_h).max(4.0);
                    let bar_color = if ix % 3 == 0 {
                        primary
                    } else if ix % 3 == 1 {
                        info
                    } else {
                        success
                    };
                    v_flex()
                        .items_center()
                        .justify_end()
                        .gap_1()
                        .w(bar_w)
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(muted)
                                .child(fmt_val(pt.value)),
                        )
                        .child(
                            div()
                                .w(bar_w)
                                .h(px(h))
                                .rounded_t_sm()
                                .bg(bar_color)
                                .opacity(0.88),
                        )
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(fg)
                                .truncate()
                                .max_w(bar_w + px(8.))
                                .child(truncate_label(&pt.label, 8)),
                        )
                }));

            v_flex()
                .size_full()
                .p_3()
                .gap_2()
                .bg(card_bg)
                .child(
                    h_flex()
                        .justify_between()
                        .text_xs()
                        .text_color(muted)
                        .child(format!(
                            "Y: {}  ·  X: {}  ·  {} points",
                            series.y_col_name,
                            series.x_col_name,
                            series.points.len()
                        ))
                        .child(format!(
                            "Min {}  ·  Max {}",
                            fmt_val(series.min_val),
                            fmt_val(series.max_val)
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .overflow_hidden()
                        .child(bars),
                )
                .into_any_element()
        }
        ChartKind::HorizontalBar => {
            let rows =
                v_flex()
                    .gap_1p5()
                    .p_3()
                    .children(series.points.iter().take(28).enumerate().map(|(ix, pt)| {
                        let pct = (((pt.value - range_min) / span).clamp(0.02, 1.0) * 100.0) as f32;
                        let fill = if ix % 2 == 0 { primary } else { info };
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(130.))
                                    .text_xs()
                                    .text_color(fg)
                                    .truncate()
                                    .child(truncate_label(&pt.label, 18)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(16.))
                                    .rounded_sm()
                                    .bg(border.opacity(0.35))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(pct / 100.0))
                                            .rounded_sm()
                                            .bg(fill)
                                            .opacity(0.88),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(64.))
                                    .text_xs()
                                    .text_color(muted)
                                    .child(fmt_val(pt.value)),
                            )
                    }));

            v_flex()
                .size_full()
                .p_3()
                .gap_2()
                .bg(card_bg)
                .child(div().text_xs().text_color(muted).child(format!(
                    "Horizontal Bar  ·  {} by {}",
                    series.y_col_name, series.x_col_name
                )))
                .child(
                    div()
                        .flex_1()
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .overflow_hidden()
                        .child(rows),
                )
                .into_any_element()
        }
        ChartKind::Line | ChartKind::Scatter => {
            let max_h = 176.0f32;
            let is_line = kind == ChartKind::Line;
            let norms: Vec<f32> = series
                .points
                .iter()
                .map(|pt| ((pt.value - range_min) / span).clamp(0.0, 1.0) as f32)
                .collect();
            let line_color = if is_line { info } else { success };
            let grid_color = border.opacity(0.35);

            let line_norms = norms.clone();
            let chart_canvas = canvas(
                move |_bounds, _window, _cx| (),
                move |bounds, _state, window, _cx| {
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    if w <= 4.0 || h <= 4.0 || line_norms.is_empty() {
                        return;
                    }
                    let pad_x = 18.0f32;
                    let pad_y = 14.0f32;
                    let plot_w = (w - pad_x * 2.0).max(1.0);
                    let plot_h = (h - pad_y * 2.0).max(1.0);

                    // Horizontal zero baseline when range crosses zero
                    let zero_y = bounds.origin.y + px(pad_y + plot_h * (1.0 - zero_norm));
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.origin.x + px(pad_x), zero_y),
                            size(px(plot_w), px(1.0)),
                        ),
                        grid_color,
                    ));

                    let n = line_norms.len();
                    let pts: Vec<Point<Pixels>> = line_norms
                        .iter()
                        .enumerate()
                        .map(|(i, norm)| {
                            let frac_x = if n == 1 {
                                0.5
                            } else {
                                i as f32 / (n - 1) as f32
                            };
                            let px_x = bounds.origin.x + px(pad_x + frac_x * plot_w);
                            let px_y = bounds.origin.y + px(pad_y + (1.0 - *norm) * plot_h);
                            point(px_x, px_y)
                        })
                        .collect();

                    if is_line && pts.len() >= 2 {
                        let mut pb = PathBuilder::stroke(px(2.0));
                        pb.move_to(pts[0]);
                        for pt in &pts[1..] {
                            pb.line_to(*pt);
                        }
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, line_color);
                        }
                    }

                    let dot_r = if is_line { 3.5f32 } else { 4.5f32 };
                    for pt in pts {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(pt.x - px(dot_r), pt.y - px(dot_r)),
                                size(px(dot_r * 2.0), px(dot_r * 2.0)),
                            ),
                            line_color,
                        ));
                    }
                },
            )
            .size_full();

            let x_labels = h_flex().w_full().justify_between().px_3().pb_1().children(
                series.points.iter().map(|pt| {
                    div()
                        .text_size(px(9.))
                        .text_color(fg)
                        .truncate()
                        .child(truncate_label(&pt.label, 8))
                }),
            );

            v_flex()
                .size_full()
                .p_3()
                .gap_2()
                .bg(card_bg)
                .child(div().text_xs().text_color(muted).child(format!(
                    "{} Plot  ·  Y: {}  ·  X: {}  ·  Min {} / Max {}",
                    kind.label(),
                    series.y_col_name,
                    series.x_col_name,
                    fmt_val(series.min_val),
                    fmt_val(series.max_val)
                )))
                .child(
                    v_flex()
                        .flex_1()
                        .min_h(px(max_h + 24.0))
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .overflow_hidden()
                        .child(div().flex_1().w_full().child(chart_canvas))
                        .child(x_labels),
                )
                .into_any_element()
        }
    }
}

/// Export any chart series to a standalone vector `.svg` document.
pub fn build_chart_svg(series: &ChartSeries, kind: ChartKind) -> String {
    let width = 840.0f64;
    let height = 420.0f64;
    let pad_l = 70.0;
    let pad_r = 30.0;
    let pad_t = 48.0;
    let pad_b = 70.0;
    let plot_w = width - pad_l - pad_r;
    let plot_h = height - pad_t - pad_b;

    let min_v = series.min_val.min(0.0);
    let max_v = series.max_val.max(0.0);
    let span = (max_v - min_v).max(1e-9);
    let zero_frac = ((0.0 - min_v) / span).clamp(0.0, 1.0);

    let mut svg = String::new();
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\" width=\"{width}\" height=\"{height}\">\n"
    ));
    svg.push_str("  <rect width=\"100%\" height=\"100%\" fill=\"#111318\"/>\n");
    svg.push_str(&format!(
        "  <text x=\"{pad_l}\" y=\"28\" fill=\"#e2e8f0\" font-family=\"system-ui,sans-serif\" font-size=\"15\" font-weight=\"600\">{} ({}) by {}</text>\n",
        xml_esc(&series.y_col_name),
        kind.label(),
        xml_esc(&series.x_col_name)
    ));

    // Gridlines
    for step in 0..=4 {
        let frac = step as f64 / 4.0;
        let y = pad_t + plot_h * (1.0 - frac);
        let val = min_v + span * frac;
        svg.push_str(&format!(
            "  <line x1=\"{pad_l}\" y1=\"{y:.1}\" x2=\"{}\" y2=\"{y:.1}\" stroke=\"#262b36\" stroke-width=\"1\"/>\n",
            width - pad_r
        ));
        svg.push_str(&format!(
            "  <text x=\"{}\" y=\"{:.1}\" fill=\"#94a3b8\" font-family=\"monospace\" font-size=\"10\" text-anchor=\"end\">{}</text>\n",
            pad_l - 8.0,
            y + 3.0,
            fmt_val(val)
        ));
    }

    let n = series.points.len().max(1);
    let step_x = plot_w / n as f64;

    match kind {
        ChartKind::Bar => {
            let bw = (step_x * 0.65).clamp(6.0, 48.0);
            let zero_y = pad_t + plot_h * (1.0 - zero_frac);
            for (i, pt) in series.points.iter().enumerate() {
                let norm = ((pt.value - min_v) / span).clamp(0.0, 1.0);
                let val_y = pad_t + plot_h * (1.0 - norm);
                let y = val_y.min(zero_y);
                let bh = (val_y - zero_y).abs().max(2.0);
                let x = pad_l + (i as f64 + 0.5) * step_x - bw / 2.0;
                svg.push_str(&format!(
                    "  <rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{bw:.1}\" height=\"{bh:.1}\" rx=\"3\" fill=\"#3b82f6\"/>\n"
                ));
                svg.push_str(&format!(
                    "  <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#cbd5e1\" font-family=\"system-ui,sans-serif\" font-size=\"10\" text-anchor=\"middle\">{}</text>\n",
                    x + bw / 2.0,
                    pad_t + plot_h + 18.0,
                    xml_esc(&truncate_label(&pt.label, 10))
                ));
            }
        }
        ChartKind::HorizontalBar => {
            let label_pad = 120.0;
            let h_plot_w = (width - label_pad - pad_r).max(40.0);
            let step_y = plot_h / n as f64;
            let bh = (step_y * 0.65).clamp(6.0, 28.0);
            let zero_x = label_pad + h_plot_w * zero_frac;
            for (i, pt) in series.points.iter().enumerate() {
                let norm = ((pt.value - min_v) / span).clamp(0.0, 1.0);
                let val_x = label_pad + h_plot_w * norm;
                let x = val_x.min(zero_x);
                let bw = (val_x - zero_x).abs().max(2.0);
                let y = pad_t + (i as f64 + 0.5) * step_y - bh / 2.0;
                svg.push_str(&format!(
                    "  <rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{bw:.1}\" height=\"{bh:.1}\" rx=\"3\" fill=\"#3b82f6\"/>\n"
                ));
                svg.push_str(&format!(
                    "  <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#cbd5e1\" font-family=\"system-ui,sans-serif\" font-size=\"10\" text-anchor=\"end\">{}</text>\n",
                    label_pad - 8.0,
                    y + bh / 2.0 + 3.5,
                    xml_esc(&truncate_label(&pt.label, 16))
                ));
            }
        }
        ChartKind::Line | ChartKind::Scatter => {
            let mut poly = String::new();
            for (i, pt) in series.points.iter().enumerate() {
                let norm = ((pt.value - min_v) / span).clamp(0.0, 1.0);
                let cx = pad_l + (i as f64 + 0.5) * step_x;
                let cy = pad_t + plot_h - norm * plot_h;
                if !poly.is_empty() {
                    poly.push(' ');
                }
                poly.push_str(&format!("{cx:.1},{cy:.1}"));
            }
            if kind == ChartKind::Line {
                svg.push_str(&format!(
                    "  <polyline fill=\"none\" stroke=\"#38bdf8\" stroke-width=\"2.5\" points=\"{poly}\"/>\n"
                ));
            }
            for (i, pt) in series.points.iter().enumerate() {
                let norm = ((pt.value - min_v) / span).clamp(0.0, 1.0);
                let cx = pad_l + (i as f64 + 0.5) * step_x;
                let cy = pad_t + plot_h - norm * plot_h;
                svg.push_str(&format!(
                    "  <circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"4.5\" fill=\"#22c55e\"/>\n"
                ));
            }
        }
    }

    svg.push_str("</svg>\n");
    svg
}

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    extern crate gpui_kit as gpui;

    use super::{
        ChartKind, build_chart_svg, cell_as_f64, extract_chart_series, fmt_val,
        render_chart_canvas, truncate_label, xml_esc,
    };
    use opengrip_core::{CellValue, ColumnMeta, QueryResult};
    use std::sync::Arc;

    fn col(name: &str, ty: &str) -> ColumnMeta {
        ColumnMeta {
            name: name.to_string(),
            type_name: ty.to_string(),
            nullable: Some(true),
        }
    }

    fn make_result(columns: Vec<ColumnMeta>, rows: Vec<Vec<CellValue>>) -> QueryResult {
        QueryResult {
            columns,
            rows,
            rows_affected: None,
            elapsed_ms: 2,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn chart_kind_all_default_and_labels() {
        assert_eq!(ChartKind::default(), ChartKind::Bar);
        assert_eq!(ChartKind::ALL.len(), 4);
        assert_eq!(ChartKind::Bar.label(), "Bar");
        assert_eq!(ChartKind::HorizontalBar.label(), "H-Bar");
        assert_eq!(ChartKind::Line.label(), "Line");
        assert_eq!(ChartKind::Scatter.label(), "Scatter");
    }

    #[test]
    fn cell_as_f64_handles_all_variants_and_non_finite_values() {
        assert_eq!(cell_as_f64(&CellValue::Int(-42)), Some(-42.0));
        assert_eq!(cell_as_f64(&CellValue::Float(3.5)), Some(3.5));
        assert_eq!(cell_as_f64(&CellValue::Float(f64::NAN)), None);
        assert_eq!(cell_as_f64(&CellValue::Float(f64::INFINITY)), None);
        assert_eq!(cell_as_f64(&CellValue::Float(f64::NEG_INFINITY)), None);
        assert_eq!(
            cell_as_f64(&CellValue::Decimal(Arc::from("  123.45 "))),
            Some(123.45)
        );
        assert_eq!(cell_as_f64(&CellValue::Decimal(Arc::from("NaN"))), None);
        assert_eq!(cell_as_f64(&CellValue::Decimal(Arc::from("inf"))), None);
        assert_eq!(cell_as_f64(&CellValue::Decimal(Arc::from("nope"))), None);
        assert_eq!(cell_as_f64(&CellValue::Text(Arc::from("123"))), None);
        assert_eq!(cell_as_f64(&CellValue::Bool(true)), None);
        assert_eq!(cell_as_f64(&CellValue::Null), None);
        assert_eq!(cell_as_f64(&CellValue::Bytes(Arc::from([1u8, 2]))), None);
    }

    #[test]
    fn extracts_chart_series_and_exports_svg() {
        let res = make_result(
            vec![col("region", "text"), col("revenue", "float8")],
            vec![
                vec![CellValue::Text(Arc::from("US")), CellValue::Float(1250.5)],
                vec![CellValue::Text(Arc::from("EU")), CellValue::Float(980.0)],
            ],
        );
        let series = extract_chart_series(&res, None, 50).expect("series");
        assert_eq!(series.x_col_name, "region");
        assert_eq!(series.y_col_name, "revenue");
        assert_eq!(series.points.len(), 2);
        let svg = build_chart_svg(&series, ChartKind::Bar);
        assert!(svg.contains("<svg"));
        assert!(svg.contains("revenue"));
    }

    #[test]
    fn extract_series_handles_empty_non_numeric_and_all_null_results() {
        assert!(extract_chart_series(&QueryResult::empty(0), None, 50).is_none());

        let no_rows = make_result(vec![col("x", "int")], vec![]);
        assert!(extract_chart_series(&no_rows, None, 50).is_none());

        let text_only = make_result(
            vec![col("a", "text"), col("b", "bool")],
            vec![vec![
                CellValue::Text(Arc::from("hi")),
                CellValue::Bool(true),
            ]],
        );
        assert!(extract_chart_series(&text_only, None, 50).is_none());

        // Numeric column detected within sample window (>0 hits), but max_points=0 yields empty points -> None
        let numeric = make_result(vec![col("v", "int")], vec![vec![CellValue::Int(10)]]);
        assert!(extract_chart_series(&numeric, None, 0).is_none());

        // Row 0 is NaN, row 1 is Null, row 2 is valid -> max_points=2 skips both non-numeric rows -> None
        let delayed_valid = make_result(
            vec![col("v", "float8")],
            vec![
                vec![CellValue::Float(f64::NAN)],
                vec![CellValue::Null],
                vec![CellValue::Float(7.5)],
            ],
        );
        assert!(extract_chart_series(&delayed_valid, None, 2).is_none());
        let valid_series = extract_chart_series(&delayed_valid, None, 10).expect("row 2 valid");
        assert_eq!(valid_series.points.len(), 1);
        assert_eq!(valid_series.x_col_name, "row");
        assert_eq!(valid_series.points[0].label, "#3");
    }

    #[test]
    fn extract_series_deprioritizes_id_honors_preferred_y_and_caps_max_points() {
        let res = make_result(
            vec![
                col("ID", "bigint"),
                col("amount", "numeric"),
                col("label", "text"),
            ],
            vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Decimal(Arc::from("-25.5")),
                    CellValue::Text(Arc::from("")),
                ],
                vec![
                    CellValue::Int(2),
                    CellValue::Float(0.0),
                    CellValue::Text(Arc::from("Beta")),
                ],
                vec![
                    CellValue::Int(3),
                    CellValue::Float(f64::INFINITY),
                    CellValue::Text(Arc::from("Skipped")),
                ],
                vec![
                    CellValue::Int(4),
                    CellValue::Decimal(Arc::from("100.0")),
                    CellValue::Text(Arc::from("Delta")),
                ],
            ],
        );

        // Deprioritizes "ID" automatically and picks "amount"
        let auto = extract_chart_series(&res, None, 10).expect("auto series");
        assert_eq!(auto.y_col_ix, 1);
        assert_eq!(auto.y_col_name, "amount");
        assert_eq!(auto.x_col_name, "label");
        assert_eq!(auto.points.len(), 3);
        assert_eq!(auto.points[0].label, "#1"); // empty label falls back to row number
        assert_eq!(auto.min_val, -25.5);
        assert_eq!(auto.max_val, 100.0);

        // Preferred valid numeric column ("ID") is honored
        let pref = extract_chart_series(&res, Some(0), 2).expect("pref series");
        assert_eq!(pref.y_col_ix, 0);
        assert_eq!(pref.y_col_name, "ID");
        assert_eq!(pref.points.len(), 2); // capped by max_points=2

        // Preferred non-numeric column (index 2 = text) falls back to non-id numeric column
        let bad_pref = extract_chart_series(&res, Some(2), 10).expect("fallback series");
        assert_eq!(bad_pref.y_col_ix, 1);

        // Only numeric column is "id" -> falls back to "id" and picks another numeric col for X if present
        let all_numeric = make_result(
            vec![col("id", "int"), col("score", "int")],
            vec![vec![CellValue::Int(10), CellValue::Int(20)]],
        );
        let s = extract_chart_series(&all_numeric, None, 10).expect("all numeric");
        assert_eq!(s.y_col_name, "score");
        assert_eq!(s.x_col_name, "id");

        let only_id = make_result(vec![col("id", "int")], vec![vec![CellValue::Int(7)]]);
        let s_id = extract_chart_series(&only_id, None, 10).expect("only id");
        assert_eq!(s_id.y_col_name, "id");
        assert_eq!(s_id.x_col_name, "row");
    }

    #[test]
    fn fmt_val_truncate_label_and_xml_esc_cover_all_branches() {
        assert_eq!(fmt_val(0.0), "0");
        assert_eq!(fmt_val(42.0), "42");
        assert_eq!(fmt_val(-15.0), "-15");
        assert_eq!(fmt_val(1234.56), "1234.6");
        assert_eq!(fmt_val(-2500.25), "-2500.2");
        assert_eq!(fmt_val(12.345), "12.35");
        assert_eq!(fmt_val(-0.5), "-0.50");
        assert_eq!(fmt_val(2e12), "2000000000000.0");

        assert_eq!(truncate_label("short", 8), "short");
        assert_eq!(truncate_label("exactlen", 8), "exactlen");
        assert_eq!(truncate_label("long_label_here", 8), "long_la…");
        assert_eq!(truncate_label("🚀αβγδεζηθ", 5), "🚀αβγ…");
        assert_eq!(truncate_label("abcdef", 1), "…");

        assert_eq!(
            xml_esc(r#"A & B < "C" > D"#),
            "A &amp; B &lt; &quot;C&quot; &gt; D"
        );
    }

    #[test]
    fn build_chart_svg_renders_all_four_kinds_with_negatives_and_xml_escaping() {
        let res = make_result(
            vec![col("cat <A&B>", "text"), col("net \"profit\"", "float8")],
            vec![
                vec![
                    CellValue::Text(Arc::from("Q1 & <1>")),
                    CellValue::Float(-50.0),
                ],
                vec![CellValue::Text(Arc::from("Q2")), CellValue::Float(0.0)],
                vec![
                    CellValue::Text(Arc::from("Q3 \"hi\"")),
                    CellValue::Float(120.25),
                ],
            ],
        );
        let series = extract_chart_series(&res, None, 50).expect("series");

        for &kind in ChartKind::ALL {
            let svg = build_chart_svg(&series, kind);
            assert!(svg.starts_with("<svg "), "missing <svg for {kind:?}");
            assert!(svg.ends_with("</svg>\n"), "missing </svg> for {kind:?}");
            assert!(svg.contains("net &quot;profit&quot;"));
            assert!(svg.contains("cat &lt;A&amp;B&gt;"));
            assert!(svg.contains(kind.label()));
            match kind {
                ChartKind::Bar => {
                    assert!(svg.contains("<rect x="));
                    assert!(svg.contains("Q1 &amp; &lt;1&gt;"));
                }
                ChartKind::HorizontalBar => {
                    assert!(svg.contains("<rect x="));
                    assert!(svg.contains("text-anchor=\"end\""));
                    assert!(svg.contains("Q1 &amp; &lt;1&gt;"));
                }
                ChartKind::Line => {
                    assert!(svg.contains("<polyline "));
                    assert!(svg.contains("<circle "));
                }
                ChartKind::Scatter => {
                    assert!(!svg.contains("<polyline "));
                    assert!(svg.contains("<circle "));
                }
            }
        }
    }

    #[gpui::test]
    fn render_chart_canvas_builds_elements_for_all_kinds_and_densities(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for count in [5usize, 16, 30] {
                let rows = (0..count)
                    .map(|i| {
                        vec![
                            CellValue::Text(Arc::from(format!("item_{i}"))),
                            CellValue::Float((i as f64) * 10.0 - 20.0),
                        ]
                    })
                    .collect();
                let res = make_result(vec![col("item", "text"), col("val", "float8")], rows);
                let series = extract_chart_series(&res, None, 64).expect("series");
                for &kind in ChartKind::ALL {
                    let _el = render_chart_canvas(&series, kind, cx);
                }
            }
        });
    }
}

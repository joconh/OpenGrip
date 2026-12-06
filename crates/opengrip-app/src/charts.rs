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
    let range_max = series.max_val.max(1e-9);
    let span = (range_max - range_min).max(1e-9);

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
                    let norm = ((pt.value - range_min) / span).clamp(0.03, 1.0) as f32;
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
            let col_w = if series.points.len() > 24 {
                px(20.)
            } else {
                px(34.)
            };

            let plot = h_flex()
                .items_end()
                .gap_1()
                .h(px(max_h + 44.0))
                .px_3()
                .pt_3()
                .pb_2()
                .children(series.points.iter().map(|pt| {
                    let norm = ((pt.value - range_min) / span).clamp(0.0, 1.0) as f32;
                    let bottom_offset = (norm * max_h).max(2.0);
                    v_flex()
                        .items_center()
                        .justify_end()
                        .w(col_w)
                        .h(px(max_h + 32.0))
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(muted)
                                .child(fmt_val(pt.value)),
                        )
                        .child(
                            v_flex()
                                .items_center()
                                .justify_end()
                                .h(px(bottom_offset + 10.0))
                                .child(
                                    div()
                                        .size(px(if is_line { 8. } else { 9. }))
                                        .rounded_full()
                                        .bg(if is_line { info } else { success }),
                                )
                                .child(
                                    div()
                                        .w(px(if is_line { 2. } else { 1. }))
                                        .h(px(bottom_offset))
                                        .bg(if is_line {
                                            info.opacity(0.45)
                                        } else {
                                            border.opacity(0.25)
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(fg)
                                .truncate()
                                .max_w(col_w + px(6.))
                                .child(truncate_label(&pt.label, 7)),
                        )
                }));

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
                    div()
                        .flex_1()
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .overflow_hidden()
                        .child(plot),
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
    let max_v = series.max_val.max(1e-9);
    let span = (max_v - min_v).max(1e-9);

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
        ChartKind::Bar | ChartKind::HorizontalBar => {
            let bw = (step_x * 0.65).clamp(6.0, 48.0);
            for (i, pt) in series.points.iter().enumerate() {
                let norm = ((pt.value - min_v) / span).clamp(0.0, 1.0);
                let bh = (norm * plot_h).max(2.0);
                let x = pad_l + (i as f64 + 0.5) * step_x - bw / 2.0;
                let y = pad_t + plot_h - bh;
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
    use super::{ChartKind, build_chart_svg, extract_chart_series};
    use opengrip_core::{CellValue, ColumnMeta, QueryResult};
    use std::sync::Arc;

    #[test]
    fn extracts_chart_series_and_exports_svg() {
        let res = QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "region".to_string(),
                    type_name: "text".to_string(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "revenue".to_string(),
                    type_name: "float8".to_string(),
                    nullable: Some(false),
                },
            ],
            rows: vec![
                vec![CellValue::Text(Arc::from("US")), CellValue::Float(1250.5)],
                vec![CellValue::Text(Arc::from("EU")), CellValue::Float(980.0)],
            ],
            rows_affected: None,
            elapsed_ms: 2,
            truncated: false,
            messages: Vec::new(),
        };
        let series = extract_chart_series(&res, None, 50).expect("series");
        assert_eq!(series.x_col_name, "region");
        assert_eq!(series.y_col_name, "revenue");
        assert_eq!(series.points.len(), 2);
        let svg = build_chart_svg(&series, ChartKind::Bar);
        assert!(svg.contains("<svg"));
        assert!(svg.contains("revenue"));
    }
}

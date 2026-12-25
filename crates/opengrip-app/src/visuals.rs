use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_sql::{PlanNode, QueryPlan};

/// Render a structured `QueryPlan` tree with proportional GPU flamebars and bottleneck badges.
pub fn render_explain_plan(plan: &QueryPlan, cx: &App) -> AnyElement {
    let ref_ms = plan.reference_time_ms();
    let bottlenecks = plan.bottleneck_count();
    let total_nodes = plan.node_count();
    let time_label = plan
        .total_time_ms
        .map(|ms| format!("{ms:.2} ms"))
        .unwrap_or_else(|| "n/a".to_string());

    let mut tree = v_flex().w_full().gap_1p5().p_3();
    for (idx, root) in plan.roots.iter().enumerate() {
        tree = tree.child(render_plan_node(root, 0, ref_ms, idx, cx));
    }

    v_flex()
        .size_full()
        .child(
            h_flex()
                .w_full()
                .px_3()
                .py_2()
                .gap_3()
                .items_center()
                .justify_between()
                .bg(cx.theme().sidebar)
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().secondary_foreground)
                                .child(format!(
                                    "{} Plan · {}",
                                    plan.engine.display_name(),
                                    if plan.analyzed {
                                        "Analyzed"
                                    } else {
                                        "Estimated"
                                    }
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{total_nodes} node(s) · Total: {time_label}")),
                        ),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(if bottlenecks > 0 {
                            cx.theme().danger
                        } else {
                            cx.theme().success
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if bottlenecks > 0 {
                            cx.theme().danger_foreground
                        } else {
                            cx.theme().background
                        })
                        .child(if bottlenecks > 0 {
                            format!("⚠ {bottlenecks} potential bottleneck(s)")
                        } else {
                            "✓ No full-scan bottlenecks".to_string()
                        }),
                ),
        )
        .child(
            v_flex()
                .id("explain-scroll")
                .flex_1()
                .w_full()
                .overflow_y_scroll()
                .child(tree),
        )
        .into_any_element()
}

fn render_plan_node(
    node: &PlanNode,
    depth: usize,
    ref_ms: f64,
    salt: usize,
    cx: &App,
) -> AnyElement {
    let indent_px = px((depth as f32) * 20.0);
    let bar_ratio = match node.actual_time_ms {
        Some(ms) => ((ms / ref_ms) as f32).clamp(0.06, 1.0),
        None => {
            if node.is_bottleneck {
                0.85
            } else {
                0.25
            }
        }
    };

    let bar_color = if node.is_bottleneck {
        cx.theme().danger
    } else if node.node_type.to_uppercase().contains("JOIN")
        || node.node_type.to_uppercase().contains("SORT")
        || node.node_type.to_uppercase().contains("TEMP")
    {
        cx.theme().warning
    } else {
        cx.theme().success
    };

    let mut stats = Vec::new();
    if let Some(ms) = node.actual_time_ms {
        stats.push(format!("{ms:.2} ms"));
    }
    match (node.actual_rows, node.plan_rows) {
        (Some(act), Some(est)) => stats.push(format!("rows: {act:.0} (est {est:.0})")),
        (Some(act), None) => stats.push(format!("rows: {act:.0}")),
        (None, Some(est)) => stats.push(format!("est rows: {est:.0}")),
        (None, None) => {}
    }
    if let Some(cost) = node.total_cost {
        stats.push(format!("cost: {cost:.1}"));
    }
    if let (Some(hit), read) = (node.shared_hit_blocks, node.shared_read_blocks.unwrap_or(0)) {
        stats.push(format!("buffers: {hit} hit / {read} read"));
    }

    let mut wrapper = v_flex().w_full().gap_1().pl(indent_px).child(
        v_flex()
            .id(SharedString::from(format!("plan-node-{depth}-{salt}")))
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .rounded_md()
            .bg(cx.theme().sidebar)
            .border_1()
            .border_color(if node.is_bottleneck {
                cx.theme().danger
            } else {
                cx.theme().border
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if node.is_bottleneck {
                                        cx.theme().danger
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .child(node.node_type.clone()),
                            )
                            .when_some(node.relation.clone(), |row, rel| {
                                row.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().muted)
                                        .text_xs()
                                        .text_color(cx.theme().info)
                                        .child(rel),
                                )
                            }),
                    )
                    .when(!stats.is_empty(), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(stats.join(" · ")),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(5.))
                    .rounded_full()
                    .bg(cx.theme().muted)
                    .overflow_hidden()
                    .child(div().h_full().w(relative(bar_ratio)).bg(bar_color)),
            )
            .when_some(node.detail.clone(), |card, detail| {
                card.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(detail),
                )
            }),
    );

    for (cidx, child) in node.children.iter().enumerate() {
        wrapper = wrapper.child(render_plan_node(
            child,
            depth + 1,
            ref_ms,
            salt * 31 + cidx + 1,
            cx,
        ));
    }

    wrapper.into_any_element()
}

#[cfg(test)]
mod tests {
    extern crate gpui_kit as gpui;

    use super::render_explain_plan;
    use opengrip_core::EngineKind;
    use opengrip_sql::{PlanNode, QueryPlan};

    #[gpui::test]
    fn render_explain_plan_builds_elements_with_and_without_bottlenecks(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
        });

        let complex_plan = QueryPlan {
            engine: EngineKind::Postgres,
            sql: "SELECT * FROM orders JOIN users ON orders.user_id = users.id".to_string(),
            raw_text: "Hash Join".to_string(),
            analyzed: false,
            total_time_ms: Some(42.5),
            roots: vec![PlanNode {
                node_type: "Hash Join".to_string(),
                relation: None,
                startup_cost: Some(1.0),
                total_cost: Some(120.5),
                plan_rows: Some(100.0),
                actual_rows: Some(95.0),
                actual_time_ms: Some(42.5),
                shared_hit_blocks: Some(12),
                shared_read_blocks: Some(3),
                detail: Some("Hash Cond: (orders.user_id = users.id)".to_string()),
                is_bottleneck: false,
                children: vec![
                    PlanNode {
                        node_type: "Seq Scan".to_string(),
                        relation: Some("orders".to_string()),
                        startup_cost: None,
                        total_cost: None,
                        plan_rows: None,
                        actual_rows: Some(5000.0),
                        actual_time_ms: None,
                        shared_hit_blocks: None,
                        shared_read_blocks: None,
                        detail: None,
                        is_bottleneck: true,
                        children: vec![],
                    },
                    PlanNode {
                        node_type: "Index Scan".to_string(),
                        relation: Some("users".to_string()),
                        startup_cost: None,
                        total_cost: None,
                        plan_rows: Some(10.0),
                        actual_rows: None,
                        actual_time_ms: None,
                        shared_hit_blocks: None,
                        shared_read_blocks: None,
                        detail: None,
                        is_bottleneck: false,
                        children: vec![],
                    },
                ],
            }],
        };

        let clean_plan = QueryPlan {
            engine: EngineKind::Sqlite,
            sql: "SELECT 1".to_string(),
            raw_text: "SEARCH items".to_string(),
            analyzed: false,
            total_time_ms: None,
            roots: vec![PlanNode {
                node_type: "SEARCH".to_string(),
                relation: Some("items".to_string()),
                startup_cost: None,
                total_cost: None,
                plan_rows: None,
                actual_rows: None,
                actual_time_ms: None,
                shared_hit_blocks: None,
                shared_read_blocks: None,
                detail: None,
                is_bottleneck: false,
                children: vec![],
            }],
        };

        cx.update(|cx| {
            let _el1 = render_explain_plan(&complex_plan, cx);
            let _el2 = render_explain_plan(&clean_plan, cx);
        });
    }
}

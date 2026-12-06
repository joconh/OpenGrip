use opengrip_core::{EngineKind, QueryResult};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct PlanNode {
    pub node_type: String,
    pub relation: Option<String>,
    pub actual_time_ms: Option<f64>,
    pub startup_cost: Option<f64>,
    pub total_cost: Option<f64>,
    pub plan_rows: Option<f64>,
    pub actual_rows: Option<f64>,
    pub shared_hit_blocks: Option<u64>,
    pub shared_read_blocks: Option<u64>,
    pub detail: Option<String>,
    pub is_bottleneck: bool,
    pub children: Vec<PlanNode>,
}

impl PlanNode {
    pub fn max_time_ms(&self) -> f64 {
        let own = self.actual_time_ms.unwrap_or(0.0);
        let child_max = self
            .children
            .iter()
            .map(PlanNode::max_time_ms)
            .fold(0.0_f64, f64::max);
        own.max(child_max)
    }

    pub fn count_nodes(&self) -> usize {
        1 + self
            .children
            .iter()
            .map(PlanNode::count_nodes)
            .sum::<usize>()
    }

    pub fn count_bottlenecks(&self) -> usize {
        usize::from(self.is_bottleneck)
            + self
                .children
                .iter()
                .map(PlanNode::count_bottlenecks)
                .sum::<usize>()
    }
}

#[derive(Debug, Clone)]
pub struct QueryPlan {
    pub engine: EngineKind,
    pub sql: String,
    pub total_time_ms: Option<f64>,
    pub roots: Vec<PlanNode>,
    pub raw_text: String,
}

impl QueryPlan {
    pub fn bottleneck_count(&self) -> usize {
        self.roots.iter().map(PlanNode::count_bottlenecks).sum()
    }

    pub fn node_count(&self) -> usize {
        self.roots.iter().map(PlanNode::count_nodes).sum()
    }

    pub fn reference_time_ms(&self) -> f64 {
        self.total_time_ms
            .unwrap_or_else(|| {
                self.roots
                    .iter()
                    .map(PlanNode::max_time_ms)
                    .fold(0.0_f64, f64::max)
            })
            .max(0.001)
    }
}

/// Build the engine-specific `EXPLAIN` query for a given SQL statement.
pub fn build_explain_sql(sql: &str, engine: EngineKind) -> String {
    let trimmed = sql.trim().trim_end_matches(';');
    let upper = trimmed.to_uppercase();
    if upper.starts_with("EXPLAIN") {
        return format!("{trimmed};");
    }
    match engine {
        EngineKind::Postgres => format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {trimmed};"),
        EngineKind::Sqlite | EngineKind::LibSql => format!("EXPLAIN QUERY PLAN {trimmed};"),
        EngineKind::MySql => format!("EXPLAIN {trimmed};"),
        EngineKind::DuckDb => format!("EXPLAIN {trimmed};"),
        EngineKind::ClickHouse => format!("EXPLAIN {trimmed}"),
        EngineKind::Oracle => format!("EXPLAIN PLAN FOR {trimmed}"),
        EngineKind::MsSql => format!("SET SHOWPLAN_TEXT ON;\n{trimmed};"),
        EngineKind::Snowflake | EngineKind::BigQuery => format!("EXPLAIN {trimmed};"),
        EngineKind::Redis | EngineKind::MongoDb => trimmed.to_string(),
    }
}

/// Parse the `QueryResult` of an `EXPLAIN` statement into a structured `QueryPlan`.
pub fn parse_explain_result(sql: &str, engine: EngineKind, result: &QueryResult) -> QueryPlan {
    match engine {
        EngineKind::Postgres => parse_postgres_json_plan(sql, result),
        EngineKind::Sqlite | EngineKind::LibSql => parse_sqlite_query_plan(sql, result),
        _ => parse_generic_explain_plan(sql, engine, result),
    }
}

fn parse_postgres_json_plan(sql: &str, result: &QueryResult) -> QueryPlan {
    let raw_text = result
        .rows
        .iter()
        .filter_map(|r| r.first())
        .map(|c| c.display_text())
        .collect::<Vec<_>>()
        .join("\n");

    let parsed: Result<serde_json::Value, _> = serde_json::from_str(&raw_text);
    let Ok(val) = parsed else {
        return parse_generic_explain_plan(sql, EngineKind::Postgres, result);
    };

    let Some(first) = val.as_array().and_then(|arr| arr.first()) else {
        return parse_generic_explain_plan(sql, EngineKind::Postgres, result);
    };

    let exec_time = first.get("Execution Time").and_then(|v| v.as_f64());
    let root = first.get("Plan").map(parse_pg_plan_node);

    QueryPlan {
        engine: EngineKind::Postgres,
        sql: sql.to_string(),
        total_time_ms: exec_time.or_else(|| root.as_ref().and_then(|n| n.actual_time_ms)),
        roots: root.into_iter().collect(),
        raw_text,
    }
}

fn parse_pg_plan_node(v: &serde_json::Value) -> PlanNode {
    let node_type = v
        .get("Node Type")
        .and_then(|x| x.as_str())
        .unwrap_or("Plan")
        .to_string();
    let relation = v
        .get("Relation Name")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    let actual_time_ms = v.get("Actual Total Time").and_then(|x| x.as_f64());
    let startup_cost = v.get("Startup Cost").and_then(|x| x.as_f64());
    let total_cost = v.get("Total Cost").and_then(|x| x.as_f64());
    let plan_rows = v.get("Plan Rows").and_then(|x| x.as_f64());
    let actual_rows = v.get("Actual Rows").and_then(|x| x.as_f64());
    let shared_hit_blocks = v.get("Shared Hit Blocks").and_then(|x| x.as_u64());
    let shared_read_blocks = v.get("Shared Read Blocks").and_then(|x| x.as_u64());

    let mut details = Vec::new();
    if let Some(cond) = v.get("Filter").and_then(|x| x.as_str()) {
        details.push(format!("Filter: {cond}"));
    }
    if let Some(idx) = v.get("Index Name").and_then(|x| x.as_str()) {
        details.push(format!("Index: {idx}"));
    }
    if let Some(cond) = v.get("Hash Cond").and_then(|x| x.as_str()) {
        details.push(format!("Hash Cond: {cond}"));
    }

    let children: Vec<PlanNode> = v
        .get("Plans")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().map(parse_pg_plan_node).collect())
        .unwrap_or_default();

    let is_seq_scan = node_type.eq_ignore_ascii_case("Seq Scan");
    let row_drift = match (plan_rows, actual_rows) {
        (Some(p), Some(a)) if p > 0.0 => (a / p) > 10.0 || (p / a.max(1.0)) > 10.0,
        _ => false,
    };
    let is_bottleneck = is_seq_scan || row_drift || actual_time_ms.is_some_and(|ms| ms > 50.0);

    PlanNode {
        node_type,
        relation,
        actual_time_ms,
        startup_cost,
        total_cost,
        plan_rows,
        actual_rows,
        shared_hit_blocks,
        shared_read_blocks,
        detail: (!details.is_empty()).then(|| details.join(" · ")),
        is_bottleneck,
        children,
    }
}

fn parse_sqlite_query_plan(sql: &str, result: &QueryResult) -> QueryPlan {
    // SQLite EXPLAIN QUERY PLAN returns: id, parent, notused, detail
    let mut nodes_by_id: HashMap<i64, (i64, PlanNode)> = HashMap::new();
    let mut order: Vec<i64> = Vec::new();
    let mut raw_lines = Vec::new();

    for (idx, row) in result.rows.iter().enumerate() {
        let id = row
            .first()
            .and_then(|c| c.display_text().parse::<i64>().ok())
            .unwrap_or(idx as i64 + 1);
        let parent = row
            .get(1)
            .and_then(|c| c.display_text().parse::<i64>().ok())
            .unwrap_or(0);
        let detail_text = row
            .get(3)
            .or_else(|| row.last())
            .map(|c| c.display_text())
            .unwrap_or_default();

        raw_lines.push(format!("[{id} -> {parent}] {detail_text}"));

        let upper = detail_text.to_uppercase();
        let is_full_scan = upper.starts_with("SCAN ")
            && !upper.contains("USING INDEX")
            && !upper.contains("USING COVERING INDEX");
        let node_type = if upper.starts_with("SCAN ") {
            "SCAN (Full Table Scan)".to_string()
        } else if upper.starts_with("SEARCH ") {
            "SEARCH (Index / PK Lookup)".to_string()
        } else if upper.starts_with("USE TEMP B-TREE") {
            "TEMP B-TREE (Sort / Group)".to_string()
        } else if upper.starts_with("CO-ROUTINE") || upper.starts_with("MATERIALIZE") {
            "MATERIALIZE / CTE".to_string()
        } else {
            "STEP".to_string()
        };

        let relation = detail_text
            .split_whitespace()
            .nth(1)
            .filter(|w| !w.eq_ignore_ascii_case("TEMP") && !w.eq_ignore_ascii_case("SUBQUERY"))
            .map(str::to_string);

        nodes_by_id.insert(
            id,
            (
                parent,
                PlanNode {
                    node_type,
                    relation,
                    actual_time_ms: None,
                    startup_cost: None,
                    total_cost: None,
                    plan_rows: None,
                    actual_rows: None,
                    shared_hit_blocks: None,
                    shared_read_blocks: None,
                    detail: Some(detail_text),
                    is_bottleneck: is_full_scan,
                    children: Vec::new(),
                },
            ),
        );
        order.push(id);
    }

    // Assemble parent -> child tree bottom-up
    let mut children_map: HashMap<i64, Vec<PlanNode>> = HashMap::new();
    for &id in order.iter().rev() {
        if let Some((parent, mut node)) = nodes_by_id.remove(&id) {
            if let Some(mut kids) = children_map.remove(&id) {
                kids.reverse();
                node.children = kids;
            }
            children_map.entry(parent).or_default().push(node);
        }
    }

    let mut roots = children_map.remove(&0).unwrap_or_default();
    roots.reverse();

    QueryPlan {
        engine: EngineKind::Sqlite,
        sql: sql.to_string(),
        total_time_ms: Some(result.elapsed_ms as f64),
        roots,
        raw_text: raw_lines.join("\n"),
    }
}

fn parse_generic_explain_plan(sql: &str, engine: EngineKind, result: &QueryResult) -> QueryPlan {
    let mut roots = Vec::new();
    let mut raw_lines = Vec::new();

    for row in &result.rows {
        let line = row
            .iter()
            .map(|c| c.display_text())
            .collect::<Vec<_>>()
            .join(" | ");
        let is_bottleneck = line.to_uppercase().contains("SEQ_SCAN")
            || line.to_uppercase().contains("ALL ")
            || line.to_uppercase().contains("FULL SCAN");
        raw_lines.push(line.clone());
        roots.push(PlanNode {
            node_type: format!("{} Plan", engine.display_name()),
            relation: None,
            actual_time_ms: None,
            startup_cost: None,
            total_cost: None,
            plan_rows: None,
            actual_rows: None,
            shared_hit_blocks: None,
            shared_read_blocks: None,
            detail: Some(line),
            is_bottleneck,
            children: Vec::new(),
        });
    }

    QueryPlan {
        engine,
        sql: sql.to_string(),
        total_time_ms: Some(result.elapsed_ms as f64),
        roots,
        raw_text: raw_lines.join("\n"),
    }
}

/// Side-by-side comparison of two `EXPLAIN` query plans (Before vs. After optimization).
#[derive(Debug, Clone, PartialEq)]
pub struct ExplainComparison {
    pub before_time_ms: Option<f64>,
    pub after_time_ms: Option<f64>,
    pub time_delta_ms: Option<f64>,
    pub time_delta_pct: Option<f64>,
    pub before_bottlenecks: usize,
    pub after_bottlenecks: usize,
    pub before_nodes: usize,
    pub after_nodes: usize,
    pub summary: String,
}

/// Compare two `QueryPlan` snapshots to highlight speedups, regressions, and bottleneck reductions.
pub fn compare_explain_plans(before: &QueryPlan, after: &QueryPlan) -> ExplainComparison {
    let before_bottlenecks = before.bottleneck_count();
    let after_bottlenecks = after.bottleneck_count();
    let before_nodes = before.node_count();
    let after_nodes = after.node_count();

    let (time_delta_ms, time_delta_pct) = match (before.total_time_ms, after.total_time_ms) {
        (Some(b), Some(a)) => {
            let delta = a - b;
            let pct = if b > 0.0 {
                Some((delta / b) * 100.0)
            } else {
                None
            };
            (Some(delta), pct)
        }
        _ => (None, None),
    };

    let summary = match (before.total_time_ms, after.total_time_ms, time_delta_pct) {
        (Some(b), Some(a), Some(pct)) if pct < -1.0 => format!(
            "Faster by {:.1}% ({b:.2} ms → {a:.2} ms) · Bottlenecks: {before_bottlenecks} → {after_bottlenecks}",
            pct.abs()
        ),
        (Some(b), Some(a), Some(pct)) if pct > 1.0 => format!(
            "Slower by {:.1}% ({b:.2} ms → {a:.2} ms) · Bottlenecks: {before_bottlenecks} → {after_bottlenecks}",
            pct
        ),
        (Some(b), Some(a), _) => format!(
            "Similar timing ({b:.2} ms → {a:.2} ms) · Bottlenecks: {before_bottlenecks} → {after_bottlenecks}"
        ),
        _ => format!(
            "Nodes: {before_nodes} → {after_nodes} · Bottlenecks: {before_bottlenecks} → {after_bottlenecks}"
        ),
    };

    ExplainComparison {
        before_time_ms: before.total_time_ms,
        after_time_ms: after.total_time_ms,
        time_delta_ms,
        time_delta_pct,
        before_bottlenecks,
        after_bottlenecks,
        before_nodes,
        after_nodes,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{CellValue, ColumnMeta};
    use std::sync::Arc;

    #[test]
    fn parses_postgres_json_explain_analyze() {
        let pg_json = r#"[{
            "Plan": {
                "Node Type": "Hash Join",
                "Actual Total Time": 14.2,
                "Plan Rows": 100,
                "Actual Rows": 95,
                "Hash Cond": "(p.org_id = o.id)",
                "Plans": [
                    {
                        "Node Type": "Seq Scan",
                        "Relation Name": "projects",
                        "Actual Total Time": 8.5,
                        "Plan Rows": 100,
                        "Actual Rows": 100,
                        "Shared Hit Blocks": 12
                    },
                    {
                        "Node Type": "Index Scan",
                        "Relation Name": "organizations",
                        "Index Name": "organizations_pkey",
                        "Actual Total Time": 1.1,
                        "Plan Rows": 3,
                        "Actual Rows": 3
                    }
                ]
            },
            "Execution Time": 14.8
        }]"#;

        let res = QueryResult {
            columns: vec![ColumnMeta {
                name: "QUERY PLAN".to_string(),
                type_name: "json".to_string(),
                nullable: None,
            }],
            rows: vec![vec![CellValue::Json(Arc::from(pg_json))]],
            rows_affected: None,
            elapsed_ms: 15,
            truncated: false,
            messages: Vec::new(),
        };

        let plan = parse_explain_result("SELECT ...", EngineKind::Postgres, &res);
        assert_eq!(plan.node_count(), 3);
        assert_eq!(plan.bottleneck_count(), 1); // Seq Scan on projects
        assert_eq!(plan.total_time_ms, Some(14.8));
    }

    #[test]
    fn parses_sqlite_explain_query_plan_hierarchy() {
        let res = QueryResult {
            columns: vec![],
            rows: vec![
                vec![
                    CellValue::Int(4),
                    CellValue::Int(0),
                    CellValue::Int(0),
                    CellValue::Text(Arc::from("SCAN projects AS p")),
                ],
                vec![
                    CellValue::Int(6),
                    CellValue::Int(0),
                    CellValue::Int(0),
                    CellValue::Text(Arc::from(
                        "SEARCH organizations AS o USING INTEGER PRIMARY KEY (rowid=?)",
                    )),
                ],
            ],
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: Vec::new(),
        };

        let plan = parse_explain_result("SELECT ...", EngineKind::Sqlite, &res);
        assert_eq!(plan.roots.len(), 2);
        assert!(plan.roots[0].is_bottleneck);
        assert!(!plan.roots[1].is_bottleneck);

        let mut faster = plan.clone();
        faster.total_time_ms = Some(4.0);
        let mut slower = plan.clone();
        slower.total_time_ms = Some(20.0);
        let cmp = compare_explain_plans(&slower, &faster);
        assert!(cmp.summary.contains("Faster by 80.0%"));
    }
}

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

/// Build a safe, non-executing engine-specific `EXPLAIN` query for a given SQL statement.
/// Use [`build_explain_analyze_sql`] when the user explicitly opts in to executing the statement.
pub fn build_explain_sql(sql: &str, engine: EngineKind) -> String {
    let trimmed = sql.trim().trim_end_matches(';');
    let upper = trimmed.to_uppercase();
    if upper.starts_with("EXPLAIN") {
        return format!("{trimmed};");
    }
    match engine {
        EngineKind::Postgres => format!("EXPLAIN (FORMAT JSON) {trimmed};"),
        EngineKind::Sqlite | EngineKind::LibSql => format!("EXPLAIN QUERY PLAN {trimmed};"),
        EngineKind::MySql => format!("EXPLAIN FORMAT=JSON {trimmed};"),
        EngineKind::DuckDb => format!("EXPLAIN {trimmed};"),
        EngineKind::ClickHouse => format!("EXPLAIN {trimmed}"),
        EngineKind::Oracle => format!("EXPLAIN PLAN FOR {trimmed}"),
        EngineKind::MsSql => format!("SET SHOWPLAN_TEXT ON;\n{trimmed};"),
        EngineKind::Snowflake | EngineKind::BigQuery => format!("EXPLAIN {trimmed};"),
        EngineKind::Redis | EngineKind::MongoDb => trimmed.to_string(),
    }
}

/// Build an executing `EXPLAIN ANALYZE` query where supported (explicit user opt-in).
pub fn build_explain_analyze_sql(sql: &str, engine: EngineKind) -> String {
    let trimmed = sql.trim().trim_end_matches(';');
    let upper = trimmed.to_uppercase();
    if upper.starts_with("EXPLAIN") {
        return format!("{trimmed};");
    }
    match engine {
        EngineKind::Postgres => format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {trimmed};"),
        EngineKind::MySql => format!("EXPLAIN ANALYZE {trimmed};"),
        EngineKind::DuckDb => format!("EXPLAIN ANALYZE {trimmed};"),
        _ => build_explain_sql(sql, engine),
    }
}

/// Parse the `QueryResult` of an `EXPLAIN` statement into a structured `QueryPlan`.
pub fn parse_explain_result(sql: &str, engine: EngineKind, result: &QueryResult) -> QueryPlan {
    match engine {
        EngineKind::Postgres => parse_postgres_json_plan(sql, result),
        EngineKind::MySql => parse_mysql_json_plan(sql, result),
        EngineKind::Sqlite | EngineKind::LibSql => parse_sqlite_query_plan(sql, engine, result),
        _ => parse_generic_explain_plan(sql, engine, result),
    }
}

fn parse_mysql_json_plan(sql: &str, result: &QueryResult) -> QueryPlan {
    let raw_text = result
        .rows
        .iter()
        .filter_map(|r| r.first())
        .map(|c| c.display_text())
        .collect::<Vec<_>>()
        .join("\n");
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_text) else {
        return parse_generic_explain_plan(sql, EngineKind::MySql, result);
    };
    let Some(qb) = val.get("query_block") else {
        return parse_generic_explain_plan(sql, EngineKind::MySql, result);
    };
    let mut nodes = Vec::new();
    collect_mysql_json_nodes(qb, &mut nodes);
    if nodes.is_empty() {
        return parse_generic_explain_plan(sql, EngineKind::MySql, result);
    }
    let total_cost = qb
        .get("cost_info")
        .and_then(|c| c.get("query_cost"))
        .and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| v.as_f64())
        });
    QueryPlan {
        engine: EngineKind::MySql,
        sql: sql.to_string(),
        total_time_ms: total_cost,
        roots: nodes,
        raw_text,
    }
}

fn collect_mysql_json_nodes(v: &serde_json::Value, out: &mut Vec<PlanNode>) {
    if let Some(tbl) = v.get("table") {
        let name = tbl
            .get("table_name")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        let access = tbl
            .get("access_type")
            .and_then(|x| x.as_str())
            .unwrap_or("scan");
        let rows = tbl.get("rows_examined_per_scan").and_then(|x| x.as_f64());
        let is_full = access.eq_ignore_ascii_case("ALL");
        let key = tbl.get("key").and_then(|x| x.as_str());
        let detail = key.map(|k| format!("key: {k}"));
        out.push(PlanNode {
            node_type: format!("MySQL {access}"),
            relation: name,
            actual_time_ms: None,
            startup_cost: None,
            total_cost: tbl
                .get("cost_info")
                .and_then(|c| c.get("read_cost"))
                .and_then(|v| {
                    v.as_str()
                        .and_then(|s| s.parse::<f64>().ok())
                        .or_else(|| v.as_f64())
                }),
            plan_rows: rows,
            actual_rows: None,
            shared_hit_blocks: None,
            shared_read_blocks: None,
            detail,
            is_bottleneck: is_full,
            children: Vec::new(),
        });
    }
    if let Some(nested) = v.get("nested_loop").and_then(|x| x.as_array()) {
        for item in nested {
            collect_mysql_json_nodes(item, out);
        }
    }
    if let Some(ord) = v.get("ordering_operation") {
        collect_mysql_json_nodes(ord, out);
    }
    if let Some(grp) = v.get("grouping_operation") {
        collect_mysql_json_nodes(grp, out);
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

fn parse_sqlite_query_plan(sql: &str, engine: EngineKind, result: &QueryResult) -> QueryPlan {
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
        engine,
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

    #[test]
    fn build_explain_sql_covers_all_twelve_engines_and_idempotency() {
        let cases = [
            (EngineKind::Postgres, "EXPLAIN (FORMAT JSON) SELECT 1;"),
            (EngineKind::Sqlite, "EXPLAIN QUERY PLAN SELECT 1;"),
            (EngineKind::LibSql, "EXPLAIN QUERY PLAN SELECT 1;"),
            (EngineKind::MySql, "EXPLAIN FORMAT=JSON SELECT 1;"),
            (EngineKind::DuckDb, "EXPLAIN SELECT 1;"),
            (EngineKind::ClickHouse, "EXPLAIN SELECT 1"),
            (EngineKind::Oracle, "EXPLAIN PLAN FOR SELECT 1"),
            (EngineKind::MsSql, "SET SHOWPLAN_TEXT ON;\nSELECT 1;"),
            (EngineKind::Snowflake, "EXPLAIN SELECT 1;"),
            (EngineKind::BigQuery, "EXPLAIN SELECT 1;"),
            (EngineKind::Redis, "SELECT 1"),
            (EngineKind::MongoDb, "SELECT 1"),
        ];
        for (engine, expected) in cases {
            assert_eq!(
                build_explain_sql("  SELECT 1;  ", engine),
                expected,
                "{engine:?}"
            );
        }
        // Already EXPLAIN is idempotent (case-insensitive) and trims trailing semicolons
        assert_eq!(
            build_explain_sql("  explain select * from t; ", EngineKind::Postgres),
            "explain select * from t;"
        );
        // Explicit opt-in EXPLAIN ANALYZE
        assert_eq!(
            build_explain_analyze_sql("SELECT 1;", EngineKind::Postgres),
            "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) SELECT 1;"
        );
        assert_eq!(
            build_explain_analyze_sql("SELECT 1;", EngineKind::MySql),
            "EXPLAIN ANALYZE SELECT 1;"
        );
    }

    #[test]
    fn parses_mysql_json_plan_and_flags_full_table_scan() {
        let mysql_json = r#"{
            "query_block": {
                "cost_info": { "query_cost": "14.25" },
                "nested_loop": [
                    {
                        "table": {
                            "table_name": "users",
                            "access_type": "ALL",
                            "rows_examined_per_scan": 1200,
                            "cost_info": { "read_cost": "10.50" }
                        }
                    },
                    {
                        "table": {
                            "table_name": "orders",
                            "access_type": "ref",
                            "key": "idx_orders_user_id",
                            "rows_examined_per_scan": 3
                        }
                    }
                ]
            }
        }"#;
        let res = QueryResult {
            columns: vec![],
            rows: vec![vec![CellValue::Text(Arc::from(mysql_json))]],
            rows_affected: None,
            elapsed_ms: 2,
            truncated: false,
            messages: Vec::new(),
        };
        let plan = parse_explain_result("SELECT * FROM users JOIN orders", EngineKind::MySql, &res);
        assert_eq!(plan.engine, EngineKind::MySql);
        assert_eq!(plan.total_time_ms, Some(14.25));
        assert_eq!(plan.roots.len(), 2);
        assert!(plan.roots[0].is_bottleneck);
        assert_eq!(plan.roots[0].relation.as_deref(), Some("users"));
        assert!(!plan.roots[1].is_bottleneck);
        assert_eq!(
            plan.roots[1].detail.as_deref(),
            Some("key: idx_orders_user_id")
        );
    }

    #[test]
    fn parses_postgres_json_edge_cases_and_malformed_fallbacks() {
        // Row-drift >10x, >50ms slow node, Filter, Shared Read Blocks, missing Execution Time
        let pg_json = r#"[{
            "Plan": {
                "Node Type": "Nested Loop",
                "Actual Total Time": 62.5,
                "Startup Cost": 0.1,
                "Total Cost": 120.5,
                "Plan Rows": 10,
                "Actual Rows": 500,
                "Shared Read Blocks": 44,
                "Filter": "(active = true)",
                "Plans": [
                    {
                        "Node Type": "Index Scan",
                        "Relation Name": "users",
                        "Index Name": "users_pkey",
                        "Actual Total Time": 55.0,
                        "Plan Rows": 1000,
                        "Actual Rows": 5
                    },
                    {
                        "Node Type": "Index Only Scan",
                        "Actual Total Time": 1.2,
                        "Plan Rows": 5,
                        "Actual Rows": 5
                    }
                ]
            }
        }]"#;
        let mk_res = |text: &str| QueryResult {
            columns: vec![],
            rows: vec![vec![CellValue::Text(Arc::from(text))]],
            rows_affected: None,
            elapsed_ms: 7,
            truncated: false,
            messages: Vec::new(),
        };
        let plan = parse_explain_result("SELECT 1", EngineKind::Postgres, &mk_res(pg_json));
        assert_eq!(plan.engine, EngineKind::Postgres);
        // Falls back to root Actual Total Time when Execution Time is absent
        assert_eq!(plan.total_time_ms, Some(62.5));
        assert_eq!(plan.node_count(), 3);
        // Root (row_drift + >50ms) and first child (>50ms + reverse row_drift) are bottlenecks
        assert_eq!(plan.bottleneck_count(), 2);
        let root = &plan.roots[0];
        assert_eq!(root.shared_read_blocks, Some(44));
        assert_eq!(root.startup_cost, Some(0.1));
        assert_eq!(root.total_cost, Some(120.5));
        assert!(
            root.detail
                .as_deref()
                .unwrap()
                .contains("Filter: (active = true)")
        );
        assert!((root.max_time_ms() - 62.5).abs() < 1e-6);

        // Malformed JSON falls back to generic explain plan
        let bad = parse_explain_result("SELECT 1", EngineKind::Postgres, &mk_res("not json"));
        assert_eq!(bad.engine, EngineKind::Postgres);
        assert_eq!(bad.roots.len(), 1);
        assert_eq!(bad.roots[0].node_type, "PostgreSQL Plan");

        // Non-array JSON object also falls back to generic explain plan
        let obj = parse_explain_result("SELECT 1", EngineKind::Postgres, &mk_res("{\"a\":1}"));
        assert_eq!(obj.roots.len(), 1);
        assert_eq!(obj.roots[0].node_type, "PostgreSQL Plan");
    }

    #[test]
    fn parses_sqlite_and_libsql_nested_tree_variants_and_preserves_engine() {
        let res = QueryResult {
            columns: vec![],
            rows: vec![
                vec![
                    CellValue::Int(2),
                    CellValue::Int(0),
                    CellValue::Int(0),
                    CellValue::Text(Arc::from("CO-ROUTINE subq")),
                ],
                vec![
                    CellValue::Int(5),
                    CellValue::Int(2),
                    CellValue::Int(0),
                    CellValue::Text(Arc::from("SCAN users USING COVERING INDEX idx_u")),
                ],
                vec![
                    CellValue::Int(7),
                    CellValue::Int(5),
                    CellValue::Int(0),
                    CellValue::Text(Arc::from("USE TEMP B-TREE FOR ORDER BY")),
                ],
                vec![
                    CellValue::Int(9),
                    CellValue::Int(0),
                    CellValue::Int(0),
                    CellValue::Text(Arc::from("COMPOUND QUERY")),
                ],
                // Orphan node whose parent does not exist
                vec![
                    CellValue::Int(99),
                    CellValue::Int(888),
                    CellValue::Int(0),
                    CellValue::Text(Arc::from("SCAN orphan")),
                ],
            ],
            rows_affected: None,
            elapsed_ms: 3,
            truncated: false,
            messages: Vec::new(),
        };

        // Regression test: LibSql must preserve EngineKind::LibSql instead of hardcoding Sqlite
        let plan = parse_explain_result("SELECT ...", EngineKind::LibSql, &res);
        assert_eq!(plan.engine, EngineKind::LibSql);
        assert_eq!(plan.roots.len(), 2);
        assert_eq!(plan.roots[0].node_type, "MATERIALIZE / CTE");
        assert_eq!(plan.roots[0].children.len(), 1);
        let child = &plan.roots[0].children[0];
        assert_eq!(child.node_type, "SCAN (Full Table Scan)");
        assert!(
            !child.is_bottleneck,
            "COVERING INDEX scan is not a bottleneck"
        );
        assert_eq!(child.children.len(), 1);
        assert_eq!(child.children[0].node_type, "TEMP B-TREE (Sort / Group)");
        assert_eq!(
            child.children[0].relation, None,
            "TEMP should be filtered out"
        );
        assert_eq!(plan.roots[1].node_type, "STEP");
    }

    #[test]
    fn parses_generic_explain_plans_and_compares_all_summary_branches() {
        let mk_generic = |engine: EngineKind, lines: &[&str]| {
            let res = QueryResult {
                columns: vec![],
                rows: lines
                    .iter()
                    .map(|l| vec![CellValue::Text(Arc::from(*l))])
                    .collect(),
                rows_affected: None,
                elapsed_ms: 4,
                truncated: false,
                messages: Vec::new(),
            };
            parse_explain_result("SELECT 1", engine, &res)
        };

        let my = mk_generic(
            EngineKind::MySql,
            &["1 | SIMPLE | users | ALL | NULL", "2 | eq_ref"],
        );
        assert_eq!(my.engine, EngineKind::MySql);
        assert_eq!(my.bottleneck_count(), 1);

        let duck = mk_generic(EngineKind::DuckDb, &["SEQ_SCAN users"]);
        assert_eq!(duck.bottleneck_count(), 1);

        let ora = mk_generic(EngineKind::Oracle, &["TABLE ACCESS FULL SCAN USERS"]);
        assert_eq!(ora.bottleneck_count(), 1);

        let ch = mk_generic(EngineKind::ClickHouse, &["Expression (Projection)"]);
        assert_eq!(ch.bottleneck_count(), 0);

        let ms = mk_generic(EngineKind::MsSql, &["|--Clustered Index Seek"]);
        assert_eq!(ms.bottleneck_count(), 0);

        // reference_time_ms fallback to max_time_ms and 0.001 floor
        let mut plan_no_total = QueryPlan {
            engine: EngineKind::Postgres,
            sql: "SELECT 1".into(),
            total_time_ms: None,
            roots: vec![PlanNode {
                node_type: "Root".into(),
                relation: None,
                actual_time_ms: Some(2.0),
                startup_cost: None,
                total_cost: None,
                plan_rows: None,
                actual_rows: None,
                shared_hit_blocks: None,
                shared_read_blocks: None,
                detail: None,
                is_bottleneck: false,
                children: vec![PlanNode {
                    node_type: "Child".into(),
                    relation: None,
                    actual_time_ms: Some(9.5),
                    startup_cost: None,
                    total_cost: None,
                    plan_rows: None,
                    actual_rows: None,
                    shared_hit_blocks: None,
                    shared_read_blocks: None,
                    detail: None,
                    is_bottleneck: false,
                    children: vec![],
                }],
            }],
            raw_text: String::new(),
        };
        assert!((plan_no_total.reference_time_ms() - 9.5).abs() < 1e-6);

        let empty_plan = QueryPlan {
            engine: EngineKind::Postgres,
            sql: String::new(),
            total_time_ms: None,
            roots: vec![],
            raw_text: String::new(),
        };
        assert!((empty_plan.reference_time_ms() - 0.001).abs() < 1e-6);

        // compare_explain_plans: all 4 branches (faster, slower, similar, 0.0 / None)
        let mut a = plan_no_total.clone();
        let mut b = plan_no_total.clone();

        // Slower (> +1%)
        a.total_time_ms = Some(10.0);
        b.total_time_ms = Some(15.0);
        assert!(
            compare_explain_plans(&a, &b)
                .summary
                .contains("Slower by 50.0%")
        );

        // Faster (< -1%)
        assert!(
            compare_explain_plans(&b, &a)
                .summary
                .contains("Faster by 33.3%")
        );

        // Similar (within ±1%)
        a.total_time_ms = Some(100.0);
        b.total_time_ms = Some(100.5);
        assert!(
            compare_explain_plans(&a, &b)
                .summary
                .contains("Similar timing")
        );

        // Zero baseline (pct is None -> Similar timing branch)
        a.total_time_ms = Some(0.0);
        b.total_time_ms = Some(5.0);
        let zero_cmp = compare_explain_plans(&a, &b);
        assert_eq!(zero_cmp.time_delta_pct, None);
        assert!(zero_cmp.summary.contains("Similar timing"));

        // Missing timing -> Nodes fallback branch
        plan_no_total.total_time_ms = None;
        let none_cmp = compare_explain_plans(&plan_no_total, &empty_plan);
        assert_eq!(none_cmp.time_delta_ms, None);
        assert!(none_cmp.summary.starts_with("Nodes: 2 → 0"));
    }
}

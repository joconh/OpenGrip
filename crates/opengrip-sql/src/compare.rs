use opengrip_core::{
    CellValue, EngineKind, QueryResult, qualified_table, quote_ident_for, sql_literal,
};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowDiffKind {
    Added,
    Removed,
    Modified { changed_cols: Vec<usize> },
}

#[derive(Debug, Clone)]
pub struct RowDiffEntry {
    pub key: String,
    pub kind: RowDiffKind,
    pub left_row: Option<Vec<CellValue>>,
    pub right_row: Option<Vec<CellValue>>,
}

#[derive(Debug, Clone)]
pub struct DataDiff {
    pub columns: Vec<String>,
    pub key_column: String,
    pub entries: Vec<RowDiffEntry>,
    pub unchanged_count: usize,
    pub sync_sql: String,
}

impl DataDiff {
    pub fn added_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.kind, RowDiffKind::Added))
            .count()
    }

    pub fn removed_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.kind, RowDiffKind::Removed))
            .count()
    }

    pub fn modified_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.kind, RowDiffKind::Modified { .. }))
            .count()
    }
}

/// Compare two `QueryResult` datasets (source `left` vs target `right`) keyed by column 0 (or `key_col_name`),
/// producing row-level diffs and a transactional SQL sync script to bring `right` in sync with `left`.
pub fn compare_query_results(
    left: &QueryResult,
    right: &QueryResult,
    key_col_name: Option<&str>,
    target_schema: &str,
    target_table: &str,
    engine: EngineKind,
) -> DataDiff {
    let columns: Vec<String> = left.columns.iter().map(|c| c.name.clone()).collect();
    if columns.is_empty() {
        return DataDiff {
            columns,
            key_column: String::new(),
            entries: Vec::new(),
            unchanged_count: 0,
            sync_sql: "-- No columns to compare.".to_string(),
        };
    }

    let key_idx = key_col_name
        .and_then(|k| {
            left.columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(k))
        })
        .unwrap_or(0);
    let key_column = columns[key_idx].clone();

    let right_col_map: Vec<Option<usize>> = columns
        .iter()
        .map(|name| {
            right
                .columns
                .iter()
                .position(|rc| rc.name.eq_ignore_ascii_case(name))
        })
        .collect();
    let right_key_idx = right_col_map[key_idx].unwrap_or(0);

    let mut left_map: BTreeMap<String, Vec<CellValue>> = BTreeMap::new();
    for row in &left.rows {
        let key = row
            .get(key_idx)
            .map(CellValue::display_text)
            .unwrap_or_default();
        left_map.insert(key, row.clone());
    }

    let mut right_map: BTreeMap<String, Vec<CellValue>> = BTreeMap::new();
    for row in &right.rows {
        let key = row
            .get(right_key_idx)
            .map(CellValue::display_text)
            .unwrap_or_default();
        let projected: Vec<CellValue> = right_col_map
            .iter()
            .map(|opt_ix| {
                opt_ix
                    .and_then(|ix| row.get(ix))
                    .cloned()
                    .unwrap_or(CellValue::Null)
            })
            .collect();
        right_map.insert(key, projected);
    }

    let mut all_keys: Vec<String> = left_map
        .keys()
        .chain(right_map.keys())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    all_keys.sort();

    let mut entries = Vec::new();
    let mut unchanged_count = 0usize;
    let mut stmts = Vec::new();
    let qtable = qualified_table(target_schema, target_table, engine);
    let qkey = quote_ident_for(&key_column, engine);
    let quoted_cols: Vec<String> = columns.iter().map(|c| quote_ident_for(c, engine)).collect();

    for key in all_keys {
        match (left_map.get(&key), right_map.get(&key)) {
            (Some(lrow), None) => {
                let vals: Vec<String> = lrow.iter().map(|v| sql_literal(v, engine)).collect();
                stmts.push(format!(
                    "INSERT INTO {qtable} ({}) VALUES ({});",
                    quoted_cols.join(", "),
                    vals.join(", ")
                ));
                entries.push(RowDiffEntry {
                    key,
                    kind: RowDiffKind::Added,
                    left_row: Some(lrow.clone()),
                    right_row: None,
                });
            }
            (None, Some(rrow)) => {
                let key_val = rrow.get(key_idx).unwrap_or(&CellValue::Null);
                stmts.push(format!(
                    "DELETE FROM {qtable} WHERE {qkey} = {};",
                    sql_literal(key_val, engine)
                ));
                entries.push(RowDiffEntry {
                    key,
                    kind: RowDiffKind::Removed,
                    left_row: None,
                    right_row: Some(rrow.clone()),
                });
            }
            (Some(lrow), Some(rrow)) => {
                let mut changed = Vec::new();
                for c in 0..columns.len() {
                    let lv = lrow.get(c).unwrap_or(&CellValue::Null);
                    let rv = rrow.get(c).unwrap_or(&CellValue::Null);
                    if lv.display_text() != rv.display_text() {
                        changed.push(c);
                    }
                }
                if changed.is_empty() {
                    unchanged_count += 1;
                } else {
                    let sets: Vec<String> = changed
                        .iter()
                        .map(|&c| {
                            let val = lrow.get(c).unwrap_or(&CellValue::Null);
                            format!("{} = {}", quoted_cols[c], sql_literal(val, engine))
                        })
                        .collect();
                    let key_val = lrow.get(key_idx).unwrap_or(&CellValue::Null);
                    stmts.push(format!(
                        "UPDATE {qtable} SET {} WHERE {qkey} = {};",
                        sets.join(", "),
                        sql_literal(key_val, engine)
                    ));
                    entries.push(RowDiffEntry {
                        key,
                        kind: RowDiffKind::Modified {
                            changed_cols: changed,
                        },
                        left_row: Some(lrow.clone()),
                        right_row: Some(rrow.clone()),
                    });
                }
            }
            (None, None) => {}
        }
    }

    let sync_sql = if stmts.is_empty() {
        "-- Datasets are identical (0 row differences).".to_string()
    } else {
        format!("BEGIN;\n{}\nCOMMIT;", stmts.join("\n"))
    };

    DataDiff {
        columns,
        key_column,
        entries,
        unchanged_count,
        sync_sql,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::ColumnMeta;

    fn mk_res(rows: Vec<Vec<CellValue>>) -> QueryResult {
        QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    type_name: "INT".into(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "name".into(),
                    type_name: "TEXT".into(),
                    nullable: Some(false),
                },
            ],
            rows,
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn computes_added_removed_modified_and_sync_sql() {
        let left = mk_res(vec![
            vec![CellValue::Int(1), CellValue::Text("Alice".into())],
            vec![CellValue::Int(2), CellValue::Text("Bob Updated".into())],
            vec![CellValue::Int(3), CellValue::Text("Carol".into())],
        ]);
        let right = mk_res(vec![
            vec![CellValue::Int(1), CellValue::Text("Alice".into())],
            vec![CellValue::Int(2), CellValue::Text("Bob".into())],
            vec![CellValue::Int(4), CellValue::Text("Dave".into())],
        ]);

        let diff = compare_query_results(
            &left,
            &right,
            Some("id"),
            "public",
            "users",
            EngineKind::Postgres,
        );
        assert_eq!(diff.unchanged_count, 1);
        assert_eq!(diff.added_count(), 1);
        assert_eq!(diff.removed_count(), 1);
        assert_eq!(diff.modified_count(), 1);
        assert!(diff.sync_sql.contains("INSERT INTO"));
        assert!(diff.sync_sql.contains("UPDATE"));
        assert!(diff.sync_sql.contains("DELETE FROM"));
    }
}

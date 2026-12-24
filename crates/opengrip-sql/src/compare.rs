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

    let mut left_map: BTreeMap<(bool, String), Vec<CellValue>> = BTreeMap::new();
    for row in &left.rows {
        let cell = row.get(key_idx).unwrap_or(&CellValue::Null);
        let key = (matches!(cell, CellValue::Null), cell.display_text());
        left_map.insert(key, row.clone());
    }

    let mut right_map: BTreeMap<(bool, String), Vec<CellValue>> = BTreeMap::new();
    for row in &right.rows {
        let cell = row.get(right_key_idx).unwrap_or(&CellValue::Null);
        let key = (matches!(cell, CellValue::Null), cell.display_text());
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

    let mut all_keys: Vec<(bool, String)> = left_map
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

    for key_entry in all_keys {
        let key_display = key_entry.1.clone();
        match (left_map.get(&key_entry), right_map.get(&key_entry)) {
            (Some(lrow), None) => {
                let vals: Vec<String> = lrow.iter().map(|v| sql_literal(v, engine)).collect();
                stmts.push(format!(
                    "INSERT INTO {qtable} ({}) VALUES ({});",
                    quoted_cols.join(", "),
                    vals.join(", ")
                ));
                entries.push(RowDiffEntry {
                    key: key_display,
                    kind: RowDiffKind::Added,
                    left_row: Some(lrow.clone()),
                    right_row: None,
                });
            }
            (None, Some(rrow)) => {
                let key_val = rrow.get(key_idx).unwrap_or(&CellValue::Null);
                let where_clause = if matches!(key_val, CellValue::Null) {
                    format!("{qkey} IS NULL")
                } else {
                    format!("{qkey} = {}", sql_literal(key_val, engine))
                };
                stmts.push(format!("DELETE FROM {qtable} WHERE {where_clause};"));
                entries.push(RowDiffEntry {
                    key: key_display,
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
                    if lv != rv {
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
                    let where_clause = if matches!(key_val, CellValue::Null) {
                        format!("{qkey} IS NULL")
                    } else {
                        format!("{qkey} = {}", sql_literal(key_val, engine))
                    };
                    stmts.push(format!(
                        "UPDATE {qtable} SET {} WHERE {where_clause};",
                        sets.join(", ")
                    ));
                    entries.push(RowDiffEntry {
                        key: key_display,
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
    } else if engine == EngineKind::MsSql {
        format!(
            "BEGIN TRANSACTION;\n{}\nCOMMIT TRANSACTION;",
            stmts.join("\n")
        )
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

    fn mk_res_with_cols(cols: &[&str], rows: Vec<Vec<CellValue>>) -> QueryResult {
        QueryResult {
            columns: cols
                .iter()
                .map(|n| ColumnMeta {
                    name: (*n).into(),
                    type_name: "TEXT".into(),
                    nullable: Some(true),
                })
                .collect(),
            rows,
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn handles_empty_columns_and_identical_datasets() {
        let empty = mk_res_with_cols(&[], vec![]);
        let diff_empty =
            compare_query_results(&empty, &empty, None, "public", "t", EngineKind::Postgres);
        assert!(diff_empty.columns.is_empty());
        assert!(diff_empty.key_column.is_empty());
        assert!(diff_empty.entries.is_empty());
        assert_eq!(diff_empty.sync_sql, "-- No columns to compare.");

        let same = mk_res(vec![
            vec![CellValue::Int(1), CellValue::Text("Alice".into())],
            vec![CellValue::Int(2), CellValue::Text("Bob".into())],
        ]);
        let diff_same =
            compare_query_results(&same, &same, None, "public", "users", EngineKind::Postgres);
        assert_eq!(diff_same.key_column, "id");
        assert_eq!(diff_same.unchanged_count, 2);
        assert_eq!(diff_same.added_count(), 0);
        assert_eq!(diff_same.removed_count(), 0);
        assert_eq!(diff_same.modified_count(), 0);
        assert!(diff_same.sync_sql.contains("identical"));
    }

    #[test]
    fn handles_missing_key_case_insensitive_reordered_and_missing_right_columns() {
        let left = mk_res_with_cols(
            &["id", "name", "bio"],
            vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Text("O'Brien".into()),
                    CellValue::Null,
                ],
                vec![
                    CellValue::Int(2),
                    CellValue::Text("Ada".into()),
                    CellValue::Text("dev".into()),
                ],
            ],
        );
        // Right has reordered columns, an extra column, and is missing "bio"
        let right = mk_res_with_cols(
            &["NAME", "ID", "extra"],
            vec![
                vec![
                    CellValue::Text("O'Brien".into()),
                    CellValue::Int(1),
                    CellValue::Text("ignored".into()),
                ],
                vec![
                    CellValue::Text("Ada".into()),
                    CellValue::Int(2),
                    CellValue::Text("ignored".into()),
                ],
            ],
        );

        // Case-insensitive key lookup
        let diff = compare_query_results(
            &left,
            &right,
            Some("ID"),
            "public",
            "users",
            EngineKind::Postgres,
        );
        assert_eq!(diff.key_column, "id");
        // Row 1: left bio is Null, projected right bio is Null -> unchanged!
        assert_eq!(diff.unchanged_count, 1);
        // Row 2: left bio is "dev", projected right bio is Null -> modified col 2
        assert_eq!(diff.modified_count(), 1);
        assert_eq!(
            diff.entries[0].kind,
            RowDiffKind::Modified {
                changed_cols: vec![2]
            }
        );

        // Missing key name falls back to column 0
        let fallback = compare_query_results(
            &left,
            &right,
            Some("does_not_exist"),
            "public",
            "users",
            EngineKind::Postgres,
        );
        assert_eq!(fallback.key_column, "id");
    }

    #[test]
    fn escapes_nulls_quotes_and_uses_engine_specific_quoting() {
        let left = mk_res(vec![
            vec![CellValue::Int(1), CellValue::Text("O'Brien".into())],
            vec![CellValue::Int(2), CellValue::Null],
        ]);
        let right = mk_res(vec![
            vec![CellValue::Int(2), CellValue::Text("Old".into())],
            vec![CellValue::Int(3), CellValue::Text("DropMe".into())],
        ]);

        let mysql =
            compare_query_results(&left, &right, Some("id"), "app", "users", EngineKind::MySql);
        assert!(
            mysql
                .sync_sql
                .contains("INSERT INTO `app`.`users` (`id`, `name`) VALUES (1, 'O''Brien');")
        );
        assert!(
            mysql
                .sync_sql
                .contains("UPDATE `app`.`users` SET `name` = NULL WHERE `id` = 2;")
        );
        assert!(
            mysql
                .sync_sql
                .contains("DELETE FROM `app`.`users` WHERE `id` = 3;")
        );

        let mssql =
            compare_query_results(&left, &right, Some("id"), "dbo", "users", EngineKind::MsSql);
        assert!(
            mssql
                .sync_sql
                .contains("INSERT INTO [dbo].[users] ([id], [name])")
        );
        assert!(
            mssql
                .sync_sql
                .contains("UPDATE [dbo].[users] SET [name] = NULL WHERE [id] = 2;")
        );
        assert!(
            mssql
                .sync_sql
                .contains("DELETE FROM [dbo].[users] WHERE [id] = 3;")
        );

        let oracle =
            compare_query_results(&left, &right, Some("id"), "HR", "USERS", EngineKind::Oracle);
        assert!(
            oracle
                .sync_sql
                .contains("INSERT INTO \"HR\".\"USERS\" (\"id\", \"name\")")
        );

        let sqlite = compare_query_results(
            &left,
            &right,
            Some("id"),
            "main",
            "users",
            EngineKind::Sqlite,
        );
        assert!(
            sqlite
                .sync_sql
                .contains("INSERT INTO \"users\" (\"id\", \"name\")")
        );
    }

    #[test]
    fn distinguishes_sql_null_from_text_null_and_uses_mssql_tx_keywords() {
        use std::sync::Arc;
        let cols = vec![
            ColumnMeta {
                name: "id".into(),
                type_name: "int".into(),
                nullable: Some(true),
            },
            ColumnMeta {
                name: "val".into(),
                type_name: "text".into(),
                nullable: Some(true),
            },
        ];
        let left = QueryResult {
            columns: cols.clone(),
            rows: vec![
                vec![CellValue::Int(1), CellValue::Null],
                vec![CellValue::Null, CellValue::Text(Arc::from("a"))],
            ],
            rows_affected: Some(0),
            elapsed_ms: 0,
            truncated: false,
            messages: Vec::new(),
        };
        let right = QueryResult {
            columns: cols,
            rows: vec![
                vec![CellValue::Int(1), CellValue::Text(Arc::from("NULL"))],
                vec![
                    CellValue::Text(Arc::from("NULL")),
                    CellValue::Text(Arc::from("b")),
                ],
            ],
            rows_affected: Some(0),
            elapsed_ms: 0,
            truncated: false,
            messages: Vec::new(),
        };
        let diff = compare_query_results(&left, &right, Some("id"), "dbo", "t", EngineKind::MsSql);
        assert_eq!(diff.unchanged_count, 0);
        assert!(diff.sync_sql.contains("BEGIN TRANSACTION;"));
        assert!(diff.sync_sql.contains("COMMIT TRANSACTION;"));
        assert!(diff.sync_sql.contains("SET [val] = NULL WHERE [id] = 1;"));
        assert!(diff.sync_sql.contains("WHERE [id] = N'NULL';"));
    }
}

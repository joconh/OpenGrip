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

/// Direction for bringing datasets into sync during Data Compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompareDirection {
    /// Make Right match Left (default).
    #[default]
    LeftToRight,
    /// Make Left match Right.
    RightToLeft,
}

/// Configuration for [`compare_query_results_with_options`].
#[derive(Debug, Clone, Default)]
pub struct CompareOptions {
    /// One or more key column names (supports composite primary keys). Falls back to column 0.
    pub key_columns: Vec<String>,
    /// When true, compares logically equal cross-engine values (`Int(1)` vs `Decimal("1")`, `Bool(true)` vs `Int(1)`).
    pub loose_equality: bool,
    /// Direction of generated sync SQL.
    pub direction: CompareDirection,
}

#[derive(Debug, Clone)]
pub struct DataDiff {
    pub columns: Vec<String>,
    pub key_column: String,
    pub key_columns: Vec<String>,
    pub entries: Vec<RowDiffEntry>,
    pub unchanged_count: usize,
    pub duplicate_left_keys: usize,
    pub duplicate_right_keys: usize,
    pub target_schema: String,
    pub target_table: String,
    pub engine: EngineKind,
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

fn cells_equal(a: &CellValue, b: &CellValue, loose: bool) -> bool {
    if a == b {
        return true;
    }
    if !loose {
        return false;
    }
    match (a, b) {
        (CellValue::Bool(bv), CellValue::Int(iv)) | (CellValue::Int(iv), CellValue::Bool(bv)) => {
            (*bv && *iv == 1) || (!*bv && *iv == 0)
        }
        (CellValue::Int(iv), CellValue::Decimal(ds))
        | (CellValue::Decimal(ds), CellValue::Int(iv)) => ds
            .parse::<f64>()
            .is_ok_and(|f| f.is_finite() && (f - (*iv as f64)).abs() < 1e-9),
        (CellValue::Float(fv), CellValue::Decimal(ds))
        | (CellValue::Decimal(ds), CellValue::Float(fv)) => ds
            .parse::<f64>()
            .is_ok_and(|f| f.is_finite() && fv.is_finite() && (f - fv).abs() < 1e-9),
        (CellValue::Int(iv), CellValue::Float(fv)) | (CellValue::Float(fv), CellValue::Int(iv)) => {
            fv.is_finite() && (*fv - (*iv as f64)).abs() < 1e-9
        }
        (CellValue::Text(ts), CellValue::Uuid(us)) | (CellValue::Uuid(us), CellValue::Text(ts)) => {
            ts.eq_ignore_ascii_case(us)
        }
        _ => false,
    }
}

/// Generate a transactional sync SQL script for a subset of `diff.entries` (indices in `selected`).
/// Passing `None` includes all entries.
pub fn generate_sync_sql_for_selection(
    diff: &DataDiff,
    selected: Option<&HashSet<usize>>,
    direction: CompareDirection,
) -> String {
    let qtable = qualified_table(&diff.target_schema, &diff.target_table, diff.engine);
    let quoted_cols: Vec<String> = diff
        .columns
        .iter()
        .map(|c| quote_ident_for(c, diff.engine))
        .collect();
    let key_indices: Vec<usize> = diff
        .key_columns
        .iter()
        .filter_map(|k| diff.columns.iter().position(|c| c.eq_ignore_ascii_case(k)))
        .collect();
    let build_where = |row: &[CellValue]| -> String {
        key_indices
            .iter()
            .map(|&ki| {
                let qk = &quoted_cols[ki];
                let v = row.get(ki).unwrap_or(&CellValue::Null);
                if matches!(v, CellValue::Null) {
                    format!("{qk} IS NULL")
                } else {
                    format!("{qk} = {}", sql_literal(v, diff.engine))
                }
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    };

    let mut stmts = Vec::new();
    for (idx, entry) in diff.entries.iter().enumerate() {
        if let Some(sel) = selected
            && !sel.contains(&idx)
        {
            continue;
        }
        let (src_row, dst_row) = match direction {
            CompareDirection::LeftToRight => (&entry.left_row, &entry.right_row),
            CompareDirection::RightToLeft => (&entry.right_row, &entry.left_row),
        };
        match (src_row, dst_row, &entry.kind) {
            (Some(srow), None, _) => {
                let vals: Vec<String> = srow.iter().map(|v| sql_literal(v, diff.engine)).collect();
                stmts.push(format!(
                    "INSERT INTO {qtable} ({}) VALUES ({});",
                    quoted_cols.join(", "),
                    vals.join(", ")
                ));
            }
            (None, Some(drow), _) => {
                stmts.push(format!("DELETE FROM {qtable} WHERE {};", build_where(drow)));
            }
            (Some(srow), Some(_), RowDiffKind::Modified { changed_cols }) => {
                let sets: Vec<String> = changed_cols
                    .iter()
                    .map(|&c| {
                        let val = srow.get(c).unwrap_or(&CellValue::Null);
                        format!("{} = {}", quoted_cols[c], sql_literal(val, diff.engine))
                    })
                    .collect();
                stmts.push(format!(
                    "UPDATE {qtable} SET {} WHERE {};",
                    sets.join(", "),
                    build_where(srow)
                ));
            }
            _ => {}
        }
    }

    if stmts.is_empty() {
        "-- Datasets are identical (0 row differences).".to_string()
    } else if diff.engine == EngineKind::MsSql {
        format!(
            "BEGIN TRANSACTION;\n{}\nCOMMIT TRANSACTION;",
            stmts.join("\n")
        )
    } else {
        format!("BEGIN;\n{}\nCOMMIT;", stmts.join("\n"))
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
    let opts = CompareOptions {
        key_columns: key_col_name
            .map(|s| vec![s.to_string()])
            .unwrap_or_default(),
        loose_equality: false,
        direction: CompareDirection::LeftToRight,
    };
    compare_query_results_with_options(left, right, &opts, target_schema, target_table, engine)
}

/// Compare two `QueryResult` datasets with composite key columns, duplicate-key tracking,
/// optional cross-engine loose equality, and configurable sync direction.
pub fn compare_query_results_with_options(
    left: &QueryResult,
    right: &QueryResult,
    opts: &CompareOptions,
    target_schema: &str,
    target_table: &str,
    engine: EngineKind,
) -> DataDiff {
    let columns: Vec<String> = left.columns.iter().map(|c| c.name.clone()).collect();
    if columns.is_empty() {
        return DataDiff {
            columns,
            key_column: String::new(),
            key_columns: Vec::new(),
            entries: Vec::new(),
            unchanged_count: 0,
            duplicate_left_keys: 0,
            duplicate_right_keys: 0,
            target_schema: target_schema.to_string(),
            target_table: target_table.to_string(),
            engine,
            sync_sql: "-- No columns to compare.".to_string(),
        };
    }

    let mut key_indices: Vec<usize> = opts
        .key_columns
        .iter()
        .filter_map(|k| {
            left.columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(k))
        })
        .collect();
    if key_indices.is_empty() {
        key_indices.push(0);
    }
    let key_columns: Vec<String> = key_indices.iter().map(|&i| columns[i].clone()).collect();
    let key_column = key_columns.join(", ");

    let right_col_map: Vec<Option<usize>> = columns
        .iter()
        .map(|name| {
            right
                .columns
                .iter()
                .position(|rc| rc.name.eq_ignore_ascii_case(name))
        })
        .collect();
    let right_key_indices: Vec<usize> = key_indices
        .iter()
        .map(|&ki| right_col_map[ki].unwrap_or(0))
        .collect();

    let build_key = |row: &[CellValue], idxs: &[usize]| -> Vec<(bool, String)> {
        idxs.iter()
            .map(|&ix| {
                let cell = row.get(ix).unwrap_or(&CellValue::Null);
                (matches!(cell, CellValue::Null), cell.display_text())
            })
            .collect()
    };

    let mut left_map: BTreeMap<Vec<(bool, String)>, Vec<CellValue>> = BTreeMap::new();
    let mut duplicate_left_keys = 0usize;
    for row in &left.rows {
        let key = build_key(row, &key_indices);
        if left_map.insert(key, row.clone()).is_some() {
            duplicate_left_keys += 1;
        }
    }

    let mut right_map: BTreeMap<Vec<(bool, String)>, Vec<CellValue>> = BTreeMap::new();
    let mut duplicate_right_keys = 0usize;
    for row in &right.rows {
        let key = build_key(row, &right_key_indices);
        let projected: Vec<CellValue> = right_col_map
            .iter()
            .map(|opt_ix| {
                opt_ix
                    .and_then(|ix| row.get(ix))
                    .cloned()
                    .unwrap_or(CellValue::Null)
            })
            .collect();
        if right_map.insert(key, projected).is_some() {
            duplicate_right_keys += 1;
        }
    }

    let mut all_keys: Vec<Vec<(bool, String)>> = left_map
        .keys()
        .chain(right_map.keys())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    all_keys.sort();

    let mut entries = Vec::new();
    let mut unchanged_count = 0usize;

    for key_entry in all_keys {
        let key_display = key_entry
            .iter()
            .map(|(_, s)| s.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        match (left_map.get(&key_entry), right_map.get(&key_entry)) {
            (Some(lrow), None) => {
                entries.push(RowDiffEntry {
                    key: key_display,
                    kind: RowDiffKind::Added,
                    left_row: Some(lrow.clone()),
                    right_row: None,
                });
            }
            (None, Some(rrow)) => {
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
                    if !cells_equal(lv, rv, opts.loose_equality) {
                        changed.push(c);
                    }
                }
                if changed.is_empty() {
                    unchanged_count += 1;
                } else {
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

    let mut diff = DataDiff {
        columns,
        key_column,
        key_columns,
        entries,
        unchanged_count,
        duplicate_left_keys,
        duplicate_right_keys,
        target_schema: target_schema.to_string(),
        target_table: target_table.to_string(),
        engine,
        sync_sql: String::new(),
    };
    diff.sync_sql = generate_sync_sql_for_selection(&diff, None, opts.direction);
    diff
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

    #[test]
    fn composite_keys_duplicates_loose_equality_direction_and_selective_sync() {
        let cols = vec![
            ColumnMeta {
                name: "tenant_id".into(),
                type_name: "int".into(),
                nullable: Some(false),
            },
            ColumnMeta {
                name: "item_id".into(),
                type_name: "int".into(),
                nullable: Some(false),
            },
            ColumnMeta {
                name: "qty".into(),
                type_name: "numeric".into(),
                nullable: Some(true),
            },
        ];
        let left = QueryResult {
            columns: cols.clone(),
            rows: vec![
                vec![CellValue::Int(1), CellValue::Int(10), CellValue::Int(5)],
                vec![CellValue::Int(1), CellValue::Int(20), CellValue::Int(9)],
                vec![CellValue::Int(1), CellValue::Int(20), CellValue::Int(9)], // duplicate
            ],
            rows_affected: None,
            elapsed_ms: 0,
            truncated: false,
            messages: vec![],
        };
        let right = QueryResult {
            columns: cols,
            rows: vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Int(10),
                    CellValue::Decimal(std::sync::Arc::from("5")),
                ],
                vec![CellValue::Int(2), CellValue::Int(30), CellValue::Int(1)],
            ],
            rows_affected: None,
            elapsed_ms: 0,
            truncated: false,
            messages: vec![],
        };
        let opts = CompareOptions {
            key_columns: vec!["tenant_id".into(), "item_id".into()],
            loose_equality: true,
            direction: CompareDirection::LeftToRight,
        };
        let diff = compare_query_results_with_options(
            &left,
            &right,
            &opts,
            "public",
            "inv",
            EngineKind::Postgres,
        );
        assert_eq!(diff.unchanged_count, 1); // Int(5) == Decimal("5")
        assert_eq!(diff.duplicate_left_keys, 1);
        assert_eq!(diff.added_count(), 1);
        assert_eq!(diff.removed_count(), 1);

        // Selective sync only emits the first entry (1, 20 INSERT)
        let mut only_first = HashSet::new();
        only_first.insert(0);
        let sel_sql = generate_sync_sql_for_selection(
            &diff,
            Some(&only_first),
            CompareDirection::LeftToRight,
        );
        assert!(sel_sql.contains("INSERT INTO \"public\".\"inv\""));
        assert!(!sel_sql.contains("DELETE FROM"));

        // Reverse direction turns (1, 20) into DELETE with composite WHERE
        let rev_sql = generate_sync_sql_for_selection(&diff, None, CompareDirection::RightToLeft);
        assert!(rev_sql.contains(
            "DELETE FROM \"public\".\"inv\" WHERE \"tenant_id\" = 1 AND \"item_id\" = 20;"
        ));
    }
}

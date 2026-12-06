use crate::{CellValue, EngineKind};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

pub fn quote_ident_for(ident: &str, engine: EngineKind) -> String {
    match engine {
        EngineKind::MySql | EngineKind::ClickHouse => {
            format!("`{}`", ident.replace('`', "``"))
        }
        EngineKind::Sqlite
        | EngineKind::Postgres
        | EngineKind::DuckDb
        | EngineKind::Oracle
        | EngineKind::LibSql => quote_ident(ident),
    }
}

pub fn qualified_table(schema: &str, table: &str, engine: EngineKind) -> String {
    match engine {
        EngineKind::Sqlite | EngineKind::LibSql => quote_ident(table),
        EngineKind::DuckDb => {
            if schema.is_empty() || schema == "main" {
                quote_ident(table)
            } else {
                format!("{}.{}", quote_ident(schema), quote_ident(table))
            }
        }
        EngineKind::Postgres | EngineKind::Oracle => {
            if schema.is_empty() {
                quote_ident(table)
            } else {
                format!("{}.{}", quote_ident(schema), quote_ident(table))
            }
        }
        EngineKind::MySql | EngineKind::ClickHouse => {
            if schema.is_empty() {
                quote_ident_for(table, engine)
            } else {
                format!(
                    "{}.{}",
                    quote_ident_for(schema, engine),
                    quote_ident_for(table, engine)
                )
            }
        }
    }
}

pub fn sql_literal(value: &CellValue, engine: EngineKind) -> String {
    match value {
        CellValue::Null => "NULL".to_string(),
        CellValue::Bool(b) => match engine {
            EngineKind::Postgres
            | EngineKind::MySql
            | EngineKind::DuckDb
            | EngineKind::ClickHouse => {
                if *b {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
            EngineKind::Sqlite | EngineKind::Oracle | EngineKind::LibSql => {
                if *b {
                    "1".to_string()
                } else {
                    "0".to_string()
                }
            }
        },
        CellValue::Int(i) => i.to_string(),
        CellValue::Float(f) => {
            if f.is_finite() {
                format!("{f}")
            } else {
                "NULL".to_string()
            }
        }
        CellValue::Decimal(s) => s.to_string(),
        CellValue::Text(s) | CellValue::Json(s) | CellValue::Timestamp(s) | CellValue::Uuid(s) => {
            format!("'{}'", s.replace('\'', "''"))
        }
        CellValue::Bytes(bytes) => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            match engine {
                EngineKind::Sqlite | EngineKind::MySql | EngineKind::LibSql => format!("X'{hex}'"),
                EngineKind::Postgres | EngineKind::DuckDb => format!("'\\x{hex}'::bytea"),
                EngineKind::ClickHouse => format!("unhex('{hex}')"),
                EngineKind::Oracle => format!("HEXTORAW('{hex}')"),
            }
        }
    }
}

/// Convert user-entered text into a typed `CellValue`, matching the original column's flavor when possible.
pub fn parse_cell_input(raw: &str, original: &CellValue) -> CellValue {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("NULL") {
        return CellValue::Null;
    }
    match original {
        CellValue::Int(_) => trimmed
            .parse::<i64>()
            .map(CellValue::Int)
            .unwrap_or_else(|_| CellValue::Text(Arc::from(raw))),
        CellValue::Float(_) => trimmed
            .parse::<f64>()
            .map(CellValue::Float)
            .unwrap_or_else(|_| CellValue::Text(Arc::from(raw))),
        CellValue::Bool(_) => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "t" | "1" => CellValue::Bool(true),
            "false" | "f" | "0" => CellValue::Bool(false),
            _ => CellValue::Text(Arc::from(raw)),
        },
        CellValue::Json(_) => CellValue::Json(Arc::from(raw)),
        CellValue::Timestamp(_) => CellValue::Timestamp(Arc::from(raw)),
        CellValue::Uuid(_) => CellValue::Uuid(Arc::from(raw)),
        CellValue::Decimal(_) => CellValue::Decimal(Arc::from(trimmed)),
        CellValue::Null | CellValue::Text(_) | CellValue::Bytes(_) => {
            CellValue::Text(Arc::from(raw))
        }
    }
}

/// Build a paginated table-viewer query with optional `WHERE` and `ORDER BY` clauses.
pub fn build_table_query(
    schema: &str,
    table: &str,
    engine: EngineKind,
    where_clause: Option<&str>,
    order_by: Option<&str>,
    limit: usize,
    offset: usize,
) -> String {
    let qname = qualified_table(schema, table, engine);
    let mut sql = format!("SELECT * FROM {qname}");

    if let Some(w) = where_clause.map(str::trim).filter(|s| !s.is_empty()) {
        sql.push_str(" WHERE ");
        sql.push_str(w);
    }
    if let Some(o) = order_by.map(str::trim).filter(|s| !s.is_empty()) {
        sql.push_str(" ORDER BY ");
        sql.push_str(o);
    }
    if engine == EngineKind::Oracle {
        if offset > 0 {
            sql.push_str(&format!(
                " OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"
            ));
        } else {
            sql.push_str(&format!(" FETCH FIRST {limit} ROWS ONLY"));
        }
    } else {
        sql.push_str(&format!(" LIMIT {limit}"));
        if offset > 0 {
            sql.push_str(&format!(" OFFSET {offset}"));
        }
    }
    sql.push(';');
    sql
}

#[derive(Debug, Clone)]
pub struct CellEdit {
    pub row_ix: usize,
    pub col_ix: usize,
    pub column: String,
    pub old_value: CellValue,
    pub new_value: CellValue,
    pub pk_values: Vec<(String, CellValue)>,
}

#[derive(Debug, Clone)]
pub struct DeletedRow {
    pub row_ix: usize,
    pub pk_values: Vec<(String, CellValue)>,
}

#[derive(Debug, Clone)]
pub struct InsertedRow {
    pub values: Vec<(String, CellValue)>,
}

/// Tracks pending cell updates, row deletions, and row insertions for an editable table tab.
#[derive(Debug, Clone, Default)]
pub struct ChangeSet {
    pub schema: String,
    pub table: String,
    pub cell_edits: BTreeMap<(usize, usize), CellEdit>,
    pub deleted_rows: BTreeMap<usize, DeletedRow>,
    pub inserted_rows: Vec<InsertedRow>,
}

impl ChangeSet {
    pub fn new(schema: impl Into<String>, table: impl Into<String>) -> Self {
        Self {
            schema: schema.into(),
            table: table.into(),
            cell_edits: BTreeMap::new(),
            deleted_rows: BTreeMap::new(),
            inserted_rows: Vec::new(),
        }
    }

    pub fn set_cell_edit(&mut self, edit: CellEdit) {
        let key = (edit.row_ix, edit.col_ix);
        if edit.new_value == edit.old_value {
            self.cell_edits.remove(&key);
        } else {
            self.cell_edits.insert(key, edit);
        }
    }

    pub fn revert_cell(&mut self, row_ix: usize, col_ix: usize) -> bool {
        self.cell_edits.remove(&(row_ix, col_ix)).is_some()
    }

    pub fn toggle_delete_row(
        &mut self,
        row_ix: usize,
        pk_values: Vec<(String, CellValue)>,
    ) -> bool {
        if self.deleted_rows.remove(&row_ix).is_some() {
            false
        } else {
            self.deleted_rows
                .insert(row_ix, DeletedRow { row_ix, pk_values });
            true
        }
    }

    pub fn add_insert_row(&mut self, values: Vec<(String, CellValue)>) {
        self.inserted_rows.push(InsertedRow { values });
    }

    pub fn clear(&mut self) {
        self.cell_edits.clear();
        self.deleted_rows.clear();
        self.inserted_rows.clear();
    }

    pub fn pending_count(&self) -> usize {
        self.cell_edits.len() + self.deleted_rows.len() + self.inserted_rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending_count() == 0
    }

    pub fn dirty_cells_map(&self) -> HashMap<(usize, usize), CellValue> {
        self.cell_edits
            .iter()
            .map(|(&k, edit)| (k, edit.new_value.clone()))
            .collect()
    }

    pub fn deleted_rows_set(&self) -> HashSet<usize> {
        self.deleted_rows.keys().copied().collect()
    }

    /// Generate transactional SQL statements (grouped by row for UPDATEs).
    pub fn generate_sql(&self, engine: EngineKind) -> Vec<String> {
        let qtable = qualified_table(&self.schema, &self.table, engine);
        let mut stmts = Vec::new();

        // 1. Group cell updates by row (skipping rows also marked for deletion)
        let mut updates_by_row: BTreeMap<usize, Vec<&CellEdit>> = BTreeMap::new();
        for edit in self.cell_edits.values() {
            if !self.deleted_rows.contains_key(&edit.row_ix) {
                updates_by_row.entry(edit.row_ix).or_default().push(edit);
            }
        }

        for edits in updates_by_row.values() {
            let Some(first) = edits.first() else {
                continue;
            };
            let set_clauses: Vec<String> = edits
                .iter()
                .map(|e| {
                    format!(
                        "{} = {}",
                        quote_ident_for(&e.column, engine),
                        sql_literal(&e.new_value, engine)
                    )
                })
                .collect();
            let where_clause = format_pk_where(&first.pk_values, engine);
            stmts.push(format!(
                "UPDATE {qtable} SET {} WHERE {where_clause};",
                set_clauses.join(", ")
            ));
        }

        // 2. Row deletions
        for del in self.deleted_rows.values() {
            let where_clause = format_pk_where(&del.pk_values, engine);
            stmts.push(format!("DELETE FROM {qtable} WHERE {where_clause};"));
        }

        // 3. Row insertions
        for ins in &self.inserted_rows {
            if ins.values.is_empty() {
                continue;
            }
            let cols: Vec<String> = ins
                .values
                .iter()
                .map(|(c, _)| quote_ident_for(c, engine))
                .collect();
            let vals: Vec<String> = ins
                .values
                .iter()
                .map(|(_, v)| sql_literal(v, engine))
                .collect();
            stmts.push(format!(
                "INSERT INTO {qtable} ({}) VALUES ({});",
                cols.join(", "),
                vals.join(", ")
            ));
        }

        stmts
    }

    pub fn preview_script(&self, engine: EngineKind) -> String {
        let stmts = self.generate_sql(engine);
        if stmts.is_empty() {
            return "-- No pending changes".to_string();
        }
        let mut out = String::from("BEGIN;\n\n");
        for s in stmts {
            out.push_str(&s);
            out.push('\n');
        }
        out.push_str("\nCOMMIT;");
        out
    }
}

fn format_pk_where(pk_values: &[(String, CellValue)], engine: EngineKind) -> String {
    pk_values
        .iter()
        .map(|(col, val)| match val {
            CellValue::Null => format!("{} IS NULL", quote_ident_for(col, engine)),
            _ => format!(
                "{} = {}",
                quote_ident_for(col, engine),
                sql_literal(val, engine)
            ),
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_grouped_updates_deletes_and_inserts() {
        let mut cs = ChangeSet::new("public", "users");
        let pk = vec![("id".to_string(), CellValue::Int(42))];
        cs.set_cell_edit(CellEdit {
            row_ix: 0,
            col_ix: 1,
            column: "full_name".to_string(),
            old_value: CellValue::Text(Arc::from("Alice")),
            new_value: CellValue::Text(Arc::from("Alice O'Brien")),
            pk_values: pk.clone(),
        });
        cs.set_cell_edit(CellEdit {
            row_ix: 0,
            col_ix: 2,
            column: "active".to_string(),
            old_value: CellValue::Bool(true),
            new_value: CellValue::Bool(false),
            pk_values: pk,
        });
        cs.toggle_delete_row(1, vec![("id".to_string(), CellValue::Int(99))]);
        cs.add_insert_row(vec![
            (
                "email".to_string(),
                CellValue::Text(Arc::from("new@acme.dev")),
            ),
            ("role".to_string(), CellValue::Text(Arc::from("engineer"))),
        ]);

        let sql = cs.generate_sql(EngineKind::Postgres);
        assert_eq!(sql.len(), 3);
        assert_eq!(
            sql[0],
            "UPDATE \"public\".\"users\" SET \"full_name\" = 'Alice O''Brien', \"active\" = FALSE WHERE \"id\" = 42;"
        );
        assert_eq!(
            sql[1],
            "DELETE FROM \"public\".\"users\" WHERE \"id\" = 99;"
        );
        assert_eq!(
            sql[2],
            "INSERT INTO \"public\".\"users\" (\"email\", \"role\") VALUES ('new@acme.dev', 'engineer');"
        );
    }

    #[test]
    fn builds_paginated_filtered_table_query() {
        let q = build_table_query(
            "public",
            "projects",
            EngineKind::Postgres,
            Some("status = 'active'"),
            Some("p99_latency_ms ASC"),
            50,
            100,
        );
        assert_eq!(
            q,
            "SELECT * FROM \"public\".\"projects\" WHERE status = 'active' ORDER BY p99_latency_ms ASC LIMIT 50 OFFSET 100;"
        );
    }
}

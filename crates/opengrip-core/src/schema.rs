use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TableKind {
    Table,
    View,
    MaterializedView,
}

impl TableKind {
    pub fn badge(&self) -> &'static str {
        match self {
            Self::Table => "TBL",
            Self::View => "VIEW",
            Self::MaterializedView => "MVIEW",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub is_primary_key: bool,
    pub default_value: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignKeyInfo {
    pub column: String,
    pub target_schema: String,
    pub target_table: String,
    pub target_column: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexInfo {
    pub name: String,
    pub columns: Vec<String>,
    pub is_unique: bool,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerInfo {
    pub name: String,
    pub timing: String,
    pub event: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineInfo {
    pub name: String,
    /// `"FUNCTION"` or `"PROCEDURE"`
    pub kind: String,
    pub return_type: Option<String>,
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceInfo {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableInfo {
    pub schema: String,
    pub name: String,
    pub kind: TableKind,
    pub columns: Vec<ColumnInfo>,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKeyInfo>,
    #[serde(default)]
    pub indexes: Vec<IndexInfo>,
    #[serde(default)]
    pub triggers: Vec<TriggerInfo>,
    pub row_estimate: Option<i64>,
    #[serde(default)]
    pub comment: Option<String>,
}

impl TableInfo {
    pub fn qualified_name(&self) -> String {
        if self.schema.is_empty() || self.schema == "main" {
            self.name.clone()
        } else {
            format!("{}.{}", self.schema, self.name)
        }
    }

    pub fn foreign_key_for_column(&self, column: &str) -> Option<&ForeignKeyInfo> {
        self.foreign_keys
            .iter()
            .find(|fk| fk.column.eq_ignore_ascii_case(column))
    }

    /// Indexes (excluding the primary-key index) that include `column`.
    pub fn indexes_for_column(&self, column: &str) -> Vec<&IndexInfo> {
        self.indexes
            .iter()
            .filter(|ix| {
                !ix.is_primary && ix.columns.iter().any(|c| c.eq_ignore_ascii_case(column))
            })
            .collect()
    }

    pub fn column(&self, name: &str) -> Option<&ColumnInfo> {
        self.columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// A list that clones by sharing its storage.
///
/// Schema metadata is held by the explorer, the per-connection cache and autocomplete, and is
/// copied when schemas are filtered or reordered. Sharing keeps one copy of the tables, columns
/// and routines in memory however many of those there are.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SharedList<T>(Arc<Vec<T>>);

impl<T> Clone for SharedList<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for SharedList<T> {
    fn default() -> Self {
        Self(Arc::new(Vec::new()))
    }
}

impl<T> std::ops::Deref for SharedList<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> From<Vec<T>> for SharedList<T> {
    fn from(items: Vec<T>) -> Self {
        Self(Arc::new(items))
    }
}

impl<T> FromIterator<T> for SharedList<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Vec::from_iter(items).into()
    }
}

impl<'a, T> IntoIterator for &'a SharedList<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaInfo {
    pub name: String,
    pub tables: SharedList<TableInfo>,
    #[serde(default)]
    pub routines: SharedList<RoutineInfo>,
    #[serde(default)]
    pub sequences: SharedList<SequenceInfo>,
}

/// Active database server session / process entry for the live Session Monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub pid: String,
    pub user: String,
    pub database: String,
    pub state: String,
    pub duration: String,
    pub query: String,
}

/// Server lock / blocking-chain entry for the Blocking Locks Monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockInfo {
    pub pid: String,
    pub blocked_by_pid: Option<String>,
    pub relation: String,
    pub mode: String,
    pub granted: bool,
    pub query: String,
}

/// Database user / role & privilege summary for the Role Manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleInfo {
    pub name: String,
    pub is_superuser: bool,
    pub can_login: bool,
    pub member_of: Vec<String>,
}

/// Incoming (reverse) foreign key pointing at a parent table/column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReverseForeignKeyRef {
    pub source_schema: String,
    pub source_table: String,
    pub source_column: String,
    pub target_column: String,
}

/// Find a table across schemas by optional schema name and table name (case-insensitive).
pub fn find_table_in_schemas<'a>(
    schemas: &'a [SchemaInfo],
    schema_name: &str,
    table_name: &str,
) -> Option<&'a TableInfo> {
    if !schema_name.is_empty() {
        if let Some(tbl) = schemas
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case(schema_name))
            .flat_map(|s| s.tables.iter())
            .find(|t| t.name.eq_ignore_ascii_case(table_name))
        {
            return Some(tbl);
        }
    }
    schemas
        .iter()
        .flat_map(|s| s.tables.iter())
        .find(|t| t.name.eq_ignore_ascii_case(table_name))
}

/// Find all foreign keys across `schemas` that reference `(target_schema, target_table, target_column)`.
pub fn find_referencing_foreign_keys(
    schemas: &[SchemaInfo],
    target_schema: &str,
    target_table: &str,
    target_column: &str,
) -> Vec<ReverseForeignKeyRef> {
    let mut out = Vec::new();
    for s in schemas {
        for tbl in &s.tables {
            for fk in &tbl.foreign_keys {
                let table_matches = fk.target_table.eq_ignore_ascii_case(target_table);
                let col_matches = fk.target_column.eq_ignore_ascii_case(target_column);
                let schema_matches = fk.target_schema.is_empty()
                    || target_schema.is_empty()
                    || fk.target_schema.eq_ignore_ascii_case(target_schema);
                if table_matches && col_matches && schema_matches {
                    out.push(ReverseForeignKeyRef {
                        source_schema: tbl.schema.clone(),
                        source_table: tbl.name.clone(),
                        source_column: fk.column.clone(),
                        target_column: fk.target_column.clone(),
                    });
                }
            }
        }
    }
    out
}

/// Category of an entry in the wire-level SQL Audit / Execution Log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SqlAuditCategory {
    UserQuery,
    Ddl,
    Commit,
    FkNavigation,
    Import,
    Introspection,
    ServerLog,
    Connection,
}

impl SqlAuditCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::UserQuery => "QUERY",
            Self::Ddl => "DDL",
            Self::Commit => "COMMIT",
            Self::FkNavigation => "FK JUMP",
            Self::Import => "IMPORT",
            Self::Introspection => "META",
            Self::ServerLog => "LOG",
            Self::Connection => "CONN",
        }
    }
}

/// Wire-level SQL Audit / Execution Log entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlAuditEntry {
    pub id: u64,
    pub timestamp: String,
    pub connection_name: String,
    pub category: SqlAuditCategory,
    pub sql: String,
    pub elapsed_ms: u64,
    pub row_count: Option<usize>,
    pub error: Option<String>,
}

#[cfg(test)]
mod shared_list_tests {
    use super::*;

    #[test]
    fn cloned_schemas_share_their_tables() {
        let schema = SchemaInfo {
            name: "public".into(),
            tables: vec![].into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        };
        let copy = schema.clone();
        assert!(Arc::ptr_eq(&schema.tables.0, &copy.tables.0));
        assert!(Arc::ptr_eq(&schema.routines.0, &copy.routines.0));
        assert!(Arc::ptr_eq(&schema.sequences.0, &copy.sequences.0));
    }

    /// The on-disk metadata cache stores plain JSON arrays.
    #[test]
    fn serializes_as_a_plain_array() {
        let json = r#"{"name":"s","tables":[]}"#;
        let schema: SchemaInfo = serde_json::from_str(json).unwrap();
        assert_eq!(
            serde_json::to_string(&schema).unwrap(),
            r#"{"name":"s","tables":[],"routines":[],"sequences":[]}"#
        );
    }
}

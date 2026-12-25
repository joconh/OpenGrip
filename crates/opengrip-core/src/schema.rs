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
    #[serde(default)]
    pub enum_values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckConstraint {
    pub name: String,
    pub expression: String,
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
    #[serde(default)]
    pub check_constraints: Vec<CheckConstraint>,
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
    if !schema_name.is_empty()
        && let Some(tbl) = schemas
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case(schema_name))
            .flat_map(|s| s.tables.iter())
            .find(|t| t.name.eq_ignore_ascii_case(table_name))
    {
        return Some(tbl);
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

    #[test]
    fn shared_list_default_from_iterator_and_into_iterator() {
        let empty: SharedList<i32> = SharedList::default();
        assert!(empty.is_empty());

        let list: SharedList<i32> = [10, 20, 30].into_iter().collect();
        assert_eq!(list.len(), 3);
        assert_eq!(list[1], 20);

        let collected: Vec<i32> = (&list).into_iter().copied().collect();
        assert_eq!(collected, vec![10, 20, 30]);
    }

    #[test]
    fn table_kind_badges_and_sql_audit_category_labels() {
        assert_eq!(TableKind::Table.badge(), "TBL");
        assert_eq!(TableKind::View.badge(), "VIEW");
        assert_eq!(TableKind::MaterializedView.badge(), "MVIEW");

        assert_eq!(SqlAuditCategory::UserQuery.label(), "QUERY");
        assert_eq!(SqlAuditCategory::Ddl.label(), "DDL");
        assert_eq!(SqlAuditCategory::Commit.label(), "COMMIT");
        assert_eq!(SqlAuditCategory::FkNavigation.label(), "FK JUMP");
        assert_eq!(SqlAuditCategory::Import.label(), "IMPORT");
        assert_eq!(SqlAuditCategory::Introspection.label(), "META");
        assert_eq!(SqlAuditCategory::ServerLog.label(), "LOG");
        assert_eq!(SqlAuditCategory::Connection.label(), "CONN");
    }

    fn sample_table(schema: &str, name: &str) -> TableInfo {
        TableInfo {
            schema: schema.to_string(),
            name: name.to_string(),
            kind: TableKind::Table,
            columns: vec![
                ColumnInfo {
                    name: "id".to_string(),
                    data_type: "int8".to_string(),
                    nullable: false,
                    is_primary_key: true,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "org_id".to_string(),
                    data_type: "int8".to_string(),
                    nullable: false,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "email".to_string(),
                    data_type: "text".to_string(),
                    nullable: true,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
            ],
            foreign_keys: vec![ForeignKeyInfo {
                column: "org_id".to_string(),
                target_schema: "public".to_string(),
                target_table: "orgs".to_string(),
                target_column: "id".to_string(),
            }],
            indexes: vec![
                IndexInfo {
                    name: "users_pkey".to_string(),
                    columns: vec!["id".to_string()],
                    is_unique: true,
                    is_primary: true,
                },
                IndexInfo {
                    name: "idx_users_org_email".to_string(),
                    columns: vec!["org_id".to_string(), "email".to_string()],
                    is_unique: true,
                    is_primary: false,
                },
                IndexInfo {
                    name: "idx_users_org".to_string(),
                    columns: vec!["org_id".to_string()],
                    is_unique: false,
                    is_primary: false,
                },
            ],
            triggers: Vec::new(),
            row_estimate: Some(100),
            comment: None,
            check_constraints: Vec::new(),
        }
    }

    #[test]
    fn table_info_helpers_handle_schemas_case_insensitivity_and_indexes() {
        let t_empty = sample_table("", "users");
        assert_eq!(t_empty.qualified_name(), "users");

        let t_main = sample_table("main", "users");
        assert_eq!(t_main.qualified_name(), "users");

        let t_pub = sample_table("public", "users");
        assert_eq!(t_pub.qualified_name(), "public.users");

        // foreign_key_for_column (case-insensitive)
        let fk = t_pub.foreign_key_for_column("ORG_ID").unwrap();
        assert_eq!(fk.target_table, "orgs");
        assert!(t_pub.foreign_key_for_column("email").is_none());

        // indexes_for_column excludes primary key and finds composite + single indexes
        assert!(t_pub.indexes_for_column("ID").is_empty());
        let org_ixs = t_pub.indexes_for_column("ORG_ID");
        assert_eq!(org_ixs.len(), 2);
        assert_eq!(org_ixs[0].name, "idx_users_org_email");
        assert_eq!(org_ixs[1].name, "idx_users_org");
        let email_ixs = t_pub.indexes_for_column("EMAIL");
        assert_eq!(email_ixs.len(), 1);
        assert_eq!(email_ixs[0].name, "idx_users_org_email");

        // column lookup (case-insensitive)
        assert_eq!(t_pub.column("EMAIL").unwrap().data_type, "text");
        assert!(t_pub.column("missing").is_none());
    }

    #[test]
    fn find_table_in_schemas_disambiguates_and_falls_back() {
        let schemas = vec![
            SchemaInfo {
                name: "public".into(),
                tables: vec![
                    sample_table("public", "users"),
                    sample_table("public", "orgs"),
                ]
                .into(),
                routines: SharedList::default(),
                sequences: SharedList::default(),
            },
            SchemaInfo {
                name: "billing".into(),
                tables: vec![
                    sample_table("billing", "users"),
                    sample_table("billing", "invoices"),
                ]
                .into(),
                routines: SharedList::default(),
                sequences: SharedList::default(),
            },
        ];

        // Exact schema disambiguation (case-insensitive)
        let billing_users = find_table_in_schemas(&schemas, "BILLING", "USERS").unwrap();
        assert_eq!(billing_users.schema, "billing");

        let public_users = find_table_in_schemas(&schemas, "public", "users").unwrap();
        assert_eq!(public_users.schema, "public");

        // Fallback when schema name is empty or does not match
        let inv_empty_schema = find_table_in_schemas(&schemas, "", "invoices").unwrap();
        assert_eq!(inv_empty_schema.schema, "billing");

        let inv_wrong_schema = find_table_in_schemas(&schemas, "nonexistent", "INVOICES").unwrap();
        assert_eq!(inv_wrong_schema.schema, "billing");

        // Missing table returns None
        assert!(find_table_in_schemas(&schemas, "public", "does_not_exist").is_none());
    }

    #[test]
    fn find_referencing_foreign_keys_handles_cross_schema_wildcards_and_self_refs() {
        let mut employees = sample_table("hr", "employees");
        employees.foreign_keys = vec![
            // Self-referencing FK
            ForeignKeyInfo {
                column: "manager_id".into(),
                target_schema: "HR".into(),
                target_table: "EMPLOYEES".into(),
                target_column: "ID".into(),
            },
            // Cross-schema FK
            ForeignKeyInfo {
                column: "org_id".into(),
                target_schema: "public".into(),
                target_table: "orgs".into(),
                target_column: "id".into(),
            },
        ];

        let mut audit = sample_table("audit", "events");
        audit.foreign_keys = vec![
            // Empty target_schema wildcard
            ForeignKeyInfo {
                column: "org_id".into(),
                target_schema: String::new(),
                target_table: "orgs".into(),
                target_column: "id".into(),
            },
            // Different schema same table name (should not match "public")
            ForeignKeyInfo {
                column: "other_org_id".into(),
                target_schema: "archive".into(),
                target_table: "orgs".into(),
                target_column: "id".into(),
            },
        ];

        let schemas = vec![
            SchemaInfo {
                name: "hr".into(),
                tables: vec![employees].into(),
                routines: SharedList::default(),
                sequences: SharedList::default(),
            },
            SchemaInfo {
                name: "audit".into(),
                tables: vec![audit].into(),
                routines: SharedList::default(),
                sequences: SharedList::default(),
            },
        ];

        // Cross-schema + empty fk.target_schema wildcard; excludes "archive"
        let refs_public = find_referencing_foreign_keys(&schemas, "PUBLIC", "ORGS", "ID");
        assert_eq!(refs_public.len(), 2);
        assert_eq!(
            refs_public[0],
            ReverseForeignKeyRef {
                source_schema: "hr".into(),
                source_table: "employees".into(),
                source_column: "org_id".into(),
                target_column: "id".into(),
            }
        );
        assert_eq!(
            refs_public[1],
            ReverseForeignKeyRef {
                source_schema: "audit".into(),
                source_table: "events".into(),
                source_column: "org_id".into(),
                target_column: "id".into(),
            }
        );

        // Empty target_schema query parameter matches all schemas (public, empty, archive)
        let refs_any_schema = find_referencing_foreign_keys(&schemas, "", "orgs", "id");
        assert_eq!(refs_any_schema.len(), 3);

        // Self-referencing FK (case-insensitive)
        let self_refs = find_referencing_foreign_keys(&schemas, "hr", "employees", "id");
        assert_eq!(self_refs.len(), 1);
        assert_eq!(self_refs[0].source_table, "employees");
        assert_eq!(self_refs[0].source_column, "manager_id");

        // Non-matching column
        assert!(find_referencing_foreign_keys(&schemas, "hr", "employees", "email").is_empty());
    }
}

use opengrip_core::{
    ColumnInfo, EngineKind, SchemaInfo, TableInfo, TableKind, limited_select, qualified_table,
    quote_ident_for,
};
use std::collections::BTreeMap;

/// Generate clean `CREATE TABLE` / `CREATE VIEW` DDL from introspected `TableInfo`.
pub fn generate_table_ddl(table: &TableInfo, engine: EngineKind) -> String {
    let qtable = qualified_table(&table.schema, &table.name, engine);

    if table.kind != TableKind::Table {
        let cols: Vec<String> = table
            .columns
            .iter()
            .map(|c| format!("    -- {} {}", c.name, c.data_type))
            .collect();
        return format!(
            "-- {} {}\n-- Columns:\n{}\n{}",
            table.kind.badge(),
            table.qualified_name(),
            cols.join("\n"),
            limited_select("*", &qtable, 100, engine)
        );
    }

    let mut lines: Vec<String> = Vec::new();
    let pk_cols: Vec<&ColumnInfo> = table.columns.iter().filter(|c| c.is_primary_key).collect();

    for col in &table.columns {
        let mut def = format!(
            "    {} {}",
            quote_ident_for(&col.name, engine),
            col.data_type
        );
        if !col.nullable {
            def.push_str(" NOT NULL");
        }
        if let Some(default_val) = &col.default_value {
            def.push_str(&format!(" DEFAULT {default_val}"));
        }
        if pk_cols.len() == 1 && col.is_primary_key {
            def.push_str(" PRIMARY KEY");
        }
        lines.push(def);
    }

    if pk_cols.len() > 1 {
        let pk_list: Vec<String> = pk_cols
            .iter()
            .map(|c| quote_ident_for(&c.name, engine))
            .collect();
        lines.push(format!("    PRIMARY KEY ({})", pk_list.join(", ")));
    }

    for fk in &table.foreign_keys {
        let target_tbl = qualified_table(&fk.target_schema, &fk.target_table, engine);
        lines.push(format!(
            "    FOREIGN KEY ({}) REFERENCES {} ({})",
            quote_ident_for(&fk.column, engine),
            target_tbl,
            quote_ident_for(&fk.target_column, engine)
        ));
    }

    format!("CREATE TABLE {qtable} (\n{}\n);", lines.join(",\n"))
}

/// T-SQL writes `ADD name type`, without the `COLUMN` keyword.
fn add_column_keyword(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::MsSql => "ADD",
        _ => "ADD COLUMN",
    }
}

/// Generate a safe `ALTER TABLE ... ADD COLUMN ...` statement.
pub fn generate_add_column_sql(
    table: &TableInfo,
    col_name: &str,
    data_type: &str,
    nullable: bool,
    default_value: Option<&str>,
    engine: EngineKind,
) -> String {
    let qtable = qualified_table(&table.schema, &table.name, engine);
    let qcol = quote_ident_for(col_name, engine);
    let add = add_column_keyword(engine);
    let mut sql = format!("ALTER TABLE {qtable} {add} {qcol} {data_type}");
    if !nullable {
        sql.push_str(" NOT NULL");
    }
    if let Some(def) = default_value.map(str::trim).filter(|s| !s.is_empty()) {
        sql.push_str(&format!(" DEFAULT {def}"));
    }
    sql.push(';');
    sql
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffChange {
    CreateTable(String),
    DropTable(String),
    AddColumn {
        table: String,
        column: String,
        data_type: String,
    },
    DropColumn {
        table: String,
        column: String,
    },
    AlterColumnType {
        table: String,
        column: String,
        from_type: String,
        to_type: String,
    },
}

impl DiffChange {
    pub fn summary(&self) -> String {
        match self {
            Self::CreateTable(t) => format!("+ CREATE TABLE {t}"),
            Self::DropTable(t) => format!("- DROP TABLE {t} (commented for safety)"),
            Self::AddColumn {
                table,
                column,
                data_type,
            } => format!("+ ALTER TABLE {table} ADD COLUMN {column} {data_type}"),
            Self::DropColumn { table, column } => {
                format!("- ALTER TABLE {table} DROP COLUMN {column} (commented)")
            }
            Self::AlterColumnType {
                table,
                column,
                from_type,
                to_type,
            } => format!("~ ALTER TABLE {table}.{column}: {from_type} -> {to_type}"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SchemaDiff {
    pub changes: Vec<DiffChange>,
    pub migration_sql: String,
}

impl SchemaDiff {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Compare `desired` (source) schema against `current` (target) schema and generate a reviewable migration script.
pub fn diff_schemas(
    desired: &[SchemaInfo],
    current: &[SchemaInfo],
    engine: EngineKind,
) -> SchemaDiff {
    let desired_map: BTreeMap<String, &TableInfo> = desired
        .iter()
        .flat_map(|s| s.tables.iter())
        .filter(|t| t.kind == TableKind::Table)
        .map(|t| (t.name.to_lowercase(), t))
        .collect();

    let current_map: BTreeMap<String, &TableInfo> = current
        .iter()
        .flat_map(|s| s.tables.iter())
        .filter(|t| t.kind == TableKind::Table)
        .map(|t| (t.name.to_lowercase(), t))
        .collect();

    let mut changes = Vec::new();
    let mut sql_blocks = Vec::new();

    // 1. Tables in desired but missing from current -> CREATE TABLE
    for (key, tbl) in &desired_map {
        if !current_map.contains_key(key) {
            changes.push(DiffChange::CreateTable(tbl.qualified_name()));
            sql_blocks.push(generate_table_ddl(tbl, engine));
        }
    }

    // 2. Tables in both -> diff columns
    for (key, desired_tbl) in &desired_map {
        let Some(current_tbl) = current_map.get(key) else {
            continue;
        };
        let cur_cols: BTreeMap<String, &ColumnInfo> = current_tbl
            .columns
            .iter()
            .map(|c| (c.name.to_lowercase(), c))
            .collect();
        let des_cols: BTreeMap<String, &ColumnInfo> = desired_tbl
            .columns
            .iter()
            .map(|c| (c.name.to_lowercase(), c))
            .collect();

        for col in &desired_tbl.columns {
            match cur_cols.get(&col.name.to_lowercase()) {
                None => {
                    changes.push(DiffChange::AddColumn {
                        table: desired_tbl.qualified_name(),
                        column: col.name.clone(),
                        data_type: col.data_type.clone(),
                    });
                    sql_blocks.push(generate_add_column_sql(
                        current_tbl,
                        &col.name,
                        &col.data_type,
                        col.nullable,
                        col.default_value.as_deref(),
                        engine,
                    ));
                }
                Some(existing) => {
                    if !existing.data_type.eq_ignore_ascii_case(&col.data_type) {
                        changes.push(DiffChange::AlterColumnType {
                            table: desired_tbl.qualified_name(),
                            column: col.name.clone(),
                            from_type: existing.data_type.clone(),
                            to_type: col.data_type.clone(),
                        });
                        let qtable =
                            qualified_table(&current_tbl.schema, &current_tbl.name, engine);
                        let qcol = quote_ident_for(&col.name, engine);
                        let stmt = match engine {
                            EngineKind::Postgres => format!(
                                "ALTER TABLE {qtable} ALTER COLUMN {qcol} TYPE {};",
                                col.data_type
                            ),
                            EngineKind::MySql => format!(
                                "ALTER TABLE {qtable} MODIFY COLUMN {qcol} {};",
                                col.data_type
                            ),
                            EngineKind::MsSql => {
                                let nulls = if col.nullable { "NULL" } else { "NOT NULL" };
                                format!(
                                    "ALTER TABLE {qtable} ALTER COLUMN {qcol} {} {nulls};",
                                    col.data_type
                                )
                            }
                            _ => format!(
                                "-- Review column type change on {qtable}.{qcol}: {} -> {}",
                                existing.data_type, col.data_type
                            ),
                        };
                        sql_blocks.push(stmt);
                    }
                }
            }
        }

        for col in &current_tbl.columns {
            if !des_cols.contains_key(&col.name.to_lowercase()) {
                changes.push(DiffChange::DropColumn {
                    table: current_tbl.qualified_name(),
                    column: col.name.clone(),
                });
                let qtable = qualified_table(&current_tbl.schema, &current_tbl.name, engine);
                let qcol = quote_ident_for(&col.name, engine);
                sql_blocks.push(format!(
                    "-- Destructive: uncomment to drop column\n-- ALTER TABLE {qtable} DROP COLUMN {qcol};"
                ));
            }
        }
    }

    // 3. Tables in current but removed from desired -> commented DROP TABLE
    for (key, tbl) in &current_map {
        if !desired_map.contains_key(key) {
            changes.push(DiffChange::DropTable(tbl.qualified_name()));
            let qtable = qualified_table(&tbl.schema, &tbl.name, engine);
            sql_blocks.push(format!(
                "-- Destructive: uncomment to drop removed table\n-- DROP TABLE {qtable};"
            ));
        }
    }

    let migration_sql = if sql_blocks.is_empty() {
        "-- Schemas are identical — no migration needed.\n".to_string()
    } else {
        format!(
            "-- OpenGrip Schema Migration ({})\nBEGIN;\n\n{}\n\nCOMMIT;\n",
            engine.display_name(),
            sql_blocks.join("\n\n")
        )
    };

    SchemaDiff {
        changes,
        migration_sql,
    }
}

/// High-level table modification operation for the Visual `ALTER TABLE` Designer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlterTableOp {
    AddColumn {
        name: String,
        data_type: String,
        nullable: bool,
        default_value: Option<String>,
    },
    DropColumn {
        name: String,
    },
    RenameColumn {
        from: String,
        to: String,
    },
    AlterColumnType {
        name: String,
        new_type: String,
        nullable: bool,
    },
    SetColumnNullable {
        name: String,
        nullable: bool,
        data_type: String,
    },
    AddForeignKey {
        constraint_name: String,
        column: String,
        target_table: String,
        target_column: String,
    },
    AddUniqueConstraint {
        constraint_name: String,
        columns: Vec<String>,
    },
    AddCheckConstraint {
        constraint_name: String,
        expression: String,
    },
    AddIndex {
        index_name: String,
        columns: Vec<String>,
        unique: bool,
    },
    DropIndex {
        index_name: String,
    },
}

/// Generate dialect-accurate `ALTER TABLE` / `CREATE INDEX` / `DROP INDEX` statements.
pub fn generate_alter_table_sql(
    schema: &str,
    table: &str,
    ops: &[AlterTableOp],
    engine: EngineKind,
) -> Vec<String> {
    let qtable = qualified_table(schema, table, engine);
    let mut stmts = Vec::new();
    for op in ops {
        let sql = match op {
            AlterTableOp::AddColumn {
                name,
                data_type,
                nullable,
                default_value,
            } => {
                let qcol = quote_ident_for(name, engine);
                let mut s = match engine {
                    EngineKind::Oracle => format!("ALTER TABLE {qtable} ADD ({qcol} {data_type}"),
                    _ => format!(
                        "ALTER TABLE {qtable} {} {qcol} {data_type}",
                        add_column_keyword(engine)
                    ),
                };
                if !nullable {
                    s.push_str(" NOT NULL");
                }
                if let Some(def) = default_value
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    s.push_str(&format!(" DEFAULT {def}"));
                }
                if matches!(engine, EngineKind::Oracle) {
                    s.push(')');
                }
                s.push(';');
                s
            }
            AlterTableOp::DropColumn { name } => {
                let qcol = quote_ident_for(name, engine);
                format!("ALTER TABLE {qtable} DROP COLUMN {qcol};")
            }
            AlterTableOp::RenameColumn { from, to } => {
                let qfrom = quote_ident_for(from, engine);
                let qto = quote_ident_for(to, engine);
                if engine == EngineKind::MsSql {
                    let literal = |s: &str| s.replace('\'', "''");
                    format!(
                        "EXEC sp_rename N'{}.{}', N'{}', N'COLUMN';",
                        literal(&qtable),
                        literal(&qfrom),
                        literal(to)
                    )
                } else {
                    format!("ALTER TABLE {qtable} RENAME COLUMN {qfrom} TO {qto};")
                }
            }
            AlterTableOp::AlterColumnType {
                name,
                new_type,
                nullable,
            } => {
                let qcol = quote_ident_for(name, engine);
                let null_clause = if *nullable { "NULL" } else { "NOT NULL" };
                match engine {
                    EngineKind::MySql => {
                        format!(
                            "ALTER TABLE {qtable} MODIFY COLUMN {qcol} {new_type} {null_clause};"
                        )
                    }
                    EngineKind::Oracle => {
                        format!("ALTER TABLE {qtable} MODIFY ({qcol} {new_type} {null_clause});")
                    }
                    EngineKind::ClickHouse => {
                        format!("ALTER TABLE {qtable} MODIFY COLUMN {qcol} {new_type};")
                    }
                    EngineKind::Sqlite | EngineKind::LibSql => {
                        format!(
                            "-- SQLite/LibSQL requires table rebuild to change column type of {qcol} -> {new_type};"
                        )
                    }
                    EngineKind::MsSql => {
                        format!(
                            "ALTER TABLE {qtable} ALTER COLUMN {qcol} {new_type} {null_clause};"
                        )
                    }
                    _ => format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} TYPE {new_type};"),
                }
            }
            AlterTableOp::SetColumnNullable {
                name,
                nullable,
                data_type,
            } => {
                let qcol = quote_ident_for(name, engine);
                match engine {
                    EngineKind::MySql => {
                        let nc = if *nullable { "NULL" } else { "NOT NULL" };
                        format!("ALTER TABLE {qtable} MODIFY COLUMN {qcol} {data_type} {nc};")
                    }
                    EngineKind::Oracle => {
                        let nc = if *nullable { "NULL" } else { "NOT NULL" };
                        format!("ALTER TABLE {qtable} MODIFY ({qcol} {nc});")
                    }
                    EngineKind::MsSql => {
                        let nc = if *nullable { "NULL" } else { "NOT NULL" };
                        format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} {data_type} {nc};")
                    }
                    _ => {
                        let action = if *nullable {
                            "DROP NOT NULL"
                        } else {
                            "SET NOT NULL"
                        };
                        format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} {action};")
                    }
                }
            }
            AlterTableOp::AddForeignKey {
                constraint_name,
                column,
                target_table,
                target_column,
            } => {
                let qc = quote_ident_for(constraint_name, engine);
                let qcol = quote_ident_for(column, engine);
                let qtt = quote_ident_for(target_table, engine);
                let qtc = quote_ident_for(target_column, engine);
                format!(
                    "ALTER TABLE {qtable} ADD CONSTRAINT {qc} FOREIGN KEY ({qcol}) REFERENCES {qtt} ({qtc});"
                )
            }
            AlterTableOp::AddUniqueConstraint {
                constraint_name,
                columns,
            } => {
                let qc = quote_ident_for(constraint_name, engine);
                let cols: Vec<String> =
                    columns.iter().map(|c| quote_ident_for(c, engine)).collect();
                format!(
                    "ALTER TABLE {qtable} ADD CONSTRAINT {qc} UNIQUE ({});",
                    cols.join(", ")
                )
            }
            AlterTableOp::AddCheckConstraint {
                constraint_name,
                expression,
            } => {
                let qc = quote_ident_for(constraint_name, engine);
                format!("ALTER TABLE {qtable} ADD CONSTRAINT {qc} CHECK ({expression});")
            }
            AlterTableOp::AddIndex {
                index_name,
                columns,
                unique,
            } => {
                let qix = quote_ident_for(index_name, engine);
                let cols: Vec<String> =
                    columns.iter().map(|c| quote_ident_for(c, engine)).collect();
                let uniq = if *unique { "UNIQUE " } else { "" };
                format!(
                    "CREATE {uniq}INDEX {qix} ON {qtable} ({});",
                    cols.join(", ")
                )
            }
            AlterTableOp::DropIndex { index_name } => {
                let qix = quote_ident_for(index_name, engine);
                match engine {
                    EngineKind::MySql => format!("DROP INDEX {qix} ON {qtable};"),
                    EngineKind::MsSql => format!("DROP INDEX IF EXISTS {qix} ON {qtable};"),
                    _ => format!("DROP INDEX IF EXISTS {qix};"),
                }
            }
        };
        stmts.push(sql);
    }
    stmts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_col(name: &str, ty: &str, pk: bool) -> ColumnInfo {
        ColumnInfo {
            name: name.to_string(),
            data_type: ty.to_string(),
            nullable: !pk,
            is_primary_key: pk,
            default_value: None,
            comment: None,
        }
    }

    #[test]
    fn diffs_schemas_and_generates_safe_migration_sql() {
        let desired = vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![
                TableInfo {
                    schema: "public".to_string(),
                    name: "users".to_string(),
                    kind: TableKind::Table,
                    columns: vec![
                        mk_col("id", "BIGINT", true),
                        mk_col("email", "TEXT", false),
                        mk_col("avatar_url", "TEXT", false),
                    ],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                },
                TableInfo {
                    schema: "public".to_string(),
                    name: "audit_logs".to_string(),
                    kind: TableKind::Table,
                    columns: vec![mk_col("id", "BIGINT", true)],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                },
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let current = vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![TableInfo {
                schema: "public".to_string(),
                name: "users".to_string(),
                kind: TableKind::Table,
                columns: vec![
                    mk_col("id", "INTEGER", true),
                    mk_col("email", "TEXT", false),
                ],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: None,
                comment: None,
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let diff = diff_schemas(&desired, &current, EngineKind::Postgres);
        assert_eq!(diff.changes.len(), 3);
        assert!(
            diff.migration_sql
                .contains("CREATE TABLE \"public\".\"audit_logs\"")
        );
        assert!(
            diff.migration_sql
                .contains("ADD COLUMN \"avatar_url\" TEXT")
        );
        assert!(
            diff.migration_sql
                .contains("ALTER COLUMN \"id\" TYPE BIGINT")
        );
    }
}

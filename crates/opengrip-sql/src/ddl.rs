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
    CreateView(String),
    DropView(String),
    CreateIndex {
        table: String,
        index: String,
    },
    DropIndex {
        table: String,
        index: String,
    },
    CreateSequence(String),
    DropSequence(String),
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
    AlterColumnNullability {
        table: String,
        column: String,
        nullable: bool,
    },
    AlterColumnDefault {
        table: String,
        column: String,
        default_value: Option<String>,
    },
}

impl DiffChange {
    pub fn summary(&self) -> String {
        match self {
            Self::CreateTable(t) => format!("+ CREATE TABLE {t}"),
            Self::DropTable(t) => format!("- DROP TABLE {t} (commented for safety)"),
            Self::CreateView(v) => format!("+ CREATE VIEW {v}"),
            Self::DropView(v) => format!("- DROP VIEW {v} (commented)"),
            Self::CreateIndex { table, index } => format!("+ CREATE INDEX {index} ON {table}"),
            Self::DropIndex { table, index } => {
                format!("- DROP INDEX {index} ON {table} (commented)")
            }
            Self::CreateSequence(s) => format!("+ CREATE SEQUENCE {s}"),
            Self::DropSequence(s) => format!("- DROP SEQUENCE {s} (commented)"),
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
            Self::AlterColumnNullability {
                table,
                column,
                nullable,
            } => format!(
                "~ ALTER TABLE {table}.{column}: {}",
                if *nullable {
                    "DROP NOT NULL"
                } else {
                    "SET NOT NULL"
                }
            ),
            Self::AlterColumnDefault {
                table,
                column,
                default_value,
            } => format!(
                "~ ALTER TABLE {table}.{column}: DEFAULT {}",
                default_value.as_deref().unwrap_or("DROP")
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SchemaDiff {
    pub changes: Vec<DiffChange>,
    pub change_sqls: Vec<String>,
    pub engine: EngineKind,
    pub migration_sql: String,
}

impl Default for SchemaDiff {
    fn default() -> Self {
        Self {
            changes: Vec::new(),
            change_sqls: Vec::new(),
            engine: EngineKind::Postgres,
            migration_sql: String::new(),
        }
    }
}

impl SchemaDiff {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Render the migration SQL excluding any change indices present in `excluded`.
    pub fn render_migration_sql(&self, excluded: &std::collections::HashSet<usize>) -> String {
        let blocks: Vec<&str> = self
            .change_sqls
            .iter()
            .enumerate()
            .filter(|(i, _)| !excluded.contains(i))
            .map(|(_, sql)| sql.as_str())
            .collect();
        if blocks.is_empty() {
            return if self.change_sqls.is_empty() {
                "-- Schemas are identical — no migration needed.\n".to_string()
            } else {
                "-- All schema changes excluded.\n".to_string()
            };
        }
        let (begin_kw, commit_kw) = if self.engine == EngineKind::MsSql {
            ("BEGIN TRANSACTION;", "COMMIT TRANSACTION;")
        } else {
            ("BEGIN;", "COMMIT;")
        };
        format!(
            "-- OpenGrip Schema Migration ({})\n{begin_kw}\n\n{}\n\n{commit_kw}\n",
            self.engine.display_name(),
            blocks.join("\n\n")
        )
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
                    if existing.nullable != col.nullable {
                        changes.push(DiffChange::AlterColumnNullability {
                            table: desired_tbl.qualified_name(),
                            column: col.name.clone(),
                            nullable: col.nullable,
                        });
                        let qtable =
                            qualified_table(&current_tbl.schema, &current_tbl.name, engine);
                        let qcol = quote_ident_for(&col.name, engine);
                        let stmt = match engine {
                            EngineKind::Postgres => format!(
                                "ALTER TABLE {qtable} ALTER COLUMN {qcol} {};",
                                if col.nullable {
                                    "DROP NOT NULL"
                                } else {
                                    "SET NOT NULL"
                                }
                            ),
                            EngineKind::MySql => format!(
                                "ALTER TABLE {qtable} MODIFY COLUMN {qcol} {} {};",
                                col.data_type,
                                if col.nullable { "NULL" } else { "NOT NULL" }
                            ),
                            EngineKind::MsSql => format!(
                                "ALTER TABLE {qtable} ALTER COLUMN {qcol} {} {};",
                                col.data_type,
                                if col.nullable { "NULL" } else { "NOT NULL" }
                            ),
                            _ => format!(
                                "-- Review nullability change on {qtable}.{qcol}: nullable={}",
                                col.nullable
                            ),
                        };
                        sql_blocks.push(stmt);
                    }
                    let old_def = existing.default_value.as_deref().map(str::trim);
                    let new_def = col.default_value.as_deref().map(str::trim);
                    if old_def != new_def {
                        changes.push(DiffChange::AlterColumnDefault {
                            table: desired_tbl.qualified_name(),
                            column: col.name.clone(),
                            default_value: new_def.map(str::to_string),
                        });
                        let qtable =
                            qualified_table(&current_tbl.schema, &current_tbl.name, engine);
                        let qcol = quote_ident_for(&col.name, engine);
                        let stmt = match (engine, new_def) {
                            (EngineKind::Postgres, Some(d)) => {
                                format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} SET DEFAULT {d};")
                            }
                            (EngineKind::Postgres, None) => {
                                format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} DROP DEFAULT;")
                            }
                            (_, Some(d)) => {
                                format!("-- Review default change on {qtable}.{qcol}: DEFAULT {d}")
                            }
                            (_, None) => {
                                format!("-- Review default removal on {qtable}.{qcol}")
                            }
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

    // 4. Views & Materialized Views diff (keyed by qualified name)
    let desired_views: BTreeMap<String, &TableInfo> = desired
        .iter()
        .flat_map(|s| s.tables.iter())
        .filter(|t| t.kind != TableKind::Table)
        .map(|t| (t.qualified_name().to_lowercase(), t))
        .collect();
    let current_views: BTreeMap<String, &TableInfo> = current
        .iter()
        .flat_map(|s| s.tables.iter())
        .filter(|t| t.kind != TableKind::Table)
        .map(|t| (t.qualified_name().to_lowercase(), t))
        .collect();
    for (key, v) in &desired_views {
        if !current_views.contains_key(key) {
            changes.push(DiffChange::CreateView(v.qualified_name()));
            let qview = qualified_table(&v.schema, &v.name, engine);
            let kind_kw = if v.kind == TableKind::MaterializedView {
                "MATERIALIZED VIEW"
            } else {
                "VIEW"
            };
            sql_blocks.push(format!(
                "-- Review view definition\nCREATE {kind_kw} {qview} AS SELECT 1;"
            ));
        }
    }
    for (key, v) in &current_views {
        if !desired_views.contains_key(key) {
            changes.push(DiffChange::DropView(v.qualified_name()));
            let qview = qualified_table(&v.schema, &v.name, engine);
            sql_blocks.push(format!(
                "-- Destructive: uncomment to drop removed view\n-- DROP VIEW {qview};"
            ));
        }
    }

    // 5. Indexes diff on shared tables
    for (key, desired_tbl) in &desired_map {
        let Some(current_tbl) = current_map.get(key) else {
            continue;
        };
        let des_ix: BTreeMap<String, _> = desired_tbl
            .indexes
            .iter()
            .map(|ix| (ix.name.to_lowercase(), ix))
            .collect();
        let cur_ix: BTreeMap<String, _> = current_tbl
            .indexes
            .iter()
            .map(|ix| (ix.name.to_lowercase(), ix))
            .collect();
        let qtable = qualified_table(&current_tbl.schema, &current_tbl.name, engine);
        for (ix_key, ix) in &des_ix {
            if !cur_ix.contains_key(ix_key) {
                changes.push(DiffChange::CreateIndex {
                    table: desired_tbl.qualified_name(),
                    index: ix.name.clone(),
                });
                let uniq = if ix.is_unique { "UNIQUE " } else { "" };
                let cols: Vec<String> = ix
                    .columns
                    .iter()
                    .map(|c| quote_ident_for(c, engine))
                    .collect();
                let qix = quote_ident_for(&ix.name, engine);
                sql_blocks.push(format!(
                    "CREATE {uniq}INDEX {qix} ON {qtable} ({});",
                    cols.join(", ")
                ));
            }
        }
        for (ix_key, ix) in &cur_ix {
            if !des_ix.contains_key(ix_key) {
                changes.push(DiffChange::DropIndex {
                    table: current_tbl.qualified_name(),
                    index: ix.name.clone(),
                });
                let qix = quote_ident_for(&ix.name, engine);
                sql_blocks.push(format!(
                    "-- Destructive: uncomment to drop removed index\n-- DROP INDEX {qix};"
                ));
            }
        }
    }

    // 6. Sequences diff
    let desired_seqs: BTreeMap<String, (String, String)> = desired
        .iter()
        .flat_map(|s| {
            s.sequences.iter().map(move |seq| {
                let q = if s.name.is_empty() {
                    seq.name.clone()
                } else {
                    format!("{}.{}", s.name, seq.name)
                };
                (q.to_lowercase(), (s.name.clone(), seq.name.clone()))
            })
        })
        .collect();
    let current_seqs: BTreeMap<String, (String, String)> = current
        .iter()
        .flat_map(|s| {
            s.sequences.iter().map(move |seq| {
                let q = if s.name.is_empty() {
                    seq.name.clone()
                } else {
                    format!("{}.{}", s.name, seq.name)
                };
                (q.to_lowercase(), (s.name.clone(), seq.name.clone()))
            })
        })
        .collect();
    for (key, (sch, name)) in &desired_seqs {
        if !current_seqs.contains_key(key) {
            let label = if sch.is_empty() {
                name.clone()
            } else {
                format!("{sch}.{name}")
            };
            changes.push(DiffChange::CreateSequence(label));
            let qseq = qualified_table(sch, name, engine);
            sql_blocks.push(format!("CREATE SEQUENCE {qseq};"));
        }
    }
    for (key, (sch, name)) in &current_seqs {
        if !desired_seqs.contains_key(key) {
            let label = if sch.is_empty() {
                name.clone()
            } else {
                format!("{sch}.{name}")
            };
            changes.push(DiffChange::DropSequence(label));
            let qseq = qualified_table(sch, name, engine);
            sql_blocks.push(format!(
                "-- Destructive: uncomment to drop removed sequence\n-- DROP SEQUENCE {qseq};"
            ));
        }
    }

    let mut diff = SchemaDiff {
        changes,
        change_sqls: sql_blocks,
        engine,
        migration_sql: String::new(),
    };
    diff.migration_sql = diff.render_migration_sql(&std::collections::HashSet::new());
    diff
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
    SetColumnDefault {
        name: String,
        default_value: Option<String>,
    },
    RenameTable {
        new_name: String,
    },
    DropConstraint {
        constraint_name: String,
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
                    EngineKind::Sqlite | EngineKind::LibSql => {
                        let nc = if *nullable { "NULL" } else { "NOT NULL" };
                        format!(
                            "-- SQLite/LibSQL requires table rebuild to change nullability of {qcol} -> {nc};"
                        )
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
            AlterTableOp::SetColumnDefault {
                name,
                default_value,
            } => {
                let qcol = quote_ident_for(name, engine);
                let def = default_value
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty());
                match (engine, def) {
                    (EngineKind::MySql, Some(d)) => {
                        format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} SET DEFAULT {d};")
                    }
                    (EngineKind::MySql, None) => {
                        format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} DROP DEFAULT;")
                    }
                    (EngineKind::Oracle, Some(d)) => {
                        format!("ALTER TABLE {qtable} MODIFY ({qcol} DEFAULT {d});")
                    }
                    (EngineKind::Oracle, None) => {
                        format!("ALTER TABLE {qtable} MODIFY ({qcol} DEFAULT NULL);")
                    }
                    (EngineKind::Sqlite | EngineKind::LibSql, _) => {
                        format!(
                            "-- SQLite/LibSQL requires table rebuild to change default of {qcol};"
                        )
                    }
                    (EngineKind::MsSql, Some(d)) => {
                        format!("ALTER TABLE {qtable} ADD DEFAULT {d} FOR {qcol};")
                    }
                    (EngineKind::MsSql, None) => {
                        format!(
                            "-- Drop default constraint manually on {qtable}.{qcol} in SQL Server;"
                        )
                    }
                    (_, Some(d)) => {
                        format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} SET DEFAULT {d};")
                    }
                    (_, None) => {
                        format!("ALTER TABLE {qtable} ALTER COLUMN {qcol} DROP DEFAULT;")
                    }
                }
            }
            AlterTableOp::RenameTable { new_name } => {
                let qnew = quote_ident_for(new_name, engine);
                match engine {
                    EngineKind::MsSql => {
                        let literal = |s: &str| s.replace('\'', "''");
                        format!(
                            "EXEC sp_rename N'{}', N'{}';",
                            literal(&qtable),
                            literal(new_name)
                        )
                    }
                    _ => format!("ALTER TABLE {qtable} RENAME TO {qnew};"),
                }
            }
            AlterTableOp::DropConstraint { constraint_name } => {
                let qc = quote_ident_for(constraint_name, engine);
                match engine {
                    EngineKind::MySql => format!("ALTER TABLE {qtable} DROP CONSTRAINT {qc};"),
                    EngineKind::Sqlite | EngineKind::LibSql => {
                        format!("-- SQLite/LibSQL requires table rebuild to drop constraint {qc};")
                    }
                    _ => format!("ALTER TABLE {qtable} DROP CONSTRAINT IF EXISTS {qc};"),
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
                let qtt = if let Some((t_schema, t_name)) = target_table.split_once('.') {
                    qualified_table(t_schema.trim(), t_name.trim(), engine)
                } else {
                    quote_ident_for(target_table, engine)
                };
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

/// Generate a safe transactional table-rebuild script for SQLite / LibSQL when applying
/// column type, nullability, default, drop-column, or constraint changes.
pub fn generate_sqlite_table_rebuild_sql(
    existing: &TableInfo,
    ops: &[AlterTableOp],
    engine: EngineKind,
) -> Vec<String> {
    let mut columns = existing.columns.clone();
    let mut foreign_keys = existing.foreign_keys.clone();
    let mut indexes = existing.indexes.clone();
    let mut checks = existing.check_constraints.clone();
    let mut uniques: Vec<(String, Vec<String>)> = Vec::new();
    let mut col_mapping: Vec<(String, String)> = existing
        .columns
        .iter()
        .map(|c| (c.name.clone(), c.name.clone()))
        .collect();
    let mut final_table_name = existing.name.clone();

    for op in ops {
        match op {
            AlterTableOp::AddColumn {
                name,
                data_type,
                nullable,
                default_value,
            } => {
                columns.push(ColumnInfo {
                    name: name.clone(),
                    data_type: data_type.clone(),
                    nullable: *nullable,
                    is_primary_key: false,
                    default_value: default_value.clone(),
                    comment: None,
                    enum_values: Vec::new(),
                });
            }
            AlterTableOp::DropColumn { name } => {
                columns.retain(|c| !c.name.eq_ignore_ascii_case(name));
                col_mapping.retain(|(_, dst)| !dst.eq_ignore_ascii_case(name));
                foreign_keys.retain(|fk| !fk.column.eq_ignore_ascii_case(name));
                for idx in &mut indexes {
                    idx.columns.retain(|c| !c.eq_ignore_ascii_case(name));
                }
                indexes.retain(|idx| !idx.columns.is_empty());
            }
            AlterTableOp::RenameColumn { from, to } => {
                if let Some(c) = columns
                    .iter_mut()
                    .find(|c| c.name.eq_ignore_ascii_case(from))
                {
                    c.name = to.clone();
                }
                for (_, dst) in &mut col_mapping {
                    if dst.eq_ignore_ascii_case(from) {
                        *dst = to.clone();
                    }
                }
            }
            AlterTableOp::AlterColumnType {
                name,
                new_type,
                nullable,
            } => {
                if let Some(c) = columns
                    .iter_mut()
                    .find(|c| c.name.eq_ignore_ascii_case(name))
                {
                    c.data_type = new_type.clone();
                    c.nullable = *nullable;
                }
            }
            AlterTableOp::SetColumnNullable {
                name,
                nullable,
                data_type,
            } => {
                if let Some(c) = columns
                    .iter_mut()
                    .find(|c| c.name.eq_ignore_ascii_case(name))
                {
                    c.nullable = *nullable;
                    if !data_type.trim().is_empty() {
                        c.data_type = data_type.clone();
                    }
                }
            }
            AlterTableOp::SetColumnDefault {
                name,
                default_value,
            } => {
                if let Some(c) = columns
                    .iter_mut()
                    .find(|c| c.name.eq_ignore_ascii_case(name))
                {
                    c.default_value = default_value.clone();
                }
            }
            AlterTableOp::RenameTable { new_name } => {
                final_table_name = new_name.clone();
            }
            AlterTableOp::AddForeignKey {
                constraint_name: _,
                column,
                target_table,
                target_column,
            } => {
                let (t_schema, t_name) = target_table
                    .split_once('.')
                    .unwrap_or(("", target_table.as_str()));
                foreign_keys.push(opengrip_core::ForeignKeyInfo {
                    column: column.clone(),
                    target_schema: t_schema.to_string(),
                    target_table: t_name.to_string(),
                    target_column: target_column.clone(),
                });
            }
            AlterTableOp::AddUniqueConstraint {
                constraint_name,
                columns: ucols,
            } => {
                uniques.push((constraint_name.clone(), ucols.clone()));
            }
            AlterTableOp::AddCheckConstraint {
                constraint_name,
                expression,
            } => {
                checks.push(opengrip_core::CheckConstraint {
                    name: constraint_name.clone(),
                    expression: expression.clone(),
                });
            }
            AlterTableOp::DropConstraint { constraint_name } => {
                foreign_keys.retain(|fk| {
                    let fk_id = format!("fk_{}_{}", existing.name, fk.column);
                    !fk_id.eq_ignore_ascii_case(constraint_name)
                });
                checks.retain(|ck| !ck.name.eq_ignore_ascii_case(constraint_name));
                uniques.retain(|(n, _)| !n.eq_ignore_ascii_case(constraint_name));
            }
            AlterTableOp::AddIndex {
                index_name,
                columns: icols,
                unique,
            } => {
                indexes.push(opengrip_core::IndexInfo {
                    name: index_name.clone(),
                    columns: icols.clone(),
                    is_unique: *unique,
                    is_primary: false,
                });
            }
            AlterTableOp::DropIndex { index_name } => {
                indexes.retain(|ix| !ix.name.eq_ignore_ascii_case(index_name));
            }
        }
    }

    let tmp_name = format!("__og_rebuild_{}", existing.name);
    let qorig = qualified_table(&existing.schema, &existing.name, engine);
    let qtmp = qualified_table(&existing.schema, &tmp_name, engine);
    let qfinal = qualified_table(&existing.schema, &final_table_name, engine);
    let qfinal_unqual = quote_ident_for(&final_table_name, engine);

    let mut defs: Vec<String> = Vec::new();
    let pks: Vec<String> = columns
        .iter()
        .filter(|c| c.is_primary_key)
        .map(|c| quote_ident_for(&c.name, engine))
        .collect();
    for c in &columns {
        let mut line = format!("{} {}", quote_ident_for(&c.name, engine), c.data_type);
        if c.is_primary_key && pks.len() == 1 {
            line.push_str(" PRIMARY KEY");
        }
        if !c.nullable && !(c.is_primary_key && pks.len() == 1) {
            line.push_str(" NOT NULL");
        }
        if let Some(ref def) = c.default_value
            && !def.trim().is_empty()
        {
            line.push_str(&format!(" DEFAULT {}", def.trim()));
        }
        defs.push(line);
    }
    if pks.len() > 1 {
        defs.push(format!("PRIMARY KEY ({})", pks.join(", ")));
    }
    for (uname, ucols) in &uniques {
        let cols: Vec<String> = ucols.iter().map(|c| quote_ident_for(c, engine)).collect();
        defs.push(format!(
            "CONSTRAINT {} UNIQUE ({})",
            quote_ident_for(uname, engine),
            cols.join(", ")
        ));
    }
    for ck in &checks {
        defs.push(format!(
            "CONSTRAINT {} CHECK ({})",
            quote_ident_for(&ck.name, engine),
            ck.expression
        ));
    }
    for fk in &foreign_keys {
        let fk_name = format!("fk_{}_{}", existing.name, fk.column);
        defs.push(format!(
            "CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
            quote_ident_for(&fk_name, engine),
            quote_ident_for(&fk.column, engine),
            quote_ident_for(&fk.target_table, engine),
            quote_ident_for(&fk.target_column, engine)
        ));
    }

    let mut out = vec![
        "PRAGMA foreign_keys = OFF;".to_string(),
        "BEGIN TRANSACTION;".to_string(),
        format!("CREATE TABLE {qtmp} (\n    {}\n);", defs.join(",\n    ")),
    ];
    if !col_mapping.is_empty() {
        let src_cols: Vec<String> = col_mapping
            .iter()
            .map(|(s, _)| quote_ident_for(s, engine))
            .collect();
        let dst_cols: Vec<String> = col_mapping
            .iter()
            .map(|(_, d)| quote_ident_for(d, engine))
            .collect();
        out.push(format!(
            "INSERT INTO {qtmp} ({}) SELECT {} FROM {qorig};",
            dst_cols.join(", "),
            src_cols.join(", ")
        ));
    }
    out.push(format!("DROP TABLE {qorig};"));
    out.push(format!("ALTER TABLE {qtmp} RENAME TO {qfinal_unqual};"));
    for ix in indexes {
        if ix.is_primary {
            continue;
        }
        let uniq = if ix.is_unique { "UNIQUE " } else { "" };
        let cols: Vec<String> = ix
            .columns
            .iter()
            .map(|c| quote_ident_for(c, engine))
            .collect();
        out.push(format!(
            "CREATE {uniq}INDEX {} ON {qfinal} ({});",
            quote_ident_for(&ix.name, engine),
            cols.join(", ")
        ));
    }
    out.push("COMMIT;".to_string());
    out.push("PRAGMA foreign_keys = ON;".to_string());
    out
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
            enum_values: Vec::new(),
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
                    check_constraints: Vec::new(),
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
                    check_constraints: Vec::new(),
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
                check_constraints: Vec::new(),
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

    #[test]
    fn generates_table_ddl_with_composite_pk_fks_defaults_and_views() {
        use opengrip_core::ForeignKeyInfo;

        let tbl = TableInfo {
            schema: "public".to_string(),
            name: "memberships".to_string(),
            kind: TableKind::Table,
            columns: vec![
                ColumnInfo {
                    name: "org_id".into(),
                    data_type: "BIGINT".into(),
                    nullable: false,
                    is_primary_key: true,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "user_id".into(),
                    data_type: "BIGINT".into(),
                    nullable: false,
                    is_primary_key: true,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "role".into(),
                    data_type: "TEXT".into(),
                    nullable: false,
                    is_primary_key: false,
                    default_value: Some("'member'".into()),
                    comment: None,
                    enum_values: Vec::new(),
                },
            ],
            foreign_keys: vec![ForeignKeyInfo {
                column: "org_id".into(),
                target_schema: "public".into(),
                target_table: "organizations".into(),
                target_column: "id".into(),
            }],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };
        let ddl = generate_table_ddl(&tbl, EngineKind::Postgres);
        assert!(ddl.contains("PRIMARY KEY (\"org_id\", \"user_id\")"));
        assert!(ddl.contains("DEFAULT 'member'"));
        assert!(ddl.contains("NOT NULL"));
        assert!(
            ddl.contains(
                "FOREIGN KEY (\"org_id\") REFERENCES \"public\".\"organizations\" (\"id\")"
            )
        );

        let view = TableInfo {
            schema: "public".into(),
            name: "active_users".into(),
            kind: TableKind::View,
            columns: vec![mk_col("id", "BIGINT", false)],
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };
        let vddl = generate_table_ddl(&view, EngineKind::Postgres);
        assert!(vddl.contains("-- VIEW public.active_users"));
        assert!(vddl.contains("-- id BIGINT"));
        assert!(vddl.contains("LIMIT 100"));

        let mat_view = TableInfo {
            kind: TableKind::MaterializedView,
            ..view
        };
        let mvddl = generate_table_ddl(&mat_view, EngineKind::Oracle);
        assert!(mvddl.contains("-- MVIEW public.active_users"));
        assert!(mvddl.contains("FETCH FIRST 100 ROWS ONLY"));
    }

    #[test]
    fn generates_add_column_sql_across_dialects_and_whitespace_default() {
        let tbl = TableInfo {
            schema: "dbo".into(),
            name: "users".into(),
            kind: TableKind::Table,
            columns: vec![],
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };
        let mssql =
            generate_add_column_sql(&tbl, "active", "BIT", false, Some("1"), EngineKind::MsSql);
        assert_eq!(
            mssql,
            "ALTER TABLE [dbo].[users] ADD [active] BIT NOT NULL DEFAULT 1;"
        );

        let pg_ws_default =
            generate_add_column_sql(&tbl, "bio", "TEXT", true, Some("   "), EngineKind::Postgres);
        assert_eq!(
            pg_ws_default,
            "ALTER TABLE \"dbo\".\"users\" ADD COLUMN \"bio\" TEXT;"
        );
    }

    #[test]
    fn diff_schemas_handles_identical_drops_views_summaries_and_engine_alters() {
        let mk_tbl = |name: &str, kind: TableKind, cols: Vec<ColumnInfo>| TableInfo {
            schema: "app".into(),
            name: name.into(),
            kind,
            columns: cols,
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };

        let s1 = vec![SchemaInfo {
            name: "app".into(),
            tables: vec![
                mk_tbl("users", TableKind::Table, vec![mk_col("id", "INT", true)]),
                mk_tbl("v_only", TableKind::View, vec![mk_col("id", "INT", false)]),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        // Identical schemas yield empty diff
        let identical = diff_schemas(&s1, &s1, EngineKind::Postgres);
        assert!(identical.is_empty());
        assert!(identical.migration_sql.contains("identical"));

        // Extra view in desired emits CreateView
        let s1_with_view = vec![SchemaInfo {
            name: "app".into(),
            tables: vec![
                mk_tbl("users", TableKind::Table, vec![mk_col("id", "INT", true)]),
                mk_tbl("v_extra", TableKind::View, vec![mk_col("x", "TEXT", false)]),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let view_diff = diff_schemas(&s1_with_view, &s1, EngineKind::Postgres);
        assert!(
            view_diff
                .changes
                .iter()
                .any(|c| matches!(c, DiffChange::CreateView(v) if v == "app.v_extra"))
        );

        // DropTable, DropColumn, AlterColumnType across MySql, MsSql, Sqlite
        let desired = vec![SchemaInfo {
            name: "app".into(),
            tables: vec![mk_tbl(
                "users",
                TableKind::Table,
                vec![
                    mk_col("id", "BIGINT", true),
                    ColumnInfo {
                        name: "note".into(),
                        data_type: "VARCHAR(500)".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                ],
            )]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let current = vec![SchemaInfo {
            name: "app".into(),
            tables: vec![
                mk_tbl(
                    "users",
                    TableKind::Table,
                    vec![
                        mk_col("id", "INT", true),
                        mk_col("note", "VARCHAR(100)", false),
                        mk_col("legacy", "TEXT", false),
                    ],
                ),
                mk_tbl("old_tbl", TableKind::Table, vec![mk_col("id", "INT", true)]),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let mysql_diff = diff_schemas(&desired, &current, EngineKind::MySql);
        assert!(!mysql_diff.is_empty());
        assert!(
            mysql_diff
                .migration_sql
                .contains("MODIFY COLUMN `id` BIGINT;")
        );
        assert!(
            mysql_diff
                .migration_sql
                .contains("-- ALTER TABLE `app`.`users` DROP COLUMN `legacy`;")
        );
        assert!(
            mysql_diff
                .migration_sql
                .contains("-- DROP TABLE `app`.`old_tbl`;")
        );

        let mssql_diff = diff_schemas(&desired, &current, EngineKind::MsSql);
        assert!(
            mssql_diff
                .migration_sql
                .contains("ALTER COLUMN [id] BIGINT NOT NULL;")
        );
        assert!(
            mssql_diff
                .migration_sql
                .contains("ALTER COLUMN [note] VARCHAR(500) NULL;")
        );

        let sqlite_diff = diff_schemas(&desired, &current, EngineKind::Sqlite);
        assert!(
            sqlite_diff
                .migration_sql
                .contains("-- Review column type change")
        );

        // DiffChange::summary() for all 5 variants
        assert_eq!(
            DiffChange::CreateTable("app.t".into()).summary(),
            "+ CREATE TABLE app.t"
        );
        assert_eq!(
            DiffChange::DropTable("app.t".into()).summary(),
            "- DROP TABLE app.t (commented for safety)"
        );
        assert_eq!(
            DiffChange::AddColumn {
                table: "app.t".into(),
                column: "c".into(),
                data_type: "INT".into(),
            }
            .summary(),
            "+ ALTER TABLE app.t ADD COLUMN c INT"
        );
        assert_eq!(
            DiffChange::DropColumn {
                table: "app.t".into(),
                column: "c".into(),
            }
            .summary(),
            "- ALTER TABLE app.t DROP COLUMN c (commented)"
        );
        assert_eq!(
            DiffChange::AlterColumnType {
                table: "app.t".into(),
                column: "c".into(),
                from_type: "INT".into(),
                to_type: "BIGINT".into(),
            }
            .summary(),
            "~ ALTER TABLE app.t.c: INT -> BIGINT"
        );
    }

    #[test]
    fn generate_alter_table_sql_covers_full_op_x_dialect_matrix() {
        let ops = vec![
            AlterTableOp::AddColumn {
                name: "status".into(),
                data_type: "VARCHAR(32)".into(),
                nullable: false,
                default_value: Some("'active'".into()),
            },
            AlterTableOp::DropColumn {
                name: "legacy".into(),
            },
            AlterTableOp::RenameColumn {
                from: "o'old".into(),
                to: "o'new".into(),
            },
            AlterTableOp::AlterColumnType {
                name: "score".into(),
                new_type: "NUMERIC(10,2)".into(),
                nullable: true,
            },
            AlterTableOp::AlterColumnType {
                name: "code".into(),
                new_type: "TEXT".into(),
                nullable: false,
            },
            AlterTableOp::SetColumnNullable {
                name: "email".into(),
                nullable: true,
                data_type: "TEXT".into(),
            },
            AlterTableOp::SetColumnNullable {
                name: "email".into(),
                nullable: false,
                data_type: "TEXT".into(),
            },
            AlterTableOp::AddForeignKey {
                constraint_name: "fk_org".into(),
                column: "org_id".into(),
                target_table: "orgs".into(),
                target_column: "id".into(),
            },
            AlterTableOp::AddUniqueConstraint {
                constraint_name: "uq_email".into(),
                columns: vec!["email".into(), "org_id".into()],
            },
            AlterTableOp::AddCheckConstraint {
                constraint_name: "chk_score".into(),
                expression: "score >= 0".into(),
            },
            AlterTableOp::AddIndex {
                index_name: "idx_email".into(),
                columns: vec!["email".into()],
                unique: true,
            },
            AlterTableOp::AddIndex {
                index_name: "idx_status".into(),
                columns: vec!["status".into()],
                unique: false,
            },
            AlterTableOp::DropIndex {
                index_name: "idx_old".into(),
            },
        ];

        // Postgres
        let pg = generate_alter_table_sql("public", "users", &ops, EngineKind::Postgres);
        assert_eq!(pg.len(), ops.len());
        assert!(pg[0].contains("ADD COLUMN \"status\" VARCHAR(32) NOT NULL DEFAULT 'active';"));
        assert!(pg[1].contains("DROP COLUMN \"legacy\";"));
        assert!(pg[2].contains("RENAME COLUMN \"o'old\" TO \"o'new\";"));
        assert!(pg[3].contains("ALTER COLUMN \"score\" TYPE NUMERIC(10,2);"));
        assert!(pg[5].contains("ALTER COLUMN \"email\" DROP NOT NULL;"));
        assert!(pg[6].contains("ALTER COLUMN \"email\" SET NOT NULL;"));
        assert!(pg[7].contains(
            "ADD CONSTRAINT \"fk_org\" FOREIGN KEY (\"org_id\") REFERENCES \"orgs\" (\"id\");"
        ));
        assert!(pg[8].contains("ADD CONSTRAINT \"uq_email\" UNIQUE (\"email\", \"org_id\");"));
        assert!(pg[9].contains("ADD CONSTRAINT \"chk_score\" CHECK (score >= 0);"));
        assert!(
            pg[10]
                .contains("CREATE UNIQUE INDEX \"idx_email\" ON \"public\".\"users\" (\"email\");")
        );
        assert!(
            pg[11].contains("CREATE INDEX \"idx_status\" ON \"public\".\"users\" (\"status\");")
        );
        assert_eq!(pg[12], "DROP INDEX IF EXISTS \"idx_old\";");

        // MySQL
        let my = generate_alter_table_sql("app", "users", &ops, EngineKind::MySql);
        assert!(my[3].contains("MODIFY COLUMN `score` NUMERIC(10,2) NULL;"));
        assert!(my[4].contains("MODIFY COLUMN `code` TEXT NOT NULL;"));
        assert!(my[5].contains("MODIFY COLUMN `email` TEXT NULL;"));
        assert!(my[6].contains("MODIFY COLUMN `email` TEXT NOT NULL;"));
        assert_eq!(my[12], "DROP INDEX `idx_old` ON `app`.`users`;");

        // SQLite & LibSQL (regression test for SetColumnNullable table-rebuild comment)
        for eng in [EngineKind::Sqlite, EngineKind::LibSql] {
            let sq = generate_alter_table_sql("main", "users", &ops, eng);
            assert!(
                sq[3].starts_with("-- SQLite/LibSQL requires table rebuild to change column type")
            );
            assert!(
                sq[5].starts_with("-- SQLite/LibSQL requires table rebuild to change nullability")
                    && sq[5].contains("-> NULL;"),
                "unexpected SQLite nullable stmt: {}",
                sq[5]
            );
            assert!(
                sq[6].starts_with("-- SQLite/LibSQL requires table rebuild to change nullability")
                    && sq[6].contains("-> NOT NULL;"),
                "unexpected SQLite not-null stmt: {}",
                sq[6]
            );
            assert!(!sq[5].contains("ALTER COLUMN"));
            assert!(!sq[6].contains("ALTER COLUMN"));
        }

        // MsSql (including sp_rename single-quote escaping)
        let ms = generate_alter_table_sql("dbo", "u'sers", &ops, EngineKind::MsSql);
        assert!(ms[0].contains(
            "ALTER TABLE [dbo].[u'sers] ADD [status] VARCHAR(32) NOT NULL DEFAULT 'active';"
        ));
        assert_eq!(
            ms[2],
            "EXEC sp_rename N'[dbo].[u''sers].[o''old]', N'o''new', N'COLUMN';"
        );
        assert!(ms[3].contains("ALTER COLUMN [score] NUMERIC(10,2) NULL;"));
        assert!(ms[5].contains("ALTER COLUMN [email] TEXT NULL;"));
        assert!(ms[6].contains("ALTER COLUMN [email] TEXT NOT NULL;"));
        assert_eq!(ms[12], "DROP INDEX IF EXISTS [idx_old] ON [dbo].[u'sers];");

        // Oracle
        let ora = generate_alter_table_sql("HR", "USERS", &ops, EngineKind::Oracle);
        assert!(ora[0].contains("ADD (\"status\" VARCHAR(32) NOT NULL DEFAULT 'active');"));
        assert!(ora[3].contains("MODIFY (\"score\" NUMERIC(10,2) NULL);"));
        assert!(ora[5].contains("MODIFY (\"email\" NULL);"));
        assert!(ora[6].contains("MODIFY (\"email\" NOT NULL);"));

        // ClickHouse
        let ch = generate_alter_table_sql("analytics", "events", &ops, EngineKind::ClickHouse);
        assert!(ch[3].contains("MODIFY COLUMN `score` NUMERIC(10,2);"));
    }

    #[test]
    fn schema_diff_render_migration_sql_respects_excluded_and_mssql_tx() {
        let desired = vec![SchemaInfo {
            name: "dbo".into(),
            tables: vec![
                TableInfo {
                    schema: "dbo".into(),
                    name: "a".into(),
                    kind: TableKind::Table,
                    row_estimate: None,
                    comment: None,
                    columns: vec![ColumnInfo {
                        name: "id".into(),
                        data_type: "INT".into(),
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    }],
                    foreign_keys: Vec::new(),
                    indexes: Vec::new(),
                    triggers: Vec::new(),
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "dbo".into(),
                    name: "b".into(),
                    kind: TableKind::Table,
                    row_estimate: None,
                    comment: None,
                    columns: vec![ColumnInfo {
                        name: "id".into(),
                        data_type: "INT".into(),
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    }],
                    foreign_keys: Vec::new(),
                    indexes: Vec::new(),
                    triggers: Vec::new(),
                    check_constraints: Vec::new(),
                },
            ]
            .into(),
            routines: Vec::new().into(),
            sequences: Vec::new().into(),
        }];
        let diff = diff_schemas(&desired, &[], EngineKind::MsSql);
        assert_eq!(diff.changes.len(), 2);
        assert_eq!(diff.change_sqls.len(), 2);
        assert!(diff.migration_sql.contains("BEGIN TRANSACTION;"));
        assert!(diff.migration_sql.contains("COMMIT TRANSACTION;"));

        let mut excluded = std::collections::HashSet::new();
        excluded.insert(0);
        let filtered = diff.render_migration_sql(&excluded);
        assert!(!filtered.contains("[a]"));
        assert!(filtered.contains("[b]"));

        excluded.insert(1);
        assert!(
            diff.render_migration_sql(&excluded)
                .contains("All schema changes excluded")
        );
    }

    #[test]
    fn diff_schemas_tracks_views_indexes_and_sequences() {
        use opengrip_core::{IndexInfo, SequenceInfo};
        let mk_tbl = |indexes: Vec<IndexInfo>| TableInfo {
            schema: "public".into(),
            name: "users".into(),
            kind: TableKind::Table,
            row_estimate: None,
            comment: None,
            columns: vec![ColumnInfo {
                name: "email".into(),
                data_type: "text".into(),
                nullable: false,
                is_primary_key: false,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            }],
            foreign_keys: Vec::new(),
            indexes,
            triggers: Vec::new(),
            check_constraints: Vec::new(),
        };
        let desired = vec![SchemaInfo {
            name: "public".into(),
            tables: vec![
                mk_tbl(vec![IndexInfo {
                    name: "idx_users_email".into(),
                    columns: vec!["email".into()],
                    is_unique: true,
                    is_primary: false,
                }]),
                TableInfo {
                    schema: "public".into(),
                    name: "active_users".into(),
                    kind: TableKind::View,
                    row_estimate: None,
                    comment: None,
                    columns: Vec::new(),
                    foreign_keys: Vec::new(),
                    indexes: Vec::new(),
                    triggers: Vec::new(),
                    check_constraints: Vec::new(),
                },
            ]
            .into(),
            routines: Vec::new().into(),
            sequences: vec![SequenceInfo {
                name: "users_seq".into(),
            }]
            .into(),
        }];
        let mut current_tbl = mk_tbl(Vec::new());
        current_tbl.columns[0].nullable = true;
        current_tbl.columns[0].default_value = Some("''".into());
        let current = vec![SchemaInfo {
            name: "public".into(),
            tables: vec![current_tbl].into(),
            routines: Vec::new().into(),
            sequences: Vec::new().into(),
        }];
        let diff = diff_schemas(&desired, &current, EngineKind::Postgres);
        assert!(
            diff.changes
                .iter()
                .any(|c| matches!(c, DiffChange::CreateView(v) if v == "public.active_users"))
        );
        assert!(diff.changes.iter().any(
            |c| matches!(c, DiffChange::CreateIndex { index, .. } if index == "idx_users_email")
        ));
        assert!(
            diff.changes
                .iter()
                .any(|c| matches!(c, DiffChange::CreateSequence(s) if s == "public.users_seq"))
        );
        assert!(diff.changes.iter().any(|c| matches!(
            c,
            DiffChange::AlterColumnNullability {
                nullable: false,
                ..
            }
        )));
        assert!(diff.changes.iter().any(|c| matches!(
            c,
            DiffChange::AlterColumnDefault {
                default_value: None,
                ..
            }
        )));
        assert!(
            diff.migration_sql
                .contains("CREATE UNIQUE INDEX \"idx_users_email\"")
        );
        assert!(
            diff.migration_sql
                .contains("CREATE SEQUENCE \"public\".\"users_seq\";")
        );
        assert!(diff.migration_sql.contains("SET NOT NULL;"));
        assert!(diff.migration_sql.contains("DROP DEFAULT;"));
    }

    #[test]
    fn alter_ops_fk_schema_quoting_and_sqlite_rebuild_ddl() {
        let ops = vec![
            AlterTableOp::SetColumnDefault {
                name: "status".into(),
                default_value: Some("'active'".into()),
            },
            AlterTableOp::SetColumnDefault {
                name: "legacy".into(),
                default_value: None,
            },
            AlterTableOp::RenameTable {
                new_name: "accounts".into(),
            },
            AlterTableOp::DropConstraint {
                constraint_name: "chk_old".into(),
            },
            AlterTableOp::AddForeignKey {
                constraint_name: "fk_org".into(),
                column: "org_id".into(),
                target_table: "public.orgs".into(),
                target_column: "id".into(),
            },
        ];
        let pg = generate_alter_table_sql("public", "users", &ops, EngineKind::Postgres);
        assert!(pg[0].contains("SET DEFAULT 'active';"));
        assert!(pg[1].contains("DROP DEFAULT;"));
        assert!(pg[2].contains("RENAME TO \"accounts\";"));
        assert!(pg[3].contains("DROP CONSTRAINT IF EXISTS \"chk_old\";"));
        assert!(pg[4].contains("REFERENCES \"public\".\"orgs\" (\"id\");"));

        let my = generate_alter_table_sql("app", "users", &ops, EngineKind::MySql);
        assert!(my[0].contains("SET DEFAULT 'active';"));
        assert!(my[1].contains("DROP DEFAULT;"));
        assert!(my[3].contains("DROP CONSTRAINT `chk_old`;"));

        let ora = generate_alter_table_sql("HR", "users", &ops, EngineKind::Oracle);
        assert!(ora[0].contains("MODIFY (\"status\" DEFAULT 'active');"));
        assert!(ora[1].contains("MODIFY (\"legacy\" DEFAULT NULL);"));

        let ms = generate_alter_table_sql("dbo", "users", &ops, EngineKind::MsSql);
        assert!(ms[0].contains("ADD DEFAULT 'active' FOR [status];"));
        assert!(ms[1].starts_with("-- Drop default constraint"));
        assert!(ms[2].contains("EXEC sp_rename"));

        let sq_comments = generate_alter_table_sql("", "users", &ops, EngineKind::Sqlite);
        assert!(sq_comments[0].starts_with("-- SQLite/LibSQL requires table rebuild"));
        assert!(sq_comments[3].starts_with("-- SQLite/LibSQL requires table rebuild"));

        let existing = TableInfo {
            schema: "main".into(),
            name: "users".into(),
            kind: TableKind::Table,
            columns: vec![
                mk_col("id", "INTEGER", true),
                mk_col("email", "TEXT", false),
                mk_col("old_col", "TEXT", false),
            ],
            foreign_keys: vec![],
            indexes: vec![opengrip_core::IndexInfo {
                name: "idx_email".into(),
                columns: vec!["email".into()],
                is_unique: true,
                is_primary: false,
            }],
            triggers: vec![],
            check_constraints: vec![],
            row_estimate: None,
            comment: None,
        };
        let rebuild = generate_sqlite_table_rebuild_sql(
            &existing,
            &[
                AlterTableOp::AddColumn {
                    name: "role".into(),
                    data_type: "TEXT".into(),
                    nullable: false,
                    default_value: Some("'member'".into()),
                },
                AlterTableOp::DropColumn {
                    name: "old_col".into(),
                },
                AlterTableOp::RenameColumn {
                    from: "email".into(),
                    to: "mail".into(),
                },
                AlterTableOp::AlterColumnType {
                    name: "mail".into(),
                    new_type: "VARCHAR(255)".into(),
                    nullable: false,
                },
                AlterTableOp::SetColumnNullable {
                    name: "role".into(),
                    nullable: true,
                    data_type: "TEXT".into(),
                },
                AlterTableOp::SetColumnDefault {
                    name: "role".into(),
                    default_value: Some("'guest'".into()),
                },
                AlterTableOp::AddUniqueConstraint {
                    constraint_name: "uq_mail".into(),
                    columns: vec!["mail".into()],
                },
                AlterTableOp::AddCheckConstraint {
                    constraint_name: "ck_mail".into(),
                    expression: "length(mail) > 0".into(),
                },
                AlterTableOp::AddForeignKey {
                    constraint_name: "fk_org".into(),
                    column: "id".into(),
                    target_table: "orgs".into(),
                    target_column: "id".into(),
                },
                AlterTableOp::AddIndex {
                    index_name: "idx_role".into(),
                    columns: vec!["role".into()],
                    unique: false,
                },
            ],
            EngineKind::Sqlite,
        );
        let joined = rebuild.join("\n");
        assert!(joined.contains("PRAGMA foreign_keys = OFF;"));
        assert!(joined.contains("BEGIN TRANSACTION;"));
        assert!(joined.contains("CREATE TABLE \"__og_rebuild_users\""));
        assert!(joined.contains("\"mail\" VARCHAR(255) NOT NULL"));
        assert!(joined.contains("CONSTRAINT \"uq_mail\" UNIQUE (\"mail\")"));
        assert!(joined.contains("CONSTRAINT \"ck_mail\" CHECK (length(mail) > 0)"));
        assert!(joined.contains(
            "CONSTRAINT \"fk_users_id\" FOREIGN KEY (\"id\") REFERENCES \"orgs\" (\"id\")"
        ));
        assert!(joined.contains("INSERT INTO \"__og_rebuild_users\" (\"id\", \"mail\") SELECT \"id\", \"email\" FROM \"users\";"));
        assert!(joined.contains("DROP TABLE \"users\";"));
        assert!(joined.contains("ALTER TABLE \"__og_rebuild_users\" RENAME TO \"users\";"));
        assert!(joined.contains("CREATE INDEX \"idx_role\" ON \"users\" (\"role\");"));
        assert!(joined.contains("COMMIT;"));
        assert!(joined.contains("PRAGMA foreign_keys = ON;"));
    }
}

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SchemaSearchHit {
    Table(TableInfo),
    Column {
        table: TableInfo,
        col_name: String,
        data_type: String,
    },
    Index {
        schema: String,
        table_name: String,
        index_name: String,
    },
    Routine {
        schema: String,
        name: String,
        kind: String,
    },
}

pub(super) fn search_schema_objects(
    schemas: &[SchemaInfo],
    raw_query: &str,
    limit: usize,
) -> Vec<SchemaSearchHit> {
    let query = raw_query.trim().to_ascii_lowercase();
    let mut hits = Vec::new();
    for schema in schemas {
        for tbl in &schema.tables {
            if hits.len() >= limit {
                break;
            }
            if query.is_empty() || tbl.name.to_ascii_lowercase().contains(&query) {
                hits.push(SchemaSearchHit::Table(tbl.clone()));
            }
            if !query.is_empty() {
                for col in &tbl.columns {
                    if hits.len() < limit && col.name.to_ascii_lowercase().contains(&query) {
                        hits.push(SchemaSearchHit::Column {
                            table: tbl.clone(),
                            col_name: col.name.clone(),
                            data_type: col.data_type.clone(),
                        });
                    }
                }
                for ix in &tbl.indexes {
                    if hits.len() < limit && ix.name.to_ascii_lowercase().contains(&query) {
                        hits.push(SchemaSearchHit::Index {
                            schema: tbl.schema.clone(),
                            table_name: tbl.name.clone(),
                            index_name: ix.name.clone(),
                        });
                    }
                }
            }
        }
        for r in &schema.routines {
            if hits.len() < limit
                && (query.is_empty() || r.name.to_ascii_lowercase().contains(&query))
            {
                hits.push(SchemaSearchHit::Routine {
                    schema: schema.name.clone(),
                    name: r.name.clone(),
                    kind: r.kind.clone(),
                });
            }
        }
    }
    hits
}

pub(super) fn build_designer_ddl_pure(
    engine: EngineKind,
    alter_target: Option<&TableInfo>,
    alter_ops: &[AlterTableOp],
    active_schema: Option<&str>,
    table_name: &str,
    columns: &[DesignerColumn],
) -> String {
    if let Some(orig) = alter_target {
        let mut ops = alter_ops.to_vec();
        let trimmed_tbl = table_name.trim();
        let mut renamed_table = None;
        if !trimmed_tbl.is_empty() && !trimmed_tbl.eq_ignore_ascii_case(&orig.name) {
            renamed_table = Some(trimmed_tbl.to_string());
        }

        // Track which original columns are still present (matched by original_name or name).
        let mut matched_orig_names: HashSet<String> = HashSet::new();
        for cur_col in columns {
            let match_key = cur_col
                .original_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&cur_col.name);
            if let Some(orig_col) = orig
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(match_key))
            {
                matched_orig_names.insert(orig_col.name.to_ascii_lowercase());
                if !orig_col.name.eq_ignore_ascii_case(&cur_col.name) {
                    ops.push(AlterTableOp::RenameColumn {
                        from: orig_col.name.clone(),
                        to: cur_col.name.clone(),
                    });
                }
                if !orig_col.data_type.eq_ignore_ascii_case(&cur_col.data_type) {
                    ops.push(AlterTableOp::AlterColumnType {
                        name: cur_col.name.clone(),
                        new_type: cur_col.data_type.clone(),
                        nullable: cur_col.nullable,
                    });
                }
                if orig_col.nullable != cur_col.nullable {
                    ops.push(AlterTableOp::SetColumnNullable {
                        name: cur_col.name.clone(),
                        nullable: cur_col.nullable,
                        data_type: cur_col.data_type.clone(),
                    });
                }
                let orig_def = orig_col.default_value.as_deref().unwrap_or("").trim();
                let cur_def = cur_col.default_val.trim();
                if orig_def != cur_def {
                    ops.push(AlterTableOp::SetColumnDefault {
                        name: cur_col.name.clone(),
                        default_value: (!cur_def.is_empty()).then(|| cur_def.to_string()),
                    });
                }
            } else {
                ops.push(AlterTableOp::AddColumn {
                    name: cur_col.name.clone(),
                    data_type: cur_col.data_type.clone(),
                    nullable: cur_col.nullable,
                    default_value: (!cur_col.default_val.trim().is_empty())
                        .then(|| cur_col.default_val.trim().to_string()),
                });
            }
        }
        for orig_col in &orig.columns {
            if !matched_orig_names.contains(&orig_col.name.to_ascii_lowercase()) {
                ops.push(AlterTableOp::DropColumn {
                    name: orig_col.name.clone(),
                });
            }
        }
        if let Some(new_name) = renamed_table {
            ops.push(AlterTableOp::RenameTable { new_name });
        }
        if ops.is_empty() {
            return format!(
                "-- No changes yet for {}. Add, rename, drop, or modify columns above.",
                orig.qualified_name()
            );
        }
        let needs_sqlite_rebuild = matches!(engine, EngineKind::Sqlite | EngineKind::LibSql)
            && ops.iter().any(|op| {
                matches!(
                    op,
                    AlterTableOp::AlterColumnType { .. }
                        | AlterTableOp::SetColumnNullable { .. }
                        | AlterTableOp::SetColumnDefault { .. }
                        | AlterTableOp::DropConstraint { .. }
                        | AlterTableOp::AddForeignKey { .. }
                        | AlterTableOp::AddUniqueConstraint { .. }
                        | AlterTableOp::AddCheckConstraint { .. }
                )
            });
        if needs_sqlite_rebuild {
            let stmts = generate_sqlite_table_rebuild_sql(orig, &ops, engine);
            if !stmts.is_empty() {
                return stmts.join("\n");
            }
        }
        let stmts = generate_alter_table_sql(&orig.schema, &orig.name, &ops, engine);
        return stmts.join("\n");
    }

    let schema = active_schema.unwrap_or("main");
    let trimmed_name = table_name.trim();
    let tbl_name = if trimmed_name.is_empty() {
        "new_table"
    } else {
        trimmed_name
    };
    let qtable = qualified_table(schema, tbl_name, engine);

    let mut lines = Vec::new();
    let mut pks = Vec::new();
    for col in columns {
        let mut def = format!(
            "    {} {}",
            quote_ident_for(&col.name, engine),
            col.data_type
        );
        if !col.nullable || col.is_pk {
            def.push_str(" NOT NULL");
        }
        if !col.default_val.trim().is_empty() {
            def.push_str(&format!(" DEFAULT {}", col.default_val.trim()));
        }
        lines.push(def);
        if col.is_pk {
            pks.push(quote_ident_for(&col.name, engine));
        }
    }
    if !pks.is_empty() {
        lines.push(format!("    PRIMARY KEY ({})", pks.join(", ")));
    }
    let mut extra_indexes = Vec::new();
    for op in alter_ops {
        match op {
            AlterTableOp::AddForeignKey {
                constraint_name,
                column,
                target_table,
                target_column,
            } => {
                let qtt = if let Some((ts, tn)) = target_table.split_once('.') {
                    qualified_table(ts.trim(), tn.trim(), engine)
                } else {
                    quote_ident_for(target_table, engine)
                };
                lines.push(format!(
                    "    CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
                    quote_ident_for(constraint_name, engine),
                    quote_ident_for(column, engine),
                    qtt,
                    quote_ident_for(target_column, engine)
                ));
            }
            AlterTableOp::AddUniqueConstraint {
                constraint_name,
                columns: ucols,
            } => {
                let qcols = ucols
                    .iter()
                    .map(|c| quote_ident_for(c, engine))
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!(
                    "    CONSTRAINT {} UNIQUE ({qcols})",
                    quote_ident_for(constraint_name, engine)
                ));
            }
            AlterTableOp::AddCheckConstraint {
                constraint_name,
                expression,
            } => {
                lines.push(format!(
                    "    CONSTRAINT {} CHECK ({expression})",
                    quote_ident_for(constraint_name, engine)
                ));
            }
            AlterTableOp::AddIndex {
                index_name,
                columns: icols,
                unique,
            } => {
                let uniq = if *unique { "UNIQUE " } else { "" };
                let qcols = icols
                    .iter()
                    .map(|c| quote_ident_for(c, engine))
                    .collect::<Vec<_>>()
                    .join(", ");
                extra_indexes.push(format!(
                    "CREATE {uniq}INDEX {} ON {qtable} ({qcols});",
                    quote_ident_for(index_name, engine)
                ));
            }
            _ => {}
        }
    }
    let mut out = format!("CREATE TABLE {qtable} (\n{}\n);", lines.join(",\n"));
    for idx_sql in extra_indexes {
        out.push('\n');
        out.push_str(&idx_sql);
    }
    out
}

impl OpenGripWorkspace {
    pub(super) fn execute_copy_table_to_connection(&mut self, cx: &mut Context<Self>) {
        let Some(src_tbl) = self.copy_table_source.clone() else {
            return;
        };
        let Some(src_driver) = self.active_driver() else {
            self.copy_table_status = Some("Source connection is not connected.".to_string());
            cx.notify();
            return;
        };
        let Some(dst_entry) = self
            .connections
            .get(self.copy_table_target_conn_idx)
            .cloned()
        else {
            self.copy_table_status = Some("Select a target connection first.".to_string());
            cx.notify();
            return;
        };
        let Some(dst_driver) = dst_entry.driver.clone() else {
            self.copy_table_status = Some(format!(
                "Connect to target \"{}\" before copying.",
                dst_entry.config.name
            ));
            cx.notify();
            return;
        };
        let src_engine = src_driver.engine();
        let dst_engine = dst_driver.engine();
        let dst_schema = if matches!(dst_engine, EngineKind::Sqlite | EngineKind::LibSql) {
            String::new()
        } else {
            dst_entry.cached_active_schema.clone().unwrap_or_default()
        };
        let mut mapped_tbl = src_tbl.clone();
        mapped_tbl.schema = dst_schema.clone();
        for col in &mut mapped_tbl.columns {
            col.data_type = map_column_type(&col.data_type, src_engine, dst_engine);
        }
        let ddl = generate_table_ddl(&mapped_tbl, dst_engine);
        let src_schema = src_tbl.schema.clone();
        let src_name = src_tbl.name.clone();
        let dst_qtable = qualified_table(&dst_schema, &src_tbl.name, dst_engine);
        self.copy_table_status = Some(format!(
            "Streaming {} → {}...",
            src_tbl.qualified_name(),
            dst_entry.config.name
        ));
        cx.notify();

        let task = runtime::runtime().spawn(async move {
            let ddl_res = dst_driver.execute_query(&ddl, 1).await;
            let mut ddl_note = String::new();
            if let Err(err) = ddl_res {
                let msg = err.to_string().to_ascii_lowercase();
                if msg.contains("already exists") {
                    ddl_note = " (target table already existed)".to_string();
                } else {
                    return Err(err);
                }
            }
            const PAGE_SIZE: usize = 1000;
            let mut offset = 0usize;
            let mut total_rows = 0usize;
            loop {
                let select_sql = build_table_query(
                    &src_schema,
                    &src_name,
                    src_engine,
                    None,
                    None,
                    offset,
                    PAGE_SIZE,
                );
                let data = src_driver.execute_query(&select_sql, PAGE_SIZE).await?;
                if data.columns.is_empty() || data.rows.is_empty() {
                    break;
                }
                let cols: Vec<String> = data
                    .columns
                    .iter()
                    .map(|c| quote_ident_for(&c.name, dst_engine))
                    .collect();
                let col_list = cols.join(", ");
                let mut stmts = Vec::with_capacity(data.rows.len());
                for row in &data.rows {
                    let vals: Vec<String> =
                        row.iter().map(|v| sql_literal(v, dst_engine)).collect();
                    stmts.push(format!(
                        "INSERT INTO {dst_qtable} ({col_list}) VALUES ({});",
                        vals.join(", ")
                    ));
                }
                let page_count = data.rows.len();
                dst_driver.execute_transaction(&stmts).await?;
                total_rows += page_count;
                if page_count < PAGE_SIZE {
                    break;
                }
                offset += PAGE_SIZE;
            }
            Ok::<(usize, String), opengrip_core::DbError>((total_rows, ddl_note))
        });

        let dst_name = dst_entry.config.name.clone();
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                match res {
                    Ok(Ok((rows, note))) => {
                        ws.copy_table_status =
                            Some(format!("✓ Copied {rows} row(s) into \"{dst_name}\"{note}"));
                        ws.status_notice = ws.copy_table_status.clone();
                    }
                    Ok(Err(e)) => {
                        ws.copy_table_status = Some(format!("Copy failed: {e}"));
                    }
                    Err(e) => {
                        ws.copy_table_status = Some(format!("Copy task panicked: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_copy_table_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let src_label = self
            .copy_table_source
            .as_ref()
            .map(TableInfo::qualified_name)
            .unwrap_or_else(|| "table".to_string());
        let target_name = self
            .connections
            .get(self.copy_table_target_conn_idx)
            .map(|c| {
                format!(
                    "{} ({}){}",
                    c.config.name,
                    c.config.engine().short_tag(),
                    if c.driver.is_some() {
                        ""
                    } else {
                        " [disconnected]"
                    }
                )
            })
            .unwrap_or_else(|| "None".to_string());
        let conn_count = self.connections.len();

        v_flex()
            .id("copy-table-card")
            .size_full()
            .justify_between()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Stream schema DDL + rows from \"{src_label}\" directly into another live OpenGrip connection."
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(120.))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Target Connection:"),
                            )
                            .child(
                                Button::new("copy-tbl-cycle-dst")
                                    .secondary()
                                    .small()
                                    .label(target_name)
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if conn_count > 0 {
                                            ws.copy_table_target_conn_idx =
                                                (ws.copy_table_target_conn_idx + 1) % conn_count;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .when_some(self.copy_table_status.clone(), |col, msg| {
                        col.child(
                            div()
                                .p_2p5()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(msg),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("copy-tbl-cancel")
                            .ghost()
                            .small()
                            .label("Close")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.modal_stack.remove(NativeDialogKind::CopyTable);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("copy-tbl-run")
                            .primary()
                            .small()
                            .label("▶ Copy Schema & Rows")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.execute_copy_table_to_connection(cx);
                            })),
                    ),
            )
    }

    pub(super) fn open_create_table_designer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.designer.alter_target = None;
        self.designer.alter_ops.clear();
        self.designer.tab = DesignerTab::Columns;
        self.designer.edit_col_idx = None;
        self.designer
            .table_name
            .update(cx, |i, cx| i.set_value("new_table", window, cx));
        self.designer
            .col_name
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.designer
            .col_default
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.designer.col_pk = false;
        self.designer.col_nullable = true;
        self.designer.columns = vec![
            DesignerColumn {
                original_name: None,
                name: "id".to_string(),
                data_type: "INTEGER".to_string(),
                is_pk: true,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
                original_name: None,
                name: "created_at".to_string(),
                data_type: "TIMESTAMP".to_string(),
                is_pk: false,
                nullable: false,
                default_val: "CURRENT_TIMESTAMP".to_string(),
            },
        ];
        self.modal_stack.push(NativeDialogKind::TableDesigner);
        cx.notify();
    }

    pub(super) fn open_alter_table_designer(
        &mut self,
        table: &TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.designer.alter_target = Some(table.clone());
        self.designer.alter_ops.clear();
        self.designer.tab = DesignerTab::Columns;
        self.designer.edit_col_idx = None;
        self.designer
            .table_name
            .update(cx, |i, cx| i.set_value(table.name.clone(), window, cx));
        self.designer.columns = table
            .columns
            .iter()
            .map(|c| DesignerColumn {
                original_name: Some(c.name.clone()),
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                is_pk: c.is_primary_key,
                nullable: c.nullable,
                default_val: c.default_value.clone().unwrap_or_default(),
            })
            .collect();
        self.modal_stack.push(NativeDialogKind::TableDesigner);
        cx.notify();
    }

    pub(super) fn open_ddl_modal(
        &mut self,
        table: TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if table.kind != TableKind::Table {
            let kind = match table.kind {
                TableKind::MaterializedView => "MATERIALIZED VIEW",
                _ => "VIEW",
            };
            self.open_object_ddl_modal(
                table.schema.clone(),
                table.name.clone(),
                kind.to_string(),
                window,
                cx,
            );
            return;
        }
        self.close_all_modals();
        let ddl = generate_table_ddl(&table, self.active_engine());
        self.ddl_editor.update(cx, |ed, cx| {
            ed.set_value(ddl, window, cx);
        });
        self.ddl_add_col_name.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.ddl_object_title = None;
        self.ddl_table = Some(table);
        self.modal_stack.push(NativeDialogKind::Ddl);
        cx.notify();
    }

    pub(super) fn open_object_ddl_modal(
        &mut self,
        schema: String,
        name: String,
        kind: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(driver) = self.active_driver() else {
            self.status_notice = Some("Connect to a database to inspect DDL".to_string());
            cx.notify();
            return;
        };
        let label = if schema.is_empty() || schema == "main" {
            format!("{kind} · {name}")
        } else {
            format!("{kind} · {schema}.{name}")
        };
        self.close_all_modals();
        self.ddl_table = None;
        self.ddl_object_title = Some(label);
        self.ddl_editor.update(cx, |ed, cx| {
            ed.set_value(format!("-- Loading DDL for {kind} {name}..."), window, cx);
        });
        self.modal_stack.push(NativeDialogKind::Ddl);
        cx.notify();

        let rx =
            runtime::spawn_db(async move { driver.load_object_ddl(&schema, &name, &kind).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                let text = match res {
                    Ok(ddl) => ddl,
                    Err(err) => format!("-- Failed to load DDL: {err}"),
                };
                ws.ddl_editor.update(cx, |ed, cx| {
                    ed.set_value(text, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn stage_add_column_from_ddl(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(table) = self.ddl_table.clone() else {
            return;
        };
        let col_name = self.ddl_add_col_name.read(cx).value().trim().to_string();
        let col_type = self.ddl_add_col_type.read(cx).value().trim().to_string();
        if col_name.is_empty() || col_type.is_empty() {
            self.status_notice = Some("Enter both column name and data type".to_string());
            cx.notify();
            return;
        }
        let sql = generate_add_column_sql(
            &table,
            &col_name,
            &col_type,
            true,
            None,
            self.active_engine(),
        );
        self.modal_stack.remove(NativeDialogKind::Ddl);
        self.open_sql_in_new_tab(format!("alter_{}.sql", table.name), sql, window, cx);
        self.status_notice = Some(format!(
            "Generated ALTER TABLE ADD COLUMN for {}",
            table.name
        ));
    }

    pub(super) fn refresh_git_panel_status(&mut self, cx: &mut Context<Self>) {
        let dir = self.scripts_dir.clone();
        self.git_repo_status = git_status(&dir);
        self.git_branches = git_list_branches(&dir).unwrap_or_default();
        cx.notify();
    }

    pub(super) fn open_git_diff_for_file(&mut self, rel_path: String, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.git_diff_target = Some(rel_path.clone());
        self.git_diff_content.clear();
        self.git_diff_error = None;
        self.git_diff_loading = true;
        self.modal_stack.push(NativeDialogKind::GitDiff);
        cx.notify();

        let dir = self.scripts_dir.clone();
        let bg = cx
            .background_executor()
            .spawn(async move { git_diff_file(&dir, &rel_path).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let res = bg.await;
            let _ = this.update(cx, |ws, cx| {
                ws.git_diff_loading = false;
                match res {
                    Ok(diff) => {
                        ws.git_diff_content = if diff.trim().is_empty() {
                            "No textual changes for this file.".to_string()
                        } else {
                            diff
                        };
                    }
                    Err(e) => {
                        ws.git_diff_error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_git_diff_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self
            .git_diff_target
            .clone()
            .unwrap_or_else(|| "File".to_string());
        let status_code = self
            .git_repo_status
            .files
            .iter()
            .find(|f| f.path == target)
            .map(|f| f.status.clone())
            .unwrap_or_default();
        let is_untracked = status_code == "??";

        let mut lines_col = v_flex().w_full().gap_0p5().p_2();
        for line in self.git_diff_content.lines() {
            let (bg, fg) = if line.starts_with('+') && !line.starts_with("+++") {
                (cx.theme().success.opacity(0.14), cx.theme().success)
            } else if line.starts_with('-') && !line.starts_with("---") {
                (cx.theme().danger.opacity(0.14), cx.theme().danger)
            } else if line.starts_with("@@") {
                (cx.theme().primary.opacity(0.12), cx.theme().primary)
            } else if line.starts_with("diff ")
                || line.starts_with("index ")
                || line.starts_with("---")
                || line.starts_with("+++")
                || line.starts_with("new file")
            {
                (cx.theme().transparent, cx.theme().muted_foreground)
            } else {
                (cx.theme().transparent, cx.theme().foreground)
            };
            lines_col = lines_col.child(
                div()
                    .w_full()
                    .px_2()
                    .py_0p5()
                    .bg(bg)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.5))
                    .text_color(fg)
                    .child(line.to_string()),
            );
        }

        v_flex()
            .id("git-diff-modal")
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(target.clone()),
                            )
                            .when(!status_code.is_empty(), |r| {
                                r.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(cx.theme().warning)
                                        .child(status_code.clone()),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child({
                                let t = target.clone();
                                Button::new("git-diff-stage")
                                    .secondary()
                                    .xsmall()
                                    .label("Stage")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        match git_stage_file(&ws.scripts_dir, &t) {
                                            Ok(_) => {
                                                ws.refresh_git_panel_status(cx);
                                                ws.status_notice = Some(format!("Staged {t}"));
                                            }
                                            Err(e) => {
                                                ws.git_diff_error = Some(e.to_string());
                                            }
                                        }
                                        cx.notify();
                                    }))
                            })
                            .when(!is_untracked && !status_code.is_empty(), |row| {
                                let t = target.clone();
                                row.child(
                                    Button::new("git-diff-discard")
                                        .danger()
                                        .xsmall()
                                        .label("Discard")
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            match git_discard_file(&ws.scripts_dir, &t) {
                                                Ok(_) => {
                                                    ws.refresh_git_panel_status(cx);
                                                    ws.status_notice =
                                                        Some(format!("Discarded changes in {t}"));
                                                    ws.modal_stack
                                                        .remove(NativeDialogKind::GitDiff);
                                                    ws.git_diff_target = None;
                                                }
                                                Err(e) => {
                                                    ws.git_diff_error = Some(e.to_string());
                                                }
                                            }
                                            cx.notify();
                                        })),
                                )
                            })
                            .child({
                                let content = self.git_diff_content.clone();
                                Button::new("git-diff-copy")
                                    .ghost()
                                    .xsmall()
                                    .label("Copy Diff")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            content.clone(),
                                        ));
                                        ws.status_notice = Some("Copied Git diff".to_string());
                                        cx.notify();
                                    }))
                            })
                            .child({
                                let t = target.clone();
                                Button::new("git-diff-refresh")
                                    .ghost()
                                    .xsmall()
                                    .label("↻ Refresh")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.open_git_diff_for_file(t.clone(), cx);
                                    }))
                            }),
                    ),
            )
            .child(
                div()
                    .id("git-diff-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .overflow_x_scroll()
                    .child(if self.git_diff_loading {
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Loading diff...")
                            .into_any_element()
                    } else if let Some(ref err) = self.git_diff_error {
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(format!("Git diff failed: {err}"))
                            .into_any_element()
                    } else {
                        lines_col.into_any_element()
                    }),
            )
    }

    pub(super) fn open_er_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        let conn_id = self.active_connection_id;
        self.er.node_overrides = self
            .store
            .load_er_node_positions(conn_id)
            .unwrap_or_default();
        self.er.dragging_pan = None;
        self.er.dragging_node = None;
        self.er.drag_moved = false;
        self.modal_stack.push(NativeDialogKind::ErDiagram);
        self.ensure_er_cache();
        cx.notify();
    }

    pub(super) fn ensure_er_cache(&mut self) {
        let key = (
            self.active_connection_id,
            self.schema_revision,
            self.er.focus_table.clone(),
            self.er.focus_hops,
        );
        if self.er.cache_key.as_ref() == Some(&key) && self.er.cached_layout.is_some() {
            return;
        }
        let diagram = self.active_er_diagram();
        let layout = diagram.compute_layered_layout();
        self.er.cached_diagram = Some(diagram);
        self.er.cached_layout = Some(layout);
        self.er.cache_key = Some(key);
    }

    pub(super) fn open_dump_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.dump.status = None;
        self.dump.tools_loading = true;
        self.modal_stack.push(NativeDialogKind::DumpRestore);
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { detect_native_dump_tools() });
        cx.spawn(async move |this, cx| {
            let tools = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.dump.tools = tools;
                ws.dump.tools_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn insert_snippet_text(
        &mut self,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab().kind == TabKind::TableViewer {
            self.open_sql_in_new_tab("snippet.sql", sql, window, cx);
            return;
        }
        let ed = self.tabs[self.focused_tab_idx()].editor_state.clone();
        ed.update(cx, |editor, cx| {
            let cur = editor.cursor();
            editor.set_selected_range(cur..cur, cx);
            editor.replace(sql, window, cx);
            editor.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn save_active_selection_as_snippet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .snippets
            .title_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let tags = self.snippets.tags_input.read(cx).value().trim().to_string();
        let sql = {
            let ed = self.tabs[self.focused_tab_idx()].editor_state.read(cx);
            let sel = ed.selected_text().to_string();
            if !sel.trim().is_empty() {
                sel
            } else {
                ed.value().to_string()
            }
        };
        if title.is_empty() || sql.trim().is_empty() {
            self.status_notice =
                Some("Enter a snippet title and have SQL in the active editor.".to_string());
            cx.notify();
            return;
        }
        let snippet = SavedSnippet {
            id: Uuid::new_v4(),
            title,
            folder: None,
            tags,
            engine: self.snippets.engine_filter.clone(),
            sql,
            updated_at: String::new(),
        };
        if let Err(e) = self.store.save_snippet(&snippet) {
            self.status_notice = Some(format!("Failed to save snippet: {e}"));
        } else {
            self.snippets.items.insert(0, snippet);
            self.snippets
                .title_input
                .update(cx, |i, cx| i.set_value("", window, cx));
            self.snippets
                .tags_input
                .update(cx, |i, cx| i.set_value("", window, cx));
            self.snippets.show_save_form = false;
            self.status_notice = Some("Saved SQL snippet".to_string());
        }
        cx.notify();
    }

    pub(super) fn open_object_source_in_console(
        &mut self,
        schema: String,
        name: String,
        kind: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(driver) = self.active_driver() else {
            self.status_notice = Some("Connect to a database to edit object source".to_string());
            cx.notify();
            return;
        };
        let tab_title = format!("{name}.sql");
        let rx =
            runtime::spawn_db(async move { driver.load_object_ddl(&schema, &name, &kind).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(res) = rx.await else { return };
            let _ = this.update_in(cx, |ws, window, cx| match res {
                Ok(ddl) => {
                    let body = format!(
                        "-- Edit source below and run ({}) to recompile; then refresh schema.\n{ddl}\n",
                        ws.shortcut(ShortcutId::RunScript)
                    );
                    ws.open_sql_in_new_tab(&tab_title, body, window, cx);
                }
                Err(err) => {
                    ws.status_notice = Some(format!("Failed to load source: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn open_execute_routine_modal(
        &mut self,
        schema: String,
        name: String,
        kind: String,
        arguments: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        let params = parse_routine_parameters(&arguments);
        let inputs = params
            .iter()
            .map(|p| {
                let placeholder = format!("{} ({})", p.name, p.data_type);
                let default_v = p.default_value.clone().unwrap_or_default();
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(default_v)
                })
            })
            .collect();
        self.exec_routine_schema = schema;
        self.exec_routine_name = name;
        self.exec_routine_kind = kind;
        self.exec_routine_params = params;
        self.exec_routine_inputs = inputs;
        self.modal_stack.push(NativeDialogKind::ExecuteRoutine);
        cx.notify();
    }

    fn build_exec_routine_preview_sql(&self, cx: &App) -> String {
        let engine = self.active_engine();
        let args: Vec<String> = self
            .exec_routine_params
            .iter()
            .zip(self.exec_routine_inputs.iter())
            .map(|(p, inp)| {
                let raw = inp.read(cx).value().trim().to_string();
                if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
                    "NULL".to_string()
                } else {
                    let ty = p.data_type.to_ascii_lowercase();
                    if ty.contains("int")
                        || ty.contains("num")
                        || ty.contains("dec")
                        || ty.contains("float")
                        || ty.contains("double")
                        || ty.contains("real")
                        || ty.contains("bool")
                    {
                        raw
                    } else {
                        sql_literal(&opengrip_core::CellValue::Text(raw.into()), engine)
                    }
                }
            })
            .collect();
        build_execute_routine_sql(
            &self.exec_routine_schema,
            &self.exec_routine_name,
            &self.exec_routine_kind,
            &args,
            engine,
        )
    }

    pub(super) fn render_execute_routine_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preview_sql = self.build_exec_routine_preview_sql(cx);
        let sql_open = preview_sql.clone();
        let sql_run = preview_sql.clone();
        let tab_title = format!("exec_{}.sql", self.exec_routine_name);
        let mut form = v_flex().w_full().gap_2();
        if self.exec_routine_params.is_empty() {
            form = form.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("This routine takes no input parameters."),
            );
        } else {
            for (param, inp) in self
                .exec_routine_params
                .iter()
                .zip(self.exec_routine_inputs.iter())
            {
                form = form.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(140.))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(param.name.clone()),
                        )
                        .child(
                            div()
                                .w(px(90.))
                                .text_xs()
                                .text_color(cx.theme().info)
                                .truncate()
                                .child(param.data_type.clone()),
                        )
                        .child(div().flex_1().child(Input::new(inp).small())),
                );
            }
        }

        v_flex()
            .id("exec-routine-card")
            .size_full()
            .bg(cx.theme().popover)
            .justify_between()
            .overflow_hidden()
            .child(
                v_flex()
                    .id("exec-routine-scroll")
                    .flex_1()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .overflow_y_scroll()
                    .child(form)
                    .child(
                        div()
                            .w_full()
                            .p_2p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(preview_sql),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("exec-rout-console")
                            .secondary()
                            .small()
                            .label("Open in Console")
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.modal_stack.remove(NativeDialogKind::ExecuteRoutine);
                                ws.open_sql_in_new_tab(&tab_title, sql_open.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("exec-rout-run")
                            .primary()
                            .small()
                            .label("▶ Execute")
                            .on_click(cx.listener({
                                let tab_title = format!("exec_{}.sql", self.exec_routine_name);
                                move |ws, _, window, cx| {
                                    ws.modal_stack.remove(NativeDialogKind::ExecuteRoutine);
                                    ws.open_sql_in_new_tab(&tab_title, sql_run.clone(), window, cx);
                                    ws.run_active_tab_smart(cx);
                                }
                            })),
                    ),
            )
    }

    pub(super) fn active_er_diagram(&self) -> ErDiagram {
        let full = ErDiagram::from_schemas(&self.schemas);
        if let Some(ref tbl) = self.er.focus_table
            && self.er.focus_hops > 0
        {
            full.focus_neighbors(tbl, self.er.focus_hops)
        } else {
            full
        }
    }

    pub(super) fn export_er_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let diagram = self.active_er_diagram();
        let svg = diagram.to_svg();
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some("schema-er.svg"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, svg);
            let _ = this.update(cx, |ws, cx| {
                match write_res {
                    Ok(()) => {
                        ws.status_notice = Some(format!("Exported ER SVG to {}", path.display()));
                    }
                    Err(err) => {
                        ws.status_notice = Some(format!("SVG export failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_schema_diff_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.diff_source_idx = self
            .diff_source_idx
            .min(self.connections.len().saturating_sub(1));
        self.diff_target_idx = if self.connections.len() > 1 {
            (self.diff_source_idx + 1) % self.connections.len()
        } else {
            0
        };
        self.modal_stack.push(NativeDialogKind::SchemaDiff);
        self.schema_diff_status = None;
        self.schema_diff_excluded.clear();
        cx.notify();
    }

    pub(super) fn run_schema_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src_entry) = self.connections.get(self.diff_source_idx).cloned() else {
            return;
        };
        let Some(dst_entry) = self.connections.get(self.diff_target_idx).cloned() else {
            return;
        };
        let target_engine = dst_entry.config.engine();
        let src_cfg = src_entry.config.clone();
        let dst_cfg = dst_entry.config.clone();
        let src_driver = src_entry.driver.clone();
        let dst_driver = dst_entry.driver.clone();

        self.is_diffing = true;
        self.schema_diff_status = Some(format!("Comparing {} → {}...", src_cfg.name, dst_cfg.name));
        cx.notify();

        let rx = runtime::spawn_db(async move {
            let s_drv = match src_driver {
                Some(d) => d,
                None => opengrip_drivers::connect(&src_cfg).await?,
            };
            let d_drv = match dst_driver {
                Some(d) => d,
                None => opengrip_drivers::connect(&dst_cfg).await?,
            };
            let s_schemas = s_drv.load_schema().await?;
            let d_schemas = d_drv.load_schema().await?;
            Ok::<_, opengrip_core::DbError>(diff_schemas(&s_schemas, &d_schemas, target_engine))
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_diffing = false;
                match outcome {
                    Ok(diff) => {
                        let count = diff.changes.len();
                        ws.schema_diff_excluded.clear();
                        let sql = diff.render_migration_sql(&ws.schema_diff_excluded);
                        ws.schema_diff_editor.update(cx, |ed, cx| {
                            ed.set_value(sql, window, cx);
                        });
                        ws.schema_diff_status = Some(if count == 0 {
                            "Schemas are identical — 0 differences found.".to_string()
                        } else {
                            format!("Found {count} schema difference(s).")
                        });
                        ws.schema_diff_result = Some(diff);
                    }
                    Err(err) => {
                        ws.schema_diff_status = Some(format!("Schema diff failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_er_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const ER_MAX_RENDERED_EDGES: usize = 350;

        let diagram = match self.er.cached_diagram.as_ref() {
            Some(d) => d.clone(),
            None => self.active_er_diagram(),
        };
        let layout = match self.er.cached_layout.as_ref() {
            Some(l) => l.clone(),
            None => diagram.compute_layered_layout(),
        };
        let node_count = diagram.nodes.len();
        let edge_count = diagram.edges.len();

        let zoom = self.er.zoom.clamp(0.35, 2.0);
        let (pan_x, pan_y) = self.er.pan;
        let lod_compact = zoom < 0.65;

        // Build effective world positions (persisted drag override or auto-layout).
        let mut world_rects: HashMap<String, (f32, f32, f32, f32)> =
            HashMap::with_capacity(layout.nodes.len());
        let mut bare_to_id: HashMap<String, String> = HashMap::with_capacity(layout.nodes.len());
        let mut cols_by_id: HashMap<String, Vec<String>> =
            HashMap::with_capacity(layout.nodes.len());
        for ln in &layout.nodes {
            let (wx, wy) = self
                .er
                .node_overrides
                .get(&ln.table_id)
                .copied()
                .unwrap_or((ln.x, ln.y));
            world_rects.insert(ln.table_id.clone(), (wx, wy, ln.width, ln.height));
            let bare = ln
                .table_id
                .rsplit('.')
                .next()
                .unwrap_or(&ln.table_id)
                .to_ascii_lowercase();
            bare_to_id
                .entry(bare)
                .or_insert_with(|| ln.table_id.clone());
        }
        for n in &diagram.nodes {
            let tid = n.table.qualified_name();
            cols_by_id.insert(
                tid,
                n.table
                    .columns
                    .iter()
                    .take(14)
                    .map(|c| c.name.to_ascii_lowercase())
                    .collect(),
            );
        }

        let resolve_id = |raw: &str| -> Option<String> {
            let low = raw.to_ascii_lowercase();
            if let Some(found) = world_rects.keys().find(|k| k.to_ascii_lowercase() == low) {
                return Some(found.clone());
            }
            let bare = low.rsplit('.').next().unwrap_or(&low);
            bare_to_id.get(bare).cloned()
        };

        // Precompute orthogonal edge polylines in world coordinates using current node positions.
        let mut edge_paths: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
        for edge in diagram.edges.iter().take(ER_MAX_RENDERED_EDGES) {
            let (Some(from_id), Some(to_id)) =
                (resolve_id(&edge.from_table), resolve_id(&edge.to_table))
            else {
                continue;
            };
            let (Some(&(fx, fy, fw, fh)), Some(&(tx, ty, tw, th))) =
                (world_rects.get(&from_id), world_rects.get(&to_id))
            else {
                continue;
            };
            let from_col_y = cols_by_id
                .get(&from_id)
                .and_then(|cols| {
                    cols.iter()
                        .position(|c| c == &edge.from_column.to_ascii_lowercase())
                })
                .map(|i| fy + 44.0 + i as f32 * 20.0)
                .unwrap_or(fy + fh * 0.5);
            let to_col_y = cols_by_id
                .get(&to_id)
                .and_then(|cols| {
                    cols.iter()
                        .position(|c| c == &edge.to_column.to_ascii_lowercase())
                })
                .map(|i| ty + 44.0 + i as f32 * 20.0)
                .unwrap_or(ty + th * 0.5);
            let right_to_left = fx >= tx + tw;
            let sx = if right_to_left { fx } else { fx + fw };
            let ex = if right_to_left { tx + tw } else { tx };
            let mid_x = (sx + ex) * 0.5;
            edge_paths.push((
                vec![
                    (sx, from_col_y),
                    (mid_x, from_col_y),
                    (mid_x, to_col_y),
                    (ex, to_col_y),
                ],
                right_to_left,
            ));
        }

        let edge_color = cx.theme().info.opacity(0.8);
        let minimap_bg = cx.theme().popover.opacity(0.92);
        let minimap_border = cx.theme().border;
        let minimap_node_color = cx.theme().primary.opacity(0.6);
        let minimap_vp_color = cx.theme().warning;
        let canvas_w = layout.canvas_width.max(800.0);
        let canvas_h = layout.canvas_height.max(600.0);
        let mini_rects: Vec<(f32, f32, f32, f32)> = world_rects.values().copied().collect();

        let edge_canvas = canvas(
            move |_bounds, _window, _cx| (),
            move |bounds, _state, window, _cx| {
                for (pts, right_to_left) in &edge_paths {
                    if pts.len() < 2 {
                        continue;
                    }
                    let screen_pts: Vec<Point<Pixels>> = pts
                        .iter()
                        .map(|(wx, wy)| {
                            point(
                                bounds.origin.x + px(wx * zoom + pan_x),
                                bounds.origin.y + px(wy * zoom + pan_y),
                            )
                        })
                        .collect();
                    let mut pb = PathBuilder::stroke(px(1.5));
                    pb.move_to(screen_pts[0]);
                    for pt in &screen_pts[1..] {
                        pb.line_to(*pt);
                    }
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, edge_color);
                    }
                    // Crow's-foot fork at the `from` (many) end
                    let p0 = screen_pts[0];
                    let dir = if *right_to_left { -1.0_f32 } else { 1.0_f32 };
                    let foot = 7.0 * zoom.clamp(0.5, 1.3);
                    let mut cf = PathBuilder::stroke(px(1.3));
                    cf.move_to(point(p0.x + px(dir * foot), p0.y));
                    cf.line_to(point(p0.x, p0.y - px(foot * 0.6)));
                    cf.move_to(point(p0.x + px(dir * foot), p0.y));
                    cf.line_to(point(p0.x, p0.y + px(foot * 0.6)));
                    if let Ok(cf_path) = cf.build() {
                        window.paint_path(cf_path, edge_color);
                    }
                    // Single bar tick at the `to` (one) end
                    let plast = screen_pts[screen_pts.len() - 1];
                    let tick_x = plast.x + px(dir * foot * 0.7);
                    let mut tk = PathBuilder::stroke(px(1.5));
                    tk.move_to(point(tick_x, plast.y - px(foot * 0.6)));
                    tk.line_to(point(tick_x, plast.y + px(foot * 0.6)));
                    if let Ok(tk_path) = tk.build() {
                        window.paint_path(tk_path, edge_color);
                    }
                }
            },
        )
        .size_full();

        let minimap = canvas(
            move |_bounds, _window, _cx| (),
            move |bounds, _state, window, _cx| {
                window.paint_quad(fill(bounds, minimap_bg));
                let mw: f32 = bounds.size.width.into();
                let mh: f32 = bounds.size.height.into();
                let scale = (mw / canvas_w).min(mh / canvas_h) * 0.92;
                let off_x = (mw - canvas_w * scale) * 0.5;
                let off_y = (mh - canvas_h * scale) * 0.5;
                for &(wx, wy, ww, wh) in &mini_rects {
                    let rx = bounds.origin.x + px(off_x + wx * scale);
                    let ry = bounds.origin.y + px(off_y + wy * scale);
                    let rw = px((ww * scale).max(2.0));
                    let rh = px((wh * scale).max(2.0));
                    window.paint_quad(fill(
                        Bounds::new(point(rx, ry), size(rw, rh)),
                        minimap_node_color,
                    ));
                }
                // Current viewport rectangle in world coordinates (assuming ~640x520 viewport)
                let vx = (-pan_x / zoom).max(0.0);
                let vy = (-pan_y / zoom).max(0.0);
                let vw = (640.0 / zoom).min(canvas_w);
                let vh = (520.0 / zoom).min(canvas_h);
                let mut vp = PathBuilder::stroke(px(1.2));
                let x0 = bounds.origin.x + px(off_x + vx * scale);
                let y0 = bounds.origin.y + px(off_y + vy * scale);
                let x1 = x0 + px((vw * scale).max(4.0));
                let y1 = y0 + px((vh * scale).max(4.0));
                vp.move_to(point(x0, y0));
                vp.line_to(point(x1, y0));
                vp.line_to(point(x1, y1));
                vp.line_to(point(x0, y1));
                vp.line_to(point(x0, y0));
                if let Ok(vp_path) = vp.build() {
                    window.paint_path(vp_path, minimap_vp_color);
                }
            },
        )
        .w(px(148.))
        .h(px(96.))
        .rounded_md()
        .border_1()
        .border_color(minimap_border);

        let mut viewport = div()
            .id("er-canvas-viewport")
            .relative()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, ev: &MouseDownEvent, _, _| {
                    ws.er.dragging_pan = Some((ev.position, ws.er.pan));
                    ws.er.drag_moved = false;
                }),
            )
            .on_mouse_move(cx.listener(|ws, ev: &MouseMoveEvent, _, cx| {
                if let Some((ref tid, start_pos, start_world)) = ws.er.dragging_node.clone() {
                    let dx: f32 = (ev.position.x - start_pos.x).into();
                    let dy: f32 = (ev.position.y - start_pos.y).into();
                    if dx.abs() > 3.0 || dy.abs() > 3.0 {
                        ws.er.drag_moved = true;
                    }
                    let z = ws.er.zoom.clamp(0.35, 2.0);
                    let nx = start_world.0 + dx / z;
                    let ny = start_world.1 + dy / z;
                    ws.er.node_overrides.insert(tid.clone(), (nx, ny));
                    cx.notify();
                } else if let Some((start_pos, start_pan)) = ws.er.dragging_pan {
                    let dx: f32 = (ev.position.x - start_pos.x).into();
                    let dy: f32 = (ev.position.y - start_pos.y).into();
                    if dx.abs() > 3.0 || dy.abs() > 3.0 {
                        ws.er.drag_moved = true;
                    }
                    ws.er.pan = (start_pan.0 + dx, start_pan.1 + dy);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    if let Some((tid, _, _)) = ws.er.dragging_node.take()
                        && let Some(&(wx, wy)) = ws.er.node_overrides.get(&tid)
                    {
                        let conn_id = ws.active_connection_id;
                        let _ = ws.store.save_er_node_position(conn_id, &tid, wx, wy);
                    }
                    ws.er.dragging_pan = None;
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|ws, ev: &ScrollEvent, _, cx| {
                let delta_y: f32 = match ev.delta {
                    ScrollDelta::Pixels(p) => p.y.into(),
                    ScrollDelta::Lines(l) => l.y * 24.0,
                };
                if delta_y.abs() < 0.1 {
                    return;
                }
                let old_z = ws.er.zoom.clamp(0.35, 2.0);
                let factor = if delta_y > 0.0 { 1.08 } else { 0.92 };
                let new_z = (old_z * factor).clamp(0.35, 2.0);
                // Keep cursor anchor fixed in world space
                let cx_px: f32 = ev.position.x.into();
                let cy_px: f32 = ev.position.y.into();
                let wx = (cx_px - ws.er.pan.0) / old_z;
                let wy = (cy_px - ws.er.pan.1) / old_z;
                ws.er.zoom = new_z;
                ws.er.pan = (cx_px - wx * new_z, cy_px - wy * new_z);
                cx.notify();
            }))
            .child(div().absolute().inset_0().child(edge_canvas));

        for node in &diagram.nodes {
            let tbl = node.table.clone();
            let focus_qname = tbl.qualified_name();
            let (wx, wy, ww, _) = world_rects
                .get(&focus_qname)
                .copied()
                .unwrap_or((node.x, node.y, 240.0, 120.0));
            let sx = wx * zoom + pan_x;
            let sy = wy * zoom + pan_y;
            let card_w = (ww * zoom).clamp(120.0, 420.0);

            let mut cols = v_flex().w_full().gap_0p5().p_1p5();
            let mut hidden_cols = 0usize;
            for col in node.table.columns.iter().take(14) {
                let is_fk = node.table.foreign_key_for_column(&col.name).is_some();
                if lod_compact && !col.is_primary_key && !is_fk {
                    hidden_cols += 1;
                    continue;
                }
                cols = cols.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .when(col.is_primary_key, |r| {
                                    r.child(
                                        div()
                                            .text_size(px((10.0 * zoom).clamp(8.0, 12.0)))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().warning)
                                            .child("PK"),
                                    )
                                })
                                .when(is_fk, |r| {
                                    r.child(
                                        div()
                                            .text_size(px((10.0 * zoom).clamp(8.0, 12.0)))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().info)
                                            .child("FK"),
                                    )
                                })
                                .child(
                                    div()
                                        .text_size(px((11.0 * zoom).clamp(8.5, 13.0)))
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(col.name.clone()),
                                ),
                        )
                        .when(!lod_compact, |r| {
                            r.child(
                                div()
                                    .text_size(px((10.0 * zoom).clamp(8.0, 11.5)))
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(col.data_type.to_lowercase()),
                            )
                        }),
                );
            }
            if hidden_cols > 0 {
                cols = cols.child(
                    div()
                        .text_size(px(9.))
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("+{hidden_cols} cols")),
                );
            }

            let drag_id = focus_qname.clone();
            let focus_btn_id = focus_qname.clone();
            let card = v_flex()
                .id(SharedString::from(format!("er-card-{focus_qname}")))
                .absolute()
                .left(px(sx))
                .top(px(sy))
                .w(px(card_w))
                .rounded_md()
                .bg(cx.theme().sidebar)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_sm()
                .hover(|s| s.border_color(cx.theme().primary))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                        ws.er.dragging_node = Some((drag_id.clone(), ev.position, (wx, wy)));
                        ws.er.drag_moved = false;
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    if ws.er.drag_moved {
                        return;
                    }
                    ws.modal_stack.remove(NativeDialogKind::ErDiagram);
                    ws.preview_table(&tbl, window, cx);
                }))
                .child(
                    h_flex()
                        .w_full()
                        .px_2()
                        .py_1()
                        .justify_between()
                        .items_center()
                        .bg(cx.theme().tab_bar)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .cursor_grab()
                        .child(
                            div()
                                .text_size(px((11.0 * zoom).clamp(9.0, 13.0)))
                                .font_weight(FontWeight::BOLD)
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(focus_qname.clone()),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "er-focus-{focus_btn_id}"
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .label("Focus")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.er.focus_table = Some(focus_btn_id.clone());
                                        ws.er.focus_hops = ws.er.focus_hops.max(1);
                                        ws.er.pan = (0.0, 0.0);
                                        ws.ensure_er_cache();
                                        cx.stop_propagation();
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(node.table.kind.badge()),
                                ),
                        ),
                )
                .child(cols);
            viewport = viewport.child(card);
        }

        viewport = viewport.child(div().absolute().right_3().bottom_3().child(minimap));

        let mut rel_list = v_flex().w_full().gap_1().p_2();
        if diagram.edges.is_empty() {
            rel_list = rel_list.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No foreign-key relationships detected."),
            );
        } else {
            for (idx, edge) in diagram.edges.iter().take(ER_MAX_RENDERED_EDGES).enumerate() {
                rel_list = rel_list.child(
                    div()
                        .id(SharedString::from(format!("er-edge-{idx}")))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .text_color(cx.theme().info)
                        .child(format!(
                            "{}.{}  ──▶  {}.{}",
                            edge.from_table, edge.from_column, edge.to_table, edge.to_column
                        )),
                );
            }
            if edge_count > ER_MAX_RENDERED_EDGES {
                rel_list = rel_list.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "+ {} more relationships (included in SVG / Mermaid exports)",
                            edge_count - ER_MAX_RENDERED_EDGES
                        )),
                );
            }
        }

        v_flex()
            .id("er-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex().gap_2().items_center().child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{node_count} table(s) · {edge_count} foreign key(s){}",
                                    if lod_compact { " · LOD compact" } else { "" }
                                )),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("er-zoom-out")
                                    .ghost()
                                    .xsmall()
                                    .label("−")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er.zoom = (ws.er.zoom - 0.15).max(0.35);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{:.0}%", zoom * 100.0)),
                            )
                            .child(
                                Button::new("er-zoom-in")
                                    .ghost()
                                    .xsmall()
                                    .label("+")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er.zoom = (ws.er.zoom + 0.15).min(2.0);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-left")
                                    .ghost()
                                    .xsmall()
                                    .label("←")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er.pan.0 += 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-right")
                                    .ghost()
                                    .xsmall()
                                    .label("→")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er.pan.0 -= 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-up")
                                    .ghost()
                                    .xsmall()
                                    .label("↑")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er.pan.1 += 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-down")
                                    .ghost()
                                    .xsmall()
                                    .label("↓")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er.pan.1 -= 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-reset")
                                    .ghost()
                                    .xsmall()
                                    .label("Reset Layout")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er.zoom = 1.0;
                                        ws.er.pan = (0.0, 0.0);
                                        ws.er.node_overrides.clear();
                                        let _ = ws
                                            .store
                                            .clear_er_node_positions(ws.active_connection_id);
                                        cx.notify();
                                    })),
                            )
                            .when_some(self.er.focus_table.clone(), |bar, f_tbl| {
                                let hops = self.er.focus_hops;
                                bar.child(
                                    h_flex()
                                        .gap_0p5()
                                        .items_center()
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().secondary_foreground)
                                                .child(format!("Focus: {f_tbl}")),
                                        )
                                        .child(
                                            Button::new("er-hop-all")
                                                .xsmall()
                                                .when(hops == 0, |b| b.primary())
                                                .when(hops != 0, |b| b.ghost())
                                                .label("All")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.er.focus_hops = 0;
                                                    ws.ensure_er_cache();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("er-hop-1")
                                                .xsmall()
                                                .when(hops == 1, |b| b.primary())
                                                .when(hops != 1, |b| b.ghost())
                                                .label("1-hop")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.er.focus_hops = 1;
                                                    ws.er.pan = (0.0, 0.0);
                                                    ws.ensure_er_cache();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("er-hop-2")
                                                .xsmall()
                                                .when(hops == 2, |b| b.primary())
                                                .when(hops != 2, |b| b.ghost())
                                                .label("2-hop")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.er.focus_hops = 2;
                                                    ws.er.pan = (0.0, 0.0);
                                                    ws.ensure_er_cache();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("er-focus-clear")
                                                .ghost()
                                                .xsmall()
                                                .label("×")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.er.focus_table = None;
                                                    ws.ensure_er_cache();
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            })
                            .child(
                                Button::new("er-copy-mermaid")
                                    .secondary()
                                    .small()
                                    .label("Copy Mermaid")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        let mermaid_src = ws.active_er_diagram().to_mermaid();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            mermaid_src,
                                        ));
                                        ws.status_notice =
                                            Some("Copied Mermaid erDiagram".to_string());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-copy-routed-svg")
                                    .secondary()
                                    .small()
                                    .label("Copy Routed SVG")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        let svg = ws.active_er_diagram().to_routed_svg();
                                        cx.write_to_clipboard(ClipboardItem::new_string(svg));
                                        ws.status_notice = Some(
                                            "Copied layered orthogonal-routed ER SVG".to_string(),
                                        );
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-export-svg")
                                    .primary()
                                    .small()
                                    .label("Export SVG...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.export_er_svg(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(viewport)
                    .child(
                        v_flex()
                            .w(px(260.))
                            .h_full()
                            .flex_shrink_0()
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child("FOREIGN KEY RELATIONSHIPS"),
                            )
                            .child(
                                v_flex()
                                    .id("er-rel-scroll")
                                    .flex_1()
                                    .w_full()
                                    .overflow_y_scroll()
                                    .child(rel_list),
                            ),
                    ),
            )
    }

    pub(super) fn render_ddl_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self
            .ddl_object_title
            .clone()
            .or_else(|| self.ddl_table.as_ref().map(TableInfo::qualified_name))
            .unwrap_or_else(|| "Object".to_string());
        let is_table = self
            .ddl_table
            .as_ref()
            .is_some_and(|t| t.kind == opengrip_core::TableKind::Table);

        v_flex()
            .id("ddl-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(title.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("ddl-copy")
                                    .ghost()
                                    .small()
                                    .label("Copy DDL")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        let txt = ws.ddl_editor.read(cx).value().to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                        ws.status_notice = Some("Copied DDL".to_string());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ddl-open-tab")
                                    .secondary()
                                    .small()
                                    .label("Open in Tab")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        let txt = ws.ddl_editor.read(cx).value().to_string();
                                        ws.modal_stack.remove(NativeDialogKind::Ddl);
                                        ws.open_sql_in_new_tab(
                                            format!("ddl_{title}.sql"),
                                            txt,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                div().flex_1().w_full().p_2().overflow_hidden().child(
                    Editor::new(&self.ddl_editor)
                        .readonly(true)
                        .bordered(true)
                        .h(relative(1.)),
                ),
            )
            .when(is_table, |card| {
                card.child(
                    h_flex()
                        .w_full()
                        .px_3()
                        .py_2p5()
                        .gap_2()
                        .items_center()
                        .bg(cx.theme().status_bar)
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground)
                                .child("Add Column:"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.ddl_add_col_name).small()),
                        )
                        .child(
                            div()
                                .w(px(160.))
                                .child(Input::new(&self.ddl_add_col_type).small()),
                        )
                        .child(
                            Button::new("ddl-gen-alter")
                                .primary()
                                .small()
                                .label("Generate ALTER SQL")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.stage_add_column_from_ddl(window, cx);
                                })),
                        ),
                )
            })
    }

    pub(super) fn render_schema_diff_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let src_name = self
            .connections
            .get(self.diff_source_idx)
            .map(|c| c.config.name.clone())
            .unwrap_or_else(|| "None".to_string());
        let dst_name = self
            .connections
            .get(self.diff_target_idx)
            .map(|c| c.config.name.clone())
            .unwrap_or_else(|| "None".to_string());
        let conn_count = self.connections.len();

        let mut change_rows = v_flex().w_full().gap_1().p_2();
        if let Some(diff) = &self.schema_diff_result {
            if diff.is_empty() {
                change_rows = change_rows.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().success)
                        .child("✓ Schemas match — no migration changes needed."),
                );
            } else {
                for (i, ch) in diff.changes.iter().enumerate() {
                    let summary = ch.summary();
                    let included = !self.schema_diff_excluded.contains(&i);
                    let color = if !included {
                        cx.theme().muted_foreground
                    } else if summary.starts_with('+') {
                        cx.theme().success
                    } else if summary.starts_with('-') {
                        cx.theme().danger
                    } else {
                        cx.theme().warning
                    };
                    change_rows = change_rows.child(
                        h_flex()
                            .id(SharedString::from(format!("diff-ch-{i}")))
                            .w_full()
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                if !ws.schema_diff_excluded.remove(&i) {
                                    ws.schema_diff_excluded.insert(i);
                                }
                                if let Some(ref diff) = ws.schema_diff_result {
                                    let sql = diff.render_migration_sql(&ws.schema_diff_excluded);
                                    ws.schema_diff_editor.update(cx, |ed, cx| {
                                        ed.set_value(sql, window, cx);
                                    });
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if included {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if included { "☑" } else { "☐" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(color)
                                    .truncate()
                                    .child(summary),
                            ),
                    );
                }
            }
        } else {
            change_rows = change_rows.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Pick a Source (Desired) and Target (Current) connection, then click Compare."),
            );
        }

        v_flex()
            .id("schema-diff-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("sdiff-src")
                                    .secondary()
                                    .small()
                                    .label(format!("Source: {src_name}"))
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if conn_count > 0 {
                                            ws.diff_source_idx =
                                                (ws.diff_source_idx + 1) % conn_count;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("sdiff-swap")
                                    .ghost()
                                    .xsmall()
                                    .label("⇄")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        std::mem::swap(
                                            &mut ws.diff_source_idx,
                                            &mut ws.diff_target_idx,
                                        );
                                        ws.schema_diff_excluded.clear();
                                        ws.run_schema_diff(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("sdiff-dst")
                                    .secondary()
                                    .small()
                                    .label(format!("Target: {dst_name}"))
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if conn_count > 0 {
                                            ws.diff_target_idx =
                                                (ws.diff_target_idx + 1) % conn_count;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        Button::new("sdiff-run")
                            .primary()
                            .small()
                            .label(if self.is_diffing {
                                "Comparing..."
                            } else {
                                "Compare Schemas"
                            })
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.run_schema_diff(window, cx);
                            })),
                    ),
            )
            .when_some(self.schema_diff_status.clone(), |card, st| {
                card.child(
                    div()
                        .w_full()
                        .px_4()
                        .py_1p5()
                        .bg(cx.theme().tab_bar)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(st),
                )
            })
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .id("sdiff-changes-scroll")
                            .w(px(280.))
                            .h_full()
                            .flex_shrink_0()
                            .overflow_y_scroll()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(change_rows),
                    )
                    .child(
                        div().flex_1().h_full().p_2().overflow_hidden().child(
                            Editor::new(&self.schema_diff_editor)
                                .readonly(true)
                                .bordered(true)
                                .h(relative(1.)),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .justify_end()
                    .gap_2()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("sdiff-copy")
                            .ghost()
                            .small()
                            .label("Copy Migration SQL")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                let txt = ws.schema_diff_editor.read(cx).value().to_string();
                                cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                ws.status_notice = Some("Copied migration SQL".to_string());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("sdiff-open-tab")
                            .primary()
                            .small()
                            .label("Open in New SQL Tab")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                let txt = ws.schema_diff_editor.read(cx).value().to_string();
                                ws.modal_stack.remove(NativeDialogKind::SchemaDiff);
                                ws.open_sql_in_new_tab("migration.sql", txt, window, cx);
                            })),
                    ),
            )
    }

    pub(super) fn open_transfer_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.detected_datagrip_dirs = detect_datagrip_dirs();
        self.transfer_status = None;
        self.modal_stack.push(NativeDialogKind::Transfer);
        cx.notify();
    }

    pub(super) fn render_transfer_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let exportable_count = self.exportable_connections().len();

        let mut dg_list = v_flex().w_full().gap_1p5();
        if self.detected_datagrip_dirs.is_empty() {
            dg_list = dg_list.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No local JetBrains DataGrip config directories auto-detected — browse for dataSources.xml or a DataGrip folder below."),
            );
        } else {
            for detected in &self.detected_datagrip_dirs {
                let path_for_import = detected.path.clone();
                let meta = format!(
                    "{} dataSources.xml{}",
                    detected.data_sources_count,
                    if detected.consoles_dir_exists {
                        " · consoles folder found"
                    } else {
                        ""
                    }
                );
                dg_list = dg_list.child(
                    h_flex()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child(detected.label.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(meta),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("imp-dg-{}", detected.label)))
                                .primary()
                                .xsmall()
                                .label("Import")
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.import_datagrip_from_path(
                                        path_for_import.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }

        v_flex()
            .id("transfer-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Share connections via JSON or clipboard, or import DataGrip data sources + SQL consoles"),
                    ),
            )
            .child(
                v_flex()
                    .id("transfer-modal-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_4()
                    .gap_3p5()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(format!(
                                        "Export Saved Connections ({exportable_count})"
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Passwords and SSH secrets are always redacted and never exported."),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("export-conns-file")
                                            .secondary()
                                            .small()
                                            .label("Export to JSON File...")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.export_connections_to_file(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("export-conns-clip")
                                            .secondary()
                                            .small()
                                            .label("Copy JSON to Clipboard")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.copy_connections_to_clipboard(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Import Connections (OpenGrip JSON)"),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("import-conns-file")
                                            .secondary()
                                            .small()
                                            .label("Import from JSON File...")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.import_connections_from_file(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("import-conns-clip")
                                            .secondary()
                                            .small()
                                            .label("Import from Clipboard")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.import_connections_from_clipboard(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Import from JetBrains DataGrip (Connections + Consoles)"),
                            )
                            .child(dg_list)
                            .child(
                                h_flex().gap_2().child(
                                    Button::new("browse-datagrip")
                                        .primary()
                                        .small()
                                        .label("Choose dataSources.xml or DataGrip Folder...")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.browse_and_import_datagrip(window, cx);
                                        })),
                                ),
                            ),
                    )
                    .when_some(self.transfer_status.clone(), |this, status| {
                        let (bg, fg, msg) = match status {
                            Ok(m) => (cx.theme().success.opacity(0.15), cx.theme().success, m),
                            Err(e) => (cx.theme().danger.opacity(0.15), cx.theme().danger, e),
                        };
                        this.child(
                            div()
                                .w_full()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(bg)
                                .text_xs()
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
    }

    fn collect_data_compare_sources(&self) -> Vec<(String, EngineKind, StatementResult)> {
        let mut out = Vec::new();
        for tab in &self.tabs {
            let tab_eng = self
                .connection_by_id(tab.connection_id)
                .map(|c| c.config.engine())
                .unwrap_or_else(|| self.active_engine());
            let conn_name = self
                .connection_by_id(tab.connection_id)
                .map(|c| c.config.name.clone())
                .unwrap_or_else(|| "Tab".to_string());
            for r in &tab.results {
                if r.query_result().is_some_and(|q| !q.columns.is_empty()) {
                    out.push((
                        format!("{conn_name} · {} · {}", tab.title, r.label),
                        tab_eng,
                        r.clone(),
                    ));
                }
            }
        }
        out
    }

    pub(super) fn open_data_compare_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.modal_stack.push(NativeDialogKind::DataCompare);
        let sources = self.collect_data_compare_sources();
        self.data_compare_left_idx = 0;
        self.data_compare_right_idx = 1.min(sources.len().saturating_sub(1));
        self.data_compare_direction = CompareDirection::LeftToRight;
        self.data_compare_filter = 0;
        self.data_compare_show_sql = false;
        self.data_compare_key_cols.clear();
        if let Some((_, _, sr)) = sources.get(self.data_compare_left_idx)
            && let Some(tbl) = sr.resolved_table()
        {
            self.data_compare_key_cols = tbl
                .columns
                .iter()
                .filter(|c| c.is_primary_key)
                .map(|c| c.name.clone())
                .collect();
        }
        self.recompute_data_compare();
        cx.notify();
    }

    pub(super) fn recompute_data_compare(&mut self) {
        let sources = self.collect_data_compare_sources();
        let Some((_, _, left_sr)) = sources.get(self.data_compare_left_idx) else {
            self.data_compare_result = None;
            return;
        };
        let Some((_, right_engine, right_sr)) = sources.get(self.data_compare_right_idx) else {
            self.data_compare_result = None;
            return;
        };
        let (Some(left), Some(right)) = (left_sr.query_result(), right_sr.query_result()) else {
            self.data_compare_result = None;
            return;
        };
        let (schema, table) = right_sr
            .resolved_table()
            .or_else(|| left_sr.resolved_table())
            .map(|t| (t.schema.as_str(), t.name.as_str()))
            .unwrap_or(("main", "target_table"));
        let opts = CompareOptions {
            key_columns: self.data_compare_key_cols.clone(),
            loose_equality: self.data_compare_loose,
            direction: self.data_compare_direction,
        };
        let diff =
            compare_query_results_with_options(left, right, &opts, schema, table, *right_engine);
        self.data_compare_selected = (0..diff.entries.len()).collect();
        self.data_compare_result = Some(diff);
    }

    pub(super) fn render_data_compare_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sources = self.collect_data_compare_sources();
        let total = sources.len();
        let left_name = sources
            .get(self.data_compare_left_idx)
            .map(|(lbl, _, sr)| {
                let rows = sr.query_result().map(|q| q.rows.len()).unwrap_or(0);
                format!("{lbl} ({rows})")
            })
            .unwrap_or_else(|| "None".to_string());
        let right_name = sources
            .get(self.data_compare_right_idx)
            .map(|(lbl, _, sr)| {
                let rows = sr.query_result().map(|q| q.rows.len()).unwrap_or(0);
                format!("{lbl} ({rows})")
            })
            .unwrap_or_else(|| "None".to_string());
        let available_cols: Vec<String> = sources
            .get(self.data_compare_left_idx)
            .and_then(|(_, _, sr)| sr.query_result())
            .map(|q| q.columns.iter().map(|c| c.name.clone()).collect())
            .unwrap_or_default();

        let mut diff_list = v_flex().w_full().gap_1();
        let mut sync_sql = String::new();
        let mut summary =
            "Run or pin at least 2 query results across any tab/connection to compare rows."
                .to_string();

        if let Some(diff) = &self.data_compare_result {
            sync_sql = generate_sync_sql_for_selection(
                diff,
                Some(&self.data_compare_selected),
                self.data_compare_direction,
            );
            let dup_note = if diff.duplicate_left_keys > 0 || diff.duplicate_right_keys > 0 {
                format!(
                    " · ⚠ dup keys ({}/{})",
                    diff.duplicate_left_keys, diff.duplicate_right_keys
                )
            } else {
                String::new()
            };
            summary = format!(
                "Keys: {} · +{} added · −{} removed · ~{} modified · {} unchanged · {}/{} selected{dup_note}",
                diff.key_column,
                diff.added_count(),
                diff.removed_count(),
                diff.modified_count(),
                diff.unchanged_count,
                self.data_compare_selected.len(),
                diff.entries.len()
            );
            let filtered: Vec<(usize, &opengrip_sql::RowDiffEntry)> = diff
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| match self.data_compare_filter {
                    1 => matches!(e.kind, RowDiffKind::Added),
                    2 => matches!(e.kind, RowDiffKind::Modified { .. }),
                    3 => matches!(e.kind, RowDiffKind::Removed),
                    _ => true,
                })
                .collect();
            if filtered.is_empty() {
                diff_list = diff_list.child(
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(cx.theme().success)
                        .child("✓ No matching row differences."),
                );
            } else {
                for (eidx, entry) in filtered {
                    let is_checked = self.data_compare_selected.contains(&eidx);
                    let (badge, color) = match &entry.kind {
                        RowDiffKind::Added => ("+ ADD", cx.theme().success),
                        RowDiffKind::Removed => ("− DEL", cx.theme().danger),
                        RowDiffKind::Modified { .. } => ("~ MOD", cx.theme().warning),
                    };
                    let detail = match &entry.kind {
                        RowDiffKind::Modified { changed_cols } => {
                            let l = entry.left_row.as_deref().unwrap_or(&[]);
                            let r = entry.right_row.as_deref().unwrap_or(&[]);
                            changed_cols
                                .iter()
                                .take(6)
                                .map(|&ci| {
                                    let cname =
                                        diff.columns.get(ci).map(String::as_str).unwrap_or("col");
                                    let lv = l
                                        .get(ci)
                                        .map(CellValue::display_text)
                                        .unwrap_or_else(|| "NULL".into());
                                    let rv = r
                                        .get(ci)
                                        .map(CellValue::display_text)
                                        .unwrap_or_else(|| "NULL".into());
                                    format!("{cname}: {rv} → {lv}")
                                })
                                .collect::<Vec<_>>()
                                .join(" · ")
                        }
                        _ => entry
                            .left_row
                            .as_ref()
                            .or(entry.right_row.as_ref())
                            .map(|r| {
                                r.iter()
                                    .take(5)
                                    .map(CellValue::display_text)
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            })
                            .unwrap_or_default(),
                    };
                    diff_list = diff_list.child(
                        h_flex()
                            .id(SharedString::from(format!("dc-row-{eidx}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(cx.theme().sidebar)
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if !ws.data_compare_selected.remove(&eidx) {
                                    ws.data_compare_selected.insert(eidx);
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(16.))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if is_checked {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if is_checked { "☑" } else { "☐" }),
                            )
                            .child(
                                div()
                                    .w(px(52.))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(color)
                                    .child(badge),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(format!("key={}", entry.key)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(detail),
                            ),
                    );
                }
            }
        }

        let dir_label = match self.data_compare_direction {
            CompareDirection::LeftToRight => "Sync: Source → Target",
            CompareDirection::RightToLeft => "Sync: Target → Source",
        };
        let active_filter = self.data_compare_filter;

        v_flex()
            .id("data-compare-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(summary),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("dc-loose-toggle")
                                    .xsmall()
                                    .when(self.data_compare_loose, |b| b.primary())
                                    .when(!self.data_compare_loose, |b| b.ghost())
                                    .label("Loose Types")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.data_compare_loose = !ws.data_compare_loose;
                                        ws.recompute_data_compare();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("dc-swap-dir")
                                    .secondary()
                                    .xsmall()
                                    .label(format!("⇄ {dir_label}"))
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.data_compare_direction = match ws.data_compare_direction
                                        {
                                            CompareDirection::LeftToRight => {
                                                CompareDirection::RightToLeft
                                            }
                                            CompareDirection::RightToLeft => {
                                                CompareDirection::LeftToRight
                                            }
                                        };
                                        ws.recompute_data_compare();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("dc-cycle-left")
                            .secondary()
                            .xsmall()
                            .label(format!("Source: {left_name}"))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if total > 0 {
                                    ws.data_compare_left_idx =
                                        (ws.data_compare_left_idx + 1) % total;
                                    ws.data_compare_key_cols.clear();
                                    ws.recompute_data_compare();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("vs"),
                    )
                    .child(
                        Button::new("dc-cycle-right")
                            .secondary()
                            .xsmall()
                            .label(format!("Target: {right_name}"))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if total > 0 {
                                    ws.data_compare_right_idx =
                                        (ws.data_compare_right_idx + 1) % total;
                                    ws.recompute_data_compare();
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .when(!available_cols.is_empty(), |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .py_1p5()
                        .gap_1()
                        .flex_wrap()
                        .items_center()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child("Key Columns:"),
                        )
                        .children(available_cols.into_iter().take(16).map(|cname| {
                            let is_key = self
                                .data_compare_key_cols
                                .iter()
                                .any(|k| k.eq_ignore_ascii_case(&cname));
                            let c_toggle = cname.clone();
                            Button::new(SharedString::from(format!("dc-key-{cname}")))
                                .xsmall()
                                .when(is_key, |b| b.primary())
                                .when(!is_key, |b| b.ghost())
                                .label(cname)
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    if let Some(pos) = ws
                                        .data_compare_key_cols
                                        .iter()
                                        .position(|k| k.eq_ignore_ascii_case(&c_toggle))
                                    {
                                        ws.data_compare_key_cols.remove(pos);
                                    } else {
                                        ws.data_compare_key_cols.push(c_toggle.clone());
                                    }
                                    ws.recompute_data_compare();
                                    cx.notify();
                                }))
                        })),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(
                        [
                            (0u8, "All"),
                            (1u8, "Added"),
                            (2u8, "Modified"),
                            (3u8, "Removed"),
                        ]
                        .into_iter()
                        .map(|(fidx, lbl)| {
                            Button::new(SharedString::from(format!("dc-flt-{fidx}")))
                                .xsmall()
                                .when(active_filter == fidx, |b| b.primary())
                                .when(active_filter != fidx, |b| b.ghost())
                                .label(lbl)
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.data_compare_filter = fidx;
                                    cx.notify();
                                }))
                        }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("dc-sel-all")
                            .ghost()
                            .xsmall()
                            .label("Select All")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                if let Some(ref d) = ws.data_compare_result {
                                    ws.data_compare_selected = (0..d.entries.len()).collect();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("dc-sel-none")
                            .ghost()
                            .xsmall()
                            .label("None")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.data_compare_selected.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("data-compare-scroll")
                    .flex_1()
                    .w_full()
                    .p_3()
                    .overflow_y_scroll()
                    .child(if self.data_compare_show_sql {
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(sync_sql.clone())
                            .into_any_element()
                    } else {
                        diff_list.into_any_element()
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("dc-toggle-sql")
                            .ghost()
                            .small()
                            .label(if self.data_compare_show_sql {
                                "Show Row Diff"
                            } else {
                                "Preview Sync SQL"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.data_compare_show_sql = !ws.data_compare_show_sql;
                                cx.notify();
                            })),
                    )
                    .when(!sync_sql.is_empty(), |row| {
                        let sql_open = sync_sql.clone();
                        row.child(
                            Button::new("dc-open-sync-sql")
                                .primary()
                                .small()
                                .label("Open Sync SQL in Console")
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.modal_stack.remove(NativeDialogKind::DataCompare);
                                    ws.open_sql_in_new_tab(
                                        "data_sync.sql".to_string(),
                                        sql_open.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
    }

    pub(super) fn open_db_search_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.modal_stack.push(NativeDialogKind::DbSearch);
        self.db_search_input.update(cx, |inp, cx| {
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn render_db_search_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.db_search_input.read(cx).value().to_string();
        let hits = search_schema_objects(&self.schemas, &query, 60);
        let match_count = hits.len();

        let mut results_list = v_flex().w_full().gap_1();
        for hit in hits {
            match hit {
                SchemaSearchHit::Table(tbl) => {
                    let kind_label = tbl.kind.badge();
                    let qname = tbl.qualified_name();
                    let col_count = tbl.columns.len();
                    results_list = results_list.child(
                        h_flex()
                            .id(SharedString::from(format!("dbs-tbl-{qname}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .justify_between()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.modal_stack.remove(NativeDialogKind::DbSearch);
                                ws.preview_table(&tbl, window, cx);
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().primary)
                                            .child(kind_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(qname),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{col_count} cols")),
                            ),
                    );
                }
                SchemaSearchHit::Column {
                    table,
                    col_name,
                    data_type,
                } => {
                    let qname = table.qualified_name();
                    let tbl_name = table.name.clone();
                    results_list = results_list.child(
                        h_flex()
                            .id(SharedString::from(format!("dbs-col-{qname}-{col_name}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .justify_between()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.modal_stack.remove(NativeDialogKind::DbSearch);
                                ws.preview_table(&table, window, cx);
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().info)
                                            .child("COL"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(format!("{tbl_name}.{col_name}")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(data_type.to_lowercase()),
                            ),
                    );
                }
                SchemaSearchHit::Index {
                    schema,
                    table_name,
                    index_name,
                } => {
                    let display_idx = index_name.clone();
                    results_list = results_list.child(
                        h_flex()
                            .id(SharedString::from(format!("dbs-ix-{index_name}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .justify_between()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.modal_stack.remove(NativeDialogKind::DbSearch);
                                ws.open_object_ddl_modal(
                                    schema.clone(),
                                    index_name.clone(),
                                    "INDEX".into(),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().success)
                                            .child("IDX"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(display_idx),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(table_name),
                            ),
                    );
                }
                SchemaSearchHit::Routine { schema, name, kind } => {
                    let display_kind = kind.clone();
                    let display_label = format!("{schema}.{name}");
                    results_list = results_list.child(
                        h_flex()
                            .id(SharedString::from(format!("dbs-rout-{schema}-{name}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .justify_between()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.modal_stack.remove(NativeDialogKind::DbSearch);
                                ws.open_object_ddl_modal(
                                    schema.clone(),
                                    name.clone(),
                                    kind.clone(),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().warning)
                                            .child(display_kind),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(display_label),
                                    ),
                            ),
                    );
                }
            }
        }

        if match_count == 0 {
            results_list = results_list.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching database objects found."),
            );
        }

        v_flex()
            .id("db-search-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_3p5()
                    .py_2p5()
                    .gap_2p5()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.db_search_input).small()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{match_count} hits")),
                    ),
            )
            .child(
                v_flex()
                    .id("db-search-scroll")
                    .flex_1()
                    .w_full()
                    .p_2()
                    .overflow_y_scroll()
                    .child(results_list),
            )
    }

    pub(super) fn build_designer_ddl(&self, cx: &App) -> String {
        let name = self.designer.table_name.read(cx).value().to_string();
        build_designer_ddl_pure(
            self.active_engine(),
            self.designer.alter_target.as_ref(),
            &self.designer.alter_ops,
            self.active_schema.as_deref(),
            &name,
            &self.designer.columns,
        )
    }

    pub(super) fn render_table_designer_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ddl_preview = self.build_designer_ddl(cx);
        let tab = self.designer.tab;
        let is_alter = self.designer.alter_target.is_some();

        let tab_bar = h_flex()
            .w_full()
            .gap_1()
            .pb_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(
                [
                    (DesignerTab::Columns, "Columns"),
                    (DesignerTab::ForeignKeys, "Foreign Keys"),
                    (DesignerTab::Indexes, "Indexes"),
                    (DesignerTab::Constraints, "Constraints"),
                ]
                .into_iter()
                .map(|(dt, label)| {
                    Button::new(SharedString::from(format!("des-tab-{label}")))
                        .xsmall()
                        .with_variant(if tab == dt {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .label(label)
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.designer.tab = dt;
                            cx.notify();
                        }))
                }),
            );

        let body_section = match tab {
            DesignerTab::Columns => {
                let mut col_rows = v_flex().w_full().gap_1();
                for (idx, col) in self.designer.columns.iter().enumerate() {
                    let is_editing = self.designer.edit_col_idx == Some(idx);
                    let pk_tag = if col.is_pk { "PK" } else { "" };
                    let nn_tag = if !col.nullable { "NOT NULL" } else { "NULL" };
                    let col_c = col.clone();
                    col_rows =
                        col_rows.child(
                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .bg(if is_editing {
                                    cx.theme().primary.opacity(0.16)
                                } else {
                                    cx.theme().sidebar
                                })
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().foreground)
                                                .child(match col.original_name.as_deref() {
                                                    Some(orig)
                                                        if !orig
                                                            .eq_ignore_ascii_case(&col.name) =>
                                                    {
                                                        format!("{orig} → {}", col.name)
                                                    }
                                                    _ => col.name.clone(),
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().info)
                                                .child(col.data_type.clone()),
                                        )
                                        .when(!col.default_val.trim().is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(format!(
                                                        "DEFAULT {}",
                                                        col.default_val.trim()
                                                    )),
                                            )
                                        })
                                        .when(!pk_tag.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(cx.theme().warning)
                                                    .child(pk_tag),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(nn_tag),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "des-edit-col-{idx}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("Edit")
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.designer.edit_col_idx = Some(idx);
                                                ws.designer.col_pk = col_c.is_pk;
                                                ws.designer.col_nullable = col_c.nullable;
                                                ws.designer.col_name.update(cx, |i, cx| {
                                                    i.set_value(col_c.name.clone(), window, cx)
                                                });
                                                ws.designer.col_type.update(cx, |i, cx| {
                                                    i.set_value(col_c.data_type.clone(), window, cx)
                                                });
                                                ws.designer.col_default.update(cx, |i, cx| {
                                                    i.set_value(
                                                        col_c.default_val.clone(),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "des-del-col-{idx}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("×")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                if idx < ws.designer.columns.len() {
                                                    ws.designer.columns.remove(idx);
                                                    if ws.designer.edit_col_idx == Some(idx) {
                                                        ws.designer.edit_col_idx = None;
                                                    }
                                                    cx.notify();
                                                }
                                            })),
                                        ),
                                ),
                        );
                }

                let editing = self.designer.edit_col_idx.is_some();
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer.col_name).small()),
                            )
                            .child(
                                div()
                                    .w(px(140.))
                                    .child(Input::new(&self.designer.col_type).small()),
                            )
                            .child(
                                div()
                                    .w(px(120.))
                                    .child(Input::new(&self.designer.col_default).small()),
                            )
                            .child(
                                Button::new("des-toggle-pk")
                                    .xsmall()
                                    .with_variant(if self.designer.col_pk {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("PK")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer.col_pk = !ws.designer.col_pk;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("des-toggle-nn")
                                    .xsmall()
                                    .with_variant(if !self.designer.col_nullable {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("NN")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer.col_nullable = !ws.designer.col_nullable;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("des-add-col")
                                    .primary()
                                    .small()
                                    .label(if editing { "Update" } else { "+ Add" })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let name = ws
                                            .designer
                                            .col_name
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let dtype = ws
                                            .designer
                                            .col_type
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let def = ws
                                            .designer
                                            .col_default
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !name.is_empty() && !dtype.is_empty() {
                                            if let Some(eidx) = ws.designer.edit_col_idx.take()
                                                && let Some(slot) =
                                                    ws.designer.columns.get_mut(eidx)
                                            {
                                                slot.name = name;
                                                slot.data_type = dtype;
                                                slot.is_pk = ws.designer.col_pk;
                                                slot.nullable = ws.designer.col_nullable;
                                                slot.default_val = def;
                                            } else {
                                                ws.designer.columns.push(DesignerColumn {
                                                    original_name: None,
                                                    name,
                                                    data_type: dtype,
                                                    is_pk: ws.designer.col_pk,
                                                    nullable: ws.designer.col_nullable,
                                                    default_val: def,
                                                });
                                            }
                                            ws.designer.col_pk = false;
                                            ws.designer
                                                .col_name
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            ws.designer
                                                .col_default
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("designer-cols-scroll")
                            .w_full()
                            .max_h(px(160.))
                            .overflow_y_scroll()
                            .child(col_rows),
                    )
                    .into_any_element()
            }
            DesignerTab::ForeignKeys => {
                let mut rows = v_flex().w_full().gap_1();
                if let Some(ref orig) = self.designer.alter_target {
                    for fk in &orig.foreign_keys {
                        let cname = format!("fk_{}_{}", orig.name, fk.column);
                        rows = rows.child(
                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .bg(cx.theme().sidebar)
                                .justify_between()
                                .child(div().text_xs().text_color(cx.theme().foreground).child(
                                    format!(
                                        "{} → {}{}.{}",
                                        fk.column,
                                        if fk.target_schema.is_empty() {
                                            String::new()
                                        } else {
                                            format!("{}.", fk.target_schema)
                                        },
                                        fk.target_table,
                                        fk.target_column
                                    ),
                                ))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "des-drop-fk-{}",
                                        fk.column
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .label("Drop")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.designer.alter_ops.push(AlterTableOp::DropConstraint {
                                            constraint_name: cname.clone(),
                                        });
                                        cx.notify();
                                    })),
                                ),
                        );
                    }
                }
                for (i, op) in self.designer.alter_ops.iter().enumerate() {
                    if let AlterTableOp::AddForeignKey {
                        constraint_name,
                        column,
                        target_table,
                        target_column,
                    } = op
                    {
                        rows = rows.child(
                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .bg(cx.theme().info.opacity(0.12))
                                .justify_between()
                                .child(div().text_xs().text_color(cx.theme().info).child(format!(
                                    "+ {constraint_name}: {column} → {target_table}.{target_column}"
                                )))
                                .child(
                                    Button::new(SharedString::from(format!("des-rm-fk-{i}")))
                                        .ghost()
                                        .xsmall()
                                        .label("×")
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            if i < ws.designer.alter_ops.len() {
                                                ws.designer.alter_ops.remove(i);
                                                cx.notify();
                                            }
                                        })),
                                ),
                        );
                    }
                }
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer.fk_col).small()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer.fk_target_table).small()),
                            )
                            .child(
                                div()
                                    .w(px(110.))
                                    .child(Input::new(&self.designer.fk_target_col).small()),
                            )
                            .child(
                                Button::new("des-add-fk")
                                    .primary()
                                    .small()
                                    .label("+ FK")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let col =
                                            ws.designer.fk_col.read(cx).value().trim().to_string();
                                        let ttbl = ws
                                            .designer
                                            .fk_target_table
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let tcol = ws
                                            .designer
                                            .fk_target_col
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !col.is_empty() && !ttbl.is_empty() && !tcol.is_empty() {
                                            let tname = ws
                                                .designer
                                                .table_name
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            ws.designer.alter_ops.push(
                                                AlterTableOp::AddForeignKey {
                                                    constraint_name: format!("fk_{tname}_{col}"),
                                                    column: col,
                                                    target_table: ttbl,
                                                    target_column: tcol,
                                                },
                                            );
                                            ws.designer
                                                .fk_col
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            ws.designer
                                                .fk_target_table
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("designer-fks-scroll")
                            .w_full()
                            .max_h(px(150.))
                            .overflow_y_scroll()
                            .child(rows),
                    )
                    .into_any_element()
            }
            DesignerTab::Indexes => {
                let mut rows = v_flex().w_full().gap_1();
                if let Some(ref orig) = self.designer.alter_target {
                    for ix in &orig.indexes {
                        let iname = ix.name.clone();
                        rows =
                            rows.child(
                                h_flex()
                                    .w_full()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(cx.theme().sidebar)
                                    .justify_between()
                                    .child(div().text_xs().text_color(cx.theme().foreground).child(
                                        format!(
                                            "{} ({}){}",
                                            ix.name,
                                            ix.columns.join(", "),
                                            if ix.is_unique { " [UNIQUE]" } else { "" }
                                        ),
                                    ))
                                    .when(!ix.is_primary, |r| {
                                        r.child(
                                            Button::new(SharedString::from(format!(
                                                "des-drop-idx-{}",
                                                ix.name
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("Drop")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.designer.alter_ops.push(
                                                    AlterTableOp::DropIndex {
                                                        index_name: iname.clone(),
                                                    },
                                                );
                                                cx.notify();
                                            })),
                                        )
                                    }),
                            );
                    }
                }
                for (i, op) in self.designer.alter_ops.iter().enumerate() {
                    if let AlterTableOp::AddIndex {
                        index_name,
                        columns: icols,
                        unique,
                    } = op
                    {
                        rows = rows.child(
                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .bg(cx.theme().info.opacity(0.12))
                                .justify_between()
                                .child(div().text_xs().text_color(cx.theme().info).child(format!(
                                    "+ {}{} ({})",
                                    if *unique { "UNIQUE " } else { "" },
                                    index_name,
                                    icols.join(", ")
                                )))
                                .child(
                                    Button::new(SharedString::from(format!("des-rm-idx-{i}")))
                                        .ghost()
                                        .xsmall()
                                        .label("×")
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            if i < ws.designer.alter_ops.len() {
                                                ws.designer.alter_ops.remove(i);
                                                cx.notify();
                                            }
                                        })),
                                ),
                        );
                    }
                }
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .w(px(160.))
                                    .child(Input::new(&self.designer.idx_name).small()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer.idx_cols).small()),
                            )
                            .child(
                                Button::new("des-idx-uniq")
                                    .xsmall()
                                    .with_variant(if self.designer.idx_unique {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("UNIQUE")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer.idx_unique = !ws.designer.idx_unique;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("des-add-idx")
                                    .primary()
                                    .small()
                                    .label("+ Index")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let iname = ws
                                            .designer
                                            .idx_name
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let cols: Vec<String> = ws
                                            .designer
                                            .idx_cols
                                            .read(cx)
                                            .value()
                                            .split(',')
                                            .map(|s| s.trim().to_string())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        if !iname.is_empty() && !cols.is_empty() {
                                            ws.designer.alter_ops.push(AlterTableOp::AddIndex {
                                                index_name: iname,
                                                columns: cols,
                                                unique: ws.designer.idx_unique,
                                            });
                                            ws.designer
                                                .idx_name
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            ws.designer
                                                .idx_cols
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            ws.designer.idx_unique = false;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("designer-idx-scroll")
                            .w_full()
                            .max_h(px(150.))
                            .overflow_y_scroll()
                            .child(rows),
                    )
                    .into_any_element()
            }
            DesignerTab::Constraints => {
                let mut rows = v_flex().w_full().gap_1();
                if let Some(ref orig) = self.designer.alter_target {
                    for cc in &orig.check_constraints {
                        let cname = cc.name.clone();
                        rows = rows.child(
                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .bg(cx.theme().sidebar)
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().foreground)
                                        .child(format!("CHECK {}: {}", cc.name, cc.expression)),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "des-drop-cc-{}",
                                        cc.name
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .label("Drop")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.designer.alter_ops.push(AlterTableOp::DropConstraint {
                                            constraint_name: cname.clone(),
                                        });
                                        cx.notify();
                                    })),
                                ),
                        );
                    }
                }
                for (i, op) in self.designer.alter_ops.iter().enumerate() {
                    let label = match op {
                        AlterTableOp::AddCheckConstraint {
                            constraint_name,
                            expression,
                        } => Some(format!("+ CHECK {constraint_name} ({expression})")),
                        AlterTableOp::AddUniqueConstraint {
                            constraint_name,
                            columns: ucols,
                        } => Some(format!("+ UNIQUE {constraint_name} ({})", ucols.join(", "))),
                        AlterTableOp::DropConstraint { constraint_name } => {
                            Some(format!("− DROP CONSTRAINT {constraint_name}"))
                        }
                        _ => None,
                    };
                    if let Some(text) = label {
                        rows = rows.child(
                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .bg(cx.theme().info.opacity(0.12))
                                .justify_between()
                                .child(div().text_xs().text_color(cx.theme().info).child(text))
                                .child(
                                    Button::new(SharedString::from(format!("des-rm-con-{i}")))
                                        .ghost()
                                        .xsmall()
                                        .label("×")
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            if i < ws.designer.alter_ops.len() {
                                                ws.designer.alter_ops.remove(i);
                                                cx.notify();
                                            }
                                        })),
                                ),
                        );
                    }
                }
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Button::new("des-con-kind")
                                    .xsmall()
                                    .secondary()
                                    .label(if self.designer.con_is_unique {
                                        "UNIQUE"
                                    } else {
                                        "CHECK"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer.con_is_unique = !ws.designer.con_is_unique;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(150.))
                                    .child(Input::new(&self.designer.con_name).small()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer.con_expr).small()),
                            )
                            .child(
                                Button::new("des-add-con")
                                    .primary()
                                    .small()
                                    .label("+ Add")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let cname = ws
                                            .designer
                                            .con_name
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let expr = ws
                                            .designer
                                            .con_expr
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !cname.is_empty() && !expr.is_empty() {
                                            if ws.designer.con_is_unique {
                                                let cols: Vec<String> = expr
                                                    .split(',')
                                                    .map(|s| s.trim().to_string())
                                                    .filter(|s| !s.is_empty())
                                                    .collect();
                                                if !cols.is_empty() {
                                                    ws.designer.alter_ops.push(
                                                        AlterTableOp::AddUniqueConstraint {
                                                            constraint_name: cname,
                                                            columns: cols,
                                                        },
                                                    );
                                                }
                                            } else {
                                                ws.designer.alter_ops.push(
                                                    AlterTableOp::AddCheckConstraint {
                                                        constraint_name: cname,
                                                        expression: expr,
                                                    },
                                                );
                                            }
                                            ws.designer
                                                .con_name
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            ws.designer
                                                .con_expr
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("designer-con-scroll")
                            .w_full()
                            .max_h(px(150.))
                            .overflow_y_scroll()
                            .child(rows),
                    )
                    .into_any_element()
            }
        };

        let ddl_for_run = ddl_preview.clone();
        let ddl_for_tab = ddl_preview.clone();

        v_flex()
            .id("table-designer-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .id("table-designer-scroll")
                    .flex_1()
                    .w_full()
                    .p_4()
                    .gap_2p5()
                    .overflow_y_scroll()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Table Name"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer.table_name).small()),
                            ),
                    )
                    .child(tab_bar)
                    .child(body_section)
                    .child(
                        div()
                            .w_full()
                            .p_2p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(ddl_preview),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("des-open-console")
                            .secondary()
                            .small()
                            .label("Open in Console")
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.modal_stack.remove(NativeDialogKind::TableDesigner);
                                ws.designer.alter_target = None;
                                ws.designer.alter_ops.clear();
                                let title = if is_alter {
                                    "alter_table.sql"
                                } else {
                                    "create_table.sql"
                                };
                                ws.open_sql_in_new_tab(title, ddl_for_tab.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("des-execute")
                            .primary()
                            .small()
                            .label(if is_alter {
                                "▶ Apply Changes"
                            } else {
                                "▶ Create Table"
                            })
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                let engine = ws.active_engine();
                                let stmts: Vec<String> = split_statements_for(&ddl_for_run, engine)
                                    .into_iter()
                                    .filter(|s| {
                                        s.lines().any(|l| {
                                            let t = l.trim();
                                            !t.is_empty() && !t.starts_with("--")
                                        })
                                    })
                                    .map(str::to_string)
                                    .collect();
                                ws.modal_stack.remove(NativeDialogKind::TableDesigner);
                                ws.designer.alter_target = None;
                                ws.designer.alter_ops.clear();
                                if stmts.is_empty() {
                                    ws.status_notice = Some("No DDL changes to apply.".to_string());
                                    cx.notify();
                                } else {
                                    ws.execute_statements_in_active_tab(stmts, cx);
                                }
                            })),
                    ),
            )
    }

    pub(super) fn export_full_sql_dump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            self.dump.status = Some(Err("Connect to a database first.".into()));
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        let raw_tables: Vec<TableInfo> = self
            .schemas
            .iter()
            .flat_map(|s| s.tables.iter())
            .filter(|t| t.kind == TableKind::Table)
            .cloned()
            .collect();
        if raw_tables.is_empty() {
            self.dump.status = Some(Err("No tables available to dump.".into()));
            cx.notify();
            return;
        }
        let order = sort_tables_by_fk_dependencies(&raw_tables);
        let tables: Vec<TableInfo> = order.into_iter().map(|i| raw_tables[i].clone()).collect();
        let opts = self.dump.options;
        let cancel = Arc::new(AtomicBool::new(false));
        self.dump.cancel_flag = Some(Arc::clone(&cancel));
        let default_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join("Desktop"))
            .ok()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.scripts_dir.clone());
        let save_rx = cx.prompt_for_new_path(&default_dir, Some("opengrip-dump.sql"));
        self.dump.is_dumping = true;
        self.dump.status = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = save_rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    ws.dump.is_dumping = false;
                    ws.dump.cancel_flag = None;
                    cx.notify();
                });
                return;
            };
            let out_path = path.clone();
            let rx = runtime::spawn_db(async move {
                use std::io::Write;
                let file = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
                let mut writer = std::io::BufWriter::new(file);
                write_sql_dump_header(&mut writer, engine, tables.len())
                    .map_err(|e| e.to_string())?;
                let mut total_rows = 0usize;
                const PAGE_SIZE: usize = 1000;
                for tbl in &tables {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("Export cancelled.".to_string());
                    }
                    let ddl = generate_table_ddl(tbl, engine);
                    write_sql_dump_table_ddl(&mut writer, tbl, &ddl, engine, opts)
                        .map_err(|e| e.to_string())?;
                    if !opts.schema_only {
                        let mut offset = 0usize;
                        loop {
                            if cancel.load(Ordering::Relaxed) {
                                return Err("Export cancelled.".to_string());
                            }
                            let select_sql = build_table_query(
                                &tbl.schema,
                                &tbl.name,
                                engine,
                                None,
                                None,
                                offset,
                                PAGE_SIZE,
                            );
                            let qres = driver
                                .execute_query(&select_sql, PAGE_SIZE)
                                .await
                                .map_err(|e| e.to_string())?;
                            let count = qres.rows.len();
                            if count == 0 || qres.columns.is_empty() {
                                break;
                            }
                            write_sql_dump_table_chunk(&mut writer, tbl, &qres, engine)
                                .map_err(|e| e.to_string())?;
                            total_rows += count;
                            if count < PAGE_SIZE {
                                break;
                            }
                            offset += PAGE_SIZE;
                        }
                        writeln!(writer).map_err(|e| e.to_string())?;
                    }
                }
                write_sql_dump_footer(&mut writer, engine).map_err(|e| e.to_string())?;
                writer.flush().map_err(|e| e.to_string())?;
                let len = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                Ok::<(u64, usize), String>((len, total_rows))
            });
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.dump.is_dumping = false;
                ws.dump.cancel_flag = None;
                match res {
                    Ok((bytes, rows)) => {
                        let msg = format!(
                            "Exported SQL dump ({bytes} bytes, {rows} rows) to {}",
                            path.display()
                        );
                        ws.dump.status = Some(Ok(msg.clone()));
                        ws.status_notice = Some(msg);
                    }
                    Err(e) => {
                        ws.dump.status = Some(Err(e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn export_native_cli_dump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conn) = self.connection_by_id(self.active_connection_id) else {
            self.dump.status = Some(Err("No active connection selected.".into()));
            cx.notify();
            return;
        };
        let cfg = conn.config.clone();
        let opts = self.dump.options;
        let cancel = Arc::new(AtomicBool::new(false));
        self.dump.cancel_flag = Some(Arc::clone(&cancel));
        let default_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join("Desktop"))
            .ok()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.scripts_dir.clone());
        let save_rx = cx.prompt_for_new_path(&default_dir, Some("opengrip-native-dump.sql"));
        self.dump.is_dumping = true;
        self.dump.cli_log.clear();
        self.dump.status = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = save_rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    ws.dump.is_dumping = false;
                    ws.dump.cancel_flag = None;
                    cx.notify();
                });
                return;
            };
            let Some(spec) = build_native_dump_command(&cfg, &path, opts) else {
                let _ = this.update(cx, |ws, cx| {
                    ws.dump.is_dumping = false;
                    ws.dump.cancel_flag = None;
                    ws.dump.status = Some(Err(
                        "Native CLI dump is not supported for this connection type.".into(),
                    ));
                    cx.notify();
                });
                return;
            };
            let is_sqlite_stdout = spec.program == "sqlite3";
            let out_path = path.clone();
            let rx = runtime::spawn_db(async move {
                let mut cmd = tokio::process::Command::new(&spec.program);
                cmd.args(&spec.args).envs(spec.env);
                if is_sqlite_stdout {
                    let f = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
                    cmd.stdout(std::process::Stdio::from(f));
                    cmd.stderr(std::process::Stdio::piped());
                } else {
                    cmd.stdout(std::process::Stdio::piped());
                    cmd.stderr(std::process::Stdio::piped());
                }
                let mut child = cmd
                    .spawn()
                    .map_err(|e| format!("Failed to start {}: {e}", spec.program))?;
                let out = loop {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = child.kill().await;
                        return Err(format!("Cancelled {}.", spec.program));
                    }
                    if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                        break child.wait_with_output().await.map_err(|e| e.to_string())?;
                    }
                    tokio::time::sleep(Duration::from_millis(80)).await;
                };
                let mut log = String::new();
                if !out.stdout.is_empty() {
                    log.push_str(&String::from_utf8_lossy(&out.stdout));
                }
                if !out.stderr.is_empty() {
                    log.push_str(&String::from_utf8_lossy(&out.stderr));
                }
                if out.status.success() {
                    Ok((spec.program, log))
                } else {
                    Err(format!(
                        "{} exited with {}: {}",
                        spec.program, out.status, log
                    ))
                }
            });
            let Ok(res) = rx.await else { return };
            let _ = this.update(cx, |ws, cx| {
                ws.dump.is_dumping = false;
                ws.dump.cancel_flag = None;
                match res {
                    Ok((prog, log)) => {
                        ws.dump.cli_log = log;
                        let msg = format!("Native {prog} completed → {}", path.display());
                        ws.dump.status = Some(Ok(msg.clone()));
                        ws.status_notice = Some(msg);
                    }
                    Err(e) => {
                        ws.dump.cli_log = e.clone();
                        ws.dump.status = Some(Err(e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn restore_sql_dump_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.active_engine();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select .sql Dump File to Restore".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(sql) = std::fs::read_to_string(&path) else {
                return;
            };
            let stmts: Vec<String> = split_statements_for(&sql, engine)
                .into_iter()
                .map(str::to_string)
                .collect();
            let _ = this.update(cx, |ws, cx| {
                ws.modal_stack.remove(NativeDialogKind::DumpRestore);
                ws.execute_statements_in_active_tab(stmts, cx);
            });
        })
        .detach();
    }

    pub(super) fn render_dump_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools_summary = if self.dump.tools_loading {
            "Scanning PATH for native dump tools...".to_string()
        } else {
            format!(
                "Detected CLI tools: pg_dump={} · pg_restore={} · mysqldump={} · sqlite3={}",
                if self.dump.tools.pg_dump {
                    "✓"
                } else {
                    "—"
                },
                if self.dump.tools.pg_restore {
                    "✓"
                } else {
                    "—"
                },
                if self.dump.tools.mysqldump {
                    "✓"
                } else {
                    "—"
                },
                if self.dump.tools.sqlite3 {
                    "✓"
                } else {
                    "—"
                },
            )
        };
        let active_native_prog = self
            .connection_by_id(self.active_connection_id)
            .and_then(|c| {
                let spec = build_native_dump_command(
                    &c.config,
                    std::path::Path::new("/tmp/check.sql"),
                    self.dump.options,
                )?;
                let installed = match spec.program.as_str() {
                    "pg_dump" => self.dump.tools.pg_dump,
                    "mysqldump" => self.dump.tools.mysqldump,
                    "sqlite3" => self.dump.tools.sqlite3,
                    _ => false,
                };
                installed.then_some(spec.program)
            });
        let opts = self.dump.options;

        v_flex()
            .id("dump-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .id("dump-modal-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Stream an FK-ordered SQL dump directly to disk, invoke native CLI tools without shell interpolation, or restore an existing .sql file."),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tools_summary),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("dump-opt-schema")
                                    .xsmall()
                                    .with_variant(if opts.schema_only {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(if opts.schema_only { "☑ Schema Only" } else { "☐ Schema Only" })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.dump.options.schema_only = !ws.dump.options.schema_only;
                                        if ws.dump.options.schema_only {
                                            ws.dump.options.data_only = false;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("dump-opt-data")
                                    .xsmall()
                                    .with_variant(if opts.data_only {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(if opts.data_only { "☑ Data Only" } else { "☐ Data Only" })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.dump.options.data_only = !ws.dump.options.data_only;
                                        if ws.dump.options.data_only {
                                            ws.dump.options.schema_only = false;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("dump-opt-drop")
                                    .xsmall()
                                    .with_variant(if opts.drop_if_exists {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(if opts.drop_if_exists { "☑ DROP IF EXISTS" } else { "☐ DROP IF EXISTS" })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.dump.options.drop_if_exists = !ws.dump.options.drop_if_exists;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("run-sql-dump")
                                    .primary()
                                    .small()
                                    .label(if self.dump.is_dumping {
                                        "Exporting..."
                                    } else {
                                        "Export Streaming SQL Dump..."
                                    })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        if !ws.dump.is_dumping {
                                            ws.export_full_sql_dump(window, cx);
                                        }
                                    })),
                            )
                            .when_some(active_native_prog, |row, prog| {
                                row.child(
                                    Button::new("run-native-cli-dump")
                                        .secondary()
                                        .small()
                                        .label(format!("Run Native {prog}..."))
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            if !ws.dump.is_dumping {
                                                ws.export_native_cli_dump(window, cx);
                                            }
                                        })),
                                )
                            })
                            .child(
                                Button::new("run-sql-restore")
                                    .secondary()
                                    .small()
                                    .label("Restore from .sql File...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.restore_sql_dump_file(window, cx);
                                    })),
                            )
                            .when(self.dump.is_dumping, |row| {
                                row.child(
                                    Button::new("cancel-sql-dump")
                                        .danger()
                                        .small()
                                        .label("Cancel")
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            if let Some(ref flag) = ws.dump.cancel_flag {
                                                flag.store(true, Ordering::Relaxed);
                                            }
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .when(!self.dump.cli_log.is_empty(), |v| {
                        v.child(
                            div()
                                .w_full()
                                .p_2()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(self.dump.cli_log.clone()),
                        )
                    })
                    .when_some(self.dump.status.clone(), |v, st| {
                        let (bg, fg, msg) = match st {
                            Ok(m) => (cx.theme().success.opacity(0.15), cx.theme().success, m),
                            Err(e) => (cx.theme().danger.opacity(0.15), cx.theme().danger, e),
                        };
                        v.child(
                            div()
                                .w_full()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(bg)
                                .text_xs()
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
    }

    pub(super) fn choose_import_wizard_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opts = self.read_import_opts(cx);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select CSV, TSV, JSON, JSONL, or XLSX Data File".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let parse_path = path.clone();
            let parse_opts = opts.clone();
            let task = runtime::spawn_db(async move {
                parse_import_file_with_options(&parse_path, &parse_opts).map_err(|e| e.to_string())
            });
            let Ok(parsed) = task.await else { return };
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "imported_data".to_string());
            let _ = this.update_in(cx, |ws, window, cx| match parsed {
                Ok(data) => {
                    ws.import_wizard.path = Some(path);
                    ws.import_wizard.opts = opts;
                    ws.import_wizard.mappings = ImportColumnMapping::from_headers(&data.headers);
                    ws.import_wizard.table_input.update(cx, |inp, cx| {
                        inp.set_value(stem, window, cx);
                    });
                    ws.import_wizard.status = Some(Ok(format!(
                        "Loaded {} ({} cols × {} rows)",
                        data.source_format,
                        data.headers.len(),
                        data.rows.len()
                    )));
                    ws.import_wizard.data = Some(data);
                    cx.notify();
                }
                Err(e) => {
                    ws.import_wizard.status = Some(Err(format!("Parse error: {e}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn read_import_opts(&self, cx: &App) -> ImportParseOptions {
        let delim_raw = self
            .import_wizard
            .delimiter_input
            .read(cx)
            .value()
            .to_string();
        let delimiter = if delim_raw == "\\t" {
            Some('\t')
        } else {
            delim_raw.chars().next()
        };
        let null_token = self.import_wizard.null_input.read(cx).value().to_string();
        ImportParseOptions {
            delimiter,
            has_header: self.import_wizard.opts.has_header,
            null_token,
            sheet_name: self.import_wizard.opts.sheet_name.clone(),
        }
    }

    pub(super) fn reparse_import_wizard(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.import_wizard.path.clone() else {
            return;
        };
        let opts = self.read_import_opts(cx);
        let opts_task = opts.clone();
        let rx = runtime::spawn_db(async move {
            parse_import_file_with_options(&path, &opts_task).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else { return };
            let _ = this.update(cx, |ws, cx| match res {
                Ok(data) => {
                    ws.import_wizard.opts = opts;
                    ws.import_wizard.mappings = ImportColumnMapping::from_headers(&data.headers);
                    ws.import_wizard.status = Some(Ok(format!(
                        "Reparsed {} ({} cols × {} rows)",
                        data.source_format,
                        data.headers.len(),
                        data.rows.len()
                    )));
                    ws.import_wizard.data = Some(data);
                    cx.notify();
                }
                Err(e) => {
                    ws.import_wizard.status = Some(Err(format!("Parse error: {e}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn execute_import_wizard(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.import_wizard.data.clone() else {
            return;
        };
        let Some(driver) = self.active_driver() else {
            self.import_wizard.status = Some(Err("Connect to a database first.".into()));
            cx.notify();
            return;
        };
        let table = self
            .import_wizard
            .table_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if table.is_empty() {
            return;
        }
        let schema = self
            .active_schema
            .clone()
            .unwrap_or_else(|| "main".to_string());
        let engine = self.active_engine();
        let mappings = if self.import_wizard.mappings.is_empty() {
            ImportColumnMapping::from_headers(&data.headers)
        } else {
            self.import_wizard.mappings.clone()
        };
        let null_token = self.import_wizard.null_input.read(cx).value().to_string();
        let create_table = self.import_wizard.create_table;
        let row_total = data.rows.len();
        let cancel = Arc::new(AtomicBool::new(false));
        self.import_wizard.cancel = Some(Arc::clone(&cancel));
        self.import_wizard.running = true;
        self.import_wizard.progress = Some((0, row_total));
        self.import_wizard.status = Some(Ok(format!("Importing 0/{row_total} row(s)...")));
        cx.notify();

        let table_task = table.clone();
        let rx = runtime::spawn_db(async move {
            if create_table {
                let ddl =
                    infer_create_table_sql_mapped(&schema, &table_task, &data, &mappings, engine);
                driver.execute_query(&ddl, 1).await?;
            }
            let stmts = build_import_inserts_mapped(
                &schema,
                &table_task,
                &data,
                &mappings,
                &null_token,
                engine,
            );
            const BATCH: usize = 500;
            for chunk in stmts.chunks(BATCH) {
                if cancel.load(Ordering::Relaxed) {
                    return Err(opengrip_core::DbError::Cancelled);
                }
                driver.execute_transaction(chunk).await?;
            }
            Ok::<usize, opengrip_core::DbError>(row_total)
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.import_wizard.running = false;
                ws.import_wizard.cancel = None;
                match res {
                    Ok(rows) => {
                        ws.import_wizard.progress = Some((rows, rows));
                        let msg = format!("Imported {rows} row(s) into {table}");
                        ws.import_wizard.status = Some(Ok(msg.clone()));
                        ws.status_notice = Some(msg);
                        ws.modal_stack.remove(NativeDialogKind::ImportWizard);
                        ws.refresh_schema(cx);
                    }
                    Err(e) => {
                        ws.import_wizard.status = Some(Err(format!("Import failed: {e}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_import_wizard_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const TYPE_CHOICES: &[Option<&str>] = &[
            None,
            Some("TEXT"),
            Some("INTEGER"),
            Some("DOUBLE PRECISION"),
            Some("BOOLEAN"),
            Some("TIMESTAMP"),
        ];
        let can_run = self.import_wizard.data.is_some() && !self.import_wizard.running;

        let mut mapping_rows = v_flex().w_full().gap_1();
        for (idx, m) in self.import_wizard.mappings.iter().enumerate() {
            let type_label = m.type_override.as_deref().unwrap_or("Auto").to_string();
            let cur_ov = m.type_override.clone();
            mapping_rows = mapping_rows.child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(cx.theme().sidebar)
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new(SharedString::from(format!("imp-skip-{idx}")))
                                    .xsmall()
                                    .with_variant(if !m.skip {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .label(if m.skip { "SKIP" } else { "INC" })
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(slot) = ws.import_wizard.mappings.get_mut(idx) {
                                            slot.skip = !slot.skip;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if m.skip {
                                        cx.theme().muted_foreground
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .child(m.target_name.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new(SharedString::from(format!("imp-type-{idx}")))
                                    .secondary()
                                    .xsmall()
                                    .label(type_label)
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(slot) = ws.import_wizard.mappings.get_mut(idx) {
                                            let pos = TYPE_CHOICES
                                                .iter()
                                                .position(|c| *c == cur_ov.as_deref())
                                                .unwrap_or(0);
                                            let next = TYPE_CHOICES[(pos + 1) % TYPE_CHOICES.len()];
                                            slot.type_override = next.map(str::to_string);
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!("imp-lz-{idx}")))
                                    .xsmall()
                                    .with_variant(if m.preserve_leading_zeros {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .label("00x")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(slot) = ws.import_wizard.mappings.get_mut(idx) {
                                            slot.preserve_leading_zeros =
                                                !slot.preserve_leading_zeros;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            );
        }

        let preview_table = self.import_wizard.data.as_ref().map(|d| {
            let active_cols: Vec<&ImportColumnMapping> = self
                .import_wizard
                .mappings
                .iter()
                .filter(|m| !m.skip)
                .take(6)
                .collect();
            let mut tbl = v_flex()
                .w_full()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .overflow_hidden();
            let mut hdr = h_flex()
                .w_full()
                .bg(cx.theme().tab_bar)
                .px_2()
                .py_1()
                .gap_2();
            for m in &active_cols {
                hdr = hdr.child(
                    div()
                        .flex_1()
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(cx.theme().foreground)
                        .truncate()
                        .child(m.target_name.clone()),
                );
            }
            tbl = tbl.child(hdr);
            for row in d.rows.iter().take(10) {
                let mut r = h_flex()
                    .w_full()
                    .px_2()
                    .py_0p5()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border.opacity(0.6));
                for m in &active_cols {
                    r = r.child(
                        div()
                            .flex_1()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(row.get(m.source_index).cloned().unwrap_or_default()),
                    );
                }
                tbl = tbl.child(r);
            }
            tbl
        });

        v_flex()
            .id("import-wizard-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .id("import-wizard-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_4()
                    .gap_2p5()
                    .overflow_y_scroll()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("pick-imp-wiz-file")
                                    .secondary()
                                    .small()
                                    .label("Choose Data File...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.choose_import_wizard_file(window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.import_wizard.table_input).small()),
                            )
                            .child(
                                Button::new("toggle-imp-create")
                                    .xsmall()
                                    .with_variant(if self.import_wizard.create_table {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(if self.import_wizard.create_table {
                                        "☑ Auto CREATE TABLE"
                                    } else {
                                        "☐ Existing Table"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.import_wizard.create_table =
                                            !ws.import_wizard.create_table;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .w(px(130.))
                                    .child(Input::new(&self.import_wizard.delimiter_input).small()),
                            )
                            .child(
                                div()
                                    .w(px(110.))
                                    .child(Input::new(&self.import_wizard.null_input).small()),
                            )
                            .child(
                                Button::new("toggle-imp-header")
                                    .xsmall()
                                    .with_variant(if self.import_wizard.opts.has_header {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(if self.import_wizard.opts.has_header {
                                        "☑ Header"
                                    } else {
                                        "☐ Header"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.import_wizard.opts.has_header =
                                            !ws.import_wizard.opts.has_header;
                                        cx.notify();
                                    })),
                            )
                            .when(self.import_wizard.path.is_some(), |r| {
                                r.child(
                                    Button::new("reparse-imp-wiz")
                                        .secondary()
                                        .xsmall()
                                        .label("Re-parse")
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.reparse_import_wizard(cx);
                                        })),
                                )
                            }),
                    )
                    .when(!self.import_wizard.mappings.is_empty(), |v| {
                        v.child(
                            v_flex()
                                .id("imp-map-scroll")
                                .w_full()
                                .max_h(px(130.))
                                .overflow_y_scroll()
                                .child(mapping_rows),
                        )
                    })
                    .when_some(preview_table, |v, tbl| v.child(tbl))
                    .when_some(self.import_wizard.status.clone(), |v, st| {
                        let (bg, fg, msg) = match st {
                            Ok(m) => (cx.theme().success.opacity(0.15), cx.theme().success, m),
                            Err(e) => (cx.theme().danger.opacity(0.15), cx.theme().danger, e),
                        };
                        v.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(bg)
                                .text_xs()
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(self.import_wizard.running, |row| {
                        row.child(
                            Button::new("cancel-imp-wiz")
                                .danger()
                                .small()
                                .label("Cancel Import")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    if let Some(ref flag) = ws.import_wizard.cancel {
                                        flag.store(true, Ordering::Relaxed);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(can_run, |row| {
                        row.child(
                            Button::new("exec-imp-wiz")
                                .primary()
                                .small()
                                .label("▶ Import Batched")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.execute_import_wizard(cx);
                                })),
                        )
                    }),
            )
    }

    pub(super) fn open_sessions_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.modal_stack.push(NativeDialogKind::Sessions);
        self.refresh_sessions(cx);
    }

    pub(super) fn refresh_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            self.sessions_error = Some("Connect to a database first.".to_string());
            self.sessions_loading = false;
            cx.notify();
            return;
        };
        self.sessions_loading = true;
        self.sessions_error = None;
        cx.notify();

        let task = runtime::runtime().spawn(async move {
            let sessions = driver.load_sessions().await;
            let locks = driver.load_locks().await.unwrap_or_default();
            let roles = driver.load_roles().await.unwrap_or_default();
            (sessions, locks, roles)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.sessions_loading = false;
                match res {
                    Ok((Ok(list), locks, roles)) => {
                        ws.sessions_list = list;
                        ws.locks_list = locks;
                        ws.roles_list = roles;
                        ws.sessions_error = None;
                    }
                    Ok((Err(err), locks, roles)) => {
                        ws.locks_list = locks;
                        ws.roles_list = roles;
                        ws.sessions_error = Some(err.to_string());
                    }
                    Err(err) => {
                        ws.sessions_error = Some(format!("Session task failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn kill_server_session(&mut self, pid: String, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            return;
        };
        let pid_clone = pid.clone();
        let task = runtime::runtime().spawn(async move { driver.kill_session(&pid_clone).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| match res {
                Ok(Ok(())) => {
                    ws.status_notice = Some(format!("Terminated session PID {pid}"));
                    ws.refresh_sessions(cx);
                }
                Ok(Err(err)) => {
                    ws.sessions_error = Some(err.to_string());
                    cx.notify();
                }
                Err(err) => {
                    ws.sessions_error = Some(format!("Kill session failed: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_sessions_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let conn_name = self
            .active_entry()
            .map(|e| format!("{} ({})", e.config.name, e.config.engine().display_name()))
            .unwrap_or_else(|| "Active Connection".to_string());

        let mut rows_col = v_flex().w_full().gap_1();
        rows_col = rows_col.child(
            h_flex().w_full().pb_2().gap_1p5().items_center().children(
                [
                    (
                        ServerMonitorTab::Sessions,
                        format!("Sessions ({})", self.sessions_list.len()),
                    ),
                    (
                        ServerMonitorTab::Locks,
                        format!("Locks ({})", self.locks_list.len()),
                    ),
                    (
                        ServerMonitorTab::Roles,
                        format!("Roles & Grants ({})", self.roles_list.len()),
                    ),
                ]
                .into_iter()
                .map(|(tab, label)| {
                    let active = self.monitor_tab == tab;
                    Button::new(SharedString::from(format!("mon-tab-{tab:?}")))
                        .xsmall()
                        .with_variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .label(label)
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.monitor_tab = tab;
                            cx.notify();
                        }))
                }),
            ),
        );
        if self.sessions_loading {
            rows_col = rows_col.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Loading server sessions, locks & roles..."),
            );
        } else if self.monitor_tab == ServerMonitorTab::Locks {
            if self.locks_list.is_empty() {
                rows_col = rows_col.child(
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No active blocking locks reported."),
                );
            } else {
                for l in &self.locks_list {
                    let blocked_txt = l
                        .blocked_by_pid
                        .as_ref()
                        .map(|b| format!("BLOCKED BY {b}"))
                        .unwrap_or_else(|| {
                            if l.granted {
                                "GRANTED".into()
                            } else {
                                "WAITING".into()
                            }
                        });
                    rows_col = rows_col.child(
                        v_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .gap_0p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().primary)
                                            .child(format!("PID {}", l.pid)),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().foreground)
                                            .child(l.relation.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(l.mode.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if l.blocked_by_pid.is_some() {
                                                cx.theme().danger
                                            } else {
                                                cx.theme().success
                                            })
                                            .child(blocked_txt),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(l.query.clone()),
                            ),
                    );
                }
            }
        } else if self.monitor_tab == ServerMonitorTab::Roles {
            if self.roles_list.is_empty() {
                rows_col = rows_col.child(
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No database roles reported for this engine."),
                );
            } else {
                for r in &self.roles_list {
                    let flags = format!(
                        "{}{}",
                        if r.is_superuser { "SUPERUSER · " } else { "" },
                        if r.can_login { "LOGIN" } else { "NOLOGIN" }
                    );
                    let members = if r.member_of.is_empty() {
                        "—".to_string()
                    } else {
                        r.member_of.join(", ")
                    };
                    rows_col = rows_col.child(
                        h_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .justify_between()
                            .items_center()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child(r.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(cx.theme().primary)
                                            .child(flags),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Member of: {members}")),
                            ),
                    );
                }
            }
        } else if self.sessions_list.is_empty() {
            rows_col = rows_col.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No active remote sessions reported (embedded engines SQLite/DuckDB/LibSQL do not expose server process lists)."),
            );
        } else {
            for s in &self.sessions_list {
                let pid_kill = s.pid.clone();
                rows_col = rows_col.child(
                    h_flex()
                        .w_full()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .rounded_md()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_0p5()
                                .overflow_hidden()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cx.theme().primary)
                                                .child(format!("PID {}", s.pid)),
                                        )
                                        .child(
                                            div()
                                                .text_color(cx.theme().foreground)
                                                .child(format!("{}@{}", s.user, s.database)),
                                        )
                                        .child(
                                            div()
                                                .px_1()
                                                .rounded_sm()
                                                .bg(cx.theme().secondary)
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("{} · {}", s.state, s.duration)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(if s.query.trim().is_empty() {
                                            "<idle>".to_string()
                                        } else {
                                            s.query.clone()
                                        }),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("kill-sess-{}", s.pid)))
                                .danger()
                                .xsmall()
                                .label("Kill")
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.kill_server_session(pid_kill.clone(), cx);
                                })),
                        ),
                );
            }
        }

        v_flex()
            .id("sessions-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(conn_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Inspect active backend queries and terminate stuck sessions"),
                            ),
                    )
                    .child(
                        Button::new("sessions-refresh-btn")
                            .secondary()
                            .xsmall()
                            .label("↻ Refresh")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.refresh_sessions(cx);
                            })),
                    ),
            )
            .when_some(self.sessions_error.clone(), |col, err| {
                let tokens = DataGripTokens::for_theme(cx);
                col.child(
                    div()
                        .mx_4()
                        .mt_2()
                        .p_2p5()
                        .rounded_md()
                        .bg(tokens.error_bg)
                        .border_1()
                        .border_color(tokens.error_border)
                        .text_xs()
                        .text_color(tokens.error_fg)
                        .child(err),
                )
            })
            .child(
                div()
                    .id("sessions-scroll-list")
                    .flex_1()
                    .p_3()
                    .overflow_y_scroll()
                    .child(rows_col),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SchemaSearchHit, build_designer_ddl_pure, search_schema_objects};
    use crate::workspace::DesignerColumn;
    use opengrip_core::{
        ColumnInfo, EngineKind, IndexInfo, RoutineInfo, SchemaInfo, TableInfo, TableKind,
    };
    use std::prelude::v1::test;

    #[test]
    fn build_designer_ddl_pure_generates_create_table_with_pk_not_null_and_default() {
        let cols = vec![
            DesignerColumn {
                original_name: None,
                name: "id".into(),
                data_type: "BIGINT".into(),
                is_pk: true,
                nullable: true, // PK implies NOT NULL
                default_val: String::new(),
            },
            DesignerColumn {
                original_name: None,
                name: "email".into(),
                data_type: "TEXT".into(),
                is_pk: false,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
                original_name: None,
                name: "created_at".into(),
                data_type: "TIMESTAMPTZ".into(),
                is_pk: false,
                nullable: true,
                default_val: " NOW() ".into(),
            },
        ];

        let ddl = build_designer_ddl_pure(
            EngineKind::Postgres,
            None,
            &[],
            Some("public"),
            "users",
            &cols,
        );
        assert!(ddl.starts_with("CREATE TABLE \"public\".\"users\" ("));
        assert!(ddl.contains("\"id\" BIGINT NOT NULL"));
        assert!(ddl.contains("\"email\" TEXT NOT NULL"));
        assert!(ddl.contains("\"created_at\" TIMESTAMPTZ DEFAULT NOW()"));
        assert!(ddl.contains("PRIMARY KEY (\"id\")"));

        // Empty table name falls back to new_table and default schema "main"
        let fallback =
            build_designer_ddl_pure(EngineKind::Sqlite, None, &[], None, "   ", &cols[..1]);
        assert!(fallback.contains("new_table"));
    }

    #[test]
    fn build_designer_ddl_pure_diffs_alter_table_columns() {
        let orig = TableInfo {
            schema: "public".into(),
            name: "accounts".into(),
            kind: TableKind::Table,
            columns: vec![
                ColumnInfo {
                    name: "id".into(),
                    data_type: "INTEGER".into(),
                    nullable: false,
                    is_primary_key: true,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "legacy_col".into(),
                    data_type: "TEXT".into(),
                    nullable: true,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "balance".into(),
                    data_type: "INTEGER".into(),
                    nullable: true,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
            ],
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };

        // Unchanged columns -> no-changes comment
        let unchanged: Vec<DesignerColumn> = orig
            .columns
            .iter()
            .map(|c| DesignerColumn {
                original_name: Some(c.name.clone()),
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                is_pk: c.is_primary_key,
                nullable: c.nullable,
                default_val: String::new(),
            })
            .collect();
        let no_change = build_designer_ddl_pure(
            EngineKind::Postgres,
            Some(&orig),
            &[],
            Some("public"),
            "accounts",
            &unchanged,
        );
        assert!(no_change.starts_with("-- No changes yet for public.accounts"));

        // Drop legacy_col, change balance type & nullability, add status column with default
        let modified = vec![
            DesignerColumn {
                original_name: Some("id".into()),
                name: "id".into(),
                data_type: "INTEGER".into(),
                is_pk: true,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
                original_name: Some("balance".into()),
                name: "balance".into(),
                data_type: "NUMERIC(12,2)".into(),
                is_pk: false,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
                original_name: None,
                name: "status".into(),
                data_type: "TEXT".into(),
                is_pk: false,
                nullable: false,
                default_val: "'active'".into(),
            },
        ];
        let alter_sql = build_designer_ddl_pure(
            EngineKind::Postgres,
            Some(&orig),
            &[],
            Some("public"),
            "accounts",
            &modified,
        );
        assert!(
            alter_sql.contains("DROP COLUMN \"legacy_col\""),
            "{alter_sql}"
        );
        assert!(
            alter_sql.contains("ALTER COLUMN \"balance\" TYPE NUMERIC(12,2)"),
            "{alter_sql}"
        );
        assert!(
            alter_sql.contains("ALTER COLUMN \"balance\" SET NOT NULL"),
            "{alter_sql}"
        );

        // In-place rename + default change + table rename emits RENAME COLUMN / SET DEFAULT / RENAME TO
        let renamed_cols = vec![
            DesignerColumn {
                original_name: Some("id".into()),
                name: "id".into(),
                data_type: "INTEGER".into(),
                is_pk: true,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
                original_name: Some("legacy_col".into()),
                name: "modern_col".into(),
                data_type: "TEXT".into(),
                is_pk: false,
                nullable: true,
                default_val: "'v2'".into(),
            },
            DesignerColumn {
                original_name: Some("balance".into()),
                name: "balance".into(),
                data_type: "INTEGER".into(),
                is_pk: false,
                nullable: true,
                default_val: String::new(),
            },
        ];
        let renamed_sql = build_designer_ddl_pure(
            EngineKind::Postgres,
            Some(&orig),
            &[],
            Some("public"),
            "accounts_v2",
            &renamed_cols,
        );
        assert!(
            renamed_sql.contains("RENAME COLUMN \"legacy_col\" TO \"modern_col\""),
            "{renamed_sql}"
        );
        assert!(
            !renamed_sql.contains("DROP COLUMN \"legacy_col\""),
            "must rename in place: {renamed_sql}"
        );
        assert!(renamed_sql.contains("SET DEFAULT 'v2'"), "{renamed_sql}");
        assert!(
            renamed_sql.contains("RENAME TO \"accounts_v2\""),
            "{renamed_sql}"
        );

        // SQLite column type alteration falls back to full table rebuild script
        let sqlite_rebuild = build_designer_ddl_pure(
            EngineKind::Sqlite,
            Some(&orig),
            &[],
            Some("main"),
            "accounts",
            &modified,
        );
        assert!(
            sqlite_rebuild.contains("PRAGMA foreign_keys = OFF;"),
            "{sqlite_rebuild}"
        );
        assert!(
            alter_sql.contains("ADD COLUMN \"status\" TEXT NOT NULL DEFAULT 'active'"),
            "{alter_sql}"
        );
    }

    #[test]
    fn search_schema_objects_matches_all_object_kinds_and_respects_limit() {
        let mut tables = vec![
            TableInfo {
                schema: "public".into(),
                name: "user_orders".into(),
                kind: TableKind::Table,
                columns: vec![
                    ColumnInfo {
                        name: "order_id".into(),
                        data_type: "INTEGER".into(),
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                    ColumnInfo {
                        name: "email".into(),
                        data_type: "TEXT".into(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                ],
                foreign_keys: vec![],
                indexes: vec![IndexInfo {
                    name: "idx_order_email".into(),
                    columns: vec!["email".into()],
                    is_unique: false,
                    is_primary: false,
                }],
                triggers: vec![],
                row_estimate: None,
                comment: None,
                check_constraints: Vec::new(),
            },
            TableInfo {
                schema: "public".into(),
                name: "v_order_summary".into(),
                kind: TableKind::View,
                columns: vec![],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: None,
                comment: None,
                check_constraints: Vec::new(),
            },
        ];

        let schemas = vec![SchemaInfo {
            name: "public".into(),
            tables: tables.clone().into(),
            routines: vec![RoutineInfo {
                name: "recalc_order_totals".into(),
                kind: "FUNCTION".into(),
                return_type: Some("void".into()),
                arguments: String::new(),
            }]
            .into(),
            sequences: vec![].into(),
        }];

        // Empty query returns tables, views, and routines (not columns/indexes)
        let empty_hits = search_schema_objects(&schemas, "  ", 60);
        assert_eq!(empty_hits.len(), 3);
        assert!(matches!(empty_hits[0], SchemaSearchHit::Table(_)));
        assert!(matches!(empty_hits[1], SchemaSearchHit::Table(_)));
        assert!(matches!(empty_hits[2], SchemaSearchHit::Routine { .. }));

        // Query "order" matches table, column, index, view, and routine
        let order_hits = search_schema_objects(&schemas, "ORDER", 60);
        assert!(
            order_hits
                .iter()
                .any(|h| matches!(h, SchemaSearchHit::Table(t) if t.name == "user_orders"))
        );
        assert!(order_hits.iter().any(
            |h| matches!(h, SchemaSearchHit::Column { col_name, .. } if col_name == "order_id")
        ));
        assert!(order_hits.iter().any(|h| matches!(h, SchemaSearchHit::Index { index_name, .. } if index_name == "idx_order_email")));
        assert!(
            order_hits
                .iter()
                .any(|h| matches!(h, SchemaSearchHit::Table(t) if t.name == "v_order_summary"))
        );
        assert!(order_hits.iter().any(
            |h| matches!(h, SchemaSearchHit::Routine { name, .. } if name == "recalc_order_totals")
        ));

        // 60-hit cap enforcement with 80 matching tables
        for i in 0..80 {
            tables.push(TableInfo {
                schema: "public".into(),
                name: format!("metric_{i}"),
                kind: TableKind::Table,
                columns: vec![],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: None,
                comment: None,
                check_constraints: Vec::new(),
            });
        }
        let large_schemas = vec![SchemaInfo {
            name: "public".into(),
            tables: tables.into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let capped = search_schema_objects(&large_schemas, "metric", 60);
        assert_eq!(capped.len(), 60);
    }
}

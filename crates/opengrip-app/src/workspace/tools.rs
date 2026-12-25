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
        // Diff current designer_columns against original table columns
        for orig_col in &orig.columns {
            if !columns
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(&orig_col.name))
            {
                ops.push(AlterTableOp::DropColumn {
                    name: orig_col.name.clone(),
                });
            }
        }
        for cur_col in columns {
            if let Some(orig_col) = orig
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&cur_col.name))
            {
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
            } else {
                ops.push(AlterTableOp::AddColumn {
                    name: cur_col.name.clone(),
                    data_type: cur_col.data_type.clone(),
                    nullable: cur_col.nullable,
                    default_value: if cur_col.default_val.trim().is_empty() {
                        None
                    } else {
                        Some(cur_col.default_val.trim().to_string())
                    },
                });
            }
        }
        let stmts = generate_alter_table_sql(&orig.schema, &orig.name, &ops, engine);
        if stmts.is_empty() {
            return format!(
                "-- No changes yet for {}. Add, drop, or modify columns above.",
                orig.qualified_name()
            );
        }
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
    format!("CREATE TABLE {qtable} (\n{}\n);", lines.join(",\n"))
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
        let dst_engine = dst_driver.engine();
        let ddl = generate_table_ddl(&src_tbl, dst_engine);
        let src_schema = src_tbl.schema.clone();
        let src_name = src_tbl.name.clone();
        let dst_qtable = qualified_table("", &src_tbl.name, dst_engine);
        self.copy_table_status = Some(format!(
            "Copying {} → {}...",
            src_tbl.qualified_name(),
            dst_entry.config.name
        ));
        cx.notify();

        let task = runtime::runtime().spawn(async move {
            let data = src_driver
                .preview_table(&src_schema, &src_name, 5000)
                .await?;
            let _ = dst_driver.execute_query(&ddl, 1).await;
            let mut stmts = Vec::new();
            if !data.columns.is_empty() && !data.rows.is_empty() {
                let cols: Vec<String> = data
                    .columns
                    .iter()
                    .map(|c| quote_ident_for(&c.name, dst_engine))
                    .collect();
                let col_list = cols.join(", ");
                for row in &data.rows {
                    let vals: Vec<String> =
                        row.iter().map(|v| sql_literal(v, dst_engine)).collect();
                    stmts.push(format!(
                        "INSERT INTO {dst_qtable} ({col_list}) VALUES ({});",
                        vals.join(", ")
                    ));
                }
            }
            if !stmts.is_empty() {
                dst_driver.execute_transaction(&stmts).await?;
            }
            Ok::<usize, opengrip_core::DbError>(data.rows.len())
        });

        let dst_name = dst_entry.config.name.clone();
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                match res {
                    Ok(Ok(rows)) => {
                        ws.copy_table_status =
                            Some(format!("✓ Copied {rows} row(s) into \"{dst_name}\""));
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
                                ws.show_copy_table_modal = false;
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

    pub(super) fn open_alter_table_designer(
        &mut self,
        table: &TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.designer_alter_target = Some(table.clone());
        self.designer_alter_ops.clear();
        self.designer_table_name
            .update(cx, |i, cx| i.set_value(table.name.clone(), window, cx));
        self.designer_columns = table
            .columns
            .iter()
            .map(|c| DesignerColumn {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                is_pk: c.is_primary_key,
                nullable: c.nullable,
                default_val: c.default_value.clone().unwrap_or_default(),
            })
            .collect();
        self.show_table_designer_modal = true;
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
        self.show_ddl_modal = true;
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
        self.show_ddl_modal = true;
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
        self.show_ddl_modal = false;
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
        self.show_git_diff_modal = true;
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
                                                    ws.show_git_diff_modal = false;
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

    pub(super) fn active_er_diagram(&self) -> ErDiagram {
        let full = ErDiagram::from_schemas(&self.schemas);
        if let Some(ref tbl) = self.er_focus_table
            && self.er_focus_hops > 0
        {
            full.focus_neighbors(tbl, self.er_focus_hops)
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
        self.show_schema_diff_modal = true;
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
        const ER_PAGE_SIZE: usize = 60;
        const ER_MAX_RENDERED_EDGES: usize = 250;

        let diagram = self.active_er_diagram();
        let node_count = diagram.nodes.len();
        let edge_count = diagram.edges.len();
        let total_pages = node_count.div_ceil(ER_PAGE_SIZE).max(1);
        let current_page = self.er_page.min(total_pages - 1);
        let page_start = current_page * ER_PAGE_SIZE;
        let page_end = (page_start + ER_PAGE_SIZE).min(node_count);

        let zoom = self.er_zoom.clamp(0.5, 1.6);
        let (pan_x, pan_y) = self.er_pan;
        let card_w = (230.0 * zoom).clamp(150.0, 340.0);

        let mut cards = h_flex()
            .flex_wrap()
            .gap_3()
            .p_3()
            .pl(px((12.0 + pan_x).max(0.0)))
            .pt(px((12.0 + pan_y).max(0.0)))
            .items_start();
        for node in &diagram.nodes[page_start..page_end] {
            let tbl = node.table.clone();
            let mut cols = v_flex().w_full().gap_0p5().p_2();
            for col in node.table.columns.iter().take(12) {
                let is_fk = node.table.foreign_key_for_column(&col.name).is_some();
                cols = cols.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .when(col.is_primary_key, |r| {
                                    r.child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().warning)
                                            .child("PK"),
                                    )
                                })
                                .when(is_fk, |r| {
                                    r.child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().info)
                                            .child("FK"),
                                    )
                                })
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().foreground)
                                        .child(col.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(col.data_type.to_lowercase()),
                        ),
                );
            }

            let focus_qname = tbl.qualified_name();
            cards =
                cards.child(
                    v_flex()
                        .id(SharedString::from(format!("er-card-{focus_qname}")))
                        .w(px(card_w))
                        .rounded_md()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .cursor_pointer()
                        .hover(|s| s.border_color(cx.theme().primary))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.show_er_modal = false;
                            ws.preview_table(&tbl, window, cx);
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1p5()
                                .justify_between()
                                .items_center()
                                .bg(cx.theme().tab_bar)
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(node.table.qualified_name()),
                                )
                                .child({
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "er-focus-{focus_qname}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("Focus")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.er_focus_table = Some(focus_qname.clone());
                                                ws.er_focus_hops = ws.er_focus_hops.max(1);
                                                ws.er_page = 0;
                                                ws.er_pan = (0.0, 0.0);
                                                cx.stop_propagation();
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(node.table.kind.badge()),
                                        )
                                }),
                        )
                        .child(cols),
                );
        }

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
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if total_pages > 1 {
                                        format!(
                                            "{node_count} table(s) (showing {}–{}) · {edge_count} foreign key(s)",
                                            page_start + 1,
                                            page_end
                                        )
                                    } else {
                                        format!(
                                            "{node_count} table(s) · {edge_count} foreign key(s)"
                                        )
                                    }),
                            )
                            .when(total_pages > 1, |row| {
                                row.child(
                                    Button::new("er-page-prev")
                                        .ghost()
                                        .xsmall()
                                        .label("◀")
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.er_page = ws.er_page.saturating_sub(1);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "Page {}/{total_pages}",
                                            current_page + 1
                                        )),
                                )
                                .child(
                                    Button::new("er-page-next")
                                        .ghost()
                                        .xsmall()
                                        .label("▶")
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            ws.er_page =
                                                (ws.er_page + 1).min(total_pages.saturating_sub(1));
                                            cx.notify();
                                        })),
                                )
                            }),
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
                                        ws.er_zoom = (ws.er_zoom - 0.15).max(0.5);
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
                                        ws.er_zoom = (ws.er_zoom + 0.15).min(1.6);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-left")
                                    .ghost()
                                    .xsmall()
                                    .label("←")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_pan.0 += 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-right")
                                    .ghost()
                                    .xsmall()
                                    .label("→")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_pan.0 -= 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-up")
                                    .ghost()
                                    .xsmall()
                                    .label("↑")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_pan.1 += 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-down")
                                    .ghost()
                                    .xsmall()
                                    .label("↓")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_pan.1 -= 60.0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-reset")
                                    .ghost()
                                    .xsmall()
                                    .label("Reset")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_zoom = 1.0;
                                        ws.er_pan = (0.0, 0.0);
                                        cx.notify();
                                    })),
                            )
                            .when_some(self.er_focus_table.clone(), |bar, f_tbl| {
                                let hops = self.er_focus_hops;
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
                                                    ws.er_focus_hops = 0;
                                                    ws.er_page = 0;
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
                                                    ws.er_focus_hops = 1;
                                                    ws.er_page = 0;
                                                    ws.er_pan = (0.0, 0.0);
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
                                                    ws.er_focus_hops = 2;
                                                    ws.er_page = 0;
                                                    ws.er_pan = (0.0, 0.0);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("er-focus-clear")
                                                .ghost()
                                                .xsmall()
                                                .label("×")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.er_focus_table = None;
                                                    ws.er_page = 0;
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
                    .child(
                        v_flex()
                            .id("er-cards-scroll")
                            .flex_1()
                            .h_full()
                            .overflow_y_scroll()
                            .child(cards),
                    )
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
                                        ws.show_ddl_modal = false;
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
                                ws.show_schema_diff_modal = false;
                                ws.open_sql_in_new_tab("migration.sql", txt, window, cx);
                            })),
                    ),
            )
    }

    pub(super) fn open_transfer_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.detected_datagrip_dirs = detect_datagrip_dirs();
        self.transfer_status = None;
        self.show_transfer_modal = true;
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
        self.show_data_compare_modal = true;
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
                                    ws.show_data_compare_modal = false;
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
        self.show_db_search_modal = true;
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
                                ws.show_db_search_modal = false;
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
                                ws.show_db_search_modal = false;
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
                                ws.show_db_search_modal = false;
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
                                ws.show_db_search_modal = false;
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
        let name = self.designer_table_name.read(cx).value().to_string();
        build_designer_ddl_pure(
            self.active_engine(),
            self.designer_alter_target.as_ref(),
            &self.designer_alter_ops,
            self.active_schema.as_deref(),
            &name,
            &self.designer_columns,
        )
    }

    pub(super) fn render_table_designer_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ddl_preview = self.build_designer_ddl(cx);
        let mut col_rows = v_flex().w_full().gap_1();
        for (idx, col) in self.designer_columns.iter().enumerate() {
            let pk_tag = if col.is_pk { "PK" } else { "" };
            let nn_tag = if !col.nullable { "NOT NULL" } else { "NULL" };
            col_rows = col_rows.child(
                h_flex()
                    .w_full()
                    .px_2p5()
                    .py_1()
                    .rounded_sm()
                    .bg(cx.theme().sidebar)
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
                                    .child(col.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().info)
                                    .child(col.data_type.clone()),
                            )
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
                        Button::new(SharedString::from(format!("des-del-col-{idx}")))
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if idx < ws.designer_columns.len() {
                                    ws.designer_columns.remove(idx);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }

        let ddl_for_run = ddl_preview.clone();
        let ddl_for_tab = ddl_preview.clone();

        v_flex()
            .id("table-designer-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_3()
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
                                    .child(Input::new(&self.designer_table_name).small()),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer_col_name).small()),
                            )
                            .child(
                                div()
                                    .w(px(140.))
                                    .child(Input::new(&self.designer_col_type).small()),
                            )
                            .child(
                                div()
                                    .w(px(120.))
                                    .child(Input::new(&self.designer_col_default).small()),
                            )
                            .child(
                                Button::new("des-toggle-pk")
                                    .xsmall()
                                    .with_variant(if self.designer_col_pk {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("PK")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer_col_pk = !ws.designer_col_pk;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("des-toggle-nn")
                                    .xsmall()
                                    .with_variant(if !self.designer_col_nullable {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("NN")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer_col_nullable = !ws.designer_col_nullable;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("des-add-col")
                                    .primary()
                                    .small()
                                    .label("+ Add")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let name = ws
                                            .designer_col_name
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let dtype = ws
                                            .designer_col_type
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let def = ws
                                            .designer_col_default
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !name.is_empty() && !dtype.is_empty() {
                                            ws.designer_columns.push(DesignerColumn {
                                                name,
                                                data_type: dtype,
                                                is_pk: ws.designer_col_pk,
                                                nullable: ws.designer_col_nullable,
                                                default_val: def,
                                            });
                                            ws.designer_col_pk = false;
                                            ws.designer_col_name
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            ws.designer_col_default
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
                            .on_click(cx.listener({
                                let is_alter = self.designer_alter_target.is_some();
                                move |ws, _, window, cx| {
                                    ws.show_table_designer_modal = false;
                                    ws.designer_alter_target = None;
                                    ws.designer_alter_ops.clear();
                                    let title = if is_alter {
                                        "alter_table.sql"
                                    } else {
                                        "create_table.sql"
                                    };
                                    ws.open_sql_in_new_tab(title, ddl_for_tab.clone(), window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("des-execute")
                            .primary()
                            .small()
                            .label(if self.designer_alter_target.is_some() {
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
                                ws.show_table_designer_modal = false;
                                ws.designer_alter_target = None;
                                ws.designer_alter_ops.clear();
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
            self.dump_status = Some(Err("Connect to a database first.".into()));
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        let tables: Vec<TableInfo> = self
            .schemas
            .iter()
            .flat_map(|s| s.tables.iter())
            .filter(|t| t.kind == TableKind::Table)
            .cloned()
            .collect();
        if tables.is_empty() {
            self.dump_status = Some(Err("No tables available to dump.".into()));
            cx.notify();
            return;
        }
        let default_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join("Desktop"))
            .ok()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.scripts_dir.clone());
        let save_rx = cx.prompt_for_new_path(&default_dir, Some("opengrip-dump.sql"));
        self.is_dumping = true;
        self.dump_status = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = save_rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    ws.is_dumping = false;
                    cx.notify();
                });
                return;
            };
            let rx = runtime::spawn_db(async move {
                let mut bundle = Vec::new();
                for tbl in tables {
                    let ddl = generate_table_ddl(&tbl, engine);
                    let qres = driver
                        .preview_table(&tbl.schema, &tbl.name, 50_000)
                        .await
                        .unwrap_or_else(|_| opengrip_core::QueryResult::empty(0));
                    bundle.push((tbl, ddl, qres));
                }
                build_sql_dump(&bundle, engine)
            });
            let Ok(sql_dump) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, &sql_dump);
            let _ = this.update(cx, |ws, cx| {
                ws.is_dumping = false;
                match write_res {
                    Ok(()) => {
                        let msg = format!(
                            "Exported SQL dump ({} bytes) to {}",
                            sql_dump.len(),
                            path.display()
                        );
                        ws.dump_status = Some(Ok(msg.clone()));
                        ws.status_notice = Some(msg);
                    }
                    Err(e) => {
                        ws.dump_status = Some(Err(format!("Failed writing dump: {e}")));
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
                ws.show_dump_modal = false;
                ws.execute_statements_in_active_tab(stmts, cx);
            });
        })
        .detach();
    }

    pub(super) fn render_dump_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools_summary = format!(
            "Detected CLI tools: pg_dump={} · pg_restore={} · mysqldump={} · sqlite3={}",
            if self.dump_tools.pg_dump {
                "✓"
            } else {
                "—"
            },
            if self.dump_tools.pg_restore {
                "✓"
            } else {
                "—"
            },
            if self.dump_tools.mysqldump {
                "✓"
            } else {
                "—"
            },
            if self.dump_tools.sqlite3 {
                "✓"
            } else {
                "—"
            },
        );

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
                            .child("Export a full transactional schema + data SQL dump using OpenGrip's pure-Rust exporter, or restore an existing .sql file."),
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
                            .child(
                                Button::new("run-sql-dump")
                                    .primary()
                                    .small()
                                    .label(if self.is_dumping {
                                        "Exporting..."
                                    } else {
                                        "Export Full SQL Dump..."
                                    })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.export_full_sql_dump(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("run-sql-restore")
                                    .secondary()
                                    .small()
                                    .label("Restore from .sql File...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.restore_sql_dump_file(window, cx);
                                    })),
                            ),
                    )
                    .when_some(self.dump_status.clone(), |v, st| {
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
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select CSV, TSV, JSON, or JSONL Data File".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let parsed = parse_import_file(&path);
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "imported_data".to_string());
            let _ = this.update_in(cx, |ws, window, cx| match parsed {
                Ok(data) => {
                    ws.import_wizard_table_input.update(cx, |inp, cx| {
                        inp.set_value(stem, window, cx);
                    });
                    ws.import_wizard_status = Some(Ok(format!(
                        "Loaded {} ({} cols × {} rows)",
                        data.source_format,
                        data.headers.len(),
                        data.rows.len()
                    )));
                    ws.import_wizard_data = Some(data);
                    cx.notify();
                }
                Err(e) => {
                    ws.import_wizard_status = Some(Err(format!("Parse error: {e}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn execute_import_wizard(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.import_wizard_data.clone() else {
            return;
        };
        let Some(driver) = self.active_driver() else {
            self.import_wizard_status = Some(Err("Connect to a database first.".into()));
            cx.notify();
            return;
        };
        let table = self
            .import_wizard_table_input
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
        let mut stmts = Vec::new();
        if self.import_wizard_create_table {
            stmts.push(infer_create_table_sql(&schema, &table, &data, engine));
        }
        stmts.extend(build_import_inserts(&schema, &table, &data, engine));
        let row_total = data.rows.len();

        let rx = runtime::spawn_db(async move { driver.execute_transaction(&stmts).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => {
                    let msg = format!("Imported {row_total} row(s) into {table}");
                    ws.import_wizard_status = Some(Ok(msg.clone()));
                    ws.status_notice = Some(msg);
                    ws.show_import_wizard_modal = false;
                    ws.refresh_schema(cx);
                    cx.notify();
                }
                Err(e) => {
                    ws.import_wizard_status = Some(Err(format!("Import failed: {e}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_import_wizard_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preview_summary = self.import_wizard_data.as_ref().map(|d| {
            format!(
                "Format: {} · Columns: {} · Rows: {}",
                d.source_format,
                d.headers.join(", "),
                d.rows.len()
            )
        });
        let can_run = self.import_wizard_data.is_some();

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
                    .gap_3()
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
                                    .child(Input::new(&self.import_wizard_table_input).small()),
                            )
                            .child(
                                Button::new("toggle-imp-create")
                                    .xsmall()
                                    .with_variant(if self.import_wizard_create_table {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(if self.import_wizard_create_table {
                                        "☑ Auto CREATE TABLE"
                                    } else {
                                        "☐ Existing Table"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.import_wizard_create_table =
                                            !ws.import_wizard_create_table;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when_some(preview_summary, |v, text| {
                        v.child(
                            div()
                                .p_2p5()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(text),
                        )
                    })
                    .when_some(self.import_wizard_status.clone(), |v, st| {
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
                    .when(can_run, |row| {
                        row.child(
                            Button::new("exec-imp-wiz")
                                .primary()
                                .small()
                                .label("▶ Import Atomically")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.execute_import_wizard(cx);
                                })),
                        )
                    }),
            )
    }

    pub(super) fn open_sessions_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.show_sessions_modal = true;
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
                name: "id".into(),
                data_type: "BIGINT".into(),
                is_pk: true,
                nullable: true, // PK implies NOT NULL
                default_val: String::new(),
            },
            DesignerColumn {
                name: "email".into(),
                data_type: "TEXT".into(),
                is_pk: false,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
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
                name: "id".into(),
                data_type: "INTEGER".into(),
                is_pk: true,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
                name: "balance".into(),
                data_type: "NUMERIC(12,2)".into(),
                is_pk: false,
                nullable: false,
                default_val: String::new(),
            },
            DesignerColumn {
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

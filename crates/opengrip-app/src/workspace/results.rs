use super::*;

pub(super) fn parse_date_picker_seed(value: &str) -> (Option<(i32, u32)>, Option<String>) {
    let trimmed = value.trim();
    let date_part = trimmed.split([' ', 'T']).next().unwrap_or("");
    let parts: Vec<&str> = date_part.split('-').collect();
    let mut year_month = None;
    if parts.len() == 3
        && let (Ok(y), Ok(m)) = (parts[0].parse::<i32>(), parts[1].parse::<u32>())
        && (1900..=2200).contains(&y)
        && (1..=12).contains(&m)
    {
        year_month = Some((y, m));
    }
    let mut time_out = None;
    if let Some(time_part) = trimmed.split([' ', 'T']).nth(1) {
        let clean = time_part
            .split(['+', '-', 'Z', '.'])
            .next()
            .unwrap_or("00:00:00");
        if clean.len() >= 5 {
            time_out = Some(if clean.len() == 5 {
                format!("{clean}:00")
            } else {
                clean[..8.min(clean.len())].to_string()
            });
        }
    }
    (year_month, time_out)
}

pub(super) fn calendar_prev_month(year: i32, month: u32) -> (i32, u32) {
    if month <= 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

pub(super) fn calendar_next_month(year: i32, month: u32) -> (i32, u32) {
    if month >= 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

pub(super) fn format_inspector_cell(val: &CellValue) -> String {
    match val {
        CellValue::Null => "NULL".to_string(),
        CellValue::Json(raw) => serde_json::from_str::<serde_json::Value>(raw)
            .and_then(|v| serde_json::to_string_pretty(&v))
            .unwrap_or_else(|_| raw.to_string()),
        CellValue::Bytes(bytes) => {
            let fmt_tag = crate::grid_power::detect_image_format(bytes)
                .map(|f| format!(" · detected {f} image"))
                .unwrap_or_default();
            let hex: String = bytes
                .chunks(16)
                .enumerate()
                .map(|(line, chunk)| {
                    let cols: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                    format!("{:04x}: {}", line * 16, cols.join(" "))
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("-- {} bytes (hex{fmt_tag})\n{hex}", bytes.len())
        }
        _ => val.display_text(),
    }
}

pub(super) fn build_insert_row_template(info: &TableInfo) -> String {
    let mut obj = serde_json::Map::new();
    for col in &info.columns {
        if col.is_primary_key && col.data_type.to_uppercase().contains("INT") {
            continue;
        }
        let sample = if col.nullable {
            serde_json::Value::Null
        } else if col.data_type.to_uppercase().contains("INT") {
            serde_json::Value::Number(0.into())
        } else if col.data_type.to_uppercase().contains("BOOL") {
            serde_json::Value::Bool(true)
        } else {
            serde_json::Value::String(String::new())
        };
        obj.insert(col.name.clone(), sample);
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(obj))
        .unwrap_or_else(|_| "{\n  \n}".to_string())
}

pub(super) fn parse_insert_row_json(raw: &str) -> Result<Vec<(String, CellValue)>, String> {
    let parsed: serde_json::Value =
        serde_json::from_str(raw).map_err(|err| format!("Invalid JSON object: {err}"))?;
    let Some(map) = parsed.as_object() else {
        return Err("Expected a JSON object mapping column -> value".to_string());
    };
    let values = map
        .iter()
        .map(|(k, v)| {
            let cell = match v {
                serde_json::Value::Null => CellValue::Null,
                serde_json::Value::Bool(b) => CellValue::Bool(*b),
                serde_json::Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        CellValue::Int(i)
                    } else if let Some(f) = n.as_f64() {
                        CellValue::Float(f)
                    } else {
                        CellValue::Decimal(Arc::from(n.to_string()))
                    }
                }
                serde_json::Value::String(s) => CellValue::Text(Arc::from(s.as_str())),
                other => CellValue::Json(Arc::from(other.to_string())),
            };
            (k.clone(), cell)
        })
        .collect();
    Ok(values)
}

pub(super) fn build_unlimited_export_sql(
    kind: TabKind,
    table_info: Option<&TableInfo>,
    engine: EngineKind,
    where_clause: &str,
    order_clause: &str,
    source_sql: Option<&str>,
) -> Option<String> {
    if kind == TabKind::TableViewer
        && let Some(tbl) = table_info
    {
        let mut sql = format!(
            "SELECT * FROM {}",
            qualified_table(&tbl.schema, &tbl.name, engine)
        );
        let where_trimmed = where_clause.trim();
        if !where_trimmed.is_empty() {
            sql.push_str(&format!(" WHERE {where_trimmed}"));
        }
        let order_trimmed = order_clause.trim();
        if !order_trimmed.is_empty() {
            sql.push_str(&format!(" ORDER BY {order_trimmed}"));
        }
        return Some(sql);
    }
    source_sql
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl OpenGripWorkspace {
    pub(super) fn selected_cell_fk_context(
        &self,
        _cx: &App,
    ) -> Option<(CellValue, Option<ForeignKeyInfo>, Vec<ReverseForeignKeyRef>)> {
        let tab = self.active_tab();
        let tbl = tab.table_info.as_ref()?;
        let (row_ix, col_ix) = tab.selected_cell?;
        let res = tab.active_result()?;
        let col_meta = res.columns.get(col_ix)?;
        let cell_val = res.rows.get(row_ix)?.get(col_ix)?.clone();
        if matches!(cell_val, CellValue::Null) {
            return None;
        }
        let outgoing = tbl.foreign_key_for_column(&col_meta.name).cloned();
        let incoming =
            find_referencing_foreign_keys(&self.schemas, &tbl.schema, &tbl.name, &col_meta.name);
        if outgoing.is_none() && incoming.is_empty() {
            return None;
        }
        Some((cell_val, outgoing, incoming))
    }

    pub(super) fn selected_cell_outgoing_fk(&self) -> Option<ForeignKeyInfo> {
        let tab = self.active_tab();
        let tbl = tab.table_info.as_ref()?;
        let (_, col_ix) = tab.selected_cell?;
        let res = tab.active_result()?;
        let col_meta = res.columns.get(col_ix)?;
        tbl.foreign_key_for_column(&col_meta.name).cloned()
    }

    pub(super) fn reset_fk_lookup(&mut self) {
        self.fk_lookup_open = false;
        self.fk_lookup_loading = false;
        self.fk_lookup_rows.clear();
        self.fk_lookup_error = None;
    }

    pub(super) fn toggle_fk_lookup(&mut self, cx: &mut Context<Self>) {
        if self.fk_lookup_open {
            self.reset_fk_lookup();
            cx.notify();
            return;
        }
        let Some(fk) = self.selected_cell_outgoing_fk() else {
            return;
        };
        let Some(driver) = self.active_driver() else {
            self.fk_lookup_open = true;
            self.fk_lookup_loading = false;
            self.fk_lookup_rows.clear();
            self.fk_lookup_error = Some("No active database connection".to_string());
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        let qtarget = qualified_table(&fk.target_schema, &fk.target_table, engine);
        let sql = limited_select("*", &qtarget, 50, engine);
        let target_col = fk.target_column.clone();
        self.fk_lookup_open = true;
        self.fk_lookup_loading = true;
        self.fk_lookup_rows.clear();
        self.fk_lookup_error = None;
        cx.notify();

        let task =
            crate::runtime::runtime().spawn(async move { driver.execute_query(&sql, 50).await });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.fk_lookup_loading = false;
                match outcome {
                    Ok(Ok(res)) => {
                        ws.fk_lookup_rows =
                            crate::grid_power::format_fk_lookup_rows(&res, &target_col);
                        ws.fk_lookup_error = None;
                    }
                    Ok(Err(err)) => {
                        ws.fk_lookup_error = Some(err.to_string());
                    }
                    Err(err) => {
                        ws.fk_lookup_error = Some(format!("Lookup task failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn jump_to_selected_foreign_key(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((val, outgoing, incoming)) = self.selected_cell_fk_context(cx) else {
            self.status_notice = Some(
                "Selected cell has no foreign key relationship (or value is NULL)".to_string(),
            );
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        if let Some(fk) = outgoing {
            let qtarget = qualified_table(&fk.target_schema, &fk.target_table, engine);
            let qcol = quote_ident_for(&fk.target_column, engine);
            let lit = sql_literal(&val, engine);
            let source = format!("{qtarget} WHERE {qcol} = {lit}");
            let sql = format!("{}\n", limited_select("*", &source, 500, engine));
            self.record_audit_log(SqlAuditCategory::FkNavigation, sql.clone(), 0, None, None);
            if let Some(target_tbl) =
                find_table_in_schemas(&self.schemas, &fk.target_schema, &fk.target_table).cloned()
            {
                self.open_sql_in_new_tab(
                    format!("fk_{}.sql", target_tbl.name),
                    sql.clone(),
                    window,
                    cx,
                );
                self.execute_statements_in_active_tab(vec![sql], cx);
                self.status_notice = Some(format!(
                    "Jumped via FK → {}.{} = {}",
                    fk.target_table,
                    fk.target_column,
                    val.display_text()
                ));
            } else {
                self.open_sql_in_new_tab(
                    format!("fk_{}.sql", fk.target_table),
                    sql.clone(),
                    window,
                    cx,
                );
                self.execute_statements_in_active_tab(vec![sql], cx);
            }
            cx.notify();
        } else if let Some(rev) = incoming.first() {
            self.jump_to_referencing_table(rev, &val, window, cx);
        }
    }

    pub(super) fn jump_to_referencing_table(
        &mut self,
        rev: &ReverseForeignKeyRef,
        val: &CellValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.active_engine();
        let qsrc = qualified_table(&rev.source_schema, &rev.source_table, engine);
        let qcol = quote_ident_for(&rev.source_column, engine);
        let lit = sql_literal(val, engine);
        let source = format!("{qsrc} WHERE {qcol} = {lit}");
        let sql = format!("{}\n", limited_select("*", &source, 500, engine));
        self.record_audit_log(SqlAuditCategory::FkNavigation, sql.clone(), 0, None, None);
        self.open_sql_in_new_tab(
            format!("refs_{}.sql", rev.source_table),
            sql.clone(),
            window,
            cx,
        );
        self.execute_statements_in_active_tab(vec![sql], cx);
        self.status_notice = Some(format!(
            "Showing referencing rows in {}.{} = {}",
            rev.source_table,
            rev.source_column,
            val.display_text()
        ));
        cx.notify();
    }

    pub(super) fn save_xlsx_from_export_modal(&mut self, cx: &mut Context<Self>) {
        let (_, table_name) = self.active_export_table_meta();
        let result = {
            let tbl = self.active_tab().table_state.read(cx);
            tbl.delegate().display_result().into_owned()
        };
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("{table_name}.xlsx")));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let res = write_xlsx_file(&path, &table_name, &result);
                let _ = this.update(cx, |ws, cx| {
                    match res {
                        Ok(()) => {
                            ws.modal_stack.remove(NativeDialogKind::Export);
                            ws.status_notice = Some(format!(
                                "Exported {} row(s) to Excel: {}",
                                result.rows.len(),
                                path.display()
                            ));
                        }
                        Err(e) => {
                            ws.status_notice = Some(format!("Excel export failed: {e}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn selected_cell_column_spec(
        &self,
    ) -> Option<(String, String, bool, ColumnInputKind)> {
        let (_, col_ix) = self.active_tab().selected_cell?;
        let res = self.active_tab().active_result()?;
        let col_meta = res.columns.get(col_ix)?;
        let col_name = col_meta.name.clone();
        if let Some(table) = self.active_tab().table_info.as_ref()
            && let Some(col_info) = table
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&col_name))
        {
            let mut enum_vals = col_info.enum_values.clone();
            if enum_vals.is_empty() {
                for chk in &table.check_constraints {
                    if chk
                        .expression
                        .to_ascii_lowercase()
                        .contains(&col_name.to_ascii_lowercase())
                        && let Some(vals) = extract_check_in_values(&chk.expression)
                    {
                        enum_vals = vals;
                        break;
                    }
                }
            }
            let kind = classify_column_type_with_meta(&col_info.data_type, &enum_vals);
            return Some((
                col_name,
                col_info.data_type.clone(),
                col_info.nullable,
                kind,
            ));
        }
        let kind = classify_column_type(&col_meta.type_name);
        Some((col_name, col_meta.type_name.clone(), true, kind))
    }

    pub(super) fn seed_date_picker_from_value(&mut self, value: &str) {
        let (ym, time) = parse_date_picker_seed(value);
        if let Some((y, m)) = ym {
            self.date_picker_year = y;
            self.date_picker_month = m;
        }
        if let Some(t) = time {
            self.date_picker_time = t;
        }
    }

    pub(super) fn apply_picked_date_value(
        &mut self,
        formatted: String,
        for_inspector: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cell_edit_error = None;
        if for_inspector {
            self.inspector_editor
                .update(cx, |ed, cx| ed.set_value(formatted.clone(), window, cx));
        } else {
            self.inline_edit_input
                .update(cx, |inp, cx| inp.set_value(formatted.clone(), window, cx));
        }
        self.date_picker_open = false;
        cx.notify();
    }

    pub(super) fn stage_direct_typed_cell_value(
        &mut self,
        new_val: CellValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let Some(pks) = self.active_tab().extract_pk_values(row_ix) else {
            self.cell_edit_error =
                Some("Cannot stage edit: primary key column missing".to_string());
            cx.notify();
            return;
        };
        let Some((col_name, _, nullable, _)) = self.selected_cell_column_spec() else {
            return;
        };
        if matches!(new_val, CellValue::Null) && !nullable {
            self.cell_edit_error = Some(format!("Column '{col_name}' is NOT NULL"));
            cx.notify();
            return;
        }
        let original = self
            .active_tab()
            .active_result()
            .and_then(|res| res.rows.get(row_ix))
            .and_then(|r| r.get(col_ix))
            .cloned()
            .unwrap_or(CellValue::Null);
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.set_cell_edit(CellEdit {
                row_ix,
                col_ix,
                column: col_name.clone(),
                old_value: original,
                new_value: new_val,
                pk_values: pks,
            });
        }
        self.cell_edit_error = None;
        self.date_picker_open = false;
        self.reset_fk_lookup();
        self.active_tab().sync_overlays_to_table(cx);
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        self.inline_edit_active = false;
        self.results_focus_handle.focus(window, cx);
        self.status_notice = Some(format!(
            "Staged edit on {col_name} — click ↑ Apply or press {} to commit",
            self.shortcut(ShortcutId::SaveScript)
        ));
        cx.notify();
    }

    pub(super) fn open_inline_cell_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            return;
        }
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let current = {
            let tbl = self.active_tab().table_state.read(cx);
            tbl.delegate().display_value(row_ix, col_ix).cloned()
        };
        let initial = match current {
            Some(CellValue::Null) | None => String::new(),
            Some(v) => v.display_text(),
        };
        self.cell_edit_error = None;
        self.reset_fk_lookup();
        self.seed_date_picker_from_value(&initial);
        self.date_picker_open = self
            .selected_cell_column_spec()
            .is_some_and(|(_, _, _, k)| {
                matches!(k, ColumnInputKind::Date | ColumnInputKind::DateTime)
            });
        self.inline_edit_active = true;
        self.inline_edit_input.update(cx, |inp, cx| {
            inp.set_value(initial, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn commit_inline_cell_edit(
        &mut self,
        set_null: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            self.inline_edit_active = false;
            self.cell_edit_error = None;
            cx.notify();
            return;
        };
        let raw_text = self.inline_edit_input.read(cx).value().to_string();
        let tab = self.active_tab();
        let Some(_pks) = tab.extract_pk_values(row_ix) else {
            self.cell_edit_error =
                Some("Cannot stage edit: primary key column missing".to_string());
            cx.notify();
            return;
        };
        let Some((col_name, data_type, nullable, _)) = self.selected_cell_column_spec() else {
            return;
        };
        let original = self
            .active_tab()
            .active_result()
            .and_then(|res| res.rows.get(row_ix))
            .and_then(|r| r.get(col_ix))
            .cloned()
            .unwrap_or(CellValue::Null);
        let validated = if set_null {
            if !nullable {
                Err(format!("Column '{col_name}' is NOT NULL"))
            } else {
                Ok(CellValue::Null)
            }
        } else {
            validate_and_parse_cell_input(&raw_text, &data_type, nullable, &col_name, &original)
        };
        let new_val = match validated {
            Ok(val) => val,
            Err(err_msg) => {
                self.cell_edit_error = Some(err_msg);
                cx.notify();
                return;
            }
        };
        let tab_idx = self.active_tab_idx;
        let selected_cells: Vec<(usize, usize)> = {
            let del = self.tabs[tab_idx].table_state.read(cx).delegate();
            let sel = del.selection();
            if sel.cell_count() > 1 {
                sel.cells
                    .iter()
                    .filter_map(|&(vr, dc)| del.visual_to_data_row(vr).map(|dr| (dr, dc)))
                    .collect()
            } else {
                vec![(row_ix, col_ix)]
            }
        };
        let mut staged = 0usize;
        let prev_cs = self.tabs[tab_idx].changeset.clone();
        for (dr, dc) in selected_cells {
            let Some(pks_i) = self.tabs[tab_idx].extract_pk_values(dr) else {
                continue;
            };
            let Some(orig_i) = self.tabs[tab_idx]
                .active_result()
                .and_then(|res| res.rows.get(dr))
                .and_then(|r| r.get(dc))
                .cloned()
            else {
                continue;
            };
            let Some(cn) = self.tabs[tab_idx]
                .active_result()
                .and_then(|res| res.columns.get(dc))
                .map(|c| c.name.clone())
            else {
                continue;
            };
            if let Some(cs) = self.tabs[tab_idx].changeset.as_mut() {
                cs.set_cell_edit(CellEdit {
                    row_ix: dr,
                    col_ix: dc,
                    column: cn,
                    old_value: orig_i,
                    new_value: new_val.clone(),
                    pk_values: pks_i,
                });
                staged += 1;
            }
        }
        if staged > 0
            && let Some(snap) = prev_cs
        {
            self.tabs[tab_idx].grid_undo.push(snap);
        }
        self.cell_edit_error = None;
        self.date_picker_open = false;
        self.reset_fk_lookup();
        self.active_tab().sync_overlays_to_table(cx);
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        self.inline_edit_active = false;
        self.active_tab()
            .table_state
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        self.status_notice = Some(if staged > 1 {
            format!(
                "Bulk-staged edit on {staged} cells — click ↑ Apply or press {} to commit",
                self.shortcut(ShortcutId::SaveScript)
            )
        } else {
            format!(
                "Staged inline edit on {col_name} — click ↑ Apply or press {} to commit",
                self.shortcut(ShortcutId::SaveScript)
            )
        });
        cx.notify();
    }

    pub(super) fn jump_to_foreign_key(
        &mut self,
        fk: &ForeignKeyInfo,
        value: &CellValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_table = self
            .schemas
            .iter()
            .flat_map(|s| s.tables.iter())
            .find(|t| {
                t.name.eq_ignore_ascii_case(&fk.target_table)
                    && (fk.target_schema.is_empty()
                        || t.schema.eq_ignore_ascii_case(&fk.target_schema))
            })
            .cloned();

        let Some(table) = target_table else {
            self.status_notice = Some(format!(
                "Referenced table '{}' not found in loaded schema",
                fk.target_table
            ));
            cx.notify();
            return;
        };

        let engine = self.active_engine();
        let where_expr = format!(
            "{} = {}",
            quote_ident_for(&fk.target_column, engine),
            sql_literal(value, engine)
        );
        self.preview_table_with_filter(&table, Some(where_expr), window, cx);
    }

    pub(super) fn on_cell_selected(
        &mut self,
        tab_id: Uuid,
        row_ix: usize,
        visual_col_ix: usize,
        open_drawer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.tab_idx_by_id(tab_id) else {
            return;
        };
        let (has_cols, data_row, col_opt) = {
            let tbl = self.tabs[idx].table_state.read(cx);
            let del = tbl.delegate();
            let has_cols = !del.current_result().columns.is_empty();
            let data_row = del.visual_to_data_row(row_ix);
            let col_opt = if visual_col_ix == 0 {
                del.visual_to_data_col(1).or(Some(0))
            } else {
                del.visual_to_data_col(visual_col_ix)
            };
            (has_cols, data_row, col_opt)
        };
        let Some(data_row) = data_row else {
            return;
        };
        if visual_col_ix == 0 {
            // Clicked the `#` row-number gutter: track the row for row-level actions (e.g. Delete Row)
            // without opening the cell inspector.
            if has_cols {
                let first_col = col_opt.unwrap_or(0);
                self.tabs[idx].selected_cell = Some((data_row, first_col));
                if idx == self.active_tab_idx && self.show_inspector {
                    self.load_selected_cell_into_inspector(window, cx);
                }
            }
            cx.notify();
            return;
        }
        let Some(col_ix) = col_opt else {
            return;
        };
        self.tabs[idx].selected_cell = Some((data_row, col_ix));
        if idx == self.active_tab_idx {
            if open_drawer {
                self.open_inspector_focused(window, cx);
                return;
            }
            self.load_selected_cell_into_inspector(window, cx);
        } else if open_drawer {
            self.show_inspector = true;
        }
        cx.notify();
    }

    pub(super) fn open_inspector_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_inspector = true;
        self.load_selected_cell_into_inspector(window, cx);
        self.inspector_editor.update(cx, |ed, cx| {
            ed.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn load_selected_cell_into_inspector(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let cell_val = {
            let table = self.active_tab().table_state.read(cx);
            table.delegate().display_value(row_ix, col_ix).cloned()
        };
        let Some(val) = cell_val else {
            return;
        };

        let formatted = format_inspector_cell(&val);

        self.inspector_editor.update(cx, |ed, cx| {
            ed.set_value(formatted, window, cx);
        });
    }

    pub(super) fn is_active_tab_editable(&self) -> bool {
        let is_ro = self
            .connection_by_id(self.active_tab().connection_id)
            .is_some_and(|e| e.config.read_only);
        !is_ro && self.active_tab().has_editable_result()
    }

    pub(super) fn apply_inspector_cell_edit(
        &mut self,
        set_null: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_active_tab_editable() {
            self.status_notice =
                Some("Editing requires a writable Table Viewer tab with a Primary Key".to_string());
            cx.notify();
            return;
        }
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let Some(pk_values) = self.active_tab().extract_pk_values(row_ix) else {
            self.status_notice = Some("Could not resolve primary key for row".to_string());
            cx.notify();
            return;
        };
        let Some((col_name, data_type, nullable, _)) = self.selected_cell_column_spec() else {
            return;
        };
        let old_val = self
            .active_tab()
            .active_result()
            .and_then(|res| res.rows.get(row_ix))
            .and_then(|r| r.get(col_ix))
            .cloned()
            .unwrap_or(CellValue::Null);

        let validated = if set_null {
            if !nullable {
                Err(format!("Column '{col_name}' is NOT NULL"))
            } else {
                Ok(CellValue::Null)
            }
        } else {
            let raw = self.inspector_editor.read(cx).value().to_string();
            validate_and_parse_cell_input(&raw, &data_type, nullable, &col_name, &old_val)
        };
        let new_val = match validated {
            Ok(val) => val,
            Err(err_msg) => {
                self.cell_edit_error = Some(err_msg);
                cx.notify();
                return;
            }
        };
        self.cell_edit_error = None;
        self.date_picker_open = false;

        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.set_cell_edit(CellEdit {
                row_ix,
                col_ix,
                column: col_name.clone(),
                old_value: old_val,
                new_value: new_val,
                pk_values,
            });
        }
        self.active_tab().sync_overlays_to_table(cx);
        self.load_selected_cell_into_inspector(window, cx);
        let pending = self.active_tab().pending_edits_count();
        self.status_notice = Some(format!(
            "Staged edit on {col_name} ({pending} pending change(s) — click Review SQL & Commit)"
        ));
        cx.notify();
    }

    pub(super) fn revert_inspector_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.revert_cell(row_ix, col_ix);
        }
        self.active_tab().sync_overlays_to_table(cx);
        self.load_selected_cell_into_inspector(window, cx);
        self.status_notice = Some("Reverted cell edit".to_string());
        cx.notify();
    }

    pub(super) fn toggle_delete_selected_row(&mut self, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            return;
        }
        let Some((row_ix, _)) = self.active_tab().selected_cell else {
            return;
        };
        let Some(pk_values) = self.active_tab().extract_pk_values(row_ix) else {
            return;
        };
        let marked = if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.toggle_delete_row(row_ix, pk_values)
        } else {
            false
        };
        self.active_tab().sync_overlays_to_table(cx);
        self.status_notice = Some(if marked {
            format!("Marked row {} for DELETE (pending commit)", row_ix + 1)
        } else {
            format!("Unmarked row {} from deletion", row_ix + 1)
        });
        cx.notify();
    }

    pub(super) fn discard_pending_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.clear();
        }
        self.active_tab_mut().grid_undo.clear();
        self.active_tab().sync_overlays_to_table(cx);
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        self.modal_stack.remove(NativeDialogKind::SqlDiff);
        self.status_notice = Some("Discarded all pending changes".to_string());
        cx.notify();
    }

    pub(super) fn open_diff_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.active_engine();
        let Some(cs) = self.active_tab().changeset.as_ref() else {
            self.status_notice = Some("No editable table active".to_string());
            cx.notify();
            return;
        };
        if cs.is_empty() {
            self.status_notice = Some("No pending changes to commit".to_string());
            cx.notify();
            return;
        }
        let script = cs.preview_script(engine);
        self.close_all_modals();
        self.diff_preview_editor.update(cx, |ed, cx| {
            ed.set_value(script, window, cx);
        });
        self.modal_stack.push(NativeDialogKind::SqlDiff);
        cx.notify();
    }

    pub(super) fn refresh_active_result_after_mutation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab().kind == TabKind::TableViewer {
            self.apply_table_filters(false, window, cx);
        } else if let Some(src_sql) = self
            .active_tab()
            .active_statement_result()
            .map(|r| r.source_sql.clone())
            .filter(|s| !s.trim().is_empty())
        {
            self.execute_statements_in_active_tab(vec![src_sql], cx);
        }
    }

    pub(super) fn toggle_auto_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab_idx = self.active_tab_idx;
        let tab_id = self.active_tab().id;
        let conn_id = self.active_connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = self.effective_tab_driver(tab_idx) else {
            self.status_notice = Some("Connect to the database before changing Tx mode".into());
            cx.notify();
            return;
        };
        if !driver.supports_transactions() {
            self.status_notice = Some(format!(
                "{} uses auto-commit (multi-statement transactions not supported)",
                entry.config.engine().display_name()
            ));
            cx.notify();
            return;
        }
        let has_session = self.active_tab().session_driver.is_some();
        let cur_auto = if has_session {
            self.active_tab().auto_commit
        } else {
            entry.auto_commit
        };
        let cur_in_tx = self.active_tab().in_transaction || entry.in_transaction;

        if cur_auto {
            self.active_tab_mut().auto_commit = false;
            if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == conn_id) {
                slot.auto_commit = false;
            }
            self.status_notice = Some(format!(
                "Switched {} to Manual Tx — writes stay uncommitted until Commit/Rollback",
                entry.config.name
            ));
            cx.notify();
        } else if cur_in_tx {
            // Switching from Manual -> Auto commits any open transaction first (DataGrip behavior).
            let name = entry.config.name.clone();
            self.is_committing = true;
            self.status_notice = Some(format!(
                "Committing open transaction on {name} before switching to Auto..."
            ));
            cx.notify();
            let rx = runtime::spawn_db(async move { driver.commit_transaction().await });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(outcome) = rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.is_committing = false;
                    match outcome {
                        Ok(()) => {
                            if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                                ws.tabs[idx].auto_commit = true;
                                ws.tabs[idx].in_transaction = false;
                                ws.tabs[idx].uncommitted_changes = 0;
                            }
                            if let Some(slot) =
                                ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                            {
                                slot.auto_commit = true;
                                slot.in_transaction = false;
                                slot.uncommitted_changes = 0;
                            }
                            ws.status_notice = Some(format!(
                                "Committed open transaction on {name} and switched to Auto-commit"
                            ));
                            ws.refresh_schema(cx);
                        }
                        Err(err) => {
                            ws.status_notice = Some(format!("Commit failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            self.active_tab_mut().auto_commit = true;
            if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == conn_id) {
                slot.auto_commit = true;
            }
            self.status_notice = Some(format!("Switched {} to Auto-commit", entry.config.name));
            cx.notify();
        }
    }

    pub(super) fn commit_manual_transaction(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_idx = self.active_tab_idx;
        let tab_id = self.active_tab().id;
        let conn_id = self.active_connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        if !(self.active_tab().in_transaction || entry.in_transaction) {
            return;
        }
        let Some(driver) = self.effective_tab_driver(tab_idx) else {
            return;
        };
        let name = entry.config.name.clone();
        self.is_committing = true;
        self.status_notice = Some(format!("Committing transaction on {name}..."));
        cx.notify();

        let rx = runtime::spawn_db(async move { driver.commit_transaction().await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_committing = false;
                match outcome {
                    Ok(()) => {
                        if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                            ws.tabs[idx].in_transaction = false;
                            ws.tabs[idx].uncommitted_changes = 0;
                        }
                        if let Some(slot) =
                            ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                        {
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                        }
                        ws.status_notice = Some(format!("Committed transaction on {name}"));
                        ws.refresh_schema(cx);
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error = Some(format!("Commit failed: {err}"));
                        ws.status_notice = Some("Commit failed".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn rollback_manual_transaction(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_idx = self.active_tab_idx;
        let tab_id = self.active_tab().id;
        let conn_id = self.active_connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        if !(self.active_tab().in_transaction || entry.in_transaction) {
            return;
        }
        let Some(driver) = self.effective_tab_driver(tab_idx) else {
            return;
        };
        let name = entry.config.name.clone();
        self.is_committing = true;
        self.status_notice = Some(format!("Rolling back transaction on {name}..."));
        cx.notify();

        let rx = runtime::spawn_db(async move { driver.rollback_transaction().await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_committing = false;
                match outcome {
                    Ok(()) => {
                        if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                            ws.tabs[idx].in_transaction = false;
                            ws.tabs[idx].uncommitted_changes = 0;
                        }
                        if let Some(slot) =
                            ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                        {
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                        }
                        ws.status_notice = Some(format!("Rolled back transaction on {name}"));
                        ws.refresh_schema(cx);
                        ws.refresh_active_result_after_mutation(window, cx);
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error = Some(format!("Rollback failed: {err}"));
                        ws.status_notice = Some("Rollback failed".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn commit_pending_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab_idx = self.active_tab_idx;
        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = self.effective_tab_driver(tab_idx) else {
            return;
        };
        let engine = entry.config.engine();
        let conn_name = entry.config.name.clone();
        let auto_commit_eff = if self.active_tab().session_driver.is_some() {
            self.active_tab().auto_commit
        } else {
            entry.auto_commit
        };
        let manual_mode = !auto_commit_eff && driver.supports_transactions();
        let already_in_tx = self.active_tab().in_transaction || entry.in_transaction;

        let Some(cs) = self.active_tab().changeset.as_ref() else {
            return;
        };
        let stmts = cs.generate_sql(engine);
        if stmts.is_empty() {
            self.modal_stack.remove(NativeDialogKind::SqlDiff);
            cx.notify();
            return;
        }
        let stmt_count = stmts.len();

        let combined_sql = cs.preview_script(engine);
        self.is_committing = true;
        self.status_notice = Some(if manual_mode {
            format!("Applying {stmt_count} change(s) in manual transaction...")
        } else {
            format!("Applying & committing {stmt_count} change(s)...")
        });
        cx.notify();

        let rx = runtime::spawn_db(async move {
            if manual_mode {
                if !already_in_tx {
                    driver.begin_transaction().await?;
                }
                let mut total_affected = 0u64;
                for stmt in &stmts {
                    let res = driver.execute_query(stmt, 1).await?;
                    total_affected += res.rows_affected.unwrap_or(0);
                }
                Ok(total_affected)
            } else {
                driver.execute_transaction(&stmts).await
            }
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_committing = false;
                match outcome {
                    Ok(affected) => {
                        let _ = ws.store.record_history(&NewHistoryEntry {
                            connection_id: conn_id,
                            connection_name: conn_name,
                            engine,
                            sql: combined_sql,
                            elapsed_ms: 0,
                            row_count: Some(affected),
                            succeeded: true,
                            error_message: None,
                        });
                        if manual_mode {
                            if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                                ws.tabs[idx].in_transaction = true;
                                ws.tabs[idx].uncommitted_changes += stmt_count;
                            }
                            if let Some(slot) =
                                ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                            {
                                slot.in_transaction = true;
                                slot.uncommitted_changes += stmt_count;
                            }
                        }
                        if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                            if let Some(cs) = ws.tabs[idx].changeset.as_mut() {
                                cs.clear();
                            }
                            ws.tabs[idx].grid_undo.clear();
                            ws.tabs[idx].sync_overlays_to_table(cx);
                        }
                        ws.modal_stack.remove(NativeDialogKind::SqlDiff);
                        ws.status_notice = Some(if manual_mode {
                            format!(
                                "Applied {affected} row(s) in open transaction — click Commit or Rollback"
                            )
                        } else {
                            format!("Applied & committed ({affected} row(s) affected)")
                        });
                        ws.reload_history(cx);
                        ws.refresh_active_result_after_mutation(window, cx);
                        ws.refresh_schema(cx);
                    }
                    Err(err) => {
                        let err_str = err.to_string();
                        let _ = ws.store.record_history(&NewHistoryEntry {
                            connection_id: conn_id,
                            connection_name: conn_name,
                            engine,
                            sql: combined_sql,
                            elapsed_ms: 0,
                            row_count: None,
                            succeeded: false,
                            error_message: Some(err_str.clone()),
                        });
                        ws.modal_stack.remove(NativeDialogKind::SqlDiff);
                        ws.active_tab_mut().last_error =
                            Some(format!("Apply failed (rolled back): {err_str}"));
                        ws.status_notice = Some("Apply failed (rolled back)".to_string());
                        ws.reload_history(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_insert_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            self.status_notice = Some("Open a writable table (▶) to insert rows".to_string());
            cx.notify();
            return;
        }
        let Some(info) = self.active_tab().table_info.as_ref() else {
            return;
        };
        let template = build_insert_row_template(info);
        self.close_all_modals();
        self.insert_row_editor.update(cx, |ed, cx| {
            ed.set_value(template, window, cx);
        });
        self.insert_error = None;
        self.modal_stack.push(NativeDialogKind::InsertRow);
        cx.notify();
    }

    pub(super) fn stage_insert_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.insert_row_editor.read(cx).value().to_string();
        let values = match parse_insert_row_json(&raw) {
            Ok(v) => v,
            Err(err) => {
                self.insert_error = Some(err);
                cx.notify();
                return;
            }
        };

        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.add_insert_row(values);
        }
        self.modal_stack.remove(NativeDialogKind::InsertRow);
        self.insert_error = None;
        self.open_diff_modal(window, cx);
    }

    pub(super) fn export_results_to_file(
        &mut self,
        format: ExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(res) = self.active_tab().active_result().cloned() else {
            self.status_notice = Some("No query results to export".to_string());
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        let (schema, table) = self
            .active_tab()
            .table_info
            .as_ref()
            .map(|t| (t.schema.clone(), t.name.clone()))
            .unwrap_or_else(|| (String::new(), "query_result".to_string()));

        let content = match format {
            ExportFormat::Csv => res.to_csv(),
            ExportFormat::Jsonl => res.to_jsonl(),
            ExportFormat::SqlInserts => res.to_sql_inserts(&schema, &table, engine),
            ExportFormat::Markdown => res.to_markdown(),
        };

        let suggested = format!("{table}.{}", format.extension());
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let row_count = res.rows.len();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, content);
            let _ = this.update(cx, |ws, cx| match write_res {
                Ok(()) => {
                    ws.status_notice = Some(format!(
                        "Exported {row_count} rows as {} to {}",
                        format.label(),
                        path.display()
                    ));
                    cx.notify();
                }
                Err(err) => {
                    ws.status_notice = Some(format!("Export failed: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn import_csv_into_active_table(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_active_tab_editable() {
            self.status_notice =
                Some("Open a writable Table Viewer tab first to import CSV".to_string());
            cx.notify();
            return;
        }
        let Some(info) = self.active_tab().table_info.clone() else {
            return;
        };
        let Some(driver) = self.active_driver() else {
            return;
        };
        let engine = self.active_engine();

        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format!("Import CSV into {}", info.qualified_name()).into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let csv_text = match std::fs::read_to_string(&path) {
                Ok(s) => s,
                Err(err) => {
                    let _ = this.update(cx, |ws, cx| {
                        ws.active_tab_mut().last_error = Some(format!("Failed to read CSV: {err}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let stmts = match csv_to_insert_statements(&info.schema, &info.name, engine, &csv_text)
            {
                Ok(s) => s,
                Err(err) => {
                    let _ = this.update(cx, |ws, cx| {
                        ws.active_tab_mut().last_error = Some(format!("CSV parse error: {err}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let count = stmts.len();
            let tx_rx = runtime::spawn_db(async move { driver.execute_transaction(&stmts).await });
            let Ok(tx_res) = tx_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                match tx_res {
                    Ok(affected) => {
                        ws.status_notice = Some(format!(
                            "Imported {count} CSV row(s) into {} ({affected} affected)",
                            info.name
                        ));
                        ws.apply_table_filters(false, window, cx);
                        ws.refresh_schema(cx);
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error =
                            Some(format!("CSV import rolled back: {err}"));
                        ws.status_notice = Some("CSV import failed".to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_table_filters(
        &mut self,
        reset_page: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_table_viewer = self.active_tab().kind == TabKind::TableViewer;
        let Some(info) = self.active_tab().table_info.clone() else {
            return;
        };
        if reset_page {
            self.active_tab_mut().page_index = 0;
        }
        let where_clause = self
            .active_tab()
            .filter_where_input
            .read(cx)
            .value()
            .to_string();
        let order_by = self
            .active_tab()
            .filter_order_input
            .read(cx)
            .value()
            .to_string();
        let limit = if is_table_viewer {
            self.active_tab().page_size.max(1)
        } else {
            self.max_rows.max(1)
        };
        let offset = self.active_tab().page_index * limit;
        let engine = self.active_engine();

        // Fetch `limit + 1` rows so the driver sets `truncated = true` iff a next page exists.
        let sql = build_table_query(
            &info.schema,
            &info.name,
            engine,
            Some(where_clause.as_str()),
            Some(order_by.as_str()),
            limit.saturating_add(1),
            offset,
        );
        if is_table_viewer {
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(sql.clone(), window, cx);
            });
        }
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.clear();
        }
        self.execute_statements_in_active_tab(vec![sql], cx);
    }

    pub(super) fn clear_table_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab().filter_where_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.active_tab().filter_order_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.apply_table_filters(true, window, cx);
    }

    pub(super) fn go_to_page(
        &mut self,
        target_page: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab().is_running {
            return;
        }
        if self.active_tab().pending_edits_count() > 0 {
            self.status_notice =
                Some("Apply or discard pending edits before changing pages.".to_string());
            cx.notify();
            return;
        }
        let cur = self
            .active_tab()
            .active_statement_result()
            .and_then(StatementResult::page_info)
            .map(|p| p.page_index)
            .unwrap_or(self.active_tab().page_index);
        if self.active_tab().kind == TabKind::TableViewer {
            self.active_tab_mut().page_index = target_page;
            self.apply_table_filters(false, window, cx);
            return;
        }
        if target_page == cur {
            return;
        }
        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let ridx = self.active_tab().active_result_idx;
        let Some(stmt_res) = self.active_tab().results.get(ridx).cloned() else {
            return;
        };
        let Some(page) = stmt_res.page_info() else {
            return;
        };
        if !page.can_paginate {
            return;
        }
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = entry.driver else {
            return;
        };
        let engine = entry.config.engine();
        let page_size = page.page_size.max(1);
        let Some(wrapped_sql) =
            wrap_paginated_select(&stmt_res.source_sql, engine, page_size, target_page)
        else {
            return;
        };
        let result_id = stmt_res.id;
        self.active_tab_mut().is_running = true;
        cx.notify();
        let rx =
            runtime::spawn_db(async move { driver.execute_query(&wrapped_sql, page_size).await });
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                    let tab = &mut ws.tabs[tab_idx];
                    tab.is_running = false;
                    match outcome {
                        Ok(qres) => {
                            let has_next = qres.truncated;
                            let count = qres.rows.len();
                            let elapsed = qres.elapsed_ms;
                            if let Some(slot) = tab.results.iter_mut().find(|r| r.id == result_id)
                                && let OutputContent::Query {
                                    ref mut result,
                                    ref mut page_index,
                                    ref mut has_next_page,
                                    ..
                                } = slot.content
                            {
                                *result = qres;
                                *page_index = target_page;
                                *has_next_page = has_next;
                            }
                            tab.selected_cell = None;
                            tab.sync_active_result_to_table(cx);
                            ws.status_notice = Some(format!(
                                "Page {} · {count} rows · {elapsed} ms",
                                target_page + 1
                            ));
                        }
                        Err(err) => {
                            ws.status_notice = Some(format!("Page jump failed: {err}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn count_active_result_rows(&mut self, cx: &mut Context<Self>) {
        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let ridx = self.active_tab().active_result_idx;
        let Some(stmt_res) = self.active_tab().results.get(ridx).cloned() else {
            return;
        };
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = entry.driver else {
            return;
        };
        let engine = entry.config.engine();
        let count_sql = if self.active_tab().kind == TabKind::TableViewer
            && let Some(ref info) = self.active_tab().table_info
        {
            let qtable = qualified_table(&info.schema, &info.name, engine);
            let where_clause = self
                .active_tab()
                .filter_where_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if where_clause.is_empty() {
                format!("SELECT COUNT(*) AS total_rows FROM {qtable}")
            } else {
                format!("SELECT COUNT(*) AS total_rows FROM {qtable} WHERE {where_clause}")
            }
        } else if let Some(q) = build_count_query(&stmt_res.source_sql, engine) {
            q
        } else {
            self.status_notice = Some("Cannot compute COUNT(*) for this statement.".to_string());
            cx.notify();
            return;
        };
        let result_id = stmt_res.id;
        if let Some(slot) = self.tabs[self.active_tab_idx]
            .results
            .iter_mut()
            .find(|r| r.id == result_id)
            && let OutputContent::Query {
                ref mut is_counting,
                ..
            } = slot.content
        {
            *is_counting = true;
        }
        cx.notify();
        let rx = runtime::spawn_db(async move { driver.execute_query(&count_sql, 1).await });
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ =
                this.update(cx, |ws, cx| {
                    if let Some(tab_idx) = ws.tab_idx_by_id(tab_id)
                        && let Some(slot) = ws.tabs[tab_idx]
                            .results
                            .iter_mut()
                            .find(|r| r.id == result_id)
                        && let OutputContent::Query {
                            ref mut total_rows,
                            ref mut is_counting,
                            ..
                        } = slot.content
                    {
                        *is_counting = false;
                        match outcome {
                            Ok(qres) => {
                                let parsed = qres.rows.first().and_then(|r| r.first()).and_then(
                                    |c| match c {
                                        CellValue::Int(i) if *i >= 0 => Some(*i as u64),
                                        _ => c.display_text().trim().parse::<u64>().ok(),
                                    },
                                );
                                *total_rows = parsed;
                                if let Some(n) = parsed {
                                    ws.status_notice = Some(format!("Total rows: {n}"));
                                }
                            }
                            Err(err) => {
                                ws.status_notice = Some(format!("COUNT(*) failed: {err}"));
                            }
                        }
                    }
                    cx.notify();
                });
        })
        .detach();
    }

    pub(super) fn paginate_active_result(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab().is_running {
            return;
        }
        if self.active_tab().pending_edits_count() > 0 {
            self.status_notice =
                Some("Apply or discard pending edits before changing pages.".to_string());
            cx.notify();
            return;
        }
        if self.active_tab().kind == TabKind::TableViewer {
            if delta < 0 {
                if self.active_tab().page_index > 0 {
                    self.active_tab_mut().page_index -= 1;
                    self.apply_table_filters(false, window, cx);
                }
            } else if delta > 0 {
                let has_next = self
                    .active_tab()
                    .active_statement_result()
                    .and_then(StatementResult::page_info)
                    .is_some_and(|p| p.has_next());
                if has_next {
                    self.active_tab_mut().page_index += 1;
                    self.apply_table_filters(false, window, cx);
                }
            }
            return;
        }

        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let ridx = self.active_tab().active_result_idx;
        let Some(stmt_res) = self.active_tab().results.get(ridx).cloned() else {
            return;
        };
        let Some(page) = stmt_res.page_info() else {
            return;
        };
        if !page.can_paginate {
            return;
        }
        let target_page = if delta < 0 {
            if !page.has_prev() {
                return;
            }
            page.page_index.saturating_sub(1)
        } else {
            if !page.has_next() {
                return;
            }
            page.page_index.saturating_add(1)
        };

        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = entry.driver else {
            self.status_notice = Some("Connection is disconnected.".to_string());
            cx.notify();
            return;
        };
        let engine = entry.config.engine();
        let conn_name = entry.config.name.clone();
        let page_size = page.page_size.max(1);
        let Some(wrapped_sql) =
            wrap_paginated_select(&stmt_res.source_sql, engine, page_size, target_page)
        else {
            return;
        };

        let (abort_tx, mut abort_rx) = tokio::sync::oneshot::channel::<()>();
        let abort_slot = Arc::new(Mutex::new(Some(abort_tx)));
        let driver_cancel = driver.cancel_handle();
        let combined_cancel = opengrip_core::CancelHandle::new(move || {
            if let Some(ref c) = driver_cancel {
                c.cancel();
            }
            if let Ok(mut guard) = abort_slot.lock()
                && let Some(tx) = guard.take()
            {
                let _ = tx.send(());
            }
        });

        let result_id = stmt_res.id;
        {
            let tab = self.active_tab_mut();
            tab.is_running = true;
            tab.last_error = None;
            tab.active_cancel = Some(combined_cancel);
            tab.running_query = Some(RunningQueryInfo {
                sql: format!("(Page {}) {}", target_page + 1, stmt_res.source_sql),
                connection_name: conn_name,
                engine,
                started_at: Instant::now(),
            });
        }
        self.status_notice = Some(format!("Loading page {}...", target_page + 1));
        self.spawn_running_timer_ticker(tab_id, None, cx);
        cx.notify();

        let rx = runtime::spawn_db(async move {
            tokio::select! {
                biased;
                _ = &mut abort_rx => Err(opengrip_core::DbError::Cancelled),
                res = driver.execute_query(&wrapped_sql, page_size) => res,
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                let mut was_cancelled = false;
                if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                    let tab = &mut ws.tabs[tab_idx];
                    tab.is_running = false;
                    tab.running_query = None;
                    tab.active_cancel = None;
                    match outcome {
                        Ok(qres) => {
                            let has_next = qres.truncated;
                            let count = qres.rows.len();
                            let elapsed = qres.elapsed_ms;
                            if let Some(slot) = tab.results.iter_mut().find(|r| r.id == result_id)
                                && let OutputContent::Query {
                                    ref mut result,
                                    ref mut page_index,
                                    ref mut has_next_page,
                                    ..
                                } = slot.content
                            {
                                *result = qres;
                                *page_index = target_page;
                                *has_next_page = has_next;
                            }
                            if let Some(cs) = tab.changeset.as_mut() {
                                cs.clear();
                            }
                            tab.grid_undo.clear();
                            tab.selected_cell = None;
                            tab.sync_active_result_to_table(cx);
                            ws.status_notice = Some(format!(
                                "Page {} · {count} rows · {elapsed} ms",
                                target_page + 1
                            ));
                        }
                        Err(opengrip_core::DbError::Cancelled) => {
                            was_cancelled = true;
                            ws.status_notice = Some("Query stopped by user".to_string());
                        }
                        Err(err) => {
                            tab.last_error = Some(err.to_string());
                            ws.status_notice = Some(format!("Page load failed: {err}"));
                        }
                    }
                }
                if !was_cancelled {
                    ws.bottom_tab = BottomTab::Output;
                    ws.pending_focus_results = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn set_max_rows(&mut self, max_rows: usize, cx: &mut Context<Self>) {
        self.max_rows = max_rows;
        let _ = self
            .store
            .set_setting(MAX_ROWS_SETTING_KEY, &max_rows.to_string());
        self.status_notice = Some(format!("Default query row limit set to {max_rows}"));
        cx.notify();
    }

    pub(super) fn active_export_table_meta(&self) -> (String, String) {
        self.active_tab()
            .table_info
            .as_ref()
            .map(|t| (t.schema.clone(), t.name.clone()))
            .unwrap_or_else(|| (String::new(), "results".to_string()))
    }

    pub(super) fn build_export_options(
        &self,
        format: DataExtractorFormat,
        include_headers: bool,
        delimiter: CsvDelimiter,
        max_rows: Option<usize>,
    ) -> ExportOptions {
        let (schema, table) = self.active_export_table_meta();
        ExportOptions {
            format,
            include_headers,
            delimiter,
            schema,
            table,
            engine: self.active_engine(),
            max_rows,
        }
    }

    pub(super) fn copy_selection_formatted(&mut self, cx: &mut Context<Self>) {
        let opts = self.build_export_options(
            self.copy_format,
            self.copy_include_headers,
            CsvDelimiter::Comma,
            None,
        );
        let (payload, desc) = {
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            let res = del.display_result();
            if res.rows.is_empty() || res.columns.is_empty() {
                return;
            }
            let sel = del.selection();
            if !sel.is_empty() {
                let text = res.extract_formatted(Some(sel), &opts);
                let label = sel
                    .summary()
                    .map(|s| format!("{s} cell(s)"))
                    .unwrap_or_else(|| "selection".to_string());
                (text, label)
            } else {
                let text = res.extract_formatted(None, &opts);
                (text, format!("{} row(s)", res.rows.len()))
            }
        };
        if payload.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(payload));
        self.status_notice = Some(format!("Copied {desc} as {}", self.copy_format.label()));
        cx.notify();
    }

    pub(super) fn select_all_grid_cells(&mut self, cx: &mut Context<Self>) {
        self.active_tab().table_state.update(cx, |table, cx| {
            table.delegate_mut().select_all();
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn clear_grid_selection(&mut self, cx: &mut Context<Self>) {
        self.active_tab().table_state.update(cx, |table, cx| {
            table.delegate_mut().clear_selection();
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn set_copy_format(&mut self, fmt: DataExtractorFormat, cx: &mut Context<Self>) {
        self.copy_format = fmt;
        self.active_popover = None;
        let _ = self.store.set_setting(COPY_FORMAT_SETTING_KEY, fmt.id());
        self.status_notice = Some(format!("Copy format set to {}", fmt.label()));
        cx.notify();
    }

    pub(super) fn open_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (has_rows, has_multi_sel) = {
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            (
                !del.current_result().rows.is_empty(),
                del.selection().cell_count() > 1,
            )
        };
        if !has_rows {
            self.status_notice = Some("No query results available to download".into());
            cx.notify();
            return;
        }
        self.close_all_modals();
        self.export_format = self.copy_format;
        self.export_include_headers = self.copy_include_headers;
        self.export_selected_only = has_multi_sel;
        self.export_all_no_limit = false;
        self.export_is_fetching_all = false;
        self.modal_stack.push(NativeDialogKind::Export);
        self.refresh_export_preview(window, cx);
        cx.notify();
    }

    pub(super) fn open_export_modal_all_rows(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.export_format = self.copy_format;
        self.export_include_headers = self.copy_include_headers;
        self.export_selected_only = false;
        self.export_all_no_limit = true;
        self.export_is_fetching_all = false;
        self.modal_stack.push(NativeDialogKind::Export);
        self.refresh_export_preview(window, cx);
        cx.notify();
    }

    pub(super) fn active_unlimited_export_sql(&self, cx: &App) -> Option<String> {
        let tab = self.active_tab();
        let where_clause = tab.filter_where_input.read(cx).value().to_string();
        let order_clause = tab.filter_order_input.read(cx).value().to_string();
        let source_sql = tab.active_statement_result().map(|r| r.source_sql.as_str());
        build_unlimited_export_sql(
            tab.kind,
            tab.table_info.as_ref(),
            self.active_engine(),
            &where_clause,
            &order_clause,
            source_sql,
        )
    }

    pub(super) fn format_query_result_for_export(
        res: &opengrip_core::QueryResult,
        use_custom: bool,
        tpl: &(String, String, String),
        opts: &ExportOptions,
    ) -> String {
        if use_custom {
            res.render_custom_template(None, &tpl.0, &tpl.1, &tpl.2, None)
        } else {
            res.extract_formatted(None, opts)
        }
    }

    pub(super) fn refresh_export_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (_, table_name) = self.active_export_table_meta();
        let preview = if let Some(ref ptpl) = self.export_active_plugin_tpl {
            let table = self.active_tab().table_state.read(cx);
            let res = table.delegate().display_result();
            let mut capped = res.into_owned();
            capped.rows.truncate(25);
            render_plugin_template(ptpl, &table_name, &capped)
        } else if self.export_use_custom_template {
            let hdr = self.export_tpl_header.read(cx).value().to_string();
            let row = self.export_tpl_row.read(cx).value().to_string();
            let ftr = self.export_tpl_footer.read(cx).value().to_string();
            let _ = self.store.set_setting(CUSTOM_TPL_HEADER_KEY, &hdr);
            let _ = self.store.set_setting(CUSTOM_TPL_ROW_KEY, &row);
            let _ = self.store.set_setting(CUSTOM_TPL_FOOTER_KEY, &ftr);
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            let sel = if self.export_selected_only && !del.selection().is_empty() {
                Some(del.selection())
            } else {
                None
            };
            del.display_result()
                .render_custom_template(sel, &hdr, &row, &ftr, Some(25))
        } else {
            let opts = self.build_export_options(
                self.export_format,
                self.export_include_headers,
                self.export_delimiter,
                Some(25),
            );
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            let sel = if self.export_selected_only && !del.selection().is_empty() {
                Some(del.selection())
            } else {
                None
            };
            del.display_result().extract_formatted(sel, &opts)
        };
        let lang = if self.export_use_custom_template {
            "text"
        } else {
            self.export_format.preview_language()
        };
        self.export_preview_editor.update(cx, |ed, cx| {
            ed.set_highlighter(lang, cx);
            ed.set_value(preview, window, cx);
        });
    }

    pub(super) fn build_full_export_payload(&self, cx: &App) -> (String, usize) {
        let table = self.active_tab().table_state.read(cx);
        let del = table.delegate();
        let res = del.display_result();
        let sel = if self.export_selected_only && !del.selection().is_empty() {
            Some(del.selection())
        } else {
            None
        };
        let row_count = match sel {
            Some(s) => s.sorted_rows_and_cols().0.len(),
            None => res.rows.len(),
        };
        if let Some(ref ptpl) = self.export_active_plugin_tpl {
            let (_, table_name) = self.active_export_table_meta();
            return (
                render_plugin_template(ptpl, &table_name, &res),
                res.rows.len(),
            );
        }
        if self.export_use_custom_template {
            let hdr = self.export_tpl_header.read(cx).value().to_string();
            let row = self.export_tpl_row.read(cx).value().to_string();
            let ftr = self.export_tpl_footer.read(cx).value().to_string();
            return (
                res.render_custom_template(sel, &hdr, &row, &ftr, None),
                row_count,
            );
        }
        let opts = self.build_export_options(
            self.export_format,
            self.export_include_headers,
            self.export_delimiter,
            None,
        );
        (res.extract_formatted(sel, &opts), row_count)
    }

    pub(super) fn copy_from_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_is_fetching_all {
            return;
        }
        if self.export_all_no_limit {
            let Some(sql) = self.active_unlimited_export_sql(cx) else {
                self.status_notice = Some("No query available to fetch all rows".into());
                cx.notify();
                return;
            };
            let Some(driver) = self.active_driver() else {
                self.status_notice =
                    Some("Connect to the database first to export all rows".into());
                cx.notify();
                return;
            };
            let use_custom = self.export_use_custom_template;
            let tpl = (
                self.export_tpl_header.read(cx).value().to_string(),
                self.export_tpl_row.read(cx).value().to_string(),
                self.export_tpl_footer.read(cx).value().to_string(),
            );
            let opts = self.build_export_options(
                self.export_format,
                self.export_include_headers,
                self.export_delimiter,
                None,
            );
            let fmt_label = self.export_format.label();
            self.export_is_fetching_all = true;
            self.status_notice =
                Some("Fetching all rows (no limit) for clipboard export...".into());
            cx.notify();

            let rx = runtime::spawn_db(async move {
                let res = driver.execute_query(&sql, usize::MAX).await?;
                let row_count = res.rows.len();
                let payload = OpenGripWorkspace::format_query_result_for_export(
                    &res, use_custom, &tpl, &opts,
                );
                Ok::<_, opengrip_core::DbError>((payload, row_count))
            });

            cx.spawn_in(window, async move |this, cx| {
                let Ok(outcome) = rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.export_is_fetching_all = false;
                    match outcome {
                        Ok((payload, row_count)) => {
                            if !payload.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(payload));
                            }
                            ws.modal_stack.remove(NativeDialogKind::Export);
                            ws.status_notice = Some(format!(
                                "Copied all {row_count} row(s) (no limit) as {fmt_label}"
                            ));
                        }
                        Err(err) => {
                            ws.status_notice = Some(format!("Unlimited export failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let (payload, row_count) = self.build_full_export_payload(cx);
        if payload.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(payload));
        self.modal_stack.remove(NativeDialogKind::Export);
        self.status_notice = Some(format!(
            "Copied {row_count} row(s) as {}",
            self.export_format.label()
        ));
        cx.notify();
    }

    pub(super) fn save_from_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_is_fetching_all {
            return;
        }
        let (_, table_name) = self.active_export_table_meta();
        let ext = self
            .export_active_plugin_tpl
            .as_ref()
            .map(|t| t.file_ext.as_str())
            .unwrap_or_else(|| self.export_format.extension());
        let fmt_label = self
            .export_active_plugin_tpl
            .as_ref()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| self.export_format.label().to_string());
        let suggested = format!("{table_name}.{ext}");
        let dir = self.scripts_dir.clone();

        if self.export_all_no_limit {
            let Some(sql) = self.active_unlimited_export_sql(cx) else {
                self.status_notice = Some("No query available to fetch all rows".into());
                cx.notify();
                return;
            };
            let Some(driver) = self.active_driver() else {
                self.status_notice =
                    Some("Connect to the database first to export all rows".into());
                cx.notify();
                return;
            };
            let use_custom = self.export_use_custom_template;
            let tpl = (
                self.export_tpl_header.read(cx).value().to_string(),
                self.export_tpl_row.read(cx).value().to_string(),
                self.export_tpl_footer.read(cx).value().to_string(),
            );
            let opts = self.build_export_options(
                self.export_format,
                self.export_include_headers,
                self.export_delimiter,
                None,
            );
            let path_rx = cx.prompt_for_new_path(&dir, Some(&suggested));

            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(path))) = path_rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.export_is_fetching_all = true;
                    ws.status_notice =
                        Some("Fetching all rows (no limit) and writing file...".into());
                    cx.notify();
                });

                let db_rx = runtime::spawn_db(async move {
                    let res = driver.execute_query(&sql, usize::MAX).await?;
                    let row_count = res.rows.len();
                    let payload = OpenGripWorkspace::format_query_result_for_export(
                        &res, use_custom, &tpl, &opts,
                    );
                    Ok::<_, opengrip_core::DbError>((payload, row_count))
                });

                let Ok(outcome) = db_rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.export_is_fetching_all = false;
                    match outcome {
                        Ok((payload, row_count)) => match std::fs::write(&path, payload) {
                            Ok(()) => {
                                ws.modal_stack.remove(NativeDialogKind::Export);
                                ws.status_notice = Some(format!(
                                    "Saved all {row_count} row(s) (no limit) as {fmt_label} to {}",
                                    path.display()
                                ));
                            }
                            Err(err) => {
                                ws.status_notice = Some(format!("Export write failed: {err}"));
                            }
                        },
                        Err(err) => {
                            ws.status_notice = Some(format!("Unlimited export failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let (payload, row_count) = self.build_full_export_payload(cx);
        if payload.is_empty() {
            return;
        }
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, payload);
            let _ = this.update(cx, |ws, cx| {
                match write_res {
                    Ok(()) => {
                        ws.modal_stack.remove(NativeDialogKind::Export);
                        ws.status_notice = Some(format!(
                            "Saved {row_count} row(s) as {fmt_label} to {}",
                            path.display()
                        ));
                    }
                    Err(err) => {
                        ws.status_notice = Some(format!("Export failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_table_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let page_num = tab.page_index + 1;
        let has_prev = tab.page_index > 0;
        let has_next = tab
            .active_statement_result()
            .and_then(StatementResult::page_info)
            .map(|p| p.has_next())
            .unwrap_or_else(|| tab.active_result().is_some_and(|r| r.truncated));
        let editable = self.is_active_tab_editable();

        h_flex()
            .w_full()
            .px_2p5()
            .py_1p5()
            .gap_1p5()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_1()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .flex_shrink_0()
                            .child("WHERE"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&tab.filter_where_input).xsmall()),
                    ),
            )
            .child(
                h_flex()
                    .w(px(235.))
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .flex_shrink_0()
                            .child("ORDER BY"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&tab.filter_order_input).xsmall()),
                    ),
            )
            .child(
                Button::new("apply-filter")
                    .secondary()
                    .xsmall()
                    .label("Filter")
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.apply_table_filters(true, window, cx);
                    })),
            )
            .child(
                Button::new("clear-filter")
                    .ghost()
                    .xsmall()
                    .label("Clear")
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.clear_table_filters(window, cx);
                    })),
            )
            .child(
                Button::new("page-size")
                    .ghost()
                    .xsmall()
                    .label(format!("{} / pg", tab.page_size))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_tab_mut().next_page_size();
                        ws.apply_table_filters(true, window, cx);
                    })),
            )
            .child(
                h_flex()
                    .id("prev-page")
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .text_xs()
                    .text_color(if has_prev {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .when(!has_prev, |el| el.opacity(0.35))
                    .when(has_prev, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(|ws, _, window, cx| {
                                if ws.active_tab().page_index > 0 {
                                    ws.active_tab_mut().page_index -= 1;
                                    ws.apply_table_filters(false, window, cx);
                                }
                            }))
                    })
                    .child("◀"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Pg {page_num}")),
            )
            .child(
                h_flex()
                    .id("next-page")
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .text_xs()
                    .text_color(if has_next {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .when(!has_next, |el| el.opacity(0.35))
                    .when(has_next, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.active_tab_mut().page_index += 1;
                                ws.apply_table_filters(false, window, cx);
                            }))
                    })
                    .child("▶"),
            )
            .when(editable, |row| {
                row.child(
                    Button::new("insert-row-btn")
                        .secondary()
                        .xsmall()
                        .label("+ Row")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.add_inline_staged_row(cx);
                        })),
                )
                .child(
                    Button::new("insert-row-json-btn")
                        .ghost()
                        .xsmall()
                        .label("JSON…")
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.open_insert_modal(window, cx);
                        })),
                )
                .child(
                    Button::new("import-csv-btn")
                        .ghost()
                        .xsmall()
                        .label("Import CSV")
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.import_csv_into_active_table(window, cx);
                        })),
                )
            })
    }

    pub(super) fn render_pending_changes_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.active_tab().pending_edits_count();
        let manual_mode = self.active_entry().is_some_and(|e| {
            !e.auto_commit && e.driver.as_ref().is_some_and(|d| d.supports_transactions())
        });

        h_flex()
            .w_full()
            .px_3()
            .py_1p5()
            .items_center()
            .justify_between()
            .bg(cx.theme().warning.opacity(0.18))
            .border_b_1()
            .border_color(cx.theme().warning)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().warning)
                    .child(if manual_mode {
                        format!(
                            "● {count} staged row edit(s) — click ↑ Apply to write into open transaction (then Commit/Rollback)"
                        )
                    } else {
                        format!(
                            "● {count} staged row edit(s) — click ↑ Apply to write changes to database"
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .child(
                        Button::new("discard-changes")
                            .ghost()
                            .xsmall()
                            .label("↩ Revert")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.discard_pending_edits(window, cx);
                            })),
                    )
                    .child(
                        Button::new("review-commit")
                            .secondary()
                            .xsmall()
                            .label("Preview SQL")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.open_diff_modal(window, cx);
                            })),
                    )
                    .child(
                        Button::new("apply-changes-bar")
                            .primary()
                            .xsmall()
                            .label(if self.is_committing {
                                "Applying..."
                            } else {
                                "↑ Apply"
                            })
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.commit_pending_edits(window, cx);
                            })),
                    ),
            )
    }

    pub(super) fn render_cell_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let editable = self.is_active_tab_editable();
        let selected = tab.selected_cell;

        let (col_title, col_type, is_dirty, is_deleted, fk_target) = if let Some((r, c)) = selected
        {
            let meta = tab.active_result().and_then(|res| res.columns.get(c));
            let col_name = meta
                .map(|m| m.name.clone())
                .unwrap_or_else(|| format!("col {c}"));
            let dirty = tab
                .changeset
                .as_ref()
                .is_some_and(|cs| cs.cell_edits.contains_key(&(r, c)));
            let deleted = tab
                .changeset
                .as_ref()
                .is_some_and(|cs| cs.deleted_rows.contains_key(&r));
            let cell_val = tab
                .table_state
                .read(cx)
                .delegate()
                .display_value(r, c)
                .cloned();
            let fk = tab
                .table_info
                .as_ref()
                .and_then(|ti| ti.foreign_key_for_column(&col_name).cloned())
                .and_then(|fk| {
                    let val = cell_val?;
                    if val.is_null() { None } else { Some((fk, val)) }
                });
            (
                col_name,
                meta.map(|m| m.type_name.clone()).unwrap_or_default(),
                dirty,
                deleted,
                fk,
            )
        } else {
            (
                "No cell selected".to_string(),
                String::new(),
                false,
                false,
                None,
            )
        };

        v_flex()
            .w(px(320.))
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(format!("Inspector · {col_title}")),
                            )
                            .when_some(selected, |col, (r, c)| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "Row {}, Col {} · {}",
                                            r + 1,
                                            c + 1,
                                            col_type.to_lowercase()
                                        )),
                                )
                            }),
                    )
                    .child(
                        Button::new("close-inspector")
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_inspector = false;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(
                editable.then(|| self.selected_cell_column_spec()).flatten(),
                |panel, (_, _, nullable, kind)| match kind {
                    ColumnInputKind::Boolean => panel.child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .items_center()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("insp-bool-true")
                                    .xsmall()
                                    .secondary()
                                    .label("true")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(true),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("insp-bool-false")
                                    .xsmall()
                                    .secondary()
                                    .label("false")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(false),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .when(nullable, |row| {
                                row.child(
                                    Button::new("insp-bool-null")
                                        .xsmall()
                                        .ghost()
                                        .label("NULL")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.stage_direct_typed_cell_value(
                                                CellValue::Null,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    ),
                    ColumnInputKind::Enum(vals) => panel.child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .children(vals.into_iter().take(24).map(|v| {
                                let label = v.clone();
                                Button::new(SharedString::from(format!("insp-enum-{v}")))
                                    .xsmall()
                                    .secondary()
                                    .label(label)
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Text(Arc::from(v.as_str())),
                                            window,
                                            cx,
                                        );
                                    }))
                            }))
                            .when(nullable, |row| {
                                row.child(
                                    Button::new("insp-enum-null")
                                        .xsmall()
                                        .ghost()
                                        .label("NULL")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.stage_direct_typed_cell_value(
                                                CellValue::Null,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    ),
                    ColumnInputKind::Uuid => panel.child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .items_center()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("insp-gen-uuid")
                                    .xsmall()
                                    .secondary()
                                    .label("Generate UUID")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let u = Uuid::new_v4().to_string();
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Uuid(Arc::from(u.as_str())),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
                    ColumnInputKind::Binary => panel.child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .items_center()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("insp-blob-upload")
                                    .xsmall()
                                    .secondary()
                                    .label("Upload File…")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.upload_blob_to_selected_cell(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("insp-blob-download")
                                    .xsmall()
                                    .ghost()
                                    .label("Download…")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.download_selected_blob(window, cx);
                                    })),
                            ),
                    ),
                    ColumnInputKind::Date | ColumnInputKind::DateTime | ColumnInputKind::Time => {
                        let is_dt = kind == ColumnInputKind::DateTime;
                        let is_time = kind == ColumnInputKind::Time;
                        panel.child(
                            v_flex()
                                .w_full()
                                .px_2()
                                .py_1p5()
                                .gap_1()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Button::new("insp-date-toggle")
                                                .xsmall()
                                                .secondary()
                                                .label("📅 Calendar")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.date_picker_open = !ws.date_picker_open;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("insp-date-today")
                                                .xsmall()
                                                .ghost()
                                                .label(if is_dt { "Now" } else { "Today" })
                                                .on_click(cx.listener(move |ws, _, window, cx| {
                                                    let (y, m, d, t) =
                                                        opengrip_core::current_local_date_time();
                                                    ws.date_picker_year = y;
                                                    ws.date_picker_month = m;
                                                    ws.date_picker_time = t.clone();
                                                    let val = if is_dt {
                                                        format!("{y:04}-{m:02}-{d:02} {t}")
                                                    } else if is_time {
                                                        t
                                                    } else {
                                                        format!("{y:04}-{m:02}-{d:02}")
                                                    };
                                                    ws.apply_picked_date_value(
                                                        val, true, window, cx,
                                                    );
                                                })),
                                        ),
                                )
                                .when(self.date_picker_open, |col| {
                                    col.child(self.render_calendar_date_picker(
                                        is_dt || is_time,
                                        true,
                                        cx,
                                    ))
                                }),
                        )
                    }
                    ColumnInputKind::Text {
                        max_len: Some(limit),
                    } => {
                        let cur_len = self.inspector_editor.read(cx).value().chars().count();
                        panel.child(
                            h_flex()
                                .w_full()
                                .px_2()
                                .py_1()
                                .justify_between()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Max length"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if cur_len > limit {
                                            cx.theme().danger
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(format!("{cur_len} / {limit} chars")),
                                ),
                        )
                    }
                    _ => panel,
                },
            )
            .when_some(self.cell_edit_error.clone(), |panel, err| {
                let tokens = DataGripTokens::for_theme(cx);
                panel.child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .bg(tokens.error_bg)
                        .border_y_1()
                        .border_color(tokens.error_border)
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.error_fg)
                        .child(format!("⚠ {err}")),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(
                        [
                            (CellInspectorMode::Raw, "Raw"),
                            (CellInspectorMode::Json, "JSON"),
                            (CellInspectorMode::Xml, "XML"),
                            (CellInspectorMode::Hex, "Hex"),
                        ]
                        .into_iter()
                        .map(|(mode, label)| {
                            let active = self.inspector_mode == mode;
                            Button::new(SharedString::from(format!("insp-mode-{label}")))
                                .xsmall()
                                .with_variant(if active {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Ghost
                                })
                                .label(label)
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.inspector_mode = mode;
                                    cx.notify();
                                }))
                        }),
                    ),
            )
            .child({
                let raw_val = self.inspector_editor.read(cx).value().to_string();
                match self.inspector_mode {
                    CellInspectorMode::Raw => div()
                        .flex_1()
                        .w_full()
                        .p_2()
                        .overflow_hidden()
                        .child(
                            Editor::new(&self.inspector_editor)
                                .readonly(!editable || selected.is_none())
                                .bordered(true)
                                .h(relative(1.)),
                        )
                        .into_any_element(),
                    CellInspectorMode::Json => {
                        let (pretty, valid) = format_json_preview(&raw_val);
                        v_flex()
                            .flex_1()
                            .w_full()
                            .p_2()
                            .gap_1p5()
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if valid {
                                                cx.theme().success
                                            } else {
                                                cx.theme().warning
                                            })
                                            .child(if valid { "Valid JSON" } else { "Not JSON" }),
                                    )
                                    .when(valid && editable, |row| {
                                        let pretty_apply = pretty.clone();
                                        let mini = minify_json_value(&raw_val);
                                        row.child(
                                            h_flex()
                                                .gap_1()
                                                .child(
                                                    Button::new("insp-json-pretty")
                                                        .ghost()
                                                        .xsmall()
                                                        .label("Pretty")
                                                        .on_click(cx.listener(
                                                            move |ws, _, window, cx| {
                                                                ws.inspector_editor.update(
                                                                    cx,
                                                                    |e, cx| {
                                                                        e.set_value(
                                                                            pretty_apply.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                                .when_some(mini, |r, m| {
                                                    r.child(
                                                        Button::new("insp-json-mini")
                                                            .ghost()
                                                            .xsmall()
                                                            .label("Minify")
                                                            .on_click(cx.listener(
                                                                move |ws, _, window, cx| {
                                                                    ws.inspector_editor.update(
                                                                        cx,
                                                                        |e, cx| {
                                                                            e.set_value(
                                                                                m.clone(),
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .w_full()
                                    .min_h_0()
                                    .child(Editor::new(&self.inspector_editor).bordered(false)),
                            )
                            .into_any_element()
                    }
                    CellInspectorMode::Xml => {
                        v_flex()
                            .flex_1()
                            .w_full()
                            .min_h_0()
                            .child(
                                h_flex()
                                    .px_2()
                                    .py_1()
                                    .gap_1()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child("XML Editor"),
                                    )
                                    .child(
                                        Button::new("insp-xml-format")
                                            .ghost()
                                            .xsmall()
                                            .label("Format")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                let cur = ws
                                                    .inspector_editor
                                                    .read(cx)
                                                    .value()
                                                    .to_string();
                                                let fmt = format_xml_preview(&cur);
                                                ws.inspector_editor.update(cx, |e, cx| {
                                                    e.set_value(fmt, window, cx);
                                                });
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .w_full()
                                    .min_h_0()
                                    .child(Editor::new(&self.inspector_editor).bordered(false)),
                            )
                            .into_any_element()
                    }
                    CellInspectorMode::Hex => {
                        // Read raw bytes directly from the active cell to avoid double-hex encoding.
                        let raw_bytes: Vec<u8> = self
                            .active_tab()
                            .selected_cell
                            .and_then(|(r, c)| {
                                self.active_tab()
                                    .table_state
                                    .read(cx)
                                    .delegate()
                                    .display_value(r, c)
                                    .cloned()
                            })
                            .map(|cv| match cv {
                                CellValue::Bytes(b) => b.to_vec(),
                                other => other.display_text().into_bytes(),
                            })
                            .unwrap_or_default();
                        const MAX_HEX_BYTES: usize = 65_536;
                        let truncated = raw_bytes.len() > MAX_HEX_BYTES;
                        let hex_slice = &raw_bytes[..raw_bytes.len().min(MAX_HEX_BYTES)];
                        let hex_txt = format_hex_dump(hex_slice);
                        let img_fmt = crate::grid_power::detect_image_format(&raw_bytes).and_then(
                            |tag| match tag {
                                "PNG" => Some(gpui_kit::ImageFormat::Png),
                                "JPEG" => Some(gpui_kit::ImageFormat::Jpeg),
                                "GIF" => Some(gpui_kit::ImageFormat::Gif),
                                "WebP" => Some(gpui_kit::ImageFormat::Webp),
                                "SVG" => Some(gpui_kit::ImageFormat::Svg),
                                _ => None,
                            },
                        );
                        v_flex()
                            .id("insp-hex-scroll")
                            .flex_1()
                            .w_full()
                            .m_2()
                            .p_2()
                            .gap_2()
                            .rounded_sm()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_y_scroll()
                            .when_some(img_fmt, |col, fmt| {
                                let image = Arc::new(gpui_kit::Image::from_bytes(
                                    fmt,
                                    raw_bytes.clone(),
                                ));
                                col.child(
                                    div()
                                        .w_full()
                                        .max_h(px(180.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .rounded_sm()
                                        .bg(cx.theme().background)
                                        .child(
                                            gpui_kit::img(image)
                                                .max_w_full()
                                                .max_h(px(172.)),
                                        ),
                                )
                            })
                            .when(truncated, |col| {
                                col.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().warning)
                                        .child(format!(
                                            "Showing first 64 KB of {} bytes (use Download… for full BLOB)",
                                            raw_bytes.len()
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(10.5))
                                    .text_color(cx.theme().foreground)
                                    .child(hex_txt),
                            )
                            .into_any_element()
                    }
                }
            })
            .when_some(
                self.selected_cell_fk_context(cx)
                    .and_then(|(val, _, incoming)| {
                        if incoming.is_empty() {
                            None
                        } else {
                            Some((val, incoming))
                        }
                    }),
                |panel, (val, incoming)| {
                    let first_rev = incoming[0].clone();
                    let label = format!(
                        "↙ Show Referencing Rows ({}.{} = {})",
                        first_rev.source_table,
                        first_rev.source_column,
                        val.display_text()
                    );
                    panel.child(
                        div()
                            .w_full()
                            .px_2()
                            .py_1()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("fk-rev-jump-btn")
                                    .ghost()
                                    .xsmall()
                                    .w_full()
                                    .label(label)
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.jump_to_referencing_table(&first_rev, &val, window, cx);
                                    })),
                            ),
                    )
                },
            )
            .when_some(fk_target, |panel, (fk, val)| {
                let label = format!(
                    "↗ Jump to {}.{} = {}",
                    fk.target_table,
                    fk.target_column,
                    val.display_text()
                );
                panel.child(
                    div()
                        .w_full()
                        .px_2()
                        .py_1p5()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            Button::new("fk-jump-btn")
                                .secondary()
                                .xsmall()
                                .w_full()
                                .label(label)
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.jump_to_foreign_key(&fk, &val, window, cx);
                                })),
                        ),
                )
            })
            .when_some(selected, |panel, (row_ix, _)| {
                panel
                    .when(editable, |p| {
                        p.child(
                            h_flex()
                                .w_full()
                                .px_2()
                                .py_1p5()
                                .gap_1()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .child(
                                    Button::new("apply-cell-edit")
                                        .primary()
                                        .xsmall()
                                        .label("Stage (↵)")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.apply_inspector_cell_edit(false, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("set-cell-null")
                                        .secondary()
                                        .xsmall()
                                        .label("NULL")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.apply_inspector_cell_edit(true, window, cx);
                                        })),
                                )
                                .when(is_dirty, |row| {
                                    row.child(
                                        Button::new("revert-cell-edit")
                                            .ghost()
                                            .xsmall()
                                            .label("Revert")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.revert_inspector_cell(window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("toggle-del-row")
                                        .danger()
                                        .xsmall()
                                        .label(if is_deleted { "Undo Del" } else { "Del Row" })
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.toggle_delete_selected_row(cx);
                                        })),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("copy-cell-val")
                                    .ghost()
                                    .xsmall()
                                    .label("Copy Cell")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        let txt = ws.inspector_editor.read(cx).value().to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                        ws.status_notice = Some("Copied cell value".to_string());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("copy-row-json")
                                    .ghost()
                                    .xsmall()
                                    .label("Row JSON")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(json) = ws
                                            .active_tab()
                                            .active_result()
                                            .and_then(|r| r.row_to_json_pretty(row_ix))
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(json));
                                            ws.status_notice =
                                                Some(format!("Copied row {} as JSON", row_ix + 1));
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("copy-row-sql")
                                    .ghost()
                                    .xsmall()
                                    .label("Row SQL")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        let engine = ws.active_engine();
                                        let (schema, table) = ws
                                            .active_tab()
                                            .table_info
                                            .as_ref()
                                            .map(|t| (t.schema.clone(), t.name.clone()))
                                            .unwrap_or_else(|| {
                                                (String::new(), "table_name".to_string())
                                            });
                                        if let Some(sql) =
                                            ws.active_tab().active_result().and_then(|r| {
                                                r.row_to_sql_insert(row_ix, &schema, &table, engine)
                                            })
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(sql));
                                            ws.status_notice = Some(format!(
                                                "Copied row {} as SQL INSERT",
                                                row_ix + 1
                                            ));
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("copy-row-md")
                                    .ghost()
                                    .xsmall()
                                    .label("Row MD")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(md) = ws
                                            .active_tab()
                                            .active_result()
                                            .and_then(|r| r.row_to_markdown(row_ix))
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(md));
                                            ws.status_notice = Some(format!(
                                                "Copied row {} as Markdown",
                                                row_ix + 1
                                            ));
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
            })
    }

    pub(super) fn commit_rename_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.renaming_tab_id.take() else {
            return;
        };
        let new_title = self.tab_rename_input.read(cx).value().trim().to_string();
        if !new_title.is_empty() {
            let mut renamed_conn = None;
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.title = new_title.clone();
                renamed_conn = Some(tab.connection_id);
            }
            if let Some(conn_id) = renamed_conn {
                self.persist_consoles_for_connection(conn_id, cx);
                self.status_notice = Some(format!("Renamed console tab to '{new_title}'"));
            }
        }
        cx.notify();
    }

    pub(super) fn commit_rename_result_tab(&mut self, cx: &mut Context<Self>) {
        let Some(result_id) = self.renaming_result_id.take() else {
            return;
        };
        let new_label = self.result_rename_input.read(cx).value().trim().to_string();
        if !new_label.is_empty()
            && let Some(res) = self
                .active_tab_mut()
                .results
                .iter_mut()
                .find(|r| r.id == result_id)
        {
            res.label = new_label.clone();
            self.status_notice = Some(format!("Renamed result tab to '{new_label}'"));
        }
        cx.notify();
    }

    pub(super) fn render_results_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let tab = self.active_tab();
        let is_table_tab = tab.kind == TabKind::TableViewer;
        let has_pending = tab.pending_edits_count() > 0;
        let active_is_explain = tab.active_explain().is_some();

        let header_summary = if tab.is_running {
            "Executing...".to_string()
        } else if let Some(plan) = tab.active_explain() {
            let time_part = plan
                .total_time_ms
                .map(|ms| format!(" · {ms:.2} ms"))
                .unwrap_or_default();
            let explain_plans: Vec<_> = tab
                .results
                .iter()
                .filter_map(|r| match &r.content {
                    OutputContent::Explain(p) => Some(p),
                    _ => None,
                })
                .collect();
            let cmp_part = if explain_plans.len() >= 2 {
                let cmp = compare_explain_plans(
                    explain_plans[explain_plans.len() - 2],
                    explain_plans[explain_plans.len() - 1],
                );
                format!(" · Δ {}", cmp.summary)
            } else {
                String::new()
            };
            format!(
                "{} node(s) · {} bottleneck(s){time_part}{cmp_part}",
                plan.node_count(),
                plan.bottleneck_count()
            )
        } else if let Some(res) = tab.active_result() {
            if let Some(affected) = res.rows_affected {
                format!("{affected} row(s) affected · {} ms", res.elapsed_ms)
            } else {
                format!(
                    "{} rows × {} cols · {} ms",
                    res.rows.len(),
                    res.columns.len(),
                    res.elapsed_ms
                )
            }
        } else {
            "No results yet".to_string()
        };

        let mut bottom_tabs = h_flex()
            .id("result-tabs-scroll")
            .h_full()
            .flex_1()
            .min_w_0()
            .items_center()
            .overflow_x_scroll();
        if tab.results.is_empty() {
            let sel = self.bottom_tab == BottomTab::Output;
            bottom_tabs = bottom_tabs.child(
                h_flex()
                    .id("tab-results-empty")
                    .h_full()
                    .px_2p5()
                    .items_center()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if sel {
                        tokens.tab_underline
                    } else {
                        cx.theme().transparent
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.bottom_tab = BottomTab::Output;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if sel {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if sel {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().tab_foreground
                            })
                            .child("Results"),
                    ),
            );
        } else {
            for (ridx, stmt_res) in tab.results.iter().enumerate() {
                let is_selected =
                    self.bottom_tab == BottomTab::Output && tab.active_result_idx == ridx;
                let is_pinned = stmt_res.pinned;
                let is_explain = stmt_res.is_explain();
                let tab_label = match stmt_res.query_result() {
                    Some(qres) if !qres.columns.is_empty() => {
                        format!("{} ({})", stmt_res.label, qres.rows.len())
                    }
                    _ => stmt_res.label.clone(),
                };
                let item_id = stmt_res.id;

                bottom_tabs = bottom_tabs
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("res-tab-{item_id}")))
                            .h_full()
                            .flex_shrink_0()
                            .px_2p5()
                            .gap_1p5()
                            .items_center()
                            .cursor_pointer()
                            .bg(if is_selected {
                                cx.theme().tab_active
                            } else {
                                cx.theme().transparent
                            })
                            .border_b_2()
                            .border_color(if is_selected {
                                tokens.tab_underline
                            } else {
                                cx.theme().transparent
                            })
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                                ws.bottom_tab = BottomTab::Output;
                                ws.active_tab_mut().active_result_idx = ridx;
                                ws.active_tab_mut().sync_editable_table_from_active_result();
                                ws.active_tab().sync_active_result_to_table(cx);
                                if ev.click_count() >= 2 {
                                    ws.start_rename_result_tab(item_id, window, cx);
                                } else {
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                    ws.active_popover = Some(ActivePopover::ResultTabContext(
                                        item_id,
                                        ridx,
                                        ev.position,
                                    ));
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .when(is_explain, |el| {
                                el.child(render_ui_icon(UiIcon::Explain, 11., cx.theme().warning))
                            })
                            .child(if self.renaming_result_id == Some(item_id) {
                                div()
                                    .w(px(120.))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(Input::new(&self.result_rename_input).xsmall())
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .font_weight(if is_selected {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_selected {
                                        cx.theme().tab_active_foreground
                                    } else {
                                        cx.theme().tab_foreground
                                    })
                                    .child(tab_label)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("pin-res-{item_id}")))
                                    .p_0p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .when(!is_pinned, |el| el.opacity(0.4))
                                    .hover(|s| s.opacity(1.0).bg(cx.theme().secondary))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |ws, _, _, cx| {
                                            if let Some(pinned) =
                                                ws.active_tab_mut().toggle_pin_result(ridx)
                                            {
                                                ws.status_notice = Some(if pinned {
                                                    "Pinned result tab (preserved across new runs)"
                                                        .into()
                                                } else {
                                                    "Unpinned result tab".into()
                                                });
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(render_ui_icon(
                                        if is_pinned {
                                            UiIcon::PinFilled
                                        } else {
                                            UiIcon::Pin
                                        },
                                        11.,
                                        if is_pinned {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        },
                                    )),
                            )
                            .when(!is_pinned, |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!("close-res-{item_id}")))
                                        .px_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .hover(|s| {
                                            s.text_color(cx.theme().foreground)
                                                .bg(cx.theme().secondary)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |ws, _, _, cx| {
                                                ws.active_tab_mut().close_result_tab(ridx);
                                                ws.active_tab().sync_active_result_to_table(cx);
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child("×"),
                                )
                            }),
                    )
                    .child(jb_tab_divider(cx));
            }
        }

        let any_running_for_conn = self
            .tabs
            .iter()
            .any(|t| t.connection_id == self.active_connection_id && t.is_running);
        let hist_selected = self.bottom_tab == BottomTab::History;
        let audit_selected = self.bottom_tab == BottomTab::AuditLog;

        bottom_tabs = bottom_tabs
            .child(jb_hairline_v(cx))
            .when(tab.results.len() > 1, |row| {
                row.child(
                    div().px_0p5().flex_shrink_0().child(
                        jb_icon_btn(
                            "res-tab-overflow-btn",
                            UiIcon::ChevronDown,
                            12.,
                            matches!(
                                self.active_popover,
                                Some(ActivePopover::ResultTabOverflowMenu(_))
                            ),
                            None,
                            "All Result Tabs",
                            None,
                            cx,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                if matches!(
                                    ws.active_popover,
                                    Some(ActivePopover::ResultTabOverflowMenu(_))
                                ) {
                                    ws.active_popover = None;
                                } else {
                                    ws.active_popover =
                                        Some(ActivePopover::ResultTabOverflowMenu(ev.position));
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                    ),
                )
            })
            .child(
                h_flex()
                    .id("tab-history")
                    .flex_shrink_0()
                    .h_full()
                    .px_2p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .bg(if hist_selected {
                        cx.theme().tab_active
                    } else {
                        cx.theme().transparent
                    })
                    .border_b_2()
                    .border_color(if hist_selected {
                        tokens.tab_underline
                    } else {
                        cx.theme().transparent
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.bottom_tab = BottomTab::History;
                        ws.reload_history(cx);
                    }))
                    .when(any_running_for_conn, |row| {
                        row.child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(tokens.run_green),
                        )
                    })
                    .child(render_ui_icon(
                        UiIcon::History,
                        12.,
                        if hist_selected {
                            cx.theme().primary
                        } else {
                            cx.theme().muted_foreground
                        },
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if hist_selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if hist_selected {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().tab_foreground
                            })
                            .child(format!("History ({})", self.history_entries.len())),
                    ),
            )
            .child(
                h_flex()
                    .id("tab-audit-log")
                    .h_full()
                    .px_2p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .bg(if audit_selected {
                        cx.theme().tab_active
                    } else {
                        cx.theme().transparent
                    })
                    .border_b_2()
                    .border_color(if audit_selected {
                        tokens.tab_underline
                    } else {
                        cx.theme().transparent
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.bottom_tab = BottomTab::AuditLog;
                        ws.pending_scroll_audit_log_bottom = true;
                        ws.audit_log_scroll_handle.scroll_to_bottom();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if audit_selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if audit_selected {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().tab_foreground
                            })
                            .child(format!("SQL Log ({})", self.audit_log.len())),
                    ),
            );

        let body: AnyElement = match self.bottom_tab {
            BottomTab::History => self.render_history_view(cx),
            BottomTab::AuditLog => self.render_audit_log_view(cx),
            BottomTab::Output => {
                if !tab.live_messages.is_empty()
                    && (tab.is_running || (tab.last_error.is_none() && tab.results.is_empty()))
                {
                    let all_logs = tab.live_messages.join("\n");
                    let msg_count = tab.live_messages.len();
                    let is_live = tab.is_running;
                    let mono = cx.theme().mono_font_family.clone();
                    let conn_prompt = self
                        .active_entry()
                        .map(|e| e.config.name.clone())
                        .unwrap_or_else(|| "db".to_string());
                    let elapsed_suffix = tab
                        .running_query
                        .as_ref()
                        .map(|rq| format!("{:.1}s", rq.started_at.elapsed().as_secs_f32()))
                        .unwrap_or_default();
                    let header_title = if is_live {
                        format!(
                            "● {conn_prompt} · Live Console ({msg_count} {} · {elapsed_suffix})",
                            if msg_count == 1 { "line" } else { "lines" }
                        )
                    } else {
                        format!(
                            "■ {conn_prompt} · Console Stopped ({msg_count} {})",
                            if msg_count == 1 { "line" } else { "lines" }
                        )
                    };
                    let mut lines = v_flex().w_full().px_3().py_2().gap_0p5();
                    for (idx, msg) in tab.live_messages.iter().enumerate() {
                        lines = lines.child(Self::render_terminal_log_line(
                            SharedString::from(format!("live-srv-msg-{idx}")),
                            None,
                            msg,
                            cx,
                        ));
                    }
                    lines = lines.child(
                        div()
                            .pt_1()
                            .font_family(mono.clone())
                            .text_size(px(11.))
                            .text_color(if is_live {
                                cx.theme().primary
                            } else {
                                cx.theme().warning_foreground
                            })
                            .child(if is_live {
                                format!("▍ Running… ({elapsed_suffix})")
                            } else {
                                "■ Execution stopped by user.".to_string()
                            }),
                    );
                    v_flex()
                        .size_full()
                        .bg(cx.theme().background)
                        .child(
                            h_flex()
                                .w_full()
                                .px_3()
                                .py_1()
                                .justify_between()
                                .items_center()
                                .bg(cx.theme().sidebar)
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .font_family(mono)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_live {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().foreground
                                        })
                                        .child(header_title),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .when(is_live, |bar| {
                                            bar.child(
                                                Button::new("live-stop-query")
                                                    .danger()
                                                    .xsmall()
                                                    .label("■ Stop")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.cancel_active_query(cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("copy-live-server-output")
                                                .ghost()
                                                .xsmall()
                                                .label("Copy Log")
                                                .on_click(cx.listener(move |ws, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(all_logs.clone()),
                                                    );
                                                    ws.status_notice = Some(
                                                        "Copied server output to clipboard"
                                                            .to_string(),
                                                    );
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("live-server-output-scroll")
                                .flex_1()
                                .w_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.live_output_scroll_handle)
                                .child(lines),
                        )
                        .into_any_element()
                } else if let Some(err) = &tab.last_error {
                    let tokens = DataGripTokens::for_theme(cx);
                    div()
                        .id("results-error-scroll")
                        .size_full()
                        .p_4()
                        .overflow_y_scroll()
                        .child(
                            v_flex()
                                .p_3p5()
                                .gap_2()
                                .rounded_md()
                                .bg(tokens.error_bg)
                                .border_1()
                                .border_color(tokens.error_border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(tokens.error_title)
                                                .child("SQL / Connection Error"),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1p5()
                                                .items_center()
                                                .when(self.ai_enabled, |row| {
                                                    row.child(
                                                        Button::new("err-fix-with-ai")
                                                            .primary()
                                                            .xsmall()
                                                            .label("✦ Fix SQL Error with AI")
                                                            .on_click(cx.listener(
                                                                |ws, _, _, cx| {
                                                                    ws.ai_fix_last_error(cx);
                                                                },
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    Button::new("err-reconnect")
                                                        .secondary()
                                                        .xsmall()
                                                        .label("↻ Reconnect")
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.reconnect_active_connection(
                                                                    window, cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_xs()
                                        .text_color(tokens.error_fg)
                                        .child(err.clone()),
                                ),
                        )
                        .into_any_element()
                } else if let Some(plan) = tab.active_explain() {
                    let plan_view = render_explain_plan(plan, cx);
                    if self.ai_enabled {
                        v_flex()
                            .size_full()
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .w_full()
                                    .px_3()
                                    .py_1p5()
                                    .justify_between()
                                    .items_center()
                                    .bg(cx.theme().sidebar)
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if plan.analyzed {
                                                "EXPLAIN ANALYZE Plan"
                                            } else {
                                                "EXPLAIN Plan (Estimated)"
                                            }),
                                    )
                                    .child(
                                        Button::new("explain-ai-optimize-btn")
                                            .primary()
                                            .xsmall()
                                            .label("✦ Explain & Optimize Plan with AI")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.ai_explain_active_plan_or_query(cx);
                                            })),
                                    ),
                            )
                            .child(div().flex_1().min_h_0().w_full().child(plan_view))
                            .into_any_element()
                    } else {
                        plan_view
                    }
                } else {
                    let main_grid: AnyElement = if let Some(res) = tab.active_result() {
                        if res.columns.is_empty() {
                            let summary = res
                                .rows_affected
                                .map(|n| {
                                    format!(
                                        "Command completed cleanly ({n} rows affected · {} ms).",
                                        res.elapsed_ms
                                    )
                                })
                                .unwrap_or_else(|| {
                                    format!("Query returned no columns ({} ms).", res.elapsed_ms)
                                });
                            if res.messages.is_empty() {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(summary)
                                    .into_any_element()
                            } else {
                                let all_logs = res.messages.join("\n");
                                let msg_count = res.messages.len();
                                let mono = cx.theme().mono_font_family.clone();
                                let conn_prompt = self
                                    .active_entry()
                                    .map(|e| e.config.name.clone())
                                    .unwrap_or_else(|| "db".to_string());
                                let mut lines = v_flex().w_full().px_3().py_2().gap_0p5();
                                for (idx, msg) in res.messages.iter().enumerate() {
                                    lines = lines.child(Self::render_terminal_log_line(
                                        SharedString::from(format!("srv-msg-{idx}")),
                                        None,
                                        msg,
                                        cx,
                                    ));
                                }
                                lines = lines.child(
                                    div()
                                        .pt_1()
                                        .font_family(mono.clone())
                                        .text_size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("✓ {summary}")),
                                );
                                v_flex()
                                    .size_full()
                                    .bg(cx.theme().background)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .px_3()
                                            .py_1()
                                            .justify_between()
                                            .items_center()
                                            .bg(cx.theme().sidebar)
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(
                                                div()
                                                    .font_family(mono)
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().foreground)
                                                    .child(format!(
                                                        "{conn_prompt} · Output ({msg_count} {})",
                                                        if msg_count == 1 {
                                                            "line"
                                                        } else {
                                                            "lines"
                                                        }
                                                    )),
                                            )
                                            .child(
                                                Button::new("copy-server-output")
                                                    .ghost()
                                                    .xsmall()
                                                    .label("Copy Log")
                                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                all_logs.clone(),
                                                            ),
                                                        );
                                                        ws.status_notice = Some(
                                                            "Copied server output to clipboard"
                                                                .to_string(),
                                                        );
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("server-output-scroll")
                                            .flex_1()
                                            .w_full()
                                            .overflow_y_scroll()
                                            .child(lines),
                                    )
                                    .into_any_element()
                            }
                        } else if self.show_chart_view {
                            if let Some(series) = extract_chart_series(res, self.chart_y_col, 40) {
                                let mut kind_bar = h_flex().gap_1().items_center();
                                for &kind in ChartKind::ALL {
                                    let active = self.chart_kind == kind;
                                    kind_bar =
                                        kind_bar.child(
                                            Button::new(SharedString::from(format!(
                                                "chart-kind-{}",
                                                kind.label()
                                            )))
                                            .xsmall()
                                            .with_variant(if active {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .label(kind.label())
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.chart_kind = kind;
                                                cx.notify();
                                            })),
                                        );
                                }
                                let mut y_bar = h_flex().gap_1().items_center();
                                for (col_ix, col_name) in series.numeric_columns.iter().take(6) {
                                    let ci = *col_ix;
                                    let active = series.y_col_ix == ci;
                                    y_bar = y_bar.child(
                                        Button::new(SharedString::from(format!("chart-y-{ci}")))
                                            .xsmall()
                                            .with_variant(if active {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Ghost
                                            })
                                            .label(col_name.clone())
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.chart_y_col = Some(ci);
                                                cx.notify();
                                            })),
                                    );
                                }
                                v_flex()
                                    .size_full()
                                    .overflow_hidden()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .px_3()
                                            .py_1p5()
                                            .justify_between()
                                            .items_center()
                                            .bg(cx.theme().sidebar)
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(kind_bar)
                                                    .child(
                                                        div()
                                                            .w(px(1.))
                                                            .h(px(14.))
                                                            .bg(cx.theme().border),
                                                    )
                                                    .child(y_bar),
                                            )
                                            .child(
                                                Button::new("chart-export-svg")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("↓ Export SVG")
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.export_active_chart_svg(window, cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div().flex_1().w_full().overflow_hidden().child(
                                            render_chart_canvas(&series, self.chart_kind, cx),
                                        ),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("No numeric columns found in this result set to plot a chart.")
                                    .into_any_element()
                            }
                        } else {
                            let mut dt =
                                DataTable::new(&tab.table_state).stripe(true).bordered(true);
                            if self.compact_rows && self.grid_font_size < 15.0 {
                                dt = dt.small();
                            } else if !self.compact_rows && self.grid_font_size >= 15.0 {
                                dt = dt.large();
                            }
                            let grid_box = div()
                                .flex_1()
                                .w_full()
                                .overflow_hidden()
                                .key_context("ResultsGrid")
                                .track_focus(&self.results_focus_handle)
                                .child(dt);
                            if res.messages.is_empty() {
                                grid_box.size_full().into_any_element()
                            } else {
                                let all_logs = res.messages.join("\n");
                                let mut banner_lines = v_flex().flex_1().gap_0p5();
                                for (idx, msg) in res.messages.iter().enumerate() {
                                    banner_lines = banner_lines.child(
                                        div()
                                            .id(SharedString::from(format!("grid-srv-msg-{idx}")))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(cx.theme().foreground)
                                            .child(msg.clone()),
                                    );
                                }
                                v_flex()
                                    .size_full()
                                    .overflow_hidden()
                                    .child(
                                        h_flex()
                                            .id("grid-server-output-banner")
                                            .w_full()
                                            .max_h(px(96.))
                                            .overflow_y_scroll()
                                            .px_3()
                                            .py_1p5()
                                            .gap_2()
                                            .items_start()
                                            .justify_between()
                                            .bg(cx.theme().sidebar)
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(banner_lines)
                                            .child(
                                                Button::new("copy-grid-server-output")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Copy Log")
                                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                all_logs.clone(),
                                                            ),
                                                        );
                                                        ws.status_notice = Some(
                                                            "Copied server output to clipboard"
                                                                .to_string(),
                                                        );
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(grid_box)
                                    .into_any_element()
                            }
                        }
                    } else if tab.is_running {
                        let elapsed = tab
                            .running_query
                            .as_ref()
                            .map(|rq| format!("{:.1}s", rq.started_at.elapsed().as_secs_f32()))
                            .unwrap_or_else(|| "0.0s".to_string());
                        let sql_preview = tab
                            .running_query
                            .as_ref()
                            .map(|rq| {
                                let single = rq
                                    .sql
                                    .lines()
                                    .map(str::trim)
                                    .filter(|l| !l.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                if single.len() > 140 {
                                    let mut end = 140;
                                    while !single.is_char_boundary(end) {
                                        end -= 1;
                                    }
                                    format!("{}…", &single[..end])
                                } else {
                                    single
                                }
                            })
                            .unwrap_or_default();
                        v_flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .p_6()
                            .child(jb_loader_pill(
                                "results-running-pill",
                                format!("Executing query… {elapsed}"),
                                cx,
                            ))
                            .when(!sql_preview.is_empty(), |col| {
                                col.child(
                                    div()
                                        .max_w(px(560.))
                                        .text_xs()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(sql_preview),
                                )
                            })
                            .child(
                                Button::new("results-running-cancel-btn")
                                    .danger()
                                    .small()
                                    .label("Stop / Cancel Query")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.cancel_active_query(cx);
                                    })),
                            )
                            .into_any_element()
                    } else {
                        v_flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .p_6()
                            .child(render_ui_icon(
                                UiIcon::Play,
                                28.,
                                cx.theme().muted_foreground.opacity(0.6),
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child("No query results yet"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Press {} to run statement · {} to run script · {} to EXPLAIN",
                                        self.shortcut(ShortcutId::RunQuery),
                                        self.shortcut(ShortcutId::RunScript),
                                        self.shortcut(ShortcutId::ExplainQuery)
                                    )),
                            )
                            .child(
                                Button::new("empty-results-run-btn")
                                    .primary()
                                    .small()
                                    .label(format!(
                                        "▶ Run Statement ({})",
                                        self.shortcut(ShortcutId::RunQuery)
                                    ))
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.run_active_tab_smart(cx);
                                    })),
                            )
                            .into_any_element()
                    };

                    h_flex()
                        .size_full()
                        .overflow_hidden()
                        .child(
                            v_flex()
                                .flex_1()
                                .h_full()
                                .overflow_hidden()
                                .when(tab.is_running, |col| {
                                    let elapsed = tab
                                        .running_query
                                        .as_ref()
                                        .map(|rq| {
                                            format!("{:.1}s", rq.started_at.elapsed().as_secs_f32())
                                        })
                                        .unwrap_or_else(|| "0.0s".to_string());
                                    col.child(
                                        h_flex()
                                            .w_full()
                                            .px_2p5()
                                            .py_1()
                                            .gap_2()
                                            .items_center()
                                            .justify_between()
                                            .bg(cx.theme().sidebar_accent.opacity(0.45))
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(jb_loader_pill(
                                                "results-stale-running-pill",
                                                format!("Executing query… {elapsed}"),
                                                cx,
                                            ))
                                            .child(
                                                Button::new("results-stale-cancel-btn")
                                                    .danger()
                                                    .xsmall()
                                                    .label("Stop")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.cancel_active_query(cx);
                                                    })),
                                            ),
                                    )
                                })
                                .child(div().flex_1().w_full().overflow_hidden().child(main_grid)),
                        )
                        .when(self.show_inspector, |row| {
                            row.child(self.render_cell_inspector(cx))
                        })
                        .into_any_element()
                }
            }
        };

        let is_output_query = self.bottom_tab == BottomTab::Output && !active_is_explain;
        let editable = is_output_query && self.is_active_tab_editable();
        let pending_count = tab.pending_edits_count();
        let has_rows = is_output_query && tab.active_result().is_some_and(|r| !r.rows.is_empty());
        let active_page: Option<ResultPageInfo> =
            if is_output_query && tab.active_result().is_some_and(|r| !r.columns.is_empty()) {
                tab.active_statement_result()
                    .and_then(StatementResult::page_info)
            } else {
                None
            };
        let (sel_count, sel_summary, sel_stats_bar, is_transposed, hidden_cols) = {
            let tbl = tab.table_state.read(cx);
            let del = tbl.delegate();
            let sel = del.selection();
            let stats =
                CellSelectionStats::compute(&del.display_result(), sel).map(|s| s.format_bar());
            (
                sel.cell_count(),
                sel.summary(),
                stats,
                del.is_transposed(),
                del.hidden_col_count(),
            )
        };
        let selected_row_deleted = tab.selected_cell.is_some_and(|(r, _)| {
            tab.changeset
                .as_ref()
                .is_some_and(|cs| cs.deleted_rows.contains_key(&r))
        });

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .h(px(32.))
                    .pr_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
                    .border_t_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(bottom_tabs)
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .when(editable, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "res-add-row",
                                        UiIcon::Plus,
                                        13.,
                                        false,
                                        None,
                                        "Insert New Row",
                                        Some(self.shortcut(ShortcutId::OpenInsertRow)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.open_insert_modal(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-edit-cell",
                                        UiIcon::Edit,
                                        13.,
                                        false,
                                        None,
                                        "Edit Selected Cell",
                                        Some(SharedString::from("↵")),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            if ws.active_tab().selected_cell.is_none() {
                                                if ws.active_tab().active_result().is_some_and(
                                                    |r| !r.rows.is_empty() && !r.columns.is_empty(),
                                                ) {
                                                    ws.active_tab_mut().selected_cell =
                                                        Some((0, 0));
                                                } else {
                                                    ws.status_notice = Some(
                                                        "Select a cell in the results grid to edit"
                                                            .into(),
                                                    );
                                                    cx.notify();
                                                    return;
                                                }
                                            }
                                            ws.open_inspector_focused(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-del-row",
                                        UiIcon::Minus,
                                        13.,
                                        selected_row_deleted,
                                        if selected_row_deleted {
                                            Some(tokens.stop_red)
                                        } else {
                                            None
                                        },
                                        if selected_row_deleted {
                                            "Undo Row Delete"
                                        } else {
                                            "Delete Selected Row"
                                        },
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            if ws.active_tab().selected_cell.is_none() {
                                                ws.status_notice = Some(
                                                "Click a row in the results grid first to delete it"
                                                    .into(),
                                            );
                                                cx.notify();
                                                return;
                                            }
                                            ws.toggle_delete_selected_row(cx);
                                        },
                                    )),
                                )
                                .when(pending_count > 0, |r| {
                                    r.child(
                                        h_flex()
                                            .id("res-apply-btn")
                                            .h(px(22.))
                                            .px_2()
                                            .gap_1()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(cx.theme().primary)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().primary_foreground)
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.commit_pending_edits(window, cx);
                                            }))
                                            .child(render_ui_icon(
                                                UiIcon::Upload,
                                                12.,
                                                cx.theme().primary_foreground,
                                            ))
                                            .child(if self.is_committing {
                                                "Applying...".to_string()
                                            } else {
                                                format!("Apply ({pending_count})")
                                            }),
                                    )
                                    .child(
                                        Button::new("res-preview-sql-btn")
                                            .ghost()
                                            .xsmall()
                                            .label("SQL")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.open_diff_modal(window, cx);
                                            })),
                                    )
                                    .child(
                                        jb_icon_btn(
                                            "res-revert-btn",
                                            UiIcon::Rollback,
                                            13.,
                                            false,
                                            Some(tokens.stop_red),
                                            "Revert Pending Changes",
                                            None,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|ws, _, window, cx| {
                                                ws.discard_pending_edits(window, cx);
                                            }),
                                        ),
                                    )
                                })
                                .child(jb_hairline_v(cx))
                            })
                            .when(has_rows, |row| {
                                row.when_some(
                                    (sel_count > 1).then_some(sel_summary).flatten(),
                                    |r, badge| {
                                        r.child(
                                            Button::new("res-sel-clear")
                                                .secondary()
                                                .xsmall()
                                                .label(format!("{badge} ×"))
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.clear_grid_selection(cx);
                                                })),
                                        )
                                    },
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-copy-btn",
                                        UiIcon::Copy,
                                        13.,
                                        false,
                                        None,
                                        "Copy Selection",
                                        Some(self.shortcut(ShortcutId::Copy)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.copy_selection_formatted(cx);
                                        },
                                    )),
                                )
                                .child(
                                    div()
                                        .id("res-copy-fmt-trigger")
                                        .h(px(22.))
                                        .px_1p5()
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .tooltip(|_, cx| {
                                            JbTooltip::build("Data Extractor Format", None, cx)
                                        })
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().secondary_foreground)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                                if ws.active_popover.is_some()
                                                    && matches!(
                                                        ws.active_popover,
                                                        Some(ActivePopover::CopyFormatMenu(_))
                                                    )
                                                {
                                                    ws.active_popover = None;
                                                } else {
                                                    ws.active_popover = Some(
                                                        ActivePopover::CopyFormatMenu(ev.position),
                                                    );
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(format!("{} ▾", self.copy_format.short_label())),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-download-btn",
                                        UiIcon::Download,
                                        13.,
                                        false,
                                        None,
                                        "Export / Download Results",
                                        Some(self.shortcut(ShortcutId::OpenExportDialog)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.open_export_modal(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-chart-toggle-btn",
                                        UiIcon::Chart,
                                        13.,
                                        self.show_chart_view,
                                        None,
                                        "Toggle GPU Charts View",
                                        Some(self.shortcut(ShortcutId::ToggleChartView)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.show_chart_view = !ws.show_chart_view;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(jb_hairline_v(cx))
                            })
                            .when(tab.is_running, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "res-stop-btn",
                                        UiIcon::Stop,
                                        12.,
                                        false,
                                        Some(tokens.stop_red),
                                        "Stop Running Query",
                                        Some(self.shortcut(ShortcutId::CancelQuery)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.cancel_active_query(cx);
                                        },
                                    )),
                                )
                                .child(jb_hairline_v(cx))
                            })
                            .when_some(active_page, |row, page| {
                                let has_prev = page.has_prev() && !tab.is_running;
                                let has_next = page.has_next() && !tab.is_running;
                                let last_page_opt = page.total_rows.and_then(|t| {
                                    (t > 0).then(|| ((t - 1) / page.page_size.max(1) as u64) as usize)
                                });
                                let has_last = last_page_opt
                                    .is_some_and(|lp| lp > page.page_index)
                                    && !tab.is_running;
                                let range_text = if page.is_counting {
                                    "Counting…".to_string()
                                } else {
                                    page.range_label()
                                };
                                row.child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .h(px(22.))
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .child(
                                            h_flex()
                                                .id("res-pager-first")
                                                .px_0p5()
                                                .rounded_sm()
                                                .text_size(px(10.))
                                                .text_color(if has_prev {
                                                    cx.theme().foreground
                                                } else {
                                                    cx.theme().muted_foreground
                                                })
                                                .when(!has_prev, |el| el.opacity(0.32))
                                                .when(has_prev, |el| {
                                                    el.cursor_pointer()
                                                        .hover(|s| s.bg(cx.theme().list_hover))
                                                        .on_click(cx.listener(|ws, _, window, cx| {
                                                            ws.go_to_page(0, window, cx);
                                                        }))
                                                })
                                                .child("⏮"),
                                        )
                                        .child(
                                            h_flex()
                                                .id("res-pager-prev")
                                                .px_1()
                                                .rounded_sm()
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if has_prev {
                                                    cx.theme().foreground
                                                } else {
                                                    cx.theme().muted_foreground
                                                })
                                                .when(!has_prev, |el| el.opacity(0.32))
                                                .when(has_prev, |el| {
                                                    el.cursor_pointer()
                                                        .hover(|s| s.bg(cx.theme().list_hover))
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.paginate_active_result(
                                                                    -1, window, cx,
                                                                );
                                                            },
                                                        ))
                                                })
                                                .child("◀"),
                                        )
                                        .child(
                                            h_flex()
                                                .id("res-pager-count")
                                                .px_1()
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(cx.theme().list_hover))
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .tooltip(|_, cx| {
                                                    JbTooltip::build(
                                                        "Click to run SELECT COUNT(*) for exact total rows",
                                                        None,
                                                        cx,
                                                    )
                                                })
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.count_active_result_rows(cx);
                                                }))
                                                .child(range_text),
                                        )
                                        .when(self.grid_jump_page_open, |bar| {
                                            bar.child(
                                                div()
                                                    .w(px(58.))
                                                    .child(Input::new(&self.grid_jump_page_input).xsmall()),
                                            )
                                        })
                                        .when(!self.grid_jump_page_open, |bar| {
                                            bar.child(
                                                h_flex()
                                                    .id("res-pager-jump-btn")
                                                    .px_1()
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(cx.theme().list_hover))
                                                    .text_size(px(10.))
                                                    .text_color(cx.theme().muted_foreground)
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.grid_jump_page_open = true;
                                                        ws.grid_jump_page_input
                                                            .read(cx)
                                                            .focus_handle(cx)
                                                            .focus(window, cx);
                                                        cx.notify();
                                                    }))
                                                    .child(format!("Pg {}", page.page_index + 1)),
                                            )
                                        })
                                        .child(
                                            h_flex()
                                                .id("res-pager-next")
                                                .px_1()
                                                .rounded_sm()
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if has_next {
                                                    cx.theme().foreground
                                                } else {
                                                    cx.theme().muted_foreground
                                                })
                                                .when(!has_next, |el| el.opacity(0.32))
                                                .when(has_next, |el| {
                                                    el.cursor_pointer()
                                                        .hover(|s| s.bg(cx.theme().list_hover))
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.paginate_active_result(
                                                                    1, window, cx,
                                                                );
                                                            },
                                                        ))
                                                })
                                                .child("▶"),
                                        )
                                        .when_some(last_page_opt, |bar, lp| {
                                            bar.child(
                                                h_flex()
                                                    .id("res-pager-last")
                                                    .px_0p5()
                                                    .rounded_sm()
                                                    .text_size(px(10.))
                                                    .text_color(if has_last {
                                                        cx.theme().foreground
                                                    } else {
                                                        cx.theme().muted_foreground
                                                    })
                                                    .when(!has_last, |el| el.opacity(0.32))
                                                    .when(has_last, |el| {
                                                        el.cursor_pointer()
                                                            .hover(|s| s.bg(cx.theme().list_hover))
                                                            .on_click(cx.listener(
                                                                move |ws, _, window, cx| {
                                                                    ws.go_to_page(lp, window, cx);
                                                                },
                                                            ))
                                                    })
                                                    .child("⏭"),
                                            )
                                        }),
                                )
                                .child(jb_hairline_v(cx))
                            })
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(header_summary),
                            )
                            .when(is_output_query && has_rows, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "res-search-btn",
                                        UiIcon::Search,
                                        13.,
                                        self.show_grid_search_bar,
                                        None,
                                        "Search in Loaded Results",
                                        Some(self.shortcut(ShortcutId::OpenFindReplace)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.show_grid_search_bar = !ws.show_grid_search_bar;
                                            if ws.show_grid_search_bar {
                                                ws.grid_search_input
                                                    .read(cx)
                                                    .focus_handle(cx)
                                                    .focus(window, cx);
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    Button::new("res-cols-picker-btn")
                                        .xsmall()
                                        .when(self.show_column_picker, |b| b.primary())
                                        .when(!self.show_column_picker, |b| b.ghost())
                                        .label("Columns")
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.show_column_picker = !ws.show_column_picker;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("res-card-view-btn")
                                        .xsmall()
                                        .when(self.single_record_view, |b| b.primary())
                                        .when(!self.single_record_view, |b| b.ghost())
                                        .label("Record")
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.single_record_view = !ws.single_record_view;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-transpose-btn",
                                        UiIcon::Transpose,
                                        13.,
                                        is_transposed,
                                        None,
                                        "Transpose Grid (Rows ↔ Columns)",
                                        Some(self.shortcut(ShortcutId::ToggleTranspose)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.toggle_transpose_active_grid(cx);
                                        },
                                    )),
                                )
                                .when(hidden_cols > 0, |r| {
                                    r.child(
                                        Button::new("res-unhide-cols")
                                            .secondary()
                                            .xsmall()
                                            .label(format!("Show +{hidden_cols} cols"))
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.active_tab().table_state.update(cx, |t, cx| {
                                                    t.delegate_mut().show_all_cols();
                                                    t.refresh(cx);
                                                });
                                                cx.notify();
                                            })),
                                    )
                                })
                            })
                            .child(
                                jb_icon_btn(
                                    "toggle-inspector",
                                    UiIcon::Inspector,
                                    13.,
                                    self.show_inspector,
                                    None,
                                    "Toggle Cell Inspector",
                                    Some(self.shortcut(ShortcutId::ToggleInspector)),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        if ws.show_inspector {
                                            ws.show_inspector = false;
                                            cx.notify();
                                        } else {
                                            ws.open_inspector_focused(window, cx);
                                        }
                                    },
                                )),
                            ),
                    ),
            )
            .when(
                is_output_query && self.show_grid_search_bar && has_rows,
                |v| v.child(self.render_grid_search_bar(cx)),
            )
            .when(
                is_output_query && self.show_column_picker && has_rows,
                |v| v.child(self.render_column_picker_bar(cx)),
            )
            .when(is_output_query && (is_table_tab || editable), |v| {
                v.child(self.render_table_filter_bar(cx))
            })
            .when(
                is_output_query && self.inline_edit_active && editable,
                |v| v.child(self.render_inline_cell_editor_bar(cx)),
            )
            .when(is_output_query && has_pending, |v| {
                v.child(self.render_pending_changes_bar(cx))
            })
            .child(div().flex_1().w_full().overflow_hidden().child(
                if is_output_query && self.single_record_view && has_rows {
                    self.render_single_record_view(cx)
                } else {
                    body
                },
            ))
            .when_some(
                sel_stats_bar.filter(|_| is_output_query),
                |v, stats_text| {
                    v.child(
                        h_flex()
                            .w_full()
                            .h(px(24.))
                            .px_3()
                            .items_center()
                            .justify_between()
                            .bg(cx.theme().sidebar)
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().info)
                                    .child(stats_text),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Press Enter to inline-edit · {} to copy",
                                        self.shortcut(ShortcutId::Copy)
                                    )),
                            ),
                    )
                },
            )
    }

    fn render_grid_search_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.grid_search_input.read(cx).value().to_string();
        let tab = self.active_tab();
        let res = tab.table_state.read(cx).delegate().display_result();
        let opts = crate::find_replace::FindOptions::default();
        let hits = crate::grid_power::find_grid_matches(&res, &query, &opts).unwrap_or_default();
        let label = if query.is_empty() {
            String::new()
        } else if hits.is_empty() {
            "0 / 0".to_string()
        } else {
            let cur = self.grid_search_active_idx.unwrap_or(0).min(hits.len() - 1) + 1;
            let row_cnt = crate::grid_power::matching_grid_rows(&hits).len();
            format!("{cur} / {} ({row_cnt} rows)", hits.len())
        };

        h_flex()
            .w_full()
            .px_2p5()
            .py_1()
            .gap_1p5()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .w(px(220.))
                    .child(Input::new(&self.grid_search_input).xsmall()),
            )
            .child(
                div()
                    .min_w(px(90.))
                    .text_size(px(11.))
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(
                Button::new("grid-find-prev")
                    .ghost()
                    .xsmall()
                    .label("↑")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.step_grid_search(false, cx);
                    })),
            )
            .child(
                Button::new("grid-find-next")
                    .ghost()
                    .xsmall()
                    .label("↓")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.step_grid_search(true, cx);
                    })),
            )
            .child(
                Button::new("grid-find-filter")
                    .xsmall()
                    .when(self.grid_search_filter_rows, |b| b.primary())
                    .when(!self.grid_search_filter_rows, |b| b.ghost())
                    .label("Highlight")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.grid_search_filter_rows = !ws.grid_search_filter_rows;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("grid-find-close")
                    .ghost()
                    .xsmall()
                    .label("×")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.show_grid_search_bar = false;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("grid-copy-in-list")
                    .ghost()
                    .xsmall()
                    .label("IN()")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        let engine = ws.active_engine();
                        let tab = ws.active_tab();
                        let del = tab.table_state.read(cx).delegate();
                        let res = del.display_result();
                        let (rows, cols) = del.selection().sorted_rows_and_cols();
                        let target_rows = if rows.is_empty() {
                            (0..res.rows.len()).collect::<Vec<_>>()
                        } else {
                            rows
                        };
                        let col = cols.first().copied().unwrap_or(0);
                        let txt =
                            crate::grid_power::format_in_list(&res, &target_rows, col, engine);
                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                        ws.status_notice = Some("Copied SQL IN (...) list".into());
                        cx.notify();
                    })),
            )
            .child(
                Button::new("grid-copy-html")
                    .ghost()
                    .xsmall()
                    .label("HTML")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        let del = ws.active_tab().table_state.read(cx).delegate();
                        let res = del.display_result();
                        let (rows, cols) = del.selection().sorted_rows_and_cols();
                        let rr = if rows.is_empty() {
                            (0..res.rows.len()).collect::<Vec<_>>()
                        } else {
                            rows
                        };
                        let cc = if cols.is_empty() {
                            (0..res.columns.len()).collect::<Vec<_>>()
                        } else {
                            cols
                        };
                        let txt = crate::grid_power::format_html_table(&res, &rr, &cc);
                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                        ws.status_notice = Some("Copied HTML table".into());
                        cx.notify();
                    })),
            )
            .child(
                Button::new("grid-copy-xml")
                    .ghost()
                    .xsmall()
                    .label("XML")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        let del = ws.active_tab().table_state.read(cx).delegate();
                        let res = del.display_result();
                        let (rows, cols) = del.selection().sorted_rows_and_cols();
                        let rr = if rows.is_empty() {
                            (0..res.rows.len()).collect::<Vec<_>>()
                        } else {
                            rows
                        };
                        let cc = if cols.is_empty() {
                            (0..res.columns.len()).collect::<Vec<_>>()
                        } else {
                            cols
                        };
                        let txt = crate::grid_power::format_xml_rows(&res, &rr, &cc);
                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                        ws.status_notice = Some("Copied XML rows".into());
                        cx.notify();
                    })),
            )
            .child(
                Button::new("grid-copy-ascii")
                    .ghost()
                    .xsmall()
                    .label("ASCII")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        let del = ws.active_tab().table_state.read(cx).delegate();
                        let res = del.display_result();
                        let (rows, cols) = del.selection().sorted_rows_and_cols();
                        let rr = if rows.is_empty() {
                            (0..res.rows.len()).collect::<Vec<_>>()
                        } else {
                            rows
                        };
                        let cc = if cols.is_empty() {
                            (0..res.columns.len()).collect::<Vec<_>>()
                        } else {
                            cols
                        };
                        let txt = crate::grid_power::format_ascii_table(&res, &rr, &cc);
                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                        ws.status_notice = Some("Copied ASCII table".into());
                        cx.notify();
                    })),
            )
            .child(
                Button::new("grid-paste-tsv")
                    .ghost()
                    .xsmall()
                    .label("Paste")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.paste_clipboard_into_grid(cx);
                    })),
            )
            .into_any_element()
    }

    pub(super) fn step_grid_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let query = self.grid_search_input.read(cx).value().to_string();
        let hits = {
            let tab = self.active_tab();
            let res = tab.table_state.read(cx).delegate().display_result();
            crate::grid_power::find_grid_matches(
                &res,
                &query,
                &crate::find_replace::FindOptions::default(),
            )
            .unwrap_or_default()
        };
        let Some(next) =
            crate::find_replace::step_match_index(self.grid_search_active_idx, hits.len(), forward)
        else {
            return;
        };
        self.grid_search_active_idx = Some(next);
        let hit = hits[next];
        let tab_idx = self.active_tab_idx;
        let data_row = self.tabs[tab_idx]
            .table_state
            .read(cx)
            .delegate()
            .visual_to_data_row(hit.row)
            .unwrap_or(hit.row);
        self.tabs[tab_idx].selected_cell = Some((data_row, hit.col));
        self.tabs[tab_idx].table_state.update(cx, |t, cx| {
            t.delegate_mut().select_single_cell(hit.row, hit.col);
            t.refresh(cx);
        });
        cx.notify();
    }

    fn render_column_picker_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.active_tab();
        let cols: Vec<(usize, String, bool)> = {
            let del = tab.table_state.read(cx).delegate();
            del.current_result()
                .columns
                .iter()
                .enumerate()
                .map(|(idx, c)| (idx, c.name.clone(), !del.is_col_hidden(idx)))
                .collect()
        };

        let mut chips = h_flex()
            .id("col-picker-chips")
            .flex_1()
            .gap_1()
            .items_center()
            .overflow_x_scroll();
        for (col_idx, name, visible) in cols {
            chips = chips.child(
                Button::new(SharedString::from(format!("col-pick-{col_idx}")))
                    .xsmall()
                    .when(visible, |b| b.secondary())
                    .when(!visible, |b| b.ghost())
                    .label(if visible { format!("✓ {name}") } else { name })
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_tab().table_state.update(cx, |t, cx| {
                            t.delegate_mut().toggle_col_visibility(col_idx);
                            t.refresh(cx);
                        });
                        cx.notify();
                    })),
            );
        }

        h_flex()
            .w_full()
            .px_2p5()
            .py_1()
            .gap_2()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child("COLUMNS"),
            )
            .child(chips)
            .child(
                Button::new("col-picker-reset")
                    .ghost()
                    .xsmall()
                    .label("Show All")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.active_tab().table_state.update(cx, |t, cx| {
                            t.delegate_mut().show_all_cols();
                            t.refresh(cx);
                        });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("col-picker-close")
                    .ghost()
                    .xsmall()
                    .label("×")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.show_column_picker = false;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_single_record_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.active_tab();
        let (vis_row_idx, total, cols_and_vals) = {
            let del = tab.table_state.read(cx).delegate();
            let res = del.display_result();
            let total = res.rows.len();
            let data_row = tab.selected_cell.map(|(r, _)| r).unwrap_or(0);
            let vis = del
                .data_to_visual_row(data_row)
                .unwrap_or(0)
                .min(total.saturating_sub(1));
            let vals: Vec<(String, String)> = res
                .rows
                .get(vis)
                .map(|row| {
                    res.columns
                        .iter()
                        .enumerate()
                        .map(|(cidx, col)| {
                            let val = row
                                .get(cidx)
                                .map(CellValue::display_text)
                                .unwrap_or_else(|| "NULL".to_string());
                            (col.name.clone(), val)
                        })
                        .collect()
                })
                .unwrap_or_default();
            (vis, total, vals)
        };
        let row_idx = vis_row_idx;
        let mut fields = v_flex()
            .id("single-record-fields")
            .flex_1()
            .w_full()
            .p_3()
            .gap_1p5()
            .overflow_y_scroll();
        for (cname, val) in cols_and_vals {
            fields = fields.child(
                h_flex()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .gap_3()
                    .rounded_sm()
                    .bg(cx.theme().sidebar)
                    .border_1()
                    .border_color(cx.theme().border)
                    .items_start()
                    .child(
                        div()
                            .w(px(180.))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().info)
                            .truncate()
                            .child(cname),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(cx.theme().foreground)
                            .child(val),
                    ),
            );
        }
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("rec-prev")
                            .secondary()
                            .xsmall()
                            .label("◀ Prev")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                let next_vis = row_idx.saturating_sub(1);
                                let next_data = ws
                                    .active_tab()
                                    .table_state
                                    .read(cx)
                                    .delegate()
                                    .visual_to_data_row(next_vis)
                                    .unwrap_or(next_vis);
                                ws.active_tab_mut().selected_cell = Some((next_data, 0));
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(format!("Row {} / {total}", row_idx + 1)),
                    )
                    .child(
                        Button::new("rec-next")
                            .secondary()
                            .xsmall()
                            .label("Next ▶")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                let next_vis = (row_idx + 1).min(total.saturating_sub(1));
                                let next_data = ws
                                    .active_tab()
                                    .table_state
                                    .read(cx)
                                    .delegate()
                                    .visual_to_data_row(next_vis)
                                    .unwrap_or(next_vis);
                                ws.active_tab_mut().selected_cell = Some((next_data, 0));
                                cx.notify();
                            })),
                    ),
            )
            .child(fields)
            .into_any_element()
    }

    pub(super) fn render_calendar_date_picker(
        &self,
        include_time: bool,
        for_inspector: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let year = self.date_picker_year;
        let month = self.date_picker_month;
        let (month_name, first_wd, days_in_month) = calendar_month_grid(year, month);
        let time_str = self.date_picker_time.clone();

        let mut weeks = v_flex().gap_0p5();
        // Weekday header
        weeks = weeks.child(
            h_flex().gap_0p5().children(
                ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
                    .into_iter()
                    .map(|wd| {
                        div()
                            .w(px(26.))
                            .h(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child(wd)
                    }),
            ),
        );

        let mut day_cursor = 1u32;
        for week in 0..6 {
            if day_cursor > days_in_month {
                break;
            }
            let mut row = h_flex().gap_0p5();
            for col in 0..7u32 {
                if (week == 0 && col < first_wd) || day_cursor > days_in_month {
                    row = row.child(div().w(px(26.)).h(px(22.)));
                } else {
                    let d = day_cursor;
                    day_cursor += 1;
                    let t_for_day = time_str.clone();
                    row = row.child(
                        h_flex()
                            .id(SharedString::from(format!(
                                "cal-{}-{year}-{month}-{d}",
                                if for_inspector { "insp" } else { "inl" }
                            )))
                            .w(px(26.))
                            .h(px(22.))
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(cx.theme().primary)
                                    .text_color(cx.theme().primary_foreground)
                            })
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                let formatted = if include_time {
                                    format!("{year:04}-{month:02}-{d:02} {t_for_day}")
                                } else {
                                    format!("{year:04}-{month:02}-{d:02}")
                                };
                                ws.apply_picked_date_value(formatted, for_inspector, window, cx);
                            }))
                            .child(format!("{d}")),
                    );
                }
            }
            weeks = weeks.child(row);
        }

        let solid_bg = cx.theme().popover;

        v_flex()
            .w(px(236.))
            .p_2()
            .gap_1p5()
            .rounded_md()
            .bg(solid_bg)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "cal-prev-yr-{}",
                                    if for_inspector { "insp" } else { "inl" }
                                )))
                                .ghost()
                                .xsmall()
                                .label("«")
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        ws.date_picker_year = (ws.date_picker_year - 1).max(1900);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "cal-prev-{}",
                                    if for_inspector { "insp" } else { "inl" }
                                )))
                                .ghost()
                                .xsmall()
                                .label("◀")
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        let (y, m) = calendar_prev_month(
                                            ws.date_picker_year,
                                            ws.date_picker_month,
                                        );
                                        ws.date_picker_year = y;
                                        ws.date_picker_month = m;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child(format!("{month_name} {year}")),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "cal-next-{}",
                                    if for_inspector { "insp" } else { "inl" }
                                )))
                                .ghost()
                                .xsmall()
                                .label("▶")
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        let (y, m) = calendar_next_month(
                                            ws.date_picker_year,
                                            ws.date_picker_month,
                                        );
                                        ws.date_picker_year = y;
                                        ws.date_picker_month = m;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "cal-next-yr-{}",
                                    if for_inspector { "insp" } else { "inl" }
                                )))
                                .ghost()
                                .xsmall()
                                .label("»")
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        ws.date_picker_year = (ws.date_picker_year + 1).min(2200);
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .child(weeks)
            .when(include_time, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .pt_1()
                        .gap_1()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Time:"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.date_picker_time_input).xsmall()),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                .items_center()
                                .children(["00:00:00", "12:00:00", "23:59:59"].into_iter().map(
                                    |t| {
                                        let is_sel = self.date_picker_time == t;
                                        Button::new(SharedString::from(format!(
                                            "cal-t-{}-{}",
                                            if for_inspector { "insp" } else { "inl" },
                                            t
                                        )))
                                        .xsmall()
                                        .with_variant(if is_sel {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Ghost
                                        })
                                        .label(&t[..5])
                                        .on_click(
                                            cx.listener(move |ws, _, window, cx| {
                                                ws.date_picker_time = t.to_string();
                                                ws.date_picker_time_input.update(cx, |inp, cx| {
                                                    inp.set_value(t, window, cx);
                                                });
                                                cx.notify();
                                            }),
                                        )
                                    },
                                ))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "cal-now-{}",
                                        if for_inspector { "insp" } else { "inl" }
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .label("Now")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let (_, _, _, t) = opengrip_core::current_local_date_time();
                                        ws.date_picker_time = t.clone();
                                        ws.date_picker_time_input.update(cx, |inp, cx| {
                                            inp.set_value(t, window, cx);
                                        });
                                        cx.notify();
                                    })),
                                ),
                        ),
                )
            })
    }

    pub(super) fn render_inline_cell_editor_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let spec = self.selected_cell_column_spec();
        let (col_label, data_type, nullable, kind) = spec.unwrap_or_else(|| {
            (
                "Cell".to_string(),
                "text".to_string(),
                true,
                ColumnInputKind::Text { max_len: None },
            )
        });
        let row_prefix = self
            .active_tab()
            .selected_cell
            .map(|(r, _)| format!("Row {} · ", r + 1))
            .unwrap_or_default();
        let current_len = self.inline_edit_input.read(cx).value().chars().count();
        let outgoing_fk = self.selected_cell_outgoing_fk();

        v_flex()
            .w_full()
            .bg(cx.theme().primary.opacity(0.08))
            .border_b_1()
            .border_color(cx.theme().primary.opacity(0.45))
            .child(
                h_flex()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().primary)
                                    .child(format!("✎ {row_prefix}{col_label}")),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(cx.theme().secondary)
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if nullable {
                                        data_type.clone()
                                    } else {
                                        format!("{data_type} · NOT NULL")
                                    }),
                            ),
                    )
                    .child(match kind {
                        ColumnInputKind::Boolean => h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Button::new("inline-bool-true")
                                    .primary()
                                    .xsmall()
                                    .label("✓ true")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(true),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("inline-bool-false")
                                    .secondary()
                                    .xsmall()
                                    .label("✕ false")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(false),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .into_any_element(),
                        ColumnInputKind::Enum(ref vals) => h_flex()
                            .flex_1()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .children(vals.iter().take(16).cloned().map(|v| {
                                let label = v.clone();
                                Button::new(SharedString::from(format!("inl-enum-{v}")))
                                    .secondary()
                                    .xsmall()
                                    .label(label)
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Text(Arc::from(v.as_str())),
                                            window,
                                            cx,
                                        );
                                    }))
                            }))
                            .into_any_element(),
                        ColumnInputKind::Uuid => h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.inline_edit_input).xsmall()),
                            )
                            .child(
                                Button::new("inline-gen-uuid-btn")
                                    .secondary()
                                    .xsmall()
                                    .label("Generate UUID")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let u = Uuid::new_v4().to_string();
                                        ws.inline_edit_input.update(cx, |inp, cx| {
                                            inp.set_value(u, window, cx);
                                        });
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                        ColumnInputKind::Date
                        | ColumnInputKind::DateTime
                        | ColumnInputKind::Time => h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.inline_edit_input).xsmall()),
                            )
                            .child(
                                Button::new("inline-date-picker-btn")
                                    .secondary()
                                    .xsmall()
                                    .label("📅 Calendar")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.date_picker_open = !ws.date_picker_open;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                        ColumnInputKind::Text {
                            max_len: Some(limit),
                        } => h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.inline_edit_input).xsmall()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if current_len > limit {
                                        cx.theme().danger
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(format!("{current_len}/{limit}")),
                            )
                            .into_any_element(),
                        _ => div()
                            .flex_1()
                            .child(Input::new(&self.inline_edit_input).xsmall())
                            .into_any_element(),
                    })
                    .when(outgoing_fk.is_some(), |row| {
                        let fk_label = if self.fk_lookup_open {
                            "Lookup FK ▴"
                        } else {
                            "Lookup FK ▾"
                        };
                        row.child(
                            Button::new("inline-fk-lookup-btn")
                                .secondary()
                                .xsmall()
                                .label(fk_label)
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.toggle_fk_lookup(cx);
                                })),
                        )
                    })
                    .when(kind != ColumnInputKind::Boolean, |row| {
                        row.child(
                            Button::new("inline-edit-stage")
                                .primary()
                                .xsmall()
                                .label("Stage (↵)")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.commit_inline_cell_edit(false, window, cx);
                                })),
                        )
                    })
                    .when(nullable, |row| {
                        row.child(
                            Button::new("inline-edit-null")
                                .secondary()
                                .xsmall()
                                .label("Set NULL")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.commit_inline_cell_edit(true, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("inline-edit-cancel")
                            .ghost()
                            .xsmall()
                            .label("Esc")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.inline_edit_active = false;
                                ws.cell_edit_error = None;
                                ws.date_picker_open = false;
                                ws.reset_fk_lookup();
                                ws.results_focus_handle.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .when(self.fk_lookup_open && outgoing_fk.is_some(), |col| {
                let fk_title = outgoing_fk
                    .as_ref()
                    .map(|fk| format!("{}.{}", fk.target_table, fk.target_column))
                    .unwrap_or_default();
                col.child(
                    div()
                        .id("inline-fk-lookup-tray")
                        .w_full()
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .px_2p5()
                        .py_1p5()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().muted_foreground)
                                        .pb_0p5()
                                        .child(format!("FK TARGET · {fk_title}")),
                                )
                                .when(self.fk_lookup_loading, |list| {
                                    list.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .py_1()
                                            .child("Loading referenced rows…"),
                                    )
                                })
                                .when_some(self.fk_lookup_error.clone(), |list, err| {
                                    list.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().danger)
                                            .py_1()
                                            .child(format!("⚠ {err}")),
                                    )
                                })
                                .when(
                                    !self.fk_lookup_loading
                                        && self.fk_lookup_error.is_none()
                                        && self.fk_lookup_rows.is_empty(),
                                    |list| {
                                        list.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .py_1()
                                                .child("No referenced rows found"),
                                        )
                                    },
                                )
                                .children(self.fk_lookup_rows.iter().enumerate().map(
                                    |(idx, (key, label))| {
                                        let key_clone = key.clone();
                                        let text = if label.is_empty() {
                                            key.clone()
                                        } else {
                                            format!("{key} — {label}")
                                        };
                                        div()
                                            .id(SharedString::from(format!("fk-lookup-row-{idx}")))
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(cx.theme().list_hover))
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(text)
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.inline_edit_input.update(cx, |inp, cx| {
                                                    inp.set_value(key_clone.clone(), window, cx);
                                                });
                                                ws.reset_fk_lookup();
                                                ws.commit_inline_cell_edit(false, window, cx);
                                            }))
                                    },
                                )),
                        ),
                )
            })
            .when(
                self.date_picker_open
                    && matches!(kind, ColumnInputKind::Date | ColumnInputKind::DateTime),
                |col| {
                    col.child(
                        div()
                            .px_2p5()
                            .pb_2()
                            .child(self.render_calendar_date_picker(
                                kind == ColumnInputKind::DateTime,
                                false,
                                cx,
                            )),
                    )
                },
            )
            .when_some(self.cell_edit_error.clone(), |col, err| {
                let tokens = DataGripTokens::for_theme(cx);
                col.child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .bg(tokens.error_bg)
                        .border_t_1()
                        .border_color(tokens.error_border)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.error_fg)
                        .child(format!("⚠ {err}")),
                )
            })
    }

    pub(super) fn render_result_tab_overflow_menu(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.active_tab();
        let items: Vec<(usize, Uuid, String, bool)> = tab
            .results
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let lbl = match r.query_result() {
                    Some(q) if !q.columns.is_empty() => format!("{} ({})", r.label, q.rows.len()),
                    _ => r.label.clone(),
                };
                (i, r.id, lbl, r.pinned)
            })
            .collect();
        let est_h = px((items.len() as f32 * 28.0 + 24.0).clamp(80.0, 380.0));
        let mut menu = popover_card("res-tab-overflow-menu", pos, px(240.), est_h, viewport, cx)
            .child(popover_section_header("RESULT TABS", cx));
        for (ridx, rid, label, pinned) in items {
            let icon = if pinned {
                Some(UiIcon::PinFilled)
            } else {
                Some(UiIcon::Chart)
            };
            menu = menu.child(
                popover_item(
                    SharedString::from(format!("res-ov-{rid}")),
                    icon,
                    label,
                    None,
                    false,
                    cx,
                )
                .when(ridx == tab.active_result_idx, |r| {
                    r.bg(cx.theme().sidebar_accent)
                })
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.bottom_tab = BottomTab::Output;
                    ws.active_tab_mut().active_result_idx = ridx;
                    ws.active_tab_mut().sync_editable_table_from_active_result();
                    ws.active_tab().sync_active_result_to_table(cx);
                    cx.notify();
                })),
            );
        }
        div()
            .id("res-tab-overflow-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    pub(super) fn render_copy_format_menu(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_w = px(230.);
        let origin = clamp_popover_origin(
            point(pos.x - menu_w + px(40.), pos.y + px(12.)),
            menu_w,
            px(380.),
            viewport,
        );
        let menu_left = origin.x;
        let menu_top = origin.y;

        let mut menu = v_flex()
            .id("copy-fmt-menu-card")
            .absolute()
            .left(menu_left)
            .top(menu_top)
            .w(menu_w)
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child("COPY FORMAT (EXTRACTOR)"),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));

        for &fmt in DataExtractorFormat::ALL {
            let is_active = self.copy_format == fmt;
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("copy-fmt-opt-{}", fmt.id())))
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_copy_format(fmt, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(cx.theme().foreground)
                            .child(fmt.label()),
                    )
                    .when(is_active, |row| {
                        row.child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(cx.theme().primary)
                                .child("✓"),
                        )
                    }),
            );
        }

        let mut plugin_templates: Vec<CustomExportTemplate> = Vec::new();
        for p in &self.loaded_plugins {
            plugin_templates.extend(p.export_templates.iter().cloned());
        }
        if !plugin_templates.is_empty() {
            menu = menu
                .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
                .child(
                    div()
                        .px_3()
                        .py_0p5()
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child("Plugin Exporters"),
                );
            for (idx, ptpl) in plugin_templates.into_iter().enumerate() {
                let tpl_name = ptpl.name.clone();
                let tpl_ext = ptpl.file_ext.clone();
                menu = menu.child(
                    h_flex()
                        .id(SharedString::from(format!("copy-fmt-plugin-{idx}")))
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            let (_, table_name) = ws.active_export_table_meta();
                            let rendered = {
                                let tbl = ws.active_tab().table_state.read(cx);
                                render_plugin_template(
                                    &ptpl,
                                    &table_name,
                                    &tbl.delegate().display_result(),
                                )
                            };
                            cx.write_to_clipboard(ClipboardItem::new_string(rendered));
                            ws.status_notice = Some(format!(
                                "Copied result via plugin '{}' (.{})",
                                ptpl.name, ptpl.file_ext
                            ));
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(tpl_name),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(".{tpl_ext}")),
                        ),
                );
            }
        }

        menu = menu
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("copy-fmt-toggle-hdr")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.copy_include_headers = !ws.copy_include_headers;
                        cx.notify();
                    }))
                    .child(div().text_xs().text_color(cx.theme().foreground).child(
                        if self.copy_include_headers {
                            "☑ Include Column Headers"
                        } else {
                            "☐ Include Column Headers"
                        },
                    )),
            )
            .child(
                h_flex()
                    .id("copy-fmt-select-all")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.select_all_grid_cells(cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Select All Rows & Columns"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.shortcut(ShortcutId::SelectAll)),
                    ),
            );

        div()
            .id("copy-fmt-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    pub(super) fn render_export_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (total_rows, total_cols, sel_count, sel_summary) = {
            let tbl = self.active_tab().table_state.read(cx);
            let del = tbl.delegate();
            let res = del.display_result();
            let sel = del.selection();
            (
                res.rows.len(),
                res.columns.len(),
                sel.cell_count(),
                sel.summary(),
            )
        };
        let (_, table_name) = self.active_export_table_meta();
        let has_sel = sel_count > 0;
        let can_export_unlimited =
            self.active_driver().is_some() && self.active_unlimited_export_sql(cx).is_some();
        let show_delimiter = self.export_format == DataExtractorFormat::Csv;
        let show_headers_opt = matches!(
            self.export_format,
            DataExtractorFormat::Csv | DataExtractorFormat::Tsv | DataExtractorFormat::Markdown
        );

        let mut format_pills = h_flex().flex_wrap().gap_1p5().items_center();
        for &fmt in DataExtractorFormat::ALL {
            let is_active = !self.export_use_custom_template
                && self.export_active_plugin_tpl.is_none()
                && self.export_format == fmt;
            format_pills = format_pills.child(
                Button::new(SharedString::from(format!("exp-fmt-{}", fmt.id())))
                    .xsmall()
                    .with_variant(if is_active {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .label(fmt.label())
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.export_use_custom_template = false;
                        ws.export_active_plugin_tpl = None;
                        ws.export_format = fmt;
                        ws.refresh_export_preview(window, cx);
                        cx.notify();
                    })),
            );
        }
        format_pills = format_pills.child(
            Button::new("exp-fmt-custom-template")
                .xsmall()
                .with_variant(
                    if self.export_use_custom_template && self.export_active_plugin_tpl.is_none() {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    },
                )
                .label("Custom Template")
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.export_active_plugin_tpl = None;
                    ws.export_use_custom_template = true;
                    ws.refresh_export_preview(window, cx);
                    cx.notify();
                })),
        );
        for (pidx, plugin) in self.loaded_plugins.iter().enumerate() {
            for (tidx, ptpl) in plugin.export_templates.iter().enumerate() {
                let is_active = self
                    .export_active_plugin_tpl
                    .as_ref()
                    .is_some_and(|a| a.name == ptpl.name && a.file_ext == ptpl.file_ext);
                let tpl_clone = ptpl.clone();
                format_pills = format_pills.child(
                    Button::new(SharedString::from(format!("exp-fmt-plugin-{pidx}-{tidx}")))
                        .xsmall()
                        .with_variant(if is_active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .label(format!("{} (.{})", ptpl.name, ptpl.file_ext))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.export_use_custom_template = false;
                            ws.export_active_plugin_tpl = Some(tpl_clone.clone());
                            ws.refresh_export_preview(window, cx);
                            cx.notify();
                        })),
                );
            }
        }

        let mut delim_pills = h_flex().gap_1().items_center();
        for &delim in CsvDelimiter::ALL {
            let is_active = self.export_delimiter == delim;
            delim_pills = delim_pills.child(
                Button::new(SharedString::from(format!("exp-delim-{}", delim.label())))
                    .xsmall()
                    .with_variant(if is_active {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .label(delim.label())
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.export_delimiter = delim;
                        ws.refresh_export_preview(window, cx);
                        cx.notify();
                    })),
            );
        }

        v_flex()
            .id("export-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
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
                            .child(if self.export_all_no_limit {
                                format!(
                                    "{table_name} · All matching rows (no limit · re-runs query on export) × {total_cols} col(s) · Preview of first 25 loaded rows"
                                )
                            } else {
                                format!(
                                    "{table_name} · {total_rows} loaded row(s) × {total_cols} col(s) · Live preview of first 25 rows"
                                )
                            }),
                    ),
            )
                    .child(
                        v_flex()
                            .w_full()
                            .px_4()
                            .py_3()
                            .gap_2p5()
                            .bg(cx.theme().sidebar)
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("FORMAT"),
                                    )
                                    .child(format_pills),
                            )
                            .when(self.export_use_custom_template, |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .gap_1()
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .w(px(160.))
                                                        .child(Input::new(&self.export_tpl_header).small()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .child(Input::new(&self.export_tpl_row).small()),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(140.))
                                                        .child(Input::new(&self.export_tpl_footer).small()),
                                                )
                                                .child(
                                                    Button::new("exp-tpl-refresh")
                                                        .secondary()
                                                        .small()
                                                        .label("Preview")
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Placeholders: {{col_name}}, {{0}}, {{1}}, {{_row}}"),
                                        ),
                                )
                            })
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("SCOPE:"),
                                            )
                                            .child(
                                                Button::new("exp-scope-loaded")
                                                    .xsmall()
                                                    .with_variant(
                                                        if !self.export_selected_only
                                                            && !self.export_all_no_limit
                                                        {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        },
                                                    )
                                                    .label(format!("Loaded ({total_rows})"))
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.export_selected_only = false;
                                                        ws.export_all_no_limit = false;
                                                        ws.refresh_export_preview(window, cx);
                                                        cx.notify();
                                                    })),
                                            )
                                            .when(can_export_unlimited, |row| {
                                                row.child(
                                                    Button::new("exp-scope-unlimited")
                                                        .xsmall()
                                                        .with_variant(if self.export_all_no_limit {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        })
                                                        .label("All Rows (No Limit)")
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.export_selected_only = false;
                                                                ws.export_all_no_limit = true;
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                            })
                                            .when(has_sel, |row| {
                                                let lbl = sel_summary
                                                    .clone()
                                                    .map(|s| format!("Selected ({s})"))
                                                    .unwrap_or_else(|| "Selected".to_string());
                                                row.child(
                                                    Button::new("exp-scope-sel")
                                                        .xsmall()
                                                        .with_variant(if self.export_selected_only {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        })
                                                        .label(lbl)
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.export_selected_only = true;
                                                                ws.export_all_no_limit = false;
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .when(show_headers_opt, |row| {
                                                row.child(
                                                    Button::new("exp-toggle-headers")
                                                        .ghost()
                                                        .xsmall()
                                                        .label(if self.export_include_headers {
                                                            "☑ Include Headers"
                                                        } else {
                                                            "☐ Include Headers"
                                                        })
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.export_include_headers =
                                                                    !ws.export_include_headers;
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                            })
                                            .when(show_delimiter, |row| {
                                                row.child(delim_pills)
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .p_3()
                            .gap_1()
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("OUTPUT PREVIEW"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{table_name}.{}",
                                                self.export_format.extension()
                                            )),
                                    ),
                            )
                            .child(
                                div().flex_1().w_full().overflow_hidden().child(
                                    Editor::new(&self.export_preview_editor)
                                        .readonly(true)
                                        .bordered(true)
                                        .h(relative(1.)),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .px_4()
                            .py_3()
                            .justify_between()
                            .items_center()
                            .bg(cx.theme().status_bar)
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Tip: Drag or Shift+Click cells, or Shift+Click column headers to select a range"),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("exp-copy-clip")
                                            .secondary()
                                            .small()
                                            .label(if self.export_is_fetching_all {
                                                "Exporting..."
                                            } else {
                                                "Copy to Clipboard"
                                            })
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.copy_from_export_modal(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("exp-save-xlsx")
                                            .secondary()
                                            .small()
                                            .label("Export Excel (.xlsx)...")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.save_xlsx_from_export_modal(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("exp-save-file")
                                            .primary()
                                            .small()
                                            .label(if self.export_is_fetching_all {
                                                "Exporting..."
                                            } else {
                                                "Save to File..."
                                            })
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.save_from_export_modal(window, cx);
                                            })),
                                    ),
                            ),
                    )
    }

    pub(super) fn render_diff_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("diff-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                div().flex_1().w_full().p_2().overflow_hidden().child(
                    Editor::new(&self.diff_preview_editor)
                        .readonly(true)
                        .bordered(true)
                        .h(relative(1.)),
                ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Executed atomically inside a single transaction"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("diff-discard")
                                    .ghost()
                                    .small()
                                    .label("Discard All")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.discard_pending_edits(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("diff-commit")
                                    .primary()
                                    .small()
                                    .label(if self.is_committing {
                                        "Committing..."
                                    } else {
                                        "Commit Transaction"
                                    })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.commit_pending_edits(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    pub(super) fn render_insert_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("insert-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                div().flex_1().w_full().p_2().overflow_hidden().child(
                    Editor::new(&self.insert_row_editor)
                        .bordered(true)
                        .h(relative(1.)),
                ),
            )
            .when_some(self.insert_error.clone(), |card, err| {
                let tokens = DataGripTokens::for_theme(cx);
                card.child(
                    div()
                        .mx_3()
                        .mb_2()
                        .px_2p5()
                        .py_1p5()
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
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Edit JSON column values, then preview INSERT SQL"),
                    )
                    .child(
                        Button::new("stage-insert-btn")
                            .primary()
                            .small()
                            .label("Preview INSERT SQL")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.stage_insert_row(window, cx);
                            })),
                    ),
            )
    }

    pub(super) fn toggle_results_layout(&mut self, cx: &mut Context<Self>) {
        self.results_on_right = !self.results_on_right;
        let _ = self.store.set_setting(
            RESULTS_ON_RIGHT_KEY,
            if self.results_on_right {
                "true"
            } else {
                "false"
            },
        );
        self.status_notice = Some(if self.results_on_right {
            "Results docked on the right (ultrawide mode)".into()
        } else {
            "Results docked on the bottom".into()
        });
        cx.notify();
    }

    pub(super) fn toggle_transpose_active_grid(&mut self, cx: &mut Context<Self>) {
        let next = !self
            .active_tab()
            .table_state
            .read(cx)
            .delegate()
            .is_transposed();
        self.active_tab().table_state.update(cx, |table, cx| {
            table.delegate_mut().set_transposed(next);
            table.refresh(cx);
        });
        self.status_notice = Some(if next {
            "Transposed Results grid (rows ↔ columns)".into()
        } else {
            "Restored standard Results grid".into()
        });
        cx.notify();
    }

    pub(super) fn export_active_theme_to_disk(&mut self, cx: &mut Context<Self>) {
        match export_preset_theme_json(self.theme_preset) {
            Ok(path) => {
                self.custom_themes = load_custom_themes();
                self.status_notice = Some(format!("Exported theme JSON to {}", path.display()));
            }
            Err(err) => {
                self.status_notice = Some(format!("Theme export failed: {err}"));
            }
        }
        cx.notify();
    }

    pub(super) fn export_active_chart_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(res) = self.active_tab().active_result() else {
            return;
        };
        let Some(series) = extract_chart_series(res, self.chart_y_col, 40) else {
            self.status_notice = Some("No numeric chart data to export".into());
            cx.notify();
            return;
        };
        let svg = build_chart_svg(&series, self.chart_kind);
        let suggested = format!("{}_chart.svg", series.y_col_name);
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let res = std::fs::write(&path, svg);
            let _ = this.update(cx, |ws, cx| {
                ws.status_notice = Some(match res {
                    Ok(()) => format!("Exported chart SVG to {}", path.display()),
                    Err(e) => format!("SVG export failed: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn sync_grid_search_highlights(&mut self, cx: &mut Context<Self>) {
        let query = self.grid_search_input.read(cx).value().to_string();
        let tab_idx = self.active_tab_idx;
        let matches: HashSet<(usize, usize)> = if query.is_empty() {
            HashSet::new()
        } else {
            let del = self.tabs[tab_idx].table_state.read(cx).delegate();
            let res = del.current_result();
            crate::grid_power::find_grid_matches(
                res,
                &query,
                &crate::find_replace::FindOptions::default(),
            )
            .unwrap_or_default()
            .into_iter()
            .map(|m| (m.row, m.col))
            .collect()
        };
        self.tabs[tab_idx].table_state.update(cx, |t, cx| {
            t.delegate_mut().set_search_matches(matches);
            t.refresh(cx);
        });
    }

    pub(super) fn move_grid_selection(
        &mut self,
        dir: crate::grid_power::GridMoveDir,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_idx = self.active_tab_idx;
        let (row_count, vis_col_count, cur_vis_r, cur_vis_c) = {
            use gpui_kit::component::table::TableDelegate as _;
            let del = self.tabs[tab_idx].table_state.read(cx).delegate();
            let res = del.current_result();
            let (dr, dc) = self.tabs[tab_idx].selected_cell.unwrap_or((0, 0));
            let vr = del.data_to_visual_row(dr).unwrap_or(0);
            let vc = (0..res.columns.len())
                .position(|i| del.visual_to_data_col(i + 1) == Some(dc))
                .unwrap_or(0);
            (
                res.rows.len(),
                del.columns_count(cx).saturating_sub(1),
                vr,
                vc,
            )
        };
        if row_count == 0 || vis_col_count == 0 {
            return;
        }
        let (next_vr, next_vc) = crate::grid_power::step_grid_cell(
            (cur_vis_r, cur_vis_c),
            dir,
            row_count,
            vis_col_count,
        );
        let (next_dr, next_dc) = {
            let del = self.tabs[tab_idx].table_state.read(cx).delegate();
            let dr = del.visual_to_data_row(next_vr).unwrap_or(next_vr);
            let dc = del.visual_to_data_col(next_vc + 1).unwrap_or(next_vc);
            (dr, dc)
        };
        self.tabs[tab_idx].selected_cell = Some((next_dr, next_dc));
        self.tabs[tab_idx].table_state.update(cx, |t, cx| {
            t.delegate_mut().select_single_cell(next_vr, next_dc);
            t.scroll_to_row(next_vr, cx);
            t.scroll_to_col(next_vc + 1, cx);
            t.refresh(cx);
        });
        self.tabs[tab_idx]
            .table_state
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        cx.notify();
    }

    pub(super) fn set_selected_grid_cells_null(&mut self, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            self.status_notice =
                Some("Editing requires a writable Table Viewer tab with a Primary Key".to_string());
            cx.notify();
            return;
        }
        let tab_idx = self.active_tab_idx;
        let targets: Vec<(usize, usize)> = {
            let del = self.tabs[tab_idx].table_state.read(cx).delegate();
            let sel = del.selection();
            if !sel.is_empty() {
                sel.cells
                    .iter()
                    .filter_map(|&(vr, dc)| del.visual_to_data_row(vr).map(|dr| (dr, dc)))
                    .collect()
            } else if let Some(c) = self.tabs[tab_idx].selected_cell {
                vec![c]
            } else {
                Vec::new()
            }
        };
        if targets.is_empty() {
            return;
        }
        let prev_cs = self.tabs[tab_idx].changeset.clone();
        let mut staged = 0usize;
        for (dr, dc) in targets {
            let meta = self.tabs[tab_idx].active_result().and_then(|res| {
                let col = res.columns.get(dc)?;
                let orig = res.rows.get(dr)?.get(dc)?.clone();
                let pk = self.tabs[tab_idx].extract_pk_values(dr)?;
                Some((col.name.clone(), orig, pk))
            });
            if let Some((col_name, orig, pk)) = meta
                && let Some(cs) = self.tabs[tab_idx].changeset.as_mut()
            {
                cs.set_cell_edit(CellEdit {
                    row_ix: dr,
                    col_ix: dc,
                    column: col_name,
                    old_value: orig,
                    new_value: CellValue::Null,
                    pk_values: pk,
                });
                staged += 1;
            }
        }
        if staged > 0
            && let Some(snap) = prev_cs
        {
            self.tabs[tab_idx].grid_undo.push(snap);
        }
        self.tabs[tab_idx].sync_overlays_to_table(cx);
        self.status_notice = Some(format!("Set {staged} cell(s) to NULL (staged)"));
        cx.notify();
    }

    pub(super) fn paste_clipboard_into_grid(&mut self, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            self.status_notice =
                Some("Paste requires a writable Table Viewer tab with a Primary Key".to_string());
            cx.notify();
            return;
        }
        let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let matrix = crate::grid_power::parse_clipboard_grid_paste(&clip);
        if matrix.is_empty() {
            return;
        }
        let tab_idx = self.active_tab_idx;
        let Some((anchor_dr, anchor_dc)) = self.tabs[tab_idx].selected_cell else {
            self.status_notice = Some("Select a cell before pasting into grid".into());
            cx.notify();
            return;
        };
        let prev_cs = self.tabs[tab_idx].changeset.clone();
        let (anchor_vr, anchor_vc, sel_cells) = {
            use gpui_kit::component::table::TableDelegate as _;
            let del = self.tabs[tab_idx].table_state.read(cx).delegate();
            let vr = del.data_to_visual_row(anchor_dr).unwrap_or(0);
            let col_count = del.columns_count(cx).saturating_sub(1);
            let vc = (0..col_count)
                .position(|i| del.visual_to_data_col(i + 1) == Some(anchor_dc))
                .unwrap_or(0);
            let sel: Vec<(usize, usize)> = if del.selection().cell_count() > 1 {
                del.selection()
                    .cells
                    .iter()
                    .filter_map(|&(r, c)| del.visual_to_data_row(r).map(|dr| (dr, c)))
                    .collect()
            } else {
                Vec::new()
            };
            (vr, vc, sel)
        };

        let mut pairs: Vec<(usize, usize, String)> = Vec::new();
        if matrix.len() == 1 && matrix[0].len() == 1 && !sel_cells.is_empty() {
            let val = matrix[0][0].clone();
            for (dr, dc) in sel_cells {
                pairs.push((dr, dc, val.clone()));
            }
        } else {
            let del = self.tabs[tab_idx].table_state.read(cx).delegate();
            for (rv, row_vals) in matrix.iter().enumerate() {
                let Some(dr) = del.visual_to_data_row(anchor_vr + rv) else {
                    continue;
                };
                for (cv, raw) in row_vals.iter().enumerate() {
                    let Some(dc) = del.visual_to_data_col(anchor_vc + cv + 1) else {
                        continue;
                    };
                    pairs.push((dr, dc, raw.clone()));
                }
            }
        }

        let total = pairs.len();
        let mut staged = 0usize;
        let mut first_err: Option<String> = None;
        for (dr, dc, raw) in pairs {
            let meta = self.tabs[tab_idx].active_result().and_then(|res| {
                let col_meta = res.columns.get(dc)?;
                let orig = res.rows.get(dr)?.get(dc)?.clone();
                let pk = self.tabs[tab_idx].extract_pk_values(dr)?;
                let (dtype, nullable) = self.tabs[tab_idx]
                    .table_info
                    .as_ref()
                    .and_then(|t| {
                        t.columns
                            .iter()
                            .find(|c| c.name.eq_ignore_ascii_case(&col_meta.name))
                    })
                    .map(|c| (c.data_type.clone(), c.nullable))
                    .unwrap_or_else(|| (col_meta.type_name.clone(), true));
                Some((col_meta.name.clone(), orig, pk, dtype, nullable))
            });
            let Some((col_name, orig, pk, dtype, nullable)) = meta else {
                continue;
            };
            match validate_and_parse_cell_input(&raw, &dtype, nullable, &col_name, &orig) {
                Ok(new_val) => {
                    if let Some(cs) = self.tabs[tab_idx].changeset.as_mut() {
                        cs.set_cell_edit(CellEdit {
                            row_ix: dr,
                            col_ix: dc,
                            column: col_name,
                            old_value: orig,
                            new_value: new_val,
                            pk_values: pk,
                        });
                        staged += 1;
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        if staged > 0
            && let Some(snap) = prev_cs
        {
            self.tabs[tab_idx].grid_undo.push(snap);
        }
        self.tabs[tab_idx].sync_overlays_to_table(cx);
        self.status_notice = Some(match first_err {
            Some(err) => format!("Pasted {staged}/{total} cell(s) ({err})"),
            None => format!("Pasted {staged}/{total} cell(s) into pending changes"),
        });
        cx.notify();
    }

    pub(super) fn add_inline_staged_row(&mut self, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            return;
        }
        let tab_idx = self.active_tab_idx;
        let Some(info) = self.tabs[tab_idx].table_info.clone() else {
            return;
        };
        let vals: Vec<(String, CellValue)> = info
            .columns
            .iter()
            .filter(|c| {
                !(c.is_primary_key
                    && (c.data_type.to_ascii_lowercase().contains("serial")
                        || c.data_type.to_ascii_lowercase().contains("identity")))
            })
            .map(|c| {
                let v = if c.nullable {
                    CellValue::Null
                } else {
                    match classify_column_type(&c.data_type) {
                        ColumnInputKind::Boolean => CellValue::Bool(false),
                        ColumnInputKind::Integer { .. } => CellValue::Int(0),
                        ColumnInputKind::Float => CellValue::Float(0.0),
                        _ => CellValue::Text(Arc::from("")),
                    }
                };
                (c.name.clone(), v)
            })
            .collect();
        if let Some(snap) = self.tabs[tab_idx].changeset.clone() {
            self.tabs[tab_idx].grid_undo.push(snap);
        }
        if let Some(cs) = self.tabs[tab_idx].changeset.as_mut() {
            cs.add_insert_row(vals);
        }
        self.tabs[tab_idx].sync_overlays_to_table(cx);
        self.status_notice = Some("Added staged row at bottom of grid (green + row)".to_string());
        cx.notify();
    }

    pub(super) fn clone_selected_grid_row(&mut self, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            return;
        }
        let tab_idx = self.active_tab_idx;
        let Some((data_row, _)) = self.tabs[tab_idx].selected_cell else {
            return;
        };
        let Some(info) = self.tabs[tab_idx].table_info.clone() else {
            return;
        };
        let cloned = self.tabs[tab_idx].active_result().and_then(|res| {
            let row = res.rows.get(data_row)?;
            let names: Vec<String> = res.columns.iter().map(|c| c.name.clone()).collect();
            Some(crate::grid_power::clone_row_values(&info, row, &names))
        });
        let Some(vals) = cloned else {
            return;
        };
        if let Some(snap) = self.tabs[tab_idx].changeset.clone() {
            self.tabs[tab_idx].grid_undo.push(snap);
        }
        if let Some(cs) = self.tabs[tab_idx].changeset.as_mut() {
            cs.add_insert_row(vals);
        }
        self.tabs[tab_idx].sync_overlays_to_table(cx);
        self.status_notice = Some("Cloned row into pending inserts".to_string());
        cx.notify();
    }

    pub(super) fn undo_grid_edit(&mut self, cx: &mut Context<Self>) {
        let tab_idx = self.active_tab_idx;
        let Some(cur) = self.tabs[tab_idx].changeset.clone() else {
            return;
        };
        if let Some(prev) = self.tabs[tab_idx].grid_undo.undo(cur) {
            self.tabs[tab_idx].changeset = Some(prev);
            self.tabs[tab_idx].sync_overlays_to_table(cx);
            self.status_notice = Some("Undid last grid edit".to_string());
            cx.notify();
        }
    }

    pub(super) fn redo_grid_edit(&mut self, cx: &mut Context<Self>) {
        let tab_idx = self.active_tab_idx;
        let Some(cur) = self.tabs[tab_idx].changeset.clone() else {
            return;
        };
        if let Some(next) = self.tabs[tab_idx].grid_undo.redo(cur) {
            self.tabs[tab_idx].changeset = Some(next);
            self.tabs[tab_idx].sync_overlays_to_table(cx);
            self.status_notice = Some("Redid grid edit".to_string());
            cx.notify();
        }
    }

    pub(super) fn upload_blob_to_selected_cell(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_active_tab_editable() {
            return;
        }
        let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose file to store in BLOB cell".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let bytes_res = std::fs::read(&path);
            let _ = this.update_in(cx, |ws, window, cx| match bytes_res {
                Ok(bytes) => {
                    let len = bytes.len();
                    ws.stage_direct_typed_cell_value(
                        CellValue::Bytes(Arc::from(bytes)),
                        window,
                        cx,
                    );
                    ws.status_notice = Some(format!(
                        "Staged {len} bytes from {} into BLOB cell",
                        path.display()
                    ));
                    cx.notify();
                }
                Err(e) => {
                    ws.status_notice = Some(format!("BLOB upload failed: {e}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn download_selected_blob(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((r, c)) = self.active_tab().selected_cell else {
            return;
        };
        let bytes = self
            .active_tab()
            .table_state
            .read(cx)
            .delegate()
            .display_value(r, c)
            .map(|cv| match cv {
                CellValue::Bytes(b) => b.to_vec(),
                other => other.display_text().into_bytes(),
            });
        let Some(bytes) = bytes else {
            return;
        };
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some("cell_blob.bin"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let res = std::fs::write(&path, &bytes);
            let _ = this.update(cx, |ws, cx| {
                ws.status_notice = Some(match res {
                    Ok(()) => format!("Saved {} bytes to {}", bytes.len(), path.display()),
                    Err(e) => format!("BLOB download failed: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_grid_cell_context_menu(
        &self,
        data_row: usize,
        data_col: usize,
        visual_row: usize,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.active_tab();
        let editable = self.is_active_tab_editable();
        let engine = self.active_engine();
        let col_name = tab
            .active_result()
            .and_then(|r| r.columns.get(data_col))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let cell_val = tab
            .table_state
            .read(cx)
            .delegate()
            .display_value(data_row, data_col)
            .cloned()
            .unwrap_or(CellValue::Null);
        let is_dirty = tab
            .changeset
            .as_ref()
            .is_some_and(|cs| cs.cell_edits.contains_key(&(data_row, data_col)));
        let is_deleted = tab
            .changeset
            .as_ref()
            .is_some_and(|cs| cs.deleted_rows.contains_key(&data_row));
        let fk_target = tab
            .table_info
            .as_ref()
            .and_then(|t| t.foreign_key_for_column(&col_name).cloned());
        let incoming_fk = tab.table_info.as_ref().and_then(|t| {
            find_referencing_foreign_keys(&self.schemas, &t.schema, &t.name, &col_name)
                .into_iter()
                .next()
        });

        let mut menu = popover_card("grid-cell-ctx-card", pos, px(240.), px(340.), viewport, cx)
            .child(
                popover_item(
                    "gctx-copy-val",
                    Some(UiIcon::Copy),
                    "Copy Value",
                    Some(SharedString::from("⌘C")),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.copy_selection_formatted(cx);
                })),
            )
            .child({
                let col_n = col_name.clone();
                popover_item(
                    "gctx-copy-in",
                    None,
                    "Copy Column as IN(...)",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    let res = ws
                        .active_tab()
                        .table_state
                        .read(cx)
                        .delegate()
                        .current_result();
                    let in_sql = crate::grid_power::format_in_list(
                        res,
                        &[data_row],
                        data_col,
                        ws.active_engine(),
                    );
                    cx.write_to_clipboard(ClipboardItem::new_string(in_sql));
                    ws.status_notice = Some(format!("Copied {col_n} IN(...)"));
                    cx.notify();
                }))
            })
            .child(
                popover_item(
                    "gctx-edit-cell",
                    Some(UiIcon::Edit),
                    "Edit Cell",
                    Some(SharedString::from("Enter / F2")),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.open_inline_cell_editor(window, cx);
                })),
            )
            .child(
                popover_item(
                    "gctx-open-insp",
                    None,
                    "Open in Value Inspector",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.open_inspector_focused(window, cx);
                })),
            );

        if editable {
            menu =
                menu.child(popover_divider(cx))
                    .child(
                        popover_item(
                            "gctx-set-null",
                            None,
                            "Set NULL",
                            Some(SharedString::from("Del")),
                            false,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.set_selected_grid_cells_null(cx);
                        })),
                    )
                    .when(is_dirty, |m| {
                        m.child(
                            popover_item("gctx-revert", None, "Revert Cell", None, false, cx)
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.active_popover = None;
                                    if let Some(cs) = ws.active_tab_mut().changeset.as_mut() {
                                        cs.revert_cell(data_row, data_col);
                                    }
                                    ws.active_tab().sync_overlays_to_table(cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        popover_item(
                            "gctx-clone-row",
                            None,
                            "Clone Row",
                            Some(SharedString::from("⌘D")),
                            false,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.clone_selected_grid_row(cx);
                        })),
                    )
                    .child(
                        popover_item(
                            "gctx-del-row",
                            Some(UiIcon::Trash),
                            if is_deleted {
                                "Undo Delete Row"
                            } else {
                                "Delete Row"
                            },
                            None,
                            !is_deleted,
                            cx,
                        )
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            if let Some(pk) = ws.active_tab().extract_pk_values(data_row)
                                && let Some(cs) = ws.active_tab_mut().changeset.as_mut()
                            {
                                cs.toggle_delete_row(data_row, pk);
                            }
                            ws.active_tab().sync_overlays_to_table(cx);
                            cx.notify();
                        })),
                    );
        }

        if !col_name.is_empty() {
            let eq_clause = crate::grid_power::build_filter_clause_for_cell(
                &col_name, &cell_val, false, engine,
            );
            let ne_clause =
                crate::grid_power::build_filter_clause_for_cell(&col_name, &cell_val, true, engine);
            let tbl_opt = tab.table_info.clone();
            menu = menu
                .child(popover_divider(cx))
                .child({
                    let clause = eq_clause.clone();
                    let t_opt = tbl_opt.clone();
                    popover_item(
                        "gctx-filter-eq",
                        None,
                        format!("Filter: {eq_clause}"),
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        if ws.active_tab().kind == TabKind::TableViewer {
                            ws.active_tab().filter_where_input.update(cx, |inp, cx| {
                                inp.set_value(clause.clone(), window, cx);
                            });
                            ws.apply_table_filters(true, window, cx);
                        } else if let Some(ref tbl) = t_opt {
                            ws.preview_table_with_filter(tbl, Some(clause.clone()), window, cx);
                        }
                    }))
                })
                .child({
                    let clause = ne_clause.clone();
                    let t_opt = tbl_opt;
                    popover_item(
                        "gctx-filter-ne",
                        None,
                        format!("Exclude: {ne_clause}"),
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        if ws.active_tab().kind == TabKind::TableViewer {
                            ws.active_tab().filter_where_input.update(cx, |inp, cx| {
                                inp.set_value(clause.clone(), window, cx);
                            });
                            ws.apply_table_filters(true, window, cx);
                        } else if let Some(ref tbl) = t_opt {
                            ws.preview_table_with_filter(tbl, Some(clause.clone()), window, cx);
                        }
                    }))
                });
        }

        if let Some(fk) = fk_target {
            menu = menu.child(popover_divider(cx)).child(
                popover_item(
                    "gctx-jump-fk",
                    None,
                    format!("Jump to FK → {}.{}", fk.target_table, fk.target_column),
                    Some(SharedString::from("⌘↓")),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.jump_to_selected_foreign_key(window, cx);
                })),
            );
        }
        if let Some(inc) = incoming_fk {
            let src_schema = inc.source_schema.clone();
            let src_tbl_name = inc.source_table.clone();
            let src_col = inc.source_column.clone();
            let filter_val = cell_val.clone();
            let label = format!("Show Referencing → {src_tbl_name}.{src_col}");
            menu = menu.child(
                popover_item("gctx-rev-fk", None, label, None, false, cx).on_click(cx.listener(
                    move |ws, _, window, cx| {
                        ws.active_popover = None;
                        let Some(src_tbl) =
                            find_table_in_schemas(&ws.schemas, &src_schema, &src_tbl_name).cloned()
                        else {
                            return;
                        };
                        let clause = crate::grid_power::build_filter_clause_for_cell(
                            &src_col,
                            &filter_val,
                            false,
                            ws.active_engine(),
                        );
                        ws.preview_table_with_filter(&src_tbl, Some(clause), window, cx);
                    },
                )),
            );
        }
        let _ = visual_row;

        div()
            .id("grid-cell-ctx-backdrop")
            .absolute()
            .inset_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_insert_row_template, build_unlimited_export_sql, calendar_next_month,
        calendar_prev_month, format_inspector_cell, parse_date_picker_seed, parse_insert_row_json,
    };
    use crate::tabs::TabKind;
    use opengrip_core::{CellValue, ColumnInfo, EngineKind, TableInfo, TableKind};
    use std::prelude::v1::test;
    use std::sync::Arc;

    #[test]
    fn parse_date_picker_seed_handles_iso_rfc3339_bounds_and_invalid() {
        assert_eq!(
            parse_date_picker_seed("2025-07-19"),
            (Some((2025, 7)), None)
        );
        assert_eq!(
            parse_date_picker_seed("2025-07-19 14:35:09"),
            (Some((2025, 7)), Some("14:35:09".to_string()))
        );
        assert_eq!(
            parse_date_picker_seed("2025-07-19T08:15:42.123456Z"),
            (Some((2025, 7)), Some("08:15:42".to_string()))
        );
        assert_eq!(
            parse_date_picker_seed("2025-07-19T08:15+02:00"),
            (Some((2025, 7)), Some("08:15:00".to_string()))
        );
        // Bounds: 1900..=2200 and 1..=12
        assert_eq!(
            parse_date_picker_seed("1900-01-01"),
            (Some((1900, 1)), None)
        );
        assert_eq!(
            parse_date_picker_seed("2200-12-31"),
            (Some((2200, 12)), None)
        );
        assert_eq!(parse_date_picker_seed("1899-12-31"), (None, None));
        assert_eq!(parse_date_picker_seed("2201-01-01"), (None, None));
        assert_eq!(parse_date_picker_seed("2025-00-10"), (None, None));
        assert_eq!(parse_date_picker_seed("2025-13-10"), (None, None));
        assert_eq!(parse_date_picker_seed("not-a-date"), (None, None));
    }

    #[test]
    fn calendar_month_rollover_wraps_years_cleanly() {
        assert_eq!(calendar_prev_month(2026, 1), (2025, 12));
        assert_eq!(calendar_prev_month(2026, 5), (2026, 4));
        assert_eq!(calendar_next_month(2026, 12), (2027, 1));
        assert_eq!(calendar_next_month(2026, 5), (2026, 6));
    }

    #[test]
    fn build_insert_row_template_skips_int_pk_and_types_defaults() {
        let info = TableInfo {
            schema: "public".into(),
            name: "items".into(),
            kind: TableKind::Table,
            columns: vec![
                ColumnInfo {
                    name: "id".into(),
                    data_type: "BIGINT".into(),
                    nullable: false,
                    is_primary_key: true,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "count".into(),
                    data_type: "INTEGER".into(),
                    nullable: false,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "active".into(),
                    data_type: "BOOLEAN".into(),
                    nullable: false,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "title".into(),
                    data_type: "TEXT".into(),
                    nullable: false,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "notes".into(),
                    data_type: "TEXT".into(),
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
        let tpl = build_insert_row_template(&info);
        let parsed: serde_json::Value = serde_json::from_str(&tpl).expect("valid json");
        let obj = parsed.as_object().unwrap();
        assert!(!obj.contains_key("id"), "auto-inc INT PK should be omitted");
        assert_eq!(obj["count"], serde_json::json!(0));
        assert_eq!(obj["active"], serde_json::json!(true));
        assert_eq!(obj["title"], serde_json::json!(""));
        assert_eq!(obj["notes"], serde_json::Value::Null);
    }

    #[test]
    fn parse_insert_row_json_maps_all_types_and_rejects_non_objects() {
        let raw = r#"{"a": null, "b": true, "c": 42, "d": 3.5, "e": "hi", "f": {"k": 1}}"#;
        let parsed = parse_insert_row_json(raw).expect("valid object");
        let map: std::collections::HashMap<String, CellValue> = parsed.into_iter().collect();
        assert_eq!(map["a"], CellValue::Null);
        assert_eq!(map["b"], CellValue::Bool(true));
        assert_eq!(map["c"], CellValue::Int(42));
        assert_eq!(map["d"], CellValue::Float(3.5));
        assert_eq!(map["e"], CellValue::Text(Arc::from("hi")));
        assert_eq!(map["f"], CellValue::Json(Arc::from("{\"k\":1}")));

        assert!(parse_insert_row_json("[1, 2, 3]").is_err());
        assert!(parse_insert_row_json("{broken").is_err());
    }

    #[test]
    fn format_inspector_cell_formats_null_json_bytes_and_text() {
        assert_eq!(format_inspector_cell(&CellValue::Null), "NULL");
        assert_eq!(format_inspector_cell(&CellValue::Int(99)), "99");

        let pretty = format_inspector_cell(&CellValue::Json(Arc::from(r#"{"a":1}"#)));
        assert!(pretty.contains('\n') && pretty.contains("\"a\": 1"));

        let bad_json = format_inspector_cell(&CellValue::Json(Arc::from("{raw")));
        assert_eq!(bad_json, "{raw");

        let bytes =
            format_inspector_cell(&CellValue::Bytes(Arc::from((0u8..18).collect::<Vec<u8>>())));
        assert!(bytes.starts_with("-- 18 bytes (hex)\n0000: 00 01"));
        assert!(bytes.contains("\n0010: 10 11"));
    }

    #[test]
    fn build_unlimited_export_sql_handles_table_viewer_filters_and_console_source() {
        let tbl = TableInfo {
            schema: "public".into(),
            name: "orders".into(),
            kind: TableKind::Table,
            columns: vec![],
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };
        let full = build_unlimited_export_sql(
            TabKind::TableViewer,
            Some(&tbl),
            EngineKind::Postgres,
            " total > 10 ",
            " id DESC ",
            Some("SELECT 1"),
        );
        assert_eq!(
            full.as_deref(),
            Some("SELECT * FROM \"public\".\"orders\" WHERE total > 10 ORDER BY id DESC")
        );

        let console = build_unlimited_export_sql(
            TabKind::Console,
            None,
            EngineKind::Sqlite,
            "",
            "",
            Some("  SELECT * FROM users  "),
        );
        assert_eq!(console.as_deref(), Some("SELECT * FROM users"));

        assert_eq!(
            build_unlimited_export_sql(
                TabKind::Console,
                None,
                EngineKind::Sqlite,
                "",
                "",
                Some("   ")
            ),
            None
        );
    }
}

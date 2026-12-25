use super::*;

pub(super) const MAX_AUDIT_LOG_ENTRIES: usize = 2000;

pub(super) fn push_audit_entry(audit_log: &mut Vec<SqlAuditEntry>, entry: SqlAuditEntry) {
    audit_log.insert(0, entry);
    if audit_log.len() > MAX_AUDIT_LOG_ENTRIES {
        audit_log.truncate(MAX_AUDIT_LOG_ENTRIES);
    }
}

pub(super) fn parse_terminal_log_tag(msg: &str) -> (Option<&str>, &str) {
    if msg.starts_with('[')
        && let Some(close) = msg.find(']')
    {
        return (Some(&msg[..=close]), msg[close + 1..].trim_start());
    }
    (None, msg)
}

pub(super) fn format_audit_transcript(chronological: &[&SqlAuditEntry]) -> String {
    chronological
        .iter()
        .map(|e| {
            if e.category == SqlAuditCategory::ServerLog {
                format!("{}  {}", e.timestamp, e.sql)
            } else {
                let single_line = e.sql.lines().map(str::trim).collect::<Vec<_>>().join(" ");
                let suffix = if let Some(ref err) = e.error {
                    format!(" -- ERROR: {err}")
                } else if let Some(rc) = e.row_count {
                    format!(" -- {rc} rows in {} ms", e.elapsed_ms)
                } else {
                    format!(" -- OK in {} ms", e.elapsed_ms)
                };
                format!(
                    "{}  {}> {single_line}{suffix}",
                    e.timestamp, e.connection_name
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn identifier_at_offset(sql: &str, cursor: usize) -> String {
    let bytes = sql.as_bytes();
    let mut c = cursor.min(sql.len());
    while c > 0 && !sql.is_char_boundary(c) {
        c -= 1;
    }
    let mut s = c;
    while s > 0 && (bytes[s - 1].is_ascii_alphanumeric() || bytes[s - 1] == b'_') {
        s -= 1;
    }
    let mut e = c;
    while e < bytes.len() && (bytes[e].is_ascii_alphanumeric() || bytes[e] == b'_') {
        e += 1;
    }
    sql[s..e].trim().to_string()
}

pub(super) fn duplicate_tab_title(title: &str) -> String {
    if let Some(stem) = title.strip_suffix(".sql") {
        format!("{stem}-copy.sql")
    } else {
        format!("{title} (Copy)")
    }
}

pub(super) fn apply_statement_replacement(
    full_sql: &str,
    range: std::ops::Range<usize>,
    replacement: &str,
    cursor: usize,
) -> (String, gpui_kit::component::input::Position) {
    let mut updated = String::with_capacity(full_sql.len() + replacement.len());
    updated.push_str(&full_sql[..range.start]);
    updated.push_str(replacement);
    updated.push_str(&full_sql[range.end..]);
    let new_cursor_offset = if cursor < range.start {
        cursor
    } else if cursor <= range.end {
        range.start + (cursor - range.start).min(replacement.len())
    } else {
        range.start + replacement.len() + (cursor - range.end)
    };
    let mut clamped = new_cursor_offset.min(updated.len());
    while clamped > 0 && !updated.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (idx, ch) in updated[..clamped].char_indices() {
        if ch == '\n' {
            line += 1;
            line_start = idx + 1;
        }
    }
    let character = updated[line_start..clamped].encode_utf16().count() as u32;
    (
        updated,
        gpui_kit::component::input::Position::new(line, character),
    )
}

pub(super) fn offset_to_editor_position(
    sql: &str,
    offset: usize,
) -> gpui_kit::component::input::Position {
    let mut clamped = offset.min(sql.len());
    while clamped > 0 && !sql.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (idx, ch) in sql[..clamped].char_indices() {
        if ch == '\n' {
            line += 1;
            line_start = idx + 1;
        }
    }
    let character = sql[line_start..clamped].encode_utf16().count() as u32;
    gpui_kit::component::input::Position::new(line, character)
}

pub(super) fn word_range_at_offset(sql: &str, cursor: usize) -> Option<std::ops::Range<usize>> {
    let bytes = sql.as_bytes();
    let mut c = cursor.min(sql.len());
    while c > 0 && !sql.is_char_boundary(c) {
        c -= 1;
    }
    let mut s = c;
    while s > 0 && (bytes[s - 1].is_ascii_alphanumeric() || bytes[s - 1] == b'_') {
        s -= 1;
    }
    let mut e = c;
    while e < bytes.len() && (bytes[e].is_ascii_alphanumeric() || bytes[e] == b'_') {
        e += 1;
    }
    if s < e { Some(s..e) } else { None }
}

/// Find the next occurrence of `needle` after the last range in `existing`,
/// wrapping around to offset 0 and skipping any range already present in `existing`.
pub(super) fn find_next_occurrence(
    text: &str,
    needle: &str,
    existing: &[std::ops::Range<usize>],
) -> Option<std::ops::Range<usize>> {
    if needle.is_empty() || text.is_empty() {
        return None;
    }
    let mut search_from = existing.last().map(|r| r.end).unwrap_or(0).min(text.len());
    while search_from < text.len() && !text.is_char_boundary(search_from) {
        search_from += 1;
    }

    let is_taken = |cand: &std::ops::Range<usize>| {
        existing
            .iter()
            .any(|r| r.start < cand.end && cand.start < r.end)
    };

    // Pass 1: search forward from `search_from` to end
    let mut pos = search_from;
    while pos <= text.len() {
        let Some(rel) = text[pos..].find(needle) else {
            break;
        };
        let start = pos + rel;
        let end = start + needle.len();
        let cand = start..end;
        if !is_taken(&cand) {
            return Some(cand);
        }
        pos = end;
    }

    // Pass 2: wrap around from start of buffer up to `search_from`
    pos = 0;
    while pos < search_from {
        let Some(rel) = text[pos..search_from].find(needle) else {
            break;
        };
        let start = pos + rel;
        let end = start + needle.len();
        let cand = start..end;
        if !is_taken(&cand) {
            return Some(cand);
        }
        pos = end;
    }

    None
}

/// Find the byte offset of the matching bracket (`()`, `[]`, `{}`) or SQL quote
/// (`'...'`, `"..."`) for the delimiter at or immediately before `cursor`.
/// Ignores brackets inside SQL string literals and `--` / `/* ... */` comments.
pub(super) fn find_matching_delimiter(sql: &str, cursor: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let clamped = cursor.min(bytes.len());
    let is_delim = |b: u8| matches!(b, b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'\'' | b'"');
    let target_idx = if clamped < bytes.len() && is_delim(bytes[clamped]) {
        clamped
    } else if clamped > 0 && is_delim(bytes[clamped - 1]) {
        clamped - 1
    } else {
        return None;
    };

    // Scan SQL once to pair all quotes and non-comment/non-string brackets accurately.
    let mut bracket_stack: Vec<(u8, usize)> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        // Line comment `-- ...`
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment `/* ... */`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        // Single or double quoted SQL literal/identifier (with doubled-quote escape)
        if b == b'\'' || b == b'"' {
            let quote = b;
            let open_idx = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == quote {
                    if i + 1 < bytes.len() && bytes[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    pairs.push((open_idx, i));
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        match b {
            b'(' | b'[' | b'{' => bracket_stack.push((b, i)),
            b')' | b']' | b'}' => {
                let expected = match b {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                if let Some(pos) = bracket_stack.iter().rposition(|&(op, _)| op == expected) {
                    let (_, open_idx) = bracket_stack.remove(pos);
                    pairs.push((open_idx, i));
                }
            }
            _ => {}
        }
        i += 1;
    }

    for (open, close) in pairs {
        if target_idx == open {
            return Some(close);
        }
        if target_idx == close {
            return Some(open);
        }
    }
    None
}

pub(super) fn is_valid_sql_identifier(s: &str) -> bool {
    let trimmed = s.trim();
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Apply `rename_sql_identifier` to either the statement containing `cursor` or
/// the entire console buffer, returning `(updated_full_sql, preview_sql, new_cursor_pos)`.
pub(super) fn apply_rename_symbol_to_sql(
    full_sql: &str,
    cursor: usize,
    old_ident: &str,
    new_ident: &str,
    scope_all: bool,
    engine: EngineKind,
) -> Option<(String, String, gpui_kit::component::input::Position)> {
    let new_trimmed = new_ident.trim();
    if old_ident.is_empty() || !is_valid_sql_identifier(new_trimmed) || old_ident == new_trimmed {
        return None;
    }
    let range = if scope_all {
        0..full_sql.len()
    } else {
        statement_range_at_offset_for(full_sql, cursor, engine)?
    };
    let slice = &full_sql[range.clone()];
    let renamed = rename_sql_identifier(slice, old_ident, new_trimmed);
    if renamed == slice {
        return None;
    }
    let (updated, target_pos) = apply_statement_replacement(full_sql, range, &renamed, cursor);
    Some((updated, renamed, target_pos))
}

impl OpenGripWorkspace {
    pub(super) fn subscribe_tab_events(
        &mut self,
        tab_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs[tab_idx].set_grid_font_size(self.grid_font_size, cx);
        let tab_id = self.tabs[tab_idx].id;
        let table_state = self.tabs[tab_idx].table_state.clone();
        let editor_state = self.tabs[tab_idx].editor_state.clone();
        let where_input = self.tabs[tab_idx].filter_where_input.clone();
        let order_input = self.tabs[tab_idx].filter_order_input.clone();

        let editor_sub = cx.subscribe(&editor_state, move |ws, _, ev: &InputEvent, cx| match ev {
            InputEvent::Focus => {
                let next_focus = if ws.split_editor_tab_id == Some(tab_id) {
                    SplitPaneFocus::Secondary
                } else {
                    SplitPaneFocus::Primary
                };
                if ws.split_pane_focus != next_focus {
                    ws.split_pane_focus = next_focus;
                    cx.notify();
                }
                ws.sync_active_statement_highlights(tab_id, cx);
            }
            InputEvent::Change => {
                if ws.multi_cursor_tab_id == Some(tab_id) {
                    ws.multi_cursor_ranges.clear();
                    ws.multi_cursor_needle.clear();
                }
                ws.sync_active_statement_highlights(tab_id, cx);
                ws.handle_tab_editor_change(tab_id, cx);
            }
            _ => {}
        });
        let caret_obs = cx.observe(&editor_state, move |ws, _, cx| {
            ws.sync_active_statement_highlights(tab_id, cx);
        });
        self._subscriptions.push(caret_obs);
        let table_sub = cx.subscribe_in(
            &table_state,
            window,
            move |ws, _, ev: &TableEvent, window, cx| match *ev {
                TableEvent::SelectCell(row_ix, col_ix) => {
                    ws.on_cell_selected(tab_id, row_ix, col_ix, false, window, cx);
                }
                TableEvent::DoubleClickedCell(row_ix, col_ix) => {
                    ws.on_cell_selected(tab_id, row_ix, col_ix, true, window, cx);
                }
                TableEvent::RightClickedCell(row_ix, col_ix) => {
                    if col_ix == 0 {
                        return;
                    }
                    let pos = window.mouse_position();
                    let mapped = ws.tab_idx_by_id(tab_id).and_then(|ti| {
                        let del = ws.tabs[ti].table_state.read(cx).delegate();
                        let data_col = del.visual_to_data_col(col_ix)?;
                        let data_row = del.visual_to_data_row(row_ix)?;
                        Some((
                            data_row,
                            data_col,
                            del.selection().contains(row_ix, data_col),
                        ))
                    });
                    if let Some((data_row, data_col, already_sel)) = mapped {
                        if !already_sel {
                            ws.on_cell_selected(tab_id, row_ix, col_ix, false, window, cx);
                        }
                        ws.active_popover = Some(ActivePopover::GridCellContext {
                            data_row,
                            data_col,
                            visual_row: row_ix,
                            pos,
                        });
                        cx.notify();
                    }
                }
                _ => {}
            },
        );
        let where_sub = cx.subscribe_in(
            &where_input,
            window,
            move |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    ws.apply_table_filters(true, window, cx);
                }
            },
        );
        let order_sub = cx.subscribe_in(
            &order_input,
            window,
            move |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    ws.apply_table_filters(true, window, cx);
                }
            },
        );

        self._subscriptions.push(editor_sub);
        self._subscriptions.push(table_sub);
        self._subscriptions.push(where_sub);
        self._subscriptions.push(order_sub);
    }

    pub(super) fn handle_tab_editor_change(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        if let Some(idx) = self.tab_idx_by_id(tab_id)
            && self.tabs[idx].kind != TabKind::Scratch
        {
            self.tabs[idx].is_dirty = self.tabs[idx].file_path.is_some();
        }
        let seq = {
            let entry = self.editor_change_debounce_gen.entry(tab_id).or_insert(0);
            *entry = entry.wrapping_add(1);
            *entry
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = this.update(cx, |ws, cx| {
                if ws.editor_change_debounce_gen.get(&tab_id).copied() != Some(seq) {
                    return;
                }
                ws.flush_tab_editor_change(tab_id, cx);
            });
        })
        .detach();
    }

    pub(super) fn flush_tab_editor_change(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(idx) = self.tab_idx_by_id(tab_id) else {
            return;
        };
        if self.tabs[idx].kind == TabKind::Scratch {
            let content = self.tabs[idx].editor_state.read(cx).value().to_string();
            let auto_detect = self.tabs[idx].scratch_auto_detect;
            let current_lang = self.tabs[idx].scratch_language;
            if auto_detect {
                let detected = detect_scratch_language(&content);
                if detected != current_lang {
                    let sql_lsp = self.sql_lsp.clone();
                    let engine = self.active_engine();
                    self.tabs[idx].apply_scratch_language(detected, true, engine, sql_lsp, cx);
                    self.maybe_rename_default_scratch_file(idx, detected, cx);
                }
            }
            if let Some(path) = self.tabs[idx].file_path.clone() {
                let _ = write_script(&path, &content);
            }
            if self.tabs[idx].scratch_language == ScratchLanguage::Sql {
                self.refresh_tab_diagnostics(tab_id, cx);
            }
            cx.notify();
            return;
        }
        self.tabs[idx].is_dirty = self.tabs[idx].file_path.is_some();
        self.refresh_tab_diagnostics(tab_id, cx);
        self.persist_single_console(tab_id, cx);
        cx.notify();
    }

    fn maybe_rename_default_scratch_file(
        &mut self,
        idx: usize,
        new_lang: ScratchLanguage,
        _cx: &mut Context<Self>,
    ) {
        let Some(old_path) = self.tabs[idx].file_path.clone() else {
            return;
        };
        let is_default_name = old_path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| stem.starts_with("scratch_"));
        if !is_default_name || old_path.parent() != Some(self.scratches_dir.as_path()) {
            return;
        }
        if let Ok(new_path) = rename_scratch_extension(&old_path, new_lang.extension())
            && new_path != old_path
        {
            if let Some(name) = new_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
            {
                self.tabs[idx].title = name;
            }
            self.tabs[idx].file_path = Some(new_path);
            self.reload_scratches();
        }
    }

    pub(super) fn sync_active_statement_highlights(
        &mut self,
        tab_id: Uuid,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.tab_idx_by_id(tab_id) else {
            return;
        };
        let is_sql = self.tabs[idx].kind != TabKind::TableViewer
            && (self.tabs[idx].kind != TabKind::Scratch
                || self.tabs[idx].scratch_language == ScratchLanguage::Sql);
        if !is_sql {
            return;
        }
        let engine = resolve_tab_engine(
            self.tabs[idx].connection_id,
            &self.connections,
            self.active_engine(),
        );
        let (sql, cursor) = {
            let ed = self.tabs[idx].editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let ranges = self.tabs[idx].statement_ranges_cached(&sql, engine);
        let next_start_lines = crate::tabs::statement_start_lines(&sql, &ranges);
        let lines_changed = {
            let mut cur = self.tabs[idx].gutter_run_lines.borrow_mut();
            if *cur != next_start_lines {
                *cur = next_start_lines;
                true
            } else {
                false
            }
        };
        let ed = self.tabs[idx].editor_state.clone();
        if self.tabs[idx].active_stmt_range_decorations.is_none() {
            let r_coll = ed.update(cx, |state, cx| {
                state.create_range_decorations_collection(Vec::new(), cx)
            });
            self.tabs[idx].active_stmt_range_decorations = Some(r_coll);
        }
        if self.tabs[idx].active_stmt_gutter_decorations.is_none() {
            let g_coll = ed.update(cx, |state, cx| {
                state.create_gutter_decorations_collection(Vec::new(), cx)
            });
            self.tabs[idx].active_stmt_gutter_decorations = Some(g_coll);
        }
        let active_range = opengrip_sql::statement_range_at_offset_for(&sql, cursor, engine);
        let r_coll = self.tabs[idx].active_stmt_range_decorations.clone();
        let g_coll = self.tabs[idx].active_stmt_gutter_decorations.clone();
        let fill_color = cx.theme().primary.opacity(0.06);
        let bar_color = cx.theme().primary;
        // Always update decoration collections OUTSIDE `ed.update(cx, ...)` to prevent double-borrow.
        if let Some(rc) = r_coll {
            let expected: Vec<std::ops::Range<usize>> = active_range.clone().into_iter().collect();
            if rc.get_ranges(cx) != expected {
                if let Some(ref ar) = active_range {
                    rc.set(
                        vec![
                            gpui_kit::component::input::RangeDecoration::new(ar.clone())
                                .with_style(gpui_kit::component::input::RangeDecorationStyle::Fill)
                                .with_color(fill_color),
                        ],
                        cx,
                    );
                } else {
                    rc.clear(cx);
                }
            }
        }
        if let Some(gc) = g_coll {
            let expected: Vec<std::ops::Range<usize>> = active_range.clone().into_iter().collect();
            if gc.get_ranges(cx) != expected {
                if let Some(ref ar) = active_range {
                    gc.set(
                        vec![
                            gpui_kit::component::input::GutterDecoration::new(ar.clone())
                                .with_color(bar_color),
                        ],
                        cx,
                    );
                } else {
                    gc.clear(cx);
                }
            }
        }
        if lines_changed {
            ed.update(cx, |_, cx| cx.notify());
        }
    }

    pub(super) fn refresh_tab_diagnostics(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(idx) = self.tab_idx_by_id(tab_id) else {
            return;
        };
        if self.tabs[idx].kind == TabKind::Scratch
            && self.tabs[idx].scratch_language != ScratchLanguage::Sql
        {
            self.tabs[idx].editor_state.update(cx, |ed, _| {
                let empty_rope = gpui_kit::component::input::Rope::from("");
                if let Some(set) = ed.diagnostics_mut() {
                    set.reset(&empty_rope);
                }
            });
            return;
        }
        let engine = self
            .connection_by_id(self.tabs[idx].connection_id)
            .map(|c| c.config.engine())
            .unwrap_or(EngineKind::Sqlite);
        let schemas = self.schemas.clone();
        let active_schema = effective_tab_schema(
            self.tabs[idx].bound_schema.as_deref(),
            self.active_schema.as_deref(),
        )
        .map(str::to_string);
        if let Ok(mut g) = self.tabs[idx].tab_active_schema.write() {
            *g = active_schema.clone();
        }
        if let Ok(mut g) = self.tabs[idx].tab_engine.write() {
            *g = engine;
        }
        let sql = self.tabs[idx].editor_state.read(cx).value().to_string();
        let my_gen = self.tabs[idx].diag_generation.wrapping_add(1);
        self.tabs[idx].diag_generation = my_gen;
        let sql_for_bg = sql.clone();
        let bg_task = cx.background_executor().spawn(async move {
            let diags = opengrip_sql::diagnose_sql_in_schema(
                &sql_for_bg,
                engine,
                &schemas,
                active_schema.as_deref(),
            );
            let folds = crate::sql_lsp::compute_sql_fold_ranges(&sql_for_bg, engine);
            (diags, folds)
        });
        cx.spawn(async move |this, cx| {
            let (diags, folds) = bg_task.await;
            let _ = this.update(cx, |ws, cx| {
                let Some(idx) = ws.tab_idx_by_id(tab_id) else {
                    return;
                };
                if ws.tabs[idx].diag_generation != my_gen {
                    return;
                }
                ws.tabs[idx].editor_state.update(cx, |ed, cx| {
                    crate::sql_lsp::apply_editor_diagnostics(ed, &sql, diags);
                    ed.apply_highlighter_fold_candidates(folds, cx);
                });
            });
        })
        .detach();
    }

    pub(super) fn refresh_active_connection_tab_diagnostics(&mut self, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        let ids: Vec<Uuid> = self
            .tabs
            .iter()
            .filter(|t| {
                (t.kind == TabKind::Console && t.connection_id == conn_id)
                    || (t.kind == TabKind::Scratch && t.scratch_language == ScratchLanguage::Sql)
            })
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.refresh_tab_diagnostics(id, cx);
        }
    }

    pub(super) fn format_active_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fidx = self.focused_tab_idx();
        let (raw, prev_pos) = {
            let ed = self.tabs[fidx].editor_state.read(cx);
            (ed.value().to_string(), ed.cursor_position())
        };
        let tab_id = self.tabs[fidx].id;
        if self.tabs[fidx].kind == TabKind::Scratch {
            let lang = self.tabs[fidx].scratch_language;
            match format_scratch_content(&raw, lang) {
                Ok(formatted) => {
                    self.tabs[fidx].editor_state.update(cx, |ed, cx| {
                        ed.replace_all(formatted.clone(), window, cx);
                        ed.unfold_at(prev_pos, cx);
                        ed.set_cursor_position(prev_pos, window, cx);
                    });
                    if let Some(path) = self.active_tab().file_path.clone() {
                        let _ = write_script(&path, &formatted);
                    }
                    if lang == ScratchLanguage::Sql {
                        self.refresh_tab_diagnostics(tab_id, cx);
                    }
                    self.status_notice = Some(format!("Formatted {}", lang.label()));
                }
                Err(err) => {
                    self.status_notice = Some(format!("Format failed: {err}"));
                }
            }
            cx.notify();
            return;
        }
        let formatted = format_sql(&raw);
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.replace_all(formatted, window, cx);
            ed.unfold_at(prev_pos, cx);
            ed.set_cursor_position(prev_pos, window, cx);
        });
        self.refresh_tab_diagnostics(tab_id, cx);
        self.persist_single_console(tab_id, cx);
        self.status_notice = Some("Formatted SQL query".to_string());
        cx.notify();
    }

    pub(super) fn open_sql_in_new_tab(
        &mut self,
        title: impl Into<String>,
        sql: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.active_engine();
        let tab = QueryTab::new(
            title,
            TabKind::Console,
            self.active_connection_id,
            engine,
            sql,
            None,
            None,
            self.sql_lsp.clone(),
            window,
            cx,
        );
        let tab_id = tab.id;
        let conn_id = self.active_connection_id;
        self.tabs.push(tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab_idx = new_idx;
        self.active_tab_by_conn.insert(conn_id, tab_id);
        self.subscribe_tab_events(new_idx, window, cx);
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    fn tab_to_saved_console(
        tab: &QueryTab,
        conn_id: Uuid,
        position: usize,
        is_active: bool,
        cx: &App,
    ) -> SavedConsole {
        let is_table = tab.kind == TabKind::TableViewer;
        let filter_where = {
            let v = tab.filter_where_input.read(cx).value().trim().to_string();
            (!v.is_empty()).then_some(v)
        };
        let filter_order = {
            let v = tab.filter_order_input.read(cx).value().trim().to_string();
            (!v.is_empty()).then_some(v)
        };
        SavedConsole {
            id: tab.id,
            connection_id: conn_id,
            title: tab.title.clone(),
            sql: tab.editor_state.read(cx).value().to_string(),
            file_path: tab.file_path.clone(),
            position,
            is_active,
            tab_kind: if is_table { "table" } else { "console" }.to_string(),
            table_schema: tab.table_info.as_ref().map(|ti| ti.schema.clone()),
            table_name: tab.table_info.as_ref().map(|ti| ti.name.clone()),
            filter_where,
            filter_order,
            page_size: tab.page_size,
            pinned: tab.pinned,
            bound_schema: tab.bound_schema.clone(),
            cursor_offset: tab.editor_state.read(cx).cursor(),
        }
    }

    pub(super) fn persist_single_console(&self, tab_id: Uuid, cx: &App) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
            return;
        };
        if !matches!(tab.kind, TabKind::Console | TabKind::TableViewer) {
            return;
        }
        let conn_id = tab.connection_id;
        let position = self
            .tabs
            .iter()
            .filter(|t| {
                t.connection_id == conn_id
                    && matches!(t.kind, TabKind::Console | TabKind::TableViewer)
            })
            .position(|t| t.id == tab_id)
            .unwrap_or(0);
        let is_active = self.active_tab_by_conn.get(&conn_id) == Some(&tab_id);
        let saved = Self::tab_to_saved_console(tab, conn_id, position, is_active, cx);
        let _ = self.store.save_console(&saved);
    }

    pub(super) fn persist_consoles_for_connection(&self, conn_id: Uuid, cx: &App) {
        let active_id = self.active_tab_by_conn.get(&conn_id).copied();
        let consoles: Vec<SavedConsole> = self
            .tabs
            .iter()
            .filter(|t| {
                t.connection_id == conn_id
                    && matches!(t.kind, TabKind::Console | TabKind::TableViewer)
            })
            .enumerate()
            .map(|(position, tab)| {
                Self::tab_to_saved_console(tab, conn_id, position, active_id == Some(tab.id), cx)
            })
            .collect();
        let _ = self
            .store
            .replace_consoles_for_connection(conn_id, &consoles);
    }

    pub(super) fn persist_ui_session_state(&self) {
        let tool_win = match self.left_tool_window {
            LeftToolWindow::Database => "database",
            LeftToolWindow::Files => "files",
            LeftToolWindow::Snippets => "snippets",
        };
        let _ = self.store.set_setting(LEFT_TOOL_WINDOW_KEY, tool_win);
        let _ = self.store.set_setting(
            SHOW_AI_SIDEBAR_KEY,
            if self.show_ai_sidebar {
                "true"
            } else {
                "false"
            },
        );
        let open_scratches: Vec<String> = self
            .tabs
            .iter()
            .filter(|t| t.kind == TabKind::Scratch)
            .filter_map(|t| t.file_path.as_ref().map(|p| p.display().to_string()))
            .collect();
        if let Ok(json) = serde_json::to_string(&open_scratches) {
            let _ = self.store.set_setting(OPEN_SCRATCHES_KEY, &json);
        }
    }

    pub(crate) fn persist_all_consoles(&self, cx: &App) {
        for entry in &self.connections {
            self.persist_consoles_for_connection(entry.config.id, cx);
        }
        self.persist_active_connection_id();
        self.persist_ui_session_state();
    }

    pub(super) fn explain_active_query(&mut self, cx: &mut Context<Self>) {
        self.explain_active_query_with_mode(self.explain_analyze_mode, cx);
    }

    pub(super) fn explain_active_query_with_mode(&mut self, analyze: bool, cx: &mut Context<Self>) {
        let fidx = self.focused_tab_idx();
        let tab_id = self.tabs[fidx].id;
        let conn_id = self.tabs[fidx].connection_id;
        let tab_bound_schema = self.tabs[fidx].bound_schema.clone();
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let engine = entry.config.engine();
        let (selected, full_sql, cursor) = {
            let ed = self.tabs[fidx].editor_state.read(cx);
            (
                ed.selected_text().to_string(),
                ed.value().to_string(),
                ed.cursor(),
            )
        };
        let target_sql = if !selected.trim().is_empty() {
            selected.trim().to_string()
        } else {
            statement_at_offset_for(&full_sql, cursor, engine).to_string()
        };
        if target_sql.is_empty() {
            return;
        }

        let Some(driver) = entry.driver else {
            self.status_notice = Some("Connect to a database first to run EXPLAIN".to_string());
            cx.notify();
            return;
        };

        let use_analyze = analyze && supports_explain_analyze(engine);
        let is_mutating = use_analyze && is_explain_analyze_mutating(&target_sql, engine);
        if is_mutating && entry.config.read_only {
            self.status_notice = Some(
                "Blocked: EXPLAIN ANALYZE executes mutating SQL and is disabled on read-only connections."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let rollback_wrap = is_mutating && driver.supports_transactions() && !entry.in_transaction;
        if is_mutating && !rollback_wrap {
            self.status_notice = Some(
                "Blocked: EXPLAIN ANALYZE on mutating SQL requires an auto-rollback transaction (commit/rollback existing tx first)."
                    .to_string(),
            );
            cx.notify();
            return;
        }

        let explain_sql = if use_analyze {
            build_explain_analyze_sql(&target_sql, engine)
        } else {
            build_explain_sql(&target_sql, engine)
        };
        let conn_active_schema = entry.cached_active_schema.clone();
        let in_manual_tx = entry.in_transaction;
        let eff_schema = effective_tab_schema(
            tab_bound_schema.as_deref(),
            conn_active_schema
                .as_deref()
                .or(self.active_schema.as_deref()),
        )
        .map(str::to_string);

        self.active_tab_mut().is_running = true;
        self.active_tab_mut().last_error = None;
        self.bottom_tab = BottomTab::Output;
        self.status_notice = Some(if analyze && !use_analyze {
            format!(
                "{} only supports estimated EXPLAIN — running safe EXPLAIN...",
                engine.display_name()
            )
        } else if rollback_wrap {
            format!(
                "Running EXPLAIN ANALYZE ({}) in rolled-back tx...",
                engine.display_name()
            )
        } else if use_analyze {
            format!("Running EXPLAIN ANALYZE ({})...", engine.display_name())
        } else {
            format!("Profiling query plan ({})...", engine.display_name())
        });
        cx.notify();

        let max_rows = self.max_rows;
        let rx = runtime::spawn_db(async move {
            if !in_manual_tx && let Some(ref s) = eff_schema {
                let _ = driver.set_active_schema(s).await;
            }
            if rollback_wrap {
                driver.begin_transaction().await?;
                let res = driver.execute_query(&explain_sql, max_rows).await;
                let _ = driver.rollback_transaction().await;
                res
            } else {
                driver.execute_query(&explain_sql, max_rows).await
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                    ws.tabs[idx].is_running = false;
                    match outcome {
                        Ok(res) => {
                            let plan = parse_explain_result_with_mode(
                                &target_sql,
                                engine,
                                &res,
                                use_analyze,
                            );
                            let nodes = plan.node_count();
                            let bnecks = plan.bottleneck_count();
                            let table_hint = ws
                                .resolve_table_for_select(&target_sql, engine)
                                .map(|t| t.name);
                            let prefix = if use_analyze {
                                "Explain Analyze"
                            } else {
                                "Explain"
                            };
                            let label = match table_hint {
                                Some(t) => format!("{prefix} · {t}"),
                                None => prefix.to_string(),
                            };
                            ws.tabs[idx].push_replacing_unpinned(vec![
                                StatementResult::new_explain(label, target_sql, plan),
                            ]);
                            ws.bottom_tab = BottomTab::Output;
                            ws.status_notice = Some(if rollback_wrap {
                                format!(
                                    "Ran EXPLAIN ANALYZE inside a rolled-back transaction — {nodes} node(s), {bnecks} bottleneck(s)"
                                )
                            } else {
                                format!(
                                    "{prefix} complete — {nodes} plan node(s), {bnecks} bottleneck(s)"
                                )
                            });
                        }
                        Err(err) => {
                            ws.tabs[idx].last_error = Some(format!("EXPLAIN failed: {err}"));
                            ws.bottom_tab = BottomTab::Output;
                            ws.status_notice = Some("EXPLAIN failed".to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn record_audit_log(
        &mut self,
        category: SqlAuditCategory,
        sql: String,
        elapsed_ms: u64,
        row_count: Option<usize>,
        error: Option<String>,
    ) {
        let id = self.next_audit_id;
        self.next_audit_id += 1;
        let conn_name = self
            .active_entry()
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Workspace".to_string());
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let ts = format!(
            "{:02}:{:02}:{:02}",
            (secs / 3600) % 24,
            (secs / 60) % 60,
            secs % 60
        );
        push_audit_entry(
            &mut self.audit_log,
            SqlAuditEntry {
                id,
                timestamp: ts,
                connection_name: conn_name,
                category,
                sql,
                elapsed_ms,
                row_count,
                error,
            },
        );
        if self.bottom_tab == BottomTab::AuditLog {
            self.pending_scroll_audit_log_bottom = true;
        }
    }

    /// Render a single DataGrip-style monospace terminal log line with colored `[TAG]` prefix.
    pub(super) fn render_terminal_log_line(
        id: SharedString,
        timestamp: Option<String>,
        msg: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mono = cx.theme().mono_font_family.clone();
        let (tag_opt, body) = parse_terminal_log_tag(msg);

        let tag_color = match tag_opt {
            Some(t) if t.contains("ERR") => cx.theme().danger,
            Some(t) if t.contains("WARN") => cx.theme().warning_foreground,
            Some(t)
                if t.contains("NOTICE")
                    || t.contains("INFO")
                    || t.contains("PRINT")
                    || t.contains("DBMS_OUTPUT")
                    || t.contains("NOTIFY") =>
            {
                cx.theme().info
            }
            _ => cx.theme().primary,
        };
        let body_color = match tag_opt {
            Some(t) if t.contains("ERR") => cx.theme().danger,
            Some(t) if t.contains("WARN") => cx.theme().warning_foreground,
            _ => cx.theme().foreground,
        };

        h_flex()
            .id(id)
            .w_full()
            .gap_2()
            .items_start()
            .font_family(mono)
            .text_size(px(12.))
            .when_some(timestamp, |row, ts| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground)
                        .child(ts),
                )
            })
            .when_some(tag_opt, |row, tag| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tag_color)
                        .child(tag.to_string()),
                )
            })
            .child(
                div()
                    .flex_1()
                    .text_color(body_color)
                    .child(body.to_string()),
            )
            .into_any_element()
    }

    pub(super) fn render_audit_log_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let mono = cx.theme().mono_font_family.clone();
        let conn_label = self
            .active_entry()
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "OpenGrip".to_string());

        // Render oldest -> newest like a real DataGrip Output terminal
        let chronological: Vec<&SqlAuditEntry> = self.audit_log.iter().take(300).rev().collect();
        let full_transcript = format_audit_transcript(&chronological);

        let mut terminal_lines = v_flex().w_full().px_3().py_2().gap_0p5();
        if chronological.is_empty() {
            terminal_lines = terminal_lines.child(
                div()
                    .font_family(mono.clone())
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{conn_label}> Waiting for SQL statements and server logs..."
                    )),
            );
        } else {
            for entry in chronological {
                if entry.category == SqlAuditCategory::ServerLog {
                    terminal_lines = terminal_lines.child(Self::render_terminal_log_line(
                        SharedString::from(format!("term-log-{}", entry.id)),
                        Some(entry.timestamp.clone()),
                        &entry.sql,
                        cx,
                    ));
                } else {
                    let single_line = entry
                        .sql
                        .lines()
                        .map(str::trim)
                        .collect::<Vec<_>>()
                        .join(" ");
                    let is_err = entry.error.is_some();
                    let status_txt = if let Some(err) = &entry.error {
                        format!("ERROR: {}", err.chars().take(120).collect::<String>())
                    } else if let Some(rc) = entry.row_count {
                        format!("{rc} rows in {} ms", entry.elapsed_ms)
                    } else {
                        format!("completed in {} ms", entry.elapsed_ms)
                    };
                    terminal_lines = terminal_lines.child(
                        v_flex()
                            .id(SharedString::from(format!("term-stmt-{}", entry.id)))
                            .w_full()
                            .pt_1()
                            .gap_0p5()
                            .font_family(mono.clone())
                            .text_size(px(12.))
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_start()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(entry.timestamp.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().primary)
                                            .child(format!("{}>", entry.connection_name)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_color(cx.theme().foreground)
                                            .child(single_line),
                                    ),
                            )
                            .child(
                                div()
                                    .pl(px(68.))
                                    .text_size(px(11.))
                                    .text_color(if is_err {
                                        cx.theme().danger
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(format!("  └ {status_txt}")),
                            ),
                    );
                }
            }
        }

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
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .font_family(mono)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(format!("{conn_label} · Console Output")),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} line(s)", self.audit_log.len())),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("copy-audit-terminal")
                                    .ghost()
                                    .xsmall()
                                    .label("Copy All")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            full_transcript.clone(),
                                        ));
                                        ws.status_notice =
                                            Some("Copied console output to clipboard".to_string());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("clear-audit-log")
                                    .ghost()
                                    .xsmall()
                                    .label("Clear")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.audit_log.clear();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("audit-log-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.audit_log_scroll_handle)
                    .child(terminal_lines),
            )
            .into_any_element()
    }

    pub(super) fn go_to_definition_at_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let Some(target) = resolve_definition_at_offset(&sql, cursor, &self.schemas) else {
            self.status_notice =
                Some("No matching schema definition under editor cursor".to_string());
            cx.notify();
            return;
        };
        match target {
            DefinitionTarget::Table { schema, name }
            | DefinitionTarget::Column {
                schema,
                table: name,
                ..
            } => {
                if let Some(tbl) = find_table_in_schemas(&self.schemas, &schema, &name).cloned() {
                    self.selected_table = Some(tbl.qualified_name());
                    self.expanded_tables.insert(tbl.qualified_name());
                    self.open_ddl_modal(tbl, window, cx);
                }
            }
            DefinitionTarget::Routine { schema, name } => {
                let kind = self
                    .schemas
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(&schema))
                    .and_then(|s| {
                        s.routines
                            .iter()
                            .find(|r| r.name.eq_ignore_ascii_case(&name))
                    })
                    .map(|r| r.kind.clone())
                    .unwrap_or_else(|| "ROUTINE".to_string());
                self.open_object_ddl_modal(schema, name, kind, window, cx);
            }
            DefinitionTarget::Sequence { schema, name } => {
                self.open_object_ddl_modal(schema, name, "SEQUENCE".to_string(), window, cx);
            }
        }
    }

    pub(super) fn find_usages_at_cursor(&mut self, cx: &mut Context<Self>) {
        let (sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let ident = identifier_at_offset(&sql, cursor);
        if ident.is_empty() {
            self.status_notice = Some("Place cursor on an identifier to Find Usages".to_string());
            cx.notify();
            return;
        }
        let mut sources: Vec<(String, String)> = self
            .tabs
            .iter()
            .map(|t| (t.title.clone(), t.editor_state.read(cx).value().to_string()))
            .collect();
        for sc in &self.saved_scripts {
            if let Ok(content) = read_script(&sc.path) {
                sources.push((sc.name.clone(), content));
            }
        }
        self.usages_symbol = ident.clone();
        self.usages_results = find_usages_in_sources(&ident, &sources);
        self.close_all_modals();
        self.modal_stack.push(NativeDialogKind::FindUsages);
        cx.notify();
    }

    pub(super) fn render_usages_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex().w_full().gap_1().p_3();
        if self.usages_results.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "No usages of \"{}\" found across open consoles or saved scripts.",
                        self.usages_symbol
                    )),
            );
        } else {
            for (idx, u) in self.usages_results.iter().enumerate() {
                list = list.child(
                    v_flex()
                        .id(SharedString::from(format!("usage-row-{idx}")))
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
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().primary)
                                        .child(u.source_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("Line {}:{}", u.line, u.col)),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(u.snippet.clone()),
                        ),
                );
            }
        }

        v_flex()
            .id("usages-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} usage(s) of \"{}\" across open consoles & saved scripts",
                                self.usages_results.len(),
                                self.usages_symbol
                            )),
                    ),
            )
            .child(
                div()
                    .id("usages-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    pub(super) fn submit_query_params_and_run(&mut self, cx: &mut Context<Self>) {
        let mut values = HashMap::new();
        for (name, inp) in &self.param_inputs {
            let val = inp.read(cx).value().to_string();
            self.recent_param_values.insert(name.clone(), val.clone());
            values.insert(name.clone(), val);
        }
        let pending = std::mem::take(&mut self.pending_param_statements);
        let stmts = bind_query_params_batch(&pending, &values);
        self.modal_stack.remove(NativeDialogKind::Params);
        self.clear_param_modal_state();
        if !stmts.is_empty() {
            self.execute_statements_in_active_tab_direct(stmts, cx);
        }
    }

    pub(super) fn active_tab(&self) -> &QueryTab {
        &self.tabs[self.active_tab_idx]
    }

    pub(super) fn active_tab_mut(&mut self) -> &mut QueryTab {
        &mut self.tabs[self.active_tab_idx]
    }

    /// Return the tab index that currently holds editor focus (secondary split pane when focused).
    pub(super) fn focused_tab_idx(&self) -> usize {
        if self.split_pane_focus == SplitPaneFocus::Secondary
            && let Some(sid) = self.split_editor_tab_id
            && let Some(idx) = self.tab_idx_by_id(sid)
        {
            return idx;
        }
        self.active_tab_idx
    }

    #[cfg(test)]
    pub(super) fn focused_tab(&self) -> &QueryTab {
        &self.tabs[self.focused_tab_idx()]
    }

    pub(super) fn effective_tab_driver(&self, tab_idx: usize) -> Option<Arc<dyn DatabaseDriver>> {
        let tab = self.tabs.get(tab_idx)?;
        if tab.session_connection_id == Some(tab.connection_id)
            && let Some(ref sess) = tab.session_driver
        {
            return Some(Arc::clone(sess));
        }
        self.connection_by_id(tab.connection_id)
            .and_then(|c| c.driver.clone())
    }

    pub(super) fn tab_idx_by_id(&self, tab_id: Uuid) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab_id)
    }

    pub(super) fn reload_scripts(&mut self, cx: &mut Context<Self>) {
        self.saved_scripts = list_scripts(&self.scripts_dir).unwrap_or_default();
        cx.notify();
    }

    pub(super) fn reload_history(&mut self, cx: &mut Context<Self>) {
        let query = self.history_search_input.read(cx).value().to_string();
        let filter = (!query.trim().is_empty()).then_some(query.as_str());
        if let Ok(entries) = self
            .store
            .list_history(Some(self.active_connection_id), filter, 100)
        {
            self.history_entries = entries;
        }
        cx.notify();
    }

    pub(super) fn next_console_title_for(&mut self, conn_id: Uuid) -> String {
        let num = self.next_console_by_conn.entry(conn_id).or_insert(1);
        let title = format!("console-{}.sql", *num);
        *num += 1;
        title
    }

    pub(super) fn ensure_active_tab_for_connection(
        &mut self,
        conn_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(&tab_id) = self.active_tab_by_conn.get(&conn_id)
            && let Some(idx) = self
                .tabs
                .iter()
                .position(|t| t.id == tab_id && t.connection_id == conn_id)
        {
            self.active_tab_idx = idx;
            return;
        }
        if let Some(idx) = self.tabs.iter().position(|t| t.connection_id == conn_id) {
            self.active_tab_idx = idx;
            let tab_id = self.tabs[idx].id;
            self.active_tab_by_conn.insert(conn_id, tab_id);
            return;
        }

        let title = self.next_console_title_for(conn_id);
        let engine = self
            .connection_by_id(conn_id)
            .map(|c| c.config.engine())
            .unwrap_or(EngineKind::Postgres);
        let tab = QueryTab::new(
            title,
            TabKind::Console,
            conn_id,
            engine,
            "",
            None,
            None,
            self.sql_lsp.clone(),
            window,
            cx,
        );
        let tab_id = tab.id;
        self.tabs.push(tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab_idx = new_idx;
        self.active_tab_by_conn.insert(conn_id, tab_id);
        self.subscribe_tab_events(new_idx, window, cx);
        self.persist_consoles_for_connection(conn_id, cx);
    }

    pub(super) fn new_console_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        let title = self.next_console_title_for(conn_id);
        let engine = self
            .connection_by_id(conn_id)
            .map(|c| c.config.engine())
            .unwrap_or(EngineKind::Postgres);
        let tab = QueryTab::new(
            title,
            TabKind::Console,
            conn_id,
            engine,
            "",
            None,
            None,
            self.sql_lsp.clone(),
            window,
            cx,
        );
        let tab_id = tab.id;
        self.tabs.push(tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab_idx = new_idx;
        self.active_tab_by_conn.insert(conn_id, tab_id);
        self.subscribe_tab_events(new_idx, window, cx);
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    pub(super) fn reload_scratches(&mut self) {
        self.saved_scratches = list_scratches(&self.scratches_dir).unwrap_or_default();
    }

    pub(super) fn filtered_scratch_picker_choices(&self, cx: &App) -> Vec<ScratchLanguageChoice> {
        let query = self
            .scratch_picker_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let mut out = Vec::new();
        if query.is_empty()
            || "auto-detect".contains(&query)
            || "auto detect".contains(&query)
            || "detect".contains(&query)
        {
            out.push(ScratchLanguageChoice::AutoDetect);
        }
        for &lang in ScratchLanguage::ALL {
            if query.is_empty()
                || lang.label().to_ascii_lowercase().contains(&query)
                || lang.extension().to_ascii_lowercase().contains(&query)
            {
                out.push(ScratchLanguageChoice::Fixed(lang));
            }
        }
        out
    }

    pub(super) fn open_new_scratch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.show_scratch_picker = true;
        self.scratch_picker_selected_idx = 0;
        self.scratch_picker_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_scratch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_scratch_picker = false;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(super) fn confirm_scratch_picker_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices = self.filtered_scratch_picker_choices(cx);
        let idx = self
            .scratch_picker_selected_idx
            .min(choices.len().saturating_sub(1));
        if let Some(&choice) = choices.get(idx) {
            self.create_scratch_tab(choice, window, cx);
        }
    }

    pub(super) fn create_scratch_tab(
        &mut self,
        choice: ScratchLanguageChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_scratch_picker = false;
        let (lang, auto_detect) = match choice {
            ScratchLanguageChoice::AutoDetect => (ScratchLanguage::PlainText, true),
            ScratchLanguageChoice::Fixed(l) => (l, false),
        };
        let _ = std::fs::create_dir_all(&self.scratches_dir);
        let path = next_scratch_path(&self.scratches_dir, lang.extension());
        let _ = write_script(&path, "");
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("scratch.{}", lang.extension()));
        let conn_id = self.active_connection_id;
        let engine = self.active_engine();
        let tab = QueryTab::new_scratch(
            title.clone(),
            conn_id,
            engine,
            lang,
            auto_detect,
            "",
            Some(path),
            self.sql_lsp.clone(),
            window,
            cx,
        );
        self.tabs.push(tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab_idx = new_idx;
        self.subscribe_tab_events(new_idx, window, cx);
        self.tabs[new_idx].editor_state.update(cx, |ed, cx| {
            ed.focus(window, cx);
        });
        self.reload_scratches();
        self.status_notice = Some(if auto_detect {
            format!("Created {title} (Auto-detect)")
        } else {
            format!("Created {title} ({})", lang.label())
        });
        cx.notify();
    }

    pub(super) fn open_scratch_file_tab(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing_idx) = self
            .tabs
            .iter()
            .position(|t| t.kind == TabKind::Scratch && t.file_path.as_ref() == Some(&path))
        {
            self.select_tab(existing_idx, window, cx);
            return;
        }
        match read_script(&path) {
            Ok(contents) => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default();
                let (lang, auto_detect) = match ScratchLanguage::from_extension(ext) {
                    Some(l) if l != ScratchLanguage::PlainText => (l, false),
                    _ => {
                        let detected = detect_scratch_language(&contents);
                        (detected, detected == ScratchLanguage::PlainText)
                    }
                };
                let title = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("scratch.{}", lang.extension()));
                let engine = self.active_engine();
                let tab = QueryTab::new_scratch(
                    title.clone(),
                    self.active_connection_id,
                    engine,
                    lang,
                    auto_detect,
                    contents,
                    Some(path),
                    self.sql_lsp.clone(),
                    window,
                    cx,
                );
                let tab_id = tab.id;
                self.tabs.push(tab);
                let new_idx = self.tabs.len() - 1;
                self.active_tab_idx = new_idx;
                self.subscribe_tab_events(new_idx, window, cx);
                if lang == ScratchLanguage::Sql {
                    self.refresh_tab_diagnostics(tab_id, cx);
                }
                self.status_notice = Some(format!("Opened scratch {title}"));
                cx.notify();
            }
            Err(err) => {
                self.status_notice = Some(format!("Failed to open scratch: {err}"));
                cx.notify();
            }
        }
    }

    pub(super) fn set_active_scratch_language(
        &mut self,
        choice: ScratchLanguageChoice,
        cx: &mut Context<Self>,
    ) {
        self.active_popover = None;
        let idx = self.active_tab_idx;
        if idx >= self.tabs.len() || self.tabs[idx].kind != TabKind::Scratch {
            return;
        }
        let tab_id = self.tabs[idx].id;
        let (target_lang, auto_detect) = match choice {
            ScratchLanguageChoice::AutoDetect => {
                let text = self.tabs[idx].editor_state.read(cx).value().to_string();
                (detect_scratch_language(&text), true)
            }
            ScratchLanguageChoice::Fixed(l) => (l, false),
        };
        let sql_lsp = self.sql_lsp.clone();
        let engine = self.active_engine();
        self.tabs[idx].apply_scratch_language(target_lang, auto_detect, engine, sql_lsp, cx);
        self.maybe_rename_default_scratch_file(idx, target_lang, cx);
        if target_lang == ScratchLanguage::Sql {
            self.refresh_tab_diagnostics(tab_id, cx);
        }
        self.status_notice = Some(if auto_detect {
            format!("Scratch mode: Auto · {}", target_lang.label())
        } else {
            format!("Scratch language: {}", target_lang.label())
        });
        cx.notify();
    }

    pub(super) fn render_scratch_picker_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let choices = self.filtered_scratch_picker_choices(cx);
        let selected_idx = self
            .scratch_picker_selected_idx
            .min(choices.len().saturating_sub(1));

        let mut list = v_flex()
            .id("scratch-picker-list")
            .w_full()
            .max_h(px(360.))
            .p_1p5()
            .gap_0p5()
            .overflow_y_scroll();

        if choices.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching scratch file types."),
            );
        } else {
            for (idx, choice) in choices.into_iter().enumerate() {
                let is_sel = idx == selected_idx;
                let (title, subtitle, badge) = match choice {
                    ScratchLanguageChoice::AutoDetect => (
                        "Auto-detect".to_string(),
                        "Detect file type automatically as you type or paste".to_string(),
                        "AUTO".to_string(),
                    ),
                    ScratchLanguageChoice::Fixed(lang) => (
                        lang.label().to_string(),
                        format!("Syntax highlight & format as .{}", lang.extension()),
                        format!(".{}", lang.extension()),
                    ),
                };
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("scratch-choice-{idx}")))
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .when(is_sel, |el| el.bg(tokens.selection_bg))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.create_scratch_tab(choice, window, cx);
                        }))
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(subtitle),
                                ),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().muted_foreground)
                                .child(badge),
                        ),
                );
            }
        }

        div()
            .id("scratch-picker-backdrop")
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .bg(hsla(0., 0., 0., 0.32))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, window, cx| {
                    ws.close_scratch_picker(window, cx);
                }),
            )
            .child(
                v_flex()
                    .id("scratch-picker-card")
                    .w(px(460.))
                    .rounded_lg()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .justify_between()
                            .items_center()
                            .bg(cx.theme().sidebar)
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("New Scratch File"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(self.shortcut(ShortcutId::NewScratchFile)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_2p5()
                            .py_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(Input::new(&self.scratch_picker_input).small()),
                    )
                    .child(list),
            )
    }

    pub(super) fn render_scratch_lang_dropdown(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_tab = self.active_tab();
        let is_auto = active_tab.scratch_auto_detect;
        let current_lang = active_tab.scratch_language;
        let origin =
            clamp_popover_origin(point(pos.x, pos.y + px(4.)), px(190.), px(340.), viewport);

        let mut menu = v_flex()
            .id("scratch-lang-dropdown")
            .w(px(190.))
            .max_h(px(340.))
            .overflow_y_scroll()
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .id("scratch-lang-opt-auto")
                    .w_full()
                    .px_2p5()
                    .py_1()
                    .justify_between()
                    .items_center()
                    .cursor_pointer()
                    .when(is_auto, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.set_active_scratch_language(ScratchLanguageChoice::AutoDetect, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if is_auto {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(cx.theme().foreground)
                            .child("Auto-detect"),
                    )
                    .when(is_auto, |el| {
                        el.child(div().text_xs().text_color(cx.theme().primary).child("✓"))
                    }),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));

        for &lang in ScratchLanguage::ALL {
            let selected = !is_auto && current_lang == lang;
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!(
                        "scratch-lang-opt-{}",
                        lang.extension()
                    )))
                    .w_full()
                    .px_2p5()
                    .py_1()
                    .justify_between()
                    .items_center()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_active_scratch_language(ScratchLanguageChoice::Fixed(lang), cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(lang.label()),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(if selected {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(if selected {
                                "✓".to_string()
                            } else {
                                format!(".{}", lang.extension())
                            }),
                    ),
            );
        }

        div()
            .id("scratch-lang-dropdown-anchor")
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .child(menu)
    }

    pub(super) fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let is_scratch = self.tabs[idx].kind == TabKind::Scratch;
        let tab_conn = self.tabs[idx].connection_id;
        if !is_scratch {
            let conn_tab_count = self
                .tabs
                .iter()
                .filter(|t| t.connection_id == tab_conn && t.kind != TabKind::Scratch)
                .count();
            if conn_tab_count <= 1 {
                return;
            }
        }
        if let Some(cancel) = self.tabs[idx].active_cancel.take() {
            cancel.cancel();
        }
        if self.tabs[idx].in_transaction {
            if let Some(drv) = self.tabs[idx].session_driver.take() {
                runtime::spawn_db(async move {
                    let _ = drv.rollback_transaction().await;
                });
            }
            self.status_notice =
                Some("Closed tab with open transaction — rolled back cleanly".to_string());
        }
        let removed_id = self.tabs[idx].id;
        if self.split_editor_tab_id == Some(removed_id) {
            self.split_editor_tab_id = None;
            self.split_pane_focus = SplitPaneFocus::Primary;
        }
        let snapshot = {
            let t = &self.tabs[idx];
            let sql = t.editor_state.read(cx).value().to_string();
            (
                t.title.clone(),
                t.kind,
                t.connection_id,
                sql,
                t.file_path.clone(),
            )
        };
        if snapshot.1 != TabKind::TableViewer {
            self.closed_tabs.push(snapshot);
            if self.closed_tabs.len() > 20 {
                let overflow = self.closed_tabs.len() - 20;
                self.closed_tabs.drain(..overflow);
            }
        }
        self.tabs.remove(idx);

        if self.active_tab_by_conn.get(&tab_conn) == Some(&removed_id) {
            self.active_tab_by_conn.remove(&tab_conn);
        }

        if let Some(next_idx) = self
            .tabs
            .iter()
            .position(|t| t.connection_id == self.active_connection_id)
            .or_else(|| (!self.tabs.is_empty()).then_some(0))
        {
            self.active_tab_idx = next_idx;
            if self.tabs[next_idx].kind != TabKind::Scratch {
                let next_id = self.tabs[next_idx].id;
                self.active_tab_by_conn
                    .insert(self.active_connection_id, next_id);
            }
        } else if self.active_tab_idx >= self.tabs.len() {
            self.active_tab_idx = self.tabs.len().saturating_sub(1);
        }
        if !is_scratch {
            self.persist_consoles_for_connection(tab_conn, cx);
        }
        cx.notify();
    }

    pub(super) fn select_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.active_tab_idx = idx;
        let tab_conn = self.tabs[idx].connection_id;
        let tab_id = self.tabs[idx].id;
        let tab_kind = self.tabs[idx].kind;
        let tab_bound_schema = self.tabs[idx].bound_schema.clone();
        self.active_tab_by_conn.insert(tab_conn, tab_id);
        self.persist_consoles_for_connection(tab_conn, cx);
        if tab_conn != self.active_connection_id && tab_kind != TabKind::Scratch {
            self.switch_connection(tab_conn, window, cx);
            // Restore exact target tab after switch_connection ensures a tab for the connection.
            if let Some(i) = self.tab_idx_by_id(tab_id) {
                self.active_tab_idx = i;
            }
        }
        self.sync_shared_schemas();
        if let Some(i) = self.tab_idx_by_id(tab_id)
            && self.tabs[i].session_driver.is_some()
            && self.tabs[i].connection_id == self.active_connection_id
        {
            let (in_tx, uncomm, auto_c) = (
                self.tabs[i].in_transaction,
                self.tabs[i].uncommitted_changes,
                self.tabs[i].auto_commit,
            );
            if let Some(slot) = self
                .connections
                .iter_mut()
                .find(|c| c.config.id == self.active_connection_id)
            {
                slot.in_transaction = in_tx;
                slot.uncommitted_changes = uncomm;
                slot.auto_commit = auto_c;
            }
        }
        if let Some(eff_schema) =
            effective_tab_schema(tab_bound_schema.as_deref(), self.active_schema.as_deref())
                .map(str::to_string)
            && let Some(driver) = self
                .effective_tab_driver(self.active_tab_idx)
                .filter(|_| !self.active_tab().in_transaction)
        {
            runtime::spawn_db(async move {
                let _ = driver.set_active_schema(&eff_schema).await;
            });
        }
        if self.show_find_bar {
            self.sync_editor_find_highlights(window, cx);
        }
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_script_tab(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let conn_id = self.active_connection_id;
        if let Some(existing_idx) = self
            .tabs
            .iter()
            .position(|t| t.connection_id == conn_id && t.file_path.as_ref() == Some(&path))
        {
            self.select_tab(existing_idx, window, cx);
            return;
        }

        match read_script(&path) {
            Ok(contents) => {
                let title = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "script.sql".to_string());
                let engine = self
                    .connection_by_id(conn_id)
                    .map(|c| c.config.engine())
                    .unwrap_or(EngineKind::Postgres);
                let tab = QueryTab::new(
                    title,
                    TabKind::Console,
                    conn_id,
                    engine,
                    contents,
                    Some(path.clone()),
                    None,
                    self.sql_lsp.clone(),
                    window,
                    cx,
                );
                let tab_id = tab.id;
                self.tabs.push(tab);
                let new_idx = self.tabs.len() - 1;
                self.active_tab_idx = new_idx;
                self.active_tab_by_conn.insert(conn_id, tab_id);
                self.subscribe_tab_events(new_idx, window, cx);
                self.persist_consoles_for_connection(conn_id, cx);
                self.status_notice = Some(format!("Opened {}", path.display()));
                cx.notify();
            }
            Err(err) => {
                self.status_notice = Some(format!("Failed to open script: {err}"));
                cx.notify();
            }
        }
    }

    pub(super) fn cycle_active_tab(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let conn_id = self.active_connection_id;
        let conn_indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.connection_id == conn_id || t.kind == TabKind::Scratch)
            .map(|(i, _)| i)
            .collect();
        if conn_indices.len() <= 1 {
            return;
        }
        let pos = conn_indices
            .iter()
            .position(|&i| i == self.active_tab_idx)
            .unwrap_or(0) as isize;
        let len = conn_indices.len() as isize;
        let next_pos = (pos + delta).rem_euclid(len) as usize;
        self.select_tab(conn_indices[next_pos], window, cx);
    }

    pub(super) fn toggle_pin_editor_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let active_id = self.tabs.get(self.active_tab_idx).map(|t| t.id);
        let new_pinned = !self.tabs[pos].pinned;
        self.tabs[pos].pinned = new_pinned;
        // Keep pinned tabs grouped to the left while preserving relative order
        let mut pinned = Vec::with_capacity(self.tabs.len());
        let mut unpinned = Vec::with_capacity(self.tabs.len());
        for t in self.tabs.drain(..) {
            if t.pinned {
                pinned.push(t);
            } else {
                unpinned.push(t);
            }
        }
        pinned.extend(unpinned);
        self.tabs = pinned;
        if let Some(aid) = active_id
            && let Some(new_active) = self.tabs.iter().position(|t| t.id == aid)
        {
            self.active_tab_idx = new_active;
        }
        self.status_notice = Some(if new_pinned {
            "Pinned tab (protected from Close Others / Close Right)".to_string()
        } else {
            "Unpinned tab".to_string()
        });
        cx.notify();
    }

    pub(super) fn move_editor_tab(&mut self, tab_id: Uuid, delta: isize, cx: &mut Context<Self>) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let pinned = self.tabs[pos].pinned;
        let target = pos as isize + delta;
        if target < 0 || target >= self.tabs.len() as isize {
            return;
        }
        let target = target as usize;
        if self.tabs[target].pinned != pinned {
            return;
        }
        let active_id = self.tabs.get(self.active_tab_idx).map(|t| t.id);
        self.tabs.swap(pos, target);
        if let Some(aid) = active_id
            && let Some(new_active) = self.tabs.iter().position(|t| t.id == aid)
        {
            self.active_tab_idx = new_active;
        }
        cx.notify();
    }

    pub(super) fn reopen_last_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((title, kind, conn_id, sql, file_path)) = self.closed_tabs.pop() else {
            self.status_notice = Some("No closed tabs to reopen".to_string());
            cx.notify();
            return;
        };
        let engine = self
            .connection_by_id(conn_id)
            .map(|c| c.config.engine())
            .unwrap_or_else(|| self.active_engine());
        let tab = if kind == TabKind::Scratch {
            let lang = file_path
                .as_ref()
                .and_then(|p| p.extension())
                .and_then(|e| e.to_str())
                .and_then(ScratchLanguage::from_extension)
                .unwrap_or(ScratchLanguage::Sql);
            QueryTab::new_scratch(
                title.clone(),
                conn_id,
                engine,
                lang,
                false,
                sql,
                file_path,
                self.sql_lsp.clone(),
                window,
                cx,
            )
        } else {
            QueryTab::new(
                title.clone(),
                kind,
                conn_id,
                engine,
                sql,
                file_path,
                None,
                self.sql_lsp.clone(),
                window,
                cx,
            )
        };
        let new_id = tab.id;
        self.tabs.push(tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab_idx = new_idx;
        if kind != TabKind::Scratch {
            self.active_tab_by_conn.insert(conn_id, new_id);
        }
        self.subscribe_tab_events(new_idx, window, cx);
        self.status_notice = Some(format!("Reopened tab {title}"));
        cx.notify();
    }

    pub(super) fn render_tab_overflow_menu(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let conn_id = self.active_connection_id;
        let conn_tabs: Vec<(usize, Uuid, String, bool, bool)> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.connection_id == conn_id || t.kind == TabKind::Scratch)
            .map(|(i, t)| (i, t.id, t.title.clone(), t.pinned, t.is_dirty))
            .collect();
        let est_h = px((conn_tabs.len() as f32 * 28.0 + 24.0).clamp(80.0, 380.0));
        let mut menu = popover_card("tab-overflow-menu", pos, px(240.), est_h, viewport, cx)
            .child(popover_section_header("OPEN TABS", cx));
        for (idx, tid, title, pinned, dirty) in conn_tabs {
            let label = if dirty { format!("● {title}") } else { title };
            let icon = if pinned {
                Some(UiIcon::PinFilled)
            } else {
                Some(UiIcon::SqlFile)
            };
            menu = menu.child(
                popover_item(
                    SharedString::from(format!("tab-ov-{tid}")),
                    icon,
                    label,
                    None,
                    false,
                    cx,
                )
                .when(idx == self.active_tab_idx, |r| {
                    r.bg(cx.theme().sidebar_accent)
                })
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.select_tab(idx, window, cx);
                })),
            );
        }
        div()
            .id("tab-overflow-backdrop")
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

    pub(super) fn save_active_tab_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fidx = self.focused_tab_idx();
        let tab_id = self.tabs[fidx].id;
        let contents = self.tabs[fidx].editor_state.read(cx).value().to_string();
        if let Some(existing_path) = self.tabs[fidx].file_path.clone() {
            match write_script(&existing_path, &contents) {
                Ok(()) => {
                    self.tabs[fidx].is_dirty = false;
                    self.status_notice = Some(format!("Saved {}", existing_path.display()));
                    self.reload_scripts(cx);
                }
                Err(err) => {
                    self.status_notice = Some(format!("Save failed: {err}"));
                    cx.notify();
                }
            }
            return;
        }

        let suggested = self.tabs[fidx].title.clone();
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("sql");
            }
            let write_res = write_script(&path, &contents);
            let _ = this.update(cx, |ws, cx| match write_res {
                Ok(()) => {
                    if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                        let name = path
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "script.sql".to_string());
                        ws.tabs[idx].title = name;
                        ws.tabs[idx].file_path = Some(path.clone());
                        ws.tabs[idx].is_dirty = false;
                        ws.persist_single_console(tab_id, cx);
                    }
                    ws.status_notice = Some(format!("Saved {}", path.display()));
                    ws.reload_scripts(cx);
                }
                Err(err) => {
                    ws.status_notice = Some(format!("Save failed: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn choose_scripts_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose SQL Scripts Folder (Git-friendly)".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.scripts_dir = dir.clone();
                let _ = ws
                    .store
                    .set_setting(SCRIPTS_DIR_SETTING_KEY, &dir.display().to_string());
                ws.status_notice = Some(format!("Scripts folder: {}", dir.display()));
                ws.reload_scripts(cx);
            });
        })
        .detach();
    }

    pub(super) fn run_active_tab_smart(&mut self, cx: &mut Context<Self>) {
        let fidx = self.focused_tab_idx();
        let tab_engine = resolve_tab_engine(
            self.tabs[fidx].connection_id,
            &self.connections,
            self.active_engine(),
        );
        let (selected, full_sql, cursor) = {
            let ed = self.tabs[fidx].editor_state.read(cx);
            (
                ed.selected_text().to_string(),
                ed.value().to_string(),
                ed.cursor(),
            )
        };

        let statements = split_smart_selection(&selected, &full_sql, cursor, tab_engine);
        if !statements.is_empty() {
            self.execute_statements_in_tab(fidx, statements, cx);
        }
    }

    pub(super) fn run_active_tab_full_script(&mut self, cx: &mut Context<Self>) {
        let fidx = self.focused_tab_idx();
        let tab_engine = resolve_tab_engine(
            self.tabs[fidx].connection_id,
            &self.connections,
            self.active_engine(),
        );
        let full_sql = self.tabs[fidx].editor_state.read(cx).value().to_string();
        let statements: Vec<String> = split_statements_for(&full_sql, tab_engine)
            .into_iter()
            .map(str::to_string)
            .collect();
        if statements.is_empty() {
            return;
        }
        self.execute_statements_in_tab(fidx, statements, cx);
    }

    pub(super) fn execute_statements_in_tab(
        &mut self,
        tab_idx: usize,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let prev = self.active_tab_idx;
        if tab_idx < self.tabs.len() {
            self.active_tab_idx = tab_idx;
        }
        self.execute_statements_in_active_tab(statements, cx);
        if tab_idx != prev && prev < self.tabs.len() {
            self.active_tab_idx = prev;
        }
    }

    pub(super) fn execute_statements_in_active_tab(
        &mut self,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        // Production safety guard: require typing connection name for destructive statements on PROD
        if let Some(entry) = self.active_entry()
            && entry.config.environment == EnvironmentTag::Production
        {
            let engine = entry.config.engine();
            let mut warnings = Vec::new();
            for s in &statements {
                for w in analyze_sql(s, engine).warnings {
                    warnings.push(w.message());
                }
            }
            if !warnings.is_empty() {
                self.close_all_modals();
                self.prod_confirm_statements = statements;
                self.prod_confirm_warnings = warnings;
                self.modal_stack.push(NativeDialogKind::ProdConfirm);
                cx.notify();
                return;
            }
        }
        self.execute_statements_checked_params(statements, cx);
    }

    pub(super) fn execute_statements_checked_params(
        &mut self,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        // Detect DataGrip-style query parameters (`:name`, `$1`, `?`) and prompt user before executing.
        let joined = statements.join("\n;\n");
        let params = unique_param_names(&joined);
        if !params.is_empty() {
            self.close_all_modals();
            self.clear_param_modal_state();
            self.pending_param_statements = statements;
            self.modal_stack.push(NativeDialogKind::Params);
            self.status_notice = Some(format!(
                "Query requires {} parameter(s): {}",
                params.len(),
                params.join(", ")
            ));
            cx.notify();
            return;
        }
        self.execute_statements_in_active_tab_direct(statements, cx);
    }

    pub(super) fn execute_statements_in_active_tab_direct(
        &mut self,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            self.active_tab_mut().last_error = Some("No active database connection".to_string());
            cx.notify();
            return;
        };
        let Some(driver) = entry.driver else {
            // Connection is offline — auto-connect and then execute the queued statements.
            self.ensure_connection_hydrated(conn_id);
            let Some(hydrated) = self.connection_by_id(conn_id).cloned() else {
                return;
            };
            let cfg = hydrated.config.clone();
            let conn_name = cfg.name.clone();
            let desired_db = if self.active_connection_id == conn_id {
                self.active_database.clone()
            } else {
                None
            }
            .or_else(|| hydrated.cached_active_database.clone());

            self.is_connecting = true;
            self.connecting_connection_id = Some(conn_id);
            self.active_tab_mut().is_running = true;
            self.active_tab_mut().last_error = None;
            self.status_notice = Some(format!("Connecting to {conn_name} to run query..."));

            let engine_name = cfg.engine().display_name();
            let (rx, abort) = runtime::spawn_db_abortable(async move {
                let driver = opengrip_drivers::connect(&cfg).await?;
                driver.test_connection().await?;
                if let Some(ref db) = desired_db
                    && driver.current_database().as_deref() != Some(db.as_str())
                {
                    let _ = driver.switch_database(db).await;
                }
                Ok::<_, opengrip_core::DbError>(driver)
            });
            let op_gen =
                self.start_conn_op(format!("CONNECT {conn_name} ({engine_name})"), abort, cx);
            cx.notify();

            cx.spawn(async move |this, cx| {
                let Ok(outcome) = rx.await else {
                    let _ = this.update(cx, |ws, cx| {
                        let _ = ws.finish_conn_op(op_gen);
                        if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == tab_id) {
                            tab.is_running = false;
                        }
                        cx.notify();
                    });
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    let Some(elapsed_ms) = ws.finish_conn_op(op_gen) else {
                        return;
                    };
                    match outcome {
                        Ok(driver) => {
                            if let Some(slot) =
                                ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                            {
                                slot.driver = Some(driver);
                                slot.in_transaction = false;
                                slot.uncommitted_changes = 0;
                            }
                            ws.record_audit_log(
                                SqlAuditCategory::Connection,
                                format!("CONNECT {conn_name} ({engine_name})"),
                                elapsed_ms,
                                None,
                                None,
                            );
                            if ws.active_tab().id == tab_id {
                                ws.execute_statements_in_active_tab_direct(statements, cx);
                            } else if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == tab_id) {
                                tab.is_running = false;
                            }
                        }
                        Err(err) => {
                            ws.record_audit_log(
                                SqlAuditCategory::Connection,
                                format!("CONNECT {conn_name} ({engine_name})"),
                                elapsed_ms,
                                None,
                                Some(err.to_string()),
                            );
                            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == tab_id) {
                                tab.is_running = false;
                                tab.last_error =
                                    Some(format!("Failed to connect to {conn_name}: {err}"));
                            }
                            ws.status_notice = Some(format!("Connection failed ({conn_name})"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        };

        let engine = entry.config.engine();
        let conn_name = entry.config.name.clone();
        let is_console_tab = self.active_tab().kind == TabKind::Console;
        let tab_existing_session =
            if is_console_tab && self.active_tab().session_connection_id == Some(conn_id) {
                self.active_tab().session_driver.clone()
            } else {
                None
            };
        let needs_new_session = is_console_tab && tab_existing_session.is_none();
        let exec_driver = tab_existing_session.unwrap_or_else(|| Arc::clone(&driver));
        let manual_mode = !entry.auto_commit && exec_driver.supports_transactions();
        let mut in_tx_now = if is_console_tab && self.active_tab().session_driver.is_some() {
            self.active_tab().in_transaction
        } else {
            entry.in_transaction
        };
        let mut combined_warnings = Vec::new();
        let mut any_write = false;
        let mut stmt_is_write = Vec::with_capacity(statements.len());
        for sql in &statements {
            let analysis = analyze_sql(sql, engine);
            any_write |= analysis.is_write;
            stmt_is_write.push(analysis.is_write);
            combined_warnings.extend(analysis.warnings);
        }

        let is_table_viewer_tab = self.active_tab().kind == TabKind::TableViewer;
        let table_page_index = self.active_tab().page_index;
        let page_size = if is_table_viewer_tab {
            self.active_tab().page_size.max(1)
        } else {
            self.max_rows.max(1)
        };

        let running_preview_sql = statements
            .first()
            .cloned()
            .unwrap_or_else(|| "SQL Query".to_string());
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

        let stmt_count = statements.len();
        let live_msg_rx = driver.subscribe_server_messages();
        {
            let tab = self.active_tab_mut();
            tab.safety_warnings = combined_warnings;
            tab.is_running = true;
            tab.last_error = None;
            tab.live_messages.clear();
            tab.active_cancel = Some(combined_cancel);
            tab.running_query = Some(RunningQueryInfo {
                sql: running_preview_sql,
                connection_name: conn_name.clone(),
                engine,
                started_at: Instant::now(),
            });
        }
        self.status_notice = Some(if stmt_count > 1 {
            format!("Running {stmt_count} statements...")
        } else {
            "Running query...".to_string()
        });
        self.spawn_running_timer_ticker(tab_id, live_msg_rx, cx);
        cx.notify();

        let tab_bound_schema = self.active_tab().bound_schema.clone();
        let eff_schema_for_exec = effective_tab_schema(
            tab_bound_schema.as_deref(),
            entry
                .cached_active_schema
                .as_deref()
                .or(self.active_schema.as_deref()),
        )
        .map(str::to_string);
        let rx = runtime::spawn_db(async move {
            let mut opened_session: Option<Arc<dyn DatabaseDriver>> = None;
            let driver = if needs_new_session {
                match exec_driver.open_session().await {
                    Ok(Some(sess)) => {
                        opened_session = Some(Arc::clone(&sess));
                        sess
                    }
                    _ => exec_driver,
                }
            } else {
                exec_driver
            };
            if !in_tx_now && let Some(ref s) = eff_schema_for_exec {
                let _ = driver.set_active_schema(s).await;
            }
            type StatementOutcome = (
                usize,
                Option<usize>,
                String,
                bool,
                Result<opengrip_core::QueryResult, String>,
            );
            let mut outcomes: Vec<StatementOutcome> = Vec::with_capacity(statements.len());
            let mut tx_delta_writes: usize = 0;
            let mut ended_tx = false;
            let mut was_cancelled = false;

            for (idx, (sql, is_write)) in statements.into_iter().zip(stmt_is_write).enumerate() {
                let tx_kind = opengrip_sql::classify_tx_control(&sql);
                let is_commit_cmd = tx_kind == Some(opengrip_sql::TxControlKind::Commit);
                let is_rollback_cmd = tx_kind == Some(opengrip_sql::TxControlKind::Rollback);
                let is_begin_cmd = tx_kind == Some(opengrip_sql::TxControlKind::Begin);

                if is_commit_cmd && in_tx_now {
                    match driver.commit_transaction().await {
                        Ok(()) => {
                            in_tx_now = false;
                            tx_delta_writes = 0;
                            ended_tx = true;
                            outcomes.push((
                                idx + 1,
                                None,
                                sql,
                                false,
                                Ok(opengrip_core::QueryResult::command_ok(0, 0)),
                            ));
                            continue;
                        }
                        Err(err) => {
                            outcomes.push((idx + 1, None, sql, false, Err(err.to_string())));
                            break;
                        }
                    }
                }
                if is_rollback_cmd && in_tx_now {
                    match driver.rollback_transaction().await {
                        Ok(()) => {
                            in_tx_now = false;
                            tx_delta_writes = 0;
                            ended_tx = true;
                            outcomes.push((
                                idx + 1,
                                None,
                                sql,
                                false,
                                Ok(opengrip_core::QueryResult::command_ok(0, 0)),
                            ));
                            continue;
                        }
                        Err(err) => {
                            outcomes.push((idx + 1, None, sql, false, Err(err.to_string())));
                            break;
                        }
                    }
                }

                if manual_mode && is_write && !is_begin_cmd && !in_tx_now {
                    if let Err(err) = driver.begin_transaction().await {
                        outcomes.push((idx + 1, None, sql, false, Err(err.to_string())));
                        break;
                    }
                    in_tx_now = true;
                }

                let (exec_sql, can_paginate) = if is_table_viewer_tab {
                    (sql.clone(), true)
                } else if let Some(wrapped) = wrap_paginated_select(&sql, engine, page_size, 0) {
                    (wrapped, true)
                } else {
                    (sql.clone(), false)
                };

                let batch_arg = [exec_sql];
                let exec_res = tokio::select! {
                    biased;
                    _ = &mut abort_rx => {
                        was_cancelled = true;
                        Err(opengrip_core::DbError::Cancelled)
                    }
                    res = driver.execute_batch_results(&batch_arg, page_size) => res,
                };

                match exec_res {
                    Ok(batch_res) => {
                        if is_begin_cmd {
                            in_tx_now = true;
                        } else if in_tx_now && is_write {
                            tx_delta_writes += 1;
                        }
                        let multi = batch_res.len() > 1;
                        if batch_res.is_empty() {
                            outcomes.push((
                                idx + 1,
                                None,
                                sql,
                                false,
                                Ok(opengrip_core::QueryResult::command_ok(0, 0)),
                            ));
                        } else {
                            for (sub_idx, res) in batch_res.into_iter().enumerate() {
                                outcomes.push((
                                    idx + 1,
                                    multi.then_some(sub_idx + 1),
                                    sql.clone(),
                                    if multi { false } else { can_paginate },
                                    Ok(res),
                                ));
                            }
                        }
                    }
                    Err(opengrip_core::DbError::Cancelled) => {
                        was_cancelled = true;
                        outcomes.push((
                            idx + 1,
                            None,
                            sql,
                            can_paginate,
                            Err("Query stopped by user".to_string()),
                        ));
                        break;
                    }
                    Err(err) => {
                        outcomes.push((idx + 1, None, sql, can_paginate, Err(err.to_string())));
                        break;
                    }
                }
            }
            (
                outcomes,
                in_tx_now,
                tx_delta_writes,
                ended_tx,
                was_cancelled,
                opened_session,
            )
        });

        cx.spawn(async move |this, cx| {
            let Ok((
                outcomes,
                final_in_tx,
                tx_delta_writes,
                ended_tx,
                was_cancelled,
                opened_session,
            )) = rx.await
            else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if let Some(tidx) = ws.tab_idx_by_id(tab_id) {
                    if let Some(sess) = opened_session {
                        ws.tabs[tidx].session_driver = Some(sess);
                        ws.tabs[tidx].session_connection_id = Some(conn_id);
                    }
                    ws.tabs[tidx].in_transaction = final_in_tx;
                    if ended_tx || !final_in_tx {
                        ws.tabs[tidx].uncommitted_changes = 0;
                    } else if tx_delta_writes > 0 {
                        ws.tabs[tidx].uncommitted_changes += tx_delta_writes;
                    }
                }
                if let Some(slot) = ws.connections.iter_mut().find(|c| c.config.id == conn_id) {
                    slot.in_transaction = final_in_tx;
                    if ended_tx || !final_in_tx {
                        slot.uncommitted_changes = 0;
                    } else if tx_delta_writes > 0 {
                        slot.uncommitted_changes += tx_delta_writes;
                    }
                }

                let tab_is_table_viewer = ws
                    .tab_idx_by_id(tab_id)
                    .is_some_and(|i| ws.tabs[i].kind == TabKind::TableViewer);
                let existing_table_info = ws
                    .tab_idx_by_id(tab_id)
                    .and_then(|i| ws.tabs[i].table_info.clone());

                let mut remaining_streamed_to_skip = ws
                    .tab_idx_by_id(tab_id)
                    .map(|i| ws.tabs[i].live_messages.len())
                    .unwrap_or(0);

                let mut results = Vec::new();
                let mut total_ms = 0u64;
                let mut err_out: Option<String> = None;

                for (num, sub_num, sql, can_paginate, res) in outcomes {
                    match res {
                        Ok(qres) => {
                            total_ms += qres.elapsed_ms;
                            let row_count = qres.rows_affected.or(Some(qres.rows.len() as u64));
                            if sub_num.is_none_or(|s| s == 1) {
                                let _ = ws.store.record_history(&NewHistoryEntry {
                                    connection_id: conn_id,
                                    connection_name: conn_name.clone(),
                                    engine,
                                    sql: sql.clone(),
                                    elapsed_ms: qres.elapsed_ms,
                                    row_count,
                                    succeeded: true,
                                    error_message: None,
                                });
                            }
                            let up = sql.trim_start().to_ascii_uppercase();
                            let cat = if up.starts_with("CREATE")
                                || up.starts_with("ALTER")
                                || up.starts_with("DROP")
                            {
                                SqlAuditCategory::Ddl
                            } else {
                                SqlAuditCategory::UserQuery
                            };
                            ws.record_audit_log(
                                cat,
                                sql.clone(),
                                qres.elapsed_ms,
                                Some(qres.rows.len()),
                                None,
                            );
                            for msg in &qres.messages {
                                if remaining_streamed_to_skip > 0 {
                                    remaining_streamed_to_skip -= 1;
                                } else {
                                    ws.record_audit_log(
                                        SqlAuditCategory::ServerLog,
                                        msg.clone(),
                                        qres.elapsed_ms,
                                        None,
                                        None,
                                    );
                                }
                            }
                            let resolved_table = if sub_num.is_some() {
                                None
                            } else if tab_is_table_viewer {
                                existing_table_info.clone()
                            } else if !qres.columns.is_empty() {
                                ws.resolve_table_for_select(&sql, engine)
                            } else {
                                None
                            };
                            let label = format_result_tab_label(
                                num,
                                sub_num,
                                stmt_count,
                                resolved_table.as_ref().map(|t| t.name.as_str()),
                            );
                            let has_next_page = qres.truncated;
                            let initial_page = if tab_is_table_viewer {
                                table_page_index
                            } else {
                                0
                            };
                            results.push(StatementResult::new_query_paged(
                                label,
                                sql,
                                qres,
                                resolved_table,
                                initial_page,
                                page_size,
                                has_next_page,
                                can_paginate,
                            ));
                        }
                        Err(err_str) => {
                            let _ = ws.store.record_history(&NewHistoryEntry {
                                connection_id: conn_id,
                                connection_name: conn_name.clone(),
                                engine,
                                sql,
                                elapsed_ms: 0,
                                row_count: None,
                                succeeded: false,
                                error_message: Some(err_str.clone()),
                            });
                            err_out = Some(err_str);
                        }
                    }
                }

                if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                    let tab = &mut ws.tabs[tab_idx];
                    tab.is_running = false;
                    tab.running_query = None;
                    tab.active_cancel = None;
                    tab.last_error = if was_cancelled { None } else { err_out.clone() };
                    if !was_cancelled {
                        tab.live_messages.clear();
                    }
                    if !results.is_empty() {
                        tab.push_replacing_unpinned(results);
                        tab.sync_active_result_to_table(cx);
                    }
                }

                if was_cancelled {
                    ws.status_notice = Some("Query stopped by user".to_string());
                } else {
                    // Show the Results tab when the query finishes, but keep keyboard focus
                    // in the SQL console editor (only focus the grid for TableViewer tabs).
                    ws.bottom_tab = BottomTab::Output;
                    if ws
                        .tab_idx_by_id(tab_id)
                        .is_some_and(|idx| ws.tabs[idx].kind == TabKind::TableViewer)
                    {
                        ws.pending_focus_results = true;
                    }

                    if let Some(err) = err_out {
                        ws.status_notice = Some(format!("Query failed: {err}"));
                    } else if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                        let count = ws.tabs[tab_idx].results.len();
                        if count > 1 {
                            ws.status_notice =
                                Some(format!("Executed {count} statements in {total_ms} ms"));
                        } else if let Some(res) = ws.tabs[tab_idx].active_result() {
                            let msg_suffix = if res.messages.is_empty() {
                                String::new()
                            } else if res.messages.len() == 1 {
                                " · 1 server message".to_string()
                            } else {
                                format!(" · {} server messages", res.messages.len())
                            };
                            ws.status_notice = Some(if let Some(affected) = res.rows_affected {
                                format!(
                                    "Executed OK — {affected} row(s) affected in {} ms{msg_suffix}",
                                    res.elapsed_ms
                                )
                            } else if res.truncated {
                                format!(
                                    "Showing {} rows (more pages available) · {} ms{msg_suffix}",
                                    res.rows.len(),
                                    res.elapsed_ms
                                )
                            } else {
                                format!(
                                    "{} row(s) · {} col(s) · {} ms",
                                    res.rows.len(),
                                    res.columns.len(),
                                    res.elapsed_ms
                                )
                            });
                        }
                        if any_write {
                            ws.refresh_schema(cx);
                        }
                    }
                }

                ws.reload_history(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn spawn_running_timer_ticker(
        &self,
        tab_id: Uuid,
        live_rx: Option<std::sync::mpsc::Receiver<String>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let mut live_rx = live_rx;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let mut batch = Vec::new();
                if let Some(rx) = live_rx.as_mut() {
                    while let Ok(msg) = rx.try_recv() {
                        batch.push(msg);
                    }
                }
                let keep_going = this
                    .update(cx, |ws, cx| {
                        let Some(idx) = ws.tab_idx_by_id(tab_id) else {
                            return false;
                        };
                        let running = ws.tabs[idx].is_running;
                        if !running {
                            return false;
                        }
                        if !batch.is_empty() {
                            let was_empty = ws.tabs[idx].live_messages.is_empty();
                            for msg in batch {
                                ws.tabs[idx].live_messages.push(msg.clone());
                                ws.record_audit_log(
                                    SqlAuditCategory::ServerLog,
                                    msg,
                                    0,
                                    None,
                                    None,
                                );
                            }
                            let count = ws.tabs[idx].live_messages.len();
                            if was_empty && ws.active_tab().id == tab_id {
                                ws.bottom_tab = BottomTab::Output;
                            }
                            ws.pending_scroll_live_output_bottom = true;
                            if running {
                                ws.status_notice = Some(format!(
                                    "Running… ({count} server {})",
                                    if count == 1 { "message" } else { "messages" }
                                ));
                            }
                            cx.notify();
                        } else if running {
                            cx.notify();
                        }
                        running
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn cancel_query_for_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        if let Some(idx) = self.tab_idx_by_id(tab_id)
            && let Some(cancel) = self.tabs[idx].active_cancel.take()
        {
            cancel.cancel();
            self.status_notice = Some("Stopping query...".to_string());
            cx.notify();
        }
    }

    pub(super) fn cancel_active_query(&mut self, cx: &mut Context<Self>) {
        let active_id = self.active_tab().id;
        self.cancel_query_for_tab(active_id, cx);
    }

    pub(super) fn render_editor_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let active_entry = self.active_entry();
        let active_tab = self.active_tab();
        let active_conn_id = self.active_connection_id;
        let conn_tabs: Vec<(usize, &QueryTab)> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.connection_id == active_conn_id || t.kind == TabKind::Scratch)
            .collect();
        let is_scratch_active = active_tab.kind == TabKind::Scratch;
        let is_sql_scratch =
            is_scratch_active && active_tab.scratch_language == ScratchLanguage::Sql;
        let can_close = conn_tabs.len() > 1;

        let supports_tx = active_entry
            .and_then(|e| e.driver.as_ref())
            .is_some_and(|d| d.supports_transactions());
        let auto_commit = active_entry.is_none_or(|e| e.auto_commit);
        let in_open_tx = active_entry.is_some_and(|e| e.in_transaction);
        let uncommitted_count = active_entry
            .filter(|e| e.in_transaction)
            .map(|e| e.uncommitted_changes)
            .unwrap_or(0);
        let has_uncommitted_tx = uncommitted_count > 0;
        let has_databases = !self.databases.is_empty();
        let db_label = if self.is_switching_database {
            "Switching...".to_string()
        } else {
            self.active_database
                .clone()
                .unwrap_or_else(|| "postgres".to_string())
        };
        let has_schemas = !self.schemas.is_empty();
        let tab_engine = resolve_tab_engine(
            active_tab.connection_id,
            &self.connections,
            self.active_engine(),
        );
        let tab_id_for_toolbar = active_tab.id;
        let tab_conn_label = self
            .connection_by_id(active_tab.connection_id)
            .map(|c| c.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let explain_analyze_supported = supports_explain_analyze(tab_engine);
        let schema_label = active_tab
            .bound_schema
            .clone()
            .or_else(|| self.active_schema.clone())
            .unwrap_or_else(|| "All Schemas".to_string());

        let mut tab_strip = h_flex()
            .id("editor-tab-strip-scroll")
            .h_full()
            .flex_1()
            .min_w_0()
            .items_center()
            .overflow_x_scroll();
        for (idx, tab) in conn_tabs {
            let tab_id = tab.id;
            let is_active = idx == self.active_tab_idx;
            let is_renaming = self.renaming_tab_id == Some(tab_id);
            let is_pinned = tab.pinned;
            let is_dirty = tab.is_dirty;
            let env_tag = self
                .connection_by_id(tab.connection_id)
                .map(|c| c.config.environment)
                .unwrap_or(EnvironmentTag::Local);
            let (dot_color, _) = self.env_colors(env_tag, cx);
            let pending_n = tab.pending_edits_count();

            tab_strip = tab_strip
                .child(
                    h_flex()
                        .id(SharedString::from(format!("editor-tab-{}", tab.id)))
                        .h_full()
                        .flex_shrink_0()
                        .px_2p5()
                        .gap_1p5()
                        .items_center()
                        .cursor_pointer()
                        .bg(if is_active {
                            cx.theme().tab_active
                        } else {
                            cx.theme().tab
                        })
                        .border_b_2()
                        .border_color(if is_active {
                            tokens.tab_underline
                        } else {
                            cx.theme().transparent
                        })
                        .hover(|s| {
                            if is_active {
                                s
                            } else {
                                s.bg(cx.theme().list_hover)
                            }
                        })
                        .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                            if ev.click_count() >= 2 {
                                ws.start_rename_tab(tab_id, window, cx);
                            } else {
                                ws.select_tab(idx, window, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |ws, _, _, cx| {
                                if !is_pinned {
                                    ws.close_tab(idx, cx);
                                    cx.stop_propagation();
                                }
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                ws.active_popover =
                                    Some(ActivePopover::TabContext(tab_id, ev.position));
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .when(is_pinned, |el| {
                            el.child(render_ui_icon(UiIcon::PinFilled, 10., cx.theme().primary))
                        })
                        .child(div().w(px(5.)).h(px(5.)).rounded_full().bg(dot_color))
                        .child(if tab.kind == TabKind::TableViewer {
                            render_object_icon(SchemaObjectIcon::Table, 12., cx.theme().primary)
                                .into_any_element()
                        } else if tab.kind == TabKind::Scratch {
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_size(px(8.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(cx.theme().warning_foreground)
                                .child(tab.scratch_language.extension().to_ascii_uppercase())
                                .into_any_element()
                        } else {
                            render_ui_icon(UiIcon::SqlFile, 12., cx.theme().info).into_any_element()
                        })
                        .child(if is_renaming {
                            div()
                                .id(SharedString::from(format!("rename-tab-box-{}", tab.id)))
                                .w(px(130.))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(Input::new(&self.tab_rename_input).xsmall())
                                .into_any_element()
                        } else {
                            div()
                                .text_xs()
                                .font_weight(if is_active {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_active {
                                    cx.theme().tab_active_foreground
                                } else {
                                    cx.theme().tab_foreground
                                })
                                .child(tab.title.clone())
                                .into_any_element()
                        })
                        .when(is_dirty, |el| {
                            el.child(
                                div()
                                    .w(px(6.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(cx.theme().warning),
                            )
                        })
                        .when(pending_n > 0, |el| {
                            el.child(
                                div()
                                    .px_1()
                                    .rounded_full()
                                    .bg(cx.theme().primary)
                                    .text_size(px(9.))
                                    .text_color(cx.theme().primary_foreground)
                                    .child(format!("{pending_n}")),
                            )
                        })
                        .when(can_close && !is_pinned, |el| {
                            el.child(
                                div()
                                    .id(SharedString::from(format!("close-tab-{}", tab.id)))
                                    .px_0p5()
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .hover(|s| {
                                        s.text_color(cx.theme().foreground).bg(cx.theme().secondary)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |ws, _, _, cx| {
                                            ws.close_tab(idx, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(render_ui_icon(
                                        UiIcon::Close,
                                        11.,
                                        cx.theme().muted_foreground,
                                    )),
                            )
                        }),
                )
                .child(jb_tab_divider(cx));
        }

        tab_strip = tab_strip
            .child(
                div().pl_1().flex_shrink_0().child(
                    jb_icon_btn(
                        "add-console-tab",
                        UiIcon::Plus,
                        13.,
                        false,
                        None,
                        "New SQL Console",
                        Some(self.shortcut(ShortcutId::NewTab)),
                        cx,
                    )
                    .on_click(cx.listener(|ws, _, window, cx| ws.new_console_tab(window, cx))),
                ),
            )
            .child(
                div().px_0p5().flex_shrink_0().child(
                    jb_icon_btn(
                        "tab-overflow-btn",
                        UiIcon::ChevronDown,
                        12.,
                        matches!(self.active_popover, Some(ActivePopover::TabOverflowMenu(_))),
                        None,
                        "All Open Tabs",
                        None,
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                            if matches!(ws.active_popover, Some(ActivePopover::TabOverflowMenu(_)))
                            {
                                ws.active_popover = None;
                            } else {
                                ws.active_popover =
                                    Some(ActivePopover::TabOverflowMenu(ev.position));
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
                ),
            );

        let active_sql_text = active_tab.editor_state.read(cx).value().to_string();
        let all_stmts = active_tab.split_statements_cached(&active_sql_text, tab_engine);
        let stmt_count = all_stmts.len();
        let quick_stmts = all_stmts;
        let split_tab_editor = self.split_editor_tab_id.and_then(|sid| {
            self.tabs
                .iter()
                .enumerate()
                .find(|(_, t)| t.id == sid && t.id != active_tab.id)
                .map(|(sidx, t)| (sidx, t.id, t.title.clone(), t.editor_state.clone()))
        });
        let primary_tab_idx = self.active_tab_idx;
        let primary_ed_handle = active_tab.editor_state.clone();
        let primary_engine = tab_engine;
        let primary_is_focused = self.split_pane_focus == SplitPaneFocus::Primary;
        let split_orientation = self.split_orientation;

        let mut stmt_run_strip = h_flex()
            .id("stmt-run-strip")
            .max_w(px(240.))
            .gap_0p5()
            .items_center()
            .overflow_x_scroll();
        if quick_stmts.len() > 1 {
            for (sidx, stmt_sql) in quick_stmts.into_iter().enumerate() {
                stmt_run_strip = stmt_run_strip.child(
                    h_flex()
                        .id(SharedString::from(format!("run-stmt-pill-{sidx}")))
                        .flex_shrink_0()
                        .h(px(20.))
                        .px_1p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .items_center()
                        .gap_0p5()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.execute_statements_in_active_tab(vec![stmt_sql.clone()], cx);
                        }))
                        .child(render_ui_icon(UiIcon::Play, 9., tokens.run_green))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{}", sidx + 1)),
                        ),
                );
            }
        }

        let conn_crumb = active_entry
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let mut breadcrumb_parts = vec![conn_crumb];
        if let Some(ref db) = self.active_database {
            breadcrumb_parts.push(db.clone());
        }
        if let Some(sch) = active_tab
            .bound_schema
            .as_ref()
            .or(self.active_schema.as_ref())
        {
            breadcrumb_parts.push(sch.clone());
        }
        breadcrumb_parts.push(active_tab.title.clone());

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            // 1. JetBrains New UI 34px Editor Tab Strip (2px #3574F0 active underline)
            .child(
                h_flex()
                    .w_full()
                    .h(px(34.))
                    .pr_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(tab_strip),
            )
            // 2. DataGrip 30px Console / Scratch Action Strip
            .child(if is_scratch_active && !is_sql_scratch {
                let lang_label = if active_tab.scratch_auto_detect {
                    format!("Auto · {} ▾", active_tab.scratch_language.label())
                } else {
                    format!("{} ▾", active_tab.scratch_language.label())
                };
                h_flex()
                    .w_full()
                    .h(px(30.))
                    .px_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                h_flex()
                                    .id("scratch-lang-picker-btn")
                                    .h(px(22.))
                                    .px_2()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(
                                        if matches!(
                                            self.active_popover,
                                            Some(ActivePopover::ScratchLangDropdown(_))
                                        ) {
                                            tokens.rail_active_bg
                                        } else {
                                            cx.theme().secondary
                                        },
                                    )
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                            if matches!(
                                                ws.active_popover,
                                                Some(ActivePopover::ScratchLangDropdown(_))
                                            ) {
                                                ws.active_popover = None;
                                            } else {
                                                ws.active_popover = Some(
                                                    ActivePopover::ScratchLangDropdown(ev.position),
                                                );
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(lang_label),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        active_tab
                                            .file_path
                                            .as_ref()
                                            .map(|p| p.display().to_string())
                                            .unwrap_or_else(|| active_tab.title.clone()),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(
                                jb_icon_btn(
                                    "format-scratch-btn",
                                    UiIcon::Format,
                                    13.,
                                    false,
                                    None,
                                    "Format Scratch File",
                                    Some(self.shortcut(ShortcutId::FormatSql)),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.format_active_sql(window, cx);
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "save-scratch-btn",
                                    UiIcon::Save,
                                    13.,
                                    false,
                                    None,
                                    "Save Scratch File",
                                    Some(self.shortcut(ShortcutId::SaveScript)),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.save_active_tab_script(window, cx);
                                    },
                                )),
                            ),
                    )
                    .into_any_element()
            } else {
                h_flex()
                    .w_full()
                    .h(px(30.))
                    .px_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .when(is_sql_scratch, |row| {
                                let lang_label = if active_tab.scratch_auto_detect {
                                    "Auto · SQL ▾"
                                } else {
                                    "SQL ▾"
                                };
                                row.child(
                                    h_flex()
                                        .id("scratch-lang-picker-btn-sql")
                                        .h(px(22.))
                                        .px_2()
                                        .mr_1()
                                        .items_center()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                                if matches!(
                                                    ws.active_popover,
                                                    Some(ActivePopover::ScratchLangDropdown(_))
                                                ) {
                                                    ws.active_popover = None;
                                                } else {
                                                    ws.active_popover =
                                                        Some(ActivePopover::ScratchLangDropdown(
                                                            ev.position,
                                                        ));
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(lang_label),
                                )
                            })
                            .child(
                                jb_icon_btn(
                                    "run-smart",
                                    UiIcon::Play,
                                    13.,
                                    false,
                                    Some(tokens.run_green),
                                    "Run Statement",
                                    Some(self.shortcut(ShortcutId::RunQuery)),
                                    cx,
                                )
                                .on_click(cx.listener(|ws, _, _, cx| ws.run_active_tab_smart(cx))),
                            )
                            .child(
                                jb_icon_btn(
                                    "run-all",
                                    UiIcon::PlayAll,
                                    13.,
                                    false,
                                    Some(tokens.run_green),
                                    "Run Full Script",
                                    Some(self.shortcut(ShortcutId::RunScript)),
                                    cx,
                                )
                                .on_click(
                                    cx.listener(|ws, _, _, cx| ws.run_active_tab_full_script(cx)),
                                ),
                            )
                            .when(active_tab.is_running, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "cancel-query",
                                        UiIcon::Stop,
                                        12.,
                                        false,
                                        Some(tokens.stop_red),
                                        "Stop Running Query",
                                        Some(self.shortcut(ShortcutId::CancelQuery)),
                                        cx,
                                    )
                                    .on_click(
                                        cx.listener(|ws, _, _, cx| ws.cancel_active_query(cx)),
                                    ),
                                )
                            })
                            .child(
                                jb_icon_btn(
                                    "explain-btn",
                                    UiIcon::Explain,
                                    13.,
                                    false,
                                    None,
                                    "Explain Query Plan",
                                    Some(self.shortcut(ShortcutId::ExplainQuery)),
                                    cx,
                                )
                                .on_click(cx.listener(|ws, _, _, cx| ws.explain_active_query(cx))),
                            )
                            .when(explain_analyze_supported, |row| {
                                let analyze_on = self.explain_analyze_mode;
                                row.child(
                                    h_flex()
                                        .id("explain-analyze-toggle")
                                        .h(px(22.))
                                        .px_1p5()
                                        .items_center()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(if analyze_on {
                                            tokens.rail_active_bg
                                        } else {
                                            cx.theme().transparent
                                        })
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .tooltip(|_, cx| {
                                            JbTooltip::build(
                                                "Toggle EXPLAIN ANALYZE (executes query; mutating SQL runs in a rolled-back tx)",
                                                None,
                                                cx,
                                            )
                                        })
                                        .text_size(px(10.5))
                                        .font_weight(if analyze_on {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if analyze_on {
                                            cx.theme().warning
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.explain_analyze_mode = !ws.explain_analyze_mode;
                                            cx.notify();
                                        }))
                                        .child("Analyze"),
                                )
                            })
                            .child(jb_hairline_v(cx))
                            .child(
                                h_flex()
                                    .id("tx-mode-toggle")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(if !auto_commit && supports_tx {
                                        tokens.rail_active_bg
                                    } else {
                                        cx.theme().transparent
                                    })
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .tooltip(|_, cx| {
                                        JbTooltip::build(
                                            "Toggle Transaction Mode (Auto / Manual)",
                                            None,
                                            cx,
                                        )
                                    })
                                    .text_size(px(11.))
                                    .text_color(if has_uncommitted_tx {
                                        cx.theme().warning
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.toggle_auto_commit(window, cx);
                                    }))
                                    .child(if !supports_tx || auto_commit {
                                        "Tx: Auto"
                                    } else if in_open_tx {
                                        "Tx: Manual ●"
                                    } else {
                                        "Tx: Manual"
                                    }),
                            )
                            .when(in_open_tx, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "tx-commit-btn",
                                        UiIcon::Commit,
                                        13.,
                                        false,
                                        Some(tokens.run_green),
                                        "Commit Transaction",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.commit_manual_transaction(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "tx-rollback-btn",
                                        UiIcon::Rollback,
                                        13.,
                                        false,
                                        Some(tokens.stop_red),
                                        "Rollback Transaction",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.rollback_manual_transaction(window, cx);
                                        },
                                    )),
                                )
                            })
                            .when(has_databases || has_schemas, |row| {
                                row.child(jb_hairline_v(cx))
                            })
                            .child(
                                h_flex()
                                    .id("toolbar-tab-conn-dropdown")
                                    .h(px(22.))
                                    .gap_1()
                                    .items_center()
                                    .px_1p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(
                                        if matches!(
                                            self.active_popover,
                                            Some(ActivePopover::TabConnectionDropdown(tid, _))
                                                if tid == tab_id_for_toolbar
                                        ) {
                                            tokens.rail_active_bg
                                        } else {
                                            cx.theme().transparent
                                        },
                                    )
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                            if matches!(
                                                ws.active_popover,
                                                Some(ActivePopover::TabConnectionDropdown(tid, _))
                                                    if tid == tab_id_for_toolbar
                                            ) {
                                                ws.active_popover = None;
                                            } else {
                                                ws.active_popover = Some(
                                                    ActivePopover::TabConnectionDropdown(
                                                        tab_id_for_toolbar,
                                                        ev.position,
                                                    ),
                                                );
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().foreground)
                                            .max_w(px(120.))
                                            .truncate()
                                            .child(tab_conn_label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child("▾"),
                                    ),
                            )
                            .when(has_databases, |row| {
                                row.child(
                                    h_flex()
                                        .id("toolbar-database-dropdown")
                                        .h(px(22.))
                                        .gap_1()
                                        .items_center()
                                        .px_1p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(
                                            if matches!(
                                                self.active_popover,
                                                Some(ActivePopover::DatabaseDropdown(_))
                                            ) {
                                                tokens.rail_active_bg
                                            } else {
                                                cx.theme().transparent
                                            },
                                        )
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                                if matches!(
                                                    ws.active_popover,
                                                    Some(ActivePopover::DatabaseDropdown(_))
                                                ) {
                                                    ws.active_popover = None;
                                                } else {
                                                    ws.active_popover =
                                                        Some(ActivePopover::DatabaseDropdown(
                                                            ev.position,
                                                        ));
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Database,
                                            11.,
                                            cx.theme().primary,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .child(db_label.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child("▾"),
                                        ),
                                )
                            })
                            .when(has_schemas, |row| {
                                row.child(
                                    h_flex()
                                        .id("toolbar-schema-dropdown")
                                        .h(px(22.))
                                        .gap_1()
                                        .items_center()
                                        .px_1p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(
                                            if matches!(
                                                self.active_popover,
                                                Some(ActivePopover::TabSchemaDropdown(tid, _))
                                                    if tid == tab_id_for_toolbar
                                            ) {
                                                tokens.rail_active_bg
                                            } else {
                                                cx.theme().transparent
                                            },
                                        )
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                                if matches!(
                                                    ws.active_popover,
                                                    Some(ActivePopover::TabSchemaDropdown(tid, _))
                                                        if tid == tab_id_for_toolbar
                                                ) {
                                                    ws.active_popover = None;
                                                } else {
                                                    ws.active_popover = Some(
                                                        ActivePopover::TabSchemaDropdown(
                                                            tab_id_for_toolbar,
                                                            ev.position,
                                                        ),
                                                    );
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Schema,
                                            11.,
                                            cx.theme().info,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .child(schema_label.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child("▾"),
                                        ),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(stmt_run_strip)
                            .child(
                                h_flex()
                                    .id("refactor-rename")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.open_rename_symbol_modal(window, cx);
                                    }))
                                    .tooltip({
                                        let sc = self.shortcut(ShortcutId::RenameSymbol);
                                        move |_, cx| {
                                            JbTooltip::build(
                                                "Rename SQL Symbol",
                                                Some(sc.clone()),
                                                cx,
                                            )
                                        }
                                    })
                                    .child("Rename"),
                            )
                            .child(
                                h_flex()
                                    .id("refactor-expand-star")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.refactor_expand_select_star(window, cx);
                                    }))
                                    .tooltip({
                                        let sc = self.shortcut(ShortcutId::ExpandSelectStar);
                                        move |_, cx| {
                                            JbTooltip::build(
                                                "Expand SELECT *",
                                                Some(sc.clone()),
                                                cx,
                                            )
                                        }
                                    })
                                    .child("Expand *"),
                            )
                            .child(
                                h_flex()
                                    .id("refactor-qualify")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.refactor_qualify_columns(window, cx);
                                    }))
                                    .tooltip({
                                        let sc = self.shortcut(ShortcutId::QualifyColumns);
                                        move |_, cx| {
                                            JbTooltip::build(
                                                "Qualify Columns",
                                                Some(sc.clone()),
                                                cx,
                                            )
                                        }
                                    })
                                    .child("Qualify"),
                            )
                            .child(
                                h_flex()
                                    .id("refactor-cte")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.refactor_extract_cte(window, cx);
                                    }))
                                    .tooltip({
                                        let sc = self.shortcut(ShortcutId::ExtractCte);
                                        move |_, cx| {
                                            JbTooltip::build(
                                                "Extract Subquery to CTE",
                                                Some(sc.clone()),
                                                cx,
                                            )
                                        }
                                    })
                                    .child("→ CTE"),
                            )
                            .child(jb_hairline_v(cx))
                            .child(
                                jb_icon_btn(
                                    "split-editor-btn",
                                    UiIcon::Split,
                                    13.,
                                    self.split_editor_tab_id.is_some(),
                                    None,
                                    "Split Editor",
                                    None,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.toggle_split_editor(window, cx);
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "format-sql-btn",
                                    UiIcon::Format,
                                    13.,
                                    false,
                                    None,
                                    "Format SQL",
                                    Some(self.shortcut(ShortcutId::FormatSql)),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.format_active_sql(window, cx);
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "save-script-btn",
                                    UiIcon::Save,
                                    13.,
                                    false,
                                    None,
                                    "Save SQL Script",
                                    Some(self.shortcut(ShortcutId::SaveScript)),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.save_active_tab_script(window, cx);
                                    },
                                )),
                            ),
                    )
                    .into_any_element()
            })
            .when(self.show_find_bar, |this| {
                this.child(self.render_find_replace_bar(cx))
            })
            .when(self.show_quick_fix_menu, |this| {
                this.child(self.render_quick_fix_bar(cx))
            })
            .when(!active_tab.safety_warnings.is_empty(), |this| {
                let warning_text = active_tab
                    .safety_warnings
                    .iter()
                    .map(SafetyWarning::message)
                    .collect::<Vec<_>>()
                    .join(" · ");
                this.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1()
                        .bg(cx.theme().warning)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().background)
                        .child(format!("⚠ Safety notice: {warning_text}")),
                )
            })
            .child({
                let primary_pane = div()
                    .id("sql-editor-surface")
                    .size_full()
                    .p_1()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                            if ws.split_pane_focus != SplitPaneFocus::Primary {
                                ws.split_pane_focus = SplitPaneFocus::Primary;
                            }
                            let hit = primary_ed_handle.read(cx).hit_test(ev.position);
                            if let Some(gpui_kit::component::input::InputHit {
                                area:
                                    gpui_kit::component::input::InputHitArea::Gutter {
                                        column: Some(gpui_kit::component::input::GutterColumn::Icons),
                                        ..
                                    },
                                row: Some(row),
                                spacer: false,
                                ..
                            }) = hit
                            {
                                let sql = primary_ed_handle.read(cx).value().to_string();
                                if let Some(tab) = ws.tabs.get(primary_tab_idx) {
                                    let ranges = tab.statement_ranges_cached(&sql, primary_engine);
                                    if let Some(stmt) =
                                        crate::tabs::statement_at_start_line(&sql, &ranges, row)
                                    {
                                        ws.execute_statements_in_tab(
                                            primary_tab_idx,
                                            vec![stmt],
                                            cx,
                                        );
                                        cx.stop_propagation();
                                    }
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                            ws.active_popover = Some(ActivePopover::EditorContext(ev.position));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        Editor::new(&active_tab.editor_state)
                            .bordered(false)
                            .h(relative(1.))
                            .text_size(px(self.editor_font_size))
                            .gutter_style(GutterStyle::default().with_line_number_font_size(px(
                                (self.editor_font_size - 1.0).max(9.0),
                            ))),
                    );

                if let Some((split_idx, split_id, split_title, split_ed)) = split_tab_editor {
                    let split_engine = resolve_tab_engine(
                        self.tabs[split_idx].connection_id,
                        &self.connections,
                        self.active_engine(),
                    );
                    let split_ed_for_click = split_ed.clone();
                    let orient_icon = if split_orientation == SplitOrientation::Horizontal {
                        "⇅"
                    } else {
                        "⇄"
                    };
                    let secondary_pane = v_flex()
                        .size_full()
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .w_full()
                                .px_2()
                                .py_0p5()
                                .justify_between()
                                .items_center()
                                .bg(cx.theme().sidebar)
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(if !primary_is_focused {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if !primary_is_focused {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(format!("Split · {split_title}")),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Button::new("toggle-split-orientation")
                                                .ghost()
                                                .xsmall()
                                                .label(orient_icon)
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.split_orientation = match ws.split_orientation {
                                                        SplitOrientation::Horizontal => {
                                                            SplitOrientation::Vertical
                                                        }
                                                        SplitOrientation::Vertical => {
                                                            SplitOrientation::Horizontal
                                                        }
                                                    };
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("close-split-editor")
                                                .ghost()
                                                .xsmall()
                                                .label("×")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.split_editor_tab_id = None;
                                                    ws.split_pane_focus = SplitPaneFocus::Primary;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("sql-split-editor-surface")
                                .flex_1()
                                .w_full()
                                .p_1()
                                .overflow_hidden()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                        ws.split_pane_focus = SplitPaneFocus::Secondary;
                                        let hit = split_ed_for_click.read(cx).hit_test(ev.position);
                                        if let Some(gpui_kit::component::input::InputHit {
                                            area:
                                                gpui_kit::component::input::InputHitArea::Gutter {
                                                    column:
                                                        Some(
                                                            gpui_kit::component::input::GutterColumn::Icons,
                                                        ),
                                                    ..
                                                },
                                            row: Some(row),
                                            spacer: false,
                                            ..
                                        }) = hit
                                            && let Some(sidx) = ws.tab_idx_by_id(split_id)
                                        {
                                            let sql =
                                                split_ed_for_click.read(cx).value().to_string();
                                            let ranges = ws.tabs[sidx]
                                                .statement_ranges_cached(&sql, split_engine);
                                            if let Some(stmt) =
                                                crate::tabs::statement_at_start_line(
                                                    &sql, &ranges, row,
                                                )
                                            {
                                                ws.execute_statements_in_tab(
                                                    sidx,
                                                    vec![stmt],
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            }
                                        }
                                    }),
                                )
                                .child(
                                    Editor::new(&split_ed)
                                        .bordered(false)
                                        .h(relative(1.))
                                        .text_size(px(self.editor_font_size))
                                        .gutter_style(
                                            GutterStyle::default().with_line_number_font_size(px(
                                                (self.editor_font_size - 1.0).max(9.0),
                                            )),
                                        ),
                                ),
                        );

                    let group = if split_orientation == SplitOrientation::Horizontal {
                        h_resizable("editor-split-group-h")
                    } else {
                        v_resizable("editor-split-group-v")
                    };
                    div()
                        .flex_1()
                        .w_full()
                        .overflow_hidden()
                        .child(
                            group
                                .with_state(&self.split_resizable_state)
                                .child(
                                    resizable_panel()
                                        .size_range(px(140.)..px(2400.))
                                        .child(primary_pane),
                                )
                                .child(
                                    resizable_panel()
                                        .size_range(px(140.)..px(2400.))
                                        .child(secondary_pane),
                                ),
                        )
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .w_full()
                        .overflow_hidden()
                        .child(primary_pane)
                        .into_any_element()
                }
            })
            // 3. 22px JetBrains Editor Breadcrumb Bar
            .child(
                h_flex()
                    .w_full()
                    .h(px(22.))
                    .px_2p5()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().background)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(breadcrumb_parts.join("  ›  ")),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(if stmt_count == 1 {
                                format!("1 statement · {} Run", self.shortcut(ShortcutId::RunQuery))
                            } else {
                                format!(
                                    "{stmt_count} statements · {} Run · {} Script",
                                    self.shortcut(ShortcutId::RunQuery),
                                    self.shortcut(ShortcutId::RunScript)
                                )
                            }),
                    ),
            )
    }

    pub(super) fn render_history_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let running_tabs: Vec<(Uuid, RunningQueryInfo)> = self
            .tabs
            .iter()
            .filter(|t| t.connection_id == self.active_connection_id && t.is_running)
            .filter_map(|t| t.running_query.clone().map(|info| (t.id, info)))
            .collect();

        let mut rows = v_flex().w_full().gap_1p5().p_2();

        for (tab_id, running) in &running_tabs {
            let elapsed_sec = running.started_at.elapsed().as_secs_f32();
            let elapsed_label = if elapsed_sec < 1.0 {
                format!("{} ms", running.started_at.elapsed().as_millis())
            } else {
                format!("{elapsed_sec:.1}s")
            };
            let snippet: String = running
                .sql
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let stop_tab_id = *tab_id;
            rows = rows.child(
                h_flex()
                    .id(SharedString::from(format!("hist-running-{tab_id}")))
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().warning.opacity(0.14))
                    .border_1()
                    .border_color(cx.theme().warning.opacity(0.65))
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .overflow_hidden()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(cx.theme().warning)
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().background)
                                            .child(format!("● RUNNING · {elapsed_label}")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(snippet),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · {} · Executing query...",
                                        running.engine.display_name(),
                                        running.connection_name
                                    )),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("hist-stop-{tab_id}")))
                            .danger()
                            .small()
                            .label("■ Stop")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.cancel_query_for_tab(stop_tab_id, cx);
                            })),
                    ),
            );
        }

        if self.history_entries.is_empty() && running_tabs.is_empty() {
            rows = rows.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching queries in history yet."),
            );
        } else {
            for item in
                self.history_entries
                    .iter()
                    .filter(|item| match self.history_status_filter {
                        crate::workspace::HistoryStatusFilter::All => true,
                        crate::workspace::HistoryStatusFilter::Succeeded => item.succeeded,
                        crate::workspace::HistoryStatusFilter::Failed => !item.succeeded,
                    })
            {
                let entry_id = item.id;
                let entry_for_dblclick = item.clone();
                let sql_run = item.sql.clone();
                let sql_insert = item.sql.clone();
                let snippet: String = item
                    .sql
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let meta = if item.succeeded {
                    format!(
                        "{} · {} · {} ms · {} rows",
                        item.engine.display_name(),
                        item.connection_name,
                        item.elapsed_ms,
                        item.row_count.unwrap_or(0)
                    )
                } else {
                    format!(
                        "{} · {} · ERROR: {}",
                        item.engine.display_name(),
                        item.connection_name,
                        item.error_message.as_deref().unwrap_or("failed")
                    )
                };

                rows = rows.child(
                    h_flex()
                        .id(SharedString::from(format!("hist-{}", item.id)))
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                            if ev.click_count() >= 2 {
                                ws.open_history_detail_modal(
                                    entry_for_dblclick.clone(),
                                    window,
                                    cx,
                                );
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                ws.active_popover =
                                    Some(ActivePopover::HistoryContext(entry_id, ev.position));
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .overflow_hidden()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(snippet),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if item.succeeded {
                                            cx.theme().muted_foreground
                                        } else {
                                            cx.theme().danger
                                        })
                                        .truncate()
                                        .child(meta),
                                ),
                        )
                        .child(
                            h_flex()
                                .id(SharedString::from(format!("hist-actions-{}", item.id)))
                                .gap_1()
                                .flex_shrink_0()
                                .items_center()
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "hist-insert-{}",
                                        item.id
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .label("Insert")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        let ed = ws.active_tab().editor_state.clone();
                                        ed.update(cx, |state, cx| {
                                            let cur = state.value().to_string();
                                            let next = if cur.trim().is_empty() {
                                                sql_insert.clone()
                                            } else {
                                                format!("{}\n\n{}", cur.trim_end(), sql_insert)
                                            };
                                            state.set_value(next, window, cx);
                                        });
                                        ws.status_notice = Some(
                                            "Inserted history query into active console".into(),
                                        );
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "hist-run-{}",
                                        item.id
                                    )))
                                    .primary()
                                    .xsmall()
                                    .label("▶ Run")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.open_sql_in_new_tab(
                                            "history_query.sql",
                                            sql_run.clone(),
                                            window,
                                            cx,
                                        );
                                        ws.execute_statements_in_active_tab(
                                            vec![sql_run.clone()],
                                            cx,
                                        );
                                    })),
                                )
                                .child(
                                    jb_icon_btn(
                                        SharedString::from(format!("hist-del-{}", item.id)),
                                        UiIcon::Minus,
                                        12.,
                                        false,
                                        Some(cx.theme().danger),
                                        "Delete History Entry",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |ws, _, _, cx| {
                                            ws.delete_history_entry(entry_id, cx);
                                        },
                                    )),
                                ),
                        ),
                );
            }
        }

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.history_search_input).small()),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(
                                Button::new("hist-flt-all")
                                    .xsmall()
                                    .when(
                                        self.history_status_filter
                                            == crate::workspace::HistoryStatusFilter::All,
                                        |b| b.primary(),
                                    )
                                    .when(
                                        self.history_status_filter
                                            != crate::workspace::HistoryStatusFilter::All,
                                        |b| b.ghost(),
                                    )
                                    .label("All")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.history_status_filter =
                                            crate::workspace::HistoryStatusFilter::All;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hist-flt-ok")
                                    .xsmall()
                                    .when(
                                        self.history_status_filter
                                            == crate::workspace::HistoryStatusFilter::Succeeded,
                                        |b| b.primary(),
                                    )
                                    .when(
                                        self.history_status_filter
                                            != crate::workspace::HistoryStatusFilter::Succeeded,
                                        |b| b.ghost(),
                                    )
                                    .label("Ok")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.history_status_filter =
                                            crate::workspace::HistoryStatusFilter::Succeeded;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hist-flt-err")
                                    .xsmall()
                                    .when(
                                        self.history_status_filter
                                            == crate::workspace::HistoryStatusFilter::Failed,
                                        |b| b.primary(),
                                    )
                                    .when(
                                        self.history_status_filter
                                            != crate::workspace::HistoryStatusFilter::Failed,
                                        |b| b.ghost(),
                                    )
                                    .label("Errors")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.history_status_filter =
                                            crate::workspace::HistoryStatusFilter::Failed;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Button::new("hist-clear")
                            .ghost()
                            .small()
                            .label("Clear")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                let conn_id = ws.active_connection_id;
                                let conn_name = ws
                                    .active_entry()
                                    .map(|e| e.config.name.clone())
                                    .unwrap_or_else(|| "connection".to_string());
                                let _ = ws.store.clear_history_for_connection(conn_id);
                                ws.history_entries.clear();
                                ws.status_notice =
                                    Some(format!("Cleared query history for {conn_name}"));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("history-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .into_any_element()
    }

    pub(super) fn start_rename_tab(
        &mut self,
        tab_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(title) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.title.clone())
        else {
            return;
        };
        self.renaming_tab_id = Some(tab_id);
        self.tab_rename_input.update(cx, |inp, cx| {
            inp.set_value(title, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn start_rename_result_tab(
        &mut self,
        result_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current_label) = self
            .active_tab()
            .results
            .iter()
            .find(|r| r.id == result_id)
            .map(|r| r.label.clone())
        else {
            return;
        };
        self.renaming_result_id = Some(result_id);
        self.result_rename_input.update(cx, |inp, cx| {
            inp.set_value(current_label, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn render_result_tab_context_menu(
        &self,
        result_id: Uuid,
        ridx: usize,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_pinned = self
            .active_tab()
            .results
            .get(ridx)
            .is_some_and(|r| r.pinned);
        let menu = popover_card("result-tab-ctx-menu", pos, px(190.), px(120.), viewport, cx)
            .child(
                popover_item(
                    "ctx-res-rename",
                    Some(UiIcon::Edit),
                    "Rename Result Tab…",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.start_rename_result_tab(result_id, window, cx);
                })),
            )
            .child(
                popover_item(
                    "ctx-res-pin",
                    Some(if is_pinned {
                        UiIcon::PinFilled
                    } else {
                        UiIcon::Pin
                    }),
                    if is_pinned { "Unpin Tab" } else { "Pin Tab" },
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    if let Some(pinned) = ws.active_tab_mut().toggle_pin_result(ridx) {
                        ws.status_notice = Some(if pinned {
                            "Pinned result tab (preserved across new runs)".into()
                        } else {
                            "Unpinned result tab".into()
                        });
                    }
                    cx.notify();
                })),
            )
            .when(!is_pinned, |m| {
                m.child(popover_divider(cx)).child(
                    popover_item(
                        "ctx-res-close",
                        Some(UiIcon::Close),
                        "Close Tab",
                        None,
                        true,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.active_tab_mut().close_result_tab(ridx);
                        ws.active_tab().sync_active_result_to_table(cx);
                        cx.notify();
                    })),
                )
            });

        div()
            .id("result-tab-ctx-backdrop")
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

    pub(super) fn duplicate_tab(
        &mut self,
        tab_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((title, sql)) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| (t.title.clone(), t.editor_state.read(cx).value().to_string()))
        else {
            return;
        };
        let copy_title = duplicate_tab_title(&title);
        self.open_sql_in_new_tab(&copy_title, sql, window, cx);
    }

    pub(super) fn close_other_tabs(&mut self, keep_tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(conn_id) = self
            .tabs
            .iter()
            .find(|t| t.id == keep_tab_id)
            .map(|t| t.connection_id)
        else {
            return;
        };
        self.tabs
            .retain(|t| t.connection_id != conn_id || t.id == keep_tab_id || t.pinned);
        if let Some(new_idx) = self.tabs.iter().position(|t| t.id == keep_tab_id) {
            self.active_tab_idx = new_idx;
            self.active_tab_by_conn.insert(conn_id, keep_tab_id);
        }
        if self
            .split_editor_tab_id
            .is_some_and(|sid| !self.tabs.iter().any(|t| t.id == sid))
        {
            self.split_editor_tab_id = None;
        }
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    pub(super) fn close_tabs_to_right(&mut self, pivot_tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(pivot_pos) = self.tabs.iter().position(|t| t.id == pivot_tab_id) else {
            return;
        };
        let conn_id = self.tabs[pivot_pos].connection_id;
        let to_remove: HashSet<Uuid> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| *i > pivot_pos && t.connection_id == conn_id && !t.pinned)
            .map(|(_, t)| t.id)
            .collect();
        if to_remove.is_empty() {
            return;
        }
        let prev_active_id = self.tabs.get(self.active_tab_idx).map(|t| t.id);
        self.tabs.retain(|t| !to_remove.contains(&t.id));
        if let Some(idx) = prev_active_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
            .or_else(|| self.tabs.iter().position(|t| t.id == pivot_tab_id))
        {
            self.active_tab_idx = idx;
            let active_id = self.tabs[idx].id;
            self.active_tab_by_conn.insert(conn_id, active_id);
        }
        if self
            .split_editor_tab_id
            .is_some_and(|sid| !self.tabs.iter().any(|t| t.id == sid))
        {
            self.split_editor_tab_id = None;
        }
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    pub(super) fn render_editor_context_menu(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu = popover_card("editor-ctx-card", pos, px(250.), px(420.), viewport, cx)
            .child(
                popover_item(
                    "ed-ctx-run",
                    Some(UiIcon::Play),
                    "Run Statement",
                    Some(self.shortcut(ShortcutId::RunQuery)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.run_active_tab_smart(cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-run-all",
                    Some(UiIcon::PlayAll),
                    "Run Full Script",
                    Some(self.shortcut(ShortcutId::RunScript)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.run_active_tab_full_script(cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-explain",
                    Some(UiIcon::Explain),
                    "Explain Query Plan",
                    Some(self.shortcut(ShortcutId::ExplainQuery)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.explain_active_query_with_mode(false, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-explain-analyze",
                    Some(UiIcon::Explain),
                    "Explain Analyze (Executes Query)",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.explain_active_query_with_mode(true, cx);
                })),
            )
            .when(self.ai_enabled, |menu| {
                menu.child(
                    popover_item(
                        "ed-ctx-ai-explain",
                        Some(UiIcon::AiSpark),
                        "Explain / Optimize with AI",
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.ai_explain_active_plan_or_query(cx);
                    })),
                )
            })
            .child(popover_divider(cx))
            .child(
                popover_item(
                    "ed-ctx-cut",
                    None,
                    "Cut",
                    Some(self.shortcut(ShortcutId::Cut)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.active_tab()
                        .editor_state
                        .update(cx, |ed, cx| ed.focus(window, cx));
                    window.dispatch_action(Box::new(gpui_kit::component::input::Cut), cx);
                    cx.notify();
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-copy",
                    Some(UiIcon::Copy),
                    "Copy",
                    Some(self.shortcut(ShortcutId::Copy)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    let sel = ws
                        .active_tab()
                        .editor_state
                        .read(cx)
                        .selected_text()
                        .to_string();
                    if !sel.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(sel));
                    } else {
                        let full = ws.active_tab().editor_state.read(cx).value().to_string();
                        cx.write_to_clipboard(ClipboardItem::new_string(full));
                    }
                    ws.active_tab()
                        .editor_state
                        .update(cx, |ed, cx| ed.focus(window, cx));
                    ws.status_notice = Some("Copied SQL to clipboard".to_string());
                    cx.notify();
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-paste",
                    None,
                    "Paste",
                    Some(self.shortcut(ShortcutId::Paste)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.active_tab()
                        .editor_state
                        .update(cx, |ed, cx| ed.focus(window, cx));
                    window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
                    cx.notify();
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-select-all",
                    None,
                    "Select All",
                    Some(self.shortcut(ShortcutId::SelectAll)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.active_tab()
                        .editor_state
                        .update(cx, |ed, cx| ed.focus(window, cx));
                    window.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx);
                    cx.notify();
                })),
            )
            .child(popover_divider(cx))
            .child(
                popover_item(
                    "ed-ctx-format",
                    Some(UiIcon::Format),
                    "Format SQL",
                    Some(self.shortcut(ShortcutId::FormatSql)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.format_active_sql(window, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-goto-def",
                    Some(UiIcon::ExternalLink),
                    "Go to Definition",
                    Some(self.shortcut(ShortcutId::GoToDefinition)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.go_to_definition_at_cursor(window, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-find-usages",
                    Some(UiIcon::Search),
                    "Find Usages",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.find_usages_at_cursor(cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-rename",
                    Some(UiIcon::Edit),
                    "Rename Symbol…",
                    Some(self.shortcut(ShortcutId::RenameSymbol)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.open_rename_symbol_modal(window, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-next-occurrence",
                    None,
                    "Add Next Occurrence",
                    Some(self.shortcut(ShortcutId::SelectNextOccurrence)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.select_next_occurrence_in_editor(window, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-match-bracket",
                    None,
                    "Jump to Matching Bracket",
                    Some(self.shortcut(ShortcutId::JumpToMatchingBracket)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.jump_to_matching_bracket_in_editor(window, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-fold-all",
                    Some(UiIcon::CollapseAll),
                    "Fold All Regions",
                    Some(self.shortcut(ShortcutId::FoldAll)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.fold_all_sql(cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-unfold-all",
                    None,
                    "Unfold All Regions",
                    Some(self.shortcut(ShortcutId::UnfoldAll)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.unfold_all_sql(cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-expand",
                    None,
                    "Expand SELECT *",
                    Some(self.shortcut(ShortcutId::ExpandSelectStar)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.refactor_expand_select_star(window, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-qualify",
                    None,
                    "Qualify Columns",
                    Some(self.shortcut(ShortcutId::QualifyColumns)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.refactor_qualify_columns(window, cx);
                })),
            )
            .child(
                popover_item(
                    "ed-ctx-cte",
                    None,
                    "Extract Subquery to CTE",
                    Some(self.shortcut(ShortcutId::ExtractCte)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.refactor_extract_cte(window, cx);
                })),
            )
            .child(popover_divider(cx))
            .child(
                popover_item(
                    "ed-ctx-save",
                    Some(UiIcon::Save),
                    "Save SQL Script",
                    Some(self.shortcut(ShortcutId::SaveScript)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.save_active_tab_script(window, cx);
                })),
            );

        div()
            .id("editor-ctx-backdrop")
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

    pub(super) fn render_tab_context_menu(
        &self,
        tab_id: Uuid,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some((tab_idx, tab)) = self.tabs.iter().enumerate().find(|(_, t)| t.id == tab_id)
        else {
            return div().id("tab-ctx-empty");
        };
        let conn_id = tab.connection_id;
        let is_pinned = tab.pinned;
        let conn_tabs: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.connection_id == conn_id)
            .map(|(i, _)| i)
            .collect();
        let can_close = conn_tabs.len() > 1 && !is_pinned;
        let has_right = conn_tabs.iter().any(|&i| i > tab_idx);

        let mut menu = popover_card("tab-ctx-card", pos, px(225.), px(280.), viewport, cx)
            .child(
                popover_item(
                    "tab-ctx-pin",
                    Some(if is_pinned {
                        UiIcon::PinFilled
                    } else {
                        UiIcon::Pin
                    }),
                    if is_pinned { "Unpin Tab" } else { "Pin Tab" },
                    Some(self.shortcut(ShortcutId::TogglePinTab)),
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.toggle_pin_editor_tab(tab_id, cx);
                })),
            )
            .child(
                popover_item(
                    "tab-ctx-rename",
                    Some(UiIcon::Edit),
                    "Rename Tab",
                    Some(SharedString::from("2× Click")),
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.start_rename_tab(tab_id, window, cx);
                })),
            )
            .child(
                popover_item(
                    "tab-ctx-duplicate",
                    Some(UiIcon::Duplicate),
                    "Duplicate Tab",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.duplicate_tab(tab_id, window, cx);
                })),
            )
            .child(
                popover_item(
                    "tab-ctx-move-left",
                    Some(UiIcon::ChevronLeft),
                    "Move Tab Left",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.move_editor_tab(tab_id, -1, cx);
                })),
            )
            .child(
                popover_item(
                    "tab-ctx-move-right",
                    Some(UiIcon::ChevronRight),
                    "Move Tab Right",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.move_editor_tab(tab_id, 1, cx);
                })),
            )
            .child(
                popover_item(
                    "tab-ctx-new",
                    Some(UiIcon::Plus),
                    "New SQL Console",
                    Some(self.shortcut(ShortcutId::NewTab)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.new_console_tab(window, cx);
                })),
            );

        if can_close {
            menu = menu
                .child(popover_divider(cx))
                .child(
                    popover_item(
                        "tab-ctx-close",
                        Some(UiIcon::Close),
                        "Close Tab",
                        Some(self.shortcut(ShortcutId::CloseTab)),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.close_tab(tab_idx, cx);
                    })),
                )
                .child(
                    popover_item(
                        "tab-ctx-close-others",
                        None,
                        "Close Other Tabs",
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.close_other_tabs(tab_id, cx);
                    })),
                );
            if has_right {
                menu = menu.child(
                    popover_item(
                        "tab-ctx-close-right",
                        None,
                        "Close Tabs to the Right",
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.close_tabs_to_right(tab_id, cx);
                    })),
                );
            }
        }

        div()
            .id("tab-ctx-backdrop")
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

    pub(super) fn delete_history_entry(&mut self, entry_id: i64, cx: &mut Context<Self>) {
        let _ = self.store.delete_history_entry(entry_id);
        self.history_entries.retain(|e| e.id != entry_id);
        if self
            .history_detail_entry
            .as_ref()
            .is_some_and(|e| e.id == entry_id)
        {
            self.history_detail_entry = None;
        }
        self.status_notice = Some("Deleted query history entry".to_string());
        cx.notify();
    }

    pub(super) fn open_history_detail_modal(
        &mut self,
        entry: QueryHistoryEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        let sql = entry.sql.clone();
        self.history_detail_editor.update(cx, |ed, cx| {
            ed.set_value(sql, window, cx);
        });
        self.history_detail_entry = Some(entry);
        cx.notify();
    }

    pub(super) fn render_history_context_menu(
        &self,
        entry_id: i64,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(entry) = self
            .history_entries
            .iter()
            .find(|e| e.id == entry_id)
            .cloned()
        else {
            return div().id("hist-ctx-empty");
        };
        let sql_open = entry.sql.clone();
        let sql_copy = entry.sql.clone();
        let entry_for_details = entry.clone();

        let menu = popover_card("hist-ctx-card", pos, px(225.), px(160.), viewport, cx)
            .child(
                popover_item(
                    "hist-ctx-open-console",
                    Some(UiIcon::ExternalLink),
                    "Open in New Console",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.open_sql_in_new_tab("history_query.sql", sql_open.clone(), window, cx);
                    ws.bottom_tab = BottomTab::Output;
                    ws.status_notice =
                        Some("Opened history query in a new SQL console".to_string());
                    cx.notify();
                })),
            )
            .child(
                popover_item(
                    "hist-ctx-details",
                    Some(UiIcon::History),
                    "Show Details / Console Log…",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    ws.open_history_detail_modal(entry_for_details.clone(), window, cx);
                })),
            )
            .child(
                popover_item(
                    "hist-ctx-copy",
                    Some(UiIcon::Copy),
                    "Copy SQL",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(sql_copy.clone()));
                    ws.status_notice = Some("Copied query SQL to clipboard".to_string());
                    cx.notify();
                })),
            )
            .child(popover_divider(cx))
            .child(
                popover_item(
                    "hist-ctx-delete",
                    Some(UiIcon::Trash),
                    "Delete Entry",
                    None,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.delete_history_entry(entry_id, cx);
                })),
            );

        div()
            .id("hist-ctx-backdrop")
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

    pub(super) fn render_history_detail_modal(
        &self,
        entry: &QueryHistoryEntry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entry_id = entry.id;
        let sql_open = entry.sql.clone();
        let sql_copy = entry.sql.clone();
        let console_log = if entry.succeeded {
            format!(
                "[OK] Executed on {} ({})\nTimestamp: {}\nDuration:  {} ms\nRows:      {}",
                entry.connection_name,
                entry.engine.display_name(),
                entry.executed_at,
                entry.elapsed_ms,
                entry.row_count.unwrap_or(0)
            )
        } else {
            format!(
                "[ERROR] Execution failed on {} ({})\nTimestamp: {}\nDuration:  {} ms\n\nError Log:\n{}",
                entry.connection_name,
                entry.engine.display_name(),
                entry.executed_at,
                entry.elapsed_ms,
                entry
                    .error_message
                    .as_deref()
                    .unwrap_or("Unknown execution error")
            )
        };

        v_flex()
            .id("hist-detail-card")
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
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(render_engine_icon(entry.engine, 16.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if entry.succeeded {
                                cx.theme().muted_foreground
                            } else {
                                cx.theme().danger
                            })
                            .child(format!(
                                "{} · {} · {} ms · {}",
                                entry.engine.display_name(),
                                entry.executed_at,
                                entry.elapsed_ms,
                                if entry.succeeded {
                                    format!("{} rows", entry.row_count.unwrap_or(0))
                                } else {
                                    "FAILED".to_string()
                                }
                            )),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .p_4()
                    .gap_2p5()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("SQL QUERY"),
                    )
                    .child(
                        div().flex_1().w_full().overflow_hidden().child(
                            Editor::new(&self.history_detail_editor)
                                .readonly(true)
                                .bordered(true)
                                .h(relative(1.)),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("CONSOLE LOG"),
                    )
                    .child({
                        let tokens = DataGripTokens::for_theme(cx);
                        div()
                            .id("hist-detail-log-box")
                            .w_full()
                            .h(px(120.))
                            .p_2p5()
                            .rounded_md()
                            .bg(if entry.succeeded {
                                cx.theme().sidebar
                            } else {
                                tokens.error_bg
                            })
                            .border_1()
                            .border_color(if entry.succeeded {
                                cx.theme().border
                            } else {
                                tokens.error_border
                            })
                            .overflow_y_scroll()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .text_color(if entry.succeeded {
                                cx.theme().foreground
                            } else {
                                tokens.error_fg
                            })
                            .child(console_log)
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("hist-detail-delete")
                            .danger()
                            .small()
                            .label("Delete Entry")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.delete_history_entry(entry_id, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("hist-detail-copy")
                                    .secondary()
                                    .small()
                                    .label("Copy SQL")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            sql_copy.clone(),
                                        ));
                                        ws.status_notice =
                                            Some("Copied query SQL to clipboard".into());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hist-detail-open-console")
                                    .primary()
                                    .small()
                                    .label("Open in New Console")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.history_detail_entry = None;
                                        ws.open_sql_in_new_tab(
                                            "history_query.sql",
                                            sql_open.clone(),
                                            window,
                                            cx,
                                        );
                                        ws.bottom_tab = BottomTab::Output;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    pub(super) fn clear_editor_find_highlights(&mut self, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            if let Some(d) = tab.find_decorations.take() {
                d.clear(cx);
            }
            if let Some(r) = tab.find_ruler_decorations.take() {
                r.clear(cx);
            }
        }
    }

    pub(super) fn sync_editor_find_highlights(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.show_find_bar {
            self.clear_editor_find_highlights(cx);
            return;
        }
        let query = self.find_input.read(cx).value().to_string();
        let tab_idx = self.active_tab_idx;
        if tab_idx >= self.tabs.len() {
            return;
        }
        let sql = self.tabs[tab_idx].editor_state.read(cx).value().to_string();
        let scope = self
            .find_opts
            .in_selection
            .then(|| self.find_selection_scope.clone())
            .flatten();
        let matches =
            crate::find_replace::find_matches(&sql, &query, &self.find_opts, scope.clone())
                .unwrap_or_default();
        let active_idx = self
            .find_active_idx
            .map(|i| i.min(matches.len().saturating_sub(1)));

        let match_bg = cx.theme().warning.opacity(0.28);
        let active_bg = cx.theme().primary.opacity(0.38);
        let active_frame = cx.theme().primary;
        let scope_frame = cx.theme().muted_foreground.opacity(0.5);
        let ruler_color = cx.theme().warning.opacity(0.85);

        let mut decs = Vec::with_capacity(matches.len() + 2);
        let mut ruler = Vec::with_capacity(matches.len());
        if let Some(ref s) = scope
            && s.start < s.end
            && s.end <= sql.len()
        {
            decs.push(
                gpui_kit::component::input::RangeDecoration::new(s.clone())
                    .with_style(gpui_kit::component::input::RangeDecorationStyle::Frame)
                    .with_color(scope_frame),
            );
        }
        for (i, m) in matches.iter().enumerate() {
            let is_cur = active_idx == Some(i);
            decs.push(
                gpui_kit::component::input::RangeDecoration::new(m.start..m.end)
                    .with_style(gpui_kit::component::input::RangeDecorationStyle::Fill)
                    .with_color(if is_cur { active_bg } else { match_bg }),
            );
            if is_cur {
                decs.push(
                    gpui_kit::component::input::RangeDecoration::new(m.start..m.end)
                        .with_style(gpui_kit::component::input::RangeDecorationStyle::Frame)
                        .with_color(active_frame),
                );
            }
            ruler.push(
                gpui_kit::component::input::OverviewRulerDecoration::new(m.start..m.end)
                    .with_lane(gpui_kit::component::input::OverviewRulerLane::Center)
                    .with_color(ruler_color),
            );
        }

        let existing_dec = self.tabs[tab_idx].find_decorations.clone();
        let existing_ruler = self.tabs[tab_idx].find_ruler_decorations.clone();
        let ed = self.tabs[tab_idx].editor_state.clone();
        // Call collection `.set()` OUTSIDE `ed.update(...)` because `.set()` internally updates the entity.
        let new_dec = if let Some(col) = existing_dec {
            col.set(decs, cx);
            col
        } else {
            ed.update(cx, |state, cx| {
                state.create_range_decorations_collection(decs, cx)
            })
        };
        let new_ruler = if let Some(col) = existing_ruler {
            col.set(ruler, cx);
            col
        } else {
            ed.update(cx, |state, cx| {
                state.create_overview_ruler_decorations_collection(ruler, cx)
            })
        };
        self.tabs[tab_idx].find_decorations = Some(new_dec);
        self.tabs[tab_idx].find_ruler_decorations = Some(new_ruler);
    }

    fn render_find_replace_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.find_input.read(cx).value().to_string();
        let sql = self.active_tab().editor_state.read(cx).value().to_string();
        let scope = self
            .find_opts
            .in_selection
            .then(|| self.find_selection_scope.clone())
            .flatten();
        let match_res = crate::find_replace::find_matches(&sql, &query, &self.find_opts, scope);
        let (count_label, err_label) = match &match_res {
            Ok(matches) if !query.is_empty() => {
                if matches.is_empty() {
                    ("0 / 0".to_string(), None)
                } else {
                    let cur = self.find_active_idx.unwrap_or(0).min(matches.len() - 1) + 1;
                    (format!("{cur} / {}", matches.len()), None)
                }
            }
            Ok(_) => ("".to_string(), None),
            Err(e) => ("!".to_string(), Some(e.clone())),
        };

        v_flex()
            .w_full()
            .px_2p5()
            .py_1p5()
            .gap_1()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("find-toggle-replace")
                            .ghost()
                            .xsmall()
                            .label(if self.find_show_replace { "▾" } else { "▸" })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.find_show_replace = !ws.find_show_replace;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(220.))
                            .child(Input::new(&self.find_input).xsmall()),
                    )
                    .child(
                        Button::new("find-opt-case")
                            .xsmall()
                            .when(self.find_opts.case_sensitive, |b| b.primary())
                            .when(!self.find_opts.case_sensitive, |b| b.ghost())
                            .label("Aa")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.find_opts.case_sensitive = !ws.find_opts.case_sensitive;
                                ws.find_active_idx = None;
                                ws.sync_editor_find_highlights(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("find-opt-word")
                            .xsmall()
                            .when(self.find_opts.whole_word, |b| b.primary())
                            .when(!self.find_opts.whole_word, |b| b.ghost())
                            .label("W")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.find_opts.whole_word = !ws.find_opts.whole_word;
                                ws.find_active_idx = None;
                                ws.sync_editor_find_highlights(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("find-opt-regex")
                            .xsmall()
                            .when(self.find_opts.regex, |b| b.primary())
                            .when(!self.find_opts.regex, |b| b.ghost())
                            .label(".*")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.find_opts.regex = !ws.find_opts.regex;
                                ws.find_active_idx = None;
                                ws.sync_editor_find_highlights(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("find-opt-selection")
                            .xsmall()
                            .when(self.find_opts.in_selection, |b| b.primary())
                            .when(!self.find_opts.in_selection, |b| b.ghost())
                            .label("Sel")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                if ws.find_opts.in_selection {
                                    ws.find_opts.in_selection = false;
                                    ws.find_selection_scope = None;
                                } else {
                                    let sel = ws.active_tab().editor_state.read(cx).selected_range();
                                    if sel.start < sel.end {
                                        ws.find_opts.in_selection = true;
                                        ws.find_selection_scope = Some(sel);
                                    } else {
                                        ws.status_notice = Some(
                                            "Select text in the editor first to scope Find to selection."
                                                .to_string(),
                                        );
                                    }
                                }
                                ws.find_active_idx = None;
                                ws.sync_editor_find_highlights(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(46.))
                            .text_size(px(11.))
                            .text_color(if err_label.is_some() {
                                cx.theme().danger
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(count_label),
                    )
                    .child(
                        Button::new("find-prev")
                            .ghost()
                            .xsmall()
                            .label("↑")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.step_editor_find(false, window, cx);
                            })),
                    )
                    .child(
                        Button::new("find-next")
                            .ghost()
                            .xsmall()
                            .label("↓")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.step_editor_find(true, window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("find-close")
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_find_bar = false;
                                ws.find_error = None;
                                ws.find_selection_scope = None;
                                ws.clear_editor_find_highlights(cx);
                                cx.notify();
                            })),
                    ),
            )
            .when(self.find_show_replace, |v| {
                v.child(
                    h_flex()
                        .w_full()
                        .pl_6()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .w(px(220.))
                                .child(Input::new(&self.replace_input).xsmall()),
                        )
                        .child(
                            Button::new("replace-one")
                                .secondary()
                                .xsmall()
                                .label("Replace")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.replace_current_editor_match(window, cx);
                                })),
                        )
                        .child(
                            Button::new("replace-all")
                                .secondary()
                                .xsmall()
                                .label("Replace All")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.replace_all_editor_matches(window, cx);
                                })),
                        ),
                )
            })
            .when_some(err_label, |v, msg| {
                v.child(
                    div()
                        .pl_6()
                        .text_size(px(10.))
                        .text_color(cx.theme().danger)
                        .child(msg),
                )
            })
            .into_any_element()
    }

    pub(super) fn step_editor_find(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.find_input.read(cx).value().to_string();
        let sql = self.active_tab().editor_state.read(cx).value().to_string();
        let scope = self
            .find_opts
            .in_selection
            .then(|| self.find_selection_scope.clone())
            .flatten();
        let Ok(matches) = crate::find_replace::find_matches(&sql, &query, &self.find_opts, scope)
        else {
            return;
        };
        let Some(next) =
            crate::find_replace::step_match_index(self.find_active_idx, matches.len(), forward)
        else {
            return;
        };
        self.find_active_idx = Some(next);
        let m = &matches[next];
        let pos = offset_to_editor_position(&sql, m.start);
        let ed = self.active_tab().editor_state.clone();
        ed.update(cx, |state, cx| {
            state.set_cursor_position(pos, window, cx);
        });
        self.sync_editor_find_highlights(window, cx);
        cx.notify();
    }

    pub(super) fn replace_current_editor_match(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.find_input.read(cx).value().to_string();
        let replacement = self.replace_input.read(cx).value().to_string();
        let sql = self.active_tab().editor_state.read(cx).value().to_string();
        let scope = self
            .find_opts
            .in_selection
            .then(|| self.find_selection_scope.clone())
            .flatten();
        let Ok(matches) = crate::find_replace::find_matches(&sql, &query, &self.find_opts, scope)
        else {
            return;
        };
        if matches.is_empty() {
            return;
        }
        let idx = self.find_active_idx.unwrap_or(0).min(matches.len() - 1);
        let target = matches[idx].clone();
        if let Ok(updated) = crate::find_replace::replace_single_match(
            &sql,
            &query,
            &replacement,
            &self.find_opts,
            &target,
        ) {
            let delta = updated.len() as isize - sql.len() as isize;
            let new_rep_len = ((target.end - target.start) as isize + delta).max(0) as usize;
            if let Some(cur_scope) = self.find_selection_scope.clone() {
                self.find_selection_scope = Some(crate::find_replace::adjust_scope_after_replace(
                    cur_scope,
                    target.start..target.end,
                    new_rep_len,
                ));
            }
            let tab_id = self.active_tab().id;
            let ed = self.active_tab().editor_state.clone();
            ed.update(cx, |state, cx| {
                state.replace_all(updated, window, cx);
            });
            self.handle_tab_editor_change(tab_id, cx);
            self.sync_editor_find_highlights(window, cx);
            self.status_notice = Some("Replaced 1 match".into());
            cx.notify();
        }
    }

    fn replace_all_editor_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        let replacement = self.replace_input.read(cx).value().to_string();
        let sql = self.active_tab().editor_state.read(cx).value().to_string();
        let scope = self
            .find_opts
            .in_selection
            .then(|| self.find_selection_scope.clone())
            .flatten();
        match crate::find_replace::replace_all_matches(
            &sql,
            &query,
            &replacement,
            &self.find_opts,
            scope.clone(),
        ) {
            Ok((updated, count)) => {
                if count > 0 {
                    let delta = updated.len() as isize - sql.len() as isize;
                    if let Some(cur_scope) = self.find_selection_scope.clone() {
                        let end =
                            (cur_scope.end as isize + delta).max(cur_scope.start as isize) as usize;
                        self.find_selection_scope = Some(cur_scope.start..end);
                    }
                    let tab_id = self.active_tab().id;
                    let ed = self.active_tab().editor_state.clone();
                    ed.update(cx, |state, cx| {
                        state.replace_all(updated, window, cx);
                    });
                    self.handle_tab_editor_change(tab_id, cx);
                }
                self.find_active_idx = None;
                self.sync_editor_find_highlights(window, cx);
                self.status_notice = Some(format!("Replaced {count} match(es)"));
                cx.notify();
            }
            Err(e) => {
                self.find_error = Some(e);
                cx.notify();
            }
        }
    }

    fn render_quick_fix_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let fidx = self.focused_tab_idx();
        let tab = &self.tabs[fidx];
        let engine = resolve_tab_engine(tab.connection_id, &self.connections, self.active_engine());
        let (sql, cursor) = {
            let ed = tab.editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let active_range = opengrip_sql::statement_range_at_offset_for(&sql, cursor, engine);
        let stmt_slice = active_range
            .as_ref()
            .map(|r| &sql[r.clone()])
            .unwrap_or(sql.as_str());
        let fixes = opengrip_sql::quick_fix_actions(stmt_slice, &self.schemas);
        let mut row = h_flex()
            .w_full()
            .px_2p5()
            .py_1p5()
            .gap_1p5()
            .items_center()
            .bg(cx.theme().info.opacity(0.08))
            .border_b_1()
            .border_color(cx.theme().info.opacity(0.35))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().info)
                    .child("Quick Fixes:"),
            );
        if fixes.is_empty() {
            row = row.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No quick fixes available for the current statement."),
            );
        } else {
            let target_tab_id = tab.id;
            for (idx, fix) in fixes.into_iter().enumerate() {
                let replacement = fix.replacement_sql;
                let range_clone = active_range.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("quick-fix-{idx}")))
                        .secondary()
                        .xsmall()
                        .label(fix.title)
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            let Some(tidx) = ws.tab_idx_by_id(target_tab_id) else {
                                return;
                            };
                            let ed = ws.tabs[tidx].editor_state.clone();
                            ed.update(cx, |state, cx| {
                                if let Some(ref r) = range_clone {
                                    state.set_selected_range(r.clone(), cx);
                                } else {
                                    let len = state.value().len();
                                    state.set_selected_range(0..len, cx);
                                }
                                state.replace(replacement.clone(), window, cx);
                            });
                            ws.show_quick_fix_menu = false;
                            ws.handle_tab_editor_change(target_tab_id, cx);
                            cx.notify();
                        })),
                );
            }
        }
        row.child(div().flex_1())
            .child(
                Button::new("quick-fix-close")
                    .ghost()
                    .xsmall()
                    .label("×")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.show_quick_fix_menu = false;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_params_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut fields = v_flex().w_full().gap_2();
        let mut preview_vals = HashMap::new();
        for (name, inp) in &self.param_inputs {
            let val = inp.read(cx).value().to_string();
            preview_vals.insert(name.clone(), val);
            let label = if name.starts_with('$') || name.starts_with('?') {
                name.clone()
            } else {
                format!(":{name}")
            };
            fields = fields.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(130.))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().info)
                            .truncate()
                            .child(label),
                    )
                    .child(div().flex_1().child(Input::new(inp).small())),
            );
        }
        let preview_sql =
            bind_query_params_batch(&self.pending_param_statements, &preview_vals).join(";\n");

        v_flex()
            .id("params-modal-card")
            .size_full()
            .justify_between()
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
                            .child("Bind parameter values (numbers, NULL, or text auto-quoted)"),
                    ),
            )
            .child(
                v_flex()
                    .id("params-modal-fields")
                    .w_full()
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .p_4()
                    .gap_2p5()
                    .child(fields)
                    .when(!preview_sql.trim().is_empty(), |v| {
                        v.child(
                            v_flex()
                                .w_full()
                                .mt_2()
                                .p_2()
                                .gap_1()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().muted_foreground)
                                        .child("BOUND SQL PREVIEW"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_color(cx.theme().foreground)
                                        .child(preview_sql),
                                ),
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
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("cancel-params")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.modal_stack.remove(NativeDialogKind::Params);
                                ws.clear_param_modal_state();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("run-with-params")
                            .primary()
                            .small()
                            .label("▶ Execute Query")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.submit_query_params_and_run(cx);
                            })),
                    ),
            )
    }

    pub(super) fn refactor_statement_at_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        transform: impl FnOnce(&str) -> Option<String>,
    ) -> bool {
        let (full_sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let engine = self.active_engine();
        let Some(range) = statement_range_at_offset_for(&full_sql, cursor, engine) else {
            return false;
        };
        let target_stmt = &full_sql[range.clone()];
        let Some(replacement) = transform(target_stmt) else {
            return false;
        };
        let (updated, target_pos) =
            apply_statement_replacement(&full_sql, range, &replacement, cursor);
        let tab_id = self.active_tab().id;
        let is_scratch = self.active_tab().kind == TabKind::Scratch;
        let scratch_path = self.active_tab().file_path.clone();
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.replace_all(updated.clone(), window, cx);
            ed.unfold_at(target_pos, cx);
            ed.set_cursor_position(target_pos, window, cx);
        });
        self.refresh_tab_diagnostics(tab_id, cx);
        if is_scratch {
            if let Some(path) = scratch_path {
                let _ = write_script(&path, &updated);
            }
        } else {
            self.persist_single_console(tab_id, cx);
        }
        true
    }

    pub(super) fn refactor_expand_select_star(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let schemas = self.schemas.clone();
        if self.refactor_statement_at_cursor(window, cx, |stmt| expand_select_star(stmt, &schemas))
        {
            self.status_notice = Some("Refactored: Expanded SELECT * to explicit columns".into());
        } else {
            self.status_notice =
                Some("No expandable SELECT * found for loaded schema tables".into());
        }
        cx.notify();
    }

    pub(super) fn refactor_qualify_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let schemas = self.schemas.clone();
        if self.refactor_statement_at_cursor(window, cx, |stmt| qualify_columns(stmt, &schemas)) {
            self.status_notice = Some("Refactored: Qualified SELECT column names".into());
        } else {
            self.status_notice = Some("All SELECT columns are already qualified".into());
        }
        cx.notify();
    }

    pub(super) fn fold_all_sql(&mut self, cx: &mut Context<Self>) {
        let tab_id = self.active_tab().id;
        let engine = self.active_engine();
        let folded_lines: Vec<usize> = self.active_tab().editor_state.update(cx, |ed, cx| {
            sync_editor_fold_regions(ed, engine, cx);
            let lines: Vec<usize> = ed.fold_candidates().iter().map(|r| r.start_line).collect();
            ed.fold_all(cx);
            lines
        });
        let count = folded_lines.len();
        self.folded_lines_by_tab
            .insert(tab_id, folded_lines.into_iter().collect());
        self.status_notice = Some(if count == 0 {
            "No foldable SQL blocks in active console".to_string()
        } else {
            format!("Folded {count} SQL block(s)")
        });
        cx.notify();
    }

    pub(super) fn unfold_all_sql(&mut self, cx: &mut Context<Self>) {
        let tab_id = self.active_tab().id;
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.unfold_all(cx);
        });
        self.folded_lines_by_tab.remove(&tab_id);
        self.status_notice = Some("Unfolded all SQL blocks".to_string());
        cx.notify();
    }

    pub(super) fn toggle_fold_at_cursor(&mut self, cx: &mut Context<Self>) {
        let tab_id = self.active_tab().id;
        let engine = self.active_engine();
        let currently_folded = self
            .folded_lines_by_tab
            .get(&tab_id)
            .cloned()
            .unwrap_or_default();

        let toggled = self.active_tab().editor_state.update(cx, |ed, cx| {
            sync_editor_fold_regions(ed, engine, cx);
            let line = ed.cursor_position().line as usize;
            // Choose innermost fold candidate containing `line` (preferring start_line == line).
            let target = ed
                .fold_candidates()
                .iter()
                .filter(|r| line >= r.start_line && line <= r.end_line)
                .max_by_key(|r| r.start_line)
                .copied();
            let range = target?;
            let next_folded = !currently_folded.contains(&range.start_line);
            if ed.set_folded(range.start_line, next_folded, cx) {
                Some((range.start_line, next_folded))
            } else {
                None
            }
        });

        match toggled {
            Some((start_line, true)) => {
                self.folded_lines_by_tab
                    .entry(tab_id)
                    .or_default()
                    .insert(start_line);
                self.status_notice = Some(format!("Folded SQL block at line {}", start_line + 1));
            }
            Some((start_line, false)) => {
                if let Some(set) = self.folded_lines_by_tab.get_mut(&tab_id) {
                    set.remove(&start_line);
                }
                self.status_notice = Some(format!("Unfolded SQL block at line {}", start_line + 1));
            }
            None => {
                self.status_notice = Some("No foldable SQL block at caret".to_string());
            }
        }
        cx.notify();
    }

    pub(super) fn select_next_occurrence_in_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = self.active_tab().id;
        let (full_sql, primary_range, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.selected_range(), ed.cursor())
        };

        // Case 1: Empty selection -> select word/identifier under caret
        if primary_range.start == primary_range.end {
            let Some(word_range) = word_range_at_offset(&full_sql, cursor) else {
                self.status_notice = Some("Place the caret on a word to select occurrences".into());
                cx.notify();
                return;
            };
            let needle = full_sql[word_range.clone()].to_string();
            self.multi_cursor_tab_id = Some(tab_id);
            self.multi_cursor_needle = needle.clone();
            self.multi_cursor_ranges = vec![word_range.clone()];
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_selected_range(word_range, cx);
                ed.focus(window, cx);
            });
            self.status_notice = Some(format!("Selected '{needle}' (1 cursor)"));
            cx.notify();
            return;
        }

        // Case 2: Non-empty selection -> add next matching occurrence as an additional cursor
        let needle = full_sql[primary_range.clone()].to_string();
        if self.multi_cursor_tab_id != Some(tab_id)
            || self.multi_cursor_needle != needle
            || !self.multi_cursor_ranges.contains(&primary_range)
        {
            self.multi_cursor_tab_id = Some(tab_id);
            self.multi_cursor_needle = needle.clone();
            self.multi_cursor_ranges = vec![primary_range.clone()];
        }

        if let Some(next_range) =
            find_next_occurrence(&full_sql, &needle, &self.multi_cursor_ranges)
        {
            self.multi_cursor_ranges.push(next_range.clone());
            let total = self.multi_cursor_ranges.len();
            let pos = offset_to_editor_position(&full_sql, next_range.start);
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.unfold_at(pos, cx);
                ed.add_selection(next_range, cx);
                ed.focus(window, cx);
            });
            self.status_notice = Some(format!("Multi-cursor: {total} occurrences of '{needle}'"));
        } else {
            self.status_notice = Some(format!(
                "All {} occurrence(s) of '{needle}' selected",
                self.multi_cursor_ranges.len()
            ));
        }
        cx.notify();
    }

    pub(super) fn jump_to_matching_bracket_in_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (full_sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let Some(target_offset) = find_matching_delimiter(&full_sql, cursor) else {
            self.status_notice = Some("No matching bracket or quote at caret".into());
            cx.notify();
            return;
        };
        let target_pos = offset_to_editor_position(&full_sql, target_offset);
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.unfold_at(target_pos, cx);
            ed.set_cursor_position(target_pos, window, cx);
            ed.focus(window, cx);
        });
        self.status_notice = Some(format!(
            "Jumped to matching delimiter at line {}, col {}",
            target_pos.line + 1,
            target_pos.character + 1
        ));
        cx.notify();
    }

    pub(super) fn refactor_extract_cte(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refactor_statement_at_cursor(window, cx, |stmt| {
            extract_subquery_to_cte(stmt, "extracted_cte")
        }) {
            self.status_notice = Some("Refactored: Extracted subquery into WITH CTE".into());
        } else {
            self.status_notice =
                Some("No FROM (SELECT ...) subquery found to extract into a CTE".into());
        }
        cx.notify();
    }

    pub(super) fn open_rename_symbol_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let ident = identifier_at_offset(&sql, cursor);
        if ident.is_empty() {
            self.status_notice =
                Some("Place the caret on a SQL identifier or alias to rename".into());
            cx.notify();
            return;
        }
        self.close_all_modals();
        self.rename_symbol_original = ident.clone();
        self.rename_symbol_scope_all = false;
        self.show_rename_symbol_modal = true;
        self.rename_symbol_input.update(cx, |inp, cx| {
            inp.set_value(ident, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_rename_symbol_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_rename_symbol_modal = false;
        self.active_tab()
            .editor_state
            .update(cx, |ed, cx| ed.focus(window, cx));
        cx.notify();
    }

    pub(super) fn confirm_rename_symbol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new_name = self.rename_symbol_input.read(cx).value().trim().to_string();
        if !is_valid_sql_identifier(&new_name) {
            self.status_notice = Some(
                "Enter a valid SQL identifier (letters, digits, underscores; cannot start with a digit)"
                    .into(),
            );
            cx.notify();
            return;
        }
        if new_name == self.rename_symbol_original {
            self.close_rename_symbol_modal(window, cx);
            return;
        }
        let (full_sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let old_name = self.rename_symbol_original.clone();
        let scope_all = self.rename_symbol_scope_all;
        let Some((updated, _preview, target_pos)) = apply_rename_symbol_to_sql(
            &full_sql,
            cursor,
            &old_name,
            &new_name,
            scope_all,
            self.active_engine(),
        ) else {
            self.status_notice = Some(format!("No occurrences of '{old_name}' were changed"));
            self.close_rename_symbol_modal(window, cx);
            return;
        };

        let tab_id = self.active_tab().id;
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.replace_all(updated, window, cx);
            ed.unfold_at(target_pos, cx);
            ed.set_cursor_position(target_pos, window, cx);
            ed.focus(window, cx);
        });
        self.refresh_tab_diagnostics(tab_id, cx);
        self.persist_single_console(tab_id, cx);
        self.show_rename_symbol_modal = false;
        let scope_label = if scope_all { "console" } else { "statement" };
        self.status_notice = Some(format!(
            "Renamed '{old_name}' → '{new_name}' ({scope_label})"
        ));
        cx.notify();
    }

    pub(super) fn render_rename_symbol_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let new_name = self.rename_symbol_input.read(cx).value().trim().to_string();
        let (full_sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let valid_ident = is_valid_sql_identifier(&new_name);
        let preview_result = apply_rename_symbol_to_sql(
            &full_sql,
            cursor,
            &self.rename_symbol_original,
            &new_name,
            self.rename_symbol_scope_all,
            self.active_engine(),
        );
        let can_apply = preview_result.is_some();
        let preview_snippet = preview_result
            .as_ref()
            .map(|(_, snippet, _)| {
                let trimmed = snippet.trim();
                if trimmed.len() > 420 {
                    let mut end = 420;
                    while !trimmed.is_char_boundary(end) {
                        end -= 1;
                    }
                    format!("{}…", &trimmed[..end])
                } else {
                    trimmed.to_string()
                }
            })
            .unwrap_or_else(|| {
                if new_name.is_empty() || !valid_ident {
                    "Enter a valid SQL identifier (e.g. usr, customer_orders).".to_string()
                } else if new_name == self.rename_symbol_original {
                    "Type a new name to preview the renamed SQL.".to_string()
                } else {
                    "No matching identifier occurrences in selected scope.".to_string()
                }
            });

        let scope_all = self.rename_symbol_scope_all;
        let orig = self.rename_symbol_original.clone();
        let shortcut = self.shortcut(ShortcutId::RenameSymbol);

        div()
            .id("rename-symbol-backdrop")
            .absolute()
            .inset_0()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(108.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, window, cx| ws.close_rename_symbol_modal(window, cx)),
            )
            .child(
                v_flex()
                    .id("rename-symbol-card")
                    .w(px(500.))
                    .p_4()
                    .gap_3()
                    .rounded_lg()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child("Rename SQL Symbol"),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded_sm()
                                            .bg(cx.theme().secondary)
                                            .text_size(px(11.))
                                            .font_family("Menlo")
                                            .text_color(cx.theme().primary)
                                            .child(orig),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(shortcut),
                            ),
                    )
                    .child(Input::new(&self.rename_symbol_input).small())
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Scope"),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("rename-scope-stmt")
                                            .xsmall()
                                            .with_variant(if !scope_all {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .label("Active Statement")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.rename_symbol_scope_all = false;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("rename-scope-all")
                                            .xsmall()
                                            .with_variant(if scope_all {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .label("Entire Console")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.rename_symbol_scope_all = true;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .p_2p5()
                            .gap_1()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .child("LIVE PREVIEW"),
                            )
                            .child(
                                div()
                                    .max_h(px(130.))
                                    .overflow_hidden()
                                    .text_xs()
                                    .font_family("Menlo")
                                    .text_color(if can_apply {
                                        cx.theme().foreground
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(preview_snippet),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Strings & comments are preserved · Undoable"),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("rename-symbol-cancel")
                                            .ghost()
                                            .small()
                                            .label("Cancel")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.close_rename_symbol_modal(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("rename-symbol-apply")
                                            .with_variant(if can_apply {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .small()
                                            .label("Rename")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.confirm_rename_symbol(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    pub(super) fn toggle_split_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.split_editor_tab_id.is_some() {
            self.split_editor_tab_id = None;
            self.split_pane_focus = SplitPaneFocus::Primary;
            cx.notify();
            return;
        }
        let active_id = self.active_tab().id;
        let conn_id = self.active_connection_id;
        if let Some(other) = self
            .tabs
            .iter()
            .find(|t| t.connection_id == conn_id && t.id != active_id)
        {
            self.split_editor_tab_id = Some(other.id);
        } else {
            let title = self.next_console_title_for(conn_id);
            let engine = self
                .connection_by_id(conn_id)
                .map(|c| c.config.engine())
                .unwrap_or(EngineKind::Postgres);
            let tab = QueryTab::new(
                title,
                TabKind::Console,
                conn_id,
                engine,
                "-- Split console\n",
                None,
                None,
                self.sql_lsp.clone(),
                window,
                cx,
            );
            let new_id = tab.id;
            self.tabs.push(tab);
            let idx = self.tabs.len() - 1;
            self.subscribe_tab_events(idx, window, cx);
            self.persist_consoles_for_connection(conn_id, cx);
            self.split_editor_tab_id = Some(new_id);
        }
        cx.notify();
    }

    pub(super) fn set_ai_provider(
        &mut self,
        provider: AiProvider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai_provider = provider;
        let ep = provider.default_endpoint().to_string();
        let model = if provider == AiProvider::Ollama && !self.ollama_models.is_empty() {
            if self.ollama_models.contains(&self.ai_ollama_model) {
                self.ai_ollama_model.clone()
            } else {
                self.ollama_models[0].clone()
            }
        } else {
            provider.default_model().to_string()
        };
        let _ = self.store.set_setting(AI_PROVIDER_KEY, provider.id());
        let _ = self.store.set_setting(AI_ENDPOINT_KEY, &ep);
        let _ = self.store.set_setting(AI_MODEL_KEY, &model);
        if provider == AiProvider::Ollama {
            self.ai_ollama_model = model.clone();
            self.refresh_ollama_models(cx);
        }
        self.ai_endpoint_input
            .update(cx, |i, cx| i.set_value(ep, window, cx));
        self.ai_model_input
            .update(cx, |i, cx| i.set_value(model, window, cx));
        cx.notify();
    }

    pub(super) fn refresh_ollama_models(&mut self, cx: &mut Context<Self>) {
        if self.ollama_models_loading {
            return;
        }
        let endpoint = self.ai_endpoint_input.read(cx).value().trim().to_string();
        let target_endpoint = if endpoint.is_empty() {
            AiProvider::Ollama.default_endpoint().to_string()
        } else {
            endpoint
        };
        self.ollama_models_loading = true;
        self.ollama_models_error = None;
        cx.notify();

        let task =
            runtime::runtime().spawn(async move { fetch_ollama_models(&target_endpoint).await });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.ollama_models_loading = false;
                match res {
                    Ok(Ok(models)) => {
                        ws.ollama_models_error = if models.is_empty() {
                            Some("No models pulled in Ollama (run `ollama pull <model>`)".into())
                        } else {
                            None
                        };
                        if !models.is_empty()
                            && (ws.ai_ollama_model.is_empty()
                                || !models.contains(&ws.ai_ollama_model))
                        {
                            ws.ai_ollama_model = models[0].clone();
                            let _ = ws.store.set_setting(AI_MODEL_KEY, &ws.ai_ollama_model);
                        }
                        ws.ollama_models = models;
                    }
                    Ok(Err(err)) => {
                        ws.ollama_models.clear();
                        ws.ollama_models_error = Some(err.to_string());
                    }
                    Err(err) => {
                        ws.ollama_models_error = Some(format!("Ollama fetch failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_ollama_model_picker(
        &self,
        id_prefix: &'static str,
        is_settings: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = if is_settings {
            self.ollama_dropdown_open_settings
        } else {
            self.ollama_dropdown_open_sidebar
        };
        let display_label = if self.ollama_models_loading {
            "Loading Ollama models...".to_string()
        } else if !self.ollama_models.is_empty() {
            if self.ollama_models.contains(&self.ai_ollama_model) {
                self.ai_ollama_model.clone()
            } else {
                self.ollama_models[0].clone()
            }
        } else if !self.ai_ollama_model.is_empty() {
            format!("{} (offline)", self.ai_ollama_model)
        } else {
            "No Ollama models".to_string()
        };

        let mut list = v_flex()
            .id(SharedString::from(format!("{id_prefix}-menu")))
            .w_full()
            .max_h(px(160.))
            .mt_1()
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .overflow_y_scroll();

        if self.ollama_models.is_empty() {
            list = list.child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.ollama_models_loading {
                        "Querying Ollama /api/tags..."
                    } else {
                        "No local models found. Start Ollama and click ↻."
                    }),
            );
        } else {
            for model in &self.ollama_models {
                let m = model.clone();
                let is_sel = self.ai_ollama_model == *model;
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("{id_prefix}-opt-{model}")))
                        .w_full()
                        .px_2p5()
                        .py_1()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .cursor_pointer()
                        .when(is_sel, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.ai_ollama_model = m.clone();
                            let _ = ws.store.set_setting(AI_MODEL_KEY, &m);
                            ws.ai_model_input
                                .update(cx, |i, cx| i.set_value(m.clone(), window, cx));
                            if is_settings {
                                ws.ollama_dropdown_open_settings = false;
                            } else {
                                ws.ollama_dropdown_open_sidebar = false;
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if is_sel {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(model.clone()),
                        )
                        .when(is_sel, |row| {
                            row.child(div().text_xs().text_color(cx.theme().primary).child("✓"))
                        }),
                );
            }
        }

        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("{id_prefix}-trigger")))
                            .flex_1()
                            .h(px(26.))
                            .px_2()
                            .gap_1p5()
                            .items_center()
                            .justify_between()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(if is_open {
                                cx.theme().primary
                            } else {
                                cx.theme().border
                            })
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if is_settings {
                                    ws.ollama_dropdown_open_settings =
                                        !ws.ollama_dropdown_open_settings;
                                    if ws.ollama_dropdown_open_settings
                                        && ws.ollama_models.is_empty()
                                    {
                                        ws.refresh_ollama_models(cx);
                                    }
                                } else {
                                    ws.ollama_dropdown_open_sidebar =
                                        !ws.ollama_dropdown_open_sidebar;
                                    if ws.ollama_dropdown_open_sidebar
                                        && ws.ollama_models.is_empty()
                                    {
                                        ws.refresh_ollama_models(cx);
                                    }
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(display_label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if is_open { "▴" } else { "▾" }),
                            ),
                    )
                    .child(
                        jb_icon_btn(
                            SharedString::from(format!("{id_prefix}-refresh")),
                            UiIcon::Refresh,
                            12.,
                            false,
                            None,
                            "Refresh Ollama Models",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.refresh_ollama_models(cx);
                        })),
                    ),
            )
            .when(is_open, |col| col.child(list))
            .when_some(self.ollama_models_error.clone(), |col, err| {
                col.child(
                    div()
                        .text_size(px(10.))
                        .text_color(cx.theme().warning)
                        .truncate()
                        .child(err),
                )
            })
    }

    pub(super) fn run_ai_sql_request(&mut self, cx: &mut Context<Self>) {
        let prompt = self.ai_prompt_input.read(cx).value().trim().to_string();
        if prompt.is_empty() {
            self.ai_error = Some("Enter a question or SQL task first.".to_string());
            cx.notify();
            return;
        }
        self.run_ai_sql_request_with_prompt(prompt, cx);
    }

    pub(super) fn cancel_ai_request(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.ai_abort.take() {
            handle.abort();
        }
        self.ai_request_gen = self.ai_request_gen.wrapping_add(1);
        self.ai_loading = false;
        self.ai_error = None;
        if !self.ai_response.trim().is_empty() {
            let partial = format!("{}\n\n_(Stopped)_", self.ai_response.trim_end());
            self.ai_messages.push(AiChatMessage {
                role: AiRole::Assistant,
                content: partial.clone(),
            });
            self.ai_response = partial;
        }
        cx.notify();
    }

    pub(super) fn run_ai_sql_request_with_prompt(
        &mut self,
        prompt: String,
        cx: &mut Context<Self>,
    ) {
        if !self.ai_enabled {
            self.ai_error = Some(format!(
                "AI Assistant is disabled by default. Enable it first in Settings ({}) or below.",
                self.shortcut(ShortcutId::OpenSettings)
            ));
            cx.notify();
            return;
        }
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            self.ai_error = Some("Enter a question or SQL task first.".to_string());
            cx.notify();
            return;
        }

        let endpoint = self.ai_endpoint_input.read(cx).value().trim().to_string();
        let model = if self.ai_provider == AiProvider::Ollama {
            self.ai_ollama_model.trim().to_string()
        } else {
            self.ai_model_input.read(cx).value().trim().to_string()
        };
        if model.is_empty() {
            self.ai_error = Some("Select an AI model first.".to_string());
            cx.notify();
            return;
        }
        let api_key = self.ai_key_input.read(cx).value().trim().to_string();
        let _ = self.store.set_setting(AI_ENDPOINT_KEY, &endpoint);
        let _ = self.store.set_setting(AI_MODEL_KEY, &model);

        let conn_name = self
            .active_entry()
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Unknown".to_string());
        let provider_label = self.ai_provider.label().to_string();
        let model_for_hist = model.clone();
        let prompt_for_hist = prompt.clone();

        // Keep up to the last 10 chat turns for multi-turn refinement.
        let history_start = self.ai_messages.len().saturating_sub(10);
        let history = self.ai_messages[history_start..].to_vec();

        let cfg = AiRequestConfig {
            provider: self.ai_provider,
            endpoint,
            model,
            api_key: (!api_key.is_empty()).then_some(api_key),
        };
        let engine = resolve_tab_engine(
            self.active_tab().connection_id,
            &self.connections,
            self.active_engine(),
        );
        let schemas = self.schemas.clone();
        let current_sql = self.active_tab().editor_state.read(cx).value().to_string();
        let active_table = self
            .active_tab()
            .table_info
            .as_ref()
            .map(TableInfo::qualified_name)
            .or_else(|| self.selected_table.clone());
        let pinned_tables = self.ai_attached_tables.clone();

        self.ai_request_gen = self.ai_request_gen.wrapping_add(1);
        let req_gen = self.ai_request_gen;
        if let Some(prev) = self.ai_abort.take() {
            prev.abort();
        }

        self.ai_messages.push(AiChatMessage {
            role: AiRole::User,
            content: prompt.clone(),
        });
        self.ai_response.clear();
        self.ai_show_diff_preview = false;
        self.ai_loading = true;
        self.ai_show_history = false;
        self.ai_mention_query = None;
        self.ai_show_table_picker = false;
        self.ai_active_prompt = Some(prompt.clone());
        self.ai_error = None;
        cx.notify();

        let (delta_tx, mut delta_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let task = runtime::runtime().spawn(async move {
            stream_sql_with_ai(
                &cfg,
                engine,
                &schemas,
                &current_sql,
                &history,
                &prompt,
                active_table.as_deref(),
                &pinned_tables,
                move |delta| {
                    let _ = delta_tx.send(delta.to_string());
                },
            )
            .await
        });
        self.ai_abort = Some(task.abort_handle());

        cx.spawn(async move |this, cx| {
            while let Some(delta) = delta_rx.recv().await {
                let alive = this.update(cx, |ws, cx| {
                    if ws.ai_request_gen == req_gen {
                        ws.ai_response.push_str(&delta);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }

            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                if ws.ai_request_gen != req_gen {
                    return;
                }
                ws.ai_abort = None;
                ws.ai_loading = false;
                match res {
                    Ok(Ok(reply)) => {
                        let extracted_sql = extract_sql_from_reply(&reply);
                        let _ = ws.store.record_ai_history(&NewAiHistoryEntry {
                            connection_name: conn_name,
                            engine,
                            provider: provider_label,
                            model: model_for_hist,
                            prompt: prompt_for_hist,
                            response: reply.clone(),
                            extracted_sql,
                        });
                        ws.ai_history = ws.store.list_ai_history(100).unwrap_or_default();
                        ws.ai_messages.push(AiChatMessage {
                            role: AiRole::Assistant,
                            content: reply.clone(),
                        });
                        ws.ai_response = reply;
                        ws.ai_error = None;
                    }
                    Ok(Err(err)) => {
                        ws.ai_error = Some(err.to_string());
                    }
                    Err(err) if err.is_cancelled() => {}
                    Err(err) => {
                        ws.ai_error = Some(format!("AI request task failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_ai_sql_to_active_console(
        &mut self,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = self.active_tab().id;
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.replace_all(sql, window, cx);
            ed.focus(window, cx);
        });
        self.refresh_tab_diagnostics(tab_id, cx);
        self.persist_single_console(tab_id, cx);
        self.ai_show_diff_preview = false;
        self.status_notice = Some("Applied AI SQL to active console (undoable)".into());
        cx.notify();
    }

    pub(super) fn ai_fix_last_error(&mut self, cx: &mut Context<Self>) {
        let Some(err) = self.active_tab().last_error.clone() else {
            return;
        };
        let current_sql = self.active_tab().editor_state.read(cx).value().to_string();
        self.show_ai_sidebar = true;
        self.ai_show_history = false;
        if !self.ai_enabled {
            self.ai_error = Some(format!(
                "Enable AI Assistant in Settings ({}) to fix SQL errors with AI.",
                self.shortcut(ShortcutId::OpenSettings)
            ));
            cx.notify();
            return;
        }
        let prompt = build_fix_error_prompt(&current_sql, &err);
        self.run_ai_sql_request_with_prompt(prompt, cx);
    }

    pub(super) fn ai_explain_active_plan_or_query(&mut self, cx: &mut Context<Self>) {
        let current_sql = self.active_tab().editor_state.read(cx).value().to_string();
        let active_plan = self.active_tab().active_explain().cloned();
        self.show_ai_sidebar = true;
        self.ai_show_history = false;
        if !self.ai_enabled {
            self.ai_error = Some(format!(
                "Enable AI Assistant in Settings ({}) to explain queries or plans with AI.",
                self.shortcut(ShortcutId::OpenSettings)
            ));
            cx.notify();
            return;
        }
        let prompt = if let Some(plan) = active_plan {
            build_explain_plan_prompt(&current_sql, &plan)
        } else {
            format!(
                "Explain what this {} query does, highlight potential performance issues, and suggest an optimized rewrite if applicable.\n\n```sql\n{}\n```",
                self.active_engine().display_name(),
                current_sql.trim()
            )
        };
        self.run_ai_sql_request_with_prompt(prompt, cx);
    }

    pub(super) fn render_ai_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let extracted_sql = if self.ai_response.is_empty() {
            String::new()
        } else {
            extract_sql_from_reply(&self.ai_response)
        };
        let sql_for_insert = extracted_sql.clone();
        let sql_for_copy = extracted_sql.clone();

        let header = h_flex()
            .w_full()
            .h(px(32.))
            .flex_shrink_0()
            .px_2p5()
            .justify_between()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(render_ui_icon(UiIcon::AiSpark, 13., cx.theme().primary))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child("AI Assistant"),
                    )
                    .when(self.ai_enabled, |row| {
                        row.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_size(px(9.))
                                .text_color(cx.theme().muted_foreground)
                                .child("Schema-Only"),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_0p5()
                    .items_center()
                    .child(
                        jb_icon_btn(
                            "ai-sidebar-settings-btn",
                            UiIcon::Settings,
                            13.,
                            false,
                            None,
                            "AI Assistant Settings",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.open_settings_at(SettingsCategory::AiAssistant, cx);
                        })),
                    )
                    .child(
                        Button::new("ai-close-btn")
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_ai_sidebar = false;
                                cx.notify();
                            })),
                    ),
            );

        // When AI Assistant is disabled, show ONLY the enable button (no model controls, history, or composer).
        if !self.ai_enabled {
            return v_flex()
                .id("ai-assistant-sidebar")
                .size_full()
                .overflow_hidden()
                .bg(cx.theme().sidebar)
                .border_l_1()
                .border_color(cx.theme().sidebar_border)
                .child(header)
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .p_5()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(render_ui_icon(UiIcon::AiSpark, 24., cx.theme().primary))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child("AI SQL Assistant is disabled"),
                        )
                        .child(
                            Button::new("ai-sidebar-enable-only-btn")
                                .primary()
                                .small()
                                .label("Enable AI Assistant")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.ai_enabled = true;
                                    let _ = ws.store.set_setting(AI_ENABLED_KEY, "true");
                                    ws.ai_error = None;
                                    if ws.ai_provider == AiProvider::Ollama {
                                        ws.refresh_ollama_models(cx);
                                    }
                                    ws.ai_prompt_input.update(cx, |i, cx| i.focus(window, cx));
                                    cx.notify();
                                })),
                        ),
                );
        }

        let history_count = self.ai_history.len();
        let controls = v_flex()
            .w_full()
            .flex_shrink_0()
            .px_2p5()
            .py_2()
            .gap_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            // Chat / History segmented switcher
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("ai-tab-chat")
                                    .xsmall()
                                    .with_variant(if !self.ai_show_history {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("Chat")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.ai_show_history = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ai-tab-history")
                                    .xsmall()
                                    .with_variant(if self.ai_show_history {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(format!("History ({history_count})"))
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.ai_show_history = true;
                                        ws.ai_history =
                                            ws.store.list_ai_history(100).unwrap_or_default();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("ai-modal-prov-ollama")
                                    .xsmall()
                                    .with_variant(if self.ai_provider == AiProvider::Ollama {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("Ollama")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.set_ai_provider(AiProvider::Ollama, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("ai-modal-prov-openai")
                                    .xsmall()
                                    .with_variant(
                                        if self.ai_provider == AiProvider::OpenAiCompatible {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Secondary
                                        },
                                    )
                                    .label("OpenAI")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.set_ai_provider(
                                            AiProvider::OpenAiCompatible,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("ai-modal-prov-anthropic")
                                    .xsmall()
                                    .with_variant(if self.ai_provider == AiProvider::Anthropic {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("Claude")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.set_ai_provider(AiProvider::Anthropic, window, cx);
                                    })),
                            ),
                    ),
            )
            .child(if self.ai_provider == AiProvider::Ollama {
                self.render_ollama_model_picker("sidebar-ollama", false, cx)
                    .into_any_element()
            } else {
                Input::new(&self.ai_model_input).xsmall().into_any_element()
            });

        let main_scroll_area: AnyElement = if self.ai_show_history {
            let mut list = v_flex().w_full().gap_2();
            if self.ai_history.is_empty() {
                list = list.child(
                    v_flex()
                        .w_full()
                        .p_3()
                        .gap_1()
                        .rounded_md()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child("No AI history yet"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Prompts and generated SQL replies are saved here automatically."),
                        ),
                );
            } else {
                list = list.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{history_count} saved prompt(s)")),
                        )
                        .child(
                            Button::new("ai-hist-clear-all")
                                .ghost()
                                .xsmall()
                                .label("Clear All")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    let _ = ws.store.clear_ai_history();
                                    ws.ai_history.clear();
                                    cx.notify();
                                })),
                        ),
                );

                for item in self.ai_history.clone() {
                    let entry_id = item.id;
                    let prompt_open = item.prompt.clone();
                    let resp_open = item.response.clone();
                    let sql_insert = if item.extracted_sql.is_empty() {
                        item.response.clone()
                    } else {
                        item.extracted_sql.clone()
                    };
                    let sql_copy = sql_insert.clone();
                    let ts_short = item
                        .created_at
                        .get(0..16)
                        .unwrap_or(&item.created_at)
                        .replace('T', " ");
                    let preview_sql = item
                        .extracted_sql
                        .lines()
                        .take(3)
                        .collect::<Vec<_>>()
                        .join("\n");

                    list =
                        list.child(
                            v_flex()
                                .id(SharedString::from(format!("ai-hist-card-{entry_id}")))
                                .w_full()
                                .p_2p5()
                                .gap_1p5()
                                .rounded_md()
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .justify_between()
                                        .items_start()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().foreground)
                                                .child(item.prompt.clone()),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-del-{entry_id}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("×")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                let _ = ws.store.delete_ai_history_entry(entry_id);
                                                ws.ai_history.retain(|h| h.id != entry_id);
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} · {} · {}",
                                            item.engine.display_name(),
                                            item.model,
                                            ts_short
                                        )),
                                )
                                .when(!preview_sql.is_empty(), |card| {
                                    card.child(
                                        div()
                                            .w_full()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(cx.theme().sidebar)
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(preview_sql),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-open-{entry_id}"
                                            )))
                                            .secondary()
                                            .xsmall()
                                            .label("View")
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.ai_active_prompt = Some(prompt_open.clone());
                                                ws.ai_response = resp_open.clone();
                                                ws.ai_error = None;
                                                ws.ai_show_history = false;
                                                ws.ai_prompt_input.update(cx, |i, cx| {
                                                    i.set_value(prompt_open.clone(), window, cx);
                                                });
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-insert-{entry_id}"
                                            )))
                                            .primary()
                                            .xsmall()
                                            .label("Insert SQL")
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.open_sql_in_new_tab(
                                                    "ai_query.sql",
                                                    sql_insert.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-copy-{entry_id}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("Copy")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    sql_copy.clone(),
                                                ));
                                                ws.status_notice =
                                                    Some("Copied AI SQL to clipboard".into());
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        );
                }
            }

            div()
                .id("ai-history-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .p_2p5()
                .overflow_y_scroll()
                .child(list)
                .into_any_element()
        } else {
            let tokens = DataGripTokens::for_theme(cx);
            let chat_content = v_flex()
                .w_full()
                .gap_2()
                .when_some(self.ai_error.clone(), |col, err| {
                    col.child(
                        div()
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
                .when(!self.ai_messages.is_empty(), |col| {
                    let mut thread = v_flex().w_full().gap_2();
                    let msg_count = self.ai_messages.len();
                    for (idx, msg) in self.ai_messages.iter().enumerate() {
                        // Hide the final assistant turn here since it renders below with action buttons & diff preview.
                        if !self.ai_loading
                            && !self.ai_response.is_empty()
                            && idx + 1 == msg_count
                            && msg.role == AiRole::Assistant
                        {
                            continue;
                        }
                        let is_user = msg.role == AiRole::User;
                        thread = thread.child(
                            v_flex()
                                .id(SharedString::from(format!("ai-turn-{idx}")))
                                .w_full()
                                .p_2p5()
                                .gap_0p5()
                                .rounded_md()
                                .bg(if is_user {
                                    cx.theme().sidebar_accent
                                } else {
                                    cx.theme().background
                                })
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_user {
                                            cx.theme().muted_foreground
                                        } else {
                                            cx.theme().primary
                                        })
                                        .child(if is_user { "YOU" } else { "ASSISTANT" }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().foreground)
                                        .child(msg.content.clone()),
                                ),
                        );
                    }
                    col.child(thread)
                })
                .when(self.ai_loading, |col| {
                    col.child(
                        h_flex()
                            .p_2p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(render_ui_icon(UiIcon::AiSpark, 12., cx.theme().primary))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if self.ai_response.is_empty() {
                                        "Streaming response from schema context..."
                                    } else {
                                        "Streaming tokens..."
                                    }),
                            ),
                    )
                })
                .when(
                    self.ai_messages.is_empty() && self.ai_response.is_empty() && !self.ai_loading,
                    |col| {
                    col.child(
                        v_flex()
                            .p_3()
                            .gap_1p5()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Ask in natural language"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Multi-turn streaming chat · Sends schema metadata only — never table rows."),
                            )
                            .child(
                                div()
                                    .pt_1()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Context: {} · {} schema(s) attached",
                                        self.active_engine().display_name(),
                                        self.schemas.len()
                                    )),
                            ),
                    )
                })
                .when(!self.ai_response.is_empty(), |col| {
                    let sql_for_apply = extracted_sql.clone();
                    let current_editor_sql = self.active_tab().editor_state.read(cx).value().to_string();
                    let diff_lines = if self.ai_show_diff_preview && !extracted_sql.is_empty() {
                        compute_sql_line_diff(&current_editor_sql, &extracted_sql)
                    } else {
                        Vec::new()
                    };
                    let tokens = DataGripTokens::for_theme(cx);
                    col.child(
                        v_flex()
                            .w_full()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("ai-response-box")
                                    .w_full()
                                    .p_2p5()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(self.ai_response.clone()),
                            )
                            .when(self.ai_show_diff_preview && !diff_lines.is_empty(), |card| {
                                let mut diff_box = v_flex()
                                    .w_full()
                                    .px_2()
                                    .py_1p5()
                                    .gap_0p5()
                                    .bg(cx.theme().sidebar)
                                    .border_t_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("INLINE DIFF VS. ACTIVE CONSOLE"),
                                    );
                                for line in diff_lines.into_iter().take(60) {
                                    let (prefix, bg, fg) = match line.kind {
                                        SqlDiffLineKind::Added => (
                                            "+ ",
                                            tokens.run_green.opacity(0.14),
                                            tokens.run_green,
                                        ),
                                        SqlDiffLineKind::Removed => (
                                            "- ",
                                            tokens.error_bg,
                                            tokens.error_fg,
                                        ),
                                        SqlDiffLineKind::Same => (
                                            "  ",
                                            cx.theme().transparent,
                                            cx.theme().muted_foreground,
                                        ),
                                    };
                                    diff_box = diff_box.child(
                                        div()
                                            .w_full()
                                            .px_1()
                                            .rounded_sm()
                                            .bg(bg)
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(fg)
                                            .child(format!("{prefix}{}", line.text)),
                                    );
                                }
                                card.child(diff_box)
                            })
                            .when(!extracted_sql.is_empty() && !self.ai_loading, |card| {
                                card.child(
                                    h_flex()
                                        .w_full()
                                        .flex_wrap()
                                        .px_2()
                                        .py_1p5()
                                        .gap_1()
                                        .items_center()
                                        .justify_between()
                                        .bg(cx.theme().sidebar)
                                        .border_t_1()
                                        .border_color(cx.theme().border)
                                        .child(
                                            h_flex()
                                                .flex_wrap()
                                                .gap_1()
                                                .child(
                                                    Button::new("ai-apply-console-btn")
                                                        .primary()
                                                        .xsmall()
                                                        .label("Apply")
                                                        .on_click(cx.listener(
                                                            move |ws, _, window, cx| {
                                                                ws.apply_ai_sql_to_active_console(
                                                                    sql_for_apply.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("ai-diff-preview-btn")
                                                        .xsmall()
                                                        .with_variant(if self.ai_show_diff_preview {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        })
                                                        .label("Diff")
                                                        .on_click(cx.listener(|ws, _, _, cx| {
                                                            ws.ai_show_diff_preview =
                                                                !ws.ai_show_diff_preview;
                                                            cx.notify();
                                                        })),
                                                )
                                                .child(
                                                    Button::new("ai-insert-sql-btn")
                                                        .secondary()
                                                        .xsmall()
                                                        .label("New Tab")
                                                        .on_click(cx.listener(
                                                            move |ws, _, window, cx| {
                                                                ws.open_sql_in_new_tab(
                                                                    "ai_query.sql",
                                                                    sql_for_insert.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("ai-copy-sql-btn")
                                                        .secondary()
                                                        .xsmall()
                                                        .label("Copy")
                                                        .on_click(cx.listener(
                                                            move |ws, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        sql_for_copy.clone(),
                                                                    ),
                                                                );
                                                                ws.status_notice = Some(
                                                                    "Copied AI SQL to clipboard"
                                                                        .into(),
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            Button::new("ai-clear-resp-btn")
                                                .ghost()
                                                .xsmall()
                                                .label("New Chat")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.ai_messages.clear();
                                                    ws.ai_response.clear();
                                                    ws.ai_active_prompt = None;
                                                    ws.ai_show_diff_preview = false;
                                                    ws.ai_attached_tables.clear();
                                                    ws.ai_mention_query = None;
                                                    ws.ai_error = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            }),
                    )
                });

            div()
                .id("ai-sidebar-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .p_2p5()
                .overflow_y_scroll()
                .child(chat_content)
                .into_any_element()
        };

        v_flex()
            .id("ai-assistant-sidebar")
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_color(cx.theme().sidebar_border)
            .child(header)
            .child(controls)
            .child(main_scroll_area)
            // Bottom Prompt Composer (Enter submits, Shift+Enter inserts newline)
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .p_2p5()
                    .gap_1p5()
                    .bg(cx.theme().background)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(
                        self.ai_mention_query.is_some() || self.ai_show_table_picker,
                        |col| {
                            let filter = self
                                .ai_mention_query
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            let matches: Vec<String> = self
                                .schemas
                                .iter()
                                .flat_map(|s| s.tables.iter())
                                .map(TableInfo::qualified_name)
                                .filter(|name| {
                                    filter.is_empty() || name.to_ascii_lowercase().contains(&filter)
                                })
                                .take(8)
                                .collect();
                            if matches.is_empty() {
                                return col;
                            }
                            let mut list = v_flex()
                                .w_full()
                                .p_1()
                                .gap_0p5()
                                .rounded_md()
                                .bg(cx.theme().popover)
                                .border_1()
                                .border_color(cx.theme().border);
                            for tname in matches {
                                let t_add = tname.clone();
                                list = list.child(
                                    h_flex()
                                        .id(SharedString::from(format!("ai-mention-{tname}")))
                                        .w_full()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            if !ws
                                                .ai_attached_tables
                                                .iter()
                                                .any(|x| x.eq_ignore_ascii_case(&t_add))
                                            {
                                                ws.ai_attached_tables.push(t_add.clone());
                                            }
                                            if ws.ai_mention_query.is_some() {
                                                let cur =
                                                    ws.ai_prompt_input.read(cx).value().to_string();
                                                if let Some(at_pos) = cur.rfind('@') {
                                                    let trimmed = cur[..at_pos].to_string();
                                                    ws.ai_prompt_input.update(cx, |ed, cx| {
                                                        ed.set_value(trimmed, window, cx);
                                                    });
                                                }
                                            }
                                            ws.ai_mention_query = None;
                                            ws.ai_show_table_picker = false;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(cx.theme().foreground)
                                                .child(format!("@{tname}")),
                                        ),
                                );
                            }
                            col.child(list)
                        },
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .child(
                                Button::new("ai-add-table-chip")
                                    .ghost()
                                    .xsmall()
                                    .label("+ @Table")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.ai_show_table_picker = !ws.ai_show_table_picker;
                                        cx.notify();
                                    })),
                            )
                            .children(self.ai_attached_tables.iter().enumerate().map(
                                |(idx, tname)| {
                                    let t_label = format!("@{tname} ×");
                                    Button::new(SharedString::from(format!("ai-chip-{idx}")))
                                        .secondary()
                                        .xsmall()
                                        .label(t_label)
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            if idx < ws.ai_attached_tables.len() {
                                                ws.ai_attached_tables.remove(idx);
                                            }
                                            cx.notify();
                                        }))
                                },
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(76.))
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_hidden()
                            .child(
                                Editor::new(&self.ai_prompt_input)
                                    .bordered(false)
                                    .h(relative(1.)),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · ↵ send · ⇧↵ newline",
                                        self.active_engine().display_name()
                                    )),
                            )
                            .child(if self.ai_loading {
                                Button::new("ai-stop-btn")
                                    .danger()
                                    .xsmall()
                                    .label("■ Stop")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.cancel_ai_request(cx);
                                    }))
                            } else {
                                Button::new("ai-generate-btn")
                                    .primary()
                                    .xsmall()
                                    .label("Generate SQL")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.run_ai_sql_request(cx);
                                    }))
                            }),
                    ),
            )
    }

    pub(super) fn render_tab_connection_dropdown(
        &self,
        tab_id: Uuid,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur_conn = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.connection_id);
        let mut menu = popover_card(
            "tab-conn-dropdown-card",
            point(pos.x, pos.y + px(14.)),
            px(250.),
            px(340.),
            viewport,
            cx,
        )
        .child(popover_section_header("TAB CONNECTION", cx));
        for entry in &self.connections {
            let cid = entry.config.id;
            let selected = cur_conn == Some(cid);
            let label = if selected {
                format!(
                    "● {} ({})",
                    entry.config.name,
                    entry.config.engine().display_name()
                )
            } else {
                format!(
                    "{} ({})",
                    entry.config.name,
                    entry.config.engine().display_name()
                )
            };
            menu = menu.child(
                popover_item(
                    SharedString::from(format!("tab-conn-opt-{cid}")),
                    None,
                    label,
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    if let Some(i) = ws.tab_idx_by_id(tab_id) {
                        ws.tabs[i].connection_id = cid;
                        ws.tabs[i].bound_schema = None;
                    }
                    ws.switch_connection(cid, window, cx);
                    if let Some(i) = ws.tab_idx_by_id(tab_id) {
                        ws.active_tab_idx = i;
                    }
                    ws.sync_shared_schemas();
                    ws.refresh_tab_diagnostics(tab_id, cx);
                    ws.persist_all_consoles(cx);
                    cx.notify();
                })),
            );
        }
        div()
            .id("tab-conn-dropdown-backdrop")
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

    pub(super) fn render_tab_schema_dropdown(
        &self,
        tab_id: Uuid,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur_bound = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.bound_schema.clone());
        let mut menu = popover_card(
            "tab-schema-dropdown-card",
            point(pos.x, pos.y + px(14.)),
            px(250.),
            px(340.),
            viewport,
            cx,
        )
        .child(popover_section_header("TAB BOUND SCHEMA", cx))
        .child(
            popover_item(
                "tab-schema-default",
                None,
                if cur_bound.is_none() {
                    "● Use Connection Default"
                } else {
                    "Use Connection Default"
                },
                None,
                false,
                cx,
            )
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.active_popover = None;
                if let Some(i) = ws.tab_idx_by_id(tab_id) {
                    ws.tabs[i].bound_schema = None;
                }
                ws.sync_shared_schemas();
                ws.refresh_tab_diagnostics(tab_id, cx);
                cx.notify();
            })),
        )
        .child(popover_divider(cx));
        for schema in &self.schemas {
            let sname = schema.name.clone();
            let selected = cur_bound
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(&sname));
            let label = if selected {
                format!("● {sname}")
            } else {
                sname.clone()
            };
            menu = menu.child(
                popover_item(
                    SharedString::from(format!("tab-schema-opt-{sname}")),
                    None,
                    label,
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    let chosen = sname.clone();
                    if let Some(i) = ws.tab_idx_by_id(tab_id) {
                        ws.tabs[i].bound_schema = Some(chosen.clone());
                    }
                    ws.sync_shared_schemas();
                    ws.refresh_tab_diagnostics(tab_id, cx);
                    if let Some(driver) = ws
                        .connection_by_id(ws.active_connection_id)
                        .filter(|e| !e.in_transaction)
                        .and_then(|e| e.driver.clone())
                    {
                        runtime::spawn_db(async move {
                            let _ = driver.set_active_schema(&chosen).await;
                        });
                    }
                    cx.notify();
                })),
            );
        }
        menu = menu.child(popover_divider(cx)).child(
            popover_item(
                "tab-schema-global",
                None,
                "Connection Default & Visibility…",
                None,
                false,
                cx,
            )
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.active_popover = Some(ActivePopover::SchemaDropdown(pos));
                cx.notify();
            })),
        );
        div()
            .id("tab-schema-dropdown-backdrop")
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

pub(super) fn effective_tab_schema<'a>(
    tab_bound: Option<&'a str>,
    conn_active: Option<&'a str>,
) -> Option<&'a str> {
    tab_bound
        .filter(|s| !s.trim().is_empty())
        .or_else(|| conn_active.filter(|s| !s.trim().is_empty()))
}

pub(super) fn resolve_tab_engine(
    tab_conn_id: Uuid,
    connections: &[ConnectionEntry],
    fallback: EngineKind,
) -> EngineKind {
    connections
        .iter()
        .find(|c| c.config.id == tab_conn_id)
        .map(|c| c.config.engine())
        .unwrap_or(fallback)
}

pub(super) fn split_smart_selection(
    selected: &str,
    full_sql: &str,
    cursor: usize,
    engine: EngineKind,
) -> Vec<String> {
    if !selected.trim().is_empty() {
        let split: Vec<String> = split_statements_for(selected, engine)
            .into_iter()
            .map(str::to_string)
            .collect();
        if split.is_empty() {
            vec![selected.trim().to_string()]
        } else {
            split
        }
    } else {
        let stmt = statement_at_offset_for(full_sql, cursor, engine);
        if stmt.trim().is_empty() {
            Vec::new()
        } else {
            vec![stmt.to_string()]
        }
    }
}

pub(super) fn format_result_tab_label(
    stmt_num: usize,
    sub_num: Option<usize>,
    stmt_count: usize,
    resolved_table: Option<&str>,
) -> String {
    if let Some(sub) = sub_num {
        return format!("Result {stmt_num}.{sub}");
    }
    match (resolved_table, stmt_count) {
        (Some(t), 1) => t.to_string(),
        (Some(t), _) => format!("{stmt_num}: {t}"),
        (None, 1) => "Result".to_string(),
        (None, _) => format!("Result {stmt_num}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_AUDIT_LOG_ENTRIES, apply_rename_symbol_to_sql, apply_statement_replacement,
        duplicate_tab_title, effective_tab_schema, find_matching_delimiter, find_next_occurrence,
        format_audit_transcript, format_result_tab_label, identifier_at_offset,
        is_valid_sql_identifier, offset_to_editor_position, parse_terminal_log_tag,
        push_audit_entry, split_smart_selection, word_range_at_offset,
    };
    use opengrip_core::{EngineKind, SqlAuditCategory, SqlAuditEntry};
    use std::prelude::v1::test;

    #[test]
    fn apply_statement_replacement_handles_utf16_and_cursor_positions() {
        // Multi-line + non-BMP emoji (2 UTF-16 code units, 4 UTF-8 bytes)
        let full = "SELECT '🚀';\nSELECT * FROM users;\nSELECT 1;";
        let start = full.find("SELECT * FROM users").unwrap();
        let end = start + "SELECT * FROM users".len();

        // Cursor inside replaced range -> preserved when replacement is longer
        let (updated, pos) =
            apply_statement_replacement(full, start..end, "SELECT id FROM users", end);
        assert_eq!(updated, "SELECT '🚀';\nSELECT id FROM users;\nSELECT 1;");
        assert_eq!(pos.line, 1);
        assert_eq!(pos.character, (end - start) as u32);

        // Cursor inside replaced range -> clamped to replacement length when replacement is shorter
        let (shorter, pos_shorter) = apply_statement_replacement(full, start..end, "SELECT 1", end);
        assert_eq!(shorter, "SELECT '🚀';\nSELECT 1;\nSELECT 1;");
        assert_eq!(pos_shorter.line, 1);
        assert_eq!(pos_shorter.character, "SELECT 1".len() as u32);

        // Cursor before replaced range (right after emoji on line 0)
        let after_emoji = "SELECT '🚀'".len();
        let (_, pos_before) =
            apply_statement_replacement(full, start..end, "SELECT id FROM users", after_emoji);
        assert_eq!(pos_before.line, 0);
        // "SELECT '" (8) + '🚀' (2 UTF-16 units) + '\'' (1) = 11
        assert_eq!(pos_before.character, 11);

        // Cursor after replaced range shifts by delta
        let (_, pos_after) =
            apply_statement_replacement(full, start..end, "SELECT id, name FROM users", full.len());
        assert_eq!(pos_after.line, 2);
        assert_eq!(pos_after.character, "SELECT 1;".len() as u32);

        // Mid-codepoint cursor safety
        let mid_emoji = "SELECT '".len() + 2;
        let (_, pos_mid) = apply_statement_replacement(full, start..end, "SELECT 1", mid_emoji);
        assert_eq!(pos_mid.line, 0);
        assert_eq!(pos_mid.character, "SELECT '".len() as u32);
    }

    #[test]
    fn identifier_at_offset_extracts_words_and_handles_boundaries() {
        let sql = "SELECT user_id, '🚀' FROM public.order_items;";
        let uid_pos = sql.find("user_id").unwrap() + 3;
        assert_eq!(identifier_at_offset(sql, uid_pos), "user_id");
        assert_eq!(
            identifier_at_offset(sql, sql.find("order_items").unwrap()),
            "order_items"
        );
        // On whitespace / punctuation
        assert_eq!(identifier_at_offset(sql, sql.find(',').unwrap() + 1), "");
        // Out of bounds clamped cleanly
        assert_eq!(identifier_at_offset(sql, 9999), "");
        // Mid-UTF-8 char does not panic
        let emoji_start = sql.find('🚀').unwrap();
        assert_eq!(identifier_at_offset(sql, emoji_start + 1), "");
    }

    #[test]
    fn parse_terminal_log_tag_splits_valid_and_malformed_prefixes() {
        assert_eq!(
            parse_terminal_log_tag("[ERR]   connection refused"),
            (Some("[ERR]"), "connection refused")
        );
        assert_eq!(
            parse_terminal_log_tag("[NOTICE] vacuum completed"),
            (Some("[NOTICE]"), "vacuum completed")
        );
        assert_eq!(
            parse_terminal_log_tag("[unclosed tag"),
            (None, "[unclosed tag")
        );
        assert_eq!(parse_terminal_log_tag("plain line"), (None, "plain line"));
    }

    #[test]
    fn format_audit_transcript_formats_server_logs_rows_ok_and_errors() {
        let e1 = SqlAuditEntry {
            id: 1,
            timestamp: "10:00:00".into(),
            connection_name: "Demo".into(),
            category: SqlAuditCategory::ServerLog,
            sql: "[INFO] connected".into(),
            elapsed_ms: 0,
            row_count: None,
            error: None,
        };
        let e2 = SqlAuditEntry {
            id: 2,
            timestamp: "10:00:01".into(),
            connection_name: "Demo".into(),
            category: SqlAuditCategory::UserQuery,
            sql: "SELECT *\n  FROM users".into(),
            elapsed_ms: 14,
            row_count: Some(5),
            error: None,
        };
        let e3 = SqlAuditEntry {
            id: 3,
            timestamp: "10:00:02".into(),
            connection_name: "Demo".into(),
            category: SqlAuditCategory::Commit,
            sql: "UPDATE users SET active = 1".into(),
            elapsed_ms: 8,
            row_count: None,
            error: None,
        };
        let e4 = SqlAuditEntry {
            id: 4,
            timestamp: "10:00:03".into(),
            connection_name: "Demo".into(),
            category: SqlAuditCategory::UserQuery,
            sql: "SELECT * FROM missing".into(),
            elapsed_ms: 2,
            row_count: None,
            error: Some("no such table".into()),
        };

        let transcript = format_audit_transcript(&[&e1, &e2, &e3, &e4]);
        let lines: Vec<&str> = transcript.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "10:00:00  [INFO] connected");
        assert_eq!(
            lines[1],
            "10:00:01  Demo> SELECT * FROM users -- 5 rows in 14 ms"
        );
        assert_eq!(
            lines[2],
            "10:00:02  Demo> UPDATE users SET active = 1 -- OK in 8 ms"
        );
        assert_eq!(
            lines[3],
            "10:00:03  Demo> SELECT * FROM missing -- ERROR: no such table"
        );
    }

    #[test]
    fn duplicate_tab_title_handles_sql_and_non_sql_names() {
        assert_eq!(duplicate_tab_title("console-1.sql"), "console-1-copy.sql");
        assert_eq!(duplicate_tab_title("users"), "users (Copy)");
    }

    #[test]
    fn audit_ring_buffer_caps_at_max_newest_entries() {
        let mut log = Vec::new();
        let total = MAX_AUDIT_LOG_ENTRIES as u64 + 20;
        for i in 0..total {
            push_audit_entry(
                &mut log,
                SqlAuditEntry {
                    id: i,
                    timestamp: "00:00:00".into(),
                    connection_name: "Demo".into(),
                    category: SqlAuditCategory::UserQuery,
                    sql: format!("SELECT {i}"),
                    elapsed_ms: 1,
                    row_count: Some(1),
                    error: None,
                },
            );
        }
        assert_eq!(log.len(), MAX_AUDIT_LOG_ENTRIES);
        assert_eq!(log.first().unwrap().id, total - 1);
        assert_eq!(log.last().unwrap().id, 20);
    }

    #[test]
    fn rename_symbol_validates_identifiers_and_respects_statement_vs_console_scope() {
        assert!(is_valid_sql_identifier("usr"));
        assert!(is_valid_sql_identifier("_tmp_1"));
        assert!(!is_valid_sql_identifier(""));
        assert!(!is_valid_sql_identifier("1abc"));
        assert!(!is_valid_sql_identifier("a b"));

        let sql = "SELECT u.id, 'u' FROM users u;\nSELECT u.email FROM users u;";
        // Statement-scoped rename only rewrites the first statement
        let (stmt_updated, stmt_preview, _pos) =
            apply_rename_symbol_to_sql(sql, 7, "u", "usr", false, EngineKind::Postgres)
                .expect("statement rename should succeed");
        assert!(stmt_preview.contains("SELECT usr.id, 'u' FROM users usr"));
        assert!(stmt_updated.contains("SELECT u.email FROM users u;"));

        // Console-scoped rename rewrites both statements while preserving the string literal 'u'
        let (all_updated, _, _) =
            apply_rename_symbol_to_sql(sql, 7, "u", "usr", true, EngineKind::Postgres)
                .expect("console rename should succeed");
        assert_eq!(
            all_updated,
            "SELECT usr.id, 'u' FROM users usr;\nSELECT usr.email FROM users usr;"
        );

        // No-op or invalid inputs return None
        assert!(
            apply_rename_symbol_to_sql(sql, 7, "u", "u", false, EngineKind::Postgres).is_none()
        );
        assert!(
            apply_rename_symbol_to_sql(sql, 7, "u", "bad name", false, EngineKind::Postgres)
                .is_none()
        );
    }

    #[test]
    fn multi_cursor_occurrence_search_and_matching_delimiter_jump() {
        let sql = "SELECT id, id FROM users WHERE id > 0;";
        let w = word_range_at_offset(sql, 8).expect("word under caret");
        assert_eq!(&sql[w.clone()], "id");

        let mut selected = vec![w];
        let second = find_next_occurrence(sql, "id", &selected).expect("second id");
        assert_eq!(&sql[second.clone()], "id");
        assert!(second.start > selected[0].start);
        selected.push(second);

        let third = find_next_occurrence(sql, "id", &selected).expect("third id");
        assert_eq!(&sql[third.clone()], "id");
        selected.push(third);

        // No 4th occurrence exists
        assert!(find_next_occurrence(sql, "id", &selected).is_none());

        // Matching brackets skip strings and comments
        let complex = "SELECT (a + /* ) */ ')' + (b)) FROM \"tbl\" WHERE s = 'it''s';";
        let open_outer = complex.find('(').unwrap();
        let close_outer = complex.find("))").unwrap() + 1;
        assert_eq!(
            find_matching_delimiter(complex, open_outer),
            Some(close_outer)
        );
        assert_eq!(
            find_matching_delimiter(complex, close_outer),
            Some(open_outer)
        );
        // Cursor right after closing paren also resolves
        assert_eq!(
            find_matching_delimiter(complex, close_outer + 1),
            Some(open_outer)
        );

        // Matching quotes with doubled-quote escape 'it''s'
        let q_open = complex.find("'it''s'").unwrap();
        let q_close = q_open + "'it''s'".len() - 1;
        assert_eq!(find_matching_delimiter(complex, q_open), Some(q_close));
        assert_eq!(find_matching_delimiter(complex, q_close), Some(q_open));

        let pos = offset_to_editor_position("SELECT 1;\nSELECT (2);", 17);
        assert_eq!(pos.line, 1);
        assert_eq!(pos.character, 7);
    }

    #[test]
    fn track1_editor_helpers_split_selection_label_results_and_resolve_schema() {
        let sel = "SELECT 1; SELECT 2;";
        assert_eq!(
            split_smart_selection(sel, sel, 0, EngineKind::Postgres),
            vec!["SELECT 1;", "SELECT 2;"]
        );
        assert_eq!(format_result_tab_label(1, Some(1), 1, None), "Result 1.1");
        assert_eq!(format_result_tab_label(1, Some(2), 1, None), "Result 1.2");
        assert_eq!(format_result_tab_label(1, None, 1, None), "Result");
        assert_eq!(format_result_tab_label(1, None, 1, Some("users")), "users");
        assert_eq!(
            effective_tab_schema(Some("analytics"), Some("public")),
            Some("analytics")
        );
        assert_eq!(effective_tab_schema(None, Some("public")), Some("public"));
        assert_eq!(effective_tab_schema(None, None), None);
    }
}

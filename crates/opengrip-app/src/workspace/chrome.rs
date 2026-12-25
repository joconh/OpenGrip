use super::*;

pub(super) fn clamp_window_size(width: f32, height: f32) -> (f32, f32) {
    (
        width.round().clamp(960.0, 2560.0),
        height.round().clamp(640.0, 1600.0),
    )
}

/// Center a dialog window over `parent_bounds` (when available) while keeping it completely
/// inside `display_bounds` on the parent window's active display.
pub(super) fn compute_dialog_bounds_on_display(
    parent_bounds: Option<Bounds<Pixels>>,
    display_bounds: Bounds<Pixels>,
    dialog_size: Size<Pixels>,
) -> Bounds<Pixels> {
    let fitted_size = size(
        dialog_size.width.min(display_bounds.size.width),
        dialog_size.height.min(display_bounds.size.height),
    );
    let target = parent_bounds.unwrap_or(display_bounds);
    let raw_x = target.origin.x + (target.size.width - fitted_size.width) * 0.5;
    let raw_y = target.origin.y + (target.size.height - fitted_size.height) * 0.5;
    let max_x = (display_bounds.origin.x + display_bounds.size.width - fitted_size.width)
        .max(display_bounds.origin.x);
    let max_y = (display_bounds.origin.y + display_bounds.size.height - fitted_size.height)
        .max(display_bounds.origin.y);
    let clamped_x = raw_x.max(display_bounds.origin.x).min(max_x);
    let clamped_y = raw_y.max(display_bounds.origin.y).min(max_y);
    Bounds::new(point(clamped_x, clamped_y), fitted_size)
}

impl OpenGripWorkspace {
    pub(crate) fn persist_window_size(&self, size: Size<Pixels>) {
        let (width, height) = clamp_window_size(f32::from(size.width), f32::from(size.height));
        let _ = self
            .store
            .set_setting(WINDOW_WIDTH_KEY, &format!("{width:.0}"));
        let _ = self
            .store
            .set_setting(WINDOW_HEIGHT_KEY, &format!("{height:.0}"));
    }

    pub(super) fn has_open_modal(&self) -> bool {
        self.show_palette
            || self.show_scratch_picker
            || self.show_rename_symbol_modal
            || self.active_dialog_kind().is_some()
    }

    pub(super) fn active_dialog_kind(&self) -> Option<NativeDialogKind> {
        if !self.confirm_delete_connections.is_empty() {
            Some(NativeDialogKind::DeleteConnectionConfirm)
        } else if self.show_prod_confirm_modal {
            Some(NativeDialogKind::ProdConfirm)
        } else if self.password_prompt.is_some() {
            Some(NativeDialogKind::PasswordPrompt)
        } else if self.show_params_modal {
            Some(NativeDialogKind::Params)
        } else if self.history_detail_entry.is_some() {
            Some(NativeDialogKind::HistoryDetail)
        } else if self.show_connect_modal {
            Some(NativeDialogKind::Connect)
        } else if self.show_settings_modal {
            Some(NativeDialogKind::Settings)
        } else if self.show_about_modal {
            Some(NativeDialogKind::About)
        } else if self.show_export_modal {
            Some(NativeDialogKind::Export)
        } else if self.show_transfer_modal {
            Some(NativeDialogKind::Transfer)
        } else if self.show_er_modal {
            Some(NativeDialogKind::ErDiagram)
        } else if self.show_ddl_modal {
            Some(NativeDialogKind::Ddl)
        } else if self.show_schema_diff_modal {
            Some(NativeDialogKind::SchemaDiff)
        } else if self.show_diff_modal {
            Some(NativeDialogKind::SqlDiff)
        } else if self.show_insert_modal {
            Some(NativeDialogKind::InsertRow)
        } else if self.show_data_compare_modal {
            Some(NativeDialogKind::DataCompare)
        } else if self.show_db_search_modal {
            Some(NativeDialogKind::DbSearch)
        } else if self.show_table_designer_modal {
            Some(NativeDialogKind::TableDesigner)
        } else if self.show_dump_modal {
            Some(NativeDialogKind::DumpRestore)
        } else if self.show_import_wizard_modal {
            Some(NativeDialogKind::ImportWizard)
        } else if self.show_sessions_modal {
            Some(NativeDialogKind::Sessions)
        } else if self.show_usages_modal {
            Some(NativeDialogKind::FindUsages)
        } else if self.show_copy_table_modal {
            Some(NativeDialogKind::CopyTable)
        } else if self.rename_folder_source.is_some() {
            Some(NativeDialogKind::RenameFolder)
        } else if self.show_new_folder_modal {
            Some(NativeDialogKind::NewFolder)
        } else if self.show_manage_databases_modal {
            Some(NativeDialogKind::ManageDatabases)
        } else if self.show_manage_schemas_modal {
            Some(NativeDialogKind::ManageSchemas)
        } else if self.show_git_diff_modal {
            Some(NativeDialogKind::GitDiff)
        } else if self.show_exec_routine_modal {
            Some(NativeDialogKind::ExecuteRoutine)
        } else {
            None
        }
    }

    pub(super) fn native_dialog_spec(
        &self,
        kind: NativeDialogKind,
    ) -> (String, Size<Pixels>, bool) {
        match kind {
            NativeDialogKind::Connect => {
                let title = if self.editing_connection_id.is_some() {
                    "Edit Database Connection"
                } else {
                    "New Database Connection"
                };
                (title.to_string(), size(px(720.), px(640.)), true)
            }
            NativeDialogKind::About => (
                "About OpenGrip".to_string(),
                size(px(400.), px(420.)),
                false,
            ),
            NativeDialogKind::Settings => ("Settings".to_string(), size(px(860.), px(620.)), true),
            NativeDialogKind::HistoryDetail => {
                let title = self
                    .history_detail_entry
                    .as_ref()
                    .map(|e| format!("Query Execution Details — {}", e.connection_name))
                    .unwrap_or_else(|| "Query Execution Details".to_string());
                (title, size(px(700.), px(540.)), true)
            }
            NativeDialogKind::Params => (
                "Query Parameters".to_string(),
                size(px(480.), px(340.)),
                false,
            ),
            NativeDialogKind::Export => {
                let (_, table_name) = self.active_export_table_meta();
                (
                    format!("Export Data — {table_name}"),
                    size(px(740.), px(580.)),
                    true,
                )
            }
            NativeDialogKind::ErDiagram => {
                ("ER Diagram".to_string(), size(px(920.), px(640.)), true)
            }
            NativeDialogKind::GitDiff => {
                let target = self
                    .git_diff_target
                    .clone()
                    .unwrap_or_else(|| "File".to_string());
                (
                    format!("Git Diff — {target}"),
                    size(px(820.), px(560.)),
                    true,
                )
            }
            NativeDialogKind::Ddl => {
                let obj = self
                    .ddl_object_title
                    .clone()
                    .or_else(|| self.ddl_table.as_ref().map(TableInfo::qualified_name))
                    .unwrap_or_else(|| "Object".to_string());
                (
                    format!("DDL Inspector — {obj}"),
                    size(px(700.), px(480.)),
                    true,
                )
            }
            NativeDialogKind::SchemaDiff => (
                "Schema Diff & Migration Generator".to_string(),
                size(px(820.), px(560.)),
                true,
            ),
            NativeDialogKind::SqlDiff => {
                let count = self.active_tab().pending_edits_count();
                (
                    format!("SQL Diff Preview — {count} pending change(s)"),
                    size(px(680.), px(420.)),
                    true,
                )
            }
            NativeDialogKind::InsertRow => {
                let table_name = self
                    .active_tab()
                    .table_info
                    .as_ref()
                    .map(TableInfo::qualified_name)
                    .unwrap_or_else(|| "table".to_string());
                (
                    format!("Insert Row — {table_name}"),
                    size(px(560.), px(390.)),
                    true,
                )
            }
            NativeDialogKind::Transfer => (
                "Import / Export Connections".to_string(),
                size(px(640.), px(540.)),
                true,
            ),
            NativeDialogKind::DeleteConnectionConfirm => {
                let count = self.confirm_delete_connections.len();
                if count > 1 {
                    (
                        format!("Delete {count} Connections?"),
                        size(px(500.), px(330.)),
                        true,
                    )
                } else {
                    (
                        "Delete Connection?".to_string(),
                        size(px(480.), px(270.)),
                        true,
                    )
                }
            }
            NativeDialogKind::DataCompare => (
                "Data Compare — Row-Level Diff".to_string(),
                size(px(820.), px(560.)),
                true,
            ),
            NativeDialogKind::DbSearch => (
                "Find in Database".to_string(),
                size(px(640.), px(500.)),
                true,
            ),
            NativeDialogKind::TableDesigner => {
                let title = if let Some(tbl) = &self.designer_alter_target {
                    format!("Modify Table (ALTER) — {}", tbl.qualified_name())
                } else {
                    "Visual Table Designer (CREATE TABLE)".to_string()
                };
                (title, size(px(780.), px(620.)), true)
            }
            NativeDialogKind::DumpRestore => (
                "Database Dump & SQL Restore".to_string(),
                size(px(560.), px(380.)),
                false,
            ),
            NativeDialogKind::ImportWizard => (
                "Data Import Wizard".to_string(),
                size(px(620.), px(440.)),
                false,
            ),
            NativeDialogKind::ProdConfirm => (
                "Production Destructive Query Guard".to_string(),
                size(px(500.), px(330.)),
                false,
            ),
            NativeDialogKind::Sessions => (
                "Live Server Session Monitor".to_string(),
                size(px(760.), px(520.)),
                true,
            ),
            NativeDialogKind::FindUsages => (
                format!("Find Usages — {}", self.usages_symbol),
                size(px(640.), px(460.)),
                true,
            ),
            NativeDialogKind::CopyTable => (
                "Copy Table to Another Connection".to_string(),
                size(px(560.), px(360.)),
                false,
            ),
            NativeDialogKind::NewFolder => {
                let title = if self.new_folder_parent.is_some() {
                    "New Subfolder"
                } else {
                    "New Folder"
                };
                (title.to_string(), size(px(420.), px(230.)), false)
            }
            NativeDialogKind::RenameFolder => {
                ("Rename Folder".to_string(), size(px(420.), px(230.)), false)
            }
            NativeDialogKind::ManageDatabases => (
                "Manage Databases".to_string(),
                size(px(460.), px(480.)),
                true,
            ),
            NativeDialogKind::ManageSchemas => {
                ("Manage Schemas".to_string(), size(px(460.), px(500.)), true)
            }
            NativeDialogKind::ExecuteRoutine => (
                format!(
                    "Execute {} — {}",
                    self.exec_routine_kind, self.exec_routine_name
                ),
                size(px(540.), px(420.)),
                true,
            ),
            NativeDialogKind::PasswordPrompt => {
                match self.password_prompt.as_ref().map(|p| &p.mode) {
                    Some(PasswordPromptMode::Expired {
                        can_change_in_band: true,
                        ..
                    }) => (
                        "Password Expired — Change Password".to_string(),
                        size(px(480.), px(430.)),
                        false,
                    ),
                    Some(PasswordPromptMode::Expired {
                        can_change_in_band: false,
                        ..
                    }) => (
                        "Password Expired — Reset Required".to_string(),
                        size(px(530.), px(400.)),
                        false,
                    ),
                    Some(PasswordPromptMode::ChangeActive) => (
                        "Change Database Password".to_string(),
                        size(px(480.), px(400.)),
                        false,
                    ),
                    _ => (
                        "Authentication Required".to_string(),
                        size(px(460.), px(310.)),
                        false,
                    ),
                }
            }
        }
    }

    pub(super) fn close_native_dialog(
        &mut self,
        kind: NativeDialogKind,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match kind {
            NativeDialogKind::Connect => {
                self.show_connect_modal = false;
                self.connect_engine_dropdown_open = false;
                self.connect_folder_dropdown_open = false;
                self.editing_connection_id = None;
                self.connect_error = None;
                self.connect_test_result = None;
            }
            NativeDialogKind::About => self.show_about_modal = false,
            NativeDialogKind::Settings => {
                self.show_settings_modal = false;
                self.ollama_dropdown_open_settings = false;
                self.recording_shortcut = None;
                self.shortcut_conflict = None;
            }
            NativeDialogKind::HistoryDetail => self.history_detail_entry = None,
            NativeDialogKind::Params => {
                self.show_params_modal = false;
                self.pending_param_statements.clear();
                self.param_inputs.clear();
            }
            NativeDialogKind::Export => self.show_export_modal = false,
            NativeDialogKind::ErDiagram => self.show_er_modal = false,
            NativeDialogKind::Ddl => self.show_ddl_modal = false,
            NativeDialogKind::SchemaDiff => self.show_schema_diff_modal = false,
            NativeDialogKind::SqlDiff => self.show_diff_modal = false,
            NativeDialogKind::InsertRow => self.show_insert_modal = false,
            NativeDialogKind::Transfer => self.show_transfer_modal = false,
            NativeDialogKind::DeleteConnectionConfirm => self.confirm_delete_connections.clear(),
            NativeDialogKind::DataCompare => self.show_data_compare_modal = false,
            NativeDialogKind::DbSearch => self.show_db_search_modal = false,
            NativeDialogKind::TableDesigner => {
                self.show_table_designer_modal = false;
                self.designer_alter_target = None;
                self.designer_alter_ops.clear();
            }
            NativeDialogKind::DumpRestore => self.show_dump_modal = false,
            NativeDialogKind::ImportWizard => self.show_import_wizard_modal = false,
            NativeDialogKind::ProdConfirm => {
                self.show_prod_confirm_modal = false;
                self.prod_confirm_statements.clear();
                if let Some(w) = window {
                    self.prod_confirm_input
                        .update(cx, |i, cx| i.set_value("", w, cx));
                }
            }
            NativeDialogKind::Sessions => self.show_sessions_modal = false,
            NativeDialogKind::FindUsages => self.show_usages_modal = false,
            NativeDialogKind::CopyTable => {
                self.show_copy_table_modal = false;
                self.copy_table_source = None;
                self.copy_table_status = None;
            }
            NativeDialogKind::NewFolder => {
                self.show_new_folder_modal = false;
                self.new_folder_parent = None;
                self.new_folder_error = None;
            }
            NativeDialogKind::RenameFolder => {
                self.rename_folder_source = None;
                self.new_folder_error = None;
            }
            NativeDialogKind::ManageDatabases => {
                self.show_manage_databases_modal = false;
                self.manage_target_conn_id = None;
            }
            NativeDialogKind::ManageSchemas => {
                self.show_manage_schemas_modal = false;
                self.show_git_diff_modal = false;
                self.git_diff_target = None;
                self.git_diff_error = None;
                self.manage_target_conn_id = None;
            }
            NativeDialogKind::PasswordPrompt => {
                self.password_prompt = None;
                if let Some(w) = window {
                    self.clear_password_prompt_inputs(w, cx);
                }
            }
            NativeDialogKind::GitDiff => {
                self.show_git_diff_modal = false;
                self.git_diff_target = None;
                self.git_diff_error = None;
            }
            NativeDialogKind::ExecuteRoutine => {
                self.show_exec_routine_modal = false;
                self.exec_routine_params.clear();
                self.exec_routine_inputs.clear();
            }
        }
        if matches!(
            self.dialog_window_state,
            DialogWindowState::Open(k, _) | DialogWindowState::Opening(k) if k == kind
        ) {
            self.dialog_window_state = DialogWindowState::Closed;
        }
        cx.notify();
    }

    pub fn close_open_dialog_window(&mut self, cx: &mut Context<Self>) {
        if let DialogWindowState::Open(_, handle) = self.dialog_window_state {
            self.dialog_window_state = DialogWindowState::Closed;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        } else {
            self.dialog_window_state = DialogWindowState::Closed;
        }
    }

    pub(super) fn sync_native_dialog_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_pending_password_prompt_init(window, cx);
        let desired = self.active_dialog_kind();
        let current = match self.dialog_window_state {
            DialogWindowState::Closed => None,
            DialogWindowState::Opening(k) | DialogWindowState::Open(k, _) => Some(k),
        };
        if desired == current {
            return;
        }

        if let DialogWindowState::Open(_, old_handle) = self.dialog_window_state {
            cx.defer(move |cx| {
                let _ = old_handle.update(cx, |_, window, _| window.remove_window());
            });
        }

        match desired {
            None => {
                self.dialog_window_state = DialogWindowState::Closed;
            }
            Some(kind) => {
                self.dialog_window_state = DialogWindowState::Opening(kind);
                let entity = cx.entity();
                let display = window.display(cx);
                let display_id = display.as_ref().map(|d| d.id());
                let display_visible_bounds = display.as_ref().map(|d| d.visible_bounds());
                let parent_bounds = window.bounds();
                cx.defer(move |cx| {
                    Self::spawn_native_dialog_window(
                        entity,
                        kind,
                        display_id,
                        Some(parent_bounds),
                        display_visible_bounds,
                        cx,
                    );
                });
            }
        }
    }

    pub(super) fn spawn_native_dialog_window(
        workspace: Entity<Self>,
        kind: NativeDialogKind,
        display_id: Option<DisplayId>,
        parent_bounds: Option<Bounds<Pixels>>,
        display_visible_bounds: Option<Bounds<Pixels>>,
        cx: &mut App,
    ) {
        let spec = {
            let ws = workspace.read(cx);
            if ws.active_dialog_kind() != Some(kind) {
                None
            } else {
                Some(ws.native_dialog_spec(kind))
            }
        };
        let Some((title, win_size, resizable)) = spec else {
            workspace.update(cx, |ws, _| {
                if matches!(ws.dialog_window_state, DialogWindowState::Opening(k) if k == kind) {
                    ws.dialog_window_state = DialogWindowState::Closed;
                }
            });
            return;
        };

        let bounds = match display_visible_bounds {
            Some(visible) => compute_dialog_bounds_on_display(parent_bounds, visible, win_size),
            None => Bounds::centered(display_id, win_size, cx),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(title)),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            focus: true,
            show: true,
            kind: WindowKind::Floating,
            is_movable: true,
            is_resizable: resizable,
            is_minimizable: false,
            ..Default::default()
        };

        let ws_for_window = workspace.clone();
        match gpui_kit::open_window(options, cx, move |window, cx| {
            let ws_for_close = ws_for_window.clone();
            window.on_window_should_close(cx, move |window, cx| {
                ws_for_close.update(cx, |ws, cx| {
                    ws.close_native_dialog(kind, Some(window), cx);
                });
                true
            });
            cx.new(|cx| NativeDialogWindow::new(kind, ws_for_window, window, cx))
        }) {
            Ok((handle, _)) => {
                workspace.update(cx, |ws, cx| {
                    ws.dialog_window_state = DialogWindowState::Open(kind, handle);
                    cx.notify();
                });
            }
            Err(err) => {
                tracing::error!("Failed to open native dialog window {kind:?}: {err}");
                workspace.update(cx, |ws, cx| {
                    ws.dialog_window_state = DialogWindowState::Closed;
                    ws.close_native_dialog(kind, None, cx);
                });
            }
        }
    }

    pub(super) fn render_native_dialog_body(
        &self,
        kind: NativeDialogKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match kind {
            NativeDialogKind::Connect => self.render_connect_modal(cx).into_any_element(),
            NativeDialogKind::About => self.render_about_modal(cx).into_any_element(),
            NativeDialogKind::Settings => self.render_settings_modal(cx).into_any_element(),
            NativeDialogKind::HistoryDetail => self
                .history_detail_entry
                .as_ref()
                .map(|entry| {
                    self.render_history_detail_modal(entry, cx)
                        .into_any_element()
                })
                .unwrap_or_else(|| div().into_any_element()),
            NativeDialogKind::Params => self.render_params_modal(cx).into_any_element(),
            NativeDialogKind::Export => self.render_export_modal(cx).into_any_element(),
            NativeDialogKind::ErDiagram => self.render_er_modal(cx).into_any_element(),
            NativeDialogKind::Ddl => self.render_ddl_modal(cx).into_any_element(),
            NativeDialogKind::SchemaDiff => self.render_schema_diff_modal(cx).into_any_element(),
            NativeDialogKind::SqlDiff => self.render_diff_modal(cx).into_any_element(),
            NativeDialogKind::InsertRow => self.render_insert_modal(cx).into_any_element(),
            NativeDialogKind::Transfer => self.render_transfer_modal(cx).into_any_element(),
            NativeDialogKind::DeleteConnectionConfirm => {
                if self.confirm_delete_connections.is_empty() {
                    div().into_any_element()
                } else {
                    self.render_delete_connection_confirm_modal(
                        &self.confirm_delete_connections,
                        cx,
                    )
                    .into_any_element()
                }
            }
            NativeDialogKind::DataCompare => self.render_data_compare_modal(cx).into_any_element(),
            NativeDialogKind::DbSearch => self.render_db_search_modal(cx).into_any_element(),
            NativeDialogKind::TableDesigner => {
                self.render_table_designer_modal(cx).into_any_element()
            }
            NativeDialogKind::DumpRestore => self.render_dump_modal(cx).into_any_element(),
            NativeDialogKind::ImportWizard => {
                self.render_import_wizard_modal(cx).into_any_element()
            }
            NativeDialogKind::ProdConfirm => self.render_prod_confirm_modal(cx).into_any_element(),
            NativeDialogKind::Sessions => self.render_sessions_modal(cx).into_any_element(),
            NativeDialogKind::FindUsages => self.render_usages_modal(cx).into_any_element(),
            NativeDialogKind::CopyTable => self.render_copy_table_modal(cx).into_any_element(),
            NativeDialogKind::NewFolder => self.render_new_folder_modal(cx).into_any_element(),
            NativeDialogKind::RenameFolder => {
                self.render_rename_folder_modal(cx).into_any_element()
            }
            NativeDialogKind::ManageDatabases => {
                self.render_manage_databases_modal(cx).into_any_element()
            }
            NativeDialogKind::ManageSchemas => {
                self.render_manage_schemas_modal(cx).into_any_element()
            }
            NativeDialogKind::PasswordPrompt => {
                self.render_password_prompt_modal(cx).into_any_element()
            }
            NativeDialogKind::GitDiff => self.render_git_diff_modal(cx).into_any_element(),
            NativeDialogKind::ExecuteRoutine => {
                self.render_execute_routine_modal(cx).into_any_element()
            }
        }
    }

    pub(super) fn check_for_updates_now(&mut self, cx: &mut Context<Self>) {
        self.update_check_status = Some("Checking GitHub Releases...".to_string());
        self.update_release_url = None;
        cx.notify();
        let current = env!("CARGO_PKG_VERSION").to_string();
        let task = runtime::runtime().spawn(async move {
            use http_body_util::{BodyExt, Empty};
            use hyper::body::Bytes;
            use hyper::{Method, Request};
            use hyper_rustls::HttpsConnectorBuilder;
            use hyper_util::client::legacy::Client;
            use hyper_util::rt::TokioExecutor;
            use std::time::Duration;

            let https = HttpsConnectorBuilder::new()
                .with_native_roots()
                .map_err(|e| format!("TLS error: {e}"))?
                .https_or_http()
                .enable_http1()
                .build();
            let client: Client<_, Empty<Bytes>> =
                Client::builder(TokioExecutor::new()).build(https);
            let req = Request::builder()
                .method(Method::GET)
                .uri(opengrip_storage::GITHUB_LATEST_RELEASE_API_URL)
                .header("User-Agent", format!("OpenGrip/{current}"))
                .header("Accept", "application/vnd.github+json")
                .body(Empty::new())
                .map_err(|e| format!("Request error: {e}"))?;
            let resp = tokio::time::timeout(Duration::from_secs(15), client.request(req))
                .await
                .map_err(|_| "Timed out contacting GitHub Releases".to_string())?
                .map_err(|e| format!("Network unavailable: {e}"))?;
            let status = resp.status();
            let bytes = resp
                .into_body()
                .collect()
                .await
                .map_err(|e| format!("Read error: {e}"))?
                .to_bytes();
            let body = String::from_utf8_lossy(&bytes);
            if !status.is_success() {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body)
                    && let Some(msg) = val.get("message").and_then(|m| m.as_str())
                {
                    return Err(format!("GitHub HTTP {}: {msg}", status.as_u16()));
                }
                return Err(format!("GitHub returned HTTP {}", status.as_u16()));
            }
            parse_github_release_json(&current, &body).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                match res {
                    Ok(Ok(check)) => {
                        ws.update_release_url = check.update_available.then_some(check.release_url);
                        ws.update_check_status = Some(check.summary);
                    }
                    Ok(Err(e)) => {
                        ws.update_release_url = None;
                        ws.update_check_status = Some(format!("Update check: {e}"));
                    }
                    Err(e) => {
                        ws.update_release_url = None;
                        ws.update_check_status = Some(format!("Update check failed: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn has_transient_menu(&self) -> bool {
        self.active_popover.is_some()
    }

    pub(super) fn close_all_modals(&mut self) {
        self.show_palette = false;
        self.show_scratch_picker = false;
        self.show_rename_symbol_modal = false;
        self.show_diff_modal = false;
        self.show_insert_modal = false;
        self.show_er_modal = false;
        self.show_ddl_modal = false;
        self.show_schema_diff_modal = false;
        self.show_connect_modal = false;
        self.connect_folder_dropdown_open = false;
        self.editing_connection_id = None;
        self.show_settings_modal = false;
        self.show_about_modal = false;
        self.show_export_modal = false;
        self.show_transfer_modal = false;
        self.show_params_modal = false;
        self.show_data_compare_modal = false;
        self.show_db_search_modal = false;
        self.show_table_designer_modal = false;
        self.show_dump_modal = false;
        self.show_import_wizard_modal = false;
        self.show_prod_confirm_modal = false;
        self.show_sessions_modal = false;
        self.show_usages_modal = false;
        self.show_copy_table_modal = false;
        self.show_new_folder_modal = false;
        self.rename_folder_source = None;
        self.show_manage_databases_modal = false;
        self.show_manage_schemas_modal = false;
        self.show_git_diff_modal = false;
        self.git_diff_target = None;
        self.git_diff_error = None;
        self.show_exec_routine_modal = false;
        self.exec_routine_params.clear();
        self.exec_routine_inputs.clear();
        self.manage_target_conn_id = None;
        self.new_folder_parent = None;
        self.new_folder_error = None;
        self.active_popover = None;
        self.designer_alter_target = None;
        self.designer_alter_ops.clear();
        self.confirm_delete_connections.clear();
        self.recording_shortcut = None;
        self.shortcut_conflict = None;
        self.password_prompt = None;
        self.history_detail_entry = None;
        // Also close any transient menus, popovers, or inline cell editors
        self.connect_engine_dropdown_open = false;
        self.ollama_dropdown_open_settings = false;
        self.ollama_dropdown_open_sidebar = false;
        self.renaming_tab_id = None;
        self.renaming_result_id = None;
        self.date_picker_open = false;
        self.inline_edit_active = false;
        self.fk_lookup_open = false;
        self.fk_lookup_loading = false;
        self.fk_lookup_rows.clear();
        self.fk_lookup_error = None;
    }

    pub(super) fn open_settings_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.show_settings_modal = true;
        if self.settings_category == SettingsCategory::AiAssistant
            && self.ai_enabled
            && self.ai_provider == AiProvider::Ollama
        {
            self.refresh_ollama_models(cx);
        }
        cx.notify();
    }

    pub(super) fn open_settings_at(&mut self, category: SettingsCategory, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.settings_category = category;
        self.show_settings_modal = true;
        if category == SettingsCategory::AiAssistant
            && self.ai_enabled
            && self.ai_provider == AiProvider::Ollama
        {
            self.refresh_ollama_models(cx);
        }
        cx.notify();
    }

    pub(super) fn set_editor_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.editor_font_size = size.clamp(10.0, 22.0);
        let _ = self
            .store
            .set_setting(EDITOR_FONT_SIZE_KEY, &format!("{}", self.editor_font_size));
        Theme::global_mut(cx).mono_font_size = px(self.editor_font_size);
        cx.refresh_windows();
        cx.notify();
    }

    pub(super) fn set_grid_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.grid_font_size = size.clamp(10.0, 20.0);
        let _ = self
            .store
            .set_setting(GRID_FONT_SIZE_KEY, &format!("{}", self.grid_font_size));
        let grid_sz = self.grid_font_size;
        for tab in &self.tabs {
            tab.set_grid_font_size(grid_sz, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_compact_rows(&mut self, cx: &mut Context<Self>) {
        self.compact_rows = !self.compact_rows;
        let _ = self.store.set_setting(
            COMPACT_ROWS_KEY,
            if self.compact_rows { "true" } else { "false" },
        );
        cx.notify();
    }

    pub(super) fn toggle_show_demo_connection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_demo_connection = !self.show_demo_connection;
        let _ = self.store.set_setting(
            SHOW_DEMO_CONNECTION_KEY,
            if self.show_demo_connection {
                "true"
            } else {
                "false"
            },
        );
        if !self.show_demo_connection {
            if self.active_entry().is_some_and(|e| e.is_demo) {
                if let Some(other_id) = self
                    .connections
                    .iter()
                    .find(|c| !c.is_demo)
                    .map(|c| c.config.id)
                {
                    self.switch_connection(other_id, window, cx);
                } else {
                    self.schemas.clear();
                    self.databases.clear();
                    self.active_database = None;
                    self.active_schema = None;
                    self.sync_shared_schemas();
                }
            }
            self.status_notice = Some("Sample Demo SQLite database hidden".to_string());
        } else {
            self.status_notice = Some("Sample Demo SQLite database visible".to_string());
        }
        cx.notify();
    }

    pub(super) fn keymap_preset_enum(&self) -> KeymapPreset {
        KeymapPreset::from_id(&self.keymap_preset)
    }

    pub(super) fn shortcut(&self, id: ShortcutId) -> SharedString {
        SharedString::from(effective_shortcut_label(
            id,
            self.keymap_preset_enum(),
            Platform::current(),
            &self.custom_keybindings,
        ))
    }

    pub(super) fn refresh_palette_items(&mut self, cx: &mut Context<Self>) {
        let query = self.palette_input.read(cx).value().to_string();
        let configs: Vec<ConnectionConfig> =
            self.connections.iter().map(|c| c.config.clone()).collect();
        let open_tabs: Vec<(Uuid, String, String)> = self
            .tabs
            .iter()
            .map(|t| {
                let cname = self
                    .connection_by_id(t.connection_id)
                    .map(|c| c.config.name.clone())
                    .unwrap_or_else(|| "Open tab".to_string());
                (t.id, t.title.clone(), format!("Open tab · {cname}"))
            })
            .collect();
        let custom_themes: Vec<(String, String)> = self
            .custom_themes
            .iter()
            .map(|t| (t.id.clone(), t.name.clone()))
            .collect();
        self.palette_items = build_palette_items_for_tab_ext(
            &query,
            self.palette_tab,
            &configs,
            &self.schemas,
            &self.saved_scripts,
            &self.saved_scratches,
            &self.saved_snippets,
            &open_tabs,
            &custom_themes,
            &self.recent_palette_titles,
            self.keymap_preset_enum(),
            Platform::current(),
            &self.custom_keybindings,
        );
        self.palette_selected = 0;
        self.palette_scroll_handle.scroll_to_item(0);
        cx.notify();
    }

    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_tab(PaletteTab::All, window, cx);
    }

    pub(super) fn open_palette_tab(
        &mut self,
        tab: PaletteTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.palette_tab = tab;
        self.show_palette = true;
        self.palette_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
            inp.focus(window, cx);
        });
        self.refresh_palette_items(cx);
    }

    pub(super) fn toggle_palette_tab(
        &mut self,
        tab: PaletteTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_palette {
            if self.palette_tab == tab {
                self.close_palette(window, cx);
            } else {
                self.set_palette_tab(tab, cx);
                self.palette_input.update(cx, |inp, cx| {
                    inp.focus(window, cx);
                });
            }
        } else if !self.has_open_modal() {
            self.open_palette_tab(tab, window, cx);
        }
    }

    pub(super) fn set_palette_tab(&mut self, tab: PaletteTab, cx: &mut Context<Self>) {
        self.palette_tab = tab;
        self.refresh_palette_items(cx);
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_palette = false;
        self.show_rename_symbol_modal = false;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(super) fn confirm_palette_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.palette_items.get(self.palette_selected).cloned() else {
            return;
        };
        self.recent_palette_titles.retain(|t| t != &item.title);
        self.recent_palette_titles.insert(0, item.title);
        self.recent_palette_titles.truncate(12);
        self.close_palette(window, cx);
        self.execute_palette_action(item.action, window, cx);
    }

    pub(super) fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PaletteAction::PreviewTable(table) => self.preview_table(&table, window, cx),
            PaletteAction::SwitchConnection(id) => self.switch_connection(id, window, cx),
            PaletteAction::OpenScript(path) => self.open_script_tab(path, window, cx),
            PaletteAction::NewScratchFile => self.open_new_scratch_picker(window, cx),
            PaletteAction::NewTab => self.new_console_tab(window, cx),
            PaletteAction::NextTab => self.cycle_active_tab(1, window, cx),
            PaletteAction::PrevTab => self.cycle_active_tab(-1, window, cx),
            PaletteAction::ReopenClosedTab => self.reopen_last_closed_tab(window, cx),
            PaletteAction::TogglePinTab => {
                let tid = self.active_tab().id;
                self.toggle_pin_editor_tab(tid, cx);
            }
            PaletteAction::ToggleResultsPane => {
                self.show_results_pane = !self.show_results_pane;
                let _ = self.store.set_setting(
                    SHOW_RESULTS_PANE_KEY,
                    if self.show_results_pane {
                        "true"
                    } else {
                        "false"
                    },
                );
                cx.notify();
            }
            PaletteAction::OpenRoutineDdl { schema, name, kind } => {
                self.open_object_ddl_modal(schema, name, kind, window, cx);
            }
            PaletteAction::OpenSequenceDdl { schema, name } => {
                self.open_object_ddl_modal(schema, name, "SEQUENCE".to_string(), window, cx);
            }
            PaletteAction::OpenScratch(path) => {
                self.open_scratch_file_tab(path, window, cx);
            }
            PaletteAction::InsertSnippet(sql) => {
                self.insert_snippet_text(sql, window, cx);
            }
            PaletteAction::SwitchTab(tid) => {
                if let Some(idx) = self.tab_idx_by_id(tid) {
                    self.select_tab(idx, window, cx);
                }
            }
            PaletteAction::ApplyCustomTheme(theme_id) => {
                if let Some(def) = self
                    .custom_themes
                    .iter()
                    .find(|t| t.id == theme_id)
                    .cloned()
                {
                    self.apply_custom_theme(def, window, cx);
                }
            }
            PaletteAction::RunScript => self.run_active_tab_full_script(cx),
            PaletteAction::ExplainQuery => self.explain_active_query(cx),
            PaletteAction::FormatSql => self.format_active_sql(window, cx),
            PaletteAction::RenameSymbol => self.open_rename_symbol_modal(window, cx),
            PaletteAction::SelectNextOccurrence => {
                self.select_next_occurrence_in_editor(window, cx)
            }
            PaletteAction::JumpToMatchingBracket => {
                self.jump_to_matching_bracket_in_editor(window, cx)
            }
            PaletteAction::FoldAll => self.fold_all_sql(cx),
            PaletteAction::UnfoldAll => self.unfold_all_sql(cx),
            PaletteAction::ToggleFold => self.toggle_fold_at_cursor(cx),
            PaletteAction::ExpandSelectStar => self.refactor_expand_select_star(window, cx),
            PaletteAction::QualifyColumns => self.refactor_qualify_columns(window, cx),
            PaletteAction::ExtractCte => self.refactor_extract_cte(window, cx),
            PaletteAction::OpenErDiagram => {
                self.open_er_modal(cx);
            }
            PaletteAction::OpenSchemaDiff => self.open_schema_diff_modal(cx),
            PaletteAction::OpenDataCompare => self.open_data_compare_modal(cx),
            PaletteAction::OpenDbSearch => self.open_db_search_modal(window, cx),
            PaletteAction::ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                cx.notify();
            }
            PaletteAction::ToggleResultsLayout => self.toggle_results_layout(cx),
            PaletteAction::ToggleTranspose => self.toggle_transpose_active_grid(cx),
            PaletteAction::ToggleChartView => {
                self.show_chart_view = !self.show_chart_view;
                cx.notify();
            }
            PaletteAction::OpenSessionMonitor => {
                self.open_sessions_modal(cx);
            }
            PaletteAction::OpenAiAssistant => {
                self.show_ai_sidebar = true;
                self.ai_error = None;
                if self.ai_provider == AiProvider::Ollama {
                    self.refresh_ollama_models(cx);
                }
                cx.notify();
            }
            PaletteAction::InspectTableDdl => {
                if let Some(tbl) = self
                    .active_tab()
                    .table_info
                    .clone()
                    .or_else(|| self.schemas.first().and_then(|s| s.tables.first().cloned()))
                {
                    self.open_ddl_modal(tbl, window, cx);
                }
            }
            PaletteAction::OpenTableDesigner => {
                self.open_create_table_designer(window, cx);
            }
            PaletteAction::OpenDumpRestore => {
                self.open_dump_modal(cx);
            }
            PaletteAction::OpenImportWizard => {
                self.close_all_modals();
                self.import_wizard_status = None;
                self.show_import_wizard_modal = true;
                cx.notify();
            }
            PaletteAction::SaveScript => self.save_active_tab_script(window, cx),
            PaletteAction::ToggleConnect => {
                if self.show_connect_modal {
                    self.show_connect_modal = false;
                    cx.notify();
                } else {
                    self.open_new_connection_modal(window, cx);
                }
            }
            PaletteAction::RefreshSchema => self.refresh_schema(cx),
            PaletteAction::ReconnectActive => self.reconnect_active_connection(window, cx),
            PaletteAction::ShowHistory => {
                self.bottom_tab = BottomTab::History;
                self.reload_history(cx);
            }
            PaletteAction::ToggleInspector => {
                if self.show_inspector {
                    self.show_inspector = false;
                    cx.notify();
                } else {
                    self.open_inspector_focused(window, cx);
                }
            }
            PaletteAction::OpenDiffPreview => self.open_diff_modal(window, cx),
            PaletteAction::OpenInsertRow => self.open_insert_modal(window, cx),
            PaletteAction::OpenExportDialog => self.open_export_modal(window, cx),
            PaletteAction::OpenTransferConnections => self.open_transfer_modal(cx),
            PaletteAction::CopySelection => self.copy_selection_formatted(cx),
            PaletteAction::ExportFile(fmt) => self.export_results_to_file(fmt, window, cx),
            PaletteAction::ImportCsv => self.import_csv_into_active_table(window, cx),
            PaletteAction::OpenSettings => {
                self.open_settings_modal(cx);
            }
            PaletteAction::SetTheme(preset) => self.apply_theme_preset(preset, window, cx),
            PaletteAction::ToggleTheme => self.toggle_theme(window, cx),
        }
    }

    pub(super) fn apply_theme_preset(
        &mut self,
        preset: ThemePreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_preset = preset;
        self.active_custom_theme_id = None;
        preset.apply(Some(window), cx);
        Theme::global_mut(cx).mono_font_size = px(self.editor_font_size);
        let _ = self.store.set_setting(THEME_SETTING_KEY, preset.id());
        let _ = self.store.set_setting(ACTIVE_CUSTOM_THEME_KEY, "");
        self.status_notice = Some(format!("Theme switched to {}", preset.label()));
        cx.notify();
    }

    pub(super) fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.theme_preset.next();
        self.apply_theme_preset(next, window, cx);
    }

    pub(super) fn env_colors(&self, env: EnvironmentTag, cx: &App) -> (Hsla, Hsla) {
        match env {
            EnvironmentTag::Production => (cx.theme().danger, cx.theme().danger_foreground),
            EnvironmentTag::Staging => (cx.theme().warning, cx.theme().background),
            EnvironmentTag::Development => (cx.theme().info, cx.theme().background),
            EnvironmentTag::Local => (cx.theme().muted, cx.theme().muted_foreground),
        }
    }

    pub(super) fn render_toolbar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_entry();
        let active_name = active
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let env_tag = active
            .map(|e| e.config.environment)
            .unwrap_or(EnvironmentTag::Local);
        let is_read_only = active.is_some_and(|e| e.config.read_only);
        let has_ssh = active.is_some_and(|e| e.config.ssh_tunnel.is_some());
        let (env_bg, env_fg) = self.env_colors(env_tag, cx);
        let is_fullscreen = window.is_fullscreen();

        h_flex()
            .id("macos-header-bar")
            .w_full()
            .h(px(38.))
            .pl(if is_fullscreen { px(10.) } else { px(76.) })
            .pr_2p5()
            .gap_2()
            .items_center()
            .bg(cx.theme().title_bar)
            .border_b_1()
            .border_color(cx.theme().border)
            .window_control_area(WindowControlArea::Drag)
            .on_click(cx.listener(|_ws, ev: &ClickEvent, window, _cx| {
                if ev.click_count() >= 2 {
                    window.zoom_window();
                }
            }))
            .child(
                h_flex()
                    .id("header-left-cluster")
                    .gap_1p5()
                    .items_center()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .id("header-conn-pill")
                            .h(px(26.))
                            .px_2()
                            .gap_1p5()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .when(
                                matches!(
                                    self.active_popover,
                                    Some(ActivePopover::ConnectionDropdown(_))
                                ),
                                |el| el.bg(cx.theme().sidebar_accent),
                            )
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(|ws, ev: &ClickEvent, _, cx| {
                                if matches!(
                                    ws.active_popover,
                                    Some(ActivePopover::ConnectionDropdown(_))
                                ) {
                                    ws.active_popover = None;
                                } else {
                                    ws.active_popover =
                                        Some(ActivePopover::ConnectionDropdown(ev.position()));
                                }
                                cx.notify();
                            }))
                            .when_some(active.map(|e| e.config.engine()), |row, eng| {
                                row.child(render_engine_icon(eng, 14.))
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(active_name),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(env_bg)
                                    .text_size(px(9.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(env_fg)
                                    .child(env_tag.label()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("▾"),
                            ),
                    )
                    .when(has_ssh, |this| {
                        this.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_size(px(10.))
                                .text_color(cx.theme().info)
                                .child("SSH"),
                        )
                    })
                    .when(is_read_only, |this| {
                        this.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().warning)
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().background)
                                .child("READ-ONLY"),
                        )
                    })
                    .when(self.is_connecting || self.is_switching_database, |this| {
                        let elapsed = Self::format_elapsed_secs(self.conn_op_started_at);
                        let loader_text = if self.is_switching_database {
                            if let Some(ref db) = self.switching_database_name {
                                format!("Switching to '{db}'… {elapsed}")
                            } else {
                                format!("Switching database… {elapsed}")
                            }
                        } else if let Some(cid) = self.connecting_connection_id {
                            let cname = self
                                .connection_by_id(cid)
                                .map(|c| c.config.name.as_str())
                                .unwrap_or("server");
                            format!("Connecting to {cname}… {elapsed}")
                        } else {
                            format!("Connecting… {elapsed}")
                        };
                        this.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(jb_loader_pill("header-conn-loader", loader_text, cx))
                                .child(
                                    div()
                                        .id("header-conn-cancel-btn")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().danger.opacity(0.16))
                                        .hover(|s| s.bg(cx.theme().danger.opacity(0.28)))
                                        .cursor_pointer()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().danger)
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.cancel_active_conn_op(cx);
                                        }))
                                        .child("Cancel"),
                                ),
                        )
                    }),
            )
            .child(div().flex_1().h_full())
            .child(
                h_flex()
                    .id("header-right-cluster")
                    .gap_1()
                    .items_center()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        jb_icon_btn(
                            "er-diagram-btn",
                            UiIcon::ErDiagram,
                            14.,
                            false,
                            None,
                            "ER Diagram",
                            Some(self.shortcut(ShortcutId::OpenErDiagram)),
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.open_er_modal(cx);
                        })),
                    )
                    .child(
                        jb_icon_btn(
                            "schema-diff-btn",
                            UiIcon::Diff,
                            14.,
                            false,
                            None,
                            "Schema Diff",
                            Some(self.shortcut(ShortcutId::OpenSchemaDiff)),
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| ws.open_schema_diff_modal(cx))),
                    )
                    .child(
                        jb_icon_btn(
                            "data-compare-btn",
                            UiIcon::Transfer,
                            14.,
                            false,
                            None,
                            "Data Compare",
                            Some(self.shortcut(ShortcutId::OpenDataCompare)),
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| ws.open_data_compare_modal(cx))),
                    )
                    .child(
                        jb_icon_btn(
                            "layout-toggle-btn",
                            if self.results_on_right {
                                UiIcon::DockRight
                            } else {
                                UiIcon::DockBottom
                            },
                            14.,
                            false,
                            None,
                            if self.results_on_right {
                                "Dock Results Bottom"
                            } else {
                                "Dock Results Right"
                            },
                            Some(self.shortcut(ShortcutId::ToggleResultsLayout)),
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| ws.toggle_results_layout(cx))),
                    )
                    .child(jb_hairline_v(cx))
                    .child(
                        h_flex()
                            .id("palette-btn")
                            .h(px(24.))
                            .px_2()
                            .gap_1p5()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .tooltip({
                                let sc = self.shortcut(ShortcutId::TogglePalette);
                                move |_, cx| {
                                    JbTooltip::build("Search Everywhere", Some(sc.clone()), cx)
                                }
                            })
                            .on_click(cx.listener(|ws, _, window, cx| ws.open_palette(window, cx)))
                            .child(render_ui_icon(
                                UiIcon::Search,
                                12.,
                                cx.theme().muted_foreground,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Search {}",
                                        self.shortcut(ShortcutId::TogglePalette)
                                    )),
                            ),
                    ),
            )
    }

    /// 40px JetBrains New UI vertical Tool Window Rail on the far-left edge.
    pub(super) fn render_tool_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let db_active = self.show_sidebar && self.left_tool_window == LeftToolWindow::Database;
        let files_active = self.show_sidebar && self.left_tool_window == LeftToolWindow::Files;
        let snippets_active =
            self.show_sidebar && self.left_tool_window == LeftToolWindow::Snippets;
        let sessions_active = self.show_sessions_modal;

        v_flex()
            .w(px(40.))
            .h_full()
            .py_2()
            .items_center()
            .justify_between()
            .bg(tokens.rail_bg)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .flex_shrink_0()
            .child(
                v_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        jb_rail_btn(
                            "rail-db",
                            UiIcon::DatabaseExplorer,
                            db_active,
                            "Database Explorer",
                            Some(self.shortcut(ShortcutId::ToggleSidebar)),
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.show_sidebar && ws.left_tool_window == LeftToolWindow::Database {
                                ws.show_sidebar = false;
                            } else {
                                ws.show_sidebar = true;
                                ws.left_tool_window = LeftToolWindow::Database;
                            }
                            ws.persist_ui_session_state();
                            cx.notify();
                        })),
                    )
                    .child(
                        jb_rail_btn(
                            "rail-files",
                            UiIcon::Files,
                            files_active,
                            "Files (.sql Scripts)",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.show_sidebar && ws.left_tool_window == LeftToolWindow::Files {
                                ws.show_sidebar = false;
                            } else {
                                ws.show_sidebar = true;
                                ws.left_tool_window = LeftToolWindow::Files;
                            }
                            ws.persist_ui_session_state();
                            cx.notify();
                        })),
                    )
                    .child(
                        jb_rail_btn(
                            "rail-snippets",
                            UiIcon::SqlFile,
                            snippets_active,
                            "Saved SQL Snippets",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.show_sidebar && ws.left_tool_window == LeftToolWindow::Snippets {
                                ws.show_sidebar = false;
                            } else {
                                ws.show_sidebar = true;
                                ws.left_tool_window = LeftToolWindow::Snippets;
                            }
                            ws.persist_ui_session_state();
                            cx.notify();
                        })),
                    )
                    .child(
                        jb_rail_btn(
                            "rail-sessions",
                            UiIcon::Services,
                            sessions_active,
                            "Live Server Sessions",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.open_sessions_modal(cx);
                        })),
                    ),
            )
    }

    /// 40px JetBrains New UI vertical Tool Window Rail on the far-right edge (AI Assistant).
    pub(super) fn render_right_tool_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        v_flex()
            .w(px(40.))
            .h_full()
            .py_2()
            .items_center()
            .justify_between()
            .bg(tokens.rail_bg)
            .border_l_1()
            .border_color(cx.theme().sidebar_border)
            .flex_shrink_0()
            .child(
                v_flex().gap_1p5().items_center().child(
                    jb_rail_btn(
                        "rail-ai-right",
                        UiIcon::AiSpark,
                        self.show_ai_sidebar,
                        "AI SQL Assistant",
                        None,
                        cx,
                    )
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.show_ai_sidebar = !ws.show_ai_sidebar;
                        ws.ai_error = None;
                        if ws.show_ai_sidebar {
                            if ws.ai_provider == AiProvider::Ollama {
                                ws.refresh_ollama_models(cx);
                            }
                            ws.ai_prompt_input.update(cx, |i, cx| i.focus(window, cx));
                        }
                        cx.notify();
                    })),
                ),
            )
    }

    pub(super) fn render_about_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let engines = [
            "PostgreSQL",
            "MySQL / MariaDB",
            "SQLite",
            "DuckDB",
            "ClickHouse",
            "Oracle",
            "LibSQL / Turso",
        ];

        let prism_badge = div()
            .w(px(72.))
            .h(px(72.))
            .rounded(px(16.))
            .p(px(9.))
            .bg(linear_gradient(
                135.,
                linear_color_stop(rgb(0x21D789), 0.0),
                linear_color_stop(rgb(0x7B5CFF), 1.0),
            ))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.25))
            .shadow_md()
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .size_full()
                    .rounded(px(10.))
                    .bg(rgb(0x16181F))
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.12))
                    .px(px(7.))
                    .py(px(6.))
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(21.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(rgb(0xFFFFFF))
                            .child("OG"),
                    )
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(linear_gradient(
                                90.,
                                linear_color_stop(rgb(0x21D789), 0.0),
                                linear_color_stop(rgb(0x3574F0), 1.0),
                            )),
                    ),
            );

        v_flex()
            .id("about-card")
            .size_full()
            .justify_between()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .px_6()
                    .pt_5()
                    .pb_4()
                    .gap_3()
                            .items_center()
                            .child(prism_badge)
                            .child(
                                v_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().foreground)
                                            .child("OpenGrip"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "Version {} · macOS Native SQL IDE",
                                                env!("CARGO_PKG_VERSION")
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_full()
                                    .bg(cx.theme().secondary)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child("100% Rust · GPUI (Metal) · Zero JVM"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .justify_center()
                                    .gap_1p5()
                                    .pt_1()
                                    .children(engines.into_iter().map(|eng| {
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(cx.theme().sidebar)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .text_size(px(10.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(eng)
                                    })),
                            )
                            .child(
                                div()
                                    .pt_1()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Double-click the title bar to fill screen (Zoom) · {} for Full Screen",
                                        self.shortcut(ShortcutId::ToggleFullScreen)
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .px_4()
                            .py_2p5()
                            .items_center()
                            .justify_between()
                            .bg(cx.theme().sidebar)
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("MIT License · Local-First · Keychain Protected"),
                            )
                            .child(
                                Button::new("about-close-btn")
                                    .xsmall()
                                    .primary()
                                    .label("Close")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.show_about_modal = false;
                                        cx.notify();
                                    })),
                            ),
                    )
    }

    pub(super) fn render_settings_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let nav_tree = v_flex()
            .w(px(215.))
            .h_full()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .p_2()
            .justify_between()
            .child(
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .child(
                        div()
                            .px_2p5()
                            .py_1()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("PREFERENCES"),
                    )
                    .children(SettingsCategory::ALL.iter().copied().map(|cat| {
                        let active = self.settings_category == cat;
                        h_flex()
                            .id(SharedString::from(format!("settings-nav-{cat:?}")))
                            .w_full()
                            .h(px(30.))
                            .px_2p5()
                            .gap_2()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if active {
                                cx.theme().primary
                            } else {
                                hsla(0., 0., 0., 0.)
                            })
                            .bg(if active {
                                cx.theme().sidebar_accent
                            } else {
                                hsla(0., 0., 0., 0.)
                            })
                            .hover(|s| {
                                if active {
                                    s
                                } else {
                                    s.bg(cx.theme().list_hover)
                                }
                            })
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.settings_category = cat;
                                ws.ollama_dropdown_open_settings = false;
                                if cat == SettingsCategory::AiAssistant
                                    && ws.ai_enabled
                                    && ws.ai_provider == AiProvider::Ollama
                                {
                                    ws.refresh_ollama_models(cx);
                                }
                                cx.notify();
                            }))
                            .child(render_ui_icon(
                                cat.icon(),
                                13.,
                                if active {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(cx.theme().foreground)
                                    .child(cat.label()),
                            )
                    })),
            );

        // Right pane content for the active JetBrains Settings category
        let mut detail_body = v_flex()
            .id("settings-detail-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .p_4()
            .gap_4()
            .overflow_y_scroll();

        match self.settings_category {
            SettingsCategory::Appearance => {
                let mut theme_list = v_flex().w_full().gap_1p5();
                for &preset in ThemePreset::ALL {
                    let is_active = self.theme_preset == preset;
                    let swatches = preset.preview_swatches();
                    theme_list = theme_list.child(
                        h_flex()
                            .id(SharedString::from(format!(
                                "settings-theme-{}",
                                preset.id()
                            )))
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if is_active {
                                cx.theme().primary
                            } else {
                                cx.theme().border
                            })
                            .bg(if is_active {
                                cx.theme().sidebar_accent
                            } else {
                                cx.theme().sidebar
                            })
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.apply_theme_preset(preset, window, cx);
                            }))
                            .child(
                                h_flex()
                                    .gap_2p5()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .p_1()
                                            .rounded_sm()
                                            .bg(cx.theme().background)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .children(swatches.into_iter().map(|hex| {
                                                div()
                                                    .w(px(12.))
                                                    .h(px(12.))
                                                    .rounded_full()
                                                    .bg(rgb(hex))
                                            })),
                                    )
                                    .child(
                                        v_flex()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().foreground)
                                                    .child(preset.label()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(preset.description()),
                                            ),
                                    ),
                            )
                            .when(is_active, |row| {
                                row.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().primary)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().primary_foreground)
                                        .child("Active"),
                                )
                            }),
                    );
                }

                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Color Theme"),
                            )
                            .child(theme_list),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Typography & Workspace Layout"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "SQL Editor Font ({:.0}px) · Results Grid Font ({:.0}px)",
                                                self.editor_font_size, self.grid_font_size
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                Button::new("ed-font-dec")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Ed −")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_editor_font_size(
                                                            ws.editor_font_size - 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("ed-font-inc")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Ed +")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_editor_font_size(
                                                            ws.editor_font_size + 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("grid-font-dec")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Grid −")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_grid_font_size(
                                                            ws.grid_font_size - 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("grid-font-inc")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Grid +")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_grid_font_size(
                                                            ws.grid_font_size + 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Grid Row Density & Results Dock"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                Button::new("toggle-row-density")
                                                    .secondary()
                                                    .xsmall()
                                                    .label(if self.compact_rows {
                                                        "Density: Compact"
                                                    } else {
                                                        "Density: Comfortable"
                                                    })
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.toggle_compact_rows(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("settings-dock-bottom")
                                                    .xsmall()
                                                    .with_variant(if !self.results_on_right {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    })
                                                    .label("Dock Bottom")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        if ws.results_on_right {
                                                            ws.toggle_results_layout(cx);
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new("settings-dock-right")
                                                    .xsmall()
                                                    .with_variant(if self.results_on_right {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    })
                                                    .label("Dock Right")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        if !ws.results_on_right {
                                                            ws.toggle_results_layout(cx);
                                                        }
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Sample Data (OpenGrip Demo SQLite)"),
                                    )
                                    .child(
                                        Button::new("toggle-show-demo-conn")
                                            .xsmall()
                                            .with_variant(if self.show_demo_connection {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .label(if self.show_demo_connection {
                                                "Show Sample Data: ON"
                                            } else {
                                                "Show Sample Data: OFF"
                                            })
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.toggle_show_demo_connection(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child(format!(
                                                "Custom External Themes ({})",
                                                self.custom_themes.len()
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                Button::new("export-theme-json")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Export Active JSON")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.export_active_theme_to_disk(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("reload-custom-themes")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("↻ Reload")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.reload_custom_themes_from_disk(cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Drop *.json files in {}",
                                        custom_themes_dir().display()
                                    )),
                            )
                            .when(!self.custom_themes.is_empty(), |col| {
                                let mut row = h_flex().flex_wrap().gap_1p5();
                                for theme_def in self.custom_themes.clone() {
                                    let active = self.active_custom_theme_id.as_deref()
                                        == Some(theme_def.id.as_str());
                                    let tid = theme_def.id.clone();
                                    let tname = theme_def.name.clone();
                                    row = row.child(
                                        Button::new(SharedString::from(format!(
                                            "custom-theme-{tid}"
                                        )))
                                        .xsmall()
                                        .with_variant(if active {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Secondary
                                        })
                                        .label(tname)
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            ws.apply_custom_theme(theme_def.clone(), window, cx);
                                        })),
                                    );
                                }
                                col.child(row)
                            }),
                    );
            }
            SettingsCategory::EditorData => {
                let mut copy_fmt_pills = h_flex().flex_wrap().gap_1();
                for &fmt in DataExtractorFormat::ALL {
                    let is_active = self.copy_format == fmt;
                    copy_fmt_pills = copy_fmt_pills.child(
                        Button::new(SharedString::from(format!("settings-copy-fmt-{fmt:?}")))
                            .xsmall()
                            .with_variant(if is_active {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .label(fmt.short_label())
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.set_copy_format(fmt, cx);
                            })),
                    );
                }

                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Query Execution · Page Size"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Default rows fetched per page in Results grid"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(div().w(px(110.)).child(
                                                Input::new(&self.settings_max_rows_input).small(),
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("rows (default 500)"),
                                            ),
                                    ),
                            )
                            .when_some(self.settings_max_rows_error.clone(), |v, err| {
                                v.child(div().text_xs().text_color(cx.theme().danger).child(err))
                            }),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Data Extractor · Default Copy Format"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Format used by {} when copying cells or rows from Results",
                                        self.shortcut(ShortcutId::Copy)
                                    )),
                            )
                            .child(copy_fmt_pills),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Keymap & Editor Mode"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Active keymap preset and modal editing"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                Button::new("keymap-macos")
                                                    .xsmall()
                                                    .with_variant(
                                                        if self.keymap_preset == "macos" {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        },
                                                    )
                                                    .label(
                                                        KeymapPreset::Native
                                                            .label(Platform::current()),
                                                    )
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_keymap_preset("macos", cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("keymap-datagrip")
                                                    .xsmall()
                                                    .with_variant(
                                                        if self.keymap_preset == "datagrip" {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        },
                                                    )
                                                    .label("DataGrip")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_keymap_preset("datagrip", cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(cx.theme().sidebar)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{} customizable shortcuts ({} customized)",
                                                ShortcutId::EDITABLE_ALL.len(),
                                                self.custom_keybindings.len()
                                            )),
                                    )
                                    .child(
                                        Button::new("open-keymap-tab-btn")
                                            .secondary()
                                            .xsmall()
                                            .label("Edit Shortcuts →")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.settings_category = SettingsCategory::Keymap;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child({
                        let builtins: Vec<String> = builtin_sql_live_templates()
                            .into_iter()
                            .map(|t| t.trigger)
                            .collect();
                        let mut custom_list = v_flex().w_full().gap_1p5();
                        if self.custom_live_templates.is_empty() {
                            custom_list = custom_list.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("No custom live templates yet. Add one below to expand in SQL autocomplete."),
                            );
                        } else {
                            for (idx, tpl) in self.custom_live_templates.iter().enumerate() {
                                let trig = tpl.trigger.clone();
                                let preview = tpl.body.lines().next().unwrap_or(&tpl.body).to_string();
                                let desc = tpl.description.clone();
                                custom_list = custom_list.child(
                                    h_flex()
                                        .w_full()
                                        .p_2()
                                        .rounded_md()
                                        .bg(cx.theme().sidebar)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .overflow_hidden()
                                                .gap_0p5()
                                                .child(
                                                    h_flex()
                                                        .gap_2()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .px_1p5()
                                                                .py(px(1.))
                                                                .rounded_sm()
                                                                .bg(cx.theme().background)
                                                                .border_1()
                                                                .border_color(cx.theme().border)
                                                                .text_size(px(10.))
                                                                .font_family("Menlo")
                                                                .text_color(cx.theme().primary)
                                                                .child(tpl.trigger.clone()),
                                                        )
                                                        .when(!desc.is_empty(), |row| {
                                                            row.child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(cx.theme().foreground)
                                                                    .truncate()
                                                                    .child(desc),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_family("Menlo")
                                                        .text_color(cx.theme().muted_foreground)
                                                        .truncate()
                                                        .child(preview),
                                                ),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "live-tpl-del-{idx}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("Delete")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.remove_custom_live_template(&trig, cx);
                                            })),
                                        ),
                                );
                            }
                        }

                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("SQL Live Templates"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Built-in triggers: {} · Custom triggers override built-ins",
                                        builtins.join(", ")
                                    )),
                            )
                            .child(custom_list)
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(130.))
                                            .child(Input::new(&self.live_tpl_trigger_input).small()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Input::new(&self.live_tpl_desc_input).small()),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(88.))
                                            .rounded_md()
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .overflow_hidden()
                                            .child(
                                                Editor::new(&self.live_tpl_body_input)
                                                    .bordered(false)
                                                    .h(relative(1.))
                                                    .text_size(px(12.)),
                                            ),
                                    )
                                    .child(
                                        h_flex().w_full().justify_end().child(
                                            Button::new("live-tpl-add-btn")
                                                .primary()
                                                .small()
                                                .label("Save Template")
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.add_custom_live_template(window, cx);
                                                })),
                                        ),
                                    ),
                            )
                            .when_some(self.live_tpl_error.clone(), |v, err| {
                                v.child(div().text_xs().text_color(cx.theme().danger).child(err))
                            })
                    });
            }
            SettingsCategory::Keymap => {
                let preset = self.keymap_preset_enum();
                let platform = Platform::current();
                let filter_q = self
                    .settings_shortcut_filter_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_ascii_lowercase();
                let recording = self.recording_shortcut;
                let has_custom = !self.custom_keybindings.is_empty();

                let mut rows_col = v_flex().w_full().gap_1();
                let mut shown_count = 0usize;
                for &sid in ShortcutId::EDITABLE_ALL {
                    let ks = effective_keystroke(sid, preset, platform, &self.custom_keybindings);
                    let label = format_keystroke_label(&ks, platform);
                    let desc = sid.description();
                    let cat = sid.category();
                    if !filter_q.is_empty()
                        && !desc.to_ascii_lowercase().contains(&filter_q)
                        && !cat.to_ascii_lowercase().contains(&filter_q)
                        && !label.to_ascii_lowercase().contains(&filter_q)
                        && !ks.to_ascii_lowercase().contains(&filter_q)
                    {
                        continue;
                    }
                    shown_count += 1;
                    let is_recording_this = recording == Some(sid);
                    let is_customized = self.custom_keybindings.contains_key(sid.id());

                    rows_col =
                        rows_col.child(
                            h_flex()
                                .id(SharedString::from(format!("shortcut-row-{}", sid.id())))
                                .w_full()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .bg(if is_recording_this {
                                    cx.theme().primary.opacity(0.14)
                                } else {
                                    cx.theme().sidebar
                                })
                                .border_1()
                                .border_color(if is_recording_this {
                                    cx.theme().primary
                                } else {
                                    cx.theme().border
                                })
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .w(px(72.))
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(cx.theme().secondary)
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().muted_foreground)
                                                .whitespace_nowrap()
                                                .text_center()
                                                .child(cat),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(desc),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "edit-shortcut-{}",
                                                sid.id()
                                            )))
                                            .xsmall()
                                            .with_variant(if is_recording_this {
                                                ButtonVariant::Primary
                                            } else if is_customized {
                                                ButtonVariant::Secondary
                                            } else {
                                                ButtonVariant::Ghost
                                            })
                                            .label(if is_recording_this {
                                                "Press keys… (Esc cancel)".to_string()
                                            } else {
                                                label
                                            })
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.shortcut_conflict = None;
                                                if ws.recording_shortcut == Some(sid) {
                                                    ws.recording_shortcut = None;
                                                } else {
                                                    ws.recording_shortcut = Some(sid);
                                                }
                                                cx.notify();
                                            })),
                                        )
                                        .when(is_customized, |h| {
                                            h.child(
                                                Button::new(SharedString::from(format!(
                                                    "reset-shortcut-{}",
                                                    sid.id()
                                                )))
                                                .ghost()
                                                .xsmall()
                                                .label("↺")
                                                .on_click(cx.listener(move |ws, _, _, cx| {
                                                    ws.reset_custom_shortcut(sid, cx);
                                                })),
                                            )
                                        }),
                                ),
                        );
                }
                if shown_count == 0 {
                    rows_col = rows_col.child(
                        div()
                            .p_3()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("No shortcuts match your filter."),
                    );
                }

                detail_body = detail_body
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        Button::new("keymap-tab-macos")
                                            .xsmall()
                                            .with_variant(if self.keymap_preset == "macos" {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .label(KeymapPreset::Native.label(platform))
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.set_keymap_preset("macos", cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("keymap-tab-datagrip")
                                            .xsmall()
                                            .with_variant(if self.keymap_preset == "datagrip" {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .label("DataGrip")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.set_keymap_preset("datagrip", cx);
                                            })),
                                    ),
                            )
                            .child(
                                Button::new("reset-all-shortcuts-btn")
                                    .secondary()
                                    .xsmall()
                                    .disabled(!has_custom)
                                    .label("Reset All Defaults")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.reset_all_custom_shortcuts(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .child(Input::new(&self.settings_shortcut_filter_input).small()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child("Click any shortcut pill to record a new key combination (Backspace clears, Esc cancels). Changes take effect immediately."),
                    )
                    .when_some(self.shortcut_conflict.clone(), |v, (target, ks, conflicts)| {
                        let key_lbl = format_keystroke_label(&ks, platform);
                        let conflict_names: String = conflicts
                            .iter()
                            .map(|c| c.description())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ks_reassign = ks.clone();
                        let conflicts_reassign = conflicts.clone();
                        v.child(
                            h_flex()
                                .w_full()
                                .p_2p5()
                                .rounded_md()
                                .bg(cx.theme().warning.opacity(0.12))
                                .border_1()
                                .border_color(cx.theme().warning.opacity(0.4))
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(cx.theme().foreground)
                                        .child(format!(
                                            "{key_lbl} is already assigned to: {conflict_names}"
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap_1()
                                        .child(
                                            Button::new("conflict-cancel-btn")
                                                .ghost()
                                                .xsmall()
                                                .label("Cancel")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.shortcut_conflict = None;
                                                    ws.recording_shortcut = None;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("conflict-reassign-btn")
                                                .primary()
                                                .xsmall()
                                                .label("Reassign")
                                                .on_click(cx.listener(move |ws, _, _, cx| {
                                                    for &other in &conflicts_reassign {
                                                        ws.custom_keybindings.insert(
                                                            other.id().to_string(),
                                                            String::new(),
                                                        );
                                                    }
                                                    ws.set_custom_shortcut(
                                                        target,
                                                        ks_reassign.clone(),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(rows_col);
            }
            SettingsCategory::Security => {
                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Password Storage Backend"),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        Button::new("settings-vault-local")
                                            .xsmall()
                                            .with_variant(
                                                if self.store.password_storage_backend()
                                                    == PasswordStorageBackend::LocalVault
                                                {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Secondary
                                                },
                                            )
                                            .label("Local Encrypted Vault (No Prompts)")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                let _ = ws.store.set_password_storage_backend(
                                                    PasswordStorageBackend::LocalVault,
                                                );
                                                ws.status_notice = Some(
                                                    "Password storage: Local AES-256-GCM Vault (no Keychain prompts)"
                                                        .into(),
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("settings-vault-keychain")
                                            .xsmall()
                                            .with_variant(
                                                if self.store.password_storage_backend()
                                                    == PasswordStorageBackend::MacOsKeychain
                                                {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Secondary
                                                },
                                            )
                                            .label(format!(
                                                "{} (Lazy)",
                                                PasswordStorageBackend::MacOsKeychain.label()
                                            ))
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                let _ = ws.store.set_password_storage_backend(
                                                    PasswordStorageBackend::MacOsKeychain,
                                                );
                                                ws.status_notice = Some(format!(
                                                    "Password storage: {} (loaded lazily on connect)",
                                                    PasswordStorageBackend::MacOsKeychain.label()
                                                ));
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(cx.theme().sidebar)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if self.store.password_storage_backend()
                                        == PasswordStorageBackend::LocalVault
                                    {
                                        format!(
                                            "AES-256-GCM encrypted file (chmod 600): {}",
                                            self.store.vault_path().display()
                                        )
                                    } else {
                                        PasswordStorageBackend::os_backend_description().to_string()
                                    }),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Saved SQL Scripts Folder"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Default directory shown in the Files explorer and Save Script dialogs"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex_1()
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(cx.theme().sidebar)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(self.scripts_dir.display().to_string()),
                                    )
                                    .child(
                                        Button::new("settings-choose-scripts-dir")
                                            .secondary()
                                            .small()
                                            .label("Choose Folder...")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.choose_scripts_folder(window, cx);
                                            })),
                                    ),
                            ),
                    );
            }
            SettingsCategory::AiAssistant => {
                if !self.ai_enabled {
                    detail_body = detail_body.child(
                        v_flex()
                            .w_full()
                            .p_5()
                            .gap_3()
                            .items_center()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(render_ui_icon(UiIcon::AiSpark, 22., cx.theme().primary))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("AI SQL Assistant is Disabled"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Strictly opt-in. Sends schema metadata only — never table rows. Zero telemetry."),
                            )
                            .child(
                                Button::new("settings-ai-enable-only-btn")
                                    .primary()
                                    .small()
                                    .label("Enable AI Assistant")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.ai_enabled = true;
                                        let _ = ws.store.set_setting(AI_ENABLED_KEY, "true");
                                        ws.ai_error = None;
                                        if ws.ai_provider == AiProvider::Ollama {
                                            ws.refresh_ollama_models(cx);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    );
                } else {
                    detail_body = detail_body
                        .child(
                            h_flex()
                                .w_full()
                                .p_3()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().foreground)
                                                .child("AI SQL Assistant is Enabled"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Sends active schema DDL & column names only — never table rows."),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .when(!self.show_ai_sidebar, |row| {
                                            row.child(
                                                Button::new("settings-ai-open-sidebar")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Open Sidebar")
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.show_settings_modal = false;
                                                        ws.ollama_dropdown_open_settings = false;
                                                        ws.show_ai_sidebar = true;
                                                        if ws.ai_provider == AiProvider::Ollama {
                                                            ws.refresh_ollama_models(cx);
                                                        }
                                                        ws.ai_prompt_input
                                                            .update(cx, |i, cx| i.focus(window, cx));
                                                        cx.notify();
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("settings-ai-disable-btn")
                                                .secondary()
                                                .xsmall()
                                                .label("Disable")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.ai_enabled = false;
                                                    ws.ollama_dropdown_open_settings = false;
                                                    let _ = ws
                                                        .store
                                                        .set_setting(AI_ENABLED_KEY, "false");
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child("Provider"),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            Button::new("ai-settings-prov-ollama")
                                                .small()
                                                .with_variant(
                                                    if self.ai_provider == AiProvider::Ollama {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    },
                                                )
                                                .label(AiProvider::Ollama.label())
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.set_ai_provider(
                                                        AiProvider::Ollama,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("ai-settings-prov-openai")
                                                .small()
                                                .with_variant(
                                                    if self.ai_provider
                                                        == AiProvider::OpenAiCompatible
                                                    {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    },
                                                )
                                                .label(AiProvider::OpenAiCompatible.label())
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.set_ai_provider(
                                                        AiProvider::OpenAiCompatible,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("ai-settings-prov-anthropic")
                                                .small()
                                                .with_variant(
                                                    if self.ai_provider == AiProvider::Anthropic {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    },
                                                )
                                                .label(AiProvider::Anthropic.label())
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.set_ai_provider(
                                                        AiProvider::Anthropic,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child("Endpoint URL"),
                                )
                                .child(Input::new(&self.ai_endpoint_input).small()),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child(if self.ai_provider == AiProvider::Ollama {
                                            "Ollama Model (Detected from /api/tags)"
                                        } else {
                                            "Model Name"
                                        }),
                                )
                                .child(if self.ai_provider == AiProvider::Ollama {
                                    self.render_ollama_model_picker("ai-settings-ollama", true, cx)
                                        .into_any_element()
                                } else {
                                    Input::new(&self.ai_model_input)
                                        .small()
                                        .into_any_element()
                                }),
                        )
                        .when(self.ai_provider.needs_api_key(), |col| {
                            col.child(
                                v_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child("API Key"),
                                    )
                                    .child(Input::new(&self.ai_key_input).small().mask_toggle()),
                            )
                        });
                }
            }
            SettingsCategory::PluginsUpdates => {
                let plugins_dir = default_plugins_dir();
                let mut plugin_cards = v_flex().w_full().gap_1p5();
                if self.loaded_plugins.is_empty() {
                    plugin_cards = plugin_cards.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("No custom plugins loaded yet. Click 'Create Sample Plugin' to generate a starter JSON pack."),
                    );
                } else {
                    for p in &self.loaded_plugins {
                        plugin_cards = plugin_cards.child(
                            v_flex()
                                .w_full()
                                .p_2p5()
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
                                                .text_color(cx.theme().foreground)
                                                .child(format!("{} v{}", p.name, p.version)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().primary)
                                                .child(format!(
                                                    "{} template(s) · {} dialect(s)",
                                                    p.export_templates.len(),
                                                    p.dialect_extensions.len()
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(p.description.clone()),
                                ),
                        );
                    }
                }

                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Export Templates & Dialect Plugins"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Folder: {}", plugins_dir.display())),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("plugins-create-sample")
                                            .secondary()
                                            .small()
                                            .label("Create Sample Plugin")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                let dir = default_plugins_dir();
                                                match install_sample_plugin(&dir) {
                                                    Ok(path) => {
                                                        ws.reload_plugins_from(&dir);
                                                        ws.status_notice = Some(format!(
                                                            "Installed sample plugin: {}",
                                                            path.display()
                                                        ));
                                                    }
                                                    Err(e) => {
                                                        ws.status_notice =
                                                            Some(format!("Plugin install failed: {e}"));
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("plugins-reload")
                                            .ghost()
                                            .small()
                                            .label("Reload Plugins")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                let dir = default_plugins_dir();
                                                ws.reload_plugins_from(&dir);
                                                ws.status_notice = Some(format!(
                                                    "Reloaded {} plugin(s) into SQL LSP & exporters",
                                                    ws.loaded_plugins.len()
                                                ));
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(plugin_cards),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(format!(
                                        "Software Updates (Current: v{})",
                                        env!("CARGO_PKG_VERSION")
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Opt-in manual check against GitHub Releases (zero background telemetry)."),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("check-updates-btn")
                                            .primary()
                                            .small()
                                            .label("Check for Updates")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.check_for_updates_now(cx);
                                            })),
                                    )
                                    .when_some(self.update_check_status.clone(), |row, msg| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().foreground)
                                                .child(msg),
                                        )
                                    })
                                    .when_some(self.update_release_url.clone(), |row, url| {
                                        row.child(
                                            Button::new("open-release-url-btn")
                                                .secondary()
                                                .xsmall()
                                                .label("Open Download Page ↗")
                                                .on_click(move |_, _, cx| {
                                                    cx.open_url(&url);
                                                }),
                                        )
                                    }),
                            ),
                    );
            }
        }

        v_flex()
            .id("settings-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            // Two-Pane JetBrains Body (Left Category Tree + Right Detail Pane)
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(nav_tree)
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .bg(cx.theme().popover)
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .w_full()
                                    .px_4()
                                    .py_3()
                                    .gap_0p5()
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child(format!(
                                                "Settings  ›  {}",
                                                self.settings_category.label()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(self.settings_category.subtitle()),
                                    ),
                            )
                            .child(detail_body),
                    ),
            )
            // JetBrains-style Footer Bar
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Changes are saved automatically"),
                    )
                    .child(
                        Button::new("settings-done-btn")
                            .primary()
                            .small()
                            .label("OK")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_settings_modal = false;
                                ws.ollama_dropdown_open_settings = false;
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(super) fn render_palette_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let mut list = v_flex()
            .id("palette-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_0p5()
            .p_1p5()
            .overflow_y_scroll()
            .track_scroll(&self.palette_scroll_handle);
        if self.palette_items.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(match self.palette_tab {
                        PaletteTab::All => "No matching tables, connections, scripts, or actions.",
                        PaletteTab::Actions => "No matching actions.",
                        PaletteTab::Connections => "No matching connections.",
                        PaletteTab::Objects => "No matching tables, views, or scripts.",
                    }),
            );
        } else {
            for (idx, item) in self.palette_items.iter().enumerate() {
                let is_selected = idx == self.palette_selected;
                let action = item.action.clone();
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("pal-item-{idx}")))
                        .w_full()
                        .flex_shrink_0()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .when(is_selected, |el| el.bg(tokens.selection_bg))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.close_palette(window, cx);
                            ws.execute_palette_action(action.clone(), window, cx);
                        }))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(px(74.))
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().muted_foreground)
                                        .whitespace_nowrap()
                                        .text_center()
                                        .child(item.category),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(item.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(cx.theme().muted_foreground)
                                                .truncate()
                                                .child(item.subtitle.clone()),
                                        ),
                                ),
                        )
                        .when_some(item.shortcut.clone(), |row, sc| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(cx.theme().secondary)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .whitespace_nowrap()
                                    .child(sc),
                            )
                        }),
                );
            }
        }

        let mut tab_strip = h_flex().items_center().gap_1();
        for &tab in PaletteTab::ALL {
            let is_active = self.palette_tab == tab;
            let sc_label = self.shortcut(tab.shortcut_id());
            tab_strip = tab_strip.child(
                h_flex()
                    .id(SharedString::from(format!("pal-tab-{tab:?}")))
                    .px_2()
                    .py_0p5()
                    .gap_1()
                    .rounded_sm()
                    .items_center()
                    .cursor_pointer()
                    .bg(if is_active {
                        cx.theme().primary.opacity(0.18)
                    } else {
                        gpui::transparent_black()
                    })
                    .border_1()
                    .border_color(if is_active {
                        cx.theme().primary.opacity(0.45)
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.set_palette_tab(tab, cx);
                        ws.palette_input.update(cx, |inp, cx| inp.focus(window, cx));
                    }))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_active {
                                cx.theme().foreground
                            } else {
                                cx.theme().muted_foreground
                            })
                            .whitespace_nowrap()
                            .child(tab.label()),
                    )
                    .when(sc_label != "Unbound", |el| {
                        el.child(
                            div()
                                .text_size(px(9.))
                                .text_color(cx.theme().muted_foreground)
                                .whitespace_nowrap()
                                .child(sc_label),
                        )
                    }),
            );
        }

        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .justify_center()
            .pt(px(72.))
            .on_click(cx.listener(|ws, _, window, cx| ws.close_palette(window, cx)))
            .child(
                v_flex()
                    .id("palette-card")
                    .key_context("CommandPalette")
                    .w(px(660.))
                    .max_h(px(480.))
                    .rounded_lg()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(tokens.modal_border)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .w_full()
                            .h(px(34.))
                            .px_3()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .bg(cx.theme().tab_bar)
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_shrink_0()
                                    .child(render_ui_icon(UiIcon::Search, 12., cx.theme().primary))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .whitespace_nowrap()
                                            .child("Command Palette"),
                                    ),
                            )
                            .child(tab_strip),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .p_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(Input::new(&self.palette_input)),
                    )
                    .child(list)
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .justify_between()
                            .bg(cx.theme().status_bar)
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("↑↓ Navigate · Tab Switch Tab · ↵ Select · Esc Close"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} matches", self.palette_items.len())),
                            ),
                    ),
            )
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_entry();
        let conn_name = active
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let engine_label = active
            .map(|e| e.config.engine().display_name())
            .unwrap_or("SQL");
        let notice = self
            .status_notice
            .clone()
            .unwrap_or_else(|| "Ready".to_string());
        let tab = self.active_tab();
        let agg_stats = {
            let tbl = tab.table_state.read(cx);
            let del = tbl.delegate();
            CellSelectionStats::compute(&del.display_result(), del.selection())
                .map(|s| s.format_bar())
        };
        let mut crumb = conn_name;
        if let Some(ref db) = self.active_database {
            crumb.push_str(&format!(" › {db}"));
        }
        if let Some(ref sch) = self.active_schema {
            crumb.push_str(&format!(" › {sch}"));
        }

        h_flex()
            .w_full()
            .h(px(24.))
            .px_2p5()
            .items_center()
            .justify_between()
            .bg(cx.theme().status_bar)
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .overflow_hidden()
                    .child(div().w(px(7.)).h(px(7.)).rounded_full().bg(
                        if tab.last_error.is_some() {
                            cx.theme().danger
                        } else if tab.is_running
                            || self.is_connecting
                            || self.is_testing_connection
                            || self.is_committing
                            || self.is_switching_database
                        {
                            cx.theme().warning
                        } else {
                            cx.theme().success
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(crumb),
                    )
                    .child(div().w(px(1.)).h(px(10.)).bg(cx.theme().border))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(notice),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_shrink_0()
                    .when_some(agg_stats, |row, stats| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().primary)
                                .child(stats),
                        )
                        .child(div().w(px(1.)).h(px(10.)).bg(cx.theme().border))
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(engine_label),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child("UTF-8"),
                    ),
            )
    }

    pub(super) fn persist_and_reapply_keybindings(&mut self, cx: &mut Context<Self>) {
        if let Ok(json) = serde_json::to_string(&self.custom_keybindings) {
            let _ = self.store.set_setting(CUSTOM_KEYBINDINGS_KEY, &json);
        }
        let preset = self.keymap_preset_enum();
        let overrides = self.custom_keybindings.clone();
        reapply_keybindings(preset, &overrides, cx);
        if self.show_palette {
            self.refresh_palette_items(cx);
        }
        cx.notify();
    }

    pub(super) fn set_custom_shortcut(
        &mut self,
        id: ShortcutId,
        keystroke: String,
        cx: &mut Context<Self>,
    ) {
        let norm = crate::keymap::normalize_keystroke(&keystroke);
        let default_ks = crate::keymap::normalize_keystroke(crate::keymap::default_keystroke(
            id,
            self.keymap_preset_enum(),
            Platform::current(),
        ));
        if norm == default_ks {
            self.custom_keybindings.remove(id.id());
        } else {
            self.custom_keybindings
                .insert(id.id().to_string(), norm.clone());
        }
        self.recording_shortcut = None;
        self.shortcut_conflict = None;
        let display = format_keystroke_label(&norm, Platform::current());
        self.status_notice = Some(format!("Shortcut '{}' set to {display}", id.description()));
        self.persist_and_reapply_keybindings(cx);
    }

    pub(super) fn reset_custom_shortcut(&mut self, id: ShortcutId, cx: &mut Context<Self>) {
        self.custom_keybindings.remove(id.id());
        self.recording_shortcut = None;
        self.shortcut_conflict = None;
        self.status_notice = Some(format!("Reset shortcut '{}' to default", id.description()));
        self.persist_and_reapply_keybindings(cx);
    }

    pub(super) fn reset_all_custom_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.custom_keybindings.clear();
        self.recording_shortcut = None;
        self.shortcut_conflict = None;
        self.status_notice = Some("Reset all keyboard shortcuts to preset defaults".to_string());
        self.persist_and_reapply_keybindings(cx);
    }

    pub(super) fn handle_shortcut_record_key_down(
        &mut self,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.recording_shortcut else {
            return false;
        };
        let key_lower = ev.keystroke.key.trim().to_ascii_lowercase();
        let mods = ev.keystroke.modifiers;
        let has_any_mod = mods.control || mods.alt || mods.shift || mods.platform;

        if key_lower == "escape" && !has_any_mod {
            self.recording_shortcut = None;
            self.shortcut_conflict = None;
            cx.notify();
            return true;
        }
        if (key_lower == "backspace" || key_lower == "delete") && !has_any_mod {
            self.set_custom_shortcut(target, String::new(), cx);
            return true;
        }
        let Some(ks) = keystroke_from_key_down(ev) else {
            return true;
        };
        let conflicts = find_keybinding_conflicts(
            target,
            &ks,
            self.keymap_preset_enum(),
            Platform::current(),
            &self.custom_keybindings,
        );
        if !conflicts.is_empty() {
            self.shortcut_conflict = Some((target, ks, conflicts));
            self.recording_shortcut = None;
            cx.notify();
            return true;
        }
        self.set_custom_shortcut(target, ks, cx);
        true
    }

    pub(super) fn set_keymap_preset(&mut self, preset: &str, cx: &mut Context<Self>) {
        self.keymap_preset = preset.to_string();
        let _ = self.store.set_setting(KEYMAP_PRESET_KEY, preset);
        let label = KeymapPreset::from_id(preset).label(Platform::current());
        self.status_notice = Some(format!("Keymap preset set to {label}"));
        let overrides = self.custom_keybindings.clone();
        reapply_keybindings(KeymapPreset::from_id(preset), &overrides, cx);
        if self.show_palette {
            self.refresh_palette_items(cx);
        }
        cx.notify();
    }

    pub(super) fn reload_plugins_from(&mut self, dir: &std::path::Path) {
        self.loaded_plugins = load_plugins(dir);
        if let Ok(mut guard) = self.shared_plugins.write() {
            *guard = self.loaded_plugins.clone();
        }
    }

    pub(super) fn sync_live_templates_to_store_and_lsp(&mut self) {
        if let Ok(json) = serde_json::to_string(&self.custom_live_templates) {
            let _ = self.store.set_setting(CUSTOM_LIVE_TEMPLATES_KEY, &json);
        }
        if let Ok(mut guard) = self.shared_live_templates.write() {
            *guard = self.custom_live_templates.clone();
        }
    }

    pub(super) fn add_custom_live_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trigger = self
            .live_tpl_trigger_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let description = self.live_tpl_desc_input.read(cx).value().trim().to_string();
        let body = self.live_tpl_body_input.read(cx).value().trim().to_string();

        if trigger.is_empty()
            || !trigger
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.live_tpl_error =
                Some("Trigger must be non-empty alphanumeric / underscore (e.g. top10)".into());
            cx.notify();
            return;
        }
        if body.is_empty() {
            self.live_tpl_error = Some("Enter SQL template body text".into());
            cx.notify();
            return;
        }

        self.custom_live_templates
            .retain(|t| !t.trigger.eq_ignore_ascii_case(&trigger));
        self.custom_live_templates.push(LiveTemplate {
            trigger: trigger.clone(),
            body,
            description,
        });
        self.custom_live_templates
            .sort_by_key(|a| a.trigger.to_lowercase());
        self.live_tpl_error = None;
        self.sync_live_templates_to_store_and_lsp();

        self.live_tpl_trigger_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.live_tpl_desc_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.live_tpl_body_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.status_notice = Some(format!("Saved SQL live template '{trigger}'"));
        cx.notify();
    }

    pub(super) fn remove_custom_live_template(&mut self, trigger: &str, cx: &mut Context<Self>) {
        self.custom_live_templates
            .retain(|t| !t.trigger.eq_ignore_ascii_case(trigger));
        self.sync_live_templates_to_store_and_lsp();
        self.status_notice = Some(format!("Removed SQL live template '{trigger}'"));
        cx.notify();
    }

    pub(super) fn render_prod_confirm_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let conn_name = self
            .active_entry()
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "PRODUCTION".to_string());
        let typed = self.prod_confirm_input.read(cx).value().trim().to_string();
        let matches_name = typed == conn_name;
        let warnings_text = self.prod_confirm_warnings.join(" · ");

        let tokens = DataGripTokens::for_theme(cx);

        v_flex()
            .id("prod-confirm-card")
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
                    .bg(tokens.error_bg)
                    .border_b_1()
                    .border_color(tokens.error_border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(tokens.error_title)
                            .child("⚠ Production Destructive Query Guard"),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_2p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(format!("Detected: {warnings_text}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Type the exact production connection name \"{conn_name}\" to proceed:"
                            )),
                    )
                    .child(Input::new(&self.prod_confirm_input).small()),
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
                        Button::new("cancel-prod-guard")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.show_prod_confirm_modal = false;
                                ws.prod_confirm_statements.clear();
                                ws.prod_confirm_input
                                    .update(cx, |i, cx| i.set_value("", window, cx));
                                cx.notify();
                            })),
                    )
                    .when(matches_name, |row| {
                        row.child(
                            Button::new("confirm-prod-guard")
                                .danger()
                                .small()
                                .label("Execute on PROD")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    let stmts = std::mem::take(&mut ws.prod_confirm_statements);
                                    ws.show_prod_confirm_modal = false;
                                    ws.prod_confirm_input
                                        .update(cx, |i, cx| i.set_value("", window, cx));
                                    ws.execute_statements_checked_params(stmts, cx);
                                })),
                        )
                    }),
            )
    }

    // =========================================================================
    // P3 (v0.12.0): Vim Mode, Custom Themes, Charts SVG, Session Monitor & AI
    // =========================================================================

    pub(super) fn apply_custom_theme(
        &mut self,
        def: CustomThemeDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        def.apply(Some(window), cx);
        Theme::global_mut(cx).mono_font_size = px(self.editor_font_size);
        self.active_custom_theme_id = Some(def.id.clone());
        let _ = self.store.set_setting(ACTIVE_CUSTOM_THEME_KEY, &def.id);
        self.status_notice = Some(format!("Applied custom theme '{}'", def.name));
        cx.notify();
    }

    pub(super) fn reload_custom_themes_from_disk(&mut self, cx: &mut Context<Self>) {
        self.custom_themes = load_custom_themes();
        self.status_notice = Some(format!(
            "Loaded {} custom theme(s) from {}",
            self.custom_themes.len(),
            custom_themes_dir().display()
        ));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, clamp_window_size, compute_dialog_bounds_on_display, point, px, size};
    use std::prelude::v1::test;

    #[test]
    fn clamp_window_size_enforces_bounds_and_rounds() {
        assert_eq!(clamp_window_size(400.0, 300.0), (960.0, 640.0));
        assert_eq!(clamp_window_size(5000.0, 3000.0), (2560.0, 1600.0));
        assert_eq!(clamp_window_size(1440.6, 900.4), (1441.0, 900.0));
        assert_eq!(clamp_window_size(960.0, 640.0), (960.0, 640.0));
        assert_eq!(clamp_window_size(2560.0, 1600.0), (2560.0, 1600.0));
    }

    #[test]
    fn compute_dialog_bounds_centers_over_parent_and_clamps_to_active_display() {
        let display = Bounds::new(point(px(0.), px(25.)), size(px(1920.), px(1055.)));
        let parent = Bounds::new(point(px(200.), px(100.)), size(px(1200.), px(800.)));
        let dialog = size(px(600.), px(400.));

        let centered = compute_dialog_bounds_on_display(Some(parent), display, dialog);
        assert_eq!(centered.origin, point(px(500.), px(300.)));
        assert_eq!(centered.size, dialog);

        // Parent near left/top edge clamps cleanly inside visible display bounds (below menu bar)
        let edge_parent = Bounds::new(point(px(-100.), px(0.)), size(px(500.), px(300.)));
        let clamped_top_left = compute_dialog_bounds_on_display(Some(edge_parent), display, dialog);
        assert_eq!(clamped_top_left.origin, point(px(0.), px(25.)));

        // Secondary display with negative or offset origin (e.g. X11/Windows global coords)
        let left_display = Bounds::new(point(px(-1440.), px(0.)), size(px(1440.), px(900.)));
        let left_parent = Bounds::new(point(px(-1240.), px(100.)), size(px(1000.), px(700.)));
        let on_left = compute_dialog_bounds_on_display(Some(left_parent), left_display, dialog);
        assert_eq!(on_left.origin, point(px(-1040.), px(250.)));

        // Dialog larger than display shrinks to fit display bounds
        let tiny_display = Bounds::new(point(px(0.), px(25.)), size(px(500.), px(350.)));
        let fitted = compute_dialog_bounds_on_display(None, tiny_display, dialog);
        assert_eq!(fitted.origin, point(px(0.), px(25.)));
        assert_eq!(fitted.size, size(px(500.), px(350.)));
    }
}

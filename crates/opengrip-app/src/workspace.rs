use crate::results_table::QueryTableDelegate;
use crate::runtime;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputState};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, ThemeMode, h_flex, h_resizable, resizable_panel, v_flex,
    v_resizable,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_core::{
    CancelHandle, ConnectionConfig, DatabaseDriver, EngineKind, QueryResult, SchemaInfo,
    TableInfo,
};
use opengrip_sql::{SafetyWarning, analyze_sql};
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

const DEFAULT_MAX_ROWS: usize = 5_000;

const DEMO_INITIAL_SQL: &str = r#"-- Welcome to OpenGrip! Press Cmd+Enter (or click Run) to execute.
-- Click any table in the left Schema Explorer to preview its rows.
SELECT
    o.name AS organization,
    p.slug AS project,
    p.language,
    p.monthly_requests,
    p.p99_latency_ms,
    COUNT(d.id) AS deployments
FROM projects p
JOIN organizations o ON o.id = p.org_id
LEFT JOIN deployments d ON d.project_id = p.id
GROUP BY p.id
ORDER BY p.monthly_requests DESC;
"#;

actions!(
    opengrip,
    [RunQuery, CancelQuery, ToggleConnect, RefreshSchema, Quit]
);

#[derive(Clone)]
struct ConnectionEntry {
    config: ConnectionConfig,
    driver: Arc<dyn DatabaseDriver>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectFormEngine {
    Postgres,
    Sqlite,
}

pub struct OpenGripWorkspace {
    focus_handle: FocusHandle,
    connections: Vec<ConnectionEntry>,
    active_connection_id: Uuid,
    schemas: Vec<SchemaInfo>,
    expanded_tables: HashSet<String>,
    selected_table: Option<String>,

    editor_state: Entity<EditorState>,
    table_state: Entity<TableState<QueryTableDelegate>>,

    is_running: bool,
    active_cancel: Option<CancelHandle>,
    last_result: Option<QueryResult>,
    last_error: Option<String>,
    status_notice: Option<String>,
    safety_warnings: Vec<SafetyWarning>,

    show_connect_panel: bool,
    connect_engine: ConnectFormEngine,
    connect_read_only: bool,
    connect_name_input: Entity<InputState>,
    connect_uri_input: Entity<InputState>,
    connect_error: Option<String>,
    is_connecting: bool,

    is_dark: bool,
}

impl OpenGripWorkspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let demo_config = ConnectionConfig::demo_sqlite();
        let demo_id = demo_config.id;
        let demo_driver = opengrip_drivers::connect_demo()
            .expect("Built-in SQLite demo database must initialize");

        let editor_state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .default_value(DEMO_INITIAL_SQL)
        });

        let table_state = cx.new(|cx| {
            TableState::new(QueryTableDelegate::empty(), window, cx)
                .cell_selectable(true)
                .row_selectable(true)
                .col_resizable(true)
        });

        let connect_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Connection name (e.g. Local Postgres)")
                .default_value("Local Postgres")
        });

        let connect_uri_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("postgres://user:pass@localhost:5432/postgres")
                .default_value("postgres://postgres@localhost:5432/postgres")
        });

        let mut workspace = Self {
            focus_handle: cx.focus_handle(),
            connections: vec![ConnectionEntry {
                config: demo_config,
                driver: demo_driver,
            }],
            active_connection_id: demo_id,
            schemas: Vec::new(),
            expanded_tables: HashSet::new(),
            selected_table: None,
            editor_state,
            table_state,
            is_running: false,
            active_cancel: None,
            last_result: None,
            last_error: None,
            status_notice: Some("Ready — connected to built-in Demo SQLite".to_string()),
            safety_warnings: Vec::new(),
            show_connect_panel: false,
            connect_engine: ConnectFormEngine::Postgres,
            connect_read_only: false,
            connect_name_input,
            connect_uri_input,
            connect_error: None,
            is_connecting: false,
            is_dark: true,
        };

        workspace.refresh_schema(cx);
        workspace.run_editor_query(cx);
        workspace
    }

    fn active_entry(&self) -> Option<&ConnectionEntry> {
        self.connections
            .iter()
            .find(|c| c.config.id == self.active_connection_id)
    }

    fn active_driver(&self) -> Option<Arc<dyn DatabaseDriver>> {
        self.active_entry().map(|c| Arc::clone(&c.driver))
    }

    fn active_engine(&self) -> EngineKind {
        self.active_entry()
            .map(|c| c.config.engine())
            .unwrap_or(EngineKind::Sqlite)
    }

    fn refresh_schema(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            return;
        };
        let target_id = self.active_connection_id;
        let rx = runtime::spawn_db(async move { driver.load_schema().await });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if ws.active_connection_id != target_id {
                    return;
                }
                match outcome {
                    Ok(schemas) => {
                        ws.schemas = schemas;
                        ws.last_error = None;
                    }
                    Err(err) => {
                        ws.last_error = Some(format!("Schema load failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_editor_query(&mut self, cx: &mut Context<Self>) {
        let sql = self.editor_state.read(cx).value().to_string();
        self.execute_sql(sql, cx);
    }

    fn execute_sql(&mut self, sql: String, cx: &mut Context<Self>) {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return;
        }
        let Some(driver) = self.active_driver() else {
            self.last_error = Some("No active database connection".to_string());
            cx.notify();
            return;
        };

        let analysis = analyze_sql(trimmed, self.active_engine());
        self.safety_warnings = analysis.warnings;
        self.is_running = true;
        self.last_error = None;
        self.status_notice = Some("Running query...".to_string());
        self.active_cancel = driver.cancel_handle();
        cx.notify();

        let sql_owned = trimmed.to_string();
        let rx = runtime::spawn_db(async move {
            driver.execute_query(&sql_owned, DEFAULT_MAX_ROWS).await
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_running = false;
                ws.active_cancel = None;

                match outcome {
                    Ok(result) => {
                        let notice = if let Some(affected) = result.rows_affected {
                            format!(
                                "Executed OK — {affected} row(s) affected in {} ms",
                                result.elapsed_ms
                            )
                        } else if result.truncated {
                            format!(
                                "Showing first {} rows (truncated) · {} ms",
                                result.rows.len(),
                                result.elapsed_ms
                            )
                        } else {
                            format!(
                                "{} row(s) · {} col(s) · {} ms",
                                result.rows.len(),
                                result.columns.len(),
                                result.elapsed_ms
                            )
                        };
                        ws.status_notice = Some(notice);
                        ws.last_result = Some(result.clone());
                        ws.table_state.update(cx, |table, cx| {
                            table.delegate_mut().set_result(result);
                            table.refresh(cx);
                        });
                        if analysis.is_write {
                            ws.refresh_schema(cx);
                        }
                    }
                    Err(err) => {
                        ws.last_error = Some(err.to_string());
                        ws.status_notice = Some("Query failed".to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_query(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.active_cancel.take() {
            cancel.cancel();
            self.status_notice = Some("Cancelling query...".to_string());
            cx.notify();
        }
    }

    fn preview_table(
        &mut self,
        table: &TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let qname = match self.active_engine() {
            EngineKind::Sqlite => format!("\"{}\"", table.name.replace('"', "\"\"")),
            EngineKind::Postgres => {
                if table.schema.is_empty() {
                    format!("\"{}\"", table.name.replace('"', "\"\""))
                } else {
                    format!(
                        "\"{}\".\"{}\"",
                        table.schema.replace('"', "\"\""),
                        table.name.replace('"', "\"\"")
                    )
                }
            }
        };

        let sql = format!("SELECT * FROM {qname} LIMIT 200;");
        self.selected_table = Some(table.qualified_name());
        self.editor_state.update(cx, |ed, cx| {
            ed.set_value(sql.clone(), window, cx);
        });
        self.execute_sql(sql, cx);
    }

    fn switch_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.active_connection_id == id {
            return;
        }
        self.active_connection_id = id;
        self.schemas.clear();
        self.expanded_tables.clear();
        self.selected_table = None;
        self.last_error = None;
        if let Some(entry) = self.active_entry() {
            self.status_notice = Some(format!("Switched to {}", entry.config.name));
        }
        self.refresh_schema(cx);
        cx.notify();
    }

    fn switch_connect_engine(
        &mut self,
        engine: ConnectFormEngine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_engine = engine;
        self.connect_error = None;
        match engine {
            ConnectFormEngine::Postgres => {
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local Postgres", window, cx);
                });
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value("postgres://postgres@localhost:5432/postgres", window, cx);
                });
            }
            ConnectFormEngine::Sqlite => {
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local SQLite", window, cx);
                });
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value("/tmp/opengrip.sqlite", window, cx);
                });
            }
        }
        cx.notify();
    }

    fn submit_new_connection(&mut self, cx: &mut Context<Self>) {
        let name = self.connect_name_input.read(cx).value().trim().to_string();
        let target_str = self.connect_uri_input.read(cx).value().trim().to_string();

        if target_str.is_empty() {
            self.connect_error = Some("Please enter a PostgreSQL URI or SQLite file path.".into());
            cx.notify();
            return;
        }

        let display_name = if name.is_empty() {
            match self.connect_engine {
                ConnectFormEngine::Postgres => "PostgreSQL".to_string(),
                ConnectFormEngine::Sqlite => "SQLite".to_string(),
            }
        } else {
            name
        };

        let mut cfg = match self.connect_engine {
            ConnectFormEngine::Postgres => {
                match ConnectionConfig::from_postgres_uri(display_name, &target_str) {
                    Ok(c) => c,
                    Err(msg) => {
                        self.connect_error = Some(msg);
                        cx.notify();
                        return;
                    }
                }
            }
            ConnectFormEngine::Sqlite => ConnectionConfig::sqlite_file(display_name, target_str),
        };
        cfg.read_only = self.connect_read_only;

        self.is_connecting = true;
        self.connect_error = None;
        cx.notify();

        let cfg_clone = cfg.clone();
        let rx = runtime::spawn_db(async move {
            let driver = opengrip_drivers::connect(&cfg_clone).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(driver)
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_connecting = false;
                match outcome {
                    Ok(driver) => {
                        let new_id = cfg.id;
                        let name = cfg.name.clone();
                        ws.connections.push(ConnectionEntry {
                            config: cfg,
                            driver,
                        });
                        ws.show_connect_panel = false;
                        ws.connect_error = None;
                        ws.switch_connection(new_id, cx);
                        ws.status_notice = Some(format!("Connected to {name}"));
                    }
                    Err(err) => {
                        ws.connect_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy_results_csv(&mut self, cx: &mut Context<Self>) {
        if let Some(res) = &self.last_result {
            cx.write_to_clipboard(ClipboardItem::new_string(res.to_csv()));
            self.status_notice = Some(format!("Copied {} rows as CSV", res.rows.len()));
            cx.notify();
        }
    }

    fn copy_results_json(&mut self, cx: &mut Context<Self>) {
        if let Some(res) = &self.last_result {
            cx.write_to_clipboard(ClipboardItem::new_string(res.to_json_pretty()));
            self.status_notice = Some(format!("Copied {} rows as JSON", res.rows.len()));
            cx.notify();
        }
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_dark = !self.is_dark;
        let mode = if self.is_dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        cx.notify();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_entry();
        let active_name = active
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let engine_badge = active
            .map(|e| e.config.engine().display_name())
            .unwrap_or("None");
        let env_badge = active
            .map(|e| e.config.environment.label())
            .unwrap_or("LOCAL");
        let is_read_only = active.is_some_and(|e| e.config.read_only);
        let has_rows = self.last_result.as_ref().is_some_and(|r| !r.rows.is_empty());

        h_flex()
            .w_full()
            .h(px(46.))
            .px_3()
            .gap_2()
            .items_center()
            .justify_between()
            .bg(cx.theme().title_bar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(cx.theme().foreground)
                            .child("OpenGrip"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(cx.theme().secondary)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().secondary_foreground)
                            .child(engine_badge),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(active_name),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().muted)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(env_badge),
                    )
                    .when(is_read_only, |this| {
                        this.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().warning)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().background)
                                .child("READ-ONLY"),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new("run-query")
                            .primary()
                            .small()
                            .label(if self.is_running { "Running..." } else { "▶ Run (⌘↵)" })
                            .on_click(cx.listener(|ws, _, _, cx| ws.run_editor_query(cx))),
                    )
                    .when(self.is_running, |this| {
                        this.child(
                            Button::new("cancel-query")
                                .danger()
                                .small()
                                .label("Stop")
                                .on_click(cx.listener(|ws, _, _, cx| ws.cancel_query(cx))),
                        )
                    })
                    .child(
                        Button::new("connect-btn")
                            .small()
                            .label(if self.show_connect_panel {
                                "Close Connect"
                            } else {
                                "+ Connect"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_connect_panel = !ws.show_connect_panel;
                                ws.connect_error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("refresh-schema")
                            .ghost()
                            .small()
                            .label("↻ Schema")
                            .on_click(cx.listener(|ws, _, _, cx| ws.refresh_schema(cx))),
                    )
                    .when(has_rows, |this| {
                        this.child(
                            Button::new("copy-csv")
                                .ghost()
                                .small()
                                .label("Copy CSV")
                                .on_click(cx.listener(|ws, _, _, cx| ws.copy_results_csv(cx))),
                        )
                        .child(
                            Button::new("copy-json")
                                .ghost()
                                .small()
                                .label("Copy JSON")
                                .on_click(cx.listener(|ws, _, _, cx| ws.copy_results_json(cx))),
                        )
                    })
                    .child(
                        Button::new("toggle-theme")
                            .ghost()
                            .small()
                            .label(if self.is_dark { "☀ Light" } else { "☾ Dark" })
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.toggle_theme(window, cx);
                            })),
                    ),
            )
    }

    fn render_connect_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_pg = self.connect_engine == ConnectFormEngine::Postgres;
        let uri_label = if is_pg {
            "PostgreSQL URI"
        } else {
            "SQLite File Path"
        };

        v_flex()
            .w_full()
            .px_4()
            .py_3()
            .gap_2p5()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("New Database Connection"),
                            )
                            .child(
                                Button::new("pick-pg")
                                    .small()
                                    .with_variant(if is_pg {
                                        gpui_kit::component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_kit::component::button::ButtonVariant::Secondary
                                    })
                                    .label("PostgreSQL")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.switch_connect_engine(
                                            ConnectFormEngine::Postgres,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("pick-sqlite")
                                    .small()
                                    .with_variant(if !is_pg {
                                        gpui_kit::component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_kit::component::button::ButtonVariant::Secondary
                                    })
                                    .label("SQLite File")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.switch_connect_engine(
                                            ConnectFormEngine::Sqlite,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        Button::new("toggle-ro")
                            .small()
                            .ghost()
                            .label(if self.connect_read_only {
                                "☑ Read-Only"
                            } else {
                                "☐ Read-Only"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.connect_read_only = !ws.connect_read_only;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_end()
                    .child(
                        v_flex()
                            .w(px(220.))
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Display Name"),
                            )
                            .child(Input::new(&self.connect_name_input).small()),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(uri_label),
                            )
                            .child(Input::new(&self.connect_uri_input).small()),
                    )
                    .child(
                        Button::new("submit-connect")
                            .primary()
                            .small()
                            .label(if self.is_connecting {
                                "Connecting..."
                            } else {
                                "Connect"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| ws.submit_new_connection(cx))),
                    ),
            )
            .when_some(self.connect_error.clone(), |this, err| {
                this.child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(cx.theme().danger)
                        .text_xs()
                        .text_color(cx.theme().danger_foreground)
                        .child(err),
                )
            })
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut conn_list = v_flex().w_full().gap_0p5();
        for entry in &self.connections {
            let id = entry.config.id;
            let is_active = id == self.active_connection_id;
            let engine_tag = match entry.config.engine() {
                EngineKind::Sqlite => "SQLite",
                EngineKind::Postgres => "PG",
            };

            conn_list = conn_list.child(
                div()
                    .id(SharedString::from(format!("conn-{id}")))
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| ws.switch_connection(id, cx)))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(entry.config.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(engine_tag),
                            ),
                    ),
            );
        }

        let mut schema_tree = v_flex().w_full().gap_1p5();
        if self.schemas.is_empty() {
            schema_tree = schema_tree.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No tables found in this database."),
            );
        } else {
            for schema in &self.schemas {
                let mut table_rows = v_flex().w_full().gap_0p5();
                for table in &schema.tables {
                    let qname = table.qualified_name();
                    let expanded = self.expanded_tables.contains(&qname);
                    let selected = self.selected_table.as_deref() == Some(qname.as_str());
                    let table_for_preview = table.clone();
                    let qname_for_toggle = qname.clone();

                    let row_meta = table
                        .row_estimate
                        .map(|n| format!("{n}"))
                        .unwrap_or_else(|| table.kind.badge().to_string());

                    let mut table_block = v_flex().w_full().child(
                        h_flex()
                            .id(SharedString::from(format!("tbl-{qname}")))
                            .w_full()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .cursor_pointer()
                            .when(selected, |el| el.bg(cx.theme().sidebar_accent))
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if !ws.expanded_tables.remove(&qname_for_toggle) {
                                    ws.expanded_tables.insert(qname_for_toggle.clone());
                                }
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if expanded { "▾" } else { "▸" }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(table.name.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(row_meta),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!("preview-{qname}")))
                                            .ghost()
                                            .xsmall()
                                            .label("▶")
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.preview_table(&table_for_preview, window, cx);
                                            })),
                                    ),
                            ),
                    );

                    if expanded {
                        let mut cols_list = v_flex()
                            .w_full()
                            .pl_5()
                            .pr_2()
                            .py_0p5()
                            .gap_0p5();
                        for col in &table.columns {
                            cols_list = cols_list.child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .overflow_hidden()
                                            .when(col.is_primary_key, |this| {
                                                this.child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(cx.theme().warning)
                                                        .child("PK"),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().foreground)
                                                    .truncate()
                                                    .child(col.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(col.data_type.to_lowercase()),
                                    ),
                            );
                        }
                        table_block = table_block.child(cols_list);
                    }

                    table_rows = table_rows.child(table_block);
                }

                schema_tree = schema_tree.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .px_2()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("SCHEMA · {}", schema.name)),
                        )
                        .child(table_rows),
                );
            }
        }

        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .p_2()
            .gap_3()
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("CONNECTIONS"),
                    )
                    .child(conn_list),
            )
            .child(
                div()
                    .w_full()
                    .h(px(1.))
                    .bg(cx.theme().sidebar_border),
            )
            .child(
                v_flex()
                    .id("schema-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(schema_tree),
            )
    }

    fn render_editor_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .h(px(30.))
                    .px_3()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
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
                                    .text_color(cx.theme().foreground)
                                    .child("console.sql"),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(cx.theme().muted)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("SQL · Tree-sitter"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("⌘↵ Run Query"),
                    ),
            )
            .when(!self.safety_warnings.is_empty(), |this| {
                let warning_text = self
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
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .p_1()
                    .overflow_hidden()
                    .child(
                        Editor::new(&self.editor_state)
                            .bordered(false)
                            .h(relative(1.)),
                    ),
            )
    }

    fn render_results_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let header_summary = if self.is_running {
            "Executing...".to_string()
        } else if let Some(res) = &self.last_result {
            if let Some(affected) = res.rows_affected {
                format!("{affected} row(s) affected · {} ms", res.elapsed_ms)
            } else {
                format!(
                    "{} rows × {} columns · {} ms",
                    res.rows.len(),
                    res.columns.len(),
                    res.elapsed_ms
                )
            }
        } else {
            "No results yet".to_string()
        };

        let body: AnyElement = if let Some(err) = &self.last_error {
            div()
                .size_full()
                .p_4()
                .child(
                    v_flex()
                        .p_3()
                        .gap_1()
                        .rounded_md()
                        .bg(cx.theme().danger)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(cx.theme().danger_foreground)
                                .child("SQL Error"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger_foreground)
                                .child(err.clone()),
                        ),
                )
                .into_any_element()
        } else if let Some(res) = &self.last_result {
            if res.columns.is_empty() {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        res.rows_affected
                            .map(|n| format!("Command completed cleanly ({n} rows affected)."))
                            .unwrap_or_else(|| "Query returned no columns.".to_string()),
                    )
                    .into_any_element()
            } else {
                div()
                    .size_full()
                    .child(
                        DataTable::new(&self.table_state)
                            .stripe(true)
                            .bordered(true)
                            .small(),
                    )
                    .into_any_element()
            }
        } else {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Press ⌘↵ to run your SQL query")
                .into_any_element()
        };

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .h(px(30.))
                    .px_3()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
                    .border_t_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child("Results"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(header_summary),
                    ),
            )
            .child(div().flex_1().w_full().overflow_hidden().child(body))
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let subtitle = self
            .active_entry()
            .map(|e| e.config.subtitle())
            .unwrap_or_else(|| "No connection".to_string());
        let notice = self
            .status_notice
            .clone()
            .unwrap_or_else(|| "Ready".to_string());

        h_flex()
            .w_full()
            .h(px(26.))
            .px_3()
            .items_center()
            .justify_between()
            .bg(cx.theme().status_bar)
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .rounded_full()
                            .bg(if self.last_error.is_some() {
                                cx.theme().danger
                            } else if self.is_running {
                                cx.theme().warning
                            } else {
                                cx.theme().success
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(notice),
            )
    }
}

impl Focusable for OpenGripWorkspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for OpenGripWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .key_context("OpenGrip")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|ws, _: &RunQuery, _, cx| ws.run_editor_query(cx)))
            .on_action(cx.listener(|ws, _: &CancelQuery, _, cx| ws.cancel_query(cx)))
            .on_action(cx.listener(|ws, _: &ToggleConnect, _, cx| {
                ws.show_connect_panel = !ws.show_connect_panel;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &RefreshSchema, _, cx| ws.refresh_schema(cx)))
            .on_action(|_: &Quit, _, cx| cx.quit())
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_toolbar(cx))
            .when(self.show_connect_panel, |this| {
                this.child(self.render_connect_panel(cx))
            })
            .child(
                div().flex_1().w_full().overflow_hidden().child(
                    h_resizable("main-horizontal-split")
                        .child(
                            resizable_panel()
                                .size(px(270.))
                                .size_range(px(190.)..px(460.))
                                .child(self.render_sidebar(cx)),
                        )
                        .child(
                            resizable_panel().child(
                                v_resizable("editor-results-split")
                                    .child(
                                        resizable_panel()
                                            .size(px(280.))
                                            .size_range(px(120.)..px(600.))
                                            .child(self.render_editor_pane(cx)),
                                    )
                                    .child(
                                        resizable_panel()
                                            .child(self.render_results_pane(cx)),
                                    ),
                            ),
                        ),
                ),
            )
            .child(self.render_status_bar(cx))
    }
}

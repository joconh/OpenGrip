use super::*;

/// Grouped state for the interactive 2D ER Diagram canvas.
pub(super) struct ErCanvasState {
    pub(super) zoom: f32,
    pub(super) pan: (f32, f32),
    pub(super) page: usize,
    pub(super) focus_table: Option<String>,
    pub(super) focus_hops: usize,
    pub(super) cached_diagram: Option<ErDiagram>,
    pub(super) cached_layout: Option<ErLayeredLayout>,
    pub(super) cache_key: Option<(Uuid, usize, Option<String>, usize)>,
    pub(super) node_overrides: HashMap<String, (f32, f32)>,
    pub(super) dragging_pan: Option<(Point<Pixels>, (f32, f32))>,
    pub(super) dragging_node: Option<(String, Point<Pixels>, (f32, f32))>,
    pub(super) drag_moved: bool,
}

impl Default for ErCanvasState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: (0.0, 0.0),
            page: 0,
            focus_table: None,
            focus_hops: 1,
            cached_diagram: None,
            cached_layout: None,
            cache_key: None,
            node_overrides: HashMap::new(),
            dragging_pan: None,
            dragging_node: None,
            drag_moved: false,
        }
    }
}

/// Grouped state for the Dump / Restore modal and native CLI runner.
pub(super) struct DumpState {
    pub(super) tools: NativeDumpTools,
    pub(super) tools_loading: bool,
    pub(super) options: DumpOptions,
    pub(super) cli_log: String,
    pub(super) cancel_flag: Option<Arc<AtomicBool>>,
    pub(super) status: Option<Result<String, String>>,
    pub(super) is_dumping: bool,
}

impl Default for DumpState {
    fn default() -> Self {
        Self {
            tools: NativeDumpTools {
                pg_dump: false,
                pg_restore: false,
                mysqldump: false,
                sqlite3: false,
            },
            tools_loading: false,
            options: DumpOptions::default(),
            cli_log: String::new(),
            cancel_flag: None,
            status: None,
            is_dumping: false,
        }
    }
}

/// Grouped state for the multi-format streaming Import Wizard modal.
pub(super) struct ImportWizardState {
    pub(super) path: Option<PathBuf>,
    pub(super) opts: ImportParseOptions,
    pub(super) mappings: Vec<ImportColumnMapping>,
    pub(super) running: bool,
    pub(super) progress: Option<(usize, usize)>,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    pub(super) delimiter_input: Entity<InputState>,
    pub(super) null_input: Entity<InputState>,
    pub(super) data: Option<ParsedImportData>,
    pub(super) table_input: Entity<InputState>,
    pub(super) create_table: bool,
    pub(super) status: Option<Result<String, String>>,
}

/// Grouped state for the Saved SQL Snippets sidebar panel.
pub(super) struct SnippetsState {
    pub(super) items: Vec<SavedSnippet>,
    pub(super) search_input: Entity<InputState>,
    pub(super) title_input: Entity<InputState>,
    pub(super) tags_input: Entity<InputState>,
    pub(super) engine_filter: Option<String>,
    pub(super) show_save_form: bool,
}

/// Grouped state for the 4-tab Visual Table Designer (CREATE / ALTER TABLE).
pub(super) struct DesignerState {
    pub(super) tab: DesignerTab,
    pub(super) edit_col_idx: Option<usize>,
    pub(super) alter_target: Option<TableInfo>,
    pub(super) alter_ops: Vec<AlterTableOp>,
    pub(super) table_name: Entity<InputState>,
    pub(super) col_name: Entity<InputState>,
    pub(super) col_type: Entity<InputState>,
    pub(super) col_default: Entity<InputState>,
    pub(super) col_pk: bool,
    pub(super) col_nullable: bool,
    pub(super) columns: Vec<DesignerColumn>,
    pub(super) fk_col: Entity<InputState>,
    pub(super) fk_target_table: Entity<InputState>,
    pub(super) fk_target_col: Entity<InputState>,
    pub(super) idx_name: Entity<InputState>,
    pub(super) idx_cols: Entity<InputState>,
    pub(super) idx_unique: bool,
    pub(super) con_name: Entity<InputState>,
    pub(super) con_expr: Entity<InputState>,
    pub(super) con_is_unique: bool,
}

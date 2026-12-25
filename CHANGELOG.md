# Changelog

All notable changes to **OpenGrip** are documented in this file.

## [0.21.0] - DataGrip Parity Tracks 1–5: Grid UX, Split Editor, SQL LSP, 2D ER Canvas, Streaming Scale & Driver Reliability

### Added
- **Track 1 — Multi-Result Sets, EXPLAIN ANALYZE & In-App Git Diff** (#14): Multi-result-set tabs (`Result N.M`), opt-in `EXPLAIN ANALYZE` with mutating SQL guard, per-tab connection & schema switcher, ER 1-hop/2-hop neighbor focus, in-app Git diff viewer & branch switching, smart AI schema ranking + Stop + `@table` chips, and Find `In Selection` + inline highlights.
- **Track 2 — Results Grid Power UX & Rich Inspector** (#15): Schema `CheckConstraint` & enum metadata, `build_count_query`, upgraded Data Compare modal, staged `+` rows & `Decimal` sorting, full keyboard grid navigation / NULL / paste / clone / undo-redo / bulk inline edit, right-click cell menu, inline `Lookup FK ▾` tray, rich Inspector (Enum/UUID/BLOB/JSON/XML/hex/image preview), Smart Pager w/ unsaved-edits guard, and theme-aware Date/Time picker.
- **Track 3 — Gutter Run Icons, Resizable Split Editor, Sessions & SQL LSP** (#16): Gutter `▶` statement run icons, active-statement highlighting & quick-fix bar, resizable split editor (`ToggleSplitEditor`), per-console isolated sessions & transactions (`open_session()`, `classify_tx_control()`), and background SQL LSP (dialect lexer, CTEs, `WINDOW`/`QUALIFY`/`MERGE`, UTF-16 offsets, live templates, `ctrl-space`).
- **Track 4 — 4-Tab Designer, 2D ER Canvas, Streaming Scale, Session Restore & Routine Lifecycle** (#17):
  - 4-tab Modify Table Designer (`Columns | Foreign Keys | Indexes | Constraints`) with in-place column rename, table rename, default diff, and SQLite/LibSQL table rebuild DDL.
  - True 2D interactive ER `gpui::canvas()` with cached layout, orthogonal FK routes & crow's-foot markers, free pan, cursor-centered scroll zoom, persisted node drag positions, zoom LOD (`< 0.65`), and minimap overlay.
  - Streaming Copy Table (1,000-row paging, `map_column_type`, surfaced DDL errors), streaming `BufWriter` SQL dumps (FK-sorted, `DumpOptions`, Cancel), non-blocking native dump tool detection, argv-only native CLI runner (`pg_dump`/`mysqldump`/`sqlite3`), and off-thread Import Wizard (options, column mapping + `00x` leading-zero preservation, 10-row preview, 500-row batched tx + Cancel).
  - Full session restore (`TableViewer`, `pinned`, `bound_schema`, `cursor_offset`, `Scratch` tabs, `left_tool_window`, `show_ai_sidebar`), Saved SQL Snippets sidebar + Command Palette indexing, and routine/view/trigger lifecycle (`Execute Routine…`, `Edit Source in Console`, `Refresh Materialized View`, `Enable/Disable Trigger`, `Drop…`, async View `Copy DDL`).
- **Track 5 — Driver Reliability, Structured EXPLAIN Parsers & ModalStack** (#18):
  - Shared 15s `CONNECT_TIMEOUT` across SSH, MySQL, MSSQL, Oracle, ClickHouse, LibSQL, Snowflake, BigQuery, MongoDB, and Redis.
  - Captured Tokio `Handle` for `CancelHandle` in `PostgresDriver`, reusable hyper `HttpClient` on `SnowflakeDriver` and `BigQueryDriver`, and `cancel_handle()` across remaining drivers (MySQL, DuckDB, ClickHouse, Oracle, BigQuery, Snowflake, LibSQL, MongoDB, Redis).
  - Structured `EXPLAIN` parsers for DuckDB (`EXPLAIN (FORMAT JSON)` 2-col + ASCII fallback), MSSQL (`SHOWPLAN_TEXT` tree), Oracle (`DBMS_XPLAN.DISPLAY()` pipe table + `K`/`M`/`G` + `Predicate Information`), and MySQL JSON (`query_cost` kept off `total_time_ms` + recursive subqueries/union/duplicates/buffer).
  - `ModalStack` (`modals.rs`) replacing 25 modal booleans while preserving `PasswordPrompt` over `Connect`, unified `DismissOverlay`, `param_input_subscriptions` leak fix, and grouped workspace state structs (`workspace/state.rs`).

## [0.20.0] - DataGrip Parity Phases 1–6, Scratch Files, URL Autocomplete & Zero-Warning Clippy

### Added
- **Scratch Files & Schema-Scoped SQL Intel** (#11): Auto-detecting Scratch Files (`SQL`, `JSON`, `XML`, `CSV`, `Plain Text`, etc.), bidirectional URL/form autocomplete, save-connection-without-connecting, and schema-scoped SQL intelligence.
- **Unified Viewport-Clamped Popovers & Workbench Polish**: Consolidated transient menus into `ActivePopover` with viewport clamping, 9 new SVG icons, full theme token coverage & persistence, tab pinning/dirty dots/reopen/overflow menus, running-query overlay, Explorer context menus (Database, Schema, Column), connection/folder/view-column Explorer filtering, empty-state CTAs, SSH password/passphrase auth, and balanced MRU Command Palette results.
- **In-Editor Find & Replace, Quick Fixes & CTE Intelligence**: Added regex/literal/whole-word Find & Replace bar (`⌘F`/`⌘⌥F`), clickable statement run strip without the 6-pill cap, `@param` / `${param}` / `%(name)s` binding with live bound SQL preview, CTE dot-completion, contextual Quick Fixes (`⌥↵`), Query History status filter + Insert into Console, and 2,000-entry SQL audit buffer.
- **Results Grid Power Features**: Added local grid search bar, Column Picker bar (`⌘F12`), Single-Record card view, TSV clipboard paste into grid, BLOB image magic-byte detection (`PNG`/`JPEG`/`WebP`/`GIF`/`SVG`), and `IN ()` / `HTML` / `XML` / `ASCII Table` copy formats.
- **Schema Tooling, Safe EXPLAIN & AI Ranking**: Added `ErDiagram::focus_neighbors`, ER pan controls, extended `diff_schemas` (views, materialized views, indexes, sequences, nullability, defaults) with direction swap (`⇄`), safe non-executing Postgres `EXPLAIN (FORMAT JSON)` default with opt-in `build_explain_analyze_sql`, MySQL `EXPLAIN FORMAT=JSON` parser, `DatabaseDriver::supports_atomic_transactions` / `execute_batch_results`, and relevance-ranked AI schema context with FK/view annotations.

### Fixed
- **Correctness, Data Safety & Security**: Fixed sorted-grid edit/delete row mapping via `row_order`, SQL formatter compound operators/dialect quotes/params, manual transaction lockout, `F2` folder rename prefix (`conn-folder:`), live local calendar dates, `SchemaDiff` checkbox exclusions, Materialized View DDL, typed Data Compare equality, connected line charts / horizontal bar SVG, duplicate-column-safe SQL pagination, SSH `known_hosts` TOFU + MITM host-key rejection, and removed the cosmetic-only Vim mode badge.
- **Zero-Warning Clippy Cleanup**: Resolved all workspace clippy warnings (`cargo clippy --workspace --all-targets -- -D warnings` exits 0) and `--no-default-features` warning in `opengrip-drivers`.

## [0.19.0] - Folder Rename, Multi-Select Connections, Command Palette Tabs, Editable Shortcuts & Oracle All-Schemas

### Added
- **Rename Connection Folders**: Right-click any folder in the Database Explorer → **✎ Rename Folder…** (or press `F2`) to rename root or nested folders while automatically migrating subfolders, connections, collapsed state, and selection.
- **Finder-Style Multi-Select Connections**: Use `⌘+Click` / `Ctrl+Click` to toggle and `Shift+Click` to range-select multiple connections, then drag the selection onto any folder/Root or right-click to bulk **Move to Folder** or **Delete N Connections…**.
- **Command Palette (`⌘K`) Tabs & Direct Shortcuts**: Added interactive **`All | Actions | Connections | Objects`** tabs (`Tab` / `Shift+Tab` cycling) with direct customizable shortcuts (`⌘K`, `⇧⌘P`, `⇧⌘O`, `⌘P` on macOS; `Ctrl+K`, `Ctrl+Shift+P`, `Ctrl+Shift+O`, `Ctrl+P` elsewhere).
- **Full Editable Keyboard Shortcuts in Settings**: Added a dedicated **Keymap & Shortcuts** category in Settings with live keystroke recording, search filtering, conflict detection + one-click **Reassign**, per-row & global reset, persistence, and instant live reload for all 57 workspace actions.

### Fixed
- **Oracle All Accessible Schemas**: Updated Oracle schema introspection to load all accessible user schemas (Oracle 12c+ `ORACLE_MAINTAINED = 'N'` and 11g fallback, plus `PACKAGE` routines and cross-schema `DBMS_METADATA.GET_DDL`) instead of only `user_*` tables, and ensured the connected user's own schema (e.g. `SYSTEM`) is never auto-hidden.
- **Delete Connection Dialog Truncation**: Made the Delete Connection confirmation dialog resizable with a scrollable body and fixed footer so long multi-line connection names or bulk lists never clip the **Cancel** / **Delete** buttons.
- **Command Palette Badge Wrapping & Keyboard Scrolling**: Widened category badges so `REFACTOR` stays on a single line and wired `ScrollHandle::scroll_to_item` so `↑`/`↓` navigation scrolls with the selection.

## [0.18.0] - DataGrip-Style Expired & Out-of-Date Password Prompt & Update Checker Fix

### Added
- **DataGrip-Style Expired & Out-of-Date Password Prompt**:
  - Automatically intercepts expired server passwords (Oracle `ORA-28001`, MySQL `1820` / `1862`, SQL Server `18487` / `18488`) and out-of-date saved credentials (PostgreSQL `28P01` / `28000`, Oracle `ORA-01017`, MySQL `1045`, MSSQL `18456`, Redis `WRONGPASS` / `NOAUTH`, MongoDB auth errors, and HTTP `401` across ClickHouse, Snowflake, BigQuery, and LibSQL).
  - Native in-band expired password rotation on **Oracle** (`oracledb::Config::set_new_password`) and **MySQL / MariaDB** sandbox mode (`ALTER USER USER() IDENTIFIED BY ...`), with two-step `OutOfDate` → `Expired` transition, Keychain persistence, and automatic retry of the triggering action.
  - Pure-Rust reset guidance with exact copyable SQL/CLI commands for servers that disconnect expired accounts prior to negotiation (MySQL `1862`, SQL Server `18487` / `18488`).
- **Proactive "Change Password..." Action**: Right-click any connected PostgreSQL, Oracle, MySQL, or SQL Server connection in the Database Explorer to rotate the login password on the server and update Keychain credentials seamlessly.

### Fixed
- **Settings → Check for Updates**: Updated release API queries to `joconh/OpenGrip`, added HTTP status validation & request timeout handling, and added a clickable **Open Download Page ↗** button when a newer version is available.

## [0.17.0] - DataGrip Connection & Auth Types, Multi-Monitor Dialogs, Styled macOS DMG & Docs Site

### Added
- **DataGrip-Style Connection Types & Authentication Modes**:
  - Oracle connection types: `Service Name`, `SID` (TNS connect descriptor), `TNS` (automatic `tnsnames.ora` / `$TNS_ADMIN` resolution), and `URL Only`.
  - General `Default` vs `URL Only` connection mode for PostgreSQL, MySQL, MSSQL, MongoDB, and Redis.
  - Per-engine authentication modes: `User & Password`, `pgpass` (`~/.pgpass` / `$PGPASSFILE` parser), `No Auth`, and `AWS RDS IAM`.
- **Styled macOS `.dmg` Drag-to-Applications Installer**: Retina background artwork (`1x` & `@2x`), custom volume icon, and clean 660×400 Finder layout pointing `OpenGrip.app` to `Applications`.
- **GitHub Pages Website**: Feature showcase, platform downloads, and OS install guide (including macOS `xattr -dr com.apple.quarantine /Applications/OpenGrip.app`) at `https://joconh.github.io/OpenGrip/`.

### Fixed
- **Multi-Monitor Dialog Placement**: Floating dialogs now open centered over the workspace window on its active display rather than always on the primary screen.
- **Scrollable Import / Export Dialogs**: Added vertical scrolling to Import/Export Connections, Dump/Restore, Import Wizard, and the Connection modal so content is never clipped.

## [0.16.1] - PostgreSQL / AWS RDS TLS Compatibility & Custom CA Support

### Fixed
- **AWS RDS & Private-CA TLS Connections**: Aligned `SslMode::Prefer` and `SslMode::Require` with standard `libpq` semantics so TLS connections encrypt without rejecting private CAs (such as AWS RDS's `rds-ca-*` roots) with `UnknownIssuer`.
- **SSH-Tunnel TLS SNI**: Preserved the original remote database hostname for TLS SNI and hostname verification when tunneling PostgreSQL connections over SSH (`127.0.0.1`).

### Added
- **Full `verify-ca` & `verify-full` SSL Modes**: Extended `SslMode` across PostgreSQL, MySQL, and MSSQL with `Verify CA` (`verify-ca`) and `Verify Full` (`verify-full`) modes.
- **Custom CA Certificate Bundle (`.pem`)**: Added optional `ssl_root_cert` support (`?sslrootcert=...` in PostgreSQL URIs and a **CA Certificate (.pem)** picker in the Connection modal when `Verify CA` / `Verify Full` is selected).

## [0.16.0] - Milestone 4 (Cross-Platform GA, Git Panel, Plugin API & Auto-Updater)

### Added
- **In-App Git Panel for SQL Scripts**: View active branch, modified/untracked `.sql` files, refresh status, and stage + commit directly from the Files sidebar.
- **Custom Export Templates & Dialect Plugin API**: Load user JSON plugin manifests from `~/.config/opengrip/plugins/*.json` with one-click sample plugin installation in Settings → *Plugins & Updates*.
- **Opt-In Release Update Checker**: Manual SemVer check against GitHub Releases in Settings with zero background telemetry.
- **Cross-Platform CI & Packaging**: Multi-platform GitHub Actions workflow (`.github/workflows/release.yml`) for macOS Universal (`arm64` + `x86_64`) signed & notarized `.dmg`, Linux `.tar.gz` + `.desktop`, Windows `.zip` + WiX `.wxs`, and Homebrew Cask formula (`packaging/homebrew/opengrip.rb`).

## [0.15.0] - Milestone 3 (Interactive Graph ER, DB-to-DB Copy & Server Monitor)

### Added
- **Layered Sugiyama ER Layout & Orthogonal Routed SVG**: Automatic topological layering and Manhattan polyline FK connectors with one-click *Copy Routed SVG*.
- **Direct Database-to-Database Table Copy**: Right-click any table → *Copy Table to Connection...* to stream schema DDL + rows directly between live connections.
- **Selective Schema Diff Cherry-Pick**: Checkboxes on every Schema Diff item to include/exclude individual changes.
- **Deep CTE Column Extraction & SQL Fold Regions**: Resolves projected columns from `WITH cte AS (SELECT ...)` and detects foldable multi-line SQL blocks.
- **Explain Plan Comparison**: Automatic Before vs. After cost/time delta summary when 2+ Explain plans exist in a console.
- **Blocking Locks & Role Manager**: Upgraded Server Monitor with *Sessions | Locks | Roles & Grants* tabs (PostgreSQL `pg_locks` & `pg_roles`).

## [0.14.0] - Milestone 2 (Enterprise Engines & Cloud Auth)

### Added
- **5 New Pure-Rust Database Drivers** (12 engines total): Microsoft SQL Server (MSSQL TDS 7.4), Snowflake (SQL REST API v2), Google BigQuery (REST API v2), Redis (RESP2/RESP3), and MongoDB (OP_MSG + BSON).
- **Enterprise Auth & SSH Config**: Pure-Rust AWS SigV4 RDS IAM auth token generator, `~/.ssh/config` parser (`Host`, `HostName`, `User`, `Port`, `IdentityFile`, `ProxyJump`), mTLS client certificate config, and server-side cursor streaming helpers.
- **Vector SVG Engine Icons & Dialect Autocomplete**: Brand SVG icons and engine-specific SQL completions for all 5 new engines.

## [0.13.0] - Milestone 1 (Everyday Navigation & Data Power)

### Added
- **Foreign Key Cell Navigation (`⌘↓`) & Reverse FK Lookup**: Jump from FK cells to parent rows or show referencing child rows directly from the Cell Inspector / Results Grid.
- **Full `ALTER TABLE` Visual Designer**: Right-click any table → *Modify Table (ALTER)...* to add, drop, or modify columns with dialect-accurate `ALTER TABLE` DDL preview.
- **Go to Definition (`F12`) & Find Usages**: Jump from any SQL identifier to its DDL or search usages across all open consoles and saved scripts.
- **Structured Cell Viewers**: Raw, Pretty/Minify JSON, Pretty XML, and 16-byte Hex/ASCII dump tabs in the Cell Inspector.
- **Pure-Rust Native Excel (`.xlsx`) Export & Import**: Self-contained OOXML `.xlsx` writer and RFC 1951 Deflate/Store reader integrated into Export Data and the Import Wizard.
- **Wire-Level SQL Audit Log**: Chronological `SQL Log` tab in the bottom drawer recording queries, DDL, commits, and FK jumps with timing and one-click copy.

## [0.12.0] - Milestone P3 (Beyond DataGrip)

### Added
- **Instant GPU Charts on Query Results**: Toggle `📊 Chart` in the Results toolbar to visualize numeric result columns as Bar, Horizontal Bar, Line, or Scatter charts with column switching and one-click `.svg` export.
- **Live Server Session & Lock Monitor**: Inspect active backend sessions across PostgreSQL (`pg_stat_activity`), MySQL (`SHOW FULL PROCESSLIST`), Oracle (`V$SESSION`), and ClickHouse (`system.processes`) with live refresh and one-click session termination (`Kill`).
- **Custom External Themes**: Load custom JSON color themes from `~/Library/Application Support/OpenGrip/themes/`, export the active theme as starter JSON, and reload in Settings (`⌘,`).
- **Custom Data Extractor Templates**: Define custom Header / Row / Footer export templates (`{{col_name}}`, `{{0}}`, `{{_row}}`) inside the Export/Download modal with live preview, clipboard copy, and file save.
- **Vim Mode Toggle**: Persistable Vim mode toggle in Settings with interactive `-- VIM INSERT --` / `-- VIM NORMAL --` status indicator.
- **Opt-In Local / BYO-Key AI SQL Assistant**: Strictly disabled by default with zero telemetry; sends schema-only metadata (never table rows) to local Ollama or OpenAI-compatible endpoints and inserts generated SQL into a console tab.
- **Footprint Benchmark Script**: Added `scripts/bench-startup.sh` for reproducible binary size & RSS measurements.

## [0.11.0] - Milestone P2 (Engines, Designers & Dump/Restore)

### Added
- **Pure-Rust LibSQL / Turso Driver**: Hrana v2 HTTP/HTTPS pipeline driver with Bearer token support, Keychain secret storage, schema introspection, and vector SVG badge.
- **Visual Table Designer**: Interactive `CREATE TABLE` builder (columns, types, PK, NOT NULL, defaults) with live DDL preview and one-click execution.
- **Database Dump & SQL Restore**: Pure-Rust multi-table schema + data `.sql` dump exporter, transactional `.sql` restore, and native CLI dump tool detection (`pg_dump`, `pg_restore`, `mysqldump`, `sqlite3`).
- **Multi-Format Data Import Wizard**: Import `.csv`, `.tsv`, `.json`, and `.jsonl` files with inferred `CREATE TABLE` DDL and atomic transactional bulk inserts.
- **Production Destructive Confirmation Guard**: Requires typing the exact connection name before running destructive statements on `PROD`-tagged connections.
- **Interactive ER Diagram Pan & Zoom**: Zoom (`50%–160%`) and pan/reset controls on the ER Diagram canvas.

## [0.10.0] - Milestone P1 (SQL Intelligence & Workbench Ergonomics)

### Added
- **Transpose Grid Mode (`⇄`) & Column Freeze/Hide**: Pivot wide tables, freeze columns (Right-click header), hide columns (Shift+Right-click header), and restore hidden columns.
- **Flexible Workbench Layouts**: Dock results Bottom (`⬓`) or Right (`◫`), toggle sidebar (`⌘B`), and open side-by-side Split SQL Editors.
- **Clickable Statement Run Pills**: Run individual statements (`▶1`, `▶2`, ...) directly in multi-statement consoles.
- **AST SQL Refactorings**: Expand `SELECT *` to schema columns, Qualify column names with aliases, and Extract subqueries into CTEs (`WITH ...`).
- **Selective Schema Visibility**: Checkboxes inside the top-bar Schemas dropdown to filter visible schemas.
- **Row-Level Data Compare**: Compare two result sets row-by-row and generate transactional `INSERT`/`UPDATE`/`DELETE` sync SQL.
- **Find in Database (`⌘⇧F`) & Keymap Presets**: Instant fuzzy search across all schemas/tables/columns/routines, plus `macOS Native` / `DataGrip` keymap presets in Settings.

## [0.9.0] - Milestone P0 (Daily-Driver Parity)

### Added
- **Direct Inline Grid Cell Editing**: Press `Enter` in the Results grid to stage cell edits inline (with `Set NULL` and `Esc`).
- **Crisp Vector Object Icons & Live Schema Filter**: Distinct SVG icons for Tables, Views, Columns, Keys, Indexes, Triggers, Routines, and Sequences, plus instant sidebar filtering.
- **Selection Aggregate Status Bar**: Automatic `Count`, `Non-null`, `Distinct`, `Sum`, `Avg`, `Min`, and `Max` for multi-cell selections.
- **Font Size & Row Density Controls**: Persisted SQL editor font size, grid font size, and Compact/Comfortable density in Settings.
- **Query Parameters (`:name`, `$1`, `?`)**: Interactive parameter binding modal remembering recent values.
- **Full Object DDL Viewer & SQL Live Templates**: Inspect DDL for Views, Indexes, Triggers, Routines, and Sequences; snippet expansion (`sel`, `selc`, `selw`, `ins`, `upd`, `del`, `cte`, `crt`, `idx`).
- **DataGrip Username Import Fix & Delete Connection Confirmation Modal**: Merges usernames from sibling `dataSources.local.xml` and prompts for confirmation before deleting connections.

## [0.8.0] - 2026-12-05

### Added
- **5 Built-In Theme Presets**: `OpenGrip Dark`, `Darcula`, `Tokyo Night`, `Catppuccin Mocha`, and `OpenGrip Light` — switchable from the toolbar or `⌘K` Command Palette and persisted in the local workspace store.
- **CLI File Opening**: launch `opengrip path/to/file.sql data.parquet app.sqlite` (or double-click associated files via macOS Finder) to open databases, analytics files, and SQL scripts directly on startup.
- **macOS `.app` Bundle & `.dmg` Packager**: `packaging/macos/Info.plist` (with `.sql`, `.sqlite`, `.sqlite3`, `.db`, `.duckdb`, `.parquet`, `.csv` file associations), vector `icon.svg`, and `scripts/bundle-macos.sh` with `.icns` generation, optional `codesign`, `.dmg` creation, and `.sha256` checksums.
- **Homebrew Cask Formula**: `packaging/homebrew/opengrip.rb` for Apple Silicon (`arm64`) and Intel (`x86_64`) installs.
- **GitHub Actions CI & Release Workflows**: automated formatting, workspace tests, release builds, and tagged `.dmg` publishing in `.github/workflows/ci.yml` and `.github/workflows/release.yml`.
- **Open-Source Community Docs**: MIT `LICENSE`, `CONTRIBUTING.md`, and `CHANGELOG.md`.

## [0.7.0] - Phase 6

### Added
- Visual `EXPLAIN ANALYZE` Profiler (`⌘E`) with indented plan tree, proportional GPU flamebars, row-estimate drift, and scan warnings.
- Interactive ER Diagram viewer with auto-layout table cards, FK relationship list, Copy Mermaid `erDiagram`, and vector SVG export.
- DDL Inspector (`CREATE TABLE` reconstruction) and `ALTER TABLE ADD COLUMN` builder.
- Cross-connection Schema Diff & transactional Migration Generator.

## [0.6.0] - Phase 5

### Added
- Modular drivers for **MySQL / MariaDB** (`mysql_async` + TLS + SSH), **DuckDB** (`duckdb` bundled + drag-and-drop `.parquet`/`.csv`/`.tsv`/`.json`/`.jsonl`), and **ClickHouse** (pure-Rust HTTP/HTTPS `JSONCompact`).

## [0.5.0] - Phase 4

### Added
- Foreign-key introspection for SQLite and PostgreSQL.
- Schema-aware SQL autocomplete (table aliases, CTEs, FK `JOIN ... ON`), Markdown hover tooltips, live inline diagnostics, `⌘⌥L` SQL Formatter, and Foreign-Key Jump Navigation.

## [0.4.0] - Phase 3

### Added
- Safe inline table editing (`ChangeSet`), `+ Row` insert modal, and `⌘S` SQL Diff Preview modal with atomic transaction execution.
- Cell Inspector side drawer (Tree-sitter JSON formatting, hex dump, multi-format row copy).
- Server-side `WHERE` / `ORDER BY` / pagination bar on Table Viewer tabs.
- File Export (`.csv`, `.jsonl`, `.sql`, `.md`) and RFC-4180 `.csv` Import.

## [0.3.0] - Phase 2

### Added
- Multi-tab SQL consoles (`⌘T` / `⌘W`), smart statement/selection/full-script execution with multi-result tabs, `⌘K` fuzzy Command Palette, Git-friendly `.sql` scripts folder, and one-click `↻ Reconnect`.

## [0.2.0] - Phase 1

### Added
- Local SQLite workspace store (`opengrip-storage`) and macOS Keychain secret storage (`security-framework`).
- PostgreSQL TLS (`rustls`), built-in SSH tunneling (`russh`), searchable query history, and native macOS file picker & drag-and-drop.

## [0.1.0] - Phase 0

### Added
- Initial 100% Rust GPUI workspace (`opengrip-core`, `opengrip-drivers`, `opengrip-sql`, `opengrip-app`), SQLite + PostgreSQL drivers, built-in Demo SQLite DB, Tree-sitter SQL highlighting, destructive query warnings, and virtualized `DataTable`.

# OpenGrip Roadmap — DataGrip Parity & Beyond

> **Goal:** Build a fast, open-source, 100% Rust alternative to JetBrains DataGrip—matching its deep SQL intelligence, schema tooling, and safe production workflows while starting in <100 ms and staying under ~50 MB idle RAM on native Metal/GPUI.

---

## 1. Where OpenGrip Already Stands (`v0.8`)

OpenGrip `v0.8` is already a daily-driver SQL IDE for macOS with:
- **6 native Rust drivers**: PostgreSQL (TLS + SSH), MySQL/MariaDB (TLS + SSH), Oracle Database (pure-Rust `oracledb`, zero Instant Client), SQLite, DuckDB (with instant drag-and-drop `.parquet`/`.csv`/`.json` analytics), and ClickHouse.
- **DataGrip-style connection management**: Structured `Host` / `Port` / `Database (Service)` / `User` / `Password` fields live-synced two-way with `URL`, `Test Connection`, macOS Keychain secrets, vector SVG engine logos, right-click `Connect` / `Reconnect` / `Disconnect` / `Edit` / `Delete`, redacted JSON export/import (file & clipboard), and **JetBrains DataGrip `dataSources.xml` + SQL consoles importer**.
- **Per-connection workspaces**: Persisted SQL consoles, per-connection results, per-connection searchable query history, manual vs. auto transaction mode (`Commit` / `Rollback`), and top-bar active **Schemas** dropdown (`SET search_path` / `USE` / `ALTER SESSION` + autocomplete & explorer focus).
- **Schema Explorer & Visual Tools**: Grouped DataGrip object tree (`Tables`, `Views`, `Routines`, `Sequences`; under tables: `Columns`, `Keys`, `Indexes`, `Triggers`), double-click table to query, `EXPLAIN ANALYZE` flamebars, ER Diagram viewer (Mermaid + SVG export), DDL Inspector, and Schema Diff migration generator.
- **SQL Intelligence**: Tree-sitter highlighting, context-aware autocomplete (aliases, CTEs, FK `JOIN ON` suggestions, and **`INSERT` full-fields snippets**), hover tooltips, live diagnostics, destructive SQL warnings, and SQL formatter (`⌘⌥L`).
- **Results Workbench**: Row numbers (`#`), DataGrip-style pagination (`◀ 1–500+ ▶`, configurable open page size defaulting to `500`), unified pinned Result & Explain tabs (`📌`), live History **Running / Stop** workflow with auto-focus on Results when finished, Cell Inspector (`Enter` stage / `Shift+Enter` newline), inline staged edits with atomic transactional SQL Diff Preview (`↑ Apply`), multi-row/column selection (`⌘C` / `⌘A`), 9 Copy Format extractors (`CSV`, `TSV`, `JSON`, `JSONL`, `SQL INSERT`, `WHERE`, `UPDATE`, `Markdown`, `Plain`), and a DataGrip-style Download/Export dialog with live preview.

### Where OpenGrip Already Beats DataGrip
| Dimension | JetBrains DataGrip | OpenGrip (`v0.8`) |
|---|---|---|
| **Runtime & Memory** | JVM (~1.0–3.0 GB RAM idle/active) | 100% Native Rust + Metal GPUI (~40–80 MB RAM) |
| **Cold Startup** | ~3–8 seconds + indexing pauses | <150 ms instant launch |
| **Oracle Setup** | Requires downloading JDBC JAR drivers | Pure-Rust driver built in (zero Instant Client / JARs) |
| **Local File Analytics** | Requires CSV import wizard into a DB | Drag-and-drop `.parquet` / `.csv` / `.json` directly onto window via embedded DuckDB |
| **Licensing & Cost** | Commercial subscription | Open-source MIT, zero telemetry |

---

## 2. Main Differences: DataGrip vs. OpenGrip

### A. Visual & UX Differences

| Area | DataGrip | OpenGrip (`v0.8`) | Gap Severity |
|---|---|---|---|
| **Inline Grid Cell Editing** | Press `Enter` or start typing directly inside any table cell; dropdowns for booleans/enums and inline date pickers | Requires double-click or `✎ Edit` to edit inside the right-hand Cell Inspector drawer | **High (P0)** |
| **Database Tree Iconography & Search** | Distinct crisp vector icons for every object type (schema, table, view, PK, FK, index, trigger, routine, sequence), inline type-to-filter search box, and `2 of 14` schema visibility selector | Custom SVG logos on connections; text badges (`PK`, `FK`, `IX`, `TRG`, `FN`, `SEQ`) in schema tree; no live filter input in sidebar yet | **High (P0)** |
| **Results Grid Power Visuals** | Selection aggregate bar (`COUNT`, `SUM`, `AVG`, `MIN`, `MAX`), **Transpose View** (rows ↔ columns for wide tables), column-header quick filter, freeze/pin columns, and side-by-side split results | Virtualized grid with `#` row numbers, sorting, multi-cell selection, and Inspector drawer — no aggregate bar, transpose mode, or column freeze yet | **High (P0–P1)** |
| **Editor Gutter & Chrome** | Clickable green `▶` run icons in the editor gutter per statement, collapsible SQL blocks/regions, sticky scroll, and inline parameter hints | Line numbers, syntax highlighting, and squiggly diagnostics — no clickable gutter run icons or code folding yet | **Medium (P1)** |
| **Window & Pane Docking** | Fully dockable/collapsible tool windows (left/right/bottom), split editor tabs (vertical/horizontal), move results panel to right side for ultrawide monitors | Fixed 3-pane resizable layout (Left Sidebar, Top Editor, Bottom Results) — cannot dock Results on the right or split two editors side-by-side | **Medium (P1)** |
| **ER Diagram Canvas** | Pan/zoom/drag interactive graph canvas with orthogonal FK routing, zoom minimap, export to PNG/SVG/UML, and inline table editing | Clean scrollable card layout with FK list, Mermaid copy, and static SVG export — no interactive pan/zoom/drag graph layout yet | **Medium (P2)** |
| **Visual Table / Object Designer** | Full GUI dialog to create/modify tables, columns, PKs, FKs, indexes, and constraints with live DDL preview | Read-only DDL Inspector + quick single-column `ADD COLUMN` helper | **Medium (P2)** |
| **Keymap & Density Settings** | Searchable custom keybindings editor, configurable editor/grid font family & size, row height density | Fixed keyboard shortcuts and font sizes; Settings currently covers Theme, Scripts Folder, and Page Size | **Medium (P1)** |

### B. Feature Differences

| Area | DataGrip | OpenGrip (`v0.8`) | Gap Severity |
|---|---|---|---|
| **Query Parameters (`:id`, `$1`, `?`)** | Automatically detects parameters in SQL and prompts for values before running (remembering recent values) | Not yet implemented — parameters must be hand-replaced in SQL | **High (P0)** |
| **Results Filtering on Any `SELECT`** | Local/server `WHERE` & `ORDER BY` filter bar available on every editable query result tab | Filter bar currently only appears on `TableViewer` tabs (`▶`), not on arbitrary Console `SELECT` result tabs | **High (P0)** |
| **Object DDL & Source Viewing** | View & edit DDL/source for Views, Functions, Procedures, Triggers, Indexes, and Sequences | DDL Inspector currently supports Tables only | **High (P0)** |
| **SQL Live Templates / Snippets** | Expandable templates (`sel`, `ins`, `upd`, `cte`, `crt`, custom user snippets) with tab-stop placeholders | Keyword/table/column/`INSERT` autocomplete, but no custom Live Templates or multi-tab-stop snippets | **High (P0)** |
| **SQL Refactoring & Quick-Fixes** | Rename table/alias/column safely across query, **Expand `SELECT *`** to column list, Qualify/Unqualify columns, Extract CTE, Convert subquery ↔ JOIN, `Alt+Enter` quick-fixes | SQL formatter (`⌘⌥L`) and diagnostics, no automated AST refactorings or quick-fixes yet | **High (P1)** |
| **Data Compare (Row-Level Diff)** | Compare two tables or two query results side-by-side, highlight cell-level diffs, and generate sync `INSERT`/`UPDATE`/`DELETE` script | Has Schema Diff (structure/DDL), no row-level Data Compare yet | **Medium (P1)** |
| **Full-Database Text Search** | Search for any string/value across all tables & columns or search inside all views/functions/triggers DDL | Command Palette searches object names & history, not table contents or routine source code | **Medium (P1)** |
| **Selective Schema Introspection** | Pick which databases/schemas to introspect (`2 of 40`) to keep huge Postgres/MySQL/Oracle servers fast | Introspects all non-system schemas automatically | **High (P1)** |
| **Database Engines & Auth** | 30+ engines (SQL Server, MongoDB, Redis, Snowflake, BigQuery, Redshift, Cassandra, etc.) + Kerberos, AWS IAM, Azure AD, mTLS client certs | 6 engines (Postgres, MySQL, Oracle, SQLite, DuckDB, ClickHouse) + TLS + SSH Tunnel | **Medium (P2)** |
| **Dump / Restore & Import Wizard** | `pg_dump`/`pg_restore`, `mysqldump`, full schema+data SQL dump, Excel (`.xlsx`) / JSON / CSV import wizard with column mapping & type inference | RFC-4180 CSV import into existing table + single-result exports; no DB dump/restore or `.xlsx`/column-mapping import wizard yet | **Medium (P2)** |
| **Session & Server Monitor** | Live Sessions / Locks / Running Queries monitor (`pg_stat_activity`, `SHOW PROCESSLIST`, `V$SESSION`) with kill-session | Per-tab query Stop in History, no server-wide session/lock monitor | **Low (P3)** |
| **Charts / Quick Visualization** | Built-in charting directly over query results (Bar, Line, Area, Pie, Scatter) | Tabular grid only | **Low (P3)** |
| **Cross-Platform & Notarization** | macOS, Windows, Linux (signed/notarized) | macOS only (`v0.8`), unsigned/local `.dmg` packaging | **Medium (P2)** |

---

## 3. Prioritized Roadmap (`P0` → `P3`)

Balanced across **Visual & UX polish** and **SQL / Database Power Features**.

---

### P0 — Daily-Driver Parity (`v0.9.0`, Completed)
Close the highest-friction gaps noticed in everyday DataGrip use.

**Visual & UX**
- [x] **Direct Inline Grid Cell Editing**: Press `Enter` or type directly in a selected Results cell to edit in place (with inline `NULL` toggle and boolean checkbox/dropdown), keeping Cell Inspector for multi-line text/JSON/BLOBs.
- [x] **Sidebar Vector Iconography & Live Filter Box**: Crisp SVG icons for schemas, tables, views, columns, `PK`, `FK`, indexes, triggers, routines, and sequences + a live filter input at the top of the Schema Explorer to narrow objects as you type.
- [x] **Selection Aggregate Status Bar**: When 2+ cells are selected in Results, display live `Count`, `Distinct`, `Sum`, `Avg`, `Min`, and `Max` in the Results footer (just like DataGrip).
- [x] **Font & Density Settings**: Configurable SQL editor font size, grid font size, and compact/comfortable row height in Settings (`⌘,`).

**SQL & Database Features**
- [x] **Query Parameters Dialog (`:name`, `$1`, `?`)**: Detect unbound parameters in SQL before execution, prompt with a clean modal (remembering previous values per query), and bind/substitute safely.
- [x] **Filter & Sort Bar on Console `SELECT` Results**: Allow quick `WHERE` / `ORDER BY` filtering directly on editable Console query result tabs (not only `TableViewer` tabs).
- [x] **Full Object DDL Viewer**: Inspect DDL / source code for **Views**, **Indexes**, **Triggers**, **Functions / Procedures**, and **Sequences** on click or right-click in the Schema Explorer (with `Copy DDL` and `Open in Console`).
- [x] **SQL Live Templates**: Built-in expandable SQL snippets (`sel`, `selc`, `ins`, `upd`, `del`, `cte`, `crt`) integrated into autocomplete.

---

### P1 — Deep SQL Intelligence & Workbench Power (`v0.10.0`, Completed)
Match DataGrip's signature SQL refactoring and multi-pane productivity.

**Visual & UX**
- [x] **Transpose Grid Mode (`Row ↔ Column`)**: One-click toggle in Results toolbar to view wide tables vertically (ideal for inspecting single rows with 40+ columns).
- [x] **Flexible Pane Layouts**: Toggle Results pane **Bottom ↔ Right** (for ultrawide screens), collapsible left sidebar (`⌘B`), and **Split Editor** (two SQL consoles side by side).
- [x] **Clickable Editor Gutter Run Icons**: Render subtle `▶` icons next to each top-level SQL statement in the editor gutter to run any statement with one click.
- [x] **Column Freeze & Quick Column Header Filter**: Right-click any column header to `Freeze Left`, `Hide Column`, `Copy Column Values`, or filter by distinct values.

**SQL & Database Features**
- [x] **AST SQL Refactorings & `⌥↵` Quick-Fixes**:
  - **Expand `SELECT *`** into explicit qualified/unqualified column list
  - **Safe Rename** of table aliases and CTE names across the query
  - **Qualify / Unqualify** column references automatically
  - **Extract Subquery → CTE (`WITH ...`)**
- [x] **Selective Schema Visibility Picker**: DataGrip-style schema checklist popover (`3 of 28 schemas`) persisted per connection so enterprise Postgres/MySQL/Oracle databases only introspect chosen schemas.
- [x] **Data Compare (Row-Level Diff)**: Compare two tables or two pinned result tabs side-by-side, highlight inserted/deleted/modified cells, and generate a transactional sync script (`INSERT` / `UPDATE` / `DELETE`).
- [x] **Find Text in Database & Routine Search**: Search across all views, functions, procedures, and triggers source code—and optionally search text values across selected tables.
- [x] **Customizable Keymaps**: View and rebind core shortcuts in Settings (including a DataGrip Keymap preset vs. macOS Native preset).

---

### P2 — Enterprise Engines, Visual Designers & Dump/Restore (`v0.11.0`, Completed)
Make OpenGrip ready for heterogeneous enterprise stacks and cross-platform teams.

**Visual & UX**
- [x] **Interactive Pan/Zoom ER Diagram Canvas**: Zoom (`50%–160%`), pan/reset controls, interactive table cards, FK relationships, and Mermaid/SVG export.
- [x] **Visual Table Designer (`CREATE` / `ALTER TABLE`)**: Full interactive modal (Table name, Columns, `PK`, `NOT NULL`, Defaults) with live generated DDL preview and direct execution.
- [x] **Import Mapping Wizard**: Multi-format dialog for importing `.csv`, `.tsv`, `.json`, and `.jsonl` files with inferred `CREATE TABLE` DDL and atomic transactional bulk insert.

**SQL & Database Features**
- [x] **LibSQL / Turso Pure-Rust Driver**: Native Hrana v2 HTTP/HTTPS pipeline driver with Bearer auth token support, SQLite-compatible schema introspection, SVG logo, and Keychain storage.
- [x] **Database Dump & Restore**: Pure-Rust multi-table schema + data SQL dump exporter, `.sql` transactional restore, and CLI tool detection (`pg_dump`, `pg_restore`, `mysqldump`, `sqlite3`).
- [x] **Production Destructive Confirmation Guard**: Requires typing the exact production connection name before executing `DROP`, `TRUNCATE`, or unguarded `DELETE`/`UPDATE` on `PROD`-tagged connections.
- [ ] **Signed & Notarized Releases / Cross-Platform (Linux & Windows)** *(CI/Apple Developer ID certificate dependent)*

---

### P3 — Beyond DataGrip (`v0.12.0` — Completed)
Features where a native Rust + Metal IDE leapfrogs traditional JVM tools.

**Visual & UX**
- [x] **Instant GPU Charts on Query Results**: Native Bar, Horizontal Bar, Line, and Scatter charts rendered directly over numeric result sets with column selector and standalone vector `.svg` export.
- [x] **Vim Mode Indicator & Toggle**: Optional Vim modal mode persisted in Settings (`⌘,`) with clickable `-- VIM INSERT --` / `-- VIM NORMAL --` status bar indicator.
- [x] **Custom External Themes**: Load user-defined JSON theme files from `~/Library/Application Support/OpenGrip/themes/`, export active preset as starter JSON, and hot-reload from Settings.

**SQL & Database Features**
- [x] **Live Server Session & Lock Monitor**: Inspect active sessions & running queries (`pg_stat_activity`, `SHOW FULL PROCESSLIST`, `V$SESSION`, `system.processes`) with one-click session termination (`Kill`).
- [x] **Custom Data Extractor Templates**: User-defined Header / Row / Footer export templates (`{{col_name}}`, `{{0}}`, `{{_row}}`) integrated into the Export/Download modal with live preview, copy, and file save.
- [x] **Opt-In Local / BYO-Key AI SQL Assistant**: Strictly disabled by default (zero telemetry), sends schema-only metadata (never table rows) to Local Ollama or OpenAI-compatible endpoints with one-click `Insert into Console`.
- [x] **Startup & Footprint Benchmark Script**: Reproducible `scripts/bench-startup.sh` measuring native binary size and resident memory (RSS).

---

## 4. Completed Milestones (`v0.1` – `v0.8`)

- [x] **Phase 0 (`v0.1`) — Foundation**: Cargo workspace, `DatabaseDriver` trait, SQLite + Demo DB, async Postgres, `sqlparser` safety checks, GPUI 3-pane UI, Tree-sitter SQL highlighting.
- [x] **Phase 1 (`v0.2`) — Persistence, Security & Cloud**: Local SQLite workspace store, macOS Keychain secrets, Postgres TLS (`rustls`), built-in SSH tunneling (`russh`), file picker & drag-and-drop.
- [x] **Phase 2 (`v0.3`) — Multi-Tab IDE**: Multi-tab consoles, run statement under cursor (`⌘↵`) / selection / full script (`⌘⇧↵`), `⌘K` Command Palette, saved `.sql` scripts, cancel & reconnect.
- [x] **Phase 3 (`v0.4`) — Data Grid & I/O**: `ChangeSet` staged edits + atomic transactional SQL Diff Preview, Cell Inspector (JSON/text/hex), Table Viewer filter/pagination, CSV/JSONL/SQL/MD export & CSV import.
- [x] **Phase 4 (`v0.5`) — Schema-Aware SQL Intelligence**: Background schema/FK cache, context-aware LSP autocomplete (aliases, CTEs, FK `JOIN ON`), inline diagnostics, hover tooltips, SQL formatter (`⌘⌥L`), FK jump navigation.
- [x] **Phase 5 (`v0.6`) — Multi-Database Engines**: MySQL/MariaDB, bundled DuckDB (drag-and-drop Parquet/CSV/JSON), ClickHouse HTTP/HTTPS.
- [x] **Phase 6 (`v0.7`) — Visual Tools & Schema Management**: Visual `EXPLAIN ANALYZE` flamebars (`⌘E`), ER Diagram viewer (Mermaid + SVG), DDL Inspector, Schema Diff & migration script generator.
- [x] **Phase 7 (`v0.8`) — Packaging, Themes & DataGrip Ergonomics**:
  - [x] macOS `.app` / `.dmg` bundler, Homebrew Cask, CI & Release workflows, 5 persisted themes, Settings modal (`⌘,`)
  - [x] Pure-Rust **Oracle Database** driver (`oracledb`), vector SVG database logos, double-click table to query
  - [x] Structured DataGrip connection dialog (`Host`/`Port`/`Database`/`User`/`Password` live-synced with `URL`) + `Test Connection` + right-click connection actions
  - [x] Manual/Auto transaction toggle + conditional `Commit`/`Rollback`, per-connection persisted consoles/results/history
  - [x] Unified pinned Result & Explain tabs (`📌`), `#` row numbers, DataGrip `◀ 1–500+ ▶` pagination (open 500-row default in Settings), live History Running/Stop + auto-focus Results
  - [x] Multi-row/column selection (`⌘C`/`⌘A`), 9 Copy Format extractors, DataGrip-style Download dialog with live preview
  - [x] Full DataGrip Schema Objects tree (`Tables`, `Views`, `Routines`, `Sequences`, `Columns`, `Keys`, `Indexes`, `Triggers`), top-bar active Schemas dropdown, `INSERT` full-fields autocomplete, DataGrip `dataSources.xml` + consoles importer, and redacted JSON connection export/import

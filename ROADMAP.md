# OpenGrip Roadmap

> **Goal:** Build a fast, open-source, 100% Rust alternative to DataGrip—matching its deep SQL intelligence, schema tooling, and safe production workflows while starting in <100 ms and staying under ~50 MB idle RAM on Metal/GPUI.

---

## Architecture Principles

1. **Engine-agnostic core (`opengrip-core`)**: Every database speaks a unified async `DatabaseDriver` trait, dynamic `CellValue`, and `CancelHandle`.
2. **Never freeze the UI**: All network/disk/query I/O runs on a dedicated Tokio runtime; the GPUI render loop stays at 120fps with virtualized grids.
3. **Production-safe by default**: Read-only toggles, Prod/Staging visual cues, destructive SQL warnings, and transaction SQL diff previews before committing edits.
4. **Local-first & Git-friendly**: Saved queries are plain `.sql` files; secrets live in OS Keychain, never plaintext JSON.

---

## Phase 0 — Foundation (`v0.1`, Completed)

- [x] Cargo workspace (`opengrip-core`, `opengrip-drivers`, `opengrip-sql`, `opengrip-app`)
- [x] Unified `DatabaseDriver` trait, dynamic `CellValue`, and query cancellation handles
- [x] Native **SQLite** (`rusqlite`) + built-in seeded Demo DB on launch
- [x] Native async **PostgreSQL** (`tokio-postgres`) with raw fallback decoder for exotic column types
- [x] `sqlparser` destructive query detection (`DELETE`/`UPDATE` without `WHERE`, `DROP`, `TRUNCATE`)
- [x] Native macOS GPUI desktop UI (`gpui-kit`) with resizable 3-pane layout, Schema Explorer, and virtualized sortable `DataTable`
- [x] Tree-sitter SQL syntax highlighting (`tree-sitter-sequel`) and SQL bracket/quote auto-closing
- [x] Clipboard export (CSV / JSON) and Dark/Light themes

---

## Phase 1 — Persistence, Security & Cloud Connectivity (`v0.2`, Completed)

Make OpenGrip usable for real remote databases every day.

- [x] **Local workspace store** (`opengrip-storage` backed by SQLite in `~/Library/Application Support/OpenGrip/`):
  - Persist saved connections, folders/groups, color tags (`LOCAL` / `DEV` / `STAGING` / `PROD`), and secret redaction on disk
  - Persistent query execution history (searchable by SQL text and connection name)
- [x] **macOS Keychain integration** (`security-framework`) for DB passwords and SSH key passphrases
- [x] **TLS / SSL for PostgreSQL** (`tokio-postgres-rustls` + `rustls-native-certs`) for Supabase, Neon, RDS, and Cloud SQL (`disable` / `prefer` / `require`)
- [x] **Built-in SSH tunneling** (`russh`) supporting key files, passwords, and `ssh-agent`
- [x] Native macOS file picker (GPUI `prompt_for_paths`) and drag-and-drop `.sqlite`/`.db`/`.sql` files onto the window

---

## Phase 2 — Multi-Tab IDE & Keyboard-First UX (`v0.3`, Completed)

Bring the workspace ergonomics up to IDE standards.

- [x] **Multi-tab workspace**: multiple SQL console tabs + table-viewer tabs, each showing its bound connection and environment color indicator (`⌘T` new tab, `⌘W` close tab)
- [x] **Smart query execution**:
  - Run statement under cursor (`⌘↵`) using `opengrip-sql::statement_at_offset`
  - Run selected text when a selection exists
  - Run full script (`⌘⇧↵`) with multi-result tabs (`Result 1`, `Result 2`, ...) and comment/`$$` dollar-quote splitting
- [x] **Command Palette (`⌘K`)** with fuzzy scoring to jump to any table, view, connection, saved `.sql` script, or IDE command (`↑`/`↓`, `↵`, `Esc`)
- [x] **Saved SQL scripts** backed by a real folder of `.sql` files (Git-friendly, configurable via native folder picker, `⌘S` save)
- [x] **Cancel & reconnect UX**: per-tab cancellation (`⌘.`), error-banner reconnect, and one-click `↻ Reconnect` to reset TLS/SSH tunnels

---

## Phase 3 — Data Grid Editing, Filtering & Streaming I/O (`v0.4`, Completed)

Turn the results grid into a full data workbench.

- [x] **Safe inline editing (`ChangeSet`)**:
  - Double-click cells to inspect & stage edits, insert new rows (`+ Row` JSON modal), or mark rows for deletion
  - Visual dirty-cell indicators (`●` amber) & deleted-row highlights (red strikethrough) + per-cell revert
  - **`⌘S` SQL Diff Preview modal** generating grouped `UPDATE` / `INSERT` / `DELETE` statements executed atomically inside a single transaction (automatic rollback on error)
- [x] **Cell Inspector side drawer**: formatted JSON/JSONB viewer & editor (with Tree-sitter JSON highlighting), multi-line text viewer, hex dump preview for `BYTEA`/`BLOB`, and one-click Copy Cell / Row JSON / Row SQL `INSERT` / Row Markdown
- [x] **Table Data Filter & Pagination**:
  - Live `WHERE` filter and server-side `ORDER BY` bar on Table Viewer tabs
  - Configurable page size (`50` / `200` / `500` / `1000`) + `◀` / `▶` pagination pushed down to SQL `LIMIT`/`OFFSET`
- [x] **File Import / Export**:
  - Export query or table results to `.csv`, `.jsonl`, `.sql` (`INSERT` statements), or `.md` (Markdown) via native macOS Save dialog
  - RFC-4180 CSV import into any writable table inside a single atomic transaction

---

## Phase 4 — Schema-Aware SQL Intelligence (`v0.5`, Completed)

The signature DataGrip experience—fast, local, zero-JVM SQL intelligence.

- [x] **Background schema cache & FK symbol index** per connection (tables, views, columns, primary keys, and foreign keys via SQLite `PRAGMA foreign_key_list` & Postgres `pg_constraint`)
- [x] **Context-aware SQL autocomplete** wired natively into GPUI's `CompletionProvider`:
  - Resolves table aliases (`p.|`), schema prefixes (`public.|`), CTEs (`WITH ... AS`), and multi-table scopes even while mid-typing
  - Suggests `JOIN ... ON p.org_id = o.id` automatically from foreign keys
  - SQL keywords, aggregate/scalar functions, and column metadata (`PK`, `NOT NULL`, `FK→target`)
- [x] **Inline diagnostics & hover tooltips**:
  - Live red/yellow squiggly diagnostics (`DiagnosticSet`) for syntax errors, unknown tables/views, and destructive SQL without `WHERE`
  - Native `HoverProvider` Markdown tooltips showing table schema, row estimates, column types, defaults, and foreign-key targets
- [x] **SQL Formatter (`⌘⌥L`)** with uppercase keywords and clean clause indentation
- [x] **Foreign-Key Jump Navigation**: one-click `↗ Jump to target_table.id = val` in the Cell Inspector opens the referenced row in a filtered table tab

---

## Phase 5 — Multi-Database Engines & Local Analytics (`v0.6`, Completed)

Expand beyond SQLite and PostgreSQL via modular `opengrip-drivers` feature flags.

- [x] **MySQL / MariaDB** (`mysql_async` with `rustls` TLS, SSH tunneling, PK/FK schema introspection, and transactions)
- [x] **DuckDB** (`duckdb` bundled) — open `.duckdb` / `:memory:` databases and drag-and-drop local **`.parquet`**, **`.csv`**, **`.tsv`**, and **`.json`/`.jsonl`** files onto OpenGrip to query them immediately with SQL
- [x] **ClickHouse** (pure-Rust HTTP/HTTPS client via `hyper` + `hyper-rustls` with `FORMAT JSONCompact`, Basic Auth, and `system.tables`/`system.columns` introspection)
- [ ] **SQL Server** (`tiberius`) & **LibSQL / Turso** *(optional future drivers)*

---

## Phase 6 — Visual Tools & Schema Management (`v0.7`, Completed)

Advanced DataGrip power features rendered natively on GPU.

- [x] **Visual `EXPLAIN ANALYZE` Profiler (`⌘E`)**:
  - Parses PostgreSQL `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)`, SQLite `EXPLAIN QUERY PLAN`, and MySQL/DuckDB/ClickHouse `EXPLAIN`
  - Interactive node tree + proportional GPU flamebars highlighting sequential scans, high buffer reads, and row-estimate drift
- [x] **Interactive ER Diagram Viewer**:
  - Auto-layout visual table cards with `PK`/`FK` columns, foreign-key relationship list, and click-to-preview navigation
  - One-click Copy **Mermaid `erDiagram`** and **Export Vector SVG**
- [x] **DDL Inspector & Quick Table Designer**:
  - Reconstructs full `CREATE TABLE` DDL (columns, `NOT NULL`, defaults, `PRIMARY KEY`, `FOREIGN KEY`) with syntax highlighting
  - Built-in **Add Column** generator previewing `ALTER TABLE ... ADD COLUMN ...` in a SQL console tab
- [x] **Schema Diff & Migration Generator**: compare any two connected databases and generate a reviewable transactional `BEGIN; ... COMMIT;` migration script (`CREATE TABLE`, `ADD COLUMN`, type `ALTER`, commented safe `DROP`s)

---

## Phase 7 — Packaging, Themes & Open-Source Readiness (`v0.8`, Completed; `v1.0` Next)

### Shipped in `v0.8.0`
- [x] **macOS App Bundle & Distribution**:
  - `.app` bundle (`packaging/macos/Info.plist`, vector `icon.svg`, `.icns` generation, file-type associations for `.sql`, `.sqlite`, `.sqlite3`, `.db`, `.duckdb`, `.parquet`, `.csv`), CLI file opening (`opengrip <files...>`), optional `codesign`, and `.dmg` + `.sha256` packager (`scripts/bundle-macos.sh`)
  - Homebrew Cask formula (`packaging/homebrew/opengrip.rb`) & GitHub Actions CI + tagged Release workflows (`.github/workflows/ci.yml`, `.github/workflows/release.yml`)
- [x] **Theme Presets**:
  - 5 built-in persisted themes (`OpenGrip Dark`, `Darcula`, `Tokyo Night`, `Catppuccin Mocha`, `OpenGrip Light`) switchable from the toolbar and `⌘K` Command Palette
- [x] **Open-Source Community Readiness**:
  - MIT `LICENSE`, `CONTRIBUTING.md` (workspace layout, packaging, driver authoring guide), and `CHANGELOG.md`

### Remaining for `v1.0`
- [ ] **Signed & Notarized macOS Releases**: Apple Developer ID notarization (`notarytool`) in Release CI
- [ ] **Cross-Platform Desktop**: Linux (Wayland/X11) and Windows builds with OS-native credential stores (`keyring`)
- [ ] **Power-User Polish**:
  - Vim motions mode in the SQL editor
  - User-defined external theme JSON files
  - Optional BYO-key / local-Ollama natural-language-to-SQL assistant (strictly opt-in, schema-only context, zero telemetry)
  - Published memory/startup benchmarks vs. DataGrip & DBeaver

---

## Suggested Immediate Execution Order

1. **`v0.2` Storage + Keychain + TLS + SSH** → lets you point OpenGrip at real local & cloud Postgres databases today.
2. **`v0.3` Multi-tab consoles + Run statement under cursor + `⌘K` Command Palette** → makes it feel like a real IDE.
3. **`v0.4` Inline cell editing with SQL Diff Preview + Cell Inspector** → replaces TablePlus/DataGrip for day-to-day data work.
4. **`v0.5` Schema-aware SQL autocomplete & FK `JOIN` suggestions** → crosses the threshold from "DB viewer" to true DataGrip alternative.

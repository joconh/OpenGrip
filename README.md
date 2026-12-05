# OpenGrip

A fast, 100% Rust native macOS database IDE (DataGrip alternative) built with **GPUI** (`gpui-kit`), **SQLite**, and **PostgreSQL**.

## Workspace Architecture

- `crates/opengrip-core` — Unified `DatabaseDriver` trait, dynamic `CellValue` model, `QueryResult`, schema metadata, connection profiles (SSL/SSH/folders), and query cancellation handles.
- `crates/opengrip-drivers` — Modular native drivers (feature-gated) for **SQLite** (`rusqlite`), **PostgreSQL** (`tokio-postgres` + `rustls` TLS + `russh` SSH), **MySQL / MariaDB** (`mysql_async` + TLS + SSH), **DuckDB** (`duckdb` bundled), and **ClickHouse** (HTTP/HTTPS `JSONCompact`).
- `crates/opengrip-sql` — SQL statement splitting and safety inspection (`sqlparser`) to catch destructive statements (`DELETE` / `UPDATE` without `WHERE`, `DROP`, `TRUNCATE`).
- `crates/opengrip-storage` — Local SQLite workspace store (saved connections & searchable query history) backed by **macOS Keychain** (`security-framework`) for secrets.
- `crates/opengrip-app` — Native Metal-accelerated macOS desktop UI built with `gpui-kit` (GPUI + `gpui-component`).

## Features (`v0.7`)

- **Visual `EXPLAIN ANALYZE` Profiler (`⌘E`)** — inspects PostgreSQL JSON plans, SQLite query plans, and MySQL/DuckDB/ClickHouse `EXPLAIN` output as an indented tree with proportional GPU flamebars, row-estimate drift, buffer stats, and full-scan bottleneck badges.
- **Interactive ER Diagram & Mermaid/SVG Export** — auto-laid-out table cards with `PK`/`FK` columns, foreign-key relationship list, click-to-preview navigation, one-click Copy Mermaid, and standalone vector SVG export.
- **DDL Inspector & Schema Diff Migration Generator** — reconstruct full `CREATE TABLE` DDL, generate `ALTER TABLE ADD COLUMN` scripts, and compare any two databases to generate a reviewable `BEGIN; ... COMMIT;` migration script.
- **5 Database Engines + Local Parquet/CSV Analytics** — connect to **PostgreSQL**, **MySQL / MariaDB**, **ClickHouse**, **DuckDB**, and **SQLite** from one unified UI, or drag-and-drop any **`.parquet`**, **`.csv`**, **`.tsv`**, **`.json`**, **`.jsonl`**, **`.duckdb`**, **`.sqlite`**, or **`.sql`** file straight onto OpenGrip to query it instantly.
- **Schema-Aware SQL Intelligence (Native LSP)** — real-time autocomplete resolving table aliases (`p.`), CTEs, schema prefixes, and automatic foreign-key `JOIN ... ON` expressions; Markdown hover tooltips for tables, aliases, and columns; live inline red/yellow diagnostics for syntax errors, unknown tables, and unsafe queries; plus **`⌘⌥L` SQL Formatter**.
- **Foreign-Key Jump Navigation** — click any foreign-key cell (e.g. `projects.org_id`) and jump straight to the referenced row in a filtered table tab (`↗ Jump to organizations.id = ...`), plus `FK` badges in the Schema Explorer.
- **Safe Inline Table Editing & SQL Diff Preview** — double-click any cell in a table tab to edit it, mark rows for deletion, or click `+ Row` to insert. Pending edits highlight in amber (`●`), and **`⌘S` / Review SQL & Commit** shows the exact `BEGIN; ... COMMIT;` SQL before executing atomically (with automatic rollback on error).
- **Cell Inspector Side Drawer** — inspect and edit values with Tree-sitter JSON formatting, hex dumps for `BYTEA`/`BLOB`, and one-click Copy Cell / Row JSON / Row SQL `INSERT` / Row Markdown.
- **Table `WHERE` Filter, `ORDER BY` & Pagination** — push filters, sorting, and `LIMIT`/`OFFSET` paging (`50`–`1000` rows/page) directly to SQLite or PostgreSQL.
- **File Export & CSV Import** — export results to `.csv`, `.jsonl`, `.sql`, or `.md` via native macOS Save dialog, and bulk-import RFC-4180 `.csv` files into any writable table inside a single transaction.
- **Multi-Tab SQL IDE** — open multiple SQL console tabs (`⌘T` / `⌘W`) and dedicated table-viewer tabs with per-tab environment indicators (`LOCAL` / `DEV` / `STAGING` / `PROD`).
- **Smart Execution & Multi-Result Tabs** — `⌘↵` runs your selection or the SQL statement under the cursor; `⌘⇧↵` executes the entire multi-statement script (supporting comments and Postgres `$$` dollar quotes) into separate `Result 1`, `Result 2`, ... tabs.
- **`⌘K` Fuzzy Command Palette** — jump instantly to any table, view, connection, saved `.sql` script, or action with keyboard navigation (`↑`/`↓`/`↵`/`Esc`).
- **Git-Friendly Saved `.sql` Scripts** — browse and edit `.sql` files from any folder in the sidebar, and save directly with `⌘S`.
- **Instant Demo SQLite DB** built-in on launch so you can query immediately.
- **SQLite & PostgreSQL connections** with **TLS/SSL** (`Disable` / `Prefer` / `Require`), built-in **SSH tunneling** (key file, password, or `ssh-agent`), Read-Only guardrails, and one-click `↻ Reconnect`.
- **Persistent Saved Connections & macOS Keychain** — connections persist in `~/Library/Application Support/OpenGrip/opengrip.db` while passwords and SSH passphrases stay in macOS Keychain.
- **Live-Filtered Query History** — every query execution is recorded with timing, row counts, and one-click Load / Re-run.
- **Native macOS File Picker & Drag-and-Drop** — browse for `.sqlite` files or SSH keys, or drop `.sqlite`/`.db`/`.sql` files directly onto the window.
- **Schema Explorer & Virtualized Results Grid** — expandable schemas/tables/columns, Tree-sitter SQL syntax highlighting, sortable/resizable `DataTable`, and one-click CSV/JSON export.

## Running

```bash
cargo run -p opengrip-app
```

## Testing

```bash
cargo test --workspace
```

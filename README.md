# OpenGrip

A fast, 100% Rust native macOS database IDE (DataGrip alternative) built with **GPUI** (`gpui-kit`), supporting 12 engines: **PostgreSQL**, **MySQL / MariaDB**, **Oracle**, **Microsoft SQL Server**, **Redis**, **MongoDB**, **ClickHouse**, **DuckDB**, **SQLite**, **LibSQL / Turso**, **Snowflake**, and **BigQuery**.

> **Website & Downloads:** [joconh.github.io/OpenGrip](https://joconh.github.io/OpenGrip/) · **Current Version:** `v0.19.0` — see [CHANGELOG.md](CHANGELOG.md), [ROADMAP.md](ROADMAP.md), and [CONTRIBUTING.md](CONTRIBUTING.md).

> **macOS Installation Note:** After dragging `OpenGrip.app` into `/Applications`, clear the macOS quarantine attribute once for ad-hoc signed builds:
> ```bash
> xattr -dr com.apple.quarantine /Applications/OpenGrip.app
> ```

## Workspace Architecture

- `crates/opengrip-core` — Unified `DatabaseDriver` trait, dynamic `CellValue` model, `QueryResult`, schema metadata, connection profiles (SSL/SSH/folders), and query cancellation handles.
- `crates/opengrip-drivers` — Modular native drivers (feature-gated) for **SQLite** (`rusqlite`), **PostgreSQL** (`tokio-postgres` + `rustls` TLS + `russh` SSH), **MySQL / MariaDB** (`mysql_async` + TLS + SSH), **DuckDB** (`duckdb` bundled), and **ClickHouse** (HTTP/HTTPS `JSONCompact`).
- `crates/opengrip-sql` — SQL statement splitting, safety inspection (`sqlparser`), formatting, schema-aware completions/diagnostics/hover, `EXPLAIN` plan parsing, DDL reconstruction, and schema diffing.
- `crates/opengrip-storage` — Local SQLite workspace store (saved connections, theme/app settings & searchable query history) backed by **macOS Keychain** (`security-framework`) for secrets.
- `crates/opengrip-app` — Native Metal-accelerated macOS desktop UI built with `gpui-kit` (GPUI + `gpui-component`).

## Features (`v0.19.0`)

Added since `v0.8.0` (details in [CHANGELOG.md](CHANGELOG.md)):

- **12 database engines** — Oracle, Microsoft SQL Server, Redis, MongoDB, LibSQL, Snowflake and BigQuery join the original five; AWS RDS IAM auth, `~/.ssh/config` parsing and mTLS client certificates.
- **Everyday navigation** — foreign-key jump and reverse lookup, Go to Definition / Find Usages, a visual `ALTER TABLE` designer, structured cell viewers (`Raw | JSON | XML | Hex`), native `.xlsx` export/import, and a wire-level **SQL Log** drawer.
- **Data tooling** — database-to-database table copy, selective schema diff, explain-plan comparison, Sugiyama ER layout, and a Server Monitor with sessions, locks and roles.
- **Scripts & extensibility** — in-app Git panel for `.sql` scripts, custom export templates, a JSON dialect plugin API, and an opt-in update checker.
- **Cross-platform packaging** — macOS `.dmg`, Linux `.tar.gz`, Windows `.zip` (see [packaging/](packaging)). macOS is the primary platform; Linux and Windows build in CI but have had less testing.

Core features:


- **5 Built-In Theme Presets** — switch instantly between **OpenGrip Dark**, **Darcula**, **Tokyo Night**, **Catppuccin Mocha**, and **OpenGrip Light** via the toolbar or `⌘K` Command Palette (persisted across launches).
- **macOS `.app` Bundle, `.dmg` Packager & CLI File Opening** — launch `opengrip path/to/file.sql data.parquet app.sqlite` or package a standalone macOS `.app` & `.dmg` via `./scripts/bundle-macos.sh` (with Homebrew Cask formula in `packaging/homebrew/opengrip.rb`).
- **Visual `EXPLAIN ANALYZE` Profiler (`⌘E`)** — inspects PostgreSQL JSON plans, SQLite query plans, and MySQL/DuckDB/ClickHouse `EXPLAIN` output as an indented tree with proportional GPU flamebars, row-estimate drift, buffer stats, and full-scan bottleneck badges.
- **Interactive ER Diagram & Mermaid/SVG Export** — auto-laid-out table cards with `PK`/`FK` columns, foreign-key relationship list, click-to-preview navigation, one-click Copy Mermaid, and standalone vector SVG export.
- **DDL Inspector & Schema Diff Migration Generator** — reconstruct full `CREATE TABLE` DDL, generate `ALTER TABLE ADD COLUMN` scripts, and compare any two databases to generate a reviewable `BEGIN; ... COMMIT;` migration script.
- **5 Database Engines + Local Parquet/CSV Analytics** — connect to **PostgreSQL**, **MySQL / MariaDB**, **ClickHouse**, **DuckDB**, and **SQLite** from one unified UI, or drag-and-drop any **`.parquet`**, **`.csv`**, **`.tsv`**, **`.json`**, **`.jsonl`**, **`.duckdb`**, **`.sqlite`**, or **`.sql`** file straight onto OpenGrip to query it instantly.
- **Schema-Aware SQL Intelligence (Native LSP)** — real-time autocomplete resolving table aliases (`p.`), CTEs, schema prefixes, and automatic foreign-key `JOIN ... ON` expressions; Markdown hover tooltips for tables, aliases, and columns; live inline red/yellow diagnostics for syntax errors, unknown tables, and unsafe queries; plus **`⌘⌥L` SQL Formatter**.
- **Foreign-Key Jump Navigation** — click any foreign-key cell (e.g. `projects.org_id`) and jump straight to the referenced row in a filtered table tab (`↗ Jump to organizations.id = ...`), plus `FK` badges in the Schema Explorer.
- **Safe Inline Table Editing & SQL Diff Preview** — double-click any cell in a table tab to edit it, mark rows for deletion, or click `+ Row` to insert. Pending edits highlight in amber (`●`), and **`⌘S` / Review SQL & Commit** shows the exact `BEGIN; ... COMMIT;` SQL before executing atomically (with automatic rollback on error).
- **Cell Inspector Side Drawer** — inspect and edit values with Tree-sitter JSON formatting, hex dumps for `BYTEA`/`BLOB`, and one-click Copy Cell / Row JSON / Row SQL `INSERT` / Row Markdown.
- **Table `WHERE` Filter, `ORDER BY` & Pagination** — push filters, sorting, and `LIMIT`/`OFFSET` paging (`50`–`1000` rows/page) directly to your database.
- **File Export & CSV Import** — export results to `.csv`, `.jsonl`, `.sql`, or `.md` via native macOS Save dialog, and bulk-import RFC-4180 `.csv` files into any writable table inside a single transaction.
- **Multi-Tab SQL IDE** — open multiple SQL console tabs (`⌘T` / `⌘W`) and dedicated table-viewer tabs with per-tab environment indicators (`LOCAL` / `DEV` / `STAGING` / `PROD`).
- **Smart Execution & Multi-Result Tabs** — `⌘↵` runs your selection or the SQL statement under the cursor; `⌘⇧↵` executes the entire multi-statement script (supporting comments and Postgres `$$` dollar quotes) into separate `Result 1`, `Result 2`, ... tabs.
- **`⌘K` Fuzzy Command Palette** — jump instantly to any table, view, connection, saved `.sql` script, theme, or action with keyboard navigation (`↑`/`↓`/`↵`/`Esc`).
- **Git-Friendly Saved `.sql` Scripts** — browse and edit `.sql` files from any folder in the sidebar, and save directly with `⌘S`.
- **Instant Demo SQLite DB** built-in on launch so you can query immediately.
- **TLS/SSL & Built-In SSH Tunneling** — `Disable` / `Prefer` / `Require` TLS plus native SSH tunneling (key file, password, or `ssh-agent`), Read-Only guardrails, and one-click `↻ Reconnect`.
- **Persistent Saved Connections & macOS Keychain** — connections persist in `~/Library/Application Support/OpenGrip/opengrip.db` while passwords and SSH passphrases stay in macOS Keychain.
- **Live-Filtered Query History** — every query execution is recorded with timing, row counts, and one-click Load / Re-run.
- **Native macOS File Picker & Drag-and-Drop** — browse for database files or SSH keys, or drop `.sqlite`/`.db`/`.duckdb`/`.parquet`/`.csv`/`.sql` files directly onto the window.
- **Schema Explorer & Virtualized Results Grid** — expandable schemas/tables/columns, Tree-sitter SQL syntax highlighting, sortable/resizable `DataTable`, and one-click CSV/JSON export.

## SQL Server

Works with SQL Server and Azure SQL using a username and password: `mssql://user:password@host:1433/database`. Tested against SQL Server 2022.

- **TLS** — `?sslmode=prefer` (default) encrypts without verifying the certificate; `require` verifies it (set `OPENGRIP_TLS_CA_FILE` for a private CA); `disable` encrypts only the login.
- **Scripts** — `GO` separates batches. Batches with `DECLARE`, control flow or routine definitions are sent whole.
- **Not supported yet** — Windows and Microsoft Entra sign-in, `PRINT` messages, the Server Monitor (sessions, locks, roles), and all but the first result set of a batch. Read-only connections reject anything that is not a plain query.

## MongoDB

Uses the official MongoDB library: `mongodb://user:password@host:27017/database?options` or `mongodb+srv://…`, with sign-in, TLS (`?tls=true`) and replica sets. Tested against MongoDB 8.

- **Queries** — `db.<collection>.find({...})` and the other common shell methods, or a JSON command document. Filters must be valid JSON (quoted keys); Extended JSON such as `{"$oid": "…"}` works.
- **Not supported** — chained calls (`.sort()`, `.limit()`), shell updates (`updateOne`; use a JSON `update` command), and grid editing.

## Experimental engines

**Snowflake** and **Google BigQuery** have never been tested against the real services. Known gaps: a statement still running can be reported as finished (BigQuery may show an empty result), large results are cut off after the first part, and saving several edits is not atomic.

## Read-only connections

Only statements recognized as reads are allowed; anything else is refused. PostgreSQL, MySQL, ClickHouse, SQLite and DuckDB also enforce this in the server or file. Elsewhere, including Redis, Oracle and SQL Server, the check is in the app, so use a database user without write permission when it matters.

## Running

```bash
cargo run -p opengrip-app
# Or open files directly on startup:
cargo run -p opengrip-app -- ./sample.parquet ./queries.sql
```

## Packaging macOS `.app` & `.dmg`

```bash
./scripts/bundle-macos.sh
```

Homebrew Cask formula: `packaging/homebrew/opengrip.rb`.

## Testing

```bash
cargo test --workspace
```

## License

MIT — see [LICENSE](LICENSE).

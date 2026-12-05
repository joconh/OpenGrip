# OpenGrip

A fast, 100% Rust native macOS database IDE (DataGrip alternative) built with **GPUI** (`gpui-kit`), **SQLite**, and **PostgreSQL**.

## Workspace Architecture

- `crates/opengrip-core` — Unified `DatabaseDriver` trait, dynamic `CellValue` model, `QueryResult`, schema metadata, connection profiles (SSL/SSH/folders), and query cancellation handles.
- `crates/opengrip-drivers` — Native async/blocking drivers for **SQLite** (`rusqlite`) and **PostgreSQL** (`tokio-postgres` + `rustls` TLS + `russh` SSH tunneling).
- `crates/opengrip-sql` — SQL statement splitting and safety inspection (`sqlparser`) to catch destructive statements (`DELETE` / `UPDATE` without `WHERE`, `DROP`, `TRUNCATE`).
- `crates/opengrip-storage` — Local SQLite workspace store (saved connections & searchable query history) backed by **macOS Keychain** (`security-framework`) for secrets.
- `crates/opengrip-app` — Native Metal-accelerated macOS desktop UI built with `gpui-kit` (GPUI + `gpui-component`).

## Features (`v0.2`)

- **Instant Demo SQLite DB** built-in on launch so you can query immediately.
- **SQLite & PostgreSQL connections** with **TLS/SSL** (`Disable` / `Prefer` / `Require`), built-in **SSH tunneling** (key file, password, or `ssh-agent`), environment badges (`LOCAL` / `DEV` / `STAGING` / `PROD`), and Read-Only guardrails.
- **Persistent Saved Connections & macOS Keychain** — connections persist in `~/Library/Application Support/OpenGrip/opengrip.db` while passwords and SSH passphrases stay in macOS Keychain.
- **Searchable Query History** — every query execution is recorded with timing, row counts, and one-click Load / Re-run.
- **Native macOS File Picker & Drag-and-Drop** — browse for `.sqlite` files or SSH keys, or drop `.sqlite`/`.db`/`.sql` files directly onto the window.
- **Schema Explorer** showing schemas, tables, views, and column types.
- **SQL Editor** with Tree-sitter SQL syntax highlighting, smart bracket/quote pairing, `Cmd+Enter` execution, statement safety warnings, and query timing/row counts.
- **Virtualized Results Grid** backed by `gpui-component`'s `DataTable` for smooth scrolling over large result sets, plus one-click CSV/JSON export to clipboard.

## Running

```bash
cargo run -p opengrip-app
```

## Testing

```bash
cargo test --workspace
```

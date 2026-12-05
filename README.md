# OpenGrip

A fast, 100% Rust native macOS database IDE (DataGrip alternative) built with **GPUI** (`gpui-kit`), **SQLite**, and **PostgreSQL**.

## Workspace Architecture

- `crates/opengrip-core` — Unified `DatabaseDriver` trait, dynamic `CellValue` model, `QueryResult`, schema metadata, connection profiles, and query cancellation handles.
- `crates/opengrip-drivers` — Native async/blocking drivers for **SQLite** (`rusqlite`) and **PostgreSQL** (`tokio-postgres`).
- `crates/opengrip-sql` — SQL statement splitting and safety inspection (`sqlparser`) to catch destructive statements (`DELETE` / `UPDATE` without `WHERE`, `DROP`, `TRUNCATE`).
- `crates/opengrip-app` — Native Metal-accelerated macOS desktop UI built with `gpui-kit` (GPUI + `gpui-component`).

## Features (v0.1)

- **Instant Demo SQLite DB** built-in on launch so you can query immediately.
- **SQLite & PostgreSQL connections** (open local `.db`/`.sqlite` files or connect to PostgreSQL via host/port/URI).
- **Schema Explorer** showing schemas, tables, views, and column types.
- **SQL Editor** with Tree-sitter SQL syntax highlighting, smart bracket/quote pairing, `Cmd+Enter` execution, statement safety warnings, and query timing/row counts.
- **Virtualized Results Grid** backed by `gpui-component`'s `Table` for smooth scrolling over large result sets, plus one-click CSV/JSON export to clipboard.

## Running

```bash
cargo run -p opengrip-app
```

## Testing

```bash
cargo test --workspace
```

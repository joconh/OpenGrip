# Contributing to OpenGrip

Thanks for your interest in contributing to **OpenGrip**, an open-source, 100% Rust native SQL IDE built with GPUI.

## Workspace Layout

| Crate | Purpose |
| --- | --- |
| `crates/opengrip-core` | Engine-agnostic `DatabaseDriver` trait, dynamic `CellValue`, `QueryResult`, schema/FK models, connection profiles, and `CancelHandle`. |
| `crates/opengrip-drivers` | Feature-gated native drivers: SQLite (`rusqlite`), PostgreSQL (`tokio-postgres` + `rustls` + `russh`), MySQL/MariaDB (`mysql_async`), DuckDB (`duckdb`), and ClickHouse (HTTP/HTTPS `hyper`). |
| `crates/opengrip-sql` | SQL statement splitting, destructive query inspection (`sqlparser`), formatting, schema-aware completions/hover/diagnostics (`intel`), `EXPLAIN` plan parsing, DDL reconstruction, and schema diffing. |
| `crates/opengrip-storage` | Local SQLite workspace store (connections, settings, query history) + macOS Keychain secret storage (`security-framework`). |
| `crates/opengrip-app` | Metal-accelerated GPUI desktop UI (`gpui-kit`): multi-tab workspace, virtualized grid, Cell Inspector, Command Palette, ER diagrams, EXPLAIN flamebars, and themes. |

## Development Setup (macOS)

1. Install Xcode Command Line Tools (`xcode-select --install`) and the latest stable Rust toolchain via `rustup`.
2. Run tests across the full workspace:
   ```bash
   cargo test --workspace
   ```
3. Launch the app in debug mode:
   ```bash
   cargo run -p opengrip-app
   ```
   You can also pass local files directly to open them on startup:
   ```bash
   cargo run -p opengrip-app -- ./path/to/data.parquet ./path/to/query.sql
   ```

## Packaging a macOS `.app` Bundle & `.dmg`

```bash
./scripts/bundle-macos.sh
```

- Pass `--no-dmg` to build only `target/release/OpenGrip.app`.
- Pass `--skip-build` to repackage an existing `target/release/opengrip` binary.
- Set `SIGNING_IDENTITY="-"` (ad-hoc) or your Developer ID Application identity to sign the bundle.

## Adding a New Database Driver

1. Add a new `DriverKind` variant in `crates/opengrip-core/src/lib.rs` (default port, display label, URI helpers).
2. Implement the async `DatabaseDriver` trait (`connect`, `test_connection`, `list_schemas`, `list_tables`, `describe_table`, `execute`, `execute_transaction`, `cancel`) inside `crates/opengrip-drivers/src/<engine>.rs` behind a Cargo feature flag.
3. Wire the driver into `crates/opengrip-drivers/src/lib.rs` and add it to the connection dialog in `crates/opengrip-app/src/workspace.rs`.
4. Add unit/integration tests covering schema introspection, dynamic `CellValue` decoding, and query execution.

## Pull Request Guidelines

- Run `cargo fmt --all` and `cargo test --workspace` before opening a PR.
- Keep compiler warnings at zero across all workspace crates.
- Never log or persist plaintext passwords/passphrases outside the OS credential store.
- Include unit tests for any new SQL parser, driver, or storage behavior.

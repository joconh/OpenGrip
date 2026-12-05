# Changelog

All notable changes to **OpenGrip** are documented in this file.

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

# OpenGrip Roadmap

> **Goal:** Build a fast, open-source, 100% Rust native database IDE on GPUI—combining DataGrip-grade SQL intelligence, schema tooling, and safe production workflows with sub-150 ms startup and a low memory footprint across macOS, Linux, and Windows.

> Looking for shipped milestones (`v0.1.0` – `v0.16.0`)? See [CHANGELOG.md](CHANGELOG.md).

---

## Now — Cross-Platform Parity & Editor Foundations

High-priority fixes and wiring up capabilities that are already partially implemented in the codebase.

### Cross-Platform Polish & QA
- [x] **Platform-aware keybindings & shortcut labels** — Replace hardcoded `cmd-*` bindings in `opengrip-app` and `⌘` labels across tooltips, context menus, and the Command Palette with platform-native modifiers (`Cmd` on macOS, `Ctrl` on Linux & Windows), and wire the `keymap_preset` setting (`macOS` / `DataGrip`) to actually rebind active shortcuts.
- [x] **Linux & Windows CI test execution** — Upgrade the `linux-app` and `windows-app` CI jobs from `cargo check` to running full workspace tests and headless smoke checks, and make helper scripts (such as `scripts/bench-startup.sh`) work across macOS, Linux, and Windows.
- [x] **Native OS credential stores on Linux & Windows** — Add Linux Secret Service (`libsecret`) and Windows Credential Manager backends alongside the AES-256-GCM local vault and macOS Keychain.

### IDE & SQL Editor Fixes
- [x] **Wire plugin dialect extensions into SQL LSP** — Feed `dialect_extensions` (`extra_keywords`, `extra_functions`) from loaded `~/.config/opengrip/plugins/*.json` manifests into `SqlLspProvider` autocomplete, hover, and diagnostics.
- [x] **Interactive Rename Symbol (`⇧F6` / `F2`)** — Expose `rename_sql_identifier` in the SQL editor with live preview and undo-stack preservation for aliases, CTEs, and identifiers.
- [x] **Interactive SQL code folding** — Wire `detect_sql_fold_regions` into editor gutter fold controls for multi-line CTEs, subqueries, `CASE` blocks, and statements.
- [x] **SQL editor ergonomics** — Multi-cursor editing, matching bracket/quote navigation, and user-editable SQL Live Templates persisted in workspace settings.

---

## Next — Deep IDE Workflows, Packaging & Performance

New daily-driver workflows, native installers, and performance hardening at scale.

### Real Vim Modal Editing
- [ ] **Full Vim mode in the SQL editor** — Upgrade the current `VIM INSERT` / `VIM NORMAL` status indicator into genuine modal editing: `Normal`, `Insert`, and `Visual` modes, core motions (`hjkl`, `w`/`b`/`e`, `0`/`$`, `gg`/`G`, `f`/`t`), operators (`d`, `c`, `y`, `p`, `.`), text objects (`iw`, `i"`, `i(`), and `/` in-buffer search.

### ER Diagram, Schema & Workspace Tooling
- [ ] **Interactive ER canvas** — Drag-and-pin table nodes with persisted layout coordinates, schema/table subset filtering and search for large databases, minimap navigation, and column-level FK hover highlighting.
- [ ] **Visual constraint & index editing** — Add foreign key, composite index, and `CHECK` constraint builders inside the Visual Table Designer and `ALTER TABLE` dialog, plus reversible migration previews in Schema Diff.
- [ ] **Saved query snippets & session restore** — Reusable snippet library with parameter placeholders, per-connection workspace session restore (open console tabs, table filters, docked panel layout), and tab pinning.

### AI SQL Assistant Upgrades
- [x] **Streaming & multi-turn SQL chat** — Stream responses from local Ollama and OpenAI-compatible endpoints (plus native Anthropic Claude support) with multi-turn refinement while preserving opt-in, schema-only privacy by default.
- [x] **Contextual AI actions** — One-click *Fix SQL Error* from query error banners, *Explain Query / Plan* fed with `EXPLAIN ANALYZE` output, and an inline diff preview before applying suggested SQL to the active console.

### Cross-Platform Packaging & Performance
- [x] **Automated releases & native installers** — Automatically publish GitHub Releases with `.sha256` checksums in `release.yml`, build Windows `.msi` installers from `packaging/windows/opengrip.wxs`, add Linux `.deb` and `AppImage` packages, and automate Homebrew Cask updates.
- [x] **Large-dataset memory & rendering performance** — Extend streaming row-limit enforcement beyond PostgreSQL/MySQL to remaining drivers, profile and optimize wide/deep result grids and 1,000+ table ER diagrams, and track startup time & RSS regressions across platforms.

---

## Later — Ecosystem, Extensibility & Power Workflows

Longer-term investments to make OpenGrip extensible and first-class across every desktop OS.

### Plugin & Extensibility Ecosystem
- [ ] **Plugin manifest v2 & diagnostics** — Support custom themes, SQL live templates, keymap overrides, formatter presets, and custom toolbar/context-menu actions in user plugins, surfacing manifest validation errors in Settings instead of silently skipping invalid files.
- [ ] **Sandboxed WASM extensions** — Explore WebAssembly plugins for custom cell renderers (GeoJSON/WKT maps, image previews, Protobuf/MessagePack decoders) and custom data importers/exporters.

### Advanced SQL & Script Workflows
- [ ] **SQL Notebooks** — Multi-cell SQL + Markdown documents with shared parameters, inline GPU charts, and single-file export (`.md` / `.html`).
- [ ] **In-app Git diff & history** — Side-by-side diff viewer, hunk staging, branch switching, and commit history for `.sql` scripts inside the Files sidebar.
- [ ] **Optional in-app updater** — Extend the opt-in GitHub Releases checker with one-click download, SHA-256 verification, and platform-appropriate installation.

### Linux & Windows Ecosystem Distribution
- [ ] **Desktop integration & package managers** — Wayland/X11 HiDPI & fractional scaling QA, native file associations (`.sql`, `.sqlite`, `.duckdb`, `.parquet`, `.csv`) on Linux and Windows, and distribution via Winget, Flathub, and AUR.

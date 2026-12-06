# OpenGrip Roadmap — DataGrip Parity & Beyond (`v0.16.0`)

> **Goal:** Build a fast, open-source, 100% Rust alternative to JetBrains DataGrip—matching its deep SQL intelligence, schema tooling, and safe production workflows while starting in <150 ms and staying under ~90 MB RAM on native Metal/GPUI.

---

## Completed Milestones (`v0.8.0` → `v0.16.0`)

- **v0.8.0 – v0.12.0 (Core IDE, P0–P3 & Native macOS Polish)**:
  - [x] Native macOS floating `NSPanel` dialog windows with OS-rendered native close buttons across all dialogs.
  - [x] Drag-and-drop column reordering, column freeze/hide, Transpose mode, GPU Charts, Cell Inspector with typed editors & date picker, and unlimited export.
  - [x] Engine- & clause-aware autocomplete, live diagnostics, AST refactorings, ER Diagram, Schema Diff, Data Compare, Dump/Restore, Import Wizard, and opt-in AI SQL Assistant with local SQLite history.
- **Milestone 1 — `v0.13.0` (Everyday Navigation & Data Power)**:
  - [x] Foreign Key cell navigation (`⌘↓`) & reverse FK referencing rows lookup
  - [x] Full `ALTER TABLE` Visual Designer (*Modify Table (ALTER)...*)
  - [x] Go to Definition (`F12`) & Find Usages across consoles and saved scripts
  - [x] Structured Cell Viewers (`Raw | JSON | XML | Hex`)
  - [x] Pure-Rust native Excel (`.xlsx`) export & import
  - [x] Wire-level SQL Audit / Execution Log drawer (`SQL Log`)
- **Milestone 2 — `v0.14.0` (Enterprise Engines & Cloud Auth)**:
  - [x] 5 new pure-Rust drivers: Microsoft SQL Server (MSSQL TDS 7.4), Snowflake (REST v2), Google BigQuery (REST v2), Redis (RESP), and MongoDB (OP_MSG + BSON) — **12 engines total**
  - [x] Pure-Rust AWS SigV4 RDS IAM auth token generator, `~/.ssh/config` parser, mTLS client cert config, and server-side cursor streaming helpers
- **Milestone 3 — `v0.15.0` (Interactive Graph, DB-to-DB Copy & Server Monitor)**:
  - [x] Layered Sugiyama ER auto-layout & orthogonal Manhattan routed SVG export
  - [x] Direct Database-to-Database Table Copy (*Copy Table to Connection...*)
  - [x] Selective Schema Diff cherry-pick checkboxes
  - [x] Deep CTE projected column extraction & SQL fold region detection
  - [x] Explain Plan Compare (Before vs. After cost/time deltas)
  - [x] Blocking Locks & Role Manager tabs inside Live Server Monitor
- **Milestone 4 — `v0.16.0` (Cross-Platform GA, Git Panel, Plugin API & Auto-Updater)**:
  - [x] In-App Git Panel for SQL scripts (`status`, branch, stage & commit)
  - [x] Custom Export Templates & Dialect Plugin API (`~/.config/opengrip/plugins/*.json`)
  - [x] Opt-in GitHub Releases SemVer update checker in Settings
  - [x] Multi-platform GitHub Actions release workflow (macOS Universal signed/notarized `.dmg`, Linux `.tar.gz`/`.desktop`, Windows `.zip`/WiX `.wxs`, and Homebrew Cask formula)

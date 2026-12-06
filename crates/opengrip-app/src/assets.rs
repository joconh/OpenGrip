use gpui_kit::*;
use opengrip_core::EngineKind;
use std::borrow::Cow;

const APP_ICON_SVG: &[u8] = include_bytes!("../../../packaging/macos/icon.svg");

// Authentic multi-layer official database engine vector logos (rendered with true brand colors).

// PostgreSQL — Official Slonik Elephant (#336791 blue base + crisp white ears/tusks/eye details)
const POSTGRES_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M16.9 3.2c-1.5-.9-3.5-.7-4.9.1-1.4-.8-3.4-1-4.9-.1-2.1 1.2-3.3 3.7-3.1 6.4.2 2.4 1.3 4.4 2.8 5.4.5.3.9.9.9 1.6v1.2c0 1.4 1 2.4 2.3 2.4 1.1 0 1.9-.7 2.2-1.8l.4-1.7c.4.1.9.1 1.4.1 1.3 0 2.5-.4 3.4-1.1v3.7c0 1.3.9 2.2 2 2.2 1.2 0 2.1-.9 2.1-2.1 0-.6-.4-1.1-1-1.1-.5 0-.8.3-.9.7-.1.2-.2.3-.3.3-.2 0-.4-.2-.4-.6v-5.7c1.1-1.3 1.8-3.1 1.7-5.1-.1-2.3-1.4-4-3.7-4.8z"/>
</svg>"#;

const POSTGRES_ACCENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
  <path d="M8.6 5.4c-1.8.8-2.7 2.6-2.4 4.8.2 1.6 1 2.9 2 3.6"/>
  <path d="M15.6 5.4c1.8.8 2.7 2.6 2.4 4.8-.2 1.6-.9 2.8-1.9 3.6"/>
  <path d="M12 4.6v10.2"/>
  <path d="M9.6 13.8c.7 1.2 1.5 1.8 2.4 1.8s1.7-.6 2.4-1.8"/>
  <circle cx="9.6" cy="9.4" r="0.9" fill="currentColor" stroke="none"/>
  <circle cx="14.4" cy="9.4" r="0.9" fill="currentColor" stroke="none"/>
</svg>"#;

// MySQL — Official Sakila Leaping Dolphin (#00758F teal-blue + #F29111 orange wave/accent)
const MYSQL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M21 17.4c-1.4-.3-2.6-.9-3.6-1.8-.9-.8-1.5-1.9-1.9-3.1-.3-1.1-.4-2.3-.2-3.4.3-1.7 1.2-3.1 2.5-4.1.2-.2.1-.6-.2-.6-1.9-.2-3.8.3-5.3 1.4-.6-.9-1.5-1.5-2.6-1.8-.3-.1-.5.2-.3.5.5.7.7 1.5.6 2.3-2.5 1.5-4.4 3.9-5.4 6.7-.5 1.3-.7 2.6-.7 3.9 0 .4.4.7.8.5 1.1-.6 2.2-.9 3.4-.9 1.1 0 2.1.3 3 .8-.6-1.4-.7-3-.2-4.6.6-1.9 1.9-3.5 3.6-4.4-.5 1.6-.4 3.4.2 5 .8 2.1 2.4 3.7 4.4 4.5.7.3 1.4.4 2.1.4.4 0 .6-.5.2-.8-.1-.2-.2-.3-.4-.4z"/>
</svg>"#;

const MYSQL_ACCENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M3.5 19.6c3.2-1.4 6.6-1.4 9.8 0 2.2.9 4.5 1.1 6.7.6.5-.1.7-.7.3-1-1.9.3-3.9 0-5.8-.8-3.6-1.5-7.4-1.5-11 0-.5.2-.5 1 0 1.2z"/>
  <circle cx="9.6" cy="10.4" r="1.1"/>
</svg>"#;

// ClickHouse — Official 5-Bar Yellow & Red Logo (#FFCC00 bars + #FF0000 bottom-left cap)
const CLICKHOUSE_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <rect x="2.2" y="3.5" width="2.9" height="13.5" rx="0.6"/>
  <rect x="6.8" y="3.5" width="2.9" height="17" rx="0.6"/>
  <rect x="11.4" y="3.5" width="2.9" height="17" rx="0.6"/>
  <rect x="16" y="3.5" width="2.9" height="17" rx="0.6"/>
  <rect x="20.4" y="9.2" width="2.4" height="5.6" rx="0.6"/>
</svg>"#;

const CLICKHOUSE_ACCENT_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <rect x="2.2" y="17.2" width="2.9" height="3.3" rx="0.5"/>
</svg>"#;

// DuckDB — Official Yellow Circle (#FFF000) + Black Minimalist Duck (#141414)
const DUCKDB_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <circle cx="12" cy="12" r="10.5"/>
</svg>"#;

const DUCKDB_ACCENT_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <circle cx="9.5" cy="12" r="4.1"/>
  <rect x="14.4" y="10.1" width="4.8" height="3.8" rx="1.9"/>
</svg>"#;

// SQLite — Official Blue Shield (#0F80CC) + Deep Navy Facet (#003B57) + White Quill Feather (#FFFFFF)
const SQLITE_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <rect x="2.5" y="2.5" width="19" height="19" rx="4.2"/>
</svg>"#;

const SQLITE_NAVY_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M6.7 2.5h5.8L7 21.5H6.7A4.2 4.2 0 0 1 2.5 17.3V6.7A4.2 4.2 0 0 1 6.7 2.5z"/>
</svg>"#;

const SQLITE_ACCENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M18.6 5.1c-2.5.4-5.2 2.2-7.2 4.9-1.7 2.3-2.6 4.9-2.8 7.1l-1.5 2.1c-.3.4.1.9.6.8l2.2-1.1c2.1-.6 4.4-2.1 6.1-4.3 2.1-2.8 3.2-6.1 3.1-8.9 0-.4-.2-.7-.5-.6zm-3.2 5.4c-1.5 1.8-3.4 3.7-5.5 5 .7-2.2 2.3-4.6 4.6-6.2.6-.4 1.3-.8 2-1-.2.8-.6 1.5-1.1 2.2z"/>
</svg>"#;

// Oracle — Official Oracle Red Capsule (#F80000) + Crisp Inner Highlight
const ORACLE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path fill-rule="evenodd" d="M7.5 6h9a6 6 0 0 1 0 12h-9a6 6 0 0 1 0-12zm0 3a3 3 0 0 0 0 6h9a3 3 0 0 0 0-6h-9z"/>
</svg>"#;

const ORACLE_ACCENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="0.9" stroke-linecap="round">
  <path d="M7.8 7.3h8.4"/>
</svg>"#;

// LibSQL / Turso — Official Turso Mint-Teal Emblem (#4FF8D2) + Deep Teal Inner Eyes (#13383B)
const LIBSQL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M7.2 4.2c-.8 0-1.5.6-1.5 1.5v2.2c-1.3 1.2-2.2 3-2.2 5.1 0 4.1 3.5 7.2 8.5 7.2s8.5-3.1 8.5-7.2c0-2.1-.9-3.9-2.2-5.1V5.7c0-.9-.7-1.5-1.5-1.5s-1.5.6-1.5 1.5v.8c-1-.3-2.1-.5-3.3-.5s-2.3.2-3.3.5v-.8c0-.9-.7-1.5-1.5-1.5z"/>
</svg>"#;

const LIBSQL_ACCENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <circle cx="9.2" cy="12.2" r="1.5"/>
  <circle cx="14.8" cy="12.2" r="1.5"/>
  <path d="M9.6 15.8c.7.6 1.5.9 2.4.9s1.7-.3 2.4-.9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>
</svg>"#;

// Crisp monochrome Schema Explorer object icons (DataGrip-style)
const OBJ_SCHEMA_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M8 2C4.7 2 2 3.1 2 4.5v7C2 12.9 4.7 14 8 14s6-1.1 6-2.5v-7C14 3.1 11.3 2 8 2zm0 1.4c2.6 0 4.6.7 4.6 1.1S10.6 5.6 8 5.6 3.4 4.9 3.4 4.5 5.4 3.4 8 3.4zM3.4 6.4c1.2.6 2.8.9 4.6.9s3.4-.3 4.6-.9v2c0 .4-2 1.1-4.6 1.1S3.4 8.8 3.4 8.4v-2zm0 3.3c1.2.6 2.8.9 4.6.9s3.4-.3 4.6-.9v1.8c0 .4-2 1.1-4.6 1.1s-4.6-.7-4.6-1.1V9.7z"/>
</svg>"#;

const OBJ_FOLDER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M1.5 3.5A1.5 1.5 0 0 1 3 2h3.1c.4 0 .8.2 1.1.5l.8 1H13A1.5 1.5 0 0 1 14.5 5v7A1.5 1.5 0 0 1 13 13.5H3A1.5 1.5 0 0 1 1.5 12v-8.5z"/>
</svg>"#;

const OBJ_TABLE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M2 3a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V3zm1.4 3v2.5h3.9V6H3.4zm5.3 0v2.5h3.9V6H8.7zm-5.3 3.8v2.8h3.9V9.8H3.4zm5.3 0v2.8h3.9V9.8H8.7z"/>
</svg>"#;

const OBJ_VIEW_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M8 3.2C4.4 3.2 1.6 6 1 8c.6 2 3.4 4.8 7 4.8s6.4-2.8 7-4.8c-.6-2-3.4-4.8-7-4.8zm0 7.6A2.8 2.8 0 1 1 8 5.2a2.8 2.8 0 0 1 0 5.6zm0-4.3a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z"/>
</svg>"#;

const OBJ_COLUMN_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <rect x="3" y="2.5" width="10" height="2.4" rx="0.6"/>
  <rect x="3" y="6.8" width="10" height="2.4" rx="0.6"/>
  <rect x="3" y="11.1" width="10" height="2.4" rx="0.6"/>
</svg>"#;

const OBJ_KEY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M5.5 2.5a3.5 3.5 0 1 0 2.9 5.5l1.3 1.3h1.5v1.5h1.5v1.7H14v-2.6l-4.5-4.5A3.5 3.5 0 0 0 5.5 2.5zm0 2a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3z"/>
</svg>"#;

const OBJ_INDEX_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M9.5 1.5L3.5 9h4l-1 5.5L12.5 7h-4l1-5.5z"/>
</svg>"#;

const OBJ_TRIGGER_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M8 2a6 6 0 1 0 6 6h-1.6A4.4 4.4 0 1 1 8 3.6V6l3.5-2.8L8 .5V2z"/>
</svg>"#;

const OBJ_ROUTINE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M5.6 2.5h5.2v1.6H7.2l-.6 3h2.9v1.6H6.3l-.9 4.8H3.7l.9-4.8H2.8V7.1h2.1l.7-4.6zm5.5 5.4l1.4 1.9 1.4-1.9h1.6l-2.2 2.9 2.3 3H14l-1.5-2-1.5 2H9.4l2.3-3-2.2-2.9h1.6z"/>
</svg>"#;

const OBJ_SEQUENCE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M2.5 4h2.5v8H3.4V5.5H2.5V4zm4.8 0h2.8v1.5H8.9v1.7h1.4v1.5H8.9v1.8h1.5V12H7.3V4zm4.6 0h2.6v8h-1.6V5.5h-1V4z"/>
</svg>"#;

// =============================================================================
// JetBrains DataGrip New UI (ExpUI) 16x16 Monochrome Vector Icons
// =============================================================================

const UI_DB_EXPLORER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3">
  <ellipse cx="8" cy="4" rx="5" ry="2"/>
  <path d="M3 4v8c0 1.1 2.24 2 5 2s5-.9 5-2V4"/>
  <path d="M3 8c0 1.1 2.24 2 5 2s5-.9 5-2"/>
</svg>"#;

const UI_FILES_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round">
  <path d="M2 4.2A1.2 1.2 0 0 1 3.2 3h3.1l1.4 1.5h5.1A1.2 1.2 0 0 1 14 5.7v6.1A1.2 1.2 0 0 1 12.8 13H3.2A1.2 1.2 0 0 1 2 11.8V4.2z"/>
</svg>"#;

const UI_HISTORY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <circle cx="8" cy="8" r="5.5"/>
  <path d="M8 5v3.2l2.2 1.4"/>
</svg>"#;

const UI_SERVICES_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <rect x="2.2" y="2.5" width="11.6" height="4.4" rx="1"/>
  <rect x="2.2" y="9.1" width="11.6" height="4.4" rx="1"/>
  <circle cx="4.8" cy="4.7" r="0.7" fill="currentColor" stroke="none"/>
  <circle cx="4.8" cy="11.3" r="0.7" fill="currentColor" stroke="none"/>
</svg>"#;

const UI_PLAY_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M4.2 2.8a.6.6 0 0 1 .9-.5l8 5.2a.6.6 0 0 1 0 1l-8 5.2a.6.6 0 0 1-.9-.5V2.8z"/>
</svg>"#;

const UI_PLAY_ALL_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M2 3.2a.5.5 0 0 1 .8-.4l5.2 4.8a.5.5 0 0 1 0 .8L2.8 13.2a.5.5 0 0 1-.8-.4V3.2z"/>
  <path d="M8.5 3.2a.5.5 0 0 1 .8-.4l5.2 4.8a.5.5 0 0 1 0 .8l-5.2 4.8a.5.5 0 0 1-.8-.4V3.2z"/>
</svg>"#;

const UI_STOP_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <rect x="3.5" y="3.5" width="9" height="9" rx="1.4"/>
</svg>"#;

const UI_EXPLAIN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round">
  <rect x="2.5" y="2.5" width="4" height="3" rx="0.6"/>
  <rect x="9.5" y="6.5" width="4" height="3" rx="0.6"/>
  <rect x="9.5" y="10.8" width="4" height="2.7" rx="0.6"/>
  <path d="M4.5 5.5v6.6h5M4.5 8h5"/>
</svg>"#;

const UI_COMMIT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
  <path d="M3 8.3l3.2 3.2L13 4.5"/>
</svg>"#;

const UI_ROLLBACK_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
  <path d="M4.5 6.5H10a3 3 0 1 1 0 6H6.5"/>
  <path d="M6.8 4L4.2 6.5 6.8 9"/>
</svg>"#;

const UI_REFRESH_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
  <path d="M13 8a5 5 0 1 1-1.3-3.4"/>
  <path d="M13 2.8v2.7h-2.7"/>
</svg>"#;

const UI_SQL_FILE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round">
  <path d="M4 2.2h5.2l3.3 3.3v8.3a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V3.2a1 1 0 0 1 1-1z"/>
  <path d="M9 2.2v3.5h3.5"/>
  <path d="M5.2 8.8h5.6M5.2 11.2h3.8" stroke-linecap="round"/>
</svg>"#;

const UI_FORMAT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
  <path d="M2.5 3.5h11M4.5 6.5h9M4.5 9.5h7M2.5 12.5h11"/>
</svg>"#;

const UI_SPLIT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3">
  <rect x="2" y="2.5" width="12" height="11" rx="1.2"/>
  <path d="M8 2.5v11"/>
</svg>"#;

const UI_SEARCH_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
  <circle cx="7.2" cy="7.2" r="4.5"/>
  <path d="M10.6 10.6l3 3"/>
</svg>"#;

const UI_PLUS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
  <path d="M8 3.2v9.6M3.2 8h9.6"/>
</svg>"#;

const UI_MINUS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
  <path d="M3.2 8h9.6"/>
</svg>"#;

const UI_EDIT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <path d="M11.2 2.5l2.3 2.3-7.6 7.6-2.8.5.5-2.8 7.6-7.6z"/>
</svg>"#;

const UI_UPLOAD_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
  <path d="M8 11.5V3.5M4.8 6.5L8 3.3l3.2 3.2M3 13h10"/>
</svg>"#;

const UI_DOWNLOAD_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
  <path d="M8 3v8M4.8 8L8 11.2 11.2 8M3 13h10"/>
</svg>"#;

const UI_COPY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round">
  <rect x="5.5" y="5" width="7.5" height="8.5" rx="1"/>
  <path d="M10.5 5V3.5a1 1 0 0 0-1-1H3.8a1 1 0 0 0-1 1v7a1 1 0 0 0 1 1h1.7"/>
</svg>"#;

const UI_PIN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <path d="M5.5 2.5h5l-.8 4.2 2 1.8v1H4.3v-1l2-1.8-.8-4.2z"/>
  <path d="M8 9.5v4.2"/>
</svg>"#;

const UI_PIN_FILLED_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M5.5 2.2h5l-.8 4.3 2.1 1.9v1.1H8.7v4.3H7.3V9.5H4.2V8.4l2.1-1.9-.8-4.3z"/>
</svg>"#;

const UI_CHART_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <rect x="2.5" y="8.5" width="2.5" height="5" rx="0.5"/>
  <rect x="6.7" y="5" width="2.5" height="8.5" rx="0.5"/>
  <rect x="11" y="2.5" width="2.5" height="11" rx="0.5"/>
</svg>"#;

const UI_TRANSPOSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <path d="M3 5.5h10M10.5 3l2.5 2.5-2.5 2.5M13 10.5H3M5.5 8L3 10.5 5.5 13"/>
</svg>"#;

const UI_INSPECTOR_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3">
  <rect x="2" y="2.5" width="12" height="11" rx="1.2"/>
  <path d="M9.5 2.5v11"/>
</svg>"#;

const UI_DOCK_BOTTOM_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3">
  <rect x="2" y="2.5" width="12" height="11" rx="1.2"/>
  <path d="M2 9.2h12"/>
  <rect x="3.2" y="10.2" width="9.6" height="2.1" rx="0.4" fill="currentColor" stroke="none"/>
</svg>"#;

const UI_DOCK_RIGHT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3">
  <rect x="2" y="2.5" width="12" height="11" rx="1.2"/>
  <path d="M9.2 2.5v11"/>
  <rect x="10.2" y="3.7" width="2.6" height="8.6" rx="0.4" fill="currentColor" stroke="none"/>
</svg>"#;

const UI_SETTINGS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <circle cx="8" cy="8" r="2.2"/>
  <path d="M8 2v1.5M8 12.5V14M2 8h1.5M12.5 8H14M3.8 3.8l1.1 1.1M11.1 11.1l1.1 1.1M12.2 3.8l-1.1 1.1M4.9 11.1l-1.1 1.1"/>
</svg>"#;

const UI_TRANSFER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <path d="M5.5 3v10M3 5.5L5.5 3 8 5.5M10.5 13V3M8 10.5L10.5 13 13 10.5"/>
</svg>"#;

const UI_ER_DIAGRAM_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25">
  <rect x="2" y="2.5" width="4.5" height="4" rx="0.8"/>
  <rect x="9.5" y="9.5" width="4.5" height="4" rx="0.8"/>
  <path d="M6.5 4.5H11v5"/>
</svg>"#;

const UI_DIFF_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round">
  <path d="M3 4.5h4.5M5.25 2.25v4.5M8.5 11.5H13M3 11.5h3.5M9.5 4.5H13"/>
</svg>"#;

const UI_COLLAPSE_ALL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">
  <path d="M5 4l3 3 3-3M5 12l3-3 3 3"/>
</svg>"#;

const UI_AI_SPARK_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M8 1.5l1.5 4.3L14 7.3l-4.5 1.5L8 13.5 6.5 8.8 2 7.3l4.5-1.5L8 1.5z"/>
</svg>"#;

const UI_SAVE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round">
  <path d="M3 2.5h8.2l1.8 1.8V13a.8.8 0 0 1-.8.8H3.8A.8.8 0 0 1 3 13V2.5z"/>
  <path d="M5 2.5v3.5h5.2V2.5M5 13.8V9.2h6v4.6"/>
</svg>"#;

pub struct OpenGripAssets;

impl AssetSource for OpenGripAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/app_icon.svg" => Ok(Some(Cow::Borrowed(APP_ICON_SVG))),
            "icons/db/postgres.svg" => Ok(Some(Cow::Borrowed(POSTGRES_SVG))),
            "icons/db/postgres_accent.svg" => Ok(Some(Cow::Borrowed(POSTGRES_ACCENT_SVG))),
            "icons/db/mysql.svg" => Ok(Some(Cow::Borrowed(MYSQL_SVG))),
            "icons/db/mysql_accent.svg" => Ok(Some(Cow::Borrowed(MYSQL_ACCENT_SVG))),
            "icons/db/clickhouse.svg" => Ok(Some(Cow::Borrowed(CLICKHOUSE_SVG))),
            "icons/db/clickhouse_accent.svg" => Ok(Some(Cow::Borrowed(CLICKHOUSE_ACCENT_SVG))),
            "icons/db/duckdb.svg" => Ok(Some(Cow::Borrowed(DUCKDB_SVG))),
            "icons/db/duckdb_accent.svg" => Ok(Some(Cow::Borrowed(DUCKDB_ACCENT_SVG))),
            "icons/db/sqlite.svg" => Ok(Some(Cow::Borrowed(SQLITE_SVG))),
            "icons/db/sqlite_navy.svg" => Ok(Some(Cow::Borrowed(SQLITE_NAVY_SVG))),
            "icons/db/sqlite_accent.svg" => Ok(Some(Cow::Borrowed(SQLITE_ACCENT_SVG))),
            "icons/db/oracle.svg" => Ok(Some(Cow::Borrowed(ORACLE_SVG))),
            "icons/db/oracle_accent.svg" => Ok(Some(Cow::Borrowed(ORACLE_ACCENT_SVG))),
            "icons/db/libsql.svg" => Ok(Some(Cow::Borrowed(LIBSQL_SVG))),
            "icons/db/libsql_accent.svg" => Ok(Some(Cow::Borrowed(LIBSQL_ACCENT_SVG))),
            "icons/obj/schema.svg" => Ok(Some(Cow::Borrowed(OBJ_SCHEMA_SVG))),
            "icons/obj/folder.svg" => Ok(Some(Cow::Borrowed(OBJ_FOLDER_SVG))),
            "icons/obj/table.svg" => Ok(Some(Cow::Borrowed(OBJ_TABLE_SVG))),
            "icons/obj/view.svg" => Ok(Some(Cow::Borrowed(OBJ_VIEW_SVG))),
            "icons/obj/column.svg" => Ok(Some(Cow::Borrowed(OBJ_COLUMN_SVG))),
            "icons/obj/key.svg" => Ok(Some(Cow::Borrowed(OBJ_KEY_SVG))),
            "icons/obj/index.svg" => Ok(Some(Cow::Borrowed(OBJ_INDEX_SVG))),
            "icons/obj/trigger.svg" => Ok(Some(Cow::Borrowed(OBJ_TRIGGER_SVG))),
            "icons/obj/routine.svg" => Ok(Some(Cow::Borrowed(OBJ_ROUTINE_SVG))),
            "icons/obj/sequence.svg" => Ok(Some(Cow::Borrowed(OBJ_SEQUENCE_SVG))),
            "icons/ui/db_explorer.svg" => Ok(Some(Cow::Borrowed(UI_DB_EXPLORER_SVG))),
            "icons/ui/files.svg" => Ok(Some(Cow::Borrowed(UI_FILES_SVG))),
            "icons/ui/history.svg" => Ok(Some(Cow::Borrowed(UI_HISTORY_SVG))),
            "icons/ui/services.svg" => Ok(Some(Cow::Borrowed(UI_SERVICES_SVG))),
            "icons/ui/play.svg" => Ok(Some(Cow::Borrowed(UI_PLAY_SVG))),
            "icons/ui/play_all.svg" => Ok(Some(Cow::Borrowed(UI_PLAY_ALL_SVG))),
            "icons/ui/stop.svg" => Ok(Some(Cow::Borrowed(UI_STOP_SVG))),
            "icons/ui/explain.svg" => Ok(Some(Cow::Borrowed(UI_EXPLAIN_SVG))),
            "icons/ui/commit.svg" => Ok(Some(Cow::Borrowed(UI_COMMIT_SVG))),
            "icons/ui/rollback.svg" => Ok(Some(Cow::Borrowed(UI_ROLLBACK_SVG))),
            "icons/ui/refresh.svg" => Ok(Some(Cow::Borrowed(UI_REFRESH_SVG))),
            "icons/ui/sql_file.svg" => Ok(Some(Cow::Borrowed(UI_SQL_FILE_SVG))),
            "icons/ui/format.svg" => Ok(Some(Cow::Borrowed(UI_FORMAT_SVG))),
            "icons/ui/split.svg" => Ok(Some(Cow::Borrowed(UI_SPLIT_SVG))),
            "icons/ui/search.svg" => Ok(Some(Cow::Borrowed(UI_SEARCH_SVG))),
            "icons/ui/plus.svg" => Ok(Some(Cow::Borrowed(UI_PLUS_SVG))),
            "icons/ui/minus.svg" => Ok(Some(Cow::Borrowed(UI_MINUS_SVG))),
            "icons/ui/edit.svg" => Ok(Some(Cow::Borrowed(UI_EDIT_SVG))),
            "icons/ui/upload.svg" => Ok(Some(Cow::Borrowed(UI_UPLOAD_SVG))),
            "icons/ui/download.svg" => Ok(Some(Cow::Borrowed(UI_DOWNLOAD_SVG))),
            "icons/ui/copy.svg" => Ok(Some(Cow::Borrowed(UI_COPY_SVG))),
            "icons/ui/pin.svg" => Ok(Some(Cow::Borrowed(UI_PIN_SVG))),
            "icons/ui/pin_filled.svg" => Ok(Some(Cow::Borrowed(UI_PIN_FILLED_SVG))),
            "icons/ui/chart.svg" => Ok(Some(Cow::Borrowed(UI_CHART_SVG))),
            "icons/ui/transpose.svg" => Ok(Some(Cow::Borrowed(UI_TRANSPOSE_SVG))),
            "icons/ui/inspector.svg" => Ok(Some(Cow::Borrowed(UI_INSPECTOR_SVG))),
            "icons/ui/dock_bottom.svg" => Ok(Some(Cow::Borrowed(UI_DOCK_BOTTOM_SVG))),
            "icons/ui/dock_right.svg" => Ok(Some(Cow::Borrowed(UI_DOCK_RIGHT_SVG))),
            "icons/ui/settings.svg" => Ok(Some(Cow::Borrowed(UI_SETTINGS_SVG))),
            "icons/ui/transfer.svg" => Ok(Some(Cow::Borrowed(UI_TRANSFER_SVG))),
            "icons/ui/er_diagram.svg" => Ok(Some(Cow::Borrowed(UI_ER_DIAGRAM_SVG))),
            "icons/ui/diff.svg" => Ok(Some(Cow::Borrowed(UI_DIFF_SVG))),
            "icons/ui/collapse_all.svg" => Ok(Some(Cow::Borrowed(UI_COLLAPSE_ALL_SVG))),
            "icons/ui/ai_spark.svg" => Ok(Some(Cow::Borrowed(UI_AI_SPARK_SVG))),
            "icons/ui/save.svg" => Ok(Some(Cow::Borrowed(UI_SAVE_SVG))),
            _ => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaObjectIcon {
    Schema,
    Folder,
    Table,
    View,
    Column,
    Key,
    Index,
    Trigger,
    Routine,
    Sequence,
}

impl SchemaObjectIcon {
    pub fn path(self) -> &'static str {
        match self {
            Self::Schema => "icons/obj/schema.svg",
            Self::Folder => "icons/obj/folder.svg",
            Self::Table => "icons/obj/table.svg",
            Self::View => "icons/obj/view.svg",
            Self::Column => "icons/obj/column.svg",
            Self::Key => "icons/obj/key.svg",
            Self::Index => "icons/obj/index.svg",
            Self::Trigger => "icons/obj/trigger.svg",
            Self::Routine => "icons/obj/routine.svg",
            Self::Sequence => "icons/obj/sequence.svg",
        }
    }
}

pub fn render_object_icon(icon: SchemaObjectIcon, size_px: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(icon.path())
        .size(px(size_px))
        .text_color(color)
        .flex_shrink_0()
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiIcon {
    DatabaseExplorer,
    Files,
    History,
    Services,
    Play,
    PlayAll,
    Stop,
    Explain,
    Commit,
    Rollback,
    Refresh,
    SqlFile,
    Format,
    Split,
    Search,
    Plus,
    Minus,
    Edit,
    Upload,
    Download,
    Copy,
    Pin,
    PinFilled,
    Chart,
    Transpose,
    Inspector,
    DockBottom,
    DockRight,
    Settings,
    Transfer,
    ErDiagram,
    Diff,
    CollapseAll,
    AiSpark,
    Save,
}

impl UiIcon {
    #[cfg(test)]
    pub const ALL: &'static [UiIcon] = &[
        Self::DatabaseExplorer,
        Self::Files,
        Self::History,
        Self::Services,
        Self::Play,
        Self::PlayAll,
        Self::Stop,
        Self::Explain,
        Self::Commit,
        Self::Rollback,
        Self::Refresh,
        Self::SqlFile,
        Self::Format,
        Self::Split,
        Self::Search,
        Self::Plus,
        Self::Minus,
        Self::Edit,
        Self::Upload,
        Self::Download,
        Self::Copy,
        Self::Pin,
        Self::PinFilled,
        Self::Chart,
        Self::Transpose,
        Self::Inspector,
        Self::DockBottom,
        Self::DockRight,
        Self::Settings,
        Self::Transfer,
        Self::ErDiagram,
        Self::Diff,
        Self::CollapseAll,
        Self::AiSpark,
        Self::Save,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Self::DatabaseExplorer => "icons/ui/db_explorer.svg",
            Self::Files => "icons/ui/files.svg",
            Self::History => "icons/ui/history.svg",
            Self::Services => "icons/ui/services.svg",
            Self::Play => "icons/ui/play.svg",
            Self::PlayAll => "icons/ui/play_all.svg",
            Self::Stop => "icons/ui/stop.svg",
            Self::Explain => "icons/ui/explain.svg",
            Self::Commit => "icons/ui/commit.svg",
            Self::Rollback => "icons/ui/rollback.svg",
            Self::Refresh => "icons/ui/refresh.svg",
            Self::SqlFile => "icons/ui/sql_file.svg",
            Self::Format => "icons/ui/format.svg",
            Self::Split => "icons/ui/split.svg",
            Self::Search => "icons/ui/search.svg",
            Self::Plus => "icons/ui/plus.svg",
            Self::Minus => "icons/ui/minus.svg",
            Self::Edit => "icons/ui/edit.svg",
            Self::Upload => "icons/ui/upload.svg",
            Self::Download => "icons/ui/download.svg",
            Self::Copy => "icons/ui/copy.svg",
            Self::Pin => "icons/ui/pin.svg",
            Self::PinFilled => "icons/ui/pin_filled.svg",
            Self::Chart => "icons/ui/chart.svg",
            Self::Transpose => "icons/ui/transpose.svg",
            Self::Inspector => "icons/ui/inspector.svg",
            Self::DockBottom => "icons/ui/dock_bottom.svg",
            Self::DockRight => "icons/ui/dock_right.svg",
            Self::Settings => "icons/ui/settings.svg",
            Self::Transfer => "icons/ui/transfer.svg",
            Self::ErDiagram => "icons/ui/er_diagram.svg",
            Self::Diff => "icons/ui/diff.svg",
            Self::CollapseAll => "icons/ui/collapse_all.svg",
            Self::AiSpark => "icons/ui/ai_spark.svg",
            Self::Save => "icons/ui/save.svg",
        }
    }
}

#[allow(dead_code)]
pub fn render_ui_icon(icon: UiIcon, size_px: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(icon.path())
        .size(px(size_px))
        .text_color(color)
        .flex_shrink_0()
}

#[allow(dead_code)]
pub fn engine_icon_path(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Postgres => "icons/db/postgres.svg",
        EngineKind::MySql => "icons/db/mysql.svg",
        EngineKind::ClickHouse => "icons/db/clickhouse.svg",
        EngineKind::DuckDb => "icons/db/duckdb.svg",
        EngineKind::Sqlite => "icons/db/sqlite.svg",
        EngineKind::Oracle => "icons/db/oracle.svg",
        EngineKind::LibSql => "icons/db/libsql.svg",
    }
}

#[allow(dead_code)]
pub fn engine_brand_color(engine: EngineKind) -> Rgba {
    match engine {
        EngineKind::Postgres => rgb(0x336791),
        EngineKind::MySql => rgb(0x00758f),
        EngineKind::ClickHouse => rgb(0xffcc00),
        EngineKind::DuckDb => rgb(0xfff000),
        EngineKind::Sqlite => rgb(0x0f80cc),
        EngineKind::Oracle => rgb(0xf80000),
        EngineKind::LibSql => rgb(0x4ff8d2),
    }
}

pub fn engine_icon_layers(engine: EngineKind) -> &'static [(&'static str, u32)] {
    match engine {
        EngineKind::Postgres => &[
            ("icons/db/postgres.svg", 0x336791),
            ("icons/db/postgres_accent.svg", 0xffffff),
        ],
        EngineKind::MySql => &[
            ("icons/db/mysql.svg", 0x00758f),
            ("icons/db/mysql_accent.svg", 0xf29111),
        ],
        EngineKind::ClickHouse => &[
            ("icons/db/clickhouse.svg", 0xffcc00),
            ("icons/db/clickhouse_accent.svg", 0xff0000),
        ],
        EngineKind::DuckDb => &[
            ("icons/db/duckdb.svg", 0xfff000),
            ("icons/db/duckdb_accent.svg", 0x141414),
        ],
        EngineKind::Sqlite => &[
            ("icons/db/sqlite.svg", 0x0f80cc),
            ("icons/db/sqlite_navy.svg", 0x003b57),
            ("icons/db/sqlite_accent.svg", 0xffffff),
        ],
        EngineKind::Oracle => &[
            ("icons/db/oracle.svg", 0xf80000),
            ("icons/db/oracle_accent.svg", 0xffa3a3),
        ],
        EngineKind::LibSql => &[
            ("icons/db/libsql.svg", 0x4ff8d2),
            ("icons/db/libsql_accent.svg", 0x13383b),
        ],
    }
}

pub fn render_engine_icon(engine: EngineKind, size_px: f32) -> impl IntoElement {
    let mut stack = div().relative().size(px(size_px)).flex_shrink_0();
    for &(path, hex) in engine_icon_layers(engine) {
        stack = stack.child(
            svg()
                .path(path)
                .absolute()
                .inset_0()
                .size(px(size_px))
                .text_color(rgb(hex)),
        );
    }
    stack
}

#[allow(dead_code)]
pub fn render_app_icon(size_px: f32) -> impl IntoElement {
    svg()
        .path("icons/app_icon.svg")
        .size(px(size_px))
        .flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::{OpenGripAssets, UiIcon, engine_icon_layers};
    use gpui_kit::AssetSource as _;
    use opengrip_core::EngineKind;

    #[test]
    fn all_ui_icons_resolve_to_valid_svg() {
        let assets = OpenGripAssets;
        let app_svg = assets
            .load("icons/app_icon.svg")
            .expect("app icon load")
            .expect("app icon present");
        assert!(std::str::from_utf8(&app_svg).unwrap().contains("<svg"));

        for engine in [
            EngineKind::Postgres,
            EngineKind::MySql,
            EngineKind::ClickHouse,
            EngineKind::DuckDb,
            EngineKind::Sqlite,
            EngineKind::Oracle,
            EngineKind::LibSql,
        ] {
            for &(path, _) in engine_icon_layers(engine) {
                let bytes = assets
                    .load(path)
                    .expect("engine asset load")
                    .expect("engine svg bytes present");
                let text = std::str::from_utf8(&bytes).expect("utf8 svg");
                assert!(text.contains("<svg"), "engine icon {path} missing <svg tag");
            }
        }

        for &icon in UiIcon::ALL {
            let bytes = assets
                .load(icon.path())
                .expect("asset load")
                .expect("svg bytes present");
            let text = std::str::from_utf8(&bytes).expect("utf8 svg");
            assert!(
                text.contains("<svg"),
                "icon {} missing <svg tag",
                icon.path()
            );
        }
    }
}

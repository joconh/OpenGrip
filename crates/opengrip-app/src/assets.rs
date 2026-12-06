use gpui_kit::*;
use opengrip_core::EngineKind;
use std::borrow::Cow;

// Clean minimalist monochrome vector SVGs tinted with each database's signature brand color.
const POSTGRES_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M12 2.5C7.8 2.5 4.8 5.2 4.8 9.2c0 2.5 1.1 4.6 2.8 5.9.5.4.8 1 .8 1.6v2.1c0 1.2.9 2.2 2.1 2.2 1 0 1.8-.7 2-1.7l.4-2.1h1.3c2.7 0 4.8-1.9 5.3-4.6.2-1 .3-2.1.3-3.4 0-4-3-6.7-7.8-6.7zm-2.3 7.6a1.1 1.1 0 1 1 0-2.2 1.1 1.1 0 0 1 0 2.2zm5.6 4.7c-.6.4-1.4.6-2.3.6h-1.8l-.6 3.2c-.1.4-.4.6-.7.6-.4 0-.7-.3-.7-.7v-2.4c0-.9-.5-1.8-1.2-2.3-1.2-.9-1.8-2.3-1.8-4.2 0-2.9 2.2-4.8 5.8-4.8 3.5 0 5.5 1.9 5.5 4.8 0 2.4-.8 4.2-2.2 5.2z"/>
</svg>"#;

const MYSQL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M20.5 18.2c-1.8-.9-3.6-1.1-5.1-.8-1.1.2-2 .7-2.8.5-.9-.2-1.5-1.1-1.8-2.2-.4-1.5-.1-3.3.7-4.8.7-1.4 1.9-2.5 3.3-3.1-.5-1.4-1.7-2.5-3.4-2.9-2.2-.5-4.7.4-6.4 2.3-1.8 2-2.6 4.8-2.1 7.6.3 1.7 1.1 3.3 2.3 4.5.4.4 1 .4 1.4 0 .4-.4.4-1 0-1.4-.9-.9-1.5-2.1-1.7-3.4-.4-2.2.2-4.4 1.6-5.9 1.2-1.3 2.9-2 4.4-1.6.7.2 1.2.5 1.5 1-1.3 1-2.3 2.3-2.9 3.8-.9 2-1.1 4.2-.6 6.1.5 1.9 1.8 3.3 3.5 3.7 1.3.3 2.6-.1 3.7-.4 1.1-.3 2.4-.1 3.7.5.5.2 1.1 0 1.3-.5.2-.5 0-1.1-.6-1.4z"/>
  <circle cx="9.2" cy="9.2" r="1.1"/>
</svg>"#;

const CLICKHOUSE_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <rect x="2.5" y="4" width="2.8" height="16" rx="0.8"/>
  <rect x="7" y="4" width="2.8" height="16" rx="0.8"/>
  <rect x="11.5" y="4" width="2.8" height="16" rx="0.8"/>
  <rect x="16" y="4" width="2.8" height="16" rx="0.8"/>
  <rect x="20.2" y="9.2" width="2.3" height="5.6" rx="0.8"/>
</svg>"#;

const DUCKDB_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm-2.2 13.8a3.8 3.8 0 1 1 0-7.6 3.8 3.8 0 0 1 0 7.6zm7.7-2.2h-2.9v-3.2h2.9c.9 0 1.6.7 1.6 1.6s-.7 1.6-1.6 1.6z"/>
</svg>"#;

const SQLITE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M12 3C7.03 3 3 4.79 3 7v10c0 2.21 4.03 4 9 4s9-1.79 9-4V7c0-2.21-4.03-4-9-4zm0 2c4.14 0 7 1.25 7 2s-2.86 2-7 2-7-1.25-7-2 2.86-2 7-2zm0 14c-4.14 0-7-1.25-7-2v-2.4c1.66 1.01 4.19 1.65 7 1.65s5.34-.64 7-1.65V17c0 .75-2.86 2-7 2zm0-4.75c-4.14 0-7-1.25-7-2v-2.4C6.66 10.86 9.19 11.5 12 11.5s5.34-.64 7-1.65v2.4c0 .75-2.86 2-7 2z"/>
</svg>"#;

const ORACLE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M7.5 6.5h9a5.5 5.5 0 0 1 0 11h-9a5.5 5.5 0 0 1 0-11zm0 2.7a2.8 2.8 0 0 0 0 5.6h9a2.8 2.8 0 0 0 0-5.6h-9z"/>
</svg>"#;

const LIBSQL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M12 2.5L4 6.5v6c0 4.6 3.4 8.2 8 9 4.6-.8 8-4.4 8-9v-6l-8-4zm0 3l5 2.5v4.4c0 3-2.1 5.4-5 6.1-2.9-.7-5-3.1-5-6.1V8l5-2.5z"/>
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

pub struct OpenGripAssets;

impl AssetSource for OpenGripAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/db/postgres.svg" => Ok(Some(Cow::Borrowed(POSTGRES_SVG))),
            "icons/db/mysql.svg" => Ok(Some(Cow::Borrowed(MYSQL_SVG))),
            "icons/db/clickhouse.svg" => Ok(Some(Cow::Borrowed(CLICKHOUSE_SVG))),
            "icons/db/duckdb.svg" => Ok(Some(Cow::Borrowed(DUCKDB_SVG))),
            "icons/db/sqlite.svg" => Ok(Some(Cow::Borrowed(SQLITE_SVG))),
            "icons/db/oracle.svg" => Ok(Some(Cow::Borrowed(ORACLE_SVG))),
            "icons/db/libsql.svg" => Ok(Some(Cow::Borrowed(LIBSQL_SVG))),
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

pub fn engine_brand_color(engine: EngineKind) -> Rgba {
    match engine {
        EngineKind::Postgres => rgb(0x4f8cc9),
        EngineKind::MySql => rgb(0x3ba4c4),
        EngineKind::ClickHouse => rgb(0xfacc15),
        EngineKind::DuckDb => rgb(0xf5c518),
        EngineKind::Sqlite => rgb(0x52b0e8),
        EngineKind::Oracle => rgb(0xf8333c),
        EngineKind::LibSql => rgb(0x4ff8d2),
    }
}

pub fn render_engine_icon(engine: EngineKind, size_px: f32) -> impl IntoElement {
    svg()
        .path(engine_icon_path(engine))
        .size(px(size_px))
        .text_color(engine_brand_color(engine))
        .flex_shrink_0()
}

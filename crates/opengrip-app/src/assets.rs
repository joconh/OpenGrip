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
            _ => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

pub fn engine_icon_path(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Postgres => "icons/db/postgres.svg",
        EngineKind::MySql => "icons/db/mysql.svg",
        EngineKind::ClickHouse => "icons/db/clickhouse.svg",
        EngineKind::DuckDb => "icons/db/duckdb.svg",
        EngineKind::Sqlite => "icons/db/sqlite.svg",
        EngineKind::Oracle => "icons/db/oracle.svg",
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
    }
}

pub fn render_engine_icon(engine: EngineKind, size_px: f32) -> impl IntoElement {
    svg()
        .path(engine_icon_path(engine))
        .size(px(size_px))
        .text_color(engine_brand_color(engine))
        .flex_shrink_0()
}

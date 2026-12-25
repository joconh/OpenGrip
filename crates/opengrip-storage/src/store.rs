use crate::history::{AiHistoryEntry, NewAiHistoryEntry, NewHistoryEntry, QueryHistoryEntry};
use crate::keychain::{
    MemorySecretStore, PasswordStorageBackend, SecretStore, default_secret_store_in_dir,
};
use anyhow::{Context, Result};
use chrono::Utc;
use opengrip_core::{ConnectionConfig, ConnectionTarget, EngineKind, SchemaInfo, SshAuth};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS saved_connections (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    folder TEXT,
    engine TEXT NOT NULL,
    config_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS query_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    connection_id TEXT NOT NULL,
    connection_name TEXT NOT NULL,
    engine TEXT NOT NULL,
    sql TEXT NOT NULL,
    elapsed_ms INTEGER NOT NULL,
    row_count INTEGER,
    succeeded INTEGER NOT NULL,
    error_message TEXT,
    executed_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_query_history_executed_at
    ON query_history (executed_at DESC);

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS saved_consoles (
    id TEXT PRIMARY KEY,
    connection_id TEXT NOT NULL,
    title TEXT NOT NULL,
    sql TEXT NOT NULL,
    file_path TEXT,
    position INTEGER NOT NULL,
    is_active INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_saved_consoles_conn
    ON saved_consoles (connection_id, position ASC);

CREATE TABLE IF NOT EXISTS ai_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    connection_name TEXT NOT NULL,
    engine TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    prompt TEXT NOT NULL,
    response TEXT NOT NULL,
    extracted_sql TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_ai_history_created_at
    ON ai_history (created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS connection_metadata_cache (
    connection_id TEXT PRIMARY KEY,
    databases_json TEXT NOT NULL,
    active_database TEXT,
    schemas_by_db_json TEXT NOT NULL,
    active_schema TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS er_node_positions (
    connection_id TEXT NOT NULL,
    table_key TEXT NOT NULL,
    x REAL NOT NULL,
    y REAL NOT NULL,
    PRIMARY KEY (connection_id, table_key)
);

CREATE TABLE IF NOT EXISTS saved_snippets (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    folder TEXT,
    tags TEXT NOT NULL DEFAULT '',
    engine TEXT,
    sql TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

fn migrate_schema(conn: &Connection) -> Result<()> {
    let mut existing = std::collections::HashSet::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(saved_consoles)")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for col in rows {
            existing.insert(col?.to_ascii_lowercase());
        }
    }
    let additions = [
        (
            "tab_kind",
            "ALTER TABLE saved_consoles ADD COLUMN tab_kind TEXT NOT NULL DEFAULT 'console'",
        ),
        (
            "table_schema",
            "ALTER TABLE saved_consoles ADD COLUMN table_schema TEXT",
        ),
        (
            "table_name",
            "ALTER TABLE saved_consoles ADD COLUMN table_name TEXT",
        ),
        (
            "filter_where",
            "ALTER TABLE saved_consoles ADD COLUMN filter_where TEXT",
        ),
        (
            "filter_order",
            "ALTER TABLE saved_consoles ADD COLUMN filter_order TEXT",
        ),
        (
            "page_size",
            "ALTER TABLE saved_consoles ADD COLUMN page_size INTEGER NOT NULL DEFAULT 500",
        ),
        (
            "pinned",
            "ALTER TABLE saved_consoles ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "bound_schema",
            "ALTER TABLE saved_consoles ADD COLUMN bound_schema TEXT",
        ),
        (
            "cursor_offset",
            "ALTER TABLE saved_consoles ADD COLUMN cursor_offset INTEGER NOT NULL DEFAULT 0",
        ),
    ];
    for (col, ddl) in additions {
        if !existing.contains(col) {
            conn.execute_batch(ddl)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSnippet {
    pub id: Uuid,
    pub title: String,
    pub folder: Option<String>,
    pub tags: String,
    pub engine: Option<String>,
    pub sql: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct CachedConnectionMetadata {
    pub databases: Vec<String>,
    pub active_database: Option<String>,
    pub schemas_by_db: HashMap<String, Vec<SchemaInfo>>,
    pub active_schema: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedConsole {
    pub id: Uuid,
    pub connection_id: Uuid,
    pub title: String,
    pub sql: String,
    pub file_path: Option<PathBuf>,
    pub position: usize,
    pub is_active: bool,
    pub tab_kind: String,
    pub table_schema: Option<String>,
    pub table_name: Option<String>,
    pub filter_where: Option<String>,
    pub filter_order: Option<String>,
    pub page_size: usize,
    pub pinned: bool,
    pub bound_schema: Option<String>,
    pub cursor_offset: usize,
}

impl SavedConsole {
    pub fn console(
        id: Uuid,
        connection_id: Uuid,
        title: String,
        sql: String,
        file_path: Option<PathBuf>,
        position: usize,
        is_active: bool,
    ) -> Self {
        Self {
            id,
            connection_id,
            title,
            sql,
            file_path,
            position,
            is_active,
            tab_kind: "console".to_string(),
            table_schema: None,
            table_name: None,
            filter_where: None,
            filter_order: None,
            page_size: 500,
            pinned: false,
            bound_schema: None,
            cursor_offset: 0,
        }
    }
}

pub struct WorkspaceStore {
    conn: Mutex<Connection>,
    secrets: Arc<dyn SecretStore>,
    db_path: PathBuf,
}

impl WorkspaceStore {
    pub fn default_db_path() -> Result<PathBuf> {
        let base = dirs::data_dir()
            .or_else(dirs::config_dir)
            .ok_or_else(|| anyhow::anyhow!("Could not locate user data directory"))?;
        let dir = base.join("OpenGrip");
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create OpenGrip data dir at {}", dir.display()))?;
        Ok(dir.join("opengrip.db"))
    }

    pub fn open_default() -> Result<Self> {
        let path = Self::default_db_path()?;
        let data_dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let initial_secrets =
            default_secret_store_in_dir(&data_dir, PasswordStorageBackend::LocalVault);
        let store = Self::open_with_secrets(path, initial_secrets)?;
        if let Ok(Some(saved_mode)) = store.get_setting("password_storage_backend") {
            store
                .secrets
                .set_backend(PasswordStorageBackend::from_id(&saved_mode));
        }
        Ok(store)
    }

    pub fn password_storage_backend(&self) -> PasswordStorageBackend {
        self.secrets.backend()
    }

    pub fn set_password_storage_backend(&self, backend: PasswordStorageBackend) -> Result<()> {
        self.set_setting("password_storage_backend", backend.id())?;
        self.secrets.set_backend(backend);
        Ok(())
    }

    pub fn vault_path(&self) -> PathBuf {
        self.db_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("vault.enc")
    }

    pub fn open_with_secrets(
        path: impl AsRef<Path>,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self> {
        let db_path = path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&db_path)
            .with_context(|| format!("Failed to open workspace DB at {}", db_path.display()))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        conn.execute_batch(SCHEMA_SQL)?;
        migrate_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            secrets,
            db_path,
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA_SQL)?;
        migrate_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            secrets: Arc::new(MemorySecretStore::default()),
            db_path: PathBuf::from(":memory:"),
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn save_connection(&self, config: &ConnectionConfig) -> Result<()> {
        let redacted = config.redacted_for_storage();
        let json = serde_json::to_string(&redacted)?;
        let now = Utc::now().to_rfc3339();
        let engine = engine_to_str(config.engine());

        let db_account = db_secret_account(config.id);
        if let Some(pass) = config.db_password() {
            self.secrets.set_secret(&db_account, pass)?;
        } else {
            let _ = self.secrets.delete_secret(&db_account);
        }

        let ssh_account = ssh_secret_account(config.id);
        if let Some(ssh_secret) = config.ssh_secret() {
            self.secrets.set_secret(&ssh_account, ssh_secret)?;
        } else {
            let _ = self.secrets.delete_secret(&ssh_account);
        }

        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "INSERT INTO saved_connections (id, name, folder, engine, config_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                folder = excluded.folder,
                engine = excluded.engine,
                config_json = excluded.config_json,
                updated_at = excluded.updated_at",
            params![
                config.id.to_string(),
                config.name,
                config.folder,
                engine,
                json,
                now
            ],
        )?;
        Ok(())
    }

    /// Load all saved connections WITHOUT touching the secret store (zero Keychain reads on startup).
    pub fn list_connections_lazy(&self) -> Result<Vec<ConnectionConfig>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let mut stmt = guard.prepare(
            "SELECT config_json FROM saved_connections
             ORDER BY COALESCE(folder, ''), name ASC",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;

        let mut configs = Vec::new();
        for row in rows {
            let json = row?;
            let cfg: ConnectionConfig = serde_json::from_str(&json)?;
            configs.push(cfg);
        }
        Ok(configs)
    }

    pub fn list_connections(&self) -> Result<Vec<ConnectionConfig>> {
        let mut configs = self.list_connections_lazy()?;
        for cfg in &mut configs {
            self.hydrate_connection_secrets(cfg)?;
        }
        Ok(configs)
    }

    pub fn hydrate_connection_secrets(&self, cfg: &mut ConnectionConfig) -> Result<()> {
        self.hydrate_secrets(cfg)
    }

    pub fn delete_connection(&self, id: Uuid) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "DELETE FROM saved_connections WHERE id = ?1",
            params![id.to_string()],
        )?;
        guard.execute(
            "DELETE FROM query_history WHERE connection_id = ?1",
            params![id.to_string()],
        )?;
        guard.execute(
            "DELETE FROM saved_consoles WHERE connection_id = ?1",
            params![id.to_string()],
        )?;
        guard.execute(
            "DELETE FROM connection_metadata_cache WHERE connection_id = ?1",
            params![id.to_string()],
        )?;
        guard.execute(
            "DELETE FROM er_node_positions WHERE connection_id = ?1",
            params![id.to_string()],
        )?;
        let _ = self.secrets.delete_secret(&db_secret_account(id));
        let _ = self.secrets.delete_secret(&ssh_secret_account(id));
        Ok(())
    }

    pub fn record_history(&self, entry: &NewHistoryEntry) -> Result<i64> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let now = Utc::now().to_rfc3339();
        guard.execute(
            "INSERT INTO query_history
                (connection_id, connection_name, engine, sql, elapsed_ms, row_count, succeeded, error_message, executed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                entry.connection_id.to_string(),
                entry.connection_name,
                engine_to_str(entry.engine),
                entry.sql,
                entry.elapsed_ms as i64,
                entry.row_count.map(|n| n as i64),
                i64::from(entry.succeeded),
                entry.error_message,
                now,
            ],
        )?;
        Ok(guard.last_insert_rowid())
    }

    pub fn list_history(
        &self,
        connection_id: Option<Uuid>,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<QueryHistoryEntry>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;

        let filter = search.map(str::trim).filter(|s| !s.is_empty());
        let mut results = Vec::new();

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<QueryHistoryEntry> {
            let conn_id_str: String = row.get(1)?;
            let engine_str: String = row.get(3)?;
            Ok(QueryHistoryEntry {
                id: row.get(0)?,
                connection_id: Uuid::parse_str(&conn_id_str).unwrap_or_else(|_| Uuid::nil()),
                connection_name: row.get(2)?,
                engine: engine_from_str(&engine_str),
                sql: row.get(4)?,
                elapsed_ms: row.get::<_, i64>(5)?.max(0) as u64,
                row_count: row.get::<_, Option<i64>>(6)?.map(|n| n.max(0) as u64),
                succeeded: row.get::<_, i64>(7)? != 0,
                error_message: row.get(8)?,
                executed_at: row.get(9)?,
            })
        };

        match (connection_id, filter) {
            (Some(cid), Some(q)) => {
                let pattern = format!("%{q}%");
                let mut stmt = guard.prepare(
                    "SELECT id, connection_id, connection_name, engine, sql, elapsed_ms, row_count, succeeded, error_message, executed_at
                     FROM query_history
                     WHERE connection_id = ?1 AND (sql LIKE ?2 OR connection_name LIKE ?2)
                     ORDER BY id DESC
                     LIMIT ?3",
                )?;
                let rows =
                    stmt.query_map(params![cid.to_string(), pattern, limit as i64], map_row)?;
                for row in rows {
                    results.push(row?);
                }
            }
            (Some(cid), None) => {
                let mut stmt = guard.prepare(
                    "SELECT id, connection_id, connection_name, engine, sql, elapsed_ms, row_count, succeeded, error_message, executed_at
                     FROM query_history
                     WHERE connection_id = ?1
                     ORDER BY id DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![cid.to_string(), limit as i64], map_row)?;
                for row in rows {
                    results.push(row?);
                }
            }
            (None, Some(q)) => {
                let pattern = format!("%{q}%");
                let mut stmt = guard.prepare(
                    "SELECT id, connection_id, connection_name, engine, sql, elapsed_ms, row_count, succeeded, error_message, executed_at
                     FROM query_history
                     WHERE sql LIKE ?1 OR connection_name LIKE ?1
                     ORDER BY id DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![pattern, limit as i64], map_row)?;
                for row in rows {
                    results.push(row?);
                }
            }
            (None, None) => {
                let mut stmt = guard.prepare(
                    "SELECT id, connection_id, connection_name, engine, sql, elapsed_ms, row_count, succeeded, error_message, executed_at
                     FROM query_history
                     ORDER BY id DESC
                     LIMIT ?1",
                )?;
                let rows = stmt.query_map(params![limit as i64], map_row)?;
                for row in rows {
                    results.push(row?);
                }
            }
        }

        Ok(results)
    }

    pub fn delete_history_entry(&self, id: i64) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute("DELETE FROM query_history WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_history_for_connection(&self, connection_id: Uuid) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "DELETE FROM query_history WHERE connection_id = ?1",
            params![connection_id.to_string()],
        )?;
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute("DELETE FROM query_history", [])?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        match guard.query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        ) {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn save_console(&self, console: &SavedConsole) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let now = Utc::now().to_rfc3339();
        let file_path = console
            .file_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        guard.execute(
            "INSERT INTO saved_consoles (
                id, connection_id, title, sql, file_path, position, is_active, updated_at,
                tab_kind, table_schema, table_name, filter_where, filter_order, page_size,
                pinned, bound_schema, cursor_offset
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(id) DO UPDATE SET
                connection_id = excluded.connection_id,
                title = excluded.title,
                sql = excluded.sql,
                file_path = excluded.file_path,
                position = excluded.position,
                is_active = excluded.is_active,
                updated_at = excluded.updated_at,
                tab_kind = excluded.tab_kind,
                table_schema = excluded.table_schema,
                table_name = excluded.table_name,
                filter_where = excluded.filter_where,
                filter_order = excluded.filter_order,
                page_size = excluded.page_size,
                pinned = excluded.pinned,
                bound_schema = excluded.bound_schema,
                cursor_offset = excluded.cursor_offset",
            params![
                console.id.to_string(),
                console.connection_id.to_string(),
                console.title,
                console.sql,
                file_path,
                console.position as i64,
                i64::from(console.is_active),
                now,
                console.tab_kind,
                console.table_schema,
                console.table_name,
                console.filter_where,
                console.filter_order,
                console.page_size as i64,
                i64::from(console.pinned),
                console.bound_schema,
                console.cursor_offset as i64,
            ],
        )?;
        Ok(())
    }

    pub fn replace_consoles_for_connection(
        &self,
        connection_id: Uuid,
        consoles: &[SavedConsole],
    ) -> Result<()> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let tx = guard.transaction()?;
        tx.execute(
            "DELETE FROM saved_consoles WHERE connection_id = ?1",
            params![connection_id.to_string()],
        )?;
        let now = Utc::now().to_rfc3339();
        for console in consoles {
            let file_path = console
                .file_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());
            tx.execute(
                "INSERT INTO saved_consoles (
                    id, connection_id, title, sql, file_path, position, is_active, updated_at,
                    tab_kind, table_schema, table_name, filter_where, filter_order, page_size,
                    pinned, bound_schema, cursor_offset
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    console.id.to_string(),
                    console.connection_id.to_string(),
                    console.title,
                    console.sql,
                    file_path,
                    console.position as i64,
                    i64::from(console.is_active),
                    now,
                    console.tab_kind,
                    console.table_schema,
                    console.table_name,
                    console.filter_where,
                    console.filter_order,
                    console.page_size as i64,
                    i64::from(console.pinned),
                    console.bound_schema,
                    console.cursor_offset as i64,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_consoles(&self, connection_id: Option<Uuid>) -> Result<Vec<SavedConsole>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<SavedConsole> {
            let id_str: String = row.get(0)?;
            let conn_str: String = row.get(1)?;
            let file_path_opt: Option<String> = row.get(4)?;
            Ok(SavedConsole {
                id: Uuid::parse_str(&id_str).unwrap_or_else(|_| Uuid::new_v4()),
                connection_id: Uuid::parse_str(&conn_str).unwrap_or_else(|_| Uuid::nil()),
                title: row.get(2)?,
                sql: row.get(3)?,
                file_path: file_path_opt.map(PathBuf::from),
                position: row.get::<_, i64>(5)?.max(0) as usize,
                is_active: row.get::<_, i64>(6)? != 0,
                tab_kind: row.get::<_, String>(7)?,
                table_schema: row.get(8)?,
                table_name: row.get(9)?,
                filter_where: row.get(10)?,
                filter_order: row.get(11)?,
                page_size: row.get::<_, i64>(12)?.max(1) as usize,
                pinned: row.get::<_, i64>(13)? != 0,
                bound_schema: row.get(14)?,
                cursor_offset: row.get::<_, i64>(15)?.max(0) as usize,
            })
        };

        let mut results = Vec::new();
        if let Some(cid) = connection_id {
            let mut stmt = guard.prepare(
                "SELECT id, connection_id, title, sql, file_path, position, is_active,
                        tab_kind, table_schema, table_name, filter_where, filter_order,
                        page_size, pinned, bound_schema, cursor_offset
                 FROM saved_consoles
                 WHERE connection_id = ?1
                 ORDER BY position ASC",
            )?;
            let rows = stmt.query_map(params![cid.to_string()], map_row)?;
            for row in rows {
                results.push(row?);
            }
        } else {
            let mut stmt = guard.prepare(
                "SELECT id, connection_id, title, sql, file_path, position, is_active,
                        tab_kind, table_schema, table_name, filter_where, filter_order,
                        page_size, pinned, bound_schema, cursor_offset
                 FROM saved_consoles
                 ORDER BY connection_id ASC, position ASC",
            )?;
            let rows = stmt.query_map([], map_row)?;
            for row in rows {
                results.push(row?);
            }
        }

        Ok(results)
    }

    pub fn save_er_node_position(
        &self,
        connection_id: Uuid,
        table_key: &str,
        x: f32,
        y: f32,
    ) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "INSERT INTO er_node_positions (connection_id, table_key, x, y)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(connection_id, table_key) DO UPDATE SET
                x = excluded.x,
                y = excluded.y",
            params![
                connection_id.to_string(),
                table_key,
                f64::from(x),
                f64::from(y)
            ],
        )?;
        Ok(())
    }

    pub fn load_er_node_positions(
        &self,
        connection_id: Uuid,
    ) -> Result<HashMap<String, (f32, f32)>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let mut stmt = guard
            .prepare("SELECT table_key, x, y FROM er_node_positions WHERE connection_id = ?1")?;
        let rows = stmt.query_map(params![connection_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get::<_, f64>(1)? as f32, row.get::<_, f64>(2)? as f32),
            ))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (k, pos) = row?;
            map.insert(k, pos);
        }
        Ok(map)
    }

    pub fn clear_er_node_positions(&self, connection_id: Uuid) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "DELETE FROM er_node_positions WHERE connection_id = ?1",
            params![connection_id.to_string()],
        )?;
        Ok(())
    }

    pub fn save_snippet(&self, snippet: &SavedSnippet) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let now = Utc::now().to_rfc3339();
        guard.execute(
            "INSERT INTO saved_snippets (id, title, folder, tags, engine, sql, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                folder = excluded.folder,
                tags = excluded.tags,
                engine = excluded.engine,
                sql = excluded.sql,
                updated_at = excluded.updated_at",
            params![
                snippet.id.to_string(),
                snippet.title,
                snippet.folder,
                snippet.tags,
                snippet.engine,
                snippet.sql,
                now,
            ],
        )?;
        Ok(())
    }

    pub fn list_snippets(&self, query: Option<&str>) -> Result<Vec<SavedSnippet>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<SavedSnippet> {
            let id_str: String = row.get(0)?;
            Ok(SavedSnippet {
                id: Uuid::parse_str(&id_str).unwrap_or_else(|_| Uuid::new_v4()),
                title: row.get(1)?,
                folder: row.get(2)?,
                tags: row.get(3)?,
                engine: row.get(4)?,
                sql: row.get(5)?,
                updated_at: row.get(6)?,
            })
        };
        let q = query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", s.to_lowercase()));
        let mut out = Vec::new();
        if let Some(pat) = q {
            let mut stmt = guard.prepare(
                "SELECT id, title, folder, tags, engine, sql, updated_at
                 FROM saved_snippets
                 WHERE lower(title) LIKE ?1 OR lower(tags) LIKE ?1 OR lower(sql) LIKE ?1
                 ORDER BY updated_at DESC",
            )?;
            for row in stmt.query_map(params![pat], map_row)? {
                out.push(row?);
            }
        } else {
            let mut stmt = guard.prepare(
                "SELECT id, title, folder, tags, engine, sql, updated_at
                 FROM saved_snippets
                 ORDER BY updated_at DESC",
            )?;
            for row in stmt.query_map([], map_row)? {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn delete_snippet(&self, id: Uuid) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "DELETE FROM saved_snippets WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(())
    }

    pub fn record_ai_history(&self, entry: &NewAiHistoryEntry) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute(
            "INSERT INTO ai_history
                (connection_name, engine, provider, model, prompt, response, extracted_sql, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                entry.connection_name,
                engine_to_str(entry.engine),
                entry.provider,
                entry.model,
                entry.prompt,
                entry.response,
                entry.extracted_sql,
                now,
            ],
        )?;
        Ok(guard.last_insert_rowid())
    }

    pub fn list_ai_history(&self, limit: usize) -> Result<Vec<AiHistoryEntry>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        let mut stmt = guard.prepare(
            "SELECT id, connection_name, engine, provider, model, prompt, response, extracted_sql, created_at
             FROM ai_history
             ORDER BY created_at DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let engine_str: String = row.get(2)?;
            Ok(AiHistoryEntry {
                id: row.get(0)?,
                connection_name: row.get(1)?,
                engine: engine_from_str(&engine_str),
                provider: row.get(3)?,
                model: row.get(4)?,
                prompt: row.get(5)?,
                response: row.get(6)?,
                extracted_sql: row.get(7)?,
                created_at: row.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_ai_history_entry(&self, id: i64) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute("DELETE FROM ai_history WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_ai_history(&self) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Workspace DB mutex poisoned"))?;
        guard.execute("DELETE FROM ai_history", [])?;
        Ok(())
    }

    fn hydrate_secrets(&self, cfg: &mut ConnectionConfig) -> Result<()> {
        match &mut cfg.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::Oracle { password, .. }
            | ConnectionTarget::MsSql { password, .. }
            | ConnectionTarget::Redis { password, .. }
            | ConnectionTarget::MongoDb { password, .. } => {
                if let Some(secret) = self.secrets.get_secret(&db_secret_account(cfg.id))? {
                    *password = secret;
                }
            }
            ConnectionTarget::LibSql { auth_token, .. } => {
                if let Some(secret) = self.secrets.get_secret(&db_secret_account(cfg.id))? {
                    *auth_token = secret;
                }
            }
            ConnectionTarget::Snowflake { token, .. }
            | ConnectionTarget::BigQuery { token, .. } => {
                if let Some(secret) = self.secrets.get_secret(&db_secret_account(cfg.id))? {
                    *token = secret;
                }
            }
            ConnectionTarget::Sqlite { .. } | ConnectionTarget::DuckDb { .. } => {}
        }

        if let Some(ref mut ssh) = cfg.ssh_tunnel
            && let Some(secret) = self.secrets.get_secret(&ssh_secret_account(cfg.id))?
        {
            match &mut ssh.auth {
                SshAuth::KeyFile { passphrase, .. } => *passphrase = secret,
                SshAuth::Password(p) => *p = secret,
                SshAuth::Agent => {}
            }
        }

        Ok(())
    }

    pub fn save_connection_metadata_cache(
        &self,
        connection_id: Uuid,
        cache: &CachedConnectionMetadata,
    ) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("WorkspaceStore mutex poisoned"))?;
        let dbs_json = serde_json::to_string(&cache.databases)?;
        let schemas_json = serde_json::to_string(&cache.schemas_by_db)?;
        let now = Utc::now().to_rfc3339();
        guard.execute(
            "INSERT INTO connection_metadata_cache
                (connection_id, databases_json, active_database, schemas_by_db_json, active_schema, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(connection_id) DO UPDATE SET
                databases_json = excluded.databases_json,
                active_database = excluded.active_database,
                schemas_by_db_json = excluded.schemas_by_db_json,
                active_schema = excluded.active_schema,
                updated_at = excluded.updated_at",
            params![
                connection_id.to_string(),
                dbs_json,
                cache.active_database,
                schemas_json,
                cache.active_schema,
                now,
            ],
        )?;
        Ok(())
    }

    /// Like [`Self::load_connection_metadata_cache`] without reading the schemas, which can be
    /// large: `schemas_by_db` is left empty.
    pub fn load_connection_metadata_summary(
        &self,
        connection_id: Uuid,
    ) -> Result<Option<CachedConnectionMetadata>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("WorkspaceStore mutex poisoned"))?;
        let row: Option<(String, Option<String>, Option<String>)> = guard
            .query_row(
                "SELECT databases_json, active_database, active_schema
                 FROM connection_metadata_cache
                 WHERE connection_id = ?1",
                params![connection_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.map(
            |(dbs_json, active_database, active_schema)| CachedConnectionMetadata {
                databases: serde_json::from_str(&dbs_json).unwrap_or_default(),
                active_database,
                schemas_by_db: HashMap::new(),
                active_schema,
            },
        ))
    }

    pub fn load_connection_metadata_cache(
        &self,
        connection_id: Uuid,
    ) -> Result<Option<CachedConnectionMetadata>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("WorkspaceStore mutex poisoned"))?;
        let row: Option<(String, Option<String>, String, Option<String>)> = guard
            .query_row(
                "SELECT databases_json, active_database, schemas_by_db_json, active_schema
                 FROM connection_metadata_cache
                 WHERE connection_id = ?1",
                params![connection_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((dbs_json, active_database, schemas_json, active_schema)) = row else {
            return Ok(None);
        };
        let databases: Vec<String> = serde_json::from_str(&dbs_json).unwrap_or_default();
        let schemas_by_db: HashMap<String, Vec<SchemaInfo>> =
            serde_json::from_str(&schemas_json).unwrap_or_default();
        Ok(Some(CachedConnectionMetadata {
            databases,
            active_database,
            schemas_by_db,
            active_schema,
        }))
    }

    pub fn clear_connection_metadata_cache(&self, connection_id: Uuid) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("WorkspaceStore mutex poisoned"))?;
        guard.execute(
            "DELETE FROM connection_metadata_cache WHERE connection_id = ?1",
            params![connection_id.to_string()],
        )?;
        Ok(())
    }
}

fn db_secret_account(id: Uuid) -> String {
    format!("conn:{id}:db_password")
}

fn ssh_secret_account(id: Uuid) -> String {
    format!("conn:{id}:ssh_secret")
}

fn engine_to_str(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Sqlite => "sqlite",
        EngineKind::Postgres => "postgres",
        EngineKind::MySql => "mysql",
        EngineKind::DuckDb => "duckdb",
        EngineKind::ClickHouse => "clickhouse",
        EngineKind::Oracle => "oracle",
        EngineKind::LibSql => "libsql",
        EngineKind::MsSql => "mssql",
        EngineKind::Snowflake => "snowflake",
        EngineKind::BigQuery => "bigquery",
        EngineKind::Redis => "redis",
        EngineKind::MongoDb => "mongodb",
    }
}

fn engine_from_str(s: &str) -> EngineKind {
    match s {
        "postgres" => EngineKind::Postgres,
        "mysql" => EngineKind::MySql,
        "duckdb" => EngineKind::DuckDb,
        "clickhouse" => EngineKind::ClickHouse,
        "oracle" => EngineKind::Oracle,
        "libsql" => EngineKind::LibSql,
        "mssql" => EngineKind::MsSql,
        "snowflake" => EngineKind::Snowflake,
        "bigquery" => EngineKind::BigQuery,
        "redis" => EngineKind::Redis,
        "mongodb" => EngineKind::MongoDb,
        _ => EngineKind::Sqlite,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{EnvironmentTag, SshTunnelConfig};

    #[test]
    fn saves_redacted_connections_and_hydrates_secrets() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let mut cfg = ConnectionConfig::postgres(
            "Prod Analytics",
            "db.internal",
            5432,
            "analytics",
            "readonly",
            "super-secret-pw",
        );
        cfg.folder = Some("Production".to_string());
        cfg.environment = EnvironmentTag::Production;
        cfg.read_only = true;
        cfg.ssh_tunnel = Some(SshTunnelConfig::key_file(
            "bastion.example.com",
            22,
            "ops",
            "/Users/me/.ssh/id_ed25519",
            "key-passphrase",
        ));

        store.save_connection(&cfg).unwrap();

        // Confirm plaintext secret is NOT stored in SQLite JSON column
        {
            let guard = store.conn.lock().unwrap();
            let raw_json: String = guard
                .query_row("SELECT config_json FROM saved_connections", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert!(!raw_json.contains("super-secret-pw"));
            assert!(!raw_json.contains("key-passphrase"));
        }

        // Confirm list_connections restores both secrets from the SecretStore
        let loaded = store.list_connections().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].db_password(), Some("super-secret-pw"));
        assert_eq!(loaded[0].ssh_secret(), Some("key-passphrase"));
        assert_eq!(loaded[0].folder.as_deref(), Some("Production"));

        store.delete_connection(cfg.id).unwrap();
        assert!(store.list_connections().unwrap().is_empty());
    }

    #[test]
    fn records_and_searches_query_history() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let conn_a = Uuid::new_v4();
        let conn_b = Uuid::new_v4();

        store
            .record_history(&NewHistoryEntry {
                connection_id: conn_a,
                connection_name: "Conn A".to_string(),
                engine: EngineKind::Sqlite,
                sql: "SELECT * FROM users;".to_string(),
                elapsed_ms: 4,
                row_count: Some(6),
                succeeded: true,
                error_message: None,
            })
            .unwrap();

        store
            .record_history(&NewHistoryEntry {
                connection_id: conn_a,
                connection_name: "Conn A".to_string(),
                engine: EngineKind::Sqlite,
                sql: "SELECT * FROM projects;".to_string(),
                elapsed_ms: 9,
                row_count: Some(6),
                succeeded: true,
                error_message: None,
            })
            .unwrap();

        store
            .record_history(&NewHistoryEntry {
                connection_id: conn_b,
                connection_name: "Conn B".to_string(),
                engine: EngineKind::Postgres,
                sql: "SELECT * FROM orders;".to_string(),
                elapsed_ms: 12,
                row_count: Some(10),
                succeeded: true,
                error_message: None,
            })
            .unwrap();

        // Scoped per connection
        let hist_a = store.list_history(Some(conn_a), None, 20).unwrap();
        assert_eq!(hist_a.len(), 2);
        assert_eq!(hist_a[0].sql, "SELECT * FROM projects;");

        let hist_b = store.list_history(Some(conn_b), None, 20).unwrap();
        assert_eq!(hist_b.len(), 1);
        assert_eq!(hist_b[0].sql, "SELECT * FROM orders;");

        let filtered_a = store.list_history(Some(conn_a), Some("users"), 20).unwrap();
        assert_eq!(filtered_a.len(), 1);
        assert_eq!(filtered_a[0].sql, "SELECT * FROM users;");

        // Deleting a single history entry removes only that record.
        store.delete_history_entry(filtered_a[0].id).unwrap();
        let remaining_a = store.list_history(Some(conn_a), None, 20).unwrap();
        assert_eq!(remaining_a.len(), 1);
        assert_eq!(remaining_a[0].sql, "SELECT * FROM projects;");

        // Clearing Conn A leaves Conn B history untouched
        store.clear_history_for_connection(conn_a).unwrap();
        assert!(
            store
                .list_history(Some(conn_a), None, 20)
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.list_history(Some(conn_b), None, 20).unwrap().len(), 1);
    }

    #[test]
    fn persists_and_restores_consoles_per_connection() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let conn_a = Uuid::new_v4();
        let conn_b = Uuid::new_v4();
        let tab_1 = Uuid::new_v4();
        let tab_2 = Uuid::new_v4();
        let tab_b = Uuid::new_v4();

        store
            .replace_consoles_for_connection(
                conn_a,
                &[
                    SavedConsole::console(
                        tab_1,
                        conn_a,
                        "console-1.sql".to_string(),
                        "SELECT 1;".to_string(),
                        None,
                        0,
                        false,
                    ),
                    SavedConsole::console(
                        tab_2,
                        conn_a,
                        "console-2.sql".to_string(),
                        "SELECT * FROM users;".to_string(),
                        None,
                        1,
                        true,
                    ),
                ],
            )
            .unwrap();
        store
            .save_console(&SavedConsole::console(
                tab_b,
                conn_b,
                "console-1.sql".to_string(),
                "SELECT * FROM orders;".to_string(),
                None,
                0,
                true,
            ))
            .unwrap();

        let loaded_a = store.list_consoles(Some(conn_a)).unwrap();
        assert_eq!(loaded_a.len(), 2);
        assert_eq!(loaded_a[0].sql, "SELECT 1;");
        assert_eq!(loaded_a[1].sql, "SELECT * FROM users;");
        assert!(loaded_a[1].is_active);

        let loaded_b = store.list_consoles(Some(conn_b)).unwrap();
        assert_eq!(loaded_b.len(), 1);
        assert_eq!(loaded_b[0].sql, "SELECT * FROM orders;");

        store
            .save_console(&SavedConsole::console(
                tab_2,
                conn_a,
                "console-2.sql".to_string(),
                "SELECT id FROM users;".to_string(),
                None,
                1,
                true,
            ))
            .unwrap();
        let updated_a = store.list_consoles(Some(conn_a)).unwrap();
        assert_eq!(updated_a[1].sql, "SELECT id FROM users;");
    }

    #[test]
    fn records_lists_and_deletes_ai_history() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let id1 = store
            .record_ai_history(&NewAiHistoryEntry {
                connection_name: "Prod PG".to_string(),
                engine: EngineKind::Postgres,
                provider: "Local Ollama".to_string(),
                model: "qwen2.5-coder".to_string(),
                prompt: "Top 10 users".to_string(),
                response: "```sql\nSELECT * FROM users LIMIT 10;\n```".to_string(),
                extracted_sql: "SELECT * FROM users LIMIT 10;".to_string(),
            })
            .unwrap();
        let id2 = store
            .record_ai_history(&NewAiHistoryEntry {
                connection_name: "Demo".to_string(),
                engine: EngineKind::Sqlite,
                provider: "Local Ollama".to_string(),
                model: "llama3".to_string(),
                prompt: "Count orders".to_string(),
                response: "```sql\nSELECT COUNT(*) FROM orders;\n```".to_string(),
                extracted_sql: "SELECT COUNT(*) FROM orders;".to_string(),
            })
            .unwrap();

        let list = store.list_ai_history(50).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, id2);
        assert_eq!(list[1].id, id1);

        store.delete_ai_history_entry(id1).unwrap();
        let after_del = store.list_ai_history(50).unwrap();
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, id2);

        store.clear_ai_history().unwrap();
        assert!(store.list_ai_history(50).unwrap().is_empty());
    }

    #[test]
    fn persists_loads_and_clears_connection_metadata_cache() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let conn_id = Uuid::new_v4();
        let mut schemas_by_db = HashMap::new();
        schemas_by_db.insert(
            "analytics".to_string(),
            vec![SchemaInfo {
                name: "public".to_string(),
                tables: vec![].into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            }],
        );
        let cache = CachedConnectionMetadata {
            databases: vec!["analytics".to_string(), "postgres".to_string()],
            active_database: Some("analytics".to_string()),
            schemas_by_db,
            active_schema: Some("public".to_string()),
        };
        store
            .save_connection_metadata_cache(conn_id, &cache)
            .unwrap();

        let summary = store
            .load_connection_metadata_summary(conn_id)
            .unwrap()
            .unwrap();
        assert_eq!(summary.databases, cache.databases);
        assert_eq!(summary.active_database, cache.active_database);
        assert_eq!(summary.active_schema, cache.active_schema);
        assert!(summary.schemas_by_db.is_empty());

        let loaded = store
            .load_connection_metadata_cache(conn_id)
            .unwrap()
            .expect("cache present");
        assert_eq!(loaded.databases, vec!["analytics", "postgres"]);
        assert_eq!(loaded.active_database.as_deref(), Some("analytics"));
        assert_eq!(loaded.active_schema.as_deref(), Some("public"));
        assert_eq!(loaded.schemas_by_db["analytics"][0].name, "public");

        store.clear_connection_metadata_cache(conn_id).unwrap();
        assert!(
            store
                .load_connection_metadata_cache(conn_id)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn open_with_secrets_persists_on_disk_and_handles_settings_and_backend() {
        use crate::keychain::{LocalEncryptedVault, SwitchableSecretStore};

        let tmp = tempfile::tempdir().unwrap();
        let db_file = tmp.path().join("nested").join("opengrip.db");
        let vault_dir = db_file.parent().unwrap().to_path_buf();

        let vault = Arc::new(LocalEncryptedVault::open_in_dir(&vault_dir));
        let mock_kc = Arc::new(MemorySecretStore::default());
        let switchable = Arc::new(SwitchableSecretStore::with_backends(
            PasswordStorageBackend::LocalVault,
            vault,
            mock_kc,
        ));

        let store = WorkspaceStore::open_with_secrets(&db_file, switchable).unwrap();
        assert_eq!(store.db_path(), db_file.as_path());
        assert_eq!(store.vault_path(), vault_dir.join("vault.enc"));
        assert_eq!(
            store.password_storage_backend(),
            PasswordStorageBackend::LocalVault
        );

        assert_eq!(store.get_setting("theme").unwrap(), None);
        store.set_setting("theme", "dark").unwrap();
        assert_eq!(store.get_setting("theme").unwrap().as_deref(), Some("dark"));
        store.set_setting("theme", "light").unwrap();
        assert_eq!(
            store.get_setting("theme").unwrap().as_deref(),
            Some("light")
        );

        let cfg = ConnectionConfig::postgres("OnDisk PG", "localhost", 5432, "app", "u", "pw123");
        store.save_connection(&cfg).unwrap();

        // Switch backend via store API (backed by mock keychain, never touches OS keychain)
        store
            .set_password_storage_backend(PasswordStorageBackend::MacOsKeychain)
            .unwrap();
        assert_eq!(
            store.password_storage_backend(),
            PasswordStorageBackend::MacOsKeychain
        );
        assert_eq!(
            store
                .get_setting("password_storage_backend")
                .unwrap()
                .as_deref(),
            Some("macos_keychain")
        );
        drop(store);

        // Reopen from disk with fresh LocalEncryptedVault
        let vault2 = Arc::new(LocalEncryptedVault::open_in_dir(&vault_dir));
        let reopened = WorkspaceStore::open_with_secrets(&db_file, vault2).unwrap();
        assert_eq!(
            reopened.get_setting("theme").unwrap().as_deref(),
            Some("light")
        );
        let conns = reopened.list_connections().unwrap();
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0].name, "OnDisk PG");
        assert_eq!(conns[0].db_password(), Some("pw123"));
    }

    #[test]
    fn list_connections_lazy_never_reads_secrets_and_sorts_by_folder_and_name() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SpySecretStore {
            inner: MemorySecretStore,
            get_calls: AtomicUsize,
        }
        impl SecretStore for SpySecretStore {
            fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
                self.inner.set_secret(account, secret)
            }
            fn get_secret(&self, account: &str) -> Result<Option<String>> {
                self.get_calls.fetch_add(1, Ordering::SeqCst);
                self.inner.get_secret(account)
            }
            fn delete_secret(&self, account: &str) -> Result<()> {
                self.inner.delete_secret(account)
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let spy = Arc::new(SpySecretStore {
            inner: MemorySecretStore::default(),
            get_calls: AtomicUsize::new(0),
        });
        let store =
            WorkspaceStore::open_with_secrets(tmp.path().join("spy.db"), spy.clone()).unwrap();

        let mut c1 = ConnectionConfig::postgres("Zebra", "h", 5432, "d", "u", "p1");
        c1.folder = None;
        let mut c2 = ConnectionConfig::postgres("Alpha", "h", 5432, "d", "u", "p2");
        c2.folder = None;
        let mut c3 = ConnectionConfig::postgres("Beta", "h", 5432, "d", "u", "p3");
        c3.folder = Some("Prod".to_string());
        let mut c4 = ConnectionConfig::postgres("Gamma", "h", 5432, "d", "u", "p4");
        c4.folder = Some("Dev".to_string());
        let mut c5 = ConnectionConfig::postgres("Aaron", "h", 5432, "d", "u", "p5");
        c5.folder = Some("Dev".to_string());

        for c in [&c1, &c2, &c3, &c4, &c5] {
            store.save_connection(c).unwrap();
        }

        let lazy = store.list_connections_lazy().unwrap();
        assert_eq!(spy.get_calls.load(Ordering::SeqCst), 0);
        let names: Vec<&str> = lazy.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Zebra", "Aaron", "Gamma", "Beta"]);
        // Passwords remain redacted in lazy load
        assert!(lazy.iter().all(|c| c.db_password().is_none()));
    }

    #[test]
    fn save_connection_upsert_clears_removed_secrets_and_hydrates_all_targets() {
        let store = WorkspaceStore::open_in_memory().unwrap();

        // Upsert & clearing password + ssh secret deletes stored secrets
        let mut pg = ConnectionConfig::postgres("PG", "h", 5432, "d", "u", "initial-pw");
        pg.ssh_tunnel = Some(SshTunnelConfig::password("b", 22, "ops", "ssh-pw"));
        store.save_connection(&pg).unwrap();
        assert_eq!(
            store
                .secrets
                .get_secret(&db_secret_account(pg.id))
                .unwrap()
                .as_deref(),
            Some("initial-pw")
        );
        assert_eq!(
            store
                .secrets
                .get_secret(&ssh_secret_account(pg.id))
                .unwrap()
                .as_deref(),
            Some("ssh-pw")
        );

        pg.name = "PG Updated".to_string();
        if let ConnectionTarget::Postgres {
            ref mut password, ..
        } = pg.target
        {
            password.clear();
        }
        pg.ssh_tunnel = Some(SshTunnelConfig {
            host: "b".into(),
            port: 22,
            username: "ops".into(),
            auth: SshAuth::Agent,
        });
        store.save_connection(&pg).unwrap();
        assert_eq!(
            store.secrets.get_secret(&db_secret_account(pg.id)).unwrap(),
            None
        );
        assert_eq!(
            store
                .secrets
                .get_secret(&ssh_secret_account(pg.id))
                .unwrap(),
            None
        );

        let loaded = store.list_connections().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "PG Updated");
        assert_eq!(loaded[0].db_password(), None);

        // Test hydrate_connection_secrets across LibSql, Snowflake, BigQuery, Sqlite, DuckDb, and SshAuth::{Password, Agent}
        let libsql = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "Turso".into(),
            folder: None,
            target: ConnectionTarget::LibSql {
                url: "libsql://db.turso.io".into(),
                auth_token: "turso-tok".into(),
            },
            ssh_tunnel: Some(SshTunnelConfig::password("b", 22, "u", "tun-pw")),
            enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        };
        let snowflake = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "Snow".into(),
            folder: None,
            target: ConnectionTarget::Snowflake {
                account_url: "https://acct.snowflakecomputing.com".into(),
                warehouse: "WH".into(),
                database: "DB".into(),
                schema: "PUBLIC".into(),
                token: "sf-tok".into(),
            },
            ssh_tunnel: Some(SshTunnelConfig {
                host: "b".into(),
                port: 22,
                username: "u".into(),
                auth: SshAuth::Agent,
            }),
            enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Staging,
        };
        let bigquery = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "BQ".into(),
            folder: None,
            target: ConnectionTarget::BigQuery {
                project_id: "proj".into(),
                dataset: "ds".into(),
                token: "bq-tok".into(),
            },
            ssh_tunnel: None,
            enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Staging,
        };
        let sqlite = ConnectionConfig::sqlite_file("Local SQLite", "/tmp/x.db");
        let duckdb = ConnectionConfig::duckdb_memory("Local Duck");

        for c in [&libsql, &snowflake, &bigquery, &sqlite, &duckdb] {
            store.save_connection(c).unwrap();
        }
        // Also ensure SshAuth::Agent branch runs even if an ssh secret exists in store
        store
            .secrets
            .set_secret(&ssh_secret_account(snowflake.id), "ignored-for-agent")
            .unwrap();

        let all = store.list_connections().unwrap();
        let find = |id: Uuid| all.iter().find(|c| c.id == id).unwrap();
        assert_eq!(find(libsql.id).db_password(), Some("turso-tok"));
        assert_eq!(find(libsql.id).ssh_secret(), Some("tun-pw"));
        assert_eq!(find(snowflake.id).db_password(), Some("sf-tok"));
        assert_eq!(find(snowflake.id).ssh_secret(), None);
        assert_eq!(find(bigquery.id).db_password(), Some("bq-tok"));
        assert_eq!(find(sqlite.id).db_password(), None);
        assert_eq!(find(duckdb.id).db_password(), None);
    }

    #[test]
    fn delete_connection_cascades_to_history_consoles_secrets_and_metadata_cache() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let mut cfg = ConnectionConfig::postgres("ToDelete", "h", 5432, "d", "u", "pw");
        cfg.ssh_tunnel = Some(SshTunnelConfig::password("b", 22, "ops", "sshpw"));
        store.save_connection(&cfg).unwrap();

        let other = ConnectionConfig::sqlite_file("Keeper", "/tmp/k.db");
        store.save_connection(&other).unwrap();

        store
            .record_history(&NewHistoryEntry {
                connection_id: cfg.id,
                connection_name: cfg.name.clone(),
                engine: EngineKind::Postgres,
                sql: "SELECT 1;".into(),
                elapsed_ms: 2,
                row_count: Some(1),
                succeeded: true,
                error_message: None,
            })
            .unwrap();
        store
            .save_console(&SavedConsole::console(
                Uuid::new_v4(),
                cfg.id,
                "tab.sql".into(),
                "SELECT 1;".into(),
                None,
                0,
                true,
            ))
            .unwrap();
        store
            .save_er_node_position(cfg.id, "public.users", 120.5, 45.0)
            .unwrap();
        let meta = CachedConnectionMetadata {
            databases: vec!["d".into()],
            active_database: Some("d".into()),
            schemas_by_db: HashMap::new(),
            active_schema: Some("public".into()),
        };
        store.save_connection_metadata_cache(cfg.id, &meta).unwrap();
        store
            .save_connection_metadata_cache(other.id, &meta)
            .unwrap();

        store.delete_connection(cfg.id).unwrap();

        assert_eq!(store.list_connections().unwrap().len(), 1);
        assert!(
            store
                .list_history(Some(cfg.id), None, 10)
                .unwrap()
                .is_empty()
        );
        assert!(store.list_consoles(Some(cfg.id)).unwrap().is_empty());
        assert_eq!(
            store
                .secrets
                .get_secret(&db_secret_account(cfg.id))
                .unwrap(),
            None
        );
        assert_eq!(
            store
                .secrets
                .get_secret(&ssh_secret_account(cfg.id))
                .unwrap(),
            None
        );
        assert!(
            store
                .load_connection_metadata_cache(cfg.id)
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .load_connection_metadata_summary(cfg.id)
                .unwrap()
                .is_none()
        );
        // Other connection's metadata cache must remain intact
        assert!(
            store
                .load_connection_metadata_cache(other.id)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn list_history_covers_all_filter_combinations_limit_errors_and_clear_all() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let conn_a = Uuid::new_v4();
        let conn_b = Uuid::new_v4();

        store
            .record_history(&NewHistoryEntry {
                connection_id: conn_a,
                connection_name: "Alpha DB".into(),
                engine: EngineKind::Postgres,
                sql: "SELECT * FROM invoices;".into(),
                elapsed_ms: 15,
                row_count: Some(42),
                succeeded: true,
                error_message: None,
            })
            .unwrap();
        store
            .record_history(&NewHistoryEntry {
                connection_id: conn_b,
                connection_name: "Beta Warehouse".into(),
                engine: EngineKind::ClickHouse,
                sql: "SELECT * FROM bad_table;".into(),
                elapsed_ms: 3,
                row_count: None,
                succeeded: false,
                error_message: Some("Table bad_table does not exist".into()),
            })
            .unwrap();
        store
            .record_history(&NewHistoryEntry {
                connection_id: conn_b,
                connection_name: "Beta Warehouse".into(),
                engine: EngineKind::ClickHouse,
                sql: "SELECT 1;".into(),
                elapsed_ms: 1,
                row_count: Some(1),
                succeeded: true,
                error_message: None,
            })
            .unwrap();

        // (None, None) with whitespace search treated as None
        let all = store.list_history(None, Some("   "), 10).unwrap();
        assert_eq!(all.len(), 3);
        assert!(!all[1].succeeded);
        assert_eq!(
            all[1].error_message.as_deref(),
            Some("Table bad_table does not exist")
        );
        assert_eq!(all[1].row_count, None);

        // Limit cap
        let capped = store.list_history(None, None, 2).unwrap();
        assert_eq!(capped.len(), 2);

        // (None, Some(search)) matching SQL and connection_name
        let by_sql = store.list_history(None, Some("invoices"), 10).unwrap();
        assert_eq!(by_sql.len(), 1);
        assert_eq!(by_sql[0].connection_id, conn_a);

        let by_name = store.list_history(None, Some("Beta"), 10).unwrap();
        assert_eq!(by_name.len(), 2);

        // (Some(conn), Some(search))
        let scoped = store
            .list_history(Some(conn_b), Some("bad_table"), 10)
            .unwrap();
        assert_eq!(scoped.len(), 1);
        assert!(!scoped[0].succeeded);

        // clear_history removes everything across all connections
        store.clear_history().unwrap();
        assert!(store.list_history(None, None, 10).unwrap().is_empty());
    }

    #[test]
    fn list_consoles_all_file_path_and_replace_shrinking() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let conn_a = Uuid::new_v4();
        let conn_b = Uuid::new_v4();

        let c1 = SavedConsole::console(
            Uuid::new_v4(),
            conn_a,
            "script.sql".into(),
            "SELECT 1;".into(),
            Some(PathBuf::from("/tmp/script.sql")),
            0,
            true,
        );
        let c2 = SavedConsole::console(
            Uuid::new_v4(),
            conn_a,
            "extra.sql".into(),
            "SELECT 2;".into(),
            None,
            1,
            false,
        );
        let cb = SavedConsole::console(
            Uuid::new_v4(),
            conn_b,
            "b.sql".into(),
            "SELECT 3;".into(),
            Some(PathBuf::from("/tmp/b.sql")),
            0,
            true,
        );

        store
            .replace_consoles_for_connection(conn_a, &[c1.clone(), c2])
            .unwrap();
        store.save_console(&cb).unwrap();

        // list_consoles(None) returns all consoles across connections
        let all = store.list_consoles(None).unwrap();
        assert_eq!(all.len(), 3);
        let found_c1 = all.iter().find(|c| c.id == c1.id).unwrap();
        assert_eq!(found_c1.file_path, Some(PathBuf::from("/tmp/script.sql")));

        // Shrink conn_a consoles to 1, then clear to 0
        store
            .replace_consoles_for_connection(conn_a, std::slice::from_ref(&c1))
            .unwrap();
        assert_eq!(store.list_consoles(Some(conn_a)).unwrap().len(), 1);

        store.replace_consoles_for_connection(conn_a, &[]).unwrap();
        assert!(store.list_consoles(Some(conn_a)).unwrap().is_empty());
        // conn_b untouched
        assert_eq!(store.list_consoles(Some(conn_b)).unwrap().len(), 1);
    }

    #[test]
    fn metadata_cache_miss_and_upsert() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let conn_id = Uuid::new_v4();

        assert!(
            store
                .load_connection_metadata_cache(conn_id)
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .load_connection_metadata_summary(conn_id)
                .unwrap()
                .is_none()
        );

        let v1 = CachedConnectionMetadata {
            databases: vec!["db1".into()],
            active_database: Some("db1".into()),
            schemas_by_db: HashMap::new(),
            active_schema: Some("s1".into()),
        };
        store.save_connection_metadata_cache(conn_id, &v1).unwrap();

        let v2 = CachedConnectionMetadata {
            databases: vec!["db1".into(), "db2".into()],
            active_database: Some("db2".into()),
            schemas_by_db: HashMap::new(),
            active_schema: Some("s2".into()),
        };
        store.save_connection_metadata_cache(conn_id, &v2).unwrap();

        let loaded = store
            .load_connection_metadata_cache(conn_id)
            .unwrap()
            .unwrap();
        assert_eq!(loaded.databases, vec!["db1", "db2"]);
        assert_eq!(loaded.active_database.as_deref(), Some("db2"));
        assert_eq!(loaded.active_schema.as_deref(), Some("s2"));
    }

    #[test]
    fn engine_str_roundtrips_all_twelve_engines() {
        let all = [
            EngineKind::Sqlite,
            EngineKind::Postgres,
            EngineKind::MySql,
            EngineKind::DuckDb,
            EngineKind::ClickHouse,
            EngineKind::Oracle,
            EngineKind::LibSql,
            EngineKind::MsSql,
            EngineKind::Snowflake,
            EngineKind::BigQuery,
            EngineKind::Redis,
            EngineKind::MongoDb,
        ];
        for engine in all {
            let s = engine_to_str(engine);
            assert_eq!(engine_from_str(s), engine);
        }
        assert_eq!(engine_from_str("unknown_engine"), EngineKind::Sqlite);
    }

    #[test]
    fn migrates_legacy_saved_consoles_and_roundtrips_snippets_and_er_positions() {
        // Legacy DB without the 9 session-restore columns
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE saved_consoles (
                id TEXT PRIMARY KEY,
                connection_id TEXT NOT NULL,
                title TEXT NOT NULL,
                sql TEXT NOT NULL,
                file_path TEXT,
                position INTEGER NOT NULL,
                is_active INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO saved_consoles VALUES ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000002', 'old.sql', 'SELECT 1;', NULL, 0, 1, '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        migrate_schema(&conn).unwrap();
        migrate_schema(&conn).unwrap(); // idempotent

        let store = WorkspaceStore::open_in_memory().unwrap();
        let cid = Uuid::new_v4();
        let tab = SavedConsole {
            id: Uuid::new_v4(),
            connection_id: cid,
            title: "users".into(),
            sql: String::new(),
            file_path: None,
            position: 0,
            is_active: true,
            tab_kind: "table_viewer".into(),
            table_schema: Some("public".into()),
            table_name: Some("users".into()),
            filter_where: Some("active = true".into()),
            filter_order: Some("id DESC".into()),
            page_size: 200,
            pinned: true,
            bound_schema: Some("public".into()),
            cursor_offset: 17,
        };
        store.save_console(&tab).unwrap();
        let loaded = store.list_consoles(Some(cid)).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].tab_kind, "table_viewer");
        assert_eq!(loaded[0].table_schema.as_deref(), Some("public"));
        assert_eq!(loaded[0].table_name.as_deref(), Some("users"));
        assert_eq!(loaded[0].filter_where.as_deref(), Some("active = true"));
        assert_eq!(loaded[0].filter_order.as_deref(), Some("id DESC"));
        assert_eq!(loaded[0].page_size, 200);
        assert!(loaded[0].pinned);
        assert_eq!(loaded[0].bound_schema.as_deref(), Some("public"));
        assert_eq!(loaded[0].cursor_offset, 17);

        // ER node positions round-trip & clear
        store
            .save_er_node_position(cid, "public.users", 120.0, 240.0)
            .unwrap();
        store
            .save_er_node_position(cid, "public.orders", 400.0, 80.0)
            .unwrap();
        let pos = store.load_er_node_positions(cid).unwrap();
        assert_eq!(pos.get("public.users"), Some(&(120.0, 240.0)));
        assert_eq!(pos.len(), 2);
        store.clear_er_node_positions(cid).unwrap();
        assert!(store.load_er_node_positions(cid).unwrap().is_empty());

        // Saved snippets CRUD + search
        let snip = SavedSnippet {
            id: Uuid::new_v4(),
            title: "Active Users".into(),
            folder: Some("Analytics".into()),
            tags: "users,reporting".into(),
            engine: Some("postgres".into()),
            sql: "SELECT * FROM users WHERE active = true;".into(),
            updated_at: String::new(),
        };
        store.save_snippet(&snip).unwrap();
        assert_eq!(store.list_snippets(None).unwrap().len(), 1);
        assert_eq!(store.list_snippets(Some("reporting")).unwrap().len(), 1);
        assert!(store.list_snippets(Some("nomatch")).unwrap().is_empty());
        store.delete_snippet(snip.id).unwrap();
        assert!(store.list_snippets(None).unwrap().is_empty());
    }
}

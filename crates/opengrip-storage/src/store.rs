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
"#;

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
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(&db_path)
            .with_context(|| format!("Failed to open workspace DB at {}", db_path.display()))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(Self {
            conn: Mutex::new(conn),
            secrets,
            db_path,
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA_SQL)?;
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
            "INSERT INTO saved_consoles (id, connection_id, title, sql, file_path, position, is_active, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                connection_id = excluded.connection_id,
                title = excluded.title,
                sql = excluded.sql,
                file_path = excluded.file_path,
                position = excluded.position,
                is_active = excluded.is_active,
                updated_at = excluded.updated_at",
            params![
                console.id.to_string(),
                console.connection_id.to_string(),
                console.title,
                console.sql,
                file_path,
                console.position as i64,
                i64::from(console.is_active),
                now,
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
                "INSERT INTO saved_consoles (id, connection_id, title, sql, file_path, position, is_active, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    console.id.to_string(),
                    console.connection_id.to_string(),
                    console.title,
                    console.sql,
                    file_path,
                    console.position as i64,
                    i64::from(console.is_active),
                    now,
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
            })
        };

        let mut results = Vec::new();
        if let Some(cid) = connection_id {
            let mut stmt = guard.prepare(
                "SELECT id, connection_id, title, sql, file_path, position, is_active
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
                "SELECT id, connection_id, title, sql, file_path, position, is_active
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

        if let Some(ref mut ssh) = cfg.ssh_tunnel {
            if let Some(secret) = self.secrets.get_secret(&ssh_secret_account(cfg.id))? {
                match &mut ssh.auth {
                    SshAuth::KeyFile { passphrase, .. } => *passphrase = secret,
                    SshAuth::Password(p) => *p = secret,
                    SshAuth::Agent => {}
                }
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
                    SavedConsole {
                        id: tab_1,
                        connection_id: conn_a,
                        title: "console-1.sql".to_string(),
                        sql: "SELECT 1;".to_string(),
                        file_path: None,
                        position: 0,
                        is_active: false,
                    },
                    SavedConsole {
                        id: tab_2,
                        connection_id: conn_a,
                        title: "console-2.sql".to_string(),
                        sql: "SELECT * FROM users;".to_string(),
                        file_path: None,
                        position: 1,
                        is_active: true,
                    },
                ],
            )
            .unwrap();
        store
            .save_console(&SavedConsole {
                id: tab_b,
                connection_id: conn_b,
                title: "console-1.sql".to_string(),
                sql: "SELECT * FROM orders;".to_string(),
                file_path: None,
                position: 0,
                is_active: true,
            })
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
            .save_console(&SavedConsole {
                id: tab_2,
                connection_id: conn_a,
                title: "console-2.sql".to_string(),
                sql: "SELECT id FROM users;".to_string(),
                file_path: None,
                position: 1,
                is_active: true,
            })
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
}

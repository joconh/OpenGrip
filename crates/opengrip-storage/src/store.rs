use crate::history::{NewHistoryEntry, QueryHistoryEntry};
use crate::keychain::{MemorySecretStore, SecretStore, default_secret_store};
use anyhow::{Context, Result};
use chrono::Utc;
use opengrip_core::{ConnectionConfig, ConnectionTarget, EngineKind, SshAuth};
use rusqlite::{Connection, params};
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
"#;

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
        Self::open_with_secrets(path, default_secret_store())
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

    pub fn list_connections(&self) -> Result<Vec<ConnectionConfig>> {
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
            let mut cfg: ConnectionConfig = serde_json::from_str(&json)?;
            self.hydrate_secrets(&mut cfg)?;
            configs.push(cfg);
        }
        Ok(configs)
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

    fn hydrate_secrets(&self, cfg: &mut ConnectionConfig) -> Result<()> {
        match &mut cfg.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. } => {
                if let Some(secret) = self.secrets.get_secret(&db_secret_account(cfg.id))? {
                    *password = secret;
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
    }
}

fn engine_from_str(s: &str) -> EngineKind {
    match s {
        "postgres" => EngineKind::Postgres,
        "mysql" => EngineKind::MySql,
        "duckdb" => EngineKind::DuckDb,
        "clickhouse" => EngineKind::ClickHouse,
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
}

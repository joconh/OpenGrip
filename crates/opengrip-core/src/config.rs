use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    Sqlite,
    Postgres,
    MySql,
    DuckDb,
    ClickHouse,
    Oracle,
    LibSql,
}

impl EngineKind {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::Postgres => "PostgreSQL",
            Self::MySql => "MySQL",
            Self::DuckDb => "DuckDB",
            Self::ClickHouse => "ClickHouse",
            Self::Oracle => "Oracle",
            Self::LibSql => "LibSQL / Turso",
        }
    }

    pub fn short_tag(&self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::Postgres => "PG",
            Self::MySql => "MySQL",
            Self::DuckDb => "DuckDB",
            Self::ClickHouse => "CH",
            Self::Oracle => "Oracle",
            Self::LibSql => "LibSQL",
        }
    }

    pub fn is_file_based(&self) -> bool {
        matches!(self, Self::Sqlite | Self::DuckDb)
    }

    pub fn default_port(&self) -> Option<u16> {
        match self {
            Self::Postgres => Some(5432),
            Self::MySql => Some(3306),
            Self::ClickHouse => Some(8123),
            Self::Oracle => Some(1521),
            Self::LibSql => Some(443),
            Self::Sqlite | Self::DuckDb => None,
        }
    }

    pub fn database_field_label(&self) -> &'static str {
        match self {
            Self::Oracle => "Service / SID",
            Self::LibSql => "Auth Token / DB",
            _ => "Database",
        }
    }
}

/// Structured connection fields used by the DataGrip-style Add/Edit Connection dialog
/// to keep Host / Port / Database / User / Password two-way synced with the URL field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredConnectionFields {
    pub host: String,
    pub port: String,
    pub database: String,
    pub user: String,
    pub password: String,
    pub use_https: bool,
}

impl StructuredConnectionFields {
    pub fn defaults_for(engine: EngineKind) -> Self {
        match engine {
            EngineKind::Postgres => Self {
                host: "localhost".to_string(),
                port: "5432".to_string(),
                database: "postgres".to_string(),
                user: whoami_default(),
                password: String::new(),
                use_https: false,
            },
            EngineKind::MySql => Self {
                host: "localhost".to_string(),
                port: "3306".to_string(),
                database: "mysql".to_string(),
                user: "root".to_string(),
                password: String::new(),
                use_https: false,
            },
            EngineKind::ClickHouse => Self {
                host: "localhost".to_string(),
                port: "8123".to_string(),
                database: "default".to_string(),
                user: "default".to_string(),
                password: String::new(),
                use_https: false,
            },
            EngineKind::Oracle => Self {
                host: "localhost".to_string(),
                port: "1521".to_string(),
                database: "FREEPDB1".to_string(),
                user: "system".to_string(),
                password: String::new(),
                use_https: false,
            },
            EngineKind::LibSql => Self {
                host: "mydb-org.turso.io".to_string(),
                port: "443".to_string(),
                database: String::new(),
                user: "turso".to_string(),
                password: String::new(),
                use_https: true,
            },
            EngineKind::Sqlite | EngineKind::DuckDb => Self {
                host: String::new(),
                port: String::new(),
                database: String::new(),
                user: String::new(),
                password: String::new(),
                use_https: false,
            },
        }
    }

    pub fn from_config(cfg: &ConnectionConfig) -> Self {
        match &cfg.target {
            ConnectionTarget::Postgres {
                host,
                port,
                database,
                user,
                password,
                ..
            }
            | ConnectionTarget::MySql {
                host,
                port,
                database,
                user,
                password,
                ..
            } => Self {
                host: host.clone(),
                port: port.to_string(),
                database: database.clone(),
                user: user.clone(),
                password: password.clone(),
                use_https: false,
            },
            ConnectionTarget::Oracle {
                host,
                port,
                service,
                user,
                password,
            } => Self {
                host: host.clone(),
                port: port.to_string(),
                database: service.clone(),
                user: user.clone(),
                password: password.clone(),
                use_https: false,
            },
            ConnectionTarget::ClickHouse {
                url,
                database,
                user,
                password,
            } => {
                let (use_https, rest) = if let Some(r) = url.strip_prefix("https://") {
                    (true, r)
                } else if let Some(r) = url.strip_prefix("http://") {
                    (false, r)
                } else {
                    (false, url.as_str())
                };
                let rest = rest.trim_end_matches('/');
                let (host, port) = match rest.rsplit_once(':') {
                    Some((h, p)) => (h.to_string(), p.to_string()),
                    None => (
                        rest.to_string(),
                        if use_https { "8443" } else { "8123" }.to_string(),
                    ),
                };
                Self {
                    host,
                    port,
                    database: database.clone(),
                    user: user.clone(),
                    password: password.clone(),
                    use_https,
                }
            }
            ConnectionTarget::LibSql { url, auth_token } => {
                let (use_https, rest) = if let Some(r) = url.strip_prefix("libsql://") {
                    (true, r)
                } else if let Some(r) = url.strip_prefix("https://") {
                    (true, r)
                } else if let Some(r) = url.strip_prefix("http://") {
                    (false, r)
                } else {
                    (true, url.as_str())
                };
                let rest = rest.trim_end_matches('/');
                let (host, port) = match rest.rsplit_once(':') {
                    Some((h, p)) => (h.to_string(), p.to_string()),
                    None => (
                        rest.to_string(),
                        if use_https { "443" } else { "8080" }.to_string(),
                    ),
                };
                Self {
                    host,
                    port,
                    database: String::new(),
                    user: "turso".to_string(),
                    password: auth_token.clone(),
                    use_https,
                }
            }
            ConnectionTarget::Sqlite { .. } | ConnectionTarget::DuckDb { .. } => {
                Self::defaults_for(cfg.engine())
            }
        }
    }

    pub fn from_url(engine: EngineKind, url: &str) -> Option<Self> {
        let cfg = match engine {
            EngineKind::Postgres => ConnectionConfig::from_postgres_uri("_", url).ok()?,
            EngineKind::MySql => ConnectionConfig::from_mysql_uri("_", url).ok()?,
            EngineKind::ClickHouse => ConnectionConfig::from_clickhouse_url("_", url).ok()?,
            EngineKind::Oracle => ConnectionConfig::from_oracle_uri("_", url).ok()?,
            EngineKind::LibSql => ConnectionConfig::from_libsql_url("_", url).ok()?,
            EngineKind::Sqlite | EngineKind::DuckDb => return None,
        };
        Some(Self::from_config(&cfg))
    }

    pub fn to_url(&self, engine: EngineKind) -> String {
        let host = if self.host.trim().is_empty() {
            "localhost"
        } else {
            self.host.trim()
        };
        let port = if self.port.trim().is_empty() {
            engine
                .default_port()
                .map(|p| p.to_string())
                .unwrap_or_default()
        } else {
            self.port.trim().to_string()
        };
        let db = self.database.trim();
        let user = self.user.trim();
        let password = &self.password;
        let auth = match (user.is_empty(), password.is_empty()) {
            (true, _) => String::new(),
            (false, true) => format!("{user}@"),
            (false, false) => format!("{user}:{password}@"),
        };
        let scheme = match engine {
            EngineKind::Postgres => "postgres",
            EngineKind::MySql => "mysql",
            EngineKind::Oracle => "oracle",
            EngineKind::ClickHouse => {
                if self.use_https {
                    "https"
                } else {
                    "http"
                }
            }
            EngineKind::LibSql => {
                let proto = if self.use_https { "libsql" } else { "http" };
                let host_port = if port == "443" && proto == "libsql" {
                    host.to_string()
                } else {
                    format!("{host}:{port}")
                };
                if password.is_empty() {
                    return format!("{proto}://{host_port}");
                }
                return format!("{proto}://{host_port}?authToken={password}");
            }
            EngineKind::Sqlite | EngineKind::DuckDb => return String::new(),
        };
        if db.is_empty() {
            format!("{scheme}://{auth}{host}:{port}")
        } else {
            format!("{scheme}://{auth}{host}:{port}/{db}")
        }
    }

    /// Build a connection URL with any password / auth token stripped for safe display in UI settings.
    pub fn to_redacted_url(&self, engine: EngineKind) -> String {
        let mut copy = self.clone();
        copy.password.clear();
        copy.to_url(engine)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EnvironmentTag {
    #[default]
    Local,
    Development,
    Staging,
    Production,
}

impl EnvironmentTag {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Local => "LOCAL",
            Self::Development => "DEV",
            Self::Staging => "STAGING",
            Self::Production => "PROD",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Local => Self::Development,
            Self::Development => Self::Staging,
            Self::Staging => Self::Production,
            Self::Production => Self::Local,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
}

impl SslMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Disable => "Disable",
            Self::Prefer => "Prefer",
            Self::Require => "Require",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Disable => Self::Prefer,
            Self::Prefer => Self::Require,
            Self::Require => Self::Disable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SshAuth {
    Agent,
    KeyFile {
        path: PathBuf,
        #[serde(default)]
        passphrase: String,
    },
    Password(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshTunnelConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuth,
}

impl SshTunnelConfig {
    pub fn key_file(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        key_path: impl Into<PathBuf>,
        passphrase: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            username: username.into(),
            auth: SshAuth::KeyFile {
                path: key_path.into(),
                passphrase: passphrase.into(),
            },
        }
    }

    pub fn password(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            username: username.into(),
            auth: SshAuth::Password(password.into()),
        }
    }

    pub fn summary(&self) -> String {
        format!("ssh://{}@{}:{}", self.username, self.host, self.port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionTarget {
    Sqlite {
        path: PathBuf,
        in_memory: bool,
    },
    Postgres {
        host: String,
        port: u16,
        database: String,
        user: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        ssl_mode: SslMode,
    },
    MySql {
        host: String,
        port: u16,
        database: String,
        user: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        ssl_mode: SslMode,
    },
    DuckDb {
        path: PathBuf,
        in_memory: bool,
    },
    ClickHouse {
        url: String,
        database: String,
        user: String,
        #[serde(default)]
        password: String,
    },
    Oracle {
        host: String,
        port: u16,
        service: String,
        user: String,
        #[serde(default)]
        password: String,
    },
    LibSql {
        url: String,
        #[serde(default)]
        auth_token: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub folder: Option<String>,
    pub target: ConnectionTarget,
    #[serde(default)]
    pub ssh_tunnel: Option<SshTunnelConfig>,
    pub read_only: bool,
    pub environment: EnvironmentTag,
}

pub const DEMO_CONNECTION_ID: Uuid = Uuid::from_u128(0x0000_0000_0000_0000_0000_0000_0000_0001);

impl ConnectionConfig {
    pub fn demo_sqlite() -> Self {
        Self {
            id: DEMO_CONNECTION_ID,
            name: "OpenGrip Demo (SQLite)".to_string(),
            folder: None,
            target: ConnectionTarget::Sqlite {
                path: PathBuf::from(":memory:"),
                in_memory: true,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Local,
        }
    }

    pub fn sqlite_file(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::Sqlite {
                path: path.into(),
                in_memory: false,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Local,
        }
    }

    pub fn duckdb_file(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::DuckDb {
                path: path.into(),
                in_memory: false,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Local,
        }
    }

    pub fn duckdb_memory(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::DuckDb {
                path: PathBuf::from(":memory:"),
                in_memory: true,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Local,
        }
    }

    pub fn postgres(
        name: impl Into<String>,
        host: impl Into<String>,
        port: u16,
        database: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::Postgres {
                host: host.into(),
                port,
                database: database.into(),
                user: user.into(),
                password: password.into(),
                ssl_mode: SslMode::Prefer,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Development,
        }
    }

    pub fn mysql(
        name: impl Into<String>,
        host: impl Into<String>,
        port: u16,
        database: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::MySql {
                host: host.into(),
                port,
                database: database.into(),
                user: user.into(),
                password: password.into(),
                ssl_mode: SslMode::Prefer,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Development,
        }
    }

    /// Parse a PostgreSQL URI such as `postgres://user:pass@localhost:5432/mydb?sslmode=require`.
    pub fn from_postgres_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let rest = trimmed
            .strip_prefix("postgres://")
            .or_else(|| trimmed.strip_prefix("postgresql://"))
            .ok_or_else(|| "URI must start with postgres:// or postgresql://".to_string())?;

        let (user, password, host, port, database, ssl_mode) =
            parse_sql_uri_parts(rest, 5432, "", whoami_default())?;

        let mut cfg = Self::postgres(name, host, port, database, user, password);
        if let ConnectionTarget::Postgres {
            ssl_mode: ref mut mode,
            ..
        } = cfg.target
        {
            *mode = ssl_mode;
        }
        Ok(cfg)
    }

    /// Parse a MySQL / MariaDB URI such as `mysql://root:pass@localhost:3306/mydb?sslmode=prefer`.
    pub fn from_mysql_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let rest = trimmed
            .strip_prefix("mysql://")
            .or_else(|| trimmed.strip_prefix("mariadb://"))
            .ok_or_else(|| "URI must start with mysql:// or mariadb://".to_string())?;

        let (user, password, host, port, database, ssl_mode) =
            parse_sql_uri_parts(rest, 3306, "mysql", "root".to_string())?;

        let mut cfg = Self::mysql(name, host, port, database, user, password);
        if let ConnectionTarget::MySql {
            ssl_mode: ref mut mode,
            ..
        } = cfg.target
        {
            *mode = ssl_mode;
        }
        Ok(cfg)
    }

    /// Parse a ClickHouse HTTP/HTTPS URL such as `http://default:pass@localhost:8123/default`.
    pub fn from_clickhouse_url(name: impl Into<String>, raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
            ("https", r)
        } else if let Some(r) = trimmed.strip_prefix("http://") {
            ("http", r)
        } else if let Some(r) = trimmed.strip_prefix("clickhouse://") {
            ("http", r)
        } else {
            return Err(
                "ClickHouse URL must start with http://, https://, or clickhouse://".into(),
            );
        };

        let (auth_part, host_db_part) = match rest.rsplit_once('@') {
            Some((auth, host_db)) => (Some(auth), host_db),
            None => (None, rest),
        };
        let (user, password) = match auth_part {
            Some(auth) => match auth.split_once(':') {
                Some((u, p)) => (u.to_string(), p.to_string()),
                None => (auth.to_string(), String::new()),
            },
            None => ("default".to_string(), String::new()),
        };

        let clean = host_db_part.split('?').next().unwrap_or(host_db_part);
        let (host_port, db) = match clean.split_once('/') {
            Some((hp, d)) => (hp, if d.is_empty() { "default" } else { d }),
            None => (clean, "default"),
        };

        if host_port.is_empty() {
            return Err("ClickHouse host cannot be empty".to_string());
        }
        let endpoint = if host_port.contains(':') {
            format!("{scheme}://{host_port}")
        } else {
            let default_port = if scheme == "https" { 8443 } else { 8123 };
            format!("{scheme}://{host_port}:{default_port}")
        };

        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::ClickHouse {
                url: endpoint,
                database: db.to_string(),
                user,
                password,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    /// Parse an Oracle URI such as `oracle://user:pass@localhost:1521/FREEPDB1`.
    pub fn from_oracle_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let rest = trimmed
            .strip_prefix("oracle://")
            .or_else(|| trimmed.strip_prefix("oracles://"))
            .ok_or_else(|| {
                "Oracle URI must start with oracle:// (e.g. oracle://user:pass@localhost:1521/FREEPDB1)"
                    .to_string()
            })?;

        let (user, password, host, port, service, _) =
            parse_sql_uri_parts(rest, 1521, "FREEPDB1", "system".to_string())?;

        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::Oracle {
                host,
                port,
                service,
                user,
                password,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    /// Parse a LibSQL / Turso URL such as `libsql://mydb-org.turso.io?authToken=...` or `http://127.0.0.1:8080`.
    pub fn from_libsql_url(name: impl Into<String>, raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let (base_part, query_part) = match trimmed.split_once('?') {
            Some((b, q)) => (b, Some(q)),
            None => (trimmed, None),
        };
        if !(base_part.starts_with("libsql://")
            || base_part.starts_with("https://")
            || base_part.starts_with("http://"))
        {
            return Err("LibSQL URL must start with libsql://, https://, or http://".into());
        }
        let mut auth_token = String::new();
        if let Some(q) = query_part {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    if k.eq_ignore_ascii_case("authtoken") || k.eq_ignore_ascii_case("token") {
                        auth_token = v.to_string();
                    }
                }
            }
        }
        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::LibSql {
                url: base_part.trim_end_matches('/').to_string(),
                auth_token,
            },
            ssh_tunnel: None,
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    pub fn engine(&self) -> EngineKind {
        match self.target {
            ConnectionTarget::Sqlite { .. } => EngineKind::Sqlite,
            ConnectionTarget::Postgres { .. } => EngineKind::Postgres,
            ConnectionTarget::MySql { .. } => EngineKind::MySql,
            ConnectionTarget::DuckDb { .. } => EngineKind::DuckDb,
            ConnectionTarget::ClickHouse { .. } => EngineKind::ClickHouse,
            ConnectionTarget::Oracle { .. } => EngineKind::Oracle,
            ConnectionTarget::LibSql { .. } => EngineKind::LibSql,
        }
    }

    /// Return a clone with plaintext secrets cleared for safe disk storage.
    pub fn redacted_for_storage(&self) -> Self {
        let mut copy = self.clone();
        match &mut copy.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::Oracle { password, .. } => password.clear(),
            ConnectionTarget::LibSql { auth_token, .. } => auth_token.clear(),
            ConnectionTarget::Sqlite { .. } | ConnectionTarget::DuckDb { .. } => {}
        }
        if let Some(ref mut ssh) = copy.ssh_tunnel {
            match &mut ssh.auth {
                SshAuth::KeyFile { passphrase, .. } => passphrase.clear(),
                SshAuth::Password(p) => p.clear(),
                SshAuth::Agent => {}
            }
        }
        copy
    }

    pub fn db_password(&self) -> Option<&str> {
        match &self.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::Oracle { password, .. }
                if !password.is_empty() =>
            {
                Some(password.as_str())
            }
            ConnectionTarget::LibSql { auth_token, .. } if !auth_token.is_empty() => {
                Some(auth_token.as_str())
            }
            _ => None,
        }
    }

    pub fn set_db_password(&mut self, secret: impl Into<String>) {
        let secret = secret.into();
        match &mut self.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::Oracle { password, .. } => *password = secret,
            ConnectionTarget::LibSql { auth_token, .. } => *auth_token = secret,
            ConnectionTarget::Sqlite { .. } | ConnectionTarget::DuckDb { .. } => {}
        }
    }

    /// Reconstruct an editable URI or file path with plaintext passwords / tokens stripped.
    pub fn redacted_connection_string(&self) -> String {
        self.redacted_for_storage().connection_string()
    }

    pub fn ssh_secret(&self) -> Option<&str> {
        self.ssh_tunnel.as_ref().and_then(|ssh| match &ssh.auth {
            SshAuth::KeyFile { passphrase, .. } if !passphrase.is_empty() => {
                Some(passphrase.as_str())
            }
            SshAuth::Password(p) if !p.is_empty() => Some(p.as_str()),
            _ => None,
        })
    }

    /// Reconstruct an editable URI or file path string for prefilling the Edit Connection dialog.
    pub fn connection_string(&self) -> String {
        match &self.target {
            ConnectionTarget::Sqlite { path, in_memory }
            | ConnectionTarget::DuckDb { path, in_memory } => {
                if *in_memory {
                    ":memory:".to_string()
                } else {
                    path.display().to_string()
                }
            }
            ConnectionTarget::Postgres {
                host,
                port,
                database,
                user,
                password,
                ..
            } => {
                let db_suffix = if database.is_empty() {
                    String::new()
                } else {
                    format!("/{database}")
                };
                if password.is_empty() {
                    format!("postgres://{user}@{host}:{port}{db_suffix}")
                } else {
                    format!("postgres://{user}:{password}@{host}:{port}{db_suffix}")
                }
            }
            ConnectionTarget::MySql {
                host,
                port,
                database,
                user,
                password,
                ..
            } => {
                if password.is_empty() {
                    format!("mysql://{user}@{host}:{port}/{database}")
                } else {
                    format!("mysql://{user}:{password}@{host}:{port}/{database}")
                }
            }
            ConnectionTarget::ClickHouse {
                url,
                database,
                user,
                password,
            } => {
                let (scheme, host_part) = if let Some(rest) = url.strip_prefix("https://") {
                    ("https", rest)
                } else if let Some(rest) = url.strip_prefix("http://") {
                    ("http", rest)
                } else {
                    ("http", url.as_str())
                };
                let host_clean = host_part.trim_end_matches('/');
                if password.is_empty() {
                    format!("{scheme}://{user}@{host_clean}/{database}")
                } else {
                    format!("{scheme}://{user}:{password}@{host_clean}/{database}")
                }
            }
            ConnectionTarget::Oracle {
                host,
                port,
                service,
                user,
                password,
            } => {
                if password.is_empty() {
                    format!("oracle://{user}@{host}:{port}/{service}")
                } else {
                    format!("oracle://{user}:{password}@{host}:{port}/{service}")
                }
            }
            ConnectionTarget::LibSql { url, auth_token } => {
                if auth_token.is_empty() {
                    url.clone()
                } else {
                    format!("{url}?authToken={auth_token}")
                }
            }
        }
    }

    pub fn subtitle(&self) -> String {
        let base = match &self.target {
            ConnectionTarget::Sqlite { path, in_memory } => {
                if *in_memory {
                    "sqlite://:memory:".to_string()
                } else {
                    path.display().to_string()
                }
            }
            ConnectionTarget::DuckDb { path, in_memory } => {
                if *in_memory {
                    "duckdb://:memory:".to_string()
                } else {
                    format!("duckdb://{}", path.display())
                }
            }
            ConnectionTarget::Postgres {
                host,
                port,
                database,
                user,
                ssl_mode,
                ..
            } => {
                let db_part = if database.is_empty() {
                    " (all DBs)".to_string()
                } else {
                    format!("/{database}")
                };
                format!(
                    "postgres://{user}@{host}:{port}{db_part} (ssl={})",
                    ssl_mode.label().to_lowercase()
                )
            }
            ConnectionTarget::MySql {
                host,
                port,
                database,
                user,
                ssl_mode,
                ..
            } => format!(
                "mysql://{user}@{host}:{port}/{database} (ssl={})",
                ssl_mode.label().to_lowercase()
            ),
            ConnectionTarget::ClickHouse {
                url,
                database,
                user,
                ..
            } => format!("{url}/{database} ({user})"),
            ConnectionTarget::Oracle {
                host,
                port,
                service,
                user,
                ..
            } => format!("oracle://{user}@{host}:{port}/{service}"),
            ConnectionTarget::LibSql { url, .. } => url.clone(),
        };

        if let Some(ssh) = &self.ssh_tunnel {
            format!("{base} via {}", ssh.summary())
        } else {
            base
        }
    }
}

fn parse_sql_uri_parts(
    rest: &str,
    default_port: u16,
    default_db: &str,
    default_user: String,
) -> Result<(String, String, String, u16, String, SslMode), String> {
    let (auth_part, host_db_part) = match rest.rsplit_once('@') {
        Some((auth, host_db)) => (Some(auth), host_db),
        None => (None, rest),
    };

    let (user, password) = match auth_part {
        Some(auth) => match auth.split_once(':') {
            Some((u, p)) => (u.to_string(), p.to_string()),
            None => (auth.to_string(), String::new()),
        },
        None => (default_user, String::new()),
    };

    let (host_db_clean, query_str) = match host_db_part.split_once('?') {
        Some((before, q)) => (before, Some(q)),
        None => (host_db_part, None),
    };

    let mut ssl_mode = SslMode::Prefer;
    if let Some(query) = query_str {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k.eq_ignore_ascii_case("sslmode") || k.eq_ignore_ascii_case("ssl-mode") {
                    ssl_mode = match v.to_ascii_lowercase().as_str() {
                        "disable" | "disabled" => SslMode::Disable,
                        "prefer" | "preferred" | "allow" => SslMode::Prefer,
                        "require" | "required" | "verify-ca" | "verify-full" => SslMode::Require,
                        other => return Err(format!("Unsupported sslmode: {other}")),
                    };
                }
            }
        }
    }

    let (host_port, database) = match host_db_clean.split_once('/') {
        Some((hp, db)) => (hp, if db.is_empty() { default_db } else { db }),
        None => (host_db_clean, default_db),
    };

    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => {
            let parsed_port = p
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in URI: {p}"))?;
            (h, parsed_port)
        }
        None => (host_port, default_port),
    };

    if host.is_empty() {
        return Err("Host cannot be empty".to_string());
    }

    Ok((
        user,
        password,
        host.to_string(),
        port,
        database.to_string(),
        ssl_mode,
    ))
}

fn whoami_default() -> String {
    std::env::var("USER").unwrap_or_else(|_| "postgres".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_postgres_mysql_and_clickhouse_uris() {
        let pg = ConnectionConfig::from_postgres_uri(
            "Cloud PG",
            "postgres://alice:secret@db.example.com:5433/app_db?sslmode=require",
        )
        .unwrap();
        assert_eq!(pg.engine(), EngineKind::Postgres);
        assert_eq!(pg.db_password(), Some("secret"));
        assert_eq!(pg.redacted_for_storage().db_password(), None);

        let my = ConnectionConfig::from_mysql_uri(
            "Local MySQL",
            "mysql://root:pw@127.0.0.1:3306/shop?sslmode=disable",
        )
        .unwrap();
        assert_eq!(my.engine(), EngineKind::MySql);
        assert_eq!(my.db_password(), Some("pw"));

        let ch = ConnectionConfig::from_clickhouse_url(
            "Analytics CH",
            "https://analyst:tok@ch.example.com/events",
        )
        .unwrap();
        assert_eq!(ch.engine(), EngineKind::ClickHouse);
        assert_eq!(ch.db_password(), Some("tok"));

        assert_eq!(
            pg.connection_string(),
            "postgres://alice:secret@db.example.com:5433/app_db"
        );
        assert_eq!(
            my.connection_string(),
            "mysql://root:pw@127.0.0.1:3306/shop"
        );
        assert_eq!(
            ch.connection_string(),
            "https://analyst:tok@ch.example.com:8443/events"
        );

        let ora = ConnectionConfig::from_oracle_uri(
            "Prod Oracle",
            "oracle://hr:welcome1@ora.example.com:1521/ORCLPDB1",
        )
        .unwrap();
        assert_eq!(ora.engine(), EngineKind::Oracle);
        assert_eq!(ora.db_password(), Some("welcome1"));
        assert_eq!(
            ora.connection_string(),
            "oracle://hr:welcome1@ora.example.com:1521/ORCLPDB1"
        );
        assert_eq!(
            pg.redacted_connection_string(),
            "postgres://alice@db.example.com:5433/app_db"
        );
        assert_eq!(
            ora.redacted_connection_string(),
            "oracle://hr@ora.example.com:1521/ORCLPDB1"
        );
        let pg_fields = StructuredConnectionFields::from_config(&pg);
        assert_eq!(
            pg_fields.to_redacted_url(EngineKind::Postgres),
            "postgres://alice@db.example.com:5433/app_db"
        );
        let mut pg_clone = pg.redacted_for_storage();
        assert_eq!(pg_clone.db_password(), None);
        pg_clone.set_db_password("restored-pw");
        assert_eq!(pg_clone.db_password(), Some("restored-pw"));

        // PostgreSQL URI without a database name keeps database empty (for browsing all DBs)
        let pg_all = ConnectionConfig::from_postgres_uri(
            "PG Server",
            "postgres://alice@db.example.com:5432",
        )
        .unwrap();
        assert_eq!(
            pg_all.redacted_connection_string(),
            "postgres://alice@db.example.com:5432"
        );
    }
}

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    Sqlite,
    Postgres,
}

impl EngineKind {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::Postgres => "PostgreSQL",
        }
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

impl ConnectionConfig {
    pub fn demo_sqlite() -> Self {
        Self {
            id: Uuid::new_v4(),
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

    /// Parse a PostgreSQL URI such as `postgres://user:pass@localhost:5432/mydb?sslmode=require`.
    pub fn from_postgres_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let rest = trimmed
            .strip_prefix("postgres://")
            .or_else(|| trimmed.strip_prefix("postgresql://"))
            .ok_or_else(|| "URI must start with postgres:// or postgresql://".to_string())?;

        let (auth_part, host_db_part) = match rest.rsplit_once('@') {
            Some((auth, host_db)) => (Some(auth), host_db),
            None => (None, rest),
        };

        let (user, password) = match auth_part {
            Some(auth) => match auth.split_once(':') {
                Some((u, p)) => (u.to_string(), p.to_string()),
                None => (auth.to_string(), String::new()),
            },
            None => (whoami_default(), String::new()),
        };

        let (host_db_clean, query_str) = match host_db_part.split_once('?') {
            Some((before, q)) => (before, Some(q)),
            None => (host_db_part, None),
        };

        let mut ssl_mode = SslMode::Prefer;
        if let Some(query) = query_str {
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    if k.eq_ignore_ascii_case("sslmode") {
                        ssl_mode = match v.to_ascii_lowercase().as_str() {
                            "disable" => SslMode::Disable,
                            "prefer" | "allow" => SslMode::Prefer,
                            "require" | "verify-ca" | "verify-full" => SslMode::Require,
                            other => return Err(format!("Unsupported sslmode: {other}")),
                        };
                    }
                }
            }
        }

        let (host_port, database) = match host_db_clean.split_once('/') {
            Some((hp, db)) => (hp, if db.is_empty() { "postgres" } else { db }),
            None => (host_db_clean, "postgres"),
        };

        let (host, port) = match host_port.rsplit_once(':') {
            Some((h, p)) => {
                let parsed_port = p
                    .parse::<u16>()
                    .map_err(|_| format!("Invalid port in URI: {p}"))?;
                (h, parsed_port)
            }
            None => (host_port, 5432),
        };

        if host.is_empty() {
            return Err("Host cannot be empty".to_string());
        }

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

    pub fn engine(&self) -> EngineKind {
        match self.target {
            ConnectionTarget::Sqlite { .. } => EngineKind::Sqlite,
            ConnectionTarget::Postgres { .. } => EngineKind::Postgres,
        }
    }

    /// Return a clone with plaintext secrets cleared for safe disk storage.
    pub fn redacted_for_storage(&self) -> Self {
        let mut copy = self.clone();
        if let ConnectionTarget::Postgres {
            ref mut password, ..
        } = copy.target
        {
            password.clear();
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
            ConnectionTarget::Postgres { password, .. } if !password.is_empty() => {
                Some(password.as_str())
            }
            _ => None,
        }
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

    pub fn subtitle(&self) -> String {
        let base = match &self.target {
            ConnectionTarget::Sqlite { path, in_memory } => {
                if *in_memory {
                    "sqlite://:memory:".to_string()
                } else {
                    path.display().to_string()
                }
            }
            ConnectionTarget::Postgres {
                host,
                port,
                database,
                user,
                ssl_mode,
                ..
            } => format!(
                "postgres://{user}@{host}:{port}/{database} (ssl={})",
                ssl_mode.label().to_lowercase()
            ),
        };

        if let Some(ssh) = &self.ssh_tunnel {
            format!("{base} via {}", ssh.summary())
        } else {
            base
        }
    }
}

fn whoami_default() -> String {
    std::env::var("USER").unwrap_or_else(|_| "postgres".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_postgres_uri_with_sslmode() {
        let cfg = ConnectionConfig::from_postgres_uri(
            "Cloud PG",
            "postgres://alice:secret@db.example.com:5433/app_db?sslmode=require",
        )
        .unwrap();
        assert_eq!(cfg.engine(), EngineKind::Postgres);
        assert!(matches!(
            cfg.target,
            ConnectionTarget::Postgres {
                ssl_mode: SslMode::Require,
                ..
            }
        ));
        assert_eq!(cfg.db_password(), Some("secret"));
        assert_eq!(cfg.redacted_for_storage().db_password(), None);
    }
}

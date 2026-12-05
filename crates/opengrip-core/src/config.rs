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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SslMode {
    #[default]
    Disable,
    Prefer,
    Require,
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
        password: String,
        ssl_mode: SslMode,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    pub id: Uuid,
    pub name: String,
    pub target: ConnectionTarget,
    pub read_only: bool,
    pub environment: EnvironmentTag,
}

impl ConnectionConfig {
    pub fn demo_sqlite() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: "OpenGrip Demo (SQLite)".to_string(),
            target: ConnectionTarget::Sqlite {
                path: PathBuf::from(":memory:"),
                in_memory: true,
            },
            read_only: false,
            environment: EnvironmentTag::Local,
        }
    }

    pub fn sqlite_file(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            target: ConnectionTarget::Sqlite {
                path: path.into(),
                in_memory: false,
            },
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
            target: ConnectionTarget::Postgres {
                host: host.into(),
                port,
                database: database.into(),
                user: user.into(),
                password: password.into(),
                ssl_mode: SslMode::Disable,
            },
            read_only: false,
            environment: EnvironmentTag::Development,
        }
    }

    /// Parse a PostgreSQL URI such as `postgres://user:pass@localhost:5432/mydb`.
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

        // Strip query parameters if any
        let host_db_clean = host_db_part.split('?').next().unwrap_or(host_db_part);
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

        Ok(Self::postgres(name, host, port, database, user, password))
    }

    pub fn engine(&self) -> EngineKind {
        match self.target {
            ConnectionTarget::Sqlite { .. } => EngineKind::Sqlite,
            ConnectionTarget::Postgres { .. } => EngineKind::Postgres,
        }
    }

    pub fn subtitle(&self) -> String {
        match &self.target {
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
                ..
            } => format!("postgres://{user}@{host}:{port}/{database}"),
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
    fn parses_postgres_uri() {
        let cfg = ConnectionConfig::from_postgres_uri(
            "Local PG",
            "postgres://alice:secret@127.0.0.1:5433/app_db",
        )
        .unwrap();
        assert_eq!(cfg.engine(), EngineKind::Postgres);
        assert_eq!(cfg.subtitle(), "postgres://alice@127.0.0.1:5433/app_db");
    }
}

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
    MsSql,
    Snowflake,
    BigQuery,
    Redis,
    MongoDb,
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
            Self::MsSql => "SQL Server (MSSQL)",
            Self::Snowflake => "Snowflake",
            Self::BigQuery => "Google BigQuery",
            Self::Redis => "Redis",
            Self::MongoDb => "MongoDB",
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
            Self::MsSql => "MSSQL",
            Self::Snowflake => "Snowflake",
            Self::BigQuery => "BigQuery",
            Self::Redis => "Redis",
            Self::MongoDb => "MongoDB",
        }
    }

    pub fn is_file_based(&self) -> bool {
        matches!(self, Self::Sqlite | Self::DuckDb)
    }

    pub fn supports_password_change(&self) -> bool {
        matches!(
            self,
            Self::Postgres | Self::MySql | Self::Oracle | Self::MsSql
        )
    }

    pub fn default_port(&self) -> Option<u16> {
        match self {
            Self::Postgres => Some(5432),
            Self::MySql => Some(3306),
            Self::ClickHouse => Some(8123),
            Self::Oracle => Some(1521),
            Self::LibSql => Some(443),
            Self::MsSql => Some(1433),
            Self::Snowflake => Some(443),
            Self::BigQuery => Some(443),
            Self::Redis => Some(6379),
            Self::MongoDb => Some(27017),
            Self::Sqlite | Self::DuckDb => None,
        }
    }

    pub fn database_field_label(&self) -> &'static str {
        match self {
            Self::Oracle => "Service / SID",
            Self::LibSql => "Auth Token / DB",
            Self::Snowflake => "Database / Warehouse",
            Self::BigQuery => "Project / Dataset",
            Self::Redis => "DB Index (0-15)",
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
            EngineKind::MsSql => Self {
                host: "localhost".to_string(),
                port: "1433".to_string(),
                database: "master".to_string(),
                user: "sa".to_string(),
                password: String::new(),
                use_https: false,
            },
            EngineKind::Snowflake => Self {
                host: "xy12345.us-east-1.snowflakecomputing.com".to_string(),
                port: "443".to_string(),
                database: "MY_DB".to_string(),
                user: "COMPUTE_WH".to_string(),
                password: String::new(),
                use_https: true,
            },
            EngineKind::BigQuery => Self {
                host: "bigquery.googleapis.com".to_string(),
                port: "443".to_string(),
                database: "my-gcp-project".to_string(),
                user: "analytics".to_string(),
                password: String::new(),
                use_https: true,
            },
            EngineKind::Redis => Self {
                host: "localhost".to_string(),
                port: "6379".to_string(),
                database: "0".to_string(),
                user: String::new(),
                password: String::new(),
                use_https: false,
            },
            EngineKind::MongoDb => Self {
                host: "localhost".to_string(),
                port: "27017".to_string(),
                database: "admin".to_string(),
                user: String::new(),
                password: String::new(),
                use_https: false,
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
                tls,
                ..
            } => Self {
                host: host.clone(),
                port: port.to_string(),
                database: service.clone(),
                user: user.clone(),
                password: password.clone(),
                use_https: *tls,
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
            ConnectionTarget::MsSql {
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
            ConnectionTarget::Snowflake {
                account_url,
                warehouse,
                database,
                token,
                ..
            } => Self {
                host: account_url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .to_string(),
                port: "443".to_string(),
                database: database.clone(),
                user: warehouse.clone(),
                password: token.clone(),
                use_https: true,
            },
            ConnectionTarget::BigQuery {
                project_id,
                dataset,
                token,
            } => Self {
                host: "bigquery.googleapis.com".to_string(),
                port: "443".to_string(),
                database: project_id.clone(),
                user: dataset.clone(),
                password: token.clone(),
                use_https: true,
            },
            ConnectionTarget::Redis {
                host,
                port,
                db_index,
                username,
                password,
                tls,
            } => Self {
                host: host.clone(),
                port: port.to_string(),
                database: db_index.to_string(),
                user: username.clone(),
                password: password.clone(),
                use_https: *tls,
            },
            ConnectionTarget::MongoDb {
                host,
                port,
                database,
                user,
                password,
                srv,
                options,
            } => Self {
                host: host.clone(),
                port: port.to_string(),
                database: if options.is_empty() {
                    database.clone()
                } else {
                    format!("{database}?{options}")
                },
                user: user.clone(),
                password: password.clone(),
                use_https: *srv,
            },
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
            EngineKind::MsSql => ConnectionConfig::from_mssql_uri("_", url).ok()?,
            EngineKind::Snowflake => ConnectionConfig::from_snowflake_url("_", url).ok()?,
            EngineKind::BigQuery => ConnectionConfig::from_bigquery_url("_", url).ok()?,
            EngineKind::Redis => ConnectionConfig::from_redis_uri("_", url).ok()?,
            EngineKind::MongoDb => ConnectionConfig::from_mongodb_uri("_", url).ok()?,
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
            EngineKind::Oracle => {
                if self.use_https {
                    "oracles"
                } else {
                    "oracle"
                }
            }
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
            EngineKind::MsSql => "mssql",
            EngineKind::Snowflake => {
                let wh = if user.is_empty() { "COMPUTE_WH" } else { user };
                return format!("snowflake://{host}/{db}?warehouse={wh}");
            }
            EngineKind::BigQuery => {
                let ds = if user.is_empty() { "default" } else { user };
                return format!("bigquery://{db}/{ds}");
            }
            EngineKind::Redis => {
                if self.use_https {
                    "rediss"
                } else {
                    "redis"
                }
            }
            EngineKind::MongoDb => {
                if self.use_https {
                    return format!("mongodb+srv://{auth}{host}/{db}");
                }
                "mongodb"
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

/// Result of parsing a connection URL (native URI or JDBC URL) across any supported engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedConnectionUrl {
    pub engine: EngineKind,
    pub fields: StructuredConnectionFields,
    pub ssl_mode: Option<SslMode>,
    pub ssl_root_cert: Option<PathBuf>,
    pub oracle_conn_type: Option<OracleConnectionType>,
    pub suggested_name: Option<String>,
    pub file_path: Option<String>,
    pub normalized_uri: Option<String>,
}

fn compute_suggested_connection_name(
    engine: EngineKind,
    fields: &StructuredConnectionFields,
    file_path: Option<&str>,
) -> Option<String> {
    if engine.is_file_based() {
        let p = file_path?.trim();
        if p.is_empty() || p == ":memory:" {
            return Some(match engine {
                EngineKind::DuckDb => "DuckDB In-Memory".to_string(),
                _ => "SQLite In-Memory".to_string(),
            });
        }
        return std::path::Path::new(p)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
    }
    let host = fields.host.trim();
    let db = fields
        .database
        .trim()
        .split('?')
        .next()
        .unwrap_or("")
        .trim();
    if !host.is_empty() && !db.is_empty() {
        Some(format!("{host} / {db}"))
    } else if !host.is_empty() {
        Some(host.to_string())
    } else if !db.is_empty() {
        Some(db.to_string())
    } else {
        None
    }
}

fn parse_mssql_jdbc_url(rest: &str) -> Option<ParsedConnectionUrl> {
    let mut parts = rest.split(';');
    let host_port = parts.next()?.trim();
    if host_port.is_empty() {
        return None;
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h.trim().to_string(), p.trim().parse::<u16>().ok()?),
        None => (host_port.to_string(), 1433u16),
    };
    if host.is_empty() {
        return None;
    }
    let mut database = "master".to_string();
    let mut user = "sa".to_string();
    let mut password = String::new();
    let mut ssl_mode: Option<SslMode> = None;

    for pair in parts {
        let trimmed = pair.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            match k.trim().to_ascii_lowercase().as_str() {
                "databasename" | "database" => {
                    if !v.trim().is_empty() {
                        database = v.trim().to_string();
                    }
                }
                "user" | "username" => {
                    user = v.trim().to_string();
                }
                "password" => {
                    password = v.to_string();
                }
                "encrypt" => {
                    if v.trim().eq_ignore_ascii_case("true") {
                        ssl_mode = Some(SslMode::Require);
                    } else if v.trim().eq_ignore_ascii_case("false") {
                        ssl_mode = Some(SslMode::Disable);
                    }
                }
                "trustservercertificate" => {
                    if v.trim().eq_ignore_ascii_case("true")
                        && ssl_mode == Some(SslMode::VerifyFull)
                    {
                        ssl_mode = Some(SslMode::Require);
                    }
                }
                _ => {}
            }
        }
    }

    let fields = StructuredConnectionFields {
        host,
        port: port.to_string(),
        database,
        user,
        password,
        use_https: false,
    };
    let normalized_uri = Some(fields.to_url(EngineKind::MsSql));
    let suggested_name = compute_suggested_connection_name(EngineKind::MsSql, &fields, None);
    Some(ParsedConnectionUrl {
        engine: EngineKind::MsSql,
        fields,
        ssl_mode,
        ssl_root_cert: None,
        oracle_conn_type: None,
        suggested_name,
        file_path: None,
        normalized_uri,
    })
}

fn parse_oracle_jdbc_url(rest: &str) -> Option<ParsedConnectionUrl> {
    let (creds, after_at) = rest.split_once('@')?;
    let (user, password) = {
        let trimmed = creds.trim();
        if trimmed.is_empty() {
            ("system".to_string(), String::new())
        } else if let Some((u, p)) = trimmed.split_once('/') {
            (percent_decode_simple(u), percent_decode_simple(p))
        } else {
            (percent_decode_simple(trimmed), String::new())
        }
    };
    let clean = after_at.trim().trim_start_matches("//");
    let (host, port, service, conn_type) = if let Some((hp, svc)) = clean.split_once('/') {
        let (h, p) = match hp.rsplit_once(':') {
            Some((h, p)) => (h.trim().to_string(), p.trim().parse::<u16>().ok()?),
            None => (hp.trim().to_string(), 1521u16),
        };
        let svc_clean = svc.split('?').next().unwrap_or(svc).trim().to_string();
        if h.is_empty() || svc_clean.is_empty() {
            return None;
        }
        (h, p, svc_clean, OracleConnectionType::ServiceName)
    } else {
        let segs: Vec<&str> = clean.split(':').collect();
        if segs.len() == 3 {
            let h = segs[0].trim().to_string();
            let p = segs[1].trim().parse::<u16>().ok()?;
            let sid = segs[2]
                .split('?')
                .next()
                .unwrap_or(segs[2])
                .trim()
                .to_string();
            if h.is_empty() || sid.is_empty() {
                return None;
            }
            (h, p, sid, OracleConnectionType::Sid)
        } else if segs.len() == 2 {
            let h = segs[0].trim().to_string();
            let p = segs[1].trim().parse::<u16>().ok()?;
            if h.is_empty() {
                return None;
            }
            (
                h,
                p,
                "FREEPDB1".to_string(),
                OracleConnectionType::ServiceName,
            )
        } else {
            return None;
        }
    };

    let fields = StructuredConnectionFields {
        host,
        port: port.to_string(),
        database: service,
        user,
        password,
        use_https: false,
    };
    let normalized_uri = Some(fields.to_url(EngineKind::Oracle));
    let suggested_name = compute_suggested_connection_name(EngineKind::Oracle, &fields, None);
    Some(ParsedConnectionUrl {
        engine: EngineKind::Oracle,
        fields,
        ssl_mode: None,
        ssl_root_cert: None,
        oracle_conn_type: Some(conn_type),
        suggested_name,
        file_path: None,
        normalized_uri,
    })
}

/// Auto-detect engine and parse any supported native or JDBC connection URL.
pub fn parse_connection_url_any(
    url: &str,
    fallback_engine: EngineKind,
) -> Option<ParsedConnectionUrl> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    let (is_jdbc, effective, effective_lower) = if lower.starts_with("jdbc:") {
        let rest = &trimmed[5..];
        (true, rest, rest.to_ascii_lowercase())
    } else {
        (false, trimmed, lower)
    };

    // File-based engines (sqlite / duckdb)
    for (prefix, engine) in [
        ("sqlite://", EngineKind::Sqlite),
        ("sqlite:", EngineKind::Sqlite),
        ("duckdb://", EngineKind::DuckDb),
        ("duckdb:", EngineKind::DuckDb),
    ] {
        if effective_lower.starts_with(prefix) {
            let raw_path = &effective[prefix.len()..];
            let clean = raw_path.split('?').next().unwrap_or(raw_path).trim();
            let clean = clean.strip_prefix("file:").unwrap_or(clean);
            let file_path = if clean.is_empty() {
                if engine == EngineKind::DuckDb {
                    ":memory:".to_string()
                } else {
                    return None;
                }
            } else {
                clean.to_string()
            };
            let fields = StructuredConnectionFields::defaults_for(engine);
            let suggested_name =
                compute_suggested_connection_name(engine, &fields, Some(&file_path));
            return Some(ParsedConnectionUrl {
                engine,
                fields,
                ssl_mode: None,
                ssl_root_cert: None,
                oracle_conn_type: None,
                suggested_name,
                normalized_uri: Some(file_path.clone()),
                file_path: Some(file_path),
            });
        }
    }

    // Oracle JDBC forms (`jdbc:oracle:thin:@//host:port/service`, `jdbc:oracle:oci:...`)
    for prefix in ["oracle:thin:", "oracle:oci:"] {
        if effective_lower.starts_with(prefix) {
            return parse_oracle_jdbc_url(&effective[prefix.len()..]);
        }
    }

    // MSSQL JDBC semicolon form (`jdbc:sqlserver://host:1433;databaseName=db;user=u;password=p`)
    if effective_lower.starts_with("sqlserver://") && effective.contains(';') {
        return parse_mssql_jdbc_url(&effective["sqlserver://".len()..]);
    }

    // Network engines
    let (engine, normalized_input): (EngineKind, String) = if effective_lower
        .starts_with("postgresql://")
    {
        (
            EngineKind::Postgres,
            format!("postgresql://{}", &effective["postgresql://".len()..]),
        )
    } else if effective_lower.starts_with("postgres://") {
        (
            EngineKind::Postgres,
            format!("postgres://{}", &effective["postgres://".len()..]),
        )
    } else if effective_lower.starts_with("mysql://") {
        (
            EngineKind::MySql,
            format!("mysql://{}", &effective["mysql://".len()..]),
        )
    } else if effective_lower.starts_with("mariadb://") {
        (
            EngineKind::MySql,
            format!("mariadb://{}", &effective["mariadb://".len()..]),
        )
    } else if effective_lower.starts_with("mssql://") {
        (
            EngineKind::MsSql,
            format!("mssql://{}", &effective["mssql://".len()..]),
        )
    } else if effective_lower.starts_with("sqlserver://") {
        (
            EngineKind::MsSql,
            format!("sqlserver://{}", &effective["sqlserver://".len()..]),
        )
    } else if effective_lower.starts_with("oracles://") {
        (
            EngineKind::Oracle,
            format!("oracles://{}", &effective["oracles://".len()..]),
        )
    } else if effective_lower.starts_with("oracle://") {
        (
            EngineKind::Oracle,
            format!("oracle://{}", &effective["oracle://".len()..]),
        )
    } else if effective_lower.starts_with("clickhouse:https://") {
        (
            EngineKind::ClickHouse,
            format!("https://{}", &effective["clickhouse:https://".len()..]),
        )
    } else if effective_lower.starts_with("clickhouse:http://") {
        (
            EngineKind::ClickHouse,
            format!("http://{}", &effective["clickhouse:http://".len()..]),
        )
    } else if effective_lower.starts_with("clickhouses://") {
        (
            EngineKind::ClickHouse,
            format!("https://{}", &effective["clickhouses://".len()..]),
        )
    } else if effective_lower.starts_with("clickhouse://") || effective_lower.starts_with("ch://") {
        let prefix_len = if effective_lower.starts_with("clickhouse://") {
            "clickhouse://".len()
        } else {
            "ch://".len()
        };
        (
            EngineKind::ClickHouse,
            format!("http://{}", &effective[prefix_len..]),
        )
    } else if effective_lower.starts_with("libsql://") {
        (
            EngineKind::LibSql,
            format!("libsql://{}", &effective["libsql://".len()..]),
        )
    } else if effective_lower.starts_with("rediss://") {
        (
            EngineKind::Redis,
            format!("rediss://{}", &effective["rediss://".len()..]),
        )
    } else if effective_lower.starts_with("redis://") {
        (
            EngineKind::Redis,
            format!("redis://{}", &effective["redis://".len()..]),
        )
    } else if effective_lower.starts_with("mongodb+srv://") {
        (
            EngineKind::MongoDb,
            format!("mongodb+srv://{}", &effective["mongodb+srv://".len()..]),
        )
    } else if effective_lower.starts_with("mongodb://") {
        (
            EngineKind::MongoDb,
            format!("mongodb://{}", &effective["mongodb://".len()..]),
        )
    } else if effective_lower.starts_with("snowflake://") {
        (
            EngineKind::Snowflake,
            format!("snowflake://{}", &effective["snowflake://".len()..]),
        )
    } else if effective_lower.starts_with("bigquery://") {
        (
            EngineKind::BigQuery,
            format!("bigquery://{}", &effective["bigquery://".len()..]),
        )
    } else if effective_lower.starts_with("http://") || effective_lower.starts_with("https://") {
        let chosen = if matches!(fallback_engine, EngineKind::ClickHouse | EngineKind::LibSql) {
            fallback_engine
        } else {
            EngineKind::ClickHouse
        };
        (chosen, effective.to_string())
    } else if !is_jdbc && fallback_engine == EngineKind::Oracle && effective.starts_with('(') {
        (EngineKind::Oracle, effective.to_string())
    } else {
        return None;
    };

    let fields = StructuredConnectionFields::from_url(engine, &normalized_input)?;
    let (ssl_mode, ssl_root_cert) = if matches!(
        engine,
        EngineKind::Postgres | EngineKind::MySql | EngineKind::MsSql
    ) {
        ConnectionConfig::extract_uri_ssl_params(&normalized_input)
    } else {
        (None, None)
    };
    let oracle_conn_type = if engine == EngineKind::Oracle {
        if effective.starts_with('(') {
            Some(OracleConnectionType::UrlOnly)
        } else {
            Some(OracleConnectionType::ServiceName)
        }
    } else {
        None
    };
    let suggested_name = compute_suggested_connection_name(engine, &fields, None);
    let normalized_uri = if is_jdbc || effective_lower.starts_with("clickhouse") {
        Some(normalized_input)
    } else {
        None
    };

    Some(ParsedConnectionUrl {
        engine,
        fields,
        ssl_mode,
        ssl_root_cert,
        oracle_conn_type,
        suggested_name,
        file_path: None,
        normalized_uri,
    })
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
pub enum OracleConnectionType {
    #[default]
    ServiceName,
    Sid,
    Tns,
    UrlOnly,
}

impl OracleConnectionType {
    pub const ALL: &'static [Self] = &[Self::ServiceName, Self::Sid, Self::Tns, Self::UrlOnly];

    pub fn label(&self) -> &'static str {
        match self {
            Self::ServiceName => "Service Name",
            Self::Sid => "SID",
            Self::Tns => "TNS",
            Self::UrlOnly => "URL Only",
        }
    }

    pub fn service_field_label(&self) -> &'static str {
        match self {
            Self::ServiceName => "Service Name",
            Self::Sid => "SID",
            Self::Tns => "TNS Alias",
            Self::UrlOnly => "Connect URL / Descriptor",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::ServiceName => Self::Sid,
            Self::Sid => Self::Tns,
            Self::Tns => Self::UrlOnly,
            Self::UrlOnly => Self::ServiceName,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AuthType {
    #[default]
    UserAndPassword,
    NoAuth,
    PgPass,
    AwsRdsIam,
}

impl AuthType {
    pub fn label(&self) -> &'static str {
        match self {
            Self::UserAndPassword => "User & Password",
            Self::NoAuth => "No Auth",
            Self::PgPass => "pgpass",
            Self::AwsRdsIam => "AWS RDS IAM",
        }
    }

    pub fn supported_for(engine: EngineKind) -> &'static [Self] {
        match engine {
            EngineKind::Postgres => &[
                Self::UserAndPassword,
                Self::PgPass,
                Self::NoAuth,
                Self::AwsRdsIam,
            ],
            EngineKind::MySql => &[Self::UserAndPassword, Self::NoAuth, Self::AwsRdsIam],
            EngineKind::Oracle
            | EngineKind::MsSql
            | EngineKind::ClickHouse
            | EngineKind::MongoDb
            | EngineKind::Redis => &[Self::UserAndPassword, Self::NoAuth],
            EngineKind::Sqlite
            | EngineKind::DuckDb
            | EngineKind::LibSql
            | EngineKind::Snowflake
            | EngineKind::BigQuery => &[Self::UserAndPassword],
        }
    }

    pub fn next_for(self, engine: EngineKind) -> Self {
        let supported = Self::supported_for(engine);
        let idx = supported.iter().position(|&a| a == self).unwrap_or(0);
        supported[(idx + 1) % supported.len()]
    }

    pub fn uses_username(&self) -> bool {
        matches!(self, Self::UserAndPassword | Self::PgPass | Self::AwsRdsIam)
    }

    pub fn uses_password(&self) -> bool {
        matches!(self, Self::UserAndPassword)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl SslMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Disable => "Disable",
            Self::Prefer => "Prefer",
            Self::Require => "Require",
            Self::VerifyCa => "Verify CA",
            Self::VerifyFull => "Verify Full",
        }
    }

    pub fn as_uri_value(&self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }

    pub fn verifies_cert(&self) -> bool {
        matches!(self, Self::VerifyCa | Self::VerifyFull)
    }

    pub fn next(self) -> Self {
        match self {
            Self::Disable => Self::Prefer,
            Self::Prefer => Self::Require,
            Self::Require => Self::VerifyCa,
            Self::VerifyCa => Self::VerifyFull,
            Self::VerifyFull => Self::Disable,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ssl_root_cert: Option<PathBuf>,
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
        /// Connect over TCPS (`oracles://`), one-way TLS against the system roots.
        #[serde(default)]
        tls: bool,
        #[serde(default)]
        connection_type: OracleConnectionType,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tns_admin: Option<PathBuf>,
    },
    LibSql {
        url: String,
        #[serde(default)]
        auth_token: String,
    },
    MsSql {
        host: String,
        port: u16,
        database: String,
        user: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        ssl_mode: SslMode,
    },
    Snowflake {
        account_url: String,
        warehouse: String,
        database: String,
        #[serde(default)]
        schema: String,
        #[serde(default)]
        token: String,
    },
    BigQuery {
        project_id: String,
        #[serde(default)]
        dataset: String,
        #[serde(default)]
        token: String,
    },
    Redis {
        host: String,
        port: u16,
        #[serde(default)]
        db_index: u8,
        /// ACL username (Redis 6+); empty means the `default` user / legacy `requirepass`.
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
        /// Connect over TLS (`rediss://`).
        #[serde(default)]
        tls: bool,
    },
    MongoDb {
        host: String,
        port: u16,
        database: String,
        #[serde(default)]
        user: String,
        #[serde(default)]
        password: String,
        /// `mongodb+srv://`: the hosts come from DNS, and `port` is unused.
        #[serde(default)]
        srv: bool,
        /// URL query string (`authSource=admin&tls=true`), without the `?`.
        #[serde(default)]
        options: String,
    },
}

/// Optional enterprise authentication & TLS settings (auth mode, URL-only, AWS IAM RDS tokens, mTLS client certs, ProxyJump).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnterpriseAuthConfig {
    #[serde(default)]
    pub auth_type: AuthType,
    #[serde(default)]
    pub url_only: bool,
    #[serde(default)]
    pub aws_iam_region: Option<String>,
    #[serde(default)]
    pub mtls_client_cert: Option<String>,
    #[serde(default)]
    pub mtls_client_key: Option<String>,
    #[serde(default)]
    pub mtls_ca_cert: Option<String>,
    #[serde(default)]
    pub ssh_proxy_jump: Option<String>,
}

/// Parsed host entry from `~/.ssh/config` for one-click SSH tunnel auto-fill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshConfigHost {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

/// Parse OpenSSH `~/.ssh/config` text into concrete non-wildcard host entries.
pub fn parse_ssh_config(text: &str) -> Vec<SshConfigHost> {
    let mut hosts = Vec::new();
    let mut current: Option<SshConfigHost> = None;

    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let val = parts.collect::<Vec<_>>().join(" ");
        if val.is_empty() {
            continue;
        }
        match key.to_ascii_lowercase().as_str() {
            "host" => {
                if let Some(h) = current.take() {
                    if !h.alias.contains('*') && !h.alias.contains('?') {
                        hosts.push(h);
                    }
                }
                let first_alias = val.split_whitespace().next().unwrap_or("").to_string();
                current = Some(SshConfigHost {
                    alias: first_alias.clone(),
                    hostname: first_alias,
                    user: whoami_default(),
                    port: 22,
                    identity_file: None,
                    proxy_jump: None,
                });
            }
            "hostname" => {
                if let Some(ref mut h) = current {
                    h.hostname = val;
                }
            }
            "user" => {
                if let Some(ref mut h) = current {
                    h.user = val;
                }
            }
            "port" => {
                if let Some(ref mut h) = current {
                    if let Ok(p) = val.parse::<u16>() {
                        h.port = p;
                    }
                }
            }
            "identityfile" => {
                if let Some(ref mut h) = current {
                    h.identity_file = Some(val);
                }
            }
            "proxyjump" => {
                if let Some(ref mut h) = current {
                    h.proxy_jump = Some(val);
                }
            }
            _ => {}
        }
    }
    if let Some(h) = current {
        if !h.alias.contains('*') && !h.alias.contains('?') {
            hosts.push(h);
        }
    }
    hosts
}

/// Load host aliases from `~/.ssh/config` if present.
pub fn load_user_ssh_config_hosts() -> Vec<SshConfigHost> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let path = PathBuf::from(home).join(".ssh").join("config");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_ssh_config(&text)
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
    #[serde(default)]
    pub enterprise_auth: EnterpriseAuthConfig,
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
            enterprise_auth: EnterpriseAuthConfig::default(),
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
            enterprise_auth: EnterpriseAuthConfig::default(),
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
            enterprise_auth: EnterpriseAuthConfig::default(),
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
            enterprise_auth: EnterpriseAuthConfig::default(),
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
                ssl_root_cert: None,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        }
    }

    /// Return the configured login/username if this engine authenticates with one.
    pub fn credential_username(&self) -> Option<&str> {
        match &self.target {
            ConnectionTarget::Postgres { user, .. }
            | ConnectionTarget::MySql { user, .. }
            | ConnectionTarget::Oracle { user, .. }
            | ConnectionTarget::MsSql { user, .. }
            | ConnectionTarget::ClickHouse { user, .. }
            | ConnectionTarget::MongoDb { user, .. } => Some(user.as_str()),
            ConnectionTarget::Redis { username, .. } => Some(username.as_str()),
            ConnectionTarget::Sqlite { .. }
            | ConnectionTarget::DuckDb { .. }
            | ConnectionTarget::LibSql { .. }
            | ConnectionTarget::Snowflake { .. }
            | ConnectionTarget::BigQuery { .. } => None,
        }
    }

    /// Return the configured password or access token, if this engine uses one.
    pub fn credential_password(&self) -> Option<&str> {
        match &self.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::Oracle { password, .. }
            | ConnectionTarget::MsSql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::Redis { password, .. }
            | ConnectionTarget::MongoDb { password, .. } => Some(password.as_str()),
            ConnectionTarget::LibSql { auth_token, .. } => Some(auth_token.as_str()),
            ConnectionTarget::Snowflake { token, .. }
            | ConnectionTarget::BigQuery { token, .. } => Some(token.as_str()),
            ConnectionTarget::Sqlite { .. } | ConnectionTarget::DuckDb { .. } => None,
        }
    }

    /// Update the configured password or access token on this connection target.
    /// Returns `true` if the target supports a password/token.
    pub fn set_credential_password(&mut self, new_password: impl Into<String>) -> bool {
        let new_password = new_password.into();
        match &mut self.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::Oracle { password, .. }
            | ConnectionTarget::MsSql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::Redis { password, .. }
            | ConnectionTarget::MongoDb { password, .. } => {
                *password = new_password;
                true
            }
            ConnectionTarget::LibSql { auth_token, .. } => {
                *auth_token = new_password;
                true
            }
            ConnectionTarget::Snowflake { token, .. }
            | ConnectionTarget::BigQuery { token, .. } => {
                *token = new_password;
                true
            }
            ConnectionTarget::Sqlite { .. } | ConnectionTarget::DuckDb { .. } => false,
        }
    }

    /// Whether this connection's engine supports proactive in-band password changes.
    pub fn supports_password_change(&self) -> bool {
        self.engine().supports_password_change()
            && self.effective_auth_type() == AuthType::UserAndPassword
    }

    /// Exact reset command/SQL hint shown when a server rejects an expired password
    /// before an in-band password change can be negotiated.
    pub fn expired_password_reset_hint(&self) -> Option<String> {
        match &self.target {
            ConnectionTarget::MySql {
                host, port, user, ..
            } => {
                let u = if user.is_empty() {
                    "root"
                } else {
                    user.as_str()
                };
                Some(format!(
                    "mysql --connect-expired-password -h {host} -P {port} -u {u} -p -e \"ALTER USER USER() IDENTIFIED BY '<new_password>';\""
                ))
            }
            ConnectionTarget::MsSql { user, .. } => {
                let u = if user.is_empty() { "sa" } else { user.as_str() };
                let escaped_user = u.replace(']', "]]");
                Some(format!(
                    "ALTER LOGIN [{escaped_user}] WITH PASSWORD = '<new_password>' OLD_PASSWORD = '<current_password>';"
                ))
            }
            ConnectionTarget::Postgres { user, .. } => {
                let u = if user.is_empty() {
                    "CURRENT_USER"
                } else {
                    user.as_str()
                };
                Some(format!(
                    "ALTER USER \"{}\" WITH PASSWORD '<new_password>' VALID UNTIL 'infinity';",
                    u.replace('"', "\"\"")
                ))
            }
            ConnectionTarget::Oracle { user, .. } => {
                let u = if user.is_empty() {
                    "USER"
                } else {
                    user.as_str()
                };
                Some(format!(
                    "ALTER USER \"{}\" IDENTIFIED BY \"<new_password>\" REPLACE \"<current_password>\";",
                    u.replace('"', "\"\"")
                ))
            }
            _ => None,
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
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        }
    }

    /// Parse a PostgreSQL URI such as `postgres://user:pass@localhost:5432/mydb?sslmode=require&sslrootcert=/path/to/ca.pem`.
    pub fn from_postgres_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let rest = trimmed
            .strip_prefix("postgres://")
            .or_else(|| trimmed.strip_prefix("postgresql://"))
            .ok_or_else(|| "URI must start with postgres:// or postgresql://".to_string())?;

        let parts = parse_sql_uri_parts(rest, 5432, "", whoami_default())?;

        let mut cfg = Self::postgres(
            name,
            parts.host,
            parts.port,
            parts.database,
            parts.user,
            parts.password,
        );
        if let ConnectionTarget::Postgres {
            ssl_mode: ref mut mode,
            ssl_root_cert: ref mut root_cert,
            ..
        } = cfg.target
        {
            *mode = parts.ssl_mode;
            *root_cert = parts.ssl_root_cert;
        }
        Ok(cfg)
    }

    /// Extract explicit `sslmode` and `sslrootcert` query parameters from a Postgres/MySQL URI.
    pub fn extract_uri_ssl_params(uri: &str) -> (Option<SslMode>, Option<PathBuf>) {
        let trimmed = uri.trim();
        let authority_end = trimmed.rfind('@').unwrap_or(0);
        let Some(q_idx) = trimmed[authority_end..].find('?') else {
            return (None, None);
        };
        let query = &trimmed[authority_end + q_idx + 1..];
        let mut ssl_mode = None;
        let mut ssl_root_cert = None;
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k.eq_ignore_ascii_case("sslmode") || k.eq_ignore_ascii_case("ssl-mode") {
                    ssl_mode = parse_ssl_mode_str(v).ok();
                } else if k.eq_ignore_ascii_case("sslrootcert")
                    || k.eq_ignore_ascii_case("ssl-root-cert")
                {
                    ssl_root_cert = parse_ssl_root_cert_value(v);
                }
            }
        }
        (ssl_mode, ssl_root_cert)
    }

    /// Parse a MySQL / MariaDB URI such as `mysql://root:pass@localhost:3306/mydb?sslmode=prefer`.
    pub fn from_mysql_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let rest = trimmed
            .strip_prefix("mysql://")
            .or_else(|| trimmed.strip_prefix("mariadb://"))
            .ok_or_else(|| "URI must start with mysql:// or mariadb://".to_string())?;

        let parts = parse_sql_uri_parts(rest, 3306, "mysql", "root".to_string())?;

        let mut cfg = Self::mysql(
            name,
            parts.host,
            parts.port,
            parts.database,
            parts.user,
            parts.password,
        );
        if let ConnectionTarget::MySql {
            ssl_mode: ref mut mode,
            ..
        } = cfg.target
        {
            *mode = parts.ssl_mode;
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
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    /// Parse an Oracle URI such as `oracle://user:pass@localhost:1521/FREEPDB1`,
    /// `oracles://user:pass@host:2484/ORCL`, or a raw Oracle connect descriptor `(DESCRIPTION=...)`.
    pub fn from_oracle_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        if trimmed.starts_with('(') {
            return Ok(Self {
                id: Uuid::new_v4(),
                name: name.into(),
                folder: None,
                target: ConnectionTarget::Oracle {
                    host: String::new(),
                    port: 1521,
                    service: trimmed.to_string(),
                    user: String::new(),
                    password: String::new(),
                    tls: false,
                    connection_type: OracleConnectionType::UrlOnly,
                    tns_admin: None,
                },
                ssh_tunnel: None,
                enterprise_auth: EnterpriseAuthConfig {
                    url_only: true,
                    ..EnterpriseAuthConfig::default()
                },
                read_only: false,
                environment: EnvironmentTag::Development,
            });
        }
        let (tls, rest) = match trimmed.strip_prefix("oracles://") {
            Some(rest) => (true, rest),
            None => (
                false,
                trimmed.strip_prefix("oracle://").ok_or_else(|| {
                    "Oracle URI must start with oracle://, oracles://, or an Oracle (DESCRIPTION=...) descriptor"
                        .to_string()
                })?,
            ),
        };

        let parts = parse_sql_uri_parts(rest, 1521, "FREEPDB1", "system".to_string())?;

        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::Oracle {
                host: parts.host,
                port: parts.port,
                service: parts.database,
                user: parts.user,
                password: parts.password,
                tls,
                connection_type: OracleConnectionType::ServiceName,
                tns_admin: None,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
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
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    pub fn from_mssql_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let rest = trimmed
            .strip_prefix("mssql://")
            .or_else(|| trimmed.strip_prefix("sqlserver://"))
            .unwrap_or(trimmed);
        let parts = parse_sql_uri_parts(rest, 1433, "master", "sa".to_string())?;
        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::MsSql {
                host: parts.host,
                port: parts.port,
                database: parts.database,
                user: parts.user,
                password: parts.password,
                ssl_mode: parts.ssl_mode,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    pub fn from_snowflake_url(name: impl Into<String>, url: &str) -> Result<Self, String> {
        let trimmed = url.trim();
        let rest = trimmed
            .strip_prefix("snowflake://")
            .or_else(|| trimmed.strip_prefix("https://"))
            .unwrap_or(trimmed);
        let (path_part, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (host, db) = path_part.split_once('/').unwrap_or((path_part, "MY_DB"));
        let mut warehouse = "COMPUTE_WH".to_string();
        let mut schema = "PUBLIC".to_string();
        let mut token = String::new();
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                match k.to_ascii_lowercase().as_str() {
                    "warehouse" => warehouse = v.to_string(),
                    "schema" => schema = v.to_string(),
                    "token" => token = v.to_string(),
                    _ => {}
                }
            }
        }
        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::Snowflake {
                account_url: format!("https://{}", host.trim_end_matches('/')),
                warehouse,
                database: db.trim().to_string(),
                schema,
                token,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    pub fn from_bigquery_url(name: impl Into<String>, url: &str) -> Result<Self, String> {
        let trimmed = url.trim();
        let rest = trimmed
            .strip_prefix("bigquery://")
            .unwrap_or(trimmed)
            .trim_end_matches('/');
        let (project_id, dataset) = rest.split_once('/').unwrap_or((rest, ""));
        if project_id.trim().is_empty() {
            return Err("BigQuery project ID cannot be empty".to_string());
        }
        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::BigQuery {
                project_id: project_id.trim().to_string(),
                dataset: dataset.trim().to_string(),
                token: String::new(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    pub fn from_redis_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let (tls, rest) = match trimmed.strip_prefix("rediss://") {
            Some(rest) => (true, rest),
            None => (false, trimmed.strip_prefix("redis://").unwrap_or(trimmed)),
        };
        let parts = parse_sql_uri_parts(rest, 6379, "0", String::new())?;
        let db_index = parts.database.parse::<u8>().unwrap_or(0);
        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::Redis {
                host: parts.host,
                port: parts.port,
                db_index,
                username: parts.user,
                password: parts.password,
                tls,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    pub fn from_mongodb_uri(name: impl Into<String>, uri: &str) -> Result<Self, String> {
        let trimmed = uri.trim();
        let srv = trimmed.starts_with("mongodb+srv://");
        let rest = trimmed
            .strip_prefix("mongodb://")
            .or_else(|| trimmed.strip_prefix("mongodb+srv://"))
            .unwrap_or(trimmed);
        // The options follow the host part; a `?` before the `@` belongs to the password.
        let authority_end = rest.rfind('@').unwrap_or(0);
        let (rest, options) = match rest[authority_end..].find('?') {
            Some(at) => (&rest[..authority_end + at], &rest[authority_end + at + 1..]),
            None => (rest, ""),
        };
        let parts = parse_sql_uri_parts(rest, 27017, "admin", String::new())?;
        Ok(Self {
            id: Uuid::new_v4(),
            name: name.into(),
            folder: None,
            target: ConnectionTarget::MongoDb {
                host: parts.host,
                port: parts.port,
                database: parts.database,
                user: parts.user,
                password: parts.password,
                srv,
                options: options.to_string(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        })
    }

    pub fn effective_auth_type(&self) -> AuthType {
        if self.enterprise_auth.auth_type != AuthType::UserAndPassword {
            return self.enterprise_auth.auth_type;
        }
        if self
            .enterprise_auth
            .aws_iam_region
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty())
        {
            return AuthType::AwsRdsIam;
        }
        AuthType::UserAndPassword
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
            ConnectionTarget::MsSql { .. } => EngineKind::MsSql,
            ConnectionTarget::Snowflake { .. } => EngineKind::Snowflake,
            ConnectionTarget::BigQuery { .. } => EngineKind::BigQuery,
            ConnectionTarget::Redis { .. } => EngineKind::Redis,
            ConnectionTarget::MongoDb { .. } => EngineKind::MongoDb,
        }
    }

    /// Return a clone with plaintext secrets cleared for safe disk storage.
    pub fn redacted_for_storage(&self) -> Self {
        let mut copy = self.clone();
        match &mut copy.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::Oracle { password, .. }
            | ConnectionTarget::MsSql { password, .. }
            | ConnectionTarget::Redis { password, .. }
            | ConnectionTarget::MongoDb { password, .. } => password.clear(),
            ConnectionTarget::LibSql { auth_token, .. } => auth_token.clear(),
            ConnectionTarget::Snowflake { token, .. }
            | ConnectionTarget::BigQuery { token, .. } => token.clear(),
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
            | ConnectionTarget::MsSql { password, .. }
            | ConnectionTarget::Redis { password, .. }
            | ConnectionTarget::MongoDb { password, .. }
                if !password.is_empty() =>
            {
                Some(password.as_str())
            }
            ConnectionTarget::LibSql { auth_token, .. } if !auth_token.is_empty() => {
                Some(auth_token.as_str())
            }
            ConnectionTarget::Snowflake { token, .. }
            | ConnectionTarget::BigQuery { token, .. }
                if !token.is_empty() =>
            {
                Some(token.as_str())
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
            | ConnectionTarget::Oracle { password, .. }
            | ConnectionTarget::MsSql { password, .. }
            | ConnectionTarget::Redis { password, .. }
            | ConnectionTarget::MongoDb { password, .. } => *password = secret,
            ConnectionTarget::LibSql { auth_token, .. } => *auth_token = secret,
            ConnectionTarget::Snowflake { token, .. }
            | ConnectionTarget::BigQuery { token, .. } => *token = secret,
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
                tls,
                connection_type,
                ..
            } => match connection_type {
                OracleConnectionType::UrlOnly => service.clone(),
                OracleConnectionType::Tns => format!("oracle://{user}@tns/{service}"),
                OracleConnectionType::ServiceName | OracleConnectionType::Sid => {
                    let scheme = if *tls { "oracles" } else { "oracle" };
                    if password.is_empty() {
                        format!("{scheme}://{user}@{host}:{port}/{service}")
                    } else {
                        format!("{scheme}://{user}:{password}@{host}:{port}/{service}")
                    }
                }
            },
            ConnectionTarget::LibSql { url, auth_token } => {
                if auth_token.is_empty() {
                    url.clone()
                } else {
                    format!("{url}?authToken={auth_token}")
                }
            }
            ConnectionTarget::MsSql {
                host,
                port,
                database,
                user,
                password,
                ..
            } => {
                if password.is_empty() {
                    format!("mssql://{user}@{host}:{port}/{database}")
                } else {
                    format!("mssql://{user}:{password}@{host}:{port}/{database}")
                }
            }
            ConnectionTarget::Snowflake {
                account_url,
                warehouse,
                database,
                ..
            } => format!(
                "snowflake://{}/{database}?warehouse={warehouse}",
                account_url.trim_start_matches("https://")
            ),
            ConnectionTarget::BigQuery {
                project_id,
                dataset,
                ..
            } => format!("bigquery://{project_id}/{dataset}"),
            ConnectionTarget::Redis {
                host,
                port,
                db_index,
                username,
                password,
                tls,
            } => {
                let scheme = if *tls { "rediss" } else { "redis" };
                match (username.is_empty(), password.is_empty()) {
                    (true, true) => format!("{scheme}://{host}:{port}/{db_index}"),
                    (false, true) => format!("{scheme}://{username}@{host}:{port}/{db_index}"),
                    _ => format!("{scheme}://{username}:{password}@{host}:{port}/{db_index}"),
                }
            }
            ConnectionTarget::MongoDb {
                host,
                port,
                database,
                user,
                password,
                srv,
                options,
            } => {
                let auth = match (user.is_empty(), password.is_empty()) {
                    (true, _) => String::new(),
                    (false, true) => format!("{user}@"),
                    (false, false) => format!("{user}:{password}@"),
                };
                let address = if *srv {
                    format!("mongodb+srv://{auth}{host}")
                } else {
                    format!("mongodb://{auth}{host}:{port}")
                };
                let query = if options.is_empty() {
                    String::new()
                } else {
                    format!("?{options}")
                };
                format!("{address}/{database}{query}")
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
                    ssl_mode.as_uri_value()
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
                ssl_mode.as_uri_value()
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
                tls,
                connection_type,
                ..
            } => match connection_type {
                OracleConnectionType::ServiceName => {
                    let scheme = if *tls { "oracles" } else { "oracle" };
                    format!("{scheme}://{user}@{host}:{port}/{service}")
                }
                OracleConnectionType::Sid => {
                    let scheme = if *tls { "oracles" } else { "oracle" };
                    format!("{scheme}://{user}@{host}:{port}:{service} (SID)")
                }
                OracleConnectionType::Tns => format!("oracle://{user}@tns/{service}"),
                OracleConnectionType::UrlOnly => format!("oracle (URL): {service}"),
            },
            ConnectionTarget::LibSql { url, .. } => url.clone(),
            ConnectionTarget::MsSql {
                host,
                port,
                database,
                user,
                ..
            } => format!("mssql://{user}@{host}:{port}/{database}"),
            ConnectionTarget::Snowflake {
                account_url,
                warehouse,
                database,
                ..
            } => format!("{account_url} · {database} ({warehouse})"),
            ConnectionTarget::BigQuery {
                project_id,
                dataset,
                ..
            } => format!("bigquery://{project_id}/{dataset}"),
            ConnectionTarget::Redis {
                host,
                port,
                db_index,
                username,
                tls,
                ..
            } => {
                let scheme = if *tls { "rediss" } else { "redis" };
                if username.is_empty() {
                    format!("{scheme}://{host}:{port}/{db_index}")
                } else {
                    format!("{scheme}://{username}@{host}:{port}/{db_index}")
                }
            }
            ConnectionTarget::MongoDb {
                host,
                port,
                database,
                ..
            } => format!("mongodb://{host}:{port}/{database}"),
        };

        if let Some(ssh) = &self.ssh_tunnel {
            format!("{base} via {}", ssh.summary())
        } else {
            base
        }
    }
}

struct SqlUriParts {
    user: String,
    password: String,
    host: String,
    port: u16,
    database: String,
    ssl_mode: SslMode,
    ssl_root_cert: Option<PathBuf>,
}

fn parse_ssl_mode_str(v: &str) -> Result<SslMode, String> {
    match v.trim().to_ascii_lowercase().as_str() {
        "disable" | "disabled" => Ok(SslMode::Disable),
        "prefer" | "preferred" | "allow" => Ok(SslMode::Prefer),
        "require" | "required" => Ok(SslMode::Require),
        "verify-ca" | "verify_ca" => Ok(SslMode::VerifyCa),
        "verify-full" | "verify_full" => Ok(SslMode::VerifyFull),
        other => Err(format!("Unsupported sslmode: {other}")),
    }
}

fn parse_ssl_root_cert_value(v: &str) -> Option<PathBuf> {
    let trimmed = v.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("system") {
        None
    } else {
        Some(PathBuf::from(percent_decode_simple(trimmed)))
    }
}

fn percent_decode_simple(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_sql_uri_parts(
    rest: &str,
    default_port: u16,
    default_db: &str,
    default_user: String,
) -> Result<SqlUriParts, String> {
    let (auth_part, host_db_part) = match rest.rsplit_once('@') {
        Some((auth, host_db)) => (Some(auth), host_db),
        None => (None, rest),
    };

    let (user, password) = match auth_part {
        Some(auth) => match auth.split_once(':') {
            Some((u, p)) => (percent_decode_simple(u), percent_decode_simple(p)),
            None => (percent_decode_simple(auth), String::new()),
        },
        None => (default_user, String::new()),
    };

    let (host_db_clean, query_str) = match host_db_part.split_once('?') {
        Some((before, q)) => (before, Some(q)),
        None => (host_db_part, None),
    };

    let mut ssl_mode = SslMode::Prefer;
    let mut ssl_root_cert = None;
    if let Some(query) = query_str {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k.eq_ignore_ascii_case("sslmode") || k.eq_ignore_ascii_case("ssl-mode") {
                    ssl_mode = parse_ssl_mode_str(v)?;
                } else if k.eq_ignore_ascii_case("sslrootcert")
                    || k.eq_ignore_ascii_case("ssl-root-cert")
                {
                    ssl_root_cert = parse_ssl_root_cert_value(v);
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

    Ok(SqlUriParts {
        user,
        password,
        host: host.to_string(),
        port,
        database: database.to_string(),
        ssl_mode,
        ssl_root_cert,
    })
}

fn whoami_default() -> String {
    std::env::var("USER").unwrap_or_else(|_| "postgres".to_string())
}

fn expand_home_path(path: &std::path::Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if raw == "~" {
        if let Some(h) = home {
            return PathBuf::from(h);
        }
    } else if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(h) = home
    {
        return PathBuf::from(h).join(rest);
    }
    path.to_path_buf()
}

/// Default `.pgpass` file location (`$PGPASSFILE`, `~/.pgpass`, or `%APPDATA%\postgresql\pgpass.conf`).
pub fn default_pgpass_path() -> Option<PathBuf> {
    if let Some(env_path) = std::env::var_os("PGPASSFILE").filter(|v| !v.is_empty()) {
        return Some(expand_home_path(std::path::Path::new(&env_path)));
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return Some(
                PathBuf::from(appdata)
                    .join("postgresql")
                    .join("pgpass.conf"),
            );
        }
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join(".pgpass"))
}

fn split_pgpass_fields(line: &str) -> Option<[String; 5]> {
    let mut fields: Vec<String> = Vec::with_capacity(5);
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
            } else {
                cur.push('\\');
            }
        } else if ch == ':' && fields.len() < 4 {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    fields.push(cur);
    if fields.len() == 5 {
        Some([
            fields.remove(0),
            fields.remove(0),
            fields.remove(0),
            fields.remove(0),
            fields.remove(0),
        ])
    } else {
        None
    }
}

/// Match a PostgreSQL `.pgpass` file's contents against `(host, port, database, user)`.
pub fn parse_pgpass_password(
    content: &str,
    host: &str,
    port: u16,
    database: &str,
    user: &str,
) -> Option<String> {
    let port_str = port.to_string();
    let effective_db = if database.is_empty() {
        "postgres"
    } else {
        database
    };
    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some([f_host, f_port, f_db, f_user, f_pass]) = split_pgpass_fields(line) else {
            continue;
        };
        let host_ok = f_host == "*" || f_host == host;
        let port_ok = f_port == "*" || f_port == port_str;
        let db_ok = f_db == "*" || f_db == effective_db || f_db == database;
        let user_ok = f_user == "*" || f_user == user;
        if host_ok && port_ok && db_ok && user_ok {
            return Some(f_pass);
        }
    }
    None
}

/// Resolve a PostgreSQL password from `~/.pgpass` (or `$PGPASSFILE` / `path_override`).
pub fn resolve_pgpass_password(
    host: &str,
    port: u16,
    database: &str,
    user: &str,
    path_override: Option<&std::path::Path>,
) -> Result<String, String> {
    let path = path_override
        .map(expand_home_path)
        .or_else(default_pgpass_path)
        .ok_or_else(|| "Could not locate ~/.pgpass (HOME and PGPASSFILE are unset)".to_string())?;
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read pgpass file '{}': {e}", path.display()))?;
    parse_pgpass_password(&content, host, port, database, user).ok_or_else(|| {
        format!(
            "No matching entry in '{}' for {}:{}:{}:{}",
            path.display(),
            host,
            port,
            if database.is_empty() {
                "postgres"
            } else {
                database
            },
            user
        )
    })
}

/// Parse Oracle `tnsnames.ora` content into `(alias, connect_descriptor)` pairs.
pub fn parse_tnsnames_ora(content: &str) -> Vec<(String, String)> {
    // Strip `#` comments line-by-line while keeping spacing clean.
    let mut cleaned = String::with_capacity(content.len());
    for line in content.lines() {
        let uncommented = line.split('#').next().unwrap_or("");
        cleaned.push_str(uncommented);
        cleaned.push('\n');
    }

    let mut entries = Vec::new();
    let bytes = cleaned.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b'(' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let aliases_raw = cleaned[name_start..i].trim();
        i += 1; // skip '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'(' {
            continue;
        }
        let desc_start = i;
        let mut depth = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => {
                    depth = depth.saturating_sub(1);
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        let descriptor: String = cleaned[desc_start..i]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("");
        if descriptor.starts_with('(') && descriptor.ends_with(')') {
            for alias in aliases_raw.split(',') {
                let a = alias.trim();
                if !a.is_empty() {
                    entries.push((a.to_string(), descriptor.clone()));
                }
            }
        }
    }
    entries
}

/// Resolve an Oracle TNS alias from an explicit `tns_admin` file/directory or standard `$TNS_ADMIN` paths.
pub fn resolve_tns_alias(
    alias: &str,
    tns_admin: Option<&std::path::Path>,
) -> Result<String, String> {
    let alias_trimmed = alias.trim();
    if alias_trimmed.is_empty() {
        return Err("TNS alias cannot be empty".to_string());
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = tns_admin.filter(|p| !p.as_os_str().is_empty()) {
        let expanded = expand_home_path(p);
        if expanded.is_dir() {
            candidates.push(expanded.join("tnsnames.ora"));
        } else {
            candidates.push(expanded);
        }
    } else {
        if let Some(env_dir) = std::env::var_os("TNS_ADMIN").filter(|v| !v.is_empty()) {
            let p = expand_home_path(std::path::Path::new(&env_dir));
            candidates.push(if p.is_dir() {
                p.join("tnsnames.ora")
            } else {
                p
            });
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let h = PathBuf::from(home);
            candidates.push(h.join("network").join("admin").join("tnsnames.ora"));
            candidates.push(h.join(".tnsnames.ora"));
        }
        candidates.push(PathBuf::from("/etc/tnsnames.ora"));
    }

    let mut checked = Vec::new();
    for path in candidates {
        checked.push(path.display().to_string());
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some((_, desc)) = parse_tnsnames_ora(&content)
            .into_iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(alias_trimmed))
        {
            return Ok(desc);
        }
        return Err(format!(
            "TNS alias '{alias_trimmed}' not found in '{}'",
            path.display()
        ));
    }

    Err(format!(
        "Could not locate tnsnames.ora for TNS alias '{alias_trimmed}' (checked: {})",
        checked.join(", ")
    ))
}

#[cfg(test)]
mod mongo_uri_tests {
    use super::*;

    #[test]
    fn mongodb_urls_keep_scheme_and_options() {
        for url in [
            "mongodb://localhost:27017/shop",
            "mongodb://app:p?w@db.example.com:27018/shop?authSource=admin&tls=true",
            "mongodb+srv://app:pw@cluster0.example.net/shop?retryWrites=true",
        ] {
            let config = ConnectionConfig::from_mongodb_uri("m", url).unwrap();
            let fields = StructuredConnectionFields::from_url(EngineKind::MongoDb, url).unwrap();
            assert_eq!(fields.to_url(EngineKind::MongoDb), url);
            assert_eq!(config.engine(), EngineKind::MongoDb);
        }
        let config =
            ConnectionConfig::from_mongodb_uri("m", "mongodb://app:p?w@host/shop?authSource=admin")
                .unwrap();
        assert_eq!(config.db_password(), Some("p?w"));
        // Saved connections from before these fields existed still load.
        let old = r#"{"MongoDb":{"host":"h","port":1,"database":"d"}}"#;
        assert!(serde_json::from_str::<ConnectionTarget>(old).is_ok());
    }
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

    #[test]
    fn redis_uri_parses_acl_user_and_tls() {
        let cfg =
            ConnectionConfig::from_redis_uri("r", "rediss://app:s3cret@cache.example.com:6380/2")
                .unwrap();
        match &cfg.target {
            ConnectionTarget::Redis {
                host,
                port,
                db_index,
                username,
                password,
                tls,
            } => {
                assert_eq!(host, "cache.example.com");
                assert_eq!(*port, 6380);
                assert_eq!(*db_index, 2);
                assert_eq!(username, "app");
                assert_eq!(password, "s3cret");
                assert!(*tls);
            }
            other => panic!("unexpected target {other:?}"),
        }
        assert_eq!(
            cfg.redacted_connection_string(),
            "rediss://app@cache.example.com:6380/2"
        );
    }

    #[test]
    fn redis_uri_without_user_keeps_legacy_password_form() {
        let cfg = ConnectionConfig::from_redis_uri("r", "redis://:pw@localhost:6379/0").unwrap();
        match &cfg.target {
            ConnectionTarget::Redis {
                username,
                password,
                tls,
                ..
            } => {
                assert!(username.is_empty());
                assert_eq!(password, "pw");
                assert!(!*tls);
            }
            other => panic!("unexpected target {other:?}"),
        }
        assert_eq!(cfg.redacted_connection_string(), "redis://localhost:6379/0");
    }

    #[test]
    fn oracle_uri_sets_tls_for_oracles_scheme() {
        let plain =
            ConnectionConfig::from_oracle_uri("o", "oracle://scott:tiger@db:1521/ORCL").unwrap();
        let secure =
            ConnectionConfig::from_oracle_uri("o", "oracles://scott:tiger@db:2484/ORCL").unwrap();
        assert!(matches!(
            plain.target,
            ConnectionTarget::Oracle { tls: false, .. }
        ));
        assert!(matches!(
            secure.target,
            ConnectionTarget::Oracle {
                tls: true,
                port: 2484,
                ..
            }
        ));
        assert_eq!(
            secure.redacted_connection_string(),
            "oracles://scott@db:2484/ORCL"
        );
    }

    const ALL_ENGINES: [EngineKind; 12] = [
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

    #[test]
    fn engine_kind_environment_tag_ssl_mode_and_ssh_tunnel_helpers() {
        for engine in ALL_ENGINES {
            assert!(!engine.display_name().is_empty());
            assert!(!engine.short_tag().is_empty());
            assert!(!engine.database_field_label().is_empty());
            assert_eq!(
                engine.is_file_based(),
                matches!(engine, EngineKind::Sqlite | EngineKind::DuckDb)
            );
            assert_eq!(engine.default_port().is_none(), engine.is_file_based());
        }
        assert_eq!(EngineKind::Oracle.database_field_label(), "Service / SID");
        assert_eq!(EngineKind::LibSql.database_field_label(), "Auth Token / DB");
        assert_eq!(
            EngineKind::Snowflake.database_field_label(),
            "Database / Warehouse"
        );
        assert_eq!(
            EngineKind::BigQuery.database_field_label(),
            "Project / Dataset"
        );
        assert_eq!(EngineKind::Redis.database_field_label(), "DB Index (0-15)");
        assert_eq!(EngineKind::Postgres.database_field_label(), "Database");

        // EnvironmentTag full cycle
        let envs = [
            (EnvironmentTag::Local, "LOCAL", EnvironmentTag::Development),
            (EnvironmentTag::Development, "DEV", EnvironmentTag::Staging),
            (
                EnvironmentTag::Staging,
                "STAGING",
                EnvironmentTag::Production,
            ),
            (EnvironmentTag::Production, "PROD", EnvironmentTag::Local),
        ];
        for (tag, label, next) in envs {
            assert_eq!(tag.label(), label);
            assert_eq!(tag.next(), next);
        }

        // SslMode full cycle
        let modes = [
            (
                SslMode::Disable,
                "Disable",
                "disable",
                false,
                SslMode::Prefer,
            ),
            (SslMode::Prefer, "Prefer", "prefer", false, SslMode::Require),
            (
                SslMode::Require,
                "Require",
                "require",
                false,
                SslMode::VerifyCa,
            ),
            (
                SslMode::VerifyCa,
                "Verify CA",
                "verify-ca",
                true,
                SslMode::VerifyFull,
            ),
            (
                SslMode::VerifyFull,
                "Verify Full",
                "verify-full",
                true,
                SslMode::Disable,
            ),
        ];
        for (mode, label, uri_val, verifies, next) in modes {
            assert_eq!(mode.label(), label);
            assert_eq!(mode.as_uri_value(), uri_val);
            assert_eq!(mode.verifies_cert(), verifies);
            assert_eq!(mode.next(), next);
        }

        // SshTunnelConfig constructors & summary
        let kf = SshTunnelConfig::key_file("bastion.local", 2222, "ops", "/keys/id_ed25519", "sec");
        assert_eq!(kf.summary(), "ssh://ops@bastion.local:2222");
        assert!(matches!(kf.auth, SshAuth::KeyFile { ref passphrase, .. } if passphrase == "sec"));

        let pw = SshTunnelConfig::password("jump.local", 22, "admin", "pw123");
        assert_eq!(pw.summary(), "ssh://admin@jump.local:22");
        assert_eq!(pw.auth, SshAuth::Password("pw123".to_string()));
    }

    #[test]
    fn parse_ssh_config_handles_comments_wildcards_multi_alias_and_errors() {
        let raw = r#"
# Directives before first Host are ignored
User ignored_user
Port 2200

Host *
    ServerAliveInterval 60

Host bastion-?
    HostName skip.example.com

Host prod prod-backup # inline comment
    HostName 10.0.0.5
    User deploy
    Port 2222
    IdentityFile ~/.ssh/prod_key
    ProxyJump jump.internal
    UnknownDirective value
    User

Host badport
    HostName 10.0.0.6
    Port not_a_port

Host *.internal
    User wildcard_eof
"#;
        let hosts = parse_ssh_config(raw);
        assert_eq!(hosts.len(), 2);

        assert_eq!(hosts[0].alias, "prod");
        assert_eq!(hosts[0].hostname, "10.0.0.5");
        assert_eq!(hosts[0].user, "deploy");
        assert_eq!(hosts[0].port, 2222);
        assert_eq!(hosts[0].identity_file.as_deref(), Some("~/.ssh/prod_key"));
        assert_eq!(hosts[0].proxy_jump.as_deref(), Some("jump.internal"));

        assert_eq!(hosts[1].alias, "badport");
        assert_eq!(hosts[1].hostname, "10.0.0.6");
        assert_eq!(hosts[1].port, 22);
        assert_eq!(hosts[1].identity_file, None);
        assert_eq!(hosts[1].proxy_jump, None);

        // Trailing non-wildcard host at EOF is also flushed
        let single = parse_ssh_config("Host solo\n  HostName solo.local\n");
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].hostname, "solo.local");
    }

    #[test]
    fn parses_libsql_mssql_snowflake_bigquery_and_uri_error_cases() {
        // LibSQL
        let lib1 = ConnectionConfig::from_libsql_url(
            "Turso",
            "libsql://mydb-org.turso.io/?authToken=tok123&other=1",
        )
        .unwrap();
        assert_eq!(lib1.engine(), EngineKind::LibSql);
        assert_eq!(lib1.db_password(), Some("tok123"));
        assert_eq!(
            lib1.connection_string(),
            "libsql://mydb-org.turso.io?authToken=tok123"
        );
        assert_eq!(
            lib1.redacted_connection_string(),
            "libsql://mydb-org.turso.io"
        );

        let lib2 =
            ConnectionConfig::from_libsql_url("Local", "http://127.0.0.1:8080?token=t2").unwrap();
        assert_eq!(lib2.db_password(), Some("t2"));
        let lib3 = ConnectionConfig::from_libsql_url("HTTPS", "https://db.turso.io").unwrap();
        assert_eq!(lib3.db_password(), None);
        assert!(ConnectionConfig::from_libsql_url("Bad", "postgres://host").is_err());

        // MSSQL (mssql:// and sqlserver://)
        let ms1 = ConnectionConfig::from_mssql_uri(
            "MS1",
            "mssql://sa:P@ss:word@sql.local:1434/app?sslmode=require",
        )
        .unwrap();
        assert_eq!(ms1.engine(), EngineKind::MsSql);
        assert_eq!(ms1.db_password(), Some("P@ss:word"));
        assert_eq!(
            ms1.connection_string(),
            "mssql://sa:P@ss:word@sql.local:1434/app"
        );
        let ms2 = ConnectionConfig::from_mssql_uri("MS2", "sqlserver://sql.local").unwrap();
        assert!(matches!(
            ms2.target,
            ConnectionTarget::MsSql {
                port: 1433,
                ref database,
                ref user,
                ..
            } if database == "master" && user == "sa"
        ));

        // Snowflake
        let sf = ConnectionConfig::from_snowflake_url(
            "SF",
            "snowflake://acct.snowflakecomputing.com/ANALYTICS?warehouse=WH_XL&schema=RAW&token=sftok&x=1",
        )
        .unwrap();
        assert_eq!(sf.engine(), EngineKind::Snowflake);
        assert_eq!(sf.db_password(), Some("sftok"));
        assert_eq!(
            sf.connection_string(),
            "snowflake://acct.snowflakecomputing.com/ANALYTICS?warehouse=WH_XL"
        );
        let sf2 =
            ConnectionConfig::from_snowflake_url("SF2", "https://acct.snowflakecomputing.com")
                .unwrap();
        assert!(matches!(
            sf2.target,
            ConnectionTarget::Snowflake {
                ref database,
                ref warehouse,
                ref schema,
                ..
            } if database == "MY_DB" && warehouse == "COMPUTE_WH" && schema == "PUBLIC"
        ));

        // BigQuery
        let bq = ConnectionConfig::from_bigquery_url("BQ", "bigquery://my-proj/events/").unwrap();
        assert_eq!(bq.engine(), EngineKind::BigQuery);
        assert_eq!(bq.connection_string(), "bigquery://my-proj/events");
        let bq2 = ConnectionConfig::from_bigquery_url("BQ2", "my-proj").unwrap();
        assert!(matches!(
            bq2.target,
            ConnectionTarget::BigQuery {
                ref project_id,
                ref dataset,
                ..
            } if project_id == "my-proj" && dataset.is_empty()
        ));
        assert!(ConnectionConfig::from_bigquery_url("BQErr", "bigquery:///").is_err());

        // postgresql:// and mariadb:// aliases, ClickHouse http/clickhouse/errors
        assert!(
            ConnectionConfig::from_postgres_uri(
                "PG",
                "postgresql://u:p@h:5432/d?ssl-mode=disabled"
            )
            .is_ok()
        );
        assert!(ConnectionConfig::from_postgres_uri("PG", "mysql://h/d").is_err());
        assert!(
            ConnectionConfig::from_mysql_uri("MY", "mariadb://u:p@h/d?sslmode=preferred").is_ok()
        );
        assert!(ConnectionConfig::from_mysql_uri("MY", "postgres://h/d").is_err());
        assert!(ConnectionConfig::from_oracle_uri("OR", "http://h/d").is_err());

        let ch_http =
            ConnectionConfig::from_clickhouse_url("CH1", "http://user@ch.local/").unwrap();
        assert_eq!(
            ch_http.connection_string(),
            "http://user@ch.local:8123/default"
        );
        let ch_scheme =
            ConnectionConfig::from_clickhouse_url("CH2", "clickhouse://ch.local:9000/logs?k=v")
                .unwrap();
        assert_eq!(
            ch_scheme.connection_string(),
            "http://default@ch.local:9000/logs"
        );
        assert!(ConnectionConfig::from_clickhouse_url("CHErr1", "ftp://ch.local").is_err());
        assert!(ConnectionConfig::from_clickhouse_url("CHErr2", "http:///db").is_err());

        // All sslmode aliases & parse_sql_uri_parts errors
        for (alias, expected) in [
            ("disable", SslMode::Disable),
            ("disabled", SslMode::Disable),
            ("prefer", SslMode::Prefer),
            ("preferred", SslMode::Prefer),
            ("allow", SslMode::Prefer),
            ("require", SslMode::Require),
            ("required", SslMode::Require),
            ("verify-ca", SslMode::VerifyCa),
            ("verify_ca", SslMode::VerifyCa),
            ("verify-full", SslMode::VerifyFull),
            ("verify_full", SslMode::VerifyFull),
        ] {
            let cfg = ConnectionConfig::from_postgres_uri(
                "PG",
                &format!("postgres://u:a:b@c@host:5432/db?foo=bar&sslmode={alias}"),
            )
            .unwrap();
            assert!(matches!(
                cfg.target,
                ConnectionTarget::Postgres {
                    ssl_mode,
                    ref password,
                    ssl_root_cert: None,
                    ..
                } if ssl_mode == expected && password == "a:b@c"
            ));
        }
        // sslrootcert parsing & percent-decoding + `system` sentinel
        let pg_with_ca = ConnectionConfig::from_postgres_uri(
            "RDS",
            "postgres://u:pw@myrds.rds.amazonaws.com:5432/app?sslmode=verify-full&sslrootcert=/opt/certs/aws%20rds/global-bundle.pem",
        )
        .unwrap();
        assert!(matches!(
            pg_with_ca.target,
            ConnectionTarget::Postgres {
                ssl_mode: SslMode::VerifyFull,
                ssl_root_cert: Some(ref p),
                ..
            } if p == std::path::Path::new("/opt/certs/aws rds/global-bundle.pem")
        ));
        let (extracted_mode, extracted_ca) = ConnectionConfig::extract_uri_ssl_params(
            "postgres://u:pw@host:5432/app?sslmode=verify-ca&sslrootcert=/tmp/ca.pem",
        );
        assert_eq!(extracted_mode, Some(SslMode::VerifyCa));
        assert_eq!(extracted_ca, Some(PathBuf::from("/tmp/ca.pem")));
        let (_, system_ca) = ConnectionConfig::extract_uri_ssl_params(
            "postgres://u@host/app?sslmode=verify-full&sslrootcert=system",
        );
        assert_eq!(system_ca, None);
        assert!(
            ConnectionConfig::from_postgres_uri("PG", "postgres://host/db?sslmode=bogus").is_err()
        );
        assert!(ConnectionConfig::from_postgres_uri("PG", "postgres://host:notaport/db").is_err());
        assert!(ConnectionConfig::from_postgres_uri("PG", "postgres://:5432/db").is_err());
        assert!(ConnectionConfig::from_postgres_uri("PG", "postgres://u@host/").is_ok());
    }

    #[test]
    fn structured_connection_fields_across_all_twelve_engines() {
        for engine in ALL_ENGINES {
            let defaults = StructuredConnectionFields::defaults_for(engine);
            let url = defaults.to_url(engine);
            if engine.is_file_based() {
                assert!(url.is_empty());
                assert!(StructuredConnectionFields::from_url(engine, "anything").is_none());
            } else {
                assert!(!url.is_empty());
                let parsed = StructuredConnectionFields::from_url(engine, &url).unwrap();
                assert_eq!(
                    parsed.to_redacted_url(engine),
                    defaults.to_redacted_url(engine)
                );
            }
        }

        // Specific edge branches in to_url & from_config
        let empty_fields = StructuredConnectionFields {
            host: String::new(),
            port: String::new(),
            database: String::new(),
            user: String::new(),
            password: String::new(),
            use_https: true,
        };
        assert_eq!(
            empty_fields.to_url(EngineKind::Postgres),
            "postgres://localhost:5432"
        );
        assert_eq!(
            empty_fields.to_url(EngineKind::Oracle),
            "oracles://localhost:1521"
        );
        assert_eq!(
            empty_fields.to_url(EngineKind::ClickHouse),
            "https://localhost:8123"
        );
        assert_eq!(
            empty_fields.to_url(EngineKind::LibSql),
            "libsql://localhost"
        );
        assert_eq!(
            empty_fields.to_url(EngineKind::Snowflake),
            "snowflake://localhost/?warehouse=COMPUTE_WH"
        );
        assert_eq!(
            empty_fields.to_url(EngineKind::BigQuery),
            "bigquery:///default"
        );
        assert_eq!(
            empty_fields.to_url(EngineKind::Redis),
            "rediss://localhost:6379"
        );
        assert_eq!(
            empty_fields.to_url(EngineKind::MongoDb),
            "mongodb+srv://localhost/"
        );

        let mut lib_http = empty_fields.clone();
        lib_http.use_https = false;
        lib_http.port = "8080".into();
        lib_http.password = "tok".into();
        assert_eq!(
            lib_http.to_url(EngineKind::LibSql),
            "http://localhost:8080?authToken=tok"
        );
        assert_eq!(
            lib_http.to_redacted_url(EngineKind::LibSql),
            "http://localhost:8080"
        );

        // from_config branches for ClickHouse / LibSql (bare, http, https, no port) & Sqlite/DuckDb
        for (url, expect_https, expect_port) in [
            ("https://ch.local", true, "8443"),
            ("http://ch.local", false, "8123"),
            ("ch.local:9999/", false, "9999"),
        ] {
            let cfg = ConnectionConfig {
                id: Uuid::new_v4(),
                name: "ch".into(),
                folder: None,
                target: ConnectionTarget::ClickHouse {
                    url: url.into(),
                    database: "d".into(),
                    user: "u".into(),
                    password: "p".into(),
                },
                ssh_tunnel: None,
                enterprise_auth: EnterpriseAuthConfig::default(),
                read_only: false,
                environment: EnvironmentTag::Local,
            };
            let f = StructuredConnectionFields::from_config(&cfg);
            assert_eq!(f.use_https, expect_https);
            assert_eq!(f.port, expect_port);
        }

        for (url, expect_https, expect_port) in [
            ("libsql://db.turso.io", true, "443"),
            ("https://db.turso.io:8443", true, "8443"),
            ("http://127.0.0.1", false, "8080"),
            ("bare.turso.io", true, "443"),
        ] {
            let cfg = ConnectionConfig {
                id: Uuid::new_v4(),
                name: "lib".into(),
                folder: None,
                target: ConnectionTarget::LibSql {
                    url: url.into(),
                    auth_token: "t".into(),
                },
                ssh_tunnel: None,
                enterprise_auth: EnterpriseAuthConfig::default(),
                read_only: false,
                environment: EnvironmentTag::Local,
            };
            let f = StructuredConnectionFields::from_config(&cfg);
            assert_eq!(f.use_https, expect_https);
            assert_eq!(f.port, expect_port);
        }

        assert_eq!(
            StructuredConnectionFields::from_config(&ConnectionConfig::demo_sqlite()),
            StructuredConnectionFields::defaults_for(EngineKind::Sqlite)
        );
        assert_eq!(
            StructuredConnectionFields::from_config(&ConnectionConfig::duckdb_memory("d")),
            StructuredConnectionFields::defaults_for(EngineKind::DuckDb)
        );
    }

    #[test]
    fn connection_config_constructors_secrets_subtitles_and_strings_all_twelve_targets() {
        let mut all_configs = vec![
            ConnectionConfig::demo_sqlite(),
            ConnectionConfig::sqlite_file("Local SQLite", "/tmp/test.db"),
            ConnectionConfig::duckdb_file("Local DuckDB", "/tmp/data.duckdb"),
            ConnectionConfig::duckdb_memory("Mem DuckDB"),
            ConnectionConfig::postgres("PG", "pg.local", 5432, "app", "alice", "pgpw"),
            ConnectionConfig::mysql("MY", "my.local", 3306, "shop", "root", "mypw"),
            ConnectionConfig::from_clickhouse_url("CH", "http://u:chpw@ch.local:8123/analytics")
                .unwrap(),
            ConnectionConfig::from_oracle_uri("OR", "oracle://hr:orapw@ora.local:1521/ORCL")
                .unwrap(),
            ConnectionConfig::from_libsql_url("LS", "libsql://db.turso.io?authToken=lstok")
                .unwrap(),
            ConnectionConfig::from_mssql_uri("MS", "mssql://sa:mspw@ms.local:1433/master").unwrap(),
            ConnectionConfig::from_snowflake_url(
                "SF",
                "snowflake://acct.snowflakecomputing.com/DB?warehouse=WH&token=sftok",
            )
            .unwrap(),
            ConnectionConfig::from_bigquery_url("BQ", "bigquery://proj/ds").unwrap(),
            ConnectionConfig::from_redis_uri("RD", "redis://u:rdpw@rd.local:6379/1").unwrap(),
            ConnectionConfig::from_mongodb_uri(
                "MG",
                "mongodb://u:mgpw@mg.local:27017/app?authSource=admin",
            )
            .unwrap(),
        ];

        // Set password on BigQuery so we verify set_db_password + db_password + redaction on all 10 secret-bearing targets
        all_configs[11].set_db_password("bqtok");
        // Calling set_db_password on file-based engines is a safe no-op
        all_configs[0].set_db_password("ignored");
        all_configs[2].set_db_password("ignored");
        assert_eq!(all_configs[0].db_password(), None);
        assert_eq!(all_configs[2].db_password(), None);

        for cfg in &mut all_configs {
            let engine = cfg.engine();
            assert!(!cfg.subtitle().is_empty());
            assert!(!cfg.connection_string().is_empty());
            assert!(!cfg.redacted_connection_string().is_empty());

            if !engine.is_file_based() {
                assert!(
                    cfg.db_password().is_some(),
                    "expected secret for {engine:?}"
                );
                let redacted = cfg.redacted_for_storage();
                assert_eq!(redacted.db_password(), None);
                let mut restored = redacted.clone();
                restored.set_db_password("new-secret");
                assert_eq!(restored.db_password(), Some("new-secret"));
            }
        }

        // Verify specific subtitle / connection_string formats
        assert_eq!(all_configs[0].subtitle(), "sqlite://:memory:");
        assert_eq!(all_configs[0].connection_string(), ":memory:");
        assert_eq!(all_configs[1].subtitle(), "/tmp/test.db");
        assert_eq!(all_configs[1].connection_string(), "/tmp/test.db");
        assert_eq!(all_configs[2].subtitle(), "duckdb:///tmp/data.duckdb");
        assert_eq!(all_configs[3].subtitle(), "duckdb://:memory:");
        assert_eq!(all_configs[3].connection_string(), ":memory:");

        // Postgres empty DB subtitle
        let pg_all = ConnectionConfig::postgres("PG All", "h", 5432, "", "u", "");
        assert!(pg_all.subtitle().contains("(all DBs)"));

        // Redis without username subtitle & connection_string
        let rd_no_user =
            ConnectionConfig::from_redis_uri("RD2", "rediss://r.local:6379/3").unwrap();
        assert_eq!(rd_no_user.subtitle(), "rediss://r.local:6379/3");
        assert_eq!(rd_no_user.connection_string(), "rediss://r.local:6379/3");

        // ClickHouse bare URL (no http:// prefix) in connection_string
        let ch_bare = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "ch_bare".into(),
            folder: None,
            target: ConnectionTarget::ClickHouse {
                url: "ch.local:8123/".into(),
                database: "d".into(),
                user: "u".into(),
                password: String::new(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Local,
        };
        assert_eq!(ch_bare.connection_string(), "http://u@ch.local:8123/d");

        // MongoDB user-only, no-user, and SRV connection_string
        let mg_srv =
            ConnectionConfig::from_mongodb_uri("M1", "mongodb+srv://alice@cluster.local/db")
                .unwrap();
        assert_eq!(
            mg_srv.connection_string(),
            "mongodb+srv://alice@cluster.local/db"
        );
        let mg_anon =
            ConnectionConfig::from_mongodb_uri("M2", "mongodb://host.local:27017/db").unwrap();
        assert_eq!(mg_anon.connection_string(), "mongodb://host.local:27017/db");

        // SSH tunnel secrets, redaction, and subtitle suffix across all 3 SshAuth variants
        let mut with_ssh = ConnectionConfig::postgres("PG", "db.local", 5432, "app", "u", "p");
        assert_eq!(with_ssh.ssh_secret(), None);

        with_ssh.ssh_tunnel = Some(SshTunnelConfig::password("bastion", 22, "ops", "sshpw"));
        assert_eq!(with_ssh.ssh_secret(), Some("sshpw"));
        assert!(with_ssh.subtitle().ends_with(" via ssh://ops@bastion:22"));
        assert_eq!(with_ssh.redacted_for_storage().ssh_secret(), None);

        with_ssh.ssh_tunnel = Some(SshTunnelConfig::key_file(
            "bastion",
            22,
            "ops",
            "/id_rsa",
            "passphrase",
        ));
        assert_eq!(with_ssh.ssh_secret(), Some("passphrase"));
        assert_eq!(with_ssh.redacted_for_storage().ssh_secret(), None);

        with_ssh.ssh_tunnel = Some(SshTunnelConfig {
            host: "bastion".into(),
            port: 22,
            username: "ops".into(),
            auth: SshAuth::Agent,
        });
        assert_eq!(with_ssh.ssh_secret(), None);
        assert_eq!(with_ssh.redacted_for_storage().ssh_secret(), None);
    }

    #[test]
    fn oracle_connection_types_auth_types_pgpass_and_tnsnames_work() {
        // OracleConnectionType cycle & labels
        assert_eq!(
            OracleConnectionType::ServiceName.next(),
            OracleConnectionType::Sid
        );
        assert_eq!(OracleConnectionType::Sid.next(), OracleConnectionType::Tns);
        assert_eq!(
            OracleConnectionType::Tns.next(),
            OracleConnectionType::UrlOnly
        );
        assert_eq!(
            OracleConnectionType::UrlOnly.next(),
            OracleConnectionType::ServiceName
        );
        assert_eq!(OracleConnectionType::Sid.service_field_label(), "SID");
        assert_eq!(OracleConnectionType::Tns.service_field_label(), "TNS Alias");

        // Raw Oracle (DESCRIPTION=...) descriptor parses as UrlOnly
        let desc = "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=db.local)(PORT=1521))(CONNECT_DATA=(SID=ORCL)))";
        let ora_url = ConnectionConfig::from_oracle_uri("OraRaw", desc).unwrap();
        assert!(matches!(
            ora_url.target,
            ConnectionTarget::Oracle {
                connection_type: OracleConnectionType::UrlOnly,
                ref service,
                ..
            } if service == desc
        ));
        assert_eq!(ora_url.connection_string(), desc);
        assert!(ora_url.subtitle().contains("oracle (URL):"));

        // AuthType cycle per engine & effective_auth_type backwards compatibility
        assert_eq!(
            AuthType::UserAndPassword.next_for(EngineKind::Postgres),
            AuthType::PgPass
        );
        assert_eq!(
            AuthType::PgPass.next_for(EngineKind::Postgres),
            AuthType::NoAuth
        );
        assert_eq!(
            AuthType::NoAuth.next_for(EngineKind::Postgres),
            AuthType::AwsRdsIam
        );
        assert_eq!(
            AuthType::AwsRdsIam.next_for(EngineKind::Postgres),
            AuthType::UserAndPassword
        );
        assert_eq!(
            AuthType::UserAndPassword.next_for(EngineKind::Oracle),
            AuthType::NoAuth
        );
        assert!(!AuthType::NoAuth.uses_username());
        assert!(!AuthType::PgPass.uses_password());
        assert!(AuthType::PgPass.uses_username());

        let mut legacy_iam = ConnectionConfig::postgres("RDS", "db.rds", 5432, "app", "iam", "");
        legacy_iam.enterprise_auth.aws_iam_region = Some("us-east-1".into());
        assert_eq!(legacy_iam.effective_auth_type(), AuthType::AwsRdsIam);

        // .pgpass parsing (wildcards, comments, escaped colons & backslashes)
        let pgpass = "\
# comment line
db.example.com:5432:appdb:alice:sec\\:ret\\\\pw
*:5432:*:readonly:ro_pass
localhost:*:postgres:*:local_pw
";
        assert_eq!(
            parse_pgpass_password(pgpass, "db.example.com", 5432, "appdb", "alice").as_deref(),
            Some("sec:ret\\pw")
        );
        assert_eq!(
            parse_pgpass_password(pgpass, "any.host", 5432, "other", "readonly").as_deref(),
            Some("ro_pass")
        );
        assert_eq!(
            parse_pgpass_password(pgpass, "localhost", 5439, "", "someone").as_deref(),
            Some("local_pw")
        );
        assert_eq!(
            parse_pgpass_password(pgpass, "unknown", 5433, "db", "bob"),
            None
        );

        let pgpass_path = std::env::temp_dir().join(format!("opengrip-pgpass-{}", Uuid::new_v4()));
        std::fs::write(&pgpass_path, pgpass).unwrap();
        assert_eq!(
            resolve_pgpass_password("db.example.com", 5432, "appdb", "alice", Some(&pgpass_path))
                .unwrap(),
            "sec:ret\\pw"
        );
        assert!(resolve_pgpass_password("miss", 5432, "db", "u", Some(&pgpass_path)).is_err());
        let _ = std::fs::remove_file(&pgpass_path);

        // tnsnames.ora parsing (multi-line, comments, comma-separated aliases)
        let tns = "\
# Oracle TNS config
PROD_ERP, PROD_ALIAS =
  (DESCRIPTION =
    (ADDRESS = (PROTOCOL = TCP)(HOST = erp.internal)(PORT = 1521))
    (CONNECT_DATA =
      (SERVICE_NAME = ERPDB)
    )
  )

LEGACY_SID = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=old.internal)(PORT=1521))(CONNECT_DATA=(SID=ORCL)))
";
        let parsed = parse_tnsnames_ora(tns);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].0, "PROD_ERP");
        assert_eq!(parsed[1].0, "PROD_ALIAS");
        assert!(parsed[0].1.contains("(SERVICE_NAME=ERPDB)"));

        let tns_dir = std::env::temp_dir().join(format!("opengrip-tns-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tns_dir).unwrap();
        std::fs::write(tns_dir.join("tnsnames.ora"), tns).unwrap();
        let resolved = resolve_tns_alias("prod_alias", Some(&tns_dir)).unwrap();
        assert!(resolved.contains("(HOST=erp.internal)"));
        assert!(resolve_tns_alias("MISSING", Some(&tns_dir)).is_err());
        let _ = std::fs::remove_dir_all(&tns_dir);
    }

    #[test]
    fn credential_helpers_password_change_support_and_reset_hints() {
        let mut pg = ConnectionConfig::postgres("PG", "db.local", 5432, "app", "alice", "old_pw");
        assert_eq!(pg.credential_username(), Some("alice"));
        assert_eq!(pg.credential_password(), Some("old_pw"));
        assert!(pg.supports_password_change());
        assert!(pg.set_credential_password("new_pw"));
        assert_eq!(pg.credential_password(), Some("new_pw"));
        let pg_hint = pg.expired_password_reset_hint().unwrap();
        assert!(pg_hint.contains("ALTER USER \"alice\""));
        assert!(pg_hint.contains("VALID UNTIL 'infinity'"));

        // Non-password auth modes disable proactive password change
        pg.enterprise_auth.auth_type = AuthType::NoAuth;
        assert!(!pg.supports_password_change());

        // MySQL 1862 reset hint includes --connect-expired-password & ALTER USER
        let mysql = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "MySQL".into(),
            folder: None,
            target: ConnectionTarget::MySql {
                host: "mysql.internal".into(),
                port: 3307,
                database: "shop".into(),
                user: "ops".into(),
                password: "pw".into(),
                ssl_mode: SslMode::Prefer,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Staging,
        };
        assert!(mysql.supports_password_change());
        let mysql_hint = mysql.expired_password_reset_hint().unwrap();
        assert!(mysql_hint.contains("mysql --connect-expired-password"));
        assert!(mysql_hint.contains("-h mysql.internal -P 3307 -u ops"));
        assert!(mysql_hint.contains("ALTER USER USER() IDENTIFIED BY"));

        // MSSQL reset hint escapes brackets in login name
        let mssql = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "MSSQL".into(),
            folder: None,
            target: ConnectionTarget::MsSql {
                host: "sql.internal".into(),
                port: 1433,
                database: "master".into(),
                user: "app]admin".into(),
                password: "pw".into(),
                ssl_mode: SslMode::Require,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Production,
        };
        assert!(mssql.supports_password_change());
        let mssql_hint = mssql.expired_password_reset_hint().unwrap();
        assert!(mssql_hint.contains("ALTER LOGIN [app]]admin]"));

        // SQLite does not support credentials or password change
        let mut sqlite = ConnectionConfig::demo_sqlite();
        assert_eq!(sqlite.credential_username(), None);
        assert_eq!(sqlite.credential_password(), None);
        assert!(!sqlite.set_credential_password("x"));
        assert!(!sqlite.supports_password_change());
        assert!(sqlite.expired_password_reset_hint().is_none());
    }

    #[test]
    fn parse_connection_url_any_detects_engines_jdbc_ssl_and_percent_encoding() {
        // Postgres with percent-encoded password and SSL params
        let pg = parse_connection_url_any(
            "postgresql://alice:p%40ss%3Aword@pg.internal:5433/analytics?sslmode=require&sslrootcert=/etc/ssl/ca.pem",
            EngineKind::MySql,
        )
        .unwrap();
        assert_eq!(pg.engine, EngineKind::Postgres);
        assert_eq!(pg.fields.host, "pg.internal");
        assert_eq!(pg.fields.port, "5433");
        assert_eq!(pg.fields.database, "analytics");
        assert_eq!(pg.fields.user, "alice");
        assert_eq!(pg.fields.password, "p@ss:word");
        assert_eq!(pg.ssl_mode, Some(SslMode::Require));
        assert_eq!(pg.ssl_root_cert, Some(PathBuf::from("/etc/ssl/ca.pem")));
        assert_eq!(
            pg.suggested_name.as_deref(),
            Some("pg.internal / analytics")
        );

        // MySQL & MariaDB JDBC
        let my = parse_connection_url_any(
            "jdbc:mariadb://root:secret@db.local:3307/shop?sslmode=prefer",
            EngineKind::Postgres,
        )
        .unwrap();
        assert_eq!(my.engine, EngineKind::MySql);
        assert_eq!(my.fields.host, "db.local");
        assert_eq!(my.fields.port, "3307");
        assert_eq!(my.fields.database, "shop");
        assert_eq!(my.fields.user, "root");
        assert_eq!(my.fields.password, "secret");
        assert_eq!(my.ssl_mode, Some(SslMode::Prefer));
        assert!(
            my.normalized_uri
                .as_deref()
                .unwrap()
                .starts_with("mariadb://")
        );

        // MSSQL JDBC semicolon syntax
        let ms = parse_connection_url_any(
            "jdbc:sqlserver://sql.corp:1434;databaseName=billing;user=svc;password=pw!;encrypt=true",
            EngineKind::Postgres,
        )
        .unwrap();
        assert_eq!(ms.engine, EngineKind::MsSql);
        assert_eq!(ms.fields.host, "sql.corp");
        assert_eq!(ms.fields.port, "1434");
        assert_eq!(ms.fields.database, "billing");
        assert_eq!(ms.fields.user, "svc");
        assert_eq!(ms.fields.password, "pw!");
        assert_eq!(ms.ssl_mode, Some(SslMode::Require));

        // Oracle JDBC thin (ServiceName and SID)
        let ora_svc = parse_connection_url_any(
            "jdbc:oracle:thin:hr/welcome@//ora.corp:1521/ORCLPDB1",
            EngineKind::Postgres,
        )
        .unwrap();
        assert_eq!(ora_svc.engine, EngineKind::Oracle);
        assert_eq!(
            ora_svc.oracle_conn_type,
            Some(OracleConnectionType::ServiceName)
        );
        assert_eq!(ora_svc.fields.database, "ORCLPDB1");
        assert_eq!(ora_svc.fields.user, "hr");
        assert_eq!(ora_svc.fields.password, "welcome");

        let ora_sid =
            parse_connection_url_any("jdbc:oracle:thin:@ora.corp:1522:XE", EngineKind::Postgres)
                .unwrap();
        assert_eq!(ora_sid.engine, EngineKind::Oracle);
        assert_eq!(ora_sid.oracle_conn_type, Some(OracleConnectionType::Sid));
        assert_eq!(ora_sid.fields.database, "XE");
        assert_eq!(ora_sid.fields.port, "1522");

        // MongoDB SRV, Redis TLS, ClickHouse HTTPS, LibSQL, Snowflake, BigQuery
        let mongo = parse_connection_url_any(
            "mongodb+srv://app:pw@cluster0.example.net/shop?retryWrites=true",
            EngineKind::Postgres,
        )
        .unwrap();
        assert_eq!(mongo.engine, EngineKind::MongoDb);
        assert!(mongo.fields.use_https);
        assert_eq!(mongo.fields.database, "shop?retryWrites=true");
        assert_eq!(
            mongo.suggested_name.as_deref(),
            Some("cluster0.example.net / shop")
        );

        let redis =
            parse_connection_url_any("rediss://acl:pw@cache.local:6380/2", EngineKind::Postgres)
                .unwrap();
        assert_eq!(redis.engine, EngineKind::Redis);
        assert_eq!(redis.fields.database, "2");
        assert!(redis.fields.use_https);

        let ch = parse_connection_url_any(
            "jdbc:clickhouse:https://analyst:tok@ch.local:8443/events",
            EngineKind::Postgres,
        )
        .unwrap();
        assert_eq!(ch.engine, EngineKind::ClickHouse);
        assert_eq!(ch.fields.database, "events");
        assert!(ch.fields.use_https);

        let libsql = parse_connection_url_any(
            "libsql://my-db.turso.io?authToken=tok123",
            EngineKind::Postgres,
        )
        .unwrap();
        assert_eq!(libsql.engine, EngineKind::LibSql);
        assert_eq!(libsql.fields.password, "tok123");

        let sf = parse_connection_url_any(
            "snowflake://xy12345.snowflakecomputing.com/ANALYTICS?warehouse=WH",
            EngineKind::Postgres,
        )
        .unwrap();
        assert_eq!(sf.engine, EngineKind::Snowflake);
        assert_eq!(sf.fields.database, "ANALYTICS");

        let bq =
            parse_connection_url_any("bigquery://my-proj/events", EngineKind::Postgres).unwrap();
        assert_eq!(bq.engine, EngineKind::BigQuery);
        assert_eq!(bq.fields.database, "my-proj");

        // File-based JDBC URLs
        let sq =
            parse_connection_url_any("jdbc:sqlite:/tmp/app.sqlite", EngineKind::Postgres).unwrap();
        assert_eq!(sq.engine, EngineKind::Sqlite);
        assert_eq!(sq.file_path.as_deref(), Some("/tmp/app.sqlite"));
        assert_eq!(sq.suggested_name.as_deref(), Some("app"));

        let dk = parse_connection_url_any("duckdb::memory:", EngineKind::Postgres).unwrap();
        assert_eq!(dk.engine, EngineKind::DuckDb);
        assert_eq!(dk.file_path.as_deref(), Some(":memory:"));
        assert_eq!(dk.suggested_name.as_deref(), Some("DuckDB In-Memory"));

        // Invalid / empty
        assert!(parse_connection_url_any("", EngineKind::Postgres).is_none());
        assert!(parse_connection_url_any("not-a-url", EngineKind::Postgres).is_none());
    }
}

pub mod aws_iam;
#[cfg(any(feature = "clickhouse", feature = "libsql"))]
pub mod bigquery;
#[cfg(feature = "clickhouse")]
pub mod clickhouse;
pub mod cursor_stream;
#[cfg(feature = "duckdb")]
pub mod duckdb_driver;
#[cfg(feature = "libsql")]
pub mod libsql;
pub mod mongodb;
pub mod mssql;
#[cfg(feature = "mysql")]
pub mod mysql;
#[cfg(feature = "oracle")]
pub mod oracle;
pub mod postgres;
pub mod redis;
#[cfg(any(feature = "clickhouse", feature = "libsql"))]
pub mod snowflake;
pub mod sqlite;
pub mod ssh;
#[cfg(test)]
pub(crate) mod test_support;

pub use aws_iam::{
    generate_rds_iam_auth_token, generate_rds_iam_auth_token_now, hmac_sha256, sha256,
};
#[cfg(any(feature = "clickhouse", feature = "libsql"))]
pub use bigquery::BigQueryDriver;
#[cfg(feature = "clickhouse")]
pub use clickhouse::ClickHouseDriver;
pub use cursor_stream::{
    ServerCursorConfig, build_cursor_statements, stream_postgres_cursor,
    stream_postgres_cursor_chunks,
};
#[cfg(feature = "duckdb")]
pub use duckdb_driver::DuckDbDriver;
#[cfg(feature = "libsql")]
pub use libsql::LibSqlDriver;
pub use mongodb::MongoDbDriver;
pub use mssql::MsSqlDriver;
#[cfg(feature = "mysql")]
pub use mysql::MySqlDriver;
#[cfg(feature = "oracle")]
pub use oracle::OracleDriver;
pub use postgres::PostgresDriver;
pub use redis::RedisDriver;
#[cfg(any(feature = "clickhouse", feature = "libsql"))]
pub use snowflake::SnowflakeDriver;
pub use sqlite::SqliteDriver;
pub use ssh::SshTunnel;

use opengrip_core::{ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError};
use std::sync::{Arc, Mutex};

/// Shared connect/handshake timeout applied across network database drivers and SSH tunnels.
pub(crate) const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Shared fan-out registry for streaming real-time server logs to active UI subscribers.
pub type LiveMessageSubscribers = Arc<Mutex<Vec<std::sync::mpsc::Sender<String>>>>;

pub fn new_live_subscribers() -> LiveMessageSubscribers {
    Arc::new(Mutex::new(Vec::new()))
}

pub fn subscribe_live(subs: &LiveMessageSubscribers) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Ok(mut guard) = subs.lock() {
        guard.push(tx);
    }
    rx
}

pub fn emit_live_message(subs: &LiveMessageSubscribers, msg: impl Into<String>) -> String {
    let text = msg.into();
    if let Ok(mut guard) = subs.lock() {
        guard.retain(|tx| tx.send(text.clone()).is_ok());
    }
    text
}

/// Connect to SQLite, PostgreSQL, MySQL, DuckDB, or ClickHouse using a unified `ConnectionConfig`.
pub async fn connect(config: &ConnectionConfig) -> Result<Arc<dyn DatabaseDriver>, DbError> {
    let mut effective_cfg = config.clone();
    match effective_cfg.effective_auth_type() {
        opengrip_core::AuthType::NoAuth => match &mut effective_cfg.target {
            ConnectionTarget::Postgres { password, .. }
            | ConnectionTarget::MySql { password, .. }
            | ConnectionTarget::Oracle { password, .. }
            | ConnectionTarget::MsSql { password, .. }
            | ConnectionTarget::ClickHouse { password, .. }
            | ConnectionTarget::MongoDb { password, .. } => {
                password.clear();
            }
            ConnectionTarget::Redis {
                username, password, ..
            } => {
                username.clear();
                password.clear();
            }
            _ => {}
        },
        opengrip_core::AuthType::PgPass => {
            if let ConnectionTarget::Postgres {
                host,
                port,
                database,
                user,
                password,
                ..
            } = &mut effective_cfg.target
                && password.is_empty()
            {
                let resolved =
                    opengrip_core::resolve_pgpass_password(host, *port, database, user, None)
                        .map_err(DbError::ConnectionFailed)?;
                *password = resolved;
            }
        }
        opengrip_core::AuthType::AwsRdsIam => {
            // If AWS RDS IAM Auth is enabled, generate a fresh 15-minute SigV4 token automatically.
            if let Some(region) = effective_cfg
                .enterprise_auth
                .aws_iam_region
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_string)
            {
                match &mut effective_cfg.target {
                    ConnectionTarget::Postgres {
                        host,
                        port,
                        user,
                        password,
                        ..
                    }
                    | ConnectionTarget::MySql {
                        host,
                        port,
                        user,
                        password,
                        ..
                    } if password.trim().is_empty() => {
                        let token = generate_rds_iam_auth_token_now(
                            host, *port, &region, user, None, None, None,
                        )
                        .map_err(DbError::ConnectionFailed)?;
                        *password = token;
                    }
                    _ => {}
                }
            }
        }
        opengrip_core::AuthType::UserAndPassword => {}
    }
    let config = &effective_cfg;
    match &config.target {
        ConnectionTarget::Sqlite { .. } => {
            let driver = SqliteDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
        ConnectionTarget::Postgres { .. } => {
            let driver = PostgresDriver::connect(config).await?;
            Ok(Arc::new(driver))
        }
        #[cfg(feature = "mysql")]
        ConnectionTarget::MySql { .. } => {
            let driver = MySqlDriver::connect(config).await?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(feature = "mysql"))]
        ConnectionTarget::MySql { .. } => Err(DbError::InvalidConfig(
            "MySQL driver feature is disabled in this build".to_string(),
        )),
        #[cfg(feature = "duckdb")]
        ConnectionTarget::DuckDb { .. } => {
            let driver = DuckDbDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(feature = "duckdb"))]
        ConnectionTarget::DuckDb { .. } => Err(DbError::InvalidConfig(
            "DuckDB driver feature is disabled in this build".to_string(),
        )),
        #[cfg(feature = "clickhouse")]
        ConnectionTarget::ClickHouse { .. } => {
            let driver = ClickHouseDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(feature = "clickhouse"))]
        ConnectionTarget::ClickHouse { .. } => Err(DbError::InvalidConfig(
            "ClickHouse driver feature is disabled in this build".to_string(),
        )),
        #[cfg(feature = "oracle")]
        ConnectionTarget::Oracle { .. } => {
            let driver = OracleDriver::connect(config).await?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(feature = "oracle"))]
        ConnectionTarget::Oracle { .. } => Err(DbError::InvalidConfig(
            "Oracle driver feature is disabled in this build".to_string(),
        )),
        #[cfg(feature = "libsql")]
        ConnectionTarget::LibSql { .. } => {
            let driver = LibSqlDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(feature = "libsql"))]
        ConnectionTarget::LibSql { .. } => Err(DbError::InvalidConfig(
            "LibSQL driver feature is disabled in this build".to_string(),
        )),
        ConnectionTarget::MsSql { .. } => {
            let driver = MsSqlDriver::connect(config).await?;
            Ok(Arc::new(driver))
        }
        #[cfg(any(feature = "clickhouse", feature = "libsql"))]
        ConnectionTarget::Snowflake { .. } => {
            let driver = SnowflakeDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(any(feature = "clickhouse", feature = "libsql")))]
        ConnectionTarget::Snowflake { .. } => Err(DbError::InvalidConfig(
            "Snowflake driver requires HTTP client feature in this build".to_string(),
        )),
        #[cfg(any(feature = "clickhouse", feature = "libsql"))]
        ConnectionTarget::BigQuery { .. } => {
            let driver = BigQueryDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(any(feature = "clickhouse", feature = "libsql")))]
        ConnectionTarget::BigQuery { .. } => Err(DbError::InvalidConfig(
            "BigQuery driver requires HTTP client feature in this build".to_string(),
        )),
        ConnectionTarget::Redis { .. } => {
            let driver = RedisDriver::connect(config).await?;
            Ok(Arc::new(driver))
        }
        ConnectionTarget::MongoDb { .. } => {
            let driver = MongoDbDriver::connect(config).await?;
            Ok(Arc::new(driver))
        }
    }
}

/// Connect to a database whose password has expired and atomically update the password in-band.
///
/// Supported on Oracle (`ORA-28001` via native `set_new_password`) and MySQL/MariaDB sandbox mode
/// (`1820` via `ALTER USER USER() IDENTIFIED BY ...`). Returns an active driver authenticated with
/// the new password.
pub async fn connect_and_change_expired_password(
    config: &ConnectionConfig,
    new_password: &str,
) -> Result<Arc<dyn DatabaseDriver>, DbError> {
    let _ = new_password;
    match &config.target {
        #[cfg(feature = "oracle")]
        ConnectionTarget::Oracle { .. } => {
            let driver = OracleDriver::connect_changing_password(config, new_password).await?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(feature = "oracle"))]
        ConnectionTarget::Oracle { .. } => Err(DbError::InvalidConfig(
            "Oracle driver feature is disabled in this build".to_string(),
        )),
        #[cfg(feature = "mysql")]
        ConnectionTarget::MySql { .. } => {
            let driver = MySqlDriver::connect_changing_password(config, new_password).await?;
            Ok(Arc::new(driver))
        }
        #[cfg(not(feature = "mysql"))]
        ConnectionTarget::MySql { .. } => Err(DbError::InvalidConfig(
            "MySQL driver feature is disabled in this build".to_string(),
        )),
        _ => Err(DbError::QueryFailed(format!(
            "In-band expired password change is not supported for {}",
            config.engine().display_name()
        ))),
    }
}

/// Create the built-in seeded demo SQLite database.
pub fn connect_demo() -> Result<Arc<dyn DatabaseDriver>, DbError> {
    Ok(Arc::new(SqliteDriver::demo()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockRespServer, resp_simple};
    use opengrip_core::{EngineKind, EnterpriseAuthConfig, EnvironmentTag, SslMode};
    use uuid::Uuid;

    #[test]
    fn live_message_subscribers_fan_out_and_prune_dropped_receivers() {
        let subs = new_live_subscribers();
        let rx1 = subscribe_live(&subs);
        let rx2 = subscribe_live(&subs);
        let rx_dead = subscribe_live(&subs);
        drop(rx_dead);

        let out = emit_live_message(&subs, "hello");
        assert_eq!(out, "hello");
        assert_eq!(rx1.try_recv().unwrap(), "hello");
        assert_eq!(rx2.try_recv().unwrap(), "hello");
        assert_eq!(subs.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn connect_demo_and_dispatch_offline_engines() {
        let demo = connect_demo().unwrap();
        assert_eq!(demo.engine(), EngineKind::Sqlite);
        demo.test_connection().await.unwrap();

        // SQLite dispatch (also exercises non-PG/MySQL aws_iam_region branch)
        let mut sqlite_cfg = ConnectionConfig::demo_sqlite();
        sqlite_cfg.enterprise_auth.aws_iam_region = Some("us-east-1".into());
        let drv = connect(&sqlite_cfg).await.unwrap();
        assert_eq!(drv.engine(), EngineKind::Sqlite);

        // DuckDB dispatch (feature-gated)
        let duck_cfg = ConnectionConfig::duckdb_memory("Duck Dispatch");
        #[cfg(feature = "duckdb")]
        {
            let d = connect(&duck_cfg).await.unwrap();
            assert_eq!(d.engine(), EngineKind::DuckDb);
        }
        #[cfg(not(feature = "duckdb"))]
        {
            assert!(matches!(
                connect(&duck_cfg).await,
                Err(DbError::InvalidConfig(_))
            ));
        }

        // ClickHouse dispatch
        let ch_cfg = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "CH".into(),
            folder: None,
            target: ConnectionTarget::ClickHouse {
                url: "http://127.0.0.1:8123".into(),
                database: "default".into(),
                user: String::new(),
                password: String::new(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Local,
        };
        #[cfg(feature = "clickhouse")]
        assert_eq!(
            connect(&ch_cfg).await.unwrap().engine(),
            EngineKind::ClickHouse
        );
        #[cfg(not(feature = "clickhouse"))]
        assert!(matches!(
            connect(&ch_cfg).await,
            Err(DbError::InvalidConfig(_))
        ));

        // LibSQL dispatch
        let libsql_cfg = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "LibSQL".into(),
            folder: None,
            target: ConnectionTarget::LibSql {
                url: "http://127.0.0.1:8080".into(),
                auth_token: String::new(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Local,
        };
        #[cfg(feature = "libsql")]
        assert_eq!(
            connect(&libsql_cfg).await.unwrap().engine(),
            EngineKind::LibSql
        );
        #[cfg(not(feature = "libsql"))]
        assert!(matches!(
            connect(&libsql_cfg).await,
            Err(DbError::InvalidConfig(_))
        ));

        // Snowflake dispatch
        let sf_cfg = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "Snowflake".into(),
            folder: None,
            target: ConnectionTarget::Snowflake {
                account_url: "http://127.0.0.1:8080".into(),
                warehouse: "WH".into(),
                database: "DB".into(),
                schema: String::new(),
                token: String::new(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Local,
        };
        #[cfg(any(feature = "clickhouse", feature = "libsql"))]
        assert_eq!(
            connect(&sf_cfg).await.unwrap().engine(),
            EngineKind::Snowflake
        );
        #[cfg(not(any(feature = "clickhouse", feature = "libsql")))]
        assert!(matches!(
            connect(&sf_cfg).await,
            Err(DbError::InvalidConfig(_))
        ));

        // BigQuery dispatch
        let bq_cfg = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "BQ".into(),
            folder: None,
            target: ConnectionTarget::BigQuery {
                project_id: "proj-1".into(),
                dataset: "ds".into(),
                token: String::new(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Local,
        };
        #[cfg(any(feature = "clickhouse", feature = "libsql"))]
        assert_eq!(
            connect(&bq_cfg).await.unwrap().engine(),
            EngineKind::BigQuery
        );
        #[cfg(not(any(feature = "clickhouse", feature = "libsql")))]
        assert!(matches!(
            connect(&bq_cfg).await,
            Err(DbError::InvalidConfig(_))
        ));

        // Redis dispatch against MockRespServer
        let redis_server = MockRespServer::start(|_| resp_simple("PONG")).await;
        let redis_cfg = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "Redis".into(),
            folder: None,
            target: ConnectionTarget::Redis {
                host: "127.0.0.1".into(),
                port: redis_server.port(),
                db_index: 0,
                username: String::new(),
                password: String::new(),
                tls: false,
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Local,
        };
        assert_eq!(
            connect(&redis_cfg).await.unwrap().engine(),
            EngineKind::Redis
        );

        // Feature-disabled paths for MySQL & Oracle when --no-default-features
        #[cfg(not(feature = "mysql"))]
        {
            let mysql_cfg = ConnectionConfig {
                id: Uuid::new_v4(),
                name: "MySQL".into(),
                folder: None,
                target: ConnectionTarget::MySql {
                    host: "127.0.0.1".into(),
                    port: 3306,
                    database: "db".into(),
                    user: "root".into(),
                    password: String::new(),
                    ssl_mode: SslMode::Disable,
                },
                ssh_tunnel: None,
                enterprise_auth: EnterpriseAuthConfig::default(),
                read_only: false,
                environment: EnvironmentTag::Local,
            };
            assert!(matches!(
                connect(&mysql_cfg).await,
                Err(DbError::InvalidConfig(_))
            ));
        }

        #[cfg(not(feature = "oracle"))]
        {
            let oracle_cfg = ConnectionConfig {
                id: Uuid::new_v4(),
                name: "Oracle".into(),
                folder: None,
                target: ConnectionTarget::Oracle {
                    host: "127.0.0.1".into(),
                    port: 1521,
                    service: "ORCL".into(),
                    user: "sys".into(),
                    password: String::new(),
                    tls: false,
                    connection_type: opengrip_core::OracleConnectionType::ServiceName,
                    tns_admin: None,
                },
                ssh_tunnel: None,
                enterprise_auth: EnterpriseAuthConfig::default(),
                read_only: false,
                environment: EnvironmentTag::Local,
            };
            assert!(matches!(
                connect(&oracle_cfg).await,
                Err(DbError::InvalidConfig(_))
            ));
        }

        // AWS IAM region path on Postgres with empty password -> ConnectionFailed
        let mut pg_iam = ConnectionConfig::postgres("PG IAM", "127.0.0.1", 1, "db", "iam", "");
        if let ConnectionTarget::Postgres { ssl_mode, .. } = &mut pg_iam.target {
            *ssl_mode = SslMode::Disable;
        }
        pg_iam.enterprise_auth.aws_iam_region = Some("us-east-1".into());
        assert!(matches!(
            connect(&pg_iam).await,
            Err(DbError::ConnectionFailed(_))
        ));

        // connect_and_change_expired_password rejects engines without in-band expired password change
        let sqlite_cfg = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            connect_and_change_expired_password(&sqlite_cfg, "new_pw").await,
            Err(DbError::QueryFailed(_))
        ));
    }
}

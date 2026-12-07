pub mod aws_iam;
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
pub mod snowflake;
pub mod sqlite;
pub mod ssh;

pub use aws_iam::{
    generate_rds_iam_auth_token, generate_rds_iam_auth_token_now, hmac_sha256, sha256,
};
pub use bigquery::BigQueryDriver;
#[cfg(feature = "clickhouse")]
pub use clickhouse::ClickHouseDriver;
pub use cursor_stream::{ServerCursorConfig, build_cursor_statements, stream_postgres_cursor};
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
pub use snowflake::SnowflakeDriver;
pub use sqlite::SqliteDriver;
pub use ssh::SshTunnel;

use opengrip_core::{ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError};
use std::sync::{Arc, Mutex};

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
            } => {
                if password.trim().is_empty() {
                    let token = generate_rds_iam_auth_token_now(
                        host, *port, &region, user, None, None, None,
                    )
                    .map_err(DbError::ConnectionFailed)?;
                    *password = token;
                }
            }
            _ => {}
        }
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
        ConnectionTarget::Snowflake { .. } => {
            let driver = SnowflakeDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
        ConnectionTarget::BigQuery { .. } => {
            let driver = BigQueryDriver::connect(config)?;
            Ok(Arc::new(driver))
        }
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

/// Create the built-in seeded demo SQLite database.
pub fn connect_demo() -> Result<Arc<dyn DatabaseDriver>, DbError> {
    Ok(Arc::new(SqliteDriver::demo()?))
}

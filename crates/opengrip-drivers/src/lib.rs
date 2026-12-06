#[cfg(feature = "clickhouse")]
pub mod clickhouse;
#[cfg(feature = "duckdb")]
pub mod duckdb_driver;
#[cfg(feature = "libsql")]
pub mod libsql;
#[cfg(feature = "mysql")]
pub mod mysql;
#[cfg(feature = "oracle")]
pub mod oracle;
pub mod postgres;
pub mod sqlite;
pub mod ssh;

#[cfg(feature = "clickhouse")]
pub use clickhouse::ClickHouseDriver;
#[cfg(feature = "duckdb")]
pub use duckdb_driver::DuckDbDriver;
#[cfg(feature = "libsql")]
pub use libsql::LibSqlDriver;
#[cfg(feature = "mysql")]
pub use mysql::MySqlDriver;
#[cfg(feature = "oracle")]
pub use oracle::OracleDriver;
pub use postgres::PostgresDriver;
pub use sqlite::SqliteDriver;
pub use ssh::SshTunnel;

use opengrip_core::{ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError};
use std::sync::Arc;

/// Connect to SQLite, PostgreSQL, MySQL, DuckDB, or ClickHouse using a unified `ConnectionConfig`.
pub async fn connect(config: &ConnectionConfig) -> Result<Arc<dyn DatabaseDriver>, DbError> {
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
    }
}

/// Create the built-in seeded demo SQLite database.
pub fn connect_demo() -> Result<Arc<dyn DatabaseDriver>, DbError> {
    Ok(Arc::new(SqliteDriver::demo()?))
}

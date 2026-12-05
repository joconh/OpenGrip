pub mod postgres;
pub mod sqlite;

pub use postgres::PostgresDriver;
pub use sqlite::SqliteDriver;

use opengrip_core::{ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError};
use std::sync::Arc;

/// Connect to either SQLite or PostgreSQL using a unified `ConnectionConfig`.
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
    }
}

/// Create the built-in seeded demo SQLite database.
pub fn connect_demo() -> Result<Arc<dyn DatabaseDriver>, DbError> {
    Ok(Arc::new(SqliteDriver::demo()?))
}

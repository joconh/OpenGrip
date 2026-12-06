use crate::{EngineKind, LockInfo, QueryResult, RoleInfo, SchemaInfo, SessionInfo};
use async_trait::async_trait;
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("Connection failed: {0}")]
    ConnectionFailed(String),

    #[error("Query error: {0}")]
    QueryFailed(String),

    #[error("Query was cancelled")]
    Cancelled,

    #[error("Read-only connection blocked write statement: {0}")]
    ReadOnlyViolation(String),

    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),
}

#[derive(Clone)]
pub struct CancelHandle {
    cancel_fn: Arc<dyn Fn() + Send + Sync>,
}

impl CancelHandle {
    pub fn new(cancel_fn: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            cancel_fn: Arc::new(cancel_fn),
        }
    }

    pub fn cancel(&self) {
        (self.cancel_fn)();
    }
}

#[async_trait]
pub trait DatabaseDriver: Send + Sync {
    fn engine(&self) -> EngineKind;
    fn label(&self) -> &str;
    fn is_read_only(&self) -> bool;

    async fn test_connection(&self) -> Result<(), DbError>;
    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError>;
    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError>;
    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError>;

    /// Execute a batch of write statements atomically inside a single database transaction.
    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError>;

    /// Whether this engine supports explicit multi-statement session transactions (BEGIN/COMMIT/ROLLBACK).
    fn supports_transactions(&self) -> bool {
        false
    }

    /// Start an explicit session transaction (used in Manual transaction mode).
    async fn begin_transaction(&self) -> Result<(), DbError> {
        Err(DbError::QueryFailed(format!(
            "{} does not support manual transactions",
            self.engine().display_name()
        )))
    }

    /// Commit the open session transaction.
    async fn commit_transaction(&self) -> Result<(), DbError> {
        Err(DbError::QueryFailed(format!(
            "{} does not support manual transactions",
            self.engine().display_name()
        )))
    }

    /// Roll back the open session transaction.
    async fn rollback_transaction(&self) -> Result<(), DbError> {
        Err(DbError::QueryFailed(format!(
            "{} does not support manual transactions",
            self.engine().display_name()
        )))
    }

    /// Switch the session's active/default schema (`SET search_path`, `USE`, `ALTER SESSION`, etc.).
    async fn set_active_schema(&self, _schema: &str) -> Result<(), DbError> {
        Ok(())
    }

    /// List all accessible databases on this server (e.g. PostgreSQL `pg_database`).
    async fn list_databases(&self) -> Result<Vec<String>, DbError> {
        Ok(Vec::new())
    }

    /// Return the currently connected database name on multi-database servers.
    fn current_database(&self) -> Option<String> {
        None
    }

    /// Switch the active database on this connection (e.g. reconnects a PostgreSQL session
    /// to another database while reusing the existing SSH tunnel, TLS, and credentials).
    async fn switch_database(&self, _database: &str) -> Result<(), DbError> {
        Err(DbError::QueryFailed(format!(
            "Switching databases is not supported on {}",
            self.engine().display_name()
        )))
    }

    /// Retrieve DDL / source definition for any database object (`VIEW`, `INDEX`, `TRIGGER`, `FUNCTION`, `PROCEDURE`, `SEQUENCE`).
    async fn load_object_ddl(
        &self,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        Ok(format!(
            "-- DDL inspection for {kind} {schema}.{name} is not available on {}",
            self.engine().display_name()
        ))
    }

    /// List active server sessions / running queries (supported on server engines like PostgreSQL, MySQL, Oracle, ClickHouse).
    async fn load_sessions(&self) -> Result<Vec<SessionInfo>, DbError> {
        Ok(Vec::new())
    }

    /// Terminate an active server session / query by PID or query ID.
    async fn kill_session(&self, _pid: &str) -> Result<(), DbError> {
        Err(DbError::QueryFailed(format!(
            "Killing server sessions is not supported on {}",
            self.engine().display_name()
        )))
    }

    /// List active server locks and blocking chains (`pg_locks`, `performance_schema`, `V$LOCK`).
    async fn load_locks(&self) -> Result<Vec<LockInfo>, DbError> {
        Ok(Vec::new())
    }

    /// List database roles, users, and role memberships.
    async fn load_roles(&self) -> Result<Vec<RoleInfo>, DbError> {
        Ok(Vec::new())
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        None
    }

    /// Subscribe to live server log messages (e.g. PostgreSQL `RAISE NOTICE` / `INFO` / `WARNING`)
    /// emitted while a query is executing, so the UI can stream them in real time.
    fn subscribe_server_messages(&self) -> Option<std::sync::mpsc::Receiver<String>> {
        None
    }
}

use crate::{EngineKind, LockInfo, QueryResult, RoleInfo, SchemaInfo, SessionInfo};
use async_trait::async_trait;
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("Connection failed: {0}")]
    ConnectionFailed(String),

    #[error("Password expired: {message}")]
    PasswordExpired {
        message: String,
        can_change_in_band: bool,
    },

    #[error("Authentication failed: {0}")]
    AuthenticationFailed(String),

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

    /// Whether `execute_transaction` provides true ACID atomic rollback on this engine.
    fn supports_atomic_transactions(&self) -> bool {
        self.supports_transactions()
    }

    /// Execute multiple statements and return one `QueryResult` per statement (multi-result-set API).
    async fn execute_batch_results(
        &self,
        statements: &[String],
        max_rows: usize,
    ) -> Result<Vec<QueryResult>, DbError> {
        let mut results = Vec::with_capacity(statements.len());
        for stmt in statements {
            results.push(self.execute_query(stmt, max_rows).await?);
        }
        Ok(results)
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

    /// Whether this engine supports changing the active user's password while connected.
    fn supports_password_change(&self) -> bool {
        false
    }

    /// Change the connected user's password on the database server.
    async fn change_password(
        &self,
        _old_password: &str,
        _new_password: &str,
    ) -> Result<(), DbError> {
        Err(DbError::QueryFailed(format!(
            "Changing passwords is not supported on {}",
            self.engine().display_name()
        )))
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        None
    }

    /// Open an isolated sibling session backed by its own connection/transaction state
    /// (for per-console isolation). Returns `Ok(None)` when the engine uses a shared or
    /// in-memory connection that cannot be cloned.
    async fn open_session(&self) -> Result<Option<Arc<dyn DatabaseDriver>>, DbError> {
        Ok(None)
    }

    /// Subscribe to live server log messages (e.g. PostgreSQL `RAISE NOTICE` / `INFO` / `WARNING`)
    /// emitted while a query is executing, so the UI can stream them in real time.
    fn subscribe_server_messages(&self) -> Option<std::sync::mpsc::Receiver<String>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll, Waker};

    fn block_on<F: Future>(fut: F) -> F::Output {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut fut = std::pin::pin!(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(val) => return val,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    struct StubDriver;

    #[async_trait]
    impl DatabaseDriver for StubDriver {
        fn engine(&self) -> EngineKind {
            EngineKind::Sqlite
        }

        fn label(&self) -> &str {
            "stub"
        }

        fn is_read_only(&self) -> bool {
            false
        }

        async fn test_connection(&self) -> Result<(), DbError> {
            Ok(())
        }

        async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
            Ok(Vec::new())
        }

        async fn execute_query(
            &self,
            _sql: &str,
            _max_rows: usize,
        ) -> Result<QueryResult, DbError> {
            Ok(QueryResult::empty(0))
        }

        async fn preview_table(
            &self,
            _schema: &str,
            _table: &str,
            _limit: usize,
        ) -> Result<QueryResult, DbError> {
            Ok(QueryResult::empty(0))
        }

        async fn execute_transaction(&self, _statements: &[String]) -> Result<u64, DbError> {
            Ok(0)
        }
    }

    #[test]
    fn cancel_handle_invokes_shares_on_clone_and_repeats() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        let handle = CancelHandle::new(move || {
            calls_ref.fetch_add(1, Ordering::SeqCst);
        });
        let cloned = handle.clone();

        handle.cancel();
        cloned.cancel();
        handle.cancel();

        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn db_error_display_for_all_variants() {
        assert_eq!(
            DbError::ConnectionFailed("refused".into()).to_string(),
            "Connection failed: refused"
        );
        assert_eq!(
            DbError::PasswordExpired {
                message: "ORA-28001: the password has expired".into(),
                can_change_in_band: true,
            }
            .to_string(),
            "Password expired: ORA-28001: the password has expired"
        );
        assert_eq!(
            DbError::AuthenticationFailed("invalid credentials".into()).to_string(),
            "Authentication failed: invalid credentials"
        );
        assert_eq!(
            DbError::QueryFailed("syntax error".into()).to_string(),
            "Query error: syntax error"
        );
        assert_eq!(DbError::Cancelled.to_string(), "Query was cancelled");
        assert_eq!(
            DbError::ReadOnlyViolation("DROP TABLE".into()).to_string(),
            "Read-only connection blocked write statement: DROP TABLE"
        );
        assert_eq!(
            DbError::InvalidConfig("missing host".into()).to_string(),
            "Invalid configuration: missing host"
        );
    }

    #[test]
    fn database_driver_default_methods_return_expected_fallbacks() {
        let driver = StubDriver;

        assert!(!driver.supports_transactions());
        assert!(!driver.supports_atomic_transactions());
        assert_eq!(driver.current_database(), None);
        assert!(driver.cancel_handle().is_none());
        assert!(driver.subscribe_server_messages().is_none());
        assert!(block_on(driver.open_session()).unwrap().is_none());

        let batch = block_on(
            driver.execute_batch_results(&["SELECT 1".to_string(), "SELECT 2".to_string()], 10),
        )
        .unwrap();
        assert_eq!(batch.len(), 2);

        let begin_err = block_on(driver.begin_transaction()).unwrap_err();
        assert!(matches!(begin_err, DbError::QueryFailed(ref m) if m.contains("SQLite")));

        let commit_err = block_on(driver.commit_transaction()).unwrap_err();
        assert!(matches!(commit_err, DbError::QueryFailed(ref m) if m.contains("SQLite")));

        let rollback_err = block_on(driver.rollback_transaction()).unwrap_err();
        assert!(matches!(rollback_err, DbError::QueryFailed(ref m) if m.contains("SQLite")));

        assert!(block_on(driver.set_active_schema("public")).is_ok());
        assert!(block_on(driver.list_databases()).unwrap().is_empty());

        let switch_err = block_on(driver.switch_database("other")).unwrap_err();
        assert!(matches!(switch_err, DbError::QueryFailed(ref m) if m.contains("SQLite")));

        let ddl = block_on(driver.load_object_ddl("public", "v_users", "VIEW")).unwrap();
        assert_eq!(
            ddl,
            "-- DDL inspection for VIEW public.v_users is not available on SQLite"
        );

        assert!(block_on(driver.load_sessions()).unwrap().is_empty());

        let kill_err = block_on(driver.kill_session("42")).unwrap_err();
        assert!(matches!(kill_err, DbError::QueryFailed(ref m) if m.contains("SQLite")));

        assert!(block_on(driver.load_locks()).unwrap().is_empty());
        assert!(block_on(driver.load_roles()).unwrap().is_empty());
        assert!(!driver.supports_password_change());
        let chg_err = block_on(driver.change_password("old", "new")).unwrap_err();
        assert!(matches!(chg_err, DbError::QueryFailed(ref m) if m.contains("SQLite")));
    }
}

//! Microsoft SQL Server / Azure SQL driver, built on `tiberius` (TDS).
//!
//! Each request takes the connection out of the session and puts it back only once the whole
//! response was read. The app cancels a query by dropping its future, so a half-read connection
//! is closed (which also makes the server stop the batch) instead of being reused.
//!
//! Not available through `tiberius`: `PRINT` / informational messages, and affected-row counts
//! for anything but a single `INSERT` / `UPDATE` / `DELETE`.

mod catalog;
mod decode;

use crate::ssh::SshTunnel;
use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use futures_util::TryStreamExt;
use opengrip_core::{
    CancelHandle, CellValue, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver,
    DbError, EngineKind, QueryResult, SchemaInfo, SslMode, qualified_table,
};
use opengrip_sql::{is_read_only_tsql, is_single_dml_without_output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, QueryItem};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, MutexGuard, watch};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

type TdsClient = Client<Compat<TcpStream>>;

/// Environment variable naming a CA certificate file to trust when TLS is required.
const EXTRA_CA_ENV: &str = "OPENGRIP_TLS_CA_FILE";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Prefix `build_explain_sql` puts in front of the statement to explain.
const SHOWPLAN_PREFIX: &str = "SET SHOWPLAN_TEXT ON;";
const SAVEPOINT: &str = "opengrip_apply";

#[derive(Clone)]
struct Endpoint {
    host: String,
    port: u16,
    /// Host name the server certificate must match (differs from `host` through a tunnel).
    server_name: String,
    user: String,
    password: String,
    ssl_mode: SslMode,
}

impl Endpoint {
    fn config(&self, database: &str) -> Config {
        let mut config = Config::new();
        config.host(&self.host);
        config.port(self.port);
        if !database.is_empty() {
            config.database(database);
        }
        config.application_name("OpenGrip");
        config.authentication(AuthMethod::sql_server(&self.user, &self.password));
        // `Disable` still encrypts the login, so the password never crosses the network bare.
        // As with libpq, `Require` encrypts without rejecting private/self-signed CAs;
        // `VerifyCa` and `VerifyFull` verify the server certificate.
        match self.ssl_mode {
            SslMode::Disable => {
                config.encryption(EncryptionLevel::Off);
                config.trust_cert();
            }
            SslMode::Prefer | SslMode::Require => {
                config.encryption(EncryptionLevel::Required);
                config.trust_cert();
            }
            SslMode::VerifyCa | SslMode::VerifyFull => {
                config.encryption(EncryptionLevel::Required);
                config.hostname_in_certificate(&self.server_name);
                if let Ok(path) = std::env::var(EXTRA_CA_ENV) {
                    config.trust_cert_ca(path);
                }
            }
        }
        config
    }

    async fn connect(&self, database: &str) -> Result<TdsClient, DbError> {
        tokio::time::timeout(CONNECT_TIMEOUT, self.connect_following_redirect(database))
            .await
            .map_err(|_| {
                DbError::ConnectionFailed(format!(
                    "Timed out connecting to SQL Server at {}:{}",
                    self.host, self.port
                ))
            })?
    }

    async fn connect_following_redirect(&self, database: &str) -> Result<TdsClient, DbError> {
        let mut config = self.config(database);
        // Azure SQL may answer the login with the address of the node to use instead.
        for _ in 0..2 {
            let address = config.get_addr();
            let tcp = TcpStream::connect(&address).await.map_err(|e| {
                DbError::ConnectionFailed(format!("Cannot connect to SQL Server at {address}: {e}"))
            })?;
            let _ = tcp.set_nodelay(true);
            match Client::connect(config.clone(), tcp.compat_write()).await {
                Ok(client) => return Ok(client),
                Err(tiberius::error::Error::Routing { host, port }) => {
                    config.host(host);
                    config.port(port);
                }
                Err(err) => return Err(classify_mssql_connect_error(&err)),
            }
        }
        Err(DbError::ConnectionFailed(
            "SQL Server redirected the connection more than once".into(),
        ))
    }
}

fn describe(err: &tiberius::error::Error) -> String {
    match err {
        tiberius::error::Error::Server(token) => format!(
            "[{}] {} (line {})",
            token.code(),
            token.message(),
            token.line()
        ),
        other => other.to_string(),
    }
}

pub(crate) fn classify_mssql_server_code(code: u32, message: String) -> DbError {
    match code {
        // 18487: password expired; 18488: password must be changed before login
        18487 | 18488 => DbError::PasswordExpired {
            message,
            can_change_in_band: false,
        },
        // 18456: Login failed for user
        18456 => DbError::AuthenticationFailed(message),
        _ => DbError::ConnectionFailed(message),
    }
}

fn classify_mssql_connect_error(err: &tiberius::error::Error) -> DbError {
    let msg = describe(err);
    match err {
        tiberius::error::Error::Server(token) => classify_mssql_server_code(token.code(), msg),
        _ => DbError::ConnectionFailed(msg),
    }
}

pub(crate) fn build_mssql_alter_login_password_sql(
    user: &str,
    old_password: &str,
    new_password: &str,
) -> String {
    let escaped_user = user.replace(']', "]]");
    let escaped_new = new_password.replace('\'', "''");
    let escaped_old = old_password.replace('\'', "''");
    format!(
        "ALTER LOGIN [{escaped_user}] WITH PASSWORD = '{escaped_new}' OLD_PASSWORD = '{escaped_old}'"
    )
}

fn query_error(err: tiberius::error::Error) -> DbError {
    DbError::QueryFailed(describe(&err))
}

/// A server error leaves the connection usable; an I/O or protocol error does not.
fn keeps_connection(err: &DbError) -> bool {
    matches!(err, DbError::QueryFailed(message) if message.starts_with('['))
}

pub struct MsSqlDriver {
    label: String,
    read_only: bool,
    endpoint: Endpoint,
    database: RwLock<String>,
    session: Mutex<Option<TdsClient>>,
    in_manual_tx: AtomicBool,
    cancel: watch::Sender<u64>,
    live_subscribers: LiveMessageSubscribers,
    _ssh_tunnel: Option<Arc<SshTunnel>>,
}

/// The connection taken out of the session for one request.
struct Lease<'a> {
    slot: MutexGuard<'a, Option<TdsClient>>,
    client: TdsClient,
}

impl Lease<'_> {
    /// Hands the connection back unless the request left it unusable.
    fn finish<T>(mut self, result: Result<T, DbError>) -> Result<T, DbError> {
        if result.as_ref().map_or_else(keeps_connection, |_| true) {
            *self.slot = Some(self.client);
        }
        result
    }
}

/// Runs an expression using `$client` on a leased connection.
macro_rules! with_client {
    ($driver:expr, |$client:ident| $body:expr) => {{
        let mut lease = $driver.lease().await?;
        let result = {
            let $client = &mut lease.client;
            $body
        };
        lease.finish(result)
    }};
}

impl MsSqlDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (host, port, database, user, password, ssl_mode) = match &config.target {
            ConnectionTarget::MsSql {
                host,
                port,
                database,
                user,
                password,
                ssl_mode,
            } => (
                host.clone(),
                *port,
                database.clone(),
                user.clone(),
                password.clone(),
                *ssl_mode,
            ),
            _ => return Err(DbError::InvalidConfig("Expected MSSQL target".into())),
        };

        let (connect_host, connect_port, tunnel) = match &config.ssh_tunnel {
            Some(ssh) => {
                let tunnel = SshTunnel::start(ssh, &host, port).await?;
                let local_port = tunnel.local_port();
                ("127.0.0.1".to_string(), local_port, Some(tunnel))
            }
            None => (host.clone(), port, None),
        };
        let endpoint = Endpoint {
            host: connect_host,
            port: connect_port,
            server_name: host,
            user,
            password,
            ssl_mode,
        };
        let client = endpoint.connect(&database).await?;
        let driver = Self {
            label: config.name.clone(),
            read_only: config.read_only,
            endpoint,
            database: RwLock::new(database),
            session: Mutex::new(Some(client)),
            in_manual_tx: AtomicBool::new(false),
            cancel: watch::Sender::new(0),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: tunnel.map(Arc::new),
        };
        // The login may have fallen back to the user's default database.
        let actual = tokio::time::timeout(CONNECT_TIMEOUT, driver.query_scalar("SELECT DB_NAME()"))
            .await
            .map_err(|_| {
                DbError::ConnectionFailed(
                    "Timed out reading default SQL Server database name".to_string(),
                )
            })??;
        if let (Some(actual), Ok(mut guard)) = (actual, driver.database.write()) {
            *guard = actual;
        }
        Ok(driver)
    }

    fn database_name(&self) -> String {
        self.database
            .read()
            .map(|name| name.clone())
            .unwrap_or_default()
    }

    async fn lease(&self) -> Result<Lease<'_>, DbError> {
        let mut slot = self.session.lock().await;
        let client = match slot.take() {
            Some(client) => client,
            None if self.in_manual_tx.load(Ordering::SeqCst) => {
                return Err(DbError::QueryFailed(
                    "The connection was closed, so the server rolled back the open transaction. \
                     Roll back to continue."
                        .into(),
                ));
            }
            None => self.endpoint.connect(&self.database_name()).await?,
        };
        Ok(Lease { slot, client })
    }

    async fn query_scalar(&self, sql: &str) -> Result<Option<String>, DbError> {
        let result = self.run(sql, 1).await?;
        Ok(result
            .rows
            .first()
            .and_then(|row| row.first())
            .filter(|cell| !cell.is_null())
            .map(CellValue::display_text))
    }

    /// Runs one batch, keeping at most `max_rows` rows of its first result set.
    async fn run(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        with_client!(self, |client| run_batch(client, sql, max_rows).await)
    }

    /// Runs a statement for its affected-row count.
    async fn run_dml(&self, sql: &str) -> Result<u64, DbError> {
        with_client!(self, |client| client
            .execute(sql, &[])
            .await
            .map(|done| done.total())
            .map_err(query_error))
    }

    /// `SHOWPLAN` must be the only statement of its batch, and applies to the batches after it.
    async fn explain(&self, statement: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let mut lease = self.lease().await?;
        let client = &mut lease.client;
        run_batch(client, "SET SHOWPLAN_TEXT ON", 0).await?;
        let plan = run_all_result_sets(client, statement, max_rows).await;
        // A connection stuck in SHOWPLAN mode would silently stop executing statements, so it is
        // only handed back once the mode is off.
        match run_batch(client, "SET SHOWPLAN_TEXT OFF", 0).await {
            Ok(_) => lease.finish(plan),
            Err(err) => Err(plan.err().unwrap_or(err)),
        }
    }
}

async fn run_batch(
    client: &mut TdsClient,
    sql: &str,
    max_rows: usize,
) -> Result<QueryResult, DbError> {
    collect(client, sql, max_rows, false).await
}

/// Like [`run_batch`], appending the rows of later result sets that have the same columns.
async fn run_all_result_sets(
    client: &mut TdsClient,
    sql: &str,
    max_rows: usize,
) -> Result<QueryResult, DbError> {
    collect(client, sql, max_rows, true).await
}

async fn collect_all_sets(
    client: &mut TdsClient,
    sql: &str,
    max_rows: usize,
) -> Result<Vec<QueryResult>, DbError> {
    let start = Instant::now();
    let mut stream = client.simple_query(sql).await.map_err(query_error)?;
    let mut sets: Vec<(Vec<ColumnMeta>, Vec<Vec<CellValue>>, bool)> = Vec::new();
    while let Some(item) = stream.try_next().await.map_err(query_error)? {
        match item {
            QueryItem::Metadata(meta) => {
                let idx = meta.result_index();
                while sets.len() <= idx {
                    sets.push((Vec::new(), Vec::new(), false));
                }
                sets[idx].0 = meta.columns().iter().map(decode::column_meta).collect();
            }
            QueryItem::Row(row) => {
                let idx = row.result_index();
                while sets.len() <= idx {
                    sets.push((Vec::new(), Vec::new(), false));
                }
                let entry = &mut sets[idx];
                if entry.1.len() >= max_rows {
                    entry.2 = true;
                    continue;
                }
                if entry.1.is_empty() {
                    decode::refine_type_names(&mut entry.0, &row);
                }
                entry
                    .1
                    .push(row.cells().map(|(_, data)| decode::cell(data)).collect());
            }
        }
    }
    let elapsed_ms = start.elapsed().as_millis() as u64;
    let mut out = Vec::new();
    for (columns, rows, truncated) in sets {
        if columns.is_empty() && rows.is_empty() {
            continue;
        }
        out.push(QueryResult {
            columns,
            rows,
            rows_affected: None,
            elapsed_ms,
            truncated,
            messages: Vec::new(),
        });
    }
    if out.is_empty() {
        out.push(QueryResult::command_ok(0, elapsed_ms));
    }
    Ok(out)
}

async fn collect(
    client: &mut TdsClient,
    sql: &str,
    max_rows: usize,
    merge_result_sets: bool,
) -> Result<QueryResult, DbError> {
    let start = Instant::now();
    let mut stream = client.simple_query(sql).await.map_err(query_error)?;
    let mut columns: Vec<ColumnMeta> = Vec::new();
    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    let mut truncated = false;
    let mut hidden_result_sets = 0usize;
    // The stream is read to its end: an error can arrive after the rows kept.
    while let Some(item) = stream.try_next().await.map_err(query_error)? {
        match item {
            QueryItem::Metadata(meta) => {
                if meta.result_index() == 0 {
                    columns = meta.columns().iter().map(decode::column_meta).collect();
                } else if !merge_result_sets {
                    hidden_result_sets += 1;
                }
            }
            QueryItem::Row(row) => {
                if row.result_index() != 0 && !merge_result_sets {
                    continue;
                }
                if rows.len() >= max_rows {
                    truncated = true;
                    continue;
                }
                if rows.is_empty() {
                    decode::refine_type_names(&mut columns, &row);
                }
                rows.push(row.cells().map(|(_, data)| decode::cell(data)).collect());
            }
        }
    }

    let elapsed_ms = start.elapsed().as_millis() as u64;
    if columns.is_empty() {
        return Ok(QueryResult::command_ok(0, elapsed_ms));
    }
    let messages = if hidden_result_sets > 0 {
        vec![format!(
            "[MSSQL] Showing the first result set; {hidden_result_sets} more not shown."
        )]
    } else {
        Vec::new()
    };
    Ok(QueryResult {
        columns,
        rows,
        rows_affected: None,
        elapsed_ms,
        truncated,
        messages,
    })
}

#[async_trait]
impl DatabaseDriver for MsSqlDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::MsSql
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn subscribe_server_messages(&self) -> Option<std::sync::mpsc::Receiver<String>> {
        Some(subscribe_live(&self.live_subscribers))
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let cancel = self.cancel.clone();
        Some(CancelHandle::new(move || cancel.send_modify(|n| *n += 1)))
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        self.run("SELECT 1", 1).await.map(|_| ())
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(QueryResult::empty(0));
        }
        let explained = trimmed.strip_prefix(SHOWPLAN_PREFIX).map(str::trim);
        // SHOWPLAN returns the plan without executing, so it is safe on read-only connections.
        if self.read_only && explained.is_none() && !is_read_only_tsql(trimmed) {
            return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
        }

        let mut cancelled = self.cancel.subscribe();
        let request = async {
            if let Some(statement) = explained {
                self.explain(statement, max_rows).await
            } else if is_single_dml_without_output(trimmed, EngineKind::MsSql) {
                let start = Instant::now();
                let affected = self.run_dml(trimmed).await?;
                Ok(QueryResult::command_ok(
                    affected,
                    start.elapsed().as_millis() as u64,
                ))
            } else {
                self.run(trimmed, max_rows).await
            }
        };
        let mut result = tokio::select! {
            biased;
            _ = cancelled.changed() => Err(DbError::Cancelled),
            result = request => result,
        }?;
        result.messages = result
            .messages
            .into_iter()
            .map(|m| emit_live_message(&self.live_subscribers, m))
            .collect();
        Ok(result)
    }

    async fn execute_batch_results(
        &self,
        statements: &[String],
        max_rows: usize,
    ) -> Result<Vec<QueryResult>, DbError> {
        let mut all = Vec::new();
        for sql in statements {
            let trimmed = sql.trim();
            if trimmed.is_empty() {
                continue;
            }
            let explained = trimmed.strip_prefix(SHOWPLAN_PREFIX).map(str::trim);
            if self.read_only && explained.is_none() && !is_read_only_tsql(trimmed) {
                return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
            }
            if explained.is_some() || is_single_dml_without_output(trimmed, EngineKind::MsSql) {
                all.push(self.execute_query(trimmed, max_rows).await?);
                continue;
            }
            let mut cancelled = self.cancel.subscribe();
            let request = async {
                let mut lease = self.lease().await?;
                let res = collect_all_sets(&mut lease.client, trimmed, max_rows).await;
                lease.finish(res)
            };
            let mut batch = tokio::select! {
                biased;
                _ = cancelled.changed() => Err(DbError::Cancelled),
                res = request => res,
            }?;
            for r in &mut batch {
                r.messages = r
                    .messages
                    .drain(..)
                    .map(|m| emit_live_message(&self.live_subscribers, m))
                    .collect();
            }
            all.extend(batch);
        }
        Ok(all)
    }

    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let name = qualified_table(schema, table, EngineKind::MsSql);
        self.run(&format!("SELECT TOP {limit} * FROM {name}"), limit)
            .await
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    async fn begin_transaction(&self) -> Result<(), DbError> {
        if self.in_manual_tx.load(Ordering::SeqCst) {
            return Ok(());
        }
        with_client!(self, |client| client
            .begin_transaction()
            .await
            .map_err(query_error))?;
        self.in_manual_tx.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn open_session(&self) -> Result<Option<Arc<dyn DatabaseDriver>>, DbError> {
        let db = self.database.read().map(|g| g.clone()).unwrap_or_default();
        let client = self.endpoint.connect(&db).await?;
        let driver = Self {
            label: self.label.clone(),
            read_only: self.read_only,
            endpoint: self.endpoint.clone(),
            database: RwLock::new(db),
            session: Mutex::new(Some(client)),
            in_manual_tx: AtomicBool::new(false),
            cancel: watch::Sender::new(0),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: self._ssh_tunnel.clone(),
        };
        Ok(Some(Arc::new(driver)))
    }

    async fn commit_transaction(&self) -> Result<(), DbError> {
        // The flag is cleared even if the connection was lost, so the session can recover.
        let result = async {
            with_client!(self, |client| client
                .commit_transaction()
                .await
                .map_err(query_error))
        }
        .await;
        self.in_manual_tx.store(false, Ordering::SeqCst);
        result
    }

    async fn rollback_transaction(&self) -> Result<(), DbError> {
        // A closed connection already rolled back.
        if self.in_manual_tx.swap(false, Ordering::SeqCst) && self.session.lock().await.is_none() {
            return Ok(());
        }
        with_client!(self, |client| client
            .rollback_transaction()
            .await
            .map_err(query_error))
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if statements.is_empty() {
            return Ok(0);
        }
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(statements[0].clone()));
        }
        // Inside a manual transaction, undo only this batch if it fails.
        let nested = self.in_manual_tx.load(Ordering::SeqCst);
        let mut lease = self.lease().await?;
        let client = &mut lease.client;
        let started = if nested {
            // `Client::save_transaction` sends a request SQL Server rejects (error 3979).
            run_batch(client, &format!("SAVE TRANSACTION {SAVEPOINT}"), 0)
                .await
                .map(|_| ())
        } else {
            client.begin_transaction().await.map_err(query_error)
        };
        if let Err(err) = started {
            return lease.finish(Err(err));
        }

        let mut total = 0u64;
        for sql in statements {
            match client.execute(sql.as_str(), &[]).await {
                Ok(done) => total += done.total(),
                Err(err) => {
                    let error = query_error(err);
                    let undone = if nested {
                        run_batch(client, &format!("ROLLBACK TRANSACTION {SAVEPOINT}"), 0)
                            .await
                            .map(|_| ())
                    } else {
                        client.rollback_transaction().await.map_err(query_error)
                    };
                    // If undoing failed, closing the connection rolls everything back.
                    return match undone {
                        Ok(()) => lease.finish(Err(error)),
                        Err(_) => Err(error),
                    };
                }
            }
        }
        if !nested {
            client.commit_transaction().await.map_err(query_error)?;
        }
        lease.finish(Ok(total))
    }

    async fn list_databases(&self) -> Result<Vec<String>, DbError> {
        with_client!(self, |client| catalog::databases(client).await)
    }

    fn current_database(&self) -> Option<String> {
        Some(self.database_name()).filter(|name| !name.is_empty())
    }

    async fn switch_database(&self, database: &str) -> Result<(), DbError> {
        if self.in_manual_tx.load(Ordering::SeqCst) {
            return Err(DbError::QueryFailed(
                "Commit or roll back the open transaction before switching databases".into(),
            ));
        }
        let client = self.endpoint.connect(database).await?;
        *self.session.lock().await = Some(client);
        if let Ok(mut guard) = self.database.write() {
            *guard = database.to_string();
        }
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        with_client!(self, |client| catalog::schemas(client).await)
    }

    async fn load_object_ddl(
        &self,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        let definition = with_client!(self, |client| catalog::definition(client, schema, name)
            .await)?;
        Ok(definition.unwrap_or_else(|| {
            format!(
                "-- No stored definition for {kind} {schema}.{name} (or no permission to see it)"
            )
        }))
    }

    fn supports_password_change(&self) -> bool {
        true
    }

    async fn change_password(&self, old_password: &str, new_password: &str) -> Result<(), DbError> {
        let sql =
            build_mssql_alter_login_password_sql(&self.endpoint.user, old_password, new_password);
        with_client!(self, |client| {
            run_batch(client, &sql, 0).await.map(|_| ())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_connection_and_endpoint_config_variants() {
        assert!(keeps_connection(&DbError::QueryFailed(
            "[208] Invalid object name".into()
        )));
        assert!(!keeps_connection(&DbError::QueryFailed("I/O error".into())));
        assert!(!keeps_connection(&DbError::Cancelled));
        assert!(!keeps_connection(&DbError::ConnectionFailed(
            "closed".into()
        )));

        for mode in [
            SslMode::Disable,
            SslMode::Prefer,
            SslMode::Require,
            SslMode::VerifyCa,
            SslMode::VerifyFull,
        ] {
            let ep = Endpoint {
                host: "127.0.0.1".into(),
                port: 1433,
                server_name: "sql.example.com".into(),
                user: "sa".into(),
                password: "pw".into(),
                ssl_mode: mode,
            };
            let cfg_with_db = ep.config("appdb");
            assert_eq!(cfg_with_db.get_addr(), "127.0.0.1:1433");
            let cfg_empty_db = ep.config("");
            assert_eq!(cfg_empty_db.get_addr(), "127.0.0.1:1433");
        }
    }

    #[test]
    fn mssql_error_classification_and_alter_login_sql() {
        assert!(matches!(
            classify_mssql_server_code(18487, "Login failed: password expired".into()),
            DbError::PasswordExpired {
                can_change_in_band: false,
                ..
            }
        ));
        assert!(matches!(
            classify_mssql_server_code(18488, "Login failed: password must change".into()),
            DbError::PasswordExpired {
                can_change_in_band: false,
                ..
            }
        ));
        assert!(matches!(
            classify_mssql_server_code(18456, "Login failed for user 'sa'".into()),
            DbError::AuthenticationFailed(_)
        ));
        assert!(matches!(
            classify_mssql_server_code(4060, "Cannot open database".into()),
            DbError::ConnectionFailed(_)
        ));
        assert_eq!(
            build_mssql_alter_login_password_sql("my]user", "o'ld", "n'ew"),
            "ALTER LOGIN [my]]user] WITH PASSWORD = 'n''ew' OLD_PASSWORD = 'o''ld'"
        );
    }

    #[tokio::test]
    async fn connect_rejects_wrong_target() {
        let wrong = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            MsSqlDriver::connect(&wrong).await,
            Err(DbError::InvalidConfig(_))
        ));
    }
}

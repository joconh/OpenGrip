use crate::ssh::SshTunnel;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use futures_util::TryStreamExt;
use opengrip_core::{
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, ForeignKeyInfo, IndexInfo, QueryResult, RoutineInfo,
    SchemaInfo, SequenceInfo, SessionInfo, SslMode, TableInfo, TableKind, TriggerInfo, quote_ident,
};
use opengrip_sql::analyze_sql;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio_postgres::types::{FromSql, Type};
use tokio_postgres::{AsyncMessage, CancelToken, Client, NoTls, Row};
use tokio_postgres_rustls::MakeRustlsConnect;
use uuid::Uuid;

#[derive(Clone)]
struct PgConnectParams {
    connect_host: String,
    connect_port: u16,
    /// Original target host for TLS SNI & hostname verification when tunnelling via SSH.
    tls_server_name: Option<String>,
    user: String,
    password: String,
    ssl_mode: SslMode,
    ssl_root_cert: Option<PathBuf>,
    read_only: bool,
}

#[derive(Clone)]
struct PgTlsConnect {
    inner: MakeRustlsConnect,
    server_name_override: Option<String>,
}

impl<S> tokio_postgres::tls::MakeTlsConnect<S> for PgTlsConnect
where
    MakeRustlsConnect: tokio_postgres::tls::MakeTlsConnect<S>,
{
    type Stream = <MakeRustlsConnect as tokio_postgres::tls::MakeTlsConnect<S>>::Stream;
    type TlsConnect = <MakeRustlsConnect as tokio_postgres::tls::MakeTlsConnect<S>>::TlsConnect;
    type Error = <MakeRustlsConnect as tokio_postgres::tls::MakeTlsConnect<S>>::Error;

    fn make_tls_connect(&mut self, domain: &str) -> Result<Self::TlsConnect, Self::Error> {
        let effective = self.server_name_override.as_deref().unwrap_or(domain);
        self.inner.make_tls_connect(effective)
    }
}

struct PgActiveClient {
    database: String,
    client: Arc<Client>,
    cancel_token: CancelToken,
    tls_connector: Option<PgTlsConnect>,
    notices: Arc<Mutex<Vec<String>>>,
}

type LiveMessageSubscribers = Arc<Mutex<Vec<std::sync::mpsc::Sender<String>>>>;

pub struct PostgresDriver {
    label: String,
    read_only: bool,
    conn_params: PgConnectParams,
    state: Arc<RwLock<PgActiveClient>>,
    active_schema: Arc<RwLock<Option<String>>>,
    in_manual_tx: Arc<AtomicBool>,
    rt_handle: tokio::runtime::Handle,
    live_subscribers: LiveMessageSubscribers,
    _ssh_tunnel: Option<Arc<SshTunnel>>,
}

const PG_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

enum PgConnectAttemptError {
    TimedOut(String),
    Other(DbError),
}

fn format_connect_timeout(timeout: Duration) -> String {
    format!(
        "PostgreSQL connection timed out after {:.1}s waiting for server handshake",
        timeout.as_secs_f64()
    )
}

async fn open_pg_client(
    params: &PgConnectParams,
    database: &str,
    live_subscribers: LiveMessageSubscribers,
) -> Result<PgActiveClient, DbError> {
    open_pg_client_with_timeout(params, database, live_subscribers, PG_CONNECT_TIMEOUT).await
}

async fn open_pg_client_with_timeout(
    params: &PgConnectParams,
    database: &str,
    live_subscribers: LiveMessageSubscribers,
    timeout: Duration,
) -> Result<PgActiveClient, DbError> {
    let mut pg_cfg = tokio_postgres::Config::new();
    pg_cfg
        .host(&params.connect_host)
        .port(params.connect_port)
        .connect_timeout(timeout)
        .application_name("OpenGrip");
    if !params.user.is_empty() {
        pg_cfg.user(&params.user);
    }
    if !database.is_empty() {
        pg_cfg.dbname(database);
    }
    if !params.password.is_empty() {
        pg_cfg.password(&params.password);
    }

    let notices = Arc::new(Mutex::new(Vec::new()));
    let (client, tls_connector) = match params.ssl_mode {
        SslMode::Disable => {
            let client = connect_plain(
                &pg_cfg,
                Arc::clone(&notices),
                Arc::clone(&live_subscribers),
                timeout,
            )
            .await
            .map_err(|e| match e {
                PgConnectAttemptError::TimedOut(msg) => DbError::ConnectionFailed(msg),
                PgConnectAttemptError::Other(err) => err,
            })?;
            (client, None)
        }
        SslMode::Require | SslMode::VerifyCa | SslMode::VerifyFull => {
            let tls = build_rustls_connector(
                params.ssl_mode,
                params.ssl_root_cert.as_deref(),
                params.tls_server_name.clone(),
            )?;
            let client = connect_tls(
                &pg_cfg,
                tls.clone(),
                Arc::clone(&notices),
                Arc::clone(&live_subscribers),
                timeout,
            )
            .await
            .map_err(|e| match e {
                PgConnectAttemptError::TimedOut(msg) => DbError::ConnectionFailed(msg),
                PgConnectAttemptError::Other(err) => err,
            })?;
            (client, Some(tls))
        }
        SslMode::Prefer => {
            let tls = build_rustls_connector(
                SslMode::Prefer,
                params.ssl_root_cert.as_deref(),
                params.tls_server_name.clone(),
            )?;
            match connect_tls(
                &pg_cfg,
                tls.clone(),
                Arc::clone(&notices),
                Arc::clone(&live_subscribers),
                timeout,
            )
            .await
            {
                Ok(client) => (client, Some(tls)),
                Err(PgConnectAttemptError::TimedOut(msg)) => {
                    return Err(DbError::ConnectionFailed(msg));
                }
                Err(PgConnectAttemptError::Other(err @ DbError::AuthenticationFailed(_))) => {
                    return Err(err);
                }
                Err(PgConnectAttemptError::Other(tls_err)) => {
                    tracing::info!(
                        "PostgreSQL TLS connect failed under sslmode=prefer ({tls_err}); falling back to plaintext"
                    );
                    let client = connect_plain(
                        &pg_cfg,
                        Arc::clone(&notices),
                        Arc::clone(&live_subscribers),
                        timeout,
                    )
                    .await
                    .map_err(|e| match e {
                        PgConnectAttemptError::TimedOut(msg) => DbError::ConnectionFailed(msg),
                        PgConnectAttemptError::Other(err) => err,
                    })?;
                    (client, None)
                }
            }
        }
    };

    let cancel_token = client.cancel_token();

    if params.read_only {
        client
            .batch_execute("SET default_transaction_read_only = on;")
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
    }

    let resolved_db = client
        .query_opt("SELECT current_database()", &[])
        .await
        .ok()
        .flatten()
        .map(|r| r.get::<_, String>(0))
        .unwrap_or_else(|| database.to_string());

    Ok(PgActiveClient {
        database: resolved_db,
        client: Arc::new(client),
        cancel_token,
        tls_connector,
        notices,
    })
}

impl PostgresDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (host, port, database, user, password, ssl_mode, ssl_root_cert) = match &config.target {
            ConnectionTarget::Postgres {
                host,
                port,
                database,
                user,
                password,
                ssl_mode,
                ssl_root_cert,
            } => (
                host,
                *port,
                database,
                user,
                password,
                *ssl_mode,
                ssl_root_cert.clone(),
            ),
            _ => {
                return Err(DbError::InvalidConfig(
                    "Expected PostgreSQL connection config".to_string(),
                ));
            }
        };

        let (connect_host, connect_port, tls_server_name, ssh_tunnel) = match &config.ssh_tunnel {
            Some(ssh) => {
                let tunnel = SshTunnel::start(ssh, host, port).await?;
                let local_port = tunnel.local_port();
                (
                    "127.0.0.1".to_string(),
                    local_port,
                    Some(host.clone()),
                    Some(tunnel),
                )
            }
            None => (host.clone(), port, None, None),
        };

        let conn_params = PgConnectParams {
            connect_host,
            connect_port,
            tls_server_name,
            user: user.clone(),
            password: password.clone(),
            ssl_mode,
            ssl_root_cert,
            read_only: config.read_only,
        };

        let live_subscribers: LiveMessageSubscribers = Arc::new(Mutex::new(Vec::new()));
        let active = if database.trim().is_empty() {
            // Connect to the standard 'postgres' maintenance DB first; fall back to user DB.
            match open_pg_client(&conn_params, "postgres", Arc::clone(&live_subscribers)).await {
                Ok(c) => c,
                Err(first_err) => {
                    if !user.is_empty() && user != "postgres" {
                        open_pg_client(&conn_params, user, Arc::clone(&live_subscribers))
                            .await
                            .map_err(|_| first_err)?
                    } else {
                        return Err(first_err);
                    }
                }
            }
        } else {
            open_pg_client(&conn_params, database.trim(), Arc::clone(&live_subscribers)).await?
        };

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            conn_params,
            state: Arc::new(RwLock::new(active)),
            active_schema: Arc::new(RwLock::new(None)),
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            rt_handle: tokio::runtime::Handle::current(),
            live_subscribers,
            _ssh_tunnel: ssh_tunnel.map(Arc::new),
        })
    }

    fn active_client(&self) -> Arc<Client> {
        let guard = self.state.read().expect("Postgres state RwLock poisoned");
        Arc::clone(&guard.client)
    }

    fn drain_notices(&self) -> Vec<String> {
        let notices_arc = {
            let guard = self.state.read().expect("Postgres state RwLock poisoned");
            Arc::clone(&guard.notices)
        };
        let mut guard = notices_arc.lock().expect("Postgres notices Mutex poisoned");
        std::mem::take(&mut *guard)
    }
}

fn format_pg_notice(n: &tokio_postgres::error::DbError) -> String {
    let mut line = format!("[{}] {}", n.severity(), n.message());
    if let Some(detail) = n.detail() {
        line.push_str(&format!("\n  DETAIL: {detail}"));
    }
    if let Some(hint) = n.hint() {
        line.push_str(&format!("\n  HINT: {hint}"));
    }
    line
}

fn dispatch_pg_message(
    formatted: String,
    notices: &Arc<Mutex<Vec<String>>>,
    live_subscribers: &LiveMessageSubscribers,
) {
    if let Ok(mut buf) = notices.lock() {
        buf.push(formatted.clone());
    }
    if let Ok(mut subs) = live_subscribers.lock() {
        subs.retain(|tx| tx.send(formatted.clone()).is_ok());
    }
}

pub(crate) fn classify_pg_sqlstate_connect_error(
    code: Option<&tokio_postgres::error::SqlState>,
    formatted: String,
    tls: bool,
) -> DbError {
    if matches!(
        code,
        Some(c)
            if *c == tokio_postgres::error::SqlState::INVALID_PASSWORD
                || *c == tokio_postgres::error::SqlState::INVALID_AUTHORIZATION_SPECIFICATION
    ) {
        DbError::AuthenticationFailed(formatted)
    } else if tls {
        DbError::ConnectionFailed(format!("TLS connection failed: {formatted}"))
    } else {
        DbError::ConnectionFailed(formatted)
    }
}

pub(crate) fn build_pg_alter_user_password_sql(new_password: &str) -> String {
    let escaped = new_password.replace('\'', "''");
    format!("ALTER USER CURRENT_USER WITH PASSWORD '{escaped}'")
}

async fn connect_plain(
    pg_cfg: &tokio_postgres::Config,
    notices: Arc<Mutex<Vec<String>>>,
    live_subscribers: LiveMessageSubscribers,
    timeout: Duration,
) -> Result<Client, PgConnectAttemptError> {
    let (client, mut connection) = tokio::time::timeout(timeout, pg_cfg.connect(NoTls))
        .await
        .map_err(|_| PgConnectAttemptError::TimedOut(format_connect_timeout(timeout)))?
        .map_err(|e| {
            PgConnectAttemptError::Other(classify_pg_sqlstate_connect_error(
                e.code(),
                format_pg_error(&e),
                false,
            ))
        })?;
    tokio::spawn(async move {
        while let Some(msg) = std::future::poll_fn(|cx| connection.poll_message(cx)).await {
            match msg {
                Ok(AsyncMessage::Notice(n)) => {
                    dispatch_pg_message(format_pg_notice(&n), &notices, &live_subscribers);
                }
                Ok(AsyncMessage::Notification(n)) => {
                    dispatch_pg_message(
                        format!("[NOTIFY {}] {}", n.channel(), n.payload()),
                        &notices,
                        &live_subscribers,
                    );
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!("PostgreSQL connection closed: {}", format_pg_error(&err));
                    break;
                }
            }
        }
    });
    Ok(client)
}

async fn connect_tls(
    pg_cfg: &tokio_postgres::Config,
    tls: PgTlsConnect,
    notices: Arc<Mutex<Vec<String>>>,
    live_subscribers: LiveMessageSubscribers,
    timeout: Duration,
) -> Result<Client, PgConnectAttemptError> {
    let (client, mut connection) = tokio::time::timeout(timeout, pg_cfg.connect(tls))
        .await
        .map_err(|_| PgConnectAttemptError::TimedOut(format_connect_timeout(timeout)))?
        .map_err(|e| {
            PgConnectAttemptError::Other(classify_pg_sqlstate_connect_error(
                e.code(),
                format_pg_error(&e),
                true,
            ))
        })?;
    tokio::spawn(async move {
        while let Some(msg) = std::future::poll_fn(|cx| connection.poll_message(cx)).await {
            match msg {
                Ok(AsyncMessage::Notice(n)) => {
                    dispatch_pg_message(format_pg_notice(&n), &notices, &live_subscribers);
                }
                Ok(AsyncMessage::Notification(n)) => {
                    dispatch_pg_message(
                        format!("[NOTIFY {}] {}", n.channel(), n.payload()),
                        &notices,
                        &live_subscribers,
                    );
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(
                        "PostgreSQL TLS connection closed: {}",
                        format_pg_error(&err)
                    );
                    break;
                }
            }
        }
    });
    Ok(client)
}

/// Verifier for `sslmode=prefer` / `sslmode=require`: encrypts the channel and verifies TLS
/// handshake signatures without requiring the peer certificate to chain to a system/custom CA
/// (matching standard `libpq` semantics so private-CA services like AWS RDS work out of the box).
#[derive(Debug)]
struct NoCertVerification {
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for NoCertVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Verifier for `sslmode=verify-ca`: strictly validates the certificate chain, expiry, and
/// signatures against the configured trust roots, while permitting hostname mismatches.
#[derive(Debug)]
struct VerifyCaServerCertVerifier {
    inner: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for VerifyCaServerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Ok(v) => Ok(v),
            Err(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            Err(err) => Err(err),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn expand_tilde_path(path: &Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if raw == "~" {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    path.to_path_buf()
}

fn load_root_cert_store(ssl_root_cert: Option<&Path>) -> Result<RootCertStore, DbError> {
    let mut roots = RootCertStore::empty();
    if let Some(cert_path) = ssl_root_cert.filter(|p| !p.as_os_str().is_empty()) {
        let expanded = expand_tilde_path(cert_path);
        let bytes = std::fs::read(&expanded).map_err(|e| {
            DbError::ConnectionFailed(format!(
                "Failed to read CA certificate '{}': {e}",
                expanded.display()
            ))
        })?;
        let mut added = 0usize;
        for cert in CertificateDer::pem_slice_iter(&bytes) {
            let cert = cert.map_err(|e| {
                DbError::ConnectionFailed(format!(
                    "Failed to parse PEM CA certificate '{}': {e}",
                    expanded.display()
                ))
            })?;
            if roots.add(cert).is_ok() {
                added += 1;
            }
        }
        if added == 0 {
            return Err(DbError::ConnectionFailed(format!(
                "No valid PEM certificates found in '{}'",
                expanded.display()
            )));
        }
    } else {
        let cert_result = rustls_native_certs::load_native_certs();
        for cert in cert_result.certs {
            let _ = roots.add(cert);
        }
    }
    Ok(roots)
}

fn build_rustls_connector(
    ssl_mode: SslMode,
    ssl_root_cert: Option<&Path>,
    server_name_override: Option<String>,
) -> Result<PgTlsConnect, DbError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| DbError::ConnectionFailed(format!("TLS protocol init failed: {e}")))?;

    let tls_config = match ssl_mode {
        SslMode::Disable | SslMode::Prefer | SslMode::Require => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoCertVerification { provider }))
            .with_no_client_auth(),
        SslMode::VerifyCa => {
            let roots = load_root_cert_store(ssl_root_cert)?;
            if roots.is_empty() {
                return Err(DbError::ConnectionFailed(
                    "No root CA certificates available in OS trust store; select a CA certificate (.pem) file or use SSL mode 'Require'".to_string(),
                ));
            }
            let webpki = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .map_err(|e| {
                    DbError::ConnectionFailed(format!("TLS CA verifier init failed: {e}"))
                })?;
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(VerifyCaServerCertVerifier {
                    inner: webpki,
                }))
                .with_no_client_auth()
        }
        SslMode::VerifyFull => {
            let roots = load_root_cert_store(ssl_root_cert)?;
            builder.with_root_certificates(roots).with_no_client_auth()
        }
    };

    Ok(PgTlsConnect {
        inner: MakeRustlsConnect::new(tls_config),
        server_name_override,
    })
}

#[async_trait]
impl DatabaseDriver for PostgresDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::Postgres
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn subscribe_server_messages(&self) -> Option<std::sync::mpsc::Receiver<String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        if let Ok(mut subs) = self.live_subscribers.lock() {
            subs.push(tx);
        }
        Some(rx)
    }

    fn supports_password_change(&self) -> bool {
        true
    }

    async fn change_password(
        &self,
        _old_password: &str,
        new_password: &str,
    ) -> Result<(), DbError> {
        let client = self.active_client();
        let sql = build_pg_alter_user_password_sql(new_password);
        client
            .batch_execute(&sql)
            .await
            .map_err(|e| DbError::QueryFailed(format_pg_error(&e)))
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let (token, tls) = {
            let guard = self.state.read().ok()?;
            (guard.cancel_token.clone(), guard.tls_connector.clone())
        };
        let rt_handle = self.rt_handle.clone();
        Some(CancelHandle::new(move || {
            let token = token.clone();
            let tls = tls.clone();
            rt_handle.spawn(async move {
                if let Some(tls_conn) = tls {
                    let _ = token.cancel_query(tls_conn).await;
                } else {
                    let _ = token.cancel_query(NoTls).await;
                }
            });
        }))
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        let client = self.active_client();
        client
            .simple_query("SELECT 1")
            .await
            .map(|_| ())
            .map_err(|e| DbError::ConnectionFailed(format_pg_error(&e)))
    }

    async fn list_databases(&self) -> Result<Vec<String>, DbError> {
        let client = self.active_client();
        let rows = client
            .query(
                "SELECT datname
                 FROM pg_database
                 WHERE datistemplate = false
                   AND datallowconn = true
                 ORDER BY datname ASC",
                &[],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(rows.into_iter().map(|r| r.get::<_, String>(0)).collect())
    }

    fn current_database(&self) -> Option<String> {
        self.state
            .read()
            .ok()
            .map(|g| g.database.clone())
            .filter(|s| !s.is_empty())
    }

    async fn switch_database(&self, database: &str) -> Result<(), DbError> {
        let target = database.trim();
        if target.is_empty() {
            return Err(DbError::InvalidConfig(
                "Database name cannot be empty".into(),
            ));
        }
        let next = open_pg_client(
            &self.conn_params,
            target,
            Arc::clone(&self.live_subscribers),
        )
        .await?;
        self.in_manual_tx.store(false, Ordering::SeqCst);
        let mut guard = self
            .state
            .write()
            .map_err(|_| DbError::QueryFailed("Postgres state lock poisoned".into()))?;
        *guard = next;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let client = self.active_client();
        let schema_rows = client
            .query(
                "SELECT n.nspname
                 FROM pg_namespace n
                 WHERE n.nspname NOT LIKE 'pg_toast%'
                   AND n.nspname NOT LIKE 'pg_temp%'
                   AND has_schema_privilege(n.oid, 'USAGE')
                 ORDER BY n.nspname",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        let tables_rows = client
            .query(
                "SELECT n.nspname,
                        c.relname,
                        CASE c.relkind
                            WHEN 'v' THEN 'VIEW'
                            WHEN 'm' THEN 'MATERIALIZED VIEW'
                            WHEN 'f' THEN 'FOREIGN'
                            ELSE 'BASE TABLE'
                        END AS table_type
                 FROM pg_class c
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f')
                   AND n.nspname NOT LIKE 'pg_toast%'
                   AND n.nspname NOT LIKE 'pg_temp%'
                   AND has_table_privilege(c.oid, 'SELECT,INSERT,UPDATE,DELETE,TRUNCATE,REFERENCES,TRIGGER')
                 ORDER BY n.nspname, table_type, c.relname",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        let col_rows = client
            .query(
                "SELECT n.nspname,
                        c.relname,
                        a.attname,
                        pg_catalog.format_type(a.atttypid, a.atttypmod) AS full_data_type,
                        CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END AS is_nullable,
                        pg_catalog.pg_get_expr(d.adbin, d.adrelid) AS column_default,
                        a.atttypid::oid AS type_oid
                 FROM pg_attribute a
                 JOIN pg_class c ON c.oid = a.attrelid
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
                 WHERE a.attnum > 0
                   AND NOT a.attisdropped
                   AND c.relkind IN ('r', 'p', 'v', 'm', 'f')
                   AND n.nspname NOT LIKE 'pg_toast%'
                   AND n.nspname NOT LIKE 'pg_temp%'
                 ORDER BY n.nspname, c.relname, a.attnum",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        let pk_rows = client
            .query(
                "SELECT n.nspname, c.relname, a.attname
                 FROM pg_index i
                 JOIN pg_class c ON c.oid = i.indrelid
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = ANY(i.indkey)
                 WHERE i.indisprimary
                   AND n.nspname NOT IN ('pg_catalog', 'information_schema')",
                &[],
            )
            .await
            .or_warn("primary keys");

        let pk_set: HashSet<(String, String, String)> = pk_rows
            .into_iter()
            .map(|r| (r.get(0), r.get(1), r.get(2)))
            .collect();

        let fk_rows = client
            .query(
                "SELECT
                    ns.nspname AS source_schema,
                    cl.relname AS source_table,
                    att.attname AS source_column,
                    fns.nspname AS target_schema,
                    fcl.relname AS target_table,
                    fatt.attname AS target_column
                 FROM pg_constraint con
                 JOIN pg_class cl ON cl.oid = con.conrelid
                 JOIN pg_namespace ns ON ns.oid = cl.relnamespace
                 JOIN pg_class fcl ON fcl.oid = con.confrelid
                 JOIN pg_namespace fns ON fns.oid = fcl.relnamespace
                 JOIN LATERAL unnest(con.conkey, con.confkey) AS cols(src_attnum, dst_attnum) ON TRUE
                 JOIN pg_attribute att ON att.attrelid = con.conrelid AND att.attnum = cols.src_attnum
                 JOIN pg_attribute fatt ON fatt.attrelid = con.confrelid AND fatt.attnum = cols.dst_attnum
                 WHERE con.contype = 'f'
                   AND ns.nspname NOT IN ('pg_catalog', 'information_schema')",
                &[],
            )
            .await
            .or_warn("foreign keys");

        let mut fks_by_table: BTreeMap<(String, String), Vec<ForeignKeyInfo>> = BTreeMap::new();
        for row in fk_rows {
            let src_schema: String = row.get(0);
            let src_table: String = row.get(1);
            fks_by_table
                .entry((src_schema, src_table))
                .or_default()
                .push(ForeignKeyInfo {
                    column: row.get(2),
                    target_schema: row.get(3),
                    target_table: row.get(4),
                    target_column: row.get(5),
                });
        }

        let comment_rows = client
            .query(
                "SELECT n.nspname, c.relname, d.objsubid, a.attname, d.description
                 FROM pg_description d
                 JOIN pg_class c ON c.oid = d.objoid AND d.classoid = 'pg_class'::regclass
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = d.objsubid AND d.objsubid > 0
                 WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
                   AND c.relkind IN ('r', 'v', 'm', 'p', 'f')",
                &[],
            )
            .await
            .or_warn("comments");
        let mut col_comments: HashMap<(String, String, String), String> = HashMap::new();
        let mut table_comments: HashMap<(String, String), String> = HashMap::new();
        for row in comment_rows {
            let schema: String = row.get(0);
            let table: String = row.get(1);
            let objsubid: i32 = row.get(2);
            let col: Option<String> = row.get(3);
            let desc: Option<String> = row.get(4);
            let Some(desc) = desc.filter(|d| !d.trim().is_empty()) else {
                continue;
            };
            if objsubid > 0 {
                if let Some(col) = col {
                    col_comments.insert((schema, table, col), desc);
                }
            } else {
                table_comments.insert((schema, table), desc);
            }
        }

        let enum_rows = client
            .query(
                "SELECT enumtypid::oid, enumlabel
                 FROM pg_enum
                 ORDER BY enumtypid, enumsortorder",
                &[],
            )
            .await
            .or_warn("enum values");
        let mut enums_by_oid: HashMap<u32, Vec<String>> = HashMap::new();
        for row in enum_rows {
            let oid: u32 = row.get(0);
            let label: String = row.get(1);
            enums_by_oid.entry(oid).or_default().push(label);
        }

        let check_rows = client
            .query(
                "SELECT n.nspname, c.relname, con.conname, pg_catalog.pg_get_constraintdef(con.oid)
                 FROM pg_constraint con
                 JOIN pg_class c ON c.oid = con.conrelid
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE con.contype = 'c'
                   AND n.nspname NOT IN ('pg_catalog', 'information_schema')
                 ORDER BY n.nspname, c.relname, con.conname",
                &[],
            )
            .await
            .or_warn("check constraints");
        let mut checks_by_table: BTreeMap<(String, String), Vec<opengrip_core::CheckConstraint>> =
            BTreeMap::new();
        for row in check_rows {
            let s: String = row.get(0);
            let t: String = row.get(1);
            checks_by_table
                .entry((s, t))
                .or_default()
                .push(opengrip_core::CheckConstraint {
                    name: row.get(2),
                    expression: row.get(3),
                });
        }

        let est_rows = client
            .query(
                "SELECT n.nspname, c.relname, GREATEST(c.reltuples, 0)::bigint
                 FROM pg_class c
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE c.relkind IN ('r', 'p', 'm')
                   AND n.nspname NOT IN ('pg_catalog', 'information_schema')
                   AND n.nspname NOT LIKE 'pg_toast%'
                   AND c.reltuples >= 0",
                &[],
            )
            .await
            .or_warn("row estimates");
        let mut row_estimates: HashMap<(String, String), i64> = HashMap::new();
        for row in est_rows {
            let s: String = row.get(0);
            let t: String = row.get(1);
            let est: i64 = row.get(2);
            row_estimates.insert((s, t), est);
        }

        let mut cols_by_table: BTreeMap<(String, String), Vec<ColumnInfo>> = BTreeMap::new();
        for row in col_rows {
            let schema: String = row.get(0);
            let table: String = row.get(1);
            let name: String = row.get(2);
            let data_type: String = row.get(3);
            let is_nullable: String = row.get(4);
            let default_value: Option<String> = row.get(5);
            let type_oid: u32 = row.get(6);
            let is_primary_key = pk_set.contains(&(schema.clone(), table.clone(), name.clone()));
            let comment = col_comments
                .get(&(schema.clone(), table.clone(), name.clone()))
                .cloned();
            let enum_values = enums_by_oid.get(&type_oid).cloned().unwrap_or_default();

            cols_by_table
                .entry((schema, table))
                .or_default()
                .push(ColumnInfo {
                    name,
                    data_type,
                    nullable: is_nullable.eq_ignore_ascii_case("YES"),
                    is_primary_key,
                    default_value,
                    comment,
                    enum_values,
                });
        }

        let idx_rows = client
            .query(
                "SELECT n.nspname, t.relname, ic.relname, i.indisunique, i.indisprimary, a.attname
                 FROM pg_index i
                 JOIN pg_class t ON t.oid = i.indrelid
                 JOIN pg_class ic ON ic.oid = i.indexrelid
                 JOIN pg_namespace n ON n.oid = t.relnamespace
                 JOIN LATERAL unnest(i.indkey) WITH ORDINALITY AS k(attnum, ord) ON TRUE
                 JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum
                 WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
                 ORDER BY n.nspname, t.relname, ic.relname, k.ord",
                &[],
            )
            .await
            .or_warn("indexes");

        let mut idxs_by_table: BTreeMap<(String, String), Vec<IndexInfo>> = BTreeMap::new();
        for row in idx_rows {
            let schema: String = row.get(0);
            let table: String = row.get(1);
            let idx_name: String = row.get(2);
            let is_unique: bool = row.get(3);
            let is_primary: bool = row.get(4);
            let col_name: String = row.get(5);
            let entry = idxs_by_table.entry((schema, table)).or_default();
            if let Some(existing) = entry.iter_mut().find(|ix| ix.name == idx_name) {
                existing.columns.push(col_name);
            } else {
                entry.push(IndexInfo {
                    name: idx_name,
                    columns: vec![col_name],
                    is_unique,
                    is_primary,
                });
            }
        }

        let trg_rows = client
            .query(
                "SELECT n.nspname, c.relname, t.tgname,
                        CASE WHEN t.tgtype::int & 2 <> 0 THEN 'BEFORE'
                             WHEN t.tgtype::int & 64 <> 0 THEN 'INSTEAD OF'
                             ELSE 'AFTER' END,
                        ev.event
                 FROM pg_trigger t
                 JOIN pg_class c ON c.oid = t.tgrelid
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 CROSS JOIN LATERAL (VALUES (4, 'INSERT'), (8, 'DELETE'), (16, 'UPDATE'), (32, 'TRUNCATE'))
                        AS ev(bit, event)
                 WHERE NOT t.tgisinternal
                   AND t.tgtype::int & ev.bit <> 0
                   AND n.nspname NOT IN ('pg_catalog', 'information_schema')
                 ORDER BY n.nspname, c.relname, t.tgname",
                &[],
            )
            .await
            .or_warn("triggers");

        let mut trgs_by_table: BTreeMap<(String, String), Vec<TriggerInfo>> = BTreeMap::new();
        for row in trg_rows {
            let schema: String = row.get(0);
            let table: String = row.get(1);
            let name: String = row.get(2);
            let timing: String = row.get(3);
            let event: String = row.get(4);
            let list = trgs_by_table.entry((schema, table)).or_default();
            if let Some(existing) = list
                .iter_mut()
                .find(|t| t.name == name && t.timing == timing)
            {
                if !existing.event.split(" OR ").any(|e| e == event) {
                    existing.event.push_str(" OR ");
                    existing.event.push_str(&event);
                }
            } else {
                list.push(TriggerInfo {
                    name,
                    timing,
                    event,
                });
            }
        }

        let routine_rows = client
            .query(
                "SELECT n.nspname, p.proname,
                        CASE WHEN p.prokind = 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END,
                        pg_catalog.pg_get_function_result(p.oid),
                        pg_catalog.pg_get_function_identity_arguments(p.oid)
                 FROM pg_proc p
                 JOIN pg_namespace n ON n.oid = p.pronamespace
                 WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
                   AND p.prokind IN ('f', 'p')
                 ORDER BY n.nspname, p.proname",
                &[],
            )
            .await
            .or_warn("routines");

        let mut routines_by_schema: BTreeMap<String, Vec<RoutineInfo>> = BTreeMap::new();
        for row in routine_rows {
            let schema: String = row.get(0);
            routines_by_schema
                .entry(schema)
                .or_default()
                .push(RoutineInfo {
                    name: row.get(1),
                    kind: row.get(2),
                    return_type: row.get(3),
                    arguments: row.get(4),
                });
        }

        let seq_rows = client
            .query(
                "SELECT n.nspname, c.relname
                 FROM pg_class c
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE c.relkind = 'S'
                   AND n.nspname NOT IN ('pg_catalog', 'information_schema')
                   AND NOT EXISTS (
                       SELECT 1 FROM pg_depend dep
                       WHERE dep.classid = 'pg_class'::regclass
                         AND dep.objid = c.oid
                         AND dep.deptype = 'i')
                   AND CASE WHEN c.relkind = 'S' THEN has_sequence_privilege(c.oid, 'SELECT,UPDATE,USAGE') END
                 ORDER BY n.nspname, c.relname",
                &[],
            )
            .await
            .or_warn("sequences");

        let mut seqs_by_schema: BTreeMap<String, Vec<SequenceInfo>> = BTreeMap::new();
        for row in seq_rows {
            let schema: String = row.get(0);
            seqs_by_schema
                .entry(schema)
                .or_default()
                .push(SequenceInfo { name: row.get(1) });
        }

        let mut schemas: BTreeMap<String, Vec<TableInfo>> = BTreeMap::new();
        for row in schema_rows {
            let schema_name: String = row.get(0);
            schemas.entry(schema_name).or_default();
        }
        for row in tables_rows {
            let schema: String = row.get(0);
            let name: String = row.get(1);
            let table_type: String = row.get(2);
            let kind = match table_type.as_str() {
                "VIEW" => TableKind::View,
                "MATERIALIZED VIEW" => TableKind::MaterializedView,
                _ => TableKind::Table,
            };
            let columns = cols_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            let foreign_keys = fks_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            let indexes = idxs_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            let triggers = trgs_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();

            let comment = table_comments.get(&(schema.clone(), name.clone())).cloned();
            let check_constraints = checks_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            let row_estimate = row_estimates.get(&(schema.clone(), name.clone())).copied();
            schemas.entry(schema.clone()).or_default().push(TableInfo {
                schema,
                name,
                kind,
                columns,
                foreign_keys,
                indexes,
                triggers,
                check_constraints,
                row_estimate,
                comment,
            });
        }

        for schema_name in routines_by_schema
            .keys()
            .chain(seqs_by_schema.keys())
            .cloned()
            .collect::<Vec<_>>()
        {
            schemas.entry(schema_name).or_default();
        }

        Ok(schemas
            .into_iter()
            .map(|(name, tables)| SchemaInfo {
                routines: routines_by_schema.remove(&name).unwrap_or_default().into(),
                sequences: seqs_by_schema.remove(&name).unwrap_or_default().into(),
                name,
                tables: tables.into(),
            })
            .collect())
    }

    async fn set_active_schema(&self, schema: &str) -> Result<(), DbError> {
        let trimmed = schema.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let client = self.active_client();
        let sql = format!("SET search_path TO {}", quote_ident(trimmed));
        client.batch_execute(&sql).await.map_err(map_pg_err)?;
        if let Ok(mut guard) = self.active_schema.write() {
            *guard = Some(trimmed.to_string());
        }
        Ok(())
    }

    async fn open_session(&self) -> Result<Option<Arc<dyn DatabaseDriver>>, DbError> {
        let current_db = self
            .current_database()
            .unwrap_or_else(|| "postgres".to_string());
        let live_subscribers = Arc::new(Mutex::new(Vec::new()));
        let next = open_pg_client(
            &self.conn_params,
            &current_db,
            Arc::clone(&live_subscribers),
        )
        .await?;
        let active_schema = self.active_schema.read().ok().and_then(|g| g.clone());
        if let Some(ref schema) = active_schema {
            let sql = format!("SET search_path TO {}", quote_ident(schema));
            let _ = next.client.batch_execute(&sql).await;
        }
        let session = Self {
            label: self.label.clone(),
            read_only: self.read_only,
            conn_params: self.conn_params.clone(),
            state: Arc::new(RwLock::new(next)),
            active_schema: Arc::new(RwLock::new(active_schema)),
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            rt_handle: self.rt_handle.clone(),
            live_subscribers,
            _ssh_tunnel: self._ssh_tunnel.clone(),
        };
        Ok(Some(Arc::new(session)))
    }

    async fn load_object_ddl(
        &self,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        let client = self.active_client();
        let upper = kind.to_ascii_uppercase();
        let ddl: Option<String> = match upper.as_str() {
            "VIEW" => client
                .query_opt(
                    "SELECT pg_get_viewdef(c.oid, true)
                     FROM pg_class c
                     JOIN pg_namespace n ON n.oid = c.relnamespace
                     WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind = 'v'",
                    &[&schema, &name],
                )
                .await
                .ok()
                .flatten()
                .map(|r| {
                    let body: String = r.get(0);
                    let trimmed = body.trim_end().trim_end_matches(';');
                    format!(
                        "CREATE OR REPLACE VIEW {}.{} AS\n{trimmed};",
                        quote_ident(schema),
                        quote_ident(name)
                    )
                }),
            "MATERIALIZED VIEW" | "MATERIALIZED_VIEW" => client
                .query_opt(
                    "SELECT pg_get_viewdef(c.oid, true)
                     FROM pg_class c
                     JOIN pg_namespace n ON n.oid = c.relnamespace
                     WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind = 'm'",
                    &[&schema, &name],
                )
                .await
                .ok()
                .flatten()
                .map(|r| {
                    let body: String = r.get(0);
                    let trimmed = body.trim_end().trim_end_matches(';');
                    format!(
                        "CREATE MATERIALIZED VIEW {}.{} AS\n{trimmed};",
                        quote_ident(schema),
                        quote_ident(name)
                    )
                }),
            "INDEX" => client
                .query_opt(
                    "SELECT indexdef FROM pg_indexes WHERE schemaname = $1 AND indexname = $2",
                    &[&schema, &name],
                )
                .await
                .ok()
                .flatten()
                .map(|r| format!("{};", r.get::<_, String>(0))),
            "TRIGGER" => client
                .query_opt(
                    "SELECT pg_get_triggerdef(t.oid, true)
                     FROM pg_trigger t
                     JOIN pg_class c ON c.oid = t.tgrelid
                     JOIN pg_namespace n ON n.oid = c.relnamespace
                     WHERE n.nspname = $1 AND t.tgname = $2
                     LIMIT 1",
                    &[&schema, &name],
                )
                .await
                .ok()
                .flatten()
                .map(|r| format!("{};", r.get::<_, String>(0))),
            "FUNCTION" | "PROCEDURE" | "ROUTINE" => client
                .query_opt(
                    "SELECT string_agg(pg_get_functiondef(p.oid), E'\n\n')
                     FROM pg_proc p
                     JOIN pg_namespace n ON n.oid = p.pronamespace
                     WHERE n.nspname = $1 AND p.proname = $2",
                    &[&schema, &name],
                )
                .await
                .ok()
                .flatten()
                .and_then(|r| r.get::<_, Option<String>>(0)),
            "SEQUENCE" => client
                .query_opt(
                    "SELECT data_type, start_value, increment, minimum_value, maximum_value
                     FROM information_schema.sequences
                     WHERE sequence_schema = $1 AND sequence_name = $2",
                    &[&schema, &name],
                )
                .await
                .ok()
                .flatten()
                .map(|r| {
                    let dt: String = r.get(0);
                    let start: String = r.get(1);
                    let inc: String = r.get(2);
                    let min_v: String = r.get(3);
                    let max_v: String = r.get(4);
                    format!(
                        "CREATE SEQUENCE {}.{} AS {dt}\n    START WITH {start}\n    INCREMENT BY {inc}\n    MINVALUE {min_v}\n    MAXVALUE {max_v};",
                        quote_ident(schema),
                        quote_ident(name)
                    )
                }),
            _ => None,
        };
        Ok(ddl.unwrap_or_else(|| format!("-- DDL unavailable for {upper} {schema}.{name}")))
    }

    async fn load_sessions(&self) -> Result<Vec<SessionInfo>, DbError> {
        let client = self.active_client();
        let rows = client
            .query(
                "SELECT pid::text,
                        COALESCE(usename, ''),
                        COALESCE(datname, ''),
                        COALESCE(state, 'unknown'),
                        COALESCE(EXTRACT(EPOCH FROM (clock_timestamp() - query_start))::bigint::text || 's', '0s'),
                        COALESCE(LEFT(query, 240), '')
                 FROM pg_stat_activity
                 WHERE pid <> pg_backend_pid()
                 ORDER BY query_start DESC NULLS LAST
                 LIMIT 100",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| SessionInfo {
                pid: r.get(0),
                user: r.get(1),
                database: r.get(2),
                state: r.get(3),
                duration: r.get(4),
                query: r.get(5),
            })
            .collect())
    }

    async fn kill_session(&self, pid: &str) -> Result<(), DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(format!(
                "pg_terminate_backend({pid})"
            )));
        }
        let pid_num: i32 = pid
            .trim()
            .parse()
            .map_err(|_| DbError::InvalidConfig(format!("Invalid PostgreSQL PID: {pid}")))?;
        let client = self.active_client();
        client
            .query_one("SELECT pg_terminate_backend($1)", &[&pid_num])
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }

    async fn load_locks(&self) -> Result<Vec<opengrip_core::LockInfo>, DbError> {
        let client = self.active_client();
        let rows = client
            .query(
                "SELECT l.pid::text, \
                        array_to_string(pg_blocking_pids(l.pid), ', '), \
                        COALESCE(l.relation::regclass::text, l.locktype), \
                        l.mode, \
                        l.granted, \
                        COALESCE(a.query, '') \
                 FROM pg_locks l \
                 LEFT JOIN pg_stat_activity a ON a.pid = l.pid \
                 WHERE l.pid <> pg_backend_pid() \
                 ORDER BY l.granted ASC, l.pid ASC \
                 LIMIT 200",
                &[],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let blocking: String = r.get(1);
                opengrip_core::LockInfo {
                    pid: r.get(0),
                    blocked_by_pid: if blocking.trim().is_empty() {
                        None
                    } else {
                        Some(blocking)
                    },
                    relation: r.get(2),
                    mode: r.get(3),
                    granted: r.get(4),
                    query: r.get(5),
                }
            })
            .collect())
    }

    async fn load_roles(&self) -> Result<Vec<opengrip_core::RoleInfo>, DbError> {
        let client = self.active_client();
        let rows = client
            .query(
                "SELECT r.rolname, r.rolsuper, r.rolcanlogin, \
                        COALESCE(ARRAY(SELECT b.rolname FROM pg_auth_members m JOIN pg_roles b ON m.roleid = b.oid WHERE m.member = r.oid), ARRAY[]::text[]) \
                 FROM pg_roles r \
                 WHERE r.rolname NOT LIKE 'pg_%' \
                 ORDER BY r.rolname",
                &[],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(rows
            .into_iter()
            .map(|r| opengrip_core::RoleInfo {
                name: r.get(0),
                is_superuser: r.get(1),
                can_login: r.get(2),
                member_of: r.get(3),
            })
            .collect())
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(QueryResult::empty(0));
        }

        if self.read_only {
            let analysis = analyze_sql(trimmed, EngineKind::Postgres);
            if analysis.is_write {
                return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
            }
        }

        let start = Instant::now();
        let client = self.active_client();
        let _ = self.drain_notices();

        let stmt = client.prepare(trimmed).await.map_err(map_pg_err)?;

        if stmt.columns().is_empty() {
            let affected = client.execute(&stmt, &[]).await.map_err(map_pg_err)?;
            tokio::task::yield_now().await;
            let messages = self.drain_notices();
            return Ok(
                QueryResult::command_ok(affected, start.elapsed().as_millis() as u64)
                    .with_messages(messages),
            );
        }

        let columns: Vec<ColumnMeta> = stmt
            .columns()
            .iter()
            .map(|col| ColumnMeta {
                name: col.name().to_string(),
                type_name: col.type_().name().to_string(),
                nullable: None,
            })
            .collect();

        // Stream so memory is bounded by `max_rows`, not by the size of the result. Rows past
        // the limit are still read: an error can arrive after them.
        let stream = client
            .query_raw(&stmt, std::iter::empty::<i32>())
            .await
            .map_err(map_pg_err)?;
        let mut stream = pin!(stream);
        let mut rows: Vec<Vec<CellValue>> = Vec::new();
        let mut truncated = false;
        while let Some(row) = stream.try_next().await.map_err(map_pg_err)? {
            if rows.len() < max_rows {
                rows.push(
                    (0..columns.len())
                        .map(|idx| decode_pg_cell(&row, idx))
                        .collect(),
                );
            } else {
                truncated = true;
            }
        }
        tokio::task::yield_now().await;
        let messages = self.drain_notices();

        Ok(QueryResult {
            columns,
            rows,
            rows_affected: None,
            elapsed_ms: start.elapsed().as_millis() as u64,
            truncated,
            messages,
        })
    }

    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let qualified = if schema.is_empty() {
            quote_pg_ident(table)
        } else {
            format!("{}.{}", quote_pg_ident(schema), quote_pg_ident(table))
        };
        let sql = format!("SELECT * FROM {qualified} LIMIT {limit};");
        self.execute_query(&sql, limit).await
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    async fn begin_transaction(&self) -> Result<(), DbError> {
        if self.in_manual_tx.load(Ordering::SeqCst) {
            return Ok(());
        }
        let client = self.active_client();
        client.batch_execute("BEGIN").await.map_err(map_pg_err)?;
        self.in_manual_tx.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn commit_transaction(&self) -> Result<(), DbError> {
        let client = self.active_client();
        let res = client.batch_execute("COMMIT").await.map_err(map_pg_err);
        self.in_manual_tx.store(false, Ordering::SeqCst);
        res
    }

    async fn rollback_transaction(&self) -> Result<(), DbError> {
        let client = self.active_client();
        let res = client.batch_execute("ROLLBACK").await.map_err(map_pg_err);
        self.in_manual_tx.store(false, Ordering::SeqCst);
        res
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if statements.is_empty() {
            return Ok(0);
        }
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(statements[0].clone()));
        }

        let client = self.active_client();
        let already_in_tx = self.in_manual_tx.load(Ordering::SeqCst);
        if already_in_tx {
            client
                .batch_execute("SAVEPOINT opengrip_apply")
                .await
                .map_err(map_pg_err)?;

            let mut total_affected = 0u64;
            for sql in statements {
                match client.execute(sql.as_str(), &[]).await {
                    Ok(n) => total_affected += n,
                    Err(err) => {
                        let _ = client
                            .batch_execute(
                                "ROLLBACK TO SAVEPOINT opengrip_apply; RELEASE SAVEPOINT opengrip_apply;",
                            )
                            .await;
                        return Err(map_pg_err(err));
                    }
                }
            }

            client
                .batch_execute("RELEASE SAVEPOINT opengrip_apply")
                .await
                .map_err(map_pg_err)?;
            return Ok(total_affected);
        }

        client.batch_execute("BEGIN").await.map_err(map_pg_err)?;

        let mut total_affected = 0u64;
        for sql in statements {
            match client.execute(sql.as_str(), &[]).await {
                Ok(n) => total_affected += n,
                Err(err) => {
                    let _ = client.batch_execute("ROLLBACK").await;
                    return Err(map_pg_err(err));
                }
            }
        }

        client.batch_execute("COMMIT").await.map_err(map_pg_err)?;
        Ok(total_affected)
    }
}

fn quote_pg_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

fn format_pg_error(err: &tokio_postgres::Error) -> String {
    if let Some(db) = err.as_db_error() {
        let mut msg = format!("[{}] {}: {}", db.code().code(), db.severity(), db.message());
        if let Some(detail) = db.detail().filter(|s| !s.is_empty()) {
            msg.push_str(&format!("\nDetail: {detail}"));
        }
        if let Some(hint) = db.hint().filter(|s| !s.is_empty()) {
            msg.push_str(&format!("\nHint: {hint}"));
        }
        if let Some(constraint) = db.constraint().filter(|s| !s.is_empty()) {
            msg.push_str(&format!("\nConstraint: {constraint}"));
        }
        if let Some(col) = db.column().filter(|s| !s.is_empty()) {
            msg.push_str(&format!("\nColumn: {col}"));
        }
        if let Some(where_) = db.where_().filter(|s| !s.is_empty()) {
            msg.push_str(&format!("\nWhere: {where_}"));
        }
        if let Some(pos) = db.position() {
            match pos {
                tokio_postgres::error::ErrorPosition::Original(p) => {
                    msg.push_str(&format!(" (at character {p})"));
                }
                tokio_postgres::error::ErrorPosition::Internal { position, query } => {
                    msg.push_str(&format!(" (internal pos {position} in `{query}`)"));
                }
            }
        }
        return msg;
    }

    let mut parts = vec![err.to_string()];
    let mut cur: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(err);
    while let Some(src) = cur {
        let s = src.to_string();
        if !s.is_empty() && !parts.iter().any(|p| p == &s) {
            parts.push(s);
        }
        cur = src.source();
    }
    parts.join(": ")
}

/// Optional catalog lookups (keys, comments, indexes, ...) must not fail the whole schema load,
/// but a failure is logged instead of silently looking like "nothing found".
trait OrWarn {
    fn or_warn(self, what: &str) -> Vec<tokio_postgres::Row>;
}

impl OrWarn for Result<Vec<tokio_postgres::Row>, tokio_postgres::Error> {
    fn or_warn(self, what: &str) -> Vec<tokio_postgres::Row> {
        self.unwrap_or_else(|err| {
            tracing::warn!("Postgres schema load: {what} query failed: {err}");
            Vec::new()
        })
    }
}

fn map_pg_err(err: tokio_postgres::Error) -> DbError {
    if let Some(code) = err.code()
        && code.code() == "57014"
    {
        return DbError::Cancelled;
    }
    DbError::QueryFailed(format_pg_error(&err))
}

/// Fallback binary/text decoder so arbitrary Postgres types never crash the grid.
struct RawPgBytes(Vec<u8>);

impl<'a> FromSql<'a> for RawPgBytes {
    fn from_sql(
        _ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Self(raw.to_vec()))
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }
}

fn decode_pg_cell(row: &Row, idx: usize) -> CellValue {
    let ty = row.columns()[idx].type_();

    match *ty {
        Type::BOOL => match row.try_get::<_, Option<bool>>(idx) {
            Ok(Some(v)) => CellValue::Bool(v),
            _ => CellValue::Null,
        },
        Type::INT2 => match row.try_get::<_, Option<i16>>(idx) {
            Ok(Some(v)) => CellValue::Int(i64::from(v)),
            _ => CellValue::Null,
        },
        Type::INT4 => match row.try_get::<_, Option<i32>>(idx) {
            Ok(Some(v)) => CellValue::Int(i64::from(v)),
            _ => CellValue::Null,
        },
        Type::INT8 => match row.try_get::<_, Option<i64>>(idx) {
            Ok(Some(v)) => CellValue::Int(v),
            _ => CellValue::Null,
        },
        Type::OID => match row.try_get::<_, Option<u32>>(idx) {
            Ok(Some(v)) => CellValue::Int(i64::from(v)),
            _ => CellValue::Null,
        },
        Type::FLOAT4 => match row.try_get::<_, Option<f32>>(idx) {
            Ok(Some(v)) => CellValue::Float(f64::from(v)),
            _ => CellValue::Null,
        },
        Type::FLOAT8 => match row.try_get::<_, Option<f64>>(idx) {
            Ok(Some(v)) => CellValue::Float(v),
            _ => CellValue::Null,
        },
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN => {
            match row.try_get::<_, Option<String>>(idx) {
                Ok(Some(v)) => CellValue::Text(Arc::from(v)),
                _ => CellValue::Null,
            }
        }
        Type::JSON | Type::JSONB => match row.try_get::<_, Option<serde_json::Value>>(idx) {
            Ok(Some(v)) => CellValue::Json(Arc::from(v.to_string())),
            _ => CellValue::Null,
        },
        Type::UUID => match row.try_get::<_, Option<Uuid>>(idx) {
            Ok(Some(v)) => CellValue::Uuid(Arc::from(v.to_string())),
            _ => CellValue::Null,
        },
        Type::TIMESTAMPTZ => match row.try_get::<_, Option<DateTime<Utc>>>(idx) {
            Ok(Some(v)) => CellValue::Timestamp(Arc::from(v.to_rfc3339())),
            _ => CellValue::Null,
        },
        Type::TIMESTAMP => match row.try_get::<_, Option<NaiveDateTime>>(idx) {
            Ok(Some(v)) => CellValue::Timestamp(Arc::from(v.to_string())),
            _ => CellValue::Null,
        },
        Type::DATE => match row.try_get::<_, Option<NaiveDate>>(idx) {
            Ok(Some(v)) => CellValue::Timestamp(Arc::from(v.to_string())),
            _ => CellValue::Null,
        },
        Type::TIME => match row.try_get::<_, Option<NaiveTime>>(idx) {
            Ok(Some(v)) => CellValue::Timestamp(Arc::from(v.to_string())),
            _ => CellValue::Null,
        },
        Type::BYTEA => match row.try_get::<_, Option<Vec<u8>>>(idx) {
            Ok(Some(v)) => CellValue::Bytes(Arc::from(v)),
            _ => CellValue::Null,
        },
        _ => match row.try_get::<_, Option<RawPgBytes>>(idx) {
            Ok(Some(RawPgBytes(bytes))) => match String::from_utf8(bytes) {
                Ok(s) => CellValue::Text(Arc::from(s)),
                Err(err) => CellValue::Bytes(Arc::from(err.into_bytes())),
            },
            _ => CellValue::Null,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatches_live_pg_messages_and_prunes_closed_subscribers() {
        let notices = Arc::new(Mutex::new(Vec::new()));
        let subs: LiveMessageSubscribers = Arc::new(Mutex::new(Vec::new()));

        let (tx_live, rx_live) = std::sync::mpsc::channel();
        let (tx_dead, rx_dead) = std::sync::mpsc::channel();
        drop(rx_dead);

        {
            let mut guard = subs.lock().unwrap();
            guard.push(tx_live);
            guard.push(tx_dead);
        }

        dispatch_pg_message("[NOTICE] Iteration 1".to_string(), &notices, &subs);
        dispatch_pg_message("[NOTICE] Iteration 2".to_string(), &notices, &subs);

        assert_eq!(rx_live.try_recv().unwrap(), "[NOTICE] Iteration 1");
        assert_eq!(rx_live.try_recv().unwrap(), "[NOTICE] Iteration 2");
        assert_eq!(notices.lock().unwrap().len(), 2);
        // Closed subscriber was pruned automatically
        assert_eq!(subs.lock().unwrap().len(), 1);
    }

    /// Needs a running Postgres: `OPENGRIP_TEST_PG=postgres://user:pass@127.0.0.1:5432/postgres cargo test -p opengrip-drivers -- --ignored postgres`
    /// Creates and drops the schema `og_schema_test`.
    #[tokio::test]
    #[ignore]
    async fn postgres_catalog_schema_load_reports_kinds_columns_triggers_and_sequences() {
        let url = std::env::var("OPENGRIP_TEST_PG").expect("OPENGRIP_TEST_PG not set");
        let cfg = ConnectionConfig::from_postgres_uri("test", &url).unwrap();
        let drv = PostgresDriver::connect(&cfg).await.unwrap();
        let setup: Vec<String> = [
            "DROP SCHEMA IF EXISTS og_schema_test CASCADE",
            "CREATE SCHEMA og_schema_test",
            "CREATE TABLE og_schema_test.t (id serial PRIMARY KEY, name varchar(20) NOT NULL DEFAULT 'x', n numeric(10,2))",
            "CREATE VIEW og_schema_test.v AS SELECT id FROM og_schema_test.t",
            "CREATE MATERIALIZED VIEW og_schema_test.m AS SELECT id FROM og_schema_test.t",
            "CREATE SEQUENCE og_schema_test.s",
            "CREATE FUNCTION og_schema_test.trg() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$",
            "CREATE TRIGGER tg BEFORE INSERT OR UPDATE ON og_schema_test.t FOR EACH ROW EXECUTE FUNCTION og_schema_test.trg()",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        drv.execute_transaction(&setup).await.unwrap();
        let schemas = drv.load_schema().await.unwrap();
        let _ = drv
            .execute_query("DROP SCHEMA og_schema_test CASCADE", 10)
            .await;
        let schema = schemas
            .iter()
            .find(|s| s.name == "og_schema_test")
            .expect("schema missing");

        let kind_of = |n: &str| schema.tables.iter().find(|t| t.name == n).map(|t| t.kind);
        assert!(matches!(kind_of("t"), Some(TableKind::Table)));
        assert!(matches!(kind_of("v"), Some(TableKind::View)));
        assert!(matches!(kind_of("m"), Some(TableKind::MaterializedView)));

        let t = schema.tables.iter().find(|t| t.name == "t").unwrap();
        let cols: Vec<_> = t.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(cols, ["id", "name", "n"]);
        assert!(t.columns[0].is_primary_key);
        assert!(!t.columns[1].nullable);
        assert_eq!(t.columns[1].data_type, "character varying(20)");
        assert_eq!(
            t.columns[1].default_value.as_deref(),
            Some("'x'::character varying")
        );
        assert!(t.columns[2].nullable);
        let mut events: Vec<_> = t.triggers.iter().map(|g| g.event.as_str()).collect();
        events.sort();
        assert_eq!(events, ["INSERT", "UPDATE"]);
        assert!(t.triggers.iter().all(|g| g.timing == "BEFORE"));
        let seqs: Vec<_> = schema.sequences.iter().map(|s| s.name.as_str()).collect();
        assert!(seqs.contains(&"s"), "sequences: {seqs:?}");
        assert!(
            seqs.contains(&"t_id_seq"),
            "serial sequence missing: {seqs:?}"
        );
    }

    #[test]
    fn postgres_offline_helpers_quote_raw_bytes_and_rustls() {
        assert_eq!(quote_pg_ident("orders"), "\"orders\"");
        assert_eq!(quote_pg_ident("a\"b"), "\"a\"\"b\"");

        assert!(<RawPgBytes as FromSql>::accepts(&Type::INT4));
        assert!(<RawPgBytes as FromSql>::accepts(&Type::JSONB));
        let raw = <RawPgBytes as FromSql>::from_sql(&Type::BYTEA, b"abc").unwrap();
        assert_eq!(raw.0, b"abc");

        // Throwaway self-signed EC test CA PEM (private key discarded; valid 2026..2126)
        const TEST_CA_PEM: &[u8] = b"\
-----BEGIN CERTIFICATE-----\n\
MIIBjDCCATOgAwIBAgIUVTu8zA+FfAOQX32CPaqQmgMEPqIwCgYIKoZIzj0EAwIw\n\
GzEZMBcGA1UEAwwQT3BlbkdyaXAgVGVzdCBDQTAgFw0yNjEyMTcwOTU0NDJaGA8y\n\
MTI2MTEyMzA5NTQ0MlowGzEZMBcGA1UEAwwQT3BlbkdyaXAgVGVzdCBDQTBZMBMG\n\
ByqGSM49AgEGCCqGSM49AwEHA0IABBbXRfdUwDAc1KNc192XSL2KNk/6tp1AAn5x\n\
0hjPSd00KyqE/XADCwRxuisgS/j89qMHudfYzZilCBlWVwKvPaujUzBRMB0GA1Ud\n\
DgQWBBSzwFRjDW/7c/cLTBJ3CY+jGyHbZTAfBgNVHSMEGDAWgBSzwFRjDW/7c/cL\n\
TBJ3CY+jGyHbZTAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0cAMEQCIFS8\n\
VALFe5CbbJnCp40OZZpdcQFntO3es0/vhdhjCWMYAiBDlRmUEayS7723lmsUpmmL\n\
j843X0qCuJotOam8betpwQ==\n\
-----END CERTIFICATE-----\n";

        for mode in [SslMode::Disable, SslMode::Prefer, SslMode::Require] {
            assert!(build_rustls_connector(mode, None, None).is_ok());
        }

        // Valid custom CA bundle works for VerifyCa and VerifyFull on every environment
        let ca_file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(ca_file.path(), TEST_CA_PEM).unwrap();
        assert!(build_rustls_connector(SslMode::VerifyCa, Some(ca_file.path()), None).is_ok());
        assert!(build_rustls_connector(SslMode::VerifyFull, Some(ca_file.path()), None).is_ok());

        // SSH tunnel SNI override keeps the real remote hostname
        let mut tunneled = build_rustls_connector(
            SslMode::VerifyFull,
            Some(ca_file.path()),
            Some("mydb.abc.us-east-1.rds.amazonaws.com".to_string()),
        )
        .unwrap();
        assert!(
            tokio_postgres::tls::MakeTlsConnect::<tokio::net::TcpStream>::make_tls_connect(
                &mut tunneled,
                "127.0.0.1",
            )
            .is_ok()
        );

        // Verify verifier semantics directly:
        // - NoCertVerification accepts private/unknown CA certs (like AWS RDS under sslmode=require)
        // - VerifyCaServerCertVerifier validates against the CA store and ignores hostname mismatch
        let cert_der = CertificateDer::pem_slice_iter(TEST_CA_PEM)
            .next()
            .unwrap()
            .unwrap();
        let server_name = ServerName::try_from("mydb.us-east-1.rds.amazonaws.com").unwrap();
        let test_time = UnixTime::since_unix_epoch(std::time::Duration::from_secs(1_800_000_000));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());

        let no_verify = NoCertVerification {
            provider: Arc::clone(&provider),
        };
        assert!(!no_verify.supported_verify_schemes().is_empty());
        assert!(
            no_verify
                .verify_server_cert(&cert_der, &[], &server_name, &[], test_time)
                .is_ok()
        );

        let roots = load_root_cert_store(Some(ca_file.path())).unwrap();
        let webpki = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .unwrap();
        let verify_ca = VerifyCaServerCertVerifier { inner: webpki };
        assert!(!verify_ca.supported_verify_schemes().is_empty());
        // The test cert is a CA cert without serverAuth/SAN for rds.amazonaws.com, so webpki rejects
        // it cleanly (and VerifyCa propagates non-hostname errors like InvalidCert/UnknownIssuer).
        assert!(
            verify_ca
                .verify_server_cert(&cert_der, &[], &server_name, &[], test_time)
                .is_err()
        );

        // Missing or invalid CA certificate paths fail cleanly
        let missing = Path::new("/nonexistent/path/to/rds-ca.pem");
        assert!(build_rustls_connector(SslMode::VerifyCa, Some(missing), None).is_err());
        assert!(build_rustls_connector(SslMode::VerifyFull, Some(missing), None).is_err());
        // Require does not load CA file even if a path was left configured
        assert!(build_rustls_connector(SslMode::Require, Some(missing), None).is_ok());

        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"not a pem cert").unwrap();
        assert!(build_rustls_connector(SslMode::VerifyFull, Some(tmp.path()), None).is_err());

        // Tilde expansion helper
        let expanded = expand_tilde_path(Path::new("~/rds-ca.pem"));
        assert!(expanded.ends_with("rds-ca.pem"));
        assert_eq!(
            expand_tilde_path(Path::new("/abs/rds-ca.pem")),
            PathBuf::from("/abs/rds-ca.pem")
        );

        let ok_rows: Result<Vec<tokio_postgres::Row>, tokio_postgres::Error> = Ok(Vec::new());
        assert!(ok_rows.or_warn("test").is_empty());
    }

    #[tokio::test]
    async fn postgres_connect_wrong_target_and_or_warn_err() {
        let wrong = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            PostgresDriver::connect(&wrong).await,
            Err(DbError::InvalidConfig(_))
        ));

        // Produce a real tokio_postgres::Error offline (empty host config fails immediately)
        let pg_err = tokio_postgres::Config::new()
            .connect(NoTls)
            .await
            .err()
            .expect("empty host config must error");
        assert!(!format_pg_error(&pg_err).is_empty());
        assert!(matches!(map_pg_err(pg_err), DbError::QueryFailed(_)));

        let pg_err2 = tokio_postgres::Config::new()
            .connect(NoTls)
            .await
            .err()
            .unwrap();
        let err_rows: Result<Vec<tokio_postgres::Row>, tokio_postgres::Error> = Err(pg_err2);
        assert!(err_rows.or_warn("indexes").is_empty());

        // Classify SQLSTATE auth errors vs TLS/plain connection errors
        assert!(matches!(
            classify_pg_sqlstate_connect_error(
                Some(&tokio_postgres::error::SqlState::INVALID_PASSWORD),
                "password authentication failed for user \"alice\"".into(),
                true,
            ),
            DbError::AuthenticationFailed(_)
        ));
        assert!(matches!(
            classify_pg_sqlstate_connect_error(
                Some(&tokio_postgres::error::SqlState::INVALID_AUTHORIZATION_SPECIFICATION),
                "role \"alice\" is not permitted to log in".into(),
                false,
            ),
            DbError::AuthenticationFailed(_)
        ));
        assert!(matches!(
            classify_pg_sqlstate_connect_error(None, "connection refused".into(), true),
            DbError::ConnectionFailed(ref m) if m.starts_with("TLS connection failed:")
        ));
        assert_eq!(
            build_pg_alter_user_password_sql("s'ecret"),
            "ALTER USER CURRENT_USER WITH PASSWORD 's''ecret'"
        );
    }

    #[tokio::test]
    async fn postgres_connect_times_out_on_silent_non_postgres_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });

        let timeout = Duration::from_millis(150);
        for ssl_mode in [SslMode::Disable, SslMode::Prefer] {
            let params = PgConnectParams {
                connect_host: "127.0.0.1".to_string(),
                connect_port: port,
                tls_server_name: None,
                user: "jocon".to_string(),
                password: String::new(),
                ssl_mode,
                ssl_root_cert: None,
                read_only: false,
            };
            let started = Instant::now();
            let err = open_pg_client_with_timeout(
                &params,
                "postgres",
                Arc::new(Mutex::new(Vec::new())),
                timeout,
            )
            .await
            .err()
            .expect("silent server must time out");
            let elapsed = started.elapsed();
            assert!(
                matches!(err, DbError::ConnectionFailed(ref m) if m.contains("timed out")),
                "ssl_mode={ssl_mode:?} unexpected error: {err:?}"
            );
            assert!(
                elapsed < Duration::from_secs(1),
                "ssl_mode={ssl_mode:?} took too long ({elapsed:?}), Prefer may have double-waited"
            );
        }

        server.abort();
    }

    #[tokio::test]
    async fn captured_tokio_handle_spawns_from_plain_non_tokio_thread() {
        let rt_handle = tokio::runtime::Handle::current();
        let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let cancel = CancelHandle::new(move || {
            let tx = Arc::clone(&tx);
            rt_handle.spawn(async move {
                if let Some(sender) = tx.lock().ok().and_then(|mut g| g.take()) {
                    let _ = sender.send(true);
                }
            });
        });
        std::thread::spawn(move || {
            assert!(tokio::runtime::Handle::try_current().is_err());
            cancel.cancel();
        })
        .join()
        .unwrap();
        let fired = tokio::time::timeout(Duration::from_secs(2), rx)
            .await
            .expect("captured runtime must execute cancel future")
            .unwrap();
        assert!(fired);
    }
}

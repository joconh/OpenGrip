//! Pure-Rust RESP2/RESP3 Redis driver over `tokio::net::TcpStream`.

use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use opengrip_core::{
    CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError,
    EngineKind, QueryResult, SchemaInfo, TableInfo, TableKind,
};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use rustls::{ClientConfig, RootCertStore};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

/// Environment variable naming a PEM bundle of extra CA certificates to trust for TLS
/// connections (private or corporate CAs), in addition to the system roots.
const EXTRA_CA_ENV: &str = "OPENGRIP_TLS_CA_FILE";

trait RedisIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> RedisIo for T {}

fn build_tls_connector() -> Result<TlsConnector, DbError> {
    let mut roots = RootCertStore::empty();
    for cert in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(cert);
    }
    if let Ok(path) = std::env::var(EXTRA_CA_ENV) {
        let certs = CertificateDer::pem_file_iter(&path).map_err(|e| {
            DbError::InvalidConfig(format!("Cannot read {EXTRA_CA_ENV} ({path}): {e}"))
        })?;
        for cert in certs.flatten() {
            let _ = roots.add(cert);
        }
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| DbError::ConnectionFailed(format!("TLS protocol init failed: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Keys per pipelined batch when loading the explorer tree.
const PIPELINE_CHUNK: usize = 500;
/// Maximum number of keys the explorer loads for one database.
const SCHEMA_KEY_LIMIT: usize = 10_000;

#[derive(Debug, Clone)]
pub enum RespValue {
    SimpleString(String),
    Error(String),
    Integer(i64),
    BulkString(Option<String>),
    Array(Vec<RespValue>),
}

impl RespValue {
    fn as_display(&self) -> String {
        match self {
            Self::SimpleString(s) | Self::Error(s) => s.clone(),
            Self::Integer(n) => n.to_string(),
            Self::BulkString(Some(s)) => s.clone(),
            Self::BulkString(None) => "(nil)".to_string(),
            Self::Array(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(|v| v.as_display())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

fn encode_resp_command(args: &[String]) -> Vec<u8> {
    let mut buf = format!("*{}\r\n", args.len()).into_bytes();
    for arg in args {
        buf.extend_from_slice(format!("${}\r\n", arg.len()).as_bytes());
        buf.extend_from_slice(arg.as_bytes());
        buf.extend_from_slice(b"\r\n");
    }
    buf
}

fn parse_command_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    for ch in input.trim().chars() {
        match in_quote {
            Some(q) if ch == q => in_quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => in_quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

async fn read_resp_value<R: AsyncBufReadExt + Unpin>(reader: &mut R) -> Result<RespValue, DbError> {
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .await
        .map_err(|e| DbError::ConnectionFailed(format!("Redis read failed: {e}")))?;
    if n == 0 {
        return Err(DbError::ConnectionFailed(
            "Redis server closed connection".into(),
        ));
    }
    let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
    let (prefix, rest) = trimmed.split_at(1.min(trimmed.len()));
    match prefix {
        "+" => Ok(RespValue::SimpleString(rest.to_string())),
        "-" => Ok(RespValue::Error(rest.to_string())),
        ":" => Ok(RespValue::Integer(rest.parse::<i64>().unwrap_or(0))),
        "$" => {
            let len: i64 = rest.parse().unwrap_or(-1);
            if len < 0 {
                return Ok(RespValue::BulkString(None));
            }
            let mut buf = vec![0u8; len as usize + 2];
            reader
                .read_exact(&mut buf)
                .await
                .map_err(|e| DbError::ConnectionFailed(format!("Redis bulk read failed: {e}")))?;
            let text = String::from_utf8_lossy(&buf[..len as usize]).to_string();
            Ok(RespValue::BulkString(Some(text)))
        }
        "*" => {
            let count: i64 = rest.parse().unwrap_or(0);
            if count <= 0 {
                return Ok(RespValue::Array(Vec::new()));
            }
            let mut items = Vec::with_capacity(count as usize);
            for _ in 0..count {
                items.push(Box::pin(read_resp_value(reader)).await?);
            }
            Ok(RespValue::Array(items))
        }
        _ => Ok(RespValue::SimpleString(trimmed.to_string())),
    }
}

/// Commands allowed on a read-only connection. Anything not listed is refused.
fn is_read_command(args: &[String]) -> bool {
    let upper = |ix: usize| args.get(ix).map(|a| a.to_ascii_uppercase());
    let command = upper(0).unwrap_or_default();
    let subcommand = upper(1).unwrap_or_default();
    let subcommands: &[&str] = match command.as_str() {
        "ACL" => &["WHOAMI", "LIST", "USERS", "CAT", "GETUSER"],
        "CLIENT" => &["LIST", "INFO", "GETNAME", "ID"],
        "CLUSTER" => &["INFO", "NODES", "SLOTS", "SHARDS", "KEYSLOT"],
        "CONFIG" => &["GET"],
        "FUNCTION" => &["LIST", "STATS"],
        "LATENCY" => &["LATEST", "HISTORY", "DOCTOR"],
        "MEMORY" => &["USAGE", "STATS", "DOCTOR"],
        "MODULE" => &["LIST"],
        "OBJECT" => &["ENCODING", "FREQ", "IDLETIME", "REFCOUNT"],
        "PUBSUB" => &["CHANNELS", "NUMSUB", "NUMPAT"],
        "SLOWLOG" => &["GET", "LEN"],
        "XINFO" => &["STREAM", "GROUPS", "CONSUMERS"],
        _ => {
            return matches!(
                command.as_str(),
                "BITCOUNT"
                    | "BITFIELD_RO"
                    | "BITPOS"
                    | "COMMAND"
                    | "DBSIZE"
                    | "DUMP"
                    | "ECHO"
                    | "EVALSHA_RO"
                    | "EVAL_RO"
                    | "EXISTS"
                    | "EXPIRETIME"
                    | "FCALL_RO"
                    | "GEODIST"
                    | "GEOHASH"
                    | "GEOPOS"
                    | "GEORADIUS_RO"
                    | "GEOSEARCH"
                    | "GET"
                    | "GETBIT"
                    | "GETRANGE"
                    | "HEXISTS"
                    | "HGET"
                    | "HGETALL"
                    | "HKEYS"
                    | "HLEN"
                    | "HMGET"
                    | "HRANDFIELD"
                    | "HSCAN"
                    | "HSTRLEN"
                    | "HVALS"
                    | "INFO"
                    | "JSON.GET"
                    | "JSON.MGET"
                    | "JSON.TYPE"
                    | "KEYS"
                    | "LASTSAVE"
                    | "LCS"
                    | "LINDEX"
                    | "LLEN"
                    | "LPOS"
                    | "LRANGE"
                    | "MGET"
                    | "PEXPIRETIME"
                    | "PING"
                    | "PTTL"
                    | "RANDOMKEY"
                    | "ROLE"
                    | "SCAN"
                    | "SCARD"
                    | "SDIFF"
                    | "SINTER"
                    | "SINTERCARD"
                    | "SISMEMBER"
                    | "SMEMBERS"
                    | "SMISMEMBER"
                    | "SORT_RO"
                    | "SRANDMEMBER"
                    | "SSCAN"
                    | "STRLEN"
                    | "SUBSTR"
                    | "SUNION"
                    | "TIME"
                    | "TTL"
                    | "TYPE"
                    | "XLEN"
                    | "XPENDING"
                    | "XRANGE"
                    | "XREAD"
                    | "XREVRANGE"
                    | "ZCARD"
                    | "ZCOUNT"
                    | "ZDIFF"
                    | "ZINTER"
                    | "ZINTERCARD"
                    | "ZLEXCOUNT"
                    | "ZMSCORE"
                    | "ZRANDMEMBER"
                    | "ZRANGE"
                    | "ZRANGEBYLEX"
                    | "ZRANGEBYSCORE"
                    | "ZRANK"
                    | "ZREVRANGE"
                    | "ZREVRANGEBYLEX"
                    | "ZREVRANGEBYSCORE"
                    | "ZREVRANK"
                    | "ZSCAN"
                    | "ZSCORE"
                    | "ZUNION"
            ) || command == "SELECT" && args.len() == 2;
        }
    };
    subcommands.contains(&subcommand.as_str())
}

pub struct RedisDriver {
    label: String,
    read_only: bool,
    host: String,
    port: u16,
    db_index: AtomicU8,
    username: String,
    password: String,
    tls: bool,
    live_subscribers: LiveMessageSubscribers,
}

impl RedisDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (host, port, db_index, username, password, tls) = match &config.target {
            ConnectionTarget::Redis {
                host,
                port,
                db_index,
                username,
                password,
                tls,
            } => (
                host.clone(),
                *port,
                *db_index,
                username.clone(),
                password.clone(),
                *tls,
            ),
            _ => return Err(DbError::InvalidConfig("Expected Redis target".into())),
        };
        let drv = Self {
            label: config.name.clone(),
            read_only: config.read_only,
            host,
            port,
            db_index: AtomicU8::new(db_index),
            username,
            password,
            tls,
            live_subscribers: new_live_subscribers(),
        };
        // Verify connectivity via PING
        let resp = drv.send_command(&["PING".to_string()]).await?;
        if let RespValue::Error(e) = resp {
            return Err(DbError::ConnectionFailed(format!("Redis PING failed: {e}")));
        }
        Ok(drv)
    }

    fn active_db(&self) -> u8 {
        self.db_index.load(Ordering::SeqCst)
    }

    async fn send_command(&self, args: &[String]) -> Result<RespValue, DbError> {
        let mut replies = self.send_pipeline(&[args.to_vec()]).await?;
        replies
            .pop()
            .ok_or_else(|| DbError::QueryFailed("Redis returned no reply".into()))
    }

    /// Sends every command over a single connection (one AUTH/SELECT handshake) and reads the
    /// replies back in order.
    async fn send_pipeline(&self, commands: &[Vec<String>]) -> Result<Vec<RespValue>, DbError> {
        if commands.is_empty() {
            return Ok(Vec::new());
        }
        let addr = format!("{}:{}", self.host, self.port);
        let tcp = TcpStream::connect(&addr).await.map_err(|e| {
            DbError::ConnectionFailed(format!("Cannot connect to Redis at {addr}: {e}"))
        })?;
        let stream: Box<dyn RedisIo> = if self.tls {
            let server_name = ServerName::try_from(self.host.clone()).map_err(|e| {
                DbError::InvalidConfig(format!("Invalid TLS server name {}: {e}", self.host))
            })?;
            let tls = build_tls_connector()?
                .connect(server_name, tcp)
                .await
                .map_err(|e| {
                    DbError::ConnectionFailed(format!(
                        "Redis TLS handshake with {addr} failed: {e}"
                    ))
                })?;
            Box::new(tls)
        } else {
            Box::new(tcp)
        };
        let (read_half, mut write_half) = tokio::io::split(stream);
        let mut reader = BufReader::new(read_half);

        if !self.password.is_empty() || !self.username.is_empty() {
            // ACL login (`AUTH user pass`) when a user is set, legacy `AUTH pass` otherwise.
            let mut auth_args = vec!["AUTH".to_string()];
            if !self.username.is_empty() {
                auth_args.push(self.username.clone());
            }
            auth_args.push(self.password.clone());
            let auth = encode_resp_command(&auth_args);
            write_half
                .write_all(&auth)
                .await
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
            if let RespValue::Error(e) = read_resp_value(&mut reader).await? {
                return Err(DbError::ConnectionFailed(format!("Redis AUTH failed: {e}")));
            }
        }
        let db = self.active_db();
        if db > 0 {
            let sel = encode_resp_command(&["SELECT".to_string(), db.to_string()]);
            write_half
                .write_all(&sel)
                .await
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
            let _ = read_resp_value(&mut reader).await?;
        }

        let mut payload = Vec::new();
        for args in commands {
            payload.extend(encode_resp_command(args));
        }
        write_half
            .write_all(&payload)
            .await
            .map_err(|e| DbError::QueryFailed(format!("Redis write failed: {e}")))?;
        write_half
            .flush()
            .await
            .map_err(|e| DbError::QueryFailed(format!("Redis flush failed: {e}")))?;

        let mut replies = Vec::with_capacity(commands.len());
        for _ in commands {
            replies.push(read_resp_value(&mut reader).await?);
        }
        Ok(replies)
    }

    /// Walks the `SCAN` cursor until it returns to 0 or `limit` keys are collected.
    async fn scan_keys(&self, limit: usize) -> Result<Vec<String>, DbError> {
        let mut keys = Vec::new();
        let mut cursor = "0".to_string();
        loop {
            let resp = self
                .send_command(&["SCAN".into(), cursor, "COUNT".into(), "1000".into()])
                .await?;
            let RespValue::Array(parts) = resp else {
                break;
            };
            cursor = parts
                .first()
                .map(RespValue::as_display)
                .unwrap_or_else(|| "0".to_string());
            if let Some(RespValue::Array(found)) = parts.get(1) {
                keys.extend(found.iter().map(RespValue::as_display));
            }
            if cursor == "0" || keys.len() >= limit {
                break;
            }
        }
        // SCAN may return a key more than once while the keyspace changes.
        keys.sort();
        keys.dedup();
        keys.truncate(limit);
        Ok(keys)
    }

    /// Type-aware key inspection (DataGrip-style): checks `TYPE` + `TTL` and fetches
    /// `GET` / `HGETALL` / `LRANGE` / `SMEMBERS` / `ZRANGE WITHSCORES` / `XRANGE`.
    /// Reads up to `limit` entries of a hash (`HSCAN`, width 2) or set (`SSCAN`, width 1),
    /// without pulling the whole key into memory. The result is flat: `width` strings per entry.
    async fn scan_key(
        &self,
        command: &str,
        key: &str,
        width: usize,
        limit: usize,
    ) -> Result<Vec<String>, DbError> {
        let mut out = Vec::new();
        // SCAN may return an entry more than once.
        let mut seen = HashSet::new();
        let mut cursor = "0".to_string();
        loop {
            let resp = self
                .send_command(&[
                    command.into(),
                    key.to_string(),
                    cursor,
                    "COUNT".into(),
                    "500".into(),
                ])
                .await?;
            let mut parts = match resp {
                RespValue::Array(parts) => parts.into_iter(),
                RespValue::Error(err) => return Err(DbError::QueryFailed(err)),
                _ => break,
            };
            cursor = parts.next().map(|c| c.as_display()).unwrap_or_default();
            if let Some(RespValue::Array(items)) = parts.next() {
                for entry in items.chunks(width) {
                    if out.len() >= limit * width {
                        return Ok(out);
                    }
                    let name = entry.first().map(RespValue::as_display).unwrap_or_default();
                    if seen.insert(name) {
                        out.extend(entry.iter().map(RespValue::as_display));
                    }
                }
            }
            if cursor == "0" || cursor.is_empty() {
                break;
            }
        }
        Ok(out)
    }

    async fn inspect_key(&self, key: &str, limit: usize) -> Result<QueryResult, DbError> {
        let started = Instant::now();
        let key_type = match self.send_command(&["TYPE".into(), key.to_string()]).await? {
            RespValue::SimpleString(s) => s.to_ascii_lowercase(),
            RespValue::BulkString(Some(s)) => s.to_ascii_lowercase(),
            _ => "none".to_string(),
        };
        let ttl = match self.send_command(&["TTL".into(), key.to_string()]).await {
            Ok(RespValue::Integer(t)) => t,
            _ => -1,
        };
        let ttl_str = if ttl < 0 {
            "∞ (no expiry)".to_string()
        } else {
            format!("{ttl}s")
        };

        let log_line = emit_live_message(
            &self.live_subscribers,
            format!("[REDIS] key=\"{key}\" · type={key_type} · ttl={ttl_str}"),
        );

        let end_idx = limit.saturating_sub(1).to_string();
        match key_type.as_str() {
            "none" => Ok(
                QueryResult::command_ok(0, started.elapsed().as_millis() as u64)
                    .with_messages(vec![log_line]),
            ),
            "hash" => {
                let items = self.scan_key("HSCAN", key, 2, limit).await?;
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let mut rows = Vec::new();
                for pair in items.chunks(2) {
                    let f = pair.first().cloned().unwrap_or_default();
                    let v = pair.get(1).cloned().unwrap_or_default();
                    rows.push(vec![CellValue::Text(f.into()), CellValue::Text(v.into())]);
                }
                Ok(QueryResult {
                    columns: vec![
                        ColumnMeta {
                            name: "field".into(),
                            type_name: "STRING".into(),
                            nullable: Some(false),
                        },
                        ColumnMeta {
                            name: "value".into(),
                            type_name: "STRING".into(),
                            nullable: Some(true),
                        },
                    ],
                    rows,
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![log_line],
                })
            }
            "list" => {
                let resp = self
                    .send_command(&["LRANGE".into(), key.to_string(), "0".into(), end_idx])
                    .await?;
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let mut rows = Vec::new();
                if let RespValue::Array(items) = resp {
                    for (idx, item) in items.into_iter().take(limit).enumerate() {
                        rows.push(vec![
                            CellValue::Int(idx as i64),
                            CellValue::Text(item.as_display().into()),
                        ]);
                    }
                }
                Ok(QueryResult {
                    columns: vec![
                        ColumnMeta {
                            name: "index".into(),
                            type_name: "INT".into(),
                            nullable: Some(false),
                        },
                        ColumnMeta {
                            name: "value".into(),
                            type_name: "STRING".into(),
                            nullable: Some(true),
                        },
                    ],
                    rows,
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![log_line],
                })
            }
            "set" => {
                let items = self.scan_key("SSCAN", key, 1, limit).await?;
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let rows = items
                    .into_iter()
                    .map(|item| vec![CellValue::Text(item.into())])
                    .collect();
                Ok(QueryResult {
                    columns: vec![ColumnMeta {
                        name: "member".into(),
                        type_name: "STRING".into(),
                        nullable: Some(false),
                    }],
                    rows,
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![log_line],
                })
            }
            "zset" => {
                let resp = self
                    .send_command(&[
                        "ZRANGE".into(),
                        key.to_string(),
                        "0".into(),
                        end_idx,
                        "WITHSCORES".into(),
                    ])
                    .await?;
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let mut rows = Vec::new();
                if let RespValue::Array(items) = resp {
                    for pair in items.chunks(2).take(limit) {
                        let m = pair.first().map(RespValue::as_display).unwrap_or_default();
                        let s = pair.get(1).map(RespValue::as_display).unwrap_or_default();
                        rows.push(vec![CellValue::Text(m.into()), CellValue::Text(s.into())]);
                    }
                }
                Ok(QueryResult {
                    columns: vec![
                        ColumnMeta {
                            name: "member".into(),
                            type_name: "STRING".into(),
                            nullable: Some(false),
                        },
                        ColumnMeta {
                            name: "score".into(),
                            type_name: "DOUBLE".into(),
                            nullable: Some(false),
                        },
                    ],
                    rows,
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![log_line],
                })
            }
            "stream" => {
                let resp = self
                    .send_command(&[
                        "XRANGE".into(),
                        key.to_string(),
                        "-".into(),
                        "+".into(),
                        "COUNT".into(),
                        limit.to_string(),
                    ])
                    .await?;
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let mut rows = Vec::new();
                if let RespValue::Array(entries) = resp {
                    for entry in entries.into_iter().take(limit) {
                        if let RespValue::Array(parts) = entry {
                            let id = parts.first().map(RespValue::as_display).unwrap_or_default();
                            let body = parts.get(1).map(RespValue::as_display).unwrap_or_default();
                            rows.push(vec![
                                CellValue::Text(id.into()),
                                CellValue::Text(body.into()),
                            ]);
                        }
                    }
                }
                Ok(QueryResult {
                    columns: vec![
                        ColumnMeta {
                            name: "id".into(),
                            type_name: "STREAM_ID".into(),
                            nullable: Some(false),
                        },
                        ColumnMeta {
                            name: "fields".into(),
                            type_name: "JSON".into(),
                            nullable: Some(true),
                        },
                    ],
                    rows,
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![log_line],
                })
            }
            _ => {
                let resp = self.send_command(&["GET".into(), key.to_string()]).await?;
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let val_str = resp.as_display();
                let cell = if val_str.starts_with('{') || val_str.starts_with('[') {
                    CellValue::Json(val_str.into())
                } else {
                    CellValue::Text(val_str.into())
                };
                Ok(QueryResult {
                    columns: vec![
                        ColumnMeta {
                            name: "key".into(),
                            type_name: "STRING".into(),
                            nullable: Some(false),
                        },
                        ColumnMeta {
                            name: "type".into(),
                            type_name: "STRING".into(),
                            nullable: Some(false),
                        },
                        ColumnMeta {
                            name: "ttl".into(),
                            type_name: "STRING".into(),
                            nullable: Some(true),
                        },
                        ColumnMeta {
                            name: "value".into(),
                            type_name: "TEXT".into(),
                            nullable: Some(true),
                        },
                    ],
                    rows: vec![vec![
                        CellValue::Text(key.to_string().into()),
                        CellValue::Text(key_type.into()),
                        CellValue::Text(ttl_str.into()),
                        cell,
                    ]],
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![log_line],
                })
            }
        }
    }
}

#[async_trait]
impl DatabaseDriver for RedisDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::Redis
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

    async fn list_databases(&self) -> Result<Vec<String>, DbError> {
        let mut indexed: Vec<(u32, String)> = Vec::new();
        if let Ok(RespValue::BulkString(Some(info))) =
            self.send_command(&["INFO".into(), "keyspace".into()]).await
        {
            for line in info.lines() {
                let trimmed = line.trim();
                if let Some((db_name, stats)) = trimmed.split_once(':') {
                    if let Some(num_str) = db_name.strip_prefix("db") {
                        if let Ok(idx) = num_str.parse::<u32>() {
                            let has_keys = stats
                                .split(',')
                                .find_map(|kv| kv.strip_prefix("keys="))
                                .and_then(|n| n.parse::<u64>().ok())
                                .is_some_and(|n| n > 0);
                            if has_keys && !indexed.iter().any(|(i, _)| *i == idx) {
                                indexed.push((idx, db_name.to_string()));
                            }
                        }
                    }
                }
            }
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        let mut dbs: Vec<String> = indexed.into_iter().map(|(_, name)| name).collect();
        if dbs.is_empty() {
            dbs.push(format!("db{}", self.active_db()));
        }
        Ok(dbs)
    }

    fn current_database(&self) -> Option<String> {
        Some(format!("db{}", self.active_db()))
    }

    async fn switch_database(&self, database: &str) -> Result<(), DbError> {
        let trimmed = database.trim();
        let num_str = trimmed.strip_prefix("db").unwrap_or(trimmed);
        let idx: u8 = num_str.parse().map_err(|_| {
            DbError::InvalidConfig(format!("Invalid Redis database index: {database}"))
        })?;
        self.db_index.store(idx, Ordering::SeqCst);
        Ok(())
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        self.send_command(&["PING".to_string()]).await?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let db_name = format!("db{}", self.active_db());
        let mut key_names = self.scan_keys(SCHEMA_KEY_LIMIT).await?;
        key_names.sort();

        // Phase 1: TYPE + TTL for every key, pipelined over one connection per chunk.
        let mut meta: Vec<(String, String)> = Vec::with_capacity(key_names.len());
        for chunk in key_names.chunks(PIPELINE_CHUNK) {
            let cmds: Vec<Vec<String>> = chunk
                .iter()
                .flat_map(|k| {
                    [
                        vec!["TYPE".to_string(), k.clone()],
                        vec!["TTL".to_string(), k.clone()],
                    ]
                })
                .collect();
            let replies = self.send_pipeline(&cmds).await?;
            for pair in replies.chunks(2) {
                let key_type = match pair.first() {
                    Some(RespValue::SimpleString(s)) | Some(RespValue::BulkString(Some(s))) => {
                        s.to_ascii_uppercase()
                    }
                    _ => "STRING".to_string(),
                };
                let ttl = match pair.get(1) {
                    Some(RespValue::Integer(t)) if *t >= 0 => format!("TTL {t}s"),
                    _ => "TTL ∞".to_string(),
                };
                meta.push((key_type, ttl));
            }
        }

        // Phase 2: one size/field probe per container key, pipelined the same way.
        let mut probes: Vec<Vec<String>> = Vec::new();
        for (key, (key_type, _)) in key_names.iter().zip(&meta) {
            match key_type.as_str() {
                "HASH" => {
                    probes.push(vec!["HLEN".into(), key.clone()]);
                    probes.push(vec![
                        "HSCAN".into(),
                        key.clone(),
                        "0".into(),
                        "COUNT".into(),
                        "50".into(),
                    ]);
                }
                "LIST" => probes.push(vec!["LLEN".into(), key.clone()]),
                "SET" => probes.push(vec!["SCARD".into(), key.clone()]),
                "ZSET" => probes.push(vec!["ZCARD".into(), key.clone()]),
                _ => {}
            }
        }
        let mut probe_replies = Vec::with_capacity(probes.len());
        for chunk in probes.chunks(PIPELINE_CHUNK) {
            probe_replies.extend(self.send_pipeline(chunk).await?);
        }
        let mut probe_iter = probe_replies.into_iter();
        let next_len = |it: &mut std::vec::IntoIter<RespValue>| match it.next() {
            Some(RespValue::Integer(n)) if n >= 0 => Some(n),
            _ => None,
        };

        let mut tables = Vec::with_capacity(key_names.len());
        for (key_name, (key_type, ttl)) in key_names.into_iter().zip(meta) {
            let (columns, row_estimate) = match key_type.as_str() {
                "HASH" => {
                    let count = next_len(&mut probe_iter);
                    let mut cols = Vec::new();
                    if let Some(RespValue::Array(parts)) = probe_iter.next() {
                        if let Some(RespValue::Array(flat)) = parts.get(1) {
                            // HSCAN replies [field, value, field, value, ...].
                            for f in flat.iter().step_by(2).take(50) {
                                cols.push(ColumnInfo {
                                    name: f.as_display(),
                                    data_type: "FIELD".into(),
                                    nullable: true,
                                    is_primary_key: false,
                                    default_value: None,
                                    comment: None,
                                });
                            }
                        }
                    }
                    (cols, count)
                }
                "LIST" => (
                    vec![
                        ColumnInfo {
                            name: "index".into(),
                            data_type: "INT".into(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                        },
                        ColumnInfo {
                            name: "value".into(),
                            data_type: "LIST_ITEM".into(),
                            nullable: true,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                        },
                    ],
                    next_len(&mut probe_iter),
                ),
                "SET" => (
                    vec![ColumnInfo {
                        name: "member".into(),
                        data_type: "SET_MEMBER".into(),
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                    }],
                    next_len(&mut probe_iter),
                ),
                "ZSET" => (
                    vec![
                        ColumnInfo {
                            name: "member".into(),
                            data_type: "ZSET_MEMBER".into(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                        },
                        ColumnInfo {
                            name: "score".into(),
                            data_type: "DOUBLE".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                        },
                    ],
                    next_len(&mut probe_iter),
                ),
                _ => (
                    vec![ColumnInfo {
                        name: "value".into(),
                        data_type: key_type.clone(),
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: Some(ttl.clone()),
                    }],
                    Some(1),
                ),
            };

            tables.push(TableInfo {
                schema: db_name.clone(),
                name: key_name,
                kind: TableKind::Table,
                columns,
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate,
                comment: Some(format!("{key_type} · {ttl}")),
            });
        }

        Ok(vec![SchemaInfo {
            name: db_name,
            tables: tables.into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }])
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let started = Instant::now();
        let trimmed = sql.trim().trim_end_matches(';');
        // Allow clicking a key in Database Explorer (`SELECT * FROM "db0"."mykey"` or `SELECT * FROM "mykey"`)
        if trimmed.to_ascii_uppercase().starts_with("SELECT ") {
            let raw_target = trimmed
                .split_whitespace()
                .skip_while(|w| !w.eq_ignore_ascii_case("FROM"))
                .nth(1)
                .unwrap_or("*");
            let key = raw_target
                .rsplit_once('.')
                .map(|(_, k)| k)
                .unwrap_or(raw_target)
                .trim_matches(&['"', '`', '\''][..]);
            return self.inspect_key(key, max_rows).await;
        }

        let args = parse_command_args(trimmed);
        if args.is_empty() {
            return Ok(QueryResult::empty(0));
        }
        if self.read_only && !is_read_command(&args) {
            return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
        }
        let cmd_upper = args[0].to_ascii_uppercase();
        if cmd_upper == "SELECT" && args.len() == 2 {
            if let Ok(idx) = args[1].parse::<u8>() {
                self.db_index.store(idx, Ordering::SeqCst);
            }
        }

        let resp = self.send_command(&args).await?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match resp {
            RespValue::Error(err) => Err(DbError::QueryFailed(err)),
            RespValue::Array(items) => {
                let is_pairs = cmd_upper == "HGETALL"
                    || (cmd_upper == "ZRANGE"
                        && args.iter().any(|a| a.eq_ignore_ascii_case("WITHSCORES")));
                let msg = emit_live_message(
                    &self.live_subscribers,
                    format!(
                        "[REDIS] {cmd_upper} -> {} element(s) · {elapsed_ms} ms",
                        items.len()
                    ),
                );
                if is_pairs {
                    let (c1, c2) = if cmd_upper == "HGETALL" {
                        ("field", "value")
                    } else {
                        ("member", "score")
                    };
                    let rows = items
                        .chunks(2)
                        .take(max_rows)
                        .map(|pair| {
                            vec![
                                CellValue::Text(
                                    pair.first()
                                        .map(RespValue::as_display)
                                        .unwrap_or_default()
                                        .into(),
                                ),
                                CellValue::Text(
                                    pair.get(1)
                                        .map(RespValue::as_display)
                                        .unwrap_or_default()
                                        .into(),
                                ),
                            ]
                        })
                        .collect();
                    return Ok(QueryResult {
                        columns: vec![
                            ColumnMeta {
                                name: c1.into(),
                                type_name: "STRING".into(),
                                nullable: Some(false),
                            },
                            ColumnMeta {
                                name: c2.into(),
                                type_name: "STRING".into(),
                                nullable: Some(true),
                            },
                        ],
                        rows,
                        rows_affected: None,
                        elapsed_ms,
                        truncated: false,
                        messages: vec![msg],
                    });
                }
                let rows = items
                    .into_iter()
                    .take(max_rows)
                    .enumerate()
                    .map(|(idx, v)| {
                        vec![
                            CellValue::Int(idx as i64),
                            CellValue::Text(v.as_display().into()),
                        ]
                    })
                    .collect();
                Ok(QueryResult {
                    columns: vec![
                        ColumnMeta {
                            name: "index".into(),
                            type_name: "INT".into(),
                            nullable: Some(false),
                        },
                        ColumnMeta {
                            name: "value".into(),
                            type_name: "TEXT".into(),
                            nullable: Some(true),
                        },
                    ],
                    rows,
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![msg],
                })
            }
            other => {
                let display = other.as_display();
                let msg = emit_live_message(
                    &self.live_subscribers,
                    format!("[REDIS] {cmd_upper} -> {display} · {elapsed_ms} ms"),
                );
                Ok(QueryResult {
                    columns: vec![ColumnMeta {
                        name: "result".into(),
                        type_name: "TEXT".into(),
                        nullable: Some(true),
                    }],
                    rows: vec![vec![CellValue::Text(display.into())]],
                    rows_affected: None,
                    elapsed_ms,
                    truncated: false,
                    messages: vec![msg],
                })
            }
        }
    }

    async fn preview_table(
        &self,
        _schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        self.inspect_key(table, limit).await
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(
                "Redis connection is read-only".into(),
            ));
        }
        let mut count = 0u64;
        for stmt in statements {
            self.execute_query(stmt, 100).await?;
            count += 1;
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_connections_allow_only_read_commands() {
        let read = |line: &str| is_read_command(&parse_command_args(line));
        for line in [
            "get k",
            "HGETALL h",
            "SCAN 0 MATCH a*",
            "CONFIG GET maxmemory",
            "info",
        ] {
            assert!(read(line), "{line}");
        }
        for line in [
            "SET k v",
            "DEL k",
            "FLUSHALL",
            "EVAL \"return 1\" 0",
            "CONFIG SET maxmemory 1",
            "GETDEL k",
            "GETEX k EX 1",
            "SORT k STORE d",
            "SHUTDOWN",
            "ACL SETUSER x",
            "UNKNOWNCOMMAND",
        ] {
            assert!(!read(line), "{line}");
        }
    }

    /// Needs a running Redis, e.g. `OPENGRIP_TEST_REDIS=redis://127.0.0.1:6379/15`.
    #[tokio::test]
    #[ignore]
    async fn redis_read_only_connection_cannot_write() {
        let url = std::env::var("OPENGRIP_TEST_REDIS").expect("OPENGRIP_TEST_REDIS not set");
        let mut cfg = ConnectionConfig::from_redis_uri("test", &url).unwrap();
        cfg.read_only = true;
        let drv = RedisDriver::connect(&cfg).await.unwrap();
        let write = drv.execute_query("SET og:readonly written", 10).await;
        assert!(matches!(write, Err(DbError::ReadOnlyViolation(_))));
        let exists = drv.execute_query("EXISTS og:readonly", 10).await.unwrap();
        assert_eq!(exists.rows[0].last().unwrap().display_text(), "0");
    }

    #[test]
    fn encodes_and_parses_resp_commands() {
        let args = parse_command_args("SET \"greeting\" 'hello world'");
        assert_eq!(args, vec!["SET", "greeting", "hello world"]);
        let wire = String::from_utf8(encode_resp_command(&args)).unwrap();
        assert_eq!(
            wire,
            "*3\r\n$3\r\nSET\r\n$8\r\ngreeting\r\n$11\r\nhello world\r\n"
        );
    }

    /// Needs a running Redis (use a scratch DB index, it writes `og:test:*` keys): `OPENGRIP_TEST_REDIS=redis://127.0.0.1:6379/15 cargo test -p opengrip-drivers -- --ignored redis`
    #[tokio::test]
    #[ignore]
    async fn redis_pipelined_schema_load_returns_typed_keys() {
        let url = std::env::var("OPENGRIP_TEST_REDIS").expect("OPENGRIP_TEST_REDIS not set");
        let cfg = ConnectionConfig::from_redis_uri("test", &url).unwrap();
        let drv = RedisDriver::connect(&cfg).await.unwrap();
        // RPUSH appends, so start from a clean slate when run again.
        let stale = ["DEL", "og:test:str", "og:test:hash", "og:test:list"].map(String::from);
        drv.send_command(&stale).await.unwrap();
        for (key, cmd) in [
            ("og:test:str", vec!["SET", "og:test:str", "v"]),
            (
                "og:test:hash",
                vec!["HSET", "og:test:hash", "f1", "1", "f2", "2"],
            ),
            ("og:test:list", vec!["RPUSH", "og:test:list", "a", "b", "c"]),
        ] {
            let _ = key;
            let args: Vec<String> = cmd.into_iter().map(String::from).collect();
            drv.send_command(&args).await.unwrap();
        }
        let schema = drv.load_schema().await.unwrap();
        let tables = &schema[0].tables;
        let find = |n: &str| {
            tables
                .iter()
                .find(|t| t.name == n)
                .unwrap_or_else(|| panic!("{n} missing"))
        };
        assert_eq!(find("og:test:hash").row_estimate, Some(2));
        assert_eq!(find("og:test:hash").columns.len(), 2);
        assert_eq!(find("og:test:list").row_estimate, Some(3));
        assert_eq!(find("og:test:str").row_estimate, Some(1));
    }

    #[tokio::test]
    #[ignore]
    async fn redis_scan_keys_follows_cursor_past_first_page() {
        let url = std::env::var("OPENGRIP_TEST_REDIS").expect("OPENGRIP_TEST_REDIS not set");
        let cfg = ConnectionConfig::from_redis_uri("test", &url).unwrap();
        let drv = RedisDriver::connect(&cfg).await.unwrap();
        let cmds: Vec<Vec<String>> = (0..2500)
            .map(|i| vec!["SET".into(), format!("og:scan:{i}"), "v".into()])
            .collect();
        drv.send_pipeline(&cmds).await.unwrap();
        let keys = drv.scan_keys(SCHEMA_KEY_LIMIT).await.unwrap();
        let ours = keys.iter().filter(|k| k.starts_with("og:scan:")).count();
        assert_eq!(ours, 2500);
        let capped = drv.scan_keys(100).await.unwrap();
        assert_eq!(capped.len(), 100);
        let cleanup: Vec<Vec<String>> = (0..2500)
            .map(|i| vec!["DEL".into(), format!("og:scan:{i}")])
            .collect();
        drv.send_pipeline(&cleanup).await.unwrap();
    }

    #[tokio::test]
    #[ignore]
    async fn redis_key_preview_pages_large_hashes_and_sets() {
        let url = std::env::var("OPENGRIP_TEST_REDIS").expect("OPENGRIP_TEST_REDIS not set");
        let cfg = ConnectionConfig::from_redis_uri("test", &url).unwrap();
        let drv = RedisDriver::connect(&cfg).await.unwrap();
        let mut cmds: Vec<Vec<String>> = vec![vec![
            "DEL".into(),
            "og:preview:hash".into(),
            "og:preview:set".into(),
        ]];
        for i in 0..2000 {
            let (field, value) = (format!("f{i}"), format!("v{i}"));
            cmds.push(vec!["HSET".into(), "og:preview:hash".into(), field, value]);
            cmds.push(vec![
                "SADD".into(),
                "og:preview:set".into(),
                format!("m{i}"),
            ]);
        }
        drv.send_pipeline(&cmds).await.unwrap();

        // Below and above the key's size.
        for (limit, expected) in [(500, 500), (5000, 2000)] {
            let hash = drv.inspect_key("og:preview:hash", limit).await.unwrap();
            assert_eq!(hash.rows.len(), expected);
            for row in &hash.rows {
                let (field, value) = (row[0].to_string(), row[1].to_string());
                assert_eq!(field.strip_prefix('f'), value.strip_prefix('v'));
            }
            let set = drv.inspect_key("og:preview:set", limit).await.unwrap();
            assert_eq!(set.rows.len(), expected);
        }

        let cleanup = vec![vec![
            "DEL".into(),
            "og:preview:hash".into(),
            "og:preview:set".into(),
        ]];
        drv.send_pipeline(&cleanup).await.unwrap();
    }

    /// Needs a TLS Redis with an ACL user, e.g.
    /// `OPENGRIP_TEST_REDIS_TLS=rediss://user:pass@localhost:6390/0 OPENGRIP_TLS_CA_FILE=ca.crt cargo test -p opengrip-drivers -- --ignored redis_tls`
    #[tokio::test]
    #[ignore]
    async fn redis_tls_with_acl_user_connects_and_rejects_bad_password() {
        let url =
            std::env::var("OPENGRIP_TEST_REDIS_TLS").expect("OPENGRIP_TEST_REDIS_TLS not set");
        let cfg = ConnectionConfig::from_redis_uri("test", &url).unwrap();
        let drv = RedisDriver::connect(&cfg).await.unwrap();
        let set: Vec<String> = ["SET", "og:tls:k", "v"].map(String::from).to_vec();
        drv.send_command(&set).await.unwrap();
        let schema = drv.load_schema().await.unwrap();
        assert!(schema[0].tables.iter().any(|t| t.name == "og:tls:k"));

        let mut bad = cfg.clone();
        bad.set_db_password("wrong");
        let err = RedisDriver::connect(&bad)
            .await
            .err()
            .expect("bad password must fail");
        assert!(err.to_string().contains("AUTH failed"), "{err}");
    }
}

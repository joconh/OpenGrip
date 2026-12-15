//! Offline test harnesses for `opengrip-drivers`:
//! - [`MockHttpServer`] for HTTP/1.1 drivers (`clickhouse`, `libsql`, `snowflake`, `bigquery`).
//! - [`MockRespServer`] for RESP2 (`redis`).
//! - [`FakeDriver`] for cursor streaming and driver orchestration tests.

#![allow(dead_code)]

use async_trait::async_trait;
use opengrip_core::{DatabaseDriver, DbError, EngineKind, QueryResult, SchemaInfo};
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub(crate) struct RecordedHttpRequest {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

#[derive(Debug, Clone)]
pub(crate) struct MockHttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl MockHttpResponse {
    pub fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.into(),
        }
    }

    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "text/plain; charset=utf-8".into())],
            body: body.into(),
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

pub(crate) struct MockHttpServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedHttpRequest>>>,
    task: JoinHandle<()>,
}

impl MockHttpServer {
    pub async fn with_responses(responses: Vec<MockHttpResponse>) -> Self {
        let queue = Arc::new(Mutex::new(VecDeque::from(responses)));
        Self::with_handler(move |_| {
            queue
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| MockHttpResponse::text(500, "MockHttpServer queue exhausted"))
        })
        .await
    }

    pub async fn with_handler<F>(handler: F) -> Self
    where
        F: Fn(&RecordedHttpRequest) -> MockHttpResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind MockHttpServer");
        let addr = listener.local_addr().expect("MockHttpServer local_addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_clone = Arc::clone(&requests);
        let handler = Arc::new(handler);

        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let reqs = Arc::clone(&reqs_clone);
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let _ = handle_http_connection(stream, reqs, handler).await;
                });
            }
        });

        Self {
            addr,
            requests,
            task,
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub fn requests(&self) -> Vec<RecordedHttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle_http_connection<F>(
    stream: tokio::net::TcpStream,
    requests: Arc<Mutex<Vec<RecordedHttpRequest>>>,
    handler: Arc<F>,
) -> std::io::Result<()>
where
    F: Fn(&RecordedHttpRequest) -> MockHttpResponse + Send + Sync + 'static,
{
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }
    let mut parts = request_line
        .trim_end_matches(&['\r', '\n'][..])
        .split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let body = if headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        read_chunked_body(&mut reader).await?
    } else if let Some(len) = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
    {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).await?;
        String::from_utf8_lossy(&buf).into_owned()
    } else {
        String::new()
    };

    let recorded = RecordedHttpRequest {
        method,
        path,
        headers,
        body,
    };
    let resp = handler(&recorded);
    requests.lock().unwrap().push(recorded);

    let mut raw = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp.status,
        reason_phrase(resp.status),
        resp.body.len(),
    );
    for (k, v) in &resp.headers {
        raw.push_str(&format!("{k}: {v}\r\n"));
    }
    raw.push_str("\r\n");
    write_half.write_all(raw.as_bytes()).await?;
    write_half.write_all(resp.body.as_bytes()).await?;
    write_half.flush().await?;
    Ok(())
}

async fn read_chunked_body<R: AsyncBufReadExt + Unpin>(reader: &mut R) -> std::io::Result<String> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line).await? == 0 {
            break;
        }
        let hex = size_line
            .trim_end_matches(&['\r', '\n'][..])
            .split(';')
            .next()
            .unwrap_or("0")
            .trim();
        let size = usize::from_str_radix(hex, 16).unwrap_or(0);
        if size == 0 {
            // Drain trailing CRLF / trailer headers until empty line.
            let mut trailer = String::new();
            let _ = reader.read_line(&mut trailer).await;
            break;
        }
        let mut chunk = vec![0u8; size];
        reader.read_exact(&mut chunk).await?;
        out.extend_from_slice(&chunk);
        // Consume CRLF after chunk payload.
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).await?;
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

// ---------------------------------------------------------------------------
// RESP2 mock server for RedisDriver
// ---------------------------------------------------------------------------

pub(crate) fn resp_simple(s: &str) -> Vec<u8> {
    format!("+{s}\r\n").into_bytes()
}

pub(crate) fn resp_error(s: &str) -> Vec<u8> {
    format!("-{s}\r\n").into_bytes()
}

pub(crate) fn resp_int(n: i64) -> Vec<u8> {
    format!(":{n}\r\n").into_bytes()
}

pub(crate) fn resp_bulk(s: &str) -> Vec<u8> {
    format!("${}\r\n{s}\r\n", s.len()).into_bytes()
}

pub(crate) fn resp_null() -> Vec<u8> {
    b"$-1\r\n".to_vec()
}

pub(crate) fn resp_array(items: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = format!("*{}\r\n", items.len()).into_bytes();
    for item in items {
        out.extend_from_slice(&item);
    }
    out
}

pub(crate) struct MockRespServer {
    addr: SocketAddr,
    commands: Arc<Mutex<Vec<Vec<String>>>>,
    task: JoinHandle<()>,
}

impl MockRespServer {
    pub async fn start<F>(handler: F) -> Self
    where
        F: Fn(&[String]) -> Vec<u8> + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind MockRespServer");
        let addr = listener.local_addr().expect("MockRespServer local_addr");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let cmds_clone = Arc::clone(&commands);
        let handler = Arc::new(handler);

        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let cmds = Arc::clone(&cmds_clone);
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let _ = handle_resp_connection(stream, cmds, handler).await;
                });
            }
        });

        Self {
            addr,
            commands,
            task,
        }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn commands(&self) -> Vec<Vec<String>> {
        self.commands.lock().unwrap().clone()
    }
}

impl Drop for MockRespServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle_resp_connection<F>(
    stream: tokio::net::TcpStream,
    commands: Arc<Mutex<Vec<Vec<String>>>>,
    handler: Arc<F>,
) -> std::io::Result<()>
where
    F: Fn(&[String]) -> Vec<u8> + Send + Sync + 'static,
{
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    while let Some(cmd) = read_resp_command(&mut reader).await? {
        commands.lock().unwrap().push(cmd.clone());
        let reply = handler(&cmd);
        write_half.write_all(&reply).await?;
        write_half.flush().await?;
    }
    Ok(())
}

async fn read_resp_command<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<Vec<String>>> {
    let mut line = String::new();
    let n = reader.read_line(&mut line).await?;
    if n == 0 {
        return Ok(None);
    }
    let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
    if let Some(count_str) = trimmed.strip_prefix('*') {
        let count: usize = count_str.parse().unwrap_or(0);
        let mut args = Vec::with_capacity(count);
        for _ in 0..count {
            let mut len_line = String::new();
            reader.read_line(&mut len_line).await?;
            let len_trimmed = len_line.trim_end_matches(&['\r', '\n'][..]);
            let len: usize = len_trimmed
                .strip_prefix('$')
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let mut buf = vec![0u8; len + 2];
            reader.read_exact(&mut buf).await?;
            args.push(String::from_utf8_lossy(&buf[..len]).into_owned());
        }
        Ok(Some(args))
    } else {
        // Inline command fallback
        Ok(Some(
            trimmed.split_whitespace().map(str::to_string).collect(),
        ))
    }
}

// ---------------------------------------------------------------------------
// FakeDriver for cursor_stream and orchestration tests
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FakeCall {
    Begin,
    Commit,
    Rollback,
    Query(String, usize),
}

pub(crate) struct FakeDriver {
    engine: EngineKind,
    calls: Mutex<Vec<FakeCall>>,
    query_responses: Mutex<VecDeque<Result<QueryResult, DbError>>>,
    begin_result: Mutex<Option<Result<(), DbError>>>,
}

impl FakeDriver {
    pub fn new(engine: EngineKind, responses: Vec<Result<QueryResult, DbError>>) -> Self {
        Self {
            engine,
            calls: Mutex::new(Vec::new()),
            query_responses: Mutex::new(VecDeque::from(responses)),
            begin_result: Mutex::new(None),
        }
    }

    pub fn with_begin_error(self, err: DbError) -> Self {
        *self.begin_result.lock().unwrap() = Some(Err(err));
        self
    }

    pub fn calls(&self) -> Vec<FakeCall> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl DatabaseDriver for FakeDriver {
    fn engine(&self) -> EngineKind {
        self.engine
    }

    fn label(&self) -> &str {
        "FakeDriver"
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

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        self.calls
            .lock()
            .unwrap()
            .push(FakeCall::Query(sql.to_string(), max_rows));
        self.query_responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(QueryResult::empty(0)))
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

    fn supports_transactions(&self) -> bool {
        true
    }

    async fn begin_transaction(&self) -> Result<(), DbError> {
        self.calls.lock().unwrap().push(FakeCall::Begin);
        if let Some(res) = self.begin_result.lock().unwrap().take() {
            return res;
        }
        Ok(())
    }

    async fn commit_transaction(&self) -> Result<(), DbError> {
        self.calls.lock().unwrap().push(FakeCall::Commit);
        Ok(())
    }

    async fn rollback_transaction(&self) -> Result<(), DbError> {
        self.calls.lock().unwrap().push(FakeCall::Rollback);
        Ok(())
    }
}

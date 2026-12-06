//! Pure-Rust RESP2/RESP3 Redis driver over `tokio::net::TcpStream`.

use async_trait::async_trait;
use opengrip_core::{
    CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError,
    EngineKind, QueryResult, SchemaInfo, TableInfo, TableKind,
};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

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

pub struct RedisDriver {
    label: String,
    read_only: bool,
    host: String,
    port: u16,
    db_index: u8,
    password: String,
}

impl RedisDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (host, port, db_index, password) = match &config.target {
            ConnectionTarget::Redis {
                host,
                port,
                db_index,
                password,
            } => (host.clone(), *port, *db_index, password.clone()),
            _ => return Err(DbError::InvalidConfig("Expected Redis target".into())),
        };
        let drv = Self {
            label: config.name.clone(),
            read_only: config.read_only,
            host,
            port,
            db_index,
            password,
        };
        // Verify connectivity via PING
        let resp = drv.send_command(&["PING".to_string()]).await?;
        if let RespValue::Error(e) = resp {
            return Err(DbError::ConnectionFailed(format!("Redis PING failed: {e}")));
        }
        Ok(drv)
    }

    async fn send_command(&self, args: &[String]) -> Result<RespValue, DbError> {
        let addr = format!("{}:{}", self.host, self.port);
        let stream = TcpStream::connect(&addr).await.map_err(|e| {
            DbError::ConnectionFailed(format!("Cannot connect to Redis at {addr}: {e}"))
        })?;
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        if !self.password.is_empty() {
            let auth = encode_resp_command(&["AUTH".to_string(), self.password.clone()]);
            write_half
                .write_all(&auth)
                .await
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
            if let RespValue::Error(e) = read_resp_value(&mut reader).await? {
                return Err(DbError::ConnectionFailed(format!("Redis AUTH failed: {e}")));
            }
        }
        if self.db_index > 0 {
            let sel = encode_resp_command(&["SELECT".to_string(), self.db_index.to_string()]);
            write_half
                .write_all(&sel)
                .await
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
            let _ = read_resp_value(&mut reader).await?;
        }

        let payload = encode_resp_command(args);
        write_half
            .write_all(&payload)
            .await
            .map_err(|e| DbError::QueryFailed(format!("Redis write failed: {e}")))?;
        write_half
            .flush()
            .await
            .map_err(|e| DbError::QueryFailed(format!("Redis flush failed: {e}")))?;
        read_resp_value(&mut reader).await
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

    async fn test_connection(&self) -> Result<(), DbError> {
        self.send_command(&["PING".to_string()]).await?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let resp = self
            .send_command(&["SCAN".into(), "0".into(), "COUNT".into(), "100".into()])
            .await?;

        let mut tables = Vec::new();
        if let RespValue::Array(parts) = resp {
            if let Some(RespValue::Array(keys)) = parts.get(1) {
                for k in keys {
                    let key_name = k.as_display();
                    tables.push(TableInfo {
                        schema: format!("db{}", self.db_index),
                        name: key_name,
                        kind: TableKind::Table,
                        columns: vec![
                            ColumnInfo {
                                name: "key".into(),
                                data_type: "STRING".into(),
                                nullable: false,
                                is_primary_key: true,
                                default_value: None,
                                comment: None,
                            },
                            ColumnInfo {
                                name: "value".into(),
                                data_type: "REDIS".into(),
                                nullable: true,
                                is_primary_key: false,
                                default_value: None,
                                comment: None,
                            },
                        ],
                        foreign_keys: vec![],
                        indexes: vec![],
                        triggers: vec![],
                        row_estimate: None,
                        comment: None,
                    });
                }
            }
        }
        Ok(vec![SchemaInfo {
            name: format!("db{}", self.db_index),
            tables,
            routines: vec![],
            sequences: vec![],
        }])
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let started = Instant::now();
        let trimmed = sql.trim().trim_end_matches(';');
        // Allow clicking a key in Database Explorer (`SELECT * FROM "mykey"`)
        let args = if trimmed.to_ascii_uppercase().starts_with("SELECT ") {
            let key = trimmed
                .split_whitespace()
                .skip_while(|w| !w.eq_ignore_ascii_case("FROM"))
                .nth(1)
                .map(|k| k.trim_matches(&['"', '`', '\''][..]))
                .unwrap_or("*");
            vec!["GET".to_string(), key.to_string()]
        } else {
            parse_command_args(trimmed)
        };
        if args.is_empty() {
            return Ok(QueryResult::empty(0));
        }

        let resp = self.send_command(&args).await?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match resp {
            RespValue::Error(err) => Err(DbError::QueryFailed(err)),
            RespValue::Array(items) => {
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
                    messages: Vec::new(),
                })
            }
            other => Ok(QueryResult {
                columns: vec![ColumnMeta {
                    name: "result".into(),
                    type_name: "TEXT".into(),
                    nullable: Some(true),
                }],
                rows: vec![vec![CellValue::Text(other.as_display().into())]],
                rows_affected: None,
                elapsed_ms,
                truncated: false,
                messages: Vec::new(),
            }),
        }
    }

    async fn preview_table(
        &self,
        _schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        self.execute_query(&format!("GET \"{table}\""), limit).await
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
    fn encodes_and_parses_resp_commands() {
        let args = parse_command_args("SET \"greeting\" 'hello world'");
        assert_eq!(args, vec!["SET", "greeting", "hello world"]);
        let wire = String::from_utf8(encode_resp_command(&args)).unwrap();
        assert_eq!(
            wire,
            "*3\r\n$3\r\nSET\r\n$8\r\ngreeting\r\n$11\r\nhello world\r\n"
        );
    }
}

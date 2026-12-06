//! Pure-Rust MongoDB OP_MSG Wire Protocol + BSON driver over `tokio::net::TcpStream`.

use async_trait::async_trait;
use opengrip_core::{
    CellValue, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError, EngineKind,
    QueryResult, SchemaInfo,
};
use serde_json::{Map, Value};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const OP_MSG: i32 = 2013;

/// Encode a `serde_json::Map` into a pure-Rust BSON document.
pub fn encode_bson_doc(map: &Map<String, Value>) -> Vec<u8> {
    let mut body = Vec::new();
    for (k, v) in map {
        match v {
            Value::Null => {
                body.push(0x0A);
                body.extend_from_slice(k.as_bytes());
                body.push(0);
            }
            Value::Bool(b) => {
                body.push(0x08);
                body.extend_from_slice(k.as_bytes());
                body.push(0);
                body.push(if *b { 1 } else { 0 });
            }
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    if let Ok(i32_val) = i32::try_from(i) {
                        body.push(0x10);
                        body.extend_from_slice(k.as_bytes());
                        body.push(0);
                        body.extend_from_slice(&i32_val.to_le_bytes());
                    } else {
                        body.push(0x12);
                        body.extend_from_slice(k.as_bytes());
                        body.push(0);
                        body.extend_from_slice(&i.to_le_bytes());
                    }
                } else if let Some(f) = n.as_f64() {
                    body.push(0x01);
                    body.extend_from_slice(k.as_bytes());
                    body.push(0);
                    body.extend_from_slice(&f.to_le_bytes());
                }
            }
            Value::String(s) => {
                body.push(0x02);
                body.extend_from_slice(k.as_bytes());
                body.push(0);
                body.extend_from_slice(&((s.len() + 1) as i32).to_le_bytes());
                body.extend_from_slice(s.as_bytes());
                body.push(0);
            }
            Value::Object(sub) => {
                body.push(0x03);
                body.extend_from_slice(k.as_bytes());
                body.push(0);
                body.extend_from_slice(&encode_bson_doc(sub));
            }
            Value::Array(arr) => {
                let mut m = Map::new();
                for (i, item) in arr.iter().enumerate() {
                    m.insert(i.to_string(), item.clone());
                }
                body.push(0x04);
                body.extend_from_slice(k.as_bytes());
                body.push(0);
                body.extend_from_slice(&encode_bson_doc(&m));
            }
        }
    }
    body.push(0x00); // document terminator
    let total = (4 + body.len()) as i32;
    let mut doc = Vec::with_capacity(total as usize);
    doc.extend_from_slice(&total.to_le_bytes());
    doc.extend_from_slice(&body);
    doc
}

/// Decode a BSON document slice into a `serde_json::Value::Object`.
pub fn decode_bson_doc(data: &[u8]) -> Result<Value, DbError> {
    if data.len() < 5 {
        return Err(DbError::QueryFailed("Truncated BSON document".into()));
    }
    let doc_len = i32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if doc_len > data.len() || doc_len < 5 {
        return Err(DbError::QueryFailed("Invalid BSON document length".into()));
    }
    let mut map = Map::new();
    let mut pos = 4;
    while pos < doc_len - 1 {
        let elem_type = data[pos];
        pos += 1;
        if elem_type == 0 {
            break;
        }
        let nul = data[pos..doc_len]
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| DbError::QueryFailed("Unterminated BSON key".into()))?;
        let key = String::from_utf8_lossy(&data[pos..pos + nul]).to_string();
        pos += nul + 1;

        let val = match elem_type {
            0x01 => {
                let f = f64::from_le_bytes(
                    data.get(pos..pos + 8)
                        .ok_or_else(|| DbError::QueryFailed("Truncated BSON double".into()))?
                        .try_into()
                        .unwrap(),
                );
                pos += 8;
                serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            }
            0x02 => {
                let slen = i32::from_le_bytes(
                    data.get(pos..pos + 4)
                        .ok_or_else(|| DbError::QueryFailed("Truncated BSON string len".into()))?
                        .try_into()
                        .unwrap(),
                ) as usize;
                pos += 4;
                let s = String::from_utf8_lossy(
                    data.get(pos..pos + slen.saturating_sub(1))
                        .ok_or_else(|| DbError::QueryFailed("Truncated BSON string".into()))?,
                )
                .to_string();
                pos += slen;
                Value::String(s)
            }
            0x03 => {
                let sub_len = i32::from_le_bytes(
                    data.get(pos..pos + 4)
                        .ok_or_else(|| DbError::QueryFailed("Truncated BSON subdoc".into()))?
                        .try_into()
                        .unwrap(),
                ) as usize;
                let sub =
                    decode_bson_doc(data.get(pos..pos + sub_len).ok_or_else(|| {
                        DbError::QueryFailed("Truncated BSON subdoc body".into())
                    })?)?;
                pos += sub_len;
                sub
            }
            0x04 => {
                let sub_len = i32::from_le_bytes(
                    data.get(pos..pos + 4)
                        .ok_or_else(|| DbError::QueryFailed("Truncated BSON array".into()))?
                        .try_into()
                        .unwrap(),
                ) as usize;
                let sub =
                    decode_bson_doc(data.get(pos..pos + sub_len).ok_or_else(|| {
                        DbError::QueryFailed("Truncated BSON array body".into())
                    })?)?;
                pos += sub_len;
                if let Value::Object(m) = sub {
                    Value::Array(m.into_values().collect())
                } else {
                    Value::Array(vec![])
                }
            }
            0x07 => {
                // ObjectId (12 bytes)
                let oid = data
                    .get(pos..pos + 12)
                    .ok_or_else(|| DbError::QueryFailed("Truncated BSON ObjectId".into()))?;
                pos += 12;
                let hex: String = oid.iter().map(|b| format!("{b:02x}")).collect();
                Value::String(hex)
            }
            0x08 => {
                let b = *data
                    .get(pos)
                    .ok_or_else(|| DbError::QueryFailed("Truncated BSON bool".into()))?
                    != 0;
                pos += 1;
                Value::Bool(b)
            }
            0x09 | 0x11 | 0x12 => {
                let n = i64::from_le_bytes(
                    data.get(pos..pos + 8)
                        .ok_or_else(|| DbError::QueryFailed("Truncated BSON int64".into()))?
                        .try_into()
                        .unwrap(),
                );
                pos += 8;
                Value::Number(n.into())
            }
            0x0A => Value::Null,
            0x10 => {
                let n = i32::from_le_bytes(
                    data.get(pos..pos + 4)
                        .ok_or_else(|| DbError::QueryFailed("Truncated BSON int32".into()))?
                        .try_into()
                        .unwrap(),
                );
                pos += 4;
                Value::Number(n.into())
            }
            _ => break,
        };
        map.insert(key, val);
    }
    Ok(Value::Object(map))
}

fn frame_op_msg(request_id: i32, bson_doc: &[u8]) -> Vec<u8> {
    let total_len = (16 + 4 + 1 + bson_doc.len()) as i32;
    let mut pkt = Vec::with_capacity(total_len as usize);
    pkt.extend_from_slice(&total_len.to_le_bytes());
    pkt.extend_from_slice(&request_id.to_le_bytes());
    pkt.extend_from_slice(&0i32.to_le_bytes()); // responseTo
    pkt.extend_from_slice(&OP_MSG.to_le_bytes());
    pkt.extend_from_slice(&0u32.to_le_bytes()); // flagBits
    pkt.push(0); // section kind 0 (body)
    pkt.extend_from_slice(bson_doc);
    pkt
}

pub struct MongoDbDriver {
    label: String,
    read_only: bool,
    host: String,
    port: u16,
    database: String,
}

impl MongoDbDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (host, port, database) = match &config.target {
            ConnectionTarget::MongoDb {
                host,
                port,
                database,
                ..
            } => (
                host.clone(),
                *port,
                if database.is_empty() {
                    "admin".to_string()
                } else {
                    database.clone()
                },
            ),
            _ => return Err(DbError::InvalidConfig("Expected MongoDB target".into())),
        };
        let drv = Self {
            label: config.name.clone(),
            read_only: config.read_only,
            host,
            port,
            database,
        };
        let mut ping = Map::new();
        ping.insert("ping".into(), Value::Number(1.into()));
        ping.insert("$db".into(), Value::String(drv.database.clone()));
        let _ = drv.run_command(&ping).await?;
        Ok(drv)
    }

    async fn run_command(&self, cmd: &Map<String, Value>) -> Result<Value, DbError> {
        let addr = format!("{}:{}", self.host, self.port);
        let mut stream = TcpStream::connect(&addr).await.map_err(|e| {
            DbError::ConnectionFailed(format!("Cannot connect to MongoDB at {addr}: {e}"))
        })?;
        let bson = encode_bson_doc(cmd);
        let pkt = frame_op_msg(1, &bson);
        stream
            .write_all(&pkt)
            .await
            .map_err(|e| DbError::QueryFailed(format!("MongoDB write failed: {e}")))?;

        let mut len_buf = [0u8; 4];
        stream
            .read_exact(&mut len_buf)
            .await
            .map_err(|e| DbError::QueryFailed(format!("MongoDB reply read failed: {e}")))?;
        let reply_len = i32::from_le_bytes(len_buf) as usize;
        if reply_len < 21 || reply_len > 32 * 1024 * 1024 {
            return Err(DbError::QueryFailed(format!(
                "Invalid MongoDB reply length {reply_len}"
            )));
        }
        let mut rest = vec![0u8; reply_len - 4];
        stream
            .read_exact(&mut rest)
            .await
            .map_err(|e| DbError::QueryFailed(format!("MongoDB reply body failed: {e}")))?;
        // Header remaining (12 bytes) + flagBits (4) + kind (1) = 17 bytes before BSON body
        decode_bson_doc(&rest[17..])
    }
}

#[async_trait]
impl DatabaseDriver for MongoDbDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::MongoDb
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        let mut ping = Map::new();
        ping.insert("ping".into(), Value::Number(1.into()));
        ping.insert("$db".into(), Value::String(self.database.clone()));
        self.run_command(&ping).await?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        Ok(vec![SchemaInfo {
            name: self.database.clone(),
            tables: vec![],
            routines: vec![],
            sequences: vec![],
        }])
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let started = Instant::now();
        let trimmed = sql.trim().trim_end_matches(';');
        let mut cmd: Map<String, Value> = if trimmed.starts_with('{') {
            serde_json::from_str(trimmed)
                .map_err(|e| DbError::QueryFailed(format!("Invalid MongoDB JSON command: {e}")))?
        } else {
            let mut m = Map::new();
            m.insert("ping".into(), Value::Number(1.into()));
            m
        };
        cmd.entry("$db".to_string())
            .or_insert_with(|| Value::String(self.database.clone()));

        let reply = self.run_command(&cmd).await?;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        // If cursor.firstBatch exists, render each document as a JSON row
        if let Some(batch) = reply
            .pointer("/cursor/firstBatch")
            .and_then(Value::as_array)
        {
            let rows = batch
                .iter()
                .take(max_rows)
                .map(|doc| vec![CellValue::Json(doc.to_string().into())])
                .collect();
            return Ok(QueryResult {
                columns: vec![ColumnMeta {
                    name: "document".into(),
                    type_name: "JSON".into(),
                    nullable: Some(false),
                }],
                rows,
                rows_affected: None,
                elapsed_ms,
                truncated: false,
                messages: Vec::new(),
            });
        }

        Ok(QueryResult {
            columns: vec![ColumnMeta {
                name: "response".into(),
                type_name: "JSON".into(),
                nullable: Some(false),
            }],
            rows: vec![vec![CellValue::Json(reply.to_string().into())]],
            rows_affected: None,
            elapsed_ms,
            truncated: false,
            messages: Vec::new(),
        })
    }

    async fn preview_table(
        &self,
        _schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let cmd = format!(r#"{{"find":"{table}","limit":{limit}}}"#);
        self.execute_query(&cmd, limit).await
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(
                "MongoDB connection is read-only".into(),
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
    fn roundtrips_bson_documents() {
        let mut m = Map::new();
        m.insert("find".into(), Value::String("users".into()));
        m.insert("limit".into(), Value::Number(25.into()));
        m.insert("ok".into(), Value::Bool(true));
        let bytes = encode_bson_doc(&m);
        let decoded = decode_bson_doc(&bytes).expect("decode BSON");
        assert_eq!(decoded["find"], "users");
        assert_eq!(decoded["limit"], 25);
        assert_eq!(decoded["ok"], true);
    }
}

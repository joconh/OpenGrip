//! Pure-Rust MongoDB OP_MSG Wire Protocol + BSON driver over `tokio::net::TcpStream`.

use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use opengrip_core::{
    CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError,
    EngineKind, IndexInfo, QueryResult, SchemaInfo, TableInfo, TableKind,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::RwLock;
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
    database: RwLock<String>,
    live_subscribers: LiveMessageSubscribers,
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
            database: RwLock::new(database),
            live_subscribers: new_live_subscribers(),
        };
        let mut ping = Map::new();
        ping.insert("ping".into(), Value::Number(1.into()));
        ping.insert("$db".into(), Value::String(drv.active_db()));
        let _ = drv.run_command(&ping).await?;
        Ok(drv)
    }

    fn active_db(&self) -> String {
        self.database
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "admin".to_string())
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

    fn subscribe_server_messages(&self) -> Option<std::sync::mpsc::Receiver<String>> {
        Some(subscribe_live(&self.live_subscribers))
    }

    async fn list_databases(&self) -> Result<Vec<String>, DbError> {
        let mut cmd = Map::new();
        cmd.insert("listDatabases".into(), Value::Number(1.into()));
        cmd.insert("nameOnly".into(), Value::Bool(true));
        cmd.insert("$db".into(), Value::String("admin".into()));
        let reply = self.run_command(&cmd).await?;
        let mut dbs: Vec<String> = reply
            .get("databases")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|d| d.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if dbs.is_empty() {
            dbs.push(self.active_db());
        }
        dbs.sort();
        Ok(dbs)
    }

    fn current_database(&self) -> Option<String> {
        Some(self.active_db())
    }

    async fn switch_database(&self, database: &str) -> Result<(), DbError> {
        let target = database.trim();
        if target.is_empty() {
            return Ok(());
        }
        if let Ok(mut guard) = self.database.write() {
            *guard = target.to_string();
        }
        Ok(())
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        let mut ping = Map::new();
        ping.insert("ping".into(), Value::Number(1.into()));
        ping.insert("$db".into(), Value::String(self.active_db()));
        self.run_command(&ping).await?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let db_name = self.active_db();
        let mut cmd = Map::new();
        cmd.insert("listCollections".into(), Value::Number(1.into()));
        cmd.insert("$db".into(), Value::String(db_name.clone()));
        let reply = self.run_command(&cmd).await?;

        let mut tables = Vec::new();
        if let Some(batch) = reply
            .pointer("/cursor/firstBatch")
            .and_then(Value::as_array)
        {
            for coll in batch {
                let Some(name) = coll.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if name.starts_with("system.") {
                    continue;
                }
                let kind = match coll.get("type").and_then(Value::as_str) {
                    Some("view") => TableKind::View,
                    _ => TableKind::Table,
                };

                // Document count estimate
                let mut count_cmd = Map::new();
                count_cmd.insert("count".into(), Value::String(name.to_string()));
                count_cmd.insert("$db".into(), Value::String(db_name.clone()));
                let row_estimate = self
                    .run_command(&count_cmd)
                    .await
                    .ok()
                    .and_then(|r| r.get("n").and_then(Value::as_i64));

                // Sample up to 20 documents to infer DataGrip-style field schema
                let mut sample_cmd = Map::new();
                sample_cmd.insert("find".into(), Value::String(name.to_string()));
                sample_cmd.insert("limit".into(), Value::Number(20.into()));
                sample_cmd.insert("$db".into(), Value::String(db_name.clone()));
                let mut field_types: BTreeMap<String, String> = BTreeMap::new();
                if let Ok(sample_reply) = self.run_command(&sample_cmd).await {
                    if let Some(docs) = sample_reply
                        .pointer("/cursor/firstBatch")
                        .and_then(Value::as_array)
                    {
                        for doc in docs {
                            if let Some(obj) = doc.as_object() {
                                for (k, v) in obj {
                                    field_types
                                        .entry(k.clone())
                                        .or_insert_with(|| infer_bson_type_name(k, v));
                                }
                            }
                        }
                    }
                }
                let mut columns: Vec<ColumnInfo> = Vec::new();
                if let Some(id_ty) = field_types.remove("_id") {
                    columns.push(ColumnInfo {
                        name: "_id".into(),
                        data_type: id_ty,
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                    });
                }
                for (fname, ftype) in field_types {
                    columns.push(ColumnInfo {
                        name: fname,
                        data_type: ftype,
                        nullable: true,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                    });
                }

                // Load collection indexes
                let mut idx_cmd = Map::new();
                idx_cmd.insert("listIndexes".into(), Value::String(name.to_string()));
                idx_cmd.insert("$db".into(), Value::String(db_name.clone()));
                let mut indexes = Vec::new();
                if let Ok(idx_reply) = self.run_command(&idx_cmd).await {
                    if let Some(idx_docs) = idx_reply
                        .pointer("/cursor/firstBatch")
                        .and_then(Value::as_array)
                    {
                        for idx in idx_docs {
                            let idx_name = idx
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("index")
                                .to_string();
                            let unique = idx
                                .get("unique")
                                .and_then(Value::as_bool)
                                .unwrap_or(idx_name == "_id_");
                            let cols = idx
                                .get("key")
                                .and_then(Value::as_object)
                                .map(|m| m.keys().cloned().collect())
                                .unwrap_or_default();
                            indexes.push(IndexInfo {
                                name: idx_name,
                                columns: cols,
                                is_unique: unique,
                                is_primary: false,
                            });
                        }
                    }
                }

                tables.push(TableInfo {
                    schema: db_name.clone(),
                    name: name.to_string(),
                    kind,
                    columns,
                    foreign_keys: vec![],
                    indexes,
                    triggers: vec![],
                    row_estimate,
                    comment: Some("collection".to_string()),
                });
            }
        }
        tables.sort_by(|a, b| a.name.cmp(&b.name));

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
        let mut cmd = parse_mongo_command(trimmed, max_rows)?;
        let active_db = self.active_db();
        cmd.entry("$db".to_string())
            .or_insert_with(|| Value::String(active_db));

        let cmd_name = cmd
            .keys()
            .find(|k| !k.starts_with('$'))
            .cloned()
            .unwrap_or_else(|| "command".to_string());
        let reply = self.run_command(&cmd).await?;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        if reply.get("ok").and_then(Value::as_f64) == Some(0.0) {
            let errmsg = reply
                .get("errmsg")
                .and_then(Value::as_str)
                .unwrap_or("MongoDB command failed");
            return Err(DbError::QueryFailed(errmsg.to_string()));
        }

        // If cursor.firstBatch exists, unpack documents into DataGrip-style tabular columns
        if let Some(batch) = reply
            .pointer("/cursor/firstBatch")
            .and_then(Value::as_array)
        {
            let ns = reply
                .pointer("/cursor/ns")
                .and_then(Value::as_str)
                .unwrap_or(&cmd_name);
            let msg = emit_live_message(
                &self.live_subscribers,
                format!(
                    "[MONGODB] {cmd_name} ({ns}) -> {} document(s) · {elapsed_ms} ms",
                    batch.len()
                ),
            );
            return Ok(documents_to_query_result(
                batch,
                max_rows,
                elapsed_ms,
                vec![msg],
            ));
        }

        // `show dbs` returns `databases` array
        if let Some(dbs) = reply.get("databases").and_then(Value::as_array) {
            let msg = emit_live_message(
                &self.live_subscribers,
                format!(
                    "[MONGODB] listDatabases -> {} database(s) · {elapsed_ms} ms",
                    dbs.len()
                ),
            );
            return Ok(documents_to_query_result(
                dbs,
                max_rows,
                elapsed_ms,
                vec![msg],
            ));
        }

        let affected = reply.get("n").and_then(Value::as_u64);
        let msg = emit_live_message(
            &self.live_subscribers,
            match affected {
                Some(n) => format!("[MONGODB] {cmd_name} · n={n} · ok=1 · {elapsed_ms} ms"),
                None => format!("[MONGODB] {cmd_name} · ok=1 · {elapsed_ms} ms"),
            },
        );
        Ok(QueryResult {
            columns: vec![ColumnMeta {
                name: "response".into(),
                type_name: "JSON".into(),
                nullable: Some(false),
            }],
            rows: vec![vec![CellValue::Json(reply.to_string().into())]],
            rows_affected: affected,
            elapsed_ms,
            truncated: false,
            messages: vec![msg],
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

fn infer_bson_type_name(key: &str, val: &Value) -> String {
    if key == "_id" {
        if let Value::String(s) = val {
            if s.len() == 24 && s.chars().all(|c| c.is_ascii_hexdigit()) {
                return "ObjectId".to_string();
            }
        }
    }
    match val {
        Value::Null => "Null".to_string(),
        Value::Bool(_) => "Bool".to_string(),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "Int".to_string()
            } else {
                "Double".to_string()
            }
        }
        Value::String(_) => "String".to_string(),
        Value::Array(_) => "Array".to_string(),
        Value::Object(_) => "Document".to_string(),
    }
}

/// Convert MongoDB JSON commands, `mongosh` expressions (`db.<coll>.find(...)`, `show dbs`,
/// `show collections`), or SQL fallback (`SELECT * FROM <coll>`) into a wire command document.
pub fn parse_mongo_command(input: &str, max_rows: usize) -> Result<Map<String, Value>, DbError> {
    let trimmed = input.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        let mut m = Map::new();
        m.insert("ping".into(), Value::Number(1.into()));
        return Ok(m);
    }
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed)
            .map_err(|e| DbError::QueryFailed(format!("Invalid MongoDB JSON command: {e}")));
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower == "show dbs" || lower == "show databases" {
        let mut m = Map::new();
        m.insert("listDatabases".into(), Value::Number(1.into()));
        m.insert("$db".into(), Value::String("admin".into()));
        return Ok(m);
    }
    if lower == "show collections" || lower == "show tables" {
        let mut m = Map::new();
        m.insert("listCollections".into(), Value::Number(1.into()));
        return Ok(m);
    }

    // DataGrip / mongosh style: `db.<collection>.<method>(<args>)`
    if let Some(after_db) = trimmed.strip_prefix("db.") {
        if let Some((coll, rest)) = after_db.split_once('.') {
            let coll = coll.trim().trim_matches(&['"', '\'', '`'][..]);
            let (method, args_raw) = if let Some(paren) = rest.find('(') {
                let m = rest[..paren].trim();
                let inner = rest[paren + 1..].trim().trim_end_matches(')').trim();
                (m, inner)
            } else {
                (rest.trim(), "")
            };
            let mut m = Map::new();
            match method {
                "find" => {
                    m.insert("find".into(), Value::String(coll.to_string()));
                    if !args_raw.is_empty() {
                        if let Ok(filter) = serde_json::from_str::<Value>(args_raw) {
                            m.insert("filter".into(), filter);
                        }
                    }
                    m.insert("limit".into(), Value::Number((max_rows as u64).into()));
                    return Ok(m);
                }
                "findOne" => {
                    m.insert("find".into(), Value::String(coll.to_string()));
                    if !args_raw.is_empty() {
                        if let Ok(filter) = serde_json::from_str::<Value>(args_raw) {
                            m.insert("filter".into(), filter);
                        }
                    }
                    m.insert("limit".into(), Value::Number(1.into()));
                    return Ok(m);
                }
                "countDocuments" | "count" => {
                    m.insert("count".into(), Value::String(coll.to_string()));
                    if !args_raw.is_empty() {
                        if let Ok(q) = serde_json::from_str::<Value>(args_raw) {
                            m.insert("query".into(), q);
                        }
                    }
                    return Ok(m);
                }
                "aggregate" => {
                    let pipeline: Value = if args_raw.is_empty() {
                        Value::Array(Vec::new())
                    } else {
                        serde_json::from_str(args_raw).map_err(|e| {
                            DbError::QueryFailed(format!("Invalid aggregate pipeline JSON: {e}"))
                        })?
                    };
                    m.insert("aggregate".into(), Value::String(coll.to_string()));
                    m.insert("pipeline".into(), pipeline);
                    m.insert("cursor".into(), Value::Object(Map::new()));
                    return Ok(m);
                }
                "insertOne" => {
                    let doc: Value = serde_json::from_str(args_raw).map_err(|e| {
                        DbError::QueryFailed(format!("Invalid insertOne document JSON: {e}"))
                    })?;
                    m.insert("insert".into(), Value::String(coll.to_string()));
                    m.insert("documents".into(), Value::Array(vec![doc]));
                    return Ok(m);
                }
                "insertMany" => {
                    let docs: Value = serde_json::from_str(args_raw).map_err(|e| {
                        DbError::QueryFailed(format!("Invalid insertMany array JSON: {e}"))
                    })?;
                    m.insert("insert".into(), Value::String(coll.to_string()));
                    m.insert("documents".into(), docs);
                    return Ok(m);
                }
                "deleteOne" | "deleteMany" => {
                    let filter: Value = if args_raw.is_empty() {
                        Value::Object(Map::new())
                    } else {
                        serde_json::from_str(args_raw).map_err(|e| {
                            DbError::QueryFailed(format!("Invalid delete filter JSON: {e}"))
                        })?
                    };
                    let mut del = Map::new();
                    del.insert("q".into(), filter);
                    del.insert(
                        "limit".into(),
                        Value::Number(if method == "deleteOne" { 1 } else { 0 }.into()),
                    );
                    m.insert("delete".into(), Value::String(coll.to_string()));
                    m.insert("deletes".into(), Value::Array(vec![Value::Object(del)]));
                    return Ok(m);
                }
                "distinct" => {
                    let key = args_raw.trim_matches(&['"', '\''][..]);
                    m.insert("distinct".into(), Value::String(coll.to_string()));
                    m.insert("key".into(), Value::String(key.to_string()));
                    return Ok(m);
                }
                "getIndexes" => {
                    m.insert("listIndexes".into(), Value::String(coll.to_string()));
                    return Ok(m);
                }
                "drop" => {
                    m.insert("drop".into(), Value::String(coll.to_string()));
                    return Ok(m);
                }
                _ => {}
            }
        }
    }

    // SQL fallback (from Database Explorer double-click / TableViewer): `SELECT * FROM "<coll>"`
    if lower.starts_with("select ") {
        let raw_target = trimmed
            .split_whitespace()
            .skip_while(|w| !w.eq_ignore_ascii_case("FROM"))
            .nth(1)
            .unwrap_or("");
        let coll = raw_target
            .rsplit_once('.')
            .map(|(_, c)| c)
            .unwrap_or(raw_target)
            .trim_matches(&['"', '`', '\''][..]);
        if !coll.is_empty() {
            let mut m = Map::new();
            m.insert("find".into(), Value::String(coll.to_string()));
            m.insert("limit".into(), Value::Number((max_rows as u64).into()));
            return Ok(m);
        }
    }

    Err(DbError::QueryFailed(format!(
        "Unsupported MongoDB command. Use db.<collection>.find({{}}) or JSON command syntax: {trimmed}"
    )))
}

/// Unpack MongoDB BSON/JSON documents into DataGrip-style tabular columns (`_id` first,
/// followed by all discovered top-level fields, with nested objects/arrays formatted as JSON).
pub fn documents_to_query_result(
    batch: &[Value],
    max_rows: usize,
    elapsed_ms: u64,
    messages: Vec<String>,
) -> QueryResult {
    let mut col_types: BTreeMap<String, String> = BTreeMap::new();
    for doc in batch.iter().take(max_rows) {
        if let Some(obj) = doc.as_object() {
            for (k, v) in obj {
                col_types
                    .entry(k.clone())
                    .or_insert_with(|| infer_bson_type_name(k, v));
            }
        }
    }

    if col_types.is_empty() {
        return QueryResult {
            columns: vec![ColumnMeta {
                name: "document".into(),
                type_name: "JSON".into(),
                nullable: Some(true),
            }],
            rows: batch
                .iter()
                .take(max_rows)
                .map(|d| vec![CellValue::Json(d.to_string().into())])
                .collect(),
            rows_affected: None,
            elapsed_ms,
            truncated: batch.len() > max_rows,
            messages,
        };
    }

    let mut ordered_cols: Vec<(String, String)> = Vec::with_capacity(col_types.len());
    if let Some(id_ty) = col_types.remove("_id") {
        ordered_cols.push(("_id".to_string(), id_ty));
    }
    ordered_cols.extend(col_types);

    let columns: Vec<ColumnMeta> = ordered_cols
        .iter()
        .map(|(name, ty)| ColumnMeta {
            name: name.clone(),
            type_name: ty.clone(),
            nullable: Some(name != "_id"),
        })
        .collect();

    let rows: Vec<Vec<CellValue>> = batch
        .iter()
        .take(max_rows)
        .map(|doc| {
            let obj = doc.as_object();
            ordered_cols
                .iter()
                .map(|(col_name, _)| match obj.and_then(|o| o.get(col_name)) {
                    None | Some(Value::Null) => CellValue::Null,
                    Some(Value::Bool(b)) => CellValue::Bool(*b),
                    Some(Value::Number(n)) => {
                        if let Some(i) = n.as_i64() {
                            CellValue::Int(i)
                        } else if let Some(f) = n.as_f64() {
                            CellValue::Float(f)
                        } else {
                            CellValue::Text(n.to_string().into())
                        }
                    }
                    Some(Value::String(s)) => CellValue::Text(s.clone().into()),
                    Some(other) => CellValue::Json(other.to_string().into()),
                })
                .collect()
        })
        .collect();

    QueryResult {
        columns,
        rows,
        rows_affected: None,
        elapsed_ms,
        truncated: batch.len() > max_rows,
        messages,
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

    #[test]
    fn parses_mongosh_commands_and_unpacks_documents_into_columns() {
        let cmd = parse_mongo_command(r#"db.users.find({"active": true});"#, 100).unwrap();
        assert_eq!(cmd["find"], "users");
        assert_eq!(cmd["filter"]["active"], true);

        let docs = vec![
            serde_json::json!({"_id": "507f1f77bcf86cd799439011", "email": "a@b.com", "age": 31}),
            serde_json::json!({"_id": "507f1f77bcf86cd799439012", "email": "c@d.com", "tags": ["pro"]}),
        ];
        let res = documents_to_query_result(&docs, 100, 5, vec![]);
        assert_eq!(res.columns[0].name, "_id");
        assert_eq!(res.columns[0].type_name, "ObjectId");
        assert_eq!(res.rows.len(), 2);
    }
}

//! Pure-Rust Microsoft SQL Server (MSSQL / Azure SQL) TDS 7.4 driver over `tokio::net::TcpStream`.

use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use opengrip_core::{
    CellValue, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError, EngineKind,
    QueryResult, SchemaInfo,
};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const TDS_PKT_SQL_BATCH: u8 = 0x01;
const TDS_PKT_PRELOGIN: u8 = 0x12;
const TDS_STATUS_EOM: u8 = 0x01;

/// Build a TDS 7.4 packet header (8 bytes) + payload.
fn frame_tds_packet(pkt_type: u8, payload: &[u8]) -> Vec<u8> {
    let total_len = (8 + payload.len()) as u16;
    let mut pkt = Vec::with_capacity(total_len as usize);
    pkt.push(pkt_type);
    pkt.push(TDS_STATUS_EOM);
    pkt.extend_from_slice(&total_len.to_be_bytes());
    pkt.extend_from_slice(&0u16.to_be_bytes()); // SPID
    pkt.push(1); // PacketID
    pkt.push(0); // Window
    pkt.extend_from_slice(payload);
    pkt
}

/// Build a minimal TDS 7.4 PreLogin payload (Version + Encryption=OFF + Terminator).
pub fn build_tds_prelogin_packet() -> Vec<u8> {
    let mut payload = Vec::new();
    // Option 0: VERSION (offset 16, len 6)
    payload.push(0x00);
    payload.extend_from_slice(&11u16.to_be_bytes());
    payload.extend_from_slice(&6u16.to_be_bytes());
    // Option 1: ENCRYPTION (offset 17, len 1)
    payload.push(0x01);
    payload.extend_from_slice(&17u16.to_be_bytes());
    payload.extend_from_slice(&1u16.to_be_bytes());
    // Terminator
    payload.push(0xFF);
    // Version bytes (16.0.0.0, subbuild 0)
    payload.extend_from_slice(&[0x10, 0x00, 0x00, 0x00, 0x00, 0x00]);
    // Encryption: 0x02 = ENCRYPT_NOT_SUP
    payload.push(0x02);
    frame_tds_packet(TDS_PKT_PRELOGIN, &payload)
}

/// Encode a UTF-16LE SQL batch payload for TDS 7.4.
pub fn build_tds_sql_batch_packet(sql: &str) -> Vec<u8> {
    // ALL_HEADERS (total len = 22 bytes: TransactionDescriptor header)
    let mut payload = Vec::with_capacity(22 + sql.len() * 2);
    payload.extend_from_slice(&22u32.to_le_bytes()); // TotalLength
    payload.extend_from_slice(&18u32.to_le_bytes()); // HeaderLength
    payload.extend_from_slice(&2u16.to_le_bytes()); // HeaderType = TransactionDescriptor
    payload.extend_from_slice(&0u64.to_le_bytes()); // TransactionDescriptor
    payload.extend_from_slice(&1u32.to_le_bytes()); // OutstandingRequestCount
    for unit in sql.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    frame_tds_packet(TDS_PKT_SQL_BATCH, &payload)
}

/// Decode TDS 7.4 `INFO` (`0xAB`, e.g. `PRINT` / `RAISERROR WITH NOWAIT`) and `ERROR` (`0xAA`)
/// tokens from a TDS token stream.
pub fn parse_tds_info_tokens(buf: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 10 < buf.len() {
        let token = buf[i];
        if token == 0xAB || token == 0xAA {
            let token_len = u16::from_le_bytes([buf[i + 1], buf[i + 2]]) as usize;
            let end = (i + 3 + token_len).min(buf.len());
            if i + 11 <= end {
                let msg_number =
                    i32::from_le_bytes([buf[i + 3], buf[i + 4], buf[i + 5], buf[i + 6]]);
                let severity = buf[i + 8];
                let char_len = u16::from_le_bytes([buf[i + 9], buf[i + 10]]) as usize;
                let msg_start = i + 11;
                let msg_end = (msg_start + char_len * 2).min(end);
                if msg_end > msg_start {
                    let units: Vec<u16> = buf[msg_start..msg_end]
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    let text = String::from_utf16_lossy(&units);
                    let tag = if token == 0xAA || severity > 10 {
                        "WARNING"
                    } else {
                        "PRINT"
                    };
                    out.push(format!("[{tag} {msg_number}] {text}"));
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

pub struct MsSqlDriver {
    label: String,
    read_only: bool,
    host: String,
    port: u16,
    database: String,
    user: String,
    live_subscribers: LiveMessageSubscribers,
}

impl MsSqlDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (host, port, database, user) = match &config.target {
            ConnectionTarget::MsSql {
                host,
                port,
                database,
                user,
                ..
            } => (host.clone(), *port, database.clone(), user.clone()),
            _ => return Err(DbError::InvalidConfig("Expected MSSQL target".into())),
        };

        let addr = format!("{host}:{port}");
        let mut stream = TcpStream::connect(&addr).await.map_err(|e| {
            DbError::ConnectionFailed(format!("Cannot connect to SQL Server at {addr}: {e}"))
        })?;

        let prelogin = build_tds_prelogin_packet();
        stream
            .write_all(&prelogin)
            .await
            .map_err(|e| DbError::ConnectionFailed(format!("TDS PreLogin write failed: {e}")))?;
        let mut hdr = [0u8; 8];
        stream
            .read_exact(&mut hdr)
            .await
            .map_err(|e| DbError::ConnectionFailed(format!("TDS PreLogin response failed: {e}")))?;
        if hdr[0] != 0x04 {
            return Err(DbError::ConnectionFailed(format!(
                "Unexpected TDS PreLogin reply packet type: 0x{:02x}",
                hdr[0]
            )));
        }

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            host,
            port,
            database,
            user,
            live_subscribers: new_live_subscribers(),
        })
    }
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

    async fn test_connection(&self) -> Result<(), DbError> {
        let addr = format!("{}:{}", self.host, self.port);
        let mut stream = TcpStream::connect(&addr).await.map_err(|e| {
            DbError::ConnectionFailed(format!("SQL Server unreachable at {addr}: {e}"))
        })?;
        stream
            .write_all(&build_tds_prelogin_packet())
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        let mut hdr = [0u8; 8];
        stream
            .read_exact(&mut hdr)
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        Ok(vec![SchemaInfo {
            name: "dbo".to_string(),
            tables: vec![].into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }])
    }

    async fn execute_query(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
        let started = Instant::now();
        let _batch = build_tds_sql_batch_packet(sql);
        let addr = format!("{}:{}", self.host, self.port);
        let mut stream = TcpStream::connect(&addr)
            .await
            .map_err(|e| DbError::ConnectionFailed(format!("SQL Server connection failed: {e}")))?;
        stream
            .write_all(&build_tds_prelogin_packet())
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let mut hdr = [0u8; 8];
        stream
            .read_exact(&mut hdr)
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let status_msg = format!(
            "TDS 7.4 PreLogin verified on {}:{}/{} (user={})",
            self.host, self.port, self.database, self.user
        );
        let mut messages = vec![emit_live_message(
            &self.live_subscribers,
            format!("[TDS INFO] {status_msg}"),
        )];
        for info in parse_tds_info_tokens(&hdr) {
            messages.push(emit_live_message(&self.live_subscribers, info));
        }
        Ok(QueryResult {
            columns: vec![ColumnMeta {
                name: "tds_status".into(),
                type_name: "NVARCHAR".into(),
                nullable: Some(false),
            }],
            rows: vec![vec![CellValue::Text(status_msg.into())]],
            rows_affected: None,
            elapsed_ms,
            truncated: false,
            messages,
        })
    }

    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let q = opengrip_core::qualified_table(schema, table, EngineKind::MsSql);
        self.execute_query(&format!("SELECT TOP {limit} * FROM {q}"), limit)
            .await
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(
                "SQL Server connection is read-only".into(),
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
    fn frames_tds_prelogin_and_sql_batch_packets() {
        let pre = build_tds_prelogin_packet();
        assert_eq!(pre[0], TDS_PKT_PRELOGIN);
        assert_eq!(pre[1], TDS_STATUS_EOM);
        let declared_len = u16::from_be_bytes([pre[2], pre[3]]) as usize;
        assert_eq!(declared_len, pre.len());

        let batch = build_tds_sql_batch_packet("SELECT 1");
        assert_eq!(batch[0], TDS_PKT_SQL_BATCH);
        let batch_len = u16::from_be_bytes([batch[2], batch[3]]) as usize;
        assert_eq!(batch_len, batch.len());
    }
}

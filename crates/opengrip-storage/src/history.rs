use opengrip_core::EngineKind;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryHistoryEntry {
    pub id: i64,
    pub connection_id: Uuid,
    pub connection_name: String,
    pub engine: EngineKind,
    pub sql: String,
    pub elapsed_ms: u64,
    pub row_count: Option<u64>,
    pub succeeded: bool,
    pub error_message: Option<String>,
    pub executed_at: String,
}

#[derive(Debug, Clone)]
pub struct NewHistoryEntry {
    pub connection_id: Uuid,
    pub connection_name: String,
    pub engine: EngineKind,
    pub sql: String,
    pub elapsed_ms: u64,
    pub row_count: Option<u64>,
    pub succeeded: bool,
    pub error_message: Option<String>,
}

use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CellValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Decimal(Arc<str>),
    Text(Arc<str>),
    Json(Arc<str>),
    Timestamp(Arc<str>),
    Uuid(Arc<str>),
    Bytes(Arc<[u8]>),
}

impl CellValue {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn display_text(&self) -> String {
        match self {
            Self::Null => "NULL".to_string(),
            Self::Bool(b) => b.to_string(),
            Self::Int(i) => i.to_string(),
            Self::Float(f) => format!("{f}"),
            Self::Decimal(s)
            | Self::Text(s)
            | Self::Json(s)
            | Self::Timestamp(s)
            | Self::Uuid(s) => s.to_string(),
            Self::Bytes(b) => {
                if b.len() <= 24 {
                    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
                    format!("\\x{hex}")
                } else {
                    format!("<{} bytes>", b.len())
                }
            }
        }
    }

    pub fn to_json_value(&self) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(b) => serde_json::Value::Bool(*b),
            Self::Int(i) => serde_json::Value::Number((*i).into()),
            Self::Float(f) => serde_json::Number::from_f64(*f)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null),
            Self::Decimal(s) | Self::Text(s) | Self::Timestamp(s) | Self::Uuid(s) => {
                serde_json::Value::String(s.to_string())
            }
            Self::Json(s) => {
                serde_json::from_str(s).unwrap_or_else(|_| serde_json::Value::String(s.to_string()))
            }
            Self::Bytes(_) => serde_json::Value::String(self.display_text()),
        }
    }

    pub fn to_csv_field(&self) -> String {
        match self {
            Self::Null => String::new(),
            _ => {
                let raw = self.display_text();
                if raw.contains(',')
                    || raw.contains('"')
                    || raw.contains('\n')
                    || raw.contains('\r')
                {
                    format!("\"{}\"", raw.replace('"', "\"\""))
                } else {
                    raw
                }
            }
        }
    }
}

impl fmt::Display for CellValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_text())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnMeta {
    pub name: String,
    pub type_name: String,
    pub nullable: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<ColumnMeta>,
    pub rows: Vec<Vec<CellValue>>,
    pub rows_affected: Option<u64>,
    pub elapsed_ms: u64,
    pub truncated: bool,
    /// Server-emitted console messages / notices (e.g. PostgreSQL `RAISE NOTICE` / `WARNING` / `INFO`).
    #[serde(default)]
    pub messages: Vec<String>,
}

impl QueryResult {
    pub fn empty(elapsed_ms: u64) -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            rows_affected: None,
            elapsed_ms,
            truncated: false,
            messages: Vec::new(),
        }
    }

    pub fn command_ok(rows_affected: u64, elapsed_ms: u64) -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            rows_affected: Some(rows_affected),
            elapsed_ms,
            truncated: false,
            messages: Vec::new(),
        }
    }

    pub fn with_messages(mut self, messages: Vec<String>) -> Self {
        self.messages = messages;
        self
    }

    pub fn to_csv(&self) -> String {
        let mut out = String::new();
        let headers: Vec<String> = self
            .columns
            .iter()
            .map(|c| CellValue::Text(Arc::from(c.name.as_str())).to_csv_field())
            .collect();
        out.push_str(&headers.join(","));
        out.push('\n');

        for row in &self.rows {
            let fields: Vec<String> = row.iter().map(CellValue::to_csv_field).collect();
            out.push_str(&fields.join(","));
            out.push('\n');
        }
        out
    }

    pub fn to_json_pretty(&self) -> String {
        let items: Vec<serde_json::Value> = self
            .rows
            .iter()
            .map(|row| {
                let mut map = serde_json::Map::with_capacity(self.columns.len());
                for (col, val) in self.columns.iter().zip(row.iter()) {
                    map.insert(col.name.clone(), val.to_json_value());
                }
                serde_json::Value::Object(map)
            })
            .collect();
        serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_result_carries_server_messages() {
        let res =
            QueryResult::command_ok(0, 12).with_messages(vec!["[NOTICE] Value: 42".to_string()]);
        assert_eq!(res.messages, vec!["[NOTICE] Value: 42".to_string()]);
        assert_eq!(res.rows_affected, Some(0));
    }
}

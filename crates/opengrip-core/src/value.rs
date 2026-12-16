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

    /// Approximate display width clamped to `cap` without allocating large strings.
    pub fn display_len_capped(&self, cap: usize) -> usize {
        match self {
            Self::Null => 4.min(cap),
            Self::Bool(true) => 4.min(cap),
            Self::Bool(false) => 5.min(cap),
            Self::Int(i) => {
                let mut n = i.unsigned_abs();
                let mut digits = if *i < 0 { 1 } else { 0 };
                loop {
                    digits += 1;
                    n /= 10;
                    if n == 0 {
                        break;
                    }
                }
                digits.min(cap)
            }
            Self::Float(f) => format!("{f}").len().min(cap),
            Self::Decimal(s)
            | Self::Text(s)
            | Self::Json(s)
            | Self::Timestamp(s)
            | Self::Uuid(s) => s.len().min(cap),
            Self::Bytes(b) => {
                if b.len() <= 24 {
                    (2 + b.len() * 2).min(cap)
                } else {
                    18.min(cap)
                }
            }
        }
    }

    /// Bounded single-line preview suitable for virtualized grid cells so multi-megabyte
    /// `Text` / `Json` values do not allocate or shape megabytes on every paint frame.
    pub fn grid_preview(&self, max_chars: usize) -> String {
        match self {
            Self::Decimal(s)
            | Self::Text(s)
            | Self::Json(s)
            | Self::Timestamp(s)
            | Self::Uuid(s) => {
                let cap = max_chars.max(1);
                let mut out = String::with_capacity(s.len().min(cap + 4));
                let mut count = 0usize;
                let mut truncated = false;
                for ch in s.chars() {
                    if count >= cap {
                        truncated = true;
                        break;
                    }
                    match ch {
                        '\n' | '\r' | '\t' => out.push(' '),
                        c => out.push(c),
                    }
                    count += 1;
                }
                if truncated {
                    out.push('…');
                }
                out
            }
            _ => self.display_text(),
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
        assert_eq!(res.elapsed_ms, 12);
    }

    #[test]
    fn cell_value_is_null_display_and_display_text_all_variants() {
        let bytes_0 = CellValue::Bytes(Arc::from(&[][..]));
        let bytes_24 = CellValue::Bytes(Arc::from(&[0xab_u8; 24][..]));
        let bytes_25 = CellValue::Bytes(Arc::from(&[0xcd_u8; 25][..]));
        let bytes_small = CellValue::Bytes(Arc::from(&[0x00_u8, 0x0f, 0xff][..]));

        let cases: Vec<(CellValue, bool, String)> = vec![
            (CellValue::Null, true, "NULL".to_string()),
            (CellValue::Bool(true), false, "true".to_string()),
            (CellValue::Bool(false), false, "false".to_string()),
            (CellValue::Int(-42), false, "-42".to_string()),
            (CellValue::Float(3.5), false, "3.5".to_string()),
            (
                CellValue::Decimal(Arc::from("12345.6789")),
                false,
                "12345.6789".to_string(),
            ),
            (
                CellValue::Text(Arc::from("hello")),
                false,
                "hello".to_string(),
            ),
            (
                CellValue::Json(Arc::from("{\"a\":1}")),
                false,
                "{\"a\":1}".to_string(),
            ),
            (
                CellValue::Timestamp(Arc::from("2026-05-14 10:20:30")),
                false,
                "2026-05-14 10:20:30".to_string(),
            ),
            (
                CellValue::Uuid(Arc::from("550e8400-e29b-41d4-a716-446655440000")),
                false,
                "550e8400-e29b-41d4-a716-446655440000".to_string(),
            ),
            (bytes_0, false, "\\x".to_string()),
            (bytes_small, false, "\\x000fff".to_string()),
            (bytes_24, false, format!("\\x{}", "ab".repeat(24))),
            (bytes_25, false, "<25 bytes>".to_string()),
        ];

        for (val, expect_null, expected) in cases {
            assert_eq!(val.is_null(), expect_null);
            assert_eq!(val.display_text(), expected);
            assert_eq!(format!("{val}"), expected);
        }
    }

    #[test]
    fn cell_value_to_json_value_covers_all_variants_and_edge_cases() {
        assert_eq!(CellValue::Null.to_json_value(), serde_json::Value::Null);
        assert_eq!(
            CellValue::Bool(true).to_json_value(),
            serde_json::Value::Bool(true)
        );
        assert_eq!(CellValue::Int(99).to_json_value(), serde_json::json!(99));
        assert_eq!(
            CellValue::Float(2.5).to_json_value(),
            serde_json::json!(2.5)
        );
        assert_eq!(
            CellValue::Float(f64::NAN).to_json_value(),
            serde_json::Value::Null
        );
        assert_eq!(
            CellValue::Float(f64::INFINITY).to_json_value(),
            serde_json::Value::Null
        );
        assert_eq!(
            CellValue::Float(f64::NEG_INFINITY).to_json_value(),
            serde_json::Value::Null
        );
        assert_eq!(
            CellValue::Decimal(Arc::from("10.00")).to_json_value(),
            serde_json::json!("10.00")
        );
        assert_eq!(
            CellValue::Text(Arc::from("abc")).to_json_value(),
            serde_json::json!("abc")
        );
        assert_eq!(
            CellValue::Timestamp(Arc::from("2026-01-01T00:00:00Z")).to_json_value(),
            serde_json::json!("2026-01-01T00:00:00Z")
        );
        assert_eq!(
            CellValue::Uuid(Arc::from("550e8400-e29b-41d4-a716-446655440000")).to_json_value(),
            serde_json::json!("550e8400-e29b-41d4-a716-446655440000")
        );
        // Valid JSON string is parsed into structured JSON value
        assert_eq!(
            CellValue::Json(Arc::from("{\"k\":[1,true]}")).to_json_value(),
            serde_json::json!({"k": [1, true]})
        );
        // Malformed JSON string falls back to Value::String
        assert_eq!(
            CellValue::Json(Arc::from("{not valid json")).to_json_value(),
            serde_json::Value::String("{not valid json".to_string())
        );
        // Bytes serialize as display_text string
        assert_eq!(
            CellValue::Bytes(Arc::from(&[0xde_u8, 0xad][..])).to_json_value(),
            serde_json::json!("\\xdead")
        );
        assert_eq!(
            CellValue::Bytes(Arc::from(&[0u8; 25][..])).to_json_value(),
            serde_json::json!("<25 bytes>")
        );
    }

    #[test]
    fn cell_value_to_csv_field_escaping() {
        assert_eq!(CellValue::Null.to_csv_field(), "");
        assert_eq!(CellValue::Int(7).to_csv_field(), "7");
        assert_eq!(CellValue::Text(Arc::from("plain")).to_csv_field(), "plain");
        assert_eq!(CellValue::Text(Arc::from("a,b")).to_csv_field(), "\"a,b\"");
        assert_eq!(
            CellValue::Text(Arc::from("say \"hi\"")).to_csv_field(),
            "\"say \"\"hi\"\"\""
        );
        assert_eq!(
            CellValue::Text(Arc::from("line1\nline2")).to_csv_field(),
            "\"line1\nline2\""
        );
        assert_eq!(
            CellValue::Text(Arc::from("line1\r\nline2")).to_csv_field(),
            "\"line1\r\nline2\""
        );
        assert_eq!(
            CellValue::Text(Arc::from("line1\rline2")).to_csv_field(),
            "\"line1\rline2\""
        );
    }

    #[test]
    fn query_result_empty_to_csv_to_json_pretty_and_serde() {
        let empty = QueryResult::empty(7);
        assert!(empty.columns.is_empty());
        assert!(empty.rows.is_empty());
        assert_eq!(empty.rows_affected, None);
        assert_eq!(empty.elapsed_ms, 7);
        assert!(!empty.truncated);
        assert!(empty.messages.is_empty());
        assert_eq!(empty.to_json_pretty(), "[]");
        assert_eq!(empty.to_csv(), "\n");

        let res = QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id,num".to_string(),
                    type_name: "int4".to_string(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "note \"raw\"".to_string(),
                    type_name: "text".to_string(),
                    nullable: Some(true),
                },
                ColumnMeta {
                    name: "flag".to_string(),
                    type_name: "bool".to_string(),
                    nullable: None,
                },
            ],
            rows: vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Text(Arc::from("a, \"b\"\nc")),
                    CellValue::Bool(true),
                ],
                // Shorter row than columns to verify zip behavior
                vec![CellValue::Null, CellValue::Float(1.5)],
                // Longer row than columns
                vec![
                    CellValue::Int(3),
                    CellValue::Bytes(Arc::from(&[0x01_u8, 0x02][..])),
                    CellValue::Bool(false),
                    CellValue::Text(Arc::from("extra")),
                ],
            ],
            rows_affected: None,
            elapsed_ms: 15,
            truncated: true,
            messages: vec!["ok".to_string()],
        };

        let csv = res.to_csv();
        assert_eq!(
            csv,
            "\"id,num\",\"note \"\"raw\"\"\",flag\n1,\"a, \"\"b\"\"\nc\",true\n,1.5\n3,\\x0102,false,extra\n"
        );

        let json: serde_json::Value = serde_json::from_str(&res.to_json_pretty()).unwrap();
        let arr = json.as_array().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0]["id,num"], 1);
        assert_eq!(arr[0]["flag"], true);
        // Second row only had 2 cells so third column is omitted
        assert_eq!(arr[1].as_object().unwrap().len(), 2);
        assert_eq!(arr[1]["id,num"], serde_json::Value::Null);
        assert_eq!(arr[1]["note \"raw\""], 1.5);
        // Third row had extra 4th cell which zip ignores
        assert_eq!(arr[2].as_object().unwrap().len(), 3);
        assert_eq!(arr[2]["note \"raw\""], "\\x0102");

        // Serde round-trip with missing `messages` field uses #[serde(default)]
        let raw_json = r#"{
            "columns": [{"name":"x","type_name":"int","nullable":false}],
            "rows": [[{"Int": 5}]],
            "rows_affected": null,
            "elapsed_ms": 3,
            "truncated": false
        }"#;
        let parsed: QueryResult = serde_json::from_str(raw_json).unwrap();
        assert!(parsed.messages.is_empty());
        assert_eq!(parsed.columns.len(), 1);
        assert_eq!(parsed.rows, vec![vec![CellValue::Int(5)]]);
        let round_trip: QueryResult =
            serde_json::from_str(&serde_json::to_string(&res).unwrap()).unwrap();
        assert_eq!(round_trip.messages, vec!["ok".to_string()]);
        assert_eq!(round_trip.columns, res.columns);
        assert_eq!(round_trip.rows, res.rows);
    }

    #[test]
    fn grid_preview_and_display_len_capped_handle_large_cells_without_full_copy() {
        let huge = CellValue::Text(Arc::from(format!("line1\nline2\t{}", "x".repeat(100_000))));
        assert_eq!(huge.display_len_capped(36), 36);
        let preview = huge.grid_preview(32);
        assert!(preview.starts_with("line1 line2 "));
        assert!(preview.ends_with('…'));
        assert_eq!(preview.chars().count(), 33);

        assert_eq!(CellValue::Null.display_len_capped(36), 4);
        assert_eq!(CellValue::Int(-12345).display_len_capped(36), 6);
        assert_eq!(CellValue::Bool(false).display_len_capped(36), 5);
        assert_eq!(
            CellValue::Bytes(Arc::from(vec![0u8; 4])).display_len_capped(36),
            10
        );
    }
}

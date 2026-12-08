//! BSON documents to the results grid.

use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{Bson, Document};
use opengrip_core::{CellValue, ColumnMeta, QueryResult};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) fn type_name(value: &Bson) -> &'static str {
    match value {
        Bson::Double(_) => "Double",
        Bson::String(_) => "String",
        Bson::Array(_) => "Array",
        Bson::Document(_) => "Document",
        Bson::Boolean(_) => "Bool",
        Bson::Null => "Null",
        Bson::Int32(_) | Bson::Int64(_) => "Int",
        Bson::ObjectId(_) => "ObjectId",
        Bson::DateTime(_) => "Date",
        Bson::Decimal128(_) => "Decimal",
        Bson::Binary(b) if b.subtype == BinarySubtype::Uuid => "UUID",
        Bson::Binary(_) => "Binary",
        Bson::Timestamp(_) => "Timestamp",
        Bson::RegularExpression(_) => "Regex",
        _ => "Other",
    }
}

/// Relaxed Extended JSON, so nested dates and ids stay recognizable.
pub(super) fn json(value: &Bson) -> Arc<str> {
    value.clone().into_relaxed_extjson().to_string().into()
}

fn uuid(bytes: &[u8]) -> Option<String> {
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    (hex.len() == 32).then(|| {
        format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        )
    })
}

fn cell(value: &Bson) -> CellValue {
    match value {
        Bson::Null | Bson::Undefined => CellValue::Null,
        Bson::Boolean(b) => CellValue::Bool(*b),
        Bson::Int32(n) => CellValue::Int((*n).into()),
        Bson::Int64(n) => CellValue::Int(*n),
        Bson::Double(n) => CellValue::Float(*n),
        Bson::String(s) | Bson::Symbol(s) => CellValue::Text(s.as_str().into()),
        Bson::ObjectId(id) => CellValue::Text(id.to_hex().into()),
        Bson::DateTime(at) => match at.try_to_rfc3339_string() {
            Ok(text) => CellValue::Timestamp(text.into()),
            Err(_) => CellValue::Int(at.timestamp_millis()),
        },
        Bson::Decimal128(n) => CellValue::Decimal(n.to_string().into()),
        Bson::Binary(binary) => match uuid(&binary.bytes) {
            Some(id) if binary.subtype == BinarySubtype::Uuid => CellValue::Uuid(id.into()),
            _ => CellValue::Bytes(binary.bytes.as_slice().into()),
        },
        other => CellValue::Json(json(other)),
    }
}

/// One column per top-level field found in any document, `_id` first.
pub(super) fn documents_to_result(
    documents: &[Document],
    elapsed_ms: u64,
    messages: Vec<String>,
) -> QueryResult {
    let mut types: BTreeMap<&str, &'static str> = BTreeMap::new();
    for document in documents {
        for (key, value) in document {
            types
                .entry(key.as_str())
                .or_insert_with(|| type_name(value));
        }
    }
    let id = types.remove("_id").map(|ty| ("_id", ty));
    let fields: Vec<(&str, &str)> = id.into_iter().chain(types).collect();

    QueryResult {
        columns: fields
            .iter()
            .map(|(name, type_name)| ColumnMeta {
                name: name.to_string(),
                type_name: type_name.to_string(),
                nullable: Some(*name != "_id"),
            })
            .collect(),
        rows: documents
            .iter()
            .map(|document| {
                fields
                    .iter()
                    .map(|(name, _)| document.get(name).map_or(CellValue::Null, cell))
                    .collect()
            })
            .collect(),
        rows_affected: None,
        elapsed_ms,
        truncated: false,
        messages,
    }
}

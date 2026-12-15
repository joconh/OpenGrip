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

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{Binary, DateTime, Decimal128, Regex, Timestamp, doc, oid::ObjectId};
    use std::str::FromStr;

    #[test]
    fn type_name_and_cell_cover_all_bson_variants() {
        let oid = ObjectId::parse_str("507f1f77bcf86cd799439011").unwrap();
        let dt = DateTime::from_millis(1_700_000_000_000);
        let dec = Decimal128::from_str("123.45").unwrap();
        let uuid_bytes = vec![
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54,
            0x32, 0x10,
        ];
        let uuid_bin = Bson::Binary(Binary {
            subtype: BinarySubtype::Uuid,
            bytes: uuid_bytes,
        });
        let short_uuid_bin = Bson::Binary(Binary {
            subtype: BinarySubtype::Uuid,
            bytes: vec![1, 2, 3],
        });
        let raw_bin = Bson::Binary(Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![0xde, 0xad],
        });
        let regex = Bson::RegularExpression(Regex {
            pattern: mongodb::bson::raw::CString::try_from("^foo".to_string()).unwrap(),
            options: mongodb::bson::raw::CString::try_from("i".to_string()).unwrap(),
        });
        let ts = Bson::Timestamp(Timestamp {
            time: 100,
            increment: 2,
        });

        assert_eq!(type_name(&Bson::Double(1.5)), "Double");
        assert_eq!(type_name(&Bson::String("s".into())), "String");
        assert_eq!(type_name(&Bson::Array(vec![])), "Array");
        assert_eq!(type_name(&Bson::Document(doc! {})), "Document");
        assert_eq!(type_name(&Bson::Boolean(true)), "Bool");
        assert_eq!(type_name(&Bson::Null), "Null");
        assert_eq!(type_name(&Bson::Int32(1)), "Int");
        assert_eq!(type_name(&Bson::Int64(2)), "Int");
        assert_eq!(type_name(&Bson::ObjectId(oid)), "ObjectId");
        assert_eq!(type_name(&Bson::DateTime(dt)), "Date");
        assert_eq!(type_name(&Bson::Decimal128(dec)), "Decimal");
        assert_eq!(type_name(&uuid_bin), "UUID");
        assert_eq!(type_name(&raw_bin), "Binary");
        assert_eq!(type_name(&ts), "Timestamp");
        assert_eq!(type_name(&regex), "Regex");
        assert_eq!(type_name(&Bson::Undefined), "Other");

        assert_eq!(cell(&Bson::Null), CellValue::Null);
        assert_eq!(cell(&Bson::Undefined), CellValue::Null);
        assert_eq!(cell(&Bson::Boolean(false)), CellValue::Bool(false));
        assert_eq!(cell(&Bson::Int32(7)), CellValue::Int(7));
        assert_eq!(cell(&Bson::Int64(-99)), CellValue::Int(-99));
        assert_eq!(cell(&Bson::Double(2.5)), CellValue::Float(2.5));
        assert_eq!(
            cell(&Bson::String("hi".into())),
            CellValue::Text("hi".into())
        );
        assert_eq!(
            cell(&Bson::Symbol("sym".into())),
            CellValue::Text("sym".into())
        );
        assert_eq!(
            cell(&Bson::ObjectId(oid)),
            CellValue::Text("507f1f77bcf86cd799439011".into())
        );
        assert!(matches!(cell(&Bson::DateTime(dt)), CellValue::Timestamp(_)));
        assert_eq!(
            cell(&Bson::Decimal128(dec)),
            CellValue::Decimal("123.45".into())
        );
        assert_eq!(
            cell(&uuid_bin),
            CellValue::Uuid("01234567-89ab-cdef-fedc-ba9876543210".into())
        );
        // UUID binary with wrong length falls back to Bytes
        assert_eq!(
            cell(&short_uuid_bin),
            CellValue::Bytes(vec![1, 2, 3].as_slice().into())
        );
        assert_eq!(
            cell(&raw_bin),
            CellValue::Bytes(vec![0xde, 0xad].as_slice().into())
        );
        assert!(matches!(
            cell(&Bson::Array(vec![Bson::Int32(1)])),
            CellValue::Json(_)
        ));
        assert!(matches!(
            cell(&Bson::Document(doc! { "k": 1 })),
            CellValue::Json(_)
        ));
        assert!(matches!(cell(&ts), CellValue::Json(_)));
        assert!(matches!(cell(&regex), CellValue::Json(_)));

        assert_eq!(uuid(&[0; 15]), None);
        assert!(uuid(&[0; 16]).is_some());
    }

    #[test]
    fn documents_to_result_pins_id_first_and_handles_heterogeneous_and_empty_docs() {
        let empty = documents_to_result(&[], 4, vec!["ok".into()]);
        assert!(empty.columns.is_empty());
        assert!(empty.rows.is_empty());
        assert_eq!(empty.elapsed_ms, 4);
        assert_eq!(empty.messages, vec!["ok"]);

        let docs = vec![
            doc! { "zeta": "last", "_id": 1_i32, "alpha": true },
            doc! { "beta": 3.5_f64, "_id": 2_i32 },
        ];
        let res = documents_to_result(&docs, 12, vec![]);
        let col_names: Vec<_> = res.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(col_names, ["_id", "alpha", "beta", "zeta"]);
        assert_eq!(res.columns[0].nullable, Some(false));
        assert_eq!(res.columns[1].nullable, Some(true));
        assert_eq!(res.rows.len(), 2);
        // Row 0: _id=1, alpha=true, beta=Null, zeta="last"
        assert_eq!(
            res.rows[0],
            vec![
                CellValue::Int(1),
                CellValue::Bool(true),
                CellValue::Null,
                CellValue::Text("last".into()),
            ]
        );
        // Row 1: _id=2, alpha=Null, beta=3.5, zeta=Null
        assert_eq!(
            res.rows[1],
            vec![
                CellValue::Int(2),
                CellValue::Null,
                CellValue::Float(3.5),
                CellValue::Null,
            ]
        );
    }
}

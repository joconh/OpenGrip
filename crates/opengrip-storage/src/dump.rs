use anyhow::{Result, anyhow};
use opengrip_core::{
    CellValue, EngineKind, QueryResult, TableInfo, parse_csv, qualified_table, quote_ident_for,
    sql_literal,
};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct NativeDumpTools {
    pub pg_dump: bool,
    pub pg_restore: bool,
    pub mysqldump: bool,
    pub sqlite3: bool,
}

pub fn detect_native_dump_tools() -> NativeDumpTools {
    let has = |bin: &str| {
        std::process::Command::new("which")
            .arg(bin)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    NativeDumpTools {
        pg_dump: has("pg_dump"),
        pg_restore: has("pg_restore"),
        mysqldump: has("mysqldump"),
        sqlite3: has("sqlite3"),
    }
}

/// Build a portable pure-Rust SQL dump (`CREATE TABLE` + `INSERT INTO`) from table definitions and sampled rows.
pub fn build_sql_dump(
    tables_with_data: &[(TableInfo, String, QueryResult)],
    engine: EngineKind,
) -> String {
    // A bare `BEGIN` opens a block, not a transaction, in T-SQL.
    let (begin, commit) = match engine {
        EngineKind::MsSql => ("BEGIN TRANSACTION;", "COMMIT TRANSACTION;"),
        _ => ("BEGIN;", "COMMIT;"),
    };
    let mut out = String::new();
    out.push_str(&format!(
        "-- OpenGrip SQL Dump ({})\n-- Tables exported: {}\n\n{begin}\n\n",
        engine.display_name(),
        tables_with_data.len()
    ));

    for (table, ddl, data) in tables_with_data {
        out.push_str(&format!("-- Table: {}\n", table.qualified_name()));
        out.push_str(ddl.trim());
        if !ddl.trim().ends_with(';') {
            out.push(';');
        }
        out.push_str("\n\n");

        if !data.rows.is_empty() && !data.columns.is_empty() {
            let qtable = qualified_table(&table.schema, &table.name, engine);
            let cols: Vec<String> = data
                .columns
                .iter()
                .map(|c| quote_ident_for(&c.name, engine))
                .collect();
            let col_list = cols.join(", ");
            for row in &data.rows {
                let vals: Vec<String> = row.iter().map(|v| sql_literal(v, engine)).collect();
                out.push_str(&format!(
                    "INSERT INTO {qtable} ({col_list}) VALUES ({});\n",
                    vals.join(", ")
                ));
            }
            out.push('\n');
        }
    }

    out.push_str(commit);
    out.push('\n');
    out
}

/// Parsed tabular dataset from CSV, TSV, JSON array, or JSONL for the Multi-Format Import Wizard.
#[derive(Debug, Clone)]
pub struct ParsedImportData {
    pub source_format: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

pub fn parse_import_file(path: &Path) -> Result<ParsedImportData> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "xlsx" {
        return crate::xlsx::parse_xlsx_file(path);
    }
    let raw = std::fs::read_to_string(path)?;
    match ext.as_str() {
        "json" => parse_json_array_import(&raw),
        "jsonl" | "ndjson" => parse_jsonl_import(&raw),
        "tsv" => {
            let lines: Vec<Vec<String>> = raw
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.split('\t').map(|s| s.to_string()).collect())
                .collect();
            if lines.len() < 2 {
                return Err(anyhow!(
                    "TSV file needs a header row and at least one data row"
                ));
            }
            Ok(ParsedImportData {
                source_format: "TSV".to_string(),
                headers: lines[0].clone(),
                rows: lines[1..].to_vec(),
            })
        }
        _ => {
            let (headers, rows) = parse_csv(&raw).map_err(|e| anyhow!(e))?;
            if headers.is_empty() || rows.is_empty() {
                return Err(anyhow!("CSV file has no headers or rows"));
            }
            Ok(ParsedImportData {
                source_format: "CSV".to_string(),
                headers,
                rows,
            })
        }
    }
}

fn parse_json_array_import(raw: &str) -> Result<ParsedImportData> {
    let val: serde_json::Value = serde_json::from_str(raw)?;
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow!("JSON import expects an array of objects: [{{...}}, ...]"))?;
    objects_to_import_data("JSON", arr)
}

fn parse_jsonl_import(raw: &str) -> Result<ParsedImportData> {
    let mut objs = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        objs.push(serde_json::from_str::<serde_json::Value>(trimmed)?);
    }
    objects_to_import_data("JSONL", &objs)
}

fn objects_to_import_data(fmt: &str, objs: &[serde_json::Value]) -> Result<ParsedImportData> {
    if objs.is_empty() {
        return Err(anyhow!("{fmt} file contains no records"));
    }
    let mut key_set = BTreeSet::new();
    for item in objs {
        if let Some(map) = item.as_object() {
            for k in map.keys() {
                key_set.insert(k.clone());
            }
        }
    }
    let headers: Vec<String> = key_set.into_iter().collect();
    if headers.is_empty() {
        return Err(anyhow!("{fmt} records must be JSON objects"));
    }
    let mut rows = Vec::with_capacity(objs.len());
    for item in objs {
        let map = item.as_object();
        let row = headers
            .iter()
            .map(|h| match map.and_then(|m| m.get(h)) {
                None | Some(serde_json::Value::Null) => String::new(),
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
            })
            .collect();
        rows.push(row);
    }
    Ok(ParsedImportData {
        source_format: fmt.to_string(),
        headers,
        rows,
    })
}

/// Generate a `CREATE TABLE` statement inferred from import headers and sample rows.
pub fn infer_create_table_sql(
    schema: &str,
    table_name: &str,
    data: &ParsedImportData,
    engine: EngineKind,
) -> String {
    let qtable = qualified_table(schema, table_name, engine);
    let col_defs: Vec<String> = data
        .headers
        .iter()
        .enumerate()
        .map(|(ix, col)| {
            let mut all_int = true;
            let mut all_float = true;
            let mut saw_any = false;
            for r in data.rows.iter().take(50) {
                if let Some(v) = r.get(ix) {
                    let t = v.trim();
                    if t.is_empty() {
                        continue;
                    }
                    saw_any = true;
                    if t.parse::<i64>().is_err() {
                        all_int = false;
                    }
                    if t.parse::<f64>().is_err() {
                        all_float = false;
                    }
                }
            }
            let ty = if saw_any && all_int {
                "INTEGER"
            } else if saw_any && all_float {
                "DOUBLE PRECISION"
            } else if engine == EngineKind::MsSql {
                // `TEXT` is deprecated there and not Unicode.
                "NVARCHAR(MAX)"
            } else {
                "TEXT"
            };
            format!("    {} {ty}", quote_ident_for(col, engine))
        })
        .collect();
    format!("CREATE TABLE {qtable} (\n{}\n);", col_defs.join(",\n"))
}

/// Generate transactional `INSERT` statements from parsed multi-format import data.
pub fn build_import_inserts(
    schema: &str,
    table_name: &str,
    data: &ParsedImportData,
    engine: EngineKind,
) -> Vec<String> {
    let qtable = qualified_table(schema, table_name, engine);
    let qcols: Vec<String> = data
        .headers
        .iter()
        .map(|h| quote_ident_for(h, engine))
        .collect();
    let col_csv = qcols.join(", ");
    data.rows
        .iter()
        .map(|row| {
            let vals: Vec<String> = data
                .headers
                .iter()
                .enumerate()
                .map(|(ix, _)| {
                    let raw = row.get(ix).map(String::as_str).unwrap_or("").trim();
                    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
                        "NULL".to_string()
                    } else if let Ok(i) = raw.parse::<i64>() {
                        sql_literal(&CellValue::Int(i), engine)
                    } else if let Ok(f) = raw.parse::<f64>() {
                        sql_literal(&CellValue::Float(f), engine)
                    } else {
                        sql_literal(&CellValue::Text(raw.into()), engine)
                    }
                })
                .collect();
            format!(
                "INSERT INTO {qtable} ({col_csv}) VALUES ({});",
                vals.join(", ")
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_infers_create_table_and_inserts() {
        let tmp = std::env::temp_dir().join(format!("opengrip-imp-{}.json", uuid::Uuid::new_v4()));
        std::fs::write(
            &tmp,
            r#"[{"id":1,"name":"Elena","score":98.5},{"id":2,"name":"Marcus","score":91.0}]"#,
        )
        .unwrap();

        let parsed = parse_import_file(&tmp).unwrap();
        assert_eq!(parsed.source_format, "JSON");
        assert_eq!(parsed.rows.len(), 2);
        let ddl = infer_create_table_sql("public", "scores", &parsed, EngineKind::Postgres);
        assert!(ddl.contains("\"id\" INTEGER"));
        assert!(ddl.contains("\"score\" DOUBLE PRECISION"));
        assert!(ddl.contains("\"name\" TEXT"));

        let inserts = build_import_inserts("public", "scores", &parsed, EngineKind::Postgres);
        assert_eq!(inserts.len(), 2);
        assert!(inserts[0].contains("INSERT INTO \"public\".\"scores\""));

        let _ = std::fs::remove_file(&tmp);
    }
}

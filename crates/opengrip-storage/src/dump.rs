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
    use opengrip_core::{ColumnMeta, TableKind};

    fn make_table(schema: &str, name: &str) -> TableInfo {
        TableInfo {
            schema: schema.into(),
            name: name.into(),
            kind: TableKind::Table,
            columns: vec![],
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        }
    }

    fn make_col(name: &str) -> ColumnMeta {
        ColumnMeta {
            name: name.into(),
            type_name: "TEXT".into(),
            nullable: Some(true),
        }
    }

    #[test]
    fn parses_json_and_infers_create_table_and_inserts() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join("imp.json");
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
    }

    #[test]
    fn build_sql_dump_handles_dialects_semicolons_empty_and_multi_tables() {
        let t1 = make_table("public", "users");
        let t2 = make_table("public", "empty_logs");
        let res1 = QueryResult {
            columns: vec![make_col("id"), make_col("name")],
            rows: vec![vec![CellValue::Int(1), CellValue::Text("Alice".into())]],
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: vec![],
        };
        let res_empty = QueryResult {
            columns: vec![make_col("id")],
            rows: vec![],
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: vec![],
        };

        let tables = vec![
            (
                t1.clone(),
                "CREATE TABLE users (id INT, name TEXT)".to_string(),
                res1.clone(),
            ),
            (
                t2.clone(),
                "CREATE TABLE empty_logs (id INT);".to_string(),
                res_empty.clone(),
            ),
        ];

        // Postgres: BEGIN; / COMMIT;, DDL semicolon added only when missing, no INSERT for empty table
        let pg_dump = build_sql_dump(&tables, EngineKind::Postgres);
        assert!(pg_dump.contains("BEGIN;\n"));
        assert!(pg_dump.ends_with("COMMIT;\n"));
        assert!(pg_dump.contains("-- Tables exported: 2"));
        assert!(pg_dump.contains("CREATE TABLE users (id INT, name TEXT);\n"));
        assert!(pg_dump.contains("CREATE TABLE empty_logs (id INT);\n"));
        assert!(!pg_dump.contains("CREATE TABLE empty_logs (id INT);;"));
        assert!(pg_dump.contains("INSERT INTO \"public\".\"users\""));
        assert!(!pg_dump.contains("INSERT INTO \"public\".\"empty_logs\""));

        // MsSql: BEGIN TRANSACTION; / COMMIT TRANSACTION; and N'...' string literal
        let mssql_tables = vec![(
            make_table("dbo", "users"),
            "CREATE TABLE dbo.users (id INT, name NVARCHAR(100))".to_string(),
            res1,
        )];
        let mssql_dump = build_sql_dump(&mssql_tables, EngineKind::MsSql);
        assert!(mssql_dump.contains("BEGIN TRANSACTION;\n"));
        assert!(mssql_dump.ends_with("COMMIT TRANSACTION;\n"));
        assert!(mssql_dump.contains("N'Alice'"));

        // SQLite: BEGIN; / COMMIT;
        let sqlite_dump = build_sql_dump(&tables, EngineKind::Sqlite);
        assert!(sqlite_dump.contains("BEGIN;\n"));
        assert!(sqlite_dump.ends_with("COMMIT;\n"));
    }

    #[test]
    fn parse_import_file_covers_xlsx_jsonl_ndjson_tsv_csv_json_and_errors() {
        let dir = tempfile::tempdir().unwrap();

        // Missing file
        assert!(parse_import_file(&dir.path().join("missing.csv")).is_err());

        // .xlsx (and uppercase .XLSX)
        let xlsx_path = dir.path().join("data.XLSX");
        let qr = QueryResult {
            columns: vec![make_col("k"), make_col("v")],
            rows: vec![vec![CellValue::Text("a".into()), CellValue::Int(10)]],
            rows_affected: None,
            elapsed_ms: 0,
            truncated: false,
            messages: vec![],
        };
        crate::xlsx::write_xlsx_file(&xlsx_path, "Sheet1", &qr).unwrap();
        let parsed_xlsx = parse_import_file(&xlsx_path).unwrap();
        assert_eq!(parsed_xlsx.source_format, "Excel (.xlsx)");
        assert_eq!(parsed_xlsx.headers, vec!["k", "v"]);
        assert_eq!(parsed_xlsx.rows, vec![vec!["a", "10"]]);

        // .jsonl with blank lines & heterogeneous keys & null value
        let jsonl_path = dir.path().join("events.jsonl");
        std::fs::write(
            &jsonl_path,
            "\n{\"a\": 1, \"b\": \"hi\"}\n   \n{\"b\": null, \"c\": true}\n",
        )
        .unwrap();
        let parsed_jsonl = parse_import_file(&jsonl_path).unwrap();
        assert_eq!(parsed_jsonl.source_format, "JSONL");
        assert_eq!(parsed_jsonl.headers, vec!["a", "b", "c"]);
        assert_eq!(parsed_jsonl.rows[0], vec!["1", "hi", ""]);
        assert_eq!(parsed_jsonl.rows[1], vec!["", "", "true"]);

        // .ndjson valid + bad JSON line error
        let ndjson_path = dir.path().join("stream.NDJSON");
        std::fs::write(&ndjson_path, "{\"x\":42}\n").unwrap();
        let parsed_nd = parse_import_file(&ndjson_path).unwrap();
        assert_eq!(parsed_nd.source_format, "JSONL");
        assert_eq!(parsed_nd.rows, vec![vec!["42"]]);

        let bad_jsonl = dir.path().join("bad.jsonl");
        std::fs::write(&bad_jsonl, "{\"ok\":1}\n{not-json}\n").unwrap();
        assert!(parse_import_file(&bad_jsonl).is_err());

        // .tsv valid + <2 lines error
        let tsv_path = dir.path().join("items.TSV");
        std::fs::write(&tsv_path, "id\tname\n\n1\tWidget\n2\tGadget\n").unwrap();
        let parsed_tsv = parse_import_file(&tsv_path).unwrap();
        assert_eq!(parsed_tsv.source_format, "TSV");
        assert_eq!(parsed_tsv.headers, vec!["id", "name"]);
        assert_eq!(parsed_tsv.rows.len(), 2);

        let short_tsv = dir.path().join("short.tsv");
        std::fs::write(&short_tsv, "only_header\tcol2\n").unwrap();
        assert!(parse_import_file(&short_tsv).is_err());

        // .csv valid + header-only error
        let csv_path = dir.path().join("people.csv");
        std::fs::write(&csv_path, "id,name\n1,Alice\n2,Bob\n").unwrap();
        let parsed_csv = parse_import_file(&csv_path).unwrap();
        assert_eq!(parsed_csv.source_format, "CSV");
        assert_eq!(parsed_csv.rows.len(), 2);

        let empty_csv = dir.path().join("header_only.csv");
        std::fs::write(&empty_csv, "id,name\n").unwrap();
        assert!(parse_import_file(&empty_csv).is_err());

        // .json errors: non-array, empty array, non-object elements
        let non_array = dir.path().join("obj.JSON");
        std::fs::write(&non_array, r#"{"a":1}"#).unwrap();
        assert!(parse_import_file(&non_array).is_err());

        let empty_arr = dir.path().join("empty.json");
        std::fs::write(&empty_arr, "[]").unwrap();
        assert!(parse_import_file(&empty_arr).is_err());

        let non_obj = dir.path().join("nums.json");
        std::fs::write(&non_obj, "[1, 2, 3]").unwrap();
        assert!(parse_import_file(&non_obj).is_err());
    }

    #[test]
    fn infer_create_table_sql_handles_empty_mssql_mixed_types_and_50_row_cap() {
        let mut rows = Vec::new();
        for i in 0..50 {
            rows.push(vec![
                "".to_string(),                                 // all_empty
                if i == 0 { "1".into() } else { "2.5".into() }, // mixed int+float
                if i == 0 { "1".into() } else { "abc".into() }, // mixed int+text
                i.to_string(),                                  // int for first 50 rows
            ]);
        }
        // Row 51 (index 50) has non-int in col 3; should be ignored due to 50-row sample cap
        rows.push(vec![
            "".into(),
            "1.0".into(),
            "xyz".into(),
            "not-an-int".into(),
        ]);

        let data = ParsedImportData {
            source_format: "CSV".into(),
            headers: vec![
                "empty_col".into(),
                "num_col".into(),
                "mixed_col".into(),
                "capped_int".into(),
            ],
            rows,
        };

        let pg_ddl = infer_create_table_sql("public", "metrics", &data, EngineKind::Postgres);
        assert!(pg_ddl.contains("\"empty_col\" TEXT"));
        assert!(pg_ddl.contains("\"num_col\" DOUBLE PRECISION"));
        assert!(pg_ddl.contains("\"mixed_col\" TEXT"));
        assert!(pg_ddl.contains("\"capped_int\" INTEGER"));

        let mssql_ddl = infer_create_table_sql("dbo", "metrics", &data, EngineKind::MsSql);
        assert!(mssql_ddl.contains("[empty_col] NVARCHAR(MAX)"));
        assert!(mssql_ddl.contains("[mixed_col] NVARCHAR(MAX)"));
        assert!(mssql_ddl.contains("[num_col] DOUBLE PRECISION"));
        assert!(mssql_ddl.contains("[capped_int] INTEGER"));
    }

    #[test]
    fn build_import_inserts_handles_nulls_short_rows_and_mssql_unicode() {
        let data = ParsedImportData {
            source_format: "CSV".into(),
            headers: vec!["a".into(), "b".into(), "c".into(), "d".into()],
            rows: vec![
                vec!["10".into(), "3.25".into(), "hello".into(), "NULL".into()],
                vec!["".into(), "null".into()], // short row + empty + lowercase null
            ],
        };

        let mssql = build_import_inserts("dbo", "tbl", &data, EngineKind::MsSql);
        assert_eq!(mssql.len(), 2);
        assert_eq!(
            mssql[0],
            "INSERT INTO [dbo].[tbl] ([a], [b], [c], [d]) VALUES (10, 3.25, N'hello', NULL);"
        );
        assert_eq!(
            mssql[1],
            "INSERT INTO [dbo].[tbl] ([a], [b], [c], [d]) VALUES (NULL, NULL, NULL, NULL);"
        );
    }
}

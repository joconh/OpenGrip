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
    let extra_dirs = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];
    let path_var = std::env::var_os("PATH");
    let has = |bin: &str| {
        if let Some(ref pv) = path_var {
            for dir in std::env::split_paths(pv) {
                let candidate = dir.join(bin);
                if candidate.is_file() {
                    return true;
                }
                #[cfg(windows)]
                if dir.join(format!("{bin}.exe")).is_file() {
                    return true;
                }
            }
        }
        extra_dirs.iter().any(|d| Path::new(d).join(bin).is_file())
    };
    NativeDumpTools {
        pg_dump: has("pg_dump"),
        pg_restore: has("pg_restore"),
        mysqldump: has("mysqldump"),
        sqlite3: has("sqlite3"),
    }
}

/// Options controlling pure-Rust streaming SQL dumps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DumpOptions {
    pub schema_only: bool,
    pub data_only: bool,
    pub drop_if_exists: bool,
}

/// Argv-only native CLI dump/restore command specification (never passed through a shell).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeDumpCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Build an argv-only native dump command for `pg_dump`, `mysqldump`, or `sqlite3`.
/// Passwords are passed exclusively via process environment variables (`PGPASSWORD` / `MYSQL_PWD`).
pub fn build_native_dump_command(
    config: &opengrip_core::ConnectionConfig,
    output_path: &Path,
    opts: DumpOptions,
) -> Option<NativeDumpCommand> {
    let out = output_path.to_string_lossy().into_owned();
    match &config.target {
        opengrip_core::ConnectionTarget::Postgres {
            host,
            port,
            database,
            user,
            password,
            ..
        } => {
            let mut args = vec![
                "-h".to_string(),
                host.clone(),
                "-p".to_string(),
                port.to_string(),
                "-U".to_string(),
                user.clone(),
                "-d".to_string(),
                database.clone(),
                "-f".to_string(),
                out,
            ];
            if opts.schema_only {
                args.push("--schema-only".to_string());
            } else if opts.data_only {
                args.push("--data-only".to_string());
            }
            if opts.drop_if_exists {
                args.push("--clean".to_string());
                args.push("--if-exists".to_string());
            }
            let env = if password.is_empty() {
                Vec::new()
            } else {
                vec![("PGPASSWORD".to_string(), password.clone())]
            };
            Some(NativeDumpCommand {
                program: "pg_dump".to_string(),
                args,
                env,
            })
        }
        opengrip_core::ConnectionTarget::MySql {
            host,
            port,
            database,
            user,
            password,
            ..
        } => {
            let mut args = vec![
                "-h".to_string(),
                host.clone(),
                "-P".to_string(),
                port.to_string(),
                "-u".to_string(),
                user.clone(),
                "--result-file".to_string(),
                out,
            ];
            if opts.schema_only {
                args.push("--no-data".to_string());
            } else if opts.data_only {
                args.push("--no-create-info".to_string());
            }
            if opts.drop_if_exists {
                args.push("--add-drop-table".to_string());
            }
            if !database.is_empty() {
                args.push(database.clone());
            }
            let env = if password.is_empty() {
                Vec::new()
            } else {
                vec![("MYSQL_PWD".to_string(), password.clone())]
            };
            Some(NativeDumpCommand {
                program: "mysqldump".to_string(),
                args,
                env,
            })
        }
        opengrip_core::ConnectionTarget::Sqlite { path, in_memory } if !in_memory => {
            let cmd = if opts.schema_only { ".schema" } else { ".dump" };
            Some(NativeDumpCommand {
                program: "sqlite3".to_string(),
                args: vec![path.to_string_lossy().into_owned(), cmd.to_string()],
                env: Vec::new(),
            })
        }
        _ => None,
    }
}

/// Topologically sort tables so referenced parent tables precede referencing child tables.
/// Cycles are broken deterministically in input order.
pub fn sort_tables_by_fk_dependencies(tables: &[TableInfo]) -> Vec<usize> {
    let mut name_to_idx = std::collections::HashMap::with_capacity(tables.len() * 2);
    for (i, t) in tables.iter().enumerate() {
        name_to_idx.insert(t.qualified_name().to_ascii_lowercase(), i);
        name_to_idx.entry(t.name.to_ascii_lowercase()).or_insert(i);
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); tables.len()];
    let mut in_deg = vec![0usize; tables.len()];
    for (child_idx, t) in tables.iter().enumerate() {
        for fk in &t.foreign_keys {
            let target_key = if fk.target_schema.is_empty() {
                fk.target_table.to_ascii_lowercase()
            } else {
                format!("{}.{}", fk.target_schema, fk.target_table).to_ascii_lowercase()
            };
            let parent_opt = name_to_idx.get(&target_key).copied().or_else(|| {
                name_to_idx
                    .get(&fk.target_table.to_ascii_lowercase())
                    .copied()
            });
            if let Some(parent_idx) = parent_opt
                && parent_idx != child_idx
                && !adj[parent_idx].contains(&child_idx)
            {
                adj[parent_idx].push(child_idx);
                in_deg[child_idx] += 1;
            }
        }
    }
    let mut ready: std::collections::VecDeque<usize> = in_deg
        .iter()
        .enumerate()
        .filter_map(|(i, &d)| (d == 0).then_some(i))
        .collect();
    let mut ordered = Vec::with_capacity(tables.len());
    let mut placed = vec![false; tables.len()];
    while let Some(u) = ready.pop_front() {
        placed[u] = true;
        ordered.push(u);
        for &v in &adj[u] {
            in_deg[v] = in_deg[v].saturating_sub(1);
            if in_deg[v] == 0 {
                ready.push_back(v);
            }
        }
    }
    // Append any remaining tables involved in FK cycles in deterministic order.
    for (i, is_placed) in placed.into_iter().enumerate() {
        if !is_placed {
            ordered.push(i);
        }
    }
    ordered
}

/// Map a column SQL data type from `src` engine to an idiomatic type on `dst` engine.
pub fn map_column_type(data_type: &str, src: EngineKind, dst: EngineKind) -> String {
    if src == dst {
        return data_type.to_string();
    }
    let lower = data_type.trim().to_ascii_lowercase();
    if lower.contains("bool") {
        return match dst {
            EngineKind::MsSql => "BIT",
            EngineKind::Oracle => "NUMBER(1)",
            EngineKind::MySql => "TINYINT(1)",
            EngineKind::Sqlite | EngineKind::LibSql => "INTEGER",
            _ => "BOOLEAN",
        }
        .to_string();
    }
    if lower.contains("bigserial") || lower.contains("int8") || lower.contains("bigint") {
        return match dst {
            EngineKind::Oracle => "NUMBER(19)",
            EngineKind::Sqlite | EngineKind::LibSql => "INTEGER",
            EngineKind::ClickHouse => "Int64",
            _ => "BIGINT",
        }
        .to_string();
    }
    if lower.contains("serial") || lower.contains("int") {
        return match dst {
            EngineKind::Oracle => "NUMBER(10)",
            EngineKind::ClickHouse => "Int32",
            _ => "INTEGER",
        }
        .to_string();
    }
    if lower.contains("json") {
        return match dst {
            EngineKind::Postgres => "JSONB",
            EngineKind::MySql => "JSON",
            EngineKind::MsSql => "NVARCHAR(MAX)",
            EngineKind::Oracle => "CLOB",
            EngineKind::ClickHouse => "String",
            _ => "TEXT",
        }
        .to_string();
    }
    if lower.contains("uuid") {
        return match dst {
            EngineKind::Postgres | EngineKind::DuckDb => "UUID",
            EngineKind::MsSql => "UNIQUEIDENTIFIER",
            EngineKind::MySql => "CHAR(36)",
            EngineKind::Oracle => "VARCHAR2(36)",
            _ => "TEXT",
        }
        .to_string();
    }
    if lower.contains("bytea") || lower.contains("blob") || lower.contains("varbinary") {
        return match dst {
            EngineKind::Postgres => "BYTEA",
            EngineKind::MsSql => "VARBINARY(MAX)",
            EngineKind::ClickHouse => "String",
            _ => "BLOB",
        }
        .to_string();
    }
    if lower.contains("timestamp") || lower.contains("datetime") {
        return match dst {
            EngineKind::Postgres => "TIMESTAMPTZ",
            EngineKind::MsSql => "DATETIME2",
            EngineKind::MySql => "DATETIME",
            EngineKind::Sqlite | EngineKind::LibSql => "TEXT",
            EngineKind::ClickHouse => "DateTime",
            _ => "TIMESTAMP",
        }
        .to_string();
    }
    if lower.contains("text") || lower.contains("clob") {
        return match dst {
            EngineKind::MsSql => "NVARCHAR(MAX)",
            EngineKind::Oracle => "CLOB",
            EngineKind::ClickHouse => "String",
            _ => "TEXT",
        }
        .to_string();
    }
    if lower.contains("double") || lower.contains("float") || lower.contains("real") {
        return match dst {
            EngineKind::Postgres | EngineKind::DuckDb => "DOUBLE PRECISION",
            EngineKind::MsSql => "FLOAT",
            EngineKind::Oracle => "BINARY_DOUBLE",
            EngineKind::ClickHouse => "Float64",
            EngineKind::Sqlite | EngineKind::LibSql => "REAL",
            _ => "DOUBLE",
        }
        .to_string();
    }
    data_type.to_string()
}

/// Write the SQL dump header and transaction open statement straight to `writer`.
pub fn write_sql_dump_header<W: std::io::Write>(
    writer: &mut W,
    engine: EngineKind,
    table_count: usize,
) -> Result<()> {
    let begin = match engine {
        EngineKind::MsSql => "BEGIN TRANSACTION;",
        _ => "BEGIN;",
    };
    write!(
        writer,
        "-- OpenGrip SQL Dump ({})\n-- Tables exported: {table_count}\n\n{begin}\n\n",
        engine.display_name(),
    )?;
    Ok(())
}

/// Write a table's DDL (when `!opts.data_only`) straight to `writer`.
pub fn write_sql_dump_table_ddl<W: std::io::Write>(
    writer: &mut W,
    table: &TableInfo,
    ddl: &str,
    engine: EngineKind,
    opts: DumpOptions,
) -> Result<()> {
    writeln!(writer, "-- Table: {}", table.qualified_name())?;
    if opts.drop_if_exists {
        let qtable = qualified_table(&table.schema, &table.name, engine);
        writeln!(writer, "DROP TABLE IF EXISTS {qtable};")?;
    }
    if !opts.data_only {
        let trimmed = ddl.trim();
        write!(writer, "{trimmed}")?;
        if !trimmed.ends_with(';') {
            write!(writer, ";")?;
        }
        write!(writer, "\n\n")?;
    }
    Ok(())
}

/// Stream a chunk of rows as `INSERT INTO` statements straight into `writer`.
pub fn write_sql_dump_table_chunk<W: std::io::Write>(
    writer: &mut W,
    table: &TableInfo,
    chunk: &QueryResult,
    engine: EngineKind,
) -> Result<()> {
    if chunk.rows.is_empty() || chunk.columns.is_empty() {
        return Ok(());
    }
    let qtable = qualified_table(&table.schema, &table.name, engine);
    let cols: Vec<String> = chunk
        .columns
        .iter()
        .map(|c| quote_ident_for(&c.name, engine))
        .collect();
    let col_list = cols.join(", ");
    for row in &chunk.rows {
        let vals: Vec<String> = row.iter().map(|v| sql_literal(v, engine)).collect();
        writeln!(
            writer,
            "INSERT INTO {qtable} ({col_list}) VALUES ({});",
            vals.join(", ")
        )?;
    }
    Ok(())
}

/// Write the SQL dump transaction commit footer straight to `writer`.
pub fn write_sql_dump_footer<W: std::io::Write>(writer: &mut W, engine: EngineKind) -> Result<()> {
    let commit = match engine {
        EngineKind::MsSql => "COMMIT TRANSACTION;",
        _ => "COMMIT;",
    };
    writeln!(writer, "\n{commit}")?;
    Ok(())
}

/// Build a portable pure-Rust SQL dump (`CREATE TABLE` + `INSERT INTO`) from table definitions and sampled rows.
pub fn build_sql_dump(
    tables_with_data: &[(TableInfo, String, QueryResult)],
    engine: EngineKind,
) -> String {
    let mut buf = Vec::new();
    let opts = DumpOptions::default();
    let _ = write_sql_dump_header(&mut buf, engine, tables_with_data.len());
    for (table, ddl, data) in tables_with_data {
        let _ = write_sql_dump_table_ddl(&mut buf, table, ddl, engine, opts);
        if !data.rows.is_empty() && !data.columns.is_empty() {
            let _ = write_sql_dump_table_chunk(&mut buf, table, data, engine);
            buf.push(b'\n');
        }
    }
    let _ = write_sql_dump_footer(&mut buf, engine);
    String::from_utf8(buf).unwrap_or_default()
}

/// Parsed tabular dataset from CSV, TSV, JSON array, or JSONL for the Multi-Format Import Wizard.
#[derive(Debug, Clone)]
pub struct ParsedImportData {
    pub source_format: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Options controlling Import Wizard file parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportParseOptions {
    pub delimiter: Option<char>,
    pub has_header: bool,
    pub null_token: String,
    pub sheet_name: Option<String>,
}

impl Default for ImportParseOptions {
    fn default() -> Self {
        Self {
            delimiter: None,
            has_header: true,
            null_token: "NULL".to_string(),
            sheet_name: None,
        }
    }
}

/// Per-column mapping configuration for the Import Wizard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportColumnMapping {
    pub source_index: usize,
    pub target_name: String,
    pub skip: bool,
    pub type_override: Option<String>,
    pub preserve_leading_zeros: bool,
}

impl ImportColumnMapping {
    pub fn from_headers(headers: &[String]) -> Vec<Self> {
        headers
            .iter()
            .enumerate()
            .map(|(source_index, h)| Self {
                source_index,
                target_name: h.clone(),
                skip: false,
                type_override: None,
                preserve_leading_zeros: true,
            })
            .collect()
    }
}

fn parse_delimited_rows(raw: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && field.is_empty() {
            in_quotes = true;
        } else if ch == delim {
            row.push(std::mem::take(&mut field));
        } else if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            if row.len() > 1 || row.first().is_some_and(|s| !s.is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(ch);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if row.len() > 1 || row.first().is_some_and(|s| !s.is_empty()) {
            rows.push(row);
        }
    }
    rows
}

fn has_leading_zero_number(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() > 1
        && bytes[0] == b'0'
        && bytes[1].is_ascii_digit()
        && bytes[1..].iter().all(|b| b.is_ascii_digit())
}

fn is_text_like_type(ty: &str) -> bool {
    let up = ty.trim().to_ascii_uppercase();
    up.contains("TEXT")
        || up.contains("CHAR")
        || up.contains("CLOB")
        || up.contains("STRING")
        || up.contains("UUID")
}

pub fn parse_import_file(path: &Path) -> Result<ParsedImportData> {
    parse_import_file_with_options(path, &ImportParseOptions::default())
}

pub fn parse_import_file_with_options(
    path: &Path,
    opts: &ImportParseOptions,
) -> Result<ParsedImportData> {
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
            let delim = opts.delimiter.unwrap_or('\t');
            let lines = parse_delimited_rows(&raw, delim);
            if lines.is_empty() {
                return Err(anyhow!("TSV file contains no rows"));
            }
            let (headers, rows) = if opts.has_header {
                if lines.len() < 2 {
                    return Err(anyhow!(
                        "TSV file needs a header row and at least one data row"
                    ));
                }
                (lines[0].clone(), lines[1..].to_vec())
            } else {
                let width = lines[0].len();
                let headers = (1..=width).map(|i| format!("col_{i}")).collect();
                (headers, lines)
            };
            Ok(ParsedImportData {
                source_format: "TSV".to_string(),
                headers,
                rows,
            })
        }
        _ => {
            if opts.delimiter.is_none() && opts.has_header {
                let (headers, rows) = parse_csv(&raw).map_err(|e| anyhow!(e))?;
                if headers.is_empty() || rows.is_empty() {
                    return Err(anyhow!("CSV file has no headers or rows"));
                }
                return Ok(ParsedImportData {
                    source_format: "CSV".to_string(),
                    headers,
                    rows,
                });
            }
            let delim = opts.delimiter.unwrap_or(',');
            let lines = parse_delimited_rows(&raw, delim);
            if lines.is_empty() {
                return Err(anyhow!("CSV file has no headers or rows"));
            }
            let (headers, rows) = if opts.has_header {
                if lines.len() < 2 {
                    return Err(anyhow!("CSV file has no headers or rows"));
                }
                (lines[0].clone(), lines[1..].to_vec())
            } else {
                let width = lines[0].len();
                let headers = (1..=width).map(|i| format!("col_{i}")).collect();
                (headers, lines)
            };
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
    let mappings = ImportColumnMapping::from_headers(&data.headers);
    infer_create_table_sql_mapped(schema, table_name, data, &mappings, engine)
}

/// Generate a `CREATE TABLE` statement honoring skipped columns, renames, type overrides,
/// and leading-zero preservation.
pub fn infer_create_table_sql_mapped(
    schema: &str,
    table_name: &str,
    data: &ParsedImportData,
    mappings: &[ImportColumnMapping],
    engine: EngineKind,
) -> String {
    let qtable = qualified_table(schema, table_name, engine);
    let col_defs: Vec<String> = mappings
        .iter()
        .filter(|m| !m.skip && !m.target_name.trim().is_empty())
        .map(|m| {
            let ty = if let Some(ref ov) = m.type_override {
                ov.trim().to_string()
            } else {
                let mut all_int = true;
                let mut all_float = true;
                let mut has_leading_zero = false;
                let mut saw_any = false;
                for r in data.rows.iter().take(50) {
                    if let Some(v) = r.get(m.source_index) {
                        let t = v.trim();
                        if t.is_empty() {
                            continue;
                        }
                        saw_any = true;
                        if m.preserve_leading_zeros && has_leading_zero_number(t) {
                            has_leading_zero = true;
                        }
                        if t.parse::<i64>().is_err() {
                            all_int = false;
                        }
                        if t.parse::<f64>().is_err() {
                            all_float = false;
                        }
                    }
                }
                if has_leading_zero {
                    if engine == EngineKind::MsSql {
                        "NVARCHAR(MAX)"
                    } else {
                        "TEXT"
                    }
                } else if saw_any && all_int {
                    "INTEGER"
                } else if saw_any && all_float {
                    "DOUBLE PRECISION"
                } else if engine == EngineKind::MsSql {
                    // `TEXT` is deprecated there and not Unicode.
                    "NVARCHAR(MAX)"
                } else {
                    "TEXT"
                }
                .to_string()
            };
            format!("    {} {ty}", quote_ident_for(m.target_name.trim(), engine))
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
    let mappings = ImportColumnMapping::from_headers(&data.headers);
    build_import_inserts_mapped(schema, table_name, data, &mappings, "NULL", engine)
}

/// Generate transactional `INSERT` statements honoring column mapping, custom NULL token,
/// type overrides, and leading-zero string preservation.
pub fn build_import_inserts_mapped(
    schema: &str,
    table_name: &str,
    data: &ParsedImportData,
    mappings: &[ImportColumnMapping],
    null_token: &str,
    engine: EngineKind,
) -> Vec<String> {
    let active: Vec<&ImportColumnMapping> = mappings
        .iter()
        .filter(|m| !m.skip && !m.target_name.trim().is_empty())
        .collect();
    if active.is_empty() {
        return Vec::new();
    }
    let qtable = qualified_table(schema, table_name, engine);
    let qcols: Vec<String> = active
        .iter()
        .map(|m| quote_ident_for(m.target_name.trim(), engine))
        .collect();
    let col_csv = qcols.join(", ");
    let norm_null = null_token.trim();
    data.rows
        .iter()
        .map(|row| {
            let vals: Vec<String> = active
                .iter()
                .map(|m| {
                    let raw = row
                        .get(m.source_index)
                        .map(String::as_str)
                        .unwrap_or("")
                        .trim();
                    let is_null = raw.is_empty()
                        || raw.eq_ignore_ascii_case("null")
                        || (!norm_null.is_empty() && raw.eq_ignore_ascii_case(norm_null));
                    if is_null {
                        return "NULL".to_string();
                    }
                    let force_text = m.type_override.as_deref().is_some_and(is_text_like_type)
                        || (m.preserve_leading_zeros && has_leading_zero_number(raw));
                    if force_text {
                        sql_literal(&CellValue::Text(raw.into()), engine)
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

    #[test]
    fn track4_native_cmd_fk_sort_type_map_and_streaming_dump() {
        let tools = detect_native_dump_tools();
        let _ = (
            tools.pg_dump,
            tools.pg_restore,
            tools.mysqldump,
            tools.sqlite3,
        );

        // Argv-only native dump command puts password in env, never args
        let pg_cfg = opengrip_core::ConnectionConfig {
            id: uuid::Uuid::new_v4(),
            name: "pg".into(),
            folder: None,
            target: opengrip_core::ConnectionTarget::Postgres {
                host: "db.internal".into(),
                port: 5432,
                database: "app".into(),
                user: "alice".into(),
                password: "secret".into(),
                ssl_mode: opengrip_core::SslMode::Require,
                ssl_root_cert: None,
            },
            ssh_tunnel: None,
            enterprise_auth: Default::default(),
            read_only: false,
            environment: opengrip_core::EnvironmentTag::Local,
        };
        let cmd = build_native_dump_command(
            &pg_cfg,
            Path::new("/tmp/out.sql"),
            DumpOptions {
                schema_only: true,
                data_only: false,
                drop_if_exists: true,
            },
        )
        .unwrap();
        assert_eq!(cmd.program, "pg_dump");
        assert!(cmd.args.contains(&"--schema-only".to_string()));
        assert!(cmd.args.contains(&"--if-exists".to_string()));
        assert!(!cmd.args.iter().any(|a| a.contains("secret")));
        assert_eq!(
            cmd.env,
            vec![("PGPASSWORD".to_string(), "secret".to_string())]
        );

        let my_cfg = opengrip_core::ConnectionConfig {
            target: opengrip_core::ConnectionTarget::MySql {
                host: "127.0.0.1".into(),
                port: 3306,
                database: "shop".into(),
                user: "root".into(),
                password: "pw".into(),
                ssl_mode: opengrip_core::SslMode::Disable,
            },
            ..pg_cfg.clone()
        };
        let my_cmd = build_native_dump_command(
            &my_cfg,
            Path::new("/tmp/my.sql"),
            DumpOptions {
                schema_only: false,
                data_only: true,
                drop_if_exists: true,
            },
        )
        .unwrap();
        assert_eq!(my_cmd.program, "mysqldump");
        assert!(my_cmd.args.contains(&"--no-create-info".to_string()));
        assert_eq!(
            my_cmd.env,
            vec![("MYSQL_PWD".to_string(), "pw".to_string())]
        );

        let sq_cfg = opengrip_core::ConnectionConfig::sqlite_file("sq", "/tmp/a.db");
        let sq_cmd =
            build_native_dump_command(&sq_cfg, Path::new("/tmp/sq.sql"), DumpOptions::default())
                .unwrap();
        assert_eq!(sq_cmd.program, "sqlite3");
        assert_eq!(sq_cmd.args[1], ".dump");

        // Cross-engine column type mapping
        assert_eq!(
            map_column_type("BOOLEAN", EngineKind::Postgres, EngineKind::MsSql),
            "BIT"
        );
        assert_eq!(
            map_column_type("BIGSERIAL", EngineKind::Postgres, EngineKind::Oracle),
            "NUMBER(19)"
        );
        assert_eq!(
            map_column_type("INTEGER", EngineKind::Postgres, EngineKind::ClickHouse),
            "Int32"
        );
        assert_eq!(
            map_column_type("JSONB", EngineKind::Postgres, EngineKind::MySql),
            "JSON"
        );
        assert_eq!(
            map_column_type("UUID", EngineKind::Postgres, EngineKind::MsSql),
            "UNIQUEIDENTIFIER"
        );
        assert_eq!(
            map_column_type("BYTEA", EngineKind::Postgres, EngineKind::Sqlite),
            "BLOB"
        );
        assert_eq!(
            map_column_type("TIMESTAMPTZ", EngineKind::Postgres, EngineKind::MsSql),
            "DATETIME2"
        );
        assert_eq!(
            map_column_type("TEXT", EngineKind::Postgres, EngineKind::Oracle),
            "CLOB"
        );
        assert_eq!(
            map_column_type("DOUBLE PRECISION", EngineKind::Postgres, EngineKind::Sqlite),
            "REAL"
        );
        assert_eq!(
            map_column_type("VARCHAR(20)", EngineKind::Postgres, EngineKind::Postgres),
            "VARCHAR(20)"
        );

        // Topological FK sort places parent (`orgs`) before child (`users`)
        let mk_tbl = |name: &str, fks: Vec<opengrip_core::ForeignKeyInfo>| TableInfo {
            schema: "public".into(),
            name: name.into(),
            kind: opengrip_core::TableKind::Table,
            columns: vec![],
            foreign_keys: fks,
            indexes: vec![],
            triggers: vec![],
            check_constraints: vec![],
            row_estimate: None,
            comment: None,
        };
        let order = sort_tables_by_fk_dependencies(&[
            mk_tbl(
                "orders",
                vec![opengrip_core::ForeignKeyInfo {
                    column: "user_id".into(),
                    target_schema: "public".into(),
                    target_table: "users".into(),
                    target_column: "id".into(),
                }],
            ),
            mk_tbl(
                "users",
                vec![opengrip_core::ForeignKeyInfo {
                    column: "org_id".into(),
                    target_schema: "public".into(),
                    target_table: "orgs".into(),
                    target_column: "id".into(),
                }],
            ),
            mk_tbl("orgs", vec![]),
        ]);
        assert_eq!(order, vec![2, 1, 0]);

        // Streaming dump header/ddl/chunk/footer
        let mut buf = Vec::new();
        let t = mk_tbl("orgs", vec![]);
        write_sql_dump_header(&mut buf, EngineKind::Postgres, 1).unwrap();
        write_sql_dump_table_ddl(
            &mut buf,
            &t,
            "CREATE TABLE orgs (id INT)",
            EngineKind::Postgres,
            DumpOptions {
                schema_only: false,
                data_only: false,
                drop_if_exists: true,
            },
        )
        .unwrap();
        write_sql_dump_table_chunk(
            &mut buf,
            &t,
            &QueryResult {
                columns: vec![opengrip_core::ColumnMeta {
                    name: "id".into(),
                    type_name: "int".into(),
                    nullable: Some(false),
                }],
                rows: vec![vec![CellValue::Int(42)]],
                rows_affected: None,
                elapsed_ms: 0,
                truncated: false,
                messages: vec![],
            },
            EngineKind::Postgres,
        )
        .unwrap();
        write_sql_dump_footer(&mut buf, EngineKind::Postgres).unwrap();
        let sql = String::from_utf8(buf).unwrap();
        assert!(sql.contains("DROP TABLE IF EXISTS \"public\".\"orgs\";"));
        assert!(sql.contains("CREATE TABLE orgs (id INT);"));
        assert!(sql.contains("INSERT INTO \"public\".\"orgs\" (\"id\") VALUES (42);"));
        assert!(sql.contains("COMMIT;"));
    }

    #[test]
    fn import_wizard_options_mapping_and_leading_zeros() {
        let dir = std::env::temp_dir().join(format!("og_imp_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("zips.csv");
        std::fs::write(&file, "00123;ignored;N/A;42\n00987;drop;ok;99\n").unwrap();

        let opts = ImportParseOptions {
            delimiter: Some(';'),
            has_header: false,
            null_token: "N/A".to_string(),
            sheet_name: None,
        };
        let parsed = parse_import_file_with_options(&file, &opts).unwrap();
        assert_eq!(parsed.headers, vec!["col_1", "col_2", "col_3", "col_4"]);
        assert_eq!(parsed.rows.len(), 2);

        let mut mappings = ImportColumnMapping::from_headers(&parsed.headers);
        mappings[0].target_name = "zip_code".to_string();
        mappings[1].skip = true;
        mappings[2].target_name = "note".to_string();
        mappings[3].target_name = "score".to_string();
        mappings[3].type_override = Some("BIGINT".to_string());

        let ddl = infer_create_table_sql_mapped(
            "public",
            "zips",
            &parsed,
            &mappings,
            EngineKind::Postgres,
        );
        assert!(ddl.contains("\"zip_code\" TEXT"), "got: {ddl}");
        assert!(!ddl.contains("col_2"), "skipped col leaked: {ddl}");
        assert!(ddl.contains("\"score\" BIGINT"), "got: {ddl}");

        let inserts = build_import_inserts_mapped(
            "public",
            "zips",
            &parsed,
            &mappings,
            "N/A",
            EngineKind::Postgres,
        );
        assert_eq!(inserts.len(), 2);
        assert_eq!(
            inserts[0],
            "INSERT INTO \"public\".\"zips\" (\"zip_code\", \"note\", \"score\") VALUES ('00123', NULL, 42);"
        );
        assert_eq!(
            inserts[1],
            "INSERT INTO \"public\".\"zips\" (\"zip_code\", \"note\", \"score\") VALUES ('00987', 'ok', 99);"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

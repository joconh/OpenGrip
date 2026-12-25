use crate::{CellValue, EngineKind};
use chrono::{Datelike as _, NaiveDate, NaiveDateTime, NaiveTime};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

pub fn quote_ident_for(ident: &str, engine: EngineKind) -> String {
    match engine {
        EngineKind::MySql | EngineKind::ClickHouse | EngineKind::BigQuery => {
            format!("`{}`", ident.replace('`', "``"))
        }
        EngineKind::MsSql => format!("[{}]", ident.replace(']', "]]")),
        EngineKind::Sqlite
        | EngineKind::Postgres
        | EngineKind::DuckDb
        | EngineKind::Oracle
        | EngineKind::LibSql
        | EngineKind::Snowflake
        | EngineKind::Redis
        | EngineKind::MongoDb => quote_ident(ident),
    }
}

pub fn qualified_table(schema: &str, table: &str, engine: EngineKind) -> String {
    match engine {
        EngineKind::Sqlite | EngineKind::LibSql | EngineKind::Redis | EngineKind::MongoDb => {
            quote_ident(table)
        }
        EngineKind::DuckDb => {
            if schema.is_empty() || schema == "main" {
                quote_ident(table)
            } else {
                format!("{}.{}", quote_ident(schema), quote_ident(table))
            }
        }
        EngineKind::Postgres | EngineKind::Oracle | EngineKind::Snowflake => {
            if schema.is_empty() {
                quote_ident(table)
            } else {
                format!("{}.{}", quote_ident(schema), quote_ident(table))
            }
        }
        EngineKind::MySql | EngineKind::ClickHouse | EngineKind::MsSql | EngineKind::BigQuery => {
            if schema.is_empty() {
                quote_ident_for(table, engine)
            } else {
                format!(
                    "{}.{}",
                    quote_ident_for(schema, engine),
                    quote_ident_for(table, engine)
                )
            }
        }
    }
}

pub fn sql_literal(value: &CellValue, engine: EngineKind) -> String {
    match value {
        CellValue::Null => "NULL".to_string(),
        CellValue::Bool(b) => match engine {
            EngineKind::Postgres
            | EngineKind::MySql
            | EngineKind::DuckDb
            | EngineKind::ClickHouse
            | EngineKind::Snowflake
            | EngineKind::BigQuery
            | EngineKind::Redis
            | EngineKind::MongoDb => {
                if *b {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
            EngineKind::Sqlite | EngineKind::Oracle | EngineKind::LibSql | EngineKind::MsSql => {
                if *b {
                    "1".to_string()
                } else {
                    "0".to_string()
                }
            }
        },
        CellValue::Int(i) => i.to_string(),
        CellValue::Float(f) => {
            if f.is_finite() {
                format!("{f}")
            } else {
                "NULL".to_string()
            }
        }
        CellValue::Decimal(s) => s.to_string(),
        // Without `N`, SQL Server converts the literal to the database code page and replaces
        // characters it lacks with `?`.
        CellValue::Text(s) | CellValue::Json(s) if engine == EngineKind::MsSql => {
            format!("N'{}'", s.replace('\'', "''"))
        }
        CellValue::Text(s) | CellValue::Json(s) | CellValue::Timestamp(s) | CellValue::Uuid(s) => {
            format!("'{}'", s.replace('\'', "''"))
        }
        CellValue::Bytes(bytes) => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            match engine {
                EngineKind::Sqlite
                | EngineKind::MySql
                | EngineKind::LibSql
                | EngineKind::Snowflake
                | EngineKind::BigQuery => format!("X'{hex}'"),
                EngineKind::MsSql => format!("0x{hex}"),
                EngineKind::Postgres | EngineKind::DuckDb => format!("'\\x{hex}'::bytea"),
                EngineKind::ClickHouse => format!("unhex('{hex}')"),
                EngineKind::Oracle => format!("HEXTORAW('{hex}')"),
                EngineKind::Redis | EngineKind::MongoDb => format!("'{hex}'"),
            }
        }
    }
}

/// Convert user-entered text into a typed `CellValue`, matching the original column's flavor when possible.
pub fn parse_cell_input(raw: &str, original: &CellValue) -> CellValue {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("NULL") {
        return CellValue::Null;
    }
    match original {
        CellValue::Int(_) => trimmed
            .parse::<i64>()
            .map(CellValue::Int)
            .unwrap_or_else(|_| CellValue::Text(Arc::from(raw))),
        CellValue::Float(_) => trimmed
            .parse::<f64>()
            .map(CellValue::Float)
            .unwrap_or_else(|_| CellValue::Text(Arc::from(raw))),
        CellValue::Bool(_) => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "t" | "1" => CellValue::Bool(true),
            "false" | "f" | "0" => CellValue::Bool(false),
            _ => CellValue::Text(Arc::from(raw)),
        },
        CellValue::Json(_) => CellValue::Json(Arc::from(raw)),
        CellValue::Timestamp(_) => CellValue::Timestamp(Arc::from(raw)),
        CellValue::Uuid(_) => CellValue::Uuid(Arc::from(raw)),
        CellValue::Decimal(_) => CellValue::Decimal(Arc::from(trimmed)),
        CellValue::Null | CellValue::Text(_) | CellValue::Bytes(_) => {
            CellValue::Text(Arc::from(raw))
        }
    }
}

/// High-level input kind inferred from a SQL column's declared data type and metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnInputKind {
    Boolean,
    Integer { min: i64, max: i64 },
    Float,
    Date,
    DateTime,
    Time,
    Json,
    Uuid,
    Binary,
    Enum(Vec<String>),
    Text { max_len: Option<usize> },
}

/// Parse allowed literal labels from MySQL/ClickHouse `enum('a','b','it''s')` or `set(...)` type strings.
pub fn parse_enum_values_from_type(data_type: &str) -> Option<Vec<String>> {
    let trimmed = data_type.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("enum(") {
        &trimmed[5..]
    } else if lower.starts_with("enum8(") || lower.starts_with("enum16(") {
        return None;
    } else if lower.starts_with("set(") {
        &trimmed[4..]
    } else {
        return None;
    };
    let close = rest.rfind(')')?;
    let body = &rest[..close];
    let mut vals = Vec::new();
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            let mut val = String::new();
            while let Some(c) = chars.next() {
                if c == '\'' {
                    if chars.peek() == Some(&'\'') {
                        chars.next();
                        val.push('\'');
                    } else {
                        break;
                    }
                } else {
                    val.push(c);
                }
            }
            vals.push(val);
        }
    }
    (!vals.is_empty()).then_some(vals)
}

/// Extract literal string values from simple `CHECK (col IN ('a', 'b', ...))` expressions.
pub fn extract_check_in_values(expr: &str) -> Option<Vec<String>> {
    let upper = expr.to_ascii_uppercase();
    let in_pos = upper.find(" IN ")?.saturating_add(4);
    let after = expr[in_pos..].trim_start();
    let inside = after.strip_prefix('(')?;
    let close = inside.find(')')?;
    let list = &inside[..close];
    let mut vals = Vec::new();
    let mut chars = list.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            let mut s = String::new();
            while let Some(c) = chars.next() {
                if c == '\'' {
                    if chars.peek() == Some(&'\'') {
                        chars.next();
                        s.push('\'');
                    } else {
                        break;
                    }
                } else {
                    s.push(c);
                }
            }
            vals.push(s);
        }
    }
    (!vals.is_empty()).then_some(vals)
}

/// Validate and normalize an `HH:MM:SS` or `HH:MM:SS.mmm` time string for the Date/Time picker.
pub fn parse_time_hms_ms(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if NaiveTime::parse_from_str(trimmed, "%H:%M:%S%.f").is_ok()
        || NaiveTime::parse_from_str(trimmed, "%H:%M:%S").is_ok()
    {
        return Some(trimmed.to_string());
    }
    if NaiveTime::parse_from_str(trimmed, "%H:%M").is_ok() {
        return Some(format!("{trimmed}:00"));
    }
    None
}

/// Classify a column's input editor using both declared type and optional enum/CHECK metadata.
pub fn classify_column_type_with_meta(data_type: &str, enum_values: &[String]) -> ColumnInputKind {
    if !enum_values.is_empty() {
        return ColumnInputKind::Enum(enum_values.to_vec());
    }
    classify_column_type(data_type)
}

fn parse_paren_length(lower: &str) -> Option<usize> {
    let start = lower.find('(')?;
    let rest = &lower[start + 1..];
    let end = rest.find([')', ','])?;
    rest[..end].trim().parse::<usize>().ok().filter(|&n| n > 0)
}

pub fn classify_column_type(data_type: &str) -> ColumnInputKind {
    let lower = data_type.trim().to_ascii_lowercase();
    let base = lower
        .split('(')
        .next()
        .unwrap_or(&lower)
        .trim()
        .trim_end_matches(" unsigned")
        .trim();

    if matches!(base, "bool" | "boolean" | "bit") {
        return ColumnInputKind::Boolean;
    }
    if matches!(base, "smallint" | "int2" | "smallserial") {
        return ColumnInputKind::Integer {
            min: i16::MIN as i64,
            max: i16::MAX as i64,
        };
    }
    if matches!(base, "int" | "int4" | "integer" | "serial" | "mediumint") {
        return ColumnInputKind::Integer {
            min: i32::MIN as i64,
            max: i32::MAX as i64,
        };
    }
    if matches!(
        base,
        "bigint"
            | "int8"
            | "bigserial"
            | "tinyint"
            | "int64"
            | "uint64"
            | "uint32"
            | "uint16"
            | "uint8"
    ) {
        return ColumnInputKind::Integer {
            min: i64::MIN,
            max: i64::MAX,
        };
    }
    if matches!(
        base,
        "numeric"
            | "decimal"
            | "real"
            | "float"
            | "float4"
            | "float8"
            | "double"
            | "double precision"
            | "money"
            | "number"
            | "binary_float"
            | "binary_double"
    ) {
        return ColumnInputKind::Float;
    }
    if base.contains("timestamp")
        || base == "datetime"
        || base == "datetime2"
        || base == "smalldatetime"
    {
        return ColumnInputKind::DateTime;
    }
    if base == "date" {
        return ColumnInputKind::Date;
    }
    if base == "time" || base.starts_with("time ") {
        return ColumnInputKind::Time;
    }
    if matches!(base, "json" | "jsonb") {
        return ColumnInputKind::Json;
    }
    if base == "uuid" || base == "uniqueidentifier" {
        return ColumnInputKind::Uuid;
    }
    if matches!(
        base,
        "bytea"
            | "blob"
            | "tinyblob"
            | "mediumblob"
            | "longblob"
            | "binary"
            | "varbinary"
            | "raw"
            | "image"
    ) {
        return ColumnInputKind::Binary;
    }
    if let Some(vals) = parse_enum_values_from_type(data_type) {
        return ColumnInputKind::Enum(vals);
    }
    if base.contains("char") || base.contains("varchar") {
        return ColumnInputKind::Text {
            max_len: parse_paren_length(&lower),
        };
    }
    ColumnInputKind::Text { max_len: None }
}

/// Strictly validate and parse user input against a column's declared SQL type and nullability.
pub fn validate_and_parse_cell_input(
    raw: &str,
    data_type: &str,
    nullable: bool,
    col_name: &str,
    original: &CellValue,
) -> Result<CellValue, String> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("NULL") {
        if !nullable {
            return Err(format!("Column '{col_name}' is NOT NULL"));
        }
        return Ok(CellValue::Null);
    }

    let kind = classify_column_type(data_type);
    match kind {
        ColumnInputKind::Boolean => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "t" | "1" | "yes" => Ok(CellValue::Bool(true)),
            "false" | "f" | "0" | "no" => Ok(CellValue::Bool(false)),
            _ => Err(format!(
                "Invalid boolean for '{col_name}': choose true or false"
            )),
        },
        ColumnInputKind::Integer { min, max } => {
            let v = trimmed.parse::<i64>().map_err(|_| {
                format!("Invalid integer for '{col_name}': '{trimmed}' is not a whole number")
            })?;
            if v < min || v > max {
                return Err(format!(
                    "Integer out of range for '{col_name}' ({data_type}): must be between {min} and {max}"
                ));
            }
            Ok(CellValue::Int(v))
        }
        ColumnInputKind::Float => {
            let v = trimmed.parse::<f64>().map_err(|_| {
                format!("Invalid number for '{col_name}': '{trimmed}' is not numeric")
            })?;
            if !v.is_finite() {
                return Err(format!(
                    "Invalid number for '{col_name}': value must be finite"
                ));
            }
            if matches!(original, CellValue::Decimal(_))
                || data_type.to_ascii_lowercase().contains("numeric")
                || data_type.to_ascii_lowercase().contains("decimal")
            {
                Ok(CellValue::Decimal(Arc::from(trimmed)))
            } else {
                Ok(CellValue::Float(v))
            }
        }
        ColumnInputKind::Date => {
            NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|_| {
                format!("Invalid date for '{col_name}': expected YYYY-MM-DD (e.g. 2026-05-14)")
            })?;
            Ok(CellValue::Timestamp(Arc::from(trimmed)))
        }
        ColumnInputKind::DateTime => {
            let valid = chrono::DateTime::parse_from_rfc3339(trimmed).is_ok()
                || NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S").is_ok()
                || NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f").is_ok()
                || NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S").is_ok()
                || NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
                || NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M").is_ok()
                || NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").is_ok();
            if !valid {
                return Err(format!(
                    "Invalid timestamp for '{col_name}': expected YYYY-MM-DD HH:MM:SS"
                ));
            }
            Ok(CellValue::Timestamp(Arc::from(trimmed)))
        }
        ColumnInputKind::Time => {
            let valid = NaiveTime::parse_from_str(trimmed, "%H:%M:%S").is_ok()
                || NaiveTime::parse_from_str(trimmed, "%H:%M:%S%.f").is_ok()
                || NaiveTime::parse_from_str(trimmed, "%H:%M").is_ok();
            if !valid {
                return Err(format!("Invalid time for '{col_name}': expected HH:MM:SS"));
            }
            Ok(CellValue::Timestamp(Arc::from(trimmed)))
        }
        ColumnInputKind::Json => {
            serde_json::from_str::<serde_json::Value>(trimmed)
                .map_err(|e| format!("Invalid JSON for '{col_name}': {e}"))?;
            Ok(CellValue::Json(Arc::from(trimmed)))
        }
        ColumnInputKind::Uuid => {
            uuid::Uuid::parse_str(trimmed).map_err(|_| {
                format!("Invalid UUID for '{col_name}': expected standard 8-4-4-4-12 hex format")
            })?;
            Ok(CellValue::Uuid(Arc::from(trimmed)))
        }
        ColumnInputKind::Binary => {
            let clean = trimmed
                .strip_prefix("\\x")
                .or_else(|| trimmed.strip_prefix("0x"))
                .unwrap_or(trimmed);
            if !clean.is_empty()
                && clean.len().is_multiple_of(2)
                && clean.bytes().all(|b| b.is_ascii_hexdigit())
            {
                let mut out = Vec::with_capacity(clean.len() / 2);
                for i in (0..clean.len()).step_by(2) {
                    if let Ok(b) = u8::from_str_radix(&clean[i..i + 2], 16) {
                        out.push(b);
                    }
                }
                Ok(CellValue::Bytes(Arc::from(out)))
            } else {
                Ok(CellValue::Bytes(Arc::from(raw.as_bytes().to_vec())))
            }
        }
        ColumnInputKind::Enum(allowed) => {
            if !allowed.iter().any(|v| v == raw) {
                return Err(format!(
                    "Invalid value for '{col_name}': expected one of {}",
                    allowed.join(", ")
                ));
            }
            Ok(CellValue::Text(Arc::from(raw)))
        }
        ColumnInputKind::Text { max_len } => {
            if let Some(limit) = max_len {
                let len = raw.chars().count();
                if len > limit {
                    return Err(format!(
                        "Text too long for '{col_name}' ({data_type}): {len} / {limit} characters"
                    ));
                }
            }
            Ok(parse_cell_input(raw, original))
        }
    }
}

/// Return `(year, month, day, "HH:MM:SS")` for the current local wall-clock date/time.
pub fn current_local_date_time() -> (i32, u32, u32, String) {
    use chrono::Datelike;
    let now = chrono::Local::now();
    (
        now.year(),
        now.month(),
        now.day(),
        now.format("%H:%M:%S").to_string(),
    )
}

/// Return `(month_name, first_weekday_mon0, days_in_month)` for rendering a calendar picker.
pub fn calendar_month_grid(year: i32, month: u32) -> (&'static str, u32, u32) {
    let month = month.clamp(1, 12);
    let name = match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        _ => "December",
    };
    let first = NaiveDate::from_ymd_opt(year, month, 1)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
    let next_month = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
    .unwrap_or(first);
    let days = (next_month - first).num_days().max(28) as u32;
    let first_wd = first.weekday().num_days_from_monday();
    (name, first_wd, days)
}

/// `SELECT {columns} FROM {source}` returning at most `limit` rows, in the syntax of `engine`.
/// `source` is everything after `FROM`, such as a table name with an optional `WHERE`.
pub fn limited_select(columns: &str, source: &str, limit: usize, engine: EngineKind) -> String {
    // A column list laid out one per line gets `FROM` on its own line too.
    let (before, from) = if columns.starts_with('\n') {
        ("", "FROM")
    } else {
        (" ", " FROM")
    };
    let select = |top: &str| format!("{top}{before}{columns}{from} {source}");
    match engine {
        EngineKind::MsSql => format!("{};", select(&format!("SELECT TOP {limit}"))),
        EngineKind::Oracle => format!("{} FETCH FIRST {limit} ROWS ONLY;", select("SELECT")),
        _ => format!("{} LIMIT {limit};", select("SELECT")),
    }
}

/// Build a paginated table-viewer query with optional `WHERE` and `ORDER BY` clauses.
pub fn build_table_query(
    schema: &str,
    table: &str,
    engine: EngineKind,
    where_clause: Option<&str>,
    order_by: Option<&str>,
    limit: usize,
    offset: usize,
) -> String {
    let qname = qualified_table(schema, table, engine);
    let mut sql = format!("SELECT * FROM {qname}");

    if let Some(w) = where_clause.map(str::trim).filter(|s| !s.is_empty()) {
        sql.push_str(" WHERE ");
        sql.push_str(w);
    }
    if let Some(o) = order_by.map(str::trim).filter(|s| !s.is_empty()) {
        sql.push_str(" ORDER BY ");
        sql.push_str(o);
    }
    if engine == EngineKind::MsSql {
        if order_by.map(str::trim).filter(|s| !s.is_empty()).is_none() {
            sql.push_str(" ORDER BY (SELECT NULL)");
        }
        sql.push_str(&format!(
            " OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"
        ));
    } else if engine == EngineKind::Oracle {
        if offset > 0 {
            sql.push_str(&format!(
                " OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"
            ));
        } else {
            sql.push_str(&format!(" FETCH FIRST {limit} ROWS ONLY"));
        }
    } else {
        sql.push_str(&format!(" LIMIT {limit}"));
        if offset > 0 {
            sql.push_str(&format!(" OFFSET {offset}"));
        }
    }
    sql.push(';');
    sql
}

#[derive(Debug, Clone)]
pub struct CellEdit {
    pub row_ix: usize,
    pub col_ix: usize,
    pub column: String,
    pub old_value: CellValue,
    pub new_value: CellValue,
    pub pk_values: Vec<(String, CellValue)>,
}

#[derive(Debug, Clone)]
pub struct DeletedRow {
    pub row_ix: usize,
    pub pk_values: Vec<(String, CellValue)>,
}

#[derive(Debug, Clone)]
pub struct InsertedRow {
    pub values: Vec<(String, CellValue)>,
}

/// Tracks pending cell updates, row deletions, and row insertions for an editable table tab.
#[derive(Debug, Clone, Default)]
pub struct ChangeSet {
    pub schema: String,
    pub table: String,
    pub cell_edits: BTreeMap<(usize, usize), CellEdit>,
    pub deleted_rows: BTreeMap<usize, DeletedRow>,
    pub inserted_rows: Vec<InsertedRow>,
}

impl ChangeSet {
    pub fn new(schema: impl Into<String>, table: impl Into<String>) -> Self {
        Self {
            schema: schema.into(),
            table: table.into(),
            cell_edits: BTreeMap::new(),
            deleted_rows: BTreeMap::new(),
            inserted_rows: Vec::new(),
        }
    }

    pub fn set_cell_edit(&mut self, edit: CellEdit) {
        let key = (edit.row_ix, edit.col_ix);
        if edit.new_value == edit.old_value {
            self.cell_edits.remove(&key);
        } else {
            self.cell_edits.insert(key, edit);
        }
    }

    pub fn revert_cell(&mut self, row_ix: usize, col_ix: usize) -> bool {
        self.cell_edits.remove(&(row_ix, col_ix)).is_some()
    }

    pub fn toggle_delete_row(
        &mut self,
        row_ix: usize,
        pk_values: Vec<(String, CellValue)>,
    ) -> bool {
        if self.deleted_rows.remove(&row_ix).is_some() {
            false
        } else {
            self.deleted_rows
                .insert(row_ix, DeletedRow { row_ix, pk_values });
            true
        }
    }

    pub fn add_insert_row(&mut self, values: Vec<(String, CellValue)>) {
        self.inserted_rows.push(InsertedRow { values });
    }

    pub fn clear(&mut self) {
        self.cell_edits.clear();
        self.deleted_rows.clear();
        self.inserted_rows.clear();
    }

    pub fn pending_count(&self) -> usize {
        self.cell_edits.len() + self.deleted_rows.len() + self.inserted_rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending_count() == 0
    }

    pub fn dirty_cells_map(&self) -> HashMap<(usize, usize), CellValue> {
        self.cell_edits
            .iter()
            .map(|(&k, edit)| (k, edit.new_value.clone()))
            .collect()
    }

    pub fn deleted_rows_set(&self) -> HashSet<usize> {
        self.deleted_rows.keys().copied().collect()
    }

    /// Generate transactional SQL statements (grouped by row for UPDATEs).
    pub fn generate_sql(&self, engine: EngineKind) -> Vec<String> {
        let qtable = qualified_table(&self.schema, &self.table, engine);
        let mut stmts = Vec::new();

        // 1. Group cell updates by row (skipping rows also marked for deletion)
        let mut updates_by_row: BTreeMap<usize, Vec<&CellEdit>> = BTreeMap::new();
        for edit in self.cell_edits.values() {
            if !self.deleted_rows.contains_key(&edit.row_ix) {
                updates_by_row.entry(edit.row_ix).or_default().push(edit);
            }
        }

        for edits in updates_by_row.values() {
            let Some(first) = edits.first() else {
                continue;
            };
            let set_clauses: Vec<String> = edits
                .iter()
                .map(|e| {
                    format!(
                        "{} = {}",
                        quote_ident_for(&e.column, engine),
                        sql_literal(&e.new_value, engine)
                    )
                })
                .collect();
            let where_clause = format_pk_where(&first.pk_values, engine);
            stmts.push(format!(
                "UPDATE {qtable} SET {} WHERE {where_clause};",
                set_clauses.join(", ")
            ));
        }

        // 2. Row deletions
        for del in self.deleted_rows.values() {
            let where_clause = format_pk_where(&del.pk_values, engine);
            stmts.push(format!("DELETE FROM {qtable} WHERE {where_clause};"));
        }

        // 3. Row insertions
        for ins in &self.inserted_rows {
            if ins.values.is_empty() {
                continue;
            }
            let cols: Vec<String> = ins
                .values
                .iter()
                .map(|(c, _)| quote_ident_for(c, engine))
                .collect();
            let vals: Vec<String> = ins
                .values
                .iter()
                .map(|(_, v)| sql_literal(v, engine))
                .collect();
            stmts.push(format!(
                "INSERT INTO {qtable} ({}) VALUES ({});",
                cols.join(", "),
                vals.join(", ")
            ));
        }

        stmts
    }

    pub fn preview_script(&self, engine: EngineKind) -> String {
        let stmts = self.generate_sql(engine);
        if stmts.is_empty() {
            return "-- No pending changes".to_string();
        }
        let mut out = String::from("BEGIN;\n\n");
        for s in stmts {
            out.push_str(&s);
            out.push('\n');
        }
        out.push_str("\nCOMMIT;");
        out
    }
}

fn format_pk_where(pk_values: &[(String, CellValue)], engine: EngineKind) -> String {
    pk_values
        .iter()
        .map(|(col, val)| match val {
            CellValue::Null => format!("{} IS NULL", quote_ident_for(col, engine)),
            _ => format!(
                "{} = {}",
                quote_ident_for(col, engine),
                sql_literal(val, engine)
            ),
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[cfg(test)]
mod dialect_tests {
    use super::*;

    #[test]
    fn sql_server_uses_unicode_literals_and_top() {
        let text = CellValue::Text(Arc::from("O'Brien 漢"));
        assert_eq!(sql_literal(&text, EngineKind::MsSql), "N'O''Brien 漢'");
        assert_eq!(sql_literal(&text, EngineKind::Postgres), "'O''Brien 漢'");
        assert_eq!(
            limited_select("*", "[t]", 5, EngineKind::MsSql),
            "SELECT TOP 5 * FROM [t];"
        );
        assert_eq!(
            limited_select("\n    a,\n    b\n", "t", 5, EngineKind::Postgres),
            "SELECT\n    a,\n    b\nFROM t LIMIT 5;"
        );
        assert_eq!(
            build_table_query("dbo", "t", EngineKind::MsSql, None, None, 50, 100),
            "SELECT * FROM [dbo].[t] ORDER BY (SELECT NULL) OFFSET 100 ROWS FETCH NEXT 50 ROWS ONLY;"
        );
        assert_eq!(
            build_table_query("", "t", EngineKind::MsSql, Some("a = 1"), Some("a"), 50, 0),
            "SELECT * FROM [t] WHERE a = 1 ORDER BY a OFFSET 0 ROWS FETCH NEXT 50 ROWS ONLY;"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_grouped_updates_deletes_and_inserts() {
        let mut cs = ChangeSet::new("public", "users");
        let pk = vec![("id".to_string(), CellValue::Int(42))];
        cs.set_cell_edit(CellEdit {
            row_ix: 0,
            col_ix: 1,
            column: "full_name".to_string(),
            old_value: CellValue::Text(Arc::from("Alice")),
            new_value: CellValue::Text(Arc::from("Alice O'Brien")),
            pk_values: pk.clone(),
        });
        cs.set_cell_edit(CellEdit {
            row_ix: 0,
            col_ix: 2,
            column: "active".to_string(),
            old_value: CellValue::Bool(true),
            new_value: CellValue::Bool(false),
            pk_values: pk,
        });
        cs.toggle_delete_row(1, vec![("id".to_string(), CellValue::Int(99))]);
        cs.add_insert_row(vec![
            (
                "email".to_string(),
                CellValue::Text(Arc::from("new@acme.dev")),
            ),
            ("role".to_string(), CellValue::Text(Arc::from("engineer"))),
        ]);

        let sql = cs.generate_sql(EngineKind::Postgres);
        assert_eq!(sql.len(), 3);
        assert_eq!(
            sql[0],
            "UPDATE \"public\".\"users\" SET \"full_name\" = 'Alice O''Brien', \"active\" = FALSE WHERE \"id\" = 42;"
        );
        assert_eq!(
            sql[1],
            "DELETE FROM \"public\".\"users\" WHERE \"id\" = 99;"
        );
        assert_eq!(
            sql[2],
            "INSERT INTO \"public\".\"users\" (\"email\", \"role\") VALUES ('new@acme.dev', 'engineer');"
        );
    }

    #[test]
    fn builds_paginated_filtered_table_query() {
        let q = build_table_query(
            "public",
            "projects",
            EngineKind::Postgres,
            Some("status = 'active'"),
            Some("p99_latency_ms ASC"),
            50,
            100,
        );
        assert_eq!(
            q,
            "SELECT * FROM \"public\".\"projects\" WHERE status = 'active' ORDER BY p99_latency_ms ASC LIMIT 50 OFFSET 100;"
        );
    }

    #[test]
    fn validates_typed_cell_inputs_and_varchar_lengths() {
        assert_eq!(
            classify_column_type("character varying(50)"),
            ColumnInputKind::Text { max_len: Some(50) }
        );
        assert_eq!(classify_column_type("boolean"), ColumnInputKind::Boolean);
        assert_eq!(classify_column_type("date"), ColumnInputKind::Date);
        assert_eq!(
            classify_column_type("timestamptz"),
            ColumnInputKind::DateTime
        );

        assert!(
            validate_and_parse_cell_input("abc", "integer", true, "age", &CellValue::Int(10))
                .is_err()
        );
        assert_eq!(
            validate_and_parse_cell_input("42", "integer", false, "age", &CellValue::Int(10))
                .unwrap(),
            CellValue::Int(42)
        );
        assert!(
            validate_and_parse_cell_input(
                "abcdef",
                "varchar(5)",
                true,
                "code",
                &CellValue::Text(Arc::from(""))
            )
            .is_err()
        );
        assert!(
            validate_and_parse_cell_input("2026-02-31", "date", true, "dob", &CellValue::Null)
                .is_err()
        );
        assert!(
            validate_and_parse_cell_input("2026-02-28", "date", true, "dob", &CellValue::Null)
                .is_ok()
        );
        assert!(
            validate_and_parse_cell_input("NULL", "text", false, "name", &CellValue::Null).is_err()
        );
        let (name, _wd, days) = calendar_month_grid(2024, 2);
        assert_eq!(name, "February");
        assert_eq!(days, 29);
    }

    const ALL_ENGINES: [EngineKind; 12] = [
        EngineKind::Sqlite,
        EngineKind::Postgres,
        EngineKind::MySql,
        EngineKind::DuckDb,
        EngineKind::ClickHouse,
        EngineKind::Oracle,
        EngineKind::LibSql,
        EngineKind::MsSql,
        EngineKind::Snowflake,
        EngineKind::BigQuery,
        EngineKind::Redis,
        EngineKind::MongoDb,
    ];

    #[test]
    fn quote_ident_for_escapes_delimiters_per_engine() {
        for engine in [
            EngineKind::Sqlite,
            EngineKind::Postgres,
            EngineKind::DuckDb,
            EngineKind::Oracle,
            EngineKind::LibSql,
            EngineKind::Snowflake,
            EngineKind::Redis,
            EngineKind::MongoDb,
        ] {
            assert_eq!(quote_ident_for("a\"b", engine), "\"a\"\"b\"");
        }
        for engine in [
            EngineKind::MySql,
            EngineKind::ClickHouse,
            EngineKind::BigQuery,
        ] {
            assert_eq!(quote_ident_for("a`b", engine), "`a``b`");
        }
        assert_eq!(quote_ident_for("a]b", EngineKind::MsSql), "[a]]b]");
    }

    #[test]
    fn qualified_table_handles_all_twelve_engines_and_duckdb_main() {
        // Engines that always ignore schema
        for engine in [
            EngineKind::Sqlite,
            EngineKind::LibSql,
            EngineKind::Redis,
            EngineKind::MongoDb,
        ] {
            assert_eq!(qualified_table("ignored", "users", engine), "\"users\"");
            assert_eq!(qualified_table("", "users", engine), "\"users\"");
        }

        // DuckDB treats "" and "main" as unqualified, custom schemas as qualified
        assert_eq!(
            qualified_table("", "events", EngineKind::DuckDb),
            "\"events\""
        );
        assert_eq!(
            qualified_table("main", "events", EngineKind::DuckDb),
            "\"events\""
        );
        assert_eq!(
            qualified_table("analytics", "events", EngineKind::DuckDb),
            "\"analytics\".\"events\""
        );

        // Double-quoted schema.table engines
        for engine in [
            EngineKind::Postgres,
            EngineKind::Oracle,
            EngineKind::Snowflake,
        ] {
            assert_eq!(qualified_table("", "orders", engine), "\"orders\"");
            assert_eq!(
                qualified_table("sales", "orders", engine),
                "\"sales\".\"orders\""
            );
        }

        // Backtick schema.table engines
        for engine in [
            EngineKind::MySql,
            EngineKind::ClickHouse,
            EngineKind::BigQuery,
        ] {
            assert_eq!(qualified_table("", "orders", engine), "`orders`");
            assert_eq!(
                qualified_table("sales", "orders", engine),
                "`sales`.`orders`"
            );
        }

        // Bracket schema.table engine (MSSQL)
        assert_eq!(qualified_table("", "orders", EngineKind::MsSql), "[orders]");
        assert_eq!(
            qualified_table("dbo", "orders", EngineKind::MsSql),
            "[dbo].[orders]"
        );
    }

    #[test]
    fn sql_literal_covers_all_variants_and_all_twelve_engines() {
        for engine in ALL_ENGINES {
            assert_eq!(sql_literal(&CellValue::Null, engine), "NULL");
            assert_eq!(sql_literal(&CellValue::Int(-123), engine), "-123");
            assert_eq!(sql_literal(&CellValue::Float(3.25), engine), "3.25");
            assert_eq!(sql_literal(&CellValue::Float(f64::NAN), engine), "NULL");
            assert_eq!(
                sql_literal(&CellValue::Float(f64::INFINITY), engine),
                "NULL"
            );
            assert_eq!(
                sql_literal(&CellValue::Float(f64::NEG_INFINITY), engine),
                "NULL"
            );
            assert_eq!(
                sql_literal(&CellValue::Decimal(Arc::from("99.95")), engine),
                "99.95"
            );
            assert_eq!(
                sql_literal(
                    &CellValue::Timestamp(Arc::from("2026-01-01 00:00:00")),
                    engine
                ),
                "'2026-01-01 00:00:00'"
            );
            assert_eq!(
                sql_literal(
                    &CellValue::Uuid(Arc::from("550e8400-e29b-41d4-a716-446655440000")),
                    engine
                ),
                "'550e8400-e29b-41d4-a716-446655440000'"
            );
        }

        // Booleans: TRUE/FALSE vs 1/0
        for engine in [
            EngineKind::Postgres,
            EngineKind::MySql,
            EngineKind::DuckDb,
            EngineKind::ClickHouse,
            EngineKind::Snowflake,
            EngineKind::BigQuery,
            EngineKind::Redis,
            EngineKind::MongoDb,
        ] {
            assert_eq!(sql_literal(&CellValue::Bool(true), engine), "TRUE");
            assert_eq!(sql_literal(&CellValue::Bool(false), engine), "FALSE");
        }
        for engine in [
            EngineKind::Sqlite,
            EngineKind::Oracle,
            EngineKind::LibSql,
            EngineKind::MsSql,
        ] {
            assert_eq!(sql_literal(&CellValue::Bool(true), engine), "1");
            assert_eq!(sql_literal(&CellValue::Bool(false), engine), "0");
        }

        // MsSql uses N'...' for Text and Json
        let json = CellValue::Json(Arc::from("{\"k\":\"a'b\"}"));
        assert_eq!(sql_literal(&json, EngineKind::MsSql), "N'{\"k\":\"a''b\"}'");
        assert_eq!(
            sql_literal(&json, EngineKind::Postgres),
            "'{\"k\":\"a''b\"}'"
        );

        // Bytes across all 6 dialect encodings (covering all 12 engines)
        let raw = CellValue::Bytes(Arc::from(&[0xde_u8, 0xad, 0x05][..]));
        for engine in [
            EngineKind::Sqlite,
            EngineKind::MySql,
            EngineKind::LibSql,
            EngineKind::Snowflake,
            EngineKind::BigQuery,
        ] {
            assert_eq!(sql_literal(&raw, engine), "X'dead05'");
        }
        assert_eq!(sql_literal(&raw, EngineKind::MsSql), "0xdead05");
        assert_eq!(
            sql_literal(&raw, EngineKind::Postgres),
            "'\\xdead05'::bytea"
        );
        assert_eq!(sql_literal(&raw, EngineKind::DuckDb), "'\\xdead05'::bytea");
        assert_eq!(sql_literal(&raw, EngineKind::ClickHouse), "unhex('dead05')");
        assert_eq!(sql_literal(&raw, EngineKind::Oracle), "HEXTORAW('dead05')");
        assert_eq!(sql_literal(&raw, EngineKind::Redis), "'dead05'");
        assert_eq!(sql_literal(&raw, EngineKind::MongoDb), "'dead05'");
    }

    #[test]
    fn parse_cell_input_handles_all_variants_and_fallbacks() {
        assert_eq!(
            parse_cell_input("  null ", &CellValue::Int(1)),
            CellValue::Null
        );
        assert_eq!(
            parse_cell_input("42", &CellValue::Int(0)),
            CellValue::Int(42)
        );
        assert_eq!(
            parse_cell_input("not_int", &CellValue::Int(0)),
            CellValue::Text(Arc::from("not_int"))
        );

        assert_eq!(
            parse_cell_input("2.5", &CellValue::Float(0.0)),
            CellValue::Float(2.5)
        );
        assert_eq!(
            parse_cell_input("bad_float", &CellValue::Float(0.0)),
            CellValue::Text(Arc::from("bad_float"))
        );

        for t in ["true", "T", "1"] {
            assert_eq!(
                parse_cell_input(t, &CellValue::Bool(false)),
                CellValue::Bool(true)
            );
        }
        for f in ["false", "F", "0"] {
            assert_eq!(
                parse_cell_input(f, &CellValue::Bool(true)),
                CellValue::Bool(false)
            );
        }
        assert_eq!(
            parse_cell_input("maybe", &CellValue::Bool(true)),
            CellValue::Text(Arc::from("maybe"))
        );

        assert_eq!(
            parse_cell_input("{\"x\":1}", &CellValue::Json(Arc::from("{}"))),
            CellValue::Json(Arc::from("{\"x\":1}"))
        );
        assert_eq!(
            parse_cell_input("2026-01-01", &CellValue::Timestamp(Arc::from(""))),
            CellValue::Timestamp(Arc::from("2026-01-01"))
        );
        assert_eq!(
            parse_cell_input("abc", &CellValue::Uuid(Arc::from(""))),
            CellValue::Uuid(Arc::from("abc"))
        );
        assert_eq!(
            parse_cell_input("  12.34  ", &CellValue::Decimal(Arc::from("0"))),
            CellValue::Decimal(Arc::from("12.34"))
        );
        assert_eq!(
            parse_cell_input("raw", &CellValue::Null),
            CellValue::Text(Arc::from("raw"))
        );
        assert_eq!(
            parse_cell_input("raw", &CellValue::Text(Arc::from("old"))),
            CellValue::Text(Arc::from("raw"))
        );
        assert_eq!(
            parse_cell_input("raw", &CellValue::Bytes(Arc::from(&[][..]))),
            CellValue::Text(Arc::from("raw"))
        );
    }

    #[test]
    fn classify_column_type_covers_all_type_families() {
        assert_eq!(classify_column_type("bit"), ColumnInputKind::Boolean);
        assert_eq!(classify_column_type("BOOL"), ColumnInputKind::Boolean);

        assert_eq!(
            classify_column_type("smallint unsigned"),
            ColumnInputKind::Integer {
                min: i16::MIN as i64,
                max: i16::MAX as i64,
            }
        );
        assert_eq!(
            classify_column_type("smallserial"),
            ColumnInputKind::Integer {
                min: i16::MIN as i64,
                max: i16::MAX as i64,
            }
        );
        assert_eq!(
            classify_column_type("int unsigned"),
            ColumnInputKind::Integer {
                min: i32::MIN as i64,
                max: i32::MAX as i64,
            }
        );
        assert_eq!(
            classify_column_type("mediumint"),
            ColumnInputKind::Integer {
                min: i32::MIN as i64,
                max: i32::MAX as i64,
            }
        );
        for big in ["bigint", "int8", "bigserial", "tinyint", "uint64", "int64"] {
            assert_eq!(
                classify_column_type(big),
                ColumnInputKind::Integer {
                    min: i64::MIN,
                    max: i64::MAX,
                }
            );
        }

        for flt in [
            "numeric(10,2)",
            "decimal(18, 4)",
            "double precision",
            "money",
            "binary_double",
        ] {
            assert_eq!(classify_column_type(flt), ColumnInputKind::Float);
        }

        assert_eq!(classify_column_type("datetime2"), ColumnInputKind::DateTime);
        assert_eq!(
            classify_column_type("timestamp without time zone"),
            ColumnInputKind::DateTime
        );
        assert_eq!(classify_column_type("time"), ColumnInputKind::Time);
        assert_eq!(
            classify_column_type("time with time zone"),
            ColumnInputKind::Time
        );
        assert_eq!(classify_column_type("json"), ColumnInputKind::Json);
        assert_eq!(classify_column_type("jsonb"), ColumnInputKind::Json);
        assert_eq!(classify_column_type("uuid"), ColumnInputKind::Uuid);
        assert_eq!(
            classify_column_type("uniqueidentifier"),
            ColumnInputKind::Uuid
        );
        assert_eq!(
            classify_column_type("char(0)"),
            ColumnInputKind::Text { max_len: None }
        );
        assert_eq!(
            classify_column_type("varchar(12)"),
            ColumnInputKind::Text { max_len: Some(12) }
        );
        assert_eq!(
            classify_column_type("char(8, 2)"),
            ColumnInputKind::Text { max_len: Some(8) }
        );
        assert_eq!(
            classify_column_type("xml"),
            ColumnInputKind::Text { max_len: None }
        );
    }

    #[test]
    fn validate_and_parse_cell_input_covers_all_types_and_bounds() {
        // NULL when nullable
        assert_eq!(
            validate_and_parse_cell_input("NULL", "integer", true, "n", &CellValue::Int(1))
                .unwrap(),
            CellValue::Null
        );

        // Booleans: yes/no/1/0/true/false/t/f + invalid
        for truthy in ["true", "t", "1", "yes", "YES"] {
            assert_eq!(
                validate_and_parse_cell_input(truthy, "boolean", false, "b", &CellValue::Null)
                    .unwrap(),
                CellValue::Bool(true)
            );
        }
        for falsy in ["false", "f", "0", "no", "NO"] {
            assert_eq!(
                validate_and_parse_cell_input(falsy, "boolean", false, "b", &CellValue::Null)
                    .unwrap(),
                CellValue::Bool(false)
            );
        }
        assert!(
            validate_and_parse_cell_input("nope", "boolean", false, "b", &CellValue::Null).is_err()
        );

        // Integer overflow on i16 and i32
        assert!(
            validate_and_parse_cell_input("32768", "smallint", false, "s", &CellValue::Null)
                .is_err()
        );
        assert!(
            validate_and_parse_cell_input("-32769", "smallint", false, "s", &CellValue::Null)
                .is_err()
        );
        assert_eq!(
            validate_and_parse_cell_input("32767", "smallint", false, "s", &CellValue::Null)
                .unwrap(),
            CellValue::Int(32767)
        );
        assert!(
            validate_and_parse_cell_input("2147483648", "int4", false, "i", &CellValue::Null)
                .is_err()
        );

        // Float: invalid string, non-finite rejected, float vs Decimal preservation
        assert!(
            validate_and_parse_cell_input("xyz", "double", false, "f", &CellValue::Null).is_err()
        );
        assert!(
            validate_and_parse_cell_input("NaN", "double", false, "f", &CellValue::Null).is_err()
        );
        assert!(
            validate_and_parse_cell_input("inf", "double", false, "f", &CellValue::Null).is_err()
        );
        assert_eq!(
            validate_and_parse_cell_input("3.5", "double", false, "f", &CellValue::Null).unwrap(),
            CellValue::Float(3.5)
        );
        assert_eq!(
            validate_and_parse_cell_input("12.30", "numeric(10,2)", false, "p", &CellValue::Null)
                .unwrap(),
            CellValue::Decimal(Arc::from("12.30"))
        );
        assert_eq!(
            validate_and_parse_cell_input(
                "12.30",
                "float8",
                false,
                "p",
                &CellValue::Decimal(Arc::from("1.00"))
            )
            .unwrap(),
            CellValue::Decimal(Arc::from("12.30"))
        );

        // DateTime: all 7 formats + invalid
        for dt in [
            "2026-05-14T12:34:56Z",
            "2026-05-14 12:34:56",
            "2026-05-14 12:34:56.123456",
            "2026-05-14T12:34:56",
            "2026-05-14T12:34:56.789",
            "2026-05-14 12:34",
            "2026-05-14",
        ] {
            assert_eq!(
                validate_and_parse_cell_input(dt, "timestamp", false, "ts", &CellValue::Null)
                    .unwrap(),
                CellValue::Timestamp(Arc::from(dt))
            );
        }
        assert!(
            validate_and_parse_cell_input("not-a-date", "timestamp", false, "ts", &CellValue::Null)
                .is_err()
        );

        // Time: all 3 formats + invalid
        for tm in ["08:30:00", "08:30:00.500", "08:30"] {
            assert_eq!(
                validate_and_parse_cell_input(tm, "time", false, "t", &CellValue::Null).unwrap(),
                CellValue::Timestamp(Arc::from(tm))
            );
        }
        assert!(
            validate_and_parse_cell_input("25:99:00", "time", false, "t", &CellValue::Null)
                .is_err()
        );

        // Json
        assert_eq!(
            validate_and_parse_cell_input("[1,2]", "jsonb", false, "j", &CellValue::Null).unwrap(),
            CellValue::Json(Arc::from("[1,2]"))
        );
        assert!(
            validate_and_parse_cell_input("{bad", "json", false, "j", &CellValue::Null).is_err()
        );

        // Uuid
        let u = "550e8400-e29b-41d4-a716-446655440000";
        assert_eq!(
            validate_and_parse_cell_input(u, "uuid", false, "id", &CellValue::Null).unwrap(),
            CellValue::Uuid(Arc::from(u))
        );
        assert!(
            validate_and_parse_cell_input("not-a-uuid", "uuid", false, "id", &CellValue::Null)
                .is_err()
        );

        // Multibyte UTF-8 max_len counts characters, not bytes
        assert_eq!(
            validate_and_parse_cell_input(
                "日本語",
                "varchar(3)",
                false,
                "label",
                &CellValue::Text(Arc::from(""))
            )
            .unwrap(),
            CellValue::Text(Arc::from("日本語"))
        );
        assert!(
            validate_and_parse_cell_input(
                "日本語!",
                "varchar(3)",
                false,
                "label",
                &CellValue::Text(Arc::from(""))
            )
            .is_err()
        );
    }

    #[test]
    fn calendar_month_grid_clamping_rollover_and_all_month_names() {
        let expected = [
            (1, "January", 31),
            (2, "February", 28),
            (3, "March", 31),
            (4, "April", 30),
            (5, "May", 31),
            (6, "June", 30),
            (7, "July", 31),
            (8, "August", 31),
            (9, "September", 30),
            (10, "October", 31),
            (11, "November", 30),
            (12, "December", 31),
        ];
        for (m, expected_name, expected_days) in expected {
            let (name, wd, days) = calendar_month_grid(2025, m);
            assert_eq!(name, expected_name);
            assert_eq!(days, expected_days);
            assert!(wd < 7);
        }

        // Clamping 0 -> January, 13 -> December (also exercises Dec->Jan rollover)
        assert_eq!(calendar_month_grid(2025, 0), calendar_month_grid(2025, 1));
        assert_eq!(calendar_month_grid(2025, 13), calendar_month_grid(2025, 12));
    }

    #[test]
    fn limited_select_and_build_table_query_across_dialects() {
        assert_eq!(
            limited_select("id, name", "\"users\"", 10, EngineKind::Oracle),
            "SELECT id, name FROM \"users\" FETCH FIRST 10 ROWS ONLY;"
        );
        assert_eq!(
            limited_select("*", "`items`", 25, EngineKind::MySql),
            "SELECT * FROM `items` LIMIT 25;"
        );

        // Oracle offset = 0 vs offset > 0
        assert_eq!(
            build_table_query("HR", "EMP", EngineKind::Oracle, None, None, 20, 0),
            "SELECT * FROM \"HR\".\"EMP\" FETCH FIRST 20 ROWS ONLY;"
        );
        assert_eq!(
            build_table_query(
                "HR",
                "EMP",
                EngineKind::Oracle,
                Some("   "),
                Some("  "),
                20,
                40
            ),
            "SELECT * FROM \"HR\".\"EMP\" OFFSET 40 ROWS FETCH NEXT 20 ROWS ONLY;"
        );

        // DuckDB main vs custom schema, SQLite, MySQL, whitespace clauses ignored
        assert_eq!(
            build_table_query("main", "logs", EngineKind::DuckDb, Some("  "), None, 10, 0),
            "SELECT * FROM \"logs\" LIMIT 10;"
        );
        assert_eq!(
            build_table_query(
                "raw",
                "logs",
                EngineKind::DuckDb,
                None,
                Some("ts DESC"),
                10,
                5
            ),
            "SELECT * FROM \"raw\".\"logs\" ORDER BY ts DESC LIMIT 10 OFFSET 5;"
        );
        assert_eq!(
            build_table_query("main", "notes", EngineKind::Sqlite, None, None, 15, 0),
            "SELECT * FROM \"notes\" LIMIT 15;"
        );
        assert_eq!(
            build_table_query(
                "shop",
                "orders",
                EngineKind::MySql,
                Some("total > 0"),
                None,
                50,
                0
            ),
            "SELECT * FROM `shop`.`orders` WHERE total > 0 LIMIT 50;"
        );
    }

    #[test]
    fn changeset_lifecycle_noop_revert_delete_suppression_composite_pk_and_preview() {
        let mut cs = ChangeSet::new("public", "items");
        assert!(cs.is_empty());
        assert_eq!(cs.pending_count(), 0);
        assert_eq!(
            cs.preview_script(EngineKind::Postgres),
            "-- No pending changes"
        );

        let comp_pk = vec![
            ("tenant_id".to_string(), CellValue::Int(7)),
            ("sub_id".to_string(), CellValue::Null),
        ];

        // Normal edit then no-op edit removes it
        cs.set_cell_edit(CellEdit {
            row_ix: 0,
            col_ix: 2,
            column: "title".to_string(),
            old_value: CellValue::Text(Arc::from("old")),
            new_value: CellValue::Text(Arc::from("new")),
            pk_values: comp_pk.clone(),
        });
        assert_eq!(cs.pending_count(), 1);
        assert!(!cs.is_empty());
        assert_eq!(
            cs.dirty_cells_map().get(&(0, 2)),
            Some(&CellValue::Text(Arc::from("new")))
        );

        cs.set_cell_edit(CellEdit {
            row_ix: 0,
            col_ix: 2,
            column: "title".to_string(),
            old_value: CellValue::Text(Arc::from("old")),
            new_value: CellValue::Text(Arc::from("old")),
            pk_values: comp_pk.clone(),
        });
        assert!(cs.is_empty());
        assert!(!cs.revert_cell(0, 2));

        // Add two edits on different rows, revert one
        cs.set_cell_edit(CellEdit {
            row_ix: 0,
            col_ix: 2,
            column: "title".to_string(),
            old_value: CellValue::Text(Arc::from("old")),
            new_value: CellValue::Text(Arc::from("updated")),
            pk_values: comp_pk.clone(),
        });
        cs.set_cell_edit(CellEdit {
            row_ix: 1,
            col_ix: 2,
            column: "title".to_string(),
            old_value: CellValue::Text(Arc::from("x")),
            new_value: CellValue::Text(Arc::from("y")),
            pk_values: vec![("tenant_id".to_string(), CellValue::Int(8))],
        });
        assert!(cs.revert_cell(1, 2));
        assert!(!cs.revert_cell(1, 2));

        // Edit on row 2 will be suppressed when row 2 is marked deleted
        cs.set_cell_edit(CellEdit {
            row_ix: 2,
            col_ix: 2,
            column: "title".to_string(),
            old_value: CellValue::Text(Arc::from("a")),
            new_value: CellValue::Text(Arc::from("b")),
            pk_values: vec![("tenant_id".to_string(), CellValue::Int(9))],
        });
        assert!(cs.toggle_delete_row(2, vec![("tenant_id".to_string(), CellValue::Int(9))]));
        assert!(cs.deleted_rows_set().contains(&2));
        // Untoggle then re-toggle
        assert!(!cs.toggle_delete_row(2, vec![("tenant_id".to_string(), CellValue::Int(9))]));
        assert!(!cs.deleted_rows_set().contains(&2));
        assert!(cs.toggle_delete_row(2, vec![("tenant_id".to_string(), CellValue::Int(9))]));

        // Empty inserted row is skipped in SQL generation
        cs.add_insert_row(Vec::new());
        cs.add_insert_row(vec![(
            "title".to_string(),
            CellValue::Text(Arc::from("fresh")),
        )]);

        let sql = cs.generate_sql(EngineKind::Postgres);
        assert_eq!(sql.len(), 3);
        assert_eq!(
            sql[0],
            "UPDATE \"public\".\"items\" SET \"title\" = 'updated' WHERE \"tenant_id\" = 7 AND \"sub_id\" IS NULL;"
        );
        assert_eq!(
            sql[1],
            "DELETE FROM \"public\".\"items\" WHERE \"tenant_id\" = 9;"
        );
        assert_eq!(
            sql[2],
            "INSERT INTO \"public\".\"items\" (\"title\") VALUES ('fresh');"
        );

        let script = cs.preview_script(EngineKind::Postgres);
        assert!(script.starts_with("BEGIN;\n\n"));
        assert!(script.contains(&sql[0]));
        assert!(script.ends_with("\nCOMMIT;"));

        cs.clear();
        assert!(cs.is_empty());
        assert_eq!(cs.pending_count(), 0);
        assert!(cs.dirty_cells_map().is_empty());
        assert!(cs.deleted_rows_set().is_empty());
    }

    #[test]
    fn parses_enum_check_in_binary_and_time_hms_ms() {
        assert_eq!(
            parse_enum_values_from_type("enum('draft','published','it''s')"),
            Some(vec![
                "draft".to_string(),
                "published".to_string(),
                "it's".to_string()
            ])
        );
        assert_eq!(
            extract_check_in_values("status IN ('open', 'closed')"),
            Some(vec!["open".to_string(), "closed".to_string()])
        );
        assert_eq!(classify_column_type("bytea"), ColumnInputKind::Binary);
        assert_eq!(
            classify_column_type_with_meta("text", &["a".into(), "b".into()]),
            ColumnInputKind::Enum(vec!["a".into(), "b".into()])
        );
        assert_eq!(
            parse_time_hms_ms("14:35:09.250"),
            Some("14:35:09.250".to_string())
        );
        assert_eq!(parse_time_hms_ms("09:05"), Some("09:05:00".to_string()));
        assert_eq!(parse_time_hms_ms("99:99"), None);
    }
}

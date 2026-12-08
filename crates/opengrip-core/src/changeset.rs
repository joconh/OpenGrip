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

/// High-level input kind inferred from a SQL column's declared data type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnInputKind {
    Boolean,
    Integer { min: i64, max: i64 },
    Float,
    Date,
    DateTime,
    Time,
    Json,
    Uuid,
    Text { max_len: Option<usize> },
}

fn parse_paren_length(lower: &str) -> Option<usize> {
    let start = lower.find('(')?;
    let rest = &lower[start + 1..];
    let end = rest.find(|c| c == ')' || c == ',')?;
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
}

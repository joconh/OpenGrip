use crate::changeset::{qualified_table, quote_ident, sql_literal};
use crate::{CellValue, EngineKind, QueryResult};
use std::sync::Arc;

impl QueryResult {
    /// Export all rows as newline-delimited JSON (JSONL).
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            let mut map = serde_json::Map::with_capacity(self.columns.len());
            for (col, val) in self.columns.iter().zip(row.iter()) {
                map.insert(col.name.clone(), val.to_json_value());
            }
            if let Ok(line) = serde_json::to_string(&serde_json::Value::Object(map)) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }

    /// Export all rows as a GitHub-Flavored Markdown table.
    pub fn to_markdown(&self) -> String {
        if self.columns.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        let headers: Vec<String> = self
            .columns
            .iter()
            .map(|c| escape_md(&c.name))
            .collect();
        out.push_str(&format!("| {} |\n", headers.join(" | ")));
        let sep: Vec<&str> = self.columns.iter().map(|_| "---").collect();
        out.push_str(&format!("| {} |\n", sep.join(" | ")));
        for row in &self.rows {
            let cells: Vec<String> = row.iter().map(|c| escape_md(&c.display_text())).collect();
            out.push_str(&format!("| {} |\n", cells.join(" | ")));
        }
        out
    }

    /// Export all rows as SQL `INSERT INTO` statements.
    pub fn to_sql_inserts(&self, schema: &str, table: &str, engine: EngineKind) -> String {
        if self.columns.is_empty() || self.rows.is_empty() {
            return String::new();
        }
        let qtable = qualified_table(schema, table, engine);
        let cols: Vec<String> = self.columns.iter().map(|c| quote_ident(&c.name)).collect();
        let col_list = cols.join(", ");
        let mut out = String::new();
        for row in &self.rows {
            let vals: Vec<String> = row.iter().map(|v| sql_literal(v, engine)).collect();
            out.push_str(&format!(
                "INSERT INTO {qtable} ({col_list}) VALUES ({});\n",
                vals.join(", ")
            ));
        }
        out
    }

    pub fn row_to_json_pretty(&self, row_ix: usize) -> Option<String> {
        let row = self.rows.get(row_ix)?;
        let mut map = serde_json::Map::with_capacity(self.columns.len());
        for (col, val) in self.columns.iter().zip(row.iter()) {
            map.insert(col.name.clone(), val.to_json_value());
        }
        serde_json::to_string_pretty(&serde_json::Value::Object(map)).ok()
    }

    pub fn row_to_sql_insert(
        &self,
        row_ix: usize,
        schema: &str,
        table: &str,
        engine: EngineKind,
    ) -> Option<String> {
        let row = self.rows.get(row_ix)?;
        let qtable = qualified_table(schema, table, engine);
        let cols: Vec<String> = self.columns.iter().map(|c| quote_ident(&c.name)).collect();
        let vals: Vec<String> = row.iter().map(|v| sql_literal(v, engine)).collect();
        Some(format!(
            "INSERT INTO {qtable} ({}) VALUES ({});",
            cols.join(", "),
            vals.join(", ")
        ))
    }

    pub fn row_to_markdown(&self, row_ix: usize) -> Option<String> {
        let row = self.rows.get(row_ix)?;
        let headers: Vec<String> = self.columns.iter().map(|c| escape_md(&c.name)).collect();
        let sep: Vec<&str> = self.columns.iter().map(|_| "---").collect();
        let cells: Vec<String> = row.iter().map(|c| escape_md(&c.display_text())).collect();
        Some(format!(
            "| {} |\n| {} |\n| {} |",
            headers.join(" | "),
            sep.join(" | "),
            cells.join(" | ")
        ))
    }
}

fn escape_md(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// Parse RFC-4180 CSV text into `(headers, rows)`.
pub fn parse_csv(input: &str) -> Result<(Vec<String>, Vec<Vec<String>>), String> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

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
        } else {
            match ch {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    current_row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    current_row.push(std::mem::take(&mut field));
                    if !(current_row.len() == 1 && current_row[0].is_empty()) {
                        records.push(std::mem::take(&mut current_row));
                    } else {
                        current_row.clear();
                    }
                }
                '\n' => {
                    current_row.push(std::mem::take(&mut field));
                    if !(current_row.len() == 1 && current_row[0].is_empty()) {
                        records.push(std::mem::take(&mut current_row));
                    } else {
                        current_row.clear();
                    }
                }
                _ => field.push(ch),
            }
        }
    }

    if in_quotes {
        return Err("Unterminated quoted field in CSV".to_string());
    }

    if !field.is_empty() || !current_row.is_empty() {
        current_row.push(field);
        records.push(current_row);
    }

    let Some((headers, data)) = records.split_first() else {
        return Err("CSV file is empty".to_string());
    };
    if headers.is_empty() || headers.iter().all(|h| h.trim().is_empty()) {
        return Err("CSV header row is empty".to_string());
    }

    Ok((
        headers.iter().map(|h| h.trim().to_string()).collect(),
        data.to_vec(),
    ))
}

/// Convert a CSV payload into transactional `INSERT` statements for the target table.
pub fn csv_to_insert_statements(
    schema: &str,
    table: &str,
    engine: EngineKind,
    csv_text: &str,
) -> Result<Vec<String>, String> {
    let (headers, rows) = parse_csv(csv_text)?;
    let qtable = qualified_table(schema, table, engine);
    let cols_sql: Vec<String> = headers.iter().map(|h| quote_ident(h)).collect();
    let col_list = cols_sql.join(", ");

    let mut stmts = Vec::with_capacity(rows.len());
    for (row_idx, row) in rows.iter().enumerate() {
        if row.len() != headers.len() {
            return Err(format!(
                "CSV row {} has {} column(s), expected {}",
                row_idx + 2,
                row.len(),
                headers.len()
            ));
        }
        let vals: Vec<String> = row
            .iter()
            .map(|raw| {
                let val = if raw.is_empty() || raw.eq_ignore_ascii_case("NULL") {
                    CellValue::Null
                } else if let Ok(i) = raw.parse::<i64>() {
                    CellValue::Int(i)
                } else if let Ok(f) = raw.parse::<f64>() {
                    CellValue::Float(f)
                } else {
                    CellValue::Text(Arc::from(raw.as_str()))
                };
                sql_literal(&val, engine)
            })
            .collect();
        stmts.push(format!(
            "INSERT INTO {qtable} ({col_list}) VALUES ({});",
            vals.join(", ")
        ));
    }

    Ok(stmts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColumnMeta;

    #[test]
    fn parses_quoted_csv_and_generates_inserts() {
        let csv = "name,plan,seats\n\"Acme, Inc.\",\"pro \"\"tier\"\"\",25\nFerris,free,NULL\n";
        let stmts = csv_to_insert_statements("main", "organizations", EngineKind::Sqlite, csv)
            .unwrap();
        assert_eq!(stmts.len(), 2);
        assert_eq!(
            stmts[0],
            "INSERT INTO \"organizations\" (\"name\", \"plan\", \"seats\") VALUES ('Acme, Inc.', 'pro \"tier\"', 25);"
        );
        assert_eq!(
            stmts[1],
            "INSERT INTO \"organizations\" (\"name\", \"plan\", \"seats\") VALUES ('Ferris', 'free', NULL);"
        );
    }

    #[test]
    fn exports_jsonl_markdown_and_sql() {
        let res = QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".to_string(),
                    type_name: "int4".to_string(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "name".to_string(),
                    type_name: "text".to_string(),
                    nullable: Some(false),
                },
            ],
            rows: vec![vec![CellValue::Int(1), CellValue::Text(Arc::from("OpenGrip"))]],
            rows_affected: None,
            elapsed_ms: 2,
            truncated: false,
        };
        assert!(res.to_jsonl().contains("\"OpenGrip\""));
        assert!(res.to_markdown().contains("| id | name |"));
        assert!(
            res.to_sql_inserts("public", "apps", EngineKind::Postgres)
                .contains("INSERT INTO \"public\".\"apps\"")
        );
    }
}

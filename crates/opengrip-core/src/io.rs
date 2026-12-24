use crate::changeset::{qualified_table, quote_ident_for, sql_literal};
use crate::{CellValue, EngineKind, QueryResult};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DataExtractorFormat {
    #[default]
    Csv,
    Tsv,
    Json,
    Jsonl,
    SqlInsert,
    SqlWhere,
    SqlUpdate,
    Markdown,
    PlainValues,
}

impl DataExtractorFormat {
    pub const ALL: &'static [DataExtractorFormat] = &[
        DataExtractorFormat::Csv,
        DataExtractorFormat::Tsv,
        DataExtractorFormat::Json,
        DataExtractorFormat::Jsonl,
        DataExtractorFormat::SqlInsert,
        DataExtractorFormat::SqlWhere,
        DataExtractorFormat::SqlUpdate,
        DataExtractorFormat::Markdown,
        DataExtractorFormat::PlainValues,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::Jsonl => "jsonl",
            Self::SqlInsert => "sql-insert",
            Self::SqlWhere => "sql-where",
            Self::SqlUpdate => "sql-update",
            Self::Markdown => "markdown",
            Self::PlainValues => "plain",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "tsv" => Self::Tsv,
            "json" => Self::Json,
            "jsonl" => Self::Jsonl,
            "sql-insert" => Self::SqlInsert,
            "sql-where" => Self::SqlWhere,
            "sql-update" => Self::SqlUpdate,
            "markdown" => Self::Markdown,
            "plain" => Self::PlainValues,
            _ => Self::Csv,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV (Tab-Separated)",
            Self::Json => "JSON",
            Self::Jsonl => "JSON Lines (JSONL)",
            Self::SqlInsert => "SQL INSERT",
            Self::SqlWhere => "SQL WHERE Clause",
            Self::SqlUpdate => "SQL UPDATE",
            Self::Markdown => "Markdown Table",
            Self::PlainValues => "Plain Values",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Json => "JSON",
            Self::Jsonl => "JSONL",
            Self::SqlInsert => "INSERT",
            Self::SqlWhere => "WHERE",
            Self::SqlUpdate => "UPDATE",
            Self::Markdown => "MD",
            Self::PlainValues => "Values",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::Jsonl => "jsonl",
            Self::SqlInsert | Self::SqlWhere | Self::SqlUpdate => "sql",
            Self::Markdown => "md",
            Self::PlainValues => "txt",
        }
    }

    pub fn preview_language(self) -> &'static str {
        match self {
            Self::Json | Self::Jsonl => "json",
            Self::SqlInsert | Self::SqlWhere | Self::SqlUpdate => "sql",
            Self::Markdown => "markdown",
            _ => "text",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CsvDelimiter {
    #[default]
    Comma,
    Semicolon,
    Tab,
}

impl CsvDelimiter {
    pub const ALL: &'static [CsvDelimiter] = &[
        CsvDelimiter::Comma,
        CsvDelimiter::Semicolon,
        CsvDelimiter::Tab,
    ];

    pub fn as_char(self) -> char {
        match self {
            Self::Comma => ',',
            Self::Semicolon => ';',
            Self::Tab => '\t',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Comma => "Comma (,)",
            Self::Semicolon => "Semicolon (;)",
            Self::Tab => "Tab (\\t)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub format: DataExtractorFormat,
    pub include_headers: bool,
    pub delimiter: CsvDelimiter,
    pub schema: String,
    pub table: String,
    pub engine: EngineKind,
    pub max_rows: Option<usize>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: DataExtractorFormat::Csv,
            include_headers: true,
            delimiter: CsvDelimiter::Comma,
            schema: String::new(),
            table: "table_name".to_string(),
            engine: EngineKind::Postgres,
            max_rows: None,
        }
    }
}

/// Multi-row and multi-column cell selection for results grid copying & exporting.
#[derive(Debug, Clone, Default)]
pub struct CellSelection {
    pub anchor: Option<(usize, usize)>,
    pub cells: HashSet<(usize, usize)>,
}

impl CellSelection {
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    pub fn contains(&self, row: usize, col: usize) -> bool {
        self.cells.contains(&(row, col))
    }

    pub fn clear(&mut self) {
        self.anchor = None;
        self.cells.clear();
    }

    pub fn select_single(&mut self, row: usize, col: usize) {
        self.cells.clear();
        self.anchor = Some((row, col));
        self.cells.insert((row, col));
    }

    pub fn toggle_cell(&mut self, row: usize, col: usize) {
        if !self.cells.remove(&(row, col)) {
            self.cells.insert((row, col));
        }
        self.anchor = Some((row, col));
    }

    pub fn select_range_to(&mut self, row: usize, col: usize) {
        let (r0, c0) = self.anchor.unwrap_or((row, col));
        self.anchor = Some((r0, c0));
        self.cells.clear();
        let (r_min, r_max) = if r0 <= row { (r0, row) } else { (row, r0) };
        let (c_min, c_max) = if c0 <= col { (c0, col) } else { (col, c0) };
        for r in r_min..=r_max {
            for c in c_min..=c_max {
                self.cells.insert((r, c));
            }
        }
    }

    pub fn select_column(&mut self, col: usize, row_count: usize, additive: bool) {
        if !additive {
            self.cells.clear();
        }
        for r in 0..row_count {
            self.cells.insert((r, col));
        }
        if row_count > 0 {
            self.anchor = Some((0, col));
        }
    }

    pub fn select_row(&mut self, row: usize, col_count: usize, additive: bool) {
        if !additive {
            self.cells.clear();
        }
        for c in 0..col_count {
            self.cells.insert((row, c));
        }
        if col_count > 0 {
            self.anchor = Some((row, 0));
        }
    }

    pub fn toggle_row(&mut self, row: usize, col_count: usize) {
        let already_full = col_count > 0 && (0..col_count).all(|c| self.cells.contains(&(row, c)));
        for c in 0..col_count {
            if already_full {
                self.cells.remove(&(row, c));
            } else {
                self.cells.insert((row, c));
            }
        }
        if col_count > 0 {
            self.anchor = Some((row, 0));
        }
    }

    pub fn select_row_range(&mut self, row: usize, col_count: usize) {
        let r0 = self.anchor.map(|(r, _)| r).unwrap_or(row);
        self.anchor = Some((r0, 0));
        self.cells.clear();
        let (r_min, r_max) = if r0 <= row { (r0, row) } else { (row, r0) };
        for r in r_min..=r_max {
            for c in 0..col_count {
                self.cells.insert((r, c));
            }
        }
    }

    pub fn select_all(&mut self, row_count: usize, col_count: usize) {
        self.cells.clear();
        for r in 0..row_count {
            for c in 0..col_count {
                self.cells.insert((r, c));
            }
        }
        if row_count > 0 && col_count > 0 {
            self.anchor = Some((0, 0));
        }
    }

    pub fn sorted_rows_and_cols(&self) -> (Vec<usize>, Vec<usize>) {
        let mut rows = BTreeSet::new();
        let mut cols = BTreeSet::new();
        for &(r, c) in &self.cells {
            rows.insert(r);
            cols.insert(c);
        }
        (rows.into_iter().collect(), cols.into_iter().collect())
    }

    pub fn summary(&self) -> Option<String> {
        if self.cells.is_empty() {
            return None;
        }
        let (rows, cols) = self.sorted_rows_and_cols();
        Some(format!("{}×{}", rows.len(), cols.len()))
    }
}

/// Live aggregate statistics for selected cells in a Results grid (like DataGrip's status bar).
#[derive(Debug, Clone, PartialEq)]
pub struct CellSelectionStats {
    pub total_cells: usize,
    pub non_null_count: usize,
    pub distinct_count: usize,
    pub numeric_count: usize,
    pub sum: f64,
    pub avg: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl CellSelectionStats {
    pub fn compute(result: &QueryResult, selection: &CellSelection) -> Option<Self> {
        if selection.cell_count() < 2 {
            return None;
        }
        let mut total_cells = 0usize;
        let mut non_null_count = 0usize;
        let mut distinct = HashSet::new();
        let mut numeric_count = 0usize;
        let mut sum = 0.0f64;
        let mut min: Option<f64> = None;
        let mut max: Option<f64> = None;

        for &(r, c) in &selection.cells {
            let Some(cell) = result.rows.get(r).and_then(|row| row.get(c)) else {
                continue;
            };
            total_cells += 1;
            if !matches!(cell, CellValue::Null) {
                non_null_count += 1;
                distinct.insert(cell.display_text());
            }
            let num = match cell {
                CellValue::Int(v) => Some(*v as f64),
                CellValue::Float(v) if v.is_finite() => Some(*v),
                CellValue::Decimal(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
                _ => None,
            };
            if let Some(v) = num {
                numeric_count += 1;
                sum += v;
                min = Some(min.map_or(v, |cur| cur.min(v)));
                max = Some(max.map_or(v, |cur| cur.max(v)));
            }
        }

        if total_cells < 2 {
            return None;
        }
        let avg = (numeric_count > 0).then_some(sum / (numeric_count as f64));
        Some(Self {
            total_cells,
            non_null_count,
            distinct_count: distinct.len(),
            numeric_count,
            sum,
            avg,
            min,
            max,
        })
    }

    pub fn format_bar(&self) -> String {
        let mut parts = vec![
            format!("Count: {}", self.total_cells),
            format!("Non-null: {}", self.non_null_count),
            format!("Distinct: {}", self.distinct_count),
        ];
        if self.numeric_count > 0 {
            parts.push(format!("Sum: {}", fmt_stat_num(self.sum)));
            if let Some(avg) = self.avg {
                parts.push(format!("Avg: {}", fmt_stat_num(avg)));
            }
            if let Some(min) = self.min {
                parts.push(format!("Min: {}", fmt_stat_num(min)));
            }
            if let Some(max) = self.max {
                parts.push(format!("Max: {}", fmt_stat_num(max)));
            }
        }
        parts.join("  ·  ")
    }
}

fn fmt_stat_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

impl QueryResult {
    /// Extract all rows or a multi-row/multi-column `CellSelection` into any DataGrip-style format.
    pub fn extract_formatted(
        &self,
        selection: Option<&CellSelection>,
        opts: &ExportOptions,
    ) -> String {
        if self.columns.is_empty() || self.rows.is_empty() {
            return String::new();
        }

        let (mut row_indices, col_indices): (Vec<usize>, Vec<usize>) = match selection {
            Some(sel) if !sel.is_empty() => {
                let (rs, cs) = sel.sorted_rows_and_cols();
                let rs = rs.into_iter().filter(|&r| r < self.rows.len()).collect();
                let cs = cs.into_iter().filter(|&c| c < self.columns.len()).collect();
                (rs, cs)
            }
            _ => (
                (0..self.rows.len()).collect(),
                (0..self.columns.len()).collect(),
            ),
        };

        if let Some(limit) = opts.max_rows {
            row_indices.truncate(limit);
        }

        if row_indices.is_empty() || col_indices.is_empty() {
            return String::new();
        }

        let cell_at = |r: usize, c: usize| -> &CellValue {
            self.rows
                .get(r)
                .and_then(|row| row.get(c))
                .unwrap_or(&CellValue::Null)
        };

        match opts.format {
            DataExtractorFormat::Csv | DataExtractorFormat::Tsv => {
                let delim = if opts.format == DataExtractorFormat::Tsv {
                    '\t'
                } else {
                    opts.delimiter.as_char()
                };
                let mut out = String::new();
                if opts.include_headers {
                    let hdrs: Vec<String> = col_indices
                        .iter()
                        .map(|&c| escape_delimited(&self.columns[c].name, delim))
                        .collect();
                    out.push_str(&hdrs.join(&delim.to_string()));
                    out.push('\n');
                }
                for &r in &row_indices {
                    let line: Vec<String> = col_indices
                        .iter()
                        .map(|&c| escape_delimited(&cell_at(r, c).display_text(), delim))
                        .collect();
                    out.push_str(&line.join(&delim.to_string()));
                    out.push('\n');
                }
                out
            }
            DataExtractorFormat::Json => {
                let arr: Vec<serde_json::Value> = row_indices
                    .iter()
                    .map(|&r| {
                        let mut map = serde_json::Map::with_capacity(col_indices.len());
                        for &c in &col_indices {
                            map.insert(self.columns[c].name.clone(), cell_at(r, c).to_json_value());
                        }
                        serde_json::Value::Object(map)
                    })
                    .collect();
                serde_json::to_string_pretty(&arr).unwrap_or_else(|_| "[]".to_string())
            }
            DataExtractorFormat::Jsonl => {
                let mut out = String::new();
                for &r in &row_indices {
                    let mut map = serde_json::Map::with_capacity(col_indices.len());
                    for &c in &col_indices {
                        map.insert(self.columns[c].name.clone(), cell_at(r, c).to_json_value());
                    }
                    if let Ok(line) = serde_json::to_string(&serde_json::Value::Object(map)) {
                        out.push_str(&line);
                        out.push('\n');
                    }
                }
                out
            }
            DataExtractorFormat::SqlInsert => {
                let table_name = if opts.table.is_empty() {
                    "table_name"
                } else {
                    opts.table.as_str()
                };
                let qtable = qualified_table(&opts.schema, table_name, opts.engine);
                let cols: Vec<String> = col_indices
                    .iter()
                    .map(|&c| quote_ident_for(&self.columns[c].name, opts.engine))
                    .collect();
                let col_list = cols.join(", ");
                let mut out = String::new();
                for &r in &row_indices {
                    let vals: Vec<String> = col_indices
                        .iter()
                        .map(|&c| sql_literal(cell_at(r, c), opts.engine))
                        .collect();
                    out.push_str(&format!(
                        "INSERT INTO {qtable} ({col_list}) VALUES ({});\n",
                        vals.join(", ")
                    ));
                }
                out
            }
            DataExtractorFormat::SqlWhere => {
                if col_indices.len() == 1 {
                    let c = col_indices[0];
                    let col_ident = quote_ident_for(&self.columns[c].name, opts.engine);
                    let mut non_nulls = Vec::new();
                    let mut has_null = false;
                    for &r in &row_indices {
                        let val = cell_at(r, c);
                        if val.is_null() {
                            has_null = true;
                        } else {
                            let lit = sql_literal(val, opts.engine);
                            if !non_nulls.contains(&lit) {
                                non_nulls.push(lit);
                            }
                        }
                    }
                    let mut clauses = Vec::new();
                    if non_nulls.len() == 1 {
                        clauses.push(format!("{col_ident} = {}", non_nulls[0]));
                    } else if non_nulls.len() > 1 {
                        clauses.push(format!("{col_ident} IN ({})", non_nulls.join(", ")));
                    }
                    if has_null {
                        clauses.push(format!("{col_ident} IS NULL"));
                    }
                    format!("WHERE {}", clauses.join(" OR "))
                } else {
                    let row_clauses: Vec<String> = row_indices
                        .iter()
                        .map(|&r| {
                            let preds: Vec<String> = col_indices
                                .iter()
                                .map(|&c| {
                                    let col_ident =
                                        quote_ident_for(&self.columns[c].name, opts.engine);
                                    let val = cell_at(r, c);
                                    if val.is_null() {
                                        format!("{col_ident} IS NULL")
                                    } else {
                                        format!("{col_ident} = {}", sql_literal(val, opts.engine))
                                    }
                                })
                                .collect();
                            if row_indices.len() == 1 {
                                preds.join(" AND ")
                            } else {
                                format!("({})", preds.join(" AND "))
                            }
                        })
                        .collect();
                    format!("WHERE {}", row_clauses.join("\n   OR "))
                }
            }
            DataExtractorFormat::SqlUpdate => {
                let table_name = if opts.table.is_empty() {
                    "table_name"
                } else {
                    opts.table.as_str()
                };
                let qtable = qualified_table(&opts.schema, table_name, opts.engine);
                let mut out = String::new();
                for &r in &row_indices {
                    let key_col = col_indices[0];
                    let key_ident = quote_ident_for(&self.columns[key_col].name, opts.engine);
                    let key_val = cell_at(r, key_col);
                    let where_part = if key_val.is_null() {
                        format!("{key_ident} IS NULL")
                    } else {
                        format!("{key_ident} = {}", sql_literal(key_val, opts.engine))
                    };
                    let set_cols = if col_indices.len() > 1 {
                        &col_indices[1..]
                    } else {
                        &col_indices[..]
                    };
                    let set_parts: Vec<String> = set_cols
                        .iter()
                        .map(|&c| {
                            let col_ident = quote_ident_for(&self.columns[c].name, opts.engine);
                            format!("{col_ident} = {}", sql_literal(cell_at(r, c), opts.engine))
                        })
                        .collect();
                    out.push_str(&format!(
                        "UPDATE {qtable} SET {} WHERE {where_part};\n",
                        set_parts.join(", ")
                    ));
                }
                out
            }
            DataExtractorFormat::Markdown => {
                let mut out = String::new();
                if opts.include_headers {
                    let headers: Vec<String> = col_indices
                        .iter()
                        .map(|&c| escape_md(&self.columns[c].name))
                        .collect();
                    let sep: Vec<&str> = col_indices.iter().map(|_| "---").collect();
                    out.push_str(&format!("| {} |\n", headers.join(" | ")));
                    out.push_str(&format!("| {} |\n", sep.join(" | ")));
                }
                for &r in &row_indices {
                    let cells: Vec<String> = col_indices
                        .iter()
                        .map(|&c| escape_md(&cell_at(r, c).display_text()))
                        .collect();
                    out.push_str(&format!("| {} |\n", cells.join(" | ")));
                }
                out
            }
            DataExtractorFormat::PlainValues => {
                if row_indices.len() == 1 && col_indices.len() == 1 {
                    return cell_at(row_indices[0], col_indices[0]).display_text();
                }
                let mut lines = Vec::with_capacity(row_indices.len());
                for &r in &row_indices {
                    let vals: Vec<String> = col_indices
                        .iter()
                        .map(|&c| cell_at(r, c).display_text())
                        .collect();
                    lines.push(vals.join("\t"));
                }
                lines.join("\n")
            }
        }
    }

    /// Render rows using a user-defined extractor template (`{{col_name}}`, `{{0}}`, `{{_row}}`).
    pub fn render_custom_template(
        &self,
        selection: Option<&CellSelection>,
        header: &str,
        row_template: &str,
        footer: &str,
        max_rows: Option<usize>,
    ) -> String {
        if self.columns.is_empty() || self.rows.is_empty() {
            return String::new();
        }
        let mut row_indices: Vec<usize> = match selection {
            Some(sel) if !sel.is_empty() => {
                let (rs, _) = sel.sorted_rows_and_cols();
                rs.into_iter().filter(|&r| r < self.rows.len()).collect()
            }
            _ => (0..self.rows.len()).collect(),
        };
        if let Some(limit) = max_rows {
            row_indices.truncate(limit);
        }
        if row_indices.is_empty() {
            return String::new();
        }

        let mut out = String::new();
        if !header.is_empty() {
            out.push_str(header);
            if !header.ends_with('\n') {
                out.push('\n');
            }
        }

        for (out_idx, &r) in row_indices.iter().enumerate() {
            let row = &self.rows[r];
            let mut rendered = row_template.replace("{{_row}}", &(out_idx + 1).to_string());
            for (c_idx, col) in self.columns.iter().enumerate() {
                let val_str = row.get(c_idx).map(|v| v.display_text()).unwrap_or_default();
                let by_name = format!("{{{{{}}}}}", col.name);
                let by_idx = format!("{{{{{c_idx}}}}}");
                rendered = rendered.replace(&by_name, &val_str);
                rendered = rendered.replace(&by_idx, &val_str);
            }
            out.push_str(&rendered);
            if !rendered.ends_with('\n') {
                out.push('\n');
            }
        }

        if !footer.is_empty() {
            out.push_str(footer);
        }
        out
    }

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
        let headers: Vec<String> = self.columns.iter().map(|c| escape_md(&c.name)).collect();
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
        let cols: Vec<String> = self
            .columns
            .iter()
            .map(|c| quote_ident_for(&c.name, engine))
            .collect();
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
        let cols: Vec<String> = self
            .columns
            .iter()
            .map(|c| quote_ident_for(&c.name, engine))
            .collect();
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

fn escape_delimited(s: &str, delim: char) -> String {
    if s.contains(delim) || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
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
    let cols_sql: Vec<String> = headers.iter().map(|h| quote_ident_for(h, engine)).collect();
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
                } else if let Ok(f) = raw.parse::<f64>()
                    && f.is_finite()
                {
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
        let stmts =
            csv_to_insert_statements("main", "organizations", EngineKind::Sqlite, csv).unwrap();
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
            rows: vec![vec![
                CellValue::Int(1),
                CellValue::Text(Arc::from("OpenGrip")),
            ]],
            rows_affected: None,
            elapsed_ms: 2,
            truncated: false,
            messages: Vec::new(),
        };
        assert!(res.to_jsonl().contains("\"OpenGrip\""));
        assert!(res.to_markdown().contains("| id | name |"));
        assert!(
            res.to_sql_inserts("public", "apps", EngineKind::Postgres)
                .contains("INSERT INTO \"public\".\"apps\"")
        );
    }

    #[test]
    fn extracts_selected_cells_into_where_insert_update_csv_and_json() {
        let res = QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".to_string(),
                    type_name: "int4".to_string(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "email".to_string(),
                    type_name: "text".to_string(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "role".to_string(),
                    type_name: "text".to_string(),
                    nullable: Some(true),
                },
            ],
            rows: vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Text(Arc::from("a@example.com")),
                    CellValue::Text(Arc::from("admin")),
                ],
                vec![
                    CellValue::Int(2),
                    CellValue::Text(Arc::from("b@example.com")),
                    CellValue::Null,
                ],
            ],
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: Vec::new(),
        };

        // Single-column multi-row WHERE uses IN (...)
        let mut sel_col = CellSelection::default();
        sel_col.select_column(0, 2, false);
        let where_in = res.extract_formatted(
            Some(&sel_col),
            &ExportOptions {
                format: DataExtractorFormat::SqlWhere,
                engine: EngineKind::Postgres,
                ..Default::default()
            },
        );
        assert_eq!(where_in, "WHERE \"id\" IN (1, 2)");

        // Multi-column range WHERE uses (c1 = v1 AND c2 = v2) OR (...)
        let mut sel_rect = CellSelection::default();
        sel_rect.select_single(0, 0);
        sel_rect.select_range_to(1, 2);
        let where_multi = res.extract_formatted(
            Some(&sel_rect),
            &ExportOptions {
                format: DataExtractorFormat::SqlWhere,
                engine: EngineKind::Postgres,
                ..Default::default()
            },
        );
        assert!(
            where_multi
                .contains("(\"id\" = 1 AND \"email\" = 'a@example.com' AND \"role\" = 'admin')")
        );
        assert!(where_multi.contains("\"role\" IS NULL"));

        // Semicolon CSV without headers
        let csv_semi = res.extract_formatted(
            Some(&sel_rect),
            &ExportOptions {
                format: DataExtractorFormat::Csv,
                include_headers: false,
                delimiter: CsvDelimiter::Semicolon,
                ..Default::default()
            },
        );
        assert!(csv_semi.starts_with("1;a@example.com;admin\n"));

        // SQL UPDATE on selected rows
        let upd = res.extract_formatted(
            Some(&sel_rect),
            &ExportOptions {
                format: DataExtractorFormat::SqlUpdate,
                schema: "public".to_string(),
                table: "users".to_string(),
                engine: EngineKind::Postgres,
                ..Default::default()
            },
        );
        assert!(upd.contains("UPDATE \"public\".\"users\" SET \"email\" = 'a@example.com', \"role\" = 'admin' WHERE \"id\" = 1;"));

        // Custom extractor template with named & positional placeholders
        let custom = res.render_custom_template(
            None,
            "<ul>",
            "  <li>#{{_row}} {{id}}: {{email}} ({{2}})</li>",
            "</ul>",
            None,
        );
        assert!(custom.starts_with("<ul>\n"));
        assert!(custom.contains("<li>#1 1: a@example.com (admin)</li>"));
        assert!(custom.ends_with("</ul>"));
    }

    fn sample_result() -> QueryResult {
        QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".to_string(),
                    type_name: "int4".to_string(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "name|tag".to_string(),
                    type_name: "text".to_string(),
                    nullable: Some(true),
                },
                ColumnMeta {
                    name: "score".to_string(),
                    type_name: "numeric".to_string(),
                    nullable: Some(true),
                },
            ],
            rows: vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Text(Arc::from("Alpha|One\nLine2")),
                    CellValue::Float(10.5),
                ],
                vec![
                    CellValue::Int(2),
                    CellValue::Null,
                    CellValue::Decimal(Arc::from("20.5")),
                ],
                vec![
                    CellValue::Int(1),
                    CellValue::Text(Arc::from("Gamma, \"quoted\"")),
                    CellValue::Float(f64::NAN),
                ],
            ],
            rows_affected: None,
            elapsed_ms: 4,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn extractor_format_delimiter_and_export_options_metadata() {
        assert_eq!(DataExtractorFormat::ALL.len(), 9);
        for &fmt in DataExtractorFormat::ALL {
            assert_eq!(DataExtractorFormat::from_id(fmt.id()), fmt);
            assert!(!fmt.label().is_empty());
            assert!(!fmt.short_label().is_empty());
            assert!(!fmt.extension().is_empty());
            assert!(!fmt.preview_language().is_empty());
        }
        assert_eq!(
            DataExtractorFormat::from_id("unknown-format"),
            DataExtractorFormat::Csv
        );
        assert_eq!(DataExtractorFormat::Json.preview_language(), "json");
        assert_eq!(DataExtractorFormat::Jsonl.preview_language(), "json");
        assert_eq!(DataExtractorFormat::SqlInsert.preview_language(), "sql");
        assert_eq!(DataExtractorFormat::SqlWhere.preview_language(), "sql");
        assert_eq!(DataExtractorFormat::SqlUpdate.preview_language(), "sql");
        assert_eq!(DataExtractorFormat::Markdown.preview_language(), "markdown");
        assert_eq!(DataExtractorFormat::Csv.preview_language(), "text");
        assert_eq!(DataExtractorFormat::PlainValues.extension(), "txt");
        assert_eq!(DataExtractorFormat::Tsv.extension(), "tsv");
        assert_eq!(DataExtractorFormat::Markdown.extension(), "md");

        assert_eq!(CsvDelimiter::ALL.len(), 3);
        assert_eq!(CsvDelimiter::Comma.as_char(), ',');
        assert_eq!(CsvDelimiter::Semicolon.as_char(), ';');
        assert_eq!(CsvDelimiter::Tab.as_char(), '\t');
        assert_eq!(CsvDelimiter::Comma.label(), "Comma (,)");
        assert_eq!(CsvDelimiter::Semicolon.label(), "Semicolon (;)");
        assert_eq!(CsvDelimiter::Tab.label(), "Tab (\\t)");

        let opts = ExportOptions::default();
        assert_eq!(opts.format, DataExtractorFormat::Csv);
        assert!(opts.include_headers);
        assert_eq!(opts.delimiter, CsvDelimiter::Comma);
        assert_eq!(opts.table, "table_name");
        assert_eq!(opts.engine, EngineKind::Postgres);
        assert_eq!(opts.max_rows, None);
    }

    #[test]
    fn cell_selection_operations_and_summary() {
        let mut sel = CellSelection::default();
        assert!(sel.is_empty());
        assert_eq!(sel.cell_count(), 0);
        assert_eq!(sel.summary(), None);

        // toggle_cell adds and removes
        sel.toggle_cell(1, 2);
        assert!(sel.contains(1, 2));
        assert_eq!(sel.summary(), Some("1×1".to_string()));
        sel.toggle_cell(1, 2);
        assert!(!sel.contains(1, 2));
        assert!(sel.is_empty());

        // select_row (non-additive and additive) + col_count=0
        sel.select_row(0, 3, false);
        assert_eq!(sel.cell_count(), 3);
        sel.select_row(2, 3, true);
        assert_eq!(sel.cell_count(), 6);
        assert_eq!(sel.summary(), Some("2×3".to_string()));
        sel.select_row(1, 0, true);
        assert_eq!(sel.cell_count(), 6);

        // toggle_row: partial row fills to full, full row clears row
        sel.clear();
        assert!(sel.is_empty());
        assert_eq!(sel.anchor, None);
        sel.toggle_cell(1, 0);
        sel.toggle_row(1, 3); // partial -> full
        assert_eq!(sel.cell_count(), 3);
        assert!(sel.contains(1, 2));
        sel.toggle_row(1, 3); // full -> cleared
        assert!(sel.is_empty());
        sel.toggle_row(1, 0); // zero cols no-op
        assert!(sel.is_empty());

        // select_row_range forward and reverse
        sel.select_single(2, 1);
        sel.select_row_range(0, 2); // reverse
        assert_eq!(sel.cell_count(), 6);
        assert_eq!(sel.summary(), Some("3×2".to_string()));
        sel.clear();
        sel.select_row_range(1, 2); // no anchor -> anchor=(1,0)
        assert_eq!(sel.cell_count(), 2);

        // select_range_to reverse in both dimensions and with no anchor
        sel.select_single(2, 2);
        sel.select_range_to(0, 0);
        assert_eq!(sel.cell_count(), 9);
        sel.clear();
        sel.select_range_to(1, 1);
        assert_eq!(sel.cell_count(), 1);

        // select_column additive and row_count=0
        sel.select_column(0, 2, false);
        sel.select_column(2, 2, true);
        assert_eq!(sel.cell_count(), 4);
        sel.select_column(1, 0, true);
        assert_eq!(sel.cell_count(), 4);

        // select_all non-empty and zero-dim
        sel.select_all(2, 3);
        assert_eq!(sel.cell_count(), 6);
        assert_eq!(sel.anchor, Some((0, 0)));
        sel.select_all(0, 3);
        assert!(sel.is_empty());
    }

    #[test]
    fn cell_selection_stats_compute_and_format_bar() {
        let res = sample_result();

        // Fewer than 2 cells -> None
        let mut sel = CellSelection::default();
        assert!(CellSelectionStats::compute(&res, &sel).is_none());
        sel.select_single(0, 0);
        assert!(CellSelectionStats::compute(&res, &sel).is_none());

        // 2 cells selected but one is OOB -> <2 valid cells -> None
        sel.toggle_cell(99, 99);
        assert!(CellSelectionStats::compute(&res, &sel).is_none());

        // Mixed numeric (Int, Float, Decimal, NaN) + Null + Text
        sel.clear();
        sel.select_all(3, 3);
        let stats = CellSelectionStats::compute(&res, &sel).unwrap();
        assert_eq!(stats.total_cells, 9);
        assert_eq!(stats.non_null_count, 8);
        // Distinct non-null display_text: "1", "2", "Alpha|One\nLine2", "Gamma, \"quoted\"", "10.5", "20.5", "NaN" => 7
        assert_eq!(stats.distinct_count, 7);
        // Finite numerics: 1, 2, 1, 10.5, 20.5 => count=5, sum=35.0, avg=7.0, min=1.0, max=20.5
        assert_eq!(stats.numeric_count, 5);
        assert!((stats.sum - 35.0).abs() < 1e-9);
        assert!((stats.avg.unwrap() - 7.0).abs() < 1e-9);
        assert_eq!(stats.min, Some(1.0));
        assert_eq!(stats.max, Some(20.5));
        let bar = stats.format_bar();
        assert!(bar.contains("Count: 9"));
        assert!(bar.contains("Non-null: 8"));
        assert!(bar.contains("Distinct: 7"));
        assert!(bar.contains("Sum: 35"));
        assert!(bar.contains("Avg: 7"));
        assert!(bar.contains("Min: 1"));
        assert!(bar.contains("Max: 20.50"));

        // Text-only selection omits numeric stats in format_bar
        let mut text_sel = CellSelection::default();
        text_sel.select_column(1, 3, false);
        let text_stats = CellSelectionStats::compute(&res, &text_sel).unwrap();
        assert_eq!(text_stats.numeric_count, 0);
        let text_bar = text_stats.format_bar();
        assert!(text_bar.contains("Count: 3"));
        assert!(!text_bar.contains("Sum:"));
    }

    #[test]
    fn extract_formatted_covers_all_nine_formats_and_edge_cases() {
        let res = sample_result();

        // Empty result -> ""
        let empty = QueryResult::empty(0);
        assert_eq!(empty.extract_formatted(None, &ExportOptions::default()), "");
        assert_eq!(empty.to_markdown(), "");
        assert_eq!(empty.to_sql_inserts("s", "t", EngineKind::Postgres), "");

        // Out-of-bounds selection -> ""
        let mut oob = CellSelection::default();
        oob.select_single(50, 50);
        assert_eq!(
            res.extract_formatted(Some(&oob), &ExportOptions::default()),
            ""
        );

        // max_rows = Some(0) -> ""
        assert_eq!(
            res.extract_formatted(
                None,
                &ExportOptions {
                    max_rows: Some(0),
                    ..Default::default()
                }
            ),
            ""
        );

        // CSV with headers & escaping + max_rows=1
        let csv = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::Csv,
                include_headers: true,
                max_rows: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(csv, "id,name|tag,score\n1,\"Alpha|One\nLine2\",10.5\n");

        // TSV
        let tsv = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::Tsv,
                max_rows: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(tsv, "id\tname|tag\tscore\n1\t\"Alpha|One\nLine2\"\t10.5\n");

        // JSON & JSONL
        let json = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::Json,
                max_rows: Some(2),
                ..Default::default()
            },
        );
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 2);

        let jsonl = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::Jsonl,
                max_rows: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(jsonl.lines().count(), 2);

        // SqlInsert with empty table fallback to "table_name"
        let ins = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::SqlInsert,
                table: String::new(),
                engine: EngineKind::Postgres,
                max_rows: Some(1),
                ..Default::default()
            },
        );
        assert!(ins.starts_with(
            "INSERT INTO \"table_name\" (\"id\", \"name|tag\", \"score\") VALUES (1,"
        ));

        // Markdown escaping | and \n, with and without headers
        let md_hdr = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::Markdown,
                include_headers: true,
                max_rows: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(
            md_hdr,
            "| id | name\\|tag | score |\n| --- | --- | --- |\n| 1 | Alpha\\|One Line2 | 10.5 |\n"
        );
        let md_no_hdr = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::Markdown,
                include_headers: false,
                max_rows: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(md_no_hdr, "| 1 | Alpha\\|One Line2 | 10.5 |\n");

        // PlainValues 1x1 vs multi-cell grid
        let mut single = CellSelection::default();
        single.select_single(0, 0);
        assert_eq!(
            res.extract_formatted(
                Some(&single),
                &ExportOptions {
                    format: DataExtractorFormat::PlainValues,
                    ..Default::default()
                }
            ),
            "1"
        );
        let plain_grid = res.extract_formatted(
            None,
            &ExportOptions {
                format: DataExtractorFormat::PlainValues,
                max_rows: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(plain_grid, "1\tAlpha|One\nLine2\t10.5\n2\tNULL\t20.5");

        // SqlWhere single col: single non-null (=)
        assert_eq!(
            res.extract_formatted(
                Some(&single),
                &ExportOptions {
                    format: DataExtractorFormat::SqlWhere,
                    ..Default::default()
                }
            ),
            "WHERE \"id\" = 1"
        );

        // SqlWhere single col: deduplication (rows 0, 1, 2 have id=1, 2, 1 -> IN (1, 2))
        let mut col0 = CellSelection::default();
        col0.select_column(0, 3, false);
        assert_eq!(
            res.extract_formatted(
                Some(&col0),
                &ExportOptions {
                    format: DataExtractorFormat::SqlWhere,
                    ..Default::default()
                }
            ),
            "WHERE \"id\" IN (1, 2)"
        );

        // SqlWhere single col: NULL + non-null -> IN (...) OR ... IS NULL
        let mut col1 = CellSelection::default();
        col1.select_column(1, 3, false);
        let where_null = res.extract_formatted(
            Some(&col1),
            &ExportOptions {
                format: DataExtractorFormat::SqlWhere,
                ..Default::default()
            },
        );
        assert!(where_null.contains("IN ("));
        assert!(where_null.ends_with(" OR \"name|tag\" IS NULL"));

        // SqlWhere single col: NULL only
        let mut null_only = CellSelection::default();
        null_only.select_single(1, 1);
        assert_eq!(
            res.extract_formatted(
                Some(&null_only),
                &ExportOptions {
                    format: DataExtractorFormat::SqlWhere,
                    ..Default::default()
                }
            ),
            "WHERE \"name|tag\" IS NULL"
        );

        // SqlWhere multi-col single row (no outer parentheses)
        let mut row0 = CellSelection::default();
        row0.select_row(0, 2, false);
        assert_eq!(
            res.extract_formatted(
                Some(&row0),
                &ExportOptions {
                    format: DataExtractorFormat::SqlWhere,
                    ..Default::default()
                }
            ),
            "WHERE \"id\" = 1 AND \"name|tag\" = 'Alpha|One\nLine2'"
        );

        // SqlUpdate: 1-col with NULL key and empty table fallback
        let upd_single_null = res.extract_formatted(
            Some(&null_only),
            &ExportOptions {
                format: DataExtractorFormat::SqlUpdate,
                table: String::new(),
                ..Default::default()
            },
        );
        assert_eq!(
            upd_single_null,
            "UPDATE \"table_name\" SET \"name|tag\" = NULL WHERE \"name|tag\" IS NULL;\n"
        );
    }

    #[test]
    fn row_helpers_and_render_custom_template_edge_cases() {
        let res = sample_result();
        let empty = QueryResult::empty(0);

        // Valid row_ix
        let row_json: serde_json::Value =
            serde_json::from_str(&res.row_to_json_pretty(0).unwrap()).unwrap();
        assert_eq!(row_json["id"], 1);
        assert_eq!(
            res.row_to_sql_insert(1, "public", "items", EngineKind::Postgres)
                .unwrap(),
            "INSERT INTO \"public\".\"items\" (\"id\", \"name|tag\", \"score\") VALUES (2, NULL, 20.5);"
        );
        let row_md = res.row_to_markdown(1).unwrap();
        assert_eq!(
            row_md,
            "| id | name\\|tag | score |\n| --- | --- | --- |\n| 2 | NULL | 20.5 |"
        );

        // OOB row_ix -> None
        assert!(res.row_to_json_pretty(99).is_none());
        assert!(
            res.row_to_sql_insert(99, "public", "items", EngineKind::Postgres)
                .is_none()
        );
        assert!(res.row_to_markdown(99).is_none());

        // render_custom_template edge cases
        assert_eq!(
            empty.render_custom_template(None, "h", "{{0}}", "f", None),
            ""
        );
        assert_eq!(
            res.render_custom_template(None, "h", "{{0}}", "f", Some(0)),
            ""
        );
        let mut sel = CellSelection::default();
        sel.select_single(1, 0);
        let rendered =
            res.render_custom_template(Some(&sel), "H\n", "row={{_row}} id={{id}}\n", "", Some(5));
        assert_eq!(rendered, "H\nrow=1 id=2\n");
    }

    #[test]
    fn parse_csv_and_csv_to_insert_statements_edge_cases() {
        // CRLF, blank lines, multiline quoted field, missing trailing newline, floats & empty -> NULL
        let csv_crlf = "id,note,price\r\n\r\n1,\"line1\nline2\",19.95\r\n2,,NULL";
        let (headers, rows) = parse_csv(csv_crlf).unwrap();
        assert_eq!(headers, vec!["id", "note", "price"]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], vec!["1", "line1\nline2", "19.95"]);
        assert_eq!(rows[1], vec!["2", "", "NULL"]);

        let stmts =
            csv_to_insert_statements("public", "products", EngineKind::Postgres, csv_crlf).unwrap();
        assert_eq!(
            stmts[0],
            "INSERT INTO \"public\".\"products\" (\"id\", \"note\", \"price\") VALUES (1, 'line1\nline2', 19.95);"
        );
        assert_eq!(
            stmts[1],
            "INSERT INTO \"public\".\"products\" (\"id\", \"note\", \"price\") VALUES (2, NULL, NULL);"
        );

        let mysql_stmts =
            csv_to_insert_statements("app", "products", EngineKind::MySql, csv_crlf).unwrap();
        assert_eq!(
            mysql_stmts[0],
            "INSERT INTO `app`.`products` (`id`, `note`, `price`) VALUES (1, 'line1\nline2', 19.95);"
        );
        let mssql_stmts =
            csv_to_insert_statements("dbo", "products", EngineKind::MsSql, "id,name\n1,NaN")
                .unwrap();
        assert_eq!(
            mssql_stmts[0],
            "INSERT INTO [dbo].[products] ([id], [name]) VALUES (1, N'NaN');"
        );

        // Lone CR line endings & blank LF lines skipped
        let csv_cr = "a,b\r\r1,2\n\n3,4";
        let (h_cr, r_cr) = parse_csv(csv_cr).unwrap();
        assert_eq!(h_cr, vec!["a", "b"]);
        assert_eq!(r_cr, vec![vec!["1", "2"], vec!["3", "4"]]);

        // Unterminated quote error
        assert!(parse_csv("a,b\n\"unterminated,2").is_err());

        // Empty file error (empty and blank-lines only)
        assert!(parse_csv("").is_err());
        assert!(parse_csv("\n\r\n").is_err());

        // Blank header row error
        assert!(parse_csv(" ,  \n1,2").is_err());

        // Column count mismatch error
        let err = csv_to_insert_statements("public", "t", EngineKind::Postgres, "a,b\n1,2,3")
            .unwrap_err();
        assert!(err.contains("row 2"));
        assert!(err.contains("3 column(s), expected 2"));
    }
}

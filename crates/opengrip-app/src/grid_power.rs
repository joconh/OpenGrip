use crate::find_replace::{FindOptions, build_find_regex};
use opengrip_core::{CellValue, EngineKind, QueryResult, quote_ident_for, sql_literal};
use std::collections::BTreeSet;

/// Row/column coordinate of a local match inside the loaded `QueryResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridMatch {
    pub row: usize,
    pub col: usize,
}

/// Search loaded grid cells using the shared `FindOptions` (literal, case, whole-word, regex).
pub fn find_grid_matches(
    result: &QueryResult,
    query: &str,
    opts: &FindOptions,
) -> Result<Vec<GridMatch>, String> {
    let Some(re) = build_find_regex(query, opts)? else {
        return Ok(Vec::new());
    };
    let mut matches = Vec::new();
    for (row_ix, row) in result.rows.iter().enumerate() {
        for (col_ix, cell) in row.iter().enumerate() {
            let text = cell.display_text();
            if re.is_match(&text) {
                matches.push(GridMatch {
                    row: row_ix,
                    col: col_ix,
                });
            }
        }
    }
    Ok(matches)
}

/// Unique sorted row indices containing at least one match.
pub fn matching_grid_rows(matches: &[GridMatch]) -> BTreeSet<usize> {
    matches.iter().map(|m| m.row).collect()
}

/// Parse single-value or rectangular TSV clipboard content (e.g. from Excel / Google Sheets)
/// into a 2D matrix of cell strings. Preserves empty cells and handles `\r\n` and quoted fields.
pub fn parse_clipboard_grid_paste(raw: &str) -> Vec<Vec<String>> {
    if raw.is_empty() {
        return Vec::new();
    }
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.strip_suffix('\n').unwrap_or(&normalized);
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut rows = Vec::new();
    let mut cur_row = Vec::new();
    let mut cur_cell = String::new();
    let mut in_quotes = false;
    let mut chars = trimmed.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    cur_cell.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur_cell.push(ch);
            }
        } else {
            match ch {
                '"' if cur_cell.is_empty() => {
                    in_quotes = true;
                }
                '\t' => {
                    cur_row.push(std::mem::take(&mut cur_cell));
                }
                '\n' => {
                    cur_row.push(std::mem::take(&mut cur_cell));
                    rows.push(std::mem::take(&mut cur_row));
                }
                _ => cur_cell.push(ch),
            }
        }
    }
    cur_row.push(cur_cell);
    rows.push(cur_row);
    rows
}

/// Detect common image formats from raw BLOB magic bytes for Inspector preview.
pub fn detect_image_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("PNG");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("JPEG");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("GIF");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("WebP");
    }
    if let Ok(text) = std::str::from_utf8(&bytes[..bytes.len().min(256)]) {
        let t = text.trim_start();
        if t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg")) {
            return Some("SVG");
        }
    }
    None
}

/// Format selected values from a single column as a SQL `IN (...)` predicate.
pub fn format_in_list(
    result: &QueryResult,
    row_indices: &[usize],
    col: usize,
    engine: EngineKind,
) -> String {
    let col_name = result
        .columns
        .get(col)
        .map(|c| quote_ident_for(&c.name, engine))
        .unwrap_or_else(|| "col".to_string());
    let mut vals = Vec::new();
    for &rix in row_indices {
        if let Some(cell) = result.rows.get(rix).and_then(|r| r.get(col)) {
            if *cell == CellValue::Null {
                continue;
            }
            let lit = sql_literal(cell, engine);
            if !vals.contains(&lit) {
                vals.push(lit);
            }
        }
    }
    format!("{col_name} IN ({})", vals.join(", "))
}

/// Format selected rows/columns as an HTML `<table>`.
pub fn format_html_table(result: &QueryResult, row_indices: &[usize], cols: &[usize]) -> String {
    let mut out = String::from("<table>\n  <thead><tr>");
    for &c in cols {
        let name = result
            .columns
            .get(c)
            .map(|m| xml_escape(&m.name))
            .unwrap_or_default();
        out.push_str(&format!("<th>{name}</th>"));
    }
    out.push_str("</tr></thead>\n  <tbody>\n");
    for &r in row_indices {
        let Some(row) = result.rows.get(r) else {
            continue;
        };
        out.push_str("    <tr>");
        for &c in cols {
            let val = row.get(c).map(CellValue::display_text).unwrap_or_default();
            out.push_str(&format!("<td>{}</td>", xml_escape(&val)));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("  </tbody>\n</table>");
    out
}

/// Format selected rows/columns as XML `<rows><row>...</row></rows>`.
pub fn format_xml_rows(result: &QueryResult, row_indices: &[usize], cols: &[usize]) -> String {
    let mut out = String::from("<rows>\n");
    for &r in row_indices {
        let Some(row) = result.rows.get(r) else {
            continue;
        };
        out.push_str("  <row>\n");
        for &c in cols {
            let tag = result
                .columns
                .get(c)
                .map(|m| sanitize_xml_tag(&m.name))
                .unwrap_or_else(|| "col".to_string());
            match row.get(c) {
                Some(CellValue::Null) | None => {
                    out.push_str(&format!("    <{tag} null=\"true\" />\n"))
                }
                Some(cell) => out.push_str(&format!(
                    "    <{tag}>{}</{tag}>\n",
                    xml_escape(&cell.display_text())
                )),
            }
        }
        out.push_str("  </row>\n");
    }
    out.push_str("</rows>");
    out
}

/// Format selected rows/columns as a padded ASCII table.
pub fn format_ascii_table(result: &QueryResult, row_indices: &[usize], cols: &[usize]) -> String {
    if cols.is_empty() {
        return String::new();
    }
    let headers: Vec<String> = cols
        .iter()
        .map(|&c| {
            result
                .columns
                .get(c)
                .map(|m| m.name.clone())
                .unwrap_or_default()
        })
        .collect();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    let mut body: Vec<Vec<String>> = Vec::with_capacity(row_indices.len());
    for &r in row_indices {
        let Some(row) = result.rows.get(r) else {
            continue;
        };
        let mut cells = Vec::with_capacity(cols.len());
        for (i, &c) in cols.iter().enumerate() {
            let s = row.get(c).map(CellValue::display_text).unwrap_or_default();
            widths[i] = widths[i].max(s.chars().count());
            cells.push(s);
        }
        body.push(cells);
    }

    let sep: String = std::iter::once('+')
        .chain(
            widths
                .iter()
                .flat_map(|w| std::iter::repeat_n('-', w + 2).chain(std::iter::once('+'))),
        )
        .collect();
    let fmt_row = |cells: &[String]| -> String {
        let mut line = String::from("|");
        for (i, val) in cells.iter().enumerate() {
            line.push(' ');
            line.push_str(val);
            for _ in val.chars().count()..widths[i] {
                line.push(' ');
            }
            line.push_str(" |");
        }
        line
    };

    let mut out = Vec::with_capacity(body.len() + 4);
    out.push(sep.clone());
    out.push(fmt_row(&headers));
    out.push(sep.clone());
    for r in &body {
        out.push(fmt_row(r));
    }
    out.push(sep);
    out.join("\n")
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn sanitize_xml_tag(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.as_bytes()[0].is_ascii_digit() {
        format!("col_{out}")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GridMatch, detect_image_format, find_grid_matches, format_ascii_table, format_html_table,
        format_in_list, format_xml_rows, matching_grid_rows, parse_clipboard_grid_paste,
    };
    use crate::find_replace::FindOptions;
    use opengrip_core::{CellValue, ColumnMeta, EngineKind, QueryResult};
    use std::sync::Arc;

    fn sample_result() -> QueryResult {
        QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    type_name: "int4".into(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "email".into(),
                    type_name: "text".into(),
                    nullable: Some(true),
                },
            ],
            rows: vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Text(Arc::from("alice@acme.io")),
                ],
                vec![
                    CellValue::Int(2),
                    CellValue::Text(Arc::from("bob@other.io")),
                ],
                vec![
                    CellValue::Int(3),
                    CellValue::Text(Arc::from("carol@acme.io")),
                ],
            ],
            elapsed_ms: 1,
            rows_affected: None,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn finds_grid_matches_and_unique_rows() {
        let res = sample_result();
        let hits = find_grid_matches(&res, "acme", &FindOptions::default()).unwrap();
        assert_eq!(
            hits,
            vec![GridMatch { row: 0, col: 1 }, GridMatch { row: 2, col: 1 }]
        );
        let rows = matching_grid_rows(&hits);
        assert_eq!(rows.into_iter().collect::<Vec<_>>(), vec![0, 2]);
    }

    #[test]
    fn parses_clipboard_single_and_rectangular_tsv() {
        assert_eq!(parse_clipboard_grid_paste("hello"), vec![vec!["hello"]]);
        assert_eq!(
            parse_clipboard_grid_paste("a\t\"b\tc\"\r\n1\t2\r\n"),
            vec![vec!["a", "b\tc"], vec!["1", "2"]]
        );
        assert!(parse_clipboard_grid_paste("").is_empty());
    }

    #[test]
    fn detects_image_magic_bytes() {
        assert_eq!(
            detect_image_format(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]),
            Some("PNG")
        );
        assert_eq!(detect_image_format(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("JPEG"));
        assert_eq!(detect_image_format(b"RIFF1234WEBPxxxx"), Some("WebP"));
        assert_eq!(detect_image_format(b"GIF89a..."), Some("GIF"));
        assert_eq!(detect_image_format(b"<svg xmlns='x'></svg>"), Some("SVG"));
        assert_eq!(detect_image_format(b"plain bytes"), None);
    }

    #[test]
    fn formats_in_list_html_xml_and_ascii_table() {
        let res = sample_result();
        assert_eq!(
            format_in_list(&res, &[0, 2], 0, EngineKind::Postgres),
            "\"id\" IN (1, 3)"
        );
        assert_eq!(
            format_in_list(&res, &[0, 1], 1, EngineKind::MsSql),
            "[email] IN (N'alice@acme.io', N'bob@other.io')"
        );
        let html = format_html_table(&res, &[0], &[0, 1]);
        assert!(html.contains("<th>email</th>") && html.contains("<td>alice@acme.io</td>"));

        let xml = format_xml_rows(&res, &[0], &[0, 1]);
        assert!(xml.contains("<rows>") && xml.contains("<email>alice@acme.io</email>"));

        let ascii = format_ascii_table(&res, &[0, 1], &[0, 1]);
        assert!(ascii.contains("+----+---------------+"));
        assert!(ascii.contains("| 1  | alice@acme.io |"));
    }
}

use opengrip_core::{SchemaInfo, TableInfo};

/// Expand `SELECT *` or `SELECT alias.*` into an explicit column list using loaded `schemas`.
pub fn expand_select_star(sql: &str, schemas: &[SchemaInfo]) -> Option<String> {
    let tables_in_query = extract_table_aliases(sql, schemas);
    if tables_in_query.is_empty() {
        return None;
    }

    // Check for `alias.*` first
    for (alias, table) in &tables_in_query {
        let pattern = format!("{alias}.*");
        if let Some(pos) = find_ascii_case_insensitive(sql, &pattern) {
            let cols: Vec<String> = table
                .columns
                .iter()
                .map(|c| format!("{alias}.{}", c.name))
                .collect();
            if cols.is_empty() {
                continue;
            }
            let mut out = String::with_capacity(sql.len() + cols.len() * 12);
            out.push_str(&sql[..pos]);
            out.push_str(&cols.join(", "));
            out.push_str(&sql[pos + pattern.len()..]);
            return Some(out);
        }
    }

    // Otherwise expand plain `SELECT *` (skipping `COUNT(*)`)
    let upper = sql.to_ascii_uppercase();
    let sel_pos = upper.find("SELECT")?;
    let from_pos = upper[sel_pos..].find("FROM").map(|p| sel_pos + p)?;
    let between = &sql[sel_pos + 6..from_pos];
    let star_rel = between.find('*')?;
    // Ensure not inside `COUNT(*)`
    if between[..star_rel].trim_end().ends_with('(') {
        return None;
    }
    let abs_star = sel_pos + 6 + star_rel;
    let multi = tables_in_query.len() > 1;
    let mut cols = Vec::new();
    for (alias, table) in &tables_in_query {
        for c in &table.columns {
            if multi {
                cols.push(format!("{alias}.{}", c.name));
            } else {
                cols.push(c.name.clone());
            }
        }
    }
    if cols.is_empty() {
        return None;
    }

    let mut out = String::with_capacity(sql.len() + cols.len() * 14);
    out.push_str(&sql[..abs_star]);
    out.push_str(&cols.join(", "));
    out.push_str(&sql[abs_star + 1..]);
    Some(out)
}

/// Safely rename a SQL identifier (table alias or CTE name) outside string literals and comments.
pub fn rename_sql_identifier(sql: &str, old_ident: &str, new_ident: &str) -> String {
    let old = old_ident.trim();
    let new = new_ident.trim();
    if old.is_empty() || new.is_empty() || old == new {
        return sql.to_string();
    }
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_line_comment = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_line_comment {
            out.push(b as char);
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_single {
            out.push(b as char);
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            out.push(b as char);
            if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            in_line_comment = true;
            out.push_str("--");
            i += 2;
            continue;
        }
        if b == b'\'' {
            in_single = true;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b.is_ascii_alphanumeric() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &sql[start..i];
            if word.eq_ignore_ascii_case(old) {
                out.push_str(new);
            } else {
                out.push_str(word);
            }
            continue;
        }
        out.push(b as char);
        i += 1;
    }

    out
}

/// Qualify unqualified column names in the `SELECT` list using the first bound table's alias.
pub fn qualify_columns(sql: &str, schemas: &[SchemaInfo]) -> Option<String> {
    let tables = extract_table_aliases(sql, schemas);
    if tables.is_empty() {
        return None;
    }
    let upper = sql.to_ascii_uppercase();
    let sel_pos = upper.find("SELECT")?;
    let from_pos = upper[sel_pos..].find("FROM").map(|p| sel_pos + p)?;
    let select_body = &sql[sel_pos + 6..from_pos];
    let mut changed = false;

    let items: Vec<String> = select_body
        .split(',')
        .map(|part| {
            let trimmed = part.trim();
            if trimmed.contains('.') || trimmed.contains('(') || trimmed == "*" {
                return part.to_string();
            }
            let first_word = trimmed.split_whitespace().next().unwrap_or("");
            for (alias, tbl) in &tables {
                if tbl
                    .columns
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(first_word))
                {
                    changed = true;
                    return part.replacen(first_word, &format!("{alias}.{first_word}"), 1);
                }
            }
            part.to_string()
        })
        .collect();

    if !changed {
        return None;
    }

    let mut out = String::with_capacity(sql.len() + 32);
    out.push_str(&sql[..sel_pos + 6]);
    out.push_str(&items.join(","));
    out.push_str(&sql[from_pos..]);
    Some(out)
}

/// Extract a derived table subquery `FROM (SELECT ...)` into a leading `WITH extracted_cte AS (...)`.
pub fn extract_subquery_to_cte(sql: &str, cte_name: &str) -> Option<String> {
    let upper = sql.to_ascii_uppercase();
    let from_pos = upper.find("FROM")?;
    let after_from = &sql[from_pos + 4..];
    let open_rel = after_from.find('(')?;
    if !after_from[..open_rel].trim().is_empty() {
        return None;
    }
    let open_abs = from_pos + 4 + open_rel;
    let mut depth = 0i32;
    let mut close_abs = None;
    for (idx, ch) in sql[open_abs..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close_abs = Some(open_abs + idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let close_abs = close_abs?;
    let sub_sql = sql[open_abs + 1..close_abs].trim();
    if !sub_sql.to_ascii_uppercase().starts_with("SELECT") {
        return None;
    }
    let cte = if cte_name.trim().is_empty() {
        "extracted_cte"
    } else {
        cte_name.trim()
    };
    let mut main_sql = String::with_capacity(sql.len());
    main_sql.push_str(&sql[..open_abs]);
    main_sql.push_str(cte);
    main_sql.push_str(&sql[close_abs + 1..]);

    Some(format!("WITH {cte} AS (\n    {sub_sql}\n)\n{main_sql}"))
}

fn extract_table_aliases<'a>(sql: &str, schemas: &'a [SchemaInfo]) -> Vec<(String, &'a TableInfo)> {
    let mut out = Vec::new();
    let tokens: Vec<&str> = sql
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')'))
        .filter(|t| !t.is_empty())
        .collect();
    let reserved = [
        "WHERE", "JOIN", "LEFT", "RIGHT", "INNER", "OUTER", "FULL", "ON", "GROUP", "ORDER",
        "HAVING", "LIMIT", "OFFSET", "UNION", "SET", "AS", "SELECT",
    ];
    let mut i = 0usize;
    while i + 1 < tokens.len() {
        if tokens[i].eq_ignore_ascii_case("FROM") || tokens[i].eq_ignore_ascii_case("JOIN") {
            let raw_tbl = tokens[i + 1].trim_matches('"').trim_matches('`');
            let (schema_hint, tbl_name) = match raw_tbl.split_once('.') {
                Some((s, t)) => (Some(s), t),
                None => (None, raw_tbl),
            };
            if let Some(tbl) = find_table(schemas, schema_hint, tbl_name) {
                let mut alias = tbl.name.clone();
                if i + 2 < tokens.len() {
                    let next = tokens[i + 2];
                    if next.eq_ignore_ascii_case("AS") && i + 3 < tokens.len() {
                        alias = tokens[i + 3].trim_matches('"').to_string();
                    } else if !reserved.iter().any(|r| next.eq_ignore_ascii_case(r)) {
                        alias = next.trim_matches('"').to_string();
                    }
                }
                out.push((alias, tbl));
            }
        }
        i += 1;
    }
    out
}

fn find_table<'a>(
    schemas: &'a [SchemaInfo],
    schema_hint: Option<&str>,
    table_name: &str,
) -> Option<&'a TableInfo> {
    for schema in schemas {
        if let Some(sh) = schema_hint {
            if !schema.name.eq_ignore_ascii_case(sh) {
                continue;
            }
        }
        if let Some(tbl) = schema
            .tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(table_name))
        {
            return Some(tbl);
        }
    }
    None
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    haystack
        .to_ascii_lowercase()
        .find(&needle.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{ColumnInfo, TableKind};

    fn test_schemas() -> Vec<SchemaInfo> {
        vec![SchemaInfo {
            name: "main".to_string(),
            tables: vec![TableInfo {
                schema: "main".to_string(),
                name: "users".to_string(),
                kind: TableKind::Table,
                columns: vec![
                    ColumnInfo {
                        name: "id".into(),
                        data_type: "INTEGER".into(),
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                    },
                    ColumnInfo {
                        name: "email".into(),
                        data_type: "TEXT".into(),
                        nullable: false,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                    },
                ],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: None,
                comment: None,
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }]
    }

    #[test]
    fn expands_star_qualifies_and_extracts_cte() {
        let schemas = test_schemas();
        let expanded = expand_select_star("SELECT * FROM users WHERE id = 1;", &schemas).unwrap();
        assert_eq!(expanded, "SELECT id, email FROM users WHERE id = 1;");

        let qualified = qualify_columns("SELECT id, email FROM users u;", &schemas).unwrap();
        assert_eq!(qualified, "SELECT u.id, u.email FROM users u;");

        let renamed = rename_sql_identifier("SELECT u.id, 'u' FROM users u;", "u", "usr");
        assert_eq!(renamed, "SELECT usr.id, 'u' FROM users usr;");

        let cte = extract_subquery_to_cte(
            "SELECT id FROM (SELECT id, email FROM users) sub;",
            "active_users",
        )
        .unwrap();
        assert!(cte.starts_with("WITH active_users AS ("));
        assert!(cte.contains("FROM active_users sub;"));
    }
}

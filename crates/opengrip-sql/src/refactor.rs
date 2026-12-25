use opengrip_core::{SchemaInfo, TableInfo};

/// Contextual quick fix / intention offered at the cursor (`⌥↵` in the SQL editor).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickFixAction {
    pub title: String,
    pub replacement_sql: String,
}

/// Return applicable contextual quick fixes for a single SQL statement.
pub fn quick_fix_actions(sql: &str, schemas: &[SchemaInfo]) -> Vec<QuickFixAction> {
    let mut actions = Vec::new();
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return actions;
    }

    if let Some(expanded) = expand_select_star(sql, schemas) {
        actions.push(QuickFixAction {
            title: "Expand SELECT * to explicit columns".to_string(),
            replacement_sql: expanded,
        });
    }
    if let Some(qualified) = qualify_columns(sql, schemas) {
        actions.push(QuickFixAction {
            title: "Qualify all column references".to_string(),
            replacement_sql: qualified,
        });
    }
    if let Some(cte) = extract_subquery_to_cte(sql, "extracted_cte") {
        actions.push(QuickFixAction {
            title: "Extract subquery to CTE".to_string(),
            replacement_sql: cte,
        });
    }
    let upper = trimmed.to_ascii_uppercase();
    if (upper.starts_with("UPDATE ") || upper.starts_with("DELETE "))
        && !upper.contains(" WHERE ")
        && !upper.contains("\nWHERE ")
    {
        let base = trimmed.trim_end_matches(';').trim_end();
        let has_semi = trimmed.ends_with(';');
        let suffix = if has_semi { ";" } else { "" };
        actions.push(QuickFixAction {
            title: "Add safe WHERE clause".to_string(),
            replacement_sql: format!("{base}\nWHERE 1 = 0{suffix}"),
        });
    }

    actions
}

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
    let mut block_comment_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        let ch = sql[i..].chars().next().unwrap();
        if in_line_comment {
            out.push(ch);
            if b == b'\n' {
                in_line_comment = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if block_comment_depth > 0 {
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                block_comment_depth += 1;
                out.push_str("/*");
                i += 2;
                continue;
            }
            if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                block_comment_depth -= 1;
                out.push_str("*/");
                i += 2;
                continue;
            }
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if in_single {
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    out.push_str("''");
                    i += 2;
                    continue;
                }
                in_single = false;
                out.push('\'');
                i += 1;
                continue;
            }
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if in_double {
            if b == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    out.push_str("\"\"");
                    i += 2;
                    continue;
                }
                in_double = false;
                out.push('"');
                i += 1;
                continue;
            }
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            in_line_comment = true;
            out.push_str("--");
            i += 2;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            block_comment_depth = 1;
            out.push_str("/*");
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
        if ch.is_alphanumeric() || ch == '_' {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let next_ch = sql[i..].chars().next().unwrap();
                if next_ch.is_alphanumeric() || next_ch == '_' {
                    i += next_ch.len_utf8();
                } else {
                    break;
                }
            }
            let word = &sql[start..i];
            if word.eq_ignore_ascii_case(old) {
                out.push_str(new);
            } else {
                out.push_str(word);
            }
            continue;
        }
        out.push(ch);
        i += ch.len_utf8();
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
        if let Some(sh) = schema_hint
            && !schema.name.eq_ignore_ascii_case(sh)
        {
            continue;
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
                        enum_values: Vec::new(),
                    },
                    ColumnInfo {
                        name: "email".into(),
                        data_type: "TEXT".into(),
                        nullable: false,
                        is_primary_key: false,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    },
                ],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: None,
                comment: None,
                check_constraints: Vec::new(),
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }]
    }

    fn multi_table_schemas() -> Vec<SchemaInfo> {
        vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![
                TableInfo {
                    schema: "public".to_string(),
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
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "email".into(),
                            data_type: "TEXT".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "public".to_string(),
                    name: "orders".to_string(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "order_id".into(),
                            data_type: "INTEGER".into(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "total".into(),
                            data_type: "NUMERIC".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "public".to_string(),
                    name: "empty_tbl".to_string(),
                    kind: TableKind::Table,
                    columns: vec![],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                },
            ]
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

    #[test]
    fn expand_select_star_covers_aliases_joins_count_and_edge_cases() {
        let schemas = multi_table_schemas();

        // alias.*
        let alias_exp = expand_select_star(
            "SELECT u.*, o.total FROM public.users AS u JOIN orders o ON o.order_id = u.id;",
            &schemas,
        )
        .unwrap();
        assert_eq!(
            alias_exp,
            "SELECT u.id, u.email, o.total FROM public.users AS u JOIN orders o ON o.order_id = u.id;"
        );

        // Multi-table JOIN with plain *
        let join_exp = expand_select_star(
            "SELECT * FROM public.users u JOIN public.orders o ON o.order_id = u.id;",
            &schemas,
        )
        .unwrap();
        assert_eq!(
            join_exp,
            "SELECT u.id, u.email, o.order_id, o.total FROM public.users u JOIN public.orders o ON o.order_id = u.id;"
        );

        // COUNT(*) must not be expanded
        assert_eq!(
            expand_select_star("SELECT COUNT(*) FROM users;", &schemas),
            None
        );

        // Unknown table -> None
        assert_eq!(
            expand_select_star("SELECT * FROM nonexistent;", &schemas),
            None
        );

        // Wrong schema hint -> None
        assert_eq!(
            expand_select_star("SELECT * FROM other_schema.users;", &schemas),
            None
        );

        // Table with empty columns -> None (both plain * and alias.*)
        assert_eq!(
            expand_select_star("SELECT * FROM empty_tbl;", &schemas),
            None
        );
        assert_eq!(
            expand_select_star("SELECT e.* FROM empty_tbl e;", &schemas),
            None
        );
    }

    #[test]
    fn rename_sql_identifier_fixes_utf8_escaped_quotes_and_block_comments() {
        // Escaped single quotes '' must not flip in_single
        let escaped_sq = "SELECT 'it''s u here', u.id FROM users u;";
        assert_eq!(
            rename_sql_identifier(escaped_sq, "u", "usr"),
            "SELECT 'it''s u here', usr.id FROM users usr;"
        );

        // Escaped double quotes "" must not flip in_double
        let escaped_dq = r#"SELECT "a""u", u.id FROM users u;"#;
        assert_eq!(
            rename_sql_identifier(escaped_dq, "u", "usr"),
            r#"SELECT "a""u", usr.id FROM users usr;"#
        );

        // Block comments (including nested) must not rename identifiers inside
        let block = "SELECT /* keep u /* and u */ here */ u.id -- also u\nFROM users u;";
        assert_eq!(
            rename_sql_identifier(block, "u", "usr"),
            "SELECT /* keep u /* and u */ here */ usr.id -- also u\nFROM users usr;"
        );

        // Multi-byte UTF-8 across identifiers, strings, comments, punctuation
        let utf8 = "SELECT u.año, 'café — u' -- ñoño u\n/* résumé u */ FROM naïve u WHERE u.símbolo ≠ '€';";
        assert_eq!(
            rename_sql_identifier(utf8, "u", "usr"),
            "SELECT usr.año, 'café — u' -- ñoño u\n/* résumé u */ FROM naïve usr WHERE usr.símbolo ≠ '€';"
        );

        // Partial word non-matches and no-op cases
        assert_eq!(
            rename_sql_identifier("SELECT user_id, u FROM users u;", "u", "usr"),
            "SELECT user_id, usr FROM users usr;"
        );
        assert_eq!(
            rename_sql_identifier("SELECT u FROM t;", "u", "u"),
            "SELECT u FROM t;"
        );
        assert_eq!(
            rename_sql_identifier("SELECT u FROM t;", " ", "usr"),
            "SELECT u FROM t;"
        );
        assert_eq!(
            rename_sql_identifier("SELECT u FROM t;", "u", ""),
            "SELECT u FROM t;"
        );
    }

    #[test]
    fn qualify_columns_handles_qualified_functions_aliases_and_multitable() {
        let schemas = multi_table_schemas();

        // Multi-table disambiguation, preserving aliases, skipping already-qualified and functions
        let sql = "SELECT u.id, email AS mail, COUNT(*), total, unknown_col FROM users u JOIN orders o ON o.order_id = u.id;";
        let qualified = qualify_columns(sql, &schemas).unwrap();
        assert_eq!(
            qualified,
            "SELECT u.id, u.email AS mail, COUNT(*), o.total, unknown_col FROM users u JOIN orders o ON o.order_id = u.id;"
        );

        // Already qualified / * / functions only -> None
        assert_eq!(
            qualify_columns("SELECT u.id, COUNT(*), * FROM users u;", &schemas),
            None
        );

        // Unknown table -> None
        assert_eq!(qualify_columns("SELECT id FROM ghost;", &schemas), None);
    }

    #[test]
    fn extract_subquery_to_cte_handles_nested_parens_and_edge_cases() {
        // Nested parens + empty cte_name defaults to extracted_cte
        let nested =
            "SELECT id FROM (SELECT id, COALESCE(email, 'a') FROM users WHERE id IN (1, 2)) sub;";
        let extracted = extract_subquery_to_cte(nested, "   ").unwrap();
        assert!(extracted.starts_with("WITH extracted_cte AS ("));
        assert!(extracted.contains("WHERE id IN (1, 2)"));
        assert!(extracted.ends_with("SELECT id FROM extracted_cte sub;"));

        // Non-SELECT subquery -> None
        assert_eq!(
            extract_subquery_to_cte("SELECT * FROM (VALUES (1)) v;", "c"),
            None
        );

        // Unclosed paren -> None
        assert_eq!(
            extract_subquery_to_cte("SELECT * FROM (SELECT 1 FROM t", "c"),
            None
        );

        // Non-empty text between FROM and '(' -> None
        assert_eq!(
            extract_subquery_to_cte("SELECT * FROM users WHERE id IN (SELECT 1);", "c"),
            None
        );

        // No FROM -> None
        assert_eq!(extract_subquery_to_cte("SELECT 1;", "c"), None);
    }

    #[test]
    fn quick_fix_actions_surfaces_expand_qualify_cte_and_safe_where() {
        let schemas = multi_table_schemas();

        let sel_star = quick_fix_actions("SELECT * FROM users;", &schemas);
        assert!(sel_star.iter().any(|a| a.title.contains("Expand SELECT *")));

        let unqual = quick_fix_actions("SELECT email FROM users u;", &schemas);
        assert!(unqual.iter().any(
            |a| a.title.contains("Qualify all column") && a.replacement_sql.contains("u.email")
        ));

        let unsafe_del = quick_fix_actions("DELETE FROM users;", &schemas);
        let where_fix = unsafe_del
            .iter()
            .find(|a| a.title.contains("WHERE"))
            .expect("should propose WHERE fix");
        assert!(where_fix.replacement_sql.contains("WHERE 1 = 0;"));
    }
}

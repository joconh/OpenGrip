use opengrip_core::EngineKind;
use sqlparser::ast::Statement;
use sqlparser::dialect::{Dialect, PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyWarning {
    DeleteWithoutWhere,
    UpdateWithoutWhere,
    DropObject(String),
    TruncateTable,
}

impl SafetyWarning {
    pub fn message(&self) -> String {
        match self {
            Self::DeleteWithoutWhere => "DELETE statement has no WHERE clause".to_string(),
            Self::UpdateWithoutWhere => "UPDATE statement has no WHERE clause".to_string(),
            Self::DropObject(obj) => format!("Destructive DROP statement ({obj})"),
            Self::TruncateTable => "Destructive TRUNCATE statement".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SqlAnalysis {
    pub statement_count: usize,
    pub is_write: bool,
    pub warnings: Vec<SafetyWarning>,
}

fn dialect_for(engine: EngineKind) -> Box<dyn Dialect> {
    match engine {
        EngineKind::Sqlite => Box::new(SQLiteDialect {}),
        EngineKind::Postgres => Box::new(PostgreSqlDialect {}),
    }
}

/// Inspect SQL text for write operations and potentially dangerous statements.
pub fn analyze_sql(sql: &str, engine: EngineKind) -> SqlAnalysis {
    let dialect = dialect_for(engine);
    let Ok(statements) = Parser::parse_sql(dialect.as_ref(), sql) else {
        // Fallback heuristic when parsing incomplete/dialect-specific SQL
        let upper = sql.trim().to_uppercase();
        let is_write = [
            "INSERT", "UPDATE", "DELETE", "DROP", "ALTER", "CREATE", "TRUNCATE", "REPLACE",
        ]
        .iter()
        .any(|kw| upper.starts_with(kw));
        return SqlAnalysis {
            statement_count: usize::from(!upper.is_empty()),
            is_write,
            warnings: Vec::new(),
        };
    };

    let mut analysis = SqlAnalysis {
        statement_count: statements.len(),
        is_write: false,
        warnings: Vec::new(),
    };

    for stmt in &statements {
        match stmt {
            Statement::Query(_) | Statement::Explain { .. } | Statement::ShowTables { .. } => {}
            Statement::Delete(del) => {
                analysis.is_write = true;
                if del.selection.is_none() {
                    analysis.warnings.push(SafetyWarning::DeleteWithoutWhere);
                }
            }
            Statement::Update { selection, .. } => {
                analysis.is_write = true;
                if selection.is_none() {
                    analysis.warnings.push(SafetyWarning::UpdateWithoutWhere);
                }
            }
            Statement::Drop { object_type, .. } => {
                analysis.is_write = true;
                analysis
                    .warnings
                    .push(SafetyWarning::DropObject(object_type.to_string()));
            }
            Statement::Truncate { .. } => {
                analysis.is_write = true;
                analysis.warnings.push(SafetyWarning::TruncateTable);
            }
            _ => {
                analysis.is_write = true;
            }
        }
    }

    analysis
}

/// Extract the SQL statement at a given byte offset (cursor position) in a multi-statement script.
pub fn statement_at_offset(sql: &str, cursor_byte: usize) -> &str {
    let bytes = sql.as_bytes();
    let clamped = cursor_byte.min(bytes.len());

    let mut start = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_line_comment = false;

    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if !in_single && !in_double && b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            in_double = !in_double;
        } else if b == b';' && !in_single && !in_double {
            if clamped <= i {
                return sql[start..=i].trim();
            }
            start = i + 1;
        }
        i += 1;
    }

    sql[start..].trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_delete_without_where() {
        let analysis = analyze_sql("DELETE FROM users;", EngineKind::Postgres);
        assert!(analysis.is_write);
        assert_eq!(analysis.warnings, vec![SafetyWarning::DeleteWithoutWhere]);
    }

    #[test]
    fn allows_safe_select() {
        let analysis = analyze_sql("SELECT * FROM users WHERE id = 1;", EngineKind::Sqlite);
        assert!(!analysis.is_write);
        assert!(analysis.warnings.is_empty());
    }

    #[test]
    fn extracts_statement_under_cursor() {
        let script = "SELECT 1;\nSELECT 2;\nSELECT 3;";
        assert_eq!(statement_at_offset(script, 14), "SELECT 2;");
    }
}

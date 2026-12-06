//! Server-side cursor streaming helpers for fetching large result sets in chunks
//! without rewriting complex CTE/window queries with `LIMIT`/`OFFSET`.

use opengrip_core::{DatabaseDriver, DbError, EngineKind, QueryResult};

#[derive(Debug, Clone)]
pub struct ServerCursorConfig {
    pub cursor_name: String,
    pub fetch_size: usize,
}

impl Default for ServerCursorConfig {
    fn default() -> Self {
        Self {
            cursor_name: "opengrip_cur".to_string(),
            fetch_size: 500,
        }
    }
}

/// Build the dialect-appropriate cursor lifecycle SQL statements (`DECLARE`, `FETCH`, `CLOSE`).
pub fn build_cursor_statements(
    sql: &str,
    config: &ServerCursorConfig,
    engine: EngineKind,
) -> Option<(String, String, String)> {
    let trimmed = sql.trim().trim_end_matches(';');
    if trimmed.is_empty() {
        return None;
    }
    match engine {
        EngineKind::Postgres => Some((
            format!(
                "DECLARE {} NO SCROLL CURSOR FOR {trimmed}",
                config.cursor_name
            ),
            format!(
                "FETCH FORWARD {} FROM {}",
                config.fetch_size, config.cursor_name
            ),
            format!("CLOSE {}", config.cursor_name),
        )),
        EngineKind::MsSql => Some((
            format!(
                "DECLARE {} CURSOR FAST_FORWARD FOR {trimmed}; OPEN {}",
                config.cursor_name, config.cursor_name
            ),
            format!("FETCH NEXT FROM {}", config.cursor_name),
            format!(
                "CLOSE {}; DEALLOCATE {}",
                config.cursor_name, config.cursor_name
            ),
        )),
        _ => None,
    }
}

/// Stream up to `max_chunks` chunks from a PostgreSQL server-side cursor inside a read transaction.
pub async fn stream_postgres_cursor(
    driver: &dyn DatabaseDriver,
    sql: &str,
    config: &ServerCursorConfig,
    max_chunks: usize,
) -> Result<QueryResult, DbError> {
    let Some((declare_sql, fetch_sql, close_sql)) =
        build_cursor_statements(sql, config, EngineKind::Postgres)
    else {
        return driver.execute_query(sql, config.fetch_size).await;
    };

    driver.begin_transaction().await?;
    if let Err(err) = driver.execute_query(&declare_sql, 1).await {
        let _ = driver.rollback_transaction().await;
        return Err(err);
    }

    let mut combined: Option<QueryResult> = None;
    for _ in 0..max_chunks.max(1) {
        match driver.execute_query(&fetch_sql, config.fetch_size).await {
            Ok(chunk) => {
                let count = chunk.rows.len();
                if let Some(ref mut acc) = combined {
                    acc.elapsed_ms += chunk.elapsed_ms;
                    acc.rows.extend(chunk.rows);
                } else {
                    combined = Some(chunk);
                }
                if count < config.fetch_size {
                    break;
                }
            }
            Err(err) => {
                let _ = driver.execute_query(&close_sql, 1).await;
                let _ = driver.rollback_transaction().await;
                return Err(err);
            }
        }
    }

    let _ = driver.execute_query(&close_sql, 1).await;
    let _ = driver.commit_transaction().await;

    Ok(combined.unwrap_or_else(|| QueryResult::empty(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_postgres_and_mssql_cursor_statements() {
        let cfg = ServerCursorConfig {
            cursor_name: "c1".into(),
            fetch_size: 250,
        };
        let (decl, fetch, close) =
            build_cursor_statements("SELECT * FROM orders;", &cfg, EngineKind::Postgres).unwrap();
        assert_eq!(decl, "DECLARE c1 NO SCROLL CURSOR FOR SELECT * FROM orders");
        assert_eq!(fetch, "FETCH FORWARD 250 FROM c1");
        assert_eq!(close, "CLOSE c1");

        let (m_decl, _, m_close) =
            build_cursor_statements("SELECT * FROM orders;", &cfg, EngineKind::MsSql).unwrap();
        assert!(m_decl.contains("FAST_FORWARD"));
        assert!(m_close.contains("DEALLOCATE c1"));
    }
}

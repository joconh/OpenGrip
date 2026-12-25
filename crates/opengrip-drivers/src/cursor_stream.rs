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

/// Stream up to `max_chunks` chunks from a PostgreSQL server-side cursor inside a read transaction,
/// passing each fetched chunk to `on_chunk` without accumulating the entire result in RAM.
/// Returning `Ok(false)` from `on_chunk` stops iteration cleanly.
pub async fn stream_postgres_cursor_chunks<F>(
    driver: &dyn DatabaseDriver,
    sql: &str,
    config: &ServerCursorConfig,
    max_chunks: usize,
    mut on_chunk: F,
) -> Result<usize, DbError>
where
    F: FnMut(QueryResult) -> Result<bool, DbError>,
{
    let Some((declare_sql, fetch_sql, close_sql)) =
        build_cursor_statements(sql, config, EngineKind::Postgres)
    else {
        let single = driver.execute_query(sql, config.fetch_size).await?;
        let count = single.rows.len();
        let _ = on_chunk(single)?;
        return Ok(count);
    };

    driver.begin_transaction().await?;
    if let Err(err) = driver.execute_query(&declare_sql, 1).await {
        let _ = driver.rollback_transaction().await;
        return Err(err);
    }

    let mut total_rows = 0usize;
    for _ in 0..max_chunks.max(1) {
        match driver.execute_query(&fetch_sql, config.fetch_size).await {
            Ok(chunk) => {
                let count = chunk.rows.len();
                total_rows += count;
                let keep_going = match on_chunk(chunk) {
                    Ok(v) => v,
                    Err(err) => {
                        let _ = driver.execute_query(&close_sql, 1).await;
                        let _ = driver.rollback_transaction().await;
                        return Err(err);
                    }
                };
                if !keep_going || count < config.fetch_size {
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

    Ok(total_rows)
}

/// Stream up to `max_chunks` chunks from a PostgreSQL server-side cursor inside a read transaction.
pub async fn stream_postgres_cursor(
    driver: &dyn DatabaseDriver,
    sql: &str,
    config: &ServerCursorConfig,
    max_chunks: usize,
) -> Result<QueryResult, DbError> {
    let mut combined: Option<QueryResult> = None;
    stream_postgres_cursor_chunks(driver, sql, config, max_chunks, |chunk| {
        if let Some(ref mut acc) = combined {
            acc.elapsed_ms += chunk.elapsed_ms;
            acc.rows.extend(chunk.rows);
        } else {
            combined = Some(chunk);
        }
        Ok(true)
    })
    .await?;
    Ok(combined.unwrap_or_else(|| QueryResult::empty(0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeCall, FakeDriver};
    use opengrip_core::{CellValue, ColumnMeta};

    fn chunk_result(rows: usize, elapsed_ms: u64) -> QueryResult {
        QueryResult {
            columns: vec![ColumnMeta {
                name: "id".into(),
                type_name: "int4".into(),
                nullable: Some(false),
            }],
            rows: (0..rows).map(|i| vec![CellValue::Int(i as i64)]).collect(),
            rows_affected: None,
            elapsed_ms,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn default_config_and_build_cursor_statements() {
        let def = ServerCursorConfig::default();
        assert_eq!(def.cursor_name, "opengrip_cur");
        assert_eq!(def.fetch_size, 500);

        // Empty / whitespace / semicolon-only -> None
        assert!(build_cursor_statements("", &def, EngineKind::Postgres).is_none());
        assert!(build_cursor_statements("   ;  ", &def, EngineKind::Postgres).is_none());

        // Non-PG/MSSQL engines -> None
        assert!(build_cursor_statements("SELECT 1", &def, EngineKind::Sqlite).is_none());
        assert!(build_cursor_statements("SELECT 1", &def, EngineKind::MySql).is_none());
        assert!(build_cursor_statements("SELECT 1", &def, EngineKind::DuckDb).is_none());

        let cfg = ServerCursorConfig {
            cursor_name: "c1".into(),
            fetch_size: 250,
        };
        let (decl, fetch, close) =
            build_cursor_statements("SELECT * FROM orders;", &cfg, EngineKind::Postgres).unwrap();
        assert_eq!(decl, "DECLARE c1 NO SCROLL CURSOR FOR SELECT * FROM orders");
        assert_eq!(fetch, "FETCH FORWARD 250 FROM c1");
        assert_eq!(close, "CLOSE c1");

        let (m_decl, m_fetch, m_close) =
            build_cursor_statements("SELECT * FROM orders;", &cfg, EngineKind::MsSql).unwrap();
        assert!(m_decl.contains("FAST_FORWARD"));
        assert!(m_decl.contains("OPEN c1"));
        assert_eq!(m_fetch, "FETCH NEXT FROM c1");
        assert!(m_close.contains("DEALLOCATE c1"));
    }

    #[tokio::test]
    async fn stream_postgres_cursor_combines_multiple_chunks_until_short_read() {
        let cfg = ServerCursorConfig {
            cursor_name: "cur".into(),
            fetch_size: 2,
        };
        let driver = FakeDriver::new(
            EngineKind::Postgres,
            vec![
                Ok(QueryResult::empty(0)), // DECLARE
                Ok(chunk_result(2, 10)),   // FETCH #1 (full)
                Ok(chunk_result(1, 5)),    // FETCH #2 (short -> stops)
                Ok(QueryResult::empty(0)), // CLOSE
            ],
        );

        let res = stream_postgres_cursor(&driver, "SELECT id FROM t;", &cfg, 5)
            .await
            .unwrap();
        assert_eq!(res.rows.len(), 3);
        assert_eq!(res.elapsed_ms, 15);
        assert_eq!(
            driver.calls(),
            vec![
                FakeCall::Begin,
                FakeCall::Query(
                    "DECLARE cur NO SCROLL CURSOR FOR SELECT id FROM t".into(),
                    1
                ),
                FakeCall::Query("FETCH FORWARD 2 FROM cur".into(), 2),
                FakeCall::Query("FETCH FORWARD 2 FROM cur".into(), 2),
                FakeCall::Query("CLOSE cur".into(), 1),
                FakeCall::Commit,
            ]
        );
    }

    #[tokio::test]
    async fn stream_postgres_cursor_respects_max_chunks_and_zero_clamp() {
        let cfg = ServerCursorConfig {
            cursor_name: "cur".into(),
            fetch_size: 2,
        };
        // max_chunks = 2 stops after 2 full chunks
        let driver = FakeDriver::new(
            EngineKind::Postgres,
            vec![
                Ok(QueryResult::empty(0)),
                Ok(chunk_result(2, 3)),
                Ok(chunk_result(2, 4)),
                Ok(QueryResult::empty(0)),
            ],
        );
        let res = stream_postgres_cursor(&driver, "SELECT 1", &cfg, 2)
            .await
            .unwrap();
        assert_eq!(res.rows.len(), 4);
        assert_eq!(res.elapsed_ms, 7);

        // max_chunks = 0 clamps to 1
        let driver0 = FakeDriver::new(
            EngineKind::Postgres,
            vec![
                Ok(QueryResult::empty(0)),
                Ok(chunk_result(2, 9)),
                Ok(QueryResult::empty(0)),
            ],
        );
        let res0 = stream_postgres_cursor(&driver0, "SELECT 1", &cfg, 0)
            .await
            .unwrap();
        assert_eq!(res0.rows.len(), 2);
        assert_eq!(driver0.calls().len(), 5); // Begin, DECLARE, 1x FETCH, CLOSE, Commit
    }

    #[tokio::test]
    async fn stream_postgres_cursor_empty_sql_falls_back_to_execute_query() {
        let cfg = ServerCursorConfig::default();
        let driver = FakeDriver::new(EngineKind::Postgres, vec![Ok(QueryResult::empty(1))]);

        let res = stream_postgres_cursor(&driver, "   ", &cfg, 3)
            .await
            .unwrap();
        assert!(res.rows.is_empty());
        assert_eq!(
            driver.calls(),
            vec![FakeCall::Query("   ".into(), cfg.fetch_size)]
        );
    }

    #[tokio::test]
    async fn stream_postgres_cursor_propagates_begin_transaction_error() {
        let cfg = ServerCursorConfig::default();
        let driver = FakeDriver::new(EngineKind::Postgres, vec![])
            .with_begin_error(DbError::ConnectionFailed("tx failed".into()));

        let err = stream_postgres_cursor(&driver, "SELECT 1", &cfg, 2)
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::ConnectionFailed(_)));
        assert_eq!(driver.calls(), vec![FakeCall::Begin]);
    }

    #[tokio::test]
    async fn stream_postgres_cursor_rolls_back_on_declare_error() {
        let cfg = ServerCursorConfig {
            cursor_name: "cur".into(),
            fetch_size: 10,
        };
        let driver = FakeDriver::new(
            EngineKind::Postgres,
            vec![Err(DbError::QueryFailed("bad sql".into()))],
        );

        let err = stream_postgres_cursor(&driver, "SELECT nope", &cfg, 2)
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::QueryFailed(_)));
        assert_eq!(
            driver.calls(),
            vec![
                FakeCall::Begin,
                FakeCall::Query("DECLARE cur NO SCROLL CURSOR FOR SELECT nope".into(), 1),
                FakeCall::Rollback,
            ]
        );
    }

    #[tokio::test]
    async fn stream_postgres_cursor_closes_and_rolls_back_on_mid_stream_fetch_error() {
        let cfg = ServerCursorConfig {
            cursor_name: "cur".into(),
            fetch_size: 2,
        };
        let driver = FakeDriver::new(
            EngineKind::Postgres,
            vec![
                Ok(QueryResult::empty(0)),                         // DECLARE
                Ok(chunk_result(2, 4)),                            // FETCH #1 ok
                Err(DbError::QueryFailed("cursor broken".into())), // FETCH #2 fails
                Ok(QueryResult::empty(0)),                         // CLOSE
            ],
        );

        let err = stream_postgres_cursor(&driver, "SELECT id FROM t", &cfg, 5)
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::QueryFailed(_)));
        assert_eq!(
            driver.calls(),
            vec![
                FakeCall::Begin,
                FakeCall::Query(
                    "DECLARE cur NO SCROLL CURSOR FOR SELECT id FROM t".into(),
                    1
                ),
                FakeCall::Query("FETCH FORWARD 2 FROM cur".into(), 2),
                FakeCall::Query("FETCH FORWARD 2 FROM cur".into(), 2),
                FakeCall::Query("CLOSE cur".into(), 1),
                FakeCall::Rollback,
            ]
        );
    }

    #[tokio::test]
    async fn stream_postgres_cursor_chunks_supports_early_stop_and_callback_error() {
        let cfg = ServerCursorConfig {
            cursor_name: "c_stop".into(),
            fetch_size: 3,
        };
        let driver = FakeDriver::new(
            EngineKind::Postgres,
            vec![
                Ok(QueryResult::empty(0)), // DECLARE
                Ok(chunk_result(3, 1)),    // FETCH #1
                Ok(QueryResult::empty(0)), // CLOSE
            ],
        );
        let mut seen = Vec::new();
        let total = stream_postgres_cursor_chunks(&driver, "SELECT 1", &cfg, 5, |chunk| {
            seen.push(chunk.rows.len());
            Ok(false)
        })
        .await
        .unwrap();
        assert_eq!(total, 3);
        assert_eq!(seen, vec![3]);
        assert!(driver.calls().iter().any(|c| matches!(c, FakeCall::Commit)));

        let err_drv = FakeDriver::new(
            EngineKind::Postgres,
            vec![
                Ok(QueryResult::empty(0)), // DECLARE
                Ok(chunk_result(2, 1)),    // FETCH #1
                Ok(QueryResult::empty(0)), // CLOSE
            ],
        );
        let res = stream_postgres_cursor_chunks(&err_drv, "SELECT 1", &cfg, 5, |_| {
            Err(DbError::QueryFailed("disk full".into()))
        })
        .await;
        assert!(matches!(res, Err(DbError::QueryFailed(_))));
        assert!(
            err_drv
                .calls()
                .iter()
                .any(|c| matches!(c, FakeCall::Rollback))
        );
    }
}

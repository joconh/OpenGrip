//! libSQL and ClickHouse integration tests. They need live servers, so they are ignored by
//! default: `OPENGRIP_TEST_LIBSQL=http://127.0.0.1:18080 OPENGRIP_TEST_CLICKHOUSE=http://user:pw@127.0.0.1:18123/default cargo test -p opengrip-drivers --test http_engines_live -- --ignored`

#![cfg(all(feature = "clickhouse", feature = "libsql"))]

use opengrip_core::{CellValue, ConnectionConfig, DatabaseDriver, DbError};
use opengrip_drivers::{ClickHouseDriver, LibSqlDriver};

fn url(variable: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| panic!("{variable} not set"))
}

async fn scalar(driver: &dyn DatabaseDriver, sql: &str) -> String {
    let result = driver.execute_query(sql, 10).await.unwrap();
    result.rows[0][0].display_text()
}

#[tokio::test]
#[ignore]
async fn libsql_transaction_applies_all_or_nothing() {
    let mut config =
        ConnectionConfig::from_libsql_url("test", &url("OPENGRIP_TEST_LIBSQL")).unwrap();
    let driver = LibSqlDriver::connect(&config).unwrap();
    for sql in [
        "DROP TABLE IF EXISTS og_tx",
        "CREATE TABLE og_tx (id INTEGER PRIMARY KEY, data BLOB)",
    ] {
        driver.execute_query(sql, 10).await.unwrap();
    }
    let sql =
        |statements: &[&str]| -> Vec<String> { statements.iter().map(|s| s.to_string()).collect() };
    let count = "SELECT COUNT(*) FROM og_tx";

    let failing = sql(&[
        "INSERT INTO og_tx (id) VALUES (1)",
        "INSERT INTO og_tx (id) VALUES (1)",
        "INSERT INTO og_tx (id) VALUES (2)",
    ]);
    let error = driver.execute_transaction(&failing).await.unwrap_err();
    assert!(error.to_string().contains("UNIQUE"), "{error}");
    assert_eq!(scalar(&driver, count).await, "0");

    let good = sql(&[
        "INSERT INTO og_tx VALUES (1, X'DEAD')",
        "INSERT INTO og_tx VALUES (2, X'BEEF01')",
    ]);
    assert_eq!(driver.execute_transaction(&good).await.unwrap(), 2);
    assert_eq!(scalar(&driver, count).await, "2");

    let blobs = driver
        .execute_query("SELECT data FROM og_tx ORDER BY id", 10)
        .await
        .unwrap();
    assert_eq!(blobs.rows[0][0], CellValue::Bytes(vec![0xDE, 0xAD].into()));
    assert_eq!(
        blobs.rows[1][0],
        CellValue::Bytes(vec![0xBE, 0xEF, 0x01].into())
    );

    let schemas = driver.load_schema().await.unwrap();
    assert!(schemas[0].tables.iter().any(|t| t.name == "og_tx"));

    config.read_only = true;
    let reader = LibSqlDriver::connect(&config).unwrap();
    assert_eq!(scalar(&reader, count).await, "2");
    assert!(!reader.load_schema().await.unwrap()[0].tables.is_empty());
    let write = reader.execute_query("DELETE FROM og_tx", 10).await;
    assert!(matches!(write, Err(DbError::ReadOnlyViolation(_))));
}

#[tokio::test]
#[ignore]
async fn clickhouse_shows_rows_for_commented_queries_and_is_read_only() {
    let mut config =
        ConnectionConfig::from_clickhouse_url("test", &url("OPENGRIP_TEST_CLICKHOUSE")).unwrap();
    let driver = ClickHouseDriver::connect(&config).unwrap();
    for sql in [
        "-- first, a comment\nSELECT 7 AS x",
        "/* block */ SELECT 7 AS x -- trailing",
        "SELECT 7 AS x;",
    ] {
        assert_eq!(scalar(&driver, sql).await, "7", "{sql}");
    }
    for sql in [
        "DROP TABLE IF EXISTS og_ro",
        "CREATE TABLE og_ro (id UInt32) ENGINE = MergeTree ORDER BY id",
        "INSERT INTO og_ro VALUES (1)",
    ] {
        driver.execute_query(sql, 10).await.unwrap();
    }
    assert!(!driver.load_schema().await.unwrap().is_empty());

    config.read_only = true;
    let reader = ClickHouseDriver::connect(&config).unwrap();
    assert_eq!(scalar(&reader, "SELECT count() FROM og_ro").await, "1");
    assert!(!reader.load_schema().await.unwrap().is_empty());
    let write = reader.execute_query("TRUNCATE TABLE og_ro", 10).await;
    assert!(matches!(write, Err(DbError::ReadOnlyViolation(_))));
    // Even past the client-side check, the server refuses.
    let batch = reader
        .execute_transaction(&["TRUNCATE TABLE og_ro".to_string()])
        .await;
    assert!(batch.is_err());
}

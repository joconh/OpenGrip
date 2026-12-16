//! A row-limited query must use memory in proportion to the limit, not to the size of the result.
//!
//! Needs live servers, so the tests are ignored by default:
//! `OPENGRIP_TEST_PG=postgres://user:pass@127.0.0.1:5432/postgres OPENGRIP_TEST_MYSQL=mysql://root:pw@127.0.0.1:3390/mysql OPENGRIP_TEST_MSSQL=mssql://sa:pw@127.0.0.1:1433/master cargo test -p opengrip-drivers --test limited_query_memory -- --ignored --test-threads=1`

use opengrip_core::{ConnectionConfig, DatabaseDriver};
use opengrip_drivers::{PostgresDriver, SqliteDriver};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static TEST_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Tracking;

// SAFETY: forwards to the system allocator and only counts sizes.
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
        PEAK.fetch_max(live, Ordering::SeqCst);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Tracking = Tracking;

/// 200,000 rows of about 200 bytes each: some 40 MB if the whole result were buffered.
const ROWS: usize = 200_000;
const LIMIT: usize = 500;
const PEAK_BUDGET: usize = 8 * 1024 * 1024;

async fn assert_bounded(driver: &dyn DatabaseDriver, sql: &str) {
    let _guard = TEST_GUARD.lock().await;
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let result = driver.execute_query(sql, LIMIT).await.unwrap();
    let peak = PEAK.load(Ordering::SeqCst).saturating_sub(before);
    println!("peak {} KB for {LIMIT} of {ROWS} rows", peak / 1024);

    assert_eq!(result.rows.len(), LIMIT);
    assert!(result.truncated);
    assert!(peak < PEAK_BUDGET, "peak allocation was {peak} bytes");

    // The connection is still usable, and a result within the limit is not marked truncated.
    let small = driver.execute_query("SELECT 1", LIMIT).await.unwrap();
    assert_eq!(small.rows.len(), 1);
    assert!(!small.truncated);
}

#[tokio::test]
async fn sqlite_limited_query_has_bounded_memory() {
    let driver = SqliteDriver::demo().unwrap();
    let sql = format!(
        "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < {ROWS}) \
         SELECT x, printf('%0200d', x) FROM cnt"
    );
    assert_bounded(&driver, &sql).await;
}

#[cfg(feature = "duckdb")]
#[tokio::test]
async fn duckdb_limited_query_has_bounded_memory() {
    let driver =
        opengrip_drivers::DuckDbDriver::connect(&ConnectionConfig::duckdb_memory("mem")).unwrap();
    let sql = format!(
        "SELECT i, repeat('x', 200) FROM range(1, {}) t(i)",
        ROWS + 1
    );
    assert_bounded(&driver, &sql).await;
}

#[tokio::test]
#[ignore]
async fn postgres_limited_query_has_bounded_memory() {
    let url = std::env::var("OPENGRIP_TEST_PG").expect("OPENGRIP_TEST_PG not set");
    let config = ConnectionConfig::from_postgres_uri("test", &url).unwrap();
    let driver = PostgresDriver::connect(&config).await.unwrap();
    let sql = format!("SELECT g, repeat('x', 200) FROM generate_series(1, {ROWS}) g");
    assert_bounded(&driver, &sql).await;

    // An error raised after the row limit was reached is still reported.
    let late_error = "SELECT 1 / (2000 - g) FROM generate_series(1, 3000) g";
    assert!(driver.execute_query(late_error, LIMIT).await.is_err());
}

#[cfg(feature = "mysql")]
#[tokio::test]
#[ignore]
async fn mysql_limited_query_has_bounded_memory() {
    let url = std::env::var("OPENGRIP_TEST_MYSQL").expect("OPENGRIP_TEST_MYSQL not set");
    let config = ConnectionConfig::from_mysql_uri("test", &url).unwrap();
    let driver = opengrip_drivers::MySqlDriver::connect(&config)
        .await
        .unwrap();
    // A recursive CTE would hit `cte_max_recursion_depth`, so cross-join digit tables instead.
    let digits = (0..10)
        .map(|n| format!("SELECT {n} AS n"))
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    let sql = format!(
        "SELECT a.n, REPEAT('x', 200) FROM ({digits}) a, ({digits}) b, ({digits}) c, \
         ({digits}) d, ({digits}) e, (SELECT 0 AS n UNION ALL SELECT 1) f"
    );
    assert_bounded(&driver, &sql).await;
}

#[tokio::test]
#[ignore]
async fn mssql_limited_query_has_bounded_memory() {
    let url = std::env::var("OPENGRIP_TEST_MSSQL").expect("OPENGRIP_TEST_MSSQL not set");
    let config = ConnectionConfig::from_mssql_uri("test", &url).unwrap();
    let driver = opengrip_drivers::MsSqlDriver::connect(&config)
        .await
        .unwrap();
    let sql = format!(
        "SELECT TOP {ROWS} 1, REPLICATE('x', 200) FROM sys.all_columns a CROSS JOIN sys.all_columns b"
    );
    assert_bounded(&driver, &sql).await;
}

//! SQL Server integration tests. They need a live server, so they are ignored by default:
//! `OPENGRIP_TEST_MSSQL='mssql://sa:password@127.0.0.1:14330/master' cargo test -p opengrip-drivers --test mssql_live -- --ignored --test-threads=1`
//! They create and drop the database `og_test`.

use opengrip_core::{
    CellEdit, CellValue, ChangeSet, ConnectionConfig, DatabaseDriver, DbError, EngineKind, SslMode,
    TableKind, build_table_query, limited_select, sql_literal,
};
use opengrip_drivers::MsSqlDriver;
use opengrip_sql::{
    AlterTableOp, build_explain_sql, generate_add_column_sql, generate_alter_table_sql,
    generate_table_ddl, parse_explain_result, split_statements_for, wrap_paginated_select,
};
use opengrip_storage::{
    ParsedImportData, build_import_inserts, build_sql_dump, infer_create_table_sql,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn config() -> ConnectionConfig {
    let url = std::env::var("OPENGRIP_TEST_MSSQL").expect("OPENGRIP_TEST_MSSQL not set");
    ConnectionConfig::from_mssql_uri("test", &url).unwrap()
}

async fn run(driver: &MsSqlDriver, sql: &str) -> opengrip_core::QueryResult {
    driver
        .execute_query(sql, 500)
        .await
        .unwrap_or_else(|err| panic!("{sql}\n{err}"))
}

async fn scalar(driver: &MsSqlDriver, sql: &str) -> String {
    run(driver, sql).await.rows[0][0].display_text()
}

/// A driver connected to a freshly created `og_test` database.
async fn fresh_database() -> MsSqlDriver {
    let driver = MsSqlDriver::connect(&config()).await.unwrap();
    run(
        &driver,
        "IF DB_ID('og_test') IS NOT NULL BEGIN \
           ALTER DATABASE og_test SET SINGLE_USER WITH ROLLBACK IMMEDIATE; \
           DROP DATABASE og_test; \
         END",
    )
    .await;
    run(&driver, "CREATE DATABASE og_test").await;
    driver.switch_database("og_test").await.unwrap();
    driver
}

const SETUP: &str = "
CREATE SCHEMA app
GO
CREATE TABLE app.team (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(50) NOT NULL);
CREATE TABLE app.person (
  id int NOT NULL PRIMARY KEY,
  team_id int NULL REFERENCES app.team(id),
  name nvarchar(max) NOT NULL DEFAULT N'x',
  score decimal(10,2) NULL
);
CREATE INDEX person_team ON app.person (team_id);
CREATE SEQUENCE app.numbers AS int START WITH 1;
GO
CREATE VIEW app.names AS SELECT name FROM app.person
GO
CREATE TRIGGER app.person_audit ON app.person AFTER INSERT, UPDATE AS SET NOCOUNT ON;
GO
CREATE PROCEDURE app.find_person @id int AS
  DECLARE @copy int = @id;
  SELECT * FROM app.person WHERE id = @copy;
GO
CREATE FUNCTION app.twice(@n int) RETURNS int AS BEGIN RETURN @n * 2 END
";

#[tokio::test]
#[ignore]
async fn mssql_runs_scripts_and_loads_the_schema() {
    let driver = fresh_database().await;
    assert_eq!(driver.current_database().as_deref(), Some("og_test"));
    assert!(
        driver
            .list_databases()
            .await
            .unwrap()
            .contains(&"og_test".to_string())
    );

    for statement in split_statements_for(SETUP, EngineKind::MsSql) {
        run(&driver, statement).await;
    }
    run(&driver, "INSERT INTO app.team (name) VALUES (N'core')").await;

    let schemas = driver.load_schema().await.unwrap();
    assert!(schemas.iter().any(|s| s.name == "dbo"));
    let app = schemas.iter().find(|s| s.name == "app").unwrap();
    let person = app.tables.iter().find(|t| t.name == "person").unwrap();
    assert_eq!(person.kind, TableKind::Table);
    let columns: Vec<_> = person
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str(), c.nullable))
        .collect();
    assert_eq!(
        columns,
        [
            ("id", "int", false),
            ("team_id", "int", true),
            ("name", "nvarchar(max)", false),
            ("score", "decimal(10,2)", true),
        ]
    );
    assert!(person.columns[0].is_primary_key);
    assert!(
        person.columns[2]
            .default_value
            .as_deref()
            .unwrap()
            .contains("N'x'")
    );
    assert_eq!(person.foreign_keys.len(), 1);
    assert_eq!(person.foreign_keys[0].target_table, "team");
    assert!(
        person
            .indexes
            .iter()
            .any(|i| i.name == "person_team" && !i.is_unique)
    );
    assert!(person.indexes.iter().any(|i| i.is_primary));
    assert_eq!(person.triggers.len(), 2);
    let team = app.tables.iter().find(|t| t.name == "team").unwrap();
    assert_eq!(team.row_estimate, Some(1));
    assert!(
        app.tables
            .iter()
            .any(|t| t.name == "names" && t.kind == TableKind::View)
    );
    assert_eq!(app.sequences.len(), 1);
    let procedure = app
        .routines
        .iter()
        .find(|r| r.name == "find_person")
        .unwrap();
    assert_eq!(procedure.kind, "PROCEDURE");
    assert_eq!(procedure.arguments, "@id int");
    let function = app.routines.iter().find(|r| r.name == "twice").unwrap();
    assert_eq!(function.return_type.as_deref(), Some("int"));

    let ddl = driver
        .load_object_ddl("app", "find_person", "PROCEDURE")
        .await
        .unwrap();
    assert!(ddl.contains("CREATE PROCEDURE app.find_person"), "{ddl}");
}

#[tokio::test]
#[ignore]
async fn mssql_decodes_types() {
    let driver = fresh_database().await;
    let sql = "SELECT
        CAST(255 AS tinyint), CAST(-2 AS smallint), CAST(3 AS int), CAST(9000000000 AS bigint),
        CAST(1 AS bit), CAST(0.1 AS real), CAST(2.5 AS float),
        CAST(-0.5 AS decimal(5,1)), CAST(12345.6789 AS money),
        N'漢字', CAST('abc' AS varchar(10)),
        CAST('6F9619FF-8B86-D011-B42D-00C04FC964FF' AS uniqueidentifier),
        CAST(0xDEAD AS varbinary(4)),
        CAST('2024-02-29 13:14:15.997' AS datetime),
        CAST('2024-02-29 13:14:15.1234567' AS datetime2(7)),
        CAST('2024-02-29' AS date), CAST('13:14:15.5' AS time(7)),
        CAST('2024-02-29 13:14:15.25 +05:30' AS datetimeoffset(7)),
        CAST('<a>1</a>' AS xml), CAST(NULL AS int), CAST(NULL AS nvarchar(5))";
    let result = run(&driver, sql).await;
    let shown: Vec<String> = result.rows[0].iter().map(CellValue::display_text).collect();
    assert_eq!(
        shown,
        [
            "255",
            "-2",
            "3",
            "9000000000",
            "true",
            "0.1",
            "2.5",
            "-0.5",
            "12345.6789",
            "漢字",
            "abc",
            "6f9619ff-8b86-d011-b42d-00c04fc964ff",
            "\\xdead",
            "2024-02-29 13:14:15.997",
            "2024-02-29 13:14:15.1234567",
            "2024-02-29",
            "13:14:15.5",
            "2024-02-29 13:14:15.25 +05:30",
            "<a>1</a>",
            "NULL",
            "NULL",
        ]
    );
    // Dates read from the server can be written back as literals.
    for (index, sql_type) in [
        (13, "datetime"),
        (14, "datetime2(7)"),
        (17, "datetimeoffset(7)"),
    ] {
        let literal = sql_literal(&result.rows[0][index], EngineKind::MsSql);
        let back = scalar(&driver, &format!("SELECT CAST({literal} AS {sql_type})")).await;
        assert_eq!(back, shown[index]);
    }
}

#[tokio::test]
#[ignore]
async fn mssql_limits_pages_and_counts() {
    let driver = fresh_database().await;
    run(
        &driver,
        "CREATE TABLE n (id int PRIMARY KEY, label nvarchar(20))",
    )
    .await;
    let inserted = run(
        &driver,
        "INSERT INTO n SELECT TOP 2000 ROW_NUMBER() OVER (ORDER BY (SELECT NULL)), N'x'
         FROM sys.all_columns a CROSS JOIN sys.all_columns b",
    )
    .await;
    assert_eq!(inserted.rows_affected, Some(2000));
    let updated = run(&driver, "UPDATE n SET label = N'y' WHERE id <= 7").await;
    assert_eq!(updated.rows_affected, Some(7));

    let limited = driver.execute_query("SELECT * FROM n", 500).await.unwrap();
    assert_eq!(limited.rows.len(), 500);
    assert!(limited.truncated);
    assert_eq!(limited.columns[0].type_name, "int");

    // Paging of editor queries, with and without ORDER BY, and with a CTE.
    for (sql, first) in [
        ("SELECT id FROM n ORDER BY id DESC", Some("1900")),
        ("SELECT id FROM n -- comment", None),
        (
            "WITH c AS (SELECT id FROM n) SELECT id FROM c ORDER BY id;",
            Some("101"),
        ),
    ] {
        let paged = wrap_paginated_select(sql, EngineKind::MsSql, 100, 1).unwrap();
        let page = run(&driver, &paged).await;
        assert_eq!(page.rows.len(), 101, "{paged}");
        if let Some(first) = first {
            assert_eq!(page.rows[0][0].display_text(), first, "{paged}");
        }
    }
    let viewer = build_table_query("dbo", "n", EngineKind::MsSql, Some("id > 10"), None, 5, 5);
    assert_eq!(run(&driver, &viewer).await.rows.len(), 5);
    assert_eq!(
        driver
            .preview_table("dbo", "n", 3)
            .await
            .unwrap()
            .rows
            .len(),
        3
    );

    // An error raised after the row limit was reached is still reported, and the
    // connection survives it.
    let late = "SELECT 1 / (1500 - id) FROM n ORDER BY id";
    assert!(matches!(
        driver.execute_query(late, 10).await,
        Err(DbError::QueryFailed(_))
    ));
    let missing = driver.execute_query("SELECT * FROM nope", 10).await;
    assert!(missing.unwrap_err().to_string().contains("208"));
    assert_eq!(scalar(&driver, "SELECT COUNT(*) FROM n").await, "2000");

    // Non-Latin text survives an edit through a generated literal.
    let value = CellValue::Text(Arc::from("Ω漢'quote"));
    let literal = sql_literal(&value, EngineKind::MsSql);
    run(
        &driver,
        &format!("UPDATE n SET label = {literal} WHERE id = 1"),
    )
    .await;
    assert_eq!(
        scalar(&driver, "SELECT label FROM n WHERE id = 1").await,
        "Ω漢'quote"
    );

    // Session state set by one statement is visible to the next.
    run(&driver, "CREATE TABLE #t (a int)").await;
    run(&driver, "INSERT INTO #t VALUES (1)").await;
    assert_eq!(scalar(&driver, "SELECT COUNT(*) FROM #t").await, "1");

    // Several result sets: the first is shown, and that is said.
    let two = run(&driver, "SELECT 1 AS a; SELECT 2 AS b, 3 AS c").await;
    assert_eq!(two.rows.len(), 1);
    assert_eq!(two.messages.len(), 1);
}

#[tokio::test]
#[ignore]
async fn mssql_transactions_commit_and_roll_back() {
    let driver = fresh_database().await;
    run(&driver, "CREATE TABLE t (id int PRIMARY KEY)").await;
    let count = "SELECT COUNT(*) FROM t";
    let sql =
        |statements: &[&str]| -> Vec<String> { statements.iter().map(|s| s.to_string()).collect() };

    // A failing batch applies nothing.
    let failing = sql(&["INSERT INTO t VALUES (1)", "INSERT INTO t VALUES (1)"]);
    assert!(driver.execute_transaction(&failing).await.is_err());
    assert_eq!(scalar(&driver, count).await, "0");
    let good = sql(&["INSERT INTO t VALUES (1)", "INSERT INTO t VALUES (2)"]);
    assert_eq!(driver.execute_transaction(&good).await.unwrap(), 2);

    // Manual mode.
    driver.begin_transaction().await.unwrap();
    run(&driver, "INSERT INTO t VALUES (3)").await;
    run(&driver, "INSERT INTO t SELECT 4").await;
    driver.rollback_transaction().await.unwrap();
    assert_eq!(scalar(&driver, count).await, "2");

    driver.begin_transaction().await.unwrap();
    run(&driver, "INSERT INTO t VALUES (3)").await;
    // Applying edits inside it undoes only the failed edits.
    let failing = sql(&["INSERT INTO t VALUES (4)", "INSERT INTO t VALUES (1)"]);
    assert!(driver.execute_transaction(&failing).await.is_err());
    assert_eq!(scalar(&driver, count).await, "3");
    assert!(driver.switch_database("master").await.is_err());
    driver.commit_transaction().await.unwrap();
    assert_eq!(scalar(&driver, "SELECT @@TRANCOUNT").await, "0");
    assert_eq!(scalar(&driver, count).await, "3");
}

#[tokio::test]
#[ignore]
async fn mssql_cancels_and_reconnects() {
    let driver = Arc::new(fresh_database().await);
    run(&driver, "CREATE TABLE t (id int)").await;

    // Through the cancel handle.
    let handle = driver.cancel_handle().unwrap();
    let running = {
        let driver = driver.clone();
        tokio::spawn(async move { driver.execute_query("WAITFOR DELAY '00:00:20'", 10).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let started = Instant::now();
    handle.cancel();
    assert!(matches!(running.await.unwrap(), Err(DbError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(5));
    // Still in the same database after reconnecting.
    assert_eq!(scalar(&driver, "SELECT DB_NAME()").await, "og_test");

    // By dropping the future, as the app does. Inside a transaction, the server rolls it back
    // and the driver says so instead of carrying on outside it.
    driver.begin_transaction().await.unwrap();
    run(&driver, "INSERT INTO t VALUES (1)").await;
    let dropped = tokio::time::timeout(
        Duration::from_millis(500),
        driver.execute_query("WAITFOR DELAY '00:00:20'", 10),
    )
    .await;
    assert!(dropped.is_err());
    let lost = driver.execute_query("INSERT INTO t VALUES (2)", 10).await;
    assert!(lost.unwrap_err().to_string().contains("rolled back"));
    assert!(driver.commit_transaction().await.is_err());
    assert_eq!(scalar(&driver, "SELECT COUNT(*) FROM t").await, "0");
}

#[tokio::test]
#[ignore]
async fn mssql_explain_read_only_and_tls_modes() {
    let driver = fresh_database().await;
    run(&driver, "CREATE TABLE t (id int PRIMARY KEY)").await;

    let explain = build_explain_sql("INSERT INTO t VALUES (1)", EngineKind::MsSql);
    let plan = run(&driver, &explain).await;
    assert!(!plan.rows.is_empty());
    let text: String = plan.rows.iter().map(|r| r[0].display_text()).collect();
    assert!(text.contains("Insert"), "{text}");
    let parsed = parse_explain_result("INSERT INTO t VALUES (1)", EngineKind::MsSql, &plan);
    assert!(parsed.node_count() > 0);
    // Explaining did not execute, and the connection left SHOWPLAN mode.
    assert_eq!(scalar(&driver, "SELECT COUNT(*) FROM t").await, "0");
    let broken = build_explain_sql("SELECT * FROM nope", EngineKind::MsSql);
    assert!(driver.execute_query(&broken, 10).await.is_err());
    assert_eq!(scalar(&driver, "SELECT COUNT(*) FROM t").await, "0");

    let mut read_only = config();
    read_only.read_only = true;
    let reader = MsSqlDriver::connect(&read_only).await.unwrap();
    assert_eq!(scalar(&reader, "SELECT 1").await, "1");
    assert!(matches!(
        reader.execute_query("DROP DATABASE og_test", 10).await,
        Err(DbError::ReadOnlyViolation(_))
    ));

    for mode in [SslMode::Disable, SslMode::Prefer, SslMode::Require] {
        let mut cfg = config();
        if let opengrip_core::ConnectionTarget::MsSql { ssl_mode, .. } = &mut cfg.target {
            *ssl_mode = mode;
        }
        MsSqlDriver::connect(&cfg).await.unwrap();
    }
    // The container's certificate is self-signed, so verification must refuse it.
    let mut verify = config();
    if let opengrip_core::ConnectionTarget::MsSql { ssl_mode, .. } = &mut verify.target {
        *ssl_mode = SslMode::VerifyFull;
    }
    assert!(MsSqlDriver::connect(&verify).await.is_err());

    let mut wrong = config();
    wrong.set_db_password("wrong");
    let err = MsSqlDriver::connect(&wrong).await.err().unwrap();
    assert!(err.to_string().contains("18456"), "{err}");
}

/// Every kind of statement the app writes itself must be accepted by the server.
#[tokio::test]
#[ignore]
async fn mssql_accepts_generated_sql() {
    let engine = EngineKind::MsSql;
    let driver = fresh_database().await;
    run(
        &driver,
        "CREATE TABLE dbo.parent (id int NOT NULL PRIMARY KEY)",
    )
    .await;
    run(
        &driver,
        "CREATE TABLE dbo.item (id int NOT NULL PRIMARY KEY, name nvarchar(30) NULL, n int NULL)",
    )
    .await;
    run(
        &driver,
        "INSERT INTO dbo.item VALUES (1, N'a', 1); INSERT INTO dbo.item VALUES (2, N'b', 2)",
    )
    .await;

    // Grid edits.
    let mut changes = ChangeSet::new("dbo", "item");
    let key = |id| vec![("id".to_string(), CellValue::Int(id))];
    changes.set_cell_edit(CellEdit {
        row_ix: 0,
        col_ix: 1,
        column: "name".into(),
        old_value: CellValue::Text(Arc::from("a")),
        new_value: CellValue::Text(Arc::from("Ω")),
        pk_values: key(1),
    });
    changes.toggle_delete_row(1, key(2));
    changes.add_insert_row(vec![
        ("id".into(), CellValue::Int(3)),
        ("name".into(), CellValue::Null),
    ]);
    assert_eq!(
        driver
            .execute_transaction(&changes.generate_sql(engine))
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        scalar(&driver, "SELECT name FROM dbo.item WHERE id = 1").await,
        "Ω"
    );

    // Table designer.
    let table = |schemas: Vec<opengrip_core::SchemaInfo>| {
        schemas
            .iter()
            .flat_map(|s| s.tables.iter())
            .find(|t| t.name == "item")
            .cloned()
            .unwrap()
    };
    let item = table(driver.load_schema().await.unwrap());
    run(
        &driver,
        &generate_add_column_sql(&item, "extra", "int", true, Some("0"), engine),
    )
    .await;
    let ops = [
        AlterTableOp::AddColumn {
            name: "note".into(),
            data_type: "nvarchar(10)".into(),
            nullable: true,
            default_value: None,
        },
        AlterTableOp::RenameColumn {
            from: "note".into(),
            to: "memo".into(),
        },
        AlterTableOp::AlterColumnType {
            name: "memo".into(),
            new_type: "nvarchar(40)".into(),
            nullable: true,
        },
        AlterTableOp::SetColumnNullable {
            name: "memo".into(),
            nullable: true,
            data_type: "nvarchar(40)".into(),
        },
        AlterTableOp::AddForeignKey {
            constraint_name: "fk_item_parent".into(),
            column: "extra".into(),
            target_table: "parent".into(),
            target_column: "id".into(),
        },
        AlterTableOp::AddUniqueConstraint {
            constraint_name: "uq_item_id".into(),
            columns: vec!["id".into()],
        },
        AlterTableOp::AddCheckConstraint {
            constraint_name: "ck_item_n".into(),
            expression: "n > 0".into(),
        },
        AlterTableOp::AddIndex {
            index_name: "ix_item_n".into(),
            columns: vec!["n".into()],
            unique: false,
        },
        AlterTableOp::DropIndex {
            index_name: "ix_item_n".into(),
        },
        AlterTableOp::DropColumn {
            name: "memo".into(),
        },
    ];
    // The new column holds its default (0), which has no parent row.
    run(&driver, "UPDATE dbo.item SET extra = NULL").await;
    for statement in generate_alter_table_sql("dbo", "item", &ops, engine) {
        run(&driver, &statement).await;
    }

    // Select scripts, DDL and a dump of the table, restored statement by statement.
    run(
        &driver,
        &limited_select("\n    [id],\n    [name]\n", "[dbo].[item]", 5, engine),
    )
    .await;
    let item = table(driver.load_schema().await.unwrap());
    let ddl = generate_table_ddl(&item, engine);
    let data = driver.preview_table("dbo", "item", 100).await.unwrap();
    let dump = build_sql_dump(&[(item, ddl, data)], engine);
    run(&driver, "DROP TABLE dbo.item").await;
    for statement in split_statements_for(&dump, engine) {
        run(&driver, statement).await;
    }
    assert_eq!(scalar(&driver, "SELECT COUNT(*) FROM dbo.item").await, "2");

    // File import.
    let import = ParsedImportData {
        source_format: "CSV".into(),
        headers: vec!["id".into(), "price".into(), "label".into()],
        rows: vec![vec!["1".into(), "2.5".into(), "漢字".into()]],
    };
    run(
        &driver,
        &infer_create_table_sql("dbo", "imported", &import, engine),
    )
    .await;
    driver
        .execute_transaction(&build_import_inserts("dbo", "imported", &import, engine))
        .await
        .unwrap();
    assert_eq!(
        scalar(&driver, "SELECT label FROM dbo.imported").await,
        "漢字"
    );
}

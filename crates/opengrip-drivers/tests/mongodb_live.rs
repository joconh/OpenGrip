//! MongoDB integration tests. They need live servers, so they are ignored by default.
//! `OPENGRIP_TEST_MONGO` is a server requiring sign-in; `OPENGRIP_TEST_MONGO_RS` a replica set.
//! `cargo test -p opengrip-drivers --test mongodb_live -- --ignored --test-threads=1`
//! They drop the database `og_test`.

use opengrip_core::{CellValue, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError};
use opengrip_drivers::MongoDbDriver;

fn config(variable: &str) -> ConnectionConfig {
    let url = std::env::var(variable).unwrap_or_else(|_| panic!("{variable} not set"));
    ConnectionConfig::from_mongodb_uri("test", &url).unwrap()
}

async fn connect(variable: &str) -> MongoDbDriver {
    let driver = MongoDbDriver::connect(&config(variable)).await.unwrap();
    driver.switch_database("og_test").await.unwrap();
    driver
        .execute_query(r#"{"dropDatabase": 1}"#, 1)
        .await
        .unwrap();
    driver
}

async fn count(driver: &MongoDbDriver, collection: &str) -> usize {
    let command = format!("db.{collection}.find()");
    driver
        .execute_query(&command, 10_000)
        .await
        .unwrap()
        .rows
        .len()
}

#[tokio::test]
#[ignore]
async fn mongodb_signs_in_queries_and_loads_the_schema() {
    let driver = connect("OPENGRIP_TEST_MONGO").await;
    driver
        .execute_query(
            r#"db.users.insertOne({"_id": {"$oid": "507f1f77bcf86cd799439011"},
                "uid": {"$uuid": "6f9619ff-8b86-d011-b42d-00c04fc964ff"},
                "joined": {"$date": "2024-02-29T13:14:15Z"},
                "price": {"$numberDecimal": "-0.50"},
                "tags": ["a"], "name": "漢字"})"#,
            1,
        )
        .await
        .unwrap();

    let found = driver
        .execute_query(
            r#"db.users.find({"_id": {"$oid": "507f1f77bcf86cd799439011"}})"#,
            10,
        )
        .await
        .unwrap();
    let names: Vec<_> = found.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["_id", "joined", "name", "price", "tags", "uid"]);
    let shown: Vec<_> = found.rows[0].iter().map(CellValue::display_text).collect();
    assert_eq!(
        shown,
        [
            "507f1f77bcf86cd799439011",
            "2024-02-29T13:14:15Z",
            "漢字",
            "-0.50",
            "[\"a\"]",
            "6f9619ff-8b86-d011-b42d-00c04fc964ff",
        ]
    );

    // A write that fails is an error, not a success.
    let duplicate = driver
        .execute_query(
            r#"db.users.insertOne({"_id": {"$oid": "507f1f77bcf86cd799439011"}})"#,
            1,
        )
        .await;
    assert!(duplicate.unwrap_err().to_string().contains("E11000"));

    // More documents than one server batch (101).
    let many: Vec<String> = (0..1500).map(|n| format!(r#"{{"n": {n}}}"#)).collect();
    let insert = format!("db.big.insertMany([{}])", many.join(","));
    let inserted = driver.execute_query(&insert, 1).await.unwrap();
    assert_eq!(inserted.rows_affected, Some(1500));
    let page = driver.execute_query("db.big.find()", 500).await.unwrap();
    assert_eq!((page.rows.len(), page.truncated), (500, true));
    assert_eq!(count(&driver, "big").await, 1500);
    let aggregated = driver
        .execute_query(r#"db.big.aggregate([{"$match": {}}])"#, 300)
        .await
        .unwrap();
    assert_eq!((aggregated.rows.len(), aggregated.truncated), (300, true));
    let viewer = driver
        .execute_query(
            "SELECT * FROM \"og_test\".\"big\" LIMIT 10 OFFSET 1495;",
            10,
        )
        .await
        .unwrap();
    assert_eq!(viewer.rows.len(), 5);
    assert_eq!(
        driver
            .preview_table("og_test", "big", 3)
            .await
            .unwrap()
            .rows
            .len(),
        3
    );

    let schemas = driver.load_schema().await.unwrap();
    let users = schemas[0]
        .tables
        .iter()
        .find(|t| t.name == "users")
        .unwrap();
    assert_eq!(users.row_estimate, Some(1));
    assert_eq!(users.columns[0].data_type, "ObjectId");
    assert!(
        users
            .indexes
            .iter()
            .any(|i| i.name == "_id_" && i.is_unique)
    );
    assert!(
        driver
            .list_databases()
            .await
            .unwrap()
            .contains(&"og_test".into())
    );
    for command in ["show dbs", "show collections", "db.users.getIndexes()"] {
        assert!(
            !driver
                .execute_query(command, 100)
                .await
                .unwrap()
                .rows
                .is_empty()
        );
    }

    // A standalone server has no transactions: several writes are refused, none applied.
    let writes = vec![
        r#"db.tx.insertOne({"_id": 1})"#.to_string(),
        r#"db.tx.insertOne({"_id": 2})"#.to_string(),
    ];
    assert!(driver.execute_transaction(&writes).await.is_err());
    assert_eq!(count(&driver, "tx").await, 0);

    let mut read_only = config("OPENGRIP_TEST_MONGO");
    read_only.read_only = true;
    let reader = MongoDbDriver::connect(&read_only).await.unwrap();
    reader.switch_database("og_test").await.unwrap();
    assert_eq!(count(&reader, "users").await, 1);
    let drop = reader.execute_query("db.users.drop()", 1).await;
    assert!(matches!(drop, Err(DbError::ReadOnlyViolation(_))));
    assert_eq!(count(&reader, "users").await, 1);
}

#[tokio::test]
#[ignore]
async fn mongodb_rejects_bad_or_missing_credentials() {
    let mut wrong = config("OPENGRIP_TEST_MONGO");
    wrong.set_db_password("wrong");
    assert!(MongoDbDriver::connect(&wrong).await.is_err());

    let mut anonymous = config("OPENGRIP_TEST_MONGO");
    if let ConnectionTarget::MongoDb { user, password, .. } = &mut anonymous.target {
        user.clear();
        password.clear();
    }
    let error = MongoDbDriver::connect(&anonymous).await.err().unwrap();
    assert!(error.to_string().contains("authentication"), "{error}");
}

#[tokio::test]
#[ignore]
async fn mongodb_replica_set_transaction_applies_all_or_nothing() {
    let driver = connect("OPENGRIP_TEST_MONGO_RS").await;
    driver
        .execute_query(r#"db.tx.insertOne({"_id": 0})"#, 1)
        .await
        .unwrap();
    let failing = vec![
        r#"db.tx.insertOne({"_id": 1})"#.to_string(),
        r#"db.tx.insertOne({"_id": 0})"#.to_string(),
    ];
    assert!(driver.execute_transaction(&failing).await.is_err());
    assert_eq!(count(&driver, "tx").await, 1);

    let good = vec![
        r#"db.tx.insertOne({"_id": 1})"#.to_string(),
        r#"db.tx.insertOne({"_id": 2})"#.to_string(),
    ];
    assert_eq!(driver.execute_transaction(&good).await.unwrap(), 2);
    assert_eq!(count(&driver, "tx").await, 3);
}

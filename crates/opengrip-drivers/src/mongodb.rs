//! MongoDB driver, built on the official `mongodb` library (SCRAM authentication, TLS,
//! replica sets and `mongodb+srv://` come from it).

mod command;
mod decode;

pub use command::parse_mongo_command;

use crate::ssh::SshTunnel;
use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use mongodb::bson::{Bson, Document, doc};
use mongodb::options::ClientOptions;
use mongodb::{Client, Database};
use opengrip_core::{
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, IndexInfo, QueryResult, SchemaInfo, TableInfo, TableKind,
};
use std::collections::BTreeMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

const SERVER_SELECTION_TIMEOUT: Duration = Duration::from_secs(10);
/// Documents sampled per collection to infer its fields.
const SAMPLE_SIZE: usize = 20;

pub struct MongoDbDriver {
    label: String,
    read_only: bool,
    client: Client,
    database: RwLock<String>,
    cancel: tokio::sync::watch::Sender<u64>,
    live_subscribers: LiveMessageSubscribers,
    _ssh_tunnel: Option<SshTunnel>,
}

fn query_error(err: mongodb::error::Error) -> DbError {
    DbError::QueryFailed(err.to_string())
}

fn connect_error(err: mongodb::error::Error) -> DbError {
    let msg = err.to_string();
    let is_auth = matches!(*err.kind, mongodb::error::ErrorKind::Authentication { .. })
        || matches!(
            *err.kind,
            mongodb::error::ErrorKind::Command(ref cmd) if cmd.code == 18 || cmd.code == 13
        );
    if is_auth {
        DbError::AuthenticationFailed(msg)
    } else {
        DbError::ConnectionFailed(msg)
    }
}

/// Percent-encodes a user name or password for use in a connection string.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// A write can fail while the command itself reports `ok: 1`.
fn check_write_errors(reply: &Document) -> Result<(), DbError> {
    let message = |error: &Document| {
        error
            .get_str("errmsg")
            .unwrap_or("write failed")
            .to_string()
    };
    let first = reply
        .get_array("writeErrors")
        .ok()
        .and_then(|errors| errors.first())
        .and_then(Bson::as_document)
        .or_else(|| reply.get_document("writeConcernError").ok());
    match first {
        Some(error) => Err(DbError::QueryFailed(message(error))),
        None => Ok(()),
    }
}

fn affected(reply: &Document) -> Option<u64> {
    match reply.get("n") {
        Some(Bson::Int32(n)) => u64::try_from(*n).ok(),
        Some(Bson::Int64(n)) => u64::try_from(*n).ok(),
        _ => None,
    }
}

impl MongoDbDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let ConnectionTarget::MongoDb {
            host,
            port,
            database,
            user,
            password,
            srv,
            options,
        } = &config.target
        else {
            return Err(DbError::InvalidConfig("Expected MongoDB target".into()));
        };

        let mut options = options.clone();
        let (address, tunnel) = match &config.ssh_tunnel {
            Some(_) if *srv => {
                return Err(DbError::InvalidConfig(
                    "An SSH tunnel cannot be used with mongodb+srv://".into(),
                ));
            }
            Some(ssh) => {
                let tunnel = SshTunnel::start(ssh, host, *port).await?;
                // Only the tunnelled member is reachable, so do not discover the others.
                if !options.contains("directConnection") {
                    options.push_str("&directConnection=true");
                }
                (format!("127.0.0.1:{}", tunnel.local_port()), Some(tunnel))
            }
            None if *srv => (host.clone(), None),
            None => (format!("{host}:{port}"), None),
        };
        let scheme = if *srv { "mongodb+srv" } else { "mongodb" };
        let auth = match (user.is_empty(), password.is_empty()) {
            (true, _) => String::new(),
            (false, true) => format!("{}@", encode(user)),
            (false, false) => format!("{}:{}@", encode(user), encode(password)),
        };
        // As in `mongosh`, the database in the path is also where the user is looked up,
        // unless `authSource` says otherwise.
        let database = if database.is_empty() {
            "admin"
        } else {
            database
        };
        let uri = format!(
            "{scheme}://{auth}{address}/{database}?{}",
            options.trim_start_matches('&')
        );

        let mut client_options = tokio::time::timeout(
            crate::CONNECT_TIMEOUT,
            ClientOptions::parse(uri.trim_end_matches('?')),
        )
        .await
        .map_err(|_| DbError::ConnectionFailed("MongoDB URI discovery timed out".into()))?
        .map_err(connect_error)?;
        client_options.app_name = Some("OpenGrip".into());
        client_options
            .server_selection_timeout
            .get_or_insert(SERVER_SELECTION_TIMEOUT);
        client_options
            .connect_timeout
            .get_or_insert(crate::CONNECT_TIMEOUT);
        let client = Client::with_options(client_options).map_err(connect_error)?;

        // `ping` succeeds without signing in; listing collections does not.
        tokio::time::timeout(
            crate::CONNECT_TIMEOUT,
            client.database(database).run_command(doc! {
                "listCollections": 1,
                "nameOnly": true,
                "authorizedCollections": true,
                "cursor": { "batchSize": 1 },
            }),
        )
        .await
        .map_err(|_| DbError::ConnectionFailed("MongoDB handshake timed out".into()))?
        .map_err(connect_error)?;

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            client,
            database: RwLock::new(database.to_string()),
            cancel: tokio::sync::watch::Sender::new(0),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: tunnel,
        })
    }

    fn active_db(&self) -> String {
        self.database
            .read()
            .map(|name| name.clone())
            .unwrap_or_else(|_| "admin".to_string())
    }

    /// Reads up to `limit` documents of a command that answers with a cursor.
    async fn documents(
        &self,
        database: &Database,
        command: Document,
        limit: usize,
    ) -> Result<Vec<Document>, DbError> {
        let mut cursor = database
            .run_cursor_command(command)
            .await
            .map_err(query_error)?;
        let mut documents = Vec::new();
        while documents.len() < limit && cursor.advance().await.map_err(query_error)? {
            documents.push(cursor.deserialize_current().map_err(query_error)?);
        }
        Ok(documents)
    }

    async fn collection_info(&self, database: &Database, spec: &Document) -> Option<TableInfo> {
        let name = spec.get_str("name").ok()?;
        if name.starts_with("system.") {
            return None;
        }
        let kind = match spec.get_str("type") {
            Ok("view") => TableKind::View,
            _ => TableKind::Table,
        };
        let collection = database.collection::<Document>(name);
        let row_estimate = collection
            .estimated_document_count()
            .await
            .ok()
            .and_then(|n| i64::try_from(n).ok());

        // Details the user may not be allowed to read are simply left out.
        let sample = self
            .documents(
                database,
                doc! { "find": name, "limit": SAMPLE_SIZE as i64 },
                SAMPLE_SIZE,
            )
            .await
            .unwrap_or_default();
        let mut fields: BTreeMap<&str, &'static str> = BTreeMap::new();
        for document in &sample {
            for (key, value) in document {
                fields
                    .entry(key.as_str())
                    .or_insert_with(|| decode::type_name(value));
            }
        }
        let id = fields.remove("_id").map(|ty| ("_id", ty));
        let columns = id
            .into_iter()
            .chain(fields)
            .map(|(field, data_type)| ColumnInfo {
                name: field.to_string(),
                data_type: data_type.to_string(),
                nullable: field != "_id",
                is_primary_key: field == "_id",
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            })
            .collect();

        let indexes = self
            .documents(database, doc! { "listIndexes": name }, usize::MAX)
            .await
            .unwrap_or_default()
            .iter()
            .map(|index| {
                let index_name = index.get_str("name").unwrap_or("index").to_string();
                IndexInfo {
                    is_unique: index.get_bool("unique").unwrap_or(index_name == "_id_"),
                    columns: index
                        .get_document("key")
                        .map(|key| key.keys().map(|k| k.to_string()).collect())
                        .unwrap_or_default(),
                    name: index_name,
                    is_primary: false,
                }
            })
            .collect();

        Some(TableInfo {
            schema: database.name().to_string(),
            name: name.to_string(),
            kind,
            columns,
            foreign_keys: vec![],
            indexes,
            triggers: vec![],
            row_estimate,
            comment: Some("collection".to_string()),
            check_constraints: Vec::new(),
        })
    }
}

#[async_trait]
impl DatabaseDriver for MongoDbDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::MongoDb
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn subscribe_server_messages(&self) -> Option<std::sync::mpsc::Receiver<String>> {
        Some(subscribe_live(&self.live_subscribers))
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let cancel = self.cancel.clone();
        Some(CancelHandle::new(move || cancel.send_modify(|n| *n += 1)))
    }

    async fn list_databases(&self) -> Result<Vec<String>, DbError> {
        let mut names = self
            .client
            .list_database_names()
            .authorized_databases(true)
            .await
            .map_err(query_error)?;
        names.sort();
        Ok(names)
    }

    fn current_database(&self) -> Option<String> {
        Some(self.active_db())
    }

    async fn switch_database(&self, database: &str) -> Result<(), DbError> {
        let target = database.trim();
        if let (false, Ok(mut guard)) = (target.is_empty(), self.database.write()) {
            *guard = target.to_string();
        }
        Ok(())
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        self.client
            .database(&self.active_db())
            .run_command(doc! { "ping": 1 })
            .await
            .map(|_| ())
            .map_err(connect_error)
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let database = self.client.database(&self.active_db());
        let specs = self
            .documents(
                &database,
                doc! { "listCollections": 1, "authorizedCollections": true, "nameOnly": true },
                usize::MAX,
            )
            .await?;
        let mut tables = Vec::new();
        for spec in &specs {
            tables.extend(self.collection_info(&database, spec).await);
        }
        tables.sort_by(|a, b| a.name.cmp(&b.name));

        Ok(vec![SchemaInfo {
            name: database.name().to_string(),
            tables: tables.into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }])
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let started = Instant::now();
        // One extra document shows whether the result was cut short.
        let wanted = max_rows.saturating_add(1);
        let parsed = command::prepare(sql, wanted, &self.active_db())?;
        if self.read_only && !parsed.is_read() {
            return Err(DbError::ReadOnlyViolation(sql.trim().to_string()));
        }
        let database = self.client.database(&parsed.database);
        let name = parsed.name.clone();
        let elapsed = || started.elapsed().as_millis() as u64;
        let log = |text: String| emit_live_message(&self.live_subscribers, text);

        let mut cancelled = self.cancel.subscribe();
        if parsed.returns_cursor() {
            let mut documents = tokio::select! {
                biased;
                _ = cancelled.changed() => return Err(DbError::Cancelled),
                r = self.documents(&database, parsed.document, wanted) => r?,
            };
            let truncated = documents.len() > max_rows;
            documents.truncate(max_rows);
            let message = log(format!(
                "[MONGODB] {name} -> {} document(s) · {} ms",
                documents.len(),
                elapsed()
            ));
            let mut result = decode::documents_to_result(&documents, elapsed(), vec![message]);
            result.truncated = truncated;
            return Ok(result);
        }

        let reply = tokio::select! {
            biased;
            _ = cancelled.changed() => return Err(DbError::Cancelled),
            r = database.run_command(parsed.document) => r.map_err(query_error)?,
        };
        check_write_errors(&reply)?;

        // `listDatabases` and `distinct` answer with an array rather than a cursor.
        if let Ok(databases) = reply.get_array("databases") {
            let documents: Vec<Document> = databases
                .iter()
                .filter_map(|d| d.as_document().cloned())
                .take(max_rows)
                .collect();
            let message = log(format!("[MONGODB] {name} · {} ms", elapsed()));
            return Ok(decode::documents_to_result(
                &documents,
                elapsed(),
                vec![message],
            ));
        }

        let rows_affected = affected(&reply);
        let message = log(match rows_affected {
            Some(n) => format!("[MONGODB] {name} · n={n} · {} ms", elapsed()),
            None => format!("[MONGODB] {name} · {} ms", elapsed()),
        });
        Ok(QueryResult {
            columns: vec![ColumnMeta {
                name: "response".into(),
                type_name: "JSON".into(),
                nullable: Some(false),
            }],
            rows: vec![vec![CellValue::Json(decode::json(&Bson::Document(reply)))]],
            rows_affected,
            elapsed_ms: elapsed(),
            truncated: false,
            messages: vec![message],
        })
    }

    async fn preview_table(
        &self,
        _schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let command = serde_json::json!({ "find": table, "limit": limit }).to_string();
        self.execute_query(&command, limit).await
    }

    /// Several statements run in a server transaction, which needs a replica set or sharded
    /// cluster; a standalone server refuses them rather than applying only some.
    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(
                "MongoDB connection is read-only".into(),
            ));
        }
        let active = self.active_db();
        let commands = statements
            .iter()
            .map(|sql| command::prepare(sql, 100, &active))
            .collect::<Result<Vec<_>, _>>()?;

        if let [only] = commands.as_slice() {
            let reply = self
                .client
                .database(&only.database)
                .run_command(only.document.clone())
                .await
                .map_err(query_error)?;
            check_write_errors(&reply)?;
            return Ok(affected(&reply).unwrap_or(0));
        }

        let mut session = self.client.start_session().await.map_err(query_error)?;
        session.start_transaction().await.map_err(query_error)?;
        let mut total = 0;
        for command in commands {
            let outcome = self
                .client
                .database(&command.database)
                .run_command(command.document)
                .session(&mut session)
                .await
                .map_err(query_error)
                .and_then(|reply| check_write_errors(&reply).map(|()| reply));
            match outcome {
                Ok(reply) => total += affected(&reply).unwrap_or(0),
                Err(err) => {
                    let _ = session.abort_transaction().await;
                    return Err(err);
                }
            }
        }
        session.commit_transaction().await.map_err(query_error)?;
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{EnterpriseAuthConfig, EnvironmentTag, SshTunnelConfig};
    use uuid::Uuid;

    #[test]
    fn encode_check_write_errors_and_affected_helpers() {
        assert_eq!(encode("user_1-a.b~"), "user_1-a.b~");
        assert_eq!(encode("p@ss:w/ord%# "), "p%40ss%3Aw%2Ford%25%23%20");

        // check_write_errors: clean reply
        assert!(check_write_errors(&doc! { "ok": 1, "n": 2 }).is_ok());

        // writeErrors with errmsg
        let err1 = check_write_errors(&doc! {
            "ok": 1,
            "writeErrors": [{ "code": 11000, "errmsg": "duplicate key" }]
        })
        .unwrap_err();
        assert!(err1.to_string().contains("duplicate key"));

        // writeConcernError with fallback message
        let err2 = check_write_errors(&doc! {
            "ok": 1,
            "writeConcernError": { "code": 64 }
        })
        .unwrap_err();
        assert!(err2.to_string().contains("write failed"));

        // affected
        assert_eq!(affected(&doc! { "n": 5_i32 }), Some(5));
        assert_eq!(affected(&doc! { "n": 12_i64 }), Some(12));
        assert_eq!(affected(&doc! { "n": -1_i32 }), None);
        assert_eq!(affected(&doc! { "n": "3" }), None);
        assert_eq!(affected(&doc! {}), None);
    }

    #[tokio::test]
    async fn connect_rejects_wrong_target_and_srv_with_ssh_tunnel() {
        let wrong = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            MongoDbDriver::connect(&wrong).await,
            Err(DbError::InvalidConfig(_))
        ));

        let srv_with_ssh = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "Atlas SSH".into(),
            folder: None,
            target: ConnectionTarget::MongoDb {
                host: "cluster0.example.mongodb.net".into(),
                port: 27017,
                database: "app".into(),
                user: "u".into(),
                password: "p".into(),
                srv: true,
                options: String::new(),
            },
            ssh_tunnel: Some(SshTunnelConfig::password("bastion", 22, "ops", "pw")),
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Production,
        };
        let err = MongoDbDriver::connect(&srv_with_ssh).await.err().unwrap();
        assert!(matches!(err, DbError::InvalidConfig(_)));
        assert!(err.to_string().contains("mongodb+srv://"));
    }
}

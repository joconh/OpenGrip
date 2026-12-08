//! Turns what is typed in the editor into a MongoDB command.
//!
//! Anything that cannot be understood completely is an error: silently dropping a filter would
//! return, or delete, far more than was asked for.

use mongodb::bson::{Bson, Document};
use opengrip_core::DbError;
use serde_json::{Map, Value};

pub(super) struct Command {
    pub name: String,
    pub database: String,
    pub document: Document,
}

impl Command {
    pub fn returns_cursor(&self) -> bool {
        matches!(
            self.name.as_str(),
            "find" | "aggregate" | "listCollections" | "listIndexes"
        )
    }

    /// Whether the command only reads. Anything not listed counts as a write.
    pub fn is_read(&self) -> bool {
        /// `$out` and `$merge` write their results to a collection.
        fn writes_out(value: &Bson) -> bool {
            match value {
                Bson::Document(document) => document
                    .iter()
                    .any(|(key, v)| key == "$out" || key == "$merge" || writes_out(v)),
                Bson::Array(items) => items.iter().any(writes_out),
                _ => false,
            }
        }
        match self.name.as_str() {
            "aggregate" => !self.document.get("pipeline").is_some_and(writes_out),
            name => matches!(
                name,
                "find"
                    | "count"
                    | "distinct"
                    | "explain"
                    | "listCollections"
                    | "listIndexes"
                    | "listDatabases"
                    | "ping"
                    | "hello"
                    | "buildInfo"
                    | "collStats"
                    | "dbStats"
                    | "serverStatus"
                    | "connectionStatus"
            ),
        }
    }
}

fn failed(message: impl Into<String>) -> DbError {
    DbError::QueryFailed(message.into())
}

/// Parses editor text into a command for `active_db` (or the one named by `$db`).
pub(super) fn prepare(input: &str, max_rows: usize, active_db: &str) -> Result<Command, DbError> {
    let mut map = parse_mongo_command(input, max_rows)?;
    let database = match map.shift_remove("$db") {
        Some(Value::String(name)) => name,
        _ => active_db.to_string(),
    };
    // The server takes the first key as the command's name.
    let name = map
        .keys()
        .next()
        .cloned()
        .ok_or_else(|| failed("Empty MongoDB command"))?;
    if name == "aggregate" {
        map.entry("cursor")
            .or_insert_with(|| Value::Object(Map::new()));
    }
    // Extended JSON such as `{"$oid": "..."}` and `{"$date": "..."}` becomes the real type.
    let document = match Bson::try_from(Value::Object(map)) {
        Ok(Bson::Document(document)) => document,
        Ok(_) => return Err(failed("A MongoDB command must be a document")),
        Err(err) => return Err(failed(format!("Invalid MongoDB command: {err}"))),
    };
    Ok(Command {
        name,
        database,
        document,
    })
}

fn json(args: &str, what: &str) -> Result<Value, DbError> {
    serde_json::from_str(args).map_err(|e| {
        failed(format!(
            "Invalid {what}: {e}. Use JSON, with quoted keys: {{\"name\": \"x\"}}"
        ))
    })
}

fn command<const N: usize>(entries: [(&str, Value); N]) -> Map<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

/// Accepts JSON command documents, `mongosh` expressions (`db.<collection>.find(...)`,
/// `show dbs`, `show collections`) and the explorer's `SELECT * FROM <collection>`.
pub fn parse_mongo_command(input: &str, max_rows: usize) -> Result<Map<String, Value>, DbError> {
    let trimmed = input.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        return Ok(command([("ping", 1.into())]));
    }
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed)
            .map_err(|e| failed(format!("Invalid MongoDB JSON command: {e}")));
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower == "show dbs" || lower == "show databases" {
        return Ok(command([
            ("listDatabases", 1.into()),
            ("$db", "admin".into()),
        ]));
    }
    if lower == "show collections" || lower == "show tables" {
        return Ok(command([("listCollections", 1.into())]));
    }
    if let Some(after_db) = trimmed.strip_prefix("db.") {
        return parse_shell(after_db, max_rows);
    }
    if lower.starts_with("select ") {
        return parse_select(trimmed, max_rows);
    }
    Err(failed(format!(
        "Unsupported MongoDB command. Use db.<collection>.find({{}}) or JSON command syntax: {trimmed}"
    )))
}

fn parse_shell(expression: &str, max_rows: usize) -> Result<Map<String, Value>, DbError> {
    let unsupported = || failed(format!("Unsupported MongoDB expression: db.{expression}"));
    // The method is the last dotted word before `(`, since collection names may contain dots.
    let (path, rest) = expression.split_once('(').ok_or_else(unsupported)?;
    let (collection, method) = path.rsplit_once('.').ok_or_else(unsupported)?;
    let collection = collection.trim().trim_matches(['"', '\'', '`']);
    let args = rest.strip_suffix(')').ok_or_else(unsupported)?.trim();
    let name = |key: &str| (key.to_string(), Value::String(collection.to_string()));
    let optional = |what| -> Result<Option<Value>, DbError> {
        (!args.is_empty()).then(|| json(args, what)).transpose()
    };

    let mut map = Map::new();
    match method.trim() {
        method @ ("find" | "findOne") => {
            let (key, value) = name("find");
            map.insert(key, value);
            if let Some(filter) = optional("filter")? {
                map.insert("filter".into(), filter);
            }
            let limit = if method == "findOne" { 1 } else { max_rows };
            map.insert("limit".into(), limit.into());
        }
        "countDocuments" | "count" => {
            let (key, value) = name("count");
            map.insert(key, value);
            if let Some(query) = optional("filter")? {
                map.insert("query".into(), query);
            }
        }
        "aggregate" => {
            let (key, value) = name("aggregate");
            map.insert(key, value);
            let pipeline = optional("pipeline")?.unwrap_or_else(|| Value::Array(Vec::new()));
            map.insert("pipeline".into(), pipeline);
        }
        method @ ("insertOne" | "insertMany") => {
            let (key, value) = name("insert");
            map.insert(key, value);
            let documents = json(args, "document")?;
            let documents = if method == "insertOne" {
                Value::Array(vec![documents])
            } else {
                documents
            };
            map.insert("documents".into(), documents);
        }
        method @ ("deleteOne" | "deleteMany") => {
            if args.is_empty() {
                return Err(failed(format!(
                    "{method} needs a filter; write {method}({{}}) to match every document"
                )));
            }
            let (key, value) = name("delete");
            map.insert(key, value);
            let limit = u8::from(method == "deleteOne");
            let delete = command([("q", json(args, "filter")?), ("limit", limit.into())]);
            map.insert("deletes".into(), Value::Array(vec![delete.into()]));
        }
        "distinct" => {
            let (key, value) = name("distinct");
            map.insert(key, value);
            map.insert("key".into(), args.trim_matches(['"', '\'']).into());
        }
        "getIndexes" if args.is_empty() => {
            let (key, value) = name("listIndexes");
            map.insert(key, value);
        }
        "drop" if args.is_empty() => {
            let (key, value) = name("drop");
            map.insert(key, value);
        }
        _ => return Err(unsupported()),
    }
    Ok(map)
}

/// `SELECT * FROM <collection> [LIMIT n [OFFSET m]]`, which the explorer and table viewer
/// write. Other clauses are refused rather than ignored.
fn parse_select(sql: &str, max_rows: usize) -> Result<Map<String, Value>, DbError> {
    let unsupported = || {
        failed(format!(
            "MongoDB understands only SELECT * FROM <collection> [LIMIT n OFFSET m]; use db.<collection>.find({{...}}) to filter or sort: {sql}"
        ))
    };
    let words: Vec<&str> = sql.split_whitespace().collect();
    let [select, star, from, target, rest @ ..] = words.as_slice() else {
        return Err(unsupported());
    };
    if !select.eq_ignore_ascii_case("SELECT") || *star != "*" || !from.eq_ignore_ascii_case("FROM")
    {
        return Err(unsupported());
    }
    let unquote = |s: &str| s.trim_matches(['"', '`', '\'']).to_string();
    // The explorer writes `"database"."collection"`.
    let collection = match target.split_once("\".\"") {
        Some((_, collection)) => unquote(collection),
        None => unquote(target),
    };

    let number = |s: &str| s.parse::<usize>().map_err(|_| unsupported());
    let (limit, skip) = match rest {
        [] => (max_rows, 0),
        [limit, n] if limit.eq_ignore_ascii_case("LIMIT") => (number(n)?, 0),
        [limit, n, offset, m]
            if limit.eq_ignore_ascii_case("LIMIT") && offset.eq_ignore_ascii_case("OFFSET") =>
        {
            (number(n)?, number(m)?)
        }
        _ => return Err(unsupported()),
    };
    let mut map = command([("find", collection.into()), ("limit", limit.into())]);
    if skip > 0 {
        map.insert("skip".into(), skip.into());
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared(input: &str) -> Command {
        prepare(input, 100, "shop").unwrap()
    }

    #[test]
    fn command_name_comes_first() {
        let find = prepared(r#"db.users.find({"active": true});"#);
        assert_eq!(find.name, "find");
        assert_eq!(find.database, "shop");
        let keys: Vec<_> = find.document.keys().map(|k| k.to_string()).collect();
        assert_eq!(keys, ["find", "filter", "limit"]);
        let json = prepared(r#"{"aggregate": "a.b", "pipeline": [], "$db": "other"}"#);
        assert_eq!(
            (json.name.as_str(), json.database.as_str()),
            ("aggregate", "other")
        );
        assert!(json.document.contains_key("cursor"));
    }

    #[test]
    fn refuses_what_it_would_otherwise_ignore() {
        for input in [
            "db.users.find({active: true})",
            "db.users.find().limit(5)",
            "db.users.deleteMany()",
            "db.users.countDocuments({bad})",
            "SELECT * FROM users WHERE id = 1",
            "SELECT name FROM users",
        ] {
            assert!(prepare(input, 100, "shop").is_err(), "{input}");
        }
    }

    #[test]
    fn understands_the_table_viewer_select() {
        let page = prepared("SELECT * FROM \"shop\".\"order.items\" LIMIT 50 OFFSET 100;");
        assert_eq!(page.document.get_str("find").unwrap(), "order.items");
        assert_eq!(page.document.get("skip").and_then(Bson::as_i32), Some(100));
    }

    #[test]
    fn read_only_allows_only_reading_commands() {
        assert!(prepared("db.users.find()").is_read());
        assert!(prepared(r#"db.users.aggregate([{"$match": {}}])"#).is_read());
        for input in [
            "db.users.drop()",
            "db.users.deleteMany({})",
            r#"db.users.insertOne({"a": 1})"#,
            r#"db.users.aggregate([{"$out": "copy"}])"#,
            r#"db.users.aggregate([{"$facet": {"x": [{"$merge": "c"}]}}])"#,
            r#"{"dropDatabase": 1}"#,
        ] {
            assert!(!prepared(input).is_read(), "{input}");
        }
    }
}

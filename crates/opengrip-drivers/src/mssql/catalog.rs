//! Database explorer metadata from the `sys` catalog views.

use super::{TdsClient, query_error};
use opengrip_core::{
    ColumnInfo, DbError, ForeignKeyInfo, IndexInfo, RoutineInfo, SchemaInfo, SequenceInfo,
    TableInfo, TableKind, TriggerInfo,
};
use std::collections::{BTreeMap, HashMap};
use tiberius::Row;

const SCHEMAS: &str = "
SELECT name FROM sys.schemas
WHERE schema_id < 16384 AND name NOT IN (N'sys', N'INFORMATION_SCHEMA', N'guest')";

const TABLES: &str = "
SELECT o.object_id, s.name, o.name, RTRIM(o.type),
       (SELECT SUM(p.rows) FROM sys.partitions p
         WHERE p.object_id = o.object_id AND p.index_id IN (0, 1)),
       CAST(ep.value AS nvarchar(4000))
FROM sys.objects o
JOIN sys.schemas s ON s.schema_id = o.schema_id
LEFT JOIN sys.extended_properties ep
  ON ep.class = 1 AND ep.major_id = o.object_id AND ep.minor_id = 0
 AND ep.name = N'MS_Description'
WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0
ORDER BY s.name, o.name";

const COLUMNS: &str = "
SELECT c.object_id, c.name, t.name, c.max_length, c.precision, c.scale, c.is_nullable,
       CAST(CASE WHEN EXISTS (
              SELECT 1 FROM sys.indexes i
              JOIN sys.index_columns ic
                ON ic.object_id = i.object_id AND ic.index_id = i.index_id
              WHERE i.object_id = c.object_id AND i.is_primary_key = 1
                AND ic.column_id = c.column_id) THEN 1 ELSE 0 END AS bit),
       OBJECT_DEFINITION(c.default_object_id),
       CAST(ep.value AS nvarchar(4000))
FROM sys.columns c
JOIN sys.objects o ON o.object_id = c.object_id
JOIN sys.types t ON t.user_type_id = c.user_type_id
LEFT JOIN sys.extended_properties ep
  ON ep.class = 1 AND ep.major_id = c.object_id AND ep.minor_id = c.column_id
 AND ep.name = N'MS_Description'
WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0
ORDER BY c.object_id, c.column_id";

const FOREIGN_KEYS: &str = "
SELECT k.parent_object_id, pc.name, rs.name, ro.name, rc.name
FROM sys.foreign_key_columns k
JOIN sys.columns pc
  ON pc.object_id = k.parent_object_id AND pc.column_id = k.parent_column_id
JOIN sys.objects ro ON ro.object_id = k.referenced_object_id
JOIN sys.schemas rs ON rs.schema_id = ro.schema_id
JOIN sys.columns rc
  ON rc.object_id = k.referenced_object_id AND rc.column_id = k.referenced_column_id
ORDER BY k.parent_object_id, k.constraint_object_id, k.constraint_column_id";

const INDEXES: &str = "
SELECT i.object_id, i.name, i.is_unique, i.is_primary_key, c.name
FROM sys.indexes i
JOIN sys.objects o ON o.object_id = i.object_id AND o.is_ms_shipped = 0
JOIN sys.index_columns ic
  ON ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.key_ordinal > 0
JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
WHERE i.name IS NOT NULL
ORDER BY i.object_id, i.index_id, ic.key_ordinal";

const TRIGGERS: &str = "
SELECT t.parent_id, t.name,
       CASE WHEN t.is_instead_of_trigger = 1 THEN 'INSTEAD OF' ELSE 'AFTER' END,
       e.type_desc
FROM sys.triggers t
JOIN sys.trigger_events e ON e.object_id = t.object_id
WHERE t.is_ms_shipped = 0
ORDER BY t.parent_id, t.name";

const ROUTINES: &str = "
SELECT s.name, o.name, RTRIM(o.type),
       p.name, TYPE_NAME(p.user_type_id), p.parameter_id
FROM sys.objects o
JOIN sys.schemas s ON s.schema_id = o.schema_id
LEFT JOIN sys.parameters p ON p.object_id = o.object_id
WHERE o.type IN ('P', 'FN', 'IF', 'TF') AND o.is_ms_shipped = 0
ORDER BY s.name, o.name, p.parameter_id";

const SEQUENCES: &str = "
SELECT s.name, q.name FROM sys.sequences q
JOIN sys.schemas s ON s.schema_id = q.schema_id
ORDER BY s.name, q.name";

const DATABASES: &str = "
SELECT name FROM sys.databases
WHERE state = 0 AND HAS_DBACCESS(name) = 1
ORDER BY name";

async fn rows(client: &mut TdsClient, sql: &str) -> Result<Vec<Row>, DbError> {
    client
        .simple_query(sql)
        .await
        .map_err(query_error)?
        .into_first_result()
        .await
        .map_err(query_error)
}

fn string(row: &Row, index: usize) -> Option<String> {
    row.try_get::<&str, _>(index)
        .ok()
        .flatten()
        .map(str::to_string)
}

fn int(row: &Row, index: usize) -> i32 {
    row.try_get::<i32, _>(index).ok().flatten().unwrap_or(0)
}

fn flag(row: &Row, index: usize) -> bool {
    row.try_get::<bool, _>(index)
        .ok()
        .flatten()
        .unwrap_or(false)
}

pub(super) async fn databases(client: &mut TdsClient) -> Result<Vec<String>, DbError> {
    Ok(rows(client, DATABASES)
        .await?
        .iter()
        .filter_map(|row| string(row, 0))
        .collect())
}

pub(super) async fn definition(
    client: &mut TdsClient,
    schema: &str,
    name: &str,
) -> Result<Option<String>, DbError> {
    let quote = |ident: &str| format!("[{}]", ident.replace(']', "]]"));
    let object = if schema.is_empty() {
        quote(name)
    } else {
        format!("{}.{}", quote(schema), quote(name))
    };
    let found = client
        .query("SELECT OBJECT_DEFINITION(OBJECT_ID(@P1))", &[&object])
        .await
        .map_err(query_error)?
        .into_row()
        .await
        .map_err(query_error)?;
    Ok(found.as_ref().and_then(|row| string(row, 0)))
}

/// The declared type as it would be written in `CREATE TABLE`.
fn declared_type(name: &str, max_length: i16, precision: u8, scale: u8) -> String {
    let length = |bytes_per_char: i16| match max_length {
        -1 => "max".to_string(),
        n => (n / bytes_per_char).to_string(),
    };
    match name {
        "varchar" | "char" | "varbinary" | "binary" => format!("{name}({})", length(1)),
        "nvarchar" | "nchar" => format!("{name}({})", length(2)),
        "decimal" | "numeric" => format!("{name}({precision},{scale})"),
        "datetime2" | "datetimeoffset" | "time" => format!("{name}({scale})"),
        _ => name.to_string(),
    }
}

pub(super) async fn schemas(client: &mut TdsClient) -> Result<Vec<SchemaInfo>, DbError> {
    let mut columns: HashMap<i32, Vec<ColumnInfo>> = HashMap::new();
    for row in rows(client, COLUMNS).await? {
        let data_type = declared_type(
            &string(&row, 2).unwrap_or_default(),
            row.try_get::<i16, _>(3).ok().flatten().unwrap_or(0),
            row.try_get::<u8, _>(4).ok().flatten().unwrap_or(0),
            row.try_get::<u8, _>(5).ok().flatten().unwrap_or(0),
        );
        columns.entry(int(&row, 0)).or_default().push(ColumnInfo {
            name: string(&row, 1).unwrap_or_default(),
            data_type,
            nullable: flag(&row, 6),
            is_primary_key: flag(&row, 7),
            default_value: string(&row, 8),
            comment: string(&row, 9),
            enum_values: Vec::new(),
        });
    }

    let mut foreign_keys: HashMap<i32, Vec<ForeignKeyInfo>> = HashMap::new();
    for row in rows(client, FOREIGN_KEYS).await? {
        foreign_keys
            .entry(int(&row, 0))
            .or_default()
            .push(ForeignKeyInfo {
                column: string(&row, 1).unwrap_or_default(),
                target_schema: string(&row, 2).unwrap_or_default(),
                target_table: string(&row, 3).unwrap_or_default(),
                target_column: string(&row, 4).unwrap_or_default(),
            });
    }

    let mut indexes: HashMap<i32, Vec<IndexInfo>> = HashMap::new();
    for row in rows(client, INDEXES).await? {
        let name = string(&row, 1).unwrap_or_default();
        let column = string(&row, 4).unwrap_or_default();
        let list = indexes.entry(int(&row, 0)).or_default();
        match list.last_mut().filter(|index| index.name == name) {
            Some(index) => index.columns.push(column),
            None => list.push(IndexInfo {
                name,
                columns: vec![column],
                is_unique: flag(&row, 2),
                is_primary: flag(&row, 3),
            }),
        }
    }

    let mut triggers: HashMap<i32, Vec<TriggerInfo>> = HashMap::new();
    for row in rows(client, TRIGGERS).await? {
        triggers.entry(int(&row, 0)).or_default().push(TriggerInfo {
            name: string(&row, 1).unwrap_or_default(),
            timing: string(&row, 2).unwrap_or_default(),
            event: string(&row, 3).unwrap_or_default(),
        });
    }

    #[derive(Default)]
    struct Objects {
        tables: Vec<TableInfo>,
        routines: Vec<RoutineInfo>,
        sequences: Vec<SequenceInfo>,
    }
    let mut by_schema: BTreeMap<String, Objects> = rows(client, SCHEMAS)
        .await?
        .iter()
        .filter_map(|row| string(row, 0))
        .map(|name| (name, Objects::default()))
        .collect();

    for row in rows(client, TABLES).await? {
        let id = int(&row, 0);
        let schema = string(&row, 1).unwrap_or_default();
        let kind = match string(&row, 3).as_deref() {
            Some("V") => TableKind::View,
            _ => TableKind::Table,
        };
        by_schema
            .entry(schema.clone())
            .or_default()
            .tables
            .push(TableInfo {
                schema,
                name: string(&row, 2).unwrap_or_default(),
                kind,
                columns: columns.remove(&id).unwrap_or_default(),
                foreign_keys: foreign_keys.remove(&id).unwrap_or_default(),
                indexes: indexes.remove(&id).unwrap_or_default(),
                triggers: triggers.remove(&id).unwrap_or_default(),
                row_estimate: row.try_get::<i64, _>(4).ok().flatten(),
                comment: string(&row, 5),
                check_constraints: Vec::new(),
            });
    }

    // One row per parameter; `parameter_id` 0 is a scalar function's return value.
    for row in rows(client, ROUTINES).await? {
        let name = string(&row, 1).unwrap_or_default();
        let objects = by_schema
            .entry(string(&row, 0).unwrap_or_default())
            .or_default();
        if objects.routines.last().is_none_or(|r| r.name != name) {
            let kind = match string(&row, 2).as_deref() {
                Some("P") => "PROCEDURE",
                _ => "FUNCTION",
            };
            objects.routines.push(RoutineInfo {
                name,
                kind: kind.to_string(),
                return_type: None,
                arguments: String::new(),
            });
        }
        let (Some(routine), Some(data_type)) = (objects.routines.last_mut(), string(&row, 4))
        else {
            continue;
        };
        if int(&row, 5) == 0 {
            routine.return_type = Some(data_type);
        } else {
            if !routine.arguments.is_empty() {
                routine.arguments.push_str(", ");
            }
            let parameter = string(&row, 3).unwrap_or_default();
            routine
                .arguments
                .push_str(&format!("{parameter} {data_type}"));
        }
    }

    for row in rows(client, SEQUENCES).await? {
        by_schema
            .entry(string(&row, 0).unwrap_or_default())
            .or_default()
            .sequences
            .push(SequenceInfo {
                name: string(&row, 1).unwrap_or_default(),
            });
    }

    Ok(by_schema
        .into_iter()
        .map(|(name, objects)| SchemaInfo {
            name,
            tables: objects.tables.into(),
            routines: objects.routines.into(),
            sequences: objects.sequences.into(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_type_formats_all_sql_server_type_families() {
        assert_eq!(declared_type("varchar", 50, 0, 0), "varchar(50)");
        assert_eq!(declared_type("varchar", -1, 0, 0), "varchar(max)");
        assert_eq!(declared_type("char", 10, 0, 0), "char(10)");
        assert_eq!(declared_type("varbinary", -1, 0, 0), "varbinary(max)");
        assert_eq!(declared_type("binary", 16, 0, 0), "binary(16)");

        assert_eq!(declared_type("nvarchar", 100, 0, 0), "nvarchar(50)");
        assert_eq!(declared_type("nvarchar", -1, 0, 0), "nvarchar(max)");
        assert_eq!(declared_type("nchar", 20, 0, 0), "nchar(10)");

        assert_eq!(declared_type("decimal", 9, 18, 2), "decimal(18,2)");
        assert_eq!(declared_type("numeric", 5, 10, 4), "numeric(10,4)");

        assert_eq!(declared_type("datetime2", 8, 27, 7), "datetime2(7)");
        assert_eq!(
            declared_type("datetimeoffset", 10, 34, 3),
            "datetimeoffset(3)"
        );
        assert_eq!(declared_type("time", 5, 16, 0), "time(0)");

        assert_eq!(declared_type("int", 4, 10, 0), "int");
        assert_eq!(
            declared_type("uniqueidentifier", 16, 0, 0),
            "uniqueidentifier"
        );
    }
}

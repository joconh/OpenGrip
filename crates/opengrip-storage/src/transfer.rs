use crate::SavedConsole;
use anyhow::{Context, Result, anyhow};
use opengrip_core::{ConnectionConfig, ConnectionTarget, DEMO_CONNECTION_ID, EnvironmentTag};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const CONNECTIONS_EXPORT_FORMAT: &str = "opengrip-connections";
pub const CONNECTIONS_EXPORT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionExportBundle {
    pub format: String,
    pub version: u32,
    pub connections: Vec<ConnectionConfig>,
}

/// Export connections as pretty-printed JSON.
/// Passwords and SSH secrets are ALWAYS redacted and never written to the output.
pub fn export_connections_json(connections: &[ConnectionConfig]) -> Result<String> {
    let sanitized: Vec<ConnectionConfig> = connections
        .iter()
        .filter(|c| c.id != DEMO_CONNECTION_ID)
        .map(ConnectionConfig::redacted_for_storage)
        .collect();

    let bundle = ConnectionExportBundle {
        format: CONNECTIONS_EXPORT_FORMAT.to_string(),
        version: CONNECTIONS_EXPORT_VERSION,
        connections: sanitized,
    };

    serde_json::to_string_pretty(&bundle).context("Failed to serialize connections to JSON")
}

/// Import connections from JSON (accepts an OpenGrip export bundle, a JSON array,
/// or a single connection object). Assigns fresh UUIDs if IDs collide with `existing_ids`
/// or with the built-in Demo connection ID.
pub fn import_connections_json(
    raw: &str,
    existing_ids: &HashSet<Uuid>,
) -> Result<Vec<ConnectionConfig>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("JSON input is empty"));
    }

    let mut parsed: Vec<ConnectionConfig> =
        if let Ok(bundle) = serde_json::from_str::<ConnectionExportBundle>(trimmed) {
            bundle.connections
        } else if let Ok(list) = serde_json::from_str::<Vec<ConnectionConfig>>(trimmed) {
            list
        } else if let Ok(single) = serde_json::from_str::<ConnectionConfig>(trimmed) {
            vec![single]
        } else {
            return Err(anyhow!(
                "Unrecognized JSON format. Expected an OpenGrip connections export bundle or array."
            ));
        };

    let mut seen = existing_ids.clone();
    seen.insert(DEMO_CONNECTION_ID);

    for conn in &mut parsed {
        if conn.id == Uuid::nil() || seen.contains(&conn.id) {
            conn.id = Uuid::new_v4();
        }
        seen.insert(conn.id);
    }

    Ok(parsed)
}

#[derive(Debug, Clone, Default)]
pub struct DataGripImportResult {
    pub connections: Vec<ConnectionConfig>,
    pub consoles: Vec<SavedConsole>,
    pub skipped: Vec<String>,
    pub sources_scanned: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct DetectedDataGripDir {
    pub label: String,
    pub path: PathBuf,
    pub data_sources_count: usize,
    pub consoles_dir_exists: bool,
}

/// Auto-detect JetBrains DataGrip configuration directories on macOS/Linux/Windows.
pub fn detect_datagrip_dirs() -> Vec<DetectedDataGripDir> {
    let mut roots = Vec::new();
    if let Some(config_dir) = dirs::config_dir() {
        roots.push(config_dir.join("JetBrains"));
    }
    if let Some(data_dir) = dirs::data_dir() {
        let jb = data_dir.join("JetBrains");
        if !roots.contains(&jb) {
            roots.push(jb);
        }
    }

    let mut found = Vec::new();
    for jb_root in roots {
        let Ok(entries) = std::fs::read_dir(&jb_root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("DataGrip") {
                continue;
            }
            let xml_files = collect_datasources_xml_files(&path);
            let consoles_dir = path.join("consoles").join("db");
            let consoles_dir_exists = consoles_dir.is_dir();
            if !xml_files.is_empty() || consoles_dir_exists {
                found.push(DetectedDataGripDir {
                    label: name,
                    path,
                    data_sources_count: xml_files.len(),
                    consoles_dir_exists,
                });
            }
        }
    }

    // Also scan ~/DataGripProjects/* (DataGrip's default macOS/Linux project workspace)
    if let Some(home) = dirs::home_dir() {
        let dg_projects = home.join("DataGripProjects");
        if let Ok(entries) = std::fs::read_dir(&dg_projects) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let xml_files = collect_datasources_xml_files(&path);
                if !xml_files.is_empty() {
                    let proj_name = entry.file_name().to_string_lossy().into_owned();
                    found.push(DetectedDataGripDir {
                        label: format!("DataGrip Project · {proj_name}"),
                        path,
                        data_sources_count: xml_files.len(),
                        consoles_dir_exists: false,
                    });
                }
            }
        }
    }

    // Newest DataGrip versions first (e.g., DataGrip2025.3 before DataGrip2024.2)
    found.sort_by(|a, b| b.label.cmp(&a.label));
    found
}

/// Import DataGrip connections and their linked SQL consoles from either:
/// - a `dataSources.xml` (or `dataSources.local.xml`) file,
/// - a DataGrip project folder (containing `.idea/dataSources.xml` + `.idea/dataSources.local.xml`), or
/// - a JetBrains DataGrip config directory (e.g. `~/Library/Application Support/JetBrains/DataGrip2025.1`).
pub fn import_from_datagrip_path(path: &Path) -> Result<DataGripImportResult> {
    if !path.exists() {
        return Err(anyhow!("Path does not exist: {}", path.display()));
    }

    let xml_files = if path.is_file() {
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if fname.eq_ignore_ascii_case("dataSources.local.xml") {
            let sibling = path.with_file_name("dataSources.xml");
            if sibling.is_file() {
                vec![sibling]
            } else {
                vec![path.to_path_buf()]
            }
        } else {
            vec![path.to_path_buf()]
        }
    } else {
        collect_datasources_xml_files(path)
    };

    if xml_files.is_empty() {
        return Err(anyhow!(
            "No DataGrip dataSources.xml files found under {}",
            path.display()
        ));
    }

    // Collect local metadata (`dataSources.local.xml`) where JetBrains DataGrip stores `<user-name>`
    let local_meta = collect_local_datasource_metadata(&xml_files, path);
    let console_roots = discover_console_roots(path);

    let mut result = DataGripImportResult::default();
    let mut dg_uuid_to_conn_id: HashMap<String, Uuid> = HashMap::new();
    let mut seen_signatures: HashSet<String> = HashSet::new();

    for xml_path in &xml_files {
        let Ok(content) = std::fs::read_to_string(xml_path) else {
            result
                .skipped
                .push(format!("Could not read {}", xml_path.display()));
            continue;
        };
        result.sources_scanned.push(xml_path.clone());

        let parsed_sources = parse_datagrip_xml(&content);
        for ds in parsed_sources {
            let Some(ref jdbc_url) = ds.jdbc_url else {
                result
                    .skipped
                    .push(format!("{} (missing <jdbc-url>)", ds.name));
                continue;
            };

            // Merge username from dataSources.xml -> sibling dataSources.local.xml (by UUID or name) -> JDBC URL query params
            let local_entry = (!ds.uuid.is_empty())
                .then(|| local_meta.by_uuid.get(&ds.uuid))
                .flatten()
                .or_else(|| local_meta.by_name.get(&ds.name.to_ascii_lowercase()));

            let resolved_user = ds
                .user
                .as_deref()
                .or_else(|| local_entry.and_then(|m| m.user.as_deref()))
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_string)
                .or_else(|| extract_user_from_jdbc_query(jdbc_url));

            let mut conn =
                match jdbc_url_to_connection(&ds.name, jdbc_url, resolved_user.as_deref()) {
                    Ok(c) => c,
                    Err(reason) => {
                        result.skipped.push(format!("{} ({reason})", ds.name));
                        continue;
                    }
                };
            conn.read_only = ds.read_only || local_entry.is_some_and(|m| m.read_only);
            conn.folder = Some("DataGrip".to_string());
            conn.environment = EnvironmentTag::Development;
            conn = conn.redacted_for_storage();

            let sig = format!(
                "{}|{}",
                conn.name.to_ascii_lowercase(),
                conn.connection_string().to_ascii_lowercase()
            );
            let assigned_id = if seen_signatures.contains(&sig) {
                // Already imported from another XML (e.g. project + global); still map its UUID for consoles.
                result
                    .connections
                    .iter()
                    .find(|c| {
                        format!(
                            "{}|{}",
                            c.name.to_ascii_lowercase(),
                            c.connection_string().to_ascii_lowercase()
                        ) == sig
                    })
                    .map(|c| c.id)
                    .unwrap_or(conn.id)
            } else {
                seen_signatures.insert(sig);
                let id = conn.id;
                result.connections.push(conn);
                id
            };

            if !ds.uuid.is_empty() {
                dg_uuid_to_conn_id.insert(ds.uuid.clone(), assigned_id);
            }
        }
    }

    // Import SQL consoles associated with each imported DataGrip data-source UUID
    let mut imported_console_paths: HashSet<PathBuf> = HashSet::new();
    let mut per_conn_positions: HashMap<Uuid, usize> = HashMap::new();

    for (dg_uuid, conn_id) in &dg_uuid_to_conn_id {
        for consoles_db_dir in &console_roots {
            let source_console_dir = consoles_db_dir.join(dg_uuid);
            if !source_console_dir.is_dir() {
                continue;
            }
            let mut sql_files = collect_sql_files(&source_console_dir);
            sql_files.sort();

            for sql_file in sql_files {
                let canonical = sql_file.canonicalize().unwrap_or_else(|_| sql_file.clone());
                if !imported_console_paths.insert(canonical) {
                    continue;
                }
                let Ok(sql) = std::fs::read_to_string(&sql_file) else {
                    continue;
                };
                if sql.trim().is_empty() {
                    continue;
                }
                let title = sql_file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "datagrip-console.sql".to_string());
                let pos = per_conn_positions.entry(*conn_id).or_insert(0);
                result.consoles.push(SavedConsole {
                    id: Uuid::new_v4(),
                    connection_id: *conn_id,
                    title,
                    sql,
                    file_path: None,
                    position: *pos,
                    is_active: *pos == 0,
                });
                *pos += 1;
            }
        }
    }

    Ok(result)
}

fn collect_datasources_xml_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let candidates = [
        root.join("dataSources.xml"),
        root.join("options").join("dataSources.xml"),
        root.join(".idea").join("dataSources.xml"),
    ];
    for c in candidates {
        if c.is_file() && !files.contains(&c) {
            files.push(c);
        }
    }

    // DataGrip also stores per-project configs inside `<DataGripDir>/projects/<project>/.idea/dataSources.xml`
    // or `<DataGripDir>/projects/<project>/dataSources.xml`
    let projects_dir = root.join("projects");
    if let Ok(entries) = std::fs::read_dir(&projects_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            for rel in ["dataSources.xml", ".idea/dataSources.xml"] {
                let candidate = p.join(rel);
                if candidate.is_file() && !files.contains(&candidate) {
                    files.push(candidate);
                }
            }
        }
    }

    files
}

fn discover_console_roots(path: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let base = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };

    // Walk up up to 4 levels from the chosen path looking for `consoles/db`
    let mut cur = Some(base);
    for _ in 0..5 {
        let Some(dir) = cur else { break };
        let c = dir.join("consoles").join("db");
        if c.is_dir() && !roots.contains(&c) {
            roots.push(c);
        }
        cur = dir.parent();
    }

    // Also include auto-detected JetBrains DataGrip console dirs when user picked a project `.idea/dataSources.xml`
    for detected in detect_datagrip_dirs() {
        let c = detected.path.join("consoles").join("db");
        if c.is_dir() && !roots.contains(&c) {
            roots.push(c);
        }
    }

    roots
}

fn collect_sql_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(collect_sql_files(&path));
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("sql"))
        {
            out.push(path);
        }
    }
    out
}

#[derive(Debug, Clone)]
struct ParsedDataGripSource {
    uuid: String,
    name: String,
    jdbc_url: Option<String>,
    user: Option<String>,
    read_only: bool,
}

fn parse_datagrip_xml(xml: &str) -> Vec<ParsedDataGripSource> {
    let mut out = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = xml[cursor..].find("<data-source") {
        let start = cursor + rel_start;
        let after_tag = start + "<data-source".len();
        // Ensure tag boundary (space, '>', '/', '\n', '\r', '\t')
        if let Some(next_ch) = xml[after_tag..].chars().next() {
            if !next_ch.is_whitespace() && next_ch != '>' && next_ch != '/' {
                cursor = after_tag;
                continue;
            }
        }
        let Some(open_end_rel) = xml[after_tag..].find('>') else {
            break;
        };
        let open_end = after_tag + open_end_rel;
        let open_tag = &xml[start..=open_end];
        let is_self_closing = open_tag.ends_with("/>");

        let (body, next_cursor) = if is_self_closing {
            ("", open_end + 1)
        } else if let Some(close_rel) = xml[open_end + 1..].find("</data-source>") {
            let close_start = open_end + 1 + close_rel;
            (
                &xml[open_end + 1..close_start],
                close_start + "</data-source>".len(),
            )
        } else {
            break;
        };

        let uuid = extract_xml_attr(open_tag, "uuid").unwrap_or_default();
        let name = extract_xml_attr(open_tag, "name")
            .or_else(|| extract_xml_tag_text(body, "name"))
            .unwrap_or_else(|| "DataGrip Connection".to_string());
        let jdbc_url = extract_xml_tag_text(body, "jdbc-url")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let user = extract_xml_tag_text(body, "user-name")
            .or_else(|| extract_xml_tag_text(body, "username"))
            .or_else(|| extract_xml_tag_text(body, "user"))
            .or_else(|| extract_xml_property_value(body, "user"))
            .or_else(|| extract_xml_property_value(body, "userName"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let read_only = extract_xml_tag_text(body, "read-only")
            .map(|s| s.trim().eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        out.push(ParsedDataGripSource {
            uuid,
            name,
            jdbc_url,
            user,
            read_only,
        });

        cursor = next_cursor;
    }

    out
}

#[derive(Debug, Default)]
struct LocalDataGripMeta {
    user: Option<String>,
    read_only: bool,
}

#[derive(Debug, Default)]
struct LocalDataGripIndex {
    by_uuid: HashMap<String, LocalDataGripMeta>,
    by_name: HashMap<String, LocalDataGripMeta>,
}

fn collect_local_datasource_metadata(
    xml_files: &[PathBuf],
    root_path: &Path,
) -> LocalDataGripIndex {
    let mut local_files: Vec<PathBuf> = Vec::new();
    for xml_path in xml_files {
        let sibling = xml_path.with_file_name("dataSources.local.xml");
        if sibling.is_file() && !local_files.contains(&sibling) {
            local_files.push(sibling);
        }
    }

    if root_path.is_dir() {
        for rel in [
            "dataSources.local.xml",
            "options/dataSources.local.xml",
            ".idea/dataSources.local.xml",
        ] {
            let candidate = root_path.join(rel);
            if candidate.is_file() && !local_files.contains(&candidate) {
                local_files.push(candidate);
            }
        }
        let projects_dir = root_path.join("projects");
        if let Ok(entries) = std::fs::read_dir(&projects_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                for rel in ["dataSources.local.xml", ".idea/dataSources.local.xml"] {
                    let candidate = p.join(rel);
                    if candidate.is_file() && !local_files.contains(&candidate) {
                        local_files.push(candidate);
                    }
                }
            }
        }
    }

    let mut index = LocalDataGripIndex::default();
    for local_path in local_files {
        let Ok(content) = std::fs::read_to_string(&local_path) else {
            continue;
        };
        for parsed in parse_datagrip_xml(&content) {
            let meta = LocalDataGripMeta {
                user: parsed.user.clone(),
                read_only: parsed.read_only,
            };
            if !parsed.uuid.is_empty() {
                index.by_uuid.insert(
                    parsed.uuid.clone(),
                    LocalDataGripMeta {
                        user: meta.user.clone(),
                        read_only: meta.read_only,
                    },
                );
            }
            if !parsed.name.is_empty() {
                index.by_name.insert(parsed.name.to_ascii_lowercase(), meta);
            }
        }
    }
    index
}

fn extract_xml_property_value(body: &str, prop_name: &str) -> Option<String> {
    let mut cursor = 0usize;
    while let Some(rel) = body[cursor..].find("<property") {
        let start = cursor + rel;
        let Some(end_rel) = body[start..].find('>') else {
            break;
        };
        let tag = &body[start..=start + end_rel];
        if let Some(name) = extract_xml_attr(tag, "name") {
            if name.eq_ignore_ascii_case(prop_name) {
                if let Some(val) = extract_xml_attr(tag, "value") {
                    if !val.trim().is_empty() {
                        return Some(val);
                    }
                }
            }
        }
        cursor = start + end_rel + 1;
    }
    None
}

fn extract_user_from_jdbc_query(jdbc_url: &str) -> Option<String> {
    let query = jdbc_url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k.eq_ignore_ascii_case("user") || k.eq_ignore_ascii_case("username") {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let double_pat = format!("{attr}=\"");
    if let Some(pos) = tag.find(&double_pat) {
        let val_start = pos + double_pat.len();
        if let Some(end_rel) = tag[val_start..].find('"') {
            return Some(unescape_xml(&tag[val_start..val_start + end_rel]));
        }
    }
    let single_pat = format!("{attr}='");
    if let Some(pos) = tag.find(&single_pat) {
        let val_start = pos + single_pat.len();
        if let Some(end_rel) = tag[val_start..].find('\'') {
            return Some(unescape_xml(&tag[val_start..val_start + end_rel]));
        }
    }
    None
}

fn extract_xml_tag_text(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start = body.find(&open)?;
    let after_open = start + open.len();
    let gt_rel = body[after_open..].find('>')?;
    let content_start = after_open + gt_rel + 1;
    let end_rel = body[content_start..].find(&close)?;
    Some(unescape_xml(&body[content_start..content_start + end_rel]))
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// Convert a DataGrip JDBC URL into an OpenGrip `ConnectionConfig`.
pub fn jdbc_url_to_connection(
    name: &str,
    jdbc_url: &str,
    user_override: Option<&str>,
) -> std::result::Result<ConnectionConfig, String> {
    let trimmed = jdbc_url.trim();
    let without_jdbc = trimmed
        .strip_prefix("jdbc:")
        .ok_or_else(|| format!("Unsupported JDBC URL: {trimmed}"))?;

    if let Some(rest) = without_jdbc
        .strip_prefix("postgresql://")
        .or_else(|| without_jdbc.strip_prefix("postgres://"))
    {
        let mut cfg = ConnectionConfig::from_postgres_uri(name, &format!("postgres://{rest}"))?;
        if let (Some(u), ConnectionTarget::Postgres { user, .. }) = (user_override, &mut cfg.target)
        {
            *user = u.to_string();
        }
        return Ok(cfg);
    }

    if let Some(rest) = without_jdbc
        .strip_prefix("mysql://")
        .or_else(|| without_jdbc.strip_prefix("mariadb://"))
    {
        let mut cfg = ConnectionConfig::from_mysql_uri(name, &format!("mysql://{rest}"))?;
        if let (Some(u), ConnectionTarget::MySql { user, .. }) = (user_override, &mut cfg.target) {
            *user = u.to_string();
        }
        return Ok(cfg);
    }

    if let Some(rest) = without_jdbc.strip_prefix("sqlite:") {
        let clean = rest.split('?').next().unwrap_or(rest).trim();
        let clean = clean.strip_prefix("file:").unwrap_or(clean);
        if clean.is_empty() || clean == ":memory:" {
            return Ok(ConnectionConfig {
                id: Uuid::new_v4(),
                name: name.to_string(),
                folder: None,
                target: ConnectionTarget::Sqlite {
                    path: PathBuf::from(":memory:"),
                    in_memory: true,
                },
                ssh_tunnel: None,
                enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
                read_only: false,
                environment: EnvironmentTag::Local,
            });
        }
        return Ok(ConnectionConfig::sqlite_file(name, PathBuf::from(clean)));
    }

    if let Some(rest) = without_jdbc.strip_prefix("duckdb:") {
        let clean = rest.split('?').next().unwrap_or(rest).trim();
        if clean.is_empty() || clean == ":memory:" {
            return Ok(ConnectionConfig::duckdb_memory(name));
        }
        return Ok(ConnectionConfig::duckdb_file(name, PathBuf::from(clean)));
    }

    if let Some(rest) = without_jdbc
        .strip_prefix("clickhouse://")
        .or_else(|| without_jdbc.strip_prefix("clickhouse:http://"))
        .or_else(|| without_jdbc.strip_prefix("ch://"))
    {
        let mut cfg = ConnectionConfig::from_clickhouse_url(name, &format!("http://{rest}"))?;
        if let (Some(u), ConnectionTarget::ClickHouse { user, .. }) =
            (user_override, &mut cfg.target)
        {
            *user = u.to_string();
        }
        return Ok(cfg);
    }

    if let Some(rest) = without_jdbc.strip_prefix("clickhouse:https://") {
        let mut cfg = ConnectionConfig::from_clickhouse_url(name, &format!("https://{rest}"))?;
        if let (Some(u), ConnectionTarget::ClickHouse { user, .. }) =
            (user_override, &mut cfg.target)
        {
            *user = u.to_string();
        }
        return Ok(cfg);
    }

    if let Some(rest) = without_jdbc
        .strip_prefix("oracle:thin:")
        .or_else(|| without_jdbc.strip_prefix("oracle:oci:"))
    {
        // Support both `jdbc:oracle:thin:@//host:port/service` AND `jdbc:oracle:thin:user/pass@//host:port/service`
        let (embedded_user, after_at) = match rest.split_once('@') {
            Some((creds, addr)) => {
                let u = creds.split('/').next().unwrap_or("").trim();
                ((!u.is_empty()).then(|| u.to_string()), addr)
            }
            None => return Err(format!("Unsupported Oracle JDBC URL format: {trimmed}")),
        };
        let clean = after_at.trim_start_matches("//");
        let resolved_oracle_user = user_override
            .map(str::to_string)
            .or(embedded_user)
            .unwrap_or_else(|| "system".to_string());
        // Forms:
        // 1) host:port/service
        // 2) host:port:sid
        // 3) host/service
        let (host, port, service) = if let Some((hp, svc)) = clean.split_once('/') {
            let (h, p) = split_host_port(hp, 1521)?;
            (h, p, svc.split('?').next().unwrap_or(svc).to_string())
        } else {
            let parts: Vec<&str> = clean.split(':').collect();
            if parts.len() == 3 {
                let port = parts[1]
                    .parse::<u16>()
                    .map_err(|_| format!("Invalid Oracle port: {}", parts[1]))?;
                (parts[0].to_string(), port, parts[2].to_string())
            } else if parts.len() == 2 {
                let port = parts[1]
                    .parse::<u16>()
                    .map_err(|_| format!("Invalid Oracle port: {}", parts[1]))?;
                (parts[0].to_string(), port, "FREEPDB1".to_string())
            } else {
                return Err(format!("Unsupported Oracle JDBC URL format: {trimmed}"));
            }
        };

        return Ok(ConnectionConfig {
            id: Uuid::new_v4(),
            name: name.to_string(),
            folder: None,
            target: ConnectionTarget::Oracle {
                host,
                port,
                service,
                user: resolved_oracle_user,
                password: String::new(),
                tls: false,
            },
            ssh_tunnel: None,
            enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Development,
        });
    }

    Err(format!("Unsupported database driver in URL: {trimmed}"))
}

fn split_host_port(hp: &str, default_port: u16) -> std::result::Result<(String, u16), String> {
    match hp.rsplit_once(':') {
        Some((h, p)) => {
            let port = p
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in JDBC URL: {p}"))?;
            Ok((h.to_string(), port))
        }
        None => Ok((hp.to_string(), default_port)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{EngineKind, SshTunnelConfig};

    #[test]
    fn export_connections_redacts_secrets_and_skips_demo() {
        let demo = ConnectionConfig::demo_sqlite();
        let mut pg = ConnectionConfig::postgres(
            "Prod DB",
            "db.example.com",
            5432,
            "app",
            "admin",
            "top-secret-password",
        );
        pg.ssh_tunnel = Some(SshTunnelConfig::password(
            "bastion.example.com",
            22,
            "ops",
            "bastion-secret",
        ));

        let json = export_connections_json(&[demo, pg.clone()]).unwrap();
        assert!(!json.contains("top-secret-password"));
        assert!(!json.contains("bastion-secret"));
        assert!(!json.contains("OpenGrip Demo"));

        let mut existing = HashSet::new();
        existing.insert(pg.id);
        let imported = import_connections_json(&json, &existing).unwrap();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].name, "Prod DB");
        assert_eq!(imported[0].db_password(), None);
        assert_eq!(imported[0].ssh_secret(), None);
        // Should allocate a fresh UUID on collision
        assert_ne!(imported[0].id, pg.id);
    }

    #[test]
    fn imports_datagrip_datasources_and_linked_consoles() {
        let tmp = std::env::temp_dir().join(format!("opengrip-dg-test-{}", Uuid::new_v4()));
        let options_dir = tmp.join("options");
        let consoles_pg = tmp.join("consoles").join("db").join("uuid-pg-1");
        let consoles_ora = tmp.join("consoles").join("db").join("uuid-ora-2");
        std::fs::create_dir_all(&options_dir).unwrap();
        std::fs::create_dir_all(&consoles_pg).unwrap();
        std::fs::create_dir_all(&consoles_ora).unwrap();

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
    <data-source source="LOCAL" name="Analytics Postgres" uuid="uuid-pg-1">
      <driver-ref>postgresql</driver-ref>
      <jdbc-url>jdbc:postgresql://pg.internal:5433/warehouse?sslmode=require</jdbc-url>
      <user-name>analyst</user-name>
      <read-only>true</read-only>
    </data-source>
    <data-source source="LOCAL" name="Legacy Oracle" uuid="uuid-ora-2">
      <jdbc-url>jdbc:oracle:thin:@//ora.internal:1521/ORCLPDB1</jdbc-url>
      <user-name>hr</user-name>
    </data-source>
    <data-source source="LOCAL" name="Local SQLite" uuid="uuid-sqlite-3">
      <jdbc-url>jdbc:sqlite:/tmp/sample.db</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="MySQL Shop" uuid="uuid-mysql-4">
      <jdbc-url>jdbc:mysql://127.0.0.1:3306/shop</jdbc-url>
      <user-name>root</user-name>
    </data-source>
  </component>
</project>"#;
        std::fs::write(options_dir.join("dataSources.xml"), xml).unwrap();
        std::fs::write(
            consoles_pg.join("console.sql"),
            "SELECT count(*) FROM events;",
        )
        .unwrap();
        std::fs::write(
            consoles_pg.join("console_1.sql"),
            "SELECT * FROM users LIMIT 10;",
        )
        .unwrap();
        std::fs::write(consoles_ora.join("hr_check.sql"), "SELECT 1 FROM dual;").unwrap();

        let res = import_from_datagrip_path(&tmp).unwrap();
        assert_eq!(res.connections.len(), 4);
        assert_eq!(res.consoles.len(), 3);
        assert!(res.skipped.is_empty());

        let pg = res
            .connections
            .iter()
            .find(|c| c.name == "Analytics Postgres")
            .unwrap();
        assert_eq!(pg.engine(), EngineKind::Postgres);
        assert!(pg.read_only);
        assert_eq!(
            pg.connection_string(),
            "postgres://analyst@pg.internal:5433/warehouse"
        );

        let pg_consoles: Vec<_> = res
            .consoles
            .iter()
            .filter(|c| c.connection_id == pg.id)
            .collect();
        assert_eq!(pg_consoles.len(), 2);

        let ora = res
            .connections
            .iter()
            .find(|c| c.name == "Legacy Oracle")
            .unwrap();
        assert_eq!(ora.engine(), EngineKind::Oracle);
        assert_eq!(
            ora.connection_string(),
            "oracle://hr@ora.internal:1521/ORCLPDB1"
        );
        assert_eq!(
            res.consoles
                .iter()
                .filter(|c| c.connection_id == ora.id)
                .count(),
            1
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn merges_usernames_from_datagrip_local_xml() {
        let tmp = std::env::temp_dir().join(format!("opengrip-dg-local-{}", Uuid::new_v4()));
        let idea_dir = tmp.join(".idea");
        std::fs::create_dir_all(&idea_dir).unwrap();

        let ds_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="DataSourceManagerImpl" format="xml">
    <data-source source="LOCAL" name="Prod Postgres" uuid="uuid-local-pg">
      <jdbc-url>jdbc:postgresql://prod.internal:5432/orders</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="ERP Oracle" uuid="uuid-local-ora">
      <jdbc-url>jdbc:oracle:thin:@//erp.internal:1521/ERPDB</jdbc-url>
    </data-source>
  </component>
</project>"#;

        let local_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="dataSourceStorageLocal">
    <data-source name="Prod Postgres" uuid="uuid-local-pg">
      <user-name>joaquin_prod</user-name>
      <read-only>true</read-only>
    </data-source>
    <data-source name="ERP Oracle" uuid="uuid-local-ora">
      <user-name>erp_admin</user-name>
    </data-source>
  </component>
</project>"#;

        std::fs::write(idea_dir.join("dataSources.xml"), ds_xml).unwrap();
        std::fs::write(idea_dir.join("dataSources.local.xml"), local_xml).unwrap();

        let res = import_from_datagrip_path(&tmp).unwrap();
        assert_eq!(res.connections.len(), 2);

        let pg = res
            .connections
            .iter()
            .find(|c| c.name == "Prod Postgres")
            .unwrap();
        assert_eq!(
            pg.connection_string(),
            "postgres://joaquin_prod@prod.internal:5432/orders"
        );
        assert!(pg.read_only);

        let ora = res
            .connections
            .iter()
            .find(|c| c.name == "ERP Oracle")
            .unwrap();
        assert_eq!(
            ora.connection_string(),
            "oracle://erp_admin@erp.internal:1521/ERPDB"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

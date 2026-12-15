use anyhow::{Result, anyhow};
use http_body_util::{BodyExt as _, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use opengrip_core::{EngineKind, SchemaInfo};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AiProvider {
    #[default]
    Ollama,
    OpenAiCompatible,
}

impl AiProvider {
    pub fn id(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::OpenAiCompatible => "openai",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s {
            "openai" => Self::OpenAiCompatible,
            _ => Self::Ollama,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ollama => "Local Ollama",
            Self::OpenAiCompatible => "OpenAI-Compatible (BYO Key)",
        }
    }

    pub fn default_endpoint(self) -> &'static str {
        match self {
            Self::Ollama => "http://localhost:11434/api/generate",
            Self::OpenAiCompatible => "https://api.openai.com/v1/chat/completions",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::Ollama => "qwen2.5-coder:7b",
            Self::OpenAiCompatible => "gpt-4o-mini",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiRequestConfig {
    pub provider: AiProvider,
    pub endpoint: String,
    pub model: String,
    pub api_key: Option<String>,
}

/// Build a compact, schema-only context string (table + column names only; NEVER sends row data).
pub fn build_schema_only_context(engine: EngineKind, schemas: &[SchemaInfo]) -> String {
    let mut out = format!("Database engine: {}\nSchema:\n", engine.display_name());
    let mut table_count = 0usize;
    for schema in schemas {
        for table in &schema.tables {
            if table_count >= 60 {
                out.push_str("... (additional tables omitted)\n");
                return out;
            }
            let cols: Vec<String> = table
                .columns
                .iter()
                .take(24)
                .map(|c| {
                    if c.is_primary_key {
                        format!("{} {} PK", c.name, c.data_type)
                    } else {
                        format!("{} {}", c.name, c.data_type)
                    }
                })
                .collect();
            out.push_str(&format!(
                "- {} ({})\n",
                table.qualified_name(),
                cols.join(", ")
            ));
            table_count += 1;
        }
    }
    out
}

/// Extract clean SQL from an LLM response (unwraps ```sql ... ``` fences if present).
pub fn extract_sql_from_reply(reply: &str) -> String {
    let trimmed = reply.trim();
    if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        let body = after
            .split_once('\n')
            .map(|(_, rest)| rest)
            .unwrap_or(after);
        if let Some(end) = body.find("```") {
            return body[..end].trim().to_string();
        }
    }
    trimmed.to_string()
}

fn build_ai_request_body(
    cfg: &AiRequestConfig,
    system_prompt: &str,
    full_user: &str,
) -> serde_json::Value {
    match cfg.provider {
        AiProvider::Ollama => serde_json::json!({
            "model": cfg.model,
            "system": system_prompt,
            "prompt": full_user,
            "stream": false
        }),
        AiProvider::OpenAiCompatible => serde_json::json!({
            "model": cfg.model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": full_user }
            ]
        }),
    }
}

fn parse_ai_reply_json(provider: AiProvider, text: &str) -> Result<String> {
    let val: serde_json::Value =
        serde_json::from_str(text).map_err(|e| anyhow!("Invalid JSON from AI endpoint: {e}"))?;

    match provider {
        AiProvider::Ollama => val
            .get("response")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Ollama response missing 'response' field"))
            .map(ToString::to_string),
        AiProvider::OpenAiCompatible => val
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("OpenAI-compatible response missing choices[0].message.content"))
            .map(ToString::to_string),
    }
}

async fn send_http_request(req: Request<Full<Bytes>>) -> Result<(hyper::StatusCode, String)> {
    let is_plain_http = req.uri().scheme_str() == Some("http");
    let resp = if is_plain_http {
        let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build_http();
        client
            .request(req)
            .await
            .map_err(|e| anyhow!("HTTP request failed: {e}"))?
    } else {
        let https = HttpsConnectorBuilder::new()
            .with_native_roots()
            .map_err(|e| anyhow!("TLS root error: {e}"))?
            .https_or_http()
            .enable_http1()
            .build();
        let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build(https);
        client
            .request(req)
            .await
            .map_err(|e| anyhow!("HTTPS request failed: {e}"))?
    };
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| anyhow!("Failed reading HTTP response body: {e}"))?
        .to_bytes();
    Ok((status, String::from_utf8_lossy(&raw).to_string()))
}

async fn generate_sql_with_transport<F, Fut>(
    cfg: &AiRequestConfig,
    engine: EngineKind,
    schemas: &[SchemaInfo],
    current_sql: &str,
    user_prompt: &str,
    transport: F,
) -> Result<String>
where
    F: FnOnce(Request<Full<Bytes>>) -> Fut,
    Fut: std::future::Future<Output = Result<(hyper::StatusCode, String)>>,
{
    let endpoint = cfg.endpoint.trim();
    if endpoint.is_empty() {
        return Err(anyhow!("AI endpoint URL is empty"));
    }

    let schema_ctx = build_schema_only_context(engine, schemas);
    let system_prompt = "You are a concise SQL assistant inside OpenGrip. \
        Return valid, read-safe SQL matching the target database dialect. \
        Output SQL inside a single ```sql code block with a brief one-line explanation if helpful.";

    let mut full_user = format!("{schema_ctx}\nTask: {user_prompt}");
    if !current_sql.trim().is_empty() {
        full_user.push_str(&format!("\n\nCurrent editor SQL:\n{}", current_sql.trim()));
    }

    let body_json = build_ai_request_body(cfg, system_prompt, &full_user);

    let mut req_builder = Request::builder()
        .method(Method::POST)
        .uri(endpoint)
        .header("content-type", "application/json");
    if let Some(key) = cfg.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        req_builder = req_builder.header("authorization", format!("Bearer {}", key.trim()));
    }
    let req = req_builder
        .body(Full::new(Bytes::from(body_json.to_string())))
        .map_err(|e| anyhow!("Failed to build AI HTTP request: {e}"))?;

    let (status, text) = transport(req)
        .await
        .map_err(|e| anyhow!("AI endpoint request failed ({endpoint}): {e}"))?;
    if !status.is_success() {
        return Err(anyhow!(
            "AI API HTTP {}: {}",
            status.as_u16(),
            text.chars().take(300).collect::<String>()
        ));
    }

    parse_ai_reply_json(cfg.provider, &text)
}

/// Send an opt-in schema-only SQL generation request to a local Ollama or OpenAI-compatible API.
pub async fn generate_sql_with_ai(
    cfg: &AiRequestConfig,
    engine: EngineKind,
    schemas: &[SchemaInfo],
    current_sql: &str,
    user_prompt: &str,
) -> Result<String> {
    generate_sql_with_transport(
        cfg,
        engine,
        schemas,
        current_sql,
        user_prompt,
        send_http_request,
    )
    .await
}

/// Derive Ollama's model listing endpoint (`<base>/api/tags`) from any Ollama URL.
pub fn ollama_tags_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "http://localhost:11434/api/tags".to_string();
    }
    if let Some(idx) = trimmed.find("/api/") {
        format!("{}/api/tags", &trimmed[..idx])
    } else if trimmed.ends_with("/api") {
        format!("{trimmed}/tags")
    } else {
        format!("{trimmed}/api/tags")
    }
}

/// Parse Ollama's `/api/tags` JSON payload into a sorted, deduplicated list of model names.
pub fn parse_ollama_models_json(text: &str) -> Result<Vec<String>> {
    let val: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| anyhow!("Invalid JSON from Ollama /api/tags: {e}"))?;
    let mut names: Vec<String> = val
        .get("models")
        .and_then(|m| m.as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| {
            item.get("name")
                .or_else(|| item.get("model"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

async fn fetch_ollama_models_with_transport<F, Fut>(
    endpoint: &str,
    transport: F,
) -> Result<Vec<String>>
where
    F: FnOnce(Request<Full<Bytes>>) -> Fut,
    Fut: std::future::Future<Output = Result<(hyper::StatusCode, String)>>,
{
    let tags_url = ollama_tags_url(endpoint);

    let req = Request::builder()
        .method(Method::GET)
        .uri(&tags_url)
        .body(Full::new(Bytes::new()))
        .map_err(|e| anyhow!("Failed to build Ollama tags request: {e}"))?;

    let (status, text) = transport(req)
        .await
        .map_err(|e| anyhow!("Ollama unreachable at {tags_url}: {e}"))?;
    if !status.is_success() {
        return Err(anyhow!("Ollama /api/tags HTTP {}", status.as_u16()));
    }
    parse_ollama_models_json(&text)
}

/// Query local/remote Ollama (`GET /api/tags`) for all installed models.
pub async fn fetch_ollama_models(endpoint: &str) -> Result<Vec<String>> {
    fetch_ollama_models_with_transport(endpoint, send_http_request).await
}

#[cfg(test)]
mod tests {
    use super::{
        AiProvider, AiRequestConfig, build_ai_request_body, build_schema_only_context,
        extract_sql_from_reply, fetch_ollama_models, fetch_ollama_models_with_transport,
        generate_sql_with_ai, generate_sql_with_transport, ollama_tags_url, parse_ai_reply_json,
        parse_ollama_models_json,
    };
    use http_body_util::BodyExt as _;
    use hyper::{Method, StatusCode};
    use opengrip_core::{ColumnInfo, EngineKind, SchemaInfo, TableInfo, TableKind};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::{TcpListener, TcpStream};

    fn make_column(name: &str, data_type: &str, is_pk: bool) -> ColumnInfo {
        ColumnInfo {
            name: name.to_string(),
            data_type: data_type.to_string(),
            nullable: !is_pk,
            is_primary_key: is_pk,
            default_value: None,
            comment: None,
        }
    }

    fn make_table(name: &str, cols: Vec<ColumnInfo>) -> TableInfo {
        TableInfo {
            schema: "public".to_string(),
            name: name.to_string(),
            kind: TableKind::Table,
            columns: cols,
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
        }
    }

    /// Spawn a one-shot HTTP/1.1 mock server on localhost returning `(status, body)`.
    /// Returns `(base_url, captured_request_rx)` or `None` if loopback bind is disallowed.
    async fn spawn_mock_http(
        status: &'static str,
        body: String,
    ) -> Option<(String, tokio::sync::oneshot::Receiver<String>)> {
        let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
        let addr = listener.local_addr().ok()?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    req_buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none()
                        && let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&req_buf[..pos]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && req_buf.len() >= end + content_len
                    {
                        break;
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&req_buf).to_string());
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        Some((format!("http://{addr}"), rx))
    }

    #[test]
    fn ai_provider_metadata_and_roundtrips() {
        assert_eq!(AiProvider::default(), AiProvider::Ollama);
        assert_eq!(AiProvider::Ollama.id(), "ollama");
        assert_eq!(AiProvider::OpenAiCompatible.id(), "openai");
        assert_eq!(AiProvider::from_id("openai"), AiProvider::OpenAiCompatible);
        assert_eq!(AiProvider::from_id("ollama"), AiProvider::Ollama);
        assert_eq!(AiProvider::from_id("anything-else"), AiProvider::Ollama);

        assert!(AiProvider::Ollama.label().contains("Ollama"));
        assert!(AiProvider::OpenAiCompatible.label().contains("OpenAI"));
        assert!(AiProvider::Ollama.default_endpoint().contains("11434"));
        assert!(
            AiProvider::OpenAiCompatible
                .default_endpoint()
                .contains("chat/completions")
        );
        assert!(!AiProvider::Ollama.default_model().is_empty());
        assert!(!AiProvider::OpenAiCompatible.default_model().is_empty());
    }

    #[test]
    fn derives_ollama_tags_url_and_parses_models_json() {
        assert_eq!(
            ollama_tags_url("http://localhost:11434/api/generate"),
            "http://localhost:11434/api/tags"
        );
        assert_eq!(
            ollama_tags_url("http://localhost:11434/api/chat"),
            "http://localhost:11434/api/tags"
        );
        assert_eq!(
            ollama_tags_url("http://localhost:11434/api"),
            "http://localhost:11434/api/tags"
        );
        assert_eq!(
            ollama_tags_url("http://127.0.0.1:11434/"),
            "http://127.0.0.1:11434/api/tags"
        );
        assert_eq!(
            ollama_tags_url("http://127.0.0.1:11434"),
            "http://127.0.0.1:11434/api/tags"
        );
        assert_eq!(ollama_tags_url("   "), "http://localhost:11434/api/tags");

        // Supports both `name` and fallback `model`, trims whitespace, skips empty, deduplicates & sorts
        let parsed = parse_ollama_models_json(
            r#"{"models":[{"name":"llama3.2:latest"},{"model":"  qwen2.5-coder:7b  "},{"name":"llama3.2:latest"},{"name":"   "}]}"#,
        )
        .unwrap();
        assert_eq!(parsed, vec!["llama3.2:latest", "qwen2.5-coder:7b"]);

        // Missing `models` array returns empty list
        assert!(parse_ollama_models_json(r#"{}"#).unwrap().is_empty());

        // Malformed JSON errors
        assert!(parse_ollama_models_json("not json").is_err());
    }

    #[test]
    fn builds_schema_context_with_truncation_and_unwraps_sql_fence() {
        let schemas = vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![make_table(
                "orders",
                vec![
                    make_column("id", "bigint", true),
                    make_column("total", "numeric", false),
                ],
            )]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let ctx = build_schema_only_context(EngineKind::Postgres, &schemas);
        assert!(ctx.contains("Database engine: PostgreSQL"));
        assert!(ctx.contains("public.orders (id bigint PK, total numeric)"));

        // > 24 columns truncated to 24
        let many_cols: Vec<ColumnInfo> = (0..30)
            .map(|i| make_column(&format!("col_{i:02}"), "int", i == 0))
            .collect();
        let wide_schemas = vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![make_table("wide", many_cols)].into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let wide_ctx = build_schema_only_context(EngineKind::Sqlite, &wide_schemas);
        assert!(wide_ctx.contains("col_23 int"));
        assert!(!wide_ctx.contains("col_24"));

        // > 60 tables truncated with omission marker
        let many_tables: Vec<TableInfo> = (0..65)
            .map(|i| make_table(&format!("t_{i:02}"), vec![make_column("id", "int", true)]))
            .collect();
        let big_schemas = vec![SchemaInfo {
            name: "public".to_string(),
            tables: many_tables.into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let big_ctx = build_schema_only_context(EngineKind::Postgres, &big_schemas);
        assert!(big_ctx.contains("t_59"));
        assert!(!big_ctx.contains("t_60"));
        assert!(big_ctx.contains("... (additional tables omitted)"));

        // Fence extraction variants
        assert_eq!(
            extract_sql_from_reply("Here you go:\n```sql\nSELECT * FROM public.orders;\n```"),
            "SELECT * FROM public.orders;"
        );
        assert_eq!(extract_sql_from_reply("```\nSELECT 1;\n```"), "SELECT 1;");
        assert_eq!(
            extract_sql_from_reply("```sql\nSELECT 1; -- unclosed"),
            "```sql\nSELECT 1; -- unclosed"
        );
        assert_eq!(extract_sql_from_reply("  SELECT 42;  "), "SELECT 42;");
    }

    #[test]
    fn builds_request_bodies_and_parses_provider_replies() {
        let ollama_cfg = AiRequestConfig {
            provider: AiProvider::Ollama,
            endpoint: "http://localhost:11434/api/generate".into(),
            model: "qwen2.5-coder:7b".into(),
            api_key: None,
        };
        let ollama_body = build_ai_request_body(&ollama_cfg, "sys", "usr");
        assert_eq!(ollama_body["model"], "qwen2.5-coder:7b");
        assert_eq!(ollama_body["system"], "sys");
        assert_eq!(ollama_body["prompt"], "usr");
        assert_eq!(ollama_body["stream"], false);

        let openai_cfg = AiRequestConfig {
            provider: AiProvider::OpenAiCompatible,
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            model: "gpt-4o-mini".into(),
            api_key: Some("sk-test".into()),
        };
        let openai_body = build_ai_request_body(&openai_cfg, "sys", "usr");
        assert_eq!(openai_body["model"], "gpt-4o-mini");
        assert_eq!(openai_body["messages"][0]["role"], "system");
        assert_eq!(openai_body["messages"][1]["content"], "usr");

        assert_eq!(
            parse_ai_reply_json(AiProvider::Ollama, r#"{"response":"SELECT 1;"}"#).unwrap(),
            "SELECT 1;"
        );
        assert!(parse_ai_reply_json(AiProvider::Ollama, r#"{}"#).is_err());
        assert!(parse_ai_reply_json(AiProvider::Ollama, "bad-json").is_err());

        assert_eq!(
            parse_ai_reply_json(
                AiProvider::OpenAiCompatible,
                r#"{"choices":[{"message":{"content":"SELECT 2;"}}]}"#
            )
            .unwrap(),
            "SELECT 2;"
        );
        assert!(parse_ai_reply_json(AiProvider::OpenAiCompatible, r#"{"choices":[]}"#).is_err());
    }

    #[test]
    fn generate_sql_and_fetch_models_with_mock_transport() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");

        rt.block_on(async {
            // Empty endpoint errors immediately without invoking transport
            let empty_cfg = AiRequestConfig {
                provider: AiProvider::Ollama,
                endpoint: "   ".into(),
                model: "m".into(),
                api_key: None,
            };
            let err = generate_sql_with_transport(
                &empty_cfg,
                EngineKind::Sqlite,
                &[],
                "",
                "count rows",
                |_| async { unreachable!("transport must not be called") },
            )
            .await
            .unwrap_err();
            assert!(err.to_string().contains("empty"));

            // 1. Ollama success: verifies POST, JSON body with current SQL, no Authorization header for whitespace key
            let ollama_cfg = AiRequestConfig {
                provider: AiProvider::Ollama,
                endpoint: "http://localhost:11434/api/generate".into(),
                model: "qwen2.5-coder:7b".into(),
                api_key: Some("   ".into()),
            };
            let reply = generate_sql_with_transport(
                &ollama_cfg,
                EngineKind::Postgres,
                &[],
                "SELECT * FROM users;",
                "count active users",
                |req| async move {
                    assert_eq!(req.method(), Method::POST);
                    assert_eq!(req.uri(), "http://localhost:11434/api/generate");
                    assert!(req.headers().get("authorization").is_none());
                    let bytes = req.into_body().collect().await.unwrap().to_bytes();
                    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(body["model"], "qwen2.5-coder:7b");
                    assert_eq!(body["stream"], false);
                    assert!(
                        body["prompt"]
                            .as_str()
                            .unwrap()
                            .contains("Current editor SQL:\nSELECT * FROM users;")
                    );
                    Ok((
                        StatusCode::OK,
                        r#"{"response":"```sql\nSELECT 1;\n```"}"#.to_string(),
                    ))
                },
            )
            .await
            .expect("ollama reply");
            assert_eq!(extract_sql_from_reply(&reply), "SELECT 1;");

            // 2. OpenAI-compatible success with Bearer token
            let openai_cfg = AiRequestConfig {
                provider: AiProvider::OpenAiCompatible,
                endpoint: "https://api.openai.com/v1/chat/completions".into(),
                model: "gpt-4o-mini".into(),
                api_key: Some(" sk-secret-123 ".into()),
            };
            let reply = generate_sql_with_transport(
                &openai_cfg,
                EngineKind::Postgres,
                &[],
                "",
                "list users",
                |req| async move {
                    assert_eq!(
                        req.headers()
                            .get("authorization")
                            .and_then(|v| v.to_str().ok()),
                        Some("Bearer sk-secret-123")
                    );
                    let bytes = req.into_body().collect().await.unwrap().to_bytes();
                    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(body["model"], "gpt-4o-mini");
                    assert!(
                        !body["messages"][1]["content"]
                            .as_str()
                            .unwrap()
                            .contains("Current editor SQL:")
                    );
                    Ok((
                        StatusCode::OK,
                        r#"{"choices":[{"message":{"content":"SELECT 2;"}}]}"#.to_string(),
                    ))
                },
            )
            .await
            .expect("openai reply");
            assert_eq!(reply, "SELECT 2;");

            // 3. HTTP error propagation & transport failure
            let err = generate_sql_with_transport(
                &openai_cfg,
                EngineKind::Postgres,
                &[],
                "",
                "hi",
                |_| async {
                    Ok((
                        StatusCode::UNAUTHORIZED,
                        r#"{"error":"bad key"}"#.to_string(),
                    ))
                },
            )
            .await
            .unwrap_err();
            assert!(err.to_string().contains("401"));

            let err = generate_sql_with_transport(
                &openai_cfg,
                EngineKind::Postgres,
                &[],
                "",
                "hi",
                |_| async { Err(anyhow::anyhow!("connection reset")) },
            )
            .await
            .unwrap_err();
            assert!(err.to_string().contains("connection reset"));

            // 4. fetch_ollama_models_with_transport: 200 OK, HTTP 500, and transport error
            let models = fetch_ollama_models_with_transport(
                "http://localhost:11434/api/generate",
                |req| async move {
                    assert_eq!(req.method(), Method::GET);
                    assert_eq!(req.uri(), "http://localhost:11434/api/tags");
                    Ok((
                        StatusCode::OK,
                        r#"{"models":[{"name":"b-model"},{"name":"a-model"}]}"#.to_string(),
                    ))
                },
            )
            .await
            .expect("models");
            assert_eq!(models, vec!["a-model", "b-model"]);

            let err = fetch_ollama_models_with_transport("http://localhost:11434", |_| async {
                Ok((StatusCode::INTERNAL_SERVER_ERROR, "boom".to_string()))
            })
            .await
            .unwrap_err();
            assert!(err.to_string().contains("500"));

            let err = fetch_ollama_models_with_transport("http://localhost:11434", |_| async {
                Err(anyhow::anyhow!("refused"))
            })
            .await
            .unwrap_err();
            assert!(err.to_string().contains("unreachable"));
        });
    }

    #[test]
    fn generate_sql_and_fetch_models_against_local_mock_server() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");

        rt.block_on(async {
            // Probe whether loopback TCP connect is permitted in the current environment
            let Ok(probe_listener) = TcpListener::bind("127.0.0.1:0").await else {
                return;
            };
            let Ok(probe_addr) = probe_listener.local_addr() else {
                return;
            };
            if TcpStream::connect(probe_addr).await.is_err() {
                // Restricted sandbox disallows outbound loopback TCP; covered by mock transport test.
                return;
            }
            drop(probe_listener);

            // 1. Ollama success over real HTTP/1.1 loopback
            let (ollama_base, ollama_rx) =
                spawn_mock_http("200 OK", r#"{"response":"```sql\nSELECT 1;\n```"}"#.into())
                    .await
                    .unwrap();
            let cfg = AiRequestConfig {
                provider: AiProvider::Ollama,
                endpoint: format!("{ollama_base}/api/generate"),
                model: "qwen2.5-coder:7b".into(),
                api_key: None,
            };
            let reply = generate_sql_with_ai(&cfg, EngineKind::Postgres, &[], "", "count rows")
                .await
                .expect("ollama reply");
            assert_eq!(extract_sql_from_reply(&reply), "SELECT 1;");
            let raw_req = ollama_rx.await.unwrap();
            assert!(raw_req.contains("POST /api/generate"));

            // 2. fetch_ollama_models over real HTTP/1.1 loopback
            let (tags_base, tags_rx) = spawn_mock_http(
                "200 OK",
                r#"{"models":[{"name":"b-model"},{"name":"a-model"}]}"#.into(),
            )
            .await
            .unwrap();
            let models = fetch_ollama_models(&format!("{tags_base}/api/generate"))
                .await
                .expect("models");
            assert_eq!(models, vec!["a-model", "b-model"]);
            let req = tags_rx.await.unwrap();
            assert!(req.starts_with("GET /api/tags "));
        });
    }
}

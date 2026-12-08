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

/// Send an opt-in schema-only SQL generation request to a local Ollama or OpenAI-compatible API.
pub async fn generate_sql_with_ai(
    cfg: &AiRequestConfig,
    engine: EngineKind,
    schemas: &[SchemaInfo],
    current_sql: &str,
    user_prompt: &str,
) -> Result<String> {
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

    let body_json = match cfg.provider {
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
    };

    let https = HttpsConnectorBuilder::new()
        .with_native_roots()
        .map_err(|e| anyhow!("TLS root error: {e}"))?
        .https_or_http()
        .enable_http1()
        .build();
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build(https);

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

    let resp = client
        .request(req)
        .await
        .map_err(|e| anyhow!("AI endpoint request failed ({endpoint}): {e}"))?;
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| anyhow!("Failed reading AI response: {e}"))?
        .to_bytes();
    let text = String::from_utf8_lossy(&raw).to_string();
    if !status.is_success() {
        return Err(anyhow!(
            "AI API HTTP {}: {}",
            status.as_u16(),
            text.chars().take(300).collect::<String>()
        ));
    }

    let val: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| anyhow!("Invalid JSON from AI endpoint: {e}"))?;

    let reply = match cfg.provider {
        AiProvider::Ollama => val
            .get("response")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Ollama response missing 'response' field"))?
            .to_string(),
        AiProvider::OpenAiCompatible => val
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                anyhow!("OpenAI-compatible response missing choices[0].message.content")
            })?
            .to_string(),
    };

    Ok(reply)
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

/// Query local/remote Ollama (`GET /api/tags`) for all installed models.
pub async fn fetch_ollama_models(endpoint: &str) -> Result<Vec<String>> {
    let tags_url = ollama_tags_url(endpoint);
    let https = HttpsConnectorBuilder::new()
        .with_native_roots()
        .map_err(|e| anyhow!("TLS root error: {e}"))?
        .https_or_http()
        .enable_http1()
        .build();
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build(https);

    let req = Request::builder()
        .method(Method::GET)
        .uri(&tags_url)
        .body(Full::new(Bytes::new()))
        .map_err(|e| anyhow!("Failed to build Ollama tags request: {e}"))?;

    let resp = client
        .request(req)
        .await
        .map_err(|e| anyhow!("Ollama unreachable at {tags_url}: {e}"))?;
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| anyhow!("Failed reading Ollama tags response: {e}"))?
        .to_bytes();
    let text = String::from_utf8_lossy(&raw).to_string();
    if !status.is_success() {
        return Err(anyhow!("Ollama /api/tags HTTP {}", status.as_u16()));
    }
    parse_ollama_models_json(&text)
}

#[cfg(test)]
mod tests {
    use super::{
        build_schema_only_context, extract_sql_from_reply, ollama_tags_url,
        parse_ollama_models_json,
    };
    use opengrip_core::{ColumnInfo, EngineKind, SchemaInfo, TableInfo, TableKind};

    #[test]
    fn derives_ollama_tags_url_and_parses_models_json() {
        assert_eq!(
            ollama_tags_url("http://localhost:11434/api/generate"),
            "http://localhost:11434/api/tags"
        );
        assert_eq!(
            ollama_tags_url("http://127.0.0.1:11434/"),
            "http://127.0.0.1:11434/api/tags"
        );
        let parsed = parse_ollama_models_json(
            r#"{"models":[{"name":"llama3.2:latest"},{"name":"qwen2.5-coder:7b"},{"name":"llama3.2:latest"}]}"#,
        )
        .unwrap();
        assert_eq!(parsed, vec!["llama3.2:latest", "qwen2.5-coder:7b"]);
    }

    #[test]
    fn builds_schema_context_and_unwraps_sql_fence() {
        let schemas = vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![TableInfo {
                schema: "public".to_string(),
                name: "orders".to_string(),
                kind: TableKind::Table,
                columns: vec![ColumnInfo {
                    name: "id".to_string(),
                    data_type: "bigint".to_string(),
                    nullable: false,
                    is_primary_key: true,
                    default_value: None,
                    comment: None,
                }],
                foreign_keys: vec![],
                indexes: vec![],
                triggers: vec![],
                row_estimate: None,
                comment: None,
            }]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let ctx = build_schema_only_context(EngineKind::Postgres, &schemas);
        assert!(ctx.contains("public.orders"));
        assert!(ctx.contains("id bigint PK"));

        let extracted =
            extract_sql_from_reply("Here you go:\n```sql\nSELECT * FROM public.orders;\n```");
        assert_eq!(extracted, "SELECT * FROM public.orders;");
    }
}

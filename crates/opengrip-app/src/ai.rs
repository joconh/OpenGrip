use anyhow::{Result, anyhow};
use http_body_util::{BodyExt as _, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use opengrip_core::{EngineKind, SchemaInfo};
use opengrip_sql::{PlanNode, QueryPlan};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AiProvider {
    #[default]
    Ollama,
    OpenAiCompatible,
    Anthropic,
}

impl AiProvider {
    pub fn id(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::OpenAiCompatible => "openai",
            Self::Anthropic => "anthropic",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s {
            "openai" => Self::OpenAiCompatible,
            "anthropic" | "claude" => Self::Anthropic,
            _ => Self::Ollama,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ollama => "Local Ollama",
            Self::OpenAiCompatible => "OpenAI-Compatible (BYO Key)",
            Self::Anthropic => "Anthropic Claude (BYO Key)",
        }
    }

    pub fn default_endpoint(self) -> &'static str {
        match self {
            Self::Ollama => "http://localhost:11434/api/generate",
            Self::OpenAiCompatible => "https://api.openai.com/v1/chat/completions",
            Self::Anthropic => "https://api.anthropic.com/v1/messages",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::Ollama => "qwen2.5-coder:7b",
            Self::OpenAiCompatible => "gpt-4o-mini",
            Self::Anthropic => "claude-sonnet-4-20250514",
        }
    }

    pub fn needs_api_key(self) -> bool {
        matches!(self, Self::OpenAiCompatible | Self::Anthropic)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiRole {
    User,
    Assistant,
}

impl AiRole {
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiChatMessage {
    pub role: AiRole,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlDiffLineKind {
    Same,
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlDiffLine {
    pub kind: SqlDiffLineKind,
    pub text: String,
}

/// Compute a minimal line-by-line LCS diff between `before` and `after` for inline AI preview.
pub fn compute_sql_line_diff(before: &str, after: &str) -> Vec<SqlDiffLine> {
    let a: Vec<&str> = if before.trim().is_empty() {
        Vec::new()
    } else {
        before.lines().collect()
    };
    let b: Vec<&str> = if after.trim().is_empty() {
        Vec::new()
    } else {
        after.lines().collect()
    };

    let n = a.len();
    let m = b.len();
    // Guard against pathological huge diffs (> 400 lines each) with a fast fallback.
    if n * m > 160_000 {
        let mut out = Vec::with_capacity(n + m);
        for line in a {
            out.push(SqlDiffLine {
                kind: SqlDiffLineKind::Removed,
                text: line.to_string(),
            });
        }
        for line in b {
            out.push(SqlDiffLine {
                kind: SqlDiffLineKind::Added,
                text: line.to_string(),
            });
        }
        return out;
    }

    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut out = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(SqlDiffLine {
                kind: SqlDiffLineKind::Same,
                text: a[i].to_string(),
            });
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            out.push(SqlDiffLine {
                kind: SqlDiffLineKind::Removed,
                text: a[i].to_string(),
            });
            i += 1;
        } else {
            out.push(SqlDiffLine {
                kind: SqlDiffLineKind::Added,
                text: b[j].to_string(),
            });
            j += 1;
        }
    }
    while i < n {
        out.push(SqlDiffLine {
            kind: SqlDiffLineKind::Removed,
            text: a[i].to_string(),
        });
        i += 1;
    }
    while j < m {
        out.push(SqlDiffLine {
            kind: SqlDiffLineKind::Added,
            text: b[j].to_string(),
        });
        j += 1;
    }
    out
}

/// Build a schema-only contextual prompt asking the AI to fix a failing SQL query.
pub fn build_fix_error_prompt(sql: &str, error_message: &str) -> String {
    let mut prompt = String::from(
        "Fix the SQL error below. Explain the root cause briefly in one line and return the corrected SQL inside a single ```sql code block.",
    );
    prompt.push_str(&format!("\n\nError message:\n{}", error_message.trim()));
    if !sql.trim().is_empty() {
        prompt.push_str(&format!("\n\nFailing SQL:\n```sql\n{}\n```", sql.trim()));
    }
    prompt
}

fn format_plan_node_lines(node: &PlanNode, depth: usize, out: &mut String, count: &mut usize) {
    if *count >= 40 {
        return;
    }
    *count += 1;
    let indent = "  ".repeat(depth);
    let rel = node
        .relation
        .as_deref()
        .map(|r| format!(" on {r}"))
        .unwrap_or_default();
    let time = node
        .actual_time_ms
        .map(|t| format!(" · time={t:.2}ms"))
        .unwrap_or_default();
    let cost = node
        .total_cost
        .map(|c| format!(" · cost={c:.1}"))
        .unwrap_or_default();
    let rows = match (node.plan_rows, node.actual_rows) {
        (Some(p), Some(a)) => format!(" · rows={a:.0} (est {p:.0})"),
        (Some(p), None) => format!(" · est_rows={p:.0}"),
        (None, Some(a)) => format!(" · rows={a:.0}"),
        (None, None) => String::new(),
    };
    let flag = if node.is_bottleneck {
        " [BOTTLENECK]"
    } else {
        ""
    };
    out.push_str(&format!(
        "{indent}- {}{rel}{time}{cost}{rows}{flag}\n",
        node.node_type
    ));
    for child in &node.children {
        format_plan_node_lines(child, depth + 1, out, count);
    }
}

/// Build a schema-only contextual prompt asking the AI to explain & optimize an `EXPLAIN ANALYZE` plan.
pub fn build_explain_plan_prompt(sql: &str, plan: &QueryPlan) -> String {
    let mut plan_summary = String::new();
    if let Some(ms) = plan.total_time_ms {
        plan_summary.push_str(&format!("Total execution time: {ms:.2} ms\n"));
    }
    let bottlenecks = plan.bottleneck_count();
    if bottlenecks > 0 {
        plan_summary.push_str(&format!("Detected bottlenecks: {bottlenecks}\n"));
    }
    let mut node_count = 0usize;
    for root in &plan.roots {
        format_plan_node_lines(root, 0, &mut plan_summary, &mut node_count);
    }
    if plan_summary.trim().is_empty() && !plan.raw_text.trim().is_empty() {
        let truncated: String = plan.raw_text.chars().take(1800).collect();
        plan_summary.push_str(&truncated);
    }

    let query_text = if sql.trim().is_empty() {
        plan.sql.trim()
    } else {
        sql.trim()
    };

    format!(
        "Analyze this {} execution plan, identify the primary bottlenecks, and suggest concrete query rewrites or indexes. If you rewrite the query, include the optimized SQL inside a single ```sql code block.\n\nQuery:\n```sql\n{query_text}\n```\n\nExecution plan:\n{plan_summary}",
        plan.engine.display_name()
    )
}

#[derive(Debug, Clone)]
pub struct AiRequestConfig {
    pub provider: AiProvider,
    pub endpoint: String,
    pub model: String,
    pub api_key: Option<String>,
}

/// Build a compact, schema-only context string (table + column names only; NEVER sends row data).
#[cfg(test)]
pub fn build_schema_only_context(engine: EngineKind, schemas: &[SchemaInfo]) -> String {
    build_schema_context_ranked(engine, schemas, "", None)
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let before_ok =
            idx == 0 || !(bytes[idx - 1].is_ascii_alphanumeric() || bytes[idx - 1] == b'_');
        let after_ok =
            end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if before_ok && after_ok {
            return true;
        }
        start = idx + needle.len().max(1);
    }
    false
}

/// Extract `@table` or `@schema.table` mentions from a prompt, ignoring emails like `foo@bar.com`.
pub fn extract_table_mentions(prompt: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = prompt.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let prev_ok = i == 0
            || bytes[i - 1].is_ascii_whitespace()
            || matches!(bytes[i - 1], b'(' | b'[' | b',' | b';');
        if bytes[i] == b'@' && prev_ok {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'.'))
            {
                end += 1;
            }
            let tok = prompt[start..end].trim_end_matches('.');
            if !tok.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(tok)) {
                out.push(tok.to_string());
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// If the prompt ends inside an `@mention` token, return the query fragment after `@`.
pub fn active_at_mention_query(prompt: &str) -> Option<String> {
    let bytes = prompt.as_bytes();
    let mut end = bytes.len();
    while end > 0
        && (bytes[end - 1].is_ascii_alphanumeric() || matches!(bytes[end - 1], b'_' | b'.'))
    {
        end -= 1;
    }
    if end == 0 || bytes[end - 1] != b'@' {
        return None;
    }
    let at_pos = end - 1;
    let prev_ok = at_pos == 0 || bytes[at_pos - 1].is_ascii_whitespace();
    if !prev_ok {
        return None;
    }
    Some(prompt[end..].to_string())
}

/// Build a relevance-ranked schema-only context including FK relationships and view badges
/// so prompts referencing specific tables always keep them inside the 60-table context window.
#[cfg(test)]
pub fn build_schema_context_ranked(
    engine: EngineKind,
    schemas: &[SchemaInfo],
    prompt_hint: &str,
    active_table: Option<&str>,
) -> String {
    build_schema_context_ranked_with_pins(engine, schemas, prompt_hint, active_table, &[])
}

/// Like [`build_schema_context_ranked`], with explicitly pinned `@table` names ranked highest (+200).
pub fn build_schema_context_ranked_with_pins(
    engine: EngineKind,
    schemas: &[SchemaInfo],
    prompt_hint: &str,
    active_table: Option<&str>,
    pinned_tables: &[String],
) -> String {
    let mut out = format!("Database engine: {}\nSchema:\n", engine.display_name());
    let hint_lower = prompt_hint.to_ascii_lowercase();
    let active_lower = active_table.map(str::to_ascii_lowercase);
    let pins_lower: Vec<String> = pinned_tables
        .iter()
        .map(|s| s.trim_start_matches('@').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut all_tables: Vec<(usize, &opengrip_core::TableInfo)> = schemas
        .iter()
        .flat_map(|s| s.tables.iter())
        .map(|t| {
            let mut score = 0usize;
            let q = t.qualified_name().to_ascii_lowercase();
            let n = t.name.to_ascii_lowercase();
            if pins_lower.iter().any(|p| p == &q || p == &n) {
                score += 200;
            }
            if active_lower.as_deref() == Some(q.as_str())
                || active_lower.as_deref() == Some(n.as_str())
            {
                score += 100;
            }
            if !hint_lower.is_empty() {
                if contains_word(&hint_lower, &q) || contains_word(&hint_lower, &n) {
                    score += 50;
                }
                for col in &t.columns {
                    if col.name.len() >= 3
                        && contains_word(&hint_lower, &col.name.to_ascii_lowercase())
                    {
                        score += 5;
                    }
                }
            }
            (score, t)
        })
        .collect();
    if !hint_lower.is_empty() || active_lower.is_some() || !pins_lower.is_empty() {
        all_tables.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    }
    for (idx, (_, table)) in all_tables.iter().enumerate() {
        if idx >= 60 {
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
        let kind_tag = match table.kind {
            opengrip_core::TableKind::View => " [VIEW]",
            opengrip_core::TableKind::MaterializedView => " [MVIEW]",
            opengrip_core::TableKind::Table => "",
        };
        let fk_suffix = if table.foreign_keys.is_empty() {
            String::new()
        } else {
            let fks: Vec<String> = table
                .foreign_keys
                .iter()
                .take(6)
                .map(|fk| format!("{}->{}.{}", fk.column, fk.target_table, fk.target_column))
                .collect();
            format!(" | FK: {}", fks.join(", "))
        };
        out.push_str(&format!(
            "- {}{} ({}){}\n",
            table.qualified_name(),
            kind_tag,
            cols.join(", "),
            fk_suffix
        ));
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
    build_ai_request_body_for_chat(cfg, system_prompt, &[], full_user, false)
}

fn build_ai_request_body_for_chat(
    cfg: &AiRequestConfig,
    system_prompt: &str,
    history: &[AiChatMessage],
    full_user: &str,
    stream: bool,
) -> serde_json::Value {
    match cfg.provider {
        AiProvider::Ollama => {
            if cfg.endpoint.trim_end_matches('/').ends_with("/api/chat") {
                let mut messages = vec![serde_json::json!({
                    "role": "system",
                    "content": system_prompt
                })];
                for msg in history {
                    messages.push(serde_json::json!({
                        "role": msg.role.as_api_str(),
                        "content": msg.content
                    }));
                }
                messages.push(serde_json::json!({
                    "role": "user",
                    "content": full_user
                }));
                serde_json::json!({
                    "model": cfg.model,
                    "messages": messages,
                    "stream": stream
                })
            } else {
                let mut prompt = String::new();
                if !history.is_empty() {
                    prompt.push_str("Previous conversation:\n");
                    for msg in history {
                        let speaker = match msg.role {
                            AiRole::User => "User",
                            AiRole::Assistant => "Assistant",
                        };
                        prompt.push_str(&format!("{speaker}: {}\n\n", msg.content.trim()));
                    }
                }
                prompt.push_str(full_user);
                serde_json::json!({
                    "model": cfg.model,
                    "system": system_prompt,
                    "prompt": prompt,
                    "stream": stream
                })
            }
        }
        AiProvider::OpenAiCompatible => {
            let mut messages = vec![serde_json::json!({
                "role": "system",
                "content": system_prompt
            })];
            for msg in history {
                messages.push(serde_json::json!({
                    "role": msg.role.as_api_str(),
                    "content": msg.content
                }));
            }
            messages.push(serde_json::json!({
                "role": "user",
                "content": full_user
            }));
            serde_json::json!({
                "model": cfg.model,
                "temperature": 0.1,
                "stream": stream,
                "messages": messages
            })
        }
        AiProvider::Anthropic => {
            let mut messages = Vec::with_capacity(history.len() + 1);
            for msg in history {
                messages.push(serde_json::json!({
                    "role": msg.role.as_api_str(),
                    "content": msg.content
                }));
            }
            messages.push(serde_json::json!({
                "role": "user",
                "content": full_user
            }));
            serde_json::json!({
                "model": cfg.model,
                "max_tokens": 2048,
                "temperature": 0.1,
                "system": system_prompt,
                "stream": stream,
                "messages": messages
            })
        }
    }
}

fn parse_ai_reply_json(provider: AiProvider, text: &str) -> Result<String> {
    let val: serde_json::Value =
        serde_json::from_str(text).map_err(|e| anyhow!("Invalid JSON from AI endpoint: {e}"))?;

    match provider {
        AiProvider::Ollama => val
            .get("response")
            .or_else(|| val.pointer("/message/content"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Ollama response missing 'response' field"))
            .map(ToString::to_string),
        AiProvider::OpenAiCompatible => val
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("OpenAI-compatible response missing choices[0].message.content"))
            .map(ToString::to_string),
        AiProvider::Anthropic => {
            let parts: Vec<&str> = val
                .get("content")
                .and_then(|c| c.as_array())
                .into_iter()
                .flatten()
                .filter_map(|block| {
                    if block.get("type").and_then(|t| t.as_str()) == Some("text")
                        || block.get("text").is_some()
                    {
                        block.get("text").and_then(|t| t.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            if parts.is_empty() {
                Err(anyhow!("Anthropic response missing content[].text"))
            } else {
                Ok(parts.join(""))
            }
        }
    }
}

/// Extract an incremental text delta from a single NDJSON (Ollama) or SSE `data:` (OpenAI/Anthropic) line.
pub fn parse_stream_line(provider: AiProvider, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') || trimmed.starts_with("event:") {
        return None;
    }

    match provider {
        AiProvider::Ollama => {
            let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
            val.get("response")
                .or_else(|| val.pointer("/message/content"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        }
        AiProvider::OpenAiCompatible => {
            let payload = trimmed.strip_prefix("data:")?.trim();
            if payload == "[DONE]" || payload.is_empty() {
                return None;
            }
            let val: serde_json::Value = serde_json::from_str(payload).ok()?;
            val.pointer("/choices/0/delta/content")
                .or_else(|| val.pointer("/choices/0/message/content"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        }
        AiProvider::Anthropic => {
            let payload = trimmed.strip_prefix("data:")?.trim();
            if payload == "[DONE]" || payload.is_empty() {
                return None;
            }
            let val: serde_json::Value = serde_json::from_str(payload).ok()?;
            if val.get("type").and_then(|v| v.as_str()) == Some("content_block_delta") {
                val.pointer("/delta/text")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            } else {
                None
            }
        }
    }
}

fn build_ai_http_request(
    cfg: &AiRequestConfig,
    body_json: &serde_json::Value,
) -> Result<Request<Full<Bytes>>> {
    let endpoint = cfg.endpoint.trim();
    let mut req_builder = Request::builder()
        .method(Method::POST)
        .uri(endpoint)
        .header("content-type", "application/json");
    match cfg.provider {
        AiProvider::Anthropic => {
            req_builder = req_builder.header("anthropic-version", "2023-06-01");
            if let Some(key) = cfg.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
                req_builder = req_builder.header("x-api-key", key.trim());
            }
        }
        AiProvider::Ollama | AiProvider::OpenAiCompatible => {
            if let Some(key) = cfg.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
                req_builder = req_builder.header("authorization", format!("Bearer {}", key.trim()));
            }
        }
    }
    req_builder
        .body(Full::new(Bytes::from(body_json.to_string())))
        .map_err(|e| anyhow!("Failed to build AI HTTP request: {e}"))
}

async fn open_http_response(
    req: Request<Full<Bytes>>,
) -> Result<hyper::Response<hyper::body::Incoming>> {
    let is_plain_http = req.uri().scheme_str() == Some("http");
    if is_plain_http {
        let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build_http();
        client
            .request(req)
            .await
            .map_err(|e| anyhow!("HTTP request failed: {e}"))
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
            .map_err(|e| anyhow!("HTTPS request failed: {e}"))
    }
}

async fn send_http_request(req: Request<Full<Bytes>>) -> Result<(hyper::StatusCode, String)> {
    let resp = open_http_response(req).await?;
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

    let hint = format!("{user_prompt}\n{current_sql}");
    let mentions = extract_table_mentions(user_prompt);
    let schema_ctx = build_schema_context_ranked_with_pins(engine, schemas, &hint, None, &mentions);
    let system_prompt = "You are a concise SQL assistant inside OpenGrip. \
        Return valid, read-safe SQL matching the target database dialect. \
        Output SQL inside a single ```sql code block with a brief one-line explanation if helpful.";

    let mut full_user = format!("{schema_ctx}\nTask: {user_prompt}");
    if !current_sql.trim().is_empty() {
        full_user.push_str(&format!("\n\nCurrent editor SQL:\n{}", current_sql.trim()));
    }

    let body_json = build_ai_request_body(cfg, system_prompt, &full_user);
    let req = build_ai_http_request(cfg, &body_json)?;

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

/// Send an opt-in schema-only SQL generation request (single-shot).
#[allow(dead_code)]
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

/// Stream an opt-in schema-only multi-turn SQL chat request from Ollama, OpenAI-compatible,
/// or Anthropic Claude endpoints, invoking `on_delta` as tokens arrive and returning the full reply.
#[allow(clippy::too_many_arguments)]
pub async fn stream_sql_with_ai<F>(
    cfg: &AiRequestConfig,
    engine: EngineKind,
    schemas: &[SchemaInfo],
    current_sql: &str,
    history: &[AiChatMessage],
    user_prompt: &str,
    active_table: Option<&str>,
    pinned_tables: &[String],
    mut on_delta: F,
) -> Result<String>
where
    F: FnMut(&str) + Send,
{
    let endpoint = cfg.endpoint.trim();
    if endpoint.is_empty() {
        return Err(anyhow!("AI endpoint URL is empty"));
    }

    let mut all_pins = pinned_tables.to_vec();
    for m in extract_table_mentions(user_prompt) {
        if !all_pins.iter().any(|p| p.eq_ignore_ascii_case(&m)) {
            all_pins.push(m);
        }
    }
    let hint = format!("{user_prompt}\n{current_sql}");
    let schema_ctx =
        build_schema_context_ranked_with_pins(engine, schemas, &hint, active_table, &all_pins);
    let system_prompt = "You are a concise SQL assistant inside OpenGrip. \
        Return valid, read-safe SQL matching the target database dialect. \
        Output SQL inside a single ```sql code block with a brief explanation if helpful.";

    let mut full_user = format!("{schema_ctx}\nTask: {user_prompt}");
    if !current_sql.trim().is_empty() {
        full_user.push_str(&format!("\n\nCurrent editor SQL:\n{}", current_sql.trim()));
    }

    let body_json = build_ai_request_body_for_chat(cfg, system_prompt, history, &full_user, true);
    let req = build_ai_http_request(cfg, &body_json)?;
    let resp = open_http_response(req)
        .await
        .map_err(|e| anyhow!("AI endpoint request failed ({endpoint}): {e}"))?;
    let status = resp.status();

    if !status.is_success() {
        let raw = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| anyhow!("Failed reading AI error body: {e}"))?
            .to_bytes();
        let text = String::from_utf8_lossy(&raw);
        return Err(anyhow!(
            "AI API HTTP {}: {}",
            status.as_u16(),
            text.chars().take(300).collect::<String>()
        ));
    }

    let mut body = resp.into_body();
    let mut pending = String::new();
    let mut raw_all = String::new();
    let mut accumulated = String::new();

    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(|e| anyhow!("Failed reading AI stream frame: {e}"))?;
        if let Some(chunk) = frame.data_ref() {
            let text = String::from_utf8_lossy(chunk);
            raw_all.push_str(&text);
            pending.push_str(&text);

            while let Some(nl) = pending.find('\n') {
                let line = pending[..nl].to_string();
                pending.drain(..=nl);
                if let Some(delta) = parse_stream_line(cfg.provider, &line) {
                    accumulated.push_str(&delta);
                    on_delta(&delta);
                }
            }
        }
    }

    if !pending.trim().is_empty()
        && let Some(delta) = parse_stream_line(cfg.provider, &pending)
    {
        accumulated.push_str(&delta);
        on_delta(&delta);
    }

    // Graceful fallback if the server returned a single non-streaming JSON payload.
    if accumulated.is_empty()
        && !raw_all.trim().is_empty()
        && let Ok(full) = parse_ai_reply_json(cfg.provider, &raw_all)
    {
        on_delta(&full);
        return Ok(full);
    }

    if accumulated.is_empty() {
        return Err(anyhow!("AI stream finished without returning any text"));
    }

    Ok(accumulated)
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
        AiProvider, AiRequestConfig, active_at_mention_query, build_ai_request_body,
        build_schema_context_ranked, build_schema_context_ranked_with_pins,
        build_schema_only_context, extract_sql_from_reply, extract_table_mentions,
        fetch_ollama_models, fetch_ollama_models_with_transport, generate_sql_with_ai,
        generate_sql_with_transport, ollama_tags_url, parse_ai_reply_json,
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
            enum_values: Vec::new(),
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
            check_constraints: Vec::new(),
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

        // Ranked context promotes prompt-mentioned tables above the 60-table cutoff
        let ranked = build_schema_context_ranked(
            EngineKind::Postgres,
            &big_schemas,
            "count rows in t_64",
            Some("t_63"),
        );
        assert!(ranked.contains("public.t_63"));
        assert!(ranked.contains("public.t_64"));

        // Pinned @tables rank ahead of everything even with empty prompt hint
        let pinned = build_schema_context_ranked_with_pins(
            EngineKind::Postgres,
            &big_schemas,
            "a simple query",
            None,
            &["t_64".to_string()],
        );
        assert!(pinned.contains("public.t_64"));

        // Word-boundary matching prevents short table names from false-matching words
        let short_schemas = vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![
                TableInfo {
                    schema: "public".to_string(),
                    name: "a".to_string(),
                    kind: TableKind::Table,
                    columns: vec![],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "public".to_string(),
                    name: "orders".to_string(),
                    kind: TableKind::Table,
                    columns: vec![],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                },
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let boundary = build_schema_context_ranked_with_pins(
            EngineKind::Postgres,
            &short_schemas,
            "calculate total orders",
            None,
            &[],
        );
        assert!(boundary.find("public.orders").unwrap() < boundary.find("public.a ").unwrap());

        assert_eq!(
            extract_table_mentions("join @users and @public.orders; email foo@bar.com"),
            vec!["users".to_string(), "public.orders".to_string()]
        );
        assert_eq!(
            active_at_mention_query("show me @ord"),
            Some("ord".to_string())
        );
        assert_eq!(active_at_mention_query("email foo@bar"), None);
        assert_eq!(active_at_mention_query("show me @"), Some(String::new()));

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

    #[test]
    fn anthropic_provider_multi_turn_streaming_and_contextual_prompts() {
        use super::{
            AiChatMessage, AiRole, SqlDiffLineKind, build_ai_http_request,
            build_ai_request_body_for_chat, build_explain_plan_prompt, build_fix_error_prompt,
            compute_sql_line_diff, parse_stream_line,
        };
        use opengrip_sql::{PlanNode, QueryPlan};

        assert_eq!(AiProvider::Anthropic.id(), "anthropic");
        assert_eq!(AiProvider::from_id("anthropic"), AiProvider::Anthropic);
        assert_eq!(AiProvider::from_id("claude"), AiProvider::Anthropic);
        assert!(AiProvider::Anthropic.needs_api_key());
        assert!(!AiProvider::Ollama.needs_api_key());

        let cfg = AiRequestConfig {
            provider: AiProvider::Anthropic,
            endpoint: AiProvider::Anthropic.default_endpoint().into(),
            model: AiProvider::Anthropic.default_model().into(),
            api_key: Some("sk-ant-test".into()),
        };
        let history = vec![
            AiChatMessage {
                role: AiRole::User,
                content: "List users".into(),
            },
            AiChatMessage {
                role: AiRole::Assistant,
                content: "```sql\nSELECT * FROM users;\n```".into(),
            },
        ];
        let body = build_ai_request_body_for_chat(&cfg, "sys", &history, "Only active ones", true);
        assert_eq!(body["stream"], true);
        assert_eq!(body["system"], "sys");
        assert_eq!(body["messages"].as_array().unwrap().len(), 3);

        let req = build_ai_http_request(&cfg, &body).expect("anthropic req");
        assert_eq!(
            req.headers().get("x-api-key").and_then(|v| v.to_str().ok()),
            Some("sk-ant-test")
        );
        assert_eq!(
            req.headers()
                .get("anthropic-version")
                .and_then(|v| v.to_str().ok()),
            Some("2023-06-01")
        );

        // Non-streaming Anthropic JSON parsing
        let parsed = parse_ai_reply_json(
            AiProvider::Anthropic,
            r#"{"content":[{"type":"text","text":"SELECT 1;"}]}"#,
        )
        .unwrap();
        assert_eq!(parsed, "SELECT 1;");

        // Streaming parsers across all 3 providers
        assert_eq!(
            parse_stream_line(AiProvider::Ollama, r#"{"response":"SELECT ","done":false}"#),
            Some("SELECT ".to_string())
        );
        assert_eq!(
            parse_stream_line(
                AiProvider::OpenAiCompatible,
                r#"data: {"choices":[{"delta":{"content":"FROM users"}}]}"#
            ),
            Some("FROM users".to_string())
        );
        assert_eq!(
            parse_stream_line(AiProvider::OpenAiCompatible, "data: [DONE]"),
            None
        );
        assert_eq!(
            parse_stream_line(
                AiProvider::Anthropic,
                r#"data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"WHERE active"}}"#
            ),
            Some("WHERE active".to_string())
        );

        // Contextual prompts
        let fix_prompt = build_fix_error_prompt("SELCT * FROM users", "syntax error near SELCT");
        assert!(fix_prompt.contains("syntax error near SELCT"));
        assert!(fix_prompt.contains("SELCT * FROM users"));

        let plan = QueryPlan {
            engine: EngineKind::Postgres,
            sql: "SELECT * FROM orders WHERE status = 'open'".into(),
            total_time_ms: Some(42.5),
            roots: vec![PlanNode {
                node_type: "Seq Scan".into(),
                relation: Some("orders".into()),
                actual_time_ms: Some(41.2),
                startup_cost: Some(0.0),
                total_cost: Some(1250.0),
                plan_rows: Some(100.0),
                actual_rows: Some(50000.0),
                shared_hit_blocks: None,
                shared_read_blocks: None,
                detail: None,
                is_bottleneck: true,
                children: vec![],
            }],
            raw_text: String::new(),
            analyzed: false,
        };
        let explain_prompt = build_explain_plan_prompt("", &plan);
        assert!(explain_prompt.contains("Seq Scan on orders"));
        assert!(explain_prompt.contains("[BOTTLENECK]"));
        assert!(explain_prompt.contains("42.50 ms"));

        // Line diff preview
        let diff = compute_sql_line_diff(
            "SELECT *\nFROM users\nLIMIT 10;",
            "SELECT id, email\nFROM users\nWHERE active = true\nLIMIT 10;",
        );
        assert!(
            diff.iter()
                .any(|l| l.kind == SqlDiffLineKind::Removed && l.text == "SELECT *")
        );
        assert!(
            diff.iter()
                .any(|l| l.kind == SqlDiffLineKind::Added && l.text == "SELECT id, email")
        );
        assert!(
            diff.iter()
                .any(|l| l.kind == SqlDiffLineKind::Same && l.text == "FROM users")
        );
    }
}

use anyhow::Result;
use gpui_kit::component::input::{DocumentRangeSemanticTokensProvider, Rope};
use gpui_kit::*;
use lsp_types::{SemanticToken, SemanticTokenType, SemanticTokens, SemanticTokensLegend};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScratchLanguage {
    Sql,
    Json,
    Xml,
    Yaml,
    Toml,
    Markdown,
    Csv,
    JavaScript,
    TypeScript,
    Python,
    Bash,
    Rust,
    PlainText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScratchLanguageChoice {
    AutoDetect,
    Fixed(ScratchLanguage),
}

impl ScratchLanguage {
    pub const ALL: &'static [Self] = &[
        Self::Sql,
        Self::Json,
        Self::Xml,
        Self::Yaml,
        Self::Toml,
        Self::Markdown,
        Self::Csv,
        Self::JavaScript,
        Self::TypeScript,
        Self::Python,
        Self::Bash,
        Self::Rust,
        Self::PlainText,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Sql => "SQL",
            Self::Json => "JSON",
            Self::Xml => "XML",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::Markdown => "Markdown",
            Self::Csv => "CSV",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Python => "Python",
            Self::Bash => "Bash",
            Self::Rust => "Rust",
            Self::PlainText => "Plain Text",
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            Self::Sql => "sql",
            Self::Json => "json",
            Self::Xml => "xml",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Markdown => "md",
            Self::Csv => "csv",
            Self::JavaScript => "js",
            Self::TypeScript => "ts",
            Self::Python => "py",
            Self::Bash => "sh",
            Self::Rust => "rs",
            Self::PlainText => "txt",
        }
    }

    pub fn highlighter_name(&self) -> &'static str {
        match self {
            Self::Sql => "sql",
            Self::Json => "json",
            Self::Xml => "html",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Markdown => "markdown",
            Self::Csv => "text",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::Bash => "bash",
            Self::Rust => "rust",
            Self::PlainText => "text",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "sql" | "ddl" | "dml" => Some(Self::Sql),
            "json" | "jsonl" | "ndjson" | "jsonc" => Some(Self::Json),
            "xml" | "html" | "htm" | "svg" | "xhtml" => Some(Self::Xml),
            "yaml" | "yml" => Some(Self::Yaml),
            "toml" => Some(Self::Toml),
            "md" | "markdown" | "mdx" => Some(Self::Markdown),
            "csv" | "tsv" => Some(Self::Csv),
            "js" | "mjs" | "cjs" | "jsx" => Some(Self::JavaScript),
            "ts" | "mts" | "cts" | "tsx" => Some(Self::TypeScript),
            "py" | "pyw" => Some(Self::Python),
            "sh" | "bash" | "zsh" => Some(Self::Bash),
            "rs" => Some(Self::Rust),
            "txt" | "text" | "log" => Some(Self::PlainText),
            _ => None,
        }
    }
}

/// Detect the most likely scratch file language from its text content.
pub fn detect_scratch_language(content: &str) -> ScratchLanguage {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return ScratchLanguage::PlainText;
    }

    // 1. JSON (strict parse or unmistakable object/array prefix)
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
            return ScratchLanguage::Json;
        }
    }
    if (trimmed.starts_with("{\n") || trimmed.starts_with("{\"") || trimmed.starts_with("[{"))
        && trimmed.contains(':')
    {
        return ScratchLanguage::Json;
    }

    // 2. XML / HTML
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<?xml")
        || lower.starts_with("<!doctype")
        || (trimmed.starts_with('<')
            && trimmed.ends_with('>')
            && trimmed.contains("</")
            && !trimmed.starts_with("<-"))
    {
        return ScratchLanguage::Xml;
    }

    // 3. Shebang detection
    let first_line = trimmed.lines().next().unwrap_or("");
    if let Some(shebang) = first_line.strip_prefix("#!") {
        let sb = shebang.to_ascii_lowercase();
        if sb.contains("python") {
            return ScratchLanguage::Python;
        }
        if sb.contains("node") || sb.contains("deno") || sb.contains("bun") {
            return ScratchLanguage::JavaScript;
        }
        if sb.contains("bash") || sb.contains("zsh") || sb.contains("/sh") || sb.ends_with("sh") {
            return ScratchLanguage::Bash;
        }
    }

    // 4. SQL
    let upper = trimmed.to_ascii_uppercase();
    let has_sql_combo = (upper.starts_with("SELECT ") && upper.contains(" FROM "))
        || upper.starts_with("SELECT\n")
        || upper.starts_with("INSERT INTO ")
        || (upper.starts_with("UPDATE ") && upper.contains(" SET "))
        || upper.starts_with("DELETE FROM ")
        || upper.starts_with("CREATE TABLE ")
        || upper.starts_with("CREATE INDEX ")
        || upper.starts_with("CREATE VIEW ")
        || upper.starts_with("ALTER TABLE ")
        || upper.starts_with("DROP TABLE ")
        || upper.starts_with("TRUNCATE ")
        || (upper.starts_with("WITH ") && upper.contains(" AS ("))
        || upper.starts_with("EXPLAIN ")
        || (trimmed.starts_with("--")
            && (upper.contains("\nSELECT ")
                || upper.contains("\nINSERT INTO ")
                || upper.contains("\nWITH ")));
    if has_sql_combo {
        return ScratchLanguage::Sql;
    }

    // 5. Rust
    if trimmed.contains("fn main()")
        || (trimmed.contains("pub fn ") && trimmed.contains("->"))
        || trimmed.starts_with("use std::")
        || trimmed.contains("impl ") && trimmed.contains("fn ")
        || trimmed.contains("let mut ")
        || trimmed.contains("println!(")
    {
        return ScratchLanguage::Rust;
    }

    // 6. TypeScript (check before JavaScript)
    if trimmed.contains("interface ")
        || trimmed.contains("type ") && trimmed.contains(" = {")
        || trimmed.contains(": string")
        || trimmed.contains(": number")
        || trimmed.contains(": boolean")
        || (trimmed.contains("function ") && trimmed.contains("): "))
    {
        return ScratchLanguage::TypeScript;
    }

    // 7. JavaScript
    if trimmed.contains("console.log(")
        || trimmed.contains("const ") && trimmed.contains("=>")
        || trimmed.starts_with("import ") && trimmed.contains(" from ")
        || trimmed.starts_with("export default ")
        || trimmed.contains("function ") && trimmed.contains('{')
        || trimmed.contains("require(")
    {
        return ScratchLanguage::JavaScript;
    }

    // 8. Python
    if (trimmed.starts_with("def ") && trimmed.contains(':'))
        || (trimmed.starts_with("class ") && trimmed.contains(':'))
        || (trimmed.contains("\ndef ") && trimmed.contains(':'))
        || trimmed.starts_with("from ") && trimmed.contains(" import ")
        || trimmed.contains("if __name__ ==")
        || (trimmed.starts_with("import ") && !trimmed.contains(';'))
    {
        return ScratchLanguage::Python;
    }

    // 9. Bash
    if trimmed.starts_with("export ") && trimmed.contains('=')
        || trimmed.contains("echo ") && (trimmed.contains('$') || trimmed.contains('|'))
        || (trimmed.contains("if [") && trimmed.contains("fi"))
        || trimmed.contains("set -euo pipefail")
    {
        return ScratchLanguage::Bash;
    }

    // 10. TOML
    let lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let has_toml_header = lines.iter().any(|l| {
        l.starts_with('[') && l.ends_with(']') && !l.starts_with("[[ ") && !l.contains('(')
    });
    let has_toml_kv = lines.iter().any(|l| {
        l.split_once('=').is_some_and(|(k, v)| {
            let kt = k.trim();
            !kt.is_empty() && !kt.contains(' ') && !v.trim().is_empty()
        })
    });
    if has_toml_header && has_toml_kv {
        return ScratchLanguage::Toml;
    }

    // 11. YAML
    if first_line.trim() == "---" {
        return ScratchLanguage::Yaml;
    }
    let yaml_kv_lines = lines
        .iter()
        .filter(|l| {
            if let Some((k, _)) = l.split_once(':') {
                let kt = k.trim();
                !kt.is_empty()
                    && !kt.starts_with("http")
                    && !kt.contains(';')
                    && kt
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            } else {
                false
            }
        })
        .count();
    if yaml_kv_lines >= 2 && yaml_kv_lines * 2 >= lines.len() {
        return ScratchLanguage::Yaml;
    }

    // 12. Markdown
    let md_signals = trimmed
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            t.starts_with("# ")
                || t.starts_with("## ")
                || t.starts_with("### ")
                || t.starts_with("```")
                || (t.contains("](") && t.contains('['))
        })
        .count();
    if md_signals >= 1 && (trimmed.lines().count() >= 2 || trimmed.starts_with('#')) {
        return ScratchLanguage::Markdown;
    }

    // 13. CSV (at least 2 non-empty lines with matching comma counts >= 2 columns)
    if lines.len() >= 2 {
        let counts: Vec<usize> = lines.iter().take(10).map(|l| count_csv_commas(l)).collect();
        if counts[0] >= 1 && counts.iter().all(|&c| c == counts[0]) {
            return ScratchLanguage::Csv;
        }
    }

    ScratchLanguage::PlainText
}

fn count_csv_commas(line: &str) -> usize {
    let mut in_quotes = false;
    let mut commas = 0usize;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                if in_quotes && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    i += 2;
                    continue;
                }
                in_quotes = !in_quotes;
            }
            b',' if !in_quotes => commas += 1,
            _ => {}
        }
        i += 1;
    }
    commas
}

fn format_csv(content: &str) -> String {
    let mut out = Vec::new();
    for line in content.replace("\r\n", "\n").lines() {
        let mut fields = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => {
                    if in_quotes && chars.peek() == Some(&'"') {
                        cur.push('"');
                        cur.push('"');
                        chars.next();
                    } else {
                        in_quotes = !in_quotes;
                        cur.push('"');
                    }
                }
                ',' if !in_quotes => {
                    fields.push(cur.trim().to_string());
                    cur.clear();
                }
                other => cur.push(other),
            }
        }
        fields.push(cur.trim().to_string());
        out.push(fields.join(", "));
    }
    out.join("\n")
}

fn format_clean_text(content: &str) -> String {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    let mut blank_run = 0usize;
    for line in normalized.lines() {
        let trimmed_end = line.trim_end();
        if trimmed_end.is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                out.push(String::new());
            }
        } else {
            blank_run = 0;
            out.push(trimmed_end.to_string());
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    if normalized.ends_with('\n') && !out.is_empty() {
        out.push(String::new());
    }
    out.join("\n")
}

/// Format scratch file content according to its language.
/// Returns `Err` if structured syntax (like JSON) is invalid so editor text is never corrupted.
pub fn format_scratch_content(content: &str, lang: ScratchLanguage) -> Result<String, String> {
    match lang {
        ScratchLanguage::Sql => Ok(opengrip_sql::format_sql(content)),
        ScratchLanguage::Json => {
            let trimmed = content.trim();
            if trimmed.is_empty() {
                return Ok(String::new());
            }
            let val: serde_json::Value =
                serde_json::from_str(trimmed).map_err(|err| format!("Invalid JSON: {err}"))?;
            serde_json::to_string_pretty(&val).map_err(|err| format!("JSON format error: {err}"))
        }
        ScratchLanguage::Xml => Ok(crate::m1_helpers::format_xml_preview(content)),
        ScratchLanguage::Csv => Ok(format_csv(content)),
        ScratchLanguage::Yaml
        | ScratchLanguage::Toml
        | ScratchLanguage::Markdown
        | ScratchLanguage::JavaScript
        | ScratchLanguage::TypeScript
        | ScratchLanguage::Python
        | ScratchLanguage::Bash
        | ScratchLanguage::Rust
        | ScratchLanguage::PlainText => Ok(format_clean_text(content)),
    }
}

/// Semantic token provider giving CSV scratch files alternating column highlights.
#[derive(Clone, Default)]
pub struct CsvSemanticTokensProvider;

impl DocumentRangeSemanticTokensProvider for CsvSemanticTokensProvider {
    fn legend(&self) -> SemanticTokensLegend {
        SemanticTokensLegend {
            token_types: vec![
                SemanticTokenType::KEYWORD,
                SemanticTokenType::STRING,
                SemanticTokenType::NUMBER,
                SemanticTokenType::PROPERTY,
            ],
            token_modifiers: vec![],
        }
    }

    fn semantic_tokens(
        &self,
        text: &Rope,
        _range: std::ops::Range<usize>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<Result<SemanticTokens>> {
        let content = text.to_string();
        let mut data = Vec::new();
        let mut prev_line = 0u32;
        let mut prev_col = 0u32;

        for (line_idx, line) in content.lines().enumerate() {
            let line_u32 = line_idx as u32;
            let bytes = line.as_bytes();
            let mut start = 0usize;
            let mut col_idx = 0usize;
            let mut in_quotes = false;
            let mut i = 0usize;
            while i <= bytes.len() {
                let at_end = i == bytes.len();
                let is_sep = !at_end && bytes[i] == b',' && !in_quotes;
                if !at_end && bytes[i] == b'"' {
                    if in_quotes && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                        i += 2;
                        continue;
                    }
                    in_quotes = !in_quotes;
                }
                if at_end || is_sep {
                    if i > start {
                        let start_col = line[..start].encode_utf16().count() as u32;
                        let length = line[start..i].encode_utf16().count() as u32;
                        let token_type = if line_idx == 0 {
                            0 // Header row -> keyword
                        } else if line[start..i].trim().parse::<f64>().is_ok() {
                            2 // Number
                        } else if col_idx % 2 == 0 {
                            3 // Property
                        } else {
                            1 // String
                        };
                        let delta_line = line_u32 - prev_line;
                        let delta_start = if delta_line == 0 {
                            start_col.saturating_sub(prev_col)
                        } else {
                            start_col
                        };
                        data.push(SemanticToken {
                            delta_line,
                            delta_start,
                            length,
                            token_type,
                            token_modifiers_bitset: 0,
                        });
                        prev_line = line_u32;
                        prev_col = start_col;
                    }
                    col_idx += 1;
                    start = i + 1;
                }
                i += 1;
            }
        }

        Task::ready(Ok(SemanticTokens {
            result_id: None,
            data,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn detects_all_supported_scratch_languages() {
        assert_eq!(detect_scratch_language(""), ScratchLanguage::PlainText);
        assert_eq!(
            detect_scratch_language(r#"{"id": 1, "name": "OpenGrip"}"#),
            ScratchLanguage::Json
        );
        assert_eq!(
            detect_scratch_language("<root><item>ok</item></root>"),
            ScratchLanguage::Xml
        );
        assert_eq!(
            detect_scratch_language("SELECT id, email FROM users WHERE active = true;"),
            ScratchLanguage::Sql
        );
        assert_eq!(
            detect_scratch_language("name: opengrip\nversion: 1\n"),
            ScratchLanguage::Yaml
        );
        assert_eq!(
            detect_scratch_language("[package]\nname = \"opengrip\"\n"),
            ScratchLanguage::Toml
        );
        assert_eq!(
            detect_scratch_language("# Heading\n\nSome markdown text\n"),
            ScratchLanguage::Markdown
        );
        assert_eq!(
            detect_scratch_language("id,name,role\n1,Alice,admin\n2,Bob,user\n"),
            ScratchLanguage::Csv
        );
        assert_eq!(
            detect_scratch_language("const x = (a) => console.log(a);"),
            ScratchLanguage::JavaScript
        );
        assert_eq!(
            detect_scratch_language("interface User { id: number; name: string; }"),
            ScratchLanguage::TypeScript
        );
        assert_eq!(
            detect_scratch_language("def greet(name):\n    print(name)\n"),
            ScratchLanguage::Python
        );
        assert_eq!(
            detect_scratch_language("#!/usr/bin/env bash\necho \"hello $USER\"\n"),
            ScratchLanguage::Bash
        );
        assert_eq!(
            detect_scratch_language("fn main() {\n    println!(\"hi\");\n}\n"),
            ScratchLanguage::Rust
        );
    }

    #[core::prelude::v1::test]
    fn formats_json_xml_sql_csv_and_text_safely() {
        let json = format_scratch_content(r#"{"a":1,"b":[2,3]}"#, ScratchLanguage::Json).unwrap();
        assert!(json.contains("\n  \"a\": 1"));

        assert!(format_scratch_content("{broken", ScratchLanguage::Json).is_err());

        let xml = format_scratch_content("<r><a>1</a></r>", ScratchLanguage::Xml).unwrap();
        assert!(xml.contains("  <a>1"));

        let csv = format_scratch_content(
            "id , name , \"note, extra\"\n1 , Alice , \"hi\"",
            ScratchLanguage::Csv,
        )
        .unwrap();
        assert_eq!(csv, "id, name, \"note, extra\"\n1, Alice, \"hi\"");

        let txt = format_scratch_content("a   \r\n\r\n\r\n\r\nb  \n", ScratchLanguage::PlainText)
            .unwrap();
        assert_eq!(txt, "a\n\nb\n");

        let sql = format_scratch_content("select id from users where id=1", ScratchLanguage::Sql)
            .unwrap();
        assert!(sql.to_ascii_uppercase().contains("SELECT"));
    }

    #[core::prelude::v1::test]
    fn maps_extensions_roundtrip() {
        for &lang in ScratchLanguage::ALL {
            assert_eq!(
                ScratchLanguage::from_extension(lang.extension()),
                Some(lang)
            );
        }
        assert_eq!(
            ScratchLanguage::from_extension("yml"),
            Some(ScratchLanguage::Yaml)
        );
        assert_eq!(ScratchLanguage::from_extension("unknown_ext"), None);
    }
}

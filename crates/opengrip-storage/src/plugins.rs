//! User-defined Export Format Templates & SQL Dialect Plugin API (`~/.config/opengrip/plugins/*.json`).

use anyhow::Result;
use opengrip_core::QueryResult;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomExportTemplate {
    pub name: String,
    pub file_ext: String,
    #[serde(default)]
    pub header: String,
    pub row_template: String,
    #[serde(default)]
    pub footer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialectExtension {
    pub engine: String,
    #[serde(default)]
    pub extra_keywords: Vec<String>,
    #[serde(default)]
    pub extra_functions: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenGripPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub export_templates: Vec<CustomExportTemplate>,
    #[serde(default)]
    pub dialect_extensions: Vec<DialectExtension>,
}

/// Default directory where OpenGrip discovers user plugins (`~/.config/opengrip/plugins`).
pub fn default_plugins_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("opengrip")
        .join("plugins")
}

/// Load all valid `*.json` plugin manifests from `dir`.
pub fn load_plugins(dir: &Path) -> Vec<OpenGripPlugin> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut plugins = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(p) = serde_json::from_str::<OpenGripPlugin>(&raw) {
                plugins.push(p);
            }
        }
    }
    plugins.sort_by(|a, b| a.name.cmp(&b.name));
    plugins
}

/// Write a starter example plugin manifest into `dir` so users can customize templates & dialects.
pub fn install_sample_plugin(dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let sample = OpenGripPlugin {
        id: "opengrip.sample.pack".to_string(),
        name: "Sample Export & Dialect Pack".to_string(),
        version: "1.0.0".to_string(),
        description:
            "Example custom Markdown bullet export template and PostGIS spatial functions."
                .to_string(),
        export_templates: vec![CustomExportTemplate {
            name: "Markdown Bullet List".to_string(),
            file_ext: "md".to_string(),
            header: "# {{table}}\n".to_string(),
            row_template: "- Row {{_row}}: {{0}} | {{1}}".to_string(),
            footer: "\n<!-- Exported by OpenGrip Plugin -->".to_string(),
        }],
        dialect_extensions: vec![DialectExtension {
            engine: "postgres".to_string(),
            extra_keywords: vec!["CONCURRENTLY".to_string()],
            extra_functions: vec![
                (
                    "ST_Distance()".to_string(),
                    "PostGIS 2D Cartesian/spheroid distance".to_string(),
                ),
                (
                    "ST_Within()".to_string(),
                    "PostGIS geometry containment predicate".to_string(),
                ),
            ],
        }],
    };
    let path = dir.join("sample_pack.json");
    std::fs::write(&path, serde_json::to_string_pretty(&sample)?)?;
    Ok(path)
}

/// Render a `QueryResult` through a plugin `CustomExportTemplate`.
pub fn render_plugin_template(
    tpl: &CustomExportTemplate,
    table_name: &str,
    result: &QueryResult,
) -> String {
    let mut out = String::new();
    if !tpl.header.is_empty() {
        out.push_str(&tpl.header.replace("{{table}}", table_name));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    for (row_idx, row) in result.rows.iter().enumerate() {
        let mut line = tpl
            .row_template
            .replace("{{table}}", table_name)
            .replace("{{_row}}", &(row_idx + 1).to_string());
        for (col_idx, cell) in row.iter().enumerate() {
            let val = cell.display_text();
            line = line.replace(&format!("{{{{{col_idx}}}}}"), &val);
            if let Some(col) = result.columns.get(col_idx) {
                line = line.replace(&format!("{{{{{}}}}}", col.name), &val);
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    if !tpl.footer.is_empty() {
        out.push_str(&tpl.footer.replace("{{table}}", table_name));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{CellValue, ColumnMeta};

    fn sample_result() -> QueryResult {
        QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    type_name: "INT".into(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "title".into(),
                    type_name: "TEXT".into(),
                    nullable: Some(false),
                },
            ],
            rows: vec![
                vec![CellValue::Int(1), CellValue::Text("Alpha".into())],
                vec![CellValue::Int(2), CellValue::Text("Beta".into())],
            ],
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: Vec::new(),
        }
    }

    #[test]
    fn installs_loads_and_renders_sample_plugin() {
        let tmp = tempfile::tempdir().unwrap();
        let path = install_sample_plugin(tmp.path()).unwrap();
        assert!(path.exists());

        let plugins = load_plugins(tmp.path());
        assert_eq!(plugins.len(), 1);
        let tpl = &plugins[0].export_templates[0];

        let res = sample_result();
        let rendered = render_plugin_template(tpl, "tasks", &res);
        assert!(rendered.contains("# tasks\n"));
        assert!(rendered.contains("- Row 1: 1 | Alpha\n"));
        assert!(rendered.contains("- Row 2: 2 | Beta\n"));
        assert!(rendered.contains("<!-- Exported by OpenGrip Plugin -->\n"));
    }

    #[test]
    fn load_plugins_handles_missing_dir_skips_invalid_files_and_sorts_alphabetically() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(load_plugins(&tmp.path().join("missing")).is_empty());

        // Non-JSON file and malformed JSON should be skipped
        std::fs::write(tmp.path().join("readme.txt"), "not a plugin").unwrap();
        std::fs::write(tmp.path().join("broken.json"), "{ invalid json").unwrap();
        std::fs::write(tmp.path().join("wrong_schema.json"), r#"{"foo":"bar"}"#).unwrap();

        // Minimal JSON exercising serde defaults
        std::fs::write(
            tmp.path().join("z_minimal.json"),
            r#"{"id":"p.z","name":"Zebra Pack","version":"0.1.0"}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("a_minimal.json"),
            r#"{
                "id":"p.a",
                "name":"Alpha Pack",
                "version":"0.2.0",
                "export_templates":[{"name":"Plain","file_ext":"txt","row_template":"{{title}}"}],
                "dialect_extensions":[{"engine":"sqlite"}]
            }"#,
        )
        .unwrap();

        let loaded = load_plugins(tmp.path());
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].name, "Alpha Pack");
        assert_eq!(loaded[0].description, "");
        assert_eq!(loaded[0].export_templates[0].header, "");
        assert_eq!(loaded[0].export_templates[0].footer, "");
        assert!(loaded[0].dialect_extensions[0].extra_keywords.is_empty());
        assert!(loaded[0].dialect_extensions[0].extra_functions.is_empty());

        assert_eq!(loaded[1].name, "Zebra Pack");
        assert!(loaded[1].export_templates.is_empty());
        assert!(loaded[1].dialect_extensions.is_empty());
    }

    #[test]
    fn render_plugin_template_supports_named_columns_table_in_row_footer_and_empty_sections() {
        let res = sample_result();

        // Named {{col}} + {{table}} in header (without trailing \n), row, and footer
        let tpl = CustomExportTemplate {
            name: "Custom".into(),
            file_ext: "txt".into(),
            header: "BEGIN {{table}}".into(),
            row_template: "[{{table}}#{{_row}}] id={{id}} title={{title}}".into(),
            footer: "END {{table}}".into(),
        };
        let rendered = render_plugin_template(&tpl, "items", &res);
        assert_eq!(
            rendered,
            "BEGIN items\n[items#1] id=1 title=Alpha\n[items#2] id=2 title=Beta\nEND items\n"
        );

        // Empty header, footer, and rows
        let empty_tpl = CustomExportTemplate {
            name: "Bare".into(),
            file_ext: "txt".into(),
            header: String::new(),
            row_template: "{{0}}".into(),
            footer: String::new(),
        };
        let empty_res = QueryResult {
            columns: vec![],
            rows: vec![],
            rows_affected: None,
            elapsed_ms: 0,
            truncated: false,
            messages: vec![],
        };
        assert_eq!(render_plugin_template(&empty_tpl, "t", &empty_res), "");

        // Non-empty rows with empty header/footer
        assert_eq!(render_plugin_template(&empty_tpl, "t", &res), "1\n2\n");
    }
}

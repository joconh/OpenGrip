use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedScript {
    pub name: String,
    pub path: PathBuf,
}

const SAMPLE_SCRIPT_SQL: &str = r#"-- OpenGrip Saved SQL Script (stored as plain .sql for Git)
SELECT
    p.slug AS project,
    p.language,
    p.monthly_requests,
    p.p99_latency_ms
FROM projects p
ORDER BY p.p99_latency_ms ASC;

-- Run full script (Cmd+Shift+Enter) to view multiple result tabs!
SELECT
    role,
    COUNT(*) AS user_count
FROM users
GROUP BY role
ORDER BY user_count DESC;
"#;

pub fn default_scripts_dir() -> Result<PathBuf> {
    let base = dirs::data_dir()
        .or_else(dirs::config_dir)
        .ok_or_else(|| anyhow::anyhow!("Could not locate user data directory"))?;
    let dir = base.join("OpenGrip").join("scripts");
    let newly_created = !dir.exists();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create scripts dir at {}", dir.display()))?;

    if newly_created {
        let sample = dir.join("01_demo_queries.sql");
        if !sample.exists() {
            let _ = std::fs::write(&sample, SAMPLE_SCRIPT_SQL);
        }
    }
    Ok(dir)
}

pub fn list_scripts(dir: &Path) -> Result<Vec<SavedScript>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut scripts = Vec::new();
    for entry in std::fs::read_dir(dir)
        .with_context(|| format!("Failed to read scripts directory {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
        {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "untitled.sql".to_string());
            scripts.push(SavedScript { name, path });
        }
    }
    scripts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(scripts)
}

pub fn read_script(path: &Path) -> Result<String> {
    std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read SQL script {}", path.display()))
}

pub fn write_script(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, contents)
        .with_context(|| format!("Failed to write SQL script {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_and_read_script_creates_nested_parents_and_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("team").join("analytics").join("report.sql");

        write_script(&nested, "SELECT 1;\n").unwrap();
        assert_eq!(read_script(&nested).unwrap(), "SELECT 1;\n");

        write_script(&nested, "SELECT 2;\n").unwrap();
        assert_eq!(read_script(&nested).unwrap(), "SELECT 2;\n");

        let missing = tmp.path().join("does_not_exist.sql");
        assert!(read_script(&missing).is_err());
    }

    #[test]
    fn list_scripts_handles_missing_dir_filters_and_sorts_case_insensitively() {
        let tmp = tempfile::tempdir().unwrap();
        let missing_dir = tmp.path().join("nonexistent");
        assert!(list_scripts(&missing_dir).unwrap().is_empty());

        let dir = tmp.path().join("scripts");
        std::fs::create_dir_all(&dir).unwrap();

        write_script(&dir.join("zebra.sql"), "SELECT 'z';").unwrap();
        write_script(&dir.join("Alpha.SQL"), "SELECT 'a';").unwrap();
        write_script(&dir.join("beta.sql"), "SELECT 'b';").unwrap();
        // Non-SQL file and subdirectories (even one ending in .sql) must be skipped
        std::fs::write(dir.join("notes.txt"), "ignore me").unwrap();
        std::fs::write(dir.join("README"), "ignore me").unwrap();
        std::fs::create_dir_all(dir.join("subdir.sql")).unwrap();
        std::fs::create_dir_all(dir.join("nested")).unwrap();

        let found = list_scripts(&dir).unwrap();
        let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha.SQL", "beta.sql", "zebra.sql"]);
        assert_eq!(found[0].path, dir.join("Alpha.SQL"));
    }
}

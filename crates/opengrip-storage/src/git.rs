//! Lightweight Git integration for the SQL Scripts directory (`status`, `diff`, `add`, `commit`).

use anyhow::{Result, anyhow};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileStatus {
    pub path: String,
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitRepoStatus {
    pub is_repo: bool,
    pub branch: String,
    pub files: Vec<GitFileStatus>,
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").current_dir(dir).args(args).output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(anyhow!(
            "git {} failed: {}",
            args.join(" "),
            if stderr.is_empty() {
                "non-zero exit".to_string()
            } else {
                stderr
            }
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Inspect Git branch & modified/untracked files inside `dir`.
pub fn git_status(dir: &Path) -> GitRepoStatus {
    let Ok(inside) = run_git(dir, &["rev-parse", "--is-inside-work-tree"]) else {
        return GitRepoStatus::default();
    };
    if inside.trim() != "true" {
        return GitRepoStatus::default();
    }
    let branch = run_git(dir, &["symbolic-ref", "--short", "HEAD"])
        .or_else(|_| run_git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "main".to_string());
    let porcelain = run_git(dir, &["status", "--porcelain"]).unwrap_or_default();
    let files = porcelain
        .lines()
        .filter(|l| l.len() >= 4)
        .map(|l| GitFileStatus {
            status: l[..2].trim().to_string(),
            path: l[3..].trim().to_string(),
        })
        .collect();
    GitRepoStatus {
        is_repo: true,
        branch,
        files,
    }
}

/// Return unified diff for a specific file relative to `dir`.
pub fn git_diff_file(dir: &Path, rel_path: &str) -> Result<String> {
    let diff = run_git(dir, &["diff", "--", rel_path])?;
    if !diff.trim().is_empty() {
        return Ok(diff);
    }
    run_git(dir, &["diff", "--cached", "--", rel_path])
}

/// Stage all changes in `dir` and commit with `message`.
pub fn git_stage_and_commit(dir: &Path, message: &str) -> Result<String> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err(anyhow!("Commit message cannot be empty"));
    }
    run_git(dir, &["add", "-A"])?;
    run_git(dir, &["commit", "-m", msg])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_and_commits_in_temp_git_repo() {
        let dir = std::env::temp_dir().join(format!("opengrip_git_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        run_git(&dir, &["init"]).unwrap();
        run_git(&dir, &["config", "user.email", "test@opengrip.dev"]).unwrap();
        run_git(&dir, &["config", "user.name", "OpenGrip Test"]).unwrap();
        std::fs::write(dir.join("query.sql"), "SELECT 1;\n").unwrap();

        let st = git_status(&dir);
        assert!(st.is_repo);
        assert_eq!(st.files.len(), 1);
        assert_eq!(st.files[0].path, "query.sql");

        git_stage_and_commit(&dir, "Add initial SQL query").unwrap();
        let st_after = git_status(&dir);
        assert!(st_after.files.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

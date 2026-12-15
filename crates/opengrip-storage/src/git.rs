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

    fn init_temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        run_git(dir.path(), &["init"]).unwrap();
        run_git(dir.path(), &["config", "user.email", "test@opengrip.dev"]).unwrap();
        run_git(dir.path(), &["config", "user.name", "OpenGrip Test"]).unwrap();
        run_git(dir.path(), &["config", "commit.gpgsign", "false"]).unwrap();
        dir
    }

    #[test]
    fn inspects_and_commits_in_temp_git_repo() {
        let dir = init_temp_repo();
        std::fs::write(dir.path().join("query.sql"), "SELECT 1;\n").unwrap();

        let st = git_status(dir.path());
        assert!(st.is_repo);
        assert!(!st.branch.is_empty());
        assert_eq!(st.files.len(), 1);
        assert_eq!(st.files[0].path, "query.sql");
        assert_eq!(st.files[0].status, "??");

        git_stage_and_commit(dir.path(), "Add initial SQL query").unwrap();
        let st_after = git_status(dir.path());
        assert!(st_after.is_repo);
        assert!(st_after.files.is_empty());
    }

    #[test]
    fn git_status_returns_default_for_non_git_directory() {
        let dir = tempfile::tempdir().unwrap();
        let st = git_status(dir.path());
        assert!(!st.is_repo);
        assert!(st.branch.is_empty());
        assert!(st.files.is_empty());
    }

    #[test]
    fn git_status_detached_head_modified_deleted_and_diffs() {
        let dir = init_temp_repo();
        let file_a = dir.path().join("a.sql");
        let file_b = dir.path().join("b.sql");
        std::fs::write(&file_a, "SELECT 1;\n").unwrap();
        std::fs::write(&file_b, "SELECT 2;\n").unwrap();
        git_stage_and_commit(dir.path(), "Initial commit").unwrap();

        // Clean file has empty diff
        assert!(
            git_diff_file(dir.path(), "a.sql")
                .unwrap()
                .trim()
                .is_empty()
        );

        // Unstaged modification -> git_diff_file returns working tree diff
        std::fs::write(&file_a, "SELECT 100;\n").unwrap();
        let unstaged = git_diff_file(dir.path(), "a.sql").unwrap();
        assert!(unstaged.contains("-SELECT 1;"));
        assert!(unstaged.contains("+SELECT 100;"));

        // Stage modification -> working tree diff empty, falls back to --cached
        run_git(dir.path(), &["add", "a.sql"]).unwrap();
        let staged = git_diff_file(dir.path(), "a.sql").unwrap();
        assert!(staged.contains("-SELECT 1;"));
        assert!(staged.contains("+SELECT 100;"));

        // Delete b.sql and inspect modified + deleted status
        std::fs::remove_file(&file_b).unwrap();
        let st = git_status(dir.path());
        assert!(st.is_repo);
        let a_st = st.files.iter().find(|f| f.path == "a.sql").unwrap();
        assert_eq!(a_st.status, "M");
        let b_st = st.files.iter().find(|f| f.path == "b.sql").unwrap();
        assert_eq!(b_st.status, "D");

        // Commit changes and detach HEAD
        git_stage_and_commit(dir.path(), "Update a and remove b").unwrap();
        run_git(dir.path(), &["checkout", "--detach", "HEAD"]).unwrap();
        let detached = git_status(dir.path());
        assert!(detached.is_repo);
        assert_eq!(detached.branch, "HEAD");
    }

    #[test]
    fn git_stage_and_commit_rejects_empty_message_and_nothing_to_commit() {
        let dir = init_temp_repo();
        std::fs::write(dir.path().join("q.sql"), "SELECT 1;\n").unwrap();

        let err_empty = git_stage_and_commit(dir.path(), "").unwrap_err();
        assert!(
            err_empty
                .to_string()
                .contains("Commit message cannot be empty")
        );

        let err_ws = git_stage_and_commit(dir.path(), "   \t\n  ").unwrap_err();
        assert!(
            err_ws
                .to_string()
                .contains("Commit message cannot be empty")
        );

        git_stage_and_commit(dir.path(), "First commit").unwrap();

        // Committing again with clean working tree should fail
        assert!(git_stage_and_commit(dir.path(), "Nothing changed").is_err());
    }
}

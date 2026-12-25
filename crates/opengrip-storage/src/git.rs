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

/// Resolve the top-level Git repository root containing `dir`.
pub fn git_repo_root(dir: &Path) -> Result<std::path::PathBuf> {
    let top = run_git(dir, &["rev-parse", "--show-toplevel"])?;
    Ok(std::path::PathBuf::from(top.trim()))
}

fn unquote_git_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        trimmed.to_string()
    }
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
    let porcelain = run_git(
        dir,
        &["-c", "core.quotepath=false", "status", "--porcelain"],
    )
    .unwrap_or_default();
    let files = porcelain
        .lines()
        .filter(|l| l.len() >= 4)
        .map(|l| GitFileStatus {
            status: l[..2].trim().to_string(),
            path: unquote_git_path(&l[3..]),
        })
        .collect();
    GitRepoStatus {
        is_repo: true,
        branch,
        files,
    }
}

/// Return unified diff for a specific file relative to the repository root containing `dir`.
/// Falls back to staged diff (`--cached`) and synthetic `+` lines for untracked files.
pub fn git_diff_file(dir: &Path, rel_path: &str) -> Result<String> {
    let root = git_repo_root(dir).unwrap_or_else(|_| dir.to_path_buf());
    let diff = run_git(&root, &["diff", "--", rel_path])?;
    if !diff.trim().is_empty() {
        return Ok(diff);
    }
    let cached = run_git(&root, &["diff", "--cached", "--", rel_path])?;
    if !cached.trim().is_empty() {
        return Ok(cached);
    }
    // Untracked file fallback: format a synthetic unified diff capped at 512 KB.
    let full = root.join(rel_path);
    if full.is_file() {
        let is_untracked =
            run_git(&root, &["ls-files", "--error-unmatch", "--", rel_path]).is_err();
        if is_untracked {
            let bytes = std::fs::read(&full)?;
            const MAX_PREVIEW: usize = 512 * 1024;
            let truncated = bytes.len() > MAX_PREVIEW;
            let slice = &bytes[..bytes.len().min(MAX_PREVIEW)];
            let text = String::from_utf8_lossy(slice);
            let lines: Vec<&str> = text.lines().collect();
            let mut out = format!(
                "new file (untracked)\n--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,{} @@\n",
                lines.len()
            );
            for line in lines {
                out.push('+');
                out.push_str(line);
                out.push('\n');
            }
            if truncated {
                out.push_str("... (file preview truncated at 512 KB)\n");
            }
            return Ok(out);
        }
    }
    Ok(String::new())
}

/// Stage a single file relative to the repository root containing `dir`.
pub fn git_stage_file(dir: &Path, rel_path: &str) -> Result<String> {
    let root = git_repo_root(dir).unwrap_or_else(|_| dir.to_path_buf());
    run_git(&root, &["add", "--", rel_path])
}

/// Unstage a single file relative to the repository root containing `dir`.
pub fn git_unstage_file(dir: &Path, rel_path: &str) -> Result<String> {
    let root = git_repo_root(dir).unwrap_or_else(|_| dir.to_path_buf());
    run_git(&root, &["reset", "HEAD", "--", rel_path])
}

/// Discard working tree modifications on a tracked file relative to the repository root.
pub fn git_discard_file(dir: &Path, rel_path: &str) -> Result<String> {
    let root = git_repo_root(dir).unwrap_or_else(|_| dir.to_path_buf());
    run_git(&root, &["checkout", "--", rel_path])
}

/// List local branches in the repository containing `dir`.
pub fn git_list_branches(dir: &Path) -> Result<Vec<String>> {
    let root = git_repo_root(dir).unwrap_or_else(|_| dir.to_path_buf());
    let out = run_git(&root, &["branch", "--format=%(refname:short)"])?;
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Checkout an existing local branch in the repository containing `dir`.
pub fn git_checkout_branch(dir: &Path, branch: &str) -> Result<String> {
    let root = git_repo_root(dir).unwrap_or_else(|_| dir.to_path_buf());
    run_git(&root, &["checkout", branch.trim()])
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
        run_git(dir.path(), &["config", "core.autocrlf", "false"]).unwrap();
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

    #[test]
    fn git_diff_supports_untracked_subdirs_stage_discard_spaces_and_branches() {
        let dir = init_temp_repo();
        let sub = dir.path().join("scripts");
        std::fs::create_dir_all(&sub).unwrap();
        let tracked = sub.join("my query.sql");
        std::fs::write(&tracked, "SELECT 1;\n").unwrap();
        git_stage_and_commit(dir.path(), "Initial").unwrap();

        // Subdir repo root resolution
        let root = git_repo_root(&sub).unwrap();
        assert_eq!(
            root.canonicalize().unwrap(),
            dir.path().canonicalize().unwrap()
        );

        // File with spaces in status
        std::fs::write(&tracked, "SELECT 2;\n").unwrap();
        let st = git_status(&sub);
        assert!(st.files.iter().any(|f| f.path == "scripts/my query.sql"));
        let diff = git_diff_file(&sub, "scripts/my query.sql").unwrap();
        assert!(diff.contains("-SELECT 1;"));
        assert!(diff.contains("+SELECT 2;"));

        // Stage and unstage individual file
        git_stage_file(&sub, "scripts/my query.sql").unwrap();
        git_unstage_file(&sub, "scripts/my query.sql").unwrap();

        // Discard restores tracked content
        git_discard_file(&sub, "scripts/my query.sql").unwrap();
        assert_eq!(
            std::fs::read_to_string(&tracked)
                .unwrap()
                .replace("\r\n", "\n"),
            "SELECT 1;\n"
        );

        // Untracked file returns synthetic + diff
        let untracked = sub.join("new_file.sql");
        std::fs::write(&untracked, "SELECT 42;\nSELECT 43;\n").unwrap();
        let udiff = git_diff_file(&sub, "scripts/new_file.sql").unwrap();
        assert!(udiff.contains("+++ b/scripts/new_file.sql"));
        assert!(udiff.contains("+SELECT 42;"));

        // Branch listing and checkout
        let initial_branch = git_status(dir.path()).branch;
        run_git(dir.path(), &["checkout", "-b", "feature/sql-tests"]).unwrap();
        let branches = git_list_branches(dir.path()).unwrap();
        assert!(branches.contains(&initial_branch));
        assert!(branches.contains(&"feature/sql-tests".to_string()));
        git_checkout_branch(dir.path(), &initial_branch).unwrap();
        assert_eq!(git_status(dir.path()).branch, initial_branch);
    }
}

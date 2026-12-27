//! Read-only git queries for the session's workspace (Changes panel).

use std::process::Command;

use serde_json::{json, Value};

use crate::state::error::AppError;

fn git(cwd: &str, args: &[&str]) -> Result<String, AppError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .map_err(|error| AppError::new("git", format!("git {}: {error}", args.join(" "))))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(AppError::new(
            "git",
            if stderr.is_empty() {
                format!("git {} failed", args.join(" "))
            } else {
                stderr
            },
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Changed files of the working tree: `porcelain v1` lines as
/// `{ path, code, staged, untracked }`.
pub fn status(cwd: &str) -> Result<Vec<Value>, AppError> {
    let out = git(
        cwd,
        &["status", "--porcelain=v1", "-uall", "--no-renames"],
    )?;
    let mut items = Vec::new();
    for line in out.lines() {
        if line.len() < 4 {
            continue;
        }
        let (index, worktree) = (line.as_bytes()[0] as char, line.as_bytes()[1] as char);
        let path = line[3..].trim_end();
        if path.is_empty() {
            continue;
        }
        let untracked = index == '?' && worktree == '?';
        let staged = !untracked && index != ' ';
        items.push(json!({
            "path": path,
            "code": if untracked { "?".to_string() } else { format!("{index}{worktree}").trim().to_string() },
            "staged": staged,
            "untracked": untracked,
        }));
    }
    Ok(items)
}

/// Unified diff of one file against HEAD (whole file for an untracked one).
pub fn diff(cwd: &str, path: &str, untracked: bool) -> Result<String, AppError> {
    if untracked {
        let text = crate::state::files::read_text_file(path, cwd)?;
        let mut out = format!("--- /dev/null\n+++ b/{path}\n");
        for line in text.lines() {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
        return Ok(out);
    }
    match git(cwd, &["--no-pager", "diff", "HEAD", "--", path]) {
        Ok(text) => Ok(text),
        // A repository without commits has no HEAD to diff against.
        Err(_) => git(cwd, &["--no-pager", "diff", "--", path]),
    }
}

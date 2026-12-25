//! Working directory resolution and cwd-change decision logic.

use std::path::{Path, PathBuf};

pub const DEFAULT_WORKSPACE_DIR: &str = "default-workspace";

/// The workspace used for sessions started without a selected project.
pub fn default_workspace_path() -> PathBuf {
    let dir = pi_coding_agent::config::get_agent_dir().join(DEFAULT_WORKSPACE_DIR);
    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// Create the default workspace when needed and return its canonical path.
pub fn ensure_default_workspace() -> String {
    let dir = pi_coding_agent::config::get_agent_dir().join(DEFAULT_WORKSPACE_DIR);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::state::logging::write_line(
            "WORKSPACE",
            &format!("cannot create default workspace: {error}"),
        );
    }
    std::fs::canonicalize(&dir)
        .unwrap_or(dir)
        .to_string_lossy()
        .to_string()
}

pub fn is_default_workspace(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let default = default_workspace_path();
    let path = Path::new(path);
    if path == default {
        return true;
    }
    match (std::fs::canonicalize(path), std::fs::canonicalize(&default)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// Resolve the working directory for a session: prefer the session's stored
/// cwd (when non-empty), else use the default workspace.
pub fn resolve_session_cwd(session_cwd: Option<&str>) -> String {
    session_cwd
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| default_workspace_path().to_string_lossy().to_string())
}

/// Decision for `set_session_cwd`: what to do when the user picks a new folder.
#[derive(Debug, Clone, PartialEq)]
pub enum CwdAction {
    /// Same as current cwd — do nothing.
    NoOp,
    /// Session has no history on disk yet — set cwd in place on the record.
    SetInPlace,
    /// Session already has history: its cwd is baked into the session file
    /// header, so it cannot be moved. Callers surface this as an error.
    HasHistory,
}

/// Decide the cwd action based on whether the session already persisted
/// messages (its session file exists) and whether the new path differs from
/// the current cwd. A session file that does not exist yet carries no history
/// (fresh session whose file path is computed but never written), so it can
/// still be re-pointed at another directory.
pub fn decide_cwd_action(
    session_file: Option<&str>,
    new_path: &str,
    current_cwd: Option<&str>,
) -> CwdAction {
    if current_cwd.map(|c| c == new_path).unwrap_or(false) {
        return CwdAction::NoOp;
    }
    match session_file {
        Some(file) if std::path::Path::new(file).exists() => CwdAction::HasHistory,
        _ => CwdAction::SetInPlace,
    }
}

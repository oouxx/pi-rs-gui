//! Session operations.
//!
//! Session file I/O delegated to pi-rs `SessionManager`.

use crate::state::{DesktopState, SessionRecord};
use pi_coding_agent::core::session_manager::SessionManager;

/// Extract a short preview of the LAST message from a session file by reading
/// only the file tail (cheap — no full JSONL parse). When the tail window
/// cannot produce one (last message longer than the window, no message line in
/// it) the file is read whole, so the preview is never lost.
fn last_message_preview(path: &str) -> String {
    const TAIL_BYTES: u64 = 256 * 1024;

    super::files::read_tail(std::path::Path::new(path), TAIL_BYTES)
        .as_deref()
        .and_then(preview_from_text)
        .or_else(|| {
            let whole = std::fs::read_to_string(path).ok()?;
            preview_from_text(&whole)
        })
        .unwrap_or_default()
}

/// Preview of the last message line in `text`; `None` when the window does not
/// contain a parsable one.
fn preview_from_text(text: &str) -> Option<String> {
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with("{\"type\":\"message\""))?;
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let message = v.get("message");
    let role = message
        .and_then(|m| m.get("role"))
        .and_then(|r| r.as_str())
        .unwrap_or("");
    let mut body = String::new();
    if let Some(content) = message
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_array())
    {
        for block in content {
            if block.get("type").and_then(|t| t.as_str()) == Some("text") {
                if let Some(t) = block.get("text").and_then(|t| t.as_str()) {
                    body.push_str(t);
                }
            }
        }
    }
    let body = body.trim();
    if body.is_empty() {
        return Some(String::new());
    }
    let prefix = if role == "user" { "You: " } else { "AI: " };
    let truncated: String = body.chars().take(80).collect();
    Some(if truncated != body {
        format!("{prefix}{truncated}…")
    } else {
        format!("{prefix}{body}")
    })
}

/// Map a pi-rs `SessionInfo` to the UI-facing record.
///
/// pi-rs `list_all` scans every subdirectory of the sessions dir, including
/// `archived/` — files left there by the removed archive feature stay hidden.
fn record_from_info(info: pi_coding_agent::core::session_manager::SessionInfo) -> SessionRecord {
    let title = info.name.unwrap_or_else(|| {
        if !info.first_message.is_empty() && info.first_message != "(no messages)" {
            info.first_message.chars().take(60).collect()
        } else {
            info.path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled")
                .to_string()
        }
    });
    let preview = info
        .path
        .to_str()
        .map(last_message_preview)
        .unwrap_or_default();
    SessionRecord {
        id: info.id.clone(),
        title,
        updated_at: info
            .modified
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        preview,
        status: "idle".to_string(),
        session_file: Some(info.path.to_string_lossy().to_string()),
        config: None,
        thinking_level: None,
        cwd: (!info.cwd.is_empty()).then_some(info.cwd),
    }
}

fn records_from_infos(
    sessions: Vec<pi_coding_agent::core::session_manager::SessionInfo>,
) -> Vec<SessionRecord> {
    sessions
        .into_iter()
        .filter(|info| !info.path.to_string_lossy().contains("/archived/"))
        .map(record_from_info)
        .collect()
}

/// Scan `~/.pi-rs/agent/sessions/` for `.jsonl` files and return session records.
/// Delegates to pi-rs `SessionManager::list_all()` (which provides the title,
/// first-message text, and timestamps — no manual JSONL parsing here).
///
/// Blocking variant for pre-runtime startup (`Store::new_with_runtime`). Async
/// call sites must use [`scan_existing_sessions_async`] instead: blocking a
/// tokio worker while scanning every session file stalls all other tasks.
pub fn scan_existing_sessions() -> Vec<SessionRecord> {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => records_from_infos(runtime.block_on(SessionManager::list_all(None))),
        Err(error) => {
            crate::state::logging::write_line(
                "SESS",
                &format!("cannot build runtime to scan sessions: {error}"),
            );
            Vec::new()
        }
    }
}

/// Async variant used from runtime paths (import/select).
pub async fn scan_existing_sessions_async() -> Vec<SessionRecord> {
    records_from_infos(SessionManager::list_all(None).await)
}

/// Read transcript messages from a JSONL session file.
///
/// The file entries are turned into `AgentMessage`s and rendered through the
/// same builder as the live transcript, so images spill to disk and tool
/// results keep their details/images instead of drifting from the actor path.
pub fn read_transcript_from_file(
    path: &str,
    orphan_reason: Option<&str>,
) -> Vec<serde_json::Value> {
    use pi_coding_agent::core::session_manager::SessionEntry;

    let session_dir = match std::path::PathBuf::from(path).parent() {
        Some(p) => p.to_string_lossy().to_string(),
        None => return vec![],
    };
    let mgr = SessionManager::new("", &session_dir, Some(path), false, None);
    let entries = mgr.get_entries();
    let messages: Vec<pi_agent_core::types::AgentMessage> = entries
        .iter()
        .filter_map(|entry| match entry {
            SessionEntry::Message { message, .. } => {
                serde_json::from_value(message.clone()).ok()
            }
            _ => None,
        })
        .collect();
    if messages.is_empty() {
        return vec![];
    }
    if crate::state::transcript_was_aborted(&messages) {
        return crate::state::build_display_transcript_interrupted(
            &messages,
            crate::state::STOPPED_TOOL_MESSAGE,
        );
    }
    match orphan_reason {
        Some(reason) => crate::state::build_display_transcript_interrupted(&messages, reason),
        None => crate::state::build_display_transcript(&messages),
    }
}

/// Select a session by ID.
pub fn select_session_by_id(state: &mut DesktopState, session_id: &str) {
    state.selected_session_id = session_id.to_string();
}

/// Permanently delete a session by ID: removes the file from disk and the
/// session from the in-memory list. After deletion, selects the next available
/// session.
pub fn delete_session_by_id(state: &mut DesktopState, session_id: &str) -> Result<(), String> {
    // Delete the session file from disk (including an `archived/` copy left by
    // the removed archive feature) before dropping it from the in-memory list.
    if let Some(sess) = state.sessions.iter().find(|s| s.id == session_id) {
        if let Some(ref fp) = sess.session_file {
            let path = std::path::Path::new(fp);
            if path.exists() {
                std::fs::remove_file(path)
                    .map_err(|error| format!("Cannot delete {}: {error}", path.display()))?;
            }
            if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) {
                let archived_path = parent.join("archived").join(file_name);
                if archived_path.exists() {
                    std::fs::remove_file(&archived_path).map_err(|error| {
                        format!("Cannot delete {}: {error}", archived_path.display())
                    })?;
                }
            }
        }
    }
    // Remove the session from the in-memory list.
    state.sessions.retain(|s| s.id != session_id);
    // Select the next available session.
    let next_id = state.sessions.first().map(|s| s.id.clone());
    state.selected_session_id = next_id.unwrap_or_default();
    Ok(())
}

/// Create a new session. `cwd` optionally pins the session to a project
/// directory (Codex-style "new conversation in the current project"); when
/// omitted it falls back to the process current directory.
#[cfg(test)]
pub fn create_session_simple(state: &mut DesktopState, title: &str, cwd: Option<&str>) {
    let id = format!("sess-{}", chrono::Utc::now().timestamp_millis());
    state.sessions.push(SessionRecord {
        id: id.clone(),
        title: if title.is_empty() {
            "New thread".to_string()
        } else {
            title.to_string()
        },
        updated_at: crate::state::now_iso(),
        preview: String::new(),
        status: "idle".to_string(),
        session_file: None,
        config: None,
        thinking_level: None,
        cwd: cwd
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            }),
    });
    state.selected_session_id = id;
}

/// Rename a session by ID.
pub fn rename_session_by_id(state: &mut DesktopState, session_id: &str, title: &str) {
    if let Some(sess) = state.sessions.iter_mut().find(|s| s.id == session_id) {
        sess.title = title.to_string();
    }
}

/// Full-text search across session message text (user + assistant).
///
/// `sessions` is `(id, title, session_file)`. Returns matching snippets in
/// file order, capped at `limit` overall and 3 matches per session.
pub fn search_session_texts(
    sessions: &[(String, String, String)],
    query: &str,
    limit: usize,
) -> Vec<serde_json::Value> {
    let query = query.trim().to_lowercase();
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    for (session_id, title, file) in sessions {
        if out.len() >= limit {
            break;
        }
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let mut per_session = 0usize;
        for line in text.lines() {
            if out.len() >= limit || per_session >= 3 {
                break;
            }
            if !line.starts_with("{\"type\":\"message\"") {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let Some(message) = value.get("message") else {
                continue;
            };
            let role = message.get("role").and_then(|r| r.as_str()).unwrap_or("");
            if role != "user" && role != "assistant" {
                continue;
            }
            let mut message_text = String::new();
            if let Some(content) = message.get("content").and_then(|c| c.as_array()) {
                for block in content {
                    if block.get("type").and_then(|t| t.as_str()) == Some("text") {
                        if let Some(part) = block.get("text").and_then(|t| t.as_str()) {
                            message_text.push_str(part);
                            message_text.push('\n');
                        }
                    }
                }
            }
            if !message_text.to_lowercase().contains(&query) {
                continue;
            }
            // Snippet: a readable prefix around the message start.
            let snippet: String = message_text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(180)
                .collect();
            let timestamp = message.get("timestamp").and_then(|t| t.as_i64());
            out.push(serde_json::json!({
                "sessionId": session_id,
                "title": title,
                "role": role,
                "snippet": snippet,
                "timestamp": timestamp,
            }));
            per_session += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_message_text_and_snippets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("session.jsonl");
        std::fs::write(
            &file,
            concat!(
                "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Hello world\"}],\"timestamp\":1}}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"The QUICK brown fox\"}],\"timestamp\":2}}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"toolResult\",\"content\":[{\"type\":\"text\",\"text\":\"quick ignored\"}],\"timestamp\":3}}\n"
            ),
        )
        .expect("write");

        let sessions = vec![(
            "session-id".to_string(),
            "Title".to_string(),
            file.to_string_lossy().to_string(),
        )];
        let hits = search_session_texts(&sessions, "quick", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["role"], "assistant");
        assert_eq!(hits[0]["sessionId"], "session-id");
        assert!(hits[0]["snippet"]
            .as_str()
            .expect("snippet")
            .contains("QUICK"));
    }
}

pub(crate) mod actor;
pub(crate) mod actors;
pub(crate) mod attachments;
pub(crate) mod config_watch;
pub(crate) mod cwd;
pub(crate) mod error;
pub(crate) mod events;
pub(crate) mod extensions;
pub(crate) mod files;
pub(crate) mod git;
pub(crate) mod image_cache;
pub(crate) mod lifecycle;
pub(crate) mod logging;
pub(crate) mod mcp;
pub(crate) mod model;
pub(crate) mod providers;
pub(crate) mod runtime;
pub(crate) mod session;
pub(crate) mod settings;
pub(crate) mod skills;
pub(crate) mod store;
pub(crate) mod terminal;
pub(crate) mod transcript;
pub(crate) mod tool_policy;
pub(crate) mod trust;
pub(crate) mod types;
pub(crate) mod ui;
pub(crate) mod workspace_tools;

pub use store::*;
pub use transcript::*;
pub use types::*;

// ── Tests ──────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_initial_state() {
        let store = Store::new();
        let state = store.state.lock().await;
        assert_eq!(state.revision, 1);
        assert!(state
            .global_model_settings
            .enabled_model_patterns
            .is_empty());
    }

    #[test]
    fn test_resolve_session_cwd_prefers_session_cwd() {
        let cwd = super::cwd::resolve_session_cwd(Some("/usr/local"));
        assert_eq!(cwd, "/usr/local");
    }

    #[tokio::test]
    async fn test_create_session_pins_cwd() {
        let store = Store::new();
        let mut state = store.state.lock().await;
        super::session::create_session_simple(&mut state, "New thread", Some("/proj/a"));
        let rec = state.sessions.last().unwrap();
        assert_eq!(rec.cwd.as_deref(), Some("/proj/a"));
        assert_eq!(state.selected_session_id, rec.id);
    }

    #[tokio::test]
    async fn test_create_session_cwd_defaults_to_default_workspace() {
        let store = Store::new();
        let mut state = store.state.lock().await;
        super::session::create_session_simple(&mut state, "New", None);
        let rec = state.sessions.last().unwrap();
        let expected = super::cwd::default_workspace_path()
            .to_string_lossy()
            .to_string();
        assert_eq!(rec.cwd, Some(expected));
    }

    #[test]
    fn test_resolve_session_cwd_falls_back_to_default_workspace() {
        let cwd = super::cwd::resolve_session_cwd(None);
        assert_eq!(
            cwd,
            super::cwd::default_workspace_path()
                .to_string_lossy()
                .to_string()
        );
    }

    #[test]
    fn test_resolve_session_cwd_empty_string_falls_back() {
        let cwd = super::cwd::resolve_session_cwd(Some(""));
        assert_eq!(
            cwd,
            super::cwd::default_workspace_path()
                .to_string_lossy()
                .to_string()
        );
    }

    // ── CwdAction / decide_cwd_action ─────────────────────────

    use super::cwd::{decide_cwd_action, CwdAction};

    #[test]
    fn test_decide_cwd_noop_when_same_path() {
        let a = decide_cwd_action(Some("/old/sess.jsonl"), "/work", Some("/work"));
        assert!(matches!(a, CwdAction::NoOp));
    }

    #[test]
    fn test_decide_cwd_set_in_place_when_no_session_file() {
        let a = decide_cwd_action(None, "/work", Some("/elsewhere"));
        assert!(matches!(a, CwdAction::SetInPlace));
    }

    #[test]
    fn test_decide_cwd_has_history_when_session_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sess.jsonl");
        std::fs::write(&file, "{}\n").unwrap();
        let a = decide_cwd_action(file.to_str(), "/new/work", Some("/old/work"));
        assert!(matches!(a, CwdAction::HasHistory));
    }

    #[test]
    fn test_decide_cwd_set_in_place_when_session_file_missing_on_disk() {
        let a = decide_cwd_action(
            Some("/nonexistent/sess.jsonl"),
            "/new/work",
            Some("/old/work"),
        );
        assert!(matches!(a, CwdAction::SetInPlace));
    }

    #[test]
    fn test_decide_cwd_noop_when_path_unchanged() {
        let a = decide_cwd_action(None, "/work", Some("/work"));
        assert!(matches!(a, CwdAction::NoOp));
    }
}

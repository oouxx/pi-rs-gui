//! The Store struct — central state manager of the backend.
//!
//! Concurrency model (ACP-style): each session owns a dedicated
//! `SessionActor` task (see `actor.rs`). The Store keeps the UI-facing
//! `DesktopState` and an [`ActorRegistry`] of session mailboxes. Multiple
//! sessions run in parallel; switching the selected session does NOT destroy
//! the old actor, so background sessions keep streaming.
//!
//! Responsibilities are split across sibling modules:
//! - [`super::runtime`] — runtime factory, actor spawn/ensure/shutdown
//! - [`super::lifecycle`] — session CRUD, import, messaging, model switch
//! - [`super::actors`] — mailbox registry

use std::sync::Arc;

use tokio::sync::Mutex;

use super::actor::SessionCommand;
use super::actors::ActorRegistry;
use super::events::{EventBus, UiEvent};
use super::types::{DesktopState, GlobalModelSettings};
use super::ui;

// ── Default state ──────────────────────────────────────────

pub fn default_state() -> DesktopState {
    DesktopState {
        revision: 1,
        sessions: vec![],
        selected_session_id: String::new(),
        global_model_settings: GlobalModelSettings {
            enabled_model_patterns: vec![],
            default_provider: None,
            default_model_id: None,
            default_thinking_level: None,
        },
    }
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn set_sess_status(s: &mut DesktopState, sid: &str, status: &str) {
    if let Some(sess) = s.sessions.iter_mut().find(|s| s.id == sid) {
        sess.status = status.to_string();
    }
}

// ── Store ───────────────────────────────────────────────────

pub struct Store {
    pub state: Mutex<DesktopState>,
    /// Session actors, keyed by the session's real id. One per session;
    /// switching selection does not destroy them.
    pub actors: ActorRegistry,
    /// Embedded terminal sessions (one per dock tab, Chrome-tab style).
    pub terminals: tokio::sync::Mutex<Vec<crate::state::terminal::TerminalSession>>,
    /// Sync mirror of `state.selected_session_id` for code that cannot await
    /// the state lock (agent event callbacks filter on it).
    selected: std::sync::Mutex<String>,
    /// UI event channel; the app drains the receiver on its own executor.
    pub events: EventBus,
    ui_rx: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<UiEvent>>>,
}

impl Store {
    #[cfg(test)]
    pub fn new() -> Arc<Self> {
        let (events, ui_rx) = EventBus::new();
        Arc::new(Self {
            state: Mutex::new(default_state()),
            actors: ActorRegistry::new(),
            terminals: tokio::sync::Mutex::new(vec![]),
            selected: std::sync::Mutex::new(String::new()),
            events,
            ui_rx: std::sync::Mutex::new(Some(ui_rx)),
        })
    }

    /// Build the store with restored UI state + scanned sessions. Runs before
    /// the async runtime is available, so it constructs the mutexes directly
    /// (no `blocking_lock`, which would panic inside a runtime context).
    pub fn new_with_runtime() -> Arc<Self> {
        super::cwd::ensure_default_workspace();
        let restored = ui::restore_state();
        let mut s = default_state();
        if !restored.selected_session_id.is_empty() {
            s.selected_session_id = restored.selected_session_id.clone();
        }
        s.sessions = super::session::scan_existing_sessions();
        super::model::hydrate_global_settings(&mut s);
        if !restored
            .global_model_settings
            .enabled_model_patterns
            .is_empty()
        {
            s.global_model_settings.enabled_model_patterns = restored
                .global_model_settings
                .enabled_model_patterns;
        }
        s.revision += 1;
        let selected = s.selected_session_id.clone();
        let (events, ui_rx) = EventBus::new();
        Arc::new(Self {
            state: Mutex::new(s),
            actors: ActorRegistry::new(),
            terminals: tokio::sync::Mutex::new(vec![]),
            selected: std::sync::Mutex::new(selected),
            events,
            ui_rx: std::sync::Mutex::new(Some(ui_rx)),
        })
    }

    /// Take the UI event receiver once; the app owns it for the process
    /// lifetime and forwards events to its views.
    pub fn take_ui_events(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<UiEvent>> {
        self.ui_rx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    /// Whether `session_id` is the session the user is currently looking at.
    pub fn is_selected(&self, session_id: &str) -> bool {
        self.selected
            .lock()
            .map(|selected| selected.as_str() == session_id)
            .unwrap_or(false)
    }

    pub async fn mutate<F>(self: &Arc<Self>, f: F) -> DesktopState
    where
        F: FnOnce(&mut DesktopState),
    {
        let mut state = self.state.lock().await;
        let previous_selected = state.selected_session_id.clone();
        let previous_patterns = state.global_model_settings.enabled_model_patterns.clone();
        f(&mut state);
        state.revision += 1;
        let result = state.clone();
        let persist = result.selected_session_id != previous_selected
            || result.global_model_settings.enabled_model_patterns != previous_patterns;
        drop(state);
        if let Ok(mut selected) = self.selected.lock() {
            *selected = result.selected_session_id.clone();
        }
        // `ui-state.json` stores the selected id + scoped-model patterns —
        // don't hit the disk for transient mutations (status flips, rename).
        self.events.emit_state(&result);
        if persist {
            ui::persist_state(&result);
        }
        result
    }

    /// Send a command to a session's actor and await its oneshot reply.
    pub async fn send_cmd<T>(
        &self,
        session_id: &str,
        make: impl FnOnce(tokio::sync::oneshot::Sender<T>) -> SessionCommand,
    ) -> Result<T, String> {
        self.actors.send(session_id, make).await
    }
}

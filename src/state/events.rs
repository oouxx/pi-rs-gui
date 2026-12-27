//! In-process UI event bus.
//!
//! The backend never talks to the UI toolkit directly: `Store` pushes
//! [`UiEvent`]s into an unbounded channel and the GPUI layer consumes them on
//! its foreground executor.

use tokio::sync::mpsc;

use super::types::{DesktopState, FrontendEvent};

/// A state snapshot, agent event or transcript delivered to the UI.
#[derive(Clone, Debug)]
pub enum UiEvent {
    StateChanged(DesktopState),
    Agent(FrontendEvent),
    Transcript(serde_json::Value),
    Terminal { session_id: String, data: String },
    /// A config file was changed by someone else (a dotfile, another tool).
    ConfigChanged(String),
    /// A tool call is parked until a person answers it.
    Approval(serde_json::Value),
    /// That question is gone: answered, stopped, or no longer waited on.
    ApprovalResolved(String),
}

/// Sender side of the UI event channel, shared by every backend task.
#[derive(Clone)]
pub struct EventBus {
    tx: mpsc::UnboundedSender<UiEvent>,
}

impl EventBus {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<UiEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn emit_state(&self, state: &DesktopState) {
        let _ = self.tx.send(UiEvent::StateChanged(state.clone()));
    }

    pub fn emit_agent(&self, event: FrontendEvent) {
        let _ = self.tx.send(UiEvent::Agent(event));
    }

    pub fn emit_approval(&self, approval: &serde_json::Value) {
        let _ = self.tx.send(UiEvent::Approval(approval.clone()));
    }

    pub fn emit_approval_resolved(&self, id: &str) {
        let _ = self.tx.send(UiEvent::ApprovalResolved(id.to_string()));
    }

    pub fn emit_config(&self, file: &str) {
        let _ = self.tx.send(UiEvent::ConfigChanged(file.to_string()));
    }

    pub fn emit_transcript(&self, payload: serde_json::Value) {
        let _ = self.tx.send(UiEvent::Transcript(payload));
    }

    pub fn emit_terminal(&self, session_id: &str, data: &str) {
        let _ = self.tx.send(UiEvent::Terminal {
            session_id: session_id.to_string(),
            data: data.to_string(),
        });
    }
}

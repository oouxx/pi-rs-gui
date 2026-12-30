//! Chat state store: sessions, transcript, streaming and queued messages.
//!
//! Mirrors the former React `useChatStore` + `useChatSync`: it owns the UI
//! state, reacts to backend [`UiEvent`]s and calls the async service layer
//! through [`Backend`].

use std::sync::Arc;

use gpui::{AppContext as _, Context, EventEmitter, WeakEntity};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::backend::Backend;
use crate::chat_model::*;
use crate::i18n::{t, tf};
use crate::service;
use crate::state::events::UiEvent;
use crate::state::types::{FrontendEvent, SessionRecord};
use crate::state::Store;

// ── Public data types ───────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct SessionItem {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub status: String,
    pub cwd: Option<String>,
    pub preview: String,
    pub unread: bool,
}

impl From<&SessionRecord> for SessionItem {
    fn from(record: &SessionRecord) -> Self {
        Self {
            id: record.id.clone(),
            title: if record.title.is_empty() {
                "Untitled".to_string()
            } else {
                record.title.clone()
            },
            updated_at: record.updated_at.clone(),
            status: record.status.clone(),
            cwd: record.cwd.clone(),
            preview: record.preview.clone(),
            unread: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryState {
    pub attempt: u32,
    pub max_attempts: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastVariant {
    Default,
    Success,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub variant: ToastVariant,
    pub title: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ChatEvent {
    Toast(Toast),
    SessionFinished { title: String, failed: bool },
    TerminalOutput { session_id: String, data: String },
    ConfigChanged(String),
    /// The session's draft gained text from outside the composer (a stopped
    /// run handing its queued inputs back).
    DraftRestored(String),
}

#[derive(Clone, Debug, serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ComposerImage {
    pub name: Option<String>,
    pub data: Option<String>,
    pub path: Option<String>,
    pub mime_type: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ComposerFile {
    pub name: Option<String>,
    pub data: Option<String>,
    pub path: Option<String>,
}

// ── Store ───────────────────────────────────────────────────

pub struct ChatStore {
    pub backend: Arc<Backend>,
    pub sessions: Vec<SessionItem>,
    pub active_session_id: Option<String>,
    pub messages: Vec<DisplayMessage>,
    pub streaming: bool,
    pub queued: Vec<QueuedMessage>,
    pub approvals: Vec<crate::state::tool_policy::PendingApproval>,
    /// Unfinished work a dead run left in the active session's context.
    pub pending_run: Option<Value>,
    pub retrying: Option<RetryState>,
    pub loading: bool,
    pub transcript_revision: u64,
    step_offset: usize,
    delta_queue: Vec<StreamDelta>,
    pending_flush: bool,
    switching: bool,
    transcript_gen: u64,
    sidebar_revision: u64,
    pending_send: Option<PendingSend>,
}

struct PendingSend {
    text: String,
    images: Vec<ComposerImage>,
    behavior: Option<String>,
    files: Vec<ComposerFile>,
    on_result: Option<Box<dyn FnOnce(bool, &mut gpui::App) + 'static>>,
}

impl EventEmitter<ChatEvent> for ChatStore {}

impl ChatStore {
    pub fn new(
        backend: Arc<Backend>,
        mut events: UnboundedReceiver<UiEvent>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this
                    .update(cx, |store, cx| store.handle_ui_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let mut store = Self {
            backend,
            sessions: vec![],
            active_session_id: None,
            messages: vec![],
            streaming: false,
            queued: vec![],
            approvals: vec![],
            pending_run: None,
            retrying: None,
            loading: true,
            transcript_revision: 0,
            step_offset: 0,
            delta_queue: vec![],
            pending_flush: false,
            switching: false,
            transcript_gen: 0,
            sidebar_revision: 1,
            pending_send: None,
        };
        store.refresh_state(cx);
        store
    }

    // ── Helpers ──

    pub fn active_session(&self) -> Option<&SessionItem> {
        let id = self.active_session_id.as_deref()?;
        self.sessions.iter().find(|session| session.id == id)
    }

    pub fn active_cwd(&self) -> Option<String> {
        self.active_session().and_then(|s| s.cwd.clone())
    }

    pub fn active_title(&self) -> String {
        self.active_session()
            .map(|s| s.title.clone())
            .unwrap_or_default()
    }

    pub fn sidebar_revision(&self) -> u64 {
        self.sidebar_revision
    }

    fn touch_sidebar(&mut self) {
        self.sidebar_revision = self.sidebar_revision.wrapping_add(1);
    }

    /// Recompute which sessions are unread: a session with a stored read mark
    /// whose newest activity is past it. The active session always reads the
    /// newest activity, and a session seen for the first time starts read.
    fn refresh_read_marks(&mut self) {
        let active = self.active_session_id.clone().unwrap_or_default();
        let mut marks = crate::prefs::read_marks();
        if let Some(item) = self.sessions.iter().find(|s| s.id == active) {
            if marks.get(&active).map(String::as_str) != Some(item.updated_at.as_str()) {
                crate::prefs::set_read_mark(&active, &item.updated_at);
                marks.insert(active.clone(), item.updated_at.clone());
            }
        }
        for session in &mut self.sessions {
            let known = match marks.get(&session.id) {
                Some(mark) => mark,
                None => {
                    crate::prefs::set_read_mark(&session.id, &session.updated_at);
                    marks.insert(session.id.clone(), session.updated_at.clone());
                    marks
                        .get(&session.id)
                        .expect("mark just stored")
                }
            };
            session.unread = session.id != active
                && session.updated_at.as_str() > known.as_str();
        }
    }

    pub fn toast(
        &mut self,
        variant: ToastVariant,
        title: impl Into<String>,
        description: Option<String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(ChatEvent::Toast(Toast {
            variant,
            title: title.into(),
            description,
        }));
    }

    // ── Backend calls ──

    pub fn refresh_state(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::get_state(&store).await })
                .await;
            if let Ok(state) = result {
                let _ = this.update(cx, |this, cx| this.apply_state(state, cx));
            }
        })
        .detach();
    }

    fn apply_state(&mut self, state: crate::state::types::DesktopState, cx: &mut Context<Self>) {
        let previous = self.sessions.clone();
        self.sessions = state.sessions.iter().map(SessionItem::from).collect();
        self.loading = false;
        self.refresh_read_marks();

        let sessions = self.sessions.clone();
        for session in &sessions {
            let Some(before) = previous.iter().find(|s| s.id == session.id) else {
                continue;
            };
            if before.status == "running"
                && session.status != "running"
                && self.active_session_id.as_deref() != Some(session.id.as_str())
            {
                let failed = session.status == "error";
                let title = if failed {
                    "Session failed"
                } else {
                    "Session finished"
                };
                self.toast(
                    if failed {
                        ToastVariant::Error
                    } else {
                        ToastVariant::Default
                    },
                    title,
                    Some(session.title.clone()),
                    cx,
                );
                cx.emit(ChatEvent::SessionFinished {
                    title: session.title.clone(),
                    failed,
                });
            }
        }

        let backend_selected = state.selected_session_id;
        let active = self.active_session_id.clone().unwrap_or_default();
        if !backend_selected.is_empty() && backend_selected != active {
            self.active_session_id = Some(backend_selected.clone());
            self.start_session_view(&backend_selected, cx);
        }
        let active_running = self
            .active_session()
            .map(|session| session.status == "running")
            .unwrap_or(false);
        if active_running {
            self.pending_run = None;
        }
        self.touch_sidebar();
        cx.notify();
    }

    /// Start loading the transcript and status for a newly active session.
    fn start_session_view(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.retrying = None;
        self.pending_run = None;
        self.streaming = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.status == "running")
            .unwrap_or(false);
        self.switching = true;
        self.transcript_gen += 1;
        let gen = self.transcript_gen;
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::get_selected_transcript(&store).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.transcript_gen != gen {
                    return;
                }
                this.switching = false;
                if let Ok(payload) = result {
                    this.drop_deltas();
                    this.step_offset = 0;
                    this.messages = transcript_payload_messages(payload.as_ref());
                    this.transcript_revision = this.transcript_revision.wrapping_add(1);
                }
                cx.notify();
            });
        })
        .detach();
        if !self.streaming {
            self.check_pending_run(session_id, cx);
        }
    }

    /// Look for work a dead run left behind: dangling tool calls or a context
    /// that never got its answer.
    fn check_pending_run(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let sid = session_id.to_string();
        let gen = self.transcript_gen;
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::pending_run(&store).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.transcript_gen != gen
                    || this.streaming
                    || this.active_session_id.as_deref() != Some(sid.as_str())
                {
                    return;
                }
                let Ok(state) = result else {
                    return;
                };
                if state.get("pending").and_then(Value::as_bool) == Some(true) {
                    this.pending_run = Some(state);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Repair the dangling tool calls and let the run finish.
    pub fn resume_pending(&mut self, cx: &mut Context<Self>) {
        self.pending_run = None;
        self.streaming = true;
        cx.notify();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::resume_pending(&store).await })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.streaming = false;
                    this.toast(
                        ToastVariant::Error,
                        t("pendingRun.failed"),
                        Some(error.to_string()),
                        cx,
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn select_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        let previous = self.active_session_id.clone();
        self.active_session_id = Some(session_id.clone());
        self.refresh_read_marks();
        self.touch_sidebar();
        self.switching = true;
        self.streaming = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.status == "running")
            .unwrap_or(false);
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let sid = session_id.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::select_session(&store, sid).await })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(_) => {
                    let active = this.active_session_id.clone().unwrap_or_default();
                    this.start_session_view(&active, cx);
                    cx.notify();
                }
                Err(error) => {
                    this.active_session_id = previous;
                    this.touch_sidebar();
                    this.switching = false;
                    this.toast(
                        ToastVariant::Error,
                        t("sidebar.openSessionFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn create_session(
        &mut self,
        title: Option<String>,
        cwd: Option<String>,
        on_done: Option<Box<dyn FnOnce(Option<String>) + 'static>>,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::create_session(&store, title, cwd).await })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(state) => {
                    let new_id = state.selected_session_id.clone();
                    this.active_session_id = Some(new_id.clone());
                    this.touch_sidebar();
                    this.switching = false;
                    this.streaming = false;
                    this.retrying = None;
                    this.messages.clear();
                    this.queued.clear();
                    this.drop_deltas();
                    this.refresh_state(cx);
                    if let Some(pending) = this.pending_send.take() {
                        this.send_message_inner(
                            pending.text,
                            pending.images,
                            pending.behavior,
                            pending.files,
                            pending.on_result,
                            cx,
                        );
                    }
                    if let Some(callback) = on_done {
                        callback(Some(new_id));
                    }
                    cx.notify();
                }
                Err(error) => {
                    if let Some(pending) = this.pending_send.take() {
                        if let Some(callback) = pending.on_result {
                            callback(false, cx);
                        }
                    }
                    this.toast(
                        ToastVariant::Error,
                        t("sidebar.createFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                    if let Some(callback) = on_done {
                        callback(None);
                    }
                }
            });
        })
        .detach();
    }

    pub fn delete_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let sid = session_id.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::delete_session(&store, sid).await })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(_) => {
                    let title = this
                        .sessions
                        .iter()
                        .find(|s| s.id == session_id)
                        .map(|s| s.title.clone())
                        .unwrap_or_default();
                    this.toast(ToastVariant::Success, t("sidebar.deleted"), Some(title), cx);
                    this.refresh_state(cx);
                }
                Err(error) => {
                    this.toast(
                        ToastVariant::Error,
                        t("sidebar.deleteFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn abort_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let sid = session_id.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::abort_session(&store, sid).await })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.toast(
                        ToastVariant::Error,
                        t("sidebar.abortFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Take one queued input back (the chip's ×): pi-rs withdraws it by id.
    pub fn withdraw_queued(&mut self, id: String, cx: &mut Context<Self>) {
        self.queued.retain(|item| item.id.as_deref() != Some(id.as_str()));
        cx.notify();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::withdraw_queued(&store, id).await })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.toast(
                        ToastVariant::Error,
                        t("composer.withdrawFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.streaming = false;
        self.retrying = None;
        // Queued inputs the stop left behind go back into the draft, so nothing
        // the person typed is lost with the run.
        let leftover = std::mem::take(&mut self.queued);
        if !leftover.is_empty() {
            if let Some(session) = self.active_session_id.clone() {
                let draft = crate::prefs::draft(&session);
                let text = queued_text(&leftover);
                let merged = if draft.trim().is_empty() {
                    text
                } else {
                    format!("{draft}\n\n{text}")
                };
                crate::prefs::set_draft(&session, &merged);
                cx.emit(ChatEvent::DraftRestored(session));
            }
        }
        cx.notify();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |_this, _cx| {
            let _ = backend
                .run(async move { service::cancel_current_run(&store).await })
                .await;
        })
        .detach();
    }

    /// Answer a parked tool call: allow it, remember the answer, or decline.
    pub fn answer_approval(&mut self, id: String, decision: &str, cx: &mut Context<Self>) {
        let decision = decision.to_string();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::answer_approval(id.clone(), decision).await })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.toast(
                        ToastVariant::Error,
                        t("approval.failed"),
                        Some(error.to_string()),
                        cx,
                    );
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Continue the context after a failed run without typing a new message.
    pub fn continue_run(&mut self, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        self.streaming = true;
        self.retrying = None;
        self.pending_run = None;
        cx.notify();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::continue_session(&store).await })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.streaming = false;
                    this.toast(
                        ToastVariant::Error,
                        t("chat.continueFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn reload_transcript(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.active_session_id.clone() else {
            return;
        };
        if self.streaming {
            return;
        }
        self.transcript_gen += 1;
        let gen = self.transcript_gen;
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::get_selected_transcript(&store).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.transcript_gen != gen
                    || this.streaming
                    || this.active_session_id.as_deref() != Some(session_id.as_str())
                {
                    return;
                }
                if let Ok(payload) = result {
                    this.apply_transcript(payload, cx);
                }
            });
        })
        .detach();
    }

    /// Send a composer prompt. `on_result` receives whether the backend
    /// accepted it (the composer restores its draft on `false`).
    pub fn send_message(
        &mut self,
        text: String,
        images: Vec<ComposerImage>,
        behavior: Option<String>,
        files: Vec<ComposerFile>,
        on_result: Option<Box<dyn FnOnce(bool, &mut gpui::App) + 'static>>,
        cx: &mut Context<Self>,
    ) {
        if self.active_session_id.is_none() {
            self.pending_send = Some(PendingSend {
                text,
                images,
                behavior,
                files,
                on_result,
            });
            let cwd = crate::prefs::current_project().or_else(|| {
                Some(
                    crate::state::cwd::default_workspace_path()
                        .to_string_lossy()
                        .to_string(),
                )
            });
            self.create_session(None, cwd, None, cx);
            return;
        }
        self.send_message_inner(text, images, behavior, files, on_result, cx);
    }

    fn send_message_inner(
        &mut self,
        text: String,
        images: Vec<ComposerImage>,
        behavior: Option<String>,
        files: Vec<ComposerFile>,
        on_result: Option<Box<dyn FnOnce(bool, &mut gpui::App) + 'static>>,
        cx: &mut Context<Self>,
    ) {
        let trimmed = text.trim().to_string();
        let has_content = !trimmed.is_empty() || !images.is_empty() || !files.is_empty();
        if !has_content {
            if let Some(callback) = on_result {
                callback(false, cx);
            }
            return;
        }
        let was_streaming = self.streaming;
        if was_streaming && behavior.is_none() {
            if let Some(callback) = on_result {
                callback(false, cx);
            }
            return;
        }

        let options = composer_options(&images, &files, behavior.clone());

        // Queue into the running turn: optimistic chip, replaced by pi-rs's
        // authoritative `queue_update` when it arrives.
        if was_streaming && behavior.is_some() {
            let mode = if behavior.as_deref() == Some("followUp") {
                QueueMode::FollowUp
            } else {
                QueueMode::Steer
            };
            let chip_text = if !trimmed.is_empty() {
                text.clone()
            } else if !files.is_empty() {
                files
                    .iter()
                    .filter_map(|file| file.name.clone().or_else(|| file.path.clone()))
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                "(attachment)".to_string()
            };
            let chip = QueuedMessage {
                id: None,
                text: chip_text,
                mode,
            };
            self.queued.push(chip.clone());
            cx.notify();
            let backend = self.backend.clone();
            let store = backend.store().clone();
            let payload_text = text.clone();
            cx.spawn(async move |this, cx| {
                let result = backend
                    .run(async move {
                        service::submit_composer(&store, payload_text, Some(options)).await
                    })
                    .await;
                let ok = result.is_ok();
                let _ = this.update(cx, |this, cx| {
                    if let Err(error) = result {
                        this.queued
                            .retain(|item| item.text != chip.text || item.mode != chip.mode);
                        let description = tf(
                            "composer.queueFailedHint",
                            &[("message", error.to_string())],
                        );
                        this.toast(
                            ToastVariant::Error,
                            t("composer.queueFailed"),
                            Some(description),
                            cx,
                        );
                    }
                    if let Some(callback) = on_result {
                        callback(ok, cx);
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        // Auto-title: rename "New thread" sessions from the first message.
        let first_name = files
            .first()
            .and_then(|file| file.name.clone().or_else(|| file.path.clone()));
        if let Some(session) = self.active_session() {
            if session.title == "New thread" && (!trimmed.is_empty() || first_name.is_some()) {
                let source = if !trimmed.is_empty() {
                    trimmed.clone()
                } else {
                    first_name.clone().unwrap_or_else(|| "Attachment".to_string())
                };
                let auto_title: String = source.chars().take(60).collect();
                let session_id = session.id.clone();
                let backend = self.backend.clone();
                let store = backend.store().clone();
                cx.spawn(async move |_this, _cx| {
                    let _ = backend
                        .run(async move {
                            service::rename_session(&store, session_id, auto_title).await
                        })
                        .await;
                })
                .detach();
            }
        }

        // Optimistic user bubble: typed text, image thumbnails and one chip
        // per referenced file.
        let mut blocks = vec![Block::Text { text: text.clone() }];
        for image in &images {
            if let Some(data) = image.data.clone() {
                blocks.push(Block::Image(ImageBlock {
                    data: Some(data),
                    mime_type: image.mime_type.clone(),
                    path: None,
                }));
            }
        }
        let mut attachments: Vec<Attachment> = images
            .iter()
            .filter(|image| image.data.is_none())
            .map(|image| Attachment {
                name: image
                    .name
                    .clone()
                    .or_else(|| image.path.as_deref().map(base_name))
                    .unwrap_or_else(|| "image".to_string()),
                size: None,
                inlined: Some(false),
            })
            .collect();
        for file in &files {
            attachments.push(Attachment {
                name: file
                    .name
                    .clone()
                    .or_else(|| file.path.as_deref().map(base_name))
                    .unwrap_or_else(|| "file".to_string()),
                size: None,
                inlined: Some(false),
            });
        }
        let user_message = DisplayMessage::user(&text, blocks, attachments);
        let optimistic_id = user_message.id.clone();
        self.messages.push(user_message);
        self.streaming = true;
        self.pending_run = None;
        cx.notify();

        let backend = self.backend.clone();
        let store = backend.store().clone();
        let payload_text = text;
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::submit_composer(&store, payload_text, Some(options)).await
                })
                .await;
            let ok = result.is_ok();
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.streaming = false;
                    this.messages.retain(|message| message.id != optimistic_id);
                    this.toast(
                        ToastVariant::Error,
                        "Send failed",
                        Some(error.to_string()),
                        cx,
                    );
                }
                if let Some(callback) = on_result {
                    callback(ok, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn rename_session(&mut self, session_id: String, title: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |_this, _cx| {
            let _ = backend
                .run(async move { service::rename_session(&store, session_id, title).await })
                .await;
        })
        .detach();
    }

    // ── Event handling ──

    fn handle_ui_event(&mut self, event: UiEvent, cx: &mut Context<Self>) {
        match event {
            UiEvent::StateChanged(state) => self.apply_state(state, cx),
            UiEvent::Agent(event) => self.handle_agent_event(event, cx),
            UiEvent::Transcript(payload) => self.handle_transcript(payload, cx),
            UiEvent::Terminal { session_id, data } => {
                cx.emit(ChatEvent::TerminalOutput { session_id, data });
            }
            UiEvent::ConfigChanged(file) => cx.emit(ChatEvent::ConfigChanged(file)),
            UiEvent::Approval(value) => {
                if let Some(approval) = crate::state::tool_policy::PendingApproval::from_json(&value) {
                    let background = self.active_session_id.as_deref() != Some(approval.session.as_str());
                    self.approvals.retain(|pending| pending.id != approval.id);
                    self.approvals.push(approval.clone());
                    if background {
                        // Another session is parked on this: say so, or nobody
                        // will look at it.
                        self.toast(
                            ToastVariant::Default,
                            tf("approval.background", &[("tool", approval.tool.clone())]),
                            Some(approval.subject.clone()),
                            cx,
                        );
                    }
                    cx.notify();
                }
            }
            UiEvent::ApprovalResolved(id) => {
                if self.approvals.iter().any(|pending| pending.id == id) {
                    self.approvals.retain(|pending| pending.id != id);
                    cx.notify();
                }
            }
        }
    }

    fn handle_transcript(&mut self, payload: Value, cx: &mut Context<Self>) {
        if let Some(session_id) = payload.get("sessionId").and_then(Value::as_str) {
            if self.active_session_id.as_deref() != Some(session_id) {
                return;
            }
        }
        self.apply_transcript(Some(payload), cx);
    }

    fn apply_transcript(&mut self, payload: Option<Value>, cx: &mut Context<Self>) {
        self.switching = false;
        self.streaming = false;
        self.drop_deltas();
        self.step_offset = 0;
        let mut messages = transcript_payload_messages(payload.as_ref());
        let run_error = payload
            .as_ref()
            .and_then(|p| p.get("runError"))
            .and_then(Value::as_str)
            .filter(|error| !error.is_empty());
        if let Some(error) = run_error {
            let session_suffix = payload
                .as_ref()
                .and_then(|p| p.get("sessionId"))
                .and_then(Value::as_str)
                .unwrap_or("run");
            messages.push(DisplayMessage {
                id: format!("msg-err-{session_suffix}"),
                role: Role::Assistant,
                content: String::new(),
                blocks: vec![],
                attachments: vec![],
                created_at: now_iso(),
                error_message: Some(error.to_string()),
                interrupted: false,
            });
        }
        self.messages = messages;
        self.transcript_revision = self.transcript_revision.wrapping_add(1);
        self.retrying = None;
        cx.notify();
    }

    fn handle_agent_event(&mut self, evt: FrontendEvent, cx: &mut Context<Self>) {
        if self.active_session_id.as_deref() != Some(evt.session_id.as_str()) {
            return;
        }
        if self.switching {
            return;
        }
        let data = evt.data;
        match evt.event_type.as_str() {
            "auto_retry_start" => {
                let attempt = data.get("attempt").and_then(Value::as_u64).unwrap_or(1).max(1) as u32;
                let max_attempts = data
                    .get("max_attempts")
                    .and_then(Value::as_u64)
                    .unwrap_or(attempt as u64) as u32;
                self.drop_deltas();
                self.streaming = true;
                self.pending_run = None;
                self.retrying = Some(RetryState {
                    attempt,
                    max_attempts,
                });
                drop_assistant_step(&mut self.messages, self.step_offset);
                cx.notify();
            }
            "auto_retry_end" => {
                self.retrying = None;
                cx.notify();
            }
            "queue_update" => {
                self.queued = queued_from_queue_update(&data);
                cx.notify();
            }
            "queue_error" => {
                let text = data.get("text").and_then(Value::as_str);
                let message = data
                    .get("message")
                    .map(|m| m.as_str().unwrap_or("Unknown error").to_string())
                    .unwrap_or_else(|| "Unknown error".to_string());
                remove_queued_chip(&mut self.queued, text);
                let description =
                    tf("composer.queueFailedHint", &[("message", message)]);
                self.toast(
                    ToastVariant::Error,
                    t("composer.queueFailed"),
                    Some(description),
                    cx,
                );
                cx.notify();
            }
            "message_start" => {
                let Some(message) = data.get("message") else {
                    return;
                };
                let role = message.get("role").and_then(Value::as_str).unwrap_or("");
                let raw_blocks: Vec<Value> = message
                    .get("content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if role != "assistant" {
                    if role == "user" {
                        let text = extract_text(&raw_blocks);
                        let blocks = to_blocks(&raw_blocks);
                        deliver_queued_user_message(
                            &mut self.messages,
                            &mut self.queued,
                            &text,
                            blocks,
                        );
                        cx.notify();
                    }
                    return;
                }
                self.streaming = true;
                self.pending_run = None;
                self.retrying = None;
                let blocks = to_blocks(&raw_blocks);
                let text = extract_text(&raw_blocks);
                let (error_message, interrupted) = terminal_flags(message);
                self.step_offset = append_assistant_step(
                    &mut self.messages,
                    blocks,
                    text,
                    error_message,
                    interrupted,
                );
                cx.notify();
            }
            "text_delta" | "thinking_delta" | "toolcall_start" | "toolcall_delta"
            | "toolcall_end" => {
                self.queue_delta(evt.event_type, data, cx);
            }
            "message_done" | "message_end" => {
                let Some(message) = data.get("message") else {
                    return;
                };
                if message.get("role").and_then(Value::as_str) != Some("assistant") {
                    return;
                }
                let Some(raw_blocks) = message.get("content").and_then(Value::as_array) else {
                    return;
                };
                let blocks = to_blocks(raw_blocks);
                let (error_message, interrupted) = terminal_flags(message);
                self.drop_deltas();
                replace_assistant_step(
                    &mut self.messages,
                    self.step_offset,
                    blocks,
                    error_message,
                    Some(interrupted),
                );
                cx.notify();
            }
            "run_error" => {
                let text = data
                    .get("message")
                    .map(|m| m.as_str().unwrap_or("Unknown error").to_string())
                    .unwrap_or_else(|| "Unknown error".to_string());
                self.streaming = false;
                self.retrying = None;
                self.messages.push(DisplayMessage {
                    id: next_id("msg-err"),
                    role: Role::Assistant,
                    content: String::new(),
                    blocks: vec![],
                    attachments: vec![],
                    created_at: now_iso(),
                    error_message: Some(text.clone()),
                    interrupted: false,
                });
                self.toast(ToastVariant::Error, "Run failed", Some(text), cx);
                cx.notify();
            }
            "tool_execution_start" => {
                let id = data
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let name = data
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                apply_tool_execution(
                    &mut self.messages,
                    &ToolExecutionEvent {
                        phase: "start",
                        id,
                        name,
                        partial: None,
                        result: None,
                        is_error: false,
                        details: None,
                        images: vec![],
                    },
                );
                cx.notify();
            }
            "tool_execution_update" => {
                let id = data
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let name = data
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let (partial, details, images) = match data.get("partial_result") {
                    Some(value) => {
                        let (text, details, images) = tool_result_payload(value);
                        (Some(text), details, images)
                    }
                    None => (None, None, vec![]),
                };
                let has_details = details.is_some();
                apply_tool_execution(
                    &mut self.messages,
                    &ToolExecutionEvent {
                        phase: "update",
                        id,
                        name,
                        partial,
                        result: None,
                        is_error: false,
                        details,
                        images,
                    },
                );
                if has_details {
                    self.transcript_revision = self.transcript_revision.wrapping_add(1);
                }
                cx.notify();
            }
            "tool_execution_end" => {
                let id = data
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let name = data
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let is_error = data
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let (result, details, images) = match data.get("result") {
                    Some(value) => tool_result_payload(value),
                    None => (String::new(), None, vec![]),
                };
                apply_tool_execution(
                    &mut self.messages,
                    &ToolExecutionEvent {
                        phase: "end",
                        id,
                        name,
                        partial: None,
                        result: Some(result),
                        is_error,
                        details,
                        images,
                    },
                );
                self.transcript_revision = self.transcript_revision.wrapping_add(1);
                cx.notify();
            }
            _ => {}
        }
    }

    fn queue_delta(&mut self, event_type: String, data: Value, cx: &mut Context<Self>) {
        self.delta_queue.push(StreamDelta {
            event_type,
            data,
            offset: self.step_offset,
        });
        if self.pending_flush {
            return;
        }
        self.pending_flush = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
            let _ = this.update(cx, |store, cx| store.flush_deltas(cx));
        })
        .detach();
    }

    fn flush_deltas(&mut self, cx: &mut Context<Self>) {
        self.pending_flush = false;
        if self.delta_queue.is_empty() {
            return;
        }
        let batch: Vec<StreamDelta> = std::mem::take(&mut self.delta_queue);
        apply_delta_batch(&mut self.messages, &batch);
        cx.notify();
    }

    fn drop_deltas(&mut self) {
        self.pending_flush = false;
        self.delta_queue.clear();
    }
}

// ── Helpers ─────────────────────────────────────────────────

pub fn base_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_string()
}

fn terminal_flags(message: &Value) -> (Option<String>, bool) {
    let interrupted = message.get("stopReason").and_then(Value::as_str) == Some("aborted");
    let error = if interrupted {
        None
    } else {
        message
            .get("errorMessage")
            .and_then(Value::as_str)
            .filter(|error| !error.is_empty())
            .map(str::to_string)
    };
    (error, interrupted)
}

fn transcript_payload_messages(payload: Option<&Value>) -> Vec<DisplayMessage> {
    let transcript = payload
        .and_then(|p| p.get("transcript"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    transcript_to_display(&transcript)
}

pub fn composer_options(
    images: &[ComposerImage],
    files: &[ComposerFile],
    behavior: Option<String>,
) -> Value {
    let mut map = serde_json::Map::new();
    if !images.is_empty() {
        map.insert(
            "images".into(),
            serde_json::to_value(images).unwrap_or(Value::Null),
        );
    }
    if !files.is_empty() {
        map.insert(
            "files".into(),
            serde_json::to_value(files).unwrap_or(Value::Null),
        );
    }
    if let Some(behavior) = behavior {
        map.insert("streamingBehavior".into(), json!(behavior));
    }
    Value::Object(map)
}

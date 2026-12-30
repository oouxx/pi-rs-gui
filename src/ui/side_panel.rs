//! Side panel of the chat: the workspace's files, its git changes and the
//! session's subagent runs.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, img, px, AnyElement, ClickEvent, Context, Entity, EventEmitter,
    InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::Disableable as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use serde_json::Value;

use crate::backend::Backend;
use crate::chat_model::{Block, ToolStatus};
use crate::chat_store::ChatStore;
use crate::i18n::{t, tf};
use crate::service;
use crate::ui::message::{
    has_subagent_steps, render_diff, subagent_result_running, subagent_tool_line,
};

#[derive(Clone, Debug)]
pub enum SidePanelEvent {
    /// The reader asked the session's agent about a file's changes.
    AskAgent(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SideTab {
    Files,
    Changes,
    Subagents,
}

impl SideTab {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Changes => "changes",
            Self::Subagents => "subagents",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "files" => Some(Self::Files),
            "changes" => Some(Self::Changes),
            "subagents" => Some(Self::Subagents),
            _ => None,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Files => t("side.files"),
            Self::Changes => t("side.changes"),
            Self::Subagents => t("side.subagents"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Files => IconName::Folder,
            Self::Changes => IconName::FilePen,
            Self::Subagents => IconName::Bot,
        }
    }
}

#[derive(Clone)]
struct TextView {
    path: String,
    text: Option<String>,
    error: Option<String>,
}

fn is_markdown(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".mdx")
}

fn is_image(path: &str) -> bool {
    let lower = path.to_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

#[derive(Clone, Default)]
struct SubagentRun {
    /// The subagent tool call this run belongs to, and which of its results.
    call_id: String,
    result: usize,
    agent: String,
    task: String,
    output: String,
    error: String,
    failed: bool,
    running: bool,
    /// The whole tool call is still in flight (its toolResult is not on disk yet).
    call_running: bool,
    /// Compact live transcript from the latest `tool_execution_update`.
    transcript: Vec<Value>,
}

pub struct SidePanel {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    tab: SideTab,
    cwd: Option<String>,
    loading: bool,
    error: Option<String>,
    gen: u64,
    files_rel: String,
    files: Vec<Value>,
    file_open: Option<TextView>,
    changes: Vec<Value>,
    changes_loaded: bool,
    diff_open: Option<TextView>,
    subagents: Vec<SubagentRun>,
    subagent_open: Option<usize>,
    /// `call id#result` → that run's nested messages, once asked for.
    subagent_messages: Option<(String, Vec<Value>)>,
    subagent_loading: Option<String>,
    last_messages: usize,
    last_transcript_revision: u64,
    last_streaming: bool,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SidePanelEvent> for SidePanel {}

impl SidePanel {
    pub fn new(cx: &mut Context<Self>, backend: Arc<Backend>, chat: Entity<ChatStore>) -> Self {
        let subscriptions = vec![cx.observe(&chat, |this, chat, cx| {
            this.on_chat_changed(chat, cx);
        })];
        Self {
            backend,
            chat,
            tab: SideTab::Files,
            cwd: None,
            loading: false,
            error: None,
            gen: 0,
            files_rel: String::new(),
            files: vec![],
            file_open: None,
            changes: vec![],
            changes_loaded: false,
            diff_open: None,
            subagents: vec![],
            subagent_open: None,
            subagent_messages: None,
            subagent_loading: None,
            last_messages: 0,
            last_transcript_revision: 0,
            last_streaming: false,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn on_chat_changed(&mut self, _chat: Entity<ChatStore>, cx: &mut Context<Self>) {
        let cwd = self.chat.read(cx).active_cwd();
        let messages = self.chat.read(cx).messages.len();
        let transcript_revision = self.chat.read(cx).transcript_revision;
        let streaming = self.chat.read(cx).streaming;
        let finished = self.last_streaming && !streaming;
        self.last_streaming = streaming;
        let mut changed = false;
        if cwd != self.cwd {
            self.cwd = cwd;
            self.reset();
            changed = true;
        }
        if self.tab == SideTab::Subagents
            && (messages != self.last_messages
                || transcript_revision != self.last_transcript_revision
                || finished)
        {
            changed = true;
        }
        // A finished run may have changed the working tree: show it as it is
        // now, unless the reader is looking at one file's diff.
        if finished && self.tab == SideTab::Changes && self.diff_open.is_none() {
            self.load_changes(cx);
        }
        if changed {
            self.reload(cx);
            cx.notify();
        }
    }

    fn reset(&mut self) {
        self.gen += 1;
        self.loading = false;
        self.error = None;
        self.files_rel.clear();
        self.files.clear();
        self.file_open = None;
        self.changes.clear();
        self.changes_loaded = false;
        self.diff_open = None;
        self.subagents.clear();
        self.subagent_open = None;
        self.scroll = ScrollHandle::new();
    }

    pub fn set_tab(&mut self, tab: SideTab, cx: &mut Context<Self>) {
        if self.tab == tab {
            self.reload(cx);
        } else {
            self.tab = tab;
            self.error = None;
            self.reload(cx);
        }
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.chat.read(cx).active_session_id.is_none() {
            return;
        }
        if self.cwd.is_none() {
            self.cwd = self.chat.read(cx).active_cwd();
        }
        match self.tab {
            SideTab::Files => self.load_dir(self.files_rel.clone(), cx),
            SideTab::Changes => self.load_changes(cx),
            SideTab::Subagents => self.collect_subagents(cx),
        }
    }

    // ── Files ──

    fn load_dir(&mut self, rel: String, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        self.gen += 1;
        let gen = self.gen;
        self.files_rel = rel.clone();
        self.file_open = None;
        self.loading = true;
        self.error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::list_dir(cwd, rel).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.gen != gen {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(entries) => this.files = entries,
                    Err(error) => {
                        this.files.clear();
                        this.error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        self.gen += 1;
        let gen = self.gen;
        self.loading = true;
        self.error = None;
        if is_image(&path) {
            self.loading = false;
            self.file_open = Some(TextView {
                path,
                text: None,
                error: None,
            });
            cx.notify();
            return;
        }
        let backend = self.backend.clone();
        let shown = path.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::read_workspace_file(cwd, path).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.gen != gen {
                    return;
                }
                this.loading = false;
                this.file_open = Some(match result {
                    Ok(text) => TextView {
                        path: shown,
                        text: Some(text),
                        error: None,
                    },
                    Err(error) => TextView {
                        path: shown,
                        text: None,
                        error: Some(error.to_string()),
                    },
                });
                cx.notify();
            });
        })
        .detach();
    }

    // ── Changes ──

    fn load_changes(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        self.gen += 1;
        let gen = self.gen;
        self.loading = true;
        self.error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::git_status(cwd).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.gen != gen {
                    return;
                }
                this.loading = false;
                this.changes_loaded = true;
                match result {
                    Ok(items) => {
                        this.changes = items;
                        this.diff_open = None;
                    }
                    Err(error) => {
                        this.changes.clear();
                        this.error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_diff(&mut self, path: String, untracked: bool, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        self.gen += 1;
        let gen = self.gen;
        self.loading = true;
        self.error = None;
        let backend = self.backend.clone();
        let shown = path.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::git_diff(cwd, path, untracked).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.gen != gen {
                    return;
                }
                this.loading = false;
                this.diff_open = Some(match result {
                    Ok(text) => TextView {
                        path: shown,
                        text: Some(text),
                        error: None,
                    },
                    Err(error) => TextView {
                        path: shown,
                        text: None,
                        error: Some(error.to_string()),
                    },
                });
                cx.notify();
            });
        })
        .detach();
    }

    // ── Subagents ──

    fn collect_subagents(&mut self, cx: &mut Context<Self>) {
        self.last_messages = self.chat.read(cx).messages.len();
        self.last_transcript_revision = self.chat.read(cx).transcript_revision;
        let mut runs: Vec<SubagentRun> = Vec::new();
        for message in &self.chat.read(cx).messages {
            for block in &message.blocks {
                let call = match block {
                    Block::ToolCall(call) if call.name == "subagent" => call,
                    _ => continue,
                };
                let Some(details) = call.details.clone() else {
                    continue;
                };
                let call_id = call.id.clone().unwrap_or_default();
                runs.extend(subagent_runs(
                    &call_id,
                    &details,
                    call.status == Some(ToolStatus::Running),
                ));
            }
        }
        if let Some(open) = self.subagent_open {
            if open >= runs.len() {
                self.subagent_open = None;
            }
        }
        self.subagents = runs;
    }

    /// Read a subagent run's own conversation out of the session file.
    fn load_subagent_messages(&mut self, call_id: String, index: usize, cx: &mut Context<Self>) {
        let key = format!("{call_id}#{index}");
        self.subagent_loading = Some(key.clone());
        cx.notify();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::subagent_details(&store, call_id).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.subagent_loading = None;
                match result {
                    Ok(details) => {
                        let messages = details
                            .get("results")
                            .and_then(Value::as_array)
                            .and_then(|results| results.get(index))
                            .and_then(|result| result.get("messages"))
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        this.subagent_messages = Some((key, messages));
                    }
                    Err(error) => {
                        this.error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Render ──

    fn render_files(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut body = v_flex().w_full().gap_1();
        let mut crumbs = h_flex().w_full().gap_1().items_center();
        if !self.files_rel.is_empty() {
            let parent = self
                .files_rel
                .rsplit_once('/')
                .map(|(head, _)| head.to_string())
                .unwrap_or_default();
            crumbs = crumbs.child(
                Button::new("side-files-up")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::ArrowUp).size(px(12.)))
                    .tooltip(t("side.up"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.load_dir(parent.clone(), cx);
                    })),
            );
        }
        crumbs = crumbs.child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(11.))
                .text_color(theme.muted_foreground)
                .child(if self.files_rel.is_empty() {
                    t("side.workspaceRoot")
                } else {
                    self.files_rel.clone()
                }),
        );
        body = body.child(crumbs);

        for entry in self.files.clone() {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let path = entry
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let is_dir = entry
                .get("isDir")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let hover = theme.muted.opacity(0.5);
            body = body.child(
                h_flex()
                    .id(SharedString::from(format!("side-entry-{path}")))
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if is_dir {
                            this.load_dir(path.clone(), cx);
                        } else {
                            this.open_file(path.clone(), cx);
                        }
                    }))
                    .child(
                        Icon::new(if is_dir {
                            IconName::Folder
                        } else {
                            IconName::FileText
                        })
                        .size(px(13.))
                        .text_color(theme.muted_foreground),
                    )
                    .child(div().min_w_0().flex_1().truncate().text_xs().child(name)),
            );
        }
        body.into_any_element()
    }

    fn render_changes(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut body = v_flex().w_full().gap_1();
        for item in self.changes.clone() {
            let path = item
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let code = item
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let untracked = item
                .get("untracked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let color = if untracked || code.starts_with('?') {
                theme.primary
            } else if code.contains('D') {
                theme.danger
            } else {
                theme.success
            };
            let hover = theme.muted.opacity(0.5);
            let click_path = path.clone();
            body = body.child(
                h_flex()
                    .id(SharedString::from(format!("side-change-{path}")))
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_diff(click_path.clone(), untracked, cx);
                    }))
                    .child(
                        div()
                            .w(px(18.))
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .font_family(theme.mono_font_family.clone())
                            .text_color(color)
                            .child(if untracked { "?".to_string() } else { code }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .child(path),
                    ),
            );
        }
        body.into_any_element()
    }

    fn render_subagents(&mut self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut body = v_flex().w_full().gap_2();
        for (index, run) in self.subagents.clone().into_iter().enumerate() {
            let open = self.subagent_open == Some(index);
            let mut card = v_flex().w_full().gap_1();
            let mut head = h_flex().id(SharedString::from(format!("side-subagent-{index}")));
            head = head
                .w_full()
                .px_2()
                .py_1()
                .rounded_md()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .hover({
                    let hover = theme.muted.opacity(0.5);
                    move |style| style.bg(hover)
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.subagent_open = if this.subagent_open == Some(index) {
                        None
                    } else {
                        Some(index)
                    };
                    cx.notify();
                }))
                .child(if run.running {
                    h_flex()
                        .size(px(13.))
                        .items_center()
                        .justify_center()
                        .child(Spinner::new().xsmall().color(theme.primary))
                        .into_any_element()
                } else {
                    Icon::new(if run.failed {
                        IconName::CircleX
                    } else {
                        IconName::Bot
                    })
                    .size(px(13.))
                    .text_color(if run.failed {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .into_any_element()
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(run.agent.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(run.task.clone()),
                )
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(12.))
                    .text_color(theme.muted_foreground.opacity(0.6)),
                );
            card = card.child(head);
            if open {
                let key = format!("{}#{}", run.call_id, run.result);
                let has_loaded = self
                    .subagent_messages
                    .as_ref()
                    .is_some_and(|(loaded, _)| *loaded == key);
                let live = has_subagent_steps(&run.transcript);
                if !run.error.is_empty() {
                    card = card.child(
                        div()
                            .w_full()
                            .pl(px(22.))
                            .pr(px(2.))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(theme.danger)
                            .child(run.error.clone()),
                    );
                } else if !has_loaded && !live && !run.output.is_empty() {
                    card = card.child(
                        div()
                            .w_full()
                            .pl(px(22.))
                            .pr(px(2.))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(theme.foreground.opacity(0.9))
                            .child(run.output.clone()),
                    );
                }
                let loaded = self
                    .subagent_messages
                    .as_ref()
                    .filter(|(loaded, _)| *loaded == key);
                match loaded {
                    Some((_, messages)) => {
                        card = card.child(render_subagent_messages(messages, theme));
                    }
                    None => {
                        // While the call is running its result is not in the
                        // session file yet; draw the compact live transcript
                        // shipped with the update instead.
                        if live {
                            card = card.child(render_subagent_messages(&run.transcript, theme));
                        }
                        if !run.call_id.is_empty() && !run.call_running {
                            let call_id = run.call_id.clone();
                            let index = run.result;
                            let loading = self.subagent_loading.as_deref() == Some(key.as_str());
                            card = card.child(
                                h_flex().pl(px(22.)).pt(px(2.)).child(
                                    Button::new(SharedString::from(format!("subagent-full-{key}")))
                                        .ghost()
                                        .xsmall()
                                        .disabled(loading)
                                        .label(if loading {
                                            t("side.loading")
                                        } else {
                                            t("side.subagentConversation")
                                        })
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.load_subagent_messages(
                                                call_id.clone(),
                                                index,
                                                cx,
                                            );
                                        })),
                                ),
                            );
                        }
                    }
                }
            }
            body = body.child(card);
        }
        body.into_any_element()
    }
}

/// A subagent's own conversation: label + text per message, tool calls inline.
fn render_subagent_messages(messages: &[Value], theme: &Theme) -> AnyElement {
    let mut list = v_flex().w_full().pl(px(22.)).pt(px(2.)).gap_1();
    for message in messages.iter().take(200) {
        let role = message.get("role").and_then(Value::as_str).unwrap_or("");
        let (label, color) = match role {
            "user" => (t("side.subagentYou"), theme.muted_foreground),
            "assistant" => (t("side.subagentAgent"), theme.foreground),
            "toolResult" => (t("side.subagentTool"), theme.muted_foreground),
            other => (other.to_string(), theme.muted_foreground),
        };
        if role == "assistant" {
            let Some(blocks) = message.get("content").and_then(Value::as_array) else {
                continue;
            };
            for block in blocks {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = block
                            .get("text")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("");
                        if text.is_empty() {
                            continue;
                        }
                        list = list.child(subagent_text_row(&label, color, text));
                    }
                    Some("toolCall") => {
                        let Some(line) = subagent_tool_line(block) else {
                            continue;
                        };
                        list = list.child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(format!("→ {line}")),
                        );
                    }
                    _ => {}
                }
            }
            continue;
        }
        let text = match message.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        list = list.child(subagent_text_row(&label, color, text));
    }
    list.into_any_element()
}

fn subagent_text_row(label: &str, color: gpui::Hsla, text: &str) -> AnyElement {
    v_flex()
        .w_full()
        .gap_0p5()
        .child(
            div()
                .text_size(px(10.))
                .text_color(color.opacity(0.7))
                .child(label.to_string()),
        )
        .child(
            div()
                .w_full()
                .text_size(px(11.5))
                .line_height(px(17.))
                .text_color(color)
                .child(crate::ui::ellipsize(text, 2000)),
        )
        .into_any_element()
}

/// `details.results[]` of a subagent tool call → one run per subagent.
fn subagent_runs(call_id: &str, details: &Value, call_running: bool) -> Vec<SubagentRun> {
    let Some(results) = details.get("results").and_then(Value::as_array) else {
        return vec![];
    };
    results
        .iter()
        .enumerate()
        .filter_map(|(result_index, result)| {
            let record = result.as_object()?;
            let stop = record
                .get("stopReason")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let exit_code = record
                .get("exitCode")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let error = record
                .get("errorMessage")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let running = call_running && subagent_result_running(exit_code, stop);
            let failed = !running
                && (exit_code != 0 || !error.is_empty() || stop == "error" || stop == "aborted");
            let transcript = record
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Some(SubagentRun {
                call_id: call_id.to_string(),
                result: result_index,
                agent: record
                    .get("agent")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                task: record
                    .get("task")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                output: record
                    .get("messages")
                    .and_then(Value::as_array)
                    .map(|messages| last_assistant_text(messages))
                    .unwrap_or_default(),
                error,
                failed,
                running,
                call_running,
                transcript,
            })
        })
        .collect()
}

fn last_assistant_text(messages: &[Value]) -> String {
    for message in messages.iter().rev() {
        if message.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let text = match message.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if !text.trim().is_empty() {
            return text;
        }
    }
    String::new()
}

impl Render for SidePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tab = self.tab;
        let mut header = h_flex()
            .w_full()
            .flex_shrink_0()
            .px_2()
            .h(px(36.))
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(theme.border);
        for candidate in [SideTab::Files, SideTab::Changes, SideTab::Subagents] {
            let active = candidate == tab;
            let hover = theme.muted.opacity(0.6);
            header = header.child(
                h_flex()
                    .id(SharedString::from(format!("side-tab-{}", candidate.as_str())))
                    .px_2()
                    .h(px(24.))
                    .rounded_md()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .when(active, |el| el.bg(theme.secondary))
                    .when(!active, |el| el.hover(move |style| style.bg(hover)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_tab(candidate, cx);
                    }))
                    .child(
                        Icon::new(candidate.icon())
                            .size(px(13.))
                            .text_color(if active {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(if active {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            })
                            .child(candidate.label()),
                    ),
            );
        }
        header = header.child(div().flex_1()).child(
            Button::new("side-refresh")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::RefreshCw).size(px(12.)))
                .tooltip(t("side.refresh"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
        );

        let mut content = v_flex()
            .id("side-panel-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_2();

        if let Some(error) = self.error.clone() {
            content = content.child(
                div()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(error),
            );
        } else if self.loading {
            content = content.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("side.loading")),
            );
        } else {
            match tab {
                SideTab::Files => match self.file_open.clone() {
                    Some(view) => {
                        content = content.child(self.render_text_view(view, &theme, cx));
                    }
                    None => {
                        if self.files.is_empty() && self.cwd.is_some() {
                            content = content.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(t("side.empty")),
                            );
                        } else {
                            content = content.child(self.render_files(&theme, cx));
                        }
                    }
                },
                SideTab::Changes => match self.diff_open.clone() {
                    Some(view) => {
                        content = content.child(self.render_diff_view(view, &theme, cx));
                    }
                    None => {
                        if self.changes.is_empty() && self.changes_loaded {
                            content = content.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(t("side.noChanges")),
                            );
                        } else {
                            content = content.child(self.render_changes(&theme, cx));
                        }
                    }
                },
                SideTab::Subagents => {
                    if self.subagents.is_empty() {
                        content = content.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(t("side.noSubagents")),
                        );
                    } else {
                        content = content.child(self.render_subagents(&theme, cx));
                    }
                }
            }
        }

        v_flex()
            .size_full()
            .bg(theme.background)
            .border_l_1()
            .border_color(theme.border)
            .child(header)
            .child(content)
    }
}

impl SidePanel {
    fn render_text_view(
        &mut self,
        view: TextView,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut root = v_flex().w_full().gap_1();
        let mut head = h_flex().w_full().gap_1().items_center().pb_1();
        head = head.child(
            Button::new("side-file-back")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::ChevronLeft).size(px(12.)))
                .tooltip(t("side.back"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.file_open = None;
                    cx.notify();
                })),
        );
        head = head.child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(11.))
                .text_color(theme.muted_foreground)
                .child(view.path.clone()),
        );
        root = root.child(head);
        if let Some(error) = view.error {
            root = root.child(div().text_xs().text_color(theme.danger).child(error));
        } else if is_image(&view.path) {
            if let Some(source) = self.image_source(&view.path) {
                root = root.child(
                    img(source)
                        .w_full()
                        .max_h(px(520.))
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border),
                );
            }
        } else if let Some(text) = view.text {
            if is_markdown(&view.path) {
                root = root.child(crate::ui::message::render_markdown(
                    &format!("side-md-{}", view.path),
                    &text,
                    cx,
                ));
            } else {
                root = root.child(
                    div()
                        .w_full()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .font_family(theme.mono_font_family.clone())
                        .whitespace_normal()
                        .child(text),
                );
            }
        }
        root.into_any_element()
    }

    /// An image of the workspace as a path the element can load.
    fn image_source(&self, rel: &str) -> Option<gpui::ImageSource> {
        let cwd = self.cwd.as_deref()?;
        Some(gpui::ImageSource::from(std::path::PathBuf::from(cwd).join(rel)))
    }

    fn render_diff_view(&mut self, view: TextView, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut root = v_flex().w_full().gap_1();
        let head = h_flex()
            .w_full()
            .gap_1()
            .items_center()
            .pb_1()
            .child(
                Button::new("side-diff-back")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::ChevronLeft).size(px(12.)))
                    .tooltip(t("side.back"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.diff_open = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child(view.path.clone()),
            )
            .child({
                let path = view.path.clone();
                Button::new("side-diff-ask")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::MessageSquare).size(px(12.)))
                    .tooltip(t("side.askAgent"))
                    .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
                        cx.emit(SidePanelEvent::AskAgent(tf(
                            "side.askAgentPrompt",
                            &[("path", path.clone())],
                        )));
                    }))
            });
        root = root.child(head);
        if let Some(error) = view.error {
            root = root.child(div().text_xs().text_color(theme.danger).child(error));
        } else if let Some(text) = view.text {
            root = root.child(render_diff("side-diff", &text, false, None, theme));
        }
        root.into_any_element()
    }
}

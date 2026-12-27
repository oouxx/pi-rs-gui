//! Side panel of the chat: the workspace's files, its git changes and the
//! session's subagent runs.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, ClickEvent, Context, Entity, EventEmitter,
    InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use serde_json::Value;

use crate::backend::Backend;
use crate::chat_model::Block;
use crate::chat_store::ChatStore;
use crate::i18n::{t, tf};
use crate::service;
use crate::ui::message::render_diff;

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

#[derive(Clone, Default)]
struct SubagentRun {
    agent: String,
    task: String,
    output: String,
    error: String,
    failed: bool,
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
    last_messages: usize,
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
            last_messages: 0,
            last_streaming: false,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn on_chat_changed(&mut self, _chat: Entity<ChatStore>, cx: &mut Context<Self>) {
        let cwd = self.chat.read(cx).active_cwd();
        let messages = self.chat.read(cx).messages.len();
        let streaming = self.chat.read(cx).streaming;
        let finished = self.last_streaming && !streaming;
        self.last_streaming = streaming;
        let mut changed = false;
        if cwd != self.cwd {
            self.cwd = cwd;
            self.reset();
            changed = true;
        }
        if self.tab == SideTab::Subagents && messages != self.last_messages {
            self.collect_subagents(cx);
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
                runs.extend(subagent_runs(&details));
            }
        }
        if let Some(open) = self.subagent_open {
            if open >= runs.len() {
                self.subagent_open = None;
            }
        }
        self.subagents = runs;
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
                .child(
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
                    }),
                )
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
                let text = if !run.error.is_empty() {
                    run.error.clone()
                } else {
                    run.output.clone()
                };
                if !text.is_empty() {
                    card = card.child(
                        div()
                            .w_full()
                            .pl(px(22.))
                            .pr(px(2.))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(theme.foreground.opacity(0.9))
                            .child(text),
                    );
                }
            }
            body = body.child(card);
        }
        body.into_any_element()
    }
}

/// `details.results[]` of a subagent tool call → one run per subagent.
fn subagent_runs(details: &Value) -> Vec<SubagentRun> {
    let Some(results) = details.get("results").and_then(Value::as_array) else {
        return vec![];
    };
    results
        .iter()
        .filter_map(|result| {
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
            let failed =
                exit_code != 0 || !error.is_empty() || stop == "error" || stop == "aborted";
            Some(SubagentRun {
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
                .child(view.path),
        );
        root = root.child(head);
        if let Some(error) = view.error {
            root = root.child(div().text_xs().text_color(theme.danger).child(error));
        } else if let Some(text) = view.text {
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
        root.into_any_element()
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

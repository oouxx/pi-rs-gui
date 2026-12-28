//! Chat view: header (workspace, model, context usage), transcript timeline,
//! find-in-chat and the composer.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Image,
    ImageSource, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable, ResizableState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use serde_json::Value;

use crate::backend::Backend;
use crate::chat_model::{canonical_thinking_level, thinking_level_options};
use crate::chat_store::{ChatStore, ToastVariant};
use crate::i18n::{t, tf};
use crate::service;
use crate::ui::composer::Composer;
use crate::ui::message::{render_message, resolve_image_source};
use crate::ui::root::AppRoot;
use crate::ui::side_panel::{SidePanel, SidePanelEvent, SideTab};
use crate::ui::terminal::{TerminalDock, TerminalEvent};
use crate::ui::{format_tokens, json_str, workspace_label, SessionInfo, SessionModelState, SessionUsage};

const PAGE_SIZE: usize = 50;

pub struct FindState {
    pub open: bool,
    pub active: usize,
    pub matches: Vec<(usize, String)>,
}

pub struct ChatView {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    shell: gpui::WeakEntity<AppRoot>,
    composer: Entity<Composer>,
    terminal_dock: Entity<TerminalDock>,
    side_panel: Entity<SidePanel>,
    resizable_state: Entity<ResizableState>,
    side_state: Entity<ResizableState>,
    focus_handle: FocusHandle,
    find_input: Entity<InputState>,
    model_search: Entity<InputState>,

    providers: Vec<crate::ui::ProviderInfo>,
    models: Vec<crate::ui::ModelOption>,
    session_model: SessionModelState,
    usage: Option<SessionUsage>,
    session_info: Option<SessionInfo>,

    model_menu_open: bool,
    info_open: bool,
    folder_menu_open: bool,

    expanded: HashMap<String, bool>,
    image_cache: HashMap<String, Arc<Image>>,
    thinking_started: HashMap<String, Instant>,
    thinking_elapsed: HashMap<String, u64>,
    thinking_ticker: bool,
    tool_started: HashMap<String, Instant>,
    tool_elapsed: HashMap<String, u64>,
    tool_ticker: bool,
    scroll: ScrollHandle,
    stick_to_bottom: bool,
    visible_count: usize,
    last_session: Option<String>,
    last_streaming: bool,
    terminal_open: bool,
    pending_jump: Option<(String, String)>,
    highlight: Option<String>,
    side_panel_open: bool,
    side_tab: SideTab,
    find: FindState,
    _subscriptions: Vec<Subscription>,
}

fn menu_action_row(
    id: String,
    label: String,
    icon: IconName,
    accent: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(SharedString::from(id))
        .w_full()
        .h(px(32.))
        .px_2()
        .rounded_md()
        .gap_2()
        .items_center()
        .cursor_pointer()
        .text_size(px(12.5))
        .text_color(if accent {
            theme.foreground
        } else {
            theme.foreground.opacity(0.85)
        })
        .hover(|style| style.bg(theme.muted))
        .child(
            Icon::new(icon)
                .size(px(14.))
                .text_color(if accent {
                    theme.primary
                } else {
                    theme.muted_foreground
                }),
        )
        .child(div().min_w_0().flex_1().truncate().child(label))
}

impl ChatView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat: Entity<ChatStore>,
        shell: gpui::WeakEntity<AppRoot>,
    ) -> Self {
        let composer = cx.new(|cx| {
            Composer::new(window, cx, backend.clone(), chat.clone(), shell.clone())
        });
        let terminal_dock = cx.new(|cx| {
            TerminalDock::new(cx, backend.clone(), chat.clone(), shell.clone())
        });
        let side_panel = cx.new(|cx| SidePanel::new(cx, backend.clone(), chat.clone()));
        let resizable_state = cx.new(|_| ResizableState::default());
        let side_state = cx.new(|_| ResizableState::default());
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder(t("chat.findInChat")));
        let model_search = cx
            .new(|cx| InputState::new(window, cx).placeholder(t("models.typeToSearch")));
        let focus_handle = cx.focus_handle();

        let mut subscriptions = vec![];
        subscriptions.push(cx.subscribe(&find_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.recompute_find_matches(cx);
            }
        }));
        subscriptions.push(cx.subscribe(&model_search, |_this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));
        subscriptions.push(cx.observe(&chat, |this, chat, cx| {
            this.on_chat_changed(chat, cx);
        }));
        subscriptions.push(cx.subscribe(&terminal_dock, |this, _, event: &TerminalEvent, cx| {
            match event {
                TerminalEvent::ClosePanel => this.close_terminal(cx),
            }
        }));
        subscriptions.push(cx.subscribe(&side_panel, |this, _, event: &SidePanelEvent, cx| {
            match event {
                SidePanelEvent::AskAgent(text) => {
                    let text = text.clone();
                    let Some(handle) = cx.windows().into_iter().next() else {
                        return;
                    };
                    let composer = this.composer.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        composer.update(cx, |composer, cx| composer.set_text(&text, window, cx));
                        composer.update(cx, |composer, cx| composer.focus(window, cx));
                    });
                }
            }
        }));

        let mut view = Self {
            backend,
            chat,
            shell,
            composer,
            terminal_dock,
            side_panel,
            resizable_state,
            side_state,
            focus_handle,
            find_input,
            model_search,
            providers: vec![],
            models: vec![],
            session_model: SessionModelState::default(),
            usage: None,
            session_info: None,
            model_menu_open: false,
            info_open: false,
            folder_menu_open: false,
            expanded: HashMap::new(),
            image_cache: HashMap::new(),
            thinking_started: HashMap::new(),
            thinking_elapsed: HashMap::new(),
            thinking_ticker: false,
            tool_started: HashMap::new(),
            tool_elapsed: HashMap::new(),
            tool_ticker: false,
            scroll: ScrollHandle::new(),
            stick_to_bottom: true,
            visible_count: PAGE_SIZE,
            last_session: None,
            last_streaming: false,
            terminal_open: false,
            pending_jump: None,
            highlight: None,
            side_panel_open: false,
            side_tab: SideTab::Changes,
            find: FindState {
                open: false,
                active: 0,
                matches: vec![],
            },
            _subscriptions: subscriptions,
        };
        view.refresh_header(cx);
        view.schedule_header_retry(cx);
        view
    }

    // ── Public hooks used by the root / composer ──

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| composer.focus(window, cx));
    }

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = true;
        self.find_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_open {
            self.close_terminal(cx);
        } else {
            self.terminal_open = true;
            self.terminal_dock
                .update(cx, |dock, cx| dock.open(window, cx));
            cx.notify();
        }
    }

    pub fn terminal_open(&self) -> bool {
        self.terminal_open
    }

    /// Jump to one message of a conversation (a search hit): the message is
    /// un-paginated, scrolled to and highlighted for a moment.
    pub fn jump_to_message(
        &mut self,
        session_id: String,
        message_id: String,
        cx: &mut Context<Self>,
    ) {
        self.pending_jump = Some((session_id, message_id));
        self.stick_to_bottom = false;
        self.apply_pending_jump(cx);
        cx.notify();
    }

    fn apply_pending_jump(&mut self, cx: &mut Context<Self>) {
        let Some((session, target)) = self.pending_jump.clone() else {
            return;
        };
        let messages = self.chat.read(cx);
        if messages.active_session_id.as_deref() != Some(session.as_str()) {
            return;
        }
        let Some(index) = messages.messages.iter().position(|m| m.id == target) else {
            return;
        };
        let messages = &messages.messages;
        let total = messages.len();
        let mut visible = self.visible_count.max(PAGE_SIZE);
        if index < total.saturating_sub(visible) {
            visible = total - index;
        }
        self.visible_count = visible;
        let hidden = total.saturating_sub(visible);
        let child_index = (if hidden > 0 { 1 } else { 0 }) + (index - hidden);
        self.scroll.scroll_to_item(child_index);
        self.pending_jump = None;
        self.highlight = Some(target);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2600))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.highlight = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// Tool calls of the active session parked on a person's answer.
    fn pending_approvals(&self, cx: &Context<Self>) -> Vec<crate::state::tool_policy::PendingApproval> {
        let chat = self.chat.read(cx);
        let active = chat.active_session_id.as_deref();
        chat.approvals
            .iter()
            .filter(|approval| Some(approval.session.as_str()) == active)
            .cloned()
            .collect()
    }

    /// A run that died mid-tool leaves work the context still waits on.
    fn render_pending_run_bar(
        &mut self,
        pending: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let dangling = pending.get("dangling").and_then(Value::as_u64).unwrap_or(0);
        let label = if dangling > 0 {
            tf("pendingRun.dangling", &[("count", dangling.to_string())])
        } else {
            t("pendingRun.unanswered")
        };
        h_flex()
            .w_full()
            .flex_shrink_0()
            .px_6()
            .py_2()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(theme.primary.opacity(0.35))
            .bg(theme.primary.opacity(0.06))
            .child(
                Icon::new(IconName::CircleAlert)
                    .size(px(15.))
                    .text_color(theme.primary),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(label),
            )
            .child(
                Button::new("pending-run-resume")
                    .primary()
                    .xsmall()
                    .label(t("pendingRun.resume"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.chat.update(cx, |chat, cx| chat.resume_pending(cx));
                    })),
            )
            .into_any_element()
    }

    fn render_approval_bar(
        &mut self,
        pending: &[crate::state::tool_policy::PendingApproval],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(approval) = pending.first().cloned() else {
            return div().into_any_element();
        };
        let id_allow = approval.id.clone();
        let id_always = approval.id.clone();
        let id_deny = approval.id.clone();
        let others = pending.len().saturating_sub(1);
        h_flex()
            .w_full()
            .flex_shrink_0()
            .px_6()
            .py_2()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(theme.warning.opacity(0.35))
            .bg(theme.warning.opacity(0.08))
            .child(
                Icon::new(IconName::ShieldCheck)
                    .size(px(15.))
                    .text_color(theme.warning),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(tf("approval.title", &[("tool", approval.tool.clone())])),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(approval.subject.clone()),
            )
            .when(others > 0, |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .child(format!("+{others}")),
                )
            })
            .child(
                Button::new("approval-allow")
                    .primary()
                    .xsmall()
                    .label(t("approval.allow"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.chat.update(cx, |chat, cx| {
                            chat.answer_approval(id_allow.clone(), "allow", cx)
                        });
                    })),
            )
            .child(
                Button::new("approval-always")
                    .outline()
                    .xsmall()
                    .label(t("approval.always"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.chat.update(cx, |chat, cx| {
                            chat.answer_approval(id_always.clone(), "always", cx)
                        });
                    })),
            )
            .child(
                Button::new("approval-deny")
                    .ghost()
                    .xsmall()
                    .label(t("approval.deny"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.chat.update(cx, |chat, cx| {
                            chat.answer_approval(id_deny.clone(), "deny", cx)
                        });
                    })),
            )
            .into_any_element()
    }

    /// Re-read the session's draft into the composer (a stopped run gave its
    /// queued inputs back).
    pub fn reload_composer_draft(&mut self, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.reload_draft(cx));
        cx.notify();
    }

    /// Open the side panel on one tab (a command's handler).
    pub fn open_side_tab(&mut self, tab: SideTab, cx: &mut Context<Self>) {
        self.side_panel_open = true;
        self.side_tab = tab;
        self.side_panel.update(cx, |panel, cx| panel.set_tab(tab, cx));
        if let Some(session) = self.chat.read(cx).active_session_id.clone() {
            crate::prefs::set_side_panel_tab(&session, Some(tab.as_str()));
        }
        cx.notify();
    }

    /// Start a new context without a handoff note (the command palette's).
    pub fn reset_context(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let shell = self.shell.clone();
        cx.spawn(async move |_this, cx| {
            let result = backend
                .run(async move { service::reset_context(&store, None).await })
                .await;
            if let Err(error) = result {
                let _ = shell.update(cx, |root, cx| {
                    root.toast(
                        ToastVariant::Error,
                        t("chat.handoffFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// `/compact`: compact this session's context (the command palette's).
    pub fn compact_session(&mut self, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.run_slash("/compact", cx));
    }

    /// Open the terminal dock on a fresh tab.
    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminal_open {
            self.toggle_terminal(window, cx);
            return;
        }
        self.terminal_dock
            .update(cx, |dock, cx| dock.new_tab(cx));
        cx.notify();
    }

    pub fn toggle_side_panel(&mut self, cx: &mut Context<Self>) {
        let session = self.chat.read(cx).active_session_id.clone();
        if self.side_panel_open {
            self.side_panel_open = false;
            if let Some(session) = session {
                crate::prefs::set_side_panel_tab(&session, None);
            }
        } else {
            self.side_panel_open = true;
            let tab = self.side_tab;
            self.side_panel.update(cx, |panel, cx| panel.set_tab(tab, cx));
            if let Some(session) = session {
                crate::prefs::set_side_panel_tab(&session, Some(tab.as_str()));
            }
        }
        cx.notify();
    }

    fn close_terminal(&mut self, cx: &mut Context<Self>) {
        if !self.terminal_open {
            return;
        }
        self.terminal_open = false;
        self.terminal_dock
            .update(cx, |dock, cx| dock.shutdown(cx));
        cx.notify();
    }

    pub fn open_model_menu(&mut self, cx: &mut Context<Self>) {
        self.model_menu_open = true;
        cx.notify();
    }

    pub fn cycle_model(&mut self, direction: &str, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let direction = direction.to_string();
        let shell = self.shell.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::cycle_scoped_model(&store, direction).await })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Some(next)) => {
                    this.refresh_header(cx);
                    let provider = json_str(&next, "provider").to_string();
                    let model_id = json_str(&next, "modelId").to_string();
                    let _ = shell.update(cx, |root, cx| {
                        root.toast(
                            ToastVariant::Default,
                            format!("Model: {provider}/{model_id}"),
                            None,
                            cx,
                        );
                    });
                }
                Ok(None) => {
                    let _ = shell.update(cx, |root, cx| {
                        root.toast(
                            ToastVariant::Error,
                            t("chat.noModelsToCycle"),
                            None,
                            cx,
                        );
                    });
                }
                Err(error) => {
                    let _ = shell.update(cx, |root, cx| {
                        root.toast(
                            ToastVariant::Error,
                            t("chat.cycleFailed"),
                            Some(error.to_string()),
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
    }

    pub fn open_trust_dialog(&mut self, cx: &mut Context<Self>) {
        let cwd = self.chat.read(cx).active_cwd();
        let backend = self.backend.clone();
        let shell = self.shell.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::get_project_trust(cwd).await })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(info) => this.show_trust_dialog(info, cx),
                Err(error) => {
                    let _ = shell.update(cx, |root, cx| {
                        root.toast(
                            ToastVariant::Error,
                            t("chat.trustLoadFailed"),
                            Some(error.to_string()),
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
    }

    fn show_trust_dialog(&mut self, info: Value, cx: &mut Context<Self>) {
        let cwd = json_str(&info, "cwd").to_string();
        let decision = info.get("decision").and_then(Value::as_bool);
        let Some(handle) = cx.windows().into_iter().next() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            window.open_dialog(cx, move |dialog, _window, cx| {
                let theme = cx.theme().clone();
                let current = match decision {
                    Some(true) => t("chat.trusted"),
                    Some(false) => t("chat.ignored"),
                    None => t("chat.notSet"),
                };
                let make_handler = |cwd: String, value: Option<bool>| {
                    move |_: &ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                        crate::state::trust::set_project_trust(&cwd, value);
                        window.close_dialog(cx);
                    }
                };
                dialog
                    .w(px(420.))
                    .title(SharedString::from(t("chat.trustTitle")))
                    .child(
                        v_flex()
                            .gap_2()
                            .text_sm()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(cwd.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{}: {}", t("chat.trustCurrent"), current)),
                            ),
                    )
                    .footer(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .w_full()
                            .child(
                                Button::new("trust-clear")
                                    .ghost()
                                    .small()
                                    .label(t("chat.clear"))
                                    .on_click(make_handler(cwd.clone(), None)),
                            )
                            .child(
                                Button::new("trust-ignore")
                                    .outline()
                                    .small()
                                    .icon(Icon::new(IconName::ShieldX).size(px(13.)))
                                    .label(t("chat.ignore"))
                                    .on_click(make_handler(cwd.clone(), Some(false))),
                            )
                            .child(
                                Button::new("trust-allow")
                                    .primary()
                                    .small()
                                    .icon(Icon::new(IconName::ShieldCheck).size(px(13.)))
                                    .label(t("chat.trust"))
                                    .on_click(make_handler(cwd.clone(), Some(true))),
                            ),
                    )
            });
        });
    }

    // ── Data refresh ──

    fn schedule_header_retry(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(800))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_header(cx);
            });
        })
        .detach();
    }

    pub fn refresh_header(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let providers = backend
                .run(async { service::get_providers().await })
                .await
                .ok();
            let models = backend.run(async { service::get_models().await }).await.ok();
            let current = backend
                .run(async move { service::get_session_model(&store).await })
                .await
                .ok();
            let store2 = backend.store().clone();
            let usage = backend
                .run(async move { service::get_session_usage(&store2).await })
                .await
                .ok()
                .flatten();
            let _ = this.update(cx, |this, cx| {
                if let Some(value) = providers {
                    this.providers = value
                        .get("providers")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(crate::ui::ProviderInfo::from_json)
                                .collect()
                        })
                        .unwrap_or_default();
                }
                if let Some(value) = models {
                    this.models = value
                        .get("models")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(crate::ui::ModelOption::from_json)
                                .collect()
                        })
                        .unwrap_or_default();
                }
                if let Some(value) = current {
                    this.session_model = SessionModelState::from_json(&value);
                }
                this.usage = usage.as_ref().and_then(SessionUsage::from_json);
                this.sync_composer_capabilities(cx);
                if this.info_open {
                    this.refresh_session_info(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_composer_capabilities(&mut self, cx: &mut Context<Self>) {
        let provider = self.session_model.provider.clone();
        let model_id = self.session_model.model_id.clone();
        let model = self
            .models
            .iter()
            .find(|m| m.provider_id == provider && m.model_id == model_id)
            .cloned();
        let supports = model.as_ref().and_then(|m| m.supports_images);
        let max_images = model.as_ref().and_then(|m| m.max_images_per_message);
        self.composer.update(cx, |composer, cx| {
            composer.set_model_capabilities(supports, max_images, cx);
        });
    }

    fn refresh_session_info(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.chat.read(cx).active_session_id.clone() else {
            self.session_info = None;
            return;
        };
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::get_session_info(&store, session_id).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(info) = result {
                    this.session_info = Some(SessionInfo::from_json(&info));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn on_chat_changed(&mut self, chat: Entity<ChatStore>, cx: &mut Context<Self>) {
        let (session, streaming, message_count) = {
            let state = chat.read(cx);
            (
                state.active_session_id.clone(),
                state.streaming,
                state.messages.len(),
            )
        };
        if session != self.last_session {
            self.last_session = session;
            self.highlight = None;
            self.visible_count = PAGE_SIZE;
            self.expanded.clear();
            self.thinking_started.clear();
            self.thinking_elapsed.clear();
            self.image_cache.clear();
            self.tool_started.clear();
            self.tool_elapsed.clear();
            self.stick_to_bottom = true;
            self.find.open = false;
            self.find.matches.clear();
            self.find.active = 0;
            self.scroll.scroll_to_bottom();
            self.refresh_header(cx);
            self.schedule_header_retry(cx);
            if self.info_open {
                self.refresh_session_info(cx);
            }
            let stored = self
                .last_session
                .as_deref()
                .and_then(crate::prefs::side_panel_tab);
            let tab = stored
                .as_deref()
                .and_then(SideTab::from_str)
                .unwrap_or(SideTab::Changes);
            self.side_panel_open = stored.is_some();
            self.side_tab = tab;
            if self.side_panel_open {
                self.side_panel.update(cx, |panel, cx| panel.set_tab(tab, cx));
            }
        }
        if self.last_streaming && !streaming {
            self.refresh_header(cx);
        }
        self.last_streaming = streaming;
        if self.last_streaming && !streaming && self.find.open {
            self.recompute_find_matches(cx);
        }
        if self.pending_jump.is_some() {
            self.apply_pending_jump(cx);
        }
        if self.stick_to_bottom && message_count > 0 {
            self.scroll.scroll_to_bottom();
        }
        if self.find.open && self.last_streaming != streaming {
            self.recompute_find_matches(cx);
        }
        cx.notify();
    }

    // ── Expanded cards / images ──

    /// Continue the context after a failed run (the error bubble's button).
    pub fn continue_run(&mut self, cx: &mut Context<Self>) {
        self.chat.update(cx, |chat, cx| chat.continue_run(cx));
        cx.notify();
    }

    pub fn is_expanded(&self, key: &str) -> bool {
        self.expanded.get(key).copied().unwrap_or(false)
    }

    pub fn toggle_expanded(&mut self, key: String, cx: &mut Context<Self>) {
        let current = self.is_expanded(&key);
        self.expanded.insert(key, !current);
        cx.notify();
    }

    pub fn image_source(
        &mut self,
        image: &crate::chat_model::ImageBlock,
        _cx: &mut Context<Self>,
    ) -> Option<ImageSource> {
        resolve_image_source(&mut self.image_cache, image)
    }

    pub fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        if path.is_empty() {
            return;
        }
        let backend = self.backend.clone();
        let cwd = self.chat.read(cx).active_cwd();
        let shell = self.shell.clone();
        cx.spawn(async move |_this, cx| {
            let result = backend
                .run(async move { service::open_file(path, cwd).await })
                .await;
            if let Err(error) = result {
                let _ = shell.update(cx, |root, cx| {
                    root.toast(
                        ToastVariant::Error,
                        t("common.openFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub fn tool_elapsed_label(
        &mut self,
        key: &str,
        running: bool,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if running {
            if !self.tool_started.contains_key(key) {
                self.tool_started.insert(key.to_string(), Instant::now());
                self.ensure_tool_ticker(cx);
            }
            let ms = self
                .tool_started
                .get(key)
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(0);
            return Some(format_elapsed_ms(ms));
        }
        if let Some(started) = self.tool_started.remove(key) {
            self.tool_elapsed
                .insert(key.to_string(), started.elapsed().as_millis() as u64);
        }
        self.tool_elapsed.get(key).map(|ms| format_elapsed_ms(*ms))
    }

    pub fn thinking_elapsed(
        &mut self,
        key: &str,
        streaming: bool,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if streaming {
            if !self.thinking_started.contains_key(key) {
                self.thinking_started.insert(key.to_string(), Instant::now());
                self.ensure_thinking_ticker(cx);
            }
            return Some(
                self.thinking_started
                    .get(key)
                    .map(|started| started.elapsed().as_secs())
                    .unwrap_or(0),
            );
        }
        if let Some(started) = self.thinking_started.remove(key) {
            self.thinking_elapsed
                .insert(key.to_string(), started.elapsed().as_secs());
        }
        self.thinking_elapsed.get(key).copied()
    }

    fn ensure_tool_ticker(&mut self, cx: &mut Context<Self>) {
        if self.tool_ticker {
            return;
        }
        self.tool_ticker = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let alive = this
                    .update(cx, |this, cx| {
                        if !this.tool_started.is_empty() && !this.chat.read(cx).streaming {
                            let started = std::mem::take(&mut this.tool_started);
                            let now = Instant::now();
                            for (key, at) in started {
                                this.tool_elapsed
                                    .insert(key, now.duration_since(at).as_millis() as u64);
                            }
                        }
                        if this.tool_started.is_empty() {
                            this.tool_ticker = false;
                            cx.notify();
                            false
                        } else {
                            cx.notify();
                            true
                        }
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn ensure_thinking_ticker(&mut self, cx: &mut Context<Self>) {
        if self.thinking_ticker {
            return;
        }
        self.thinking_ticker = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let alive = this
                    .update(cx, |this, cx| {
                        if !this.thinking_started.is_empty() && !this.chat.read(cx).streaming {
                            let started = std::mem::take(&mut this.thinking_started);
                            let now = Instant::now();
                            for (key, at) in started {
                                this.thinking_elapsed
                                    .insert(key, now.duration_since(at).as_secs());
                            }
                        }
                        if this.thinking_started.is_empty() {
                            this.thinking_ticker = false;
                            cx.notify();
                            false
                        } else {
                            cx.notify();
                            true
                        }
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    // ── Find in chat ──

    fn recompute_find_matches(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        let query = query.trim().to_lowercase();
        self.find.matches.clear();
        if !query.is_empty() {
            let messages = &self.chat.read(cx).messages;
            for (index, message) in messages.iter().enumerate() {
                let mut haystack = message.content.clone();
                for block in &message.blocks {
                    match block {
                        crate::chat_model::Block::Text { text } => haystack.push_str(text),
                        crate::chat_model::Block::Thinking { thinking } => haystack.push_str(thinking),
                        crate::chat_model::Block::ToolCall(call) => {
                            if let Some(result) = call.result.as_ref() {
                                haystack.push_str(result);
                            }
                        }
                        crate::chat_model::Block::Image(_) => {}
                    }
                }
                if haystack.to_lowercase().contains(&query) {
                    self.find.matches.push((index, haystack));
                }
            }
        }
        if self.find.active >= self.find.matches.len() {
            self.find.active = 0;
        }
        self.scroll_to_find_match(cx);
        cx.notify();
    }

    fn scroll_to_find_match(&mut self, cx: &mut Context<Self>) {
        let Some((message_index, _)) = self.find.matches.get(self.find.active) else {
            return;
        };
        let total = self.chat.read(cx).messages.len();
        let hidden = total.saturating_sub(self.visible_count);
        if *message_index < hidden {
            self.visible_count = total - *message_index;
        }
        let hidden_now = total.saturating_sub(self.visible_count);
        let child_index = (if hidden_now > 0 { 1 } else { 0 }) + (*message_index - hidden_now);
        self.stick_to_bottom = false;
        self.scroll.scroll_to_item(child_index);
    }

    fn find_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        if self.find.matches.is_empty() {
            return;
        }
        let len = self.find.matches.len() as i32;
        let next = (self.find.active as i32 + delta).rem_euclid(len);
        self.find.active = next as usize;
        self.scroll_to_find_match(cx);
        cx.notify();
    }

    // ── Model selection ──

    fn select_model(&mut self, provider: String, model_id: String, cx: &mut Context<Self>) {
        self.model_menu_open = false;
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let shell = self.shell.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::set_session_model(&store, provider, model_id).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    let _ = shell.update(cx, |root, cx| {
                        root.toast(
                            ToastVariant::Error,
                            t("chat.setModelFailed"),
                            Some(error.to_string()),
                            cx,
                        );
                    });
                }
                this.refresh_header(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn select_thinking(&mut self, level: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let shell = self.shell.clone();
        let level = canonical_thinking_level(Some(&level)).to_string();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::set_session_thinking_level(&store, level.clone()).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        this.session_model = SessionModelState::from_json(&value);
                    }
                    Err(error) => {
                        let _ = shell.update(cx, |root, cx| {
                            root.toast(
                                ToastVariant::Error,
                                t("chat.setThinkingFailed"),
                                Some(error.to_string()),
                                cx,
                            );
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        self.pick_folder_for(false, cx);
    }

    fn pick_new_thread_folder(&mut self, cx: &mut Context<Self>) {
        self.pick_folder_for(true, cx);
    }

    fn pick_folder_for(&mut self, new_thread: bool, cx: &mut Context<Self>) {
        let active_session_id = self.chat.read(cx).active_session_id.clone();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(t("chat.chooseFolder"))),
        });
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let shell = self.shell.clone();
        self.folder_menu_open = false;
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(path) = paths.first() {
                    let path = path.to_string_lossy().to_string();
                    let label = path
                        .rsplit('/')
                        .next()
                        .filter(|name| !name.is_empty())
                        .unwrap_or(&path)
                        .to_string();
                    if new_thread || active_session_id.is_none() {
                        let path_for_create = path.clone();
                        let _ = this.update(cx, |this, cx| {
                            this.chat.update(cx, |chat, cx| {
                                chat.create_session(None, Some(path_for_create), None, cx);
                            });
                            cx.notify();
                        });
                    } else if let Some(session_id) = active_session_id {
                        let result = backend
                            .run(async move {
                                service::set_session_cwd(&store, session_id, path).await
                            })
                            .await;
                        match result {
                            Ok(_) => {
                                let _ = shell.update(cx, |root, cx| {
                                    root.toast(
                                        ToastVariant::Success,
                                        tf("chat.cwdChanged", &[("path", label)]),
                                        None,
                                        cx,
                                    );
                                });
                            }
                            Err(error) => {
                                let _ = shell.update(cx, |root, cx| {
                                    root.toast(
                                        ToastVariant::Error,
                                        t("chat.setCwdFailed"),
                                        Some(error.to_string()),
                                        cx,
                                    );
                                });
                            }
                        }
                    }
                }
            }
        })
        .detach();
        cx.notify();
    }

    // ── Rendering ──

    fn current_workspace_path(&self, cx: &Context<Self>) -> Option<String> {
        Some(self.chat.read(cx).active_cwd().unwrap_or_else(|| {
            crate::state::cwd::default_workspace_path()
                .to_string_lossy()
                .to_string()
        }))
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (streaming, active_title) = {
            let chat = self.chat.read(cx);
            (chat.streaming, chat.active_title())
        };
        let active_cwd = self.current_workspace_path(cx);
        let cwd_label = active_cwd
            .as_deref()
            .map(workspace_label)
            .unwrap_or_else(|| t("chat.selectCwd"));
        let header_title = if active_title.is_empty() || active_title == "New thread" {
            t("chat.newConversation")
        } else {
            active_title
        };
        let mut folder_button = Button::new("chat-folder")
            .ghost()
            .small()
            .icon(Icon::new(IconName::Folder).size(px(13.)))
            .label(cwd_label);
        if let Some(path) = active_cwd.clone() {
            folder_button = folder_button.tooltip(path);
        }
        let folder_button = folder_button.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.folder_menu_open = !this.folder_menu_open;
            this.model_menu_open = false;
            this.info_open = false;
            cx.notify();
        }));
        let model_label = if self.session_model.provider.is_empty() || self.session_model.model_id.is_empty() {
            t("chat.selectModel")
        } else {
            format!("{}/{}", self.session_model.provider, self.session_model.model_id)
        };

        h_flex()
            .h(px(48.))
            .px_3()
            .gap_2()
            .flex_shrink_0()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                Button::new("chat-sidebar-toggle")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::PanelLeft).size(px(15.)))
                    .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                        let _ = _this.shell.update(cx, |root, cx| {
                            root.sidebar_collapsed = !root.sidebar_collapsed;
                            cx.notify();
                        });
                    })),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .max_w(px(320.))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(header_title),
                    )
                    .when(streaming, |el| {
                        el.child(Spinner::new().xsmall().color(theme.primary))
                    }),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(theme.border).mx_1())
            .child(folder_button)
            .child(
                Button::new("chat-model")
                    .ghost()
                    .small()
                    .label(SharedString::from(model_label.clone()))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.model_menu_open = !this.model_menu_open;
                        this.folder_menu_open = false;
                        this.info_open = false;
                        cx.notify();
                    })),
            )
            .when_some(self.usage.clone(), |el, usage| {
                let color = if usage.percentage >= 85.0 {
                    theme.warning
                } else {
                    theme.primary
                };
                el.child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .size(px(8.))
                                .rounded_full()
                                .bg(color),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{} {:.0}%",
                                    t("chat.context"),
                                    usage.percentage
                                )),
                        ),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("chat-find")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::Search).size(px(14.)))
                    .tooltip(t("chat.findInChat"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_find(window, cx);
                    })),
            )
            .child(
                Button::new("chat-info")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::Info).size(px(14.)))
                    .tooltip(t("chat.sessionInfo"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.info_open = !this.info_open;
                        this.model_menu_open = false;
                        this.folder_menu_open = false;
                        if this.info_open {
                            this.refresh_session_info(cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("chat-side-panel")
                    .ghost()
                    .small()
                    .icon(Icon::new(if self.side_panel_open {
                        IconName::PanelRightClose
                    } else {
                        IconName::PanelRight
                    })
                    .size(px(14.)))
                    .tooltip(t("chat.sidePanel"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_side_panel(cx);
                    })),
            )
            .into_any_element()
    }

    fn render_overlays(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut overlay = v_flex().absolute().top(px(52.)).left(px(12.)).right(px(12.)).gap_2();
        // Click catcher so any outside click closes the popovers.
        let catcher = div()
            .id("chat-overlay-catch")
            .absolute()
            .top(px(-8.))
            .left(px(-12.))
            .right(px(-12.))
            .h(px(720.))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.model_menu_open = false;
                this.folder_menu_open = false;
                this.info_open = false;
                cx.notify();
            }));
        let any_open = self.model_menu_open || self.folder_menu_open || self.info_open;
        if any_open {
            overlay = overlay.child(catcher);
        }
        if self.model_menu_open {
            overlay = overlay.child(
                div().flex().justify_start().child(self.render_model_menu(cx)),
            );
        }
        if self.folder_menu_open {
            overlay = overlay.child(
                div().flex().justify_start().child(self.render_folder_menu(cx)),
            );
        }
        if self.info_open {
            overlay = overlay.child(div().flex().justify_end().child(self.render_info_panel(cx)));
        }
        let _ = theme;
        overlay.into_any_element()
    }

    fn render_model_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let query = self.model_search.read(cx).value().to_lowercase();
        let query = query.trim().to_string();
        let current_provider = self.session_model.provider.clone();
        let current_model = self.session_model.model_id.clone();
        let provider_names: HashMap<String, String> = self
            .providers
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let models: Vec<crate::ui::ModelOption> = self
            .models
            .iter()
            .filter(|model| {
                if query.is_empty() {
                    return true;
                }
                let provider_name = provider_names
                    .get(&model.provider_id)
                    .cloned()
                    .unwrap_or_default();
                model.label.to_lowercase().contains(&query)
                    || model.model_id.to_lowercase().contains(&query)
                    || model.provider_id.to_lowercase().contains(&query)
                    || provider_name.to_lowercase().contains(&query)
            })
            .take(80)
            .cloned()
            .collect();

        let mut panel = v_flex()
            .id("chat-model-menu")
            .w(px(340.))
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .p_2()
            .gap_1()
            .shadow_lg()
            .child(Input::new(&self.model_search).small().h(px(30.)));
        let mut list = v_flex().id("model-menu-list").max_h(px(260.)).overflow_y_scroll().gap_0p5();
        if models.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if self.models.is_empty() {
                        t("models.noModels")
                    } else {
                        tf("models.noMatchQuery", &[("query", query.clone())])
                    }),
            );
        }
        for model in models {
            let selected =
                model.provider_id == current_provider && model.model_id == current_model;
            let provider_name = provider_names
                .get(&model.provider_id)
                .cloned()
                .unwrap_or_else(|| model.provider_id.clone());
            let provider = model.provider_id.clone();
            let model_id = model.model_id.clone();
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!(
                        "model-{}/{}",
                        model.provider_id, model.model_id
                    )))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(theme.primary.opacity(0.1)))
                    .hover(|style| style.bg(theme.muted.opacity(0.7)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.select_model(provider.clone(), model_id.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(selected, |el| el.text_color(theme.primary))
                            .child(if model.label.is_empty() {
                                model.model_id.clone()
                            } else {
                                model.label.clone()
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(provider_name),
                    )
                    .when(selected, |el| {
                        el.child(
                            Icon::new(IconName::Check)
                                .size(px(12.))
                                .text_color(theme.primary),
                        )
                    }),
            );
        }
        panel = panel.child(list);

        let supported: Vec<Value> = self
            .session_model
            .supported_thinking_levels
            .iter()
            .map(|level| Value::String(level.clone()))
            .collect();
        let levels = thinking_level_options(
            (!supported.is_empty()).then_some(&supported),
            Some(&self.session_model.thinking_level),
        );
        if !self.session_model.supported_thinking_levels.is_empty() {
            let current = canonical_thinking_level(Some(&self.session_model.thinking_level)).to_string();
            panel = panel.child(
                v_flex()
                    .border_t_1()
                    .border_color(theme.border)
                    .pt_2()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t("models.thinking")),
                    )
                    .child(h_flex().flex_wrap().gap_1().children(levels.into_iter().map(|level| {
                        let active = level == current;
                        let level_owned = level.to_string();
                        div()
                            .id(SharedString::from(format!("thinking-{level}")))
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .border_1()
                            .border_color(if active { theme.primary } else { theme.border })
                            .when(active, |el| el.bg(theme.primary.opacity(0.12)).text_color(theme.primary))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.muted))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.select_thinking(level_owned.clone(), cx);
                            }))
                            .child(t(&format!("thinkingLevel.{level}")))
                    }))));
        }
        panel.into_any_element()
    }

    fn render_folder_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let cwd = self.current_workspace_path(cx);
        let has_history = {
            let chat = self.chat.read(cx);
            chat.streaming || !chat.messages.is_empty()
        };
        let workspace_name = cwd
            .as_deref()
            .map(workspace_label)
            .unwrap_or_else(|| t("chat.selectCwd"));
        let mut menu = v_flex()
            .id("chat-folder-menu")
            .w(px(340.))
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .p_1()
            .gap_0p5()
            .shadow_lg()
            .child(
                h_flex()
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(if cwd.is_some() {
                            IconName::FolderOpen
                        } else {
                            IconName::Folder
                        })
                        .size(px(15.))
                        .text_color(theme.muted_foreground),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(workspace_name),
                            )
                            .when_some(cwd.clone(), |el, path| {
                                el.child(
                                    div()
                                        .truncate()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_size(px(10.5))
                                        .text_color(theme.muted_foreground)
                                        .child(path),
                                )
                            }),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(theme.border).my_1());
        if has_history {
            menu = menu
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(px(11.))
                        .line_height(px(17.))
                        .whitespace_normal()
                        .text_color(theme.muted_foreground)
                        .child(t("chat.workspaceFixedHint")),
                )
                .child(
                    menu_action_row(
                        "folder-new-thread".into(),
                        t("chat.newThreadInFolder"),
                        IconName::FolderPlus,
                        true,
                        &theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.pick_new_thread_folder(cx);
                    })),
                );
        } else {
            menu = menu.child(
                menu_action_row(
                    "folder-pick".into(),
                    t("chat.changeWorkspace"),
                    IconName::FolderOpen,
                    true,
                    &theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.pick_folder(cx);
                })),
            );
        }
        if let Some(path) = cwd.clone() {
            let copy_path = path.clone();
            let reveal_path = path.clone();
            menu = menu
                .child(div().w_full().h(px(1.)).bg(theme.border).my_1())
                .child(
                    menu_action_row(
                        "folder-copy".into(),
                        t("chat.copyPath"),
                        IconName::Copy,
                        false,
                        &theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            copy_path.clone(),
                        ));
                        this.folder_menu_open = false;
                        let shell = this.shell.clone();
                        let _ = shell.update(cx, |root, cx| {
                            root.toast(ToastVariant::Success, t("chat.pathCopied"), None, cx);
                        });
                    })),
                )
                .child(
                    menu_action_row(
                        "folder-reveal".into(),
                        t("chat.revealInFinder"),
                        IconName::ExternalLink,
                        false,
                        &theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.folder_menu_open = false;
                        cx.open_with_system(std::path::Path::new(&reveal_path));
                        cx.notify();
                    })),
                );
            if !crate::state::cwd::is_default_workspace(&path) {
                menu = menu.child(
                    menu_action_row(
                        "folder-trust".into(),
                        t("chat.trustTitle"),
                        IconName::ShieldCheck,
                        false,
                        &theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.folder_menu_open = false;
                        this.open_trust_dialog(cx);
                        cx.notify();
                    })),
                );
            }
        }
        menu.into_any_element()
    }

    fn render_info_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(info) = self.session_info.clone() else {
            return div().into_any_element();
        };
        let mut rows: Vec<(String, String)> = vec![];
        rows.push((t("chat.sessionId"), info.id.clone()));
        if let Some(cwd) = info.cwd.clone() {
            rows.push((t("chat.workingDirectory"), cwd));
        }
        if let Some(file) = info.session_file.clone() {
            rows.push((t("chat.sessionFile"), file));
        }
        rows.push((t("chat.messages"), info.message_count.to_string()));
        if let (Some(provider), Some(model)) = (info.model_provider.clone(), info.model_id.clone()) {
            rows.push((t("chat.model"), format!("{provider}/{model}")));
        }
        if let Some(usage) = self.usage.clone() {
            rows.push((
                t("chat.context"),
                format!(
                    "{:.1}% · {}/{}",
                    usage.percentage,
                    format_tokens(usage.total_tokens),
                    format_tokens(usage.context_window)
                ),
            ));
        }
        if let Some(created) = info.created_at.clone() {
            rows.push((t("chat.created"), created));
        }
        v_flex()
            .id("chat-info-panel")
            .w(px(380.))
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .p_3()
            .gap_2()
            .shadow_lg()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(if info.title.is_empty() {
                        "Untitled".to_string()
                    } else {
                        info.title.clone()
                    }),
            )
            .children(rows.into_iter().enumerate().map(|(index, (label, value))| {
                let right = if index == 0 {
                    h_flex()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .justify_end()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.muted_foreground)
                                .child(value.clone()),
                        )
                        .child(
                            Clipboard::new("copy-session-id")
                                .value(value)
                                .tooltip(t("session.copyId")),
                        )
                        .into_any_element()
                } else {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(value)
                        .into_any_element()
                };
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .justify_end()
                            .child(right),
                    )
            }))
            .into_any_element()
    }

    fn render_find_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let count = self.find.matches.len();
        let position = if count == 0 {
            "0/0".to_string()
        } else {
            format!("{}/{}", self.find.active + 1, count)
        };
        h_flex()
            .id("chat-find-bar")
            .absolute()
            .top(px(60.))
            .right(px(20.))
            .gap_1()
            .items_center()
            .px_2()
            .py_1()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .child(Input::new(&self.find_input).small().w(px(180.)).h(px(26.)))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(position),
            )
            .child(
                Button::new("find-prev")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::ArrowUp).size(px(12.)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.find_step(-1, cx);
                    })),
            )
            .child(
                Button::new("find-next")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::ArrowDown).size(px(12.)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.find_step(1, cx);
                    })),
            )
            .child(
                Button::new("find-close")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::X).size(px(12.)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.find.open = false;
                        this.find.matches.clear();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_timeline(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let visible_count = self.visible_count.max(PAGE_SIZE);
        let (hidden, visible, streaming, retrying) = {
            let chat = self.chat.read(cx);
            let hidden = chat.messages.len().saturating_sub(visible_count);
            (
                hidden,
                chat.messages[hidden..].to_vec(),
                chat.streaming,
                chat.retrying,
            )
        };

        let mut scroll_area = div()
            .id("chat-timeline")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _event: &gpui::ScrollEvent, _window, cx| {
                let offset = this.scroll.offset();
                let max = this.scroll.max_offset();
                let near_bottom = offset.y >= max.y - px(40.);
                this.stick_to_bottom = near_bottom;
                if offset.y >= px(-120.) {
                    let total = this.chat.read(cx).messages.len();
                    if this.visible_count < total {
                        this.visible_count = (this.visible_count + PAGE_SIZE).min(total);
                        cx.notify();
                    }
                }
            }))
            .px_8()
            .py_6();

        if visible.is_empty() {
            let active_cwd = self.current_workspace_path(cx);
            let has_workspace = active_cwd.is_some();
            let workspace_name = active_cwd
                .as_deref()
                .map(workspace_label)
                .unwrap_or_else(|| t("chat.selectCwd"));
            scroll_area = scroll_area.child(
                v_flex()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .pt(px(90.))
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .size(px(44.))
                            .rounded_xl()
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("p"),
                    )
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_center()
                            .child(t("chat.emptyTitle")),
                    )
                    .child(
                        div()
                            .max_w(px(420.))
                            .text_center()
                            .text_sm()
                            .line_height(px(24.))
                            .text_color(theme.muted_foreground)
                            .child(t("chat.emptyHint")),
                    )
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            .pt_1()
                            .child(
                                h_flex()
                                    .id("empty-workspace-picker")
                                    .h(px(34.))
                                    .px_3()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(if has_workspace {
                                        theme.border
                                    } else {
                                        theme.primary.opacity(0.45)
                                    })
                                    .bg(theme.secondary.opacity(0.55))
                                    .gap_2()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(theme.secondary))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.pick_folder(cx);
                                    }))
                                    .child(
                                        Icon::new(if has_workspace {
                                            IconName::FolderOpen
                                        } else {
                                            IconName::Folder
                                        })
                                        .size(px(14.))
                                        .text_color(if has_workspace {
                                            theme.muted_foreground
                                        } else {
                                            theme.primary
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if has_workspace {
                                                theme.foreground
                                            } else {
                                                theme.primary
                                            })
                                            .child(workspace_name),
                                    )
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(12.))
                                            .text_color(theme.muted_foreground),
                                    ),
                            )
                            .when_some(active_cwd.clone(), |el, path| {
                                if crate::state::cwd::is_default_workspace(&path) {
                                    el.child(
                                        div()
                                            .max_w(px(480.))
                                            .text_size(px(10.5))
                                            .text_color(theme.muted_foreground)
                                            .child(t("workspace.defaultHint")),
                                    )
                                } else {
                                    el.child(
                                        div()
                                            .max_w(px(480.))
                                            .truncate()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_size(px(10.5))
                                            .text_color(theme.muted_foreground)
                                            .child(path),
                                    )
                                }
                            }),
                    ),
            );
        } else {
            if hidden > 0 {
                let label = tf("chat.loadEarlier", &[("count", hidden.to_string())]);
                scroll_area = scroll_area.child(
                    h_flex().w_full().justify_center().py_2().child(
                        Button::new("load-earlier")
                            .ghost()
                            .small()
                            .label(label)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let total = this.chat.read(cx).messages.len();
                                this.visible_count = (this.visible_count + PAGE_SIZE).min(total);
                                cx.notify();
                            })),
                    ),
                );
            }
            let visible_len = visible.len();
            let detail = crate::prefs::transcript_detail();
            let highlight = self.highlight.clone();
            for (index, message) in visible.into_iter().enumerate() {
                let is_last = index + 1 == visible_len;
                let lit = highlight.as_deref() == Some(message.id.as_str());
                let element = render_message(self, &message, streaming, is_last, detail, cx);
                let container = v_flex()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .pb_5()
                    .when(lit, |el| el.bg(theme.primary.opacity(0.08)).rounded_xl())
                    .child(element);
                scroll_area = scroll_area.child(container);
            }
            if let Some(retry) = retrying {
                let label = tf(
                    "chat.retrying",
                    &[
                        ("attempt", retry.attempt.to_string()),
                        ("max", retry.max_attempts.to_string()),
                    ],
                );
                scroll_area = scroll_area.child(
                    h_flex()
                        .w_full()
                        .max_w(px(760.))
                        .mx_auto()
                        .gap_2()
                        .items_center()
                        .py_2()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(Spinner::new().xsmall().color(theme.primary))
                        .child(label),
                );
            }
        }
        scroll_area.into_any_element()
    }
}

impl Render for ChatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let header = self.render_header(cx);
        let overlays = self.render_overlays(cx);
        let timeline = self.render_timeline(cx);
        let find_bar = if self.find.open {
            Some(self.render_find_bar(cx))
        } else {
            None
        };
        let terminal_open = self.terminal_open;
        let side_panel_open = self.side_panel_open;
        let pending = self.pending_approvals(cx);
        let (pending_run, streaming) = {
            let chat = self.chat.read(cx);
            (chat.pending_run.clone(), chat.streaming)
        };
        let timeline_panel = v_flex().size_full().min_h_0().child(timeline);
        let resizable_state = self.resizable_state.clone();
        let side_state = self.side_state.clone();
        let terminal_dock = self.terminal_dock.clone();
        let side_panel = self.side_panel.clone();

        v_flex()
            .relative()
            .size_full()
            .min_h_0()
            .track_focus(&self.focus_handle)
            .bg(theme.background)
            .child(header)
            .child(
                div().flex_1().min_h_0().w_full().child(
                    h_resizable("chat-side")
                        .with_state(&side_state)
                        .child(resizable_panel().child(
                            v_resizable("chat-terminal")
                                .with_state(&resizable_state)
                                .child(resizable_panel().child(timeline_panel))
                                .child(
                                    resizable_panel()
                                        .visible(terminal_open)
                                        .size(px(280.))
                                        .size_range(px(140.)..px(560.))
                                        .child(terminal_dock),
                                ),
                        ))
                        .child(
                            resizable_panel()
                                .visible(side_panel_open)
                                .size(px(380.))
                                .size_range(px(280.)..px(760.))
                                .child(side_panel),
                        ),
                ),
            )
            .child(overlays)
            .when(self.find.open, |el| el.children(find_bar))
            .when_some(pending_run.filter(|_| !streaming), |el, run| {
                el.child(self.render_pending_run_bar(&run, cx))
            })
            .when(!pending.is_empty(), |el| {
                el.child(self.render_approval_bar(&pending, cx))
            })
            .child(self.composer.clone())
    }
}

fn format_elapsed_ms(ms: u64) -> String {
    let total_secs = ms as f64 / 1000.0;
    if total_secs < 60.0 {
        return format!("{total_secs:.1}s");
    }
    let minutes = (total_secs / 60.0).floor() as u64;
    let seconds = (total_secs % 60.0).floor() as u64;
    format!("{minutes}m {seconds:02}s")
}

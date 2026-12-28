//! App root: sidebar + active view + toasts + global shortcuts.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use serde_json::Value;

use crate::backend::Backend;
use crate::chat_store::{ChatEvent, ChatStore, SessionItem, Toast, ToastVariant};
use crate::commands::{self, CommandScope};
use crate::ui::side_panel::SideTab;
use crate::i18n::t;
use crate::keybindings;
use crate::prefs;
use crate::service;
use crate::theme;
use crate::ui::chat::ChatView;
use crate::ui::settings::{SettingsTab, SettingsView};
use crate::ui::skills::SkillsView;
use crate::ui::workspace_label;

const SIDEBAR_WIDTH: f32 = 264.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppView {
    Chat,
    Skills,
    Settings,
}

pub struct ToastEntry {
    pub id: u64,
    pub variant: ToastVariant,
    pub title: String,
    pub description: Option<String>,
}

pub struct AppRoot {
    pub backend: Arc<Backend>,
    pub chat: Entity<ChatStore>,
    pub chat_view: Entity<ChatView>,
    pub skills_view: Entity<SkillsView>,
    pub settings_view: Entity<SettingsView>,
    pub view: AppView,
    pub sidebar_collapsed: bool,
    pub settings_tab: SettingsTab,
    search_input: Entity<InputState>,
    search_query: String,
    content_hits: Vec<Value>,
    searching_content: bool,
    search_gen: u64,
    project_menu_open: bool,
    sidebar_revision: u64,
    toasts: Vec<ToastEntry>,
    next_toast_id: u64,
    focus_handle: FocusHandle,
    focus_root_pending: bool,
    palette: Entity<CommandState>,
    palette_open: bool,
    pub notifications_enabled: bool,
    _subscriptions: Vec<Subscription>,
}

impl AppRoot {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        events: tokio::sync::mpsc::UnboundedReceiver<crate::state::events::UiEvent>,
    ) -> Self {
        let chat = cx.new(|cx| ChatStore::new(backend.clone(), events, cx));
        let root = cx.entity().downgrade();
        let chat_view = cx.new(|cx| {
            ChatView::new(window, cx, backend.clone(), chat.clone(), root.clone())
        });
        let skills_view = cx.new(|cx| {
            SkillsView::new(window, cx, backend.clone(), chat.clone(), root.clone())
        });
        let settings_view = cx.new(|cx| {
            SettingsView::new(window, cx, backend.clone(), chat.clone(), root.clone())
        });
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("sidebar.search")));
        let palette = cx.new(|cx| CommandState::new(window, cx));
        let focus_handle = cx.focus_handle();

        let mut subscriptions = vec![];
        subscriptions.push(cx.subscribe(&chat, |this, _, event: &ChatEvent, cx| match event {
            ChatEvent::Toast(toast) => this.push_toast(toast.clone(), cx),
            ChatEvent::TerminalOutput { .. } => {}
            ChatEvent::ConfigChanged(file) => this.on_config_changed(file.clone(), cx),
            ChatEvent::DraftRestored(session) => {
                if this.chat.read(cx).active_session_id.as_deref() == Some(session.as_str()) {
                    this.chat_view
                        .update(cx, |view, cx| view.reload_composer_draft(cx));
                }
            }
            ChatEvent::SessionFinished { title, failed } => {
                if this.notifications_enabled {
                    let heading = if *failed {
                        "Session failed"
                    } else {
                        "Session finished"
                    };
                    cx.show_system_notification(gpui::SystemNotification {
                        tag: format!("pi-session-{}", title).into(),
                        title: heading.into(),
                        body: title.clone().into(),
                        actions: vec![],
                    });
                }
            }
        }));
        subscriptions.push(cx.observe(&chat, |this, chat, cx| {
            let revision = chat.read(cx).sidebar_revision();
            if revision != this.sidebar_revision {
                this.sidebar_revision = revision;
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(
            &search_input,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_search_change(cx);
                }
            },
        ));
        subscriptions.push(window.observe_window_appearance(|_, cx| {
            if prefs::theme_preference() == "system" {
                theme::apply(cx);
            }
        }));

        let root = Self {
            backend,
            chat,
            chat_view,
            skills_view,
            settings_view,
            view: AppView::Chat,
            sidebar_collapsed: false,
            settings_tab: SettingsTab::General,
            search_input,
            search_query: String::new(),
            content_hits: vec![],
            searching_content: false,
            search_gen: 0,
            project_menu_open: false,
            sidebar_revision: 0,
            toasts: vec![],
            next_toast_id: 1,
            focus_handle: focus_handle.clone(),
            focus_root_pending: false,
            palette,
            palette_open: false,
            notifications_enabled: true,
            _subscriptions: subscriptions,
        };
        root.focus_handle.focus(window, cx);
        root
    }

    /// Another writer touched one of the config files: pick it up without a
    /// restart. The app's own writes never reach here (`config_watch`).
    fn on_config_changed(&mut self, file: String, cx: &mut Context<Self>) {
        match file.as_str() {
            "ui-prefs.json" => {
                prefs::init();
                theme::apply(cx);
                crate::i18n::apply_component_locale(cx);
                cx.refresh_windows();
            }
            "settings.json" => {
                let backend = self.backend.clone();
                let store = backend.store().clone();
                cx.spawn(async move |_this, _cx| {
                    let _ = backend
                        .run(async move { service::reload_settings(&store).await })
                        .await;
                })
                .detach();
                self.settings_view.update(cx, |view, cx| view.reload(cx));
                self.chat_view.update(cx, |view, cx| view.refresh_header(cx));
                self.push_toast(
                    Toast {
                        variant: ToastVariant::Default,
                        title: t("config.reloaded"),
                        description: Some(file),
                    },
                    cx,
                );
            }
            "models.json" => {
                self.settings_view
                    .update(cx, |view, cx| view.reload_models(cx));
                self.chat_view.update(cx, |view, cx| view.refresh_header(cx));
                self.push_toast(
                    Toast {
                        variant: ToastVariant::Default,
                        title: t("config.reloaded"),
                        description: Some(file),
                    },
                    cx,
                );
            }
            "mcp.json" => {
                self.settings_view.update(cx, |view, cx| view.reload_mcp(cx));
                self.push_toast(
                    Toast {
                        variant: ToastVariant::Default,
                        title: t("config.reloaded"),
                        description: Some(file),
                    },
                    cx,
                );
            }
            _ => {}
        }
    }

    pub fn push_toast(&mut self, toast: Toast, cx: &mut Context<Self>) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(ToastEntry {
            id,
            variant: toast.variant,
            title: toast.title,
            description: toast.description,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(4200)).await;
            let _ = this.update(cx, |this, cx| {
                this.toasts.retain(|toast| toast.id != id);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toast(
        &mut self,
        variant: ToastVariant,
        title: impl Into<String>,
        description: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.push_toast(
            Toast {
                variant,
                title: title.into(),
                description,
            },
            cx,
        );
    }

    fn focus_root(&mut self, cx: &mut Context<Self>) {
        self.focus_root_pending = true;
        cx.notify();
    }

    pub fn set_view(&mut self, view: AppView, cx: &mut Context<Self>) {
        self.view = view;
        self.project_menu_open = false;
        self.focus_root(cx);
        cx.notify();
    }

    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        self.settings_view.update(cx, |view, cx| view.set_tab(tab, cx));
        self.view = AppView::Settings;
        self.project_menu_open = false;
        self.focus_root(cx);
        cx.notify();
    }

    pub fn new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = prefs::current_project()
            .or_else(|| self.chat.read(cx).active_cwd())
            .or_else(|| {
                Some(
                    crate::state::cwd::default_workspace_path()
                        .to_string_lossy()
                        .to_string(),
                )
            });
        self.project_menu_open = false;
        self.chat
            .update(cx, |chat, cx| chat.create_session(None, cwd, None, cx));
        self.view = AppView::Chat;
        cx.notify();
        self.chat_view
            .update(cx, |view, cx| view.focus_composer(window, cx));
    }

    fn on_search_change(&mut self, cx: &mut Context<Self>) {
        self.project_menu_open = false;
        let query = self.search_input.read(cx).value().to_string();
        self.search_query = query.clone();
        self.search_gen += 1;
        let gen = self.search_gen;
        let trimmed = query.trim().to_string();
        if trimmed.chars().count() < 2 {
            self.content_hits.clear();
            self.searching_content = false;
            cx.notify();
            return;
        }
        self.searching_content = true;
        cx.notify();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let result = backend
                .run(async move { service::search_sessions(&store, trimmed, Some(30)).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.search_gen != gen {
                    return;
                }
                this.searching_content = false;
                this.content_hits = result.unwrap_or_default();
                cx.notify();
            });
        })
        .detach();
    }

    // ── Global shortcuts ──

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        if self.palette_open {
            if keystroke.key.eq_ignore_ascii_case("escape") {
                cx.stop_propagation();
                self.close_palette(window, cx);
                return;
            }
            // Every other press belongs to the palette's own field.
            return;
        }
        for command in commands::bindable() {
            if command.scope == CommandScope::Chat && self.view != AppView::Chat {
                continue;
            }
            let binding = keybindings::binding(command.id);
            if keybindings::matches(keystroke, cx, &binding) {
                cx.stop_propagation();
                self.run_command(command.id, window, cx);
                return;
            }
        }
    }

    /// Run one command of the registry (`src/commands.rs`).
    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "commandPalette" => self.open_palette(window, cx),
            "newThread" => self.new_thread(window, cx),
            "focusComposer" => {
                self.view = AppView::Chat;
                cx.notify();
                self.chat_view
                    .update(cx, |view, cx| view.focus_composer(window, cx));
            }
            "openSettings" => {
                if self.view == AppView::Settings {
                    self.set_view(AppView::Chat, cx);
                } else {
                    let tab = self.settings_tab;
                    self.open_settings(tab, cx);
                }
            }
            "findInChat" => {
                self.view = AppView::Chat;
                cx.notify();
                self.chat_view.update(cx, |view, cx| view.open_find(window, cx));
            }
            "toggleTerminal" => {
                self.view = AppView::Chat;
                cx.notify();
                self.chat_view
                    .update(cx, |view, cx| view.toggle_terminal(window, cx));
            }
            "cycleModel" => {
                self.chat_view
                    .update(cx, |view, cx| view.cycle_model("forward", cx));
            }
            "cycleModelBackward" => {
                self.chat_view
                    .update(cx, |view, cx| view.cycle_model("backward", cx));
            }
            "toggleSidePanel" => {
                self.view = AppView::Chat;
                cx.notify();
                self.chat_view
                    .update(cx, |view, cx| view.toggle_side_panel(cx));
            }
            "showFiles" => self.show_side_tab(SideTab::Files, cx),
            "showChanges" => self.show_side_tab(SideTab::Changes, cx),
            "showSubagents" => self.show_side_tab(SideTab::Subagents, cx),
            "stopRun" => {
                self.chat.update(cx, |chat, cx| chat.stop(cx));
            }
            "handoffContext" => {
                self.chat_view
                    .update(cx, |view, cx| view.reset_context(cx));
            }
            "compactSession" => {
                self.chat_view
                    .update(cx, |view, cx| view.compact_session(cx));
            }
            "newTerminal" => {
                self.view = AppView::Chat;
                cx.notify();
                self.chat_view
                    .update(cx, |view, cx| view.new_terminal(window, cx));
            }
            "openSkills" => {
                self.set_view(AppView::Skills, cx);
            }
            _ => {}
        }
    }

    fn show_side_tab(&mut self, tab: SideTab, cx: &mut Context<Self>) {
        self.view = AppView::Chat;
        self.chat_view
            .update(cx, |view, cx| view.open_side_tab(tab, cx));
        cx.notify();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.palette.update(cx, |state, cx| {
            state.set_query("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.palette_open {
            return;
        }
        self.palette_open = false;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn render_palette(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let scope = if self.view == AppView::Chat {
            CommandScope::Chat
        } else {
            CommandScope::Global
        };
        let commands = commands::in_scope(scope);
        let ids: Vec<&'static str> = commands.iter().map(|command| command.id).collect();
        let items: Vec<CommandItem> = commands
            .iter()
            .map(|command| {
                let label = commands::label(command);
                let binding = keybindings::binding(command.id);
                let hint = if binding.is_empty() {
                    String::new()
                } else {
                    keybindings::format_binding(&binding).join(" ")
                };
                let icon = command.icon;
                let text = label.clone();
                let color = theme.muted_foreground;
                CommandItem::new()
                    .label(label)
                    .icon(icon)
                    .keywords(commands::keywords(command))
                    .child(move |_window, _cx| {
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(Icon::new(icon).size(px(14.)).text_color(color))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_sm()
                                    .child(text.clone()),
                            )
                            .when(!hint.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.))
                                        .text_color(color)
                                        .child(hint.clone()),
                                )
                            })
                    })
            })
            .collect();
        let root = cx.entity().downgrade();
        let palette = div().w(px(560.)).child(
            Command::new(&self.palette)
                .items(items)
                .placeholder(t("commands.paletteHint"))
                .max_h(px(420.))
                .on_confirm(move |path, window, cx| {
                    let Some(id) = ids.get(path.row).copied() else {
                        return;
                    };
                    let _ = root.update(cx, |this, cx| {
                        this.close_palette(window, cx);
                        this.run_command(id, window, cx);
                    });
                })
                .on_cancel({
                    let root = cx.entity().downgrade();
                    move |window, cx| {
                        let _ = root.update(cx, |this, cx| this.close_palette(window, cx));
                    }
                }),
        );
        div()
            .id("command-palette")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .right(px(0.))
            .bottom(px(0.))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(96.))
            .bg(theme.overlay)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_palette(window, cx);
            }))
            .child(
                div()
                    .id("command-palette-sheet")
                    .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                    }))
                    .child(palette),
            )
            .into_any_element()
    }

    // ── Sidebar ──

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let sessions = self.chat.read(cx).sessions.clone();
        let active_id = self.chat.read(cx).active_session_id.clone();
        let loading = self.chat.read(cx).loading;
        let query = self.search_query.trim().to_lowercase();
        let current_project = prefs::current_project();

        let visible: Vec<SessionItem> = sessions
            .iter()
            .filter(|session| {
                if let Some(project) = current_project.as_deref() {
                    if session.cwd.as_deref() != Some(project) {
                        return false;
                    }
                }
                query.is_empty() || session.title.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let projects = project_catalog(&sessions);

        let mut list = v_flex().relative().w(px(SIDEBAR_WIDTH)).h_full().flex_shrink_0()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .text_color(theme.sidebar_foreground);

        // Header
        list = list.child(
            v_flex().px_2().pt_2().pb_1().gap_1()
                .child(
                    h_flex().h_8().px_1p5().gap_2().items_center()
                        .child(
                            div()
                                .size(px(22.))
                                .rounded_md()
                                .bg(theme.primary)
                                .text_color(theme.primary_foreground)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .font_bold()
                                .child("p"),
                        )
                        .child(div().text_sm().font_semibold().child("pi")),
                )
                .child(self.render_project_switcher(current_project.clone(), cx))
                .child(
                    div()
                        .id("sidebar-new-thread")
                        .h_8()
                        .px_2()
                        .rounded_md()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.sidebar_accent))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.new_thread(window, cx);
                        }))
                        .child(
                            div()
                                .size(px(20.))
                                .rounded_md()
                                .bg(theme.primary.opacity(0.12))
                                .text_color(theme.primary)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(IconName::Plus).size(px(12.))),
                        )
                        .child(div().text_sm().font_medium().child(t("sidebar.newThread"))),
                ),
        );

        // Nav: skills
        let skills_active = self.view == AppView::Skills;
        list = list.child(
            div().px_2().py_1().child(
                div()
                    .id("sidebar-skills")
                    .h_8()
                    .px_2()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(skills_active, |el| el.bg(theme.sidebar_accent))
                    .hover(|style| style.bg(theme.sidebar_accent))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let view = if this.view == AppView::Skills {
                            AppView::Chat
                        } else {
                            AppView::Skills
                        };
                        this.skills_view.update(cx, |skills, cx| {
                            if view == AppView::Skills {
                                skills.refresh(cx);
                            }
                        });
                        this.set_view(view, cx);
                    }))
                    .child(
                        Icon::new(IconName::Code)
                            .size(px(14.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(div().text_sm().child(t("nav.skills"))),
            ),
        );

        // Search input
        list = list.child(
            div().px_2().pb_1().child(
                Input::new(&self.search_input)
                    .prefix(
                        Icon::new(IconName::Search)
                            .size(px(13.))
                            .text_color(theme.muted_foreground),
                    )
                    .appearance(false)
                    .h(px(32.)),
            ),
        );

        // Content search hits
        if self.search_query.trim().chars().count() >= 2 {
            let mut hits = v_flex()
                .px_2()
                .pt_2()
                .gap_1()
                .border_t_1()
                .border_color(theme.border);
            hits = hits.child(
                h_flex()
                    .px_1()
                    .pb_1()
                    .gap_1p5()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("sidebar.messages"))
                    .child(
                        div()
                            .ml_auto()
                            .child(if self.searching_content {
                                "…".to_string()
                            } else {
                                self.content_hits.len().to_string()
                            }),
                    ),
            );
            if self.content_hits.is_empty() {
                hits = hits.child(
                    div()
                        .px_1()
                        .py_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(if self.searching_content {
                            t("sidebar.searching")
                        } else {
                            t("sidebar.noMessageMatches")
                        }),
                );
            } else {
                let mut hits_scroll = v_flex()
                    .id("sidebar-content-hits")
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .gap_0p5();
                for hit in &self.content_hits {
                    let session_id = hit
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let role = hit.get("role").and_then(Value::as_str).unwrap_or("");
                    let title = hit
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let snippet = hit
                        .get("snippet")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let timestamp = hit.get("timestamp").and_then(Value::as_i64);
                    let is_current = active_id.as_deref() == Some(session_id.as_str());
                    hits_scroll = hits_scroll.child(
                        v_flex()
                            .id(SharedString::from(format!("hit-{session_id}-{title}-{snippet}")))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .gap_0p5()
                            .cursor_pointer()
                            .when(is_current, |el| el.bg(theme.secondary))
                            .hover(|style| style.bg(theme.secondary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.view = AppView::Chat;
                                this.focus_root(cx);
                                let message_id = timestamp.map(|ts| format!("msg-{ts}"));
                                this.chat
                                    .update(cx, |chat, cx| chat.select_session(session_id.clone(), cx));
                                if let Some(message_id) = message_id {
                                    this.chat_view.update(cx, |view, cx| {
                                        view.jump_to_message(session_id.clone(), message_id, cx);
                                    });
                                }
                                cx.notify();
                            }))
                            .child(
                                h_flex().gap_1().items_center().child(
                                    div()
                                        .text_xs()
                                        .text_color(if role == "user" {
                                            theme.muted_foreground
                                        } else {
                                            theme.primary
                                        })
                                        .child(if role == "user" {
                                            t("sidebar.roleYou")
                                        } else {
                                            t("sidebar.roleAI")
                                        }),
                                )
                                ,
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .child(snippet),
                            ),
                    );
                }
                hits = hits.child(hits_scroll);
            }
            list = list.child(hits);
        }

        // Session list
        let mut sessions_col = v_flex()
            .id("sidebar-sessions")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2()
            .py_1()
            .gap_0p5();

        if loading {
            sessions_col = sessions_col.child(
                div()
                    .py_6()
                    .text_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("common.loading")),
            );
        } else if visible.is_empty() {
            sessions_col = sessions_col.child(
                div()
                    .py_6()
                    .text_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if query.is_empty() {
                        if current_project.is_some() {
                            t("sidebar.noProjectSessions")
                        } else {
                            t("sidebar.noSessions")
                        }
                    } else {
                        t("sidebar.noMatching")
                    }),
            );
        } else if current_project.is_some() {
            let mut ordered = visible.clone();
            ordered.sort_by(|a, b| {
                let a_run = a.status == "running";
                let b_run = b.status == "running";
                b_run
                    .cmp(&a_run)
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            });
            for session in &ordered {
                sessions_col = sessions_col.child(self.render_session_row(
                    session,
                    active_id.as_deref() == Some(session.id.as_str()),
                    &theme,
                    cx,
                ));
            }
        } else {
            let mut groups = group_sessions(&visible);
            groups.sort_by(|a, b| {
                let a_run = a.iter().any(|s| s.status == "running");
                let b_run = b.iter().any(|s| s.status == "running");
                b_run
                    .cmp(&a_run)
                    .then_with(|| {
                        b.first()
                            .map(|s| s.updated_at.clone())
                            .unwrap_or_default()
                            .cmp(&a.first().map(|s| s.updated_at.clone()).unwrap_or_default())
                    })
            });
            let collapsed_groups = prefs::collapsed_groups();
            for group in groups {
                let group_key = group
                    .first()
                    .and_then(|s| s.cwd.clone())
                    .unwrap_or_default();
                let label = if group_key.is_empty() {
                    t("sidebar.noFolder")
                } else {
                    workspace_label(&group_key)
                };
                let collapsed = collapsed_groups.contains(&group_key) && query.is_empty();
                let group_key_for_click = group_key.clone();
                let group_key_for_new = group_key.clone();
                let group_id = SharedString::from(format!("group-{group_key}"));
                let group_count = group.len();
                let mut header = h_flex()
                    .id(group_id.clone())
                    .group(group_id.clone())
                    .h(px(28.))
                    .px_1()
                    .rounded_md()
                    .gap_1()
                    .items_center()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.sidebar_accent).text_color(theme.foreground))
                    .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
                        let mut collapsed = prefs::collapsed_groups();
                        if let Some(index) =
                            collapsed.iter().position(|g| g == &group_key_for_click)
                        {
                            collapsed.remove(index);
                        } else {
                            collapsed.push(group_key_for_click.clone());
                        }
                        prefs::set_collapsed_groups(collapsed);
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if collapsed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        })
                        .size(px(11.)),
                    )
                    .child(
                        Icon::new(if collapsed {
                            IconName::Folder
                        } else {
                            IconName::FolderOpen
                        })
                        .size(px(12.)),
                    )
                    .child(div().min_w_0().flex_1().truncate().child(label));
                if !group_key.is_empty() {
                    header = header.child(
                        div()
                            .id(SharedString::from(format!("group-new-{group_key}")))
                            .size(px(20.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .invisible()
                            .group_hover(group_id.clone(), |this| this.visible())
                            .hover(|style| style.bg(theme.muted.opacity(0.7)).text_color(theme.primary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.project_menu_open = false;
                                this.view = AppView::Chat;
                                let path = group_key_for_new.clone();
                                this.chat.update(cx, |chat, cx| {
                                    chat.create_session(None, Some(path), None, cx);
                                });
                                this.chat_view
                                    .update(cx, |view, cx| view.focus_composer(window, cx));
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::Plus).size(px(12.))),
                    );
                }
                header = header.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(group_count.to_string()),
                );
                sessions_col = sessions_col.child(header);
                if !collapsed {
                    for session in group {
                        sessions_col = sessions_col.child(self.render_session_row(
                            &session,
                            active_id.as_deref() == Some(session.id.as_str()),
                            &theme,
                            cx,
                        ));
                    }
                }
            }
        }
        list = list.child(sessions_col);

        // Footer
        let settings_active = self.view == AppView::Settings;
        let is_dark = theme.mode.is_dark();
        list = list.child(
            v_flex().px_2().pb_2().gap_0p5().child(
                h_flex().gap_0p5().items_center()
                    .child(
                        div()
                            .id("sidebar-settings")
                            .flex_1()
                            .h_8()
                            .px_2()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .when(settings_active, |el| el.bg(theme.sidebar_accent))
                            .hover(|style| style.bg(theme.sidebar_accent))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                if this.view == AppView::Settings {
                                    this.set_view(AppView::Chat, cx);
                                } else {
                                    let tab = this.settings_tab;
                                    this.open_settings(tab, cx);
                                }
                                this.focus_handle.focus(window, cx);
                            }))
                            .child(
                                Icon::new(IconName::Settings)
                                    .size(px(14.))
                                    .text_color(theme.muted_foreground),
                            )
                            .child(div().text_sm().child(t("nav.settings"))),
                    )
                    .child(
                        div()
                            .id("sidebar-theme-toggle")
                            .size(px(32.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.sidebar_accent))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.project_menu_open = false;
                                let next = if is_dark { "light" } else { "dark" };
                                theme::set_preference(next, cx);
                            }))
                            .child(
                                Icon::new(if is_dark {
                                    IconName::Sun
                                } else {
                                    IconName::Moon
                                })
                                .size(px(14.))
                                .text_color(theme.muted_foreground),
                            ),
                    ),
            ),
        );

        if self.project_menu_open {
            list = list.child(self.render_project_menu(
                projects,
                prefs::current_project(),
                cx,
            ));
        }

        list.into_any_element()
    }

    fn render_project_switcher(
        &mut self,
        current_project: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.project_menu_open;
        let (icon, active_label) = match current_project.as_deref() {
            Some(path) => (IconName::FolderOpen, workspace_label(path)),
            None => (IconName::MessageSquare, t("sidebar.allConversations")),
        };
        div()
            .id("project-switcher")
            .h_8()
            .px_2()
            .rounded_md()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_sm()
            .text_color(theme.muted_foreground)
            .when(open, |el| {
                el.bg(theme.sidebar_accent).text_color(theme.foreground)
            })
            .hover(|style| style.bg(theme.sidebar_accent).text_color(theme.foreground))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.project_menu_open = !this.project_menu_open;
                cx.notify();
            }))
            .child(Icon::new(icon).size(px(13.)))
            .child(div().flex_1().truncate().child(active_label))
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(11.)),
            )
            .into_any_element()
    }

    fn render_project_menu(
        &mut self,
        projects: Vec<(String, String, usize)>,
        current_project: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let total = self.chat.read(cx).sessions.len();
        let mut menu = v_flex()
            .absolute()
            .top(px(78.))
            .left(px(8.))
            .w(px(SIDEBAR_WIDTH - 16.))
            .max_h(px(360.))
            .id("project-menu")
            .overflow_y_scroll()
            .p_1()
            .gap_0p5()
            .rounded_lg()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_md();
        let all_selected = current_project.is_none();
        menu = menu.child(
            h_flex()
                .id("project-all")
                .h(px(32.))
                .px_2()
                .rounded_md()
                .gap_2()
                .items_center()
                .text_sm()
                .cursor_pointer()
                .when(all_selected, |el| {
                    el.bg(theme.accent)
                        .text_color(theme.accent_foreground)
                        .font_weight(gpui::FontWeight::MEDIUM)
                })
                .hover(|style| style.bg(theme.muted))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    prefs::set_current_project(None);
                    this.project_menu_open = false;
                    cx.notify();
                }))
                .child(
                    Icon::new(IconName::MessageSquare)
                        .size(px(14.))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(t("sidebar.allConversations")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.5))
                        .text_color(theme.muted_foreground)
                        .child(total.to_string()),
                ),
        );
        for (path, label, count) in projects {
            let selected = current_project.as_deref() == Some(path.as_str());
            let path_for_click = path.clone();
            menu = menu.child(
                v_flex()
                    .id(SharedString::from(format!("project-{path}")))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .gap_0p5()
                    .when(selected, |el| {
                        el.bg(theme.accent)
                            .text_color(theme.accent_foreground)
                    })
                    .hover(|style| style.bg(theme.muted))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let target_session = this
                            .chat
                            .read(cx)
                            .sessions
                            .iter()
                            .filter(|session| {
                                session.cwd.as_deref() == Some(path_for_click.as_str())
                            })
                            .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
                            .map(|session| session.id.clone());
                        let active_in_workspace = this
                            .chat
                            .read(cx)
                            .active_cwd()
                            .as_deref()
                            == Some(path_for_click.as_str());
                        prefs::set_current_project(Some(path_for_click.clone()));
                        this.project_menu_open = false;
                        this.view = AppView::Chat;
                        if target_session.is_some() {
                            this.focus_root(cx);
                        }
                        if let Some(session_id) = target_session {
                            if this.chat.read(cx).active_session_id.as_deref()
                                != Some(session_id.as_str())
                            {
                                this.chat.update(cx, |chat, cx| {
                                    chat.select_session(session_id, cx)
                                });
                            }
                        } else if !active_in_workspace {
                            let path = path_for_click.clone();
                            this.chat.update(cx, |chat, cx| {
                                chat.create_session(None, Some(path), None, cx)
                            });
                            this.chat_view
                                .update(cx, |view, cx| view.focus_composer(window, cx));
                        }
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .h(px(24.))
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(IconName::Folder)
                                    .size(px(13.))
                                    .text_color(theme.muted_foreground),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_sm()
                                    .when(selected, |el| {
                                        el.font_weight(gpui::FontWeight::MEDIUM)
                                    })
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.5))
                                    .text_color(theme.muted_foreground)
                                    .child(count.to_string()),
                            ),
                    )
                    .child(if crate::state::cwd::is_default_workspace(&path) {
                        div()
                            .pl(px(21.))
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(theme.muted_foreground)
                            .child(t("workspace.defaultHint"))
                    } else {
                        div()
                            .pl(px(21.))
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(path.clone())
                    }),
            );
        }
        menu.into_any_element()
    }

    fn render_session_row(
        &mut self,
        session: &SessionItem,
        active: bool,
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = session.id.clone();
        let id_for_stop = session.id.clone();
        let id_for_delete = session.id.clone();
        let title = if session.title == "New thread" {
            t("chat.newConversation")
        } else {
            session.title.clone()
        };
        let running = session.status == "running";
        let waiting_approval = self
            .chat
            .read(cx)
            .approvals
            .iter()
            .any(|approval| approval.session == session.id);
        let group = SharedString::from(format!("session-row-{}", session.id));
        let meta_visible = running;
        h_flex()
            .id(SharedString::from(format!("session-{}", session.id)))
            .group(group.clone())
            .h_8()
            .px_2()
            .rounded_md()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .when(active, |el| {
                el.bg(theme.sidebar_accent)
                    .text_color(theme.sidebar_accent_foreground)
            })
            .hover(|style| style.bg(theme.sidebar_accent.opacity(0.6)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.project_menu_open = false;
                this.view = AppView::Chat;
                this.focus_root(cx);
                this.chat
                    .update(cx, |chat, cx| chat.select_session(id.clone(), cx));
                cx.notify();
            }))
            .child(
                div()
                    .w(px(18.))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(waiting_approval, |el| {
                        el.child(
                            Icon::new(IconName::ShieldCheck)
                                .size(px(12.))
                                .text_color(theme.warning),
                        )
                    })
                    .when(waiting_approval == false && (active || session.unread), |el| {
                        el.child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .bg(theme.primary),
                        )
                    }),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_sm()
                    .when(active, |el| el.font_weight(gpui::FontWeight::MEDIUM))
                    .child(title),
            )
            .child(
                div()
                    .relative()
                    .w(px(48.))
                    .h_full()
                    .flex_shrink_0()
                    .when(meta_visible, |el| {
                        el.child(
                            h_flex()
                                .absolute()
                                .right(px(0.))
                                .top(px(0.))
                                .bottom(px(0.))
                                .items_center()
                                .justify_end()
                                .gap_1()
                                .group_hover(group.clone(), |this| this.invisible())
                                .when(running, |el| {
                                    el.child(Spinner::new().xsmall().color(theme.primary))
                                }),
                        )
                    })
                    .child(
                        h_flex()
                            .absolute()
                            .right(px(0.))
                            .top(px(0.))
                            .bottom(px(0.))
                            .items_center()
                            .justify_end()
                            .gap_0p5()
                            .invisible()
                            .group_hover(group, |this| this.visible())
                            .when(running, |actions| {
                                actions.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "session-stop-{}",
                                            id_for_stop
                                        )))
                                        .size(px(22.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(theme.success)
                                        .hover(|style| {
                                            style.bg(theme.muted).text_color(theme.danger)
                                        })
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.project_menu_open = false;
                                            this.chat.update(cx, |chat, cx| {
                                                chat.abort_session(id_for_stop.clone(), cx)
                                            });
                                        }))
                                        .child(Icon::new(IconName::Square).size(px(10.))),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "session-delete-{}",
                                        id_for_delete
                                    )))
                                    .size(px(22.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_color(theme.muted_foreground)
                                    .hover(|style| style.bg(theme.muted).text_color(theme.danger))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.project_menu_open = false;
                                        this.chat.update(cx, |chat, cx| {
                                            chat.delete_session(id_for_delete.clone(), cx)
                                        });
                                    }))
                                    .child(Icon::new(IconName::Trash).size(px(13.))),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_toasts(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        div()
            .absolute()
            .right(px(16.))
            .bottom(px(16.))
            .flex()
            .flex_col()
            .gap_2()
            .children(self.toasts.iter().map(|toast| {
                let (icon, color) = match toast.variant {
                    ToastVariant::Success => (IconName::CircleCheck, theme.success),
                    ToastVariant::Error => (IconName::CircleAlert, theme.danger),
                    ToastVariant::Default => (IconName::Info, theme.foreground),
                };
                v_flex()
                    .id(SharedString::from(format!("toast-{}", toast.id)))
                    .w(px(340.))
                    .px_3()
                    .py_2()
                    .gap_1()
                    .rounded_lg()
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_md()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_start()
                            .child(Icon::new(icon).size(px(14.)).text_color(color))
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(theme.popover_foreground)
                                    .child(toast.title.clone()),
                            ),
                    )
                    .when_some(toast.description.clone(), |el, description| {
                        el.child(
                            div()
                                .pl(px(22.))
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(description),
                        )
                    })
                    .into_any_element()
            }))
            .into_any_element()
    }
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_root_pending {
            self.focus_root_pending = false;
            let focus = self.focus_handle.clone();
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        let theme = cx.theme().clone();
        let sidebar = if self.sidebar_collapsed {
            None
        } else {
            Some(self.render_sidebar(cx))
        };
        let content: AnyElement = match self.view {
            AppView::Chat => self.chat_view.clone().into_any_element(),
            AppView::Skills => self.skills_view.clone().into_any_element(),
            AppView::Settings => self.settings_view.clone().into_any_element(),
        };
        let project_catcher = (self.project_menu_open && !self.sidebar_collapsed).then(|| {
            div()
                .id("project-menu-catcher")
                .absolute()
                .top(px(0.))
                .left(px(SIDEBAR_WIDTH))
                .right(px(0.))
                .bottom(px(0.))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.project_menu_open = false;
                    cx.notify();
                }))
                .into_any_element()
        });
        v_flex()
            .size_full()
            .relative()
            .bg(theme.background)
            .text_color(theme.foreground)
            .track_focus(&self.focus_handle)
            .key_context("AppRoot")
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(sidebar)
                    .child(div().flex_1().min_w_0().h_full().child(content)),
            )
            .when_some(project_catcher, |el, catcher| el.child(catcher))
            .when(self.palette_open, |el| el.child(self.render_palette(cx)))
            .child(self.render_toasts(cx))
    }
}

fn project_catalog(sessions: &[SessionItem]) -> Vec<(String, String, usize)> {
    let default_path = crate::state::cwd::default_workspace_path()
        .to_string_lossy()
        .to_string();
    let mut map: Vec<(String, String, usize)> = vec![];
    for session in sessions {
        let Some(key) = session.cwd.clone().filter(|cwd| !cwd.is_empty()) else {
            continue;
        };
        if let Some(entry) = map.iter_mut().find(|(path, _, _)| path == &key) {
            entry.2 += 1;
        } else {
            map.push((key.clone(), workspace_label(&key), 1));
        }
    }
    if let Some(position) = map.iter().position(|(path, _, _)| path == &default_path) {
        let entry = map.remove(position);
        map.insert(0, entry);
    } else {
        map.insert(0, (default_path, t("workspace.default"), 0));
    }
    map
}

fn group_sessions(sessions: &[SessionItem]) -> Vec<Vec<SessionItem>> {
    let mut groups: Vec<Vec<SessionItem>> = vec![];
    for session in sessions {
        let key = session.cwd.clone().unwrap_or_default();
        if let Some(group) = groups
            .iter_mut()
            .find(|group| group.first().and_then(|s| s.cwd.clone()).unwrap_or_default() == key)
        {
            group.push(session.clone());
        } else {
            groups.push(vec![session.clone()]);
        }
    }
    for group in &mut groups {
        group.sort_by(|a, b| {
            let a_run = a.status == "running";
            let b_run = b.status == "running";
            b_run.cmp(&a_run).then_with(|| b.updated_at.cmp(&a.updated_at))
        });
    }
    groups
}

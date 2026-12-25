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
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use serde_json::Value;

use crate::backend::Backend;
use crate::chat_store::{ChatEvent, ChatStore, SessionItem, Toast, ToastVariant};
use crate::i18n::t;
use crate::keybindings;
use crate::prefs;
use crate::service;
use crate::theme;
use crate::ui::chat::ChatView;
use crate::ui::settings::{SettingsTab, SettingsView};
use crate::ui::skills::SkillsView;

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
    toasts: Vec<ToastEntry>,
    next_toast_id: u64,
    focus_handle: FocusHandle,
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
        let focus_handle = cx.focus_handle();

        let mut subscriptions = vec![];
        subscriptions.push(cx.subscribe(&chat, |this, _, event: &ChatEvent, cx| match event {
            ChatEvent::Toast(toast) => this.push_toast(toast.clone(), cx),
            ChatEvent::TerminalOutput { .. } => {}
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
        subscriptions.push(cx.observe(&chat, |_, _, cx| cx.notify()));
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
            toasts: vec![],
            next_toast_id: 1,
            focus_handle: focus_handle.clone(),
            notifications_enabled: true,
            _subscriptions: subscriptions,
        };
        root.focus_handle.focus(window, cx);
        root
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

    pub fn set_view(&mut self, view: AppView, cx: &mut Context<Self>) {
        self.view = view;
        cx.notify();
    }

    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        self.settings_view.update(cx, |view, cx| view.set_tab(tab, cx));
        self.view = AppView::Settings;
        cx.notify();
    }

    pub fn new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = prefs::current_project();
        self.chat
            .update(cx, |chat, cx| chat.create_session(None, cwd, None, cx));
        self.view = AppView::Chat;
        cx.notify();
        self.chat_view
            .update(cx, |view, cx| view.focus_composer(window, cx));
    }

    fn on_search_change(&mut self, cx: &mut Context<Self>) {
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
        let binding = keybindings::binding("newThread");
        if keybindings::matches(keystroke, cx, &binding) {
            cx.stop_propagation();
            self.new_thread(window, cx);
            return;
        }
        let binding = keybindings::binding("focusComposer");
        if keybindings::matches(keystroke, cx, &binding) {
            cx.stop_propagation();
            self.view = AppView::Chat;
            cx.notify();
            self.chat_view
                .update(cx, |view, cx| view.focus_composer(window, cx));
            return;
        }
        let binding = keybindings::binding("openSettings");
        if keybindings::matches(keystroke, cx, &binding) {
            cx.stop_propagation();
            if self.view == AppView::Settings {
                self.view = AppView::Chat;
                cx.notify();
            } else {
                let tab = self.settings_tab;
                self.open_settings(tab, cx);
            }
            return;
        }
        let binding = keybindings::binding("findInChat");
        if keybindings::matches(keystroke, cx, &binding) {
            cx.stop_propagation();
            self.view = AppView::Chat;
            cx.notify();
            self.chat_view.update(cx, |view, cx| view.open_find(window, cx));
            return;
        }
        let binding = keybindings::binding("toggleTerminal");
        if keybindings::matches(keystroke, cx, &binding) {
            cx.stop_propagation();
            self.chat_view
                .update(cx, |view, cx| view.toggle_terminal(window, cx));
            return;
        }
        if self.view == AppView::Chat {
            let backward = keybindings::binding("cycleModelBackward");
            if keybindings::matches(keystroke, cx, &backward) {
                cx.stop_propagation();
                self.chat_view
                    .update(cx, |view, cx| view.cycle_model("backward", cx));
                return;
            }
            let forward = keybindings::binding("cycleModel");
            if keybindings::matches(keystroke, cx, &forward) {
                cx.stop_propagation();
                self.chat_view
                    .update(cx, |view, cx| view.cycle_model("forward", cx));
            }
        }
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

        let mut list = v_flex().relative().w(px(264.)).h_full().flex_shrink_0()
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
                                this.chat
                                    .update(cx, |chat, cx| chat.select_session(session_id.clone(), cx));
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
                    group_key
                        .rsplit('/')
                        .next()
                        .unwrap_or(&group_key)
                        .to_string()
                };
                let collapsed = collapsed_groups.contains(&group_key) && query.is_empty();
                let group_key_for_click = group_key.clone();
                sessions_col = sessions_col.child(
                    h_flex()
                        .id(SharedString::from(format!("group-{group_key}")))
                        .px_1()
                        .py_1()
                        .gap_1()
                        .items_center()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .hover(|style| style.text_color(theme.foreground))
                        .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
                            let mut collapsed = prefs::collapsed_groups();
                            if let Some(index) = collapsed.iter().position(|g| g == &group_key_for_click)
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
                        .child(Icon::new(IconName::FolderOpen).size(px(11.)))
                        .child(div().truncate().child(label))
                        .child(div().ml_auto().child(group.len().to_string())),
                );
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
                            .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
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
        let active_label = match current_project.as_deref() {
            Some(path) => path.rsplit('/').next().unwrap_or(path).to_string(),
            None => t("sidebar.allConversations"),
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
            .hover(|style| style.bg(theme.sidebar_accent).text_color(theme.foreground))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.project_menu_open = !this.project_menu_open;
                cx.notify();
            }))
            .child(Icon::new(IconName::FolderOpen).size(px(13.)))
            .child(div().flex_1().truncate().child(active_label))
            .child(Icon::new(IconName::ChevronDown).size(px(11.)))
            .into_any_element()
    }

    fn render_project_menu(
        &mut self,
        projects: Vec<(String, String, usize)>,
        current_project: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mut menu = v_flex()
            .absolute()
            .top(px(78.))
            .left(px(8.))
            .w(px(240.))
            .max_h(px(320.))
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
            div()
                .id("project-all")
                .px_2()
                .py_1()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2()
                .when(all_selected, |el| el.bg(theme.accent))
                .hover(|style| style.bg(theme.muted))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    prefs::set_current_project(None);
                    this.project_menu_open = false;
                    cx.notify();
                }))
                .child(Icon::new(IconName::MessageSquare).size(px(13.)))
                .child(t("sidebar.allConversations")),
        );
        for (path, label, count) in projects {
            let selected = current_project.as_deref() == Some(path.as_str());
            let path_for_click = if path.is_empty() {
                None
            } else {
                Some(path.clone())
            };
            let path_for_title = path.clone();
            menu = menu.child(
                v_flex()
                    .id(SharedString::from(format!("project-{path}")))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .gap_0p5()
                    .when(selected, |el| el.bg(theme.accent))
                    .hover(|style| style.bg(theme.muted))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        prefs::set_current_project(path_for_click.clone());
                        this.project_menu_open = false;
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Icon::new(IconName::Folder).size(px(12.)))
                            .child(div().text_sm().truncate().child(label))
                            .child(
                                div()
                                    .ml_auto()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(count.to_string()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(path_for_title),
                    ),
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
        let title = session.title.clone();
        let running = session.status == "running";
        let group = SharedString::from(format!("session-row-{}", session.id));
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
            .hover(|style| style.bg(theme.sidebar_accent))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.view = AppView::Chat;
                prefs::set_current_project(
                    this.chat
                        .read(cx)
                        .sessions
                        .iter()
                        .find(|s| s.id == id)
                        .and_then(|s| s.cwd.clone()),
                );
                this.chat
                    .update(cx, |chat, cx| chat.select_session(id.clone(), cx));
                cx.notify();
            }))
            .child(div().min_w_0().flex_1().truncate().text_sm().child(title))
            .when(running, |el| {
                el.child(Spinner::new().xsmall().color(theme.success))
            })
            .child(
                h_flex()
                    .invisible()
                    .group_hover(group, |this| this.visible())
                    .items_center()
                    .gap_0p5()
                    .when(running, |actions| {
                        actions.child(
                            div()
                                .id(SharedString::from(format!("session-stop-{}", id_for_stop)))
                                .size(px(22.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_color(theme.success)
                                .hover(|style| style.bg(theme.muted).text_color(theme.danger))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.chat.update(cx, |chat, cx| {
                                        chat.abort_session(id_for_stop.clone(), cx)
                                    });
                                }))
                                .child(Icon::new(IconName::Square).size(px(10.))),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("session-delete-{}", id_for_delete)))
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
                                this.chat.update(cx, |chat, cx| {
                                    chat.delete_session(id_for_delete.clone(), cx)
                                });
                            }))
                            .child(Icon::new(IconName::Trash).size(px(13.))),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .child(self.render_toasts(cx))
    }
}

fn project_catalog(sessions: &[SessionItem]) -> Vec<(String, String, usize)> {
    let mut map: Vec<(String, String, usize)> = vec![];
    for session in sessions {
        let key = session.cwd.clone().unwrap_or_default();
        let label = if key.is_empty() {
            t("sidebar.noFolder")
        } else {
            key.rsplit('/').next().unwrap_or(&key).to_string()
        };
        if let Some(entry) = map.iter_mut().find(|(path, _, _)| path == &key) {
            entry.2 += 1;
        } else {
            map.push((key, label, 1));
        }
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

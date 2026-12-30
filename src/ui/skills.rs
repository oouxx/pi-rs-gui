//! Skills & Prompts view: discovered skills, prompt templates, file preview.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use serde_json::Value;

use crate::backend::Backend;
use crate::chat_store::{ChatStore, ToastVariant};
use crate::i18n::t;
use crate::service;
use crate::ui::root::AppRoot;
use crate::ui::{json_bool, json_str};

#[derive(Clone, Default)]
pub struct SkillItem {
    pub name: String,
    pub description: String,
    pub file_path: String,
    pub scope: String,
    pub disable_model_invocation: bool,
}

impl SkillItem {
    fn from_json(value: &Value) -> Self {
        Self {
            name: json_str(value, "name").to_string(),
            description: json_str(value, "description").to_string(),
            file_path: json_str(value, "filePath").to_string(),
            scope: json_str(value, "scope").to_string(),
            disable_model_invocation: json_bool(value, "disableModelInvocation"),
        }
    }
}

#[derive(Clone, Default)]
pub struct PromptItem {
    pub name: String,
    pub description: String,
    pub file_path: String,
    pub source: String,
    pub append: bool,
    pub argument_hint: Option<String>,
}

impl PromptItem {
    fn from_json(value: &Value) -> Self {
        Self {
            name: json_str(value, "name").to_string(),
            description: json_str(value, "description").to_string(),
            file_path: json_str(value, "filePath").to_string(),
            source: json_str(value, "source").to_string(),
            append: json_bool(value, "append"),
            argument_hint: value
                .get("argumentHint")
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SkillsTab {
    Skills,
    Prompts,
}

pub struct SkillsView {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    shell: gpui::WeakEntity<AppRoot>,
    tab: SkillsTab,
    category: String,
    search_input: Entity<InputState>,
    skills: Vec<SkillItem>,
    prompts: Vec<PromptItem>,
    loading: bool,
    prompts_loading: bool,
    error: Option<String>,
    prompts_error: Option<String>,
    loaded: bool,
    _subscriptions: Vec<Subscription>,
}

impl SkillsView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat: Entity<ChatStore>,
        shell: gpui::WeakEntity<AppRoot>,
    ) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("skills.search")));
        let subscriptions = vec![cx.subscribe(&search_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })];
        Self {
            backend,
            chat,
            shell,
            tab: SkillsTab::Skills,
            category: "all".into(),
            search_input,
            skills: vec![],
            prompts: vec![],
            loading: false,
            prompts_loading: false,
            error: None,
            prompts_error: None,
            loaded: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.loading = true;
        self.error = None;
        let cwd = self.chat.read(cx).active_cwd();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::list_skills(cwd).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(items) => {
                        this.skills = items.iter().map(SkillItem::from_json).collect();
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh_prompts(&mut self, cx: &mut Context<Self>) {
        self.prompts_loading = true;
        self.prompts_error = None;
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::list_prompt_templates(&store).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.prompts_loading = false;
                match result {
                    Ok(items) => {
                        this.prompts = items.iter().map(PromptItem::from_json).collect();
                        this.prompts_error = None;
                    }
                    Err(error) => this.prompts_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_preview(&mut self, title: String, path: String, cx: &mut Context<Self>) {
        let cwd = self.chat.read(cx).active_cwd();
        let backend = self.backend.clone();
        let path_display = path.clone();
        cx.spawn(async move |_this, cx| {
            let result = backend
                .run(async move { service::read_workspace_file(cwd, path).await })
                .await;
            let content = match result {
                Ok(text) => text,
                Err(error) => format!("Failed to read file: {error}"),
            };
            let _ = cx.update(|cx| {
                let Some(handle) = cx.windows().into_iter().next() else {
                    return;
                };
                let _ = handle.update(cx, |_, window, cx| {
                    window.open_dialog(cx, move |dialog, _window, cx| {
                        let theme = cx.theme().clone();
                        dialog
                            .w(px(680.))
                            .title(SharedString::from(title.clone()))
                            .child(
                                v_flex().gap_2()
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(theme.muted_foreground)
                                            .child(path_display.clone()),
                                    )
                                    .child(
                                        div()
                                            .id("preview-content")
                                            .max_h(px(480.))
                                            .overflow_y_scroll()
                                            .child(
                                                div()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_size(px(12.))
                                                    .line_height(px(19.))
                                                    .text_color(theme.foreground)
                                                    .child(content.clone()),
                                            ),
                                    ),
                            )
                    });
                });
            });
        })
        .detach();
    }

    fn open_in_editor(&mut self, path: String, cx: &mut Context<Self>) {
        let cwd = self.chat.read(cx).active_cwd();
        let backend = self.backend.clone();
        let shell = self.shell.clone();
        cx.spawn(async move |_this, cx| {
            let result = backend
                .run(async move { service::open_file(path, cwd).await })
                .await;
            if let Err(error) = result {
                let _ = shell.update(cx, |root, cx| {
                    root.toast(
                        ToastVariant::Error,
                        t("skills.failedToOpen"),
                        Some(error.to_string()),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

}

impl Render for SkillsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self.search_input.read(cx).value().to_lowercase();
        let query = query.trim().to_string();

        let mut root = v_flex().size_full().bg(theme.background);

        let title = match self.tab {
            SkillsTab::Skills => t("skills.title"),
            SkillsTab::Prompts => t("skills.promptsTitle"),
        };
        let mut header = h_flex()
            .h(px(48.))
            .px_3()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("skills-sidebar-toggle")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::PanelLeft).size(px(15.)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let _ = this.shell.update(cx, |root, cx| {
                            root.sidebar_collapsed = !root.sidebar_collapsed;
                            cx.notify();
                        });
                    })),
            )
            .child(div().text_sm().font_weight(gpui::FontWeight::MEDIUM).child(title))
            .child(div().flex_1());
        // Segmented control: Skills / Prompts
        let seg = h_flex()
            .p_0p5()
            .gap_0p5()
            .rounded_lg()
            .bg(theme.muted.opacity(0.6));
        let mut seg = seg;
        for (tab, label_key) in [
            (SkillsTab::Skills, "skills.title"),
            (SkillsTab::Prompts, "skills.promptsTitle"),
        ] {
            let active = self.tab == tab;
            seg = seg.child(
                div()
                    .id(SharedString::from(format!("skills-tab-{label_key}")))
                    .px_2p5()
                    .h(px(26.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .when(active, |el| el.bg(theme.background).text_color(theme.foreground))
                    .when(!active, |el| el.text_color(theme.muted_foreground))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.tab = tab;
                        if tab == SkillsTab::Prompts {
                            this.refresh_prompts(cx);
                        }
                        cx.notify();
                    }))
                    .child(t(label_key)),
            );
        }
        header = header.child(seg);
        root = root.child(header);

        let mut body = v_flex()
            .id("skills-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .gap_4();
        body = body.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div().w(px(280.)).child(
                        Input::new(&self.search_input)
                            .prefix(
                                Icon::new(IconName::Search)
                                    .size(px(13.))
                                    .text_color(theme.muted_foreground),
                            )
                            .small()
                            .h(px(32.)),
                    ),
                )
                .child(div().flex_1())
                .child(
                    Button::new("skills-refresh")
                        .outline()
                        .small()
                        .icon(Icon::new(IconName::RefreshCw).size(px(13.)))
                        .label(t("common.refresh"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| match this.tab {
                            SkillsTab::Skills => this.refresh(cx),
                            SkillsTab::Prompts => this.refresh_prompts(cx),
                        })),
                ),
        );

        match self.tab {
            SkillsTab::Skills => {
                // Category pills
                let counts = |scope: &str| {
                    self.skills
                        .iter()
                        .filter(|skill| scope == "all" || skill.scope == scope)
                        .count()
                };
                let mut pills = h_flex().gap_1();
                for (id, label_key) in [
                    ("all", "skills.all"),
                    ("global", "skills.global"),
                    ("workspace", "skills.workspace"),
                    ("custom", "skills.customPaths"),
                ] {
                    let active = self.category == id;
                    let label = format!("{} {}", t(label_key), counts(id));
                    pills = pills.child(
                        div()
                            .id(SharedString::from(format!("skills-cat-{id}")))
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .border_1()
                            .border_color(if active { theme.primary } else { theme.border })
                            .when(active, |el| el.bg(theme.primary.opacity(0.1)).text_color(theme.primary))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.muted))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.category = id.to_string();
                                cx.notify();
                            }))
                            .child(label),
                    );
                }
                body = body.child(pills);

                if self.loading && !self.loaded {
                    body = body.child(
                        div()
                            .py_8()
                            .text_center()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t("skills.loading")),
                    );
                } else if let Some(error) = self.error.clone() {
                    body = body.child(
                        v_flex()
                            .gap_2()
                            .items_start()
                            .child(div().text_xs().text_color(theme.danger).child(error))
                            .child(
                                Button::new("skills-retry")
                                    .outline()
                                    .small()
                                    .label(t("common.retry"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.refresh(cx);
                                    })),
                            ),
                    );
                } else {
                    let filtered: Vec<SkillItem> = self
                        .skills
                        .iter()
                        .filter(|skill| {
                            if self.category != "all" && skill.scope != self.category {
                                return false;
                            }
                            if query.is_empty() {
                                return true;
                            }
                            skill.name.to_lowercase().contains(&query)
                                || skill.description.to_lowercase().contains(&query)
                                || skill.file_path.to_lowercase().contains(&query)
                        })
                        .cloned()
                        .collect();
                    if filtered.is_empty() {
                        body = body.child(
                            v_flex()
                                .py_10()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(t("skills.emptyTitle")),
                                )
                                .child(
                                    div()
                                        .max_w(px(420.))
                                        .text_center()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(t("skills.emptyHint")),
                                ),
                        );
                    }
                    for skill in filtered {
                        let scope_label = match skill.scope.as_str() {
                            "global" => t("skills.global"),
                            "workspace" => t("skills.workspace"),
                            _ => t("skills.custom"),
                        };
                        let path = skill.file_path.clone();
                        let path2 = skill.file_path.clone();
                        let preview_title = skill.name.clone();
                        body = body.child(
                            v_flex()
                                .w_full()
                                .max_w(px(760.))
                                .px_4()
                                .py_3()
                                .gap_1()
                                .rounded_xl()
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.background)
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .child(skill.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_md()
                                                .bg(theme.muted)
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(scope_label),
                                        )
                                        .when(skill.disable_model_invocation, |el| {
                                            el.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_md()
                                                    .bg(theme.muted)
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(t("skills.manualOnly")),
                                            )
                                        })
                                        .child(div().flex_1())
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "skill-preview-{}",
                                                skill.name
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::Eye).size(px(13.)))
                                            .tooltip(t("common.preview"))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.open_preview(
                                                    preview_title.clone(),
                                                    path.clone(),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "skill-open-{}",
                                                skill.name
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::ExternalLink).size(px(13.)))
                                            .tooltip(t("common.openInEditor"))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.open_in_editor(path2.clone(), cx);
                                            })),
                                        ),
                                )
                                .when(!skill.description.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .line_height(px(19.))
                                            .text_color(theme.muted_foreground)
                                            .child(skill.description.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .text_xs()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_color(theme.muted_foreground.opacity(0.7))
                                        .child(skill.file_path.clone()),
                                ),
                        );
                    }
                }
            }
            SkillsTab::Prompts => {
                if self.prompts_loading && self.prompts.is_empty() {
                    body = body.child(
                        div()
                            .py_8()
                            .text_center()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t("skills.loadingPrompts")),
                    );
                } else if let Some(error) = self.prompts_error.clone() {
                    body = body.child(
                        v_flex()
                            .gap_2()
                            .items_start()
                            .child(div().text_xs().text_color(theme.danger).child(error))
                            .child(
                                Button::new("prompts-retry")
                                    .outline()
                                    .small()
                                    .label(t("common.retry"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.refresh_prompts(cx);
                                    })),
                            ),
                    );
                } else {
                    let filtered: Vec<PromptItem> = self
                        .prompts
                        .iter()
                        .filter(|prompt| {
                            query.is_empty()
                                || prompt.name.to_lowercase().contains(&query)
                                || prompt.description.to_lowercase().contains(&query)
                                || prompt.file_path.to_lowercase().contains(&query)
                        })
                        .cloned()
                        .collect();
                    if filtered.is_empty() {
                        body = body.child(
                            v_flex()
                                .py_10()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(t("skills.emptyPromptsTitle")),
                                )
                                .child(
                                    div()
                                        .max_w(px(420.))
                                        .text_center()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(t("skills.emptyPromptsHint")),
                                ),
                        );
                    }
                    for prompt in filtered {
                        let path = prompt.file_path.clone();
                        let path2 = prompt.file_path.clone();
                        let preview_title = prompt.name.clone();
                        body = body.child(
                            v_flex()
                                .w_full()
                                .max_w(px(760.))
                                .px_4()
                                .py_3()
                                .gap_1()
                                .rounded_xl()
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.background)
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_family(theme.mono_font_family.clone())
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .child(format!("/{}", prompt.name)),
                                        )
                                        .when_some(prompt.argument_hint.clone(), |el, hint| {
                                            el.child(
                                                div()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(hint),
                                            )
                                        })
                                        .when(!prompt.source.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_md()
                                                    .bg(theme.muted)
                                                    .text_size(px(10.))
                                                    .text_color(theme.muted_foreground)
                                                    .child(prompt.source.clone()),
                                            )
                                        })
                                        .when(prompt.append, |el| {
                                            el.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_md()
                                                    .bg(theme.muted)
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(t("skills.append")),
                                            )
                                        })
                                        .child(div().flex_1())
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "prompt-preview-{}",
                                                prompt.name
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::Eye).size(px(13.)))
                                            .tooltip(t("common.preview"))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.open_preview(
                                                    preview_title.clone(),
                                                    path.clone(),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "prompt-open-{}",
                                                prompt.name
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::ExternalLink).size(px(13.)))
                                            .tooltip(t("common.openInEditor"))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.open_in_editor(path2.clone(), cx);
                                            })),
                                        ),
                                )
                                .when(!prompt.description.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(prompt.description.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .text_xs()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_color(theme.muted_foreground.opacity(0.7))
                                        .child(prompt.file_path.clone()),
                                ),
                        );
                    }
                }
            }
        }
        root.child(body)
    }
}

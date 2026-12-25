//! Models settings tab: default model, scoped models (Ctrl/Cmd+P cycling),
//! provider API keys and custom providers.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window,
    AppContext as _,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use serde_json::Value;

use crate::backend::Backend;
use crate::chat_model::{canonical_thinking_level, thinking_level_options};
use crate::chat_store::{ChatStore, ToastVariant};
use crate::i18n::{t, tf};
use crate::service;
use crate::ui::root::AppRoot;
use crate::ui::{json_bool, json_str, ModelOption, ProviderInfo};

pub struct ModelsSettings {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    shell: gpui::WeakEntity<AppRoot>,
    providers: Vec<ProviderInfo>,
    models: Vec<ModelOption>,
    custom_providers: Vec<Value>,
    default_provider: String,
    default_model: String,
    thinking_level: String,
    scoped: Vec<String>,
    scoped_search: Entity<InputState>,
    model_search: Entity<InputState>,
    key_inputs: HashMap<String, Entity<InputState>>,
    loading: bool,
    loaded: bool,
    _subscriptions: Vec<Subscription>,
}

impl ModelsSettings {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat: Entity<ChatStore>,
        shell: gpui::WeakEntity<AppRoot>,
    ) -> Self {
        let scoped_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("models.searchModels")));
        let model_search = cx
            .new(|cx| InputState::new(window, cx).placeholder(t("models.typeToSearch")));
        let subscriptions = vec![
            cx.subscribe(&scoped_search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&model_search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            backend,
            chat,
            shell,
            providers: vec![],
            models: vec![],
            custom_providers: vec![],
            default_provider: String::new(),
            default_model: String::new(),
            thinking_level: "medium".to_string(),
            scoped: vec![],
            scoped_search,
            model_search,
            key_inputs: HashMap::new(),
            loading: false,
            loaded: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        if !self.loaded {
            self.refresh(cx);
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.loaded = true;
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let providers = backend.run(async { service::get_providers().await }).await.ok();
            let models = backend.run(async { service::get_models().await }).await.ok();
            let settings = backend
                .run(async move { service::get_model_settings(&store).await })
                .await
                .ok();
            let custom = backend
                .run(async { service::list_custom_providers().await })
                .await
                .ok();
            let store2 = backend.store().clone();
            let scoped = backend
                .run(async move { service::get_scoped_models(&store2).await })
                .await
                .ok();
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if let Some(value) = providers {
                    this.providers = value
                        .get("providers")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(ProviderInfo::from_json)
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
                                .filter_map(ModelOption::from_json)
                                .collect()
                        })
                        .unwrap_or_default();
                }
                if let Some(value) = settings {
                    if let Some(settings) = value.get("settings") {
                        this.default_provider =
                            json_str(settings, "defaultProvider").to_string();
                        this.default_model = json_str(settings, "defaultModelId").to_string();
                        let level = json_str(settings, "defaultThinkingLevel");
                        if !level.is_empty() {
                            this.thinking_level = level.to_string();
                        }
                    }
                }
                if let Some(value) = scoped {
                    if let Some(patterns) = value.get("patterns").and_then(Value::as_array) {
                        this.scoped = patterns
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect();
                    }
                }
                if let Some(items) = custom {
                    this.custom_providers = items;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toast(
        &mut self,
        variant: ToastVariant,
        title: impl Into<String>,
        description: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        let title = title.into();
        let _ = shell.update(cx, |root, cx| root.toast(variant, title, description, cx));
    }

    fn select_default(&mut self, provider: String, model_id: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let level = self.thinking_level.clone();
        let provider_for_future = provider.clone();
        let model_for_future = model_id.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::set_default_model(&store, provider_for_future, model_for_future)
                        .await?;
                    service::set_default_thinking_level(&store, level).await?;
                    Ok::<(), crate::state::error::AppError>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.default_provider = provider;
                    this.default_model = model_id;
                    cx.notify();
                }
                Err(error) => this.toast(
                    ToastVariant::Error,
                    t("models.defaultSaveFailed"),
                    Some(error.to_string()),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn select_thinking(&mut self, level: String, cx: &mut Context<Self>) {
        self.thinking_level = level.clone();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::set_default_thinking_level(&store, level).await })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.toast(
                        ToastVariant::Error,
                        t("models.thinkingSaveFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn toggle_scoped(&mut self, pattern: String, cx: &mut Context<Self>) {
        let next: Vec<String> = if self.scoped.contains(&pattern) {
            self.scoped
                .iter()
                .filter(|item| **item != pattern)
                .cloned()
                .collect()
        } else {
            let mut list = self.scoped.clone();
            list.push(pattern);
            list
        };
        self.scoped = next.clone();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::set_scoped_models(&store, next).await })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(value) => {
                    if let Some(patterns) = value.get("patterns").and_then(Value::as_array) {
                        this.scoped = patterns
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect();
                    }
                    if json_bool(&value, "applied") == false {
                        if let Some(warning) = value.get("warning").and_then(Value::as_str) {
                            this.toast(
                                ToastVariant::Error,
                                t("models.scopedSaved"),
                                Some(warning.to_string()),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                }
                Err(error) => this.toast(
                    ToastVariant::Error,
                    t("models.scopedSaveFailed"),
                    Some(error.to_string()),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn save_api_key(&mut self, provider_id: String, cx: &mut Context<Self>) {
        let Some(input) = self.key_inputs.get(&provider_id).cloned() else {
            return;
        };
        let key = input.read(cx).value().to_string();
        if key.trim().is_empty() {
            return;
        }
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let provider_for_future = provider_id.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::set_provider_api_key(&store, provider_for_future, key).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        if let Some(input) = this.key_inputs.get(&provider_id) {
                            if let Some(handle) = cx.windows().into_iter().next() {
                                let _ = handle.update(cx, |_, window, cx| {
                                    input.update(cx, |state, cx| {
                                        state.set_value("", window, cx);
                                    });
                                });
                            }
                        }
                        this.refresh(cx);
                    }
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("models.keySaveFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn key_input(&mut self, provider_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = self.key_inputs.get(provider_id) {
            return input.clone();
        }
        let placeholder = self
            .providers
            .iter()
            .find(|p| p.id == provider_id)
            .map(|p| {
                if p.has_auth {
                    t("models.keySet")
                } else {
                    tf("models.enterKey", &[("provider", p.id.clone())])
                }
            })
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .masked(true)
        });
        self.key_inputs
            .insert(provider_id.to_string(), input.clone());
        input
    }
}

pub fn section_title(title: String, theme: &gpui_kit::component::theme::Theme) -> impl IntoElement {
    div()
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(title)
}

impl Render for ModelsSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.loading && self.models.is_empty() {
            return v_flex().py_8().child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("models.loading")),
            );
        }

        let provider_names: HashMap<String, String> = self
            .providers
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let query = self.model_search.read(cx).value().to_lowercase();
        let query = query.trim().to_string();
        let filtered: Vec<ModelOption> = self
            .models
            .iter()
            .filter(|model| {
                query.is_empty()
                    || model.label.to_lowercase().contains(&query)
                    || model.model_id.to_lowercase().contains(&query)
                    || model.provider_id.to_lowercase().contains(&query)
            })
            .take(60)
            .cloned()
            .collect();

        let current_provider = self.default_provider.clone();
        let current_model = self.default_model.clone();

        let default_model_list = v_flex()
            .id("models-default-list")
            .max_h(px(200.))
            .overflow_y_scroll()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .p_1()
            .gap_0p5()
            .children(filtered.into_iter().map(|model| {
                let selected =
                    model.provider_id == current_provider && model.model_id == current_model;
                let provider_name = provider_names
                    .get(&model.provider_id)
                    .cloned()
                    .unwrap_or_else(|| model.provider_id.clone());
                let provider = model.provider_id.clone();
                let model_id = model.model_id.clone();
                h_flex()
                    .id(SharedString::from(format!(
                        "default-model-{}/{}",
                        model.provider_id, model.model_id
                    )))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(theme.primary.opacity(0.12)))
                    .hover(|style| style.bg(theme.muted.opacity(0.7)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_default(provider.clone(), model_id.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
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
                    })
            }));

        let supported: Vec<Value> = self
            .models
            .iter()
            .find(|m| m.provider_id == current_provider && m.model_id == current_model)
            .map(|m| {
                m.supported_thinking_levels
                    .iter()
                    .map(|level| Value::String(level.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let level_options = thinking_level_options(
            (!supported.is_empty()).then_some(&supported),
            Some(&self.thinking_level),
        );
        let current_level = canonical_thinking_level(Some(&self.thinking_level)).to_string();

        let scoped_query = self.scoped_search.read(cx).value().to_lowercase();
        let scoped_query = scoped_query.trim().to_string();
        let scoped_models: Vec<ModelOption> = self
            .models
            .iter()
            .filter(|model| {
                scoped_query.is_empty()
                    || format!("{} {}", model.pattern(), model.label)
                        .to_lowercase()
                        .contains(&scoped_query)
            })
            .take(80)
            .cloned()
            .collect();

        let mut root = v_flex().w_full().gap_8().pb_8();

        // Default model
        root = root.child(
            v_flex().gap_3()
                .child(section_title(t("models.defaultModel"), &theme))
                .child(
                    div().w(px(320.)).child(
                        Input::new(&self.model_search)
                            .prefix(
                                Icon::new(IconName::Search)
                                    .size(px(12.))
                                    .text_color(theme.muted_foreground),
                            )
                            .small()
                            .h(px(32.)),
                    ),
                )
                .child(default_model_list)
                .when(!current_provider.is_empty() && !current_model.is_empty(), |el| {
                    let provider_name = provider_names
                        .get(&current_provider)
                        .cloned()
                        .unwrap_or_else(|| current_provider.clone());
                    el.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} {} {} {}",
                                t("models.current"),
                                current_model,
                                t("models.via"),
                                provider_name
                            )),
                    )
                })
                .child(
                    h_flex().gap_2().items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(t("models.thinking")),
                        )
                        .child(h_flex().flex_wrap().gap_1().children(level_options.into_iter().map(|level| {
                            let active = level == current_level;
                            let level_owned = level.to_string();
                            div()
                                .id(SharedString::from(format!("default-thinking-{level}")))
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
                                    this.select_thinking(level_owned.clone(), cx);
                                }))
                                .child(t(&format!("thinkingLevel.{level}")))
                        }))),
                ),
        );

        // Scoped models
        let mut scoped_list = v_flex()
            .id("models-scoped-list")
            .max_h(px(220.))
            .overflow_y_scroll()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .p_1p5()
            .gap_0p5();
        if scoped_models.is_empty() {
            scoped_list = scoped_list.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("models.noMatching")),
            );
        }
        for model in scoped_models {
            let pattern = model.pattern();
            let checked = self.scoped.contains(&pattern);
            let pattern_for_click = pattern.clone();
            scoped_list = scoped_list.child(
                h_flex()
                    .id(SharedString::from(format!("scoped-{pattern}")))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.muted.opacity(0.6)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_scoped(pattern_for_click.clone(), cx);
                    }))
                    .child(
                        Checkbox::new(SharedString::from(format!("scoped-check-{pattern}")))
                            .checked(checked)
                            .on_click(cx.listener({
                                let pattern = pattern.clone();
                                move |this, _: &bool, _, cx| {
                                    this.toggle_scoped(pattern.clone(), cx);
                                }
                            })),
                    )
                    .child(div().text_xs().child(model.label.clone()))
                    .child(
                        div()
                            .ml_auto()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(pattern),
                    ),
            );
        }
        let scoped_hint = if self.scoped.is_empty() {
            t("models.noneScoped")
        } else {
            tf(
                "models.selected",
                &[("count", self.scoped.len().to_string())],
            )
        };
        root = root.child(
            v_flex().gap_2()
                .child(section_title(t("models.scopedTitle"), &theme))
                .child(
                    div()
                        .max_w(px(520.))
                        .text_xs()
                        .line_height(px(19.))
                        .text_color(theme.muted_foreground)
                        .child(t("models.scopedHint")),
                )
                .child(
                    div().w(px(320.)).child(
                        Input::new(&self.scoped_search)
                            .small()
                            .h(px(32.)),
                    ),
                )
                .child(scoped_list)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(scoped_hint),
                ),
        );

        // API keys
        let mut keys_section = v_flex().gap_1().child(section_title(t("models.apiKeys"), &theme));
        for provider in self.providers.clone() {
            let provider_id = provider.id.clone();
            let input = self.key_input(&provider_id, window, cx);
            let has_auth = provider.has_auth;
            keys_section = keys_section.child(
                h_flex()
                    .py_2()
                    .gap_3()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .w(px(120.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(provider.name.clone()),
                    )
                    .child(div().flex_1().min_w_0().child(Input::new(&input).small().h(px(32.))))
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .text_xs()
                            .text_color(if has_auth {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            })
                            .child(
                                Icon::new(if has_auth {
                                    IconName::CircleCheck
                                } else {
                                    IconName::CircleX
                                })
                                .size(px(12.)),
                            )
                            .child(if has_auth {
                                t("models.connected")
                            } else {
                                t("models.noKey")
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("save-key-{provider_id}")))
                            .outline()
                            .xsmall()
                            .label(t("common.save"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.save_api_key(provider_id.clone(), cx);
                            })),
                    ),
            );
        }
        root = root.child(keys_section);

        // Custom providers
        let mut custom_section =
            v_flex().gap_2().child(section_title(t("models.customProviders"), &theme));
        if self.custom_providers.is_empty() {
            custom_section = custom_section.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("models.noCustomProviders")),
            );
        }
        for item in self.custom_providers.clone() {
            let name = json_str(&item, "name");
            let id = json_str(&item, "id");
            let base_url = json_str(&item, "baseUrl");
            custom_section = custom_section.child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_3()
                    .items_center()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(if name.is_empty() {
                                id.to_string()
                            } else {
                                name.to_string()
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(base_url.to_string()),
                    ),
            );
        }
        root = root.child(custom_section);
        let _ = self.chat.read(cx);
        root
    }
}

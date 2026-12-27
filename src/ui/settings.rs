//! Settings view: General / Models / MCP / Skills / Extensions / Keybindings /
//! About tabs.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use serde_json::{json, Value};

use crate::backend::Backend;
use crate::chat_model::{canonical_thinking_level, THINKING_LEVELS};
use crate::chat_store::{ChatStore, ToastVariant};
use crate::i18n::{t, tf, LanguagePreference};
use crate::keybindings;
use crate::service;
use crate::ui::mcp::{segmented, McpSettings};
use crate::ui::models::{section_title, ModelsSettings};
use crate::ui::root::AppRoot;
use crate::ui::{format_size, json_bool, json_f64, json_str, json_u64};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Models,
    Mcp,
    Skills,
    Extensions,
    Keybindings,
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 7] = [
        SettingsTab::General,
        SettingsTab::Models,
        SettingsTab::Mcp,
        SettingsTab::Skills,
        SettingsTab::Extensions,
        SettingsTab::Keybindings,
        SettingsTab::About,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::General => "settings.general",
            Self::Models => "settings.models",
            Self::Mcp => "settings.mcp",
            Self::Skills => "settings.skills",
            Self::Extensions => "settings.extensions",
            Self::Keybindings => "settings.keybindings",
            Self::About => "settings.about",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::General => IconName::SlidersHorizontal,
            Self::Models => IconName::Bot,
            Self::Mcp => IconName::Server,
            Self::Skills => IconName::BookOpen,
            Self::Extensions => IconName::Puzzle,
            Self::Keybindings => IconName::Keyboard,
            Self::About => IconName::Info,
        }
    }
}

pub struct SettingsView {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    shell: gpui::WeakEntity<AppRoot>,
    active_tab: SettingsTab,
    models_view: Entity<ModelsSettings>,
    mcp_view: Entity<McpSettings>,
    focus_handle: FocusHandle,

    // General
    settings: Option<Value>,
    settings_loaded: bool,
    reserve_input: Entity<InputState>,
    keep_input: Entity<InputState>,
    agent_theme_input: Entity<InputState>,
    shell_path_input: Entity<InputState>,
    shell_prefix_input: Entity<InputState>,
    external_editor_input: Entity<InputState>,
    image_cache: Option<Value>,
    clearing_cache: bool,
    adding_path: Option<String>,

    // Skills tab
    skill_count: Option<usize>,

    // Extensions
    extensions: Vec<Value>,
    extensions_loaded: bool,
    session_tools: Vec<Value>,
    tools_loaded: bool,
    extension_settings: Value,
    agent_dir: String,
    show_web_settings: bool,
    web_search_provider: String,
    web_fetch_provider: String,
    crawl4ai_endpoint: String,
    crawl4ai_filter: String,
    safe_search: String,
    deepseek_base_url: Entity<InputState>,
    deepseek_key: Entity<InputState>,
    searxng_base_url: Entity<InputState>,
    searxng_key: Entity<InputState>,
    searxng_language: Entity<InputState>,
    searxng_categories: Entity<InputState>,
    ollama_host: Entity<InputState>,
    crawl4ai_base_url: Entity<InputState>,
    crawl4ai_key: Entity<InputState>,
    crawl4ai_query: Entity<InputState>,

    // Keybindings
    recording: Option<String>,
    conflict: Option<String>,

    // Updates
    update_checking: bool,
    update_checked: bool,
    update_installing: bool,
    update_info: Option<crate::updater::UpdateInfo>,
    update_progress: Option<(u64, Option<u64>)>,
    update_error: Option<String>,

    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat: Entity<ChatStore>,
        shell: gpui::WeakEntity<AppRoot>,
    ) -> Self {
        let models_view = cx.new(|cx| {
            ModelsSettings::new(window, cx, backend.clone(), chat.clone(), shell.clone())
        });
        let mcp_view = cx
            .new(|cx| McpSettings::new(window, cx, backend.clone(), chat.clone(), shell.clone()));
        let focus_handle = cx.focus_handle();

        let input = |window: &mut Window, cx: &mut Context<Self>, placeholder: &str| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let reserve_input = input(window, cx, "");
        let keep_input = input(window, cx, "");
        let agent_theme_input = input(window, cx, "default");
        let shell_path_input = input(window, cx, "/bin/zsh");
        let shell_prefix_input = input(window, cx, "none");
        let external_editor_input = input(window, cx, "code");
        let key_placeholder = t("extensions.keyPlaceholder");
        let query_placeholder = t("extensions.crawl4aiQueryPlaceholder");
        let deepseek_base_url = input(window, cx, "");
        let deepseek_key = input(window, cx, &key_placeholder);
        let searxng_base_url = input(window, cx, "");
        let searxng_key = input(window, cx, &key_placeholder);
        let searxng_language = input(window, cx, "");
        let searxng_categories = input(window, cx, "");
        let ollama_host = input(window, cx, "http://localhost:11434");
        let crawl4ai_base_url = input(window, cx, "");
        let crawl4ai_key = input(window, cx, &key_placeholder);
        let crawl4ai_query = input(window, cx, &query_placeholder);

        let mut subscriptions = vec![];
        subscriptions.push(cx.observe(&chat, |_, _, cx| cx.notify()));

        let subscribe_commit = |input: &Entity<InputState>,
                                cx: &mut Context<Self>,
                                handler: fn(&mut SettingsView, String, &mut Context<SettingsView>)| {
            let input = input.clone();
            let _ = (input, handler);
        };
        let _ = subscribe_commit;

        macro_rules! commit_sub {
            ($input:expr, $handler:expr) => {{
                let handler = $handler;
                subscriptions.push(cx.subscribe(&$input, move |this, entity, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        let value = entity.read(cx).value().to_string();
                        handler(this, value, cx);
                    }
                }));
            }};
        }

        commit_sub!(shell_path_input, |this: &mut SettingsView, value: String, cx: &mut Context<SettingsView>| {
            this.apply_setting("shellPath", json!(value), cx)
        });
        commit_sub!(shell_prefix_input, |this: &mut SettingsView, value: String, cx: &mut Context<SettingsView>| {
            this.apply_setting("shellCommandPrefix", json!(value), cx)
        });
        commit_sub!(external_editor_input, |this: &mut SettingsView, value: String, cx: &mut Context<SettingsView>| {
            this.apply_setting("externalEditor", json!(value), cx)
        });
        commit_sub!(agent_theme_input, |this: &mut SettingsView, value: String, cx: &mut Context<SettingsView>| {
            this.apply_setting("theme", json!(value), cx)
        });
        commit_sub!(reserve_input, |this: &mut SettingsView, value: String, cx: &mut Context<SettingsView>| {
            if let Ok(tokens) = value.trim().parse::<u64>() {
                if tokens > 0 {
                    this.apply_setting("compactionReserveTokens", json!(tokens), cx);
                }
            }
        });
        commit_sub!(keep_input, |this: &mut SettingsView, value: String, cx: &mut Context<SettingsView>| {
            if let Ok(tokens) = value.trim().parse::<u64>() {
                if tokens > 0 {
                    this.apply_setting("compactionKeepRecentTokens", json!(tokens), cx);
                }
            }
        });
        for input in [
            &deepseek_base_url,
            &deepseek_key,
            &searxng_base_url,
            &searxng_key,
            &searxng_language,
            &searxng_categories,
            &ollama_host,
            &crawl4ai_base_url,
            &crawl4ai_key,
            &crawl4ai_query,
        ] {
            subscriptions.push(cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }

        Self {
            backend,
            chat,
            shell,
            active_tab: SettingsTab::General,
            models_view,
            mcp_view,
            focus_handle,
            settings: None,
            settings_loaded: false,
            reserve_input,
            keep_input,
            agent_theme_input,
            shell_path_input,
            shell_prefix_input,
            external_editor_input,
            image_cache: None,
            clearing_cache: false,
            adding_path: None,
            skill_count: None,
            extensions: vec![],
            extensions_loaded: false,
            session_tools: vec![],
            tools_loaded: false,
            extension_settings: Value::Null,
            agent_dir: String::new(),
            show_web_settings: false,
            web_search_provider: "auto".into(),
            web_fetch_provider: "auto".into(),
            crawl4ai_endpoint: String::new(),
            crawl4ai_filter: String::new(),
            safe_search: "default".into(),
            deepseek_base_url,
            deepseek_key,
            searxng_base_url,
            searxng_key,
            searxng_language,
            searxng_categories,
            ollama_host,
            crawl4ai_base_url,
            crawl4ai_key,
            crawl4ai_query,
            recording: None,
            conflict: None,
            update_checking: false,
            update_checked: false,
            update_installing: false,
            update_info: None,
            update_progress: None,
            update_error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Re-read the general settings after `settings.json` changed on disk.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.settings_loaded = false;
        self.ensure_settings(cx);
        self.tools_loaded = false;
        if self.active_tab == SettingsTab::Extensions {
            self.ensure_tools(cx);
            self.refresh_tools(cx);
        }
    }

    /// Re-read the model providers after `models.json` changed on disk.
    pub fn reload_models(&mut self, cx: &mut Context<Self>) {
        self.models_view.update(cx, |view, cx| view.refresh(cx));
    }

    /// Re-read the MCP servers after `mcp.json` changed on disk.
    pub fn reload_mcp(&mut self, cx: &mut Context<Self>) {
        self.mcp_view.update(cx, |view, cx| view.refresh(cx));
    }

    pub fn set_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        match tab {
            SettingsTab::General | SettingsTab::About => self.ensure_settings(cx),
            SettingsTab::Skills => {
                self.ensure_settings(cx);
                self.refresh_skill_count(cx);
            }
            SettingsTab::Models => {
                self.models_view
                    .update(cx, |view, cx| view.ensure_loaded(cx));
            }
            SettingsTab::Mcp => {
                self.mcp_view.update(cx, |view, cx| view.ensure_loaded(cx));
            }
            SettingsTab::Extensions => {
                self.ensure_extensions(cx);
                self.ensure_tools(cx);
            }
            SettingsTab::Keybindings => {}
        }
        cx.notify();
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

    // ── General settings data ──

    fn ensure_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_loaded {
            return;
        }
        self.settings_loaded = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async { service::get_general_settings().await })
                .await;
            let cache = backend
                .run(async { service::get_image_cache_usage().await })
                .await
                .ok();
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(settings) => {
                        this.settings = Some(settings);
                        this.sync_inputs(cx);
                    }
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        "Could not load settings",
                        Some(error.to_string()),
                        cx,
                    ),
                }
                this.image_cache = cache;
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let reserve = json_u64(&settings, "compactionReserveTokens").to_string();
        let keep = json_u64(&settings, "compactionKeepRecentTokens").to_string();
        let agent_theme = settings
            .get("theme")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let shell_path = json_str(&settings, "shellPath").to_string();
        let shell_prefix = json_str(&settings, "shellCommandPrefix").to_string();
        let external_editor = json_str(&settings, "externalEditor").to_string();
        let pairs: Vec<(Entity<InputState>, String)> = vec![
            (self.reserve_input.clone(), reserve),
            (self.keep_input.clone(), keep),
            (self.agent_theme_input.clone(), agent_theme),
            (self.shell_path_input.clone(), shell_path),
            (self.shell_prefix_input.clone(), shell_prefix),
            (self.external_editor_input.clone(), external_editor),
        ];
        let Some(handle) = cx.windows().into_iter().next() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            for (input, value) in pairs {
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        });
    }

    fn apply_setting(&mut self, key: &'static str, value: Value, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let key_owned = key.to_string();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::set_general_setting(&store, key_owned, value).await
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(settings) => {
                    this.settings = Some(settings);
                    cx.notify();
                }
                Err(error) => this.toast(
                    ToastVariant::Error,
                    "Could not save setting",
                    Some(error.to_string()),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.update_checking || self.update_installing {
            return;
        }
        self.update_checking = true;
        self.update_checked = true;
        self.update_error = None;
        self.update_info = None;
        self.update_progress = None;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async { crate::updater::check_for_update().await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.update_checking = false;
                match result {
                    Ok(Some(info)) => this.update_info = Some(info),
                    Ok(None) => {
                        this.toast(ToastVariant::Success, t("updates.upToDate"), None, cx);
                    }
                    Err(error) => {
                        this.update_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        if self.update_installing {
            return;
        }
        let Some(info) = self.update_info.clone() else {
            return;
        };
        self.update_installing = true;
        self.update_error = None;
        self.update_progress = Some((0, None));
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            backend.handle().spawn(async move {
                if let Err(error) = crate::updater::download_and_install(info, tx.clone()).await {
                    let _ = tx.send(crate::updater::UpdateEvent::Failed(error));
                }
            });
            while let Some(event) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    match event {
                        crate::updater::UpdateEvent::Progress { downloaded, total } => {
                            this.update_progress = Some((downloaded, total));
                        }
                        crate::updater::UpdateEvent::Failed(error) => {
                            this.update_installing = false;
                            this.update_progress = None;
                            this.update_error = Some(error);
                        }
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, cx| {
                if this.update_installing {
                    this.update_installing = false;
                    this.update_progress = None;
                    if this.update_error.is_none() {
                        this.update_error =
                            Some("update task ended before installing".to_string());
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn refresh_cache_usage(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let usage = backend
                .run(async { service::get_image_cache_usage().await })
                .await
                .ok();
            let _ = this.update(cx, |this, cx| {
                this.image_cache = usage;
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_image_cache(&mut self, cx: &mut Context<Self>) {
        if self.clearing_cache {
            return;
        }
        self.clearing_cache = true;
        let backend = self.backend.clone();
        let chat = self.chat.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async { service::clear_image_cache().await })
                .await;
            chat.update(cx, |chat, cx| chat.reload_transcript(cx));
            let usage = backend
                .run(async { service::get_image_cache_usage().await })
                .await
                .ok();
            let _ = this.update(cx, |this, cx| {
                this.clearing_cache = false;
                this.image_cache = usage;
                match result {
                    Ok(value) => {
                        let freed = json_u64(&value, "freedBytes");
                        this.toast(
                            ToastVariant::Success,
                            tf(
                                "settings.cacheCleared",
                                &[("size", format_size(freed))],
                            ),
                            None,
                            cx,
                        );
                    }
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("settings.cacheClearFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_path(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let shell = self.shell.clone();
        cx.spawn(async move |_this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(path) = paths.first() {
                    let path = path.to_string_lossy().to_string();
                    let result = backend
                        .run(async move {
                            let value = service::get_general_settings().await?;
                            let mut list: Vec<String> = value
                                .get(key)
                                .and_then(Value::as_array)
                                .map(|items| {
                                    items
                                        .iter()
                                        .filter_map(|item| item.as_str().map(str::to_string))
                                        .collect()
                                })
                                .unwrap_or_default();
                            if !list.contains(&path) {
                                list.push(path);
                            }
                            service::set_general_setting(&store, key.to_string(), json!(list))
                                .await
                        })
                        .await;
                    if let Err(error) = result {
                        let _ = shell.update(cx, |root, cx| {
                            root.toast(
                                ToastVariant::Error,
                                "Could not save setting",
                                Some(error.to_string()),
                                cx,
                            );
                        });
                    }
                }
            }
        })
        .detach();
        self.settings_loaded = false;
        self.ensure_settings(cx);
    }

    fn remove_path(&mut self, key: &'static str, path: String, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let list: Vec<String> = settings
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .filter(|item| item != &path)
                    .collect()
            })
            .unwrap_or_default();
        self.apply_setting(key, json!(list), cx);
    }

    fn refresh_skill_count(&mut self, cx: &mut Context<Self>) {
        let cwd = self.chat.read(cx).active_cwd();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::list_skills(cwd).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(items) = result {
                    this.skill_count = Some(items.len());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── Extensions data ──

    /// The selected session's agent tools, with which ones are active.
    fn ensure_tools(&mut self, cx: &mut Context<Self>) {
        if self.tools_loaded {
            return;
        }
        self.tools_loaded = true;
        self.refresh_tools(cx);
    }

    fn refresh_tools(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::list_session_tools(&store).await })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(tools) => {
                    this.session_tools = tools;
                    cx.notify();
                }
                Err(error) => {
                    this.tools_loaded = false;
                    this.toast(
                        ToastVariant::Error,
                        t("settings.loadToolsFailed"),
                        Some(error.to_string()),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Switch one tool of the workspace: its sessions run with exactly the
    /// tools whose switches are on.
    fn toggle_tool(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let mut enabled_tools: Vec<String> = self
            .session_tools
            .iter()
            .filter(|tool| json_bool(tool, "active"))
            .map(|tool| json_str(tool, "name").to_string())
            .filter(|tool| *tool != name)
            .collect();
        if enabled {
            enabled_tools.push(name.clone());
        }
        self.session_tools = self
            .session_tools
            .iter()
            .map(|tool| {
                let mut tool = tool.clone();
                if json_str(&tool, "name") == name {
                    tool["active"] = json!(enabled);
                }
                tool
            })
            .collect();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::set_workspace_tools(&store, enabled_tools).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.refresh_tools(cx),
                    Err(error) => {
                        this.toast(
                            ToastVariant::Error,
                            t("settings.saveToolsFailed"),
                            Some(error.to_string()),
                            cx,
                        );
                        this.refresh_tools(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_extensions(&mut self, cx: &mut Context<Self>) {
        if self.extensions_loaded {
            return;
        }
        self.extensions_loaded = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let list = backend
                .run(async { service::list_extensions().await })
                .await;
            let settings = backend
                .run(async { service::get_extension_settings().await })
                .await;
            let dir = backend.run(async { service::get_agent_dir().await }).await;
            let _ = this.update(cx, |this, cx| {
                match list {
                    Ok(items) => this.extensions = items,
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("settings.loadExtensionsFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                if let Ok(settings) = settings {
                    this.apply_extension_settings(settings, cx);
                }
                if let Ok(dir) = dir {
                    this.agent_dir = dir;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_extension_settings(&mut self, settings: Value, cx: &mut Context<Self>) {
        self.extension_settings = settings.clone();
        let search = settings.get("webSearch").cloned().unwrap_or(Value::Null);
        let fetch = settings.get("webFetch").cloned().unwrap_or(Value::Null);
        self.web_search_provider = json_str(&search, "provider").to_string();
        if self.web_search_provider.is_empty() {
            self.web_search_provider = "auto".into();
        }
        self.web_fetch_provider = json_str(&fetch, "provider").to_string();
        if self.web_fetch_provider.is_empty() {
            self.web_fetch_provider = "auto".into();
        }
        self.crawl4ai_endpoint = json_str(&fetch, "crawl4aiEndpoint").to_string();
        self.crawl4ai_filter = json_str(&fetch, "crawl4aiFilter").to_string();
        self.safe_search = match search.get("searxngSafeSearch").and_then(Value::as_u64) {
            Some(0) => "0".into(),
            Some(1) => "1".into(),
            Some(2) => "2".into(),
            _ => "default".into(),
        };
        let pairs: Vec<(Entity<InputState>, String)> = vec![
            (
                self.deepseek_base_url.clone(),
                json_str(&search, "deepseekBaseUrl").to_string(),
            ),
            (
                self.searxng_base_url.clone(),
                json_str(&search, "searxngBaseUrl").to_string(),
            ),
            (
                self.searxng_language.clone(),
                json_str(&search, "searxngLanguage").to_string(),
            ),
            (
                self.searxng_categories.clone(),
                json_str(&search, "searxngCategories").to_string(),
            ),
            (
                self.ollama_host.clone(),
                json_str(&search, "ollamaHost").to_string(),
            ),
            (
                self.crawl4ai_base_url.clone(),
                json_str(&fetch, "crawl4aiBaseUrl").to_string(),
            ),
            (
                self.crawl4ai_query.clone(),
                json_str(&fetch, "crawl4aiQuery").to_string(),
            ),
        ];
        let _ = cx;
        let Some(handle) = cx_windows_first(cx) else {
            let _ = pairs;
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            for (input, value) in pairs {
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        });
    }

    fn toggle_extension(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::set_extension_enabled(&store, name, enabled).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        if json_bool(&value, "applied") {
                            this.toast(
                                ToastVariant::Success,
                                tf(
                                    "extensions.enabled",
                                    &[("name", String::new())],
                                ),
                                None,
                                cx,
                            );
                        } else if let Some(warning) =
                            value.get("warning").and_then(Value::as_str)
                        {
                            this.toast(
                                ToastVariant::Error,
                                t("extensions.updateFailed"),
                                Some(warning.to_string()),
                                cx,
                            );
                        }
                    }
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("extensions.updateFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                this.extensions_loaded = false;
                this.ensure_extensions(cx);
            });
        })
        .detach();
    }

    fn save_web_settings(&mut self, cx: &mut Context<Self>) {
        let read = |input: &Entity<InputState>, cx: &gpui::App| -> String {
            input.read(cx).value().trim().to_string()
        };
        let deepseek_key = read(&self.deepseek_key, cx);
        let searxng_key = read(&self.searxng_key, cx);
        let crawl4ai_key = read(&self.crawl4ai_key, cx);
        let safe_search = match self.safe_search.as_str() {
            "0" => Some(0u8),
            "1" => Some(1u8),
            "2" => Some(2u8),
            _ => None,
        };
        let optional = |value: String| if value.is_empty() { Value::Null } else { json!(value) };
        let search = json!({
            "provider": self.web_search_provider,
            "deepseekBaseUrl": optional(read(&self.deepseek_base_url, cx)),
            "deepseekApiKey": optional(deepseek_key),
            "clearDeepseekApiKey": false,
            "searxngBaseUrl": optional(read(&self.searxng_base_url, cx)),
            "searxngApiKey": optional(searxng_key),
            "clearSearxngApiKey": false,
            "searxngLanguage": optional(read(&self.searxng_language, cx)),
            "searxngCategories": optional(read(&self.searxng_categories, cx)),
            "searxngSafeSearch": match safe_search {
                Some(value) => json!(value),
                None => Value::Null,
            },
            "ollamaHost": optional(read(&self.ollama_host, cx)),
        });
        let fetch = json!({
            "provider": self.web_fetch_provider,
            "crawl4aiBaseUrl": optional(read(&self.crawl4ai_base_url, cx)),
            "crawl4aiApiKey": optional(crawl4ai_key),
            "clearCrawl4aiApiKey": false,
            "crawl4aiEndpoint": optional(self.crawl4ai_endpoint.clone()),
            "crawl4aiFilter": optional(self.crawl4ai_filter.clone()),
            "crawl4aiQuery": optional(read(&self.crawl4ai_query, cx)),
        });
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::set_web_extension_config_json(&store, search, fetch).await
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(value) => {
                    this.toast(ToastVariant::Success, t("extensions.saved"), None, cx);
                    this.extensions_loaded = false;
                    this.apply_extension_settings(value, cx);
                    cx.notify();
                }
                Err(error) => this.toast(
                    ToastVariant::Error,
                    t("extensions.saveFailed"),
                    Some(error.to_string()),
                    cx,
                ),
            });
        })
        .detach();
    }

    // ── Key recording ──

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(recording) = self.recording.clone() else {
            return;
        };
        cx.stop_propagation();
        let keystroke = &event.keystroke;
        if keystroke.key.eq_ignore_ascii_case("escape") {
            self.recording = None;
            self.conflict = None;
            cx.notify();
            return;
        }
        let Some(binding) = keybindings::binding_from_keystroke(keystroke, cx) else {
            self.conflict = Some(t("keybindings.holdMod"));
            cx.notify();
            return;
        };
        if let Some(other) = keybindings::conflict(&recording, &binding) {
            let name = keybindings::label(other);
            self.conflict = Some(tf("keybindings.conflict", &[("name", name)]));
            cx.notify();
            return;
        }
        keybindings::set_binding(&recording, &binding);
        self.recording = None;
        self.conflict = None;
        cx.notify();
    }
}

fn cx_windows_first(cx: &mut Context<SettingsView>) -> Option<gpui::AnyWindowHandle> {
    cx.windows().into_iter().next()
}

// ── Row helpers ──

fn row(
    label: String,
    hint: Option<String>,
    control: AnyElement,
    theme: &gpui_kit::component::theme::Theme,
) -> AnyElement {
    h_flex()
        .py_3()
        .gap_6()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label),
                )
                .when_some(hint, |el, hint| {
                    el.child(
                        div()
                            .max_w(px(440.))
                            .text_size(px(11.5))
                            .line_height(px(18.))
                            .text_color(theme.muted_foreground)
                            .child(hint),
                    )
                }),
        )
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

fn toggle_row(
    id: String,
    label: String,
    hint: Option<String>,
    checked: bool,
    on_toggle: impl Fn(&bool, &mut Window, &mut gpui::App) + 'static,
    theme: &gpui_kit::component::theme::Theme,
) -> AnyElement {
    row(
        label,
        hint,
        div()
            .child(Switch::new(SharedString::from(id)).checked(checked).on_click(on_toggle))
            .into_any_element(),
        theme,
    )
}

fn section(title: String, theme: &gpui_kit::component::theme::Theme) -> AnyElement {
    h_flex()
        .pt_2()
        .pb_1()
        .border_b_1()
        .border_color(theme.border)
        .child(section_title(title, theme))
        .into_any_element()
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();

        let mut tabs = v_flex()
            .w(px(208.))
            .h_full()
            .flex_shrink_0()
            .p_2()
            .gap_0p5();
        for tab in SettingsTab::ALL {
            let active = self.active_tab == tab;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("settings-tab-{}", tab.label_key())))
                    .h(px(32.))
                    .px_2()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_sm()
                    .when(active, |el| el.bg(theme.accent).text_color(theme.accent_foreground))
                    .when(!active, |el| {
                        el.text_color(theme.muted_foreground)
                            .hover(|style| style.bg(theme.muted).text_color(theme.foreground))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_tab(tab, cx);
                    }))
                    .child(Icon::new(tab.icon()).size(px(13.)))
                    .child(t(tab.label_key())),
            );
        }

        let content = match self.active_tab {
            SettingsTab::General => self.render_general(cx),
            SettingsTab::Models => self
                .models_view
                .clone()
                .into_any_element(),
            SettingsTab::Mcp => self.mcp_view.clone().into_any_element(),
            SettingsTab::Skills => self.render_skills_tab(cx),
            SettingsTab::Extensions => self.render_extensions_tab(cx),
            SettingsTab::Keybindings => self.render_keybindings_tab(cx),
            SettingsTab::About => self.render_about_tab(cx),
        };

        v_flex()
            .size_full()
            .bg(theme.background)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .h(px(48.))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("settings-sidebar-toggle")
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
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(t("settings.title")),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(tabs.border_r_1().border_color(theme.border))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "settings-content-{}",
                                self.active_tab.label_key()
                            )))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .max_w(px(760.))
                                    .px_8()
                                    .py_8()
                                    .child(content),
                            ),
                    ),
            )
    }
}

impl SettingsView {
    fn render_general(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(settings) = self.settings.clone() else {
            return div()
                .py_8()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(t("settings.loading"))
                .into_any_element();
        };

        let theme_pref = crate::prefs::theme_preference();
        let lang_pref = crate::prefs::language_preference().as_str().to_string();

        let mut root = v_flex().w_full().gap_6();

        // Appearance
        let theme_row = row(
            t("settings.appTheme"),
            Some(t("settings.appThemeHint")),
            segmented(
                "app-theme",
                &[
                    ("system", t("settings.system")),
                    ("light", t("settings.light")),
                    ("dark", t("settings.dark")),
                ],
                &theme_pref,
                &theme,
                cx.listener(|_this, value: &String, _, cx| {
                    crate::theme::set_preference(value, cx);
                }),
            )
            .into_any_element(),
            &theme,
        );
        let lang_row = row(
            t("settings.language"),
            Some(t("settings.languageHint")),
            segmented(
                "app-language",
                &[
                    ("system", t("settings.system")),
                    ("en", t("settings.english")),
                    ("zh", t("settings.chinese")),
                ],
                &lang_pref,
                &theme,
                cx.listener(|_this, value: &String, _, cx| {
                    let pref = match value.as_str() {
                        "en" => LanguagePreference::En,
                        "zh" => LanguagePreference::Zh,
                        _ => LanguagePreference::System,
                    };
                    crate::prefs::set_language_preference(pref);
                    crate::i18n::apply_component_locale(cx);
                    cx.refresh_windows();
                }),
            )
            .into_any_element(),
            &theme,
        );
        let detail_pref = crate::prefs::transcript_detail().to_string();
        let detail_row = row(
            t("settings.transcriptDetail"),
            Some(t("settings.transcriptDetailHint")),
            segmented(
                "transcript-detail",
                &[
                    ("1", t("detail.compact")),
                    ("2", t("detail.standard")),
                    ("3", t("detail.detailed")),
                    ("4", t("detail.full")),
                ],
                &detail_pref,
                &theme,
                cx.listener(|_this, value: &String, _, cx| {
                    let level = value.parse::<u8>().unwrap_or(2);
                    crate::prefs::set_transcript_detail(level);
                    cx.refresh_windows();
                }),
            )
            .into_any_element(),
            &theme,
        );
        let mut appearance = v_flex().child(section(t("settings.appearance"), &theme));
        appearance = appearance.child(theme_row).child(lang_row).child(detail_row);

        // Behavior
        let bool_setting = |key: &str| json_bool(&settings, key);
        let mut behavior = v_flex().child(section(t("settings.behavior"), &theme));
        behavior = behavior.child(toggle_row(
            "set-compaction-enabled".into(),
            t("settings.autoCompact"),
            Some(t("settings.autoCompactHint")),
            bool_setting("compactionEnabled"),
            cx.listener(|this, checked: &bool, _, cx| {
                this.apply_setting("compactionEnabled", json!(*checked), cx);
            }),
            &theme,
        ));
        behavior = behavior.child(row(
            t("settings.compactionReserve"),
            Some(t("settings.compactionReserveHint")),
            div()
                .w(px(112.))
                .child(Input::new(&self.reserve_input).small().h(px(32.)))
                .into_any_element(),
            &theme,
        ));
        behavior = behavior.child(row(
            t("settings.compactionKeep"),
            Some(t("settings.compactionKeepHint")),
            div()
                .w(px(112.))
                .child(Input::new(&self.keep_input).small().h(px(32.)))
                .into_any_element(),
            &theme,
        ));
        let steering = json_str(&settings, "steeringMode").to_string();
        behavior = behavior.child(row(
            t("settings.steeringMode"),
            Some(t("settings.steeringModeHint")),
            segmented(
                "steering-mode",
                &[
                    ("one-at-a-time", t("settings.oneAtATime")),
                    ("all", t("settings.allAtOnce")),
                ],
                &steering,
                &theme,
                cx.listener(|this, value: &String, _, cx| {
                    this.apply_setting("steeringMode", json!(value), cx);
                }),
            )
            .into_any_element(),
            &theme,
        ));
        let follow_up = json_str(&settings, "followUpMode").to_string();
        behavior = behavior.child(row(
            t("settings.followUpMode"),
            Some(t("settings.followUpModeHint")),
            segmented(
                "follow-up-mode",
                &[
                    ("one-at-a-time", t("settings.oneAtATime")),
                    ("all", t("settings.allAtOnce")),
                ],
                &follow_up,
                &theme,
                cx.listener(|this, value: &String, _, cx| {
                    this.apply_setting("followUpMode", json!(value), cx);
                }),
            )
            .into_any_element(),
            &theme,
        ));
        for (id, label_key, hint_key, setting_key) in [
            (
                "set-retry-enabled",
                "settings.autoRetry",
                "settings.autoRetryHint",
                "retryEnabled",
            ),
            (
                "set-cache-miss-notices",
                "settings.cacheMissNotices",
                "settings.cacheMissNoticesHint",
                "showCacheMissNotices",
            ),
            (
                "set-hide-thinking",
                "settings.hideThinking",
                "settings.hideThinkingHint",
                "hideThinkingBlock",
            ),
            (
                "set-quiet-startup",
                "settings.quietStartup",
                "settings.quietStartupHint",
                "quietStartup",
            ),
        ] {
            let checked = bool_setting(setting_key);
            let key_for_click: &'static str = setting_key;
            behavior = behavior.child(toggle_row(
                id.to_string(),
                t(label_key),
                Some(t(hint_key)),
                checked,
                {
                    let _ = setting_key;
                    cx.listener(move |this, checked: &bool, _, cx| {
                        this.apply_setting(key_for_click, json!(*checked), cx);
                    })
                },
                &theme,
            ));
        }

        // Model
        let mut model_section = v_flex().child(section(t("settings.model"), &theme));
        let default_thinking = canonical_thinking_level(Some(json_str(&settings, "defaultThinkingLevel")));
        model_section = model_section.child(row(
            t("settings.defaultThinking"),
            Some(t("settings.defaultThinkingHint")),
            segmented(
                "default-thinking-level",
                &THINKING_LEVELS
                    .iter()
                    .map(|level| (*level, t(&format!("thinkingLevel.{level}"))))
                    .collect::<Vec<_>>(),
                default_thinking,
                &theme,
                cx.listener(|this, value: &String, _, cx| {
                    this.apply_setting("defaultThinkingLevel", json!(value), cx);
                }),
            )
            .into_any_element(),
            &theme,
        ));
        model_section = model_section.child(row(
            t("settings.agentTheme"),
            Some(t("settings.agentThemeHint")),
            div()
                .w(px(180.))
                .child(Input::new(&self.agent_theme_input).small().h(px(32.)))
                .into_any_element(),
            &theme,
        ));

        // Shell
        let mut shell_section = v_flex().child(section(t("settings.shell"), &theme));
        shell_section = shell_section.child(row(
            t("settings.shellPath"),
            Some(t("settings.shellPathHint")),
            div()
                .w(px(240.))
                .child(Input::new(&self.shell_path_input).small().h(px(32.)))
                .into_any_element(),
            &theme,
        ));
        shell_section = shell_section.child(row(
            t("settings.shellPrefix"),
            Some(t("settings.shellPrefixHint")),
            div()
                .w(px(240.))
                .child(Input::new(&self.shell_prefix_input).small().h(px(32.)))
                .into_any_element(),
            &theme,
        ));

        // Advanced
        let transport = json_str(&settings, "transport").to_string();
        let cache_warming = json_str(&settings, "cacheWarming").to_string();
        let trust = json_str(&settings, "defaultProjectTrust").to_string();
        let mut advanced = v_flex().child(section(t("settings.advanced"), &theme));
        advanced = advanced.child(row(
            t("settings.transport"),
            Some(t("settings.transportHint")),
            segmented(
                "transport-mode",
                &[
                    ("auto", t("settings.auto")),
                    ("sse", "SSE".to_string()),
                    ("websocket", t("settings.websocket")),
                    ("websocket-cached", t("settings.websocketCached")),
                ],
                &transport,
                &theme,
                cx.listener(|this, value: &String, _, cx| {
                    this.apply_setting("transport", json!(value), cx);
                }),
            )
            .into_any_element(),
            &theme,
        ));
        advanced = advanced.child(row(
            t("settings.cacheWarming"),
            Some(t("settings.cacheWarmingHint")),
            segmented(
                "cache-warming",
                &[
                    ("off", t("settings.off")),
                    ("streaming", t("settings.whileStreaming")),
                    ("idle", t("settings.whileIdle")),
                ],
                &cache_warming,
                &theme,
                cx.listener(|this, value: &String, _, cx| {
                    this.apply_setting("cacheWarming", json!(value), cx);
                }),
            )
            .into_any_element(),
            &theme,
        ));
        advanced = advanced.child(row(
            t("settings.defaultTrust"),
            Some(t("settings.defaultTrustHint")),
            segmented(
                "default-trust",
                &[
                    ("ask", t("settings.ask")),
                    ("always", t("settings.alwaysTrust")),
                    ("never", t("settings.neverTrust")),
                ],
                &trust,
                &theme,
                cx.listener(|this, value: &String, _, cx| {
                    this.apply_setting("defaultProjectTrust", json!(value), cx);
                }),
            )
            .into_any_element(),
            &theme,
        ));
        advanced = advanced.child(row(
            t("settings.externalEditor"),
            Some(t("settings.externalEditorHint")),
            div()
                .w(px(180.))
                .child(Input::new(&self.external_editor_input).small().h(px(32.)))
                .into_any_element(),
            &theme,
        ));

        // Skills & Prompts
        let mut skills_section = v_flex().child(section(t("settings.skillsPrompts"), &theme));
        skills_section = skills_section.child(toggle_row(
            "set-enable-skill-commands".into(),
            t("settings.enableSkillCommands"),
            Some(t("settings.enableSkillCommandsHint")),
            bool_setting("enableSkillCommands"),
            cx.listener(|this, checked: &bool, _, cx| {
                this.apply_setting("enableSkillCommands", json!(*checked), cx);
            }),
            &theme,
        ));
        for (key, label_key, hint_key, placeholder) in [
            (
                "skillPaths",
                "settings.skillPaths",
                "settings.skillPathsHint",
                "/path/to/skills",
            ),
            (
                "promptPaths",
                "settings.promptPaths",
                "settings.promptPathsHint",
                "/path/to/prompts",
            ),
        ] {
            let paths: Vec<String> = settings
                .get(key)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let key_static: &'static str = if key == "skillPaths" {
                "skillPaths"
            } else {
                "promptPaths"
            };
            let mut list = v_flex().w_full().py_2().gap_1();
            for path in paths.clone() {
                let key_for_remove = key_static;
                let path_for_remove = path.clone();
                list = list.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.5))
                                .text_color(theme.muted_foreground)
                                .child(path.clone()),
                        )
                        .child(
                            Button::new(SharedString::from(format!("remove-{key}-{path}")))
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::X).size(px(12.)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.remove_path(
                                        key_for_remove,
                                        path_for_remove.clone(),
                                        cx,
                                    );
                                })),
                        ),
                );
            }
            list = list.child(
                Button::new(SharedString::from(format!("add-{key}")))
                    .outline()
                    .xsmall()
                    .icon(Icon::new(IconName::FolderPlus).size(px(12.)))
                    .label(t("settings.addPath"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.add_path(key_static, cx);
                    })),
            );
            skills_section = skills_section
                .child(row(
                    t(label_key),
                    Some(t(hint_key)),
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} {placeholder}", paths.len()))
                        .into_any_element(),
                    &theme,
                ))
                .child(list);
        }

        // Storage
        let cache = self.image_cache.clone();
        let cache_label = match cache.as_ref() {
            Some(value) => format!(
                "{} · {}",
                format_size(json_u64(value, "bytes")),
                tf(
                    "settings.imageCacheFiles",
                    &[("count", json_u64(value, "files").to_string())]
                )
            ),
            None => "—".to_string(),
        };
        let clearing = self.clearing_cache;
        let storage = v_flex().child(section(t("settings.storage"), &theme)).child(row(
            t("settings.imageCache"),
            Some(t("settings.imageCacheHint")),
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.5))
                        .text_color(theme.muted_foreground)
                        .child(cache_label),
                )
                .child(
                    Button::new("clear-image-cache")
                        .outline()
                        .small()
                        .icon(Icon::new(IconName::Trash).size(px(13.)))
                        .label(t("settings.clearCache"))
                        .disabled(clearing || self.image_cache.is_none())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.clear_image_cache(cx);
                        })),
                )
                .into_any_element(),
            &theme,
        ));

        root = root
            .child(appearance)
            .child(behavior)
            .child(model_section)
            .child(shell_section)
            .child(advanced)
            .child(skills_section)
            .child(storage);
        root.into_any_element()
    }

    fn render_skills_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(settings) = self.settings.clone() else {
            return div()
                .py_8()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(t("settings.loading"))
                .into_any_element();
        };
        let count_label = match self.skill_count {
            Some(count) => format!("{count}"),
            None => "—".to_string(),
        };
        let mut root = v_flex().w_full().gap_6();
        let discovery = v_flex()
            .child(section(t("settings.discovery"), &theme))
            .child(toggle_row(
                "skills-enabled-commands".into(),
                t("settings.skillSlashCommands"),
                Some(t("settings.skillSlashCommandsHint")),
                json_bool(&settings, "enableSkillCommands"),
                cx.listener(|this, checked: &bool, _, cx| {
                    this.apply_setting("enableSkillCommands", json!(*checked), cx);
                }),
                &theme,
            ))
            .child(row(
                t("settings.discoveredSkills"),
                Some(t("settings.discoveredSkillsHint")),
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(count_label)
                    .into_any_element(),
                &theme,
            ));
        root = root.child(discovery).child(
            v_flex()
                .child(section(t("settings.customSkillPaths"), &theme))
                .child(
                    div()
                        .py_2()
                        .text_size(px(11.5))
                        .text_color(theme.muted_foreground)
                        .child(t("settings.customSkillPathsHint")),
                )
                .child(
                    Button::new("skills-tab-add-path")
                        .outline()
                        .small()
                        .icon(Icon::new(IconName::FolderPlus).size(px(13.)))
                        .label(t("settings.addPath"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.add_path("skillPaths", cx);
                        })),
                ),
        );
        root.into_any_element()
    }

    fn render_extensions_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut root = v_flex().w_full().gap_4();

        root = root.child(
            div()
                .text_size(px(11.5))
                .line_height(px(18.))
                .text_color(theme.muted_foreground)
                .child(t("settings.extensionsHint")),
        );

        if self.extensions.is_empty() {
            root = root.child(
                div()
                    .py_6()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("settings.noExtensions")),
            );
        }

        for extension in self.extensions.clone() {
            let name = json_str(&extension, "name").to_string();
            let enabled = json_bool(&extension, "enabled");
            let is_web_search = name == "web_search";
            let (title, description) = match name.as_str() {
                "subagent" => (
                    t("extensions.subagentTitle"),
                    Some(t("extensions.subagentDescription")),
                ),
                "web_search" => (
                    t("extensions.webSearchTitle"),
                    Some(t("extensions.webSearchDescription")),
                ),
                other => (other.to_string(), None),
            };
            let tools: Vec<String> = extension
                .get("tools")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();

            let mut card = v_flex()
                .w_full()
                .p_4()
                .gap_2()
                .rounded_xl()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .when(!enabled, |el| el.opacity(0.72));
            card = card.child(
                h_flex().gap_3().items_start()
                    .child(
                        div()
                            .size(px(28.))
                            .rounded_lg()
                            .bg(theme.muted)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(match name.as_str() {
                                    "subagent" => IconName::Bot,
                                    "web_search" => IconName::Globe,
                                    _ => IconName::Puzzle,
                                })
                                .size(px(14.))
                                .text_color(theme.muted_foreground),
                            ),
                    )
                    .child(
                        v_flex().flex_1().gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .when_some(description, |el, description| {
                                el.child(
                                    div()
                                        .text_size(px(11.5))
                                        .line_height(px(18.))
                                        .text_color(theme.muted_foreground)
                                        .child(description),
                                )
                            }),
                    )
                    .child(
                        Switch::new(SharedString::from(format!("extension-toggle-{name}")))
                            .checked(enabled)
                            .on_click(cx.listener({
                                let name = name.clone();
                                move |this, checked: &bool, _, cx| {
                                    this.toggle_extension(name.clone(), *checked, cx);
                                }
                            })),
                    ),
            );
            if !tools.is_empty() {
                card = card.child(
                    h_flex().flex_wrap().gap_1().pl(px(40.)).children(tools.iter().map(|tool| {
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_md()
                            .bg(theme.muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(tool.clone())
                    })),
                );
            }
            if name == "subagent" {
                let agent_dir = self.agent_dir.clone();
                card = card.child(
                    h_flex().gap_2().pl(px(40.)).items_center()
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(if agent_dir.is_empty() {
                                    "—".to_string()
                                } else {
                                    format!("{agent_dir}/agents")
                                }),
                        )
                        .child(
                            Button::new("open-agents-folder")
                                .ghost()
                                .xsmall()
                                .link()
                                .label(t("extensions.openAgentsFolder"))
                                .disabled(agent_dir.is_empty())
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let dir = this.agent_dir.clone();
                                    if !dir.is_empty() {
                                        let path = std::path::Path::new(&dir).join("agents");
                                        if path.exists() {
                                            cx.open_with_system(&path);
                                        } else {
                                            cx.open_with_system(std::path::Path::new(&dir));
                                        }
                                    }
                                })),
                        ),
                );
            }
            if is_web_search {
                card = card.child(self.render_web_settings(cx));
            }
            root = root.child(card);
        }
        root = root.child(self.render_approval_settings(&theme, cx));
        root = root.child(self.render_workspace_tools(&theme, cx));
        root.into_any_element()
    }

    /// Ask before a gated tool runs: the switch and the answers remembered by
    /// "always allow".
    fn render_approval_settings(
        &mut self,
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let policy = crate::state::tool_policy::policy();
        let mut section_col = v_flex().w_full().gap_1();
        section_col = section_col.child(section(t("settings.toolApproval"), theme));
        section_col = section_col.child(toggle_row(
            "tool-approval-ask".into(),
            t("settings.toolApprovalAsk"),
            Some(tf(
                "settings.toolApprovalHint",
                &[("tools", policy.gated.join(" / "))],
            )),
            policy.ask,
            cx.listener(|_this, checked: &bool, _, cx| {
                crate::state::tool_policy::set_ask(*checked);
                cx.notify();
            }),
            theme,
        ));
        if policy.allowed.is_empty() {
            section_col = section_col.child(
                div()
                    .py_2()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(t("settings.toolAllowedEmpty")),
            );
        } else {
            section_col = section_col.child(
                div()
                    .pt_1()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(t("settings.toolAllowed")),
            );
            for entry in policy.allowed.clone() {
                let forget_id = entry.clone();
                section_col = section_col.child(
                    h_flex()
                        .w_full()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.5))
                                .child(entry.clone()),
                        )
                        .child(
                            Button::new(SharedString::from(format!("tool-allowed-forget-{entry}")))
                                .ghost()
                                .xsmall()
                                .label(t("settings.toolForget"))
                                .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
                                    crate::state::tool_policy::forget_allowed(&forget_id);
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        section_col.into_any_element()
    }

    /// Tools the workspace's sessions run with: a switch per tool, remembered
    /// for the folder the selected session works in.
    fn render_workspace_tools(
        &mut self,
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut section_col = v_flex().w_full().gap_1();
        section_col = section_col
            .child(section(t("settings.workspaceTools"), theme))
            .child(
                div()
                    .pt_1()
                    .text_size(px(11.5))
                    .line_height(px(18.))
                    .text_color(theme.muted_foreground)
                    .child(t("settings.workspaceToolsHint")),
            );
        if self.session_tools.is_empty() {
            section_col = section_col.child(
                div()
                    .py_4()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("settings.noTools")),
            );
        }
        for tool in self.session_tools.clone() {
            let name = json_str(&tool, "name").to_string();
            let active = json_bool(&tool, "active");
            let description = json_str(&tool, "description").to_string();
            let hint = if description.is_empty() {
                None
            } else {
                Some(crate::ui::ellipsize(description.lines().next().unwrap_or_default(), 110))
            };
            section_col = section_col.child(toggle_row(
                format!("tool-toggle-{name}"),
                name.clone(),
                hint,
                active,
                cx.listener(move |this, checked: &bool, _, cx| {
                    this.toggle_tool(name.clone(), *checked, cx);
                }),
                theme,
            ));
        }
        section_col.into_any_element()
    }

    fn render_web_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let search = self
            .extension_settings
            .get("webSearch")
            .cloned()
            .unwrap_or(Value::Null);
        let fetch = self
            .extension_settings
            .get("webFetch")
            .cloned()
            .unwrap_or(Value::Null);
        let has_deepseek_key = json_bool(&search, "hasDeepSeekKey");
        let has_searxng_key = json_bool(&search, "hasSearxngKey");
        let has_crawl4ai_key = json_bool(&fetch, "hasCrawl4aiKey");
        let search_label = match self.web_search_provider.as_str() {
            "searxng" => "SearXNG",
            "deepseek" => "DeepSeek",
            "ollama" => "Ollama",
            _ => "Auto",
        };
        let fetch_label = match self.web_fetch_provider.as_str() {
            "crawl4ai" => "Crawl4AI",
            "deepseek" => "DeepSeek",
            "ollama" => "Ollama",
            _ => "Auto",
        };
        let mut warnings: Vec<String> = vec![];
        if self.web_search_provider == "searxng" && json_str(&search, "searxngBaseUrl").is_empty() {
            warnings.push(t("extensions.missingSearxngUrl"));
        }
        if self.web_search_provider == "deepseek" && !has_deepseek_key {
            warnings.push(t("extensions.missingKey"));
        }
        if self.web_fetch_provider == "crawl4ai" && json_str(&fetch, "crawl4aiBaseUrl").is_empty() {
            warnings.push(t("extensions.missingCrawl4aiUrl"));
        }
        let mut body = v_flex().w_full().pl(px(40.)).gap_2();
        body = body.child(
            h_flex().gap_2().items_center()
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .child(tf(
                            "extensions.backends",
                            &[("search", search_label.to_string()), ("fetch", fetch_label.to_string())],
                        )),
                )
                .child(
                    Button::new("web-backend-toggle")
                        .ghost()
                        .xsmall()
                        .label(if self.show_web_settings {
                            t("common.collapse")
                        } else {
                            t("extensions.configure")
                        })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.show_web_settings = !this.show_web_settings;
                            cx.notify();
                        })),
                ),
        );
        for warning in warnings {
            body = body.child(div().text_size(px(11.)).text_color(theme.warning).child(warning));
        }
        if !self.show_web_settings {
            return body.into_any_element();
        }

        let field = |label: String, input: &Entity<InputState>, width: f32| {
            v_flex().gap_1().child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child(label),
            ).child(Input::new(input).small().w(px(width)).h(px(30.)))
        };

        body = body
            .child(
                v_flex().gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("extensions.searchProvider")),
                    )
                    .child(segmented(
                        "web-search-provider",
                        &[
                            ("auto", t("extensions.providerAuto")),
                            ("searxng", "SearXNG".to_string()),
                            ("deepseek", "DeepSeek".to_string()),
                            ("ollama", "Ollama".to_string()),
                        ],
                        &self.web_search_provider,
                        &theme,
                        cx.listener(|this, value: &String, _, cx| {
                            this.web_search_provider = value.clone();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                h_flex().gap_3().items_start().flex_wrap()
                    .child(field(t("extensions.deepseekBaseUrl"), &self.deepseek_base_url, 200.))
                    .child(field(
                        if has_deepseek_key {
                            t("extensions.deepseekKeyHint")
                        } else {
                            t("extensions.deepseekApiKey")
                        },
                        &self.deepseek_key,
                        200.,
                    ))
                    .child(field(t("extensions.ollamaHost"), &self.ollama_host, 200.)),
            )
            .child(
                h_flex().gap_3().items_start().flex_wrap()
                    .child(field(t("extensions.searxngBaseUrl"), &self.searxng_base_url, 200.))
                    .child(field(
                        if has_searxng_key {
                            t("extensions.keySet")
                        } else {
                            t("extensions.searxngApiKey")
                        },
                        &self.searxng_key,
                        200.,
                    ))
                    .child(field(t("extensions.searxngLanguage"), &self.searxng_language, 120.))
                    .child(field(t("extensions.searxngCategories"), &self.searxng_categories, 160.)),
            )
            .child(
                v_flex().gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("extensions.safeSearch")),
                    )
                    .child(segmented(
                        "web-safe-search",
                        &[
                            ("default", t("extensions.safeSearchDefault")),
                            ("0", t("extensions.safeSearchOff")),
                            ("1", t("extensions.safeSearchModerate")),
                            ("2", t("extensions.safeSearchStrict")),
                        ],
                        &self.safe_search,
                        &theme,
                        cx.listener(|this, value: &String, _, cx| {
                            this.safe_search = value.clone();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                v_flex().gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("extensions.fetchProvider")),
                    )
                    .child(segmented(
                        "web-fetch-provider",
                        &[
                            ("auto", t("extensions.providerAuto")),
                            ("crawl4ai", "Crawl4AI".to_string()),
                            ("deepseek", "DeepSeek".to_string()),
                            ("ollama", "Ollama".to_string()),
                        ],
                        &self.web_fetch_provider,
                        &theme,
                        cx.listener(|this, value: &String, _, cx| {
                            this.web_fetch_provider = value.clone();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                h_flex().gap_3().items_start().flex_wrap()
                    .child(field(t("extensions.crawl4aiBaseUrl"), &self.crawl4ai_base_url, 200.))
                    .child(field(
                        if has_crawl4ai_key {
                            t("extensions.keySet")
                        } else {
                            t("extensions.crawl4aiApiKey")
                        },
                        &self.crawl4ai_key,
                        200.,
                    ))
                    .child(field(t("extensions.crawl4aiQuery"), &self.crawl4ai_query, 160.)),
            )
            .child(
                v_flex().gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("extensions.crawl4aiEndpoint")),
                    )
                    .child(segmented(
                        "crawl4ai-endpoint",
                        &[
                            ("md", t("extensions.crawl4aiEndpointMd")),
                            ("crawl", t("extensions.crawl4aiEndpointCrawl")),
                        ],
                        &self.crawl4ai_endpoint,
                        &theme,
                        cx.listener(|this, value: &String, _, cx| {
                            this.crawl4ai_endpoint = value.clone();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                v_flex().gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("extensions.crawl4aiFilter")),
                    )
                    .child(segmented(
                        "crawl4ai-filter",
                        &[
                            ("fit", "fit".to_string()),
                            ("raw", "raw".to_string()),
                            ("bm25", "bm25".to_string()),
                            ("llm", "llm".to_string()),
                        ],
                        &self.crawl4ai_filter,
                        &theme,
                        cx.listener(|this, value: &String, _, cx| {
                            this.crawl4ai_filter = value.clone();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                h_flex().gap_2().justify_end().child(
                    Button::new("save-web-settings")
                        .primary()
                        .small()
                        .label(t("extensions.saveSettings"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.save_web_settings(cx);
                        })),
                ),
            );
        body.into_any_element()
    }

    fn render_keybindings_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut root = v_flex().w_full().gap_4();
        root = root.child(
            h_flex().gap_4().items_start()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .line_height(px(19.))
                        .text_color(theme.muted_foreground)
                        .child(t("keybindings.hint")),
                )
                .child(
                    Button::new("keybindings-reset")
                        .outline()
                        .small()
                        .label(t("keybindings.resetAll"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.recording = None;
                            this.conflict = None;
                            keybindings::reset_all();
                            cx.refresh_windows();
                        })),
                ),
        );
        if let Some(conflict) = self.conflict.clone() {
            root = root.child(div().text_xs().text_color(theme.danger).child(conflict));
        }
        let mut list = v_flex().w_full();
        for definition in keybindings::definitions() {
            let binding = keybindings::binding(definition.id);
            let keys = keybindings::format_binding(&binding);
            let recording = self.recording.as_deref() == Some(definition.id);
            let id = definition.id.to_string();
            list = list.child(
                h_flex()
                    .py_2p5()
                    .gap_4()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .child(keybindings::label(definition)),
                    )
                    .child(
                        h_flex().gap_1().items_center().children(keys.iter().map(|key| {
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.accent)
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(key.clone())
                        }))
                        .child(
                            Button::new(SharedString::from(format!("keybinding-change-{id}")))
                                .outline()
                                .xsmall()
                                .label(if recording {
                                    t("keybindings.pressKeys")
                                } else {
                                    t("keybindings.change")
                                })
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.conflict = None;
                                        this.recording = Some(id.clone());
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    }
                                })),
                        ),
                    ),
            );
        }
        root = root.child(list);

        let fixed = [
            (vec!["Enter"], "keybindings.fixedSend"),
            (vec!["Alt+Enter"], "keybindings.fixedQueue"),
            (vec!["Shift+Enter"], "keybindings.fixedNewline"),
            (vec!["/"], "keybindings.fixedSlash"),
            (vec!["@"], "keybindings.fixedFiles"),
            (vec!["Esc"], "keybindings.fixedEsc"),
        ];
        let mut fixed_list = v_flex().w_full();
        for (keys, label_key) in fixed {
            fixed_list = fixed_list.child(
                h_flex()
                    .py_2p5()
                    .gap_4()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().flex_1().text_sm().child(t(label_key)))
                    .child(
                        h_flex().gap_1().children(keys.iter().map(|key| {
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.accent)
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(key.to_string())
                        })),
                    ),
            );
        }
        root = root
            .child(section(t("keybindings.fixed"), &theme))
            .child(fixed_list);
        root.into_any_element()
    }

    fn render_about_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(settings) = self.settings.clone() else {
            return div()
                .py_8()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(t("settings.loading"))
                .into_any_element();
        };
        let version = json_str(&settings, "version").to_string();
        let paths = settings.get("paths").cloned().unwrap_or(Value::Null);
        let mut root = v_flex().w_full().gap_6();

        root = root.child(
            v_flex()
                .child(section("pi-gui-rs".to_string(), &theme))
                .child(row(
                    t("settings.appVersion"),
                    Some(t("settings.appVersionHint")),
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(version.clone())
                        .into_any_element(),
                    &theme,
                ))
                .child(row(
                    t("settings.agentRuntime"),
                    Some(t("settings.agentRuntimeHint")),
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("pi-coding-agent / pi-agent-core / pi-ai")
                        .into_any_element(),
                    &theme,
                )),
        );

        let mut updates = v_flex()
            .child(section(t("updates.title"), &theme))
            .child(row(
                t("updates.currentVersion"),
                Some("pi-rs-gui".to_string()),
                div()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .child(version)
                    .into_any_element(),
                &theme,
            ))
            .child(
                h_flex()
                    .py_2()
                    .gap_3()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("check-updates")
                            .outline()
                            .small()
                            .icon(Icon::new(IconName::RefreshCw).size(px(13.)))
                            .loading(self.update_checking)
                            .disabled(self.update_checking || self.update_installing)
                            .label(if self.update_checking {
                                t("updates.checking")
                            } else {
                                t("updates.check")
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.check_updates(cx);
                            })),
                    )
                    .when(
                        self.update_checked
                            && !self.update_checking
                            && !self.update_installing
                            && self.update_info.is_none()
                            && self.update_error.is_none(),
                        |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(t("updates.upToDate")),
                            )
                        },
                    ),
            );
        if let Some(error) = self.update_error.clone() {
            updates = updates.child(
                div()
                    .pb_2()
                    .text_xs()
                    .whitespace_normal()
                    .text_color(theme.danger)
                    .child(format!("{}: {}", t("updates.failed"), error)),
            );
        }
        if let Some(info) = self.update_info.clone() {
            let mut card = v_flex()
                .w_full()
                .max_w(px(620.))
                .mb_2()
                .p_4()
                .gap_2()
                .rounded_xl()
                .border_1()
                .border_color(theme.border);
            card = card.child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(tf(
                        "updates.available",
                        &[("version", info.version.clone())],
                    )),
            );
            if !info.date.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .child(info.date.clone()),
                );
            }
            if !info.notes.is_empty() {
                card = card.child(
                    v_flex().gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(t("updates.releaseNotes")),
                        )
                        .child(
                            div()
                                .id("update-notes")
                                .max_h(px(140.))
                                .overflow_y_scroll()
                                .text_size(px(11.5))
                                .line_height(px(18.))
                                .whitespace_normal()
                                .text_color(theme.muted_foreground)
                                .child(info.notes.clone()),
                        ),
                );
            }
            let mut actions = h_flex().gap_3().items_center().flex_wrap().child(
                Button::new("install-update")
                    .primary()
                    .small()
                    .icon(Icon::new(IconName::Download).size(px(13.)))
                    .loading(self.update_installing)
                    .disabled(self.update_installing)
                    .label(if self.update_installing {
                        t("updates.installing")
                    } else {
                        t("updates.install")
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.install_update(cx);
                    })),
            );
            if self.update_installing {
                let percent = self
                    .update_progress
                    .and_then(|(downloaded, total)| {
                        total.filter(|total| *total > 0).map(|total| {
                            ((downloaded as f64 / total as f64) * 100.0).min(100.0) as f32
                        })
                    });
                let progress = Progress::new("update-progress").small().w(px(180.));
                let progress = if let Some(percent) = percent {
                    progress.value(percent)
                } else {
                    progress.loading(true)
                };
                actions = actions.child(progress);
                if let Some(percent) = percent {
                    actions = actions.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(tf(
                                "updates.progress",
                                &[("percent", format!("{percent:.0}"))],
                            )),
                    );
                }
            }
            card = card.child(actions);
            updates = updates.child(card);
        }
        root = root.child(updates);

        let mut paths_section = v_flex().child(section(t("settings.paths"), &theme));
        for (label_key, key) in [
            ("settings.agentDir", "agentDir"),
            ("settings.settingsFile", "settingsPath"),
            ("settings.sessionsDir", "sessionsDir"),
        ] {
            let value = json_str(&paths, key).to_string();
            let value_for_click = value.clone();
            paths_section = paths_section.child(row(
                t(label_key),
                None,
                div()
                    .child(
                        div()
                            .id(SharedString::from(format!("path-{key}")))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .hover(|style| style.bg(theme.muted))
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(11.5))
                            .text_color(theme.muted_foreground)
                            .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
                                if !value_for_click.is_empty() {
                                    cx.open_with_system(std::path::Path::new(&value_for_click));
                                }
                            }))
                            .child(
                                Icon::new(IconName::FolderOpen)
                                    .size(px(13.))
                                    .text_color(theme.muted_foreground),
                            )
                            .child(div().max_w(px(360.)).truncate().child(value.clone())),
                    )
                    .into_any_element(),
                &theme,
            ));
        }
        root = root.child(paths_section);
        let _ = (json_f64, self.adding_path.clone());
        root.into_any_element()
    }
}

//! MCP settings tab: server list with live status, add/edit form, tool and
//! resource browsing, logs, reconnect and OAuth sign-in.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
};
use serde_json::{json, Value};

use crate::backend::Backend;
use crate::chat_store::{ChatStore, ToastVariant};
use crate::i18n::{t, tf};
use crate::service;
use crate::ui::mcp_resources::McpResourcesView;
use crate::ui::models::section_title;
use crate::ui::root::AppRoot;
use crate::ui::{json_bool, json_str};

#[derive(Clone, Default)]
pub struct McpServer {
    pub name: String,
    pub scope: String,
    pub enabled: bool,
    pub exposure: String,
    pub transport: String,
    pub description: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub timeout: Option<u64>,
    pub config: Value,
    pub status: String,
    pub error: Option<String>,
    pub tools: Vec<String>,
    pub has_resources: bool,
    pub instructions: Option<String>,
}

impl McpServer {
    fn from_json(value: &Value) -> Self {
        let str_opt = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        Self {
            name: json_str(value, "name").to_string(),
            scope: json_str(value, "scope").to_string(),
            enabled: json_bool(value, "enabled"),
            exposure: json_str(value, "exposure").to_string(),
            transport: json_str(value, "transport").to_string(),
            description: str_opt("description"),
            command: str_opt("command"),
            args: value
                .get("args")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            url: str_opt("url"),
            timeout: value.get("timeout").and_then(Value::as_u64),
            config: value.get("config").cloned().unwrap_or(Value::Null),
            status: json_str(value, "status").to_string(),
            error: str_opt("error"),
            tools: value
                .get("tools")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("name").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            has_resources: json_bool(value, "hasResources"),
            instructions: str_opt("instructions"),
        }
    }
}

pub struct McpSettings {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    shell: gpui::WeakEntity<AppRoot>,
    servers: Vec<McpServer>,
    errors: Vec<String>,
    global_path: String,
    project_path: String,
    cwd: String,
    loading: bool,
    loaded: bool,
    // Inline add/edit form
    form_open: bool,
    editing: Option<String>,
    form_scope: String,
    form_transport: String,
    form_exposure: String,
    form_enabled: bool,
    name_input: Entity<InputState>,
    command_input: Entity<InputState>,
    args_input: Entity<InputState>,
    env_input: Entity<InputState>,
    url_input: Entity<InputState>,
    headers_input: Entity<InputState>,
    timeout_input: Entity<InputState>,
    description_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl McpSettings {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat: Entity<ChatStore>,
        shell: gpui::WeakEntity<AppRoot>,
    ) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx));
        let command_input = cx.new(|cx| InputState::new(window, cx));
        let args_input = cx.new(|cx| InputState::new(window, cx));
        let env_input = cx.new(|cx| InputState::new(window, cx));
        let url_input = cx.new(|cx| InputState::new(window, cx));
        let headers_input = cx.new(|cx| InputState::new(window, cx));
        let timeout_input = cx.new(|cx| InputState::new(window, cx));
        let description_input = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe(&name_input, |_, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&url_input, |_, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            backend,
            chat,
            shell,
            servers: vec![],
            errors: vec![],
            global_path: String::new(),
            project_path: String::new(),
            cwd: String::new(),
            loading: false,
            loaded: false,
            form_open: false,
            editing: None,
            form_scope: "global".into(),
            form_transport: "stdio".into(),
            form_exposure: "codemode".into(),
            form_enabled: true,
            name_input,
            command_input,
            args_input,
            env_input,
            url_input,
            headers_input,
            timeout_input,
            description_input,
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
        let cwd = self.chat.read(cx).active_cwd();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::list_mcp_servers(&store, cwd).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(value) => {
                        this.servers = value
                            .get("servers")
                            .and_then(Value::as_array)
                            .map(|items| items.iter().map(McpServer::from_json).collect())
                            .unwrap_or_default();
                        this.errors = value
                            .get("errors")
                            .and_then(Value::as_array)
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(|item| item.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        this.global_path = json_str(&value, "globalConfigPath").to_string();
                        this.project_path = json_str(&value, "projectConfigPath").to_string();
                        this.cwd = json_str(&value, "cwd").to_string();
                        if json_bool(&value, "applied") == false {
                            if let Some(warning) = value.get("warning").and_then(Value::as_str) {
                                let shell = this.shell.clone();
                                let _ = shell.update(cx, |root, cx| {
                                    root.toast(
                                        ToastVariant::Error,
                                        t("mcp.updateFailed"),
                                        Some(warning.to_string()),
                                        cx,
                                    );
                                });
                            }
                        }
                    }
                    Err(error) => {
                        this.errors = vec![error.to_string()];
                    }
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

    fn cwd(&self) -> Option<String> {
        if self.cwd.is_empty() {
            None
        } else {
            Some(self.cwd.clone())
        }
    }

    fn apply_result(&mut self, result: Result<Value, crate::state::error::AppError>, cx: &mut Context<Self>) {
        match result {
            Ok(value) => {
                self.servers = value
                    .get("servers")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().map(McpServer::from_json).collect())
                    .unwrap_or_default();
                self.errors = value
                    .get("errors")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if json_bool(&value, "applied") == false {
                    if let Some(warning) = value.get("warning").and_then(Value::as_str) {
                        self.toast(
                            ToastVariant::Error,
                            t("mcp.updateFailed"),
                            Some(warning.to_string()),
                            cx,
                        );
                    }
                }
            }
            Err(error) => {
                self.toast(
                    ToastVariant::Error,
                    t("mcp.updateFailed"),
                    Some(error.to_string()),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn set_enabled(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let cwd = self.cwd();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::update_mcp_server(&store, name.clone(), Some(enabled), None, cwd)
                        .await
                })
                .await;
            let _ = this.update(cx, |this, cx| this.apply_result(result, cx));
        })
        .detach();
    }

    fn set_exposure(&mut self, name: String, exposure: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let cwd = self.cwd();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::update_mcp_server(&store, name.clone(), None, Some(exposure), cwd)
                        .await
                })
                .await;
            let _ = this.update(cx, |this, cx| this.apply_result(result, cx));
        })
        .detach();
    }

    fn reconnect(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let name_for_future = name.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::reconnect_mcp_server(&store, name_for_future).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.toast(
                        ToastVariant::Success,
                        tf("mcp.reconnected", &[("name", name.clone())]),
                        None,
                        cx,
                    ),
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("mcp.reconnectFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn sign_in(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let cwd = self.cwd();
        let name_for_future = name.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::sign_in_mcp_server(&store, name_for_future, cwd).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.toast(
                        ToastVariant::Success,
                        tf("mcp.signedIn", &[("name", name.clone())]),
                        None,
                        cx,
                    ),
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("mcp.signInFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn delete(&mut self, name: String, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let Some(handle) = cx.windows().into_iter().next() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            window.open_dialog(cx, move |dialog, _window, cx| {
                let theme = cx.theme().clone();
                let view = view.clone();
                let display = name.clone();
                dialog
                    .w(px(400.))
                    .title(SharedString::from(t("mcp.delete")))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(tf("mcp.confirmDelete", &[("name", display.clone())])),
                    )
                    .footer(
                        h_flex().w_full().justify_end().gap_2().child(
                            Button::new("mcp-delete-confirm")
                                .danger()
                                .small()
                                .label(t("mcp.delete"))
                                .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                                    window.close_dialog(cx);
                                    let name = display.clone();
                                    let _ = view.update(cx, |mcp, cx| mcp.delete_confirmed(name, cx));
                                }),
                        ),
                    )
            });
        });
    }

    fn delete_confirmed(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let cwd = self.cwd();
        let name_for_future = name.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::delete_mcp_server(&store, name_for_future, cwd).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => this.toast(
                        ToastVariant::Success,
                        tf("mcp.deleted", &[("name", name.clone())]),
                        None,
                        cx,
                    ),
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("mcp.deleteFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn view_log(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let name_for_future = name.clone();
        cx.spawn(async move |_this, cx| {
            let result = backend
                .run(async move { service::get_mcp_log(name_for_future, Some(200)).await })
                .await;
            let content = match result {
                Ok(text) if !text.trim().is_empty() => text,
                Ok(_) => t("mcp.noLog"),
                Err(error) => error.to_string(),
            };
            let _ = cx.update(|cx| {
                let Some(handle) = cx.windows().into_iter().next() else {
                    return;
                };
                let title = format!("{} — {}", t("mcp.viewLog"), name);
                let _ = handle.update(cx, |_, window, cx| {
                    window.open_dialog(cx, move |dialog, _window, cx| {
                        let theme = cx.theme().clone();
                        dialog
                            .w(px(640.))
                            .title(SharedString::from(title.clone()))
                            .child(
                                div()
                                    .id("mcp-log")
                                    .max_h(px(420.))
                                    .overflow_y_scroll()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_size(px(11.5))
                                    .line_height(px(18.))
                                    .text_color(theme.foreground)
                                    .child(content.clone()),
                            )
                    });
                });
            });
        })
        .detach();
    }

    fn view_resources(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let name_for_future = name.clone();
        cx.spawn(async move |_this, cx| {
            let result = backend
                .run(async move { service::get_mcp_resources(&store, name_for_future).await })
                .await;
            let _ = cx.update(|cx| {
                let Some(handle) = cx.windows().into_iter().next() else {
                    return;
                };
                let title = format!("{} — {}", name, t("mcp.resourcesTitle"));
                let view_name = name.clone();
                let view_backend = backend.clone();
                let view = cx.new(|_cx| {
                    McpResourcesView::new(view_backend, view_name, result)
                });
                let _ = handle.update(cx, |_, window, cx| {
                    window.open_dialog(cx, move |dialog, _window, _cx| {
                        dialog
                            .w(px(640.))
                            .title(SharedString::from(title.clone()))
                            .child(view.clone().into_any_element())
                    });
                });
            });
        })
        .detach();
    }

    fn open_add_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form_open = true;
        self.editing = None;
        self.form_scope = "global".into();
        self.form_transport = "stdio".into();
        self.form_exposure = "codemode".into();
        self.form_enabled = true;
        for input in [
            &self.name_input,
            &self.command_input,
            &self.args_input,
            &self.env_input,
            &self.url_input,
            &self.headers_input,
            &self.timeout_input,
            &self.description_input,
        ] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }

    fn open_edit_form(&mut self, server: McpServer, window: &mut Window, cx: &mut Context<Self>) {
        self.form_open = true;
        self.editing = Some(server.name.clone());
        self.form_scope = server.scope.clone();
        self.form_transport = server.transport.clone();
        self.form_exposure = server.exposure.clone();
        self.form_enabled = server.enabled;
        let config = server.config.clone();
        let args = config
            .get("args")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let env = config
            .get("env")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("")))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let headers = config
            .get("headers")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("")))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let timeout = server
            .timeout
            .map(|v| v.to_string())
            .unwrap_or_default();
        let mut set = |input: &Entity<InputState>, value: String, cx: &mut Context<Self>| {
            let input = input.clone();
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        };
        set(&self.name_input, server.name.clone(), cx);
        set(&self.command_input, server.command.clone().unwrap_or_default(), cx);
        set(&self.args_input, args, cx);
        set(&self.env_input, env, cx);
        set(&self.url_input, server.url.clone().unwrap_or_default(), cx);
        set(&self.headers_input, headers, cx);
        set(&self.timeout_input, timeout, cx);
        set(&self.description_input, server.description.clone().unwrap_or_default(), cx);
        cx.notify();
    }

    fn save_form(&mut self, cx: &mut Context<Self>) {
        let name = if let Some(editing) = self.editing.clone() {
            editing
        } else {
            self.name_input.read(cx).value().trim().to_string()
        };
        if name.is_empty() {
            self.toast(
                ToastVariant::Error,
                t("mcp.nameRequired"),
                None,
                cx,
            );
            return;
        }
        let mut config = serde_json::Map::new();
        if self.form_transport == "stdio" {
            let command = self.command_input.read(cx).value().trim().to_string();
            if command.is_empty() {
                self.toast(ToastVariant::Error, t("mcp.commandRequired"), None, cx);
                return;
            }
            config.insert("command".into(), json!(command));
            let args: Vec<String> = self
                .args_input
                .read(cx)
                .value()
                .split_whitespace()
                .map(str::to_string)
                .collect();
            if !args.is_empty() {
                config.insert("args".into(), json!(args));
            }
            let env_text = self.env_input.read(cx).value().to_string();
            if let Some(env) = parse_kv_pairs(&env_text) {
                if !env.is_empty() {
                    config.insert("env".into(), Value::Object(env));
                }
            }
        } else {
            let url = self.url_input.read(cx).value().trim().to_string();
            if url.is_empty() {
                self.toast(ToastVariant::Error, t("mcp.urlRequired"), None, cx);
                return;
            }
            config.insert("url".into(), json!(url));
            let headers_text = self.headers_input.read(cx).value().to_string();
            if let Some(headers) = parse_kv_pairs(&headers_text) {
                if !headers.is_empty() {
                    config.insert("headers".into(), Value::Object(headers));
                }
            }
        }
        let timeout_text = self.timeout_input.read(cx).value().trim().to_string();
        if let Ok(timeout) = timeout_text.parse::<u64>() {
            if timeout > 0 {
                config.insert("timeout".into(), json!(timeout));
            }
        }
        let description = self.description_input.read(cx).value().trim().to_string();
        if !description.is_empty() {
            config.insert("description".into(), json!(description));
        }
        config.insert("enabled".into(), json!(self.form_enabled));
        config.insert("exposure".into(), json!(self.form_exposure));
        let config = Value::Object(config);
        let scope = self.form_scope.clone();
        let cwd = self.cwd();
        let editing = self.editing.is_some();
        let backend = self.backend.clone();
        let store = backend.store().clone();
        let name_for_future = name.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move {
                    service::save_mcp_server(&store, name_for_future, config, Some(scope), cwd)
                        .await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        this.form_open = false;
                        this.editing = None;
                        this.apply_result(Ok(value), cx);
                        this.toast(
                            ToastVariant::Success,
                            if editing {
                                t("mcp.updated")
                            } else {
                                t("mcp.added")
                            },
                            None,
                            cx,
                        );
                    }
                    Err(error) => this.toast(
                        ToastVariant::Error,
                        t("mcp.saveFailed"),
                        Some(error.to_string()),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Rendering ──

    fn render_form(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut form = v_flex()
            .w_full()
            .p_4()
            .gap_3()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(
                    if self.editing.is_some() {
                        t("mcp.editTitle")
                    } else {
                        t("mcp.addTitle")
                    },
                ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if self.editing.is_some() {
                        t("mcp.editDescription")
                    } else {
                        t("mcp.addDescription")
                    }),
            )
            .child(
                h_flex().gap_4().items_start()
                    .child(
                        v_flex().flex_1().gap_1()
                            .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.name")))
                            .child(
                                Input::new(&self.name_input)
                                    .small()
                                    .disabled(self.editing.is_some())
                                    .h(px(32.)),
                            ),
                    )
                    .child(
                        v_flex().gap_1()
                            .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.scope")))
                            .child(segmented(
                                "mcp-scope",
                                &[("global", t("mcp.scopeGlobal")), ("project", t("mcp.scopeProject"))],
                                &self.form_scope,
                                &theme,
                                cx.listener(|this, value: &String, _, cx| {
                                    this.form_scope = value.clone();
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                v_flex().gap_1()
                    .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.transport")))
                    .child(segmented(
                        "mcp-transport",
                        &[("stdio", t("mcp.transportStdio")), ("http", t("mcp.transportHttp"))],
                        &self.form_transport,
                        &theme,
                        cx.listener(|this, value: &String, _, cx| {
                            this.form_transport = value.clone();
                            cx.notify();
                        }),
                    )),
            );

        if self.form_transport == "stdio" {
            form = form
                .child(
                    v_flex().gap_1()
                        .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.command")))
                        .child(Input::new(&self.command_input).small().h(px(32.))),
                )
                .child(
                    v_flex().gap_1()
                        .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.arguments")))
                        .child(Input::new(&self.args_input).small().h(px(32.))),
                )
                .child(
                    v_flex().gap_1()
                        .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.environment")))
                        .child(Input::new(&self.env_input).small().h(px(32.))),
                );
        } else {
            form = form
                .child(
                    v_flex().gap_1()
                        .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.url")))
                        .child(Input::new(&self.url_input).small().h(px(32.))),
                )
                .child(
                    v_flex().gap_1()
                        .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.headers")))
                        .child(Input::new(&self.headers_input).small().h(px(32.))),
                );
        }

        form = form
            .child(
                h_flex().gap_4().items_start()
                    .child(
                        v_flex().flex_1().gap_1()
                            .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.exposure")))
                            .child(segmented(
                                "mcp-exposure",
                                &[
                                    ("codemode", t("mcp.exposureCodemode")),
                                    ("deferred", t("mcp.exposureDeferred")),
                                    ("direct", t("mcp.exposureDirect")),
                                    ("hidden", t("mcp.exposureHidden")),
                                ],
                                &self.form_exposure,
                                &theme,
                                cx.listener(|this, value: &String, _, cx| {
                                    this.form_exposure = value.clone();
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        v_flex().gap_1()
                            .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.timeout")))
                            .child(Input::new(&self.timeout_input).small().w(px(120.)).h(px(32.))),
                    ),
            )
            .child(
                v_flex().gap_1()
                    .child(div().text_xs().text_color(theme.muted_foreground).child(t("mcp.serverDescription")))
                    .child(Input::new(&self.description_input).small().h(px(32.))),
            )
            .child(
                h_flex().gap_2().justify_end()
                    .child(
                        Button::new("mcp-form-cancel")
                            .ghost()
                            .small()
                            .label(t("mcp.cancel"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.form_open = false;
                                this.editing = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("mcp-form-save")
                            .primary()
                            .small()
                            .label(t("mcp.save"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.save_form(cx);
                            })),
                    ),
            );
        form
    }
}

fn parse_kv_pairs(text: &str) -> Option<serde_json::Map<String, Value>> {
    let mut map = serde_json::Map::new();
    for pair in text.split(',') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        map.insert(key.trim().to_string(), json!(value.trim()));
    }
    Some(map)
}

fn status_meta(status: &str, theme: &gpui_kit::component::theme::Theme) -> (String, gpui::Hsla) {
    match status {
        "connected" => (t("mcp.statusConnected"), theme.success),
        "connecting" => (t("mcp.statusConnecting"), theme.warning),
        "needs-auth" => (t("mcp.statusNeedsAuth"), theme.warning),
        "failed" => (t("mcp.statusFailed"), theme.danger),
        "disabled" => (t("mcp.statusDisabled"), theme.muted_foreground),
        "not-loaded" => (t("mcp.statusNotLoaded"), theme.muted_foreground),
        _ => (t("mcp.statusDisconnected"), theme.muted_foreground),
    }
}

pub fn segmented(
    id_prefix: &str,
    options: &[(&str, String)],
    current: &str,
    theme: &gpui_kit::component::theme::Theme,
    on_select: impl Fn(&String, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let on_select = std::rc::Rc::new(on_select);
    h_flex().gap_1().flex_wrap().children(options.iter().map(|(value, label)| {
        let active = *value == current;
        let value = value.to_string();
        let on_select = on_select.clone();
        div()
            .id(SharedString::from(format!("{id_prefix}-{value}")))
            .px_2()
            .py_0p5()
            .rounded_md()
            .border_1()
            .border_color(if active { theme.primary } else { theme.border })
            .when(active, |el| {
                el.bg(theme.primary.opacity(0.12)).text_color(theme.primary)
            })
            .text_xs()
            .cursor_pointer()
            .hover(|style| style.bg(theme.muted))
            .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                on_select(&value, window, cx);
            })
            .child(label.clone())
    }))
}

impl Render for McpSettings {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut root = v_flex().w_full().gap_4().pb_8();

        root = root.child(
            h_flex().gap_3().items_center()
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .line_height(px(19.))
                        .text_color(theme.muted_foreground)
                        .child(t("mcp.description")),
                )
                .child(
                    Button::new("mcp-refresh")
                        .outline()
                        .small()
                        .icon(Icon::new(IconName::RefreshCw).size(px(13.)))
                        .label(t("mcp.refresh"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
                )
                .child(
                    Button::new("mcp-add")
                        .primary()
                        .small()
                        .icon(Icon::new(IconName::Plus).size(px(13.)))
                        .label(t("mcp.addServer"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_add_form(window, cx);
                        })),
                ),
        );

        if !self.global_path.is_empty() || !self.project_path.is_empty() {
            root = root.child(
                v_flex().gap_0p5()
                    .when(!self.global_path.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(format!("{} {}", t("mcp.globalConfig"), self.global_path)),
                        )
                    })
                    .when(!self.project_path.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(format!("{} {}", t("mcp.projectConfig"), self.project_path)),
                        )
                    }),
            );
        }

        for error in self.errors.clone() {
            root = root.child(div().text_xs().text_color(theme.danger).child(error));
        }

        if self.form_open {
            root = root.child(self.render_form(cx));
        }

        if self.loading && self.servers.is_empty() {
            root = root.child(
                div()
                    .py_8()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t("mcp.loading")),
            );
        } else if self.servers.is_empty() && !self.form_open {
            root = root.child(
                v_flex()
                    .py_10()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(t("mcp.emptyTitle")),
                    )
                    .child(
                        div()
                            .max_w(px(420.))
                            .text_center()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t("mcp.emptyHint")),
                    ),
            );
        }

        for server in self.servers.clone() {
            let (status_label, status_color) = status_meta(&server.status, &theme);
            let mut card = v_flex()
                .w_full()
                .p_4()
                .gap_2()
                .rounded_xl()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .child(
                    h_flex().gap_2().items_center()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(server.name.clone()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .bg(theme.muted)
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child(server.scope.clone()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .bg(theme.muted)
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child(server.transport.clone()),
                        )
                        .child(
                            h_flex().gap_1().items_center()
                                .child(div().size(px(7.)).rounded_full().bg(status_color))
                                .child(div().text_xs().text_color(status_color).child(status_label)),
                        )
                        .child(div().flex_1())
                        .child(
                            Switch::new(SharedString::from(format!(
                                "mcp-enabled-{}",
                                server.name
                            )))
                            .checked(server.enabled)
                            .on_click(cx.listener({
                                let name = server.name.clone();
                                move |this, checked: &bool, _, cx| {
                                    this.set_enabled(name.clone(), *checked, cx);
                                }
                            })),
                        ),
                );

            if let Some(description) = server.description.clone() {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(description),
                );
            }
            if let Some(instructions) = server.instructions.clone() {
                card = card.child(
                    v_flex().gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(t("mcp.instructions")),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "mcp-instructions-{}",
                                    server.name
                                )))
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .text_xs()
                                .line_height(px(19.))
                                .text_color(theme.muted_foreground)
                                .child(instructions),
                        ),
                );
            }
            let target = if server.transport == "http" {
                server.url.clone().unwrap_or_default()
            } else {
                let mut line = server.command.clone().unwrap_or_default();
                if !server.args.is_empty() {
                    line.push(' ');
                    line.push_str(&server.args.join(" "));
                }
                line
            };
            if !target.is_empty() {
                card = card.child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .child(target),
                );
            }
            if let Some(error) = server.error.clone() {
                card = card.child(div().text_xs().text_color(theme.danger).child(error));
            }
            if !server.tools.is_empty() {
                card = card.child(
                    h_flex().flex_wrap().gap_1().children(server.tools.iter().map(|tool| {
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

            let exposure_label = format!("{}:", t("mcp.exposure"));
            let mut actions = h_flex().gap_2().items_center().flex_wrap();
            actions = actions.child(
                div().text_xs().text_color(theme.muted_foreground).child(exposure_label),
            );
            for exposure in ["codemode", "deferred", "direct", "hidden"] {
                let active = server.exposure == exposure;
                let label_key = match exposure {
                    "codemode" => "mcp.exposureCodemode",
                    "deferred" => "mcp.exposureDeferred",
                    "direct" => "mcp.exposureDirect",
                    _ => "mcp.exposureHidden",
                };
                let name = server.name.clone();
                actions = actions.child(
                    div()
                        .id(SharedString::from(format!(
                            "mcp-exposure-{}-{exposure}",
                            server.name
                        )))
                        .px_1p5()
                        .py_0p5()
                        .rounded_md()
                        .border_1()
                        .border_color(if active { theme.primary } else { theme.border })
                        .when(active, |el| el.bg(theme.primary.opacity(0.12)).text_color(theme.primary))
                        .text_size(px(10.))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.muted))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_exposure(name.clone(), exposure.to_string(), cx);
                        }))
                        .child(t(label_key)),
                );
            }
            card = card.child(actions);

            let mut buttons = h_flex().gap_2().flex_wrap();
            buttons = buttons
                .child(
                    Button::new(SharedString::from(format!("mcp-reconnect-{}", server.name)))
                        .outline()
                        .xsmall()
                        .label(t("mcp.reconnect"))
                        .on_click(cx.listener({
                            let name = server.name.clone();
                            move |this, _: &ClickEvent, _, cx| this.reconnect(name.clone(), cx)
                        })),
                )
                .when(server.status == "needs-auth", |el| {
                    el.child(
                        Button::new(SharedString::from(format!("mcp-signin-{}", server.name)))
                            .outline()
                            .xsmall()
                            .label(t("mcp.signIn"))
                            .on_click(cx.listener({
                                let name = server.name.clone();
                                move |this, _: &ClickEvent, _, cx| this.sign_in(name.clone(), cx)
                            })),
                    )
                })
                .when(server.has_resources, |el| {
                    el.child(
                        Button::new(SharedString::from(format!("mcp-resources-{}", server.name)))
                            .ghost()
                            .xsmall()
                            .label(t("mcp.resources"))
                            .on_click(cx.listener({
                                let name = server.name.clone();
                                move |this, _: &ClickEvent, _, cx| {
                                    this.view_resources(name.clone(), cx)
                                }
                            })),
                    )
                })
                .child(
                    Button::new(SharedString::from(format!("mcp-log-{}", server.name)))
                        .ghost()
                        .xsmall()
                        .label(t("mcp.viewLog"))
                        .on_click(cx.listener({
                            let name = server.name.clone();
                            move |this, _: &ClickEvent, _, cx| this.view_log(name.clone(), cx)
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("mcp-edit-{}", server.name)))
                        .ghost()
                        .xsmall()
                        .label(t("mcp.edit"))
                        .on_click(cx.listener({
                            let server = server.clone();
                            move |this, _: &ClickEvent, window, cx| {
                                this.open_edit_form(server.clone(), window, cx)
                            }
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("mcp-delete-{}", server.name)))
                        .ghost()
                        .xsmall()
                        .label(t("mcp.delete"))
                        .on_click(cx.listener({
                            let name = server.name.clone();
                            move |this, _: &ClickEvent, _, cx| this.delete(name.clone(), cx)
                        })),
                );
            card = card.child(buttons);
            root = root.child(card);
        }
        let _ = section_title;
        let _ = self.chat.read(cx);
        root
    }
}

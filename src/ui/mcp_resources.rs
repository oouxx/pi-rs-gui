use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon};
use serde_json::Value;

use crate::backend::Backend;
use crate::i18n::t;
use crate::service;
use crate::ui::{json_str, json_u64};

#[derive(Clone, Default)]
struct ResourceItem {
    uri: String,
    name: String,
    title: String,
    description: String,
}

impl ResourceItem {
    fn from_resource(value: &Value) -> Option<Self> {
        let uri = json_str(value, "uri").to_string();
        if uri.is_empty() {
            return None;
        }
        Some(Self {
            uri,
            name: json_str(value, "name").to_string(),
            title: json_str(value, "title").to_string(),
            description: json_str(value, "description").to_string(),
        })
    }

    fn from_template(value: &Value) -> Option<Self> {
        let uri = json_str(value, "uriTemplate").to_string();
        if uri.is_empty() {
            return None;
        }
        Some(Self {
            uri,
            name: json_str(value, "name").to_string(),
            title: json_str(value, "title").to_string(),
            description: json_str(value, "description").to_string(),
        })
    }

    fn label(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        if !self.name.is_empty() {
            return self.name.clone();
        }
        self.uri.clone()
    }
}

pub struct McpResourcesView {
    backend: Arc<Backend>,
    server_name: String,
    resources: Vec<ResourceItem>,
    templates: Vec<ResourceItem>,
    error: Option<String>,
    active: Option<ResourceItem>,
    contents: Vec<Value>,
    content_loading: bool,
    content_error: Option<String>,
}

impl McpResourcesView {
    pub fn new(
        backend: Arc<Backend>,
        server_name: String,
        result: Result<Value, crate::state::error::AppError>,
    ) -> Self {
        let mut view = Self {
            backend,
            server_name,
            resources: vec![],
            templates: vec![],
            error: None,
            active: None,
            contents: vec![],
            content_loading: false,
            content_error: None,
        };
        match result {
            Ok(value) => {
                view.resources = value
                    .get("resources")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(ResourceItem::from_resource)
                            .collect()
                    })
                    .unwrap_or_default();
                view.templates = value
                    .get("templates")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(ResourceItem::from_template)
                            .collect()
                    })
                    .unwrap_or_default();
            }
            Err(error) => view.error = Some(error.to_string()),
        }
        view
    }

    fn open_resource(&mut self, item: ResourceItem, cx: &mut Context<Self>) {
        self.active = Some(item.clone());
        self.contents.clear();
        self.content_error = None;
        self.content_loading = true;
        let backend = self.backend.clone();
        let server = self.server_name.clone();
        let uri = item.uri.clone();
        cx.spawn(async move |this, cx| {
            let store = backend.store().clone();
            let result = backend
                .run(async move { service::read_mcp_resource(&store, server, uri).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.content_loading = false;
                match result {
                    Ok(value) => {
                        this.contents = value
                            .get("contents")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                    }
                    Err(error) => this.content_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn back_to_list(&mut self, cx: &mut Context<Self>) {
        self.active = None;
        self.contents.clear();
        self.content_error = None;
        self.content_loading = false;
        cx.notify();
    }

    fn render_list(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut list = v_flex()
            .id("mcp-resources-list")
            .max_h(px(420.))
            .overflow_y_scroll()
            .gap_4()
            .pr_1();

        list = list.child(
            v_flex().gap_1()
                .child(
                    h_flex().gap_1().items_center()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(t("mcp.resourcesTitle")),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(self.resources.len().to_string()),
                        ),
                )
                .when(self.resources.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("mcp.noResources")),
                    )
                })
                .children(self.resources.clone().into_iter().map(|resource| {
                    let item_for_click = resource.clone();
                    v_flex()
                        .id(SharedString::from(format!("mcp-resource-{}", resource.uri)))
                        .px_2p5()
                        .py_2()
                        .gap_0p5()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.muted.opacity(0.4)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_resource(item_for_click.clone(), cx);
                        }))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.foreground)
                                .child(resource.label()),
                        )
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(resource.uri.clone()),
                        )
                        .when(!resource.description.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child(resource.description.clone()),
                            )
                        })
                })),
        );

        list = list.child(
            v_flex().gap_1()
                .child(
                    h_flex().gap_1().items_center()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(t("mcp.templates")),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(self.templates.len().to_string()),
                        ),
                )
                .when(self.templates.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("mcp.noTemplates")),
                    )
                })
                .children(self.templates.iter().map(|template| {
                    v_flex()
                        .px_2p5()
                        .py_2()
                        .gap_0p5()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.foreground)
                                .child(template.label()),
                        )
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(template.uri.clone()),
                        )
                        .when(!template.description.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child(template.description.clone()),
                            )
                        })
                })),
        );

        list
    }

    fn render_active(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(resource) = self.active.clone() else {
            return v_flex();
        };
        let content = if self.contents.is_empty() {
            t("mcp.noContents")
        } else {
            self.contents
                .iter()
                .map(|item| {
                    item.get("text")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            let mime = item
                                .get("mimeType")
                                .and_then(Value::as_str)
                                .unwrap_or("blob");
                            let blob = item
                                .get("blob")
                                .and_then(Value::as_str)
                                .map(|blob| blob.len() * 3 / 4)
                                .unwrap_or_else(|| json_u64(item, "size") as usize);
                            format!("[binary {mime} · {blob} bytes]")
                        })
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        };

        v_flex().gap_3()
            .child(
                div()
                    .id("mcp-resource-back")
                    .flex()
                    .items_center()
                    .gap_1()
                    .w_full()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .hover(|style| style.text_color(theme.foreground))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.back_to_list(cx);
                    }))
                    .child(Icon::new(IconName::ChevronLeft).size(px(13.)))
                    .child(t("mcp.backToList")),
            )
            .child(
                v_flex().gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(resource.label()),
                    )
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(resource.uri.clone()),
                    ),
            )
            .when(self.content_loading, |el| {
                el.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.muted_foreground)
                        .child(t("mcp.readingResource")),
                )
            })
            .when_some(self.content_error.clone(), |el, error| {
                el.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .when(!self.content_loading && self.content_error.is_none(), |el| {
                el.child(
                    div()
                        .id("mcp-resource-content")
                        .max_h(px(380.))
                        .overflow_y_scroll()
                        .w_full()
                        .rounded_xl()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.muted.opacity(0.3))
                        .p_3()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.5))
                        .line_height(px(19.))
                        .whitespace_normal()
                        .child(content.clone()),
                )
            })
    }
}

impl Render for McpResourcesView {
    fn render(&mut self, _window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut root = v_flex().w_full().gap_3();
        root = root.child(
            div()
                .text_size(px(11.5))
                .text_color(theme.muted_foreground)
                .child(t("mcp.resourcesDescription")),
        );
        if let Some(error) = self.error.clone() {
            root = root.child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.danger)
                    .child(error),
            );
        }
        if self.active.is_some() {
            root = root.child(self.render_active(cx));
        } else {
            root = root.child(self.render_list(cx));
        }
        root
    }
}

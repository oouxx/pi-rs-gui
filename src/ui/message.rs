//! Transcript rendering: message bubbles, markdown text, thinking blocks and
//! tool-call cards. Rendering is driven from [`crate::ui::chat::ChatView`].

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, img, px, AnyElement, ClickEvent, Context, FontWeight, Hsla, ImageFormat, ImageSource,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::TextView;
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use serde_json::Value;

use crate::chat_model::{
    Attachment, Block, DisplayMessage, ImageBlock, Role, ToolCallBlock, ToolStatus,
};
use crate::i18n::{t, tf};
use crate::ui::chat::ChatView;
use crate::ui::{ellipsize, format_size};

fn tool_icon(name: &str) -> IconName {
    match name {
        "bash" => IconName::Terminal,
        "read" => IconName::FileText,
        "edit" | "edit_diff" | "write" => IconName::FilePen,
        "grep" => IconName::Search,
        "find" => IconName::FolderSearch,
        "ls" => IconName::FolderOpen,
        "web_search" | "web_fetch" => IconName::Globe,
        "subagent" => IconName::Bot,
        _ => IconName::Wrench,
    }
}

fn as_record(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn parse_args(args: &Value) -> Value {
    if let Some(text) = args.as_str() {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            return parsed;
        }
        return Value::String(text.to_string());
    }
    args.clone()
}

fn str_field(record: &serde_json::Map<String, Value>, key: &str) -> String {
    record
        .get(key)
        .map(|value| match value {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

pub fn summarize_args(name: &str, args: &Value) -> String {
    let parsed = parse_args(args);
    let Some(record) = as_record(&parsed) else {
        return match &parsed {
            Value::String(text) => ellipsize(text, 200),
            other => ellipsize(&other.to_string(), 200),
        };
    };
    let summary = match name {
        "bash" => str_field(record, "command"),
        "read" => str_field(record, "path"),
        "edit" | "edit_diff" | "write" => {
            let path = str_field(record, "path");
            if path.is_empty() {
                str_field(record, "file_path")
            } else {
                path
            }
        }
        "grep" => {
            let pattern = str_field(record, "pattern");
            let path = str_field(record, "path");
            if path.is_empty() {
                pattern
            } else {
                format!("{pattern} in {path}")
            }
        }
        "find" => {
            let mut pattern = str_field(record, "pattern");
            if pattern.is_empty() {
                pattern = str_field(record, "name");
            }
            let path = str_field(record, "path");
            if path.is_empty() {
                pattern
            } else {
                format!("{pattern} in {path}")
            }
        }
        "ls" => str_field(record, "path"),
        _ => parsed.to_string(),
    };
    ellipsize(&summary, 200)
}

fn args_json(args: &Value) -> String {
    match args {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

fn result_preview(result: Option<&str>) -> String {
    let Some(text) = result.filter(|text| !text.is_empty()) else {
        return String::new();
    };
    if text.chars().count() > 240 {
        let mut out: String = text.chars().take(240).collect();
        out.push('…');
        out
    } else {
        text.to_string()
    }
}

fn file_path(args: &Value) -> String {
    let parsed = parse_args(args);
    let Some(record) = as_record(&parsed) else {
        return String::new();
    };
    let path = str_field(record, "path");
    if path.is_empty() {
        str_field(record, "file_path")
    } else {
        path
    }
}

fn diff_for(name: &str, args: &Value, details: Option<&Value>) -> (String, bool) {
    let details_record = details.and_then(as_record);
    if name == "edit" || name == "edit_diff" {
        let text = details_record
            .and_then(|record| record.get("diff"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return (text, false);
    }
    if name == "write" {
        let parsed = parse_args(args);
        let content = as_record(&parsed)
            .map(|record| str_field(record, "content"))
            .unwrap_or_default();
        if content.is_empty() {
            return (String::new(), false);
        }
        let lines: Vec<&str> = content.lines().collect();
        let shown: Vec<&str> = lines.iter().take(400).copied().collect();
        let width = shown.len().to_string().len();
        let text = shown
            .iter()
            .enumerate()
            .map(|(index, line)| format!("+{:>width$} {}", index + 1, line, width = width))
            .collect::<Vec<_>>()
            .join("\n");
        return (text, lines.len() > shown.len());
    }
    (String::new(), false)
}

pub fn render_message(
    chat: &mut ChatView,
    msg: &DisplayMessage,
    streaming: bool,
    is_last: bool,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let is_last_assistant = msg.role == Role::Assistant && is_last;
    match msg.role {
        Role::User => {
            let mut bubble = v_flex()
                .relative()
                .w_full()
                .px_4()
                .py_3()
                .gap_2()
                .rounded_2xl()
                .border_1()
                .border_color(theme.border)
                .bg(theme.secondary.opacity(0.6))
                .text_color(theme.foreground);
            if !msg.content.is_empty() {
                let group = SharedString::from(format!("msg-user-{}", msg.id));
                bubble = bubble
                    .group(group.clone())
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(24.))
                            .whitespace_normal()
                            .child(msg.content.clone()),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(6.))
                            .right(px(6.))
                            .invisible()
                            .group_hover(group, |this| this.visible())
                            .child(
                                Clipboard::new(SharedString::from(format!(
                                    "copy-user-{}",
                                    msg.id
                                )))
                                .value(msg.content.clone())
                                .tooltip(t("common.copy")),
                            ),
                    );
            }
            if !msg.attachments.is_empty() {
                bubble = bubble.child(render_attachments(&msg.attachments, &theme));
            }
            for (index, block) in msg.blocks.iter().enumerate() {
                if let Block::Image(image) = block {
                    if let Some(element) = render_image(
                        chat,
                        image,
                        320.,
                        &format!("{}-img{index}", msg.id),
                        cx,
                    ) {
                        bubble = bubble.child(element);
                    }
                }
            }
            bubble.into_any_element()
        }
        Role::Assistant => {
            let group = SharedString::from(format!("msg-{}", msg.id));
            let mut body = v_flex()
                .relative()
                .group(group.clone())
                .w_full()
                .gap_1()
                .text_color(theme.foreground);
            if !msg.content.is_empty() {
                body = body.child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .right(px(0.))
                        .invisible()
                        .group_hover(group, |this| this.visible())
                        .child(
                            Clipboard::new(SharedString::from(format!(
                                "copy-msg-{}",
                                msg.id
                            )))
                            .value(msg.content.clone())
                            .tooltip(t("common.copy")),
                        ),
                );
            }
            if !msg.blocks.is_empty() {
                let count = msg.blocks.len();
                for (index, block) in msg.blocks.iter().enumerate() {
                    let block_streaming = streaming && is_last_assistant && index + 1 == count;
                    let key = format!("{}-{index}", msg.id);
                    let element = match block {
                        Block::Text { text } => {
                            if text.is_empty() {
                                None
                            } else {
                                Some(render_markdown(&key, text, cx))
                            }
                        }
                        Block::Thinking { thinking } => {
                            Some(render_thinking(chat, &key, thinking, block_streaming, cx))
                        }
                        Block::ToolCall(call) => {
                            Some(render_tool_card(chat, &key, call, cx))
                        }
                        Block::Image(image) => render_image(chat, image, 240., &key, cx),
                    };
                    if let Some(element) = element {
                        body = body.child(element);
                    }
                }
            } else if msg.error_message.is_none() && streaming && is_last_assistant {
                body = body.child(
                    h_flex().py_1().child(
                        div().w(px(3.)).h(px(16.)).rounded_full().bg(theme.primary),
                    ),
                );
            }
            if let Some(error) = msg.error_message.clone() {
                body = body.child(
                    h_flex()
                        .mt_2()
                        .px_4()
                        .py_3()
                        .gap_2()
                        .items_start()
                        .rounded_xl()
                        .border_1()
                        .border_color(theme.danger.opacity(0.3))
                        .bg(theme.danger.opacity(0.06))
                        .child(
                            Icon::new(IconName::CircleAlert)
                                .size(px(15.))
                                .text_color(theme.danger),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .whitespace_normal()
                                .text_color(theme.danger)
                                .child(error),
                        ),
                );
            }
            if msg.interrupted {
                body = body.child(
                    div()
                        .mt_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(t("chat.stopped")),
                );
            }
            body.into_any_element()
        }
    }
}

fn render_attachments(attachments: &[Attachment], theme: &Theme) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap_1p5()
        .children(attachments.iter().map(|file| {
            h_flex()
                .px_2()
                .py_1()
                .gap_1p5()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background.opacity(0.6))
                .child(
                    Icon::new(IconName::FileText)
                        .size(px(11.))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .max_w(px(200.))
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(file.name.clone()),
                )
                .when_some(file.size, |el, size| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format_size(size)),
                    )
                })
        }))
        .into_any_element()
}

pub fn render_markdown(key: &str, text: &str, cx: &mut Context<ChatView>) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .w_full()
        .text_color(theme.foreground)
        .child(
            TextView::markdown(
                gpui::ElementId::Name(format!("md-{key}").into()),
                text.to_string(),
            )
            .selectable(true)
            .code_block_actions(|block, _window, cx| {
                let theme = cx.theme().clone();
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(
                                block
                                    .lang()
                                    .filter(|lang| !lang.is_empty())
                                    .unwrap_or_else(|| SharedString::from("code")),
                            ),
                    )
                    .child(
                        Clipboard::new("copy")
                            .value(block.code())
                            .tooltip(t("common.copy")),
                    )
            }),
        )
        .into_any_element()
}

fn render_thinking(
    chat: &mut ChatView,
    key: &str,
    thinking: &str,
    streaming: bool,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let expanded = chat.is_expanded(&format!("think:{key}"));
    let elapsed = chat.thinking_elapsed(&format!("think-time:{key}"), streaming, cx);
    let label = if streaming {
        t("thinking.thinking")
    } else {
        t("thinking.reasoning")
    };
    let key_for_click = format!("think:{key}");
    let mut card = v_flex()
        .my_1()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.4))
        .overflow_hidden();
    let mut header = h_flex()
        .id(gpui::ElementId::Name(format!("thinking-toggle-{key}").into()))
        .w_full()
        .px_3()
        .py_2()
        .gap_1p5()
        .items_center()
        .cursor_pointer()
        .text_color(theme.muted_foreground)
        .hover(|style| style.text_color(theme.foreground))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.toggle_expanded(key_for_click.clone(), cx);
        }))
        .child(
            Icon::new(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.)),
        )
        .child(
            Icon::new(IconName::Sparkles)
                .size(px(13.))
                .text_color(theme.primary.opacity(0.8)),
        )
        .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(label));
    if let Some(seconds) = elapsed.filter(|seconds| *seconds > 0) {
        header = header.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .opacity(0.7)
                .child(format!("{seconds}s")),
        );
    }
    if thinking.is_empty() && streaming {
        header = header.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("···"),
        );
    }
    card = card.child(header);
    if expanded && !thinking.is_empty() {
        card = card.child(
            div()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(theme.border)
                .text_sm()
                .line_height(px(21.))
                .whitespace_normal()
                .text_color(theme.muted_foreground)
                .child(thinking.to_string()),
        );
    }
    card.into_any_element()
}

fn status_meta(
    status: Option<ToolStatus>,
    theme: &Theme,
) -> (IconName, String, Hsla) {
    match status {
        Some(ToolStatus::Running) => (IconName::LoaderCircle, t("tool.running"), theme.warning),
        Some(ToolStatus::Success) => (IconName::CircleCheck, t("tool.done"), theme.success),
        Some(ToolStatus::Error) => (IconName::CircleX, t("tool.failed"), theme.danger),
        None => (
            IconName::LoaderCircle,
            t("tool.pending"),
            theme.muted_foreground,
        ),
    }
}

fn tool_title(name: &str, subagent_mode: Option<&str>) -> String {
    match name {
        "web_search" => t("tool.webSearch"),
        "web_fetch" => t("tool.webFetch"),
        "subagent" => match subagent_mode {
            Some("parallel") => t("tool.subagents"),
            Some("chain") => t("tool.subagentChain"),
            _ => t("tool.subagent"),
        },
        "bash" => t("tool.runCommand"),
        "read" => t("tool.readFile"),
        "edit" | "edit_diff" => t("tool.editFile"),
        "write" => t("tool.writeFile"),
        "grep" => t("tool.searchFiles"),
        "find" => t("tool.findFiles"),
        "ls" => t("tool.listDirectory"),
        _ => name.to_string(),
    }
}

fn details_toggle(
    key: &str,
    show_details: bool,
    theme: &Theme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let toggle_key = key.to_string();
    h_flex()
        .id(SharedString::from(format!("tool-details-{key}")))
        .w_full()
        .px_3()
        .py_1p5()
        .gap_1()
        .items_center()
        .border_t_1()
        .border_color(theme.border)
        .cursor_pointer()
        .text_size(px(11.))
        .text_color(theme.muted_foreground)
        .hover(|style| style.text_color(theme.foreground))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.toggle_expanded(toggle_key.clone(), cx);
        }))
        .child(
            Icon::new(if show_details {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(11.)),
        )
        .child(t("tool.details"))
        .into_any_element()
}

fn raw_details(
    key: &str,
    args_str: &str,
    result: Option<&str>,
    eff_error: bool,
    theme: &Theme,
) -> AnyElement {
    let mut col = v_flex().w_full().border_t_1().border_color(theme.border);
    if !args_str.is_empty() {
        col = col.child(
            div()
                .id(SharedString::from(format!("tool-args-{key}")))
                .w_full()
                .max_h(px(320.))
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .font_family(theme.mono_font_family.clone())
                .text_size(px(11.))
                .line_height(px(18.))
                .text_color(theme.muted_foreground)
                .child(args_str.to_string()),
        );
    }
    if let Some(result) = result.filter(|text| !text.is_empty()) {
        col = col.child(
            div()
                .id(SharedString::from(format!("tool-result-{key}")))
                .w_full()
                .max_h(px(320.))
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .bg(theme.background)
                .font_family(theme.mono_font_family.clone())
                .text_size(px(11.))
                .line_height(px(18.))
                .text_color(if eff_error {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(result.to_string()),
        );
    }
    col.into_any_element()
}

fn preview_block(key: &str, text: &str, color: Hsla, theme: &Theme, max_h: f32) -> AnyElement {
    div()
        .id(SharedString::from(format!("tool-preview-{key}")))
        .w_full()
        .max_h(px(max_h))
        .overflow_y_scroll()
        .px_3()
        .py_2()
        .font_family(theme.mono_font_family.clone())
        .text_size(px(11.))
        .line_height(px(18.))
        .text_color(color)
        .child(text.to_string())
        .into_any_element()
}

fn path_row(
    key: &str,
    path: &str,
    meta: Option<AnyElement>,
    theme: &Theme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let display = if path.is_empty() {
        "—".to_string()
    } else {
        path.to_string()
    };
    let open_path = path.to_string();
    let mut row = h_flex()
        .w_full()
        .px_3()
        .py_1p5()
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
                .text_size(px(11.))
                .text_color(theme.muted_foreground)
                .child(display),
        );
    if let Some(meta) = meta {
        row = row.child(meta);
    }
    if !path.is_empty() {
        row = row.child(
            Button::new(SharedString::from(format!("path-open-{key}")))
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::ExternalLink).size(px(12.)))
                .tooltip(t("common.openInEditor"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_file(open_path.clone(), cx);
                })),
        );
    }
    row.into_any_element()
}

fn render_diff(key: &str, diff: &str, truncated: bool, theme: &Theme) -> AnyElement {
    let mut lines = div()
        .id(SharedString::from(format!("diff-scroll-{key}")))
        .w_full()
        .max_h(px(320.))
        .overflow_y_scroll()
        .py_1()
        .font_family(theme.mono_font_family.clone())
        .text_size(px(12.));
    for line in diff.lines().take(600) {
        let mut chars = line.chars();
        let marker = chars.next().unwrap_or(' ');
        let rest: String = chars.collect();
        let (kind, content_rest) = match marker {
            '+' => ("+", rest.as_str()),
            '-' => ("-", rest.as_str()),
            _ => (" ", rest.as_str()),
        };
        let trimmed = content_rest.trim_start();
        let (number, content) = match trimmed.split_once(' ') {
            Some((num, content))
                if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) =>
            {
                (num.to_string(), content.to_string())
            }
            _ => (String::new(), content_rest.to_string()),
        };
        let (color, bg) = match kind {
            "+" => (theme.success, theme.success.opacity(0.1)),
            "-" => (theme.danger, theme.danger.opacity(0.1)),
            _ => (theme.muted_foreground, gpui::transparent_black()),
        };
        lines = lines.child(
            h_flex()
                .w_full()
                .items_start()
                .bg(bg)
                .text_color(color)
                .child(
                    div()
                        .w(px(38.))
                        .flex_shrink_0()
                        .text_right()
                        .pr_2()
                        .opacity(0.5)
                        .child(number),
                )
                .child(div().w(px(14.)).flex_shrink_0().child(kind.to_string()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(content),
                ),
        );
    }
    let mut col = v_flex().w_full().child(lines);
    if truncated {
        col = col.child(
            div()
                .px_3()
                .py_1()
                .border_t_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(t("tool.truncated")),
        );
    }
    col.into_any_element()
}

fn diff_stats(diff: &str) -> (usize, usize) {
    let mut additions = 0;
    let mut deletions = 0;
    for line in diff.lines() {
        if line.starts_with('+') {
            additions += 1;
        } else if line.starts_with('-') {
            deletions += 1;
        }
    }
    (additions, deletions)
}

fn render_tool_card(
    chat: &mut ChatView,
    key: &str,
    call: &ToolCallBlock,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let name = call.name.clone();
    let parsed_args = parse_args(&call.arguments);
    let args_record = as_record(&parsed_args);
    let file_path = file_path(&call.arguments);
    let args_str = args_json(&call.arguments);
    let result = call.result.clone().filter(|text| !text.is_empty());
    let preview = result_preview(result.as_deref());
    let eff_error = call.is_error || call.status == Some(ToolStatus::Error);
    let summary = summarize_args(&name, &call.arguments);
    let subagent_data = if name == "subagent" {
        Some(subagent_items(&call.arguments, call.details.as_ref()))
    } else {
        None
    };
    let subagent_mode = subagent_data.as_ref().map(|(mode, _)| mode.as_str());
    let title = tool_title(&name, subagent_mode);
    let timer_key = call.id.clone().unwrap_or_else(|| key.to_string());
    let elapsed = chat.tool_elapsed_label(&timer_key, call.status == Some(ToolStatus::Running), cx);
    let (status_icon, status_label, status_color) = status_meta(call.status, &theme);
    let detail_key = format!("tool:{key}");
    let show_details = chat.is_expanded(&detail_key);
    let can_details = !args_str.is_empty() || result.is_some();

    let mut card = v_flex().my_2().w_full();
    let running = call.status == Some(ToolStatus::Running);
    let mut header = h_flex().w_full().items_center().gap_2();
    header = header
        .child(
            Icon::new(tool_icon(&name))
                .size(px(14.))
                .text_color(status_color),
        )
        .child(
        div()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .child(title),
    );
    header = header
        .child(div().flex_1())
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_1p5()
                .items_center()
                .when(running, |el| {
                    el.child(Spinner::new().xsmall().color(status_color))
                })
                .when(!running, |el| {
                    el.child(
                        Icon::new(status_icon)
                            .size(px(12.))
                            .text_color(status_color),
                    )
                })
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(status_color)
                        .child(status_label),
                )
                .when_some(elapsed, |el, elapsed| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(elapsed),
                    )
                }),
        );
    card = card.child(header);

    if !call.images.is_empty() {
        let images: Vec<AnyElement> = call
            .images
            .iter()
            .enumerate()
            .filter_map(|(index, image)| {
                render_image(
                    chat,
                    image,
                    160.,
                    &format!("{key}-img{index}"),
                    cx,
                )
            })
            .collect();
        if !images.is_empty() {
            card = card.child(
                h_flex()
                    .mt_1p5()
                    .w_full()
                    .flex_wrap()
                    .items_start()
                    .gap_2()
                    .children(images),
            );
        }
    }

    let mut block = v_flex()
        .mt_1()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.4))
        .overflow_hidden();
    let has_block: bool;

    match name.as_str() {
        "bash" => {
            has_block = !summary.is_empty() || result.is_some();
            let mut inner = v_flex().px_3().py_2().gap_1();
            if !summary.is_empty() {
                let group = SharedString::from(format!("cmd-{key}"));
                inner = inner.child(
                    h_flex()
                        .group(group.clone())
                        .items_start()
                        .gap_1p5()
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(13.))
                                .line_height(px(21.))
                                .text_color(theme.success)
                                .child("$"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(13.))
                                .line_height(px(21.))
                                .text_color(theme.foreground)
                                .whitespace_normal()
                                .child(summary.clone()),
                        )
                        .child(
                            div()
                                .invisible()
                                .group_hover(group, |this| this.visible())
                                .child(
                                    Clipboard::new(SharedString::from(format!(
                                        "copy-cmd-{key}"
                                    )))
                                    .value(summary.clone())
                                    .tooltip(t("tool.copyCommand")),
                                ),
                        ),
                );
            }
            if !show_details && !preview.is_empty() {
                inner = inner.child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.))
                        .line_height(px(18.))
                        .whitespace_normal()
                        .text_color(if eff_error {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(format!("{}{}", if eff_error { "✗ " } else { "" }, preview)),
                );
            }
            block = block.child(inner);
        }
        "read" => {
            has_block = true;
            block = block.child(path_row(key, &file_path, None, &theme, cx));
            if !show_details && !preview.is_empty() {
                let lines: Vec<&str> = result.as_deref().unwrap_or("").lines().collect();
                let text = if lines.is_empty() {
                    preview.clone()
                } else {
                    let mut out = lines.iter().take(8).copied().collect::<Vec<_>>().join("\n");
                    if lines.len() > 8 {
                        out.push_str("\n…");
                    }
                    out
                };
                if !text.is_empty() {
                    block = block.child(preview_block(
                        key,
                        &text,
                        if eff_error {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        },
                        &theme,
                        160.,
                    ));
                }
            }
        }
        "grep" => {
            has_block = true;
            let pattern = args_record
                .map(|record| str_field(record, "pattern"))
                .unwrap_or_default();
            let scope = args_record
                .map(|record| {
                    let path = str_field(record, "path");
                    if path.is_empty() {
                        str_field(record, "file_path")
                    } else {
                        path
                    }
                })
                .unwrap_or_default();
            let matches = grep_matches(result.as_deref());
            let match_count = matches.iter().filter(|item| !item.context).count();
            let mut head = h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_baseline()
                .flex_wrap()
                .border_b_1()
                .border_color(theme.border)
                .text_size(px(11.));
            if !pattern.is_empty() {
                head = head
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("tool.pattern")),
                    )
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.foreground)
                            .child(pattern),
                    );
            }
            if !scope.is_empty() {
                head = head.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(scope),
                );
            }
            if match_count > 0 {
                head = head.child(
                    div()
                        .ml_auto()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(tf(
                            "tool.matches",
                            &[("count", match_count.to_string())],
                        )),
                );
            }
            block = block.child(head);
            if !show_details && !matches.is_empty() {
                let mut rows = v_flex().w_full().py_1();
                for (index, item) in matches.iter().take(6).enumerate() {
                    let open_path = item.file.clone();
                    let row = h_flex()
                        .id(SharedString::from(format!("grep-{key}-{index}")))
                        .w_full()
                        .px_3()
                        .py_0p5()
                        .gap_2()
                        .items_baseline()
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.muted.opacity(0.5)))
                        .when(item.context, |el| el.opacity(0.6))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_file(open_path.clone(), cx);
                        }))
                        .child(
                            div()
                                .w(px(160.))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child(item.file.clone()),
                        )
                        .child(
                            div()
                                .w(px(32.))
                                .flex_shrink_0()
                                .text_right()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child(item.line.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(theme.foreground)
                                .child(item.text.clone()),
                        );
                    rows = rows.child(row);
                }
                if matches.len() > 6 {
                    rows = rows.child(
                        div()
                            .px_3()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child("…"),
                    );
                }
                block = block.child(rows);
            } else if !show_details && !preview.is_empty() {
                block = block.child(preview_block(
                    key,
                    &preview,
                    if eff_error {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    },
                    &theme,
                    160.,
                ));
            }
        }
        "find" | "ls" => {
            has_block = true;
            let hint = if name == "find" {
                args_record
                    .map(|record| {
                        let pattern = str_field(record, "pattern");
                        if pattern.is_empty() {
                            str_field(record, "name")
                        } else {
                            pattern
                        }
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let entries = list_entries(result.as_deref());
            let mut head = h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(theme.border);
            head = head.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child(if file_path.is_empty() {
                        "—".to_string()
                    } else {
                        file_path.clone()
                    }),
            );
            if !hint.is_empty() {
                head = head.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(hint),
                );
            }
            if !entries.is_empty() {
                head = head.child(
                    div()
                        .ml_auto()
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(tf("tool.entries", &[("count", entries.len().to_string())])),
                );
            }
            block = block.child(head);
            if !show_details && !entries.is_empty() {
                let mut list = v_flex().w_full().py_1();
                for entry in entries.iter().take(10) {
                    list = list.child(
                        div()
                            .w_full()
                            .truncate()
                            .px_3()
                            .py_0p5()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(entry.clone()),
                    );
                }
                if entries.len() > 10 {
                    list = list.child(
                        div()
                            .px_3()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child("…"),
                    );
                }
                block = block.child(list);
            } else if !show_details && !preview.is_empty() {
                block = block.child(preview_block(
                    key,
                    &preview,
                    if eff_error {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    },
                    &theme,
                    160.,
                ));
            }
        }
        "edit" | "edit_diff" | "write" => {
            let (diff_text, truncated) = diff_for(&name, &call.arguments, call.details.as_ref());
            if !diff_text.is_empty() {
                has_block = true;
                let (additions, deletions) = diff_stats(&diff_text);
                let meta = h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .items_center()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(px(10.))
                    .child(
                        div()
                            .text_color(theme.success)
                            .child(format!("+{additions}")),
                    )
                    .child(
                        div()
                            .text_color(theme.danger)
                            .child(format!("−{deletions}")),
                    )
                    .into_any_element();
                block = block.child(path_row(key, &file_path, Some(meta), &theme, cx));
                block = block.child(render_diff(key, &diff_text, truncated, &theme));
            } else {
                has_block = !summary.is_empty() || result.is_some();
                if has_block {
                    block = block.child(generic_tool_body(
                        &summary,
                        &preview,
                        eff_error,
                        show_details,
                        &theme,
                    ));
                }
            }
        }
        "web_search" => {
            has_block = true;
            let query = args_record
                .map(|record| str_field(record, "query"))
                .unwrap_or_default();
            let items = call
                .details
                .as_ref()
                .and_then(web_search_items)
                .unwrap_or_default();
            let mut inner = v_flex().w_full().px_3().py_2().gap_1p5();
            if !query.is_empty() {
                inner = inner.child(
                    h_flex()
                        .items_baseline()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(t("tool.query")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(11.))
                                .text_color(theme.foreground)
                                .whitespace_normal()
                                .child(query),
                        )
                        .when(!items.is_empty(), |el| {
                            el.child(
                                div()
                                    .ml_auto()
                                    .flex_shrink_0()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child(tf(
                                        "tool.results",
                                        &[("count", items.len().to_string())],
                                    )),
                            )
                        }),
                );
            }
            if !show_details && !items.is_empty() {
                let mut list = v_flex().w_full().gap_1();
                for (index, (title, url, snippet)) in items.into_iter().take(3).enumerate() {
                    let open_url = url.clone();
                    let clickable = !url.is_empty();
                    list = list.child(
                        v_flex()
                            .id(SharedString::from(format!("web-search-{key}-{index}")))
                            .w_full()
                            .gap_0p5()
                            .px_1()
                            .py_1()
                            .rounded_md()
                            .when(clickable, |el| {
                                el.cursor_pointer()
                                    .hover(|style| style.bg(theme.muted.opacity(0.5)))
                                    .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
                                        if !open_url.is_empty() {
                                            cx.open_url(&open_url);
                                        }
                                    }))
                            })
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(title),
                            )
                            .when(!url.is_empty(), |el| {
                                el.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_size(px(10.))
                                        .text_color(theme.muted_foreground)
                                        .child(url.clone()),
                                )
                            })
                            .when(!snippet.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme.muted_foreground)
                                        .whitespace_normal()
                                        .child(ellipsize(&snippet, 240)),
                                )
                            }),
                    );
                }
                inner = inner.child(list);
            } else if !show_details && !preview.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(11.))
                        .whitespace_normal()
                        .text_color(if eff_error {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(format!("{}{}", if eff_error { "✗ " } else { "" }, preview)),
                );
            }
            block = block.child(inner);
        }
        "web_fetch" => {
            has_block = true;
            let url = args_record
                .map(|record| str_field(record, "url"))
                .unwrap_or_default();
            let info = web_fetch_info(call.details.as_ref());
            let mut inner = v_flex().w_full().px_3().py_2().gap_1();
            let open_url = url.clone();
            inner = inner.child(
                h_flex()
                    .w_full()
                    .items_baseline()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("tool.url")),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("web-fetch-url-{key}")))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(11.))
                            .text_color(if url.is_empty() {
                                theme.foreground
                            } else {
                                theme.primary
                            })
                            .when(!url.is_empty(), |el| {
                                el.cursor_pointer().on_click(cx.listener(
                                    move |_this, _: &ClickEvent, _, cx| {
                                        if !open_url.is_empty() {
                                            cx.open_url(&open_url);
                                        }
                                    },
                                ))
                            })
                            .child(if url.is_empty() {
                                "—".to_string()
                            } else {
                                url
                            }),
                    ),
            );
            if !info.title.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(info.title),
                );
            }
            if !show_details && !info.content.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(11.))
                        .whitespace_normal()
                        .text_color(theme.muted_foreground)
                        .child(ellipsize(&info.content, 400)),
                );
            }
            if !show_details && !info.links.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(tf(
                            "tool.linksFound",
                            &[("count", info.links.len().to_string())],
                        )),
                );
            }
            if !show_details && info.content.is_empty() && !preview.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(11.))
                        .whitespace_normal()
                        .text_color(if eff_error {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(format!("{}{}", if eff_error { "✗ " } else { "" }, preview)),
                );
            }
            block = block.child(inner);
        }
        "subagent" => {
            has_block = true;
            let items = subagent_data
                .as_ref()
                .map(|(_, items)| items)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut inner = v_flex().w_full().px_3().py_2().gap_1p5();
            if items.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .child(t("tool.noDetails")),
                );
            }
            for (index, item) in items.iter().enumerate() {
                let failed = item.failed || (eff_error && index + 1 == items.len());
                let mut status_el = h_flex().flex_shrink_0();
                if running {
                    status_el = status_el.child(Spinner::new().xsmall().color(theme.warning));
                } else if failed {
                    status_el = status_el.child(
                        Icon::new(IconName::CircleX)
                            .size(px(12.))
                            .text_color(theme.danger),
                    );
                } else {
                    status_el = status_el.child(
                        Icon::new(IconName::CircleCheck)
                            .size(px(12.))
                            .text_color(theme.success),
                    );
                }
                let mut item_col = v_flex().min_w_0().flex_1().gap_0p5();
                let mut tags = h_flex().gap_1p5().items_center().flex_wrap().child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_md()
                        .bg(theme.primary.opacity(0.1))
                        .text_color(theme.primary)
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(10.))
                        .child(if item.agent.is_empty() {
                            t("tool.agent")
                        } else {
                            item.agent.clone()
                        }),
                );
                if let Some(step) = item.step {
                    tags = tags.child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(tf("tool.step", &[("n", step.to_string())])),
                    );
                }
                item_col = item_col.child(tags);
                if !item.task.is_empty() {
                    item_col = item_col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .whitespace_normal()
                            .child(ellipsize(&item.task, 240)),
                    );
                }
                if !item.error.is_empty() {
                    item_col = item_col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.danger)
                            .whitespace_normal()
                            .child(item.error.clone()),
                    );
                }
                if !item.final_output.is_empty() {
                    if show_details {
                        item_col = item_col.child(
                            div()
                                .id(SharedString::from(format!("subagent-out-{key}-{index}")))
                                .w_full()
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .mt_1()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .bg(theme.background)
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(11.))
                                .line_height(px(18.))
                                .text_color(theme.muted_foreground)
                                .child(item.final_output.clone()),
                        );
                    } else {
                        item_col = item_col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .whitespace_normal()
                                .child(ellipsize(&item.final_output, 300)),
                        );
                    }
                }
                if show_details {
                    if let Some(usage) = item.usage.as_ref() {
                        let line = format_usage(usage);
                        if !line.is_empty() {
                            item_col = item_col.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child(line),
                            );
                        }
                    }
                }
                inner = inner.child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_2()
                        .child(status_el)
                        .child(item_col),
                );
            }
            block = block.child(inner);
        }
        _ => {
            has_block = !summary.is_empty() || result.is_some();
            if has_block {
                block = block.child(generic_tool_body(
                    &summary,
                    &preview,
                    eff_error,
                    show_details,
                    &theme,
                ));
            }
        }
    }

    if has_block || can_details {
        if can_details {
            block = block.child(details_toggle(&detail_key, show_details, &theme, cx));
            if show_details {
                block = block.child(raw_details(
                    key,
                    &args_str,
                    result.as_deref(),
                    eff_error,
                    &theme,
                ));
            }
        }
        card = card.child(block);
    }

    card.into_any_element()
}

fn generic_tool_body(
    summary: &str,
    preview: &str,
    eff_error: bool,
    show_details: bool,
    theme: &Theme,
) -> AnyElement {
    let mut inner = v_flex().w_full().px_3().py_2().gap_1();
    if !summary.is_empty() {
        inner = inner.child(
            div()
                .text_size(px(11.))
                .text_color(theme.muted_foreground)
                .whitespace_normal()
                .child(summary.to_string()),
        );
    }
    if !show_details && !preview.is_empty() {
        inner = inner.child(
            div()
                .text_size(px(11.))
                .whitespace_normal()
                .text_color(if eff_error {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(format!("{}{}", if eff_error { "✗ " } else { "" }, preview)),
        );
    }
    inner.into_any_element()
}

struct GrepMatch {
    file: String,
    line: String,
    text: String,
    context: bool,
}

fn grep_matches(result: Option<&str>) -> Vec<GrepMatch> {
    let Some(result) = result else {
        return vec![];
    };
    let mut matches = vec![];
    for line in result.lines() {
        if let Some(found) = parse_grep_line(line) {
            matches.push(found);
        }
    }
    matches
}

fn parse_grep_line(line: &str) -> Option<GrepMatch> {
    let bytes = line.as_bytes();
    for index in 1..bytes.len() {
        let delim = bytes[index];
        if delim != b':' && delim != b'-' {
            continue;
        }
        let number_start = index + 1;
        let mut number_end = number_start;
        while number_end < bytes.len() && bytes[number_end].is_ascii_digit() {
            number_end += 1;
        }
        if number_end == number_start {
            continue;
        }
        if bytes.get(number_end) != Some(&delim) {
            continue;
        }
        if bytes.get(number_end + 1) != Some(&b' ') {
            continue;
        }
        let file = line.get(..index)?.to_string();
        let number = line.get(number_start..number_end)?.to_string();
        let text = line.get(number_end + 2..)?.to_string();
        return Some(GrepMatch {
            file,
            line: number,
            text,
            context: delim == b'-',
        });
    }
    None
}

fn list_entries(result: Option<&str>) -> Vec<String> {
    let Some(result) = result else {
        return vec![];
    };
    result
        .lines()
        .map(|line| line.trim_end().to_string())
        .filter(|line| {
            !line.is_empty() && !(line.starts_with('[') && line.ends_with(']'))
        })
        .collect()
}

struct SubagentUsage {
    turns: Option<u64>,
    input: Option<u64>,
    output: Option<u64>,
    cost: Option<f64>,
}

struct SubagentItem {
    agent: String,
    task: String,
    final_output: String,
    error: String,
    failed: bool,
    step: Option<u64>,
    usage: Option<SubagentUsage>,
}

fn subagent_items(args: &Value, details: Option<&Value>) -> (String, Vec<SubagentItem>) {
    let parsed_args = parse_args(args);
    let args_record = as_record(&parsed_args);
    let details_record = details.and_then(as_record);
    let mode = details_record
        .map(|record| str_field(record, "mode"))
        .filter(|mode| !mode.is_empty())
        .unwrap_or_else(|| match args_record {
            Some(record) if record.get("tasks").map(Value::is_array).unwrap_or(false) => {
                "parallel".to_string()
            }
            Some(record) if record.get("chain").map(Value::is_array).unwrap_or(false) => {
                "chain".to_string()
            }
            _ => "single".to_string(),
        });
    let mut items = vec![];
    if let Some(results) = details_record
        .and_then(|record| record.get("results"))
        .and_then(Value::as_array)
    {
        for raw in results {
            let Some(result) = raw.as_object() else {
                continue;
            };
            let stop = str_field(result, "stopReason");
            let exit_code = result.get("exitCode").and_then(Value::as_i64).unwrap_or(0);
            let error = str_field(result, "errorMessage");
            let usage = result
                .get("usage")
                .and_then(Value::as_object)
                .map(|usage| SubagentUsage {
                    turns: usage.get("turns").and_then(Value::as_u64),
                    input: usage.get("input").and_then(Value::as_u64),
                    output: usage.get("output").and_then(Value::as_u64),
                    cost: usage.get("cost").and_then(Value::as_f64),
                });
            let failed =
                exit_code != 0 || !error.is_empty() || stop == "error" || stop == "aborted";
            items.push(SubagentItem {
                agent: str_field(result, "agent"),
                task: str_field(result, "task"),
                final_output: final_assistant_text(result.get("messages")),
                error,
                failed,
                step: result.get("step").and_then(Value::as_u64),
                usage,
            });
        }
    }
    if items.is_empty() {
        let steps: Vec<Value> = match mode.as_str() {
            "parallel" => args_record
                .and_then(|record| record.get("tasks"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            "chain" => args_record
                .and_then(|record| record.get("chain"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            _ => vec![parsed_args.clone()],
        };
        for raw in steps {
            let Some(step) = raw.as_object() else {
                continue;
            };
            items.push(SubagentItem {
                agent: str_field(step, "agent"),
                task: str_field(step, "task"),
                final_output: String::new(),
                error: String::new(),
                failed: false,
                step: None,
                usage: None,
            });
        }
    }
    (mode, items)
}

fn format_usage(usage: &SubagentUsage) -> String {
    let mut parts: Vec<String> = vec![];
    if let Some(turns) = usage.turns {
        parts.push(tf("tool.turns", &[("count", turns.to_string())]));
    }
    if usage.input.is_some() || usage.output.is_some() {
        parts.push(format!(
            "↑{} ↓{}",
            usage.input.unwrap_or(0),
            usage.output.unwrap_or(0)
        ));
    }
    if let Some(cost) = usage.cost {
        parts.push(format!("${cost:.2}"));
    }
    parts.join(" · ")
}

struct WebFetchInfo {
    title: String,
    content: String,
    links: Vec<String>,
}

fn web_fetch_info(details: Option<&Value>) -> WebFetchInfo {
    let record = details.and_then(as_record);
    WebFetchInfo {
        title: record.map(|record| str_field(record, "title")).unwrap_or_default(),
        content: record
            .map(|record| str_field(record, "content"))
            .unwrap_or_default(),
        links: record
            .and_then(|record| record.get("links"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn web_search_items(details: &Value) -> Option<Vec<(String, String, String)>> {
    let results = details.get("results")?.as_array()?;
    Some(
        results
            .iter()
            .take(20)
            .filter_map(|item| {
                let record = item.as_object()?;
                let url = {
                    let value = str_field(record, "url");
                    if value.is_empty() {
                        str_field(record, "link")
                    } else {
                        value
                    }
                };
                let title = {
                    let value = str_field(record, "title");
                    let value = if value.is_empty() {
                        str_field(record, "name")
                    } else {
                        value
                    };
                    if value.is_empty() {
                        url.clone()
                    } else {
                        value
                    }
                };
                let snippet = {
                    let value = str_field(record, "content");
                    let value = if value.is_empty() {
                        str_field(record, "summary")
                    } else {
                        value
                    };
                    let value = if value.is_empty() {
                        str_field(record, "snippet")
                    } else {
                        value
                    };
                    if value.is_empty() {
                        str_field(record, "description")
                    } else {
                        value
                    }
                };
                Some((title, url, snippet))
            })
            .collect(),
    )
}

fn final_assistant_text(messages: Option<&Value>) -> String {
    let Some(messages) = messages.and_then(Value::as_array) else {
        return String::new();
    };
    for message in messages.iter().rev() {
        if message.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        match message.get("content") {
            Some(Value::String(text)) => return text.clone(),
            Some(Value::Array(blocks)) => {
                let text: String = blocks
                    .iter()
                    .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .collect();
                if !text.is_empty() {
                    return text;
                }
            }
            _ => {}
        }
    }
    String::new()
}

pub fn render_image(
    chat: &mut ChatView,
    image: &ImageBlock,
    max_height: f32,
    key: &str,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    let source = chat.image_source(image, cx)?;
    let theme = cx.theme().clone();
    let preview = source.clone();
    let preview_theme = theme.clone();
    Some(
        div()
            .id(SharedString::from(format!("msg-image-{key}")))
            .my_1()
            .cursor_pointer()
            .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                let source = preview.clone();
                let theme = preview_theme.clone();
                window.open_dialog(cx, move |dialog, _window, _cx| {
                    dialog
                        .title(t("tool.viewImage"))
                        .w(px(920.))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .child(
                                    img(source.clone())
                                        .max_h(px(640.))
                                        .max_w(px(860.))
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(theme.border),
                                ),
                        )
                });
            })
            .child(
                img(source)
                    .max_h(px(max_height))
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border),
            )
            .into_any_element(),
    )
}

pub fn resolve_image_source(
    cache: &mut std::collections::HashMap<String, Arc<gpui::Image>>,
    image: &ImageBlock,
) -> Option<ImageSource> {
    if let Some(path) = image.path.as_ref().filter(|path| !path.is_empty()) {
        return Some(ImageSource::from(std::path::PathBuf::from(path)));
    }
    let data = image.data.as_deref()?;
    let mime = image.mime_type.as_deref().unwrap_or("image/png");
    let format = ImageFormat::from_mime_type(mime).unwrap_or(ImageFormat::Png);
    let key = format!(
        "{}:{}:{:x}",
        mime,
        data.len(),
        data.chars().take(64).collect::<String>().len()
    );
    if let Some(cached) = cache.get(&key) {
        return Some(ImageSource::Image(cached.clone()));
    }
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    let decoded = Arc::new(gpui::Image::from_bytes(format, bytes));
    cache.insert(key, decoded.clone());
    Some(ImageSource::Image(decoded))
}

//! Transcript rendering: message bubbles, markdown text, thinking blocks and
//! tool-call cards. Rendering is driven from [`crate::ui::chat::ChatView`].

use std::borrow::Cow;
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
use sha2::{Digest as _, Sha256};

use crate::chat_model::{
    assistant_rows, run_last_thinking, run_summary, Attachment, Block, DisplayMessage, ImageBlock,
    MsgRow, Role, RunGoing, RunStep, ToolCallBlock, ToolStatus,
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

fn parse_args(args: &Value) -> Cow<'_, Value> {
    if let Some(text) = args.as_str() {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            return Cow::Owned(parsed);
        }
    }
    Cow::Borrowed(args)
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

fn summarize_parsed(name: &str, parsed: &Value) -> String {
    let Some(record) = as_record(parsed) else {
        return match parsed {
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
        "web_search" => {
            let query = str_field(record, "query");
            if query.is_empty() {
                str_field(record, "q")
            } else {
                query
            }
        }
        "web_fetch" => {
            let url = str_field(record, "url");
            if url.is_empty() {
                str_field(record, "uri")
            } else {
                url
            }
        }
        _ => record
            .iter()
            .find_map(|(key, value)| {
                matches!(
                    key.as_str(),
                    "description" | "prompt" | "query" | "url" | "path" | "name" | "title"
                )
                .then(|| value.as_str())
                .flatten()
                .filter(|text| !text.is_empty())
                .map(str::to_string)
            })
            .unwrap_or_else(|| parsed.to_string()),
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

fn file_path(parsed: &Value) -> String {
    let Some(record) = as_record(parsed) else {
        return String::new();
    };
    let path = str_field(record, "path");
    if path.is_empty() {
        str_field(record, "file_path")
    } else {
        path
    }
}

fn diff_for(name: &str, parsed: &Value, details: Option<&Value>) -> (String, bool) {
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
        let Some(content) = as_record(parsed)
            .and_then(|record| record.get("content"))
            .and_then(Value::as_str)
            .filter(|content| !content.is_empty())
        else {
            return (String::new(), false);
        };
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
    detail: u8,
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
            let live = streaming && is_last_assistant;
            if detail >= 4 {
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
                            if thinking.is_empty() && !block_streaming {
                                None
                            } else {
                                Some(render_thinking(
                                    chat,
                                    &key,
                                    thinking,
                                    block_streaming,
                                    cx,
                                ))
                            }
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
                if msg.blocks.is_empty() && msg.error_message.is_none() && live {
                    body = body.child(
                        h_flex()
                            .py_1()
                            .child(div().w(px(3.)).h(px(16.)).rounded_full().bg(theme.primary)),
                    );
                }
            } else {
                let rows = assistant_rows(msg, live);
                let row_count = rows.len();
                for (index, row) in rows.into_iter().enumerate() {
                    let key = format!("{}-r{index}", msg.id);
                    let last_row = index + 1 == row_count;
                    match row {
                        MsgRow::Answer(text) => {
                            body = body.child(render_markdown(&key, text, cx));
                        }
                        MsgRow::Run(steps) => {
                            let row_live = live && last_row;
                            if detail >= 3 {
                                let mut pending: Vec<RunStep> = Vec::new();
                                let mut part = 0usize;
                                for (step_index, step) in steps.iter().copied().enumerate() {
                                    match step {
                                        RunStep::Thinking(text) => {
                                            if !pending.is_empty() {
                                                body = body.child(render_run(
                                                    chat,
                                                    &format!("{key}-{part}"),
                                                    &pending,
                                                    row_live,
                                                    detail,
                                                    cx,
                                                ));
                                                part += 1;
                                                pending.clear();
                                            }
                                            let thinking_live =
                                                row_live && step_index + 1 == steps.len();
                                            body = body.child(render_thinking(
                                                chat,
                                                &format!("{key}-t{step_index}"),
                                                text,
                                                thinking_live,
                                                cx,
                                            ));
                                        }
                                        other => pending.push(other),
                                    }
                                }
                                if !pending.is_empty() {
                                    body = body.child(render_run(
                                        chat,
                                        &format!("{key}-{part}"),
                                        &pending,
                                        row_live,
                                        detail,
                                        cx,
                                    ));
                                }
                            } else {
                                body = body.child(render_run(chat, &key, &steps, row_live, detail, cx));
                            }
                        }
                    }
                }
                if msg.blocks.is_empty() && msg.error_message.is_none() && live {
                    body = body.child(render_run(chat, &format!("{}-r0", msg.id), &[], true, detail, cx));
                }
            }
            if let Some(error) = msg.error_message.clone() {
                let mut error_card = v_flex()
                    .mt_2()
                    .px_4()
                    .py_3()
                    .gap_2()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.danger.opacity(0.3))
                    .bg(theme.danger.opacity(0.06))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_start()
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
                if is_last_assistant && !streaming {
                    error_card = error_card.child(
                        h_flex().child(
                            Button::new(SharedString::from(format!("continue-{}", msg.id)))
                                .small()
                                .label(t("chat.continue"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.continue_run(cx);
                                })),
                        ),
                    );
                }
                body = body.child(error_card);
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

fn markdown_view(key: &str, text: &str, color: Hsla, _cx: &mut gpui::App) -> AnyElement {
    div()
        .w_full()
        .text_color(color)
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

pub fn render_markdown(key: &str, text: &str, cx: &mut gpui::App) -> AnyElement {
    let color = cx.theme().foreground;
    markdown_view(key, text, color, cx)
}

fn dot(theme: &Theme) -> AnyElement {
    div()
        .size(px(2.))
        .flex_shrink_0()
        .rounded_full()
        .bg(theme.muted_foreground.opacity(0.45))
        .into_any_element()
}

fn thinking_first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_string()
}

fn latest_paragraph_first_line(text: &str) -> String {
    let mut summary = String::new();
    let mut first = String::new();
    let mut in_paragraph = false;
    let mut has_more = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if in_paragraph && !first.is_empty() {
                summary = std::mem::take(&mut first);
            }
            in_paragraph = false;
            has_more = false;
            first.clear();
            continue;
        }
        if in_paragraph {
            has_more = true;
        } else {
            in_paragraph = true;
            has_more = false;
            first = trimmed.to_string();
        }
    }
    if in_paragraph && has_more && !first.is_empty() {
        summary = first;
    }
    summary
}

fn thinking_summary(thinking: &str, streaming: bool) -> String {
    let raw = if streaming {
        latest_paragraph_first_line(thinking)
    } else {
        thinking_first_line(thinking)
    };
    ellipsize(raw.replace("**", "").trim(), 160)
}

fn summary_mono(name: &str) -> bool {
    matches!(
        name,
        "bash" | "read" | "edit" | "edit_diff" | "write" | "grep" | "find" | "ls" | "web_fetch"
    )
}

fn tool_surface(theme: &Theme) -> gpui::Div {
    v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary.opacity(0.5))
        .overflow_hidden()
}

fn result_output(key: &str, text: &str, error: bool, theme: &Theme, max_h: f32) -> AnyElement {
    div()
        .id(SharedString::from(format!("tool-output-{key}")))
        .w_full()
        .max_h(px(max_h))
        .overflow_y_scroll()
        .px_3()
        .py_2()
        .font_family(theme.mono_font_family.clone())
        .text_size(px(11.5))
        .line_height(px(18.))
        .whitespace_normal()
        .text_color(if error {
            theme.danger
        } else {
            theme.muted_foreground
        })
        .child(text.to_string())
        .into_any_element()
}

fn io_surface(
    key: &str,
    args_str: &str,
    result: Option<&str>,
    eff_error: bool,
    theme: &Theme,
) -> AnyElement {
    let mut panel = v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary.opacity(0.5))
        .overflow_hidden();
    if !args_str.is_empty() {
        panel = panel.child(
            v_flex()
                .w_full()
                .child(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground.opacity(0.75))
                        .child(t("tool.input")),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tool-args-{key}")))
                        .w_full()
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .px_3()
                        .pb_2()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.))
                        .line_height(px(18.))
                        .text_color(theme.muted_foreground)
                        .child(args_str.to_string()),
                ),
        );
    }
    if let Some(result) = result.filter(|text| !text.is_empty()) {
        if !args_str.is_empty() {
            panel = panel.child(div().w_full().h(px(1.)).bg(theme.border));
        }
        panel = panel.child(
            v_flex()
                .w_full()
                .child(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground.opacity(0.75))
                        .child(t("tool.output")),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tool-result-{key}")))
                        .w_full()
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .px_3()
                        .pb_2()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.))
                        .line_height(px(18.))
                        .text_color(if eff_error {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(result.to_string()),
                ),
        );
    }
    panel.into_any_element()
}

fn path_row(key: &str, path: &str, theme: &Theme, cx: &mut Context<ChatView>) -> AnyElement {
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

fn render_read_lines(
    key: &str,
    text: &str,
    start_line: usize,
    error: bool,
    theme: &Theme,
) -> AnyElement {
    let mut content = div()
        .id(SharedString::from(format!("read-scroll-{key}")))
        .w_full()
        .max_h(px(280.))
        .overflow_y_scroll()
        .py_1()
        .font_family(theme.mono_font_family.clone())
        .text_size(px(11.5))
        .line_height(px(18.));
    let mut line_number = start_line;
    let mut rendered = 0usize;
    let mut truncated = false;
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        let is_note = trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && (trimmed.contains("Use offset=")
                || trimmed.contains("more lines in file")
                || trimmed.contains("exceeds"));
        if is_note {
            content = content.child(
                div()
                    .w_full()
                    .px_3()
                    .pt_1()
                    .whitespace_normal()
                    .text_color(theme.muted_foreground.opacity(0.7))
                    .child(raw_line.to_string()),
            );
            continue;
        }
        if rendered >= 200 {
            truncated = true;
            break;
        }
        let number = line_number;
        line_number += 1;
        rendered += 1;
        content = content.child(
            h_flex()
                .w_full()
                .items_start()
                .child(
                    div()
                        .w(px(40.))
                        .flex_shrink_0()
                        .pr_2()
                        .text_right()
                        .text_color(theme.muted_foreground.opacity(0.45))
                        .child(number.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(if error {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(raw_line.to_string()),
                ),
        );
    }
    let mut col = v_flex().w_full().child(content);
    if truncated {
        col = col.child(
            div()
                .px_3()
                .py_1()
                .border_t_1()
                .border_color(theme.border)
                .text_size(px(10.))
                .text_color(theme.muted_foreground)
                .child(t("tool.truncated")),
        );
    }
    col.into_any_element()
}

pub(crate) fn render_diff(
    key: &str,
    diff: &str,
    truncated: bool,
    max_h: Option<f32>,
    theme: &Theme,
) -> AnyElement {
    let mut lines = div()
        .id(SharedString::from(format!("diff-scroll-{key}")))
        .w_full()
        .when_some(max_h, |el, height| {
            el.max_h(px(height)).overflow_y_scroll()
        })
        .py_1()
        .font_family(theme.mono_font_family.clone())
        .text_size(px(11.5))
        .line_height(px(18.));
    for line in diff.lines().take(600) {
        let raw: &str = line;
        let mut chars = line.chars();
        let marker = chars.next().unwrap_or(' ');
        let rest: String = chars.collect();
        let (kind, content_rest) = match marker {
            '+' => ("+", rest.as_str()),
            '-' => ("-", rest.as_str()),
            ' ' => (" ", rest.as_str()),
            // Header and hunk lines (`diff --git`, `index`, `@@`) keep their
            // first character.
            _ => ("", raw),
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
                        .w(px(40.))
                        .flex_shrink_0()
                        .text_right()
                        .pr_2()
                        .opacity(0.45)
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
                .text_size(px(10.))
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

fn render_thinking(
    chat: &mut ChatView,
    key: &str,
    thinking: &str,
    streaming: bool,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let toggle_key = format!("think:{key}");
    let expanded = chat.is_expanded(&toggle_key);
    let elapsed = chat.thinking_elapsed(&format!("think-time:{key}"), streaming, cx);
    let label = if streaming {
        t("thinking.thinking")
    } else {
        t("thinking.reasoning")
    };
    let summary = thinking_summary(thinking, streaming);
    let expandable = !thinking.is_empty();
    let mut header = h_flex()
        .id(SharedString::from(format!("thinking-toggle-{key}")))
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .mx(px(-8.))
        .px_2()
        .py_1()
        .rounded_lg();
    if expandable {
        header = header
            .cursor_pointer()
            .hover(|style| style.bg(theme.muted.opacity(0.5)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_expanded(toggle_key.clone(), cx);
            }));
    }
    header = header
        .child(
            Icon::new(IconName::Sparkles)
                .size(px(14.))
                .text_color(if streaming {
                    theme.primary
                } else {
                    theme.muted_foreground.opacity(0.9)
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground.opacity(0.85))
                .child(label),
        );
    if !summary.is_empty() {
        header = header.child(dot(&theme)).child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child(summary),
        );
    } else if thinking.is_empty() && streaming {
        header = header.child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child("···"),
        );
    } else {
        header = header.child(div().flex_1());
    }
    if let Some(seconds) = elapsed.filter(|seconds| *seconds > 0) {
        header = header.child(
            div()
                .flex_shrink_0()
                .text_size(px(11.))
                .text_color(theme.muted_foreground.opacity(0.8))
                .child(format!("{seconds}s")),
        );
    }
    if expandable {
        header = header.child(
            Icon::new(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.))
            .text_color(theme.muted_foreground.opacity(0.6)),
        );
    }
    let mut card = v_flex().w_full().child(header);
    if expanded && !thinking.is_empty() {
        card = card.child(
            div()
                .w_full()
                .pl(px(22.))
                .pr(px(1.))
                .pt(px(2.))
                .pb(px(2.))
                .text_size(px(13.))
                .line_height(px(20.))
                .child(markdown_view(
                    &format!("think-{key}"),
                    thinking,
                    theme.muted_foreground,
                    cx,
                )),
        );
    }
    card.into_any_element()
}

fn run_step_words(going: &RunGoing) -> String {
    match going {
        RunGoing::Thinking => t("run.thinking"),
        RunGoing::Note => t("run.writing"),
        RunGoing::Tool(name) => tool_title(name, None),
    }
}

fn render_run(
    chat: &mut ChatView,
    key: &str,
    steps: &[RunStep<'_>],
    live: bool,
    detail: u8,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let summary = run_summary(steps);
    let going = summary.going.clone().filter(|_| live);
    let running = going.is_some();
    let toggle_key = format!("run:{key}");
    let expanded = chat.is_expanded(&toggle_key);
    let expandable = detail >= 2 && !steps.is_empty();
    let elapsed = chat.tool_elapsed_label(&format!("run-time:{key}"), running, cx);

    let label = if running {
        going
            .as_ref()
            .map(run_step_words)
            .unwrap_or_else(|| t("run.working"))
    } else if summary.steps == 0 && summary.thinking > 0 {
        t("thinking.reasoning")
    } else {
        tf("run.steps", &[("count", summary.steps.to_string())])
    };
    let tool_words = summary
        .tools
        .iter()
        .map(|(name, count)| {
            let title = tool_title(name, None);
            if *count > 1 {
                format!("{title} ×{count}")
            } else {
                title
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let detail_words = match (&going, running) {
        (Some(RunGoing::Thinking), true) => run_last_thinking(steps)
            .map(|text| thinking_summary(text, true))
            .unwrap_or_default(),
        _ => tool_words,
    };

    let mut header = h_flex()
        .id(SharedString::from(format!("run-toggle-{key}")))
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .mx(px(-8.))
        .px_2()
        .py_1()
        .rounded_lg();
    if expandable {
        header = header
            .cursor_pointer()
            .hover(|style| style.bg(theme.muted.opacity(0.5)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_expanded(toggle_key.clone(), cx);
            }));
    }
    let mark: AnyElement = if running {
        h_flex()
            .w(px(14.))
            .justify_center()
            .child(Spinner::new().xsmall().color(theme.primary))
            .into_any_element()
    } else {
        h_flex()
            .w(px(14.))
            .justify_center()
            .child(dot(&theme))
            .into_any_element()
    };
    header = header
        .child(mark)
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if running {
                    theme.primary
                } else {
                    theme.foreground.opacity(0.8)
                })
                .child(label),
        );
    if !detail_words.is_empty() {
        header = header.child(dot(&theme)).child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child(detail_words),
        );
    } else {
        header = header.child(div().flex_1());
    }
    if summary.failed > 0 && !running {
        header = header.child(dot(&theme)).child(
            div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .text_color(theme.danger)
                .child(tf("run.failed", &[("count", summary.failed.to_string())])),
        );
    }
    if let Some(elapsed) = elapsed {
        header = header.child(
            div()
                .flex_shrink_0()
                .text_size(px(11.))
                .text_color(theme.muted_foreground.opacity(0.8))
                .child(elapsed),
        );
    }
    if expandable {
        header = header.child(
            Icon::new(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.))
            .text_color(theme.muted_foreground.opacity(0.6)),
        );
    }

    let mut card = v_flex().w_full().child(header);
    if expanded && expandable {
        let count = steps.len();
        let mut list = v_flex().w_full().pl(px(22.)).pb(px(2.)).gap_1();
        for (index, step) in steps.iter().enumerate() {
            let subkey = format!("{key}-s{index}");
            let step_live = live && index + 1 == count;
            let element = match step {
                RunStep::Note(text) => div()
                    .w_full()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(theme.muted_foreground)
                    .child(markdown_view(
                        &format!("note-{subkey}"),
                        text,
                        theme.muted_foreground,
                        cx,
                    ))
                    .into_any_element(),
                RunStep::Thinking(text) => render_thinking(chat, &subkey, text, step_live, cx),
                RunStep::Tool(call) => render_tool_card(chat, &subkey, call, cx),
                RunStep::Image(image) => {
                    let Some(element) = render_image(chat, image, 240., &subkey, cx) else {
                        continue;
                    };
                    element
                }
            };
            list = list.child(element);
        }
        card = card.child(list);
    }
    card.into_any_element()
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
    let args_record = as_record(parsed_args.as_ref());
    let file_path = file_path(parsed_args.as_ref());
    let result = call.result.as_deref().filter(|text| !text.is_empty());
    let eff_error = call.is_error || call.status == Some(ToolStatus::Error);
    let running = call.status == Some(ToolStatus::Running);
    let pending = call.status.is_none();
    let subagent_data = if name == "subagent" {
        Some(subagent_items(
            parsed_args.as_ref(),
            call.details.as_ref(),
            running || pending,
        ))
    } else {
        None
    };
    let subagent_mode = subagent_data.as_ref().map(|(mode, _)| mode.as_str());
    let title = tool_title(&name, subagent_mode);
    let mut summary = summarize_parsed(&name, parsed_args.as_ref());
    if name == "subagent" {
        if let Some((_, items)) = subagent_data.as_ref() {
            if let Some(first) = items.first().filter(|item| !item.task.is_empty()) {
                summary = ellipsize(&first.task, 160);
            }
        }
    }
    let diff_totals = match name.as_str() {
        "edit" | "edit_diff" => call
            .details
            .as_ref()
            .and_then(|details| details.get("diff"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(diff_stats),
        "write" => args_record
            .and_then(|record| record.get("content"))
            .and_then(Value::as_str)
            .filter(|content| !content.is_empty())
            .map(|content| (content.lines().take(400).count(), 0)),
        _ => None,
    };
    let timer_key = call.id.clone().unwrap_or_else(|| key.to_string());
    let elapsed = chat.tool_elapsed_label(&timer_key, running, cx);
    let card_key = format!("tool:{key}");
    let expanded = chat.is_expanded(&card_key);
    let has_args = match &call.arguments {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => true,
    };
    let has_io = has_args || result.is_some();
    let expandable = has_io || !call.images.is_empty() || !summary.is_empty();

    let icon_color = if eff_error {
        theme.danger
    } else if running {
        theme.primary
    } else {
        theme.muted_foreground
    };
    let group = SharedString::from(format!("tool-row-{key}"));
    let mut header = h_flex()
        .id(SharedString::from(format!("tool-toggle-{key}")))
        .group(group.clone())
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .mx(px(-8.))
        .px_2()
        .py_1()
        .rounded_lg();
    if expandable {
        let toggle_key = card_key.clone();
        header = header
            .cursor_pointer()
            .hover(|style| style.bg(theme.muted.opacity(0.5)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_expanded(toggle_key.clone(), cx);
            }));
    }
    header = header
        .child(
            Icon::new(tool_icon(&name))
                .size(px(14.))
                .text_color(icon_color),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground.opacity(0.85))
                .child(title),
        );
    if name == "subagent" {
        if let Some((_, items)) = subagent_data.as_ref() {
            if items.len() > 1 {
                header = header.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .child(format!("×{}", items.len())),
                );
            }
        }
    }
    if !summary.is_empty() {
        let summary_color = if eff_error {
            theme.danger
        } else {
            theme.muted_foreground
        };
        let summary_hover = if eff_error {
            theme.danger
        } else {
            theme.foreground.opacity(0.85)
        };
        header = header.child(dot(&theme)).child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(12.5))
                .when(
                    summary_mono(&name) || summary.starts_with('{'),
                    |el| el.font_family(theme.mono_font_family.clone()),
                )
                .text_color(summary_color)
                .group_hover(group.clone(), move |style| style.text_color(summary_hover))
                .child(summary.clone()),
        );
    } else {
        header = header.child(div().flex_1());
    }
    if let Some((additions, deletions)) = diff_totals {
        header = header.child(
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .font_family(theme.mono_font_family.clone())
                .text_size(px(10.5))
                .child(
                    div()
                        .text_color(theme.success.opacity(0.85))
                        .child(format!("+{additions}")),
                )
                .child(
                    div()
                        .text_color(theme.danger.opacity(0.85))
                        .child(format!("−{deletions}")),
                ),
        );
    }
    let mut meta = h_flex().flex_shrink_0().items_center().gap_1p5();
    if running {
        meta = meta.child(Spinner::new().xsmall().color(theme.primary));
    } else if pending {
        meta = meta
            .child(
                Icon::new(IconName::LoaderCircle)
                    .size(px(12.))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child(t("tool.pending")),
            );
    } else if eff_error {
        meta = meta
            .child(
                Icon::new(IconName::CircleX)
                    .size(px(12.))
                    .text_color(theme.danger),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.danger)
                    .child(t("tool.failed")),
            );
    }
    if let Some(elapsed) =
        elapsed.filter(|_| running || eff_error || call.status == Some(ToolStatus::Success))
    {
        meta = meta.child(
            div()
                .text_size(px(11.))
                .text_color(theme.muted_foreground.opacity(0.8))
                .child(elapsed),
        );
    }
    header = header.child(meta);
    if expandable {
        header = header.child(
            Icon::new(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.))
            .text_color(theme.muted_foreground.opacity(0.6)),
        );
    }

    let mut card = v_flex().w_full().child(header);

    if expanded && expandable {
        let mut body = v_flex()
            .w_full()
            .pl(px(22.))
            .pr(px(1.))
            .pt(px(4.))
            .pb(px(6.))
            .gap_2();

        if !call.images.is_empty() {
            let images: Vec<AnyElement> = call
                .images
                .iter()
                .enumerate()
                .filter_map(|(index, image)| {
                    render_image(chat, image, 180., &format!("{key}-img{index}"), cx)
                })
                .collect();
            if !images.is_empty() {
                body = body.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_2()
                        .items_start()
                        .children(images),
                );
            }
        }

        let surface: Option<AnyElement> = match name.as_str() {
            "bash" => {
                let mut inner = v_flex().w_full();
                if !summary.is_empty() {
                    let group = SharedString::from(format!("cmd-{key}"));
                    inner = inner.child(
                        h_flex()
                            .group(group.clone())
                            .w_full()
                            .items_start()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_size(px(12.5))
                                    .line_height(px(20.))
                                    .text_color(theme.success)
                                    .child("$"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_size(px(12.5))
                                    .line_height(px(20.))
                                    .text_color(theme.foreground)
                                    .whitespace_normal()
                                    .child(summary.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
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
                if let Some(result) = result {
                    if !summary.is_empty() {
                        inner = inner.child(div().w_full().h(px(1.)).bg(theme.border));
                    }
                    inner = inner.child(result_output(key, result, eff_error, &theme, 300.));
                }
                if summary.is_empty() && result.is_none() {
                    None
                } else {
                    Some(tool_surface(&theme).child(inner).into_any_element())
                }
            }
            "read" => {
                let start_line = args_record
                    .and_then(|record| record.get("offset"))
                    .and_then(Value::as_f64)
                    .filter(|value| *value >= 1.0)
                    .map(|value| value as usize)
                    .unwrap_or(1);
                let mut inner = v_flex().w_full();
                inner = inner.child(path_row(key, &file_path, &theme, cx));
                if let Some(result) = result {
                    inner =
                        inner.child(render_read_lines(key, result, start_line, eff_error, &theme));
                }
                Some(tool_surface(&theme).child(inner).into_any_element())
            }
            "grep" => {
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
                let matches = grep_matches(result);
                let match_count = matches.iter().filter(|item| !item.context).count();
                let mut inner = v_flex().w_full();
                let mut head = h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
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
                inner = inner.child(head);
                if !matches.is_empty() {
                    let mut rows = v_flex().w_full().py_1();
                    for (index, item) in matches.iter().take(12).enumerate() {
                        let open_path = item.file.clone();
                        let row = h_flex()
                            .id(SharedString::from(format!("grep-{key}-{index}")))
                            .w_full()
                            .px_3()
                            .py_0p5()
                            .gap_2()
                            .items_baseline()
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.muted.opacity(0.55)))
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
                    if matches.len() > 12 {
                        rows = rows.child(
                            div()
                                .px_3()
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child("…"),
                        );
                    }
                    inner = inner.child(rows);
                } else if let Some(result) = result {
                    inner = inner.child(result_output(key, result, eff_error, &theme, 240.));
                }
                Some(tool_surface(&theme).child(inner).into_any_element())
            }
            "find" | "ls" => {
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
                let entries = list_entries(result);
                let mut inner = v_flex().w_full();
                let mut head = h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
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
                            .child(tf(
                                "tool.entries",
                                &[("count", entries.len().to_string())],
                            )),
                    );
                }
                inner = inner.child(head);
                if !entries.is_empty() {
                    let mut list = v_flex().w_full().py_1();
                    for entry in entries.iter().take(16) {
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
                    if entries.len() > 16 {
                        list = list.child(
                            div()
                                .px_3()
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child("…"),
                        );
                    }
                    inner = inner.child(list);
                } else if let Some(result) = result {
                    inner = inner.child(result_output(key, result, eff_error, &theme, 240.));
                }
                Some(tool_surface(&theme).child(inner).into_any_element())
            }
            "edit" | "edit_diff" | "write" => {
                let mut inner = v_flex().w_full();
                let (diff_text, truncated) =
                    diff_for(&name, parsed_args.as_ref(), call.details.as_ref());
                if !diff_text.is_empty() {
                    inner = inner
                        .child(path_row(key, &file_path, &theme, cx))
                        .child(render_diff(key, &diff_text, truncated, Some(300.), &theme));
                    Some(tool_surface(&theme).child(inner).into_any_element())
                } else if !file_path.is_empty() || result.is_some() {
                    if !file_path.is_empty() {
                        inner = inner.child(path_row(key, &file_path, &theme, cx));
                    }
                    if let Some(result) = result {
                        inner = inner.child(result_output(key, result, eff_error, &theme, 260.));
                    }
                    Some(tool_surface(&theme).child(inner).into_any_element())
                } else {
                    None
                }
            }
            "web_search" => {
                let query = args_record
                    .map(|record| str_field(record, "query"))
                    .unwrap_or_default();
                let items = call
                    .details
                    .as_ref()
                    .and_then(web_search_items)
                    .unwrap_or_default();
                let has_items = !items.is_empty();
                let item_count = items.len();
                let mut inner = v_flex().w_full();
                if !query.is_empty() {
                    inner = inner.child(
                        h_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .items_baseline()
                            .gap_2()
                            .when(has_items, |el| {
                                el.border_b_1().border_color(theme.border)
                            })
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
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .whitespace_normal()
                                    .child(query.clone()),
                            )
                            .when(has_items, |el| {
                                el.child(
                                    div()
                                        .ml_auto()
                                        .flex_shrink_0()
                                        .text_size(px(10.))
                                        .text_color(theme.muted_foreground)
                                        .child(tf(
                                            "tool.results",
                                            &[("count", item_count.to_string())],
                                        )),
                                )
                            }),
                    );
                }
                if has_items {
                    let mut list = v_flex().w_full().gap_1().px_3().py_2();
                    for (index, (item_title, url, snippet)) in
                        items.into_iter().take(5).enumerate()
                    {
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
                                        .hover(|style| style.bg(theme.muted.opacity(0.55)))
                                        .on_click(cx.listener(
                                            move |_this, _: &ClickEvent, _, cx| {
                                                if !open_url.is_empty() {
                                                    cx.open_url(&open_url);
                                                }
                                            },
                                        ))
                                })
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(item_title),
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
                                            .child(ellipsize(&snippet, 280)),
                                    )
                                }),
                        );
                    }
                    inner = inner.child(list);
                } else if let Some(result) = result {
                    inner = inner.child(result_output(key, result, eff_error, &theme, 240.));
                }
                if query.is_empty() && !has_items && result.is_none() {
                    None
                } else {
                    Some(tool_surface(&theme).child(inner).into_any_element())
                }
            }
            "web_fetch" => {
                let url = args_record
                    .map(|record| str_field(record, "url"))
                    .unwrap_or_default();
                let info = web_fetch_info(call.details.as_ref());
                let mut inner = v_flex().w_full();
                if !url.is_empty() {
                    let open_url = url.clone();
                    let mut row = h_flex().w_full().px_3().py_2().gap_2().items_center();
                    if !info.title.is_empty() || !info.content.is_empty() {
                        row = row.border_b_1().border_color(theme.border);
                    }
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("web-fetch-url-{key}")))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(11.))
                            .text_color(theme.primary)
                            .cursor_pointer()
                            .on_click(cx.listener(move |_this, _: &ClickEvent, _, cx| {
                                cx.open_url(&open_url);
                            }))
                            .child(url.clone()),
                    );
                    inner = inner.child(row);
                }
                if !info.title.is_empty() {
                    inner = inner.child(
                        div()
                            .px_3()
                            .pt_2()
                            .pb_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .whitespace_normal()
                            .child(info.title.clone()),
                    );
                }
                if !info.content.is_empty() {
                    inner = inner.child(
                        div()
                            .id(SharedString::from(format!("web-content-{key}")))
                            .w_full()
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .px_3()
                            .pb_2()
                            .text_size(px(11.5))
                            .line_height(px(19.))
                            .text_color(theme.muted_foreground)
                            .whitespace_normal()
                            .child(ellipsize(&info.content, 1600)),
                    );
                }
                if !info.links.is_empty() {
                    inner = inner.child(
                        div()
                            .px_3()
                            .pb_2()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(tf(
                                "tool.linksFound",
                                &[("count", info.links.len().to_string())],
                            )),
                    );
                }
                if let Some(result) = result {
                    if info.content.is_empty() {
                        inner = inner.child(result_output(key, result, eff_error, &theme, 220.));
                    }
                }
                if url.is_empty()
                    && info.title.is_empty()
                    && info.content.is_empty()
                    && info.links.is_empty()
                    && result.is_none()
                {
                    None
                } else {
                    Some(tool_surface(&theme).child(inner).into_any_element())
                }
            }
            "subagent" => {
                let mode = subagent_mode.unwrap_or("single");
                let items = subagent_data
                    .as_ref()
                    .map(|(_, items)| items.as_slice())
                    .unwrap_or(&[]);
                let mut inner = v_flex().w_full().px_3().py_2().gap_2();
                if items.is_empty() {
                    inner = inner.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(t("tool.noDetails")),
                    );
                }
                let active_index = if running && matches!(mode, "single" | "chain") {
                    items.len().checked_sub(1)
                } else {
                    None
                };
                for (index, item) in items.iter().enumerate() {
                    let item_running = item.running || active_index == Some(index);
                    let failed = item.failed || (eff_error && index + 1 == items.len());
                    let mut status_el = h_flex().flex_shrink_0().pt(px(2.));
                    if item_running {
                        status_el = status_el.child(Spinner::new().xsmall().color(theme.primary));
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
                    let mut item_col = v_flex().min_w_0().flex_1().gap_1();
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
                                .text_size(px(11.5))
                                .text_color(theme.foreground.opacity(0.85))
                                .whitespace_normal()
                                .child(item.task.clone()),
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
                    let live_lines = if item_running {
                        subagent_lines(&item.transcript)
                    } else {
                        Vec::new()
                    };
                    if !live_lines.is_empty() {
                        // Running subagents stream their own steps: keep the
                        // tail visible so the card shows what the child is doing
                        // instead of only the last finished answer.
                        let mut log = v_flex()
                            .id(SharedString::from(format!("subagent-live-{key}-{index}")))
                            .w_full()
                            .max_h(px(176.))
                            .overflow_y_scroll()
                            .gap_1()
                            .pt_1();
                        for line in live_lines {
                            let row = match line.kind {
                                SubagentLineKind::Assistant => div()
                                    .w_full()
                                    .text_size(px(11.))
                                    .line_height(px(17.))
                                    .text_color(theme.muted_foreground)
                                    .whitespace_normal()
                                    .child(crate::ui::ellipsize(&line.text, 600)),
                                SubagentLineKind::ToolCall => div()
                                    .w_full()
                                    .truncate()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_size(px(10.5))
                                    .text_color(theme.foreground.opacity(0.6))
                                    .child(format!("→ {}", line.text)),
                                SubagentLineKind::ToolResult => div()
                                    .w_full()
                                    .text_size(px(10.5))
                                    .line_height(px(16.))
                                    .text_color(theme.muted_foreground.opacity(0.75))
                                    .whitespace_normal()
                                    .child(crate::ui::ellipsize(&line.text, 260)),
                            };
                            log = log.child(row);
                        }
                        item_col = item_col.child(log);
                    } else if !item.final_output.is_empty() {
                        item_col = item_col.child(
                            div()
                                .id(SharedString::from(format!("subagent-out-{key}-{index}")))
                                .w_full()
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                .text_size(px(11.))
                                .line_height(px(18.))
                                .whitespace_normal()
                                .text_color(theme.muted_foreground)
                                .child(item.final_output.clone()),
                        );
                    }
                    if let Some(usage) = item.usage.as_ref() {
                        let line = format_usage(usage);
                        if !line.is_empty() {
                            item_col = item_col.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground.opacity(0.8))
                                    .child(line),
                            );
                        }
                    }
                    let row = h_flex()
                        .w_full()
                        .items_start()
                        .gap_2()
                        .when(index > 0, |el| {
                            el.border_t_1().border_color(theme.border).pt_2()
                        })
                        .child(status_el)
                        .child(item_col);
                    inner = inner.child(row);
                }
                Some(tool_surface(&theme).child(inner).into_any_element())
            }
            _ => {
                if has_io {
                    let args_str = args_json(&call.arguments);
                    Some(io_surface(key, &args_str, result, eff_error, &theme))
                } else {
                    None
                }
            }
        };

        if let Some(surface) = surface {
            body = body.child(surface);
        }
        card = card.child(body);
    }
    card.into_any_element()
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
    running: bool,
    step: Option<u64>,
    usage: Option<SubagentUsage>,
    transcript: Vec<Value>,
}

fn subagent_items(
    parsed_args: &Value,
    details: Option<&Value>,
    call_active: bool,
) -> (String, Vec<SubagentItem>) {
    let args_record = as_record(parsed_args);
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
            let running = call_active && subagent_result_running(exit_code, &stop);
            let failed = !running
                && (exit_code != 0 || !error.is_empty() || stop == "error" || stop == "aborted");
            items.push(SubagentItem {
                agent: str_field(result, "agent"),
                task: str_field(result, "task"),
                final_output: final_assistant_text(result.get("messages")),
                error,
                failed,
                running,
                step: result.get("step").and_then(Value::as_u64),
                usage,
                transcript: result
                    .get("messages")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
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
                running: call_active,
                step: None,
                usage: None,
                transcript: Vec::new(),
            });
        }
    }
    (mode, items)
}

/// Whether one `details.results[]` entry is still running: `exitCode = -1` is
/// the upstream placeholder, and a live progress snapshot keeps the last
/// assistant step's non-terminal reason (`toolUse`) until the final answer.
pub(crate) fn subagent_result_running(exit_code: i64, stop: &str) -> bool {
    exit_code == -1 || matches!(stop, "" | "toolUse" | "pending")
}

/// One row of a subagent's compact live transcript.
pub(crate) struct SubagentLine {
    pub kind: SubagentLineKind,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubagentLineKind {
    Assistant,
    ToolCall,
    ToolResult,
}

/// Compact transcript entries (`details.results[].messages`) → renderable rows.
pub(crate) fn subagent_lines(messages: &[Value]) -> Vec<SubagentLine> {
    let mut lines = Vec::new();
    for message in messages {
        match message.get("role").and_then(Value::as_str) {
            Some("assistant") => {
                let Some(blocks) = message.get("content").and_then(Value::as_array) else {
                    continue;
                };
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            let text = block
                                .get("text")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .unwrap_or("");
                            if !text.is_empty() {
                                lines.push(SubagentLine {
                                    kind: SubagentLineKind::Assistant,
                                    text: text.to_string(),
                                });
                            }
                        }
                        Some("toolCall") => {
                            if let Some(text) = subagent_tool_line(block) {
                                lines.push(SubagentLine {
                                    kind: SubagentLineKind::ToolCall,
                                    text,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some("toolResult") => {
                let text = match message.get("content") {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Array(blocks)) => blocks
                        .iter()
                        .filter_map(|block| block.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => String::new(),
                };
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                let tool = message
                    .get("toolName")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                lines.push(SubagentLine {
                    kind: SubagentLineKind::ToolResult,
                    text: if tool.is_empty() {
                        text.to_string()
                    } else {
                        format!("{tool}: {text}")
                    },
                });
            }
            _ => {}
        }
    }
    lines
}

/// `→ name summary` for one toolCall block.
pub(crate) fn subagent_tool_line(block: &Value) -> Option<String> {
    let name = block.get("name").and_then(Value::as_str)?;
    let summary = block
        .get("arguments")
        .map(|args| summarize_parsed(name, args))
        .unwrap_or_default();
    Some(if summary.is_empty() {
        name.to_string()
    } else {
        format!("{name} {summary}")
    })
}

/// Whether a compact transcript carries process steps beyond a single final
/// assistant answer (used to decide between a transcript and plain output).
pub(crate) fn has_subagent_steps(messages: &[Value]) -> bool {
    if messages.len() > 1 {
        return true;
    }
    messages.iter().any(|message| {
        message.get("role").and_then(Value::as_str) == Some("toolResult")
            || message
                .get("content")
                .and_then(Value::as_array)
                .map(|blocks| {
                    blocks
                        .iter()
                        .any(|block| block.get("type").and_then(Value::as_str) == Some("toolCall"))
                })
                .unwrap_or(false)
    })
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
    let mut hasher = Sha256::new();
    hasher.update(mime.as_bytes());
    hasher.update([0]);
    hasher.update(data.as_bytes());
    let key = format!("{:x}", hasher.finalize());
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

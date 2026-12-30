//! Agent event serialization and display transcript building.

use crate::state::attachments::split_attachment_wrapper;
use crate::state::image_cache;
use pi_agent_core::pi_ai_types::{ContentBlock, StopReason};
use pi_agent_core::types::AgentMessage;
use pi_coding_agent::core::agent_session::AgentSessionEvent;
use serde_json::json;
use std::collections::HashMap;

/// A tool result as the transcript renders it: flattened text, terminal state,
/// tool-specific details and any inline images the tool produced.
#[derive(Debug, Clone)]
struct ToolResultEntry {
    text: String,
    is_error: bool,
    details: serde_json::Value,
    images: Vec<serde_json::Value>,
}

/// Serialize an AgentSessionEvent that the app actually consumes into a
/// (type, data) pair. Events nothing reads return `None` so their (often
/// large) payloads are never cloned into JSON.
pub fn serialize_session_event(
    event: &AgentSessionEvent,
) -> Option<(String, serde_json::Value)> {
    let pair = match event {
        AgentSessionEvent::AgentStart => ("agent_start".into(), json!({})),
        AgentSessionEvent::AgentEnd { will_retry, .. } => (
            "agent_end".into(),
            json!({ "will_retry": will_retry }),
        ),
        AgentSessionEvent::MessageStart { message } => {
            ("message_start".into(), json!({"message": message}))
        }
        AgentSessionEvent::MessageUpdate {
            assistant_message_event,
            ..
        } => {
            // Split the assistant streaming event into granular deltas instead
            // of shipping the full partial snapshot on every update. The
            // session-level message_start / message_end events still carry the
            // complete message (self-healing anchors); these deltas drive
            // smooth incremental rendering.
            use pi_ai::types::AssistantMessageEvent;
            match assistant_message_event {
                AssistantMessageEvent::TextDelta {
                    content_index,
                    delta,
                    ..
                } => (
                    "text_delta".into(),
                    json!({ "contentIndex": content_index, "delta": delta }),
                ),
                AssistantMessageEvent::ThinkingDelta {
                    content_index,
                    delta,
                    ..
                } => (
                    "thinking_delta".into(),
                    json!({ "contentIndex": content_index, "delta": delta }),
                ),
                AssistantMessageEvent::ToolCallStart {
                    content_index,
                    partial,
                } => (
                    "toolcall_start".into(),
                    json!({ "contentIndex": content_index, "partial": partial }),
                ),
                AssistantMessageEvent::ToolCallDelta {
                    content_index,
                    delta,
                    ..
                } => (
                    "toolcall_delta".into(),
                    json!({ "contentIndex": content_index, "delta": delta }),
                ),
                AssistantMessageEvent::ToolCallEnd {
                    content_index,
                    tool_call,
                    ..
                } => (
                    "toolcall_end".into(),
                    json!({ "contentIndex": content_index, "toolCall": tool_call }),
                ),
                AssistantMessageEvent::Done { message, .. } => {
                    ("message_done".into(), json!({ "message": message }))
                }
                // Start / TextStart / TextEnd / ThinkingStart / ThinkingEnd
                // carry the full partial — message_start/message_end anchor the
                // message and the deltas carry the content, so these are no-ops.
                _ => return None,
            }
        }
        AgentSessionEvent::MessageEnd { message } => {
            ("message_end".into(), json!({"message": message}))
        }
        AgentSessionEvent::ToolExecutionStart {
            tool_call_id,
            tool_name,
            ..
        } => (
            "tool_execution_start".into(),
            json!({"tool_call_id": tool_call_id, "tool_name": tool_name}),
        ),
        AgentSessionEvent::ToolExecutionUpdate {
            tool_call_id,
            tool_name,
            partial_result,
            ..
        } => {
            let mut partial = partial_result.clone();
            if tool_name == "subagent" {
                if let Some(details) = partial.get_mut("details") {
                    shrink_subagent_details(details);
                }
            }
            (
                "tool_execution_update".into(),
                json!({"tool_call_id": tool_call_id, "tool_name": tool_name, "partial_result": partial}),
            )
        }
        AgentSessionEvent::ToolExecutionEnd {
            tool_call_id,
            tool_name,
            result,
            is_error,
        } => {
            let mut result = result.clone();
            image_cache::spill_content(&mut result);
            if tool_name == "subagent" {
                if let Some(details) = result.get_mut("details") {
                    shrink_subagent_details(details);
                }
            }
            (
                "tool_execution_end".into(),
                json!({"tool_call_id": tool_call_id, "tool_name": tool_name, "result": result, "is_error": is_error}),
            )
        }
        AgentSessionEvent::QueueUpdate {
            steering,
            follow_up,
            steering_items,
            follow_up_items,
        } => (
            "queue_update".into(),
            json!({
                "steering": steering,
                "follow_up": follow_up,
                // pi-rs 1.87.26: each queued item carries a stable id the UI
                // withdraws it by (`withdraw_queued`).
                "steeringItems": steering_items
                    .iter()
                    .map(|item| json!({"id": item.id, "text": item.text}))
                    .collect::<Vec<_>>(),
                "followUpItems": follow_up_items
                    .iter()
                    .map(|item| json!({"id": item.id, "text": item.text}))
                    .collect::<Vec<_>>(),
            }),
        ),
        AgentSessionEvent::AutoRetryStart {
            attempt,
            max_attempts,
            delay_ms,
            error_message,
        } => (
            "auto_retry_start".into(),
            json!({"attempt": attempt, "max_attempts": max_attempts, "delay_ms": delay_ms, "error_message": error_message}),
        ),
        AgentSessionEvent::AutoRetryEnd {
            success,
            attempt,
            final_error,
        } => (
            "auto_retry_end".into(),
            json!({"success": success, "attempt": attempt, "final_error": final_error}),
        ),
        _ => return None,
    };
    Some(pair)
}

/// Keep only the last assistant message that carries text in every subagent
/// result: the UI reads nothing else out of `messages`, while the full nested
/// conversation can be megabytes per tool call.
fn shrink_subagent_details(details: &mut serde_json::Value) {
    let Some(results) = details
        .get_mut("results")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return;
    };
    for result in results {
        let Some(messages) = result
            .get_mut("messages")
            .and_then(serde_json::Value::as_array_mut)
        else {
            continue;
        };
        let keep = messages.iter().rposition(|message| {
            if message.get("role").and_then(serde_json::Value::as_str) != Some("assistant") {
                return false;
            }
            match message.get("content") {
                Some(serde_json::Value::String(text)) => !text.is_empty(),
                Some(serde_json::Value::Array(blocks)) => blocks.iter().any(|block| {
                    block.get("type").and_then(serde_json::Value::as_str) == Some("text")
                        && block
                            .get("text")
                            .and_then(serde_json::Value::as_str)
                            .map_or(false, |text| !text.is_empty())
                }),
                _ => false,
            }
        });
        match keep {
            Some(index) => {
                let last = messages[index].clone();
                messages.clear();
                messages.push(last);
            }
            None => messages.clear(),
        }
    }
}

/// Build a display transcript from agent messages, preserving structured
/// content blocks (text/thinking/toolCall) instead of flattening to plain
/// text. Tool results are merged onto their corresponding toolCall blocks so
/// the frontend can render `ToolCallCard` with `status`/`result`/`isError`
/// both after a turn completes and on session reload.
pub fn build_display_transcript(msgs: &[AgentMessage]) -> Vec<serde_json::Value> {
    build_display_transcript_inner(msgs, None)
}

/// Result text shown for a tool call whose run died before it finished.
pub const INTERRUPTED_TOOL_MESSAGE: &str =
    "Run interrupted (timeout or crash): this tool call never returned a result.";

/// Result text shown for a tool call the user stopped before it returned.
pub const STOPPED_TOOL_MESSAGE: &str = "Stopped before this tool call returned a result.";

/// Same as [`build_display_transcript`], but tool calls that never produced a
/// result are rendered as interrupted errors instead of staying in the
/// "pending" state forever. Used when a turn was abandoned (timeout / panic):
/// the run is gone, so nothing will ever fill those cards in.
pub fn build_display_transcript_interrupted(
    msgs: &[AgentMessage],
    reason: &str,
) -> Vec<serde_json::Value> {
    build_display_transcript_inner(msgs, Some(reason))
}

/// Whether the last assistant step was stopped by the user rather than
/// failing. An aborted step is a normal user action, so the transcript keeps
/// its text and marks it `interrupted` instead of carrying an error.
pub fn transcript_was_aborted(msgs: &[AgentMessage]) -> bool {
    msgs.iter()
        .rev()
        .find_map(|msg| match msg {
            AgentMessage::Assistant { stop_reason, .. } => {
                Some(matches!(stop_reason, Some(StopReason::Aborted)))
            }
            _ => None,
        })
        .unwrap_or(false)
}

fn build_display_transcript_inner(
    msgs: &[AgentMessage],
    orphan_reason: Option<&str>,
) -> Vec<serde_json::Value> {
    // First pass: collect tool results keyed by tool_call_id. Image blocks a
    // tool returned (the `read` tool on an image file, screenshot/MCP tools)
    // are kept so the card can show them — dropping them left the user with
    // only the "Read image file [image/png]" note while the model saw the image.
    let mut tool_results: HashMap<String, ToolResultEntry> = HashMap::new();
    for msg in msgs {
        if let AgentMessage::ToolResult {
            tool_call_id,
            tool_name,
            content,
            is_error,
            details,
            ..
        } = msg
        {
            let text: String = content
                .iter()
                .filter_map(|b| {
                    if let ContentBlock::Text { text, .. } = b {
                        Some(text.clone())
                    } else {
                        None
                    }
                })
                .collect();
            let mut images: Vec<serde_json::Value> = content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Image { data, mime_type } => Some(json!({
                        "type": "image",
                        "data": data,
                        "mimeType": mime_type,
                    })),
                    _ => None,
                })
                .collect();
            image_cache::spill_blocks(&mut images);
            let mut details = details.clone();
            if tool_name == "subagent" {
                shrink_subagent_details(&mut details);
            }
            tool_results.insert(
                tool_call_id.clone(),
                ToolResultEntry {
                    text,
                    is_error: *is_error,
                    details,
                    images,
                },
            );
        }
    }

    // Second pass: emit user/assistant messages with structured content blocks.
    // Consecutive assistant messages (each step of a tool-calling run) are
    // merged into a single message so one agent run renders as one bubble
    // (Claude Code style), with text/thinking/toolCall blocks interleaved.
    let mut out: Vec<serde_json::Value> = Vec::new();
    for msg in msgs {
        let (role, content, ts, error_message, interrupted) = match msg {
            AgentMessage::User { content, timestamp } => ("user", content, *timestamp, None, false),
            AgentMessage::Assistant {
                content,
                timestamp,
                error_message,
                stop_reason,
                ..
            } => {
                let interrupted = matches!(stop_reason, Some(StopReason::Aborted));
                (
                    "assistant",
                    content,
                    *timestamp,
                    // A stop is not a failure: keep the partial answer as a
                    // normal message and flag it instead of showing an error.
                    error_message.clone().filter(|_| !interrupted),
                    interrupted,
                )
            }
            _ => continue,
        };

        // Serialize full content blocks, then inject tool execution state
        // onto toolCall blocks from the matching toolResult message.
        let mut blocks_val = serde_json::to_value(content).unwrap_or(json!([]));
        if let Some(arr) = blocks_val.as_array_mut() {
            for b in arr.iter_mut() {
                image_cache::spill_block(b);
                if b.get("type").and_then(|t| t.as_str()) == Some("toolCall") {
                    if let Some(id) = b.get("id").and_then(|i| i.as_str()) {
                        if let Some(entry) = tool_results.get(id) {
                            b["status"] = json!(if entry.is_error { "error" } else { "success" });
                            b["result"] = json!(entry.text);
                            b["isError"] = json!(entry.is_error);
                            // Tool-specific payload (edit diff/patch, …).
                            b["details"] = entry.details.clone();
                            // Inline images the tool produced (read on an image,
                            // screenshots from MCP/extension tools).
                            if !entry.images.is_empty() {
                                b["images"] = json!(entry.images);
                            }
                        } else if let Some(reason) = orphan_reason {
                            // The turn died before this call produced a result.
                            // Surface it as an error so the card stops spinning.
                            b["status"] = json!("error");
                            b["isError"] = json!(true);
                            b["interrupted"] = json!(true);
                            b["result"] = json!(reason);
                        }
                    }
                }
            }
        }

        // Flattened text is kept for backward compatibility; the frontend
        // prefers the structured `content` array when present.
        let text: String = content
            .iter()
            .filter_map(|b| {
                if let ContentBlock::Text { text, .. } = b {
                    Some(text.clone())
                } else {
                    None
                }
            })
            .collect();

        if role == "assistant" {
            if let Some(last) = out.last_mut() {
                if last.get("role").and_then(|r| r.as_str()) == Some("assistant") {
                    // Merge: append this step's blocks to the last assistant
                    // message and recompute the flattened text.
                    if let Some(arr) = last.get_mut("content").and_then(|c| c.as_array_mut()) {
                        if let Some(blocks) = blocks_val.as_array() {
                            arr.extend(blocks.iter().cloned());
                        }
                    }
                    if let Some(arr) = last.get("content").and_then(|c| c.as_array()) {
                        let merged_text: String = arr
                            .iter()
                            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                            .collect();
                        last["text"] = json!(merged_text);
                    }
                    // Propagate the step's terminal marker onto the merged
                    // bubble (an error wins over an earlier stop).
                    if let Some(err) = error_message {
                        if !err.is_empty() {
                            last["errorMessage"] = json!(err);
                            if let Some(obj) = last.as_object_mut() {
                                obj.remove("interrupted");
                            }
                        }
                    }
                    if interrupted {
                        last["interrupted"] = json!(true);
                    }
                    continue;
                }
            }
        }

        let ts_secs = ts as f64 / 1000.0;
        let created = chrono::DateTime::from_timestamp(ts_secs as i64, 0)
            .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .unwrap_or_else(|| {
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            });

        // A prompt carrying attachments ends with this pipeline's wrapper (the
        // references and inlined text live there). The bubble shows the typed
        // text plus file chips, so the wrapper is split off — inline content
        // would otherwise render as a wall of text.
        let (text, files) = if role == "user" {
            let (visible, files) = split_attachment_wrapper(&text);
            (visible, files)
        } else {
            (text, Vec::new())
        };

        let mut item = json!({
            "id": format!("msg-{}", ts),
            "kind": "message",
            "role": role,
            "text": text,
            "content": blocks_val,
            "createdAt": created,
        });
        if !files.is_empty() {
            item["attachments"] = json!(files
                .iter()
                .map(|file| json!({
                    "name": file.name,
                    "size": file.size,
                    "inlined": file.inlined,
                }))
                .collect::<Vec<_>>());
        }
        if let Some(err) = error_message {
            if !err.is_empty() {
                item["errorMessage"] = json!(err);
            }
        }
        if interrupted {
            item["interrupted"] = json!(true);
        }
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_agent_core::pi_ai_types::Usage;

    fn user(text: &str, ts: i64) -> AgentMessage {
        AgentMessage::User {
            content: vec![ContentBlock::text(text)],
            timestamp: ts,
        }
    }

    fn assistant(content: Vec<ContentBlock>, error_message: Option<&str>, ts: i64) -> AgentMessage {
        AgentMessage::Assistant {
            content,
            api: "test".into(),
            provider: "test".into(),
            model: "test".into(),
            usage: Usage::default(),
            stop_reason: None,
            error_message: error_message.map(str::to_string),
            timestamp: ts,
        }
    }

    fn tool_result(id: &str, text: &str, is_error: bool, ts: i64) -> AgentMessage {
        AgentMessage::ToolResult {
            tool_call_id: id.into(),
            tool_name: "bash".into(),
            content: vec![ContentBlock::text(text)],
            details: serde_json::json!({}),
            is_error,
            usage: None,
            timestamp: ts,
        }
    }

    fn tool_call(id: &str, ts: i64) -> AgentMessage {
        assistant(
            vec![ContentBlock::ToolCall {
                id: id.into(),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "ls"}),
                thought_signature: None,
                namespace: None,
            }],
            None,
            ts,
        )
    }

    #[test]
    fn merges_agent_steps_and_injects_tool_results() {
        let transcript = build_display_transcript(&[
            user("run it", 1),
            tool_call("t1", 2),
            tool_result("t1", "ok", false, 3),
            assistant(vec![ContentBlock::text("done")], None, 4),
        ]);

        // user + one merged assistant bubble.
        assert_eq!(transcript.len(), 2);
        let bubble = &transcript[1];
        assert_eq!(bubble["role"], "assistant");
        assert_eq!(bubble["text"], "done");
        let blocks = bubble["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "toolCall");
        assert_eq!(blocks[0]["status"], "success");
        assert_eq!(blocks[0]["result"], "ok");
        assert_eq!(blocks[1]["text"], "done");
    }

    #[test]
    fn tool_failure_marks_the_tool_call_block() {
        let transcript = build_display_transcript(&[
            user("run it", 1),
            tool_call("t1", 2),
            tool_result("t1", "boom", true, 3),
        ]);

        let block = &transcript[1]["content"][0];
        assert_eq!(block["status"], "error");
        assert_eq!(block["isError"], true);
    }

    #[test]
    fn keeps_last_error_message_on_the_merged_bubble() {
        let transcript = build_display_transcript(&[
            user("hi", 1),
            assistant(vec![ContentBlock::text("part")], None, 2),
            assistant(vec![ContentBlock::text("retry failed")], Some("boom"), 3),
        ]);

        assert_eq!(transcript.len(), 2);
        assert_eq!(transcript[1]["errorMessage"], "boom");
    }

    #[test]
    fn interrupted_transcript_marks_orphan_tool_calls() {
        let transcript = build_display_transcript_interrupted(
            &[user("run it", 1), tool_call("t1", 2)],
            "run interrupted",
        );

        let block = &transcript[1]["content"][0];
        assert_eq!(block["status"], "error");
        assert_eq!(block["isError"], true);
        assert_eq!(block["interrupted"], true);
        assert_eq!(block["result"], "run interrupted");
    }

    #[test]
    fn keeps_images_a_tool_returned() {
        let mut result = tool_result("t1", "Read image file [image/png]", false, 3);
        if let AgentMessage::ToolResult { content, .. } = &mut result {
            content.push(ContentBlock::Image {
                data: "QUJD".into(),
                mime_type: "image/png".into(),
            });
        }
        let transcript = build_display_transcript(&[
            user("look at this", 1),
            tool_call("t1", 2),
            result,
            assistant(vec![ContentBlock::text("done")], None, 4),
        ]);

        let block = &transcript[1]["content"][0];
        assert_eq!(block["result"], "Read image file [image/png]");
        let images = block["images"].as_array().expect("images must survive");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0]["type"], "image");
        assert_eq!(images[0]["mimeType"], "image/png");
        assert!(images[0].get("data").is_none(), "{}", images[0]);
        let path = images[0]["path"].as_str().expect("spilled to disk");
        assert!(std::path::Path::new(path).is_file(), "{path}");
    }

    #[test]
    fn omits_images_key_when_a_tool_returned_none() {
        let transcript = build_display_transcript(&[
            user("run it", 1),
            tool_call("t1", 2),
            tool_result("t1", "ok", false, 3),
        ]);

        assert!(transcript[1]["content"][0].get("images").is_none());
    }

    #[test]
    fn user_attachments_are_chips_not_prompt_plumbing() {
        let prompt = format!(
            "summarise this\n\n{}\n  <file name=\"/tmp/a.md\" size=\"3\">\nbody\n  </file>\n  <file name=\"/tmp/b.pdf\" size=\"99\"/>\n  <note>read them</note>\n{}",
            "<pi_gui_attachments marker=\"v1\">",
            "</pi_gui_attachments>"
        );
        let transcript = build_display_transcript(&[user(&prompt, 1)]);

        let item = &transcript[0];
        assert_eq!(item["text"], "summarise this");
        let files = item["attachments"].as_array().expect("attachment chips");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0]["name"], "/tmp/a.md");
        assert_eq!(files[0]["inlined"], true);
        assert_eq!(files[1]["size"], 99);
        assert_eq!(files[1]["inlined"], false);
    }

    #[test]
    fn normal_transcript_leaves_orphan_tool_calls_pending() {
        // A live turn (or a session selected while a background run streams)
        // must not render in-flight tool calls as failures.
        let transcript = build_display_transcript(&[user("run it", 1), tool_call("t1", 2)]);

        let block = &transcript[1]["content"][0];
        assert!(block.get("status").is_none());
        assert!(block.get("interrupted").is_none());
    }
}

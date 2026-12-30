//! Pure message-assembly logic for the chat transcript.
//!
//! Mirrors the backend's `build_display_transcript` merge rules:
//! - consecutive assistant steps of a tool-calling run render as one bubble;
//! - tool results are attached to their `toolCall` block;
//! - streaming deltas are applied at a step offset inside the merged bubble.
//! Ported from the former React frontend's `message-reducer.ts`.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn next_id(prefix: &str) -> String {
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{seq}")
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

// ── Thinking levels ─────────────────────────────────────────

pub const THINKING_LEVELS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

pub fn is_thinking_level(value: &str) -> bool {
    THINKING_LEVELS.contains(&value)
}

pub fn canonical_thinking_level(value: Option<&str>) -> &'static str {
    let normalized = value.unwrap_or("").trim().to_lowercase();
    match normalized.as_str() {
        "none" | "" => "off",
        other => THINKING_LEVELS
            .iter()
            .find(|level| **level == other)
            .copied()
            .unwrap_or("off"),
    }
}

/// Levels the model supports (all levels when the list is empty), always
/// including the current value.
pub fn thinking_level_options(supported: Option<&Vec<Value>>, current: Option<&str>) -> Vec<&'static str> {
    let mut allowed: Vec<&'static str> = supported
        .map(|levels| {
            levels
                .iter()
                .filter_map(|v| v.as_str())
                .filter(|s| is_thinking_level(s))
                .map(|s| THINKING_LEVELS.iter().find(|l| **l == s).copied().unwrap())
                .collect()
        })
        .unwrap_or_default();
    if allowed.is_empty() {
        allowed.extend_from_slice(THINKING_LEVELS);
    }
    if let Some(current) = current.filter(|c| !c.trim().is_empty()) {
        let canonical = canonical_thinking_level(Some(current));
        if !allowed.contains(&canonical) {
            allowed.push(canonical);
        }
    }
    THINKING_LEVELS
        .iter()
        .filter(|level| allowed.contains(level))
        .copied()
        .collect()
}

// ── Content blocks ──────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Running,
    Success,
    Error,
}

impl ToolStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Success => "success",
            Self::Error => "error",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "success" => Some(Self::Success),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageBlock {
    pub data: Option<String>,
    pub mime_type: Option<String>,
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCallBlock {
    pub id: Option<String>,
    pub name: String,
    pub arguments: Value,
    pub status: Option<ToolStatus>,
    pub result: Option<String>,
    pub is_error: bool,
    pub details: Option<Value>,
    pub images: Vec<ImageBlock>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
    },
    ToolCall(ToolCallBlock),
    Image(ImageBlock),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub size: Option<u64>,
    pub inlined: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayMessage {
    pub id: String,
    pub role: Role,
    pub content: String,
    pub blocks: Vec<Block>,
    pub attachments: Vec<Attachment>,
    pub created_at: String,
    pub error_message: Option<String>,
    pub interrupted: bool,
}

impl DisplayMessage {
    pub fn user(content: &str, blocks: Vec<Block>, attachments: Vec<Attachment>) -> Self {
        Self {
            id: next_id("msg"),
            role: Role::User,
            content: content.to_string(),
            blocks,
            attachments,
            created_at: now_iso(),
            error_message: None,
            interrupted: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueMode {
    Steer,
    FollowUp,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueuedMessage {
    /// pi-rs's id for the queued input; `withdraw_queued` takes it back by this.
    pub id: Option<String>,
    pub text: String,
    pub mode: QueueMode,
}

#[derive(Clone, Debug)]
pub struct StreamDelta {
    pub event_type: String,
    pub data: Value,
    pub offset: usize,
}

// ── Conversion helpers ──────────────────────────────────────

fn value_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn raw_image(block: &Value) -> Option<ImageBlock> {
    let data = block.get("data").and_then(Value::as_str).map(str::to_string);
    let path = block.get("path").and_then(Value::as_str).map(str::to_string);
    if data.is_none() && path.is_none() {
        return None;
    }
    let mime_type = block
        .get("mimeType")
        .and_then(Value::as_str)
        .or_else(|| block.get("mime_type").and_then(Value::as_str))
        .map(str::to_string);
    Some(ImageBlock {
        data,
        mime_type,
        path,
    })
}

/// Convert raw ContentBlock[] from the backend to display blocks.
pub fn to_blocks(raw: &[Value]) -> Vec<Block> {
    raw.iter()
        .filter_map(|block| {
            let kind = block.get("type").and_then(Value::as_str)?;
            match kind {
                "text" => Some(Block::Text {
                    text: block
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                }),
                "thinking" => Some(Block::Thinking {
                    thinking: block
                        .get("thinking")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                }),
                "toolCall" => {
                    let id = block.get("id").and_then(Value::as_str).map(str::to_string);
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .to_string();
                    let arguments = block.get("arguments").cloned().unwrap_or(Value::Null);
                    let status = block
                        .get("status")
                        .and_then(Value::as_str)
                        .and_then(ToolStatus::from_str);
                    let result = block
                        .get("result")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let is_error = block
                        .get("isError")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let details = block.get("details").cloned();
                    let images = block
                        .get("images")
                        .and_then(Value::as_array)
                        .map(|items| items.iter().filter_map(raw_image).collect())
                        .unwrap_or_default();
                    Some(Block::ToolCall(ToolCallBlock {
                        id,
                        name,
                        arguments,
                        status,
                        result,
                        is_error,
                        details,
                        images,
                    }))
                }
                "image" => raw_image(block).map(Block::Image),
                _ => Some(Block::Text {
                    text: String::new(),
                }),
            }
        })
        .collect()
}

pub fn extract_text(content: &[Value]) -> String {
    content
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect()
}

pub fn blocks_to_text(blocks: &[Block]) -> String {
    let mut text = String::new();
    for block in blocks {
        if let Block::Text { text: value } = block {
            text.push_str(value);
        }
    }
    text
}

// ── Streaming deltas ────────────────────────────────────────

fn ensure_index(blocks: &mut Vec<Block>, index: usize) {
    while blocks.len() <= index {
        blocks.push(Block::Text {
            text: String::new(),
        });
    }
}

fn apply_delta_to_blocks(blocks: &mut Vec<Block>, delta: &StreamDelta) -> bool {
    let content_index = delta
        .data
        .get("contentIndex")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let index = delta.offset + content_index;
    let delta_text = delta.data.get("delta").and_then(Value::as_str);

    match delta.event_type.as_str() {
        "text_delta" => {
            let Some(text) = delta_text.filter(|s| !s.is_empty()) else {
                return false;
            };
            ensure_index(blocks, index);
            match &mut blocks[index] {
                Block::Text { text: current } => current.push_str(text),
                other => {
                    *other = Block::Text {
                        text: text.to_string(),
                    };
                }
            }
            true
        }
        "thinking_delta" => {
            let Some(text) = delta_text.filter(|s| !s.is_empty()) else {
                return false;
            };
            ensure_index(blocks, index);
            match &mut blocks[index] {
                Block::Thinking { thinking } => thinking.push_str(text),
                other => {
                    *other = Block::Thinking {
                        thinking: text.to_string(),
                    };
                }
            }
            true
        }
        "toolcall_start" => {
            let src = delta
                .data
                .get("partial")
                .and_then(|p| p.get("content"))
                .and_then(Value::as_array)
                .and_then(|items| items.get(content_index))
                .cloned()
                .unwrap_or(Value::Null);
            ensure_index(blocks, index);
            blocks[index] = Block::ToolCall(ToolCallBlock {
                id: src
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| Some(format!("tc-{index}"))),
                name: src
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string(),
                arguments: Value::String(String::new()),
                status: None,
                result: None,
                is_error: false,
                details: None,
                images: vec![],
            });
            true
        }
        "toolcall_delta" => {
            let Some(text) = delta_text.filter(|s| !s.is_empty()) else {
                return false;
            };
            let Some(Block::ToolCall(call)) = blocks.get_mut(index) else {
                return false;
            };
            match &mut call.arguments {
                Value::String(current) => current.push_str(text),
                Value::Null => call.arguments = Value::String(text.to_string()),
                other => {
                    let mut merged = other.to_string();
                    merged.push_str(text);
                    call.arguments = Value::String(merged);
                }
            }
            true
        }
        "toolcall_end" => {
            let Some(tool_call) = delta.data.get("toolCall") else {
                return false;
            };
            ensure_index(blocks, index);
            blocks[index] = Block::ToolCall(ToolCallBlock {
                id: tool_call
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| Some(format!("tc-{index}"))),
                name: tool_call
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string(),
                arguments: tool_call.get("arguments").cloned().unwrap_or(Value::Null),
                status: None,
                result: None,
                is_error: false,
                details: None,
                images: vec![],
            });
            true
        }
        _ => false,
    }
}

/// Apply a frame's worth of deltas to the last assistant bubble.
pub fn apply_delta_batch(messages: &mut [DisplayMessage], deltas: &[StreamDelta]) {
    let Some(last) = messages.last_mut() else {
        return;
    };
    if last.role != Role::Assistant {
        return;
    }
    let mut changed = false;
    for delta in deltas {
        changed = apply_delta_to_blocks(&mut last.blocks, delta) || changed;
    }
    if changed {
        last.content = blocks_to_text(&last.blocks);
    }
}

/// Merge a new assistant step into the transcript; returns the step's block
/// offset inside the merged bubble.
pub fn append_assistant_step(
    messages: &mut Vec<DisplayMessage>,
    blocks: Vec<Block>,
    text: String,
    error_message: Option<String>,
    interrupted: bool,
) -> usize {
    if let Some(last) = messages.last_mut() {
        if last.role == Role::Assistant {
            let offset = last.blocks.len();
            last.blocks.extend(blocks);
            last.content.push_str(&text);
            last.error_message = error_message;
            last.interrupted = interrupted;
            return offset;
        }
    }
    messages.push(DisplayMessage {
        id: next_id("msg"),
        role: Role::Assistant,
        content: text,
        blocks,
        attachments: vec![],
        created_at: now_iso(),
        error_message,
        interrupted,
    });
    0
}

/// Drop the assistant step that just failed (auto-retry removes it upstream).
pub fn drop_assistant_step(messages: &mut Vec<DisplayMessage>, offset: usize) {
    let Some(last) = messages.last() else {
        return;
    };
    if last.role != Role::Assistant {
        return;
    }
    let keep = offset.min(last.blocks.len());
    if keep == 0 {
        messages.pop();
        return;
    }
    let Some(last) = messages.last_mut() else {
        return;
    };
    last.blocks.truncate(keep);
    last.content = blocks_to_text(&last.blocks);
    last.error_message = None;
    last.interrupted = false;
}

fn has_real_tool_id(call: &ToolCallBlock) -> bool {
    call.id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && !id.starts_with("tc-"))
}

fn tool_calls_match(before: &ToolCallBlock, after: &ToolCallBlock, same_slot: bool) -> bool {
    if has_real_tool_id(before) && has_real_tool_id(after) {
        before.id == after.id
    } else {
        same_slot && before.name == after.name
    }
}

fn is_finished_tool(call: &ToolCallBlock) -> bool {
    matches!(call.status, Some(ToolStatus::Success) | Some(ToolStatus::Error))
}

/// Index of the tool-call block a `tool_execution_*` event belongs to.
pub fn find_tool_block_index(blocks: &[Block], id: Option<&str>, name: Option<&str>) -> Option<usize> {
    if let Some(id) = id.filter(|id| !id.is_empty()) {
        if let Some(index) = blocks.iter().position(|block| {
            matches!(block, Block::ToolCall(call) if call.id.as_deref() == Some(id))
        }) {
            return Some(index);
        }
    }
    let name = name.filter(|name| !name.is_empty())?;
    blocks.iter().position(|block| match block {
        Block::ToolCall(call) => {
            call.name == name && !is_finished_tool(call) && !has_real_tool_id(call)
        }
        _ => false,
    })
}

const MAX_STREAMED_RESULT_CHARS: usize = 256 * 1024;

pub struct ToolExecutionEvent {
    pub phase: &'static str,
    pub id: Option<String>,
    pub name: Option<String>,
    pub partial: Option<String>,
    pub result: Option<String>,
    pub is_error: bool,
    pub details: Option<Value>,
    pub images: Vec<ImageBlock>,
}

/// Apply a tool-execution event to the transcript.
pub fn apply_tool_execution(messages: &mut [DisplayMessage], event: &ToolExecutionEvent) {
    let Some(target) = messages.iter_mut().rev().find(|m| m.role == Role::Assistant) else {
        return;
    };
    let Some(index) = find_tool_block_index(&target.blocks, event.id.as_deref(), event.name.as_deref())
    else {
        return;
    };
    let Block::ToolCall(block) = &mut target.blocks[index] else {
        return;
    };
    if let Some(id) = event.id.clone().filter(|id| !id.is_empty()) {
        block.id = Some(id);
    }
    match event.phase {
        "start" => block.status = Some(ToolStatus::Running),
        "update" => {
            if let Some(details) = event.details.clone() {
                block.details = Some(details);
                block.result = event.partial.clone();
            } else {
                let partial = event.partial.as_deref().unwrap_or("");
                if !partial.is_empty() {
                    let mut merged = match block.result.take() {
                        Some(previous) if partial.starts_with(&previous) => partial.to_string(),
                        Some(mut previous) => {
                            previous.push_str(partial);
                            previous
                        }
                        None => partial.to_string(),
                    };
                    if merged.len() > MAX_STREAMED_RESULT_CHARS {
                        let chars = merged.chars().count();
                        if chars > MAX_STREAMED_RESULT_CHARS {
                            let skip = chars - MAX_STREAMED_RESULT_CHARS;
                            merged = merged.chars().skip(skip).collect();
                        }
                    }
                    block.result = Some(merged);
                }
            }
            if !event.images.is_empty() {
                block.images = event.images.clone();
            }
        }
        "end" => {
            block.status = Some(if event.is_error {
                ToolStatus::Error
            } else {
                ToolStatus::Success
            });
            block.result = Some(event.result.clone().unwrap_or_default());
            block.is_error = event.is_error;
            block.details = event.details.clone();
            if !event.images.is_empty() {
                block.images = event.images.clone();
            }
        }
        _ => {}
    }
}

/// Replace the current assistant step's blocks with the authoritative snapshot
/// from `message_done` / `message_end`.
pub fn replace_assistant_step(
    messages: &mut Vec<DisplayMessage>,
    offset: usize,
    blocks: Vec<Block>,
    error_message: Option<String>,
    interrupted: Option<bool>,
) {
    let Some(last) = messages.last_mut() else {
        return;
    };
    if last.role != Role::Assistant {
        return;
    }
    let start = offset.min(last.blocks.len());
    let previous = &last.blocks[start..];
    let carried: Vec<Block> = blocks
        .into_iter()
        .enumerate()
        .map(|(index, block)| {
            let Block::ToolCall(after) = &block else {
                return block;
            };
            let before = previous
                .get(index)
                .and_then(|candidate| match candidate {
                    Block::ToolCall(before) if tool_calls_match(before, after, true) => {
                        Some(before)
                    }
                    _ => None,
                })
                .or_else(|| {
                    previous.iter().find_map(|candidate| match candidate {
                        Block::ToolCall(before) if tool_calls_match(before, after, false) => {
                            Some(before)
                        }
                        _ => None,
                    })
                });
            let Some(before) = before else {
                return block;
            };
            Block::ToolCall(ToolCallBlock {
                status: before.status,
                result: before.result.clone(),
                is_error: before.is_error,
                details: before.details.clone(),
                images: before.images.clone(),
                ..after.clone()
            })
        })
        .collect();
    last.blocks.truncate(start);
    last.blocks.extend(carried);
    last.content = blocks_to_text(&last.blocks);
    if error_message.is_some() {
        last.error_message = error_message;
    }
    if let Some(interrupted) = interrupted {
        last.interrupted = interrupted;
    }
}

// ── Queued (steer / follow-up) delivery ─────────────────────

/// A user message pi-rs just inserted into the context.
pub fn deliver_queued_user_message(
    messages: &mut Vec<DisplayMessage>,
    queued: &mut Vec<QueuedMessage>,
    text: &str,
    blocks: Vec<Block>,
) -> bool {
    if queued.is_empty() || text.trim().is_empty() {
        return false;
    }
    let exact = queued.iter().position(|item| item.text == text);
    let index = exact.unwrap_or(0);
    queued.remove(index);
    messages.push(DisplayMessage::user(text, blocks, vec![]));
    true
}

/// Map a forwarded `queue_update` payload onto composer chips. The items with
/// ids come from pi-rs 1.87.26; the plain lists stay as the fallback.
pub fn queued_from_queue_update(data: &Value) -> Vec<QueuedMessage> {
    let mut chips = Vec::new();
    let mut push = |key: &str, items_key: &str, mode: QueueMode| {
        let items = data
            .get(items_key)
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty());
        if let Some(items) = items {
            for item in items {
                let Some(text) = item.get("text").and_then(Value::as_str) else {
                    continue;
                };
                if text.is_empty() {
                    continue;
                }
                chips.push(QueuedMessage {
                    id: item.get("id").and_then(Value::as_str).map(str::to_string),
                    text: text.to_string(),
                    mode,
                });
            }
            return;
        }
        let Some(Value::Array(texts)) = data.get(key) else {
            return;
        };
        for text in texts {
            if let Some(text) = text.as_str().filter(|text| !text.is_empty()) {
                chips.push(QueuedMessage {
                    id: None,
                    text: text.to_string(),
                    mode,
                });
            }
        }
    };
    push("steering", "steeringItems", QueueMode::Steer);
    push("follow_up", "followUpItems", QueueMode::FollowUp);
    chips
}

/// The text a stopped run's queued inputs come back as in the composer: one
/// per line, in queue order.
pub fn queued_text(queued: &[QueuedMessage]) -> String {
    queued
        .iter()
        .map(|item| item.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Drop the chip for a message pi-rs refused to queue (`queue_error`).
pub fn remove_queued_chip(queued: &mut Vec<QueuedMessage>, text: Option<&str>) {
    if queued.is_empty() {
        return;
    }
    let index = text
        .and_then(|text| queued.iter().position(|chip| chip.text == text))
        .unwrap_or(queued.len() - 1);
    queued.remove(index);
}

// ── Transcript reload ───────────────────────────────────────

/// Convert a backend display transcript to the message list.
pub fn transcript_to_display(transcript: &[Value]) -> Vec<DisplayMessage> {
    transcript
        .iter()
        .filter(|item| {
            item.get("kind").and_then(Value::as_str) == Some("message")
                || item.get("role").and_then(Value::as_str).is_some()
        })
        .map(|item| {
            let role = match item.get("role").and_then(Value::as_str) {
                Some("user") => Role::User,
                _ => Role::Assistant,
            };
            let raw_blocks = item
                .get("content")
                .and_then(Value::as_array)
                .filter(|blocks| !blocks.is_empty());
            let blocks = match raw_blocks {
                Some(raw) => to_blocks(raw),
                None => vec![Block::Text {
                    text: item
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                }],
            };
            let content = item
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| blocks_to_text(&blocks));
            let attachments = item
                .get("attachments")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|file| {
                            Some(Attachment {
                                name: file.get("name")?.as_str()?.to_string(),
                                size: file.get("size").and_then(Value::as_u64),
                                inlined: file.get("inlined").and_then(Value::as_bool),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            DisplayMessage {
                id: item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| next_id("msg")),
                role,
                content,
                blocks,
                attachments,
                created_at: item
                    .get("createdAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                error_message: item
                    .get("errorMessage")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(str::to_string),
                interrupted: item
                    .get("interrupted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }
        })
        .collect()
}

// ── Tool result payload ─────────────────────────────────────

/// Translate an `AgentToolResult` (or a bare string) for the transcript UI.
pub fn tool_result_payload(result: &Value) -> (String, Option<Value>, Vec<ImageBlock>) {
    if let Some(text) = result.as_str() {
        return (text.to_string(), None, vec![]);
    }
    if result.is_null() {
        return (String::new(), None, vec![]);
    }
    let mut images = Vec::new();
    let mut text = String::new();
    if let Some(content) = result.get("content").and_then(Value::as_array) {
        for block in content {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => text.push_str(block.get("text").and_then(Value::as_str).unwrap_or("")),
                Some("image") => {
                    if let Some(image) = raw_image(block) {
                        images.push(image);
                    }
                }
                _ => {}
            }
        }
    }
    if text.is_empty() && images.is_empty() {
        text = serde_json::to_string_pretty(result).unwrap_or_else(|_| value_str(result));
    }
    (text, result.get("details").cloned(), images)
}

// ── Transcript detail level ─────────────────────────────────

pub const DETAIL_LEVEL_MIN: u8 = 1;
pub const DETAIL_LEVEL_MAX: u8 = 4;
pub const DETAIL_LEVEL_DEFAULT: u8 = 2;

pub fn canonical_detail_level(value: u8) -> u8 {
    if value == 0 {
        return DETAIL_LEVEL_DEFAULT;
    }
    value.clamp(DETAIL_LEVEL_MIN, DETAIL_LEVEL_MAX)
}

// ── Assistant rows ──────────────────────────────────────────

/// One step of a run: a note the agent wrote before calling tools, its
/// thinking, a tool call or a picture.
#[derive(Clone, Copy, Debug)]
pub enum RunStep<'a> {
    Note(&'a str),
    Thinking(&'a str),
    Tool(&'a ToolCallBlock),
    Image(&'a ImageBlock),
}

/// What the transcript draws for an assistant message, in order.
#[derive(Clone, Debug)]
pub enum MsgRow<'a> {
    Answer(&'a str),
    Run(Vec<RunStep<'a>>),
}

/// The step of a run that is still going on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunGoing {
    Note,
    Thinking,
    Tool(String),
}

#[derive(Clone, Debug, Default)]
pub struct RunSummary {
    pub steps: usize,
    pub thinking: usize,
    pub failed: usize,
    pub tools: Vec<(String, usize)>,
    pub going: Option<RunGoing>,
}

/// Group an assistant message's blocks into answers and runs. A run is
/// everything between two answers: notes, thinking, tool calls and pictures.
/// `live` marks the message still being streamed, whose last text shows as an
/// answer before the run is known to be over.
pub fn assistant_rows(msg: &DisplayMessage, live: bool) -> Vec<MsgRow<'_>> {
    let last_tool = msg
        .blocks
        .iter()
        .rposition(|block| matches!(block, Block::ToolCall(_)));
    let last_text = msg
        .blocks
        .iter()
        .rposition(|block| matches!(block, Block::Text { .. }));
    let mut rows: Vec<MsgRow<'_>> = Vec::new();
    let mut run: Vec<RunStep<'_>> = Vec::new();
    for (index, block) in msg.blocks.iter().enumerate() {
        match block {
            Block::Text { text } => {
                let answer =
                    last_tool.map_or(true, |tool| index > tool) || (live && Some(index) == last_text);
                if text.trim().is_empty() {
                    continue;
                }
                if answer {
                    if !run.is_empty() {
                        rows.push(MsgRow::Run(std::mem::take(&mut run)));
                    }
                    rows.push(MsgRow::Answer(text));
                } else {
                    run.push(RunStep::Note(text));
                }
            }
            Block::Thinking { thinking } => run.push(RunStep::Thinking(thinking)),
            Block::ToolCall(call) => run.push(RunStep::Tool(call)),
            Block::Image(image) => run.push(RunStep::Image(image)),
        }
    }
    if !run.is_empty() {
        rows.push(MsgRow::Run(run));
    }
    rows
}

pub fn run_summary(steps: &[RunStep<'_>]) -> RunSummary {
    let mut summary = RunSummary::default();
    for step in steps {
        match step {
            RunStep::Note(_) => summary.steps += 1,
            RunStep::Thinking(_) => summary.thinking += 1,
            RunStep::Tool(call) => {
                summary.steps += 1;
                if call.is_error || call.status == Some(ToolStatus::Error) {
                    summary.failed += 1;
                }
                match summary.tools.iter_mut().find(|(name, _)| *name == call.name) {
                    Some((_, count)) => *count += 1,
                    None => summary.tools.push((call.name.clone(), 1)),
                }
            }
            RunStep::Image(_) => {}
        }
    }
    summary.going = match steps.last() {
        Some(RunStep::Tool(call)) if matches!(call.status, None | Some(ToolStatus::Running)) => {
            Some(RunGoing::Tool(call.name.clone()))
        }
        Some(RunStep::Thinking(_)) => Some(RunGoing::Thinking),
        Some(RunStep::Note(_)) => Some(RunGoing::Note),
        _ => None,
    };
    summary
}

/// The newest thinking text of a run, for the live line's detail.
pub fn run_last_thinking<'a>(steps: &[RunStep<'a>]) -> Option<&'a str> {
    steps.iter().rev().find_map(|step| match step {
        RunStep::Thinking(text) if !text.trim().is_empty() => Some(*text),
        _ => None,
    })
}

pub mod chat;
pub mod composer;
pub mod mcp;
pub mod mcp_resources;
pub mod message;
pub mod models;
pub mod root;
pub mod settings;
pub mod side_panel;
pub mod skills;
pub mod terminal;

use chrono::{DateTime, Utc};

pub fn ellipsize(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{:.1} {}", value, units[unit])
}

pub fn format_tokens(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.2}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

pub fn relative_time(iso: &str) -> String {
    let Ok(time) = DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let now = Utc::now();
    let seconds = (now - time.with_timezone(&Utc)).num_seconds().max(0);
    if seconds < 60 {
        crate::i18n::t("time.now")
    } else if seconds < 3600 {
        crate::i18n::tf("time.minutes", &[("n", (seconds / 60).to_string())])
    } else if seconds < 86400 {
        crate::i18n::tf("time.hours", &[("n", (seconds / 3600).to_string())])
    } else {
        crate::i18n::tf("time.days", &[("n", (seconds / 86400).to_string())])
    }
}

pub fn json_str<'a>(value: &'a serde_json::Value, key: &str) -> &'a str {
    value.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

pub fn json_u64(value: &serde_json::Value, key: &str) -> u64 {
    value.get(key).and_then(|v| v.as_u64()).unwrap_or(0)
}

pub fn json_f64(value: &serde_json::Value, key: &str) -> f64 {
    value.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0)
}

pub fn json_bool(value: &serde_json::Value, key: &str) -> bool {
    value.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

pub fn workspace_label(path: &str) -> String {
    if crate::state::cwd::is_default_workspace(path) {
        crate::i18n::t("workspace.default")
    } else {
        path.rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(path)
            .to_string()
    }
}

// ── Parsed backend DTOs ─────────────────────────────────────

use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
    pub source: String,
}

impl SlashCommand {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            name: value.get("name")?.as_str()?.to_string(),
            description: value
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            argument_hint: value
                .get("argumentHint")
                .and_then(Value::as_str)
                .map(str::to_string),
            source: value
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("builtin")
                .to_string(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct ModelOption {
    pub provider_id: String,
    pub model_id: String,
    pub label: String,
    pub available: bool,
    pub supported_thinking_levels: Vec<String>,
    pub supports_images: Option<bool>,
    pub max_images_per_message: Option<u32>,
}

impl ModelOption {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            provider_id: value.get("providerId")?.as_str()?.to_string(),
            model_id: value.get("modelId")?.as_str()?.to_string(),
            label: value
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            available: json_bool(value, "available"),
            supported_thinking_levels: value
                .get("supportedThinkingLevels")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            supports_images: value.get("supportsImages").and_then(Value::as_bool),
            max_images_per_message: value
                .get("maxImagesPerMessage")
                .and_then(Value::as_u64)
                .map(|n| n as u32),
        })
    }

    pub fn pattern(&self) -> String {
        format!("{}/{}", self.provider_id, self.model_id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub has_auth: bool,
}

impl ProviderInfo {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_string(),
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            has_auth: json_bool(value, "hasAuth"),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct FileCompletion {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

impl FileCompletion {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            path: value.get("path")?.as_str()?.to_string(),
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            is_dir: json_bool(value, "isDir"),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct SessionUsage {
    pub total_tokens: u64,
    pub context_window: u64,
    pub percentage: f64,
    pub formatted: String,
}

impl SessionUsage {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            total_tokens: json_u64(value, "totalTokens"),
            context_window: json_u64(value, "contextWindow"),
            percentage: json_f64(value, "percentage"),
            formatted: value
                .get("formatted")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct SessionModelState {
    pub provider: String,
    pub model_id: String,
    pub thinking_level: String,
    pub supported_thinking_levels: Vec<String>,
}

impl SessionModelState {
    pub fn from_json(value: &Value) -> Self {
        Self {
            provider: json_str(value, "provider").to_string(),
            model_id: json_str(value, "modelId").to_string(),
            thinking_level: json_str(value, "thinkingLevel").to_string(),
            supported_thinking_levels: value
                .get("supportedThinkingLevels")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    pub cwd: Option<String>,
    pub session_file: Option<String>,
    pub message_count: u64,
    pub created_at: Option<String>,
    pub model_provider: Option<String>,
    pub model_id: Option<String>,
}

impl SessionInfo {
    pub fn from_json(value: &Value) -> Self {
        let model = value.get("model");
        Self {
            id: json_str(value, "id").to_string(),
            title: json_str(value, "title").to_string(),
            cwd: value
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_string),
            session_file: value
                .get("sessionFile")
                .and_then(Value::as_str)
                .map(str::to_string),
            message_count: json_u64(value, "messageCount"),
            created_at: value
                .get("createdAt")
                .and_then(Value::as_str)
                .map(str::to_string),
            model_provider: model
                .and_then(|m| m.get("provider"))
                .and_then(Value::as_str)
                .map(str::to_string),
            model_id: model
                .and_then(|m| m.get("modelId"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

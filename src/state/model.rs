//! Model/provider settings — delegates to pi-rs SettingsManager for persistence.

use crate::state::DesktopState;
use serde_json::Value;

/// Persist global settings to disk via pi-coding-agent's SettingsManager.
fn with_settings_mgr<F>(f: F)
where
    F: FnOnce(&mut pi_coding_agent::core::settings_manager::SettingsManager),
{
    let agent_dir = pi_coding_agent::config::get_agent_dir();
    let mut mgr = pi_coding_agent::core::settings_manager::SettingsManager::create(
        agent_dir.to_string_lossy().as_ref(),
        Some(agent_dir.to_string_lossy().as_ref()),
    );
    f(&mut mgr);
}

pub fn set_default_model(state: &mut DesktopState, provider: &str, model_id: &str) {
    // Update in-memory state
    state.global_model_settings.default_provider = Some(provider.to_string());
    state.global_model_settings.default_model_id = Some(model_id.to_string());
    // Persist via pi-rs SettingsManager (dedicated setters write the same keys
    // the agent reads at session creation: defaultProvider/defaultModel).
    with_settings_mgr(|mgr| {
        mgr.set_default_model_and_provider(provider, model_id);
    });
}

pub fn set_default_thinking_level(state: &mut DesktopState, level: &str) {
    let level = canonical_thinking_level(Some(level)).to_string();
    // Update in-memory state
    state.global_model_settings.default_thinking_level = Some(level.clone());
    // IMPORTANT: use pi-rs's dedicated setter. Writing the raw "thinkingLevel"
    // key only changes the runtime level, NOT the persisted default that new
    // sessions read (defaultThinkingLevel) — the setting would not stick.
    with_settings_mgr(|mgr| {
        mgr.set_default_thinking_level(&level);
    });
}

pub const THINKING_LEVELS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

fn is_thinking_level(value: &str) -> bool {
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
pub fn thinking_level_options(
    supported: Option<&Vec<Value>>,
    current: Option<&str>,
) -> Vec<&'static str> {
    let mut allowed: Vec<&'static str> = supported
        .map(|levels| {
            levels
                .iter()
                .filter_map(|v| v.as_str())
                .filter(|s| is_thinking_level(s))
                .map(|s| {
                    THINKING_LEVELS
                        .iter()
                        .find(|l| **l == s)
                        .copied()
                        .unwrap()
                })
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

/// Populate the in-memory `global_model_settings` from pi-rs `SettingsManager`.
/// Call once at startup so the frontend sees the persisted default
/// provider/model/thinking-level instead of an empty skeleton.
pub fn hydrate_global_settings(state: &mut DesktopState) {
    let agent_dir = pi_coding_agent::config::get_agent_dir();
    let mgr = pi_coding_agent::core::settings_manager::SettingsManager::create(
        agent_dir.to_string_lossy().as_ref(),
        Some(agent_dir.to_string_lossy().as_ref()),
    );
    let settings = mgr.get_settings();
    state.global_model_settings.default_provider = settings.default_provider.clone();
    state.global_model_settings.default_model_id = settings.default_model.clone();
    state.global_model_settings.default_thinking_level = settings
        .default_thinking_level
        .as_deref()
        .map(|level| canonical_thinking_level(Some(level)).to_string());
}

//! UI preferences persisted to `ui-prefs.json` in the pi-rs agent directory.
//! Replaces the webview localStorage of the former Tauri frontend.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiPrefs {
    /// `system` | `light` | `dark`
    pub theme: String,
    /// `system` | `en` | `zh`
    pub language: String,
    /// Customized global keybindings (`id -> "Mod+Shift+P"`).
    pub keybindings: HashMap<String, String>,
    /// Sidebar session groups the user collapsed.
    pub collapsed_groups: Vec<String>,
    /// Sidebar project filter (a cwd path; `None` = all conversations).
    pub current_project: Option<String>,
    /// Per-session composer drafts.
    pub drafts: HashMap<String, String>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            language: "system".into(),
            keybindings: HashMap::new(),
            collapsed_groups: vec![],
            current_project: None,
            drafts: HashMap::new(),
        }
    }
}

static PREFS: OnceLock<RwLock<UiPrefs>> = OnceLock::new();

fn prefs_lock() -> &'static RwLock<UiPrefs> {
    PREFS.get_or_init(|| RwLock::new(UiPrefs::default()))
}

fn prefs_path() -> Option<PathBuf> {
    let dir = pi_coding_agent::config::get_agent_dir();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::state::logging::write_line(
            "prefs",
            &format!("cannot create {}: {error}", dir.display()),
        );
        return None;
    }
    Some(dir.join("ui-prefs.json"))
}

/// Load the persisted preferences once at startup.
pub fn init() {
    let loaded = prefs_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str::<UiPrefs>(&raw).ok())
        .unwrap_or_default();
    let mut guard = prefs_lock()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = loaded;
}

fn read<R>(f: impl FnOnce(&UiPrefs) -> R) -> R {
    let guard = prefs_lock()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&guard)
}

fn write<R>(f: impl FnOnce(&mut UiPrefs) -> R) -> R {
    let result = {
        let mut guard = prefs_lock()
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    };
    persist();
    result
}

fn persist() {
    let Some(path) = prefs_path() else {
        return;
    };
    let snapshot = read(|prefs| prefs.clone());
    let Ok(json) = serde_json::to_string_pretty(&snapshot) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

// ── Theme ──

pub fn theme_preference() -> String {
    read(|p| p.theme.clone())
}

pub fn set_theme_preference(value: &str) {
    let value = match value {
        "light" | "dark" => value,
        _ => "system",
    };
    write(|p| p.theme = value.to_string());
}

// ── Language ──

pub fn language_preference() -> crate::i18n::LanguagePreference {
    use crate::i18n::LanguagePreference as Pref;
    match read(|p| p.language.clone()).as_str() {
        "en" => Pref::En,
        "zh" => Pref::Zh,
        _ => Pref::System,
    }
}

pub fn set_language_preference(pref: crate::i18n::LanguagePreference) {
    write(|p| p.language = pref.as_str().to_string());
}

// ── Keybindings ──

pub fn keybinding_override(id: &str) -> Option<String> {
    read(|p| p.keybindings.get(id).cloned())
}

pub fn set_keybinding_override(id: &str, binding: &str) {
    write(|p| {
        p.keybindings.insert(id.to_string(), binding.to_string());
    });
}

pub fn clear_keybinding_overrides() {
    write(|p| p.keybindings.clear());
}

// ── Sidebar state ──

pub fn collapsed_groups() -> Vec<String> {
    read(|p| p.collapsed_groups.clone())
}

pub fn set_collapsed_groups(groups: Vec<String>) {
    write(|p| p.collapsed_groups = groups);
}

pub fn current_project() -> Option<String> {
    read(|p| p.current_project.clone())
}

pub fn set_current_project(project: Option<String>) {
    write(|p| p.current_project = project);
}

// ── Drafts ──

pub fn draft(session_id: &str) -> String {
    read(|p| p.drafts.get(session_id).cloned().unwrap_or_default())
}

pub fn set_draft(session_id: &str, text: &str) {
    write(|p| {
        if text.trim().is_empty() {
            p.drafts.remove(session_id);
        } else {
            p.drafts.insert(session_id.to_string(), text.to_string());
        }
    });
}

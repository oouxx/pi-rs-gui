//! Customizable global shortcuts.
//!
//! Bindings are stored canonically as `Mod+Shift+P` (`Mod` = Cmd on macOS,
//! Ctrl elsewhere) and matched against GPUI keystrokes at the app root.

use gpui::{App, Keystroke};

use crate::i18n::t;
use crate::prefs;

pub struct KeybindingDefinition {
    pub id: &'static str,
    pub label_key: &'static str,
    pub default_binding: &'static str,
}

pub const DEFINITIONS: &[KeybindingDefinition] = &[
    KeybindingDefinition {
        id: "newThread",
        label_key: "keybindings.newThread",
        default_binding: "Mod+N",
    },
    KeybindingDefinition {
        id: "focusComposer",
        label_key: "keybindings.focusComposer",
        default_binding: "Mod+K",
    },
    KeybindingDefinition {
        id: "openSettings",
        label_key: "keybindings.openSettings",
        default_binding: "Mod+,",
    },
    KeybindingDefinition {
        id: "findInChat",
        label_key: "keybindings.findInChat",
        default_binding: "Mod+F",
    },
    KeybindingDefinition {
        id: "toggleTerminal",
        label_key: "keybindings.toggleTerminal",
        default_binding: "Mod+J",
    },
    KeybindingDefinition {
        id: "cycleModel",
        label_key: "keybindings.cycleModel",
        default_binding: "Mod+P",
    },
    KeybindingDefinition {
        id: "cycleModelBackward",
        label_key: "keybindings.cycleModelBackward",
        default_binding: "Mod+Shift+P",
    },
];

pub fn definition(id: &str) -> Option<&'static KeybindingDefinition> {
    DEFINITIONS.iter().find(|item| item.id == id)
}

/// Effective binding for `id` (custom override or the default).
pub fn binding(id: &str) -> String {
    if let Some(custom) = prefs::keybinding_override(id) {
        if custom.contains('+') {
            return custom;
        }
    }
    definition(id)
        .map(|item| item.default_binding.to_string())
        .unwrap_or_default()
}

pub fn set_binding(id: &str, binding: &str) {
    prefs::set_keybinding_override(id, binding);
}

pub fn reset_all() {
    prefs::clear_keybinding_overrides();
}

pub fn label(def: &KeybindingDefinition) -> String {
    t(def.label_key)
}

/// The definition whose binding collides with `binding`, excluding `id`.
pub fn conflict(id: &str, binding: &str) -> Option<&'static KeybindingDefinition> {
    DEFINITIONS
        .iter()
        .find(|item| item.id != id && self::binding(item.id) == binding)
}

/// Display tokens, e.g. `["Cmd/Ctrl", "Shift", "P"]`.
pub fn format_binding(binding: &str) -> Vec<String> {
    if binding.is_empty() {
        return vec!["—".to_string()];
    }
    binding
        .split('+')
        .map(|part| {
            if part == "Mod" {
                "Cmd/Ctrl".to_string()
            } else {
                part.to_string()
            }
        })
        .collect()
}

/// Convert a stored binding (`Mod+Shift+P`) to a GPUI keystroke string
/// (`secondary-shift-p`); used only for display/tests.
pub fn to_gpui_keystroke(binding: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in binding.split('+') {
        match part {
            "Mod" => parts.push("secondary".into()),
            "Shift" => parts.push("shift".into()),
            "Alt" => parts.push("alt".into()),
            "Ctrl" | "Control" => parts.push("ctrl".into()),
            other => parts.push(other.to_lowercase()),
        }
    }
    Some(parts.join("-"))
}

fn normalize_key(key: &str) -> String {
    match key {
        " " => "Space".to_string(),
        "arrowup" | "up" => "Up".to_string(),
        "arrowdown" | "down" => "Down".to_string(),
        "arrowleft" | "left" => "Left".to_string(),
        "arrowright" | "right" => "Right".to_string(),
        "escape" => "Escape".to_string(),
        "enter" | "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        other => {
            if other.chars().count() == 1 {
                other.to_uppercase()
            } else {
                let mut chars = other.chars();
                match chars.next() {
                    Some(first) => {
                        first.to_uppercase().collect::<String>() + chars.as_str()
                    }
                    None => String::new(),
                }
            }
        }
    }
}

/// Canonical `Mod+Shift+P` form for a keystroke, or `None` when no modifier
/// is held (plain keys are never global shortcuts).
pub fn binding_from_keystroke(keystroke: &Keystroke, cx: &App) -> Option<String> {
    let modifiers = keystroke.modifiers;
    let secondary = if cx.platform_info().is_mac() {
        modifiers.platform
    } else {
        modifiers.control
    };
    if !secondary {
        return None;
    }
    if keystroke.key.eq_ignore_ascii_case("escape") {
        return None;
    }
    let mut parts = vec!["Mod".to_string()];
    if modifiers.shift {
        parts.push("Shift".to_string());
    }
    if modifiers.alt {
        parts.push("Alt".to_string());
    }
    let key = normalize_key(&keystroke.key);
    if key.is_empty() {
        return None;
    }
    parts.push(key);
    Some(parts.join("+"))
}

/// Whether a keystroke matches a stored binding (`Mod+Shift+P`).
pub fn matches(keystroke: &Keystroke, cx: &App, binding: &str) -> bool {
    let Some(event) = binding_from_keystroke(keystroke, cx) else {
        return false;
    };
    event.eq_ignore_ascii_case(binding)
}

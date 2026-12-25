//! UI translations (English + 简体中文) with system-language detection.

use crate::i18n_table;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Zh,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LanguagePreference {
    System,
    En,
    Zh,
}

impl LanguagePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::En => "en",
            Self::Zh => "zh",
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::System => t("settings.system"),
            Self::En => t("settings.english"),
            Self::Zh => t("settings.chinese"),
        }
    }
}

fn detect_system_language() -> Lang {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let value = value.to_lowercase();
            if !value.is_empty() {
                return if value.starts_with("zh") {
                    Lang::Zh
                } else {
                    Lang::En
                };
            }
        }
    }
    Lang::En
}

pub fn resolve_language(preference: LanguagePreference) -> Lang {
    match preference {
        LanguagePreference::En => Lang::En,
        LanguagePreference::Zh => Lang::Zh,
        LanguagePreference::System => detect_system_language(),
    }
}

pub fn language() -> Lang {
    resolve_language(crate::prefs::language_preference())
}

pub fn translate(language: Lang, key: &str, params: &[(&str, String)]) -> String {
    let template = i18n_table::lookup(language, key)
        .or_else(|| i18n_table::lookup(Lang::En, key))
        .unwrap_or(key);
    if params.is_empty() {
        return template.to_string();
    }
    let mut out = template.to_string();
    for (name, value) in params {
        let placeholder = format!("{{{name}}}");
        if out.contains(&placeholder) {
            out = out.replace(&placeholder, value);
        }
    }
    out
}

/// Translate a key with the active language.
pub fn t(key: &str) -> String {
    translate(language(), key, &[])
}

/// Translate a key with `{name}` placeholder substitution.
pub fn tf(key: &str, params: &[(&str, String)]) -> String {
    translate(language(), key, params)
}

/// Keep gpui-component's own strings (dialogs, inputs, ...) in the same language.
pub fn apply_component_locale(cx: &mut gpui::App) {
    let locale = match language() {
        Lang::Zh => "zh-CN",
        Lang::En => "en",
    };
    gpui_kit::component::set_locale(locale);
    cx.refresh_windows();
}

//! App theme: follows the persisted preference (`system` | `light` | `dark`).

use gpui::{App, WindowAppearance};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::ThemeMode;

use crate::prefs;

pub fn system_mode(cx: &App) -> ThemeMode {
    match cx.window_appearance() {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
        _ => ThemeMode::Light,
    }
}

pub fn resolved_mode(cx: &App) -> ThemeMode {
    match prefs::theme_preference().as_str() {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => system_mode(cx),
    }
}

pub fn apply(cx: &mut App) {
    let mode = resolved_mode(cx);
    Theme::change(mode, None, cx);
}

pub fn init(cx: &mut App) {
    apply(cx);
}

pub fn set_preference(preference: &str, cx: &mut App) {
    prefs::set_theme_preference(preference);
    apply(cx);
}

//! App theme: follows the persisted preference (`system` | `light` | `dark`).

use gpui::{px, rgb, transparent_black, App, Hsla, WindowAppearance};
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

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn alpha(hex: u32, opacity: f32) -> Hsla {
    color(hex).opacity(opacity)
}

fn apply_light(theme: &mut Theme) {
    let background = color(0xfaf9f5);
    let foreground = color(0x141413);
    let border = alpha(0x141413, 0.12);
    let soft_border = alpha(0x141413, 0.08);
    let primary = color(0xb85c3f);
    let primary_hover = color(0xa94f34);
    let primary_active = color(0x97452d);
    let secondary = color(0xf0eee6);
    let secondary_hover = color(0xe7e3d8);
    let secondary_active = color(0xded9cc);
    let muted = color(0xf0eee6);
    let muted_foreground = color(0x6b6a64);
    let accent = color(0xefece3);
    let accent_foreground = color(0x2b2b28);
    let popover = color(0xffffff);
    let sidebar = color(0xf5f3ec);
    let sidebar_accent = color(0xebe8de);
    let danger = color(0xbf4d43);
    let success = color(0x5c7a4a);
    let warning = color(0x96601a);
    let info = color(0x4f6b8a);
    let white = color(0xffffff);
    let transparent = transparent_black();

    theme.background = background;
    theme.foreground = foreground;
    theme.primary = primary;
    theme.primary_foreground = white;
    theme.primary_hover = primary_hover;
    theme.primary_active = primary_active;
    theme.secondary = secondary;
    theme.secondary_foreground = color(0x3d3d3a);
    theme.secondary_hover = secondary_hover;
    theme.secondary_active = secondary_active;
    theme.muted = muted;
    theme.muted_foreground = muted_foreground;
    theme.accent = accent;
    theme.accent_foreground = accent_foreground;
    theme.border = border;
    theme.input = alpha(0x141413, 0.16);
    theme.ring = primary;
    theme.caret = primary;
    theme.popover = popover;
    theme.popover_foreground = foreground;
    theme.link = primary;
    theme.link_hover = primary_hover;
    theme.link_active = primary_active;
    theme.selection = alpha(0xb85c3f, 0.20);
    theme.overlay = alpha(0x141413, 0.35);
    theme.skeleton = color(0xefece3);
    theme.drag_border = primary;
    theme.drop_target = alpha(0xb85c3f, 0.18);
    theme.window_border = border;

    theme.danger = danger;
    theme.danger_foreground = white;
    theme.danger_hover = color(0xad443b);
    theme.danger_active = color(0x9b3c34);
    theme.success = success;
    theme.success_foreground = white;
    theme.success_hover = color(0x526e42);
    theme.success_active = color(0x49623b);
    theme.warning = warning;
    theme.warning_foreground = white;
    theme.warning_hover = color(0x855517);
    theme.warning_active = color(0x744b14);
    theme.info = info;
    theme.info_foreground = white;
    theme.info_hover = color(0x465f7a);
    theme.info_active = color(0x3d536b);

    theme.button = secondary;
    theme.button_foreground = foreground;
    theme.button_hover = secondary_hover;
    theme.button_active = secondary_active;
    theme.button_primary = primary;
    theme.button_primary_foreground = white;
    theme.button_primary_hover = primary_hover;
    theme.button_primary_active = primary_active;
    theme.button_secondary = secondary;
    theme.button_secondary_foreground = foreground;
    theme.button_secondary_hover = secondary_hover;
    theme.button_secondary_active = secondary_active;
    theme.button_danger = danger;
    theme.button_danger_foreground = white;
    theme.button_danger_hover = color(0xad443b);
    theme.button_danger_active = color(0x9b3c34);
    theme.button_success = success;
    theme.button_success_foreground = white;
    theme.button_success_hover = color(0x526e42);
    theme.button_success_active = color(0x49623b);
    theme.button_warning = warning;
    theme.button_warning_foreground = white;
    theme.button_warning_hover = color(0x855517);
    theme.button_warning_active = color(0x744b14);
    theme.button_info = info;
    theme.button_info_foreground = white;
    theme.button_info_hover = color(0x465f7a);
    theme.button_info_active = color(0x3d536b);

    theme.sidebar = sidebar;
    theme.sidebar_foreground = foreground;
    theme.sidebar_accent = sidebar_accent;
    theme.sidebar_accent_foreground = accent_foreground;
    theme.sidebar_border = soft_border;
    theme.sidebar_primary = primary;
    theme.sidebar_primary_foreground = white;

    theme.colors.list = popover;
    theme.list_even = background;
    theme.list_head = sidebar;
    theme.list_hover = muted;
    theme.list_active = accent;
    theme.list_active_border = primary;
    theme.list_highlight_foreground = primary;
    theme.table = popover;
    theme.table_even = background;
    theme.table_head = sidebar;
    theme.table_head_foreground = muted_foreground;
    theme.table_foot = sidebar;
    theme.table_foot_foreground = muted_foreground;
    theme.table_hover = muted;
    theme.table_active = accent;
    theme.table_active_border = primary;
    theme.table_row_border = soft_border;
    theme.accordion = popover;
    theme.group_box = sidebar;
    theme.group_box_foreground = foreground;
    theme.description_list_label = sidebar;
    theme.description_list_label_foreground = foreground;

    theme.tab = transparent;
    theme.tab_active = popover;
    theme.tab_active_foreground = foreground;
    theme.tab_bar = sidebar;
    theme.tab_bar_segmented = muted;
    theme.tab_foreground = color(0x40403b);

    theme.switch = color(0xd8d4c8);
    theme.switch_thumb = white;
    theme.progress_bar = primary;
    theme.slider_bar = primary;
    theme.slider_thumb = white;
    theme.title_bar = sidebar;
    theme.title_bar_border = border;
    theme.status_bar = sidebar;
    theme.status_bar_border = border;
    theme.scrollbar = transparent;
    theme.scrollbar_thumb = alpha(0x141413, 0.22);
    theme.scrollbar_thumb_hover = alpha(0x141413, 0.35);

    theme.chart_1 = primary;
    theme.chart_2 = info;
    theme.chart_3 = success;
    theme.chart_4 = warning;
    theme.chart_5 = color(0x8a5a76);
    theme.chart_bullish = success;
    theme.chart_bearish = danger;
    theme.chart_grid = soft_border;

    theme.red = color(0xbf4d43);
    theme.red_light = color(0xd97a70);
    theme.green = color(0x5c7a4a);
    theme.green_light = color(0x8fa870);
    theme.blue = color(0x4f6b8a);
    theme.blue_light = color(0x7f9cc0);
    theme.yellow = color(0x96601a);
    theme.yellow_light = color(0xd9a441);
    theme.magenta = color(0x8a5a76);
    theme.magenta_light = color(0xc08ba8);
    theme.cyan = color(0x4f7470);
    theme.cyan_light = color(0x7fb3ac);
}

fn apply_dark(theme: &mut Theme) {
    let background = color(0x262624);
    let foreground = color(0xf0eee6);
    let border = alpha(0xf0eee6, 0.12);
    let soft_border = alpha(0xf0eee6, 0.08);
    let primary = color(0xd97757);
    let primary_hover = color(0xe2886b);
    let primary_active = color(0xea997e);
    let secondary = color(0x30302e);
    let secondary_hover = color(0x3a3a37);
    let secondary_active = color(0x444440);
    let muted = color(0x30302e);
    let muted_foreground = color(0xa8a59c);
    let accent = color(0x3a3a37);
    let accent_foreground = color(0xf0eee6);
    let popover = color(0x30302e);
    let sidebar = color(0x1f1e1d);
    let sidebar_accent = color(0x30302e);
    let danger = color(0xe07a6e);
    let success = color(0x8fa870);
    let warning = color(0xd9a441);
    let info = color(0x7f9cc0);
    let ink = color(0x1f1e1d);
    let transparent = transparent_black();

    theme.background = background;
    theme.foreground = foreground;
    theme.primary = primary;
    theme.primary_foreground = ink;
    theme.primary_hover = primary_hover;
    theme.primary_active = primary_active;
    theme.secondary = secondary;
    theme.secondary_foreground = color(0xece9e1);
    theme.secondary_hover = secondary_hover;
    theme.secondary_active = secondary_active;
    theme.muted = muted;
    theme.muted_foreground = muted_foreground;
    theme.accent = accent;
    theme.accent_foreground = accent_foreground;
    theme.border = border;
    theme.input = alpha(0xf0eee6, 0.16);
    theme.ring = primary;
    theme.caret = primary;
    theme.popover = popover;
    theme.popover_foreground = foreground;
    theme.link = primary;
    theme.link_hover = primary_hover;
    theme.link_active = primary_active;
    theme.selection = alpha(0xd97757, 0.28);
    theme.overlay = alpha(0x000000, 0.55);
    theme.skeleton = color(0x30302e);
    theme.drag_border = primary;
    theme.drop_target = alpha(0xd97757, 0.22);
    theme.window_border = border;

    theme.danger = danger;
    theme.danger_foreground = ink;
    theme.danger_hover = color(0xe68c81);
    theme.danger_active = color(0xec9e94);
    theme.success = success;
    theme.success_foreground = ink;
    theme.success_hover = color(0x9cb87f);
    theme.success_active = color(0xa9c58d);
    theme.warning = warning;
    theme.warning_foreground = ink;
    theme.warning_hover = color(0xe2b257);
    theme.warning_active = color(0xe9bd6c);
    theme.info = info;
    theme.info_foreground = ink;
    theme.info_hover = color(0x8faccf);
    theme.info_active = color(0xa0badd);

    theme.button = secondary;
    theme.button_foreground = foreground;
    theme.button_hover = secondary_hover;
    theme.button_active = secondary_active;
    theme.button_primary = primary;
    theme.button_primary_foreground = ink;
    theme.button_primary_hover = primary_hover;
    theme.button_primary_active = primary_active;
    theme.button_secondary = secondary;
    theme.button_secondary_foreground = foreground;
    theme.button_secondary_hover = secondary_hover;
    theme.button_secondary_active = secondary_active;
    theme.button_danger = danger;
    theme.button_danger_foreground = ink;
    theme.button_danger_hover = color(0xe68c81);
    theme.button_danger_active = color(0xec9e94);
    theme.button_success = success;
    theme.button_success_foreground = ink;
    theme.button_success_hover = color(0x9cb87f);
    theme.button_success_active = color(0xa9c58d);
    theme.button_warning = warning;
    theme.button_warning_foreground = ink;
    theme.button_warning_hover = color(0xe2b257);
    theme.button_warning_active = color(0xe9bd6c);
    theme.button_info = info;
    theme.button_info_foreground = ink;
    theme.button_info_hover = color(0x8faccf);
    theme.button_info_active = color(0xa0badd);

    theme.sidebar = sidebar;
    theme.sidebar_foreground = foreground;
    theme.sidebar_accent = sidebar_accent;
    theme.sidebar_accent_foreground = foreground;
    theme.sidebar_border = soft_border;
    theme.sidebar_primary = primary;
    theme.sidebar_primary_foreground = ink;

    theme.colors.list = popover;
    theme.list_even = color(0x2b2b29);
    theme.list_head = color(0x333330);
    theme.list_hover = accent;
    theme.list_active = accent;
    theme.list_active_border = primary;
    theme.list_highlight_foreground = color(0xe0896a);
    theme.table = popover;
    theme.table_even = color(0x2b2b29);
    theme.table_head = color(0x333330);
    theme.table_head_foreground = muted_foreground;
    theme.table_foot = color(0x333330);
    theme.table_foot_foreground = muted_foreground;
    theme.table_hover = accent;
    theme.table_active = accent;
    theme.table_active_border = primary;
    theme.table_row_border = soft_border;
    theme.accordion = popover;
    theme.group_box = popover;
    theme.group_box_foreground = foreground;
    theme.description_list_label = popover;
    theme.description_list_label_foreground = foreground;

    theme.tab = transparent;
    theme.tab_active = popover;
    theme.tab_active_foreground = foreground;
    theme.tab_bar = sidebar;
    theme.tab_bar_segmented = secondary;
    theme.tab_foreground = color(0xc4c1b8);

    theme.switch = secondary_hover;
    theme.switch_thumb = foreground;
    theme.progress_bar = primary;
    theme.slider_bar = primary;
    theme.slider_thumb = foreground;
    theme.title_bar = sidebar;
    theme.title_bar_border = border;
    theme.status_bar = sidebar;
    theme.status_bar_border = border;
    theme.scrollbar = transparent;
    theme.scrollbar_thumb = alpha(0xf0eee6, 0.22);
    theme.scrollbar_thumb_hover = alpha(0xf0eee6, 0.35);

    theme.chart_1 = primary;
    theme.chart_2 = info;
    theme.chart_3 = success;
    theme.chart_4 = warning;
    theme.chart_5 = color(0xc08ba8);
    theme.chart_bullish = success;
    theme.chart_bearish = danger;
    theme.chart_grid = soft_border;

    theme.red = color(0xe07a6e);
    theme.red_light = color(0xef9185);
    theme.green = color(0x8fa870);
    theme.green_light = color(0xa8c088);
    theme.blue = color(0x7f9cc0);
    theme.blue_light = color(0x9cb6d6);
    theme.yellow = color(0xd9a441);
    theme.yellow_light = color(0xe9b95a);
    theme.magenta = color(0xc08ba8);
    theme.magenta_light = color(0xd4a0bd);
    theme.cyan = color(0x7fb3ac);
    theme.cyan_light = color(0x98c9c2);
}

pub fn apply(cx: &mut App) {
    let mode = resolved_mode(cx);
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
        if theme.mode.is_dark() {
            apply_dark(theme);
        } else {
            apply_light(theme);
        }
    });
}

pub fn init(cx: &mut App) {
    apply(cx);
}

pub fn set_preference(preference: &str, cx: &mut App) {
    prefs::set_theme_preference(preference);
    apply(cx);
}

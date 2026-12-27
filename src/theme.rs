//! App theme: semantic tokens and the two palettes that fill them.
//!
//! Raw colour values live only in [`LIGHT`] and [`DARK`]; everything else in
//! the app reads the component library's theme, which [`apply`] fills from one
//! palette. Borders and scrollbars are ink at fixed alphas, so they follow the
//! palette's ink without being restated.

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

/// A colour token: a hex value and the alpha it carries.
#[derive(Clone, Copy)]
struct Tone {
    hex: u32,
    alpha: f32,
}

const fn tone(hex: u32) -> Tone {
    Tone { hex, alpha: 1.0 }
}

const fn soft(hex: u32, alpha: f32) -> Tone {
    Tone { hex, alpha }
}

impl Tone {
    fn hsla(self) -> Hsla {
        self.at(self.alpha)
    }

    fn at(self, alpha: f32) -> Hsla {
        let rgba: gpui::Rgba = rgb(self.hex);
        Hsla::from(rgba).opacity(alpha)
    }
}

/// Every colour the app names, by the role it plays.
struct Palette {
    /// Page background.
    surface: Tone,
    /// Popovers, cards, lists: what sits above the page.
    surface_raised: Tone,
    /// Sidebars, table heads, title and status bars.
    surface_sunken: Tone,
    /// Quiet fills: hovered rows, secondary buttons.
    surface_muted: Tone,
    surface_muted_hover: Tone,
    surface_muted_pressed: Tone,
    /// A selected or emphasised fill (the lighter surface under accents).
    surface_accent: Tone,
    /// An emphasised row fill: the accent surface or the muted one, by mode.
    surface_hover: Tone,
    /// Skeleton fill.
    surface_inset: Tone,
    /// Alternating rows in lists and tables.
    surface_even: Tone,
    /// Table heads and feet.
    surface_head: Tone,
    /// The selected row of the sidebar.
    surface_sidebar_accent: Tone,
    /// Panels that mirror the sidebar in light mode and the page in dark.
    surface_panel: Tone,
    /// A switch that is off.
    switch_off: Tone,

    /// Primary text.
    ink: Tone,
    /// Text on muted fills.
    ink_secondary: Tone,
    /// Quiet text: hints, timestamps, labels.
    ink_muted: Tone,
    /// Inactive tab text.
    ink_tab: Tone,
    /// A highlighted entry's text.
    ink_highlight: Tone,
    /// Text on an accent or status fill.
    ink_inverse: Tone,
    /// Handles and thumbs drawn on a track.
    ink_handle: Tone,
    /// Text on the accent surface (not on the accent fill).
    ink_accent: Tone,

    /// The accent: buttons, links, selection borders.
    accent: Tone,
    accent_hover: Tone,
    accent_pressed: Tone,
    /// Text selection behind the accent.
    selection: Tone,
    /// A drop target's wash.
    drop_target: Tone,

    danger: Tone,
    danger_hover: Tone,
    danger_pressed: Tone,
    success: Tone,
    success_hover: Tone,
    success_pressed: Tone,
    warning: Tone,
    warning_hover: Tone,
    warning_pressed: Tone,
    info: Tone,
    info_hover: Tone,
    info_pressed: Tone,

    /// The wash behind a modal or a palette.
    scrim: Tone,

    /// Charts and the named colour ramp.
    series_5: Tone,
    red: Tone,
    red_light: Tone,
    green: Tone,
    green_light: Tone,
    blue: Tone,
    blue_light: Tone,
    yellow: Tone,
    yellow_light: Tone,
    magenta: Tone,
    magenta_light: Tone,
    cyan: Tone,
    cyan_light: Tone,
}

const LIGHT: Palette = Palette {
    surface: tone(0xfaf9f5),
    surface_raised: tone(0xffffff),
    surface_sunken: tone(0xf5f3ec),
    surface_muted: tone(0xf0eee6),
    surface_muted_hover: tone(0xe7e3d8),
    surface_muted_pressed: tone(0xded9cc),
    surface_accent: tone(0xefece3),
    surface_hover: tone(0xf0eee6),
    surface_inset: tone(0xefece3),
    surface_even: tone(0xfaf9f5),
    surface_head: tone(0xf5f3ec),
    surface_sidebar_accent: tone(0xebe8de),
    surface_panel: tone(0xf5f3ec),
    switch_off: tone(0xd8d4c8),

    ink: tone(0x141413),
    ink_secondary: tone(0x3d3d3a),
    ink_muted: tone(0x6b6a64),
    ink_tab: tone(0x40403b),
    ink_highlight: tone(0xb85c3f),
    ink_inverse: tone(0xffffff),
    ink_handle: tone(0xffffff),
    ink_accent: tone(0x2b2b28),

    accent: tone(0xb85c3f),
    accent_hover: tone(0xa94f34),
    accent_pressed: tone(0x97452d),
    selection: soft(0xb85c3f, 0.20),
    drop_target: soft(0xb85c3f, 0.18),

    danger: tone(0xbf4d43),
    danger_hover: tone(0xad443b),
    danger_pressed: tone(0x9b3c34),
    success: tone(0x5c7a4a),
    success_hover: tone(0x526e42),
    success_pressed: tone(0x49623b),
    warning: tone(0x96601a),
    warning_hover: tone(0x855517),
    warning_pressed: tone(0x744b14),
    info: tone(0x4f6b8a),
    info_hover: tone(0x465f7a),
    info_pressed: tone(0x3d536b),

    scrim: soft(0x141413, 0.35),

    series_5: tone(0x8a5a76),
    red: tone(0xbf4d43),
    red_light: tone(0xd97a70),
    green: tone(0x5c7a4a),
    green_light: tone(0x8fa870),
    blue: tone(0x4f6b8a),
    blue_light: tone(0x7f9cc0),
    yellow: tone(0x96601a),
    yellow_light: tone(0xd9a441),
    magenta: tone(0x8a5a76),
    magenta_light: tone(0xc08ba8),
    cyan: tone(0x4f7470),
    cyan_light: tone(0x7fb3ac),
};

const DARK: Palette = Palette {
    surface: tone(0x262624),
    surface_raised: tone(0x30302e),
    surface_sunken: tone(0x1f1e1d),
    surface_muted: tone(0x30302e),
    surface_muted_hover: tone(0x3a3a37),
    surface_muted_pressed: tone(0x444440),
    surface_accent: tone(0x3a3a37),
    surface_hover: tone(0x3a3a37),
    surface_inset: tone(0x30302e),
    surface_even: tone(0x2b2b29),
    surface_head: tone(0x333330),
    surface_sidebar_accent: tone(0x30302e),
    surface_panel: tone(0x30302e),
    switch_off: tone(0x3a3a37),

    ink: tone(0xf0eee6),
    ink_secondary: tone(0xece9e1),
    ink_muted: tone(0xa8a59c),
    ink_tab: tone(0xc4c1b8),
    ink_highlight: tone(0xe0896a),
    ink_inverse: tone(0x1f1e1d),
    ink_handle: tone(0xf0eee6),
    ink_accent: tone(0xf0eee6),

    accent: tone(0xd97757),
    accent_hover: tone(0xe2886b),
    accent_pressed: tone(0xea997e),
    selection: soft(0xd97757, 0.28),
    drop_target: soft(0xd97757, 0.22),

    danger: tone(0xe07a6e),
    danger_hover: tone(0xe68c81),
    danger_pressed: tone(0xec9e94),
    success: tone(0x8fa870),
    success_hover: tone(0x9cb87f),
    success_pressed: tone(0xa9c58d),
    warning: tone(0xd9a441),
    warning_hover: tone(0xe2b257),
    warning_pressed: tone(0xe9bd6c),
    info: tone(0x7f9cc0),
    info_hover: tone(0x8faccf),
    info_pressed: tone(0xa0badd),

    scrim: soft(0x000000, 0.55),

    series_5: tone(0xc08ba8),
    red: tone(0xe07a6e),
    red_light: tone(0xef9185),
    green: tone(0x8fa870),
    green_light: tone(0xa8c088),
    blue: tone(0x7f9cc0),
    blue_light: tone(0x9cb6d6),
    yellow: tone(0xd9a441),
    yellow_light: tone(0xe9b95a),
    magenta: tone(0xc08ba8),
    magenta_light: tone(0xd4a0bd),
    cyan: tone(0x7fb3ac),
    cyan_light: tone(0x98c9c2),
};

/// Alpha a border, an input outline and a scrollbar carry over the ink.
const BORDER_ALPHA: f32 = 0.12;
const SOFT_BORDER_ALPHA: f32 = 0.08;
const INPUT_ALPHA: f32 = 0.16;
const SCROLLBAR_ALPHA: f32 = 0.22;
const SCROLLBAR_HOVER_ALPHA: f32 = 0.35;

fn apply_palette(theme: &mut Theme, p: &Palette) {
    let border = p.ink.at(BORDER_ALPHA);
    let soft_border = p.ink.at(SOFT_BORDER_ALPHA);
    let transparent = transparent_black();

    theme.background = p.surface.hsla();
    theme.foreground = p.ink.hsla();
    theme.primary = p.accent.hsla();
    theme.primary_foreground = p.ink_inverse.hsla();
    theme.primary_hover = p.accent_hover.hsla();
    theme.primary_active = p.accent_pressed.hsla();
    theme.secondary = p.surface_muted.hsla();
    theme.secondary_foreground = p.ink_secondary.hsla();
    theme.secondary_hover = p.surface_muted_hover.hsla();
    theme.secondary_active = p.surface_muted_pressed.hsla();
    theme.muted = p.surface_muted.hsla();
    theme.muted_foreground = p.ink_muted.hsla();
    theme.accent = p.surface_accent.hsla();
    theme.accent_foreground = p.ink_accent.hsla();
    theme.border = border;
    theme.input = p.ink.at(INPUT_ALPHA);
    theme.ring = p.accent.hsla();
    theme.caret = p.accent.hsla();
    theme.popover = p.surface_raised.hsla();
    theme.popover_foreground = p.ink.hsla();
    theme.link = p.accent.hsla();
    theme.link_hover = p.accent_hover.hsla();
    theme.link_active = p.accent_pressed.hsla();
    theme.selection = p.selection.hsla();
    theme.overlay = p.scrim.hsla();
    theme.skeleton = p.surface_inset.hsla();
    theme.drag_border = p.accent.hsla();
    theme.drop_target = p.drop_target.hsla();
    theme.window_border = border;

    theme.danger = p.danger.hsla();
    theme.danger_foreground = p.ink_inverse.hsla();
    theme.danger_hover = p.danger_hover.hsla();
    theme.danger_active = p.danger_pressed.hsla();
    theme.success = p.success.hsla();
    theme.success_foreground = p.ink_inverse.hsla();
    theme.success_hover = p.success_hover.hsla();
    theme.success_active = p.success_pressed.hsla();
    theme.warning = p.warning.hsla();
    theme.warning_foreground = p.ink_inverse.hsla();
    theme.warning_hover = p.warning_hover.hsla();
    theme.warning_active = p.warning_pressed.hsla();
    theme.info = p.info.hsla();
    theme.info_foreground = p.ink_inverse.hsla();
    theme.info_hover = p.info_hover.hsla();
    theme.info_active = p.info_pressed.hsla();

    theme.button = p.surface_muted.hsla();
    theme.button_foreground = p.ink.hsla();
    theme.button_hover = p.surface_muted_hover.hsla();
    theme.button_active = p.surface_muted_pressed.hsla();
    theme.button_primary = p.accent.hsla();
    theme.button_primary_foreground = p.ink_inverse.hsla();
    theme.button_primary_hover = p.accent_hover.hsla();
    theme.button_primary_active = p.accent_pressed.hsla();
    theme.button_secondary = p.surface_muted.hsla();
    theme.button_secondary_foreground = p.ink.hsla();
    theme.button_secondary_hover = p.surface_muted_hover.hsla();
    theme.button_secondary_active = p.surface_muted_pressed.hsla();
    theme.button_danger = p.danger.hsla();
    theme.button_danger_foreground = p.ink_inverse.hsla();
    theme.button_danger_hover = p.danger_hover.hsla();
    theme.button_danger_active = p.danger_pressed.hsla();
    theme.button_success = p.success.hsla();
    theme.button_success_foreground = p.ink_inverse.hsla();
    theme.button_success_hover = p.success_hover.hsla();
    theme.button_success_active = p.success_pressed.hsla();
    theme.button_warning = p.warning.hsla();
    theme.button_warning_foreground = p.ink_inverse.hsla();
    theme.button_warning_hover = p.warning_hover.hsla();
    theme.button_warning_active = p.warning_pressed.hsla();
    theme.button_info = p.info.hsla();
    theme.button_info_foreground = p.ink_inverse.hsla();
    theme.button_info_hover = p.info_hover.hsla();
    theme.button_info_active = p.info_pressed.hsla();

    theme.sidebar = p.surface_sunken.hsla();
    theme.sidebar_foreground = p.ink.hsla();
    theme.sidebar_accent = p.surface_sidebar_accent.hsla();
    theme.sidebar_accent_foreground = p.ink_accent.hsla();
    theme.sidebar_border = soft_border;
    theme.sidebar_primary = p.accent.hsla();
    theme.sidebar_primary_foreground = p.ink_inverse.hsla();

    theme.colors.list = p.surface_raised.hsla();
    theme.list_even = p.surface_even.hsla();
    theme.list_head = p.surface_head.hsla();
    theme.list_hover = p.surface_hover.hsla();
    theme.list_active = p.surface_accent.hsla();
    theme.list_active_border = p.accent.hsla();
    theme.list_highlight_foreground = p.ink_highlight.hsla();
    theme.table = p.surface_raised.hsla();
    theme.table_even = p.surface_even.hsla();
    theme.table_head = p.surface_head.hsla();
    theme.table_head_foreground = p.ink_muted.hsla();
    theme.table_foot = p.surface_head.hsla();
    theme.table_foot_foreground = p.ink_muted.hsla();
    theme.table_hover = p.surface_hover.hsla();
    theme.table_active = p.surface_accent.hsla();
    theme.table_active_border = p.accent.hsla();
    theme.table_row_border = soft_border;
    theme.accordion = p.surface_raised.hsla();
    theme.group_box = p.surface_panel.hsla();
    theme.group_box_foreground = p.ink.hsla();
    theme.description_list_label = p.surface_panel.hsla();
    theme.description_list_label_foreground = p.ink.hsla();

    theme.tab = transparent;
    theme.tab_active = p.surface_raised.hsla();
    theme.tab_active_foreground = p.ink.hsla();
    theme.tab_bar = p.surface_sunken.hsla();
    theme.tab_bar_segmented = p.surface_muted.hsla();
    theme.tab_foreground = p.ink_tab.hsla();

    theme.switch = p.switch_off.hsla();
    theme.switch_thumb = p.ink_handle.hsla();
    theme.progress_bar = p.accent.hsla();
    theme.slider_bar = p.accent.hsla();
    theme.slider_thumb = p.ink_handle.hsla();
    theme.title_bar = p.surface_sunken.hsla();
    theme.title_bar_border = border;
    theme.status_bar = p.surface_sunken.hsla();
    theme.status_bar_border = border;
    theme.scrollbar = transparent;
    theme.scrollbar_thumb = p.ink.at(SCROLLBAR_ALPHA);
    theme.scrollbar_thumb_hover = p.ink.at(SCROLLBAR_HOVER_ALPHA);

    theme.chart_1 = p.accent.hsla();
    theme.chart_2 = p.info.hsla();
    theme.chart_3 = p.success.hsla();
    theme.chart_4 = p.warning.hsla();
    theme.chart_5 = p.series_5.hsla();
    theme.chart_bullish = p.success.hsla();
    theme.chart_bearish = p.danger.hsla();
    theme.chart_grid = soft_border;

    theme.red = p.red.hsla();
    theme.red_light = p.red_light.hsla();
    theme.green = p.green.hsla();
    theme.green_light = p.green_light.hsla();
    theme.blue = p.blue.hsla();
    theme.blue_light = p.blue_light.hsla();
    theme.yellow = p.yellow.hsla();
    theme.yellow_light = p.yellow_light.hsla();
    theme.magenta = p.magenta.hsla();
    theme.magenta_light = p.magenta_light.hsla();
    theme.cyan = p.cyan.hsla();
    theme.cyan_light = p.cyan_light.hsla();
}

/// Chrome drawn over user media (a thumbnail's badge): the same in both
/// appearances, because the media behind it is not the theme's to predict.
pub fn media_scrim() -> Hsla {
    soft(0x000000, 0.50).hsla()
}

pub fn media_ink() -> Hsla {
    tone(0xffffff).hsla()
}

fn palette_for(mode: ThemeMode) -> &'static Palette {
    if mode.is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn apply(cx: &mut App) {
    let mode = resolved_mode(cx);
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
        let palette = palette_for(theme.mode);
        apply_palette(theme, palette);
    });
}

pub fn init(cx: &mut App) {
    apply(cx);
}

pub fn set_preference(preference: &str, cx: &mut App) {
    prefs::set_theme_preference(preference);
    apply(cx);
}

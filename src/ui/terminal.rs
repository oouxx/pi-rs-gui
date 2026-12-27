use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Font,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Render, ScrollDelta, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use vt100::{Color as TermColor, Parser, Screen};

use crate::backend::Backend;
use crate::chat_store::{ChatEvent, ChatStore, ToastVariant};
use crate::i18n::t;
use crate::service;
use crate::ui::root::AppRoot;

const ANSI_LIGHT: [u32; 16] = [
    0x1f1e1d, 0xbf4d43, 0x5c7a4a, 0x96601a, 0x4f6b8a, 0x8a5a76, 0x4f7470, 0xd9d6cc, 0x75736b,
    0xd0655a, 0x72925c, 0xb57a2a, 0x5f7ea3, 0xa36c8d, 0x5f8783, 0xfaf9f5,
];

const ANSI_DARK: [u32; 16] = [
    0x1f1e1d, 0xe07a6e, 0x8fa870, 0xd9a441, 0x7f9cc0, 0xc08ba8, 0x7fb3ac, 0xd8d4ca, 0x8d8b83,
    0xef9185, 0xa8c088, 0xe9b95a, 0x9cb6d6, 0xd4a0bd, 0x98c9c2, 0xf5f3ec,
];

const FONT_SIZE: f32 = 13.0;
const ROW_HEIGHT: f32 = 18.0;

#[derive(Clone, Debug)]
pub enum TerminalEvent {
    ClosePanel,
}

struct TerminalTab {
    id: String,
    title: String,
    parser: Parser,
    has_output: bool,
    cols: u16,
    rows: u16,
}

pub struct TerminalDock {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    shell: gpui::WeakEntity<AppRoot>,
    tabs: Vec<TerminalTab>,
    active_id: Option<String>,
    starting: bool,
    focus_handle: FocusHandle,
    grid_cols: u16,
    grid_rows: u16,
    session_gen: u64,
    input_tx: tokio::sync::mpsc::UnboundedSender<(String, String)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TerminalEvent> for TerminalDock {}

impl TerminalDock {
    pub fn new(
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat: Entity<ChatStore>,
        shell: gpui::WeakEntity<AppRoot>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let (input_tx, mut input_rx) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
        let writer_backend = backend.clone();
        cx.spawn(async move |_this, _cx| {
            while let Some((session_id, data)) = input_rx.recv().await {
                let backend = writer_backend.clone();
                let store = backend.store().clone();
                let _ = backend
                    .run(async move { service::terminal_write(&store, session_id, data).await })
                    .await;
            }
        })
        .detach();
        let subscriptions = vec![cx.subscribe(&chat, |this, _, event: &ChatEvent, cx| {
            if let ChatEvent::TerminalOutput { session_id, data } = event {
                this.on_output(session_id, data, cx);
            }
        })];
        Self {
            backend,
            chat,
            shell,
            tabs: vec![],
            active_id: None,
            starting: false,
            focus_handle,
            grid_cols: 80,
            grid_rows: 24,
            session_gen: 0,
            input_tx,
            _subscriptions: subscriptions,
        }
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        if self.tabs.is_empty() && !self.starting {
            self.start_tab(cx);
        }
        cx.notify();
    }

    /// Start another shell tab in the dock.
    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        self.start_tab(cx);
        cx.notify();
    }

    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        let had_sessions = !self.tabs.is_empty() || self.starting;
        self.session_gen = self.session_gen.wrapping_add(1);
        self.tabs.clear();
        self.active_id = None;
        self.starting = false;
        if had_sessions {
            let backend = self.backend.clone();
            cx.spawn(async move |_this, _cx| {
                let store = backend.store().clone();
                let _ = backend
                    .run(async move { service::terminal_stop_all(&store).await })
                    .await;
            })
            .detach();
        }
        cx.notify();
    }

    fn start_tab(&mut self, cx: &mut Context<Self>) {
        if self.starting {
            return;
        }
        self.starting = true;
        let cwd = self.chat.read(cx).active_cwd();
        let base = cwd
            .as_deref()
            .and_then(|path| path.rsplit('/').next())
            .filter(|name| !name.is_empty())
            .unwrap_or("terminal")
            .to_string();
        let title = if self.tabs.is_empty() {
            base
        } else {
            format!("{} {}", base, self.tabs.len() + 1)
        };
        let rows = self.grid_rows.max(1);
        let cols = self.grid_cols.max(1);
        let gen = self.session_gen;
        let backend = self.backend.clone();
        let shell = self.shell.clone();
        cx.spawn(async move |this, cx| {
            let store = backend.store().clone();
            let result = backend
                .run(async move { service::terminal_start(&store, cwd).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.session_gen != gen {
                    if let Ok(id) = result {
                        this.stop_session(id, cx);
                    }
                    return;
                }
                this.starting = false;
                match result {
                    Ok(id) => {
                        let parser = Parser::new(rows, cols, 2000);
                        this.tabs.push(TerminalTab {
                            id: id.clone(),
                            title,
                            parser,
                            has_output: false,
                            cols,
                            rows,
                        });
                        this.active_id = Some(id.clone());
                        this.resize_session(id, cols, rows, cx);
                    }
                    Err(error) => {
                        let _ = shell.update(cx, |root, cx| {
                            root.toast(
                                ToastVariant::Error,
                                t("terminal.startFailed"),
                                Some(error.to_string()),
                                cx,
                            );
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn stop_session(&self, id: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |_this, _cx| {
            let store = backend.store().clone();
            let _ = backend
                .run(async move { service::terminal_stop(&store, id).await })
                .await;
        })
        .detach();
    }

    fn resize_session(&self, id: String, cols: u16, rows: u16, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |_this, _cx| {
            let store = backend.store().clone();
            let _ = backend
                .run(async move { service::terminal_resize(&store, id, cols, rows).await })
                .await;
        })
        .detach();
    }

    fn close_tab(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.active_id.as_deref() == Some(id.as_str()) {
            self.active_id = self.tabs.last().map(|tab| tab.id.clone());
            self.sync_active_size(cx);
        }
        self.stop_session(id, cx);
        cx.notify();
    }

    fn set_active(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_id.as_deref() != Some(id.as_str()) {
            self.active_id = Some(id);
            self.sync_active_size(cx);
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn sync_active_size(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        let cols = self.grid_cols.max(1);
        let rows = self.grid_rows.max(1);
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        if tab.cols == cols && tab.rows == rows {
            return;
        }
        tab.cols = cols;
        tab.rows = rows;
        tab.parser.set_size(rows, cols);
        self.resize_session(id, cols, rows, cx);
    }

    fn on_output(&mut self, session_id: &str, data: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == session_id) else {
            return;
        };
        tab.parser.process(data.as_bytes());
        if !data.is_empty() {
            tab.has_output = true;
        }
        cx.notify();
    }

    fn active_tab(&self) -> Option<&TerminalTab> {
        let id = self.active_id.as_deref()?;
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn active_tab_mut(&mut self) -> Option<&mut TerminalTab> {
        let id = self.active_id.clone()?;
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn send_input(&mut self, data: &str) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        if data.is_empty() {
            return;
        }
        let _ = self.input_tx.send((id, data.to_string()));
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let bracketed = self
            .active_tab()
            .map(|tab| tab.parser.screen().bracketed_paste())
            .unwrap_or(false);
        let payload = if bracketed {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text
        };
        self.send_input(&payload);
    }

    fn scroll_active(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let current = tab.parser.screen().scrollback() as i64;
        let next = (current + i64::from(delta)).max(0);
        tab.parser.set_scrollback(next as usize);
        cx.notify();
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_id.is_none() {
            return;
        }
        let keystroke = &event.keystroke;
        if is_global_shortcut(keystroke, cx) {
            return;
        }
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.to_lowercase();
        if (modifiers.platform || (modifiers.control && modifiers.shift)) && key == "v" {
            cx.stop_propagation();
            self.paste_clipboard(cx);
            return;
        }
        if modifiers.platform {
            if key == "c" {
                cx.stop_propagation();
            }
            return;
        }
        if modifiers.control {
            if let Some(byte) = control_byte(&key) {
                cx.stop_propagation();
                self.send_input(&(byte as char).to_string());
                return;
            }
        }
        let app_cursor = self
            .active_tab()
            .map(|tab| tab.parser.screen().application_cursor())
            .unwrap_or(false);
        let special = match key.as_str() {
            "enter" => Some("\r".to_string()),
            "backspace" => Some("\x7f".to_string()),
            "tab" => Some(
                if modifiers.shift {
                    "\x1b[Z"
                } else {
                    "\t"
                }
                .to_string(),
            ),
            "escape" => Some("\x1b".to_string()),
            "up" => Some(cursor_sequence(app_cursor, 'A')),
            "down" => Some(cursor_sequence(app_cursor, 'B')),
            "right" => Some(cursor_sequence(app_cursor, 'C')),
            "left" => Some(cursor_sequence(app_cursor, 'D')),
            "home" => Some("\x1b[H".to_string()),
            "end" => Some("\x1b[F".to_string()),
            "delete" => Some("\x1b[3~".to_string()),
            "insert" => Some("\x1b[2~".to_string()),
            "pageup" => {
                cx.stop_propagation();
                self.scroll_active(i32::from(self.grid_rows.max(1)), cx);
                return;
            }
            "pagedown" => {
                cx.stop_propagation();
                self.scroll_active(-i32::from(self.grid_rows.max(1)), cx);
                return;
            }
            _ => None,
        };
        if let Some(sequence) = special {
            cx.stop_propagation();
            self.send_input(&sequence);
            return;
        }
        if let Some(text) = keystroke.key_char.clone().filter(|text| !text.is_empty()) {
            cx.stop_propagation();
            self.send_input(&text);
            return;
        }
        if key == "space" {
            cx.stop_propagation();
            self.send_input(" ");
        }
    }

    fn on_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => delta.y / px(ROW_HEIGHT),
        };
        if lines == 0.0 {
            return;
        }
        let delta = if lines < 0.0 {
            (-lines).ceil() as i32
        } else {
            -(lines.ceil() as i32)
        };
        self.scroll_active(delta, cx);
    }

    fn render_tab_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let active_id = self.active_id.clone();
        let mut tabs = h_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_0p5()
            .overflow_hidden();
        for tab in &self.tabs {
            let active = active_id.as_deref() == Some(tab.id.as_str());
            let id_for_click = tab.id.clone();
            let id_for_close = tab.id.clone();
            tabs = tabs.child(
                h_flex()
                    .id(SharedString::from(format!("terminal-tab-{}", tab.id)))
                    .h(px(24.))
                    .px_2()
                    .gap_1()
                    .rounded_md()
                    .items_center()
                    .cursor_pointer()
                    .when(active, |el| {
                        el.bg(theme.muted).text_color(theme.foreground)
                    })
                    .when(!active, |el| el.text_color(theme.muted_foreground))
                    .hover(|style| style.bg(theme.muted))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_active(id_for_click.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .max_w(px(120.))
                            .truncate()
                            .text_xs()
                            .child(tab.title.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "terminal-tab-close-{}",
                                tab.id
                            )))
                            .size(px(16.))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|style| style.bg(theme.accent))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(id_for_close.clone(), cx);
                            }))
                            .child(Icon::new(IconName::X).size(px(10.))),
                    ),
            );
        }
        h_flex()
            .h(px(32.))
            .px_2()
            .gap_1()
            .flex_shrink_0()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                Icon::new(IconName::SquareTerminal)
                    .size(px(13.))
                    .text_color(theme.muted_foreground),
            )
            .child(tabs)
            .child(
                Button::new("terminal-new-tab")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::Plus).size(px(12.)))
                    .tooltip(t("terminal.new"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start_tab(cx);
                    })),
            )
            .child(
                Button::new("terminal-close-panel")
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::ChevronDown).size(px(13.)))
                    .tooltip(t("terminal.closePanel"))
                    .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                        cx.emit(TerminalEvent::ClosePanel);
                    })),
            )
            .into_any_element()
    }

    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let font = Font {
            family: theme.mono_font_family.clone(),
            ..Default::default()
        };
        let font_id = window.text_system().resolve_font(&font);
        let cell_width = window
            .text_system()
            .ch_advance(font_id, px(FONT_SIZE))
            .unwrap_or(px(7.8));
        let cell_width_f32 = f32::from(cell_width).max(1.0);

        let show_starting = match self.active_tab() {
            Some(tab) => !tab.has_output,
            None => self.starting,
        };

        let grid: AnyElement = match self.active_tab() {
            Some(tab) => render_screen(
                tab.parser.screen(),
                &theme,
                dark,
                cell_width_f32,
            ),
            None => div().size_full().into_any_element(),
        };

        let mut body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(theme.background)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                    this.focus_handle.focus(window, cx);
                }),
            )
            .on_scroll(cx.listener(Self::on_scroll))
            .child(grid);

        if show_starting {
            body = body.child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t("terminal.starting")),
                    ),
            );
        }

        let weak = cx.entity().downgrade();
        let row_height = ROW_HEIGHT;
        body.on_children_prepainted(move |bounds, _window, app| {
            let Some(bounds) = bounds.first() else {
                return;
            };
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            let cols = ((width / cell_width_f32).floor() as i64).clamp(1, 500) as u16;
            let rows = ((height / row_height).floor() as i64).clamp(1, 300) as u16;
            if let Some(dock) = weak.upgrade() {
                let _ = dock.update(app, |this, cx| {
                    if this.grid_cols == cols && this.grid_rows == rows {
                        return;
                    }
                    this.grid_cols = cols;
                    this.grid_rows = rows;
                    this.sync_active_size(cx);
                    cx.notify();
                });
            }
        })
        .into_any_element()
    }
}

impl Render for TerminalDock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tab_bar = self.render_tab_bar(cx);
        let body = self.render_body(window, cx);
        v_flex()
            .size_full()
            .min_h_0()
            .bg(theme.background)
            .child(tab_bar)
            .child(body)
    }
}

fn cursor_sequence(application_cursor: bool, code: char) -> String {
    if application_cursor {
        format!("\x1bO{code}")
    } else {
        format!("\x1b[{code}")
    }
}

fn control_byte(key: &str) -> Option<u8> {
    match key {
        "space" | "@" => Some(0),
        "[" => Some(27),
        "\\" => Some(28),
        "]" => Some(29),
        "^" => Some(30),
        "_" => Some(31),
        "?" => Some(127),
        _ => {
            let mut chars = key.chars();
            let ch = chars.next()?;
            if chars.next().is_some() || !ch.is_ascii_alphabetic() {
                return None;
            }
            Some((ch as u8) & 0x1f)
        }
    }
}

fn is_global_shortcut(keystroke: &gpui::Keystroke, cx: &App) -> bool {
    crate::keybindings::definitions().iter().any(|definition| {
        let binding = crate::keybindings::binding(definition.id);
        crate::keybindings::matches(keystroke, cx, &binding)
    })
}

fn ansi_palette(index: u8, dark: bool) -> Hsla {
    if index < 16 {
        let palette = if dark { ANSI_DARK } else { ANSI_LIGHT };
        return gpui::rgb(palette[usize::from(index)]).into();
    }
    if index < 232 {
        let value = index - 16;
        let levels = [0u8, 95, 135, 175, 215, 255];
        let r = levels[usize::from(value / 36)];
        let g = levels[usize::from((value / 6) % 6)];
        let b = levels[usize::from(value % 6)];
        return gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into();
    }
    let level = 8u8.saturating_add((index - 232).saturating_mul(10));
    gpui::rgb((u32::from(level) << 16) | (u32::from(level) << 8) | u32::from(level)).into()
}

fn resolve_color(color: TermColor, dark: bool, bold: bool) -> Option<Hsla> {
    match color {
        TermColor::Default => None,
        TermColor::Idx(index) => {
            let mut index = index;
            if bold && index < 8 {
                index += 8;
            }
            Some(ansi_palette(index, dark))
        }
        TermColor::Rgb(r, g, b) => {
            Some(gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into())
        }
    }
}

struct Run {
    text: String,
    cols: u16,
    fg: Hsla,
    bg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
}

fn render_screen(
    screen: &Screen,
    theme: &gpui_kit::component::theme::Theme,
    dark: bool,
    cell_width: f32,
) -> AnyElement {
    let (rows, cols) = screen.size();
    let cursor = screen.cursor_position();
    let cursor_visible = !screen.hide_cursor() && screen.scrollback() == 0;
    let font_size = px(FONT_SIZE);
    let row_height = px(ROW_HEIGHT);
    let mut grid = v_flex()
        .w_full()
        .h_full()
        .overflow_hidden()
        .bg(theme.background);

    for row in 0..rows {
        let mut runs: Vec<Run> = Vec::new();
        for col in 0..cols {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let bold = cell.bold();
            let inverse = cell.inverse();
            let mut fg = resolve_color(cell.fgcolor(), dark, bold).unwrap_or(theme.foreground);
            let mut bg = resolve_color(cell.bgcolor(), dark, false).unwrap_or(theme.background);
            if inverse {
                std::mem::swap(&mut fg, &mut bg);
            }
            let italic = cell.italic();
            let underline = cell.underline();
            let contents = cell.contents();
            let text = if contents.is_empty() {
                " ".to_string()
            } else {
                contents
            };
            let width = if cell.is_wide() { 2 } else { 1 };
            if let Some(last) = runs.last_mut() {
                if last.fg == fg
                    && last.bg == bg
                    && last.bold == bold
                    && last.italic == italic
                    && last.underline == underline
                {
                    last.text.push_str(&text);
                    last.cols += width;
                    continue;
                }
            }
            runs.push(Run {
                text,
                cols: width,
                fg,
                bg,
                bold,
                italic,
                underline,
            });
        }

        let mut row_el = h_flex()
            .relative()
            .w_full()
            .h(row_height)
            .flex_shrink_0()
            .items_center()
            .overflow_hidden();
        for run in runs {
            let mut run_el = div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .overflow_hidden()
                .h(row_height)
                .w(px(run.cols as f32 * cell_width))
                .text_size(font_size)
                .line_height(row_height)
                .font_family(theme.mono_font_family.clone())
                .text_color(run.fg)
                .bg(run.bg)
                .whitespace_nowrap()
                .child(SharedString::from(run.text));
            if run.bold {
                run_el = run_el.font_weight(FontWeight::BOLD);
            }
            if run.italic {
                run_el = run_el.italic();
            }
            if run.underline {
                run_el = run_el.underline();
            }
            row_el = row_el.child(run_el);
        }
        if cursor_visible && cursor.0 == row {
            let cursor_col = cursor.1.min(cols.saturating_sub(1));
            let wide = screen
                .cell(cursor.0, cursor_col)
                .map(|cell| cell.is_wide())
                .unwrap_or(false);
            let cursor_width = if wide { 2.0 } else { 1.0 };
            row_el = row_el.child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(cursor_col as f32 * cell_width))
                    .w(px(cursor_width * cell_width))
                    .h(row_height)
                    .bg(theme.foreground.opacity(0.28)),
            );
        }
        grid = grid.child(row_el);
    }

    grid.into_any_element()
}

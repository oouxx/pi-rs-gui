extern crate gpui_kit as gpui;

mod backend;
mod chat_model;
mod chat_store;
mod commands;
mod i18n;
mod i18n_table;
mod keybindings;
mod prefs;
mod service;
mod state;
mod theme;
mod ui;
mod updater;

use gpui::*;

/// GUI apps launched from Finder inherit launchd's minimal PATH, so tools
/// installed by Homebrew/nvm (`npx`, `node`, …) are invisible to MCP servers
/// and child processes. Hydrate PATH from the user's login shell once.
#[cfg(unix)]
fn hydrate_path_from_login_shell() {
    use std::process::{Command, Stdio};

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
    let Ok(output) = Command::new(&shell)
        .args(["-ilc", "printf '__PI_PATH__%s\\n' \"$PATH\""])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    if let Some(line) = text
        .lines()
        .rev()
        .find(|line| line.starts_with("__PI_PATH__"))
    {
        let path = line.trim_start_matches("__PI_PATH__").trim();
        if !path.is_empty() {
            std::env::set_var("PATH", path);
        }
    }
}

/// Mirror panics into the diagnostic log. A panic inside a tokio task only
/// reaches stderr, which a Finder launch discards — leaving a turn silently
/// dead with no trace. The default hook still runs afterwards.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_string());
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        state::logging::write_line("PANIC", &format!("{message} ({location})"));
        default_hook(info);
    }));
}

fn main() {
    install_panic_hook();

    #[cfg(unix)]
    hydrate_path_from_login_shell();

    prefs::init();

    let (backend, runtime, events) = backend::Backend::start().expect("failed to start backend");

    // Warm the selected session's actor at startup so actor-backed queries
    // (slash commands, session info) work before the first message.
    runtime.spawn({
        let store = backend.store().clone();
        async move {
            let _ = store.ensure_selected_actor().await;
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(5 * 60));
            tick.tick().await;
            loop {
                tick.tick().await;
                store.evict_idle_actors().await;
            }
        }
    });

    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    let store_for_exit = backend.store().clone();

    app.run(move |cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        i18n::apply_component_locale(cx);
        cx.set_app_identity("com.pi-rs-gui", "pi-rs-gui");

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1200.), px(820.)), cx)),
            window_min_size: Some(size(px(820.), px(620.))),
            titlebar: Some(TitlebarOptions {
                title: Some("pi-rs-gui".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            ..Default::default()
        };

        let backend = backend.clone();
        let events = std::cell::RefCell::new(Some(events));
        gpui_kit::open_window(options, cx, move |window, cx| {
            let events = events
                .borrow_mut()
                .take()
                .expect("UI event receiver already moved");
            cx.new(|cx| ui::root::AppRoot::new(window, cx, backend.clone(), events))
        })
        .detach_and_log_err(cx);
    });

    // Tear down actors (MCP child processes) and terminals on exit.
    let _ = runtime.block_on(async {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            store_for_exit.shutdown_all(),
        )
        .await;
    });
}

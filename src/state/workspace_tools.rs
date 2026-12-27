//! Per-workspace tool switches (`workspace-tools.json`): the tools a session
//! working in a folder runs with, keyed by that folder.
//!
//! pi-rs picks a session's tools (`read`, `bash`, `edit`, `write` by default).
//! A folder with an entry here replaces that set for its sessions — the way a
//! place's agent-tools switches do in pi-roam: absent means inherit, present
//! means the listed tools and no others.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

type Map = BTreeMap<String, Vec<String>>;

static STORE: OnceLock<Mutex<Map>> = OnceLock::new();

fn store() -> &'static Mutex<Map> {
    STORE.get_or_init(|| Mutex::new(load()))
}

fn path() -> Option<PathBuf> {
    let dir = pi_coding_agent::config::get_agent_dir();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::state::logging::write_line(
            "TOOLS",
            &format!("cannot create {}: {error}", dir.display()),
        );
        return None;
    }
    Some(dir.join("workspace-tools.json"))
}

fn load() -> Map {
    path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str::<Map>(&raw).ok())
        .unwrap_or_default()
}

fn persist(map: &Map) {
    let Some(path) = path() else {
        return;
    };
    let Ok(json) = serde_json::to_string_pretty(map) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// The tools `cwd`'s sessions run with, or `None` while the folder inherits
/// pi-rs's own set.
pub fn enabled_tools(cwd: &str) -> Option<Vec<String>> {
    let guard = store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.get(cwd).cloned()
}

/// Remember the tools `cwd`'s sessions run with; `None` makes the folder
/// inherit again.
pub fn set_enabled_tools(cwd: &str, names: Option<Vec<String>>) {
    let mut guard = store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match names {
        Some(names) if !names.is_empty() => {
            guard.insert(cwd.to_string(), names);
        }
        _ => {
            guard.remove(cwd);
        }
    }
    persist(&guard);
}

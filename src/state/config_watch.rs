//! Picks up edits to the config files the app reads — a dotfile, a symlink
//! swap, another tool writing them — without a restart.
//!
//! Polls the files' stamps every couple of seconds; the first pass only records
//! them, so nothing is reported at startup.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use tokio::runtime::Handle;

use super::store::Store;

/// The files watched, named as the UI knows them.
pub const FILES: &[&str] = &["ui-prefs.json", "settings.json", "models.json", "mcp.json"];

const INTERVAL: Duration = Duration::from_secs(2);

/// Writes this process made itself, so its own edits are not reported back.
static OWN_WRITES: OnceLock<Mutex<HashMap<&'static str, Instant>>> = OnceLock::new();

fn own_writes() -> &'static Mutex<HashMap<&'static str, Instant>> {
    OWN_WRITES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Note that the app just wrote `file`, so the watcher passes over that change.
pub fn note_own_write(file: &'static str) {
    own_writes()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(file, Instant::now());
}

/// Whether the change to `file` was this process's own (one change per write).
fn take_own_write(file: &'static str) -> bool {
    let mut guard = own_writes()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .remove(file)
        .map(|at| at.elapsed() < Duration::from_secs(10))
        .unwrap_or(false)
}

fn stamp(path: &PathBuf) -> Option<(u128, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let nanos = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos();
    Some((nanos, meta.len()))
}

/// Watch the agent directory's config files, reporting a change once each.
pub fn spawn(store: Arc<Store>, handle: Handle) {
    handle.spawn(async move {
        let dir = pi_coding_agent::config::get_agent_dir();
        let mut known: HashMap<&'static str, Option<(u128, u64)>> = FILES
            .iter()
            .map(|name| (*name, stamp(&dir.join(name))))
            .collect();
        loop {
            tokio::time::sleep(INTERVAL).await;
            for name in FILES {
                let current = stamp(&dir.join(*name));
                if known.get(name).copied().flatten() == current {
                    continue;
                }
                known.insert(name, current);
                if take_own_write(name) {
                    continue;
                }
                // A file that just appeared or vanished is a change too.
                store.events.emit_config(name);
            }
        }
    });
}

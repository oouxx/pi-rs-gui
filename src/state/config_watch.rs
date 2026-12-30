//! Picks up edits to the config files the app reads — a dotfile, a symlink
//! swap, another tool writing them — without a restart.
//!
//! Polls the files every couple of seconds and reports a change only when the
//! *content* differs from what was last seen. Identical-content rewrites (the
//! app echoing the same values back, editors resaving an unchanged buffer) are
//! ignored, so nothing loops.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::runtime::Handle;

use super::store::Store;

/// The files watched, named as the UI knows them.
pub const UI_PREFS: &str = "ui-prefs.json";
pub const SETTINGS: &str = "settings.json";
pub const MODELS: &str = "models.json";
pub const MCP: &str = "mcp.json";
pub const FILES: &[&str] = &[UI_PREFS, SETTINGS, MODELS, MCP];

const INTERVAL: Duration = Duration::from_secs(2);

/// How long a write noted by [`note_own_write`] stays claimable.
const OWN_WRITE_TTL: Duration = Duration::from_secs(10);

/// Writes this process made itself, so its own edits are not reported back.
/// One pending claim per write the caller expects (an operation that persists
/// twice notes twice).
static OWN_WRITES: OnceLock<Mutex<HashMap<&'static str, (usize, Instant)>>> = OnceLock::new();

fn own_writes() -> &'static Mutex<HashMap<&'static str, (usize, Instant)>> {
    OWN_WRITES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Note that the app is about to write `file`. Each note covers one detected
/// write, so an operation that persists `file` twice calls this twice.
pub fn note_own_write(file: &'static str) {
    let mut guard = own_writes()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = guard.entry(file).or_insert((0, Instant::now()));
    entry.0 += 1;
    entry.1 = Instant::now();
}

/// Whether the change to `file` was this process's own (one claim per write).
fn take_own_write(file: &'static str) -> bool {
    let mut guard = own_writes()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some((count, at)) = guard.get_mut(file) else {
        return false;
    };
    if at.elapsed() >= OWN_WRITE_TTL {
        guard.remove(file);
        return false;
    }
    if *count > 0 {
        *count -= 1;
        if *count == 0 {
            guard.remove(file);
        }
        return true;
    }
    guard.remove(file);
    false
}

/// Fingerprint of the file's content; `None` when the file is missing or
/// unreadable. Compared instead of mtime+size, so rewriting the same bytes
/// (which the app's own settings sync does) is not reported as a change.
fn content_hash(path: &PathBuf) -> Option<u64> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    Some(u64::from_le_bytes(digest[..8].try_into().ok()?))
}

/// Watch the agent directory's config files, reporting a change once per
/// content change that this process did not make itself.
pub fn spawn(store: Arc<Store>, handle: Handle) {
    handle.spawn(async move {
        let dir = pi_coding_agent::config::get_agent_dir();
        let mut known: HashMap<&'static str, Option<u64>> = FILES
            .iter()
            .map(|name| (*name, content_hash(&dir.join(*name))))
            .collect();
        loop {
            tokio::time::sleep(INTERVAL).await;
            for name in FILES {
                let current = content_hash(&dir.join(*name));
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


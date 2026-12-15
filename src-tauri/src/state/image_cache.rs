//! Content-addressed disk cache for inline image blocks.
//!
//! A real conversation is mostly image bytes (`read` on a screenshot, MCP and
//! extension tools, pasted images) and they reached the webview as base64 on
//! every turn: full transcript replacements plus the agent events carried them
//! again and again, and the webview kept every one of them resident.
//!
//! The bytes are now written here once — deduped by content, so rebuilding the
//! same transcript never writes a second copy — and payloads carry a path the
//! webview loads through the Tauri asset protocol instead.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use serde_json::Value;

const DEFAULT_MIME: &str = "image/png";

pub fn cache_dir() -> PathBuf {
    pi_coding_agent::config::get_agent_dir().join("image-cache")
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    }
}

/// Write one base64 payload into the cache and return the file path.
///
/// The file name is derived from the payload, so an image already on disk is
/// reused without decoding or writing it again. `None` means the payload could
/// not be stored; callers then keep the inline data so no image is ever lost.
pub fn spill(data: &str, mime: &str) -> Option<String> {
    if data.trim().is_empty() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    let dir = cache_dir();
    let path = dir.join(format!("{:016x}.{}", hasher.finish(), extension_for(mime)));
    if !path.is_file() {
        let bytes = super::attachments::decode_base64(data)?;
        std::fs::create_dir_all(&dir).ok()?;
        let tmp = path.with_extension("part");
        std::fs::write(&tmp, &bytes).ok()?;
        std::fs::rename(&tmp, &path).ok()?;
    }
    Some(path.to_string_lossy().to_string())
}

/// Replace one image block's inline `data` with the cached file `path`.
pub fn spill_block(block: &mut Value) {
    let Some(object) = block.as_object_mut() else {
        return;
    };
    if object.get("type").and_then(Value::as_str) != Some("image") {
        return;
    }
    if object.get("path").and_then(Value::as_str).is_none() {
        let mime = object
            .get("mimeType")
            .or_else(|| object.get("mime_type"))
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_MIME)
            .to_string();
        if let Some(Value::String(data)) = object.remove("data") {
            match spill(&data, &mime) {
                Some(path) => {
                    object.insert("path".to_string(), Value::String(path));
                }
                None => {
                    object.insert("data".to_string(), Value::String(data));
                }
            }
        }
    }
}

/// Spill every image block of a content-block array.
pub fn spill_blocks(blocks: &mut [Value]) {
    for block in blocks.iter_mut() {
        spill_block(block);
    }
}

/// Spill the image blocks of a tool result (`{"content": [...], "details": …}`).
pub fn spill_content(result: &mut Value) {
    if let Some(items) = result.get_mut("content").and_then(Value::as_array_mut) {
        spill_blocks(items);
    }
}

/// Number of cached files and their total size.
pub fn usage() -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(cache_dir()) else {
        return (0, 0);
    };
    let mut files = 0;
    let mut bytes = 0;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_file() {
            files += 1;
            bytes += meta.len();
        }
    }
    (files, bytes)
}

/// Drop every cached image and report what was removed.
///
/// Safe at any time: the files are a cache, and the next transcript build
/// re-extracts them from the session files.
pub fn clear() -> (usize, u64) {
    let dir = cache_dir();
    let (files, bytes) = usage();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            let _ = std::fs::remove_file(&path);
        }
    }
    (files, bytes)
}

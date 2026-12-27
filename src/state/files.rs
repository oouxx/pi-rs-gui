//! Workspace file completion for the composer `@` mention / Tab completion.
//!
//! Mirrors the TS original `packages/tui/src/autocomplete.ts`
//! (`CombinedAutocompleteProvider`): fd-style walk (gitignore-aware, hidden
//! files included, .git excluded), path scoping (`~/`, absolute, or relative
//! to cwd), scoring (`scoreEntry`), and directory continuation.
//!
//! The walk uses the same `ignore` crate as pi-rs's find tool; the agent's
//! own file search still lives in pi-rs — this is UI-support discovery.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use crate::state::error::AppError;

use serde_json::{json, Value};

const MAX_WALK_ENTRIES: usize = 5000;
const MAX_RESULTS: usize = 20;

/// Expand a leading `~` to the home directory.
fn expand_home(path: &str) -> String {
    if path == "~" {
        return std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    }
    if let Some(rest) = path.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        return format!("{home}/{rest}");
    }
    path.to_string()
}

/// Resolve (base_dir, fuzzy_query) from a raw query, mirroring
/// `resolveScopedFuzzyQuery`: the part before the last `/` scopes the search,
/// and only the last segment is fuzzy-matched.
fn resolve_scope(cwd: &str, raw_query: &str) -> (String, String) {
    let normalized = raw_query.replace('\\', "/");
    match normalized.rfind('/') {
        Some(idx) => {
            let display_base = &normalized[..=idx];
            let query = normalized[idx + 1..].to_string();
            let base = if display_base.starts_with("~/") {
                expand_home(display_base)
            } else if display_base.starts_with('/') {
                display_base.to_string()
            } else {
                Path::new(cwd)
                    .join(display_base)
                    .to_string_lossy()
                    .to_string()
            };
            (base, query)
        }
        None => (cwd.to_string(), normalized),
    }
}

/// True when the path is inside a git repo (used to match fd's
/// `--no-require-git` semantics: outside a repo, .gitignore still applies).
fn is_inside_git_repo(path: &Path) -> bool {
    let mut current = Some(path);
    while let Some(dir) = current {
        if dir.join(".git").exists() {
            return true;
        }
        current = dir.parent();
    }
    false
}

/// Score an entry like TS `scoreEntry` (higher = better).
fn score_entry(file_path: &str, query: &str, is_dir: bool) -> i32 {
    let file_name = Path::new(file_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let lower_file = file_name.to_lowercase();
    let lower_path = file_path.to_lowercase();
    let lower_query = query.to_lowercase();

    let mut score = 0;
    if lower_file == lower_query {
        score = 100;
    } else if lower_file.starts_with(&lower_query) {
        score = 80;
    } else if lower_file.contains(&lower_query) {
        score = 50;
    } else if lower_path.contains(&lower_query) {
        score = 30;
    }
    if is_dir && score > 0 {
        score += 10;
    }
    score
}

/// Build a display path for an entry found under `base_dir`, scoped like the
/// TS `scopedPathForDisplay` (keeps the user's `~/` or absolute/relative base).
fn scoped_display_path(display_base: &str, relative: &str) -> String {
    let normalized = relative.replace('\\', "/");
    if display_base == "/" {
        return format!("/{normalized}");
    }
    format!("{display_base}{normalized}")
}

/// fd-style walk: files + directories, hidden included, .git excluded,
/// gitignore respected. Returns paths relative to `base_dir`.
fn walk(base_dir: &str) -> Vec<(String, bool)> {
    let base = PathBuf::from(base_dir);
    let inside_git = is_inside_git_repo(&base);
    let walker = ignore::WalkBuilder::new(&base)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(inside_git)
        .filter_entry(|e| e.file_name() != ".git")
        .build();

    let mut entries: Vec<(String, bool)> = Vec::new();
    for entry in walker {
        if entries.len() >= MAX_WALK_ENTRIES {
            break;
        }
        let Ok(entry) = entry else { continue };
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir && !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(&base)
            .unwrap_or(entry.path())
            .to_string_lossy()
            .to_string();
        if rel.is_empty() {
            continue;
        }
        entries.push((rel, is_dir));
    }
    entries
}

/// File completion suggestions for the composer `@` mention / Tab trigger.
/// Returns `{ name, path, isDir }[]`, sorted by score (dirs boosted).
pub fn file_completions(cwd: &str, raw_query: &str) -> Vec<Value> {
    let (base_dir, query) = resolve_scope(cwd, raw_query);
    let normalized_base = base_dir.replace('\\', "/");
    let display_base = match raw_query.rfind('/') {
        Some(idx) => raw_query[..=idx].replace('\\', "/"),
        None => String::new(),
    };

    let entries = walk(&base_dir);

    // Score + filter.
    let mut scored: Vec<(i32, String, bool)> = Vec::new();
    for (rel, is_dir) in entries {
        let rel_display = rel.replace('\\', "/");
        if rel_display == ".git"
            || rel_display.starts_with(".git/")
            || rel_display.contains("/.git/")
        {
            continue;
        }
        let full = format!("{normalized_base}/{rel_display}");
        let score = if query.is_empty() {
            1
        } else {
            let s = score_entry(&full, &query, is_dir);
            if s <= 0 {
                continue;
            }
            s
        };
        scored.push((score, rel_display, is_dir));
    }

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| {
            let ad = a.2 as u8;
            let bd = b.2 as u8;
            bd.cmp(&ad).then_with(|| a.1.cmp(&b.1))
        })
    });

    scored.truncate(MAX_RESULTS);

    scored
        .into_iter()
        .map(|(_, rel, is_dir)| {
            let path = scoped_display_path(&display_base, &rel);
            json!({
                "name": rel.rsplit('/').next().unwrap_or(&rel),
                "path": path,
                "isDir": is_dir,
            })
        })
        .collect()
}

/// Open a file in the configured external editor (fallback: the OS default
/// application). Relative paths resolve against the session cwd.
pub fn open_in_editor(path: &str, cwd: &str) -> Result<(), String> {
    let raw = Path::new(path);
    let resolved = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        Path::new(cwd).join(raw)
    };
    if !resolved.exists() {
        return Err(format!("File not found: {}", resolved.display()));
    }

    let editor = {
        let agent_dir = pi_coding_agent::config::get_agent_dir();
        let mgr = pi_coding_agent::core::settings_manager::SettingsManager::create(
            agent_dir.to_string_lossy().as_ref(),
            Some(agent_dir.to_string_lossy().as_ref()),
        );
        mgr.get_external_editor_command()
            .map(str::to_string)
            .or_else(|| std::env::var("EDITOR").ok())
            .filter(|value| !value.trim().is_empty())
    };

    if let Some(command) = editor {
        let mut parts = command.split_whitespace();
        let program = parts
            .next()
            .ok_or_else(|| "external editor command is empty".to_string())?;
        std::process::Command::new(program)
            .args(parts)
            .arg(&resolved)
            .spawn()
            .map_err(|error| format!("Failed to launch editor '{program}': {error}"))?;
    } else {
        open::that(&resolved).map_err(|error| format!("Failed to open file: {error}"))?;
    }
    Ok(())
}

/// Directories whose files the preview command may read. Skill and prompt
/// discovery already only surfaces files from these roots; enforcing the same
/// set here keeps the command from becoming an arbitrary-file reader for the
/// webview.
fn allowed_read_roots(cwd: &str) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![PathBuf::from(cwd)];
    let agent_dir = pi_coding_agent::config::get_agent_dir();
    roots.push(agent_dir.clone());
    let agent_dir = agent_dir.to_string_lossy();
    let mgr = pi_coding_agent::core::settings_manager::SettingsManager::create(
        agent_dir.as_ref(),
        Some(agent_dir.as_ref()),
    );
    roots.extend(
        mgr.get_skills()
            .into_iter()
            .chain(mgr.get_prompts())
            .map(PathBuf::from),
    );
    roots
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn is_inside_allowed_root(canonical: &Path, requested: &Path, cwd: &str) -> bool {
    let requested = normalize(requested);
    allowed_read_roots(cwd).into_iter().any(|root| {
        requested.starts_with(normalize(&root))
            || root
                .canonicalize()
                .is_ok_and(|root| canonical.starts_with(root))
    })
}

/// Last `max_bytes` of a file as text, without loading the whole file.
///
/// `None` when the file cannot be read. When the window does not start at the
/// beginning of the file its first line may be cut in half, so it is dropped.
pub fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let from = len.saturating_sub(max_bytes);
    if from > 0 {
        file.seek(SeekFrom::Start(from)).ok()?;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).to_string();
    if from == 0 {
        return Some(text);
    }
    Some(
        text.split_once('\n')
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_default(),
    )
}

/// List one folder of the workspace: folders first, then files by name.
///
/// `rel` is relative to `cwd` (empty for the workspace root); anything that
/// resolves outside `cwd` is refused.
pub fn list_dir(cwd: &str, rel: &str) -> Result<Vec<Value>, AppError> {
    let root = Path::new(cwd)
        .canonicalize()
        .map_err(|error| AppError::new("io", format!("Cannot open {cwd}: {error}")))?;
    let dir = if rel.is_empty() {
        root.clone()
    } else {
        root.join(rel)
            .canonicalize()
            .map_err(|error| AppError::new("io", format!("Cannot open {rel}: {error}")))?
    };
    if !dir.starts_with(&root) {
        return Err(AppError::new(
            "file_outside_roots",
            "Folder is outside the workspace",
        ));
    }
    let read = std::fs::read_dir(&dir)
        .map_err(|error| AppError::new("io", format!("Cannot read {}: {error}", dir.display())))?;
    let mut entries: Vec<(bool, String, String)> = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".git" {
            continue;
        }
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        let path = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        entries.push((is_dir, name, path));
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Ok(entries
        .into_iter()
        .map(|(is_dir, name, path)| json!({ "name": name, "path": path, "isDir": is_dir }))
        .collect())
}

/// Read a UTF-8 text file for the in-app skill/prompt preview.
pub fn read_text_file(path: &str, cwd: &str) -> Result<String, AppError> {
    let raw = Path::new(path);
    let resolved = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        Path::new(cwd).join(raw)
    };
    let meta = std::fs::metadata(&resolved).map_err(|error| {
        AppError::new("io", format!("Cannot read {}: {error}", resolved.display()))
    })?;
    if !meta.is_file() {
        return Err(AppError::new(
            "not_a_file",
            format!("Not a file: {}", resolved.display()),
        ));
    }
    if meta.len() > 1024 * 1024 {
        return Err(AppError::new(
            "too_large",
            "File is too large to preview (max 1 MB)",
        ));
    }
    let canonical = resolved.canonicalize().map_err(|error| {
        AppError::new(
            "io",
            format!("Cannot resolve {}: {error}", resolved.display()),
        )
    })?;
    if !is_inside_allowed_root(&canonical, &resolved, cwd) {
        return Err(AppError::new(
            "file_outside_roots",
            "File is outside the workspace and configured skill/prompt directories",
        ));
    }
    let bytes = std::fs::read(&canonical).map_err(|error| {
        AppError::new(
            "io",
            format!("Cannot read {}: {error}", canonical.display()),
        )
    })?;
    String::from_utf8(bytes).map_err(|_| AppError::new("not_utf8", "File is not valid UTF-8 text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_text_files_relative_to_cwd() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("SKILL.md"), "# Hello").expect("write");
        let content = read_text_file("SKILL.md", &dir.path().to_string_lossy()).expect("read");
        assert_eq!(content, "# Hello");
    }

    #[test]
    fn rejects_non_utf8() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("bin"), [0xff, 0xfe, 0x00]).expect("write");
        let error = read_text_file("bin", &dir.path().to_string_lossy()).unwrap_err();
        assert!(error.message.contains("UTF-8"));
    }
}

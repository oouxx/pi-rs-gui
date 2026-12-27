//! UI-facing service layer: plain async functions over [`Store`] that the
//! GPUI views call through [`crate::backend::Backend`]. Ported from the old
//! Tauri command handlers without the IPC wrapper.

use std::sync::Arc;

use serde_json::json;

use crate::state::actor::SessionCommand;
use crate::state::error::AppError;
use crate::state::{attachments, mcp, model, providers, session};
use crate::state::{DesktopState, Store};

// ── Core ──

pub async fn get_state(store: &Arc<Store>) -> Result<DesktopState, AppError> {
    Ok(store.state.lock().await.clone())
}

// ── Session CRUD ──

pub async fn select_session(
    store: &Arc<Store>,
    session_id: String,
) -> Result<DesktopState, AppError> {
    store
        .select_session(&session_id)
        .await
        .map_err(AppError::from)
}

pub async fn create_session(
    store: &Arc<Store>,
    title: Option<String>,
    cwd: Option<String>,
) -> Result<DesktopState, AppError> {
    store
        .create_session_with_runtime(title.as_deref(), cwd.as_deref())
        .await
        .map_err(AppError::from)
}

pub async fn delete_session(
    store: &Arc<Store>,
    session_id: String,
) -> Result<DesktopState, AppError> {
    store.shutdown_actor(&session_id).await;
    attachments::remove_session_dir(&session_id);
    let mut failure: Option<String> = None;
    let state = store
        .mutate(|s| {
            if let Err(error) = session::delete_session_by_id(s, &session_id) {
                failure = Some(error);
            }
        })
        .await;
    if let Some(error) = failure {
        return Err(AppError::from(error));
    }
    store.ensure_selected_actor().await.ok();
    Ok(state)
}

pub async fn rename_session(
    store: &Arc<Store>,
    session_id: String,
    title: String,
) -> Result<DesktopState, AppError> {
    let has_actor = store.actors.contains(&session_id).await;
    if has_actor {
        store
            .send_cmd(&session_id, |reply| SessionCommand::SetName {
                name: title.clone(),
                reply,
            })
            .await
            .ok();
    } else {
        let file = {
            let state = store.state.lock().await;
            state
                .sessions
                .iter()
                .find(|s| s.id == session_id)
                .and_then(|s| s.session_file.clone())
                .filter(|f| !f.is_empty())
        };
        if let Some(file) = file {
            let mut mgr =
                pi_coding_agent::core::session_manager::SessionManager::open(&file, None, None);
            mgr.append_session_info(&title);
        }
    }
    Ok(store
        .mutate(|s| session::rename_session_by_id(s, &session_id, &title))
        .await)
}

pub async fn set_session_cwd(
    store: &Arc<Store>,
    session_id: String,
    path: String,
) -> Result<DesktopState, AppError> {
    store
        .set_session_cwd(&session_id, &path)
        .await
        .map_err(AppError::from)
}

// ── Agent-session flow ──

pub async fn submit_composer(
    store: &Arc<Store>,
    text: String,
    options: Option<serde_json::Value>,
) -> Result<DesktopState, AppError> {
    let streaming_behavior = options
        .as_ref()
        .and_then(|o| o.get("streamingBehavior"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let raw_images: Vec<attachments::ComposerImageInput> = parse_option(&options, "images")?;
    let raw_files: Vec<attachments::ComposerFileInput> = parse_option(&options, "files")?;
    if !raw_images.is_empty() || !raw_files.is_empty() {
        let session_id = store.state.lock().await.selected_session_id.clone();
        let prepared = attachments::prepare(&text, &raw_images, &raw_files, &session_id)
            .map_err(AppError::from)?;
        store
            .send_message(
                &prepared.prompt_text,
                (!prepared.images.is_empty()).then_some(prepared.images),
                streaming_behavior,
            )
            .await
            .map_err(|e| e.to_string())?;
        return Ok(store.state.lock().await.clone());
    }
    store
        .send_message(&text, None, streaming_behavior)
        .await
        .map_err(|e| e.to_string())?;
    Ok(store.state.lock().await.clone())
}

fn parse_option<T: serde::de::DeserializeOwned>(
    options: &Option<serde_json::Value>,
    key: &str,
) -> Result<Vec<T>, AppError> {
    options
        .as_ref()
        .and_then(|o| o.get(key).cloned())
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| AppError::from(format!("invalid {key}: {e}")))
        .map(Option::unwrap_or_default)
}

pub async fn cancel_current_run(store: &Arc<Store>) -> Result<DesktopState, AppError> {
    store.abort().await;
    Ok(store
        .mutate(|s| {
            let sid = s.selected_session_id.clone();
            crate::state::set_sess_status(s, &sid, "idle");
        })
        .await)
}

pub async fn abort_session(store: &Arc<Store>, session_id: String) -> Result<DesktopState, AppError> {
    store.abort_session(&session_id).await;
    Ok(store
        .mutate(|s| {
            crate::state::set_sess_status(s, &session_id, "idle");
        })
        .await)
}

// ── Model ──

pub async fn get_default_model(store: &Arc<Store>) -> Result<serde_json::Value, AppError> {
    let state = store.state.lock().await;
    Ok(model::get_default_model(&state))
}

pub async fn get_models() -> Result<serde_json::Value, AppError> {
    pi_ai::providers::register_builtins::register_built_in_api_providers();
    use pi_coding_agent::core::model_registry::ModelRegistry;
    let registry = ModelRegistry::new(ModelRegistry::builtin_models_list());
    let providers = registry.get_providers();
    let authed = providers::providers_with_auth(&providers);
    let mut models = Vec::new();
    for pid in &providers {
        let has_auth = authed.contains(pid);
        for m in registry.get_models_for_provider(pid) {
            let label = if m.name.is_empty() {
                m.id.clone()
            } else {
                m.name.clone()
            };
            models.push(json!({
                "providerId": pid,
                "modelId": m.id,
                "label": label,
                "available": has_auth,
                "supportedThinkingLevels":
                    pi_agent_core::pi_ai_types::get_supported_thinking_levels(&m),
                "supportsImages": m.input.iter().any(|i| i == "image"),
                "maxImagesPerMessage": m
                    .input_limits
                    .as_ref()
                    .and_then(|limits| limits.images.as_ref())
                    .and_then(|images| images.max_per_message),
            }));
        }
    }
    Ok(json!({"models": models}))
}

pub async fn get_providers() -> Result<serde_json::Value, AppError> {
    pi_ai::providers::register_builtins::register_built_in_api_providers();
    use pi_coding_agent::core::model_registry::ModelRegistry;
    use pi_coding_agent::core::provider_display_names::BUILT_IN_PROVIDER_DISPLAY_NAMES;
    let registry = ModelRegistry::new(ModelRegistry::builtin_models_list());
    let providers = registry.get_providers();
    let authed = providers::providers_with_auth(&providers);
    let mut provider_list = Vec::new();
    for pid in &providers {
        let has_auth = authed.contains(pid);
        let name = BUILT_IN_PROVIDER_DISPLAY_NAMES
            .get(pid.as_str())
            .map(|n| n.to_string())
            .unwrap_or_else(|| {
                let mut n = pid.clone();
                if let Some(c) = n.as_mut_str().get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
                n
            });
        provider_list.push(json!({"id": pid, "name": name, "hasAuth": has_auth}));
    }
    Ok(json!({"providers": provider_list}))
}

pub async fn get_model_settings(store: &Arc<Store>) -> Result<serde_json::Value, AppError> {
    let state = store.state.lock().await;
    Ok(json!({ "settings": state.global_model_settings }))
}

pub async fn set_default_model(
    store: &Arc<Store>,
    provider: String,
    model_id: String,
) -> Result<DesktopState, AppError> {
    crate::state::config_watch::note_own_write("settings.json");
    Ok(store
        .mutate(|s| model::set_default_model(s, &provider, &model_id))
        .await)
}

pub async fn set_default_thinking_level(
    store: &Arc<Store>,
    thinking_level: String,
) -> Result<DesktopState, AppError> {
    crate::state::config_watch::note_own_write("settings.json");
    Ok(store
        .mutate(|s| model::set_default_thinking_level(s, &thinking_level))
        .await)
}

pub async fn set_provider_api_key(
    store: &Arc<Store>,
    provider_id: String,
    api_key: String,
) -> Result<DesktopState, AppError> {
    providers::set_provider_api_key(&provider_id, &api_key)?;
    Ok(store.state.lock().await.clone())
}

pub async fn logout_provider(
    store: &Arc<Store>,
    provider_id: String,
) -> Result<DesktopState, AppError> {
    providers::clear_provider_auth(&provider_id);
    Ok(store.mutate(|_s| {}).await)
}

pub async fn set_custom_provider(
    store: &Arc<Store>,
    config: serde_json::Value,
) -> Result<DesktopState, AppError> {
    crate::state::config_watch::note_own_write("models.json");
    providers::set_custom_provider(&config)?;
    Ok(store.mutate(|_s| {}).await)
}

pub async fn delete_custom_provider(
    store: &Arc<Store>,
    provider_id: String,
) -> Result<DesktopState, AppError> {
    crate::state::config_watch::note_own_write("models.json");
    providers::delete_custom_provider(&provider_id)?;
    Ok(store.mutate(|_s| {}).await)
}

// ── Transcript ──

pub async fn get_selected_transcript(
    store: &Arc<Store>,
) -> Result<Option<serde_json::Value>, AppError> {
    let (sess_id, session_file, is_running) = {
        let state = store.state.lock().await;
        let sid = state.selected_session_id.clone();
        let record = state.sessions.iter().find(|s| s.id == sid);
        let file = record
            .and_then(|s| s.session_file.as_ref().filter(|f| !f.is_empty()))
            .cloned();
        let running = record.map(|s| s.status == "running").unwrap_or(false);
        (sid, file, running)
    };
    if sess_id.is_empty() {
        return Ok(None);
    }
    let orphan_reason = (!is_running).then_some(crate::state::INTERRUPTED_TOOL_MESSAGE);

    if store.actors.contains(&sess_id).await {
        let in_memory = store.get_messages().await;
        if !in_memory.is_empty() {
            let transcript = match orphan_reason {
                Some(reason) => {
                    crate::state::build_display_transcript_interrupted(&in_memory, reason)
                }
                None => crate::state::build_display_transcript(&in_memory),
            };
            if !transcript.is_empty() {
                return Ok(Some(
                    json!({"sessionId": sess_id, "transcript": transcript}),
                ));
            }
        }
    }

    let transcript = match session_file {
        Some(ref p) => session::read_transcript_from_file(p, orphan_reason),
        None => vec![],
    };
    if transcript.is_empty() {
        return Ok(None);
    }

    Ok(Some(
        json!({"sessionId": sess_id, "transcript": transcript}),
    ))
}

// ── Providers CRUD ──

pub async fn list_custom_providers() -> Result<Vec<serde_json::Value>, AppError> {
    Ok(providers::list_custom_providers())
}

pub async fn get_custom_provider(provider_id: String) -> Result<serde_json::Value, AppError> {
    providers::get_custom_provider(&provider_id)
        .ok_or_else(|| AppError::not_found(format!("provider '{provider_id}' not found")))
}

pub async fn has_provider_auth(provider_id: String) -> Result<bool, AppError> {
    Ok(providers::has_provider_auth(&provider_id))
}

// ── Resources dirs ──

pub async fn get_agent_dir() -> Result<String, AppError> {
    Ok(pi_coding_agent::config::get_agent_dir()
        .to_string_lossy()
        .to_string())
}

// ── Skills ──

pub async fn list_skills(cwd: Option<String>) -> Result<Vec<serde_json::Value>, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    Ok(crate::state::skills::list_skills(&cwd))
}

pub async fn get_skill(
    cwd: Option<String>,
    name: String,
) -> Result<serde_json::Value, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    crate::state::skills::get_skill(&cwd, &name)
        .ok_or_else(|| AppError::not_found(format!("skill '{name}' not found")))
}

// ── Extensions ──

pub async fn list_extensions() -> Result<Vec<serde_json::Value>, AppError> {
    Ok(crate::state::extensions::list_extensions())
}

pub async fn get_extension(name: String) -> Result<serde_json::Value, AppError> {
    crate::state::extensions::get_extension(&name)
        .ok_or_else(|| AppError::not_found(format!("extension '{name}' not found")))
}

pub async fn get_extension_settings() -> Result<serde_json::Value, AppError> {
    Ok(crate::state::extensions::get_extension_settings())
}

pub async fn set_web_extension_config(
    store: &Arc<Store>,
    search: crate::state::extensions::WebSearchInput,
    fetch: crate::state::extensions::WebFetchInput,
) -> Result<serde_json::Value, AppError> {
    // Two set_global calls persist webSearch and webFetch separately.
    crate::state::config_watch::note_own_write("settings.json");
    crate::state::config_watch::note_own_write("settings.json");
    let mut out = crate::state::extensions::set_web_extension_config(search, fetch)?;
    let restart = store.restart_selected_actor().await;
    out["applied"] = serde_json::json!(restart.is_ok());
    if let Err(error) = restart {
        out["warning"] = serde_json::json!(error);
    }
    Ok(out)
}

pub async fn set_web_extension_config_json(
    store: &Arc<Store>,
    search: serde_json::Value,
    fetch: serde_json::Value,
) -> Result<serde_json::Value, AppError> {
    let search: crate::state::extensions::WebSearchInput = serde_json::from_value(search)
        .map_err(|error| AppError::from(format!("invalid webSearch: {error}")))?;
    let fetch: crate::state::extensions::WebFetchInput = serde_json::from_value(fetch)
        .map_err(|error| AppError::from(format!("invalid webFetch: {error}")))?;
    set_web_extension_config(store, search, fetch).await
}

// ── General settings ──

pub async fn get_general_settings() -> Result<serde_json::Value, AppError> {
    Ok(crate::state::settings::get_general_settings())
}

pub async fn set_general_setting(
    store: &Arc<Store>,
    key: String,
    value: serde_json::Value,
) -> Result<serde_json::Value, AppError> {
    crate::state::config_watch::note_own_write("settings.json");
    crate::state::settings::set_general_setting(&key, value)?;
    if key == "steeringMode" || key == "followUpMode" {
        store.sync_queue_modes().await;
    }
    Ok(crate::state::settings::get_general_settings())
}

// ── Slash commands ──

pub async fn list_slash_commands(store: &Arc<Store>) -> Result<Vec<serde_json::Value>, AppError> {
    store.ensure_selected_actor().await.ok();
    Ok(store.list_slash_commands().await)
}

// ── Workspace file completion (composer @ mention / Tab) ──

pub async fn file_completions(
    cwd: Option<String>,
    query: String,
) -> Result<Vec<serde_json::Value>, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    Ok(crate::state::files::file_completions(&cwd, &query))
}

// ── Side panel: files, changes, subagents ──

pub async fn list_dir(cwd: Option<String>, rel: String) -> Result<Vec<serde_json::Value>, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    blocking(move || crate::state::files::list_dir(&cwd, &rel)).await
}

pub async fn read_workspace_file(
    cwd: Option<String>,
    path: String,
) -> Result<String, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    blocking(move || crate::state::files::read_text_file(&path, &cwd)).await
}

pub async fn git_status(cwd: Option<String>) -> Result<Vec<serde_json::Value>, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    blocking(move || crate::state::git::status(&cwd)).await
}

pub async fn git_diff(
    cwd: Option<String>,
    path: String,
    untracked: bool,
) -> Result<String, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    blocking(move || crate::state::git::diff(&cwd, &path, untracked)).await
}

/// Run a blocking filesystem or git call off the async workers: a big
/// repository's `git status` must not stall a runtime thread.
async fn blocking<T, F>(f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|error| AppError::new("blocking", error.to_string()))?
}

// ── Terminal ──

pub async fn terminal_start(store: &Arc<Store>, cwd: Option<String>) -> Result<String, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    store
        .terminal_start(&cwd)
        .await
        .map_err(AppError::from)
}

pub async fn terminal_write(
    store: &Arc<Store>,
    session_id: String,
    data: String,
) -> Result<(), AppError> {
    store
        .terminal_write(&session_id, &data)
        .await
        .map_err(AppError::from)
}

pub async fn terminal_resize(
    store: &Arc<Store>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    store
        .terminal_resize(&session_id, cols, rows)
        .await
        .map_err(AppError::from)
}

pub async fn terminal_stop(store: &Arc<Store>, session_id: String) -> Result<(), AppError> {
    store.terminal_stop(&session_id).await;
    Ok(())
}

pub async fn terminal_stop_all(store: &Arc<Store>) -> Result<(), AppError> {
    store.terminal_stop_all().await;
    Ok(())
}

// ── Session model ──

pub async fn set_session_model(
    store: &Arc<Store>,
    provider: String,
    model_id: String,
) -> Result<DesktopState, AppError> {
    // `set_session_model` persists the new default model into settings.json.
    crate::state::config_watch::note_own_write("settings.json");
    store
        .set_session_model(&provider, &model_id)
        .await
        .map_err(AppError::from)
}

pub async fn get_session_model(store: &Arc<Store>) -> Result<serde_json::Value, AppError> {
    Ok(store.get_session_model().await)
}

pub async fn set_session_thinking_level(
    store: &Arc<Store>,
    level: String,
) -> Result<serde_json::Value, AppError> {
    store
        .set_session_thinking_level(&level)
        .await
        .map_err(AppError::from)
}

pub async fn get_session_usage(
    store: &Arc<Store>,
) -> Result<Option<serde_json::Value>, AppError> {
    Ok(store.get_session_usage().await)
}

// ── Session info ──

pub async fn get_session_info(
    store: &Arc<Store>,
    session_id: String,
) -> Result<serde_json::Value, AppError> {
    Ok(store.get_session_info(&session_id).await)
}

/// Re-read the general settings after `settings.json` changed on disk.
pub async fn reload_settings(store: &Arc<Store>) -> Result<(), AppError> {
    // The queue-mode sync writes the same values back to settings.json; the
    // watcher ignores identical-content rewrites, so no own-write note here.
    store.sync_queue_modes().await;
    store
        .mutate(|state| crate::state::model::hydrate_global_settings(state))
        .await;
    Ok(())
}

// ── Interrupted runs ──

pub async fn pending_run(store: &Arc<Store>) -> Result<serde_json::Value, AppError> {
    store.pending_run().await.map_err(AppError::from)
}

pub async fn resume_pending(store: &Arc<Store>) -> Result<(), AppError> {
    store.resume_pending().await.map_err(AppError::from)
}

// ── Context handoff ──

pub async fn reset_context(store: &Arc<Store>, note: Option<String>) -> Result<(), AppError> {
    store.reset_context(note).await.map_err(AppError::from)
}

// ── Queued inputs ──

pub async fn withdraw_queued(store: &Arc<Store>, id: String) -> Result<bool, AppError> {
    store.withdraw_queued(id).await.map_err(AppError::from)
}

// ── Subagent conversations ──

/// The full nested messages of one subagent run, read from the session file.
pub async fn subagent_details(
    store: &Arc<Store>,
    tool_call_id: String,
) -> Result<serde_json::Value, AppError> {
    let file = {
        let state = store.state.lock().await;
        let sid = state.selected_session_id.clone();
        state
            .sessions
            .iter()
            .find(|session| session.id == sid)
            .and_then(|session| session.session_file.clone())
            .filter(|file| !file.is_empty())
            .ok_or_else(|| AppError::not_found("this session has no file yet"))?
    };
    blocking(move || {
        crate::state::session::tool_result_details(&file, &tool_call_id)
            .map_err(|error| AppError::new("subagent", error))
    })
    .await
}

// ── Tool approval ──

pub async fn answer_approval(id: String, decision: String) -> Result<bool, AppError> {
    let decision = crate::state::tool_policy::Decision::from_str(&decision)
        .ok_or_else(|| AppError::new("approval", format!("unknown decision {decision}")))?;
    Ok(crate::state::tool_policy::answer(&id, decision).is_some())
}

// ── Per-workspace tool switches ──

pub async fn list_session_tools(
    store: &Arc<Store>,
) -> Result<Vec<serde_json::Value>, AppError> {
    store.session_tools().await.map_err(AppError::from)
}

pub async fn set_workspace_tools(
    store: &Arc<Store>,
    enabled: Vec<String>,
) -> Result<(), AppError> {
    store
        .set_workspace_tools(enabled)
        .await
        .map_err(AppError::from)
}

// ── Continue a failed run ──

pub async fn continue_session(store: &Arc<Store>) -> Result<(), AppError> {
    store.continue_session().await.map_err(AppError::from)
}

// ── Manual compaction (/compact) ──

pub async fn compact_session(
    store: &Arc<Store>,
    custom_instructions: Option<String>,
) -> Result<DesktopState, AppError> {
    store
        .compact_session(custom_instructions.as_deref())
        .await
        .map_err(AppError::from)
}

// ── Import / reload (/import, /reload) ──

pub async fn import_session(
    store: &Arc<Store>,
    input_path: String,
) -> Result<DesktopState, AppError> {
    store
        .import_session(&input_path)
        .await
        .map_err(AppError::from)
}

pub async fn reload_session(store: &Arc<Store>) -> Result<(), AppError> {
    store.reload_session().await.map_err(AppError::from)
}

// ── Project trust (/trust) ──

pub async fn get_project_trust(cwd: Option<String>) -> Result<serde_json::Value, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    Ok(crate::state::trust::get_project_trust(&cwd))
}

pub async fn set_project_trust(
    cwd: Option<String>,
    decision: Option<bool>,
) -> Result<serde_json::Value, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    Ok(crate::state::trust::set_project_trust(&cwd, decision))
}

// ── MCP servers ──

pub async fn list_mcp_servers(
    store: &Arc<Store>,
    cwd: Option<String>,
) -> Result<serde_json::Value, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    let runtime = store.mcp_snapshot().await;
    Ok(mcp::list_servers(&cwd, &runtime))
}

pub async fn save_mcp_server(
    store: &Arc<Store>,
    name: String,
    config: serde_json::Value,
    scope: Option<String>,
    cwd: Option<String>,
) -> Result<serde_json::Value, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    crate::state::config_watch::note_own_write("mcp.json");
    mcp::save_server(&name, &config, scope.as_deref().unwrap_or("global"), &cwd)?;
    apply_mcp_change(store, &cwd).await
}

pub async fn delete_mcp_server(
    store: &Arc<Store>,
    name: String,
    cwd: Option<String>,
) -> Result<serde_json::Value, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    crate::state::config_watch::note_own_write("mcp.json");
    mcp::delete_server(&name, &cwd)?;
    apply_mcp_change(store, &cwd).await
}

pub async fn update_mcp_server(
    store: &Arc<Store>,
    name: String,
    enabled: Option<bool>,
    exposure: Option<String>,
    cwd: Option<String>,
) -> Result<serde_json::Value, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    crate::state::config_watch::note_own_write("mcp.json");
    mcp::update_server(&name, enabled, exposure.as_deref(), &cwd)?;
    apply_mcp_change(store, &cwd).await
}

pub async fn reconnect_mcp_server(store: &Arc<Store>, name: String) -> Result<(), AppError> {
    store.ensure_selected_actor().await?;
    store.reconnect_mcp(&name).await.map_err(AppError::from)
}

pub async fn sign_in_mcp_server(
    store: &Arc<Store>,
    name: String,
    cwd: Option<String>,
) -> Result<(), AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    mcp::sign_in(&name, &cwd).await?;
    store.ensure_selected_actor().await.ok();
    let _ = store.reconnect_mcp(&name).await;
    Ok(())
}

pub async fn get_mcp_log(name: String, limit: Option<usize>) -> Result<String, AppError> {
    Ok(mcp::read_log(&name, limit.unwrap_or(200)))
}

async fn apply_mcp_change(
    store: &Arc<Store>,
    cwd: &str,
) -> Result<serde_json::Value, AppError> {
    let restart = store.restart_selected_actor().await;
    let runtime = store.mcp_snapshot().await;
    let mut payload = mcp::list_servers(cwd, &runtime);
    payload["applied"] = json!(restart.is_ok());
    if let Err(error) = restart {
        payload["warning"] = json!(error);
    }
    Ok(payload)
}

// ── Scoped models (Ctrl/Cmd+P cycling) ──

pub async fn get_scoped_models(store: &Arc<Store>) -> Result<serde_json::Value, AppError> {
    let state = store.state.lock().await;
    Ok(json!({
        "patterns": state.global_model_settings.enabled_model_patterns,
    }))
}

pub async fn set_scoped_models(
    store: &Arc<Store>,
    patterns: Vec<String>,
) -> Result<serde_json::Value, AppError> {
    store
        .mutate(|state| {
            state.global_model_settings.enabled_model_patterns = patterns;
        })
        .await;
    let restart = store.restart_selected_actor().await;
    let state = store.state.lock().await;
    let mut out = json!({
        "patterns": state.global_model_settings.enabled_model_patterns,
        "applied": restart.is_ok(),
    });
    if let Err(error) = restart {
        out["warning"] = json!(error);
    }
    Ok(out)
}

pub async fn cycle_scoped_model(
    store: &Arc<Store>,
    direction: String,
) -> Result<Option<serde_json::Value>, AppError> {
    store.ensure_selected_actor().await?;
    store.cycle_model(&direction).await.map_err(AppError::from)
}

// ── Full-text session search ──

pub async fn search_sessions(
    store: &Arc<Store>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<serde_json::Value>, AppError> {
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let sessions: Vec<(String, String, String)> = {
        let state = store.state.lock().await;
        state
            .sessions
            .iter()
            .filter_map(|session| {
                let file = session
                    .session_file
                    .as_ref()
                    .filter(|file| !file.is_empty())?
                    .clone();
                Some((session.id.clone(), session.title.clone(), file))
            })
            .collect()
    };
    let limit = limit.unwrap_or(50).clamp(1, 200);
    tokio::task::spawn_blocking(move || {
        crate::state::session::search_session_texts(&sessions, &query, limit)
    })
    .await
    .map_err(|error| AppError::from(error.to_string()))
}

// ── Built-in extensions ──

pub async fn set_extension_enabled(
    store: &Arc<Store>,
    name: String,
    enabled: bool,
) -> Result<serde_json::Value, AppError> {
    crate::state::config_watch::note_own_write("settings.json");
    crate::state::extensions::set_extension_enabled(&name, enabled)?;
    let restart = store.restart_selected_actor().await;
    let mut out = json!({ "applied": restart.is_ok() });
    if let Err(error) = restart {
        out["warning"] = json!(error);
    }
    Ok(out)
}

// ── MCP resources ──

pub async fn get_mcp_resources(
    store: &Arc<Store>,
    name: String,
) -> Result<serde_json::Value, AppError> {
    store.ensure_selected_actor().await?;
    store.mcp_resources(&name).await.map_err(AppError::from)
}

pub async fn read_mcp_resource(
    store: &Arc<Store>,
    name: String,
    uri: String,
) -> Result<serde_json::Value, AppError> {
    store.ensure_selected_actor().await?;
    store
        .read_mcp_resource(&name, &uri)
        .await
        .map_err(AppError::from)
}

// ── Open files in the external editor ──

pub async fn open_file(path: String, cwd: Option<String>) -> Result<(), AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    crate::state::files::open_in_editor(&path, &cwd).map_err(AppError::from)
}

// ── Prompt templates ──

pub async fn list_prompt_templates(store: &Arc<Store>) -> Result<Vec<serde_json::Value>, AppError> {
    store.ensure_selected_actor().await.ok();
    Ok(store.list_prompt_templates().await)
}

// ── In-app text preview ──

pub async fn read_text_file(path: String, cwd: Option<String>) -> Result<String, AppError> {
    let cwd = crate::state::cwd::resolve_session_cwd(cwd.as_deref());
    crate::state::files::read_text_file(&path, &cwd)
}

// ── Image cache ──

pub async fn get_image_cache_usage() -> Result<serde_json::Value, AppError> {
    let (files, bytes) = tokio::task::spawn_blocking(crate::state::image_cache::usage)
        .await
        .map_err(|error| AppError::from(error.to_string()))?;
    Ok(json!({
        "path": crate::state::image_cache::cache_dir().to_string_lossy(),
        "files": files,
        "bytes": bytes,
    }))
}

pub async fn clear_image_cache() -> Result<serde_json::Value, AppError> {
    let (removed, freed_bytes) = tokio::task::spawn_blocking(crate::state::image_cache::clear)
        .await
        .map_err(|error| AppError::from(error.to_string()))?;
    Ok(json!({ "removed": removed, "freedBytes": freed_bytes }))
}

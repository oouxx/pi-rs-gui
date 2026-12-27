//! Agent runtime creation and actor lifecycle (`impl Store`).
//!
//! Extracted from `store.rs`: building the pi-rs runtime factory, spawning one
//! `SessionActor` per session, and starting/stopping actors on demand.

use std::sync::Arc;

use pi_coding_agent::core::agent_session::AgentSessionEvent;
use pi_coding_agent::core::agent_session_runtime::{
    create_agent_session_runtime, CreateAgentSessionRuntimeFactory,
    CreateAgentSessionRuntimeParams, CreateAgentSessionRuntimeResult,
};
use pi_coding_agent::core::agent_session_services::{
    create_agent_session_from_services, create_agent_session_services,
    CreateAgentSessionFromServicesOptions, CreateAgentSessionServicesOptions,
};

use super::actor::{SessionActor, SessionCommand};
use super::cwd::resolve_session_cwd;
use super::logging::write_line;
use super::transcript::serialize_session_event;
use super::types::FrontendEvent;
use super::Store;

/// Background actors are dropped after this much inactivity. Each one owns an
/// AgentSession and its MCP connections; rebuilding from the session file on
/// the next selection is cheaper than keeping every visited session alive.
const ACTOR_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// Hard cap on warm actors, least recently used evicted first.
const MAX_WARM_ACTORS: usize = 8;

/// How long to wait for a shutting-down actor to finish its teardown.
const SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);

/// Event types the webview actually handles. Everything else only drives
/// backend state (status flips) or diagnostics and never crosses IPC.
const FRONTEND_EVENTS: &[&str] = &[
    "message_start",
    "text_delta",
    "thinking_delta",
    "toolcall_start",
    "toolcall_delta",
    "toolcall_end",
    "message_done",
    "message_end",
    "tool_execution_start",
    "tool_execution_update",
    "tool_execution_end",
    "queue_update",
    "auto_retry_start",
    "auto_retry_end",
];

/// The first model with usable credentials; the registry always holds
/// builtins, so the only way this is `None` is an empty registry.
fn fallback_model(
    registry: &pi_coding_agent::core::model_registry::ModelRegistry,
) -> pi_agent_core::pi_ai_types::Model {
    let available = registry.get_available();
    available.into_iter().next().unwrap_or_else(|| {
        // No provider has auth configured (fresh install, no env keys, no
        // models.json). Fall back to the first model in the registry so
        // session creation succeeds; the agent surfaces a graceful "No API
        // key configured" error on the first message instead of panicking.
        registry
            .get_models()
            .into_iter()
            .next()
            .expect("registry always has builtin models")
    })
}

/// The (provider, model) the session last ran with, read from the newest
/// message that records one. Sessions don't store a session-level model, so
/// this is how a reopened conversation keeps its model.
fn last_session_model(
    session_manager: &pi_coding_agent::core::session_manager::SessionManager,
) -> Option<(String, String)> {
    use pi_coding_agent::core::session_manager::SessionEntry;
    for entry in session_manager.get_entries().iter().rev() {
        if let SessionEntry::Message { message, .. } = entry {
            let provider = message.get("provider").and_then(serde_json::Value::as_str)?;
            let model = message.get("model").and_then(serde_json::Value::as_str)?;
            if !provider.is_empty() && !model.is_empty() {
                return Some((provider.to_string(), model.to_string()));
            }
        }
    }
    None
}

impl Store {
    /// Build the runtime factory closure that creates AgentSessions.
    ///
    /// The factory captures the Store, reads current state at
    /// creation time, and subscribes to session events before returning. The
    /// subscription reads the session id from a shared holder (updated by the
    /// actor on clone/import) so events keep the correct id after the session
    /// manager is swapped.
    fn build_runtime_factory(
        self: &Arc<Self>,
    ) -> (
        CreateAgentSessionRuntimeFactory,
        Arc<std::sync::Mutex<String>>,
    ) {
        let store = self.clone();
        // Current session id, shared with the actor so import swaps keep
        // the event subscription's sid in sync.
        let sid_holder = Arc::new(std::sync::Mutex::new(String::new()));
        let sid_holder_f = sid_holder.clone();
        let factory: CreateAgentSessionRuntimeFactory =
            Arc::new(move |params: CreateAgentSessionRuntimeParams| {
                let store = store.clone();
                let sid_holder = sid_holder_f.clone();
                Box::pin(async move {
                    pi_ai::providers::register_builtins::register_built_in_api_providers();

                    // Build the registry up front and pass it in so
                    // create_agent_session_services wires the auth.json credential
                    // resolver onto it (pi-rs v1.82.9+).
                    let registry = pi_coding_agent::core::model_registry::ModelRegistry::new(
                        pi_coding_agent::core::model_registry::ModelRegistry::builtin_models_list(),
                    );

                    let services =
                        create_agent_session_services(CreateAgentSessionServicesOptions {
                            cwd: params.cwd.clone(),
                            agent_dir: Some(params.agent_dir.clone()),
                            auth_storage: None,
                            settings_manager: None,
                            model_registry: Some(registry),
                            resource_loader_options: None,
                        })
                        .await;

                    let (provider, model_id) = {
                        let settings = services.settings_manager.get_settings();
                        (
                            settings.default_provider.clone(),
                            settings.default_model.clone(),
                        )
                    };

                    let registry = &services.model_registry;
                    let initial_model = provider
                        .as_ref()
                        .and_then(|p| model_id.as_ref().and_then(|m| registry.find(p, m)));

                    // Reopening an old conversation keeps the model it last
                    // ran with (recorded on its messages) instead of adopting
                    // the current global default or a fallback.
                    let saved = last_session_model(&params.session_manager);
                    let model = match saved {
                        Some((saved_provider, saved_model_id)) => {
                            let restored = pi_coding_agent::core::model_resolver::restore_model_from_session(
                                &saved_provider,
                                &saved_model_id,
                                initial_model.as_ref(),
                                registry,
                            );
                            restored
                                .model
                                .unwrap_or_else(|| initial_model.unwrap_or_else(|| fallback_model(registry)))
                        }
                        None => initial_model.unwrap_or_else(|| fallback_model(registry)),
                    };

                    // `create_agent_session_from_services` returns the
                    // services it consumed, so the runtime result reuses them
                    // instead of rebuilding (and rescanning resources for) a
                    // second copy.

                    // Scoped models (Ctrl/Cmd+P cycling) come from the UI
                    // state, persisted in ui-state.json — pi-rs has no
                    // settings key for them. Patterns are `provider/modelId`.
                    let scoped_models = {
                        let patterns = {
                            let state = store.state.lock().await;
                            state.global_model_settings.enabled_model_patterns.clone()
                        };
                        let models: Vec<_> = patterns
                            .iter()
                            .filter_map(|pattern| {
                                let (provider, model_id) = pattern.split_once('/')?;
                                services.model_registry.find(provider, model_id)
                            })
                            .map(|model| (model, None))
                            .collect();
                        (!models.is_empty()).then_some(models)
                    };

                    // `create_agent_session_from_services` hardcodes
                    // `enable_extensions: false`, so it never auto-discovers
                    // the built-in Rust extensions. Build the registry here
                    // from settings (the same way the SDK does) and inject it
                    // explicitly — otherwise web_search/subagent disappear
                    // from resumed sessions even when enabled.
                    let extension_registry = {
                        let mut web_search = services.settings_manager.get_web_search_config();
                        let configured_key = web_search
                            .deepseek
                            .as_ref()
                            .and_then(|deepseek| deepseek.api_key.as_deref())
                            .and_then(
                                pi_coding_agent::core::resolve_config_value::resolve_config_value,
                            );
                        let api_key = configured_key.or_else(|| {
                            services.model_registry.get_api_key_for_provider("deepseek")
                        });
                        web_search
                            .deepseek
                            .get_or_insert_with(Default::default)
                            .api_key = api_key;
                        pi_coding_agent::core::extensions::builtin_extension_registry(
                            true,
                            &services.settings_manager.get_extensions_enabled(),
                            &web_search,
                            &services.settings_manager.get_web_fetch_config(),
                        )
                        .unwrap_or_default()
                    };

                    // The approval gate rides beside the built-in extensions:
                    // a gated tool call parks here until a person answers.
                    let mut extension_registry = extension_registry;
                    super::tool_policy::register_gate(
                        &mut extension_registry,
                        &store,
                        Arc::clone(&sid_holder),
                    );

                    let (session, services, result) =
                        create_agent_session_from_services(CreateAgentSessionFromServicesOptions {
                            services,
                            session_manager: params.session_manager,
                            model: Some(model),
                            thinking_level: None,
                            scoped_models,
                            tools: None,
                            no_tools: None,
                            exclude_tools: None,
                            custom_tools: None,
                            tools_options: None,
                            // Injected explicitly above: the from-services
                            // helper disables extension auto-discovery.
                            extension_registry: Some(extension_registry),
                            fallback_message: None,
                            session_start_event: params.session_start_event,
                            ui_context: None,
                            trust_override: None,
                            default_project_trust: None,
                        })
                        .await
                        .expect("Failed to create agent session");

                    // Subscribe to events. The session id comes from the shared
                    // holder so import swaps keep it in sync.
                    let store2 = store.clone();
                    session.subscribe(Arc::new(move |event: AgentSessionEvent| {
                        let sid = sid_holder
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .clone();
                        let Some((et, data)) = serialize_session_event(&event) else {
                            return;
                        };
                        // Status follows the RUN, not individual turns: a
                        // tool-calling run emits TurnEnd per round, so keying off
                        // `turn_end` made the sidebar flicker idle mid-run and
                        // fired "session finished" toasts after every tool round.
                        if et == "agent_start" {
                            let store = store2.clone();
                            let sid = sid.clone();
                            tokio::spawn(async move {
                                store
                                    .mutate(|s| {
                                        super::store::set_sess_status(s, &sid, "running");
                                    })
                                    .await;
                            });
                        } else if et == "agent_end" {
                            // `will_retry` runs continue; only the final end is idle.
                            let will_retry = data
                                .get("will_retry")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            if !will_retry {
                                let store = store2.clone();
                                let sid = sid.clone();
                                tokio::spawn(async move {
                                    store
                                        .mutate(|s| {
                                            super::store::set_sess_status(s, &sid, "idle");
                                        })
                                        .await;
                                });
                            }
                        }
                        if et == "tool_execution_start" {
                            write_line(
                                "TOOL",
                                &format!(
                                    "start sid={} id={} name={}",
                                    sid,
                                    data.get("tool_call_id")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or(""),
                                    data.get("tool_name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("?"),
                                ),
                            );
                        } else if et == "tool_execution_end" {
                            let is_error = data
                                .get("is_error")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            let text: String = data
                                .get("result")
                                .and_then(|r| r.get("content"))
                                .and_then(|c| c.as_array())
                                .map(|blocks| {
                                    blocks
                                        .iter()
                                        .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                                        .collect()
                                })
                                .unwrap_or_default();
                            let snippet: String = text.chars().take(160).collect();
                            write_line(
                                "TOOL",
                                &format!(
                                    "end   sid={} id={} name={} is_error={} result={:?}",
                                    sid,
                                    data.get("tool_call_id")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or(""),
                                    data.get("tool_name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("?"),
                                    is_error,
                                    snippet,
                                ),
                            );
                        }
                        // Background sessions keep running without a viewer:
                        // only the selected session's events reach the webview.
                        if !FRONTEND_EVENTS.contains(&et.as_str()) {
                            return;
                        }
                        if !store2.is_selected(&sid) {
                            return;
                        }
                        store2.events.emit_agent(FrontendEvent {
                            event_type: et,
                            session_id: sid,
                            data,
                        });
                    }));

                    CreateAgentSessionRuntimeResult {
                        session,
                        services,
                        diagnostics: vec![],
                        model_fallback_message: result.model_fallback_message,
                    }
                })
            });
        (factory, sid_holder)
    }

    /// Compute the default session directory for a given cwd.
    pub(super) fn session_dir_for(cwd: &str) -> String {
        let agent_dir = pi_coding_agent::config::get_agent_dir()
            .to_string_lossy()
            .to_string();
        pi_coding_agent::core::session_manager::SessionManager::default_session_dir(cwd, &agent_dir)
    }

    /// Create an AgentSessionRuntime via the factory and spawn its actor.
    /// Registers the actor under the runtime's real session id and returns
    /// `(session_id, session_file)` — the caller owns the UI record, so there
    /// is no placeholder-id rewrite here.
    pub(super) async fn spawn_actor(
        self: &Arc<Self>,
        cwd: &str,
        session_manager: pi_coding_agent::core::session_manager::SessionManager,
    ) -> Result<(String, Option<String>), String> {
        let agent_dir = pi_coding_agent::config::get_agent_dir()
            .to_string_lossy()
            .to_string();
        let (factory, sid_holder) = self.build_runtime_factory();
        // pi-rs's factory contract returns a bare result (no error channel),
        // so an upstream failure would panic inside the future. Run it on a
        // task: the panic becomes a JoinError we can return to the caller
        // instead of unwinding the command handler.
        let runtime_cwd = cwd.to_string();
        let runtime = tokio::spawn(async move {
            create_agent_session_runtime(
                factory,
                CreateAgentSessionRuntimeParams {
                    cwd: runtime_cwd,
                    agent_dir,
                    session_manager,
                    session_start_event: None,
                },
            )
            .await
        })
        .await
        .map_err(|error| format!("Failed to create agent session: {error}"))?;
        let sid = runtime.session().get_session_id();
        let session_file = runtime
            .session()
            .get_session_file()
            .map(|p| p.to_string_lossy().to_string());
        *sid_holder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = sid.clone();

        let handle = SessionActor::spawn(runtime, self.clone(), sid_holder);
        self.actors.insert(sid.clone(), handle).await;
        // pi-rs always builds a session with `one-at-a-time` queue modes and
        // only re-reads settings on reload, so apply the configured ones here.
        self.push_queue_modes(&sid).await;
        // The cap used to be checked only by the 5-minute timer; visiting many
        // sessions left every actor (and its MCP processes) alive until then.
        let store = Arc::clone(self);
        tokio::spawn(async move {
            store.evict_idle_actors().await;
        });
        Ok((sid, session_file))
    }

    /// Ensure an actor exists for `session_id` (spawn one from the record's
    /// file if missing). Used on selection so switching is instant and
    /// background sessions stay alive.
    pub async fn ensure_actor(
        self: &Arc<Self>,
        session_id: &str,
    ) -> Result<(), String> {
        if self.actors.contains(session_id).await {
            self.actors.touch(session_id).await;
            return Ok(());
        }
        // Serialize creation per session: selection warms the actor in the
        // background while commands may ask for it concurrently.
        let warmup = self.actors.warmup_lock(session_id).await;
        let _guard = warmup.lock().await;
        if self.actors.contains(session_id).await {
            self.actors.touch(session_id).await;
            return Ok(());
        }
        let (cwd, session_file) = {
            let state = self.state.lock().await;
            match state.sessions.iter().find(|s| s.id == session_id) {
                Some(s) => (
                    resolve_session_cwd(s.cwd.as_deref()),
                    s.session_file.clone().filter(|f| !f.is_empty()),
                ),
                None => return Ok(()),
            }
        };
        let session_dir = Self::session_dir_for(&cwd);
        let session_manager = pi_coding_agent::core::session_manager::SessionManager::new(
            &cwd,
            &session_dir,
            session_file.as_deref(),
            true,
            None,
        );
        let (sid, file) = self.spawn_actor(&cwd, session_manager).await?;
        // A workspace may name its own tool set: apply it as its session opens.
        if let Some(enabled) = super::workspace_tools::enabled_tools(&cwd) {
            let _ = self
                .send_cmd(&sid, |reply| super::actor::SessionCommand::SetTools {
                    enabled: enabled.clone(),
                    reply,
                })
                .await;
        }
        // Normally the runtime id equals the requested id. Backfill the file
        // path, and keep the record/selection consistent if they differ.
        if sid != session_id || file.is_some() {
            let requested = session_id.to_string();
            self.mutate(move |s| {
                if let Some(rec) = s
                    .sessions
                    .iter_mut()
                    .find(|r| r.id == requested || r.id == sid)
                {
                    rec.id = sid.clone();
                    if file.is_some() {
                        rec.session_file = file.clone();
                    }
                }
                if s.selected_session_id == requested {
                    s.selected_session_id = sid.clone();
                }
            })
            .await;
        }
        Ok(())
    }

    /// Ensure the currently selected session has an actor.
    pub async fn ensure_selected_actor(self: &Arc<Self>) -> Result<(), String> {
        let sid = self.state.lock().await.selected_session_id.clone();
        if sid.is_empty() {
            return Ok(());
        }
        self.ensure_actor(&sid).await
    }

    /// Abort and destroy a session's actor (session delete, config restart,
    /// idle eviction). Waits for the actor to finish its teardown so a new
    /// actor for the same session cannot overlap the old one's MCP processes
    /// or session file writes.
    pub async fn shutdown_actor(self: &Arc<Self>, session_id: &str) {
        if let Some(handle) = self.actors.remove(session_id).await {
            let (reply, rx) = tokio::sync::oneshot::channel();
            if handle.tx.send(SessionCommand::Shutdown { reply }).is_ok() {
                if tokio::time::timeout(SHUTDOWN_TIMEOUT, rx).await.is_err() {
                    write_line(
                        "SEL",
                        &format!("sid={session_id} actor shutdown timed out"),
                    );
                }
            }
        }
    }

    /// Tear down every actor and terminal (application exit).
    pub async fn shutdown_all(self: &Arc<Self>) {
        let ids: Vec<String> = self
            .actors
            .snapshot()
            .await
            .into_iter()
            .map(|(sid, _)| sid)
            .collect();
        let shutdowns = ids.into_iter().map(|sid| {
            let store = Arc::clone(self);
            async move { store.shutdown_actor(&sid).await }
        });
        futures::future::join_all(shutdowns).await;
        self.terminal_stop_all().await;
    }

    /// Drop actors that have been idle in the background. The selected session
    /// and any running session are never evicted; the next selection rebuilds
    /// the actor from its session file.
    pub async fn evict_idle_actors(self: &Arc<Self>) {
        let (selected, running) = {
            let state = self.state.lock().await;
            let running: std::collections::HashSet<String> = state
                .sessions
                .iter()
                .filter(|s| s.status == "running")
                .map(|s| s.id.clone())
                .collect();
            (state.selected_session_id.clone(), running)
        };
        let snapshot = self.actors.snapshot().await;
        let mut candidates: Vec<(String, std::time::Instant)> = snapshot
            .iter()
            .filter(|(sid, _)| sid != &selected && !running.contains(sid))
            .cloned()
            .collect();
        if candidates.is_empty() {
            return;
        }
        candidates.sort_by_key(|(_, last)| *last);
        let now = std::time::Instant::now();
        let mut victims: Vec<String> = candidates
            .iter()
            .filter(|(_, last)| now.duration_since(*last) >= ACTOR_IDLE_TIMEOUT)
            .map(|(sid, _)| sid.clone())
            .collect();
        let excess = snapshot
            .len()
            .saturating_sub(victims.len())
            .saturating_sub(MAX_WARM_ACTORS);
        if excess > 0 {
            let extra: Vec<String> = candidates
                .iter()
                .filter(|(sid, _)| !victims.contains(sid))
                .take(excess)
                .map(|(sid, _)| sid.clone())
                .collect();
            victims.extend(extra);
        }
        let shutdowns = victims.into_iter().map(|sid| {
            let store = Arc::clone(self);
            async move {
                write_line("SEL", &format!("evicting idle actor sid={sid}"));
                store.shutdown_actor(&sid).await;
            }
        });
        futures::future::join_all(shutdowns).await;
    }
}


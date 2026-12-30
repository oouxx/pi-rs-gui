//! Custom provider CRUD — manages ~/.pi-rs/agent/models.json for custom
//! (user-added) AI providers, and reads built-in provider key status.
//!
//! Provider API keys are persisted via pi-rs `AuthStorage` (auth.json), which
//! the agent sessions already read by default — no env-var hacks needed.

use pi_coding_agent::config;
use pi_coding_agent::core::auth_storage::{AuthCredential, AuthStorage};
use serde_json::{json, Map, Value};

/// Build an `AuthStorage` backed by the agent auth.json. pi-rs sessions are
/// created with `auth_storage: None`, which makes them default to this same
/// file, so keys stored here are picked up automatically.
fn auth_storage() -> AuthStorage {
    let path = config::get_agent_dir().join("auth.json");
    AuthStorage::create(path)
}

/// Read the raw custom models.json as a map of provider arrays.
///
/// pi-rs schema: `{ "providers": { "<provider>": { name, baseUrl, api,
/// apiKey, models: [{ id, name, ... }] } } }` (see pi-rs
/// `ModelRegistry::load_models_from_path`). The GUI writes this exact shape
/// so custom providers are actually picked up by the agent.
fn read_models_map() -> Map<String, Value> {
    let path = config::get_models_path();
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|c| serde_json::from_str::<Value>(&c).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// List custom providers from ~/.pi-rs/agent/models.json (pi-rs schema).
/// One entry per model under each provider.
// TODO: delegate to pi-rs once it provides a custom provider CRUD API
pub fn list_custom_providers() -> Vec<Value> {
    let map = read_models_map();
    let Some(providers) = map.get("providers").and_then(|v| v.as_object()) else {
        return vec![];
    };
    let mut out = Vec::new();
    for (provider, def) in providers {
        let api = def["api"].as_str().unwrap_or("openai-completions");
        let base_url = def["baseUrl"].as_str().unwrap_or("");
        let provider_name = def["name"].as_str().unwrap_or(provider);
        if let Some(models) = def["models"].as_array() {
            for m in models {
                out.push(json!({
                    "id": m["id"].as_str().unwrap_or(""),
                    "provider": provider,
                    "api": api,
                    "baseUrl": base_url,
                    "name": m["name"].as_str().unwrap_or(provider_name),
                }));
            }
        } else {
            out.push(json!({
                "id": provider,
                "provider": provider,
                "api": api,
                "baseUrl": base_url,
                "name": provider_name,
            }));
        }
    }
    out
}

/// Filter `provider_ids` down to those with credentials, reading auth.json
/// **once** (the per-provider helper re-reads the file on every call, which is
/// wasteful when building the provider/model lists).
pub fn providers_with_auth(provider_ids: &[String]) -> std::collections::HashSet<String> {
    let storage = auth_storage();
    provider_ids
        .iter()
        .filter(|id| storage.has_auth(id))
        .cloned()
        .collect()
}

/// Set a provider's API key. Persists via pi-rs `AuthStorage` to auth.json
/// (survives restarts). Returns the env var name used for display.
pub fn set_provider_api_key(provider_id: &str, api_key: &str) -> Result<String, String> {
    // v1.87 replaced `get_env_var_name` with `get_api_key_env_vars` (which
    // lists every candidate). Prefer ANTHROPIC_API_KEY for anthropic, whose
    // list also contains the bearer/OAuth token vars.
    let var_name = pi_ai::env_api_keys::get_api_key_env_vars(provider_id)
        .and_then(|vars| {
            vars.iter()
                .find(|v| **v == pi_ai::env_api_keys::ANTHROPIC_API_KEY_ENV)
                .or_else(|| vars.first())
                .copied()
        })
        .ok_or_else(|| format!("unknown provider '{provider_id}'"))?;
    let mut storage = auth_storage();
    storage.set(
        provider_id,
        AuthCredential::ApiKey {
            key: Some(api_key.to_string()),
            env: None,
        },
    );
    Ok(var_name.to_string())
}

//! Extension listing — Rust static extensions registered into the agent runtime.
//!
//! pi-rs does **not** load TS MIT extensions (no JS runtime; see
//! EXTENSION_LOADING_FEASIBILITY.md in pi-rs). The only extensions the
//! runtime knows are the built-in Rust extensions registered by
//! `pi_coding_agent::core::extensions::builtin_extension_registry`
//! (subagent / web_search, the latter also providing web_fetch).
//!
//! Since pi-rs v1.83.15 built-ins are **opt-in** via settings
//! `extensionsEnabled`; this module mirrors that policy so the Extensions
//! view reflects exactly what agent sessions get.

use std::collections::BTreeMap;
#[cfg(test)]
use std::collections::HashMap;
use std::collections::HashMap as Map;
use std::sync::Arc;

use pi_coding_agent::config;
use pi_coding_agent::core::extensions::{
    builtin_extension_registry, builtin_extension_registry_with_runner, ExtensionRegistry,
    BUILTIN_EXTENSION_IDS,
};
use pi_coding_agent::core::model_registry::ModelRegistry;
use pi_coding_agent::core::settings_manager::SettingsManager;
use pi_coding_agent::core::subagent_runner::{SdkSubagentRunner, SubagentChildRegistryFactory};
use serde::Deserialize;
use serde_json::{json, Map as JsonMap, Value};

use super::tool_policy::GateHandle;

/// Build a registry for an explicit `extensionsEnabled` map (no settings read).
#[cfg(test)]
fn registry_for(enabled: &HashMap<String, bool>) -> ExtensionRegistry {
    builtin_extension_registry(true, enabled, &Default::default(), &Default::default())
        .unwrap_or_default()
}

/// Settings manager over the global (agent dir) scope, which is where the
/// desktop app writes its settings.
fn settings_manager() -> SettingsManager {
    let agent_dir = config::get_agent_dir();
    SettingsManager::create(
        agent_dir.to_string_lossy().as_ref(),
        Some(agent_dir.to_string_lossy().as_ref()),
    )
}

pub fn session_registry(
    settings: &SettingsManager,
    model_registry: &ModelRegistry,
    gate: Option<GateHandle>,
    agent_dir: &str,
) -> ExtensionRegistry {
    let factory: SubagentChildRegistryFactory =
        Arc::new(move |settings, model_registry, runner| {
            let mut web_search = settings.get_web_search_config();
            let configured_key = web_search
                .deepseek
                .as_ref()
                .and_then(|deepseek| deepseek.api_key.as_deref())
                .and_then(pi_coding_agent::core::resolve_config_value::resolve_config_value);
            let api_key =
                configured_key.or_else(|| model_registry.get_api_key_for_provider("deepseek"));
            web_search
                .deepseek
                .get_or_insert_with(Default::default)
                .api_key = api_key;
            let mut registry = builtin_extension_registry_with_runner(
                true,
                &settings.get_extensions_enabled(),
                &web_search,
                &settings.get_web_fetch_config(),
                runner,
            )
            .unwrap_or_default();
            if let Some(gate) = &gate {
                gate.register(&mut registry);
            }
            registry
        });
    let runner = SdkSubagentRunner::new(agent_dir.to_string())
        .with_extension_factory(Arc::clone(&factory))
        .boxed();
    (factory)(settings, model_registry, runner)
}

/// Derive the extension name from a stamped `<builtin:name>` source path.
fn extension_name(source_path: &str) -> String {
    source_path
        .trim_start_matches("<builtin:")
        .trim_end_matches('>')
        .to_string()
}

/// Summarize the registered extensions for the frontend: one entry per
/// extension, with the tools and slash commands it contributes.
///
/// Built-ins are opt-in, but the view lists **all** of them with an
/// `enabled` flag so the user can turn them on/off. The registry is built
/// with every id enabled to discover each extension's tools/commands.
pub fn list_extensions() -> Vec<Value> {
    let mgr = settings_manager();
    let enabled = mgr.get_extensions_enabled();
    let all_enabled: Map<String, bool> = BUILTIN_EXTENSION_IDS
        .iter()
        .map(|id| ((*id).to_string(), true))
        .collect();
    let registry = builtin_extension_registry(
        true,
        &all_enabled,
        &mgr.get_web_search_config(),
        &mgr.get_web_fetch_config(),
    )
    .unwrap_or_default();

    let mut items = summarize(&registry);
    for item in &mut items {
        let name = item["name"].as_str().unwrap_or("");
        item["enabled"] = json!(enabled.get(name).copied().unwrap_or(false));
    }
    items
}

/// Toggle one built-in extension. Persists `extensionsEnabled` through the
/// same `SettingsManager` the agent reads; sessions pick it up on the next
/// actor restart.
pub fn set_extension_enabled(name: &str, enabled: bool) -> Result<(), String> {
    if !BUILTIN_EXTENSION_IDS.contains(&name) {
        return Err(format!("unknown built-in extension '{name}'"));
    }
    let mut mgr = settings_manager();
    let mut map = mgr.get_extensions_enabled();
    map.insert(name.to_string(), enabled);
    mgr.set_global("extensionsEnabled", json!(map));
    Ok(())
}

/// Settings the Extensions tab can edit. Secrets are reduced to a presence
/// flag so the key never crosses the IPC boundary.
pub fn get_extension_settings() -> Value {
    let mgr = settings_manager();
    let search = mgr.get_web_search_config();
    let fetch = mgr.get_web_fetch_config();
    let deepseek = search.deepseek.unwrap_or_default();
    let searxng = search.searxng.unwrap_or_default();
    let ollama = search.ollama.unwrap_or_default();
    let crawl4ai = fetch.crawl4ai.unwrap_or_default();
    json!({
        "webSearch": {
            "provider": search.provider.unwrap_or_else(|| "auto".to_string()),
            "deepseekBaseUrl": deepseek.base_url.unwrap_or_default(),
            "hasDeepSeekKey": has_secret(deepseek.api_key.as_deref()),
            "searxngBaseUrl": searxng.base_url.unwrap_or_default(),
            "hasSearxngKey": has_secret(searxng.api_key.as_deref()),
            "searxngLanguage": searxng.language.unwrap_or_default(),
            "searxngCategories": searxng.categories.unwrap_or_default(),
            "searxngSafeSearch": searxng.safe_search,
            "ollamaHost": ollama.host.unwrap_or_default(),
        },
        "webFetch": {
            "provider": fetch.provider.unwrap_or_else(|| "auto".to_string()),
            "crawl4aiBaseUrl": crawl4ai.base_url.unwrap_or_default(),
            "hasCrawl4aiKey": has_secret(crawl4ai.api_key.as_deref()),
            "crawl4aiEndpoint": crawl4ai.endpoint.unwrap_or_default(),
            "crawl4aiFilter": crawl4ai.filter.unwrap_or_default(),
            "crawl4aiQuery": crawl4ai.query.unwrap_or_default(),
        }
    })
}

/// `webSearch` (search backend) as edited by the Extensions tab. Empty
/// optional strings mean "leave unset", i.e. fall back to env/defaults.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WebSearchInput {
    pub provider: String,
    pub deepseek_base_url: Option<String>,
    pub deepseek_api_key: Option<String>,
    pub clear_deepseek_api_key: bool,
    pub searxng_base_url: Option<String>,
    pub searxng_api_key: Option<String>,
    pub clear_searxng_api_key: bool,
    pub searxng_language: Option<String>,
    pub searxng_categories: Option<String>,
    pub searxng_safe_search: Option<u8>,
    pub ollama_host: Option<String>,
}

/// `webFetch` (fetch backend) as edited by the Extensions tab. DeepSeek /
/// Ollama credentials are shared with `webSearch`, so they are not repeated.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WebFetchInput {
    pub provider: String,
    pub crawl4ai_base_url: Option<String>,
    pub crawl4ai_api_key: Option<String>,
    pub clear_crawl4ai_api_key: bool,
    pub crawl4ai_endpoint: Option<String>,
    pub crawl4ai_filter: Option<String>,
    pub crawl4ai_query: Option<String>,
}

/// Persist `webSearch` and `webFetch`. Blank API keys preserve the stored
/// one unless the matching `clear_*` flag is set; blank URLs/hosts drop the
/// setting so pi-rs falls back to its env/default.
pub fn set_web_extension_config(
    search: WebSearchInput,
    fetch: WebFetchInput,
) -> Result<Value, String> {
    let search_provider = search.provider.trim().to_ascii_lowercase();
    if !matches!(
        search_provider.as_str(),
        "auto" | "searxng" | "deepseek" | "ollama"
    ) {
        return Err(format!("unknown web search provider '{search_provider}'"));
    }
    let fetch_provider = fetch.provider.trim().to_ascii_lowercase();
    if !matches!(
        fetch_provider.as_str(),
        "auto" | "crawl4ai" | "deepseek" | "ollama"
    ) {
        return Err(format!("unknown web fetch provider '{fetch_provider}'"));
    }
    let crawl4ai_endpoint =
        non_empty(fetch.crawl4ai_endpoint).map(|value| value.to_ascii_lowercase());
    if let Some(endpoint) = crawl4ai_endpoint.as_deref() {
        if !matches!(endpoint, "md" | "crawl") {
            return Err(format!(
                "unknown Crawl4AI endpoint '{endpoint}' (use 'md' or 'crawl')"
            ));
        }
    }
    let crawl4ai_filter = non_empty(fetch.crawl4ai_filter).map(|value| value.to_ascii_lowercase());
    if let Some(filter) = crawl4ai_filter.as_deref() {
        if !matches!(filter, "fit" | "raw" | "bm25" | "llm") {
            return Err(format!(
                "unknown Crawl4AI filter '{filter}' (use 'fit', 'raw', 'bm25' or 'llm')"
            ));
        }
    }

    let mut mgr = settings_manager();
    let existing = mgr.get_web_search_config();
    let existing_fetch = mgr.get_web_fetch_config();

    let mut web_search = JsonMap::new();
    web_search.insert("provider".to_string(), json!(search_provider));

    let deepseek_key = merge_secret(
        existing.deepseek.and_then(|deepseek| deepseek.api_key),
        search.deepseek_api_key,
        search.clear_deepseek_api_key,
    );
    let deepseek_base_url = non_empty(search.deepseek_base_url);
    if deepseek_base_url.is_some() || deepseek_key.is_some() {
        let mut deepseek = JsonMap::new();
        if let Some(base_url) = deepseek_base_url {
            deepseek.insert("baseUrl".to_string(), json!(base_url));
        }
        if let Some(key) = deepseek_key {
            deepseek.insert("apiKey".to_string(), json!(key));
        }
        web_search.insert("deepseek".to_string(), Value::Object(deepseek));
    }

    let searxng_key = merge_secret(
        existing.searxng.and_then(|searxng| searxng.api_key),
        search.searxng_api_key,
        search.clear_searxng_api_key,
    );
    let searxng_base_url = non_empty(search.searxng_base_url);
    let searxng_language = non_empty(search.searxng_language);
    let searxng_categories = non_empty(search.searxng_categories);
    let searxng_safe_search = search.searxng_safe_search;
    if searxng_base_url.is_some()
        || searxng_key.is_some()
        || searxng_language.is_some()
        || searxng_categories.is_some()
        || searxng_safe_search.is_some()
    {
        let mut searxng = JsonMap::new();
        if let Some(base_url) = searxng_base_url {
            searxng.insert("baseUrl".to_string(), json!(base_url));
        }
        if let Some(key) = searxng_key {
            searxng.insert("apiKey".to_string(), json!(key));
        }
        if let Some(language) = searxng_language {
            searxng.insert("language".to_string(), json!(language));
        }
        if let Some(categories) = searxng_categories {
            searxng.insert("categories".to_string(), json!(categories));
        }
        if let Some(safe_search) = searxng_safe_search {
            searxng.insert("safeSearch".to_string(), json!(safe_search));
        }
        web_search.insert("searxng".to_string(), Value::Object(searxng));
    }

    if let Some(host) = non_empty(search.ollama_host) {
        web_search.insert("ollama".to_string(), json!({ "host": host }));
    }

    let mut web_fetch = JsonMap::new();
    web_fetch.insert("provider".to_string(), json!(fetch_provider));

    let crawl4ai_key = merge_secret(
        existing_fetch
            .crawl4ai
            .and_then(|crawl4ai| crawl4ai.api_key),
        fetch.crawl4ai_api_key,
        fetch.clear_crawl4ai_api_key,
    );
    let crawl4ai_base_url = non_empty(fetch.crawl4ai_base_url);
    let crawl4ai_query = non_empty(fetch.crawl4ai_query);
    if crawl4ai_base_url.is_some()
        || crawl4ai_key.is_some()
        || crawl4ai_endpoint.is_some()
        || crawl4ai_filter.is_some()
        || crawl4ai_query.is_some()
    {
        let mut crawl4ai = JsonMap::new();
        if let Some(base_url) = crawl4ai_base_url {
            crawl4ai.insert("baseUrl".to_string(), json!(base_url));
        }
        if let Some(key) = crawl4ai_key {
            crawl4ai.insert("apiKey".to_string(), json!(key));
        }
        if let Some(endpoint) = crawl4ai_endpoint {
            crawl4ai.insert("endpoint".to_string(), json!(endpoint));
        }
        if let Some(filter) = crawl4ai_filter {
            crawl4ai.insert("filter".to_string(), json!(filter));
        }
        if let Some(query) = crawl4ai_query {
            crawl4ai.insert("query".to_string(), json!(query));
        }
        web_fetch.insert("crawl4ai".to_string(), Value::Object(crawl4ai));
    }

    mgr.set_global("webSearch", Value::Object(web_search));
    mgr.set_global("webFetch", Value::Object(web_fetch));
    Ok(get_extension_settings())
}

fn has_secret(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.trim().is_empty())
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn merge_secret(existing: Option<String>, provided: Option<String>, clear: bool) -> Option<String> {
    if clear {
        return None;
    }
    non_empty(provided).or_else(|| existing.filter(|key| !key.trim().is_empty()))
}

/// One entry per registered extension, with the tools and slash commands it
/// contributes.
fn summarize(reg: &ExtensionRegistry) -> Vec<Value> {
    let mut tools: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut commands: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();

    for tool in reg.tools() {
        let name = extension_name(&tool.source_info.path);
        tools.entry(name).or_default().push(tool.name.clone());
    }
    for cmd in reg.commands() {
        let name = extension_name(&cmd.source_info.path);
        commands
            .entry(name)
            .or_default()
            .push((cmd.name.clone(), cmd.description.clone()));
    }

    let mut names: Vec<String> = tools.keys().chain(commands.keys()).cloned().collect();
    names.sort();
    names.dedup();

    names
        .into_iter()
        .map(|name| {
            json!({
                "name": name,
                "location": "builtin",
                "tools": tools.get(&name).cloned().unwrap_or_default(),
                "commands": commands
                    .get(&name)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(n, d)| json!({"name": n, "description": d}))
                    .collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// Get a single extension by name.
pub fn get_extension(name: &str) -> Option<Value> {
    list_extensions().into_iter().find(|e| e["name"] == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enabled built-ins are listed and flagged as builtin.
    #[test]
    fn lists_enabled_builtin_extensions() {
        let enabled: HashMap<String, bool> =
            pi_coding_agent::core::extensions::BUILTIN_EXTENSION_IDS
                .iter()
                .map(|id| ((*id).to_string(), true))
                .collect();
        let ext = summarize(&registry_for(&enabled));
        let names: Vec<&str> = ext.iter().map(|e| e["name"].as_str().unwrap()).collect();
        for expected in ["subagent", "web_search"] {
            assert!(
                names.contains(&expected),
                "missing builtin extension {expected:?}; got {names:?}"
            );
        }
        // every listed extension must be flagged builtin
        for e in &ext {
            assert_eq!(e["location"], "builtin");
        }
    }

    /// Opt-in policy: missing ids register nothing.
    #[test]
    fn disabled_builtins_are_not_listed() {
        assert!(summarize(&registry_for(&HashMap::new())).is_empty());
    }
}

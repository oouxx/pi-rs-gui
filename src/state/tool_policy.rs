//! Tool approval: which tools ask a person first, what was allowed for good,
//! and the questions a run is parked on.
//!
//! The gate is a pi-rs `HookHandler` registered beside the built-in
//! extensions: `before_tool_call` awaits a person's answer (or the run's abort
//! signal) and either lets the call through, blocks it with a reason the model
//! reads, or remembers the answer as a rule in `tool-policy.json`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use pi_extension_api::{
    create_builtin_source_info, wait_aborted, ExtensionContext, ExtensionRegistry, HookBlock,
    HookHandler, HookResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};

use super::store::Store;

/// The gate's name in the extension registry.
pub const GATE_NAME: &str = "pi-rs-gui.approvals";

/// Tools that ask by default: the ones that run something or change a file.
pub const DEFAULT_GATED: &[&str] = &["bash", "write", "edit"];

/// What the model is told when a person declined a call.
const DENIED: &str = "The user declined this tool call. Ask them how to proceed.";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolPolicy {
    /// Ask before a gated tool runs. Off until the owner turns it on.
    pub ask: bool,
    /// The tools that ask.
    pub gated: Vec<String>,
    /// Remembered answers: `"<tool>"` or `"<tool>:<prefix>"`.
    pub allowed: Vec<String>,
}

impl Default for ToolPolicy {
    fn default() -> Self {
        Self {
            ask: false,
            gated: DEFAULT_GATED.iter().map(|tool| (*tool).to_string()).collect(),
            allowed: Vec::new(),
        }
    }
}

/// A tool call parked on a person's answer.
#[derive(Clone, Debug)]
pub struct PendingApproval {
    pub id: String,
    pub session: String,
    pub tool: String,
    /// What the call would do: the command line, or the path it writes.
    pub subject: String,
}

impl PendingApproval {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "session": self.session,
            "tool": self.tool,
            "subject": self.subject,
        })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_string(),
            session: value.get("session").and_then(Value::as_str).unwrap_or_default().to_string(),
            tool: value.get("tool").and_then(Value::as_str).unwrap_or_default().to_string(),
            subject: value.get("subject").and_then(Value::as_str).unwrap_or_default().to_string(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    AllowAlways,
    Deny,
}

impl Decision {
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "allow" => Some(Self::Allow),
            "always" => Some(Self::AllowAlways),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

// ── Policy file ─────────────────────────────────────────────

static POLICY: OnceLock<Mutex<ToolPolicy>> = OnceLock::new();

fn policy_store() -> &'static Mutex<ToolPolicy> {
    POLICY.get_or_init(|| Mutex::new(load_policy()))
}

fn policy_path() -> Option<PathBuf> {
    let dir = pi_coding_agent::config::get_agent_dir();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::state::logging::write_line(
            "POLICY",
            &format!("cannot create {}: {error}", dir.display()),
        );
        return None;
    }
    Some(dir.join("tool-policy.json"))
}

fn load_policy() -> ToolPolicy {
    policy_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str::<ToolPolicy>(&raw).ok())
        .unwrap_or_default()
}

fn persist_policy(policy: &ToolPolicy) {
    let Some(path) = policy_path() else {
        return;
    };
    let Ok(json) = serde_json::to_string_pretty(policy) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// The current policy.
pub fn policy() -> ToolPolicy {
    policy_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Turn asking on or off.
pub fn set_ask(ask: bool) {
    let mut guard = policy_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.ask = ask;
    persist_policy(&guard);
}

/// Forget one remembered answer.
pub fn forget_allowed(entry: &str) {
    let mut guard = policy_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.allowed.retain(|allowed| allowed != entry);
    persist_policy(&guard);
}

fn remember(tool: &str, subject: &str) {
    let entry = if subject.is_empty() {
        tool.to_string()
    } else {
        format!("{tool}:{subject}")
    };
    let mut guard = policy_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !guard.allowed.contains(&entry) {
        guard.allowed.push(entry);
        persist_policy(&guard);
    }
}

fn allows(policy: &ToolPolicy, tool: &str, subject: &str) -> bool {
    policy.allowed.iter().any(|entry| match entry.split_once(':') {
        Some((allowed_tool, prefix)) => allowed_tool == tool && subject.starts_with(prefix),
        None => entry == tool,
    })
}

// ── Pending questions ───────────────────────────────────────

static PENDING: OnceLock<Mutex<HashMap<String, (PendingApproval, oneshot::Sender<Decision>)>>> =
    OnceLock::new();
static SEQ: AtomicU64 = AtomicU64::new(1);

fn pending() -> &'static Mutex<HashMap<String, (PendingApproval, oneshot::Sender<Decision>)>> {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_id() -> String {
    format!("ask-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

fn register(approval: &PendingApproval) -> oneshot::Receiver<Decision> {
    let (tx, rx) = oneshot::channel();
    pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(approval.id.clone(), (approval.clone(), tx));
    rx
}

fn forget(id: &str) {
    pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(id);
}

/// Answer a parked call. `None` when the question is already gone (the run was
/// stopped, or the app answered it).
pub fn answer(id: &str, decision: Decision) -> Option<PendingApproval> {
    let (approval, sender) = pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(id)?;
    let _ = sender.send(decision);
    Some(approval)
}

// ── The gate ────────────────────────────────────────────────

/// What a call would do, as a person would name it: the command line for
/// `bash`, the path for a file tool.
fn subject_of(tool: &str, args: &Value) -> String {
    match tool {
        "bash" => args
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string(),
        "write" | "edit" | "read" => args
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

struct ApprovalGate {
    store: Weak<Store>,
    session: Arc<Mutex<String>>,
}

#[async_trait::async_trait]
impl HookHandler for ApprovalGate {
    fn name(&self) -> &str {
        GATE_NAME
    }

    async fn before_tool_call(
        &self,
        tool_name: String,
        args: Value,
        _ctx: &ExtensionContext,
        mut signal: Option<watch::Receiver<bool>>,
    ) -> HookResult<(String, Value)> {
        let policy = policy();
        if !policy.ask || !policy.gated.iter().any(|gated| gated == &tool_name) {
            return HookResult::Continue((tool_name, args));
        }
        let subject = subject_of(&tool_name, &args);
        if allows(&policy, &tool_name, &subject) {
            return HookResult::Continue((tool_name, args));
        }
        let Some(store) = self.store.upgrade() else {
            return HookResult::Continue((tool_name, args));
        };
        let session = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let approval = PendingApproval {
            id: next_id(),
            session,
            tool: tool_name.clone(),
            subject: subject.clone(),
        };
        let answered = register(&approval);
        store.events.emit_approval(&approval.to_json());
        let decision = tokio::select! {
            answer = answered => answer.unwrap_or(Decision::Deny),
            () = wait_aborted(&mut signal) => Decision::Deny,
        };
        forget(&approval.id);
        store.events.emit_approval_resolved(&approval.id);
        match decision {
            Decision::Allow => HookResult::Continue((tool_name, args)),
            Decision::AllowAlways => {
                remember(&tool_name, &subject);
                HookResult::Continue((tool_name, args))
            }
            Decision::Deny => HookResult::Blocked(HookBlock {
                reason: DENIED.to_string(),
                terminate: false,
            }),
        }
    }
}

/// Register the gate in a session's extension registry. The session id is the
/// shared holder the runtime's event subscription uses, so an import swap keeps
/// the questions filed under the right session.
pub fn register_gate(
    registry: &mut ExtensionRegistry,
    store: &Arc<Store>,
    session: Arc<Mutex<String>>,
) {
    registry.register(
        Box::new(ApprovalGate {
            store: Arc::downgrade(store),
            session,
        }),
        create_builtin_source_info("pi-rs-gui-approvals"),
    );
}

#[derive(Clone)]
pub struct GateHandle {
    store: Weak<Store>,
    session: Arc<Mutex<String>>,
}

impl GateHandle {
    pub fn new(store: &Arc<Store>, session: Arc<Mutex<String>>) -> Self {
        Self {
            store: Arc::downgrade(store),
            session,
        }
    }

    pub fn register(&self, registry: &mut ExtensionRegistry) {
        if let Some(store) = self.store.upgrade() {
            register_gate(registry, &store, Arc::clone(&self.session));
        }
    }
}

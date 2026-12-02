/**
 * IPC contract types mirrored from the Rust backend.
 *
 * Serde serializes our structs and pi-rs `AgentMessage`s with camelCase fields
 * (`stopReason`, `errorMessage`); the surrounding event envelopes built with
 * `json!` use snake_case (`tool_call_id`, `partial_result`).
 * Keep this file in sync whenever a command payload changes.
 */

// ── State (src-tauri/src/state/types.rs) ─────────────────────

export interface SessionRecordDto {
  id: string;
  title: string;
  updatedAt: string;
  preview: string;
  status: string;
  sessionFile?: string | null;
  config?: unknown;
  thinkingLevel?: string | null;
  cwd?: string | null;
}

export interface GlobalModelSettingsDto {
  enabledModelPatterns?: string[];
  defaultProvider?: string | null;
  defaultModelId?: string | null;
  defaultThinkingLevel?: string | null;
}

export interface DesktopStateDto {
  revision: number;
  sessions: SessionRecordDto[];
  selectedSessionId: string;
  globalModelSettings: GlobalModelSettingsDto;
}

// ── Content blocks (pi-ai ContentBlock + merge fields) ───────

export interface TextBlockDto {
  type: "text";
  text?: string;
  textSignature?: string | null;
  /** Injected by `build_display_transcript` for toolCall blocks. */
  status?: "running" | "success" | "error";
  result?: string;
  isError?: boolean;
}

export interface ThinkingBlockDto {
  type: "thinking";
  thinking?: string;
  thinkingSignature?: string | null;
  redacted?: boolean | null;
}

export interface ToolCallBlockDto {
  type: "toolCall";
  id?: string;
  name?: string;
  arguments?: unknown;
  thoughtSignature?: string | null;
  namespace?: string | null;
  status?: "running" | "success" | "error";
  result?: string;
  isError?: boolean;
  /** Tool-specific payload from the ToolResult (e.g. edit diff/patch). */
  details?: unknown;
  /** Inline images the tool returned (read on an image, screenshots, …). */
  images?: ImageBlockDto[];
}

export interface ImageBlockDto {
  type: "image";
  data?: string;
  mimeType?: string;
  /** On-disk copy of `data`, served through the Tauri asset protocol. */
  path?: string;
}

export type RawContentBlock =
  | TextBlockDto
  | ThinkingBlockDto
  | ToolCallBlockDto
  | ImageBlockDto;

// ── Agent messages / events ──────────────────────────────────

export interface AgentMessageDto {
  role?: "user" | "assistant" | "system" | "toolResult" | string;
  content?: RawContentBlock[];
  timestamp?: number;
  /** pi-rs serializes AgentMessage with camelCase fields. */
  errorMessage?: string;
  /** `"aborted"` when the user stopped the run. */
  stopReason?: string | null;
}

export interface AgentEventPayload {
  event_type: string;
  session_id: string;
  data: {
    message?: AgentMessageDto;
    contentIndex?: number;
    delta?: string;
    partial?: { content?: RawContentBlock[] };
    toolCall?: ToolCallBlockDto;
    tool_call_id?: string;
    tool_name?: string;
    result?: unknown;
    partial_result?: unknown;
    is_error?: boolean;
    will_retry?: boolean;
    /** `queue_update`: pi-rs's authoritative steering / follow-up queues. */
    steering?: string[];
    follow_up?: string[];
    /** ToolCallDelta payload (non-streamed form). */
    [key: string]: unknown;
  };
}

// ── Transcript (src-tauri/src/state/transcript.rs) ───────────

export interface TranscriptAttachmentDto {
  name: string;
  size?: number;
  inlined?: boolean;
}

export interface TranscriptItem {
  id?: string;
  kind?: string;
  role?: string;
  text?: string;
  content?: RawContentBlock[];
  /** Files the user attached; the prompt-side wrapper is not sent to the UI. */
  attachments?: TranscriptAttachmentDto[];
  createdAt?: string;
  errorMessage?: string;
  /** The user stopped this turn: content is a partial answer, not a failure. */
  interrupted?: boolean;
}

export interface TranscriptPayload {
  sessionId?: string;
  transcript: TranscriptItem[];
  /**
   * Set when the turn that produced this transcript failed (timeout, panic,
   * agent-loop error). The error bubble is re-attached by `applyTranscript`
   * so replacing the message list cannot erase it.
   */
  runError?: string | null;
}

// ── Models / providers ───────────────────────────────────────

export interface ModelOption {
  providerId: string;
  modelId: string;
  label: string;
  available: boolean;
  supportedThinkingLevels?: string[];
  /** The model accepts image input (multimodal prompt attachments). */
  supportsImages?: boolean;
  /** Provider limit on images per message, when it declares one. */
  maxImagesPerMessage?: number | null;
}

export interface ProviderInfo {
  id: string;
  name: string;
  hasAuth: boolean;
}

export interface ModelSettingsDto {
  settings: GlobalModelSettingsDto;
}

export interface DefaultModelDto {
  defaultProvider: string;
  defaultModelId: string;
  defaultThinkingLevel: string;
}

export interface CustomProviderInfo {
  id: string;
  provider: string;
  api: string;
  baseUrl: string;
  name: string;
}

// ── Skills / extensions / commands ───────────────────────────

export interface SkillInfo {
  name: string;
  description: string;
  filePath: string;
  baseDir: string;
  scope: string;
  disableModelInvocation: boolean;
}

export interface ExtensionCommandInfo {
  name: string;
  description: string;
}

export interface ExtensionInfo {
  name: string;
  location: "builtin";
  tools: string[];
  commands: ExtensionCommandInfo[];
  /** Built-ins are opt-in; false means the agent won't load it. */
  enabled: boolean;
}

export interface WebSearchSettings {
  /** "auto" resolves to SearXNG, DeepSeek or Ollama from the sections below. */
  provider: "auto" | "searxng" | "deepseek" | "ollama" | string;
  deepseekBaseUrl: string;
  /** Keys never cross IPC; only whether one is stored. */
  hasDeepSeekKey: boolean;
  searxngBaseUrl: string;
  hasSearxngKey: boolean;
  searxngLanguage: string;
  searxngCategories: string;
  searxngSafeSearch: number | null;
  ollamaHost: string;
}

export interface WebFetchSettings {
  /** "auto" prefers Crawl4AI, then the search backend's own fetch API. */
  provider: "auto" | "crawl4ai" | "deepseek" | "ollama" | string;
  crawl4aiBaseUrl: string;
  hasCrawl4aiKey: boolean;
  crawl4aiEndpoint: string;
  crawl4aiFilter: string;
  crawl4aiQuery: string;
}

/** `webSearch` as sent to `set_web_extension_config`. */
export interface WebSearchConfigInput {
  provider: string;
  deepseekBaseUrl?: string | null;
  deepseekApiKey?: string | null;
  clearDeepseekApiKey?: boolean;
  searxngBaseUrl?: string | null;
  searxngApiKey?: string | null;
  clearSearxngApiKey?: boolean;
  searxngLanguage?: string | null;
  searxngCategories?: string | null;
  searxngSafeSearch?: number | null;
  ollamaHost?: string | null;
}

/** `webFetch` as sent to `set_web_extension_config`. */
export interface WebFetchConfigInput {
  provider: string;
  crawl4aiBaseUrl?: string | null;
  crawl4aiApiKey?: string | null;
  clearCrawl4aiApiKey?: boolean;
  crawl4aiEndpoint?: string | null;
  crawl4aiFilter?: string | null;
  crawl4aiQuery?: string | null;
}

export interface ExtensionSettings {
  webSearch: WebSearchSettings;
  webFetch: WebFetchSettings;
  applied?: boolean;
  warning?: string;
}

export interface SlashCommandInfo {
  name: string;
  description?: string;
  argumentHint?: string | null;
  source?: "builtin" | "extension" | "prompt" | "skill" | string;
}

// ── Session metadata ─────────────────────────────────────────

export interface SessionInfo {
  id: string;
  found?: boolean;
  title?: string;
  cwd?: string | null;
  sessionFile?: string | null;
  messageCount?: number;
  createdAt?: string | null;
  model?: { provider?: string | null; modelId?: string | null } | null;
}

export interface TrustDecision {
  cwd: string;
  decision: boolean | null;
}

// ── General settings (src-tauri/src/state/settings.rs) ───────

export interface GeneralSettings {
  defaultThinkingLevel: string;
  compactionEnabled: boolean;
  compactionReserveTokens: number;
  compactionKeepRecentTokens: number;
  retryEnabled: boolean;
  hideThinkingBlock: boolean;
  shellPath: string | null;
  quietStartup: boolean;
  theme: string | null;
  enableSkillCommands: boolean;
  skillPaths: string[];
  promptPaths: string[];
  steeringMode: string;
  followUpMode: string;
  transport: string;
  cacheWarming: string;
  showCacheMissNotices: boolean;
  externalEditor: string | null;
  defaultProjectTrust: string;
  shellCommandPrefix: string | null;
  npmCommand: string[] | null;
  collapseChangelog: boolean;
  paths: {
    agentDir: string;
    settingsPath: string;
    sessionsDir: string;
  };
  version: string;
}

// ── MCP servers (src-tauri/src/state/mcp.rs) ─────────────────

export type McpScope = "global" | "project" | "extension";
export type McpExposure = "codemode" | "deferred" | "direct" | "hidden";
export type McpTransport = "stdio" | "http";
export type McpStatus =
  | "connected"
  | "connecting"
  | "disconnected"
  | "needs-auth"
  | "failed"
  | "closed"
  | "disabled"
  | "not-loaded";

export interface McpTool {
  name: string;
  title?: string;
  description?: string;
}

export interface McpServerInfo {
  name: string;
  scope: McpScope;
  source?: string;
  overridePath?: string | null;
  enabled: boolean;
  exposure: McpExposure;
  transport: McpTransport;
  description?: string | null;
  command?: string | null;
  args?: string[] | null;
  url?: string | null;
  timeout?: number | null;
  /** Raw pi-rs config entry; round-trip it so unmodeled fields survive edits. */
  config: Record<string, unknown>;
  status: McpStatus;
  error?: string | null;
  tools: McpTool[];
  hasResources: boolean;
  instructions?: string | null;
}

export interface McpConfigView {
  servers: McpServerInfo[];
  errors: string[];
  globalConfigPath: string;
  projectConfigPath: string;
  agentDir: string;
  cwd: string;
  /** False when a running turn blocked the actor restart. */
  applied?: boolean;
  warning?: string;
}

// ── Session model / thinking / context usage ─────────────────

export interface SessionModelState {
  provider?: string | null;
  modelId?: string | null;
  thinkingLevel?: string | null;
  supportedThinkingLevels?: string[];
}

export interface SessionUsage {
  totalTokens: number;
  contextWindow: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens?: number | null;
  cacheWriteTokens?: number | null;
  messagesCount: number;
  percentage: number;
  remainingTokens: number;
  formatted: string;
}

/** A message queued while a turn is running. */
export interface QueuedMessage {
  text: string;
  mode: "steer" | "followUp";
}

/** On-disk image cache used by the transcript (served through the asset protocol). */
export interface ImageCacheUsage {
  path: string;
  files: number;
  bytes: number;
}

export interface ImageCacheClearResult {
  removed: number;
  freedBytes: number;
}

// ── Scoped models (Ctrl/Cmd+P cycling) ───────────────────────

export interface ScopedModelsState {
  patterns: string[];
  /** False when a running turn blocked applying the new list. */
  applied?: boolean;
  warning?: string;
}

export interface CycledModel {
  provider: string;
  modelId: string;
  thinkingLevel?: string | null;
  scoped: boolean;
}

// ── Full-text session search ─────────────────────────────────

export interface SessionSearchResult {
  sessionId: string;
  title: string;
  role: string;
  snippet: string;
  timestamp?: number | null;
}

// ── MCP resources ────────────────────────────────────────────

export interface McpResource {
  uri: string;
  name?: string;
  title?: string;
  description?: string;
  mimeType?: string;
  size?: number;
}

export interface McpResourceTemplate {
  uriTemplate: string;
  name?: string;
  title?: string;
  description?: string;
  mimeType?: string;
}

export interface McpResourceContents {
  uri: string;
  mimeType?: string;
  text?: string;
  blob?: string;
}

export interface McpResourcesResult {
  resources: McpResource[];
  templates: McpResourceTemplate[];
}

// ── Prompt templates ─────────────────────────────────────────

export interface PromptTemplateInfo {
  name: string;
  description: string;
  argumentHint?: string | null;
  filePath: string;
  source: "user" | "project" | "path" | string;
  append: boolean;
}

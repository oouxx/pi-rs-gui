# pi-rs-gui

A native GPUI desktop GUI for [pi-rs](https://github.com/oouxx/pi-rs) — the Rust port of
[pi-coding-agent](https://github.com/earendil-works/pi).

## Tech Stack

| Layer | Technology |
|-------|------------|
| Desktop shell | GPUI + [GPUI Kit](https://gpui-kit.com) (`gpui-kit` 1.1, GPUI Component) |
| Agent runtime | pi-rs crates (git tag pinned in `Cargo.toml`) |
| Terminal | `portable-pty` + `vt100` |
| Tokio bridge | Backend calls run on a dedicated Tokio runtime; results return to GPUI's foreground executor |

## Features

- **Chat** — streaming assistant messages rendered with GPUI Kit `TextView`
  (Markdown tables, lists, links, code blocks with `syntect` highlighting and
  copy actions), thinking blocks with elapsed timer, copy message buttons,
  stop button, **send while a turn is running** (Enter = steer,
  Alt+Enter = follow-up), queued-message chips, context-usage indicator,
  per-session thinking level, in-chat search (Cmd/Ctrl+F), draft persistence
- **Transcript detail** — each agent run folds into one line (steps, tool
  counts, failures, elapsed) that expands to the full steps; four detail levels
  (compact / standard / detailed / full) in Settings → Appearance
- **Side panel** — per-session tabs beside the chat: **Files** (workspace
  browser with text preview), **Changes** (`git status` + diff, with a button
  that hands a file's changes to the agent) and **Subagents** (every subagent
  run of the transcript); panel width, open state and tab are remembered per
  session
- **Continue after a failure** — an error bubble offers Continue (pi-rs
  `continue_run`) and unread sessions are marked in the sidebar; a search hit
  jumps straight to its message
- **Tool cards** — rich rendering for built-in tools: `bash` command block
  with copy, `read` previews, `grep` matches, `find`/`ls` lists, inline
  `edit`/`write` diffs with add/delete stats, `web_search` / `web_fetch`
  results, `subagent` progress/results/usage, open-file-in-editor actions,
  raw args/result details, elapsed timers and click-to-enlarge image previews
- **Composer** — `/` slash commands (built-in desktop commands plus
  extension/prompt/skill commands, argument completion for `/model`),
  `@` workspace file completion with fuzzy scoring and path scoping,
  **attachments** (paste, drop, native file dialog) with image normalization
  through pi-rs and files handed to the `read` tool; pasted bytes spool to
  `~/.pi-rs/agent/attachments/<session>/`
- **Sessions & workspaces** — default workspace under
  `~/.pi-rs/agent/default-workspace` for temporary conversations, workspace
  switcher with per-workspace new conversation, workspace-scoped session list,
  relative timestamps, running spinner / stop / delete, full-text message
  search, working-directory picker with copy-path / reveal in Finder / trust;
  session info panel
- **Terminal** — embedded PTY shell dock (`$SHELL` in the session cwd),
  Chrome-style tabs, ANSI/256-color/RGB rendering, scrollback, paste and
  keyboard input; resizable panel via GPUI Kit `Resizable`
- **MCP** — Settings → MCP manages `mcp.json` servers (global/project),
  enable/disable, exposure, add/edit/delete, live status + tools/instructions,
  resource/template browsing with reading, reconnect, OAuth sign-in, logs
- **Model picker** — searchable provider/model selector in the chat header,
  thinking-level selector driven by supported levels, scoped models
  (Cmd/Ctrl+P cycling, Shift = backward), provider API keys and custom
  provider list in Settings → Models
- **Skills / Extensions** — Skills and file-based Prompts lists with preview,
  open-in-editor and resource paths; Extensions view toggles built-in
  extensions (`subagent`, `web_search` / `web_fetch`) and configures their
  backends (SearXNG / DeepSeek / Ollama, Crawl4AI)
- **Settings** — General / Models / MCP / Skills / Extensions / Keybindings /
  About backed by pi-rs `SettingsManager`; customizable, conflict-checked
  global keybindings
- **Appearance & i18n** — system / light / dark themes; English and 简体中文
  with system-language detection
- **Notifications** — OS notification when a background session finishes
- **Commands & shortcuts** — one command registry (`src/commands.rs`) behind a
  Cmd/Ctrl+K command palette (searchable, scoped to the view) and the keybindings
  editor: Cmd/Ctrl+N new thread, Cmd/Ctrl+Shift+K focus composer, Cmd/Ctrl+P
  cycle scoped models, Cmd/Ctrl+, settings, Cmd/Ctrl+F find in chat,
  Cmd/Ctrl+J toggle terminal, plus unbound commands for the side panel's tabs,
  stop run, compact, new terminal and skills
- **Auto-update** — Settings → About checks the release manifest, verifies
  SHA-256 checksums before installing, shows download progress and restarts
  into the new version (macOS app bundle, Linux portable archive, Windows
  installer). The `.github/workflows/build.yml` pipeline builds, packages and
  publishes all platform artifacts plus `latest.json`

## Architecture

```
src/
├── main.rs                 # GPUI app entry, window setup, login-shell PATH hydration
├── backend.rs              # Tokio runtime + Store handle, foreground <-> backend bridge
├── service.rs              # Async UI-facing operations over Store
├── state/                  # Ported backend state (sessions, actors, MCP, terminal, ...)
├── chat_model.rs           # Transcript / streaming block model
├── chat_store.rs           # Reactive chat state: sessions, transcript, streaming deltas, queue
├── prefs.rs / theme.rs / i18n*.rs / keybindings.rs
└── ui/
    ├── root.rs             # Sidebar, view switching, toasts, shortcuts
    ├── chat.rs             # Header, timeline, find, resizable timeline/terminal split
    ├── composer.rs         # Input, slash/@ completion, attachments, queue
    ├── message.rs          # Markdown, thinking blocks, tool cards, images
    ├── terminal.rs         # PTY terminal dock
    ├── mcp.rs / mcp_resources.rs
    ├── models.rs / skills.rs
    └── settings.rs
```

pi-rs owns agent sessions, tools, message serialization, session persistence
and model resolution. This repository only provides the desktop shell and UI
state; when a new core capability is needed it is added to pi-rs first and the
dependency tag is bumped here.

## Quick Start

```bash
make run                  # Build and launch the desktop app
make build                # Optimized release build
make test                 # Run tests
make package              # Package for the current OS
make install              # Build and install for the current OS
```

Or run Cargo directly:

```bash
cargo run
cargo build --release --locked
cargo test --bin pi-rs-gui
```

The Rust toolchain is pinned in `rust-toolchain.toml` (1.100.1). Platform
requirements follow [GPUI Kit installation](https://gpui-kit.com/docs/installation).

The app reads standard pi-rs configuration files and environment variables:

- `~/.pi-rs/agent/settings.json` — default provider / model / thinking level
- `~/.pi-rs/agent/models.json` — custom providers
- `~/.pi-rs/agent/sessions/` — JSONL sessions
- `PI_*` / provider API keys such as `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`

## Releases and Updates

1. Bump `version` in `Cargo.toml` and commit.
2. Tag `v<version>` (must match `Cargo.toml`) and push the tag.
3. `.github/workflows/build.yml` builds x86_64/aarch64 binaries for Linux
   and Windows plus Apple Silicon macOS, packages platform artifacts, and
   publishes `latest.json` plus `SHA256SUMS` to the GitHub Release.
4. Settings → About checks `latest.json`, verifies the artifact SHA-256
   checksum before installing, and relaunches:
   - macOS: replaces the whole `.app` bundle from the archive.
   - Linux: replaces the portable executable from the archive
     (AppImage and read-only system package installs report an error).
   - Windows: runs the Inno Setup installer silently and relaunches.

## Notes

- Markdown math (KaTeX) and Mermaid diagram rendering from the previous web UI
  are not yet available in the native Markdown renderer; code blocks remain
  syntax-highlighted.

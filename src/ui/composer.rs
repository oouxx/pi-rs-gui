//! Chat composer: multiline input, slash-command picker, `@` file completion,
//! attachments and queued-message chips.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, img, px, AnyElement, App, AppContext as _, ClickEvent, ClipboardEntry, ClipboardItem,
    Context, Entity, ExternalPaths, FocusHandle, ImageFormat, ImageSource, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
};
use serde_json::{json, Value};

use crate::backend::Backend;
use crate::chat_model::{QueueMode, QueuedMessage};
use crate::chat_store::{base_name, ChatStore, ComposerFile, ComposerImage, ToastVariant};
use crate::i18n::{t, tf};
use crate::service;
use crate::ui::root::{AppRoot, AppView};
use crate::ui::settings::SettingsTab;
use crate::ui::{FileCompletion, ModelOption, SlashCommand};

pub const MAX_ATTACHMENTS: usize = 8;
pub const MAX_TEXT_ATTACHMENTS: usize = 8;

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "tif", "tiff",
];

pub struct ComposerAttachment {
    pub id: u64,
    pub is_image: bool,
    pub name: String,
    pub size: Option<u64>,
    pub path: Option<String>,
    pub data: Option<String>,
    pub mime_type: Option<String>,
    pub preview: Option<ImageSource>,
}

pub struct Composer {
    backend: Arc<Backend>,
    chat: Entity<ChatStore>,
    shell: gpui::WeakEntity<AppRoot>,
    input: Entity<TextareaState>,
    session_id: Option<String>,
    cwd: Option<String>,
    attachments: Vec<ComposerAttachment>,
    next_id: u64,
    slash_commands: Vec<SlashCommand>,
    models: Vec<ModelOption>,
    slash_open: bool,
    slash_selected: usize,
    arg_open: bool,
    arg_prefix: String,
    arg_selected: usize,
    mention_open: bool,
    mention_prefix: String,
    mention_query: String,
    mention_start: usize,
    mention_quoted: bool,
    mention_files: Vec<FileCompletion>,
    mention_selected: usize,
    mention_gen: u64,
    supports_images: Option<bool>,
    max_images: Option<u32>,
    _subscriptions: Vec<Subscription>,
}

impl Composer {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat: Entity<ChatStore>,
        shell: gpui::WeakEntity<AppRoot>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(t("composer.placeholder"))
                .submit_on_enter(true)
        });
        let session_id = chat.read(cx).active_session_id.clone();
        let cwd = chat.read(cx).active_cwd();

        let mut subscriptions = vec![];
        subscriptions.push(cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            this.on_input_event(event, cx);
        }));
        subscriptions.push(cx.observe(&chat, |this, chat, cx| {
            let active = chat.read(cx).active_session_id.clone();
            if active != this.session_id {
                this.on_session_changed(active, cx);
            }
        }));

        let mut composer = Self {
            backend,
            chat,
            shell,
            input,
            session_id,
            cwd,
            attachments: vec![],
            next_id: 1,
            slash_commands: vec![],
            models: vec![],
            slash_open: false,
            slash_selected: 0,
            arg_open: false,
            arg_prefix: String::new(),
            arg_selected: 0,
            mention_open: false,
            mention_prefix: String::new(),
            mention_query: String::new(),
            mention_start: 0,
            mention_quoted: false,
            mention_files: vec![],
            mention_selected: 0,
            mention_gen: 0,
            supports_images: None,
            max_images: None,
            _subscriptions: subscriptions,
        };
        composer.load_draft(window, cx);
        composer.refresh_slash_commands(cx);
        composer.refresh_models(cx);
        composer
    }

    pub fn set_model_capabilities(
        &mut self,
        supports_images: Option<bool>,
        max_images: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        self.supports_images = supports_images;
        self.max_images = max_images;
        cx.notify();
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
    }

    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| {
            state.set_value(text.to_string(), window, cx);
        });
        cx.notify();
    }

    /// Re-read the draft from the store: the composer is not the only writer
    /// (a stopped run hands its queued inputs back).
    pub fn reload_draft(&mut self, cx: &mut Context<Self>) {
        let draft = self
            .session_id
            .as_deref()
            .map(crate::prefs::draft)
            .unwrap_or_default();
        let input = self.input.clone();
        if let Some(handle) = cx.windows().into_iter().next() {
            let _ = handle.update(cx, |_, window, cx| {
                input.update(cx, |state, cx| state.set_value(draft.clone(), window, cx));
            });
        }
        cx.notify();
    }

    fn load_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self
            .session_id
            .as_deref()
            .map(crate::prefs::draft)
            .unwrap_or_default();
        self.input.update(cx, |state, cx| {
            state.set_value(draft.clone(), window, cx);
        });
    }

    fn on_session_changed(&mut self, active: Option<String>, cx: &mut Context<Self>) {
        self.session_id = active;
        self.cwd = self.chat.read(cx).active_cwd();
        self.attachments.clear();
        self.slash_open = false;
        self.arg_open = false;
        self.mention_open = false;
        self.refresh_slash_commands(cx);
        // Restore the draft for the new session.
        let draft = self
            .session_id
            .as_deref()
            .map(crate::prefs::draft)
            .unwrap_or_default();
        let input = self.input.clone();
        let windows = cx.windows();
        if let Some(handle) = windows.into_iter().next() {
            let _ = handle.update(cx, |_, window, cx| {
                input.update(cx, |state, cx| state.set_value(draft.clone(), window, cx));
            });
        }
        cx.notify();
    }

    fn refresh_slash_commands(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = backend.store().clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .run(async move { service::list_slash_commands(&store).await })
                .await;
            if let Ok(items) = result {
                let commands: Vec<SlashCommand> = items
                    .iter()
                    .filter_map(SlashCommand::from_json)
                    .collect();
                let _ = this.update(cx, |this, cx| {
                    this.slash_commands = commands;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn refresh_models(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend.run(async { service::get_models().await }).await;
            if let Ok(value) = result {
                let models: Vec<ModelOption> = value
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().filter_map(ModelOption::from_json).collect())
                    .unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    this.models = models;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ── Input / completion ──

    fn input_value(&self, cx: &Context<Self>) -> String {
        self.input.read(cx).value().to_string()
    }

    fn on_input_event(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                let state = self.input.read(cx);
                let value = state.value().to_string();
                let cursor = state.cursor().min(value.len());
                drop(state);
                if let Some(session_id) = self.session_id.as_deref() {
                    crate::prefs::set_draft(session_id, &value);
                }
                self.update_completions(&value, cursor, cx);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let window_alt = cx
                    .windows()
                    .into_iter()
                    .next()
                    .and_then(|handle| {
                        handle
                            .update(cx, |_, window, _| window.modifiers().alt)
                            .ok()
                    })
                    .unwrap_or(false);
                self.on_press_enter(window_alt, cx);
            }
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    fn update_completions(&mut self, value: &str, cursor: usize, cx: &mut Context<Self>) {
        let text_before = &value[..cursor];

        // `/` slash command picker: only while the text is a `/query` token.
        let trimmed = value.trim_start();
        if trimmed.starts_with('/') && !trimmed.contains('\n') {
            let rest = &trimmed[1..];
            if !rest.contains(' ') {
                self.slash_open = true;
                self.slash_selected = 0;
            } else {
                self.slash_open = false;
            }
        } else {
            self.slash_open = false;
        }

        // `/model <provider/id>` argument completion.
        if let Some(rest) = text_before.strip_prefix("/model ") {
            if !rest.contains('\n') {
                self.arg_prefix = rest.trim().to_string();
                self.arg_open = true;
                self.arg_selected = 0;
            } else {
                self.arg_open = false;
            }
        } else {
            self.arg_open = false;
        }

        // `@` mention / path completion.
        if let Some(prefix) = extract_at_prefix(text_before) {
            let (raw, quoted) = parse_path_prefix(&prefix);
            let start = text_before.len().saturating_sub(prefix.len());
            self.mention_open = true;
            self.mention_prefix = prefix;
            self.mention_query = raw;
            self.mention_quoted = quoted;
            self.mention_start = start;
            self.mention_selected = 0;
            self.query_mention_files(cx);
        } else if self.mention_open {
            self.mention_open = false;
            self.mention_files.clear();
        }
    }

    fn query_mention_files(&mut self, cx: &mut Context<Self>) {
        if !self.mention_open {
            return;
        }
        self.mention_gen += 1;
        let gen = self.mention_gen;
        let query = self.mention_query.clone();
        let cwd = self.cwd.clone();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let result = backend
                .run(async move { service::file_completions(cwd, query).await })
                .await;
            if let Ok(items) = result {
                let files: Vec<FileCompletion> = items
                    .iter()
                    .filter_map(FileCompletion::from_json)
                    .collect();
                let _ = this.update(cx, |this, cx| {
                    if this.mention_gen != gen || !this.mention_open {
                        return;
                    }
                    this.mention_files = files;
                    this.mention_selected = 0;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn filtered_slash_commands(&self, cx: &Context<Self>) -> Vec<SlashCommand> {
        let value = self.input_value(cx);
        let trimmed = value.trim_start();
        let query = trimmed
            .strip_prefix('/')
            .unwrap_or("")
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_lowercase();
        self.slash_commands
            .iter()
            .filter(|command| {
                query.is_empty()
                    || command.name.to_lowercase().contains(&query)
                    || command.description.to_lowercase().contains(&query)
            })
            .cloned()
            .collect()
    }

    fn filtered_arg_models(&self) -> Vec<ModelOption> {
        let query = self.arg_prefix.trim().to_lowercase();
        self.models
            .iter()
            .filter(|model| {
                query.is_empty()
                    || model.pattern().to_lowercase().contains(&query)
                    || model.label.to_lowercase().contains(&query)
            })
            .take(15)
            .cloned()
            .collect()
    }

    fn insert_text(&mut self, text: &str, start: usize, end: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| {
            let len = state.value().len();
            let start = start.min(len);
            let end = end.min(len).max(start);
            state.set_selected_range(start..end, cx);
            state.replace(text.to_string(), window, cx);
        });
        cx.notify();
    }

    fn on_press_enter(&mut self, alt: bool, cx: &mut Context<Self>) {
        if self.slash_open {
            let commands = self.filtered_slash_commands(cx);
            if let Some(command) = commands.get(self.slash_selected.min(commands.len().saturating_sub(1))) {
                let name = command.name.clone();
                if let Some(handle) = cx.windows().into_iter().next() {
                    let value = self.input_value(cx);
                    let end = value.find(' ').unwrap_or(value.len());
                    let _ = handle.update(cx, |_, window, cx| {
                        self.input.update(cx, |state, cx| {
                            state.set_selected_range(0..end, cx);
                            state.replace(format!("/{name} "), window, cx);
                        });
                    });
                }
                self.slash_open = false;
                cx.notify();
                return;
            }
        }
        if self.mention_open {
            if let Some(item) = self.mention_files.first().cloned() {
                self.select_mention(item, cx);
                return;
            }
        }
        self.send(alt, cx);
    }

    fn select_mention(&mut self, item: FileCompletion, cx: &mut Context<Self>) {
        let end = self.mention_start + self.mention_prefix.len();
        let windows = cx.windows();
        let Some(handle) = windows.into_iter().next() else {
            return;
        };
        if item.is_dir {
            let raw = if item.path.ends_with('/') {
                item.path.clone()
            } else {
                format!("{}/", item.path)
            };
            let needs_quotes = self.mention_quoted || raw.contains(' ');
            let prefix = if needs_quotes {
                format!("@\"{raw}\"")
            } else {
                format!("@{raw}")
            };
            let _ = handle.update(cx, |_, window, cx| {
                self.input.update(cx, |state, cx| {
                    state.set_selected_range(self.mention_start..end, cx);
                    state.replace(prefix.clone(), window, cx);
                });
            });
            self.mention_prefix = if needs_quotes {
                format!("@\"{raw}\"")
            } else {
                format!("@{raw}")
            };
            self.mention_query = raw;
            self.mention_quoted = needs_quotes;
            self.query_mention_files(cx);
        } else {
            let needs_quotes = self.mention_quoted || item.path.contains(' ');
            let text = if needs_quotes {
                format!("@\"{}\" ", item.path)
            } else {
                format!("@{} ", item.path)
            };
            let _ = handle.update(cx, |_, window, cx| {
                self.input.update(cx, |state, cx| {
                    state.set_selected_range(self.mention_start..end, cx);
                    state.replace(text.clone(), window, cx);
                });
            });
            self.mention_open = false;
            self.mention_files.clear();
        }
        cx.notify();
    }

    fn select_slash_command(&mut self, name: String, cx: &mut Context<Self>) {
        let windows = cx.windows();
        let Some(handle) = windows.into_iter().next() else {
            return;
        };
        let value = self.input_value(cx);
        let end = value.find(' ').unwrap_or(value.len());
        let _ = handle.update(cx, |_, window, cx| {
            self.input.update(cx, |state, cx| {
                state.set_selected_range(0..end, cx);
                state.replace(format!("/{name} "), window, cx);
            });
        });
        self.slash_open = false;
        cx.notify();
    }

    fn select_arg_model(&mut self, model: ModelOption, cx: &mut Context<Self>) {
        let windows = cx.windows();
        let Some(handle) = windows.into_iter().next() else {
            return;
        };
        let start = "/model ".len();
        let end = start + self.arg_prefix.len();
        let pattern = model.pattern();
        let _ = handle.update(cx, |_, window, cx| {
            self.input.update(cx, |state, cx| {
                let len = state.value().len();
                let end = end.min(len);
                state.set_selected_range(start.min(end)..end, cx);
                state.replace(pattern.clone(), window, cx);
            });
        });
        self.arg_open = false;
        cx.notify();
    }

    // ── Attachments ──

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(SharedString::from(t("composer.attach"))),
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            if let Ok(Ok(Some(paths))) = result {
                let _ = this.update(cx, |this, cx| this.add_paths(paths, cx));
            }
        })
        .detach();
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let items: Vec<ComposerAttachment> = paths
            .into_iter()
            .map(|path| {
                let path_string = path.to_string_lossy().to_string();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path_string.clone());
                let size = std::fs::metadata(&path).ok().map(|meta| meta.len());
                let is_image = is_image_path(&path_string);
                let preview = if is_image {
                    Some(ImageSource::from(path.clone()))
                } else {
                    None
                };
                self.next_id += 1;
                ComposerAttachment {
                    id: self.next_id,
                    is_image,
                    name,
                    size,
                    path: Some(path_string),
                    data: None,
                    mime_type: None,
                    preview,
                }
            })
            .collect();
        self.add_attachments(items, cx);
    }

    fn add_image_bytes(
        &mut self,
        name: String,
        format: ImageFormat,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let mime = format.mime_type().to_string();
        let preview = Arc::new(gpui::Image::from_bytes(format, bytes));
        self.next_id += 1;
        let attachment = ComposerAttachment {
            id: self.next_id,
            is_image: true,
            name,
            size: None,
            path: None,
            data: Some(data),
            mime_type: Some(mime),
            preview: Some(ImageSource::Image(preview)),
        };
        self.add_attachments(vec![attachment], cx);
    }

    fn add_attachments(&mut self, incoming: Vec<ComposerAttachment>, cx: &mut Context<Self>) {
        if incoming.is_empty() {
            return;
        }
        let max_images = self.max_images.unwrap_or(MAX_ATTACHMENTS as u32).max(1) as usize;
        let current_images = self.attachments.iter().filter(|a| a.is_image).count();
        let current_files = self.attachments.len() - current_images;
        let image_room = max_images.saturating_sub(current_images);
        let file_room = MAX_TEXT_ATTACHMENTS.saturating_sub(current_files);
        let mut picked_images = 0;
        let mut picked_files = 0;
        let mut dropped = 0;
        let mut added_images = false;
        for attachment in incoming {
            if attachment.is_image {
                if picked_images < image_room {
                    picked_images += 1;
                    added_images = true;
                    self.attachments.push(attachment);
                } else {
                    dropped += 1;
                }
            } else if picked_files < file_room {
                picked_files += 1;
                self.attachments.push(attachment);
            } else {
                dropped += 1;
            }
        }
        if dropped > 0 {
            let count = image_room.max(file_room).to_string();
            let description = tf("composer.imageLimitHint", &[("count", count)]);
            self.toast(
                ToastVariant::Error,
                t("composer.tooManyAttachments"),
                Some(description),
                cx,
            );
        }
        if added_images && self.supports_images == Some(false) {
            self.toast(
                ToastVariant::Default,
                t("composer.modelNoImage"),
                Some(t("composer.modelNoImageHint")),
                cx,
            );
        }
        cx.notify();
    }

    fn remove_attachment(&mut self, id: u64, cx: &mut Context<Self>) {
        self.attachments.retain(|a| a.id != id);
        cx.notify();
    }

    fn toast(
        &mut self,
        variant: ToastVariant,
        title: impl Into<String>,
        description: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        let title = title.into();
        let _ = shell.update(cx, |root, cx| root.toast(variant, title, description, cx));
    }

    // ── Send ──

    fn send(&mut self, follow_up: bool, cx: &mut Context<Self>) {
        let text = self.input_value(cx);
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() && self.attachments.is_empty() {
            return;
        }
        if trimmed.starts_with('/') && self.try_handle_slash(&trimmed, cx) {
            self.clear(cx);
            return;
        }
        let streaming = self.chat.read(cx).streaming;
        let behavior = if streaming {
            Some(if follow_up { "followUp" } else { "steer" }.to_string())
        } else {
            None
        };
        let mut images = vec![];
        let mut files = vec![];
        for attachment in self.attachments.drain(..) {
            if attachment.is_image {
                images.push(ComposerImage {
                    name: Some(attachment.name),
                    data: attachment.data,
                    path: attachment.path,
                    mime_type: attachment.mime_type,
                });
            } else {
                files.push(ComposerFile {
                    name: Some(attachment.name),
                    data: attachment.data,
                    path: attachment.path,
                });
            }
        }
        let draft_text = text.clone();
        self.clear(cx);

        let weak = cx.entity().downgrade();
        let on_result: Box<dyn FnOnce(bool, &mut App) + 'static> = Box::new(move |ok, cx| {
            if ok {
                return;
            }
            let _ = weak.update(cx, |composer, cx| {
                let input = composer.input.clone();
                let windows = cx.windows();
                if let Some(handle) = windows.into_iter().next() {
                    let draft = draft_text.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        input.update(cx, |state, cx| {
                            state.set_value(draft.clone(), window, cx);
                        });
                    });
                }
                cx.notify();
            });
        });
        self.chat.update(cx, |chat, cx| {
            chat.send_message(text, images, behavior, files, Some(on_result), cx);
        });
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if let Some(session_id) = self.session_id.as_deref() {
            crate::prefs::set_draft(session_id, "");
        }
        let input = self.input.clone();
        let windows = cx.windows();
        if let Some(handle) = windows.into_iter().next() {
            let _ = handle.update(cx, |_, window, cx| {
                input.update(cx, |state, cx| state.set_value("", window, cx));
            });
        }
        self.slash_open = false;
        self.arg_open = false;
        self.mention_open = false;
        cx.notify();
    }

    /// Run a built-in slash command from outside the field (the command palette).
    pub fn run_slash(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        self.try_handle_slash(text, cx)
    }

    fn try_handle_slash(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let mut parts = text.split_whitespace();
        let command = parts.next().unwrap_or("");
        let arg = parts.collect::<Vec<_>>().join(" ");
        match command {
            "/new" => {
                let cwd = crate::prefs::current_project()
                    .or_else(|| self.chat.read(cx).active_cwd())
                    .or_else(|| {
                        Some(
                            crate::state::cwd::default_workspace_path()
                                .to_string_lossy()
                                .to_string(),
                        )
                    });
                self.chat
                    .update(cx, |chat, cx| chat.create_session(None, cwd, None, cx));
                let shell = self.shell.clone();
                let _ = shell.update(cx, |root, cx| {
                    root.view = AppView::Chat;
                    cx.notify();
                });
                true
            }
            "/handoff" => {
                let backend = self.backend.clone();
                let store = backend.store().clone();
                let note = (!arg.is_empty()).then_some(arg);
                let shell = self.shell.clone();
                cx.spawn(async move |_this, cx| {
                    let result = backend
                        .run(async move { service::reset_context(&store, note).await })
                        .await;
                    if let Err(error) = result {
                        let _ = shell.update(cx, |root, cx| {
                            root.toast(
                                ToastVariant::Error,
                                t("chat.handoffFailed"),
                                Some(error.to_string()),
                                cx,
                            );
                        });
                    }
                })
                .detach();
                true
            }
            "/compact" => {
                let backend = self.backend.clone();
                let store = backend.store().clone();
                let instructions = if arg.is_empty() { None } else { Some(arg) };
                let shell = self.shell.clone();
                cx.spawn(async move |_this, cx| {
                    let result = backend
                        .run(async move {
                            service::compact_session(&store, instructions).await
                        })
                        .await;
                    if let Err(error) = result {
                        let _ = shell.update(cx, |root, cx| {
                            root.toast(
                                ToastVariant::Error,
                                t("chat.compactFailed"),
                                Some(error.to_string()),
                                cx,
                            );
                        });
                    }
                })
                .detach();
                true
            }
            "/mcp" => {
                let shell = self.shell.clone();
                let _ = shell.update(cx, |root, cx| root.open_settings(SettingsTab::Mcp, cx));
                true
            }
            "/theme" => {
                let value = arg.to_lowercase();
                match value.as_str() {
                    "light" | "dark" | "system" => crate::theme::set_preference(&value, cx),
                    _ => {
                        let shell = self.shell.clone();
                        let _ = shell
                            .update(cx, |root, cx| root.open_settings(SettingsTab::General, cx));
                    }
                }
                true
            }
            "/model" => {
                if arg.is_empty() {
                    let shell = self.shell.clone();
                    let _ = shell.update(cx, |root, cx| {
                        root.view = AppView::Chat;
                        root.chat_view
                            .update(cx, |view, cx| view.open_model_menu(cx));
                        cx.notify();
                    });
                } else if let Some((provider, model_id)) = arg.split_once('/') {
                    let backend = self.backend.clone();
                    let store = backend.store().clone();
                    let provider = provider.to_string();
                    let model_id = model_id.to_string();
                    cx.spawn(async move |_this, cx| {
                        let _ = backend
                            .run(async move {
                                service::set_session_model(&store, provider, model_id).await
                            })
                            .await;
                    })
                    .detach();
                }
                true
            }
            "/thinking" => {
                if arg.is_empty() {
                    let shell = self.shell.clone();
                    let _ = shell.update(cx, |root, cx| {
                        root.view = AppView::Chat;
                        root.chat_view
                            .update(cx, |view, cx| view.open_model_menu(cx));
                        cx.notify();
                    });
                } else {
                    let level = crate::chat_model::canonical_thinking_level(Some(&arg)).to_string();
                    let backend = self.backend.clone();
                    let store = backend.store().clone();
                    cx.spawn(async move |_this, cx| {
                        let _ = backend
                            .run(async move {
                                service::set_session_thinking_level(&store, level).await
                            })
                            .await;
                    })
                    .detach();
                }
                true
            }
            "/import" => {
                let receiver = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(SharedString::from("JSONL session")),
                });
                let backend = self.backend.clone();
                let store = backend.store().clone();
                let shell = self.shell.clone();
                cx.spawn(async move |_this, cx| {
                    if let Ok(Ok(Some(paths))) = receiver.await {
                        if let Some(path) = paths.first() {
                            let path = path.to_string_lossy().to_string();
                            let result = backend
                                .run(async move { service::import_session(&store, path).await })
                                .await;
                            if let Err(error) = result {
                                let _ = shell.update(cx, |root, cx| {
                                    root.toast(
                                        ToastVariant::Error,
                                        t("chat.importFailed"),
                                        Some(error.to_string()),
                                        cx,
                                    );
                                });
                            }
                        }
                    }
                })
                .detach();
                true
            }
            "/trust" => {
                let shell = self.shell.clone();
                let _ = shell.update(cx, |root, cx| {
                    root.view = AppView::Chat;
                    root.chat_view
                        .update(cx, |view, cx| view.open_trust_dialog(cx));
                    cx.notify();
                });
                true
            }
            _ => false,
        }
    }

    // ── Rendering ──

    fn render_slash_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let commands = self.filtered_slash_commands(cx);
        let mut menu = v_flex()
            .w_full()
            .max_h(px(280.))
            .id("composer-slash-menu")
            .overflow_y_scrollbar()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .p_1()
            .gap_0p5();
        if commands.is_empty() {
            menu = menu.child(
                div()
                    .px_2()
                    .py_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No matching commands"),
            );
        }
        for (index, command) in commands.iter().enumerate() {
            let selected = index == self.slash_selected;
            let name = command.name.clone();
            let source = command.source.clone();
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("slash-{}", command.name)))
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .items_baseline()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(theme.secondary))
                    .hover(|style| style.bg(theme.secondary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_slash_command(name.clone(), cx);
                    }))
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(format!("/{}", command.name)),
                    )
                    .when_some(command.argument_hint.clone(), |el, hint| {
                        el.child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(hint),
                        )
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(command.description.clone()),
                    )
                    .when(source != "builtin", |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(source.clone()),
                        )
                    }),
            );
        }
        menu.into_any_element()
    }

    fn render_mention_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let files = self.mention_files.clone();
        let mut menu = v_flex()
            .w_full()
            .max_h(px(200.))
            .id("composer-mention-menu")
            .overflow_y_scrollbar()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .p_1()
            .gap_0p5();
        if files.is_empty() {
            menu = menu.child(
                div()
                    .px_2()
                    .py_2()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("No files found"),
            );
        }
        for file in files.iter() {
            let item = file.clone();
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("mention-{}", file.path)))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.secondary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_mention(item.clone(), cx);
                    }))
                    .child(
                        Icon::new(if file.is_dir {
                            IconName::Folder
                        } else {
                            IconName::FileText
                        })
                        .size(px(12.))
                        .text_color(if file.is_dir {
                            theme.success
                        } else {
                            theme.muted_foreground
                        }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .text_color(theme.foreground)
                            .child(if file.is_dir {
                                format!("{}/", file.name)
                            } else {
                                file.name.clone()
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(220.))
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(file.path.clone()),
                    ),
            );
        }
        menu.into_any_element()
    }

    fn render_arg_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let models = self.filtered_arg_models();
        let mut menu = v_flex()
            .w_full()
            .max_h(px(200.))
            .id("composer-arg-menu")
            .overflow_y_scrollbar()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .p_1()
            .gap_0p5();
        if models.is_empty() {
            menu = menu.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("No matching models"),
            );
        }
        for model in models {
            let item = model.clone();
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("arg-{}", model.pattern())))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.secondary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_arg_model(item.clone(), cx);
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .text_color(theme.foreground)
                            .child(model.model_id.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(model.provider_id.clone()),
                    ),
            );
        }
        menu.into_any_element()
    }

    fn render_queue_chips(
        &self,
        queued: &[QueuedMessage],
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .flex_wrap()
            .gap_1p5()
            .children(queued.iter().map(|item| {
                let withdraw = item.id.clone().map(|id| {
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.chat
                            .update(cx, |chat, cx| chat.withdraw_queued(id.clone(), cx));
                    })
                });
                h_flex()
                    .px_2p5()
                    .py_1()
                    .gap_1p5()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted.opacity(0.8))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(match item.mode {
                                QueueMode::Steer => t("composer.steer"),
                                QueueMode::FollowUp => t("composer.queued"),
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(240.))
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(item.text.clone()),
                    )
                    .when_some(withdraw, |el, withdraw| {
                        el.child(
                            div()
                                .id(SharedString::from(format!(
                                    "queue-withdraw-{}",
                                    item.id.clone().unwrap_or_default()
                                )))
                                .cursor_pointer()
                                .rounded_full()
                                .hover(|style| style.bg(theme.muted))
                                .on_click(withdraw)
                                .child(
                                    Icon::new(IconName::X)
                                        .size(px(11.))
                                        .text_color(theme.muted_foreground),
                                ),
                        )
                    })
            }))
            .into_any_element()
    }

    fn render_attachments(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .flex_wrap()
            .gap_2()
            .children(self.attachments.iter().map(|attachment| {
                let id = attachment.id;
                if attachment.is_image {
                    let remove = cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.remove_attachment(id, cx);
                    });
                    div()
                        .id(SharedString::from(format!("attachment-{id}")))
                        .relative()
                        .size(px(56.))
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.secondary.opacity(0.6))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(attachment.preview.clone(), |el, source| {
                            el.child(img(source).size_full().object_fit(ObjectFit::Cover))
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("attachment-remove-{id}")))
                                .absolute()
                                .top(px(2.))
                                .right(px(2.))
                                .size(px(16.))
                                .rounded_md()
                                .bg(crate::theme::media_scrim())
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(|window, cx| {
                                    Tooltip::new(t("composer.removeAttachment")).build(window, cx)
                                })
                                .on_click(remove)
                                .child(
                                    Icon::new(IconName::X)
                                        .size(px(10.))
                                        .text_color(crate::theme::media_ink()),
                                ),
                        )
                        .into_any_element()
                } else {
                    let remove = cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.remove_attachment(id, cx);
                    });
                    h_flex()
                        .id(SharedString::from(format!("attachment-{id}")))
                        .px_2()
                        .py_1()
                        .gap_1p5()
                        .items_center()
                        .max_w(px(240.))
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.secondary.opacity(0.6))
                        .child(
                            Icon::new(IconName::FileText)
                                .size(px(12.))
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(attachment.name.clone()),
                        )
                        .when_some(attachment.size, |el, size| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(crate::ui::format_size(size)),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("attachment-remove-{id}")))
                                .size(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(|window, cx| {
                                    Tooltip::new(t("composer.removeFile")).build(window, cx)
                                })
                                .on_click(remove)
                                .child(
                                    Icon::new(IconName::X)
                                        .size(px(11.))
                                        .text_color(theme.muted_foreground),
                                ),
                        )
                        .into_any_element()
                }
            }))
            .into_any_element()
    }

    fn render_input_box(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let chat = self.chat.read(cx);
        let streaming = chat.streaming;
        let has_input = !self.input_value(cx).trim().is_empty() || !self.attachments.is_empty();
        let terminal_open = self
            .shell
            .read_with(cx, |root, app| root.chat_view.read(app).terminal_open())
            .unwrap_or(false);
        let weak = cx.entity().downgrade();
        let on_paste = move |item: &ClipboardItem, _window: &mut Window, cx: &mut App| -> bool {
            let mut handled = false;
            for entry in item.entries() {
                match entry {
                    ClipboardEntry::Image(image) => {
                        let name = format!("image.{}", image.format.extension());
                        let format = image.format;
                        let bytes = image.bytes.clone();
                        handled = true;
                        let _ = weak.update(cx, |this, cx| {
                            this.add_image_bytes(name, format, bytes, cx);
                        });
                    }
                    ClipboardEntry::ExternalPaths(paths) => {
                        let paths = paths.paths().to_vec();
                        handled = true;
                        let _ = weak.update(cx, |this, cx| this.add_paths(paths, cx));
                    }
                    ClipboardEntry::String(_) => {}
                }
            }
            handled
        };

        v_flex()
            .w_full()
            .rounded_2xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .p_2()
            .gap_1()
            .child(
                Textarea::new(&self.input)
                    .appearance(false)
                    .bordered(false)
                    .on_paste(on_paste),
            )
            .child(
                h_flex()
                    .px_1()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("composer-attach")
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::Paperclip).size(px(14.)))
                            .tooltip(t("composer.attach"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.pick_files(cx);
                            })),
                    )
                    .child({
                        let button = Button::new("composer-terminal")
                            .small()
                            .icon(Icon::new(IconName::SquareTerminal).size(px(14.)))
                            .tooltip(t("chat.toggleTerminal"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let shell = this.shell.clone();
                                let _ = shell.update(cx, |root, cx| {
                                    root.chat_view.update(cx, |view, cx| {
                                        view.toggle_terminal(window, cx);
                                    });
                                });
                            }));
                        if terminal_open {
                            button.outline()
                        } else {
                            button.ghost()
                        }
                    })
                    .child(div().flex_1())
                    .when(streaming, |el| {
                        el.when(has_input, |el| {
                            el.child(
                                Button::new("composer-steer")
                                    .primary()
                                    .small()
                                    .rounded_full()
                                    .icon(Icon::new(IconName::Send).size(px(14.)))
                                    .tooltip(t("composer.sendSteering"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.send(false, cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("composer-stop")
                                .ghost()
                                .small()
                                .rounded_full()
                                .icon(Icon::new(IconName::Square).size(px(12.)))
                                .tooltip(t("composer.stopGenerating"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.chat.update(cx, |chat, cx| chat.stop(cx));
                                })),
                        )
                    })
                    .when(!streaming, |el| {
                        el.child(
                            Button::new("composer-send")
                                .primary()
                                .small()
                                .rounded_full()
                                .icon(Icon::new(IconName::Send).size(px(14.)))
                                .tooltip(t("composer.send"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.send(false, cx);
                                })),
                        )
                    }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                this.add_paths(paths.paths().to_vec(), cx);
            }))
            .into_any_element()
    }

    fn render_status_line(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let streaming = self.chat.read(cx).streaming;
        h_flex()
            .w_full()
            .h(px(16.))
            .justify_end()
            .gap_1p5()
            .text_size(px(10.5))
            .text_color(theme.muted_foreground)
            .when(streaming, |el| {
                el.child(div().child(t("composer.running")))
                    .child(div().child(t("composer.enterSteers")))
                    .child(div().opacity(0.5).child("·"))
                    .child(div().child(t("composer.altEnterQueues")))
            })
            .when(!streaming, |el| {
                el.child(div().child(t("composer.enterSend")))
                    .child(div().opacity(0.5).child("·"))
                    .child(div().child(t("composer.shiftEnter")))
            })
            .into_any_element()
    }
}

impl Render for Composer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let queued = self.chat.read(cx).queued.clone();
        let slash_menu = if self.slash_open {
            Some(self.render_slash_menu(cx))
        } else {
            None
        };
        let mention_menu = if self.mention_open {
            Some(self.render_mention_menu(cx))
        } else {
            None
        };
        let arg_menu = if self.arg_open {
            Some(self.render_arg_menu(cx))
        } else {
            None
        };
        let attachments = if self.attachments.is_empty() {
            None
        } else {
            Some(self.render_attachments(cx))
        };
        let queue_chips = if queued.is_empty() {
            None
        } else {
            Some(self.render_queue_chips(&queued, &theme, cx))
        };
        v_flex()
            .w_full()
            .flex_shrink_0()
            .px_4()
            .pt_2()
            .pb_3()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .gap_2()
                    .children(slash_menu)
                    .children(mention_menu)
                    .children(arg_menu)
                    .children(queue_chips)
                    .children(attachments)
                    .child(self.render_input_box(cx))
                    .child(self.render_status_line(cx)),
            )
    }
}

// ── Path/`@` parsing helpers (ported from composer-paths.ts) ──

const PATH_DELIMITERS: &[char] = &[' ', '\t', '"', '\'', '='];

pub fn find_last_delimiter(text: &str) -> Option<usize> {
    text.char_indices()
        .rev()
        .find(|(_, c)| PATH_DELIMITERS.contains(c))
        .map(|(index, _)| index)
}

fn find_unclosed_quote_start(text: &str) -> Option<usize> {
    let mut in_quotes = false;
    let mut quote_start = None;
    for (index, c) in text.char_indices() {
        if c == '"' {
            in_quotes = !in_quotes;
            if in_quotes {
                quote_start = Some(index);
            }
        }
    }
    if in_quotes {
        quote_start
    } else {
        None
    }
}

fn is_token_start(text: &str, index: usize) -> bool {
    index == 0
        || text[..index]
            .chars()
            .next_back()
            .map(|c| PATH_DELIMITERS.contains(&c))
            .unwrap_or(false)
}

pub fn extract_quoted_prefix(text: &str) -> Option<String> {
    let quote_start = find_unclosed_quote_start(text)?;
    if quote_start > 0 && text[..quote_start].ends_with('@') {
        if !is_token_start(text, quote_start - 1) {
            return None;
        }
        return Some(text[quote_start - 1..].to_string());
    }
    if !is_token_start(text, quote_start) {
        return None;
    }
    Some(text[quote_start..].to_string())
}

pub fn extract_at_prefix(text: &str) -> Option<String> {
    if let Some(quoted) = extract_quoted_prefix(text) {
        if quoted.starts_with("@\"") {
            return Some(quoted);
        }
    }
    let token_start = find_last_delimiter(text).map(|i| i + 1).unwrap_or(0);
    if text[token_start..].starts_with('@') {
        return Some(text[token_start..].to_string());
    }
    None
}

pub fn parse_path_prefix(prefix: &str) -> (String, bool) {
    if let Some(rest) = prefix.strip_prefix("@\"") {
        (rest.to_string(), true)
    } else if let Some(rest) = prefix.strip_prefix('@') {
        (rest.to_string(), false)
    } else {
        (prefix.to_string(), false)
    }
}

pub fn is_image_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    if lower.ends_with(".svg") {
        return false;
    }
    match lower.rsplit_once('.') {
        Some((_, ext)) => IMAGE_EXTENSIONS.contains(&ext),
        None => false,
    }
}

pub fn _unused(_: FocusHandle) {}

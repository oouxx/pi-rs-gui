//! Command registry: one declaration per action, run from a key, the command
//! palette or a button.

use gpui_kit::assets::IconName;

use crate::i18n::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CommandScope {
    /// Offered everywhere in the window.
    Global,
    /// Offered while the chat is on screen.
    Chat,
}

pub struct CommandDefinition {
    pub id: &'static str,
    pub label_key: &'static str,
    pub icon: IconName,
    /// Canonical binding (`Mod+Shift+P`); empty when the command has none.
    pub default_binding: &'static str,
    /// Extra search terms for the palette, space separated.
    pub keywords: &'static str,
    pub scope: CommandScope,
}

pub const COMMANDS: &[CommandDefinition] = &[
    CommandDefinition {
        id: "commandPalette",
        label_key: "commands.palette",
        icon: IconName::Search,
        default_binding: "Mod+K",
        keywords: "palette command menu search",
        scope: CommandScope::Global,
    },
    CommandDefinition {
        id: "newThread",
        label_key: "keybindings.newThread",
        icon: IconName::Plus,
        default_binding: "Mod+N",
        keywords: "new session chat thread",
        scope: CommandScope::Global,
    },
    CommandDefinition {
        id: "focusComposer",
        label_key: "keybindings.focusComposer",
        icon: IconName::MessageSquare,
        default_binding: "Mod+Shift+K",
        keywords: "focus input composer type",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "openSettings",
        label_key: "keybindings.openSettings",
        icon: IconName::Settings,
        default_binding: "Mod+,",
        keywords: "settings preferences options",
        scope: CommandScope::Global,
    },
    CommandDefinition {
        id: "findInChat",
        label_key: "keybindings.findInChat",
        icon: IconName::Search,
        default_binding: "Mod+F",
        keywords: "find search transcript",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "toggleTerminal",
        label_key: "keybindings.toggleTerminal",
        icon: IconName::SquareTerminal,
        default_binding: "Mod+J",
        keywords: "terminal shell panel",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "cycleModel",
        label_key: "keybindings.cycleModel",
        icon: IconName::Sparkles,
        default_binding: "Mod+P",
        keywords: "model switch next",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "cycleModelBackward",
        label_key: "keybindings.cycleModelBackward",
        icon: IconName::Sparkles,
        default_binding: "Mod+Shift+P",
        keywords: "model switch previous",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "toggleSidePanel",
        label_key: "commands.toggleSidePanel",
        icon: IconName::PanelRight,
        default_binding: "",
        keywords: "side panel files changes subagents",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "showFiles",
        label_key: "commands.showFiles",
        icon: IconName::Folder,
        default_binding: "",
        keywords: "files browse workspace",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "showChanges",
        label_key: "commands.showChanges",
        icon: IconName::FilePen,
        default_binding: "",
        keywords: "changes git diff review",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "showSubagents",
        label_key: "commands.showSubagents",
        icon: IconName::Bot,
        default_binding: "",
        keywords: "subagents agents tasks",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "stopRun",
        label_key: "commands.stopRun",
        icon: IconName::Square,
        default_binding: "",
        keywords: "stop abort cancel run",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "handoffContext",
        label_key: "commands.handoffContext",
        icon: IconName::RefreshCw,
        default_binding: "",
        keywords: "handoff reset new context start over",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "compactSession",
        label_key: "commands.compactSession",
        icon: IconName::SlidersHorizontal,
        default_binding: "",
        keywords: "compact summarize context",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "newTerminal",
        label_key: "commands.newTerminal",
        icon: IconName::SquareTerminal,
        default_binding: "",
        keywords: "terminal shell new tab",
        scope: CommandScope::Chat,
    },
    CommandDefinition {
        id: "openSkills",
        label_key: "commands.openSkills",
        icon: IconName::Puzzle,
        default_binding: "",
        keywords: "skills prompts extensions",
        scope: CommandScope::Global,
    },
];

pub fn definition(id: &str) -> Option<&'static CommandDefinition> {
    COMMANDS.iter().find(|command| command.id == id)
}

pub fn label(command: &CommandDefinition) -> String {
    t(command.label_key)
}

pub fn keywords(command: &CommandDefinition) -> Vec<&'static str> {
    command.keywords.split_whitespace().collect()
}

/// The commands offered where the focus is.
pub fn in_scope(scope: CommandScope) -> Vec<&'static CommandDefinition> {
    COMMANDS
        .iter()
        .filter(|command| command.scope == CommandScope::Global || command.scope == scope)
        .collect()
}

/// The commands that have a default binding, in declaration order.
pub fn bindable() -> Vec<&'static CommandDefinition> {
    COMMANDS
        .iter()
        .filter(|command| !command.default_binding.is_empty())
        .collect()
}

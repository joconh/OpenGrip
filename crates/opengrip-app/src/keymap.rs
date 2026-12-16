use crate::workspace::{
    CancelQuery, CloseTab, CopyConnection, CopyGridSelection, DismissOverlay, DuplicateConnection,
    EditSelectedCell, ExpandSelectStar, ExplainQuery, ExplorerDown, ExplorerEnter, ExplorerLeft,
    ExplorerRight, ExplorerUp, ExtractCte, FoldAll, FormatSql, GoToDefinition, HideApp,
    HideOtherApps, JumpToForeignKey, JumpToMatchingBracket, MinimizeWindow, NewTab, OpenDbSearch,
    OpenSettings, PaletteConfirm, PaletteDown, PaletteUp, PasteConnection, QualifyColumns, Quit,
    RefreshSchema, RenameSymbol, RunQuery, RunScript, SaveScript, SelectAllGrid,
    SelectNextOccurrence, ToggleConnect, ToggleFold, ToggleFullScreen, TogglePalette,
    ToggleSidebar, UnfoldAll,
};
use gpui_kit::KeyBinding;

/// Target desktop platform used to select native modifier keys (`cmd` vs `ctrl`)
/// and human-readable shortcut glyphs (`⌘` vs `Ctrl+`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Other,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }
}

/// User-selectable keymap preset persisted in workspace settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeymapPreset {
    #[default]
    Native,
    DataGrip,
}

impl KeymapPreset {
    pub fn from_id(id: &str) -> Self {
        if id.eq_ignore_ascii_case("datagrip") {
            Self::DataGrip
        } else {
            Self::Native
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Native => "macos",
            Self::DataGrip => "datagrip",
        }
    }

    pub const fn label(self, platform: Platform) -> &'static str {
        match (self, platform) {
            (Self::Native, Platform::MacOs) => "macOS Native",
            (Self::Native, Platform::Other) => "System Native",
            (Self::DataGrip, _) => "DataGrip",
        }
    }

    /// Root GPUI key-context string applied on `OpenGripWorkspace`.
    pub const fn workspace_key_context(self) -> &'static str {
        match self {
            Self::Native => "OpenGrip KeymapNative",
            Self::DataGrip => "OpenGrip KeymapDataGrip",
        }
    }
}

/// Logical shortcut identifiers rendered in tooltips, menus, Command Palette, and Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutId {
    RunQuery,
    RunScript,
    ExplainQuery,
    CancelQuery,
    TogglePalette,
    ToggleSidebar,
    OpenDbSearch,
    OpenSettings,
    ToggleConnect,
    NewTab,
    CloseTab,
    SaveScript,
    FormatSql,
    ExpandSelectStar,
    QualifyColumns,
    ExtractCte,
    RenameSymbol,
    SelectNextOccurrence,
    JumpToMatchingBracket,
    FoldAll,
    UnfoldAll,
    ToggleFold,
    GoToDefinition,
    JumpToForeignKey,
    RefreshSchema,
    Cut,
    Copy,
    Paste,
    Duplicate,
    SelectAll,
    ToggleFullScreen,
}

/// Human-readable shortcut label for the given preset and platform.
pub const fn shortcut_label(
    id: ShortcutId,
    preset: KeymapPreset,
    platform: Platform,
) -> &'static str {
    use KeymapPreset::*;
    use Platform::*;
    use ShortcutId::*;

    match (id, preset, platform) {
        (RunQuery, _, MacOs) => "⌘↵",
        (RunQuery, _, Other) => "Ctrl+Enter",

        (RunScript, _, MacOs) => "⌘⇧↵",
        (RunScript, _, Other) => "Ctrl+Shift+Enter",

        (ExplainQuery, _, MacOs) => "⌘E",
        (ExplainQuery, _, Other) => "Ctrl+E",

        (CancelQuery, Native, MacOs) => "⌘.",
        (CancelQuery, Native, Other) => "Ctrl+.",
        (CancelQuery, DataGrip, MacOs) => "⌘F2",
        (CancelQuery, DataGrip, Other) => "Ctrl+F2",

        (TogglePalette, Native, MacOs) => "⌘K",
        (TogglePalette, Native, Other) => "Ctrl+K",
        (TogglePalette, DataGrip, MacOs) => "⌘⇧A",
        (TogglePalette, DataGrip, Other) => "Ctrl+Shift+A",

        (ToggleSidebar, Native, MacOs) => "⌘B",
        (ToggleSidebar, Native, Other) => "Ctrl+B",
        (ToggleSidebar, DataGrip, MacOs) => "⌘1",
        (ToggleSidebar, DataGrip, Other) => "Alt+1",

        (OpenDbSearch, Native, MacOs) => "⌘⇧F",
        (OpenDbSearch, Native, Other) => "Ctrl+Shift+F",
        (OpenDbSearch, DataGrip, MacOs) => "⌘O",
        (OpenDbSearch, DataGrip, Other) => "Ctrl+N",

        (OpenSettings, _, MacOs) => "⌘,",
        (OpenSettings, Native, Other) => "Ctrl+,",
        (OpenSettings, DataGrip, Other) => "Ctrl+Alt+S",

        (ToggleConnect, _, MacOs) => "⌘⇧N",
        (ToggleConnect, _, Other) => "Ctrl+Shift+N",

        (NewTab, _, MacOs) => "⌘T",
        (NewTab, _, Other) => "Ctrl+T",

        (CloseTab, Native, MacOs) => "⌘W",
        (CloseTab, Native, Other) => "Ctrl+W",
        (CloseTab, DataGrip, MacOs) => "⌘W",
        (CloseTab, DataGrip, Other) => "Ctrl+F4",

        (SaveScript, _, MacOs) => "⌘S",
        (SaveScript, _, Other) => "Ctrl+S",

        (FormatSql, _, MacOs) => "⌘⌥L",
        (FormatSql, _, Other) => "Ctrl+Alt+L",

        (ExpandSelectStar, _, MacOs) => "⌥⌘E",
        (ExpandSelectStar, _, Other) => "Ctrl+Alt+E",

        (QualifyColumns, _, MacOs) => "⌥⌘Q",
        (QualifyColumns, _, Other) => "Ctrl+Alt+Q",

        (ExtractCte, _, MacOs) => "⌥⌘C",
        (ExtractCte, _, Other) => "Ctrl+Alt+C",

        (RenameSymbol, Native, _) => "F2",
        (RenameSymbol, DataGrip, MacOs) => "⇧F6",
        (RenameSymbol, DataGrip, Other) => "Shift+F6",

        (SelectNextOccurrence, _, MacOs) => "⌘D",
        (SelectNextOccurrence, _, Other) => "Ctrl+D",

        (JumpToMatchingBracket, _, MacOs) => "⌃M",
        (JumpToMatchingBracket, _, Other) => "Ctrl+Shift+\\",

        (FoldAll, _, MacOs) => "⌘⌥[",
        (FoldAll, _, Other) => "Ctrl+Shift+[",

        (UnfoldAll, _, MacOs) => "⌘⌥]",
        (UnfoldAll, _, Other) => "Ctrl+Shift+]",

        (ToggleFold, _, MacOs) => "⌘⌥-",
        (ToggleFold, _, Other) => "Ctrl+Shift+-",

        (GoToDefinition, Native, _) => "F12",
        (GoToDefinition, DataGrip, _) => "F4",

        (JumpToForeignKey, _, MacOs) => "⌘↓",
        (JumpToForeignKey, _, Other) => "Ctrl+Down",

        (RefreshSchema, Native, MacOs) => "⌘R",
        (RefreshSchema, Native, Other) => "Ctrl+R",
        (RefreshSchema, DataGrip, MacOs) => "⌘⌥Y",
        (RefreshSchema, DataGrip, Other) => "Ctrl+Alt+Y",

        (Cut, _, MacOs) => "⌘X",
        (Cut, _, Other) => "Ctrl+X",

        (Copy, _, MacOs) => "⌘C",
        (Copy, _, Other) => "Ctrl+C",

        (Paste, _, MacOs) => "⌘V",
        (Paste, _, Other) => "Ctrl+V",

        (Duplicate, _, MacOs) => "⌘D",
        (Duplicate, _, Other) => "Ctrl+D",

        (SelectAll, _, MacOs) => "⌘A",
        (SelectAll, _, Other) => "Ctrl+A",

        (ToggleFullScreen, _, MacOs) => "⌃⌘F",
        (ToggleFullScreen, _, Other) => "F11",
    }
}

/// Convenience wrapper for the compiled host platform.
pub const fn shortcut_label_current(id: ShortcutId, preset: KeymapPreset) -> &'static str {
    shortcut_label(id, preset, Platform::current())
}

/// Keymap reference rows shown in Settings → Editor & Data.
pub fn settings_shortcut_rows(
    preset: KeymapPreset,
    platform: Platform,
) -> Vec<(&'static str, &'static str)> {
    vec![
        (
            shortcut_label(ShortcutId::RunQuery, preset, platform),
            "Run statement at caret / selection",
        ),
        (
            shortcut_label(ShortcutId::RunScript, preset, platform),
            "Run full SQL script",
        ),
        (
            shortcut_label(ShortcutId::ExplainQuery, preset, platform),
            "Explain active query plan",
        ),
        (
            shortcut_label(ShortcutId::FormatSql, preset, platform),
            "Format SQL statement",
        ),
        (
            shortcut_label(ShortcutId::RenameSymbol, preset, platform),
            "Rename SQL symbol / alias at caret",
        ),
        (
            shortcut_label(ShortcutId::SelectNextOccurrence, preset, platform),
            "Add next occurrence cursor (multi-cursor)",
        ),
        (
            shortcut_label(ShortcutId::JumpToMatchingBracket, preset, platform),
            "Jump to matching bracket or quote",
        ),
        (
            shortcut_label(ShortcutId::FoldAll, preset, platform),
            "Fold all SQL regions",
        ),
        (
            shortcut_label(ShortcutId::UnfoldAll, preset, platform),
            "Unfold all SQL regions",
        ),
        (
            shortcut_label(ShortcutId::ToggleFold, preset, platform),
            "Toggle fold at caret",
        ),
        (
            shortcut_label(ShortcutId::GoToDefinition, preset, platform),
            "Go to Definition at caret",
        ),
        (
            shortcut_label(ShortcutId::JumpToForeignKey, preset, platform),
            "Jump to Foreign Key row in Results grid",
        ),
        (
            shortcut_label(ShortcutId::TogglePalette, preset, platform),
            "Open Command Palette",
        ),
        (
            shortcut_label(ShortcutId::OpenDbSearch, preset, platform),
            "Find in Database objects",
        ),
        (
            shortcut_label(ShortcutId::ToggleSidebar, preset, platform),
            "Toggle Database Explorer sidebar",
        ),
        (
            shortcut_label(ShortcutId::OpenSettings, preset, platform),
            "Open Settings",
        ),
    ]
}

const fn pk(platform: Platform, mac: &'static str, other: &'static str) -> &'static str {
    match platform {
        Platform::MacOs => mac,
        Platform::Other => other,
    }
}

/// Build the full platform-aware GPUI keybinding table, including both shared
/// bindings and preset-scoped (`KeymapNative` / `KeymapDataGrip`) bindings.
pub fn build_keybindings(platform: Platform) -> Vec<KeyBinding> {
    let mut bindings = vec![
        // Core query & editor bindings (shared across presets, platform-adapted)
        KeyBinding::new(pk(platform, "cmd-enter", "ctrl-enter"), RunQuery, None),
        KeyBinding::new(
            pk(platform, "cmd-shift-enter", "ctrl-shift-enter"),
            RunScript,
            None,
        ),
        KeyBinding::new(pk(platform, "cmd-e", "ctrl-e"), ExplainQuery, None),
        KeyBinding::new(pk(platform, "cmd-.", "ctrl-."), CancelQuery, None),
        KeyBinding::new(pk(platform, "cmd-k", "ctrl-k"), TogglePalette, None),
        KeyBinding::new(pk(platform, "cmd-b", "ctrl-b"), ToggleSidebar, None),
        KeyBinding::new(
            pk(platform, "cmd-shift-f", "ctrl-shift-f"),
            OpenDbSearch,
            None,
        ),
        KeyBinding::new(pk(platform, "cmd-,", "ctrl-,"), OpenSettings, None),
        KeyBinding::new(
            pk(platform, "cmd-shift-n", "ctrl-shift-n"),
            ToggleConnect,
            None,
        ),
        KeyBinding::new(pk(platform, "cmd-t", "ctrl-t"), NewTab, None),
        KeyBinding::new(pk(platform, "cmd-w", "ctrl-w"), CloseTab, None),
        KeyBinding::new(pk(platform, "cmd-s", "ctrl-s"), SaveScript, None),
        KeyBinding::new(pk(platform, "cmd-alt-l", "ctrl-alt-l"), FormatSql, None),
        KeyBinding::new(
            pk(platform, "cmd-alt-e", "ctrl-alt-e"),
            ExpandSelectStar,
            None,
        ),
        KeyBinding::new(
            pk(platform, "cmd-alt-q", "ctrl-alt-q"),
            QualifyColumns,
            None,
        ),
        KeyBinding::new(pk(platform, "cmd-alt-c", "ctrl-alt-c"), ExtractCte, None),
        KeyBinding::new(pk(platform, "cmd-r", "ctrl-r"), RefreshSchema, None),
        KeyBinding::new("f2", RenameSymbol, None),
        KeyBinding::new("shift-f6", RenameSymbol, None),
        KeyBinding::new(pk(platform, "cmd-d", "ctrl-d"), SelectNextOccurrence, None),
        KeyBinding::new(
            pk(platform, "ctrl-m", "ctrl-shift-\\"),
            JumpToMatchingBracket,
            None,
        ),
        KeyBinding::new(pk(platform, "cmd-alt-[", "ctrl-shift-["), FoldAll, None),
        KeyBinding::new(pk(platform, "cmd-alt-]", "ctrl-shift-]"), UnfoldAll, None),
        KeyBinding::new(pk(platform, "cmd-alt--", "ctrl-shift--"), ToggleFold, None),
        KeyBinding::new("f12", GoToDefinition, None),
        KeyBinding::new("escape", DismissOverlay, None),
        // Command Palette navigation
        KeyBinding::new("up", PaletteUp, Some("CommandPalette")),
        KeyBinding::new("down", PaletteDown, Some("CommandPalette")),
        KeyBinding::new("enter", PaletteConfirm, Some("CommandPalette")),
        // Results Grid
        KeyBinding::new(
            pk(platform, "cmd-c", "ctrl-c"),
            CopyGridSelection,
            Some("ResultsGrid"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-a", "ctrl-a"),
            SelectAllGrid,
            Some("ResultsGrid"),
        ),
        KeyBinding::new("enter", EditSelectedCell, Some("ResultsGrid")),
        KeyBinding::new(
            pk(platform, "cmd-down", "ctrl-down"),
            JumpToForeignKey,
            Some("ResultsGrid"),
        ),
        // Database Explorer
        KeyBinding::new(
            pk(platform, "cmd-c", "ctrl-c"),
            CopyConnection,
            Some("DatabaseExplorer"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-v", "ctrl-v"),
            PasteConnection,
            Some("DatabaseExplorer"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-d", "ctrl-d"),
            DuplicateConnection,
            Some("DatabaseExplorer"),
        ),
        KeyBinding::new("up", ExplorerUp, Some("DatabaseExplorer")),
        KeyBinding::new("down", ExplorerDown, Some("DatabaseExplorer")),
        KeyBinding::new("right", ExplorerRight, Some("DatabaseExplorer")),
        KeyBinding::new("left", ExplorerLeft, Some("DatabaseExplorer")),
        KeyBinding::new("enter", ExplorerEnter, Some("DatabaseExplorer")),
        // DataGrip preset extra/signature bindings
        KeyBinding::new(
            pk(platform, "cmd-shift-a", "ctrl-shift-a"),
            TogglePalette,
            Some("KeymapDataGrip"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-f2", "ctrl-f2"),
            CancelQuery,
            Some("KeymapDataGrip"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-alt-y", "ctrl-alt-y"),
            RefreshSchema,
            Some("KeymapDataGrip"),
        ),
        KeyBinding::new("f4", GoToDefinition, Some("KeymapDataGrip")),
        // Quit
        KeyBinding::new(pk(platform, "cmd-q", "ctrl-q"), Quit, None),
    ];

    match platform {
        Platform::MacOs => {
            bindings.push(KeyBinding::new(
                "cmd-o",
                OpenDbSearch,
                Some("KeymapDataGrip"),
            ));
            bindings.push(KeyBinding::new(
                "cmd-1",
                ToggleSidebar,
                Some("KeymapDataGrip"),
            ));
            bindings.push(KeyBinding::new("cmd-h", HideApp, None));
            bindings.push(KeyBinding::new("cmd-alt-h", HideOtherApps, None));
            bindings.push(KeyBinding::new("cmd-m", MinimizeWindow, None));
            bindings.push(KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None));
        }
        Platform::Other => {
            bindings.push(KeyBinding::new(
                "ctrl-n",
                OpenDbSearch,
                Some("KeymapDataGrip"),
            ));
            bindings.push(KeyBinding::new(
                "alt-1",
                ToggleSidebar,
                Some("KeymapDataGrip"),
            ));
            bindings.push(KeyBinding::new(
                "ctrl-alt-s",
                OpenSettings,
                Some("KeymapDataGrip"),
            ));
            bindings.push(KeyBinding::new("ctrl-f4", CloseTab, Some("KeymapDataGrip")));
            bindings.push(KeyBinding::new("f11", ToggleFullScreen, None));
        }
    }

    bindings
}

#[cfg(test)]
mod tests {
    use super::{
        KeymapPreset, Platform, ShortcutId, build_keybindings, settings_shortcut_rows,
        shortcut_label,
    };

    #[test]
    fn keymap_preset_roundtrips_and_contexts() {
        assert_eq!(KeymapPreset::from_id("macos"), KeymapPreset::Native);
        assert_eq!(KeymapPreset::from_id("native"), KeymapPreset::Native);
        assert_eq!(KeymapPreset::from_id("datagrip"), KeymapPreset::DataGrip);
        assert_eq!(KeymapPreset::from_id("DataGrip"), KeymapPreset::DataGrip);
        assert_eq!(KeymapPreset::Native.id(), "macos");
        assert_eq!(KeymapPreset::DataGrip.id(), "datagrip");
        assert_eq!(
            KeymapPreset::Native.workspace_key_context(),
            "OpenGrip KeymapNative"
        );
        assert_eq!(
            KeymapPreset::DataGrip.workspace_key_context(),
            "OpenGrip KeymapDataGrip"
        );
        assert_eq!(KeymapPreset::Native.label(Platform::MacOs), "macOS Native");
        assert_eq!(KeymapPreset::Native.label(Platform::Other), "System Native");
        assert_eq!(KeymapPreset::DataGrip.label(Platform::Other), "DataGrip");
    }

    #[test]
    fn shortcut_labels_adapt_to_platform_and_preset() {
        assert_eq!(
            shortcut_label(ShortcutId::RunQuery, KeymapPreset::Native, Platform::MacOs),
            "⌘↵"
        );
        assert_eq!(
            shortcut_label(ShortcutId::RunQuery, KeymapPreset::Native, Platform::Other),
            "Ctrl+Enter"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::TogglePalette,
                KeymapPreset::Native,
                Platform::MacOs
            ),
            "⌘K"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::TogglePalette,
                KeymapPreset::DataGrip,
                Platform::MacOs
            ),
            "⌘⇧A"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::TogglePalette,
                KeymapPreset::DataGrip,
                Platform::Other
            ),
            "Ctrl+Shift+A"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::RenameSymbol,
                KeymapPreset::Native,
                Platform::Other
            ),
            "F2"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::RenameSymbol,
                KeymapPreset::DataGrip,
                Platform::MacOs
            ),
            "⇧F6"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::RenameSymbol,
                KeymapPreset::DataGrip,
                Platform::Other
            ),
            "Shift+F6"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::OpenSettings,
                KeymapPreset::DataGrip,
                Platform::Other
            ),
            "Ctrl+Alt+S"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::ToggleFullScreen,
                KeymapPreset::Native,
                Platform::Other
            ),
            "F11"
        );
    }

    #[test]
    fn non_macos_keybindings_never_use_cmd_modifier() {
        let mac = build_keybindings(Platform::MacOs);
        let other = build_keybindings(Platform::Other);
        assert!(mac.len() >= 40);
        assert!(other.len() >= 40);

        let other_uses_platform_cmd = other
            .iter()
            .any(|kb| kb.keystrokes().iter().any(|ks| ks.modifiers().platform));
        assert!(
            !other_uses_platform_cmd,
            "Linux/Windows keybindings must use Ctrl/Alt rather than macOS Cmd"
        );

        let mac_uses_platform_cmd = mac
            .iter()
            .any(|kb| kb.keystrokes().iter().any(|ks| ks.modifiers().platform));
        assert!(mac_uses_platform_cmd);
    }

    #[test]
    fn settings_shortcut_rows_reflect_platform_and_preset() {
        let mac_native = settings_shortcut_rows(KeymapPreset::Native, Platform::MacOs);
        let win_dg = settings_shortcut_rows(KeymapPreset::DataGrip, Platform::Other);
        assert_eq!(mac_native.len(), win_dg.len());
        assert!(mac_native.iter().any(|(k, _)| *k == "⌘K"));
        assert!(win_dg.iter().all(|(k, _)| !k.contains('⌘')));
        assert!(win_dg.iter().any(|(k, _)| *k == "Ctrl+Shift+A"));
        assert!(win_dg.iter().any(|(k, _)| *k == "Shift+F6"));
    }
}

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreset {
    #[default]
    OpenGripDark,
    Darcula,
    TokyoNight,
    CatppuccinMocha,
    OpenGripLight,
}

impl ThemePreset {
    pub const ALL: &'static [ThemePreset] = &[
        ThemePreset::OpenGripDark,
        ThemePreset::Darcula,
        ThemePreset::TokyoNight,
        ThemePreset::CatppuccinMocha,
        ThemePreset::OpenGripLight,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::OpenGripDark => "dark",
            Self::Darcula => "darcula",
            Self::TokyoNight => "tokyo-night",
            Self::CatppuccinMocha => "catppuccin-mocha",
            Self::OpenGripLight => "light",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "darcula" => Self::Darcula,
            "tokyo-night" => Self::TokyoNight,
            "catppuccin-mocha" => Self::CatppuccinMocha,
            "light" => Self::OpenGripLight,
            _ => Self::OpenGripDark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenGripDark => "DataGrip Dark (New UI)",
            Self::Darcula => "Darcula Classic",
            Self::TokyoNight => "Tokyo Night",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::OpenGripLight => "DataGrip Light (New UI)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::OpenGripDark => "JetBrains New UI dark palette (#1E1F22 / #2B2D30 / #3574F0)",
            Self::Darcula => "Classic JetBrains Darcula warm charcoal (#2B2B2B / #3C3F41)",
            Self::TokyoNight => "Deep indigo canvas with neon blue accents",
            Self::CatppuccinMocha => "Soothing pastel palette on dark mocha",
            Self::OpenGripLight => "JetBrains New UI crisp light appearance (#FFFFFF / #F7F8FA)",
        }
    }

    /// Preview swatch hex colors: `(background, sidebar, primary, success/accent)`.
    pub fn preview_swatches(self) -> [u32; 4] {
        match self {
            Self::OpenGripDark => [0x1e1f22, 0x2b2d30, 0x3574f0, 0x57965c],
            Self::Darcula => [0x2b2b2b, 0x3c3f41, 0x3574f0, 0x6a8759],
            Self::TokyoNight => [0x1a1b26, 0x16161e, 0x7aa2f7, 0x9ece6a],
            Self::CatppuccinMocha => [0x1e1e2e, 0x181825, 0x89b4fa, 0xa6e3a1],
            Self::OpenGripLight => [0xffffff, 0xf7f8fa, 0x3574f0, 0x208a3c],
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::OpenGripDark => Self::Darcula,
            Self::Darcula => Self::TokyoNight,
            Self::TokyoNight => Self::CatppuccinMocha,
            Self::CatppuccinMocha => Self::OpenGripLight,
            Self::OpenGripLight => Self::OpenGripDark,
        }
    }

    pub fn apply(self, window: Option<&mut Window>, cx: &mut App) {
        let base_mode = match self {
            Self::OpenGripLight => ThemeMode::Light,
            _ => ThemeMode::Dark,
        };
        Theme::change(base_mode, window, cx);

        match self {
            Self::OpenGripDark => {
                // JetBrains DataGrip New UI (Islands Dark)
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0x1e1f22).into();
                theme.colors.foreground = rgb(0xdfe1e5).into();
                theme.colors.muted_foreground = rgb(0x868a91).into();
                theme.colors.sidebar = rgb(0x2b2d30).into();
                theme.colors.sidebar_accent = rgb(0x2e436e).into();
                theme.colors.title_bar = rgb(0x2b2d30).into();
                theme.colors.tab_bar = rgb(0x2b2d30).into();
                theme.colors.tab = rgb(0x2b2d30).into();
                theme.colors.tab_active = rgb(0x1e1f22).into();
                theme.colors.tab_foreground = rgb(0x868a91).into();
                theme.colors.tab_active_foreground = rgb(0xdfe1e5).into();
                theme.colors.status_bar = rgb(0x2b2d30).into();
                theme.colors.status_bar_border = rgb(0x393b40).into();
                theme.colors.popover = rgb(0x2b2d30).into();
                theme.colors.secondary = rgb(0x35373b).into();
                theme.colors.secondary_foreground = rgb(0xdfe1e5).into();
                theme.colors.list_hover = rgb(0x393b40).into();
                theme.colors.border = rgb(0x43454a).into();
                theme.colors.sidebar_border = rgb(0x393b40).into();
                theme.colors.input = rgb(0x52565e).into();
                theme.colors.ring = rgb(0x3574f0).into();
                theme.colors.primary = rgb(0x3574f0).into();
                theme.colors.primary_foreground = rgb(0xffffff).into();
                theme.colors.info = rgb(0x548af7).into();
                theme.colors.warning = rgb(0xe0a526).into();
                theme.colors.success = rgb(0x57965c).into();
                theme.colors.danger = rgb(0xc94f59).into();
                theme.colors.danger_foreground = rgb(0xffffff).into();
                theme.colors.table = rgb(0x1e1f22).into();
                theme.colors.table_even = rgb(0x212327).into();
                theme.colors.table_head = rgb(0x2b2d30).into();
            }
            Self::OpenGripLight => {
                // JetBrains DataGrip New UI (Light)
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0xffffff).into();
                theme.colors.foreground = rgb(0x1e1f22).into();
                theme.colors.muted_foreground = rgb(0x6c707e).into();
                theme.colors.sidebar = rgb(0xf7f8fa).into();
                theme.colors.sidebar_accent = rgb(0xd4e2ff).into();
                theme.colors.title_bar = rgb(0xf7f8fa).into();
                theme.colors.tab_bar = rgb(0xf7f8fa).into();
                theme.colors.tab = rgb(0xf7f8fa).into();
                theme.colors.tab_active = rgb(0xffffff).into();
                theme.colors.tab_foreground = rgb(0x6c707e).into();
                theme.colors.tab_active_foreground = rgb(0x1e1f22).into();
                theme.colors.status_bar = rgb(0xf7f8fa).into();
                theme.colors.status_bar_border = rgb(0xebecf0).into();
                theme.colors.popover = rgb(0xffffff).into();
                theme.colors.secondary = rgb(0xebecf0).into();
                theme.colors.secondary_foreground = rgb(0x1e1f22).into();
                theme.colors.list_hover = rgb(0xebecf0).into();
                theme.colors.border = rgb(0xdfe1e5).into();
                theme.colors.sidebar_border = rgb(0xebecf0).into();
                theme.colors.input = rgb(0xc4c9d4).into();
                theme.colors.ring = rgb(0x3574f0).into();
                theme.colors.primary = rgb(0x3574f0).into();
                theme.colors.primary_foreground = rgb(0xffffff).into();
                theme.colors.info = rgb(0x3574f0).into();
                theme.colors.warning = rgb(0xc27d04).into();
                theme.colors.success = rgb(0x208a3c).into();
                theme.colors.danger = rgb(0xdb3b4b).into();
                theme.colors.danger_foreground = rgb(0xffffff).into();
                theme.colors.table = rgb(0xffffff).into();
                theme.colors.table_even = rgb(0xfafbfd).into();
                theme.colors.table_head = rgb(0xf7f8fa).into();
            }
            Self::Darcula => {
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0x232527).into();
                theme.colors.foreground = rgb(0xdfe1e5).into();
                theme.colors.muted_foreground = rgb(0x8e9299).into();
                theme.colors.sidebar = rgb(0x313335).into();
                theme.colors.sidebar_accent = rgb(0x2f65ca).into();
                theme.colors.title_bar = rgb(0x3c3f41).into();
                theme.colors.tab_bar = rgb(0x3c3f41).into();
                theme.colors.tab = rgb(0x3c3f41).into();
                theme.colors.tab_active = rgb(0x232527).into();
                theme.colors.tab_foreground = rgb(0x8e9299).into();
                theme.colors.tab_active_foreground = rgb(0xdfe1e5).into();
                theme.colors.status_bar = rgb(0x3c3f41).into();
                theme.colors.status_bar_border = rgb(0x4b4e51).into();
                theme.colors.popover = rgb(0x313335).into();
                theme.colors.secondary = rgb(0x45494a).into();
                theme.colors.secondary_foreground = rgb(0xdfe1e5).into();
                theme.colors.list_hover = rgb(0x45494a).into();
                theme.colors.border = rgb(0x4b4e51).into();
                theme.colors.sidebar_border = rgb(0x4b4e51).into();
                theme.colors.input = rgb(0x5e6268).into();
                theme.colors.ring = rgb(0x3574f0).into();
                theme.colors.primary = rgb(0x3574f0).into();
                theme.colors.primary_foreground = rgb(0xffffff).into();
                theme.colors.info = rgb(0x6897bb).into();
                theme.colors.warning = rgb(0xcc7832).into();
                theme.colors.success = rgb(0x6a8759).into();
                theme.colors.danger = rgb(0xc75450).into();
                theme.colors.danger_foreground = rgb(0xffffff).into();
                theme.colors.table = rgb(0x2b2b2b).into();
                theme.colors.table_even = rgb(0x303234).into();
                theme.colors.table_head = rgb(0x3c3f41).into();
            }
            Self::TokyoNight => {
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0x161722).into();
                theme.colors.foreground = rgb(0xc0caf5).into();
                theme.colors.muted_foreground = rgb(0x7a82a8).into();
                theme.colors.sidebar = rgb(0x1a1b26).into();
                theme.colors.sidebar_accent = rgb(0x283457).into();
                theme.colors.title_bar = rgb(0x1a1b26).into();
                theme.colors.tab_bar = rgb(0x1a1b26).into();
                theme.colors.tab = rgb(0x1a1b26).into();
                theme.colors.tab_active = rgb(0x161722).into();
                theme.colors.tab_foreground = rgb(0x7a82a8).into();
                theme.colors.tab_active_foreground = rgb(0xc0caf5).into();
                theme.colors.status_bar = rgb(0x1a1b26).into();
                theme.colors.status_bar_border = rgb(0x292e42).into();
                theme.colors.popover = rgb(0x24283b).into();
                theme.colors.secondary = rgb(0x292e42).into();
                theme.colors.secondary_foreground = rgb(0xc0caf5).into();
                theme.colors.list_hover = rgb(0x292e42).into();
                theme.colors.border = rgb(0x363d59).into();
                theme.colors.sidebar_border = rgb(0x292e42).into();
                theme.colors.input = rgb(0x4a5270).into();
                theme.colors.ring = rgb(0x7aa2f7).into();
                theme.colors.primary = rgb(0x7aa2f7).into();
                theme.colors.primary_foreground = rgb(0x161722).into();
                theme.colors.info = rgb(0x7dcfff).into();
                theme.colors.warning = rgb(0xe0af68).into();
                theme.colors.success = rgb(0x9ece6a).into();
                theme.colors.danger = rgb(0xe05268).into();
                theme.colors.danger_foreground = rgb(0xffffff).into();
                theme.colors.table = rgb(0x1a1b26).into();
                theme.colors.table_even = rgb(0x1f2232).into();
                theme.colors.table_head = rgb(0x16161e).into();
            }
            Self::CatppuccinMocha => {
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0x181825).into();
                theme.colors.foreground = rgb(0xcdd6f4).into();
                theme.colors.muted_foreground = rgb(0x9399b2).into();
                theme.colors.sidebar = rgb(0x1e1e2e).into();
                theme.colors.sidebar_accent = rgb(0x313244).into();
                theme.colors.title_bar = rgb(0x11111b).into();
                theme.colors.tab_bar = rgb(0x1e1e2e).into();
                theme.colors.tab = rgb(0x1e1e2e).into();
                theme.colors.tab_active = rgb(0x181825).into();
                theme.colors.tab_foreground = rgb(0x9399b2).into();
                theme.colors.tab_active_foreground = rgb(0xcdd6f4).into();
                theme.colors.status_bar = rgb(0x11111b).into();
                theme.colors.status_bar_border = rgb(0x313244).into();
                theme.colors.popover = rgb(0x242438).into();
                theme.colors.secondary = rgb(0x313244).into();
                theme.colors.secondary_foreground = rgb(0xcdd6f4).into();
                theme.colors.list_hover = rgb(0x313244).into();
                theme.colors.border = rgb(0x3c3e54).into();
                theme.colors.sidebar_border = rgb(0x313244).into();
                theme.colors.input = rgb(0x585b70).into();
                theme.colors.ring = rgb(0x89b4fa).into();
                theme.colors.primary = rgb(0x89b4fa).into();
                theme.colors.primary_foreground = rgb(0x11111b).into();
                theme.colors.info = rgb(0x89dceb).into();
                theme.colors.warning = rgb(0xf9e2af).into();
                theme.colors.success = rgb(0xa6e3a1).into();
                theme.colors.danger = rgb(0xd94e67).into();
                theme.colors.danger_foreground = rgb(0xffffff).into();
                theme.colors.table = rgb(0x1e1e2e).into();
                theme.colors.table_even = rgb(0x232336).into();
                theme.colors.table_head = rgb(0x181825).into();
            }
        }
        cx.refresh_windows();
    }
}

/// Semantic JetBrains DataGrip New UI accent tokens derived from the active theme.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct DataGripTokens {
    pub rail_bg: Hsla,
    pub rail_active_bg: Hsla,
    pub tab_underline: Hsla,
    pub run_green: Hsla,
    pub stop_red: Hsla,
    pub gutter_bg: Hsla,
    pub tree_guide: Hsla,
    pub null_badge_bg: Hsla,
    pub selection_bg: Hsla,
    pub modal_border: Hsla,
    pub error_bg: Hsla,
    pub error_border: Hsla,
    pub error_title: Hsla,
    pub error_fg: Hsla,
}

#[allow(dead_code)]
impl DataGripTokens {
    pub fn for_theme(cx: &App) -> Self {
        let theme = Theme::global(cx);
        let is_light = matches!(theme.mode, ThemeMode::Light);
        let accent = theme.colors.sidebar_accent;
        Self {
            rail_bg: theme.colors.title_bar,
            rail_active_bg: accent,
            tab_underline: theme.colors.primary,
            run_green: theme.colors.success,
            stop_red: theme.colors.danger,
            gutter_bg: theme.colors.table_head,
            tree_guide: if is_light {
                hsla(0., 0., 0., 0.08)
            } else {
                hsla(0., 0., 1., 0.08)
            },
            null_badge_bg: if is_light {
                hsla(0., 0., 0., 0.06)
            } else {
                hsla(0., 0., 1., 0.08)
            },
            selection_bg: accent,
            modal_border: theme.colors.border,
            error_bg: theme
                .colors
                .danger
                .opacity(if is_light { 0.08 } else { 0.16 }),
            error_border: theme
                .colors
                .danger
                .opacity(if is_light { 0.45 } else { 0.65 }),
            error_title: theme.colors.danger,
            error_fg: theme.colors.foreground,
        }
    }
}

/// User-defined external theme loaded from `~/Library/Application Support/OpenGrip/themes/*.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomThemeDef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub light: bool,
    pub background: String,
    pub sidebar: String,
    pub title_bar: String,
    pub border: String,
    pub primary: String,
    pub info: String,
    pub warning: String,
    pub success: String,
    pub danger: String,
}

impl CustomThemeDef {
    pub fn from_preset(preset: ThemePreset) -> Self {
        let [bg, sb, pri, suc] = preset.preview_swatches();
        Self {
            id: format!("custom-{}", preset.id()),
            name: format!("{} (Custom)", preset.label()),
            light: preset == ThemePreset::OpenGripLight,
            background: format!("#{bg:06x}"),
            sidebar: format!("#{sb:06x}"),
            title_bar: format!("#{sb:06x}"),
            border: if preset == ThemePreset::OpenGripLight {
                "#d1d5db".to_string()
            } else {
                "#313646".to_string()
            },
            primary: format!("#{pri:06x}"),
            info: "#38bdf8".to_string(),
            warning: "#f59e0b".to_string(),
            success: format!("#{suc:06x}"),
            danger: "#ef4444".to_string(),
        }
    }

    pub fn apply(&self, window: Option<&mut Window>, cx: &mut App) {
        let base_mode = if self.light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        Theme::change(base_mode, window, cx);
        let theme = Theme::global_mut(cx);
        if self.light {
            theme.colors.foreground = rgb(0x1e1f22).into();
            theme.colors.muted_foreground = rgb(0x6c707e).into();
            theme.colors.secondary = rgb(0xebecf0).into();
            theme.colors.secondary_foreground = rgb(0x1e1f22).into();
            theme.colors.list_hover = rgb(0xebecf0).into();
            theme.colors.tab_foreground = rgb(0x6c707e).into();
            theme.colors.tab_active_foreground = rgb(0x1e1f22).into();
        } else {
            theme.colors.foreground = rgb(0xdfe1e5).into();
            theme.colors.muted_foreground = rgb(0x8e9299).into();
            theme.colors.secondary = rgb(0x35373b).into();
            theme.colors.secondary_foreground = rgb(0xdfe1e5).into();
            theme.colors.list_hover = rgb(0x393b40).into();
            theme.colors.tab_foreground = rgb(0x8e9299).into();
            theme.colors.tab_active_foreground = rgb(0xdfe1e5).into();
        }
        if let Some(c) = parse_hex_rgb(&self.background) {
            theme.colors.background = rgb(c).into();
            theme.colors.tab_active = rgb(c).into();
            theme.colors.table = rgb(c).into();
            theme.colors.table_even = rgb(c).into();
        }
        if let Some(c) = parse_hex_rgb(&self.sidebar) {
            theme.colors.sidebar = rgb(c).into();
            theme.colors.tab_bar = rgb(c).into();
            theme.colors.tab = rgb(c).into();
            theme.colors.popover = rgb(c).into();
            theme.colors.table_head = rgb(c).into();
        }
        if let Some(c) = parse_hex_rgb(&self.title_bar) {
            theme.colors.title_bar = rgb(c).into();
            theme.colors.status_bar = rgb(c).into();
        }
        if let Some(c) = parse_hex_rgb(&self.border) {
            theme.colors.border = rgb(c).into();
            theme.colors.sidebar_border = rgb(c).into();
            theme.colors.status_bar_border = rgb(c).into();
            theme.colors.input = rgb(c).into();
        }
        if let Some(c) = parse_hex_rgb(&self.primary) {
            let p: Hsla = rgb(c).into();
            theme.colors.primary = p;
            theme.colors.ring = p;
            theme.colors.sidebar_accent = p.opacity(if self.light { 0.18 } else { 0.28 });
        }
        if let Some(c) = parse_hex_rgb(&self.info) {
            theme.colors.info = rgb(c).into();
        }
        if let Some(c) = parse_hex_rgb(&self.warning) {
            theme.colors.warning = rgb(c).into();
        }
        if let Some(c) = parse_hex_rgb(&self.success) {
            theme.colors.success = rgb(c).into();
        }
        if let Some(c) = parse_hex_rgb(&self.danger) {
            theme.colors.danger = rgb(c).into();
            theme.colors.danger_foreground = rgb(0xffffff).into();
        }
        cx.refresh_windows();
    }
}

pub fn parse_hex_rgb(hex: &str) -> Option<u32> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        u32::from_str_radix(s, 16).ok()
    } else {
        None
    }
}

pub fn custom_themes_dir() -> PathBuf {
    if let Some(dir) = dirs::data_local_dir() {
        dir.join("OpenGrip").join("themes")
    } else if let Some(home) = dirs::home_dir() {
        home.join(".config").join("opengrip").join("themes")
    } else {
        PathBuf::from(".opengrip-themes")
    }
}

pub fn load_custom_themes_from(dir: &std::path::Path) -> Vec<CustomThemeDef> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            && let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(def) = serde_json::from_str::<CustomThemeDef>(&raw)
        {
            out.push(def);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn load_custom_themes() -> Vec<CustomThemeDef> {
    load_custom_themes_from(&custom_themes_dir())
}

pub fn export_preset_theme_json_to(
    preset: ThemePreset,
    dir: &std::path::Path,
) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let def = CustomThemeDef::from_preset(preset);
    let path = dir.join(format!("{}.json", def.id));
    let json = serde_json::to_string_pretty(&def)?;
    std::fs::write(&path, json)?;
    Ok(path)
}

pub fn export_preset_theme_json(preset: ThemePreset) -> anyhow::Result<PathBuf> {
    export_preset_theme_json_to(preset, &custom_themes_dir())
}

#[cfg(test)]
mod tests {
    extern crate gpui_kit as gpui;

    use super::{
        CustomThemeDef, DataGripTokens, ThemePreset, custom_themes_dir,
        export_preset_theme_json_to, load_custom_themes_from, parse_hex_rgb,
    };
    use gpui_kit::component::{Theme, ThemeMode};
    use gpui_kit::{Hsla, rgb};

    #[test]
    fn roundtrips_all_theme_preset_ids_and_metadata() {
        assert_eq!(ThemePreset::default(), ThemePreset::OpenGripDark);
        assert_eq!(ThemePreset::ALL.len(), 5);
        assert_eq!(
            ThemePreset::from_id("unknown-id"),
            ThemePreset::OpenGripDark
        );

        for &preset in ThemePreset::ALL {
            assert_eq!(ThemePreset::from_id(preset.id()), preset);
            assert!(!preset.label().is_empty());
            assert!(!preset.description().is_empty());
            let swatches = preset.preview_swatches();
            assert_eq!(swatches.len(), 4);
        }

        // Verify next() cycles cleanly through all 5 presets and wraps around
        let mut cur = ThemePreset::OpenGripDark;
        for &expected in &[
            ThemePreset::Darcula,
            ThemePreset::TokyoNight,
            ThemePreset::CatppuccinMocha,
            ThemePreset::OpenGripLight,
            ThemePreset::OpenGripDark,
        ] {
            cur = cur.next();
            assert_eq!(cur, expected);
        }
    }

    #[test]
    fn parse_hex_rgb_valid_and_invalid_inputs() {
        assert_eq!(parse_hex_rgb("#3b82f6"), Some(0x3b82f6));
        assert_eq!(parse_hex_rgb("  #ABCDEF "), Some(0xabcdef));
        assert_eq!(parse_hex_rgb("000000"), Some(0x000000));
        assert_eq!(parse_hex_rgb("#fff"), None);
        assert_eq!(parse_hex_rgb("#1234567"), None);
        assert_eq!(parse_hex_rgb("#zzzzzz"), None);
        assert_eq!(parse_hex_rgb(""), None);
    }

    #[test]
    fn custom_theme_def_from_preset_and_disk_roundtrip() {
        let dark_def = CustomThemeDef::from_preset(ThemePreset::TokyoNight);
        assert!(!dark_def.light);
        assert_eq!(dark_def.id, "custom-tokyo-night");
        assert_eq!(dark_def.border, "#313646");

        let light_def = CustomThemeDef::from_preset(ThemePreset::OpenGripLight);
        assert!(light_def.light);
        assert_eq!(light_def.border, "#d1d5db");

        // Missing directory returns empty vec
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing = tmp.path().join("nonexistent");
        assert!(load_custom_themes_from(&missing).is_empty());

        // Export two presets and add a malformed JSON + non-json file
        let p1 = export_preset_theme_json_to(ThemePreset::TokyoNight, tmp.path()).unwrap();
        let p2 = export_preset_theme_json_to(ThemePreset::Darcula, tmp.path()).unwrap();
        assert!(p1.exists());
        assert!(p2.exists());
        std::fs::write(tmp.path().join("broken.json"), "{ invalid json").unwrap();
        std::fs::write(tmp.path().join("notes.txt"), "not a theme").unwrap();

        let loaded = load_custom_themes_from(tmp.path());
        assert_eq!(loaded.len(), 2);
        // Sorted alphabetically by name ("Darcula Classic (Custom)" before "Tokyo Night (Custom)")
        assert_eq!(loaded[0].id, "custom-darcula");
        assert_eq!(loaded[1].id, "custom-tokyo-night");

        assert!(!custom_themes_dir().as_os_str().is_empty());
    }

    #[gpui::test]
    fn applies_all_presets_custom_themes_and_datagrip_tokens(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);

            for &preset in ThemePreset::ALL {
                preset.apply(None, cx);
                let theme = Theme::global(cx);
                let expected_mode = if preset == ThemePreset::OpenGripLight {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                assert_eq!(theme.mode, expected_mode);

                let tokens = DataGripTokens::for_theme(cx);
                assert_eq!(tokens.rail_bg, theme.colors.title_bar);
                assert_eq!(tokens.tab_underline, theme.colors.primary);
                assert_eq!(tokens.run_green, theme.colors.success);
                assert_eq!(tokens.stop_red, theme.colors.danger);
            }

            // Apply custom dark theme
            let custom_dark = CustomThemeDef::from_preset(ThemePreset::CatppuccinMocha);
            custom_dark.apply(None, cx);
            assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);
            assert_eq!(Theme::global(cx).colors.primary, Hsla::from(rgb(0x89b4fa)));

            // Apply custom light theme with some invalid hex strings skipped gracefully
            let mut custom_light = CustomThemeDef::from_preset(ThemePreset::OpenGripLight);
            custom_light.primary = "#112233".to_string();
            custom_light.warning = "not-a-hex".to_string();
            custom_light.apply(None, cx);
            assert_eq!(Theme::global(cx).mode, ThemeMode::Light);
            assert_eq!(Theme::global(cx).colors.primary, Hsla::from(rgb(0x112233)));

            let light_tokens = DataGripTokens::for_theme(cx);
            assert_eq!(
                light_tokens.rail_active_bg,
                Theme::global(cx).colors.sidebar_accent
            );
        });
    }
}

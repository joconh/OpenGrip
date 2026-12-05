use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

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
            Self::OpenGripDark => "Dark",
            Self::Darcula => "Darcula",
            Self::TokyoNight => "Tokyo Night",
            Self::CatppuccinMocha => "Catppuccin",
            Self::OpenGripLight => "Light",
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
            Self::OpenGripDark | Self::OpenGripLight => {}
            Self::Darcula => {
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0x2b2b2b).into();
                theme.colors.sidebar = rgb(0x313335).into();
                theme.colors.title_bar = rgb(0x3c3f41).into();
                theme.colors.tab_bar = rgb(0x313335).into();
                theme.colors.tab_active = rgb(0x2b2b2b).into();
                theme.colors.status_bar = rgb(0x3c3f41).into();
                theme.colors.popover = rgb(0x313335).into();
                theme.colors.border = rgb(0x4b4e51).into();
                theme.colors.sidebar_border = rgb(0x4b4e51).into();
                theme.colors.primary = rgb(0x3574f0).into();
                theme.colors.info = rgb(0x6897bb).into();
                theme.colors.warning = rgb(0xcc7832).into();
                theme.colors.success = rgb(0x6a8759).into();
                theme.colors.table = rgb(0x2b2b2b).into();
                theme.colors.table_even = rgb(0x303234).into();
                theme.colors.table_head = rgb(0x3c3f41).into();
            }
            Self::TokyoNight => {
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0x1a1b26).into();
                theme.colors.sidebar = rgb(0x16161e).into();
                theme.colors.title_bar = rgb(0x16161e).into();
                theme.colors.tab_bar = rgb(0x16161e).into();
                theme.colors.tab_active = rgb(0x1a1b26).into();
                theme.colors.status_bar = rgb(0x16161e).into();
                theme.colors.popover = rgb(0x1f2335).into();
                theme.colors.border = rgb(0x292e42).into();
                theme.colors.sidebar_border = rgb(0x292e42).into();
                theme.colors.primary = rgb(0x7aa2f7).into();
                theme.colors.info = rgb(0x7dcfff).into();
                theme.colors.warning = rgb(0xe0af68).into();
                theme.colors.success = rgb(0x9ece6a).into();
                theme.colors.danger = rgb(0xf7768e).into();
                theme.colors.table = rgb(0x1a1b26).into();
                theme.colors.table_even = rgb(0x1f2232).into();
                theme.colors.table_head = rgb(0x16161e).into();
            }
            Self::CatppuccinMocha => {
                let theme = Theme::global_mut(cx);
                theme.colors.background = rgb(0x1e1e2e).into();
                theme.colors.sidebar = rgb(0x181825).into();
                theme.colors.title_bar = rgb(0x11111b).into();
                theme.colors.tab_bar = rgb(0x181825).into();
                theme.colors.tab_active = rgb(0x1e1e2e).into();
                theme.colors.status_bar = rgb(0x11111b).into();
                theme.colors.popover = rgb(0x181825).into();
                theme.colors.border = rgb(0x313244).into();
                theme.colors.sidebar_border = rgb(0x313244).into();
                theme.colors.primary = rgb(0x89b4fa).into();
                theme.colors.info = rgb(0x89dceb).into();
                theme.colors.warning = rgb(0xf9e2af).into();
                theme.colors.success = rgb(0xa6e3a1).into();
                theme.colors.danger = rgb(0xf38ba8).into();
                theme.colors.table = rgb(0x1e1e2e).into();
                theme.colors.table_even = rgb(0x232336).into();
                theme.colors.table_head = rgb(0x181825).into();
            }
        }
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::ThemePreset;

    #[test]
    fn roundtrips_all_theme_preset_ids() {
        for &preset in ThemePreset::ALL {
            assert_eq!(ThemePreset::from_id(preset.id()), preset);
        }
    }
}

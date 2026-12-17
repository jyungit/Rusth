use crate::input::InputColors;
use gpui::WindowAppearance;

// Settings store the index, so keep the original order and append new themes.
pub(super) const THEMES: &[(&str, Option<Palette>)] = &[
    ("系统", None),
    ("深色", Some(DARK)),
    ("浅色", Some(LIGHT)),
    ("灰色", Some(GRUVBOX_DARK)),
];

pub(super) fn resolve(index: usize, appearance: WindowAppearance) -> Palette {
    match THEMES.get(index) {
        Some((_, Some(p))) => p,
        _ => match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => DARK,
            _ => LIGHT,
        },
    }
}

// Share one immutable palette between the UI, terminal drawing and OSC color queries.
pub type Palette = &'static Colors;

#[derive(Clone, Copy)]
pub(super) struct SwitchColors {
    pub track: u32,
    pub selected: u32,
}

pub struct Colors {
    pub term: u32,
    pub fg: u32,
    pub bright_fg: u32,
    pub dim_fg: u32,
    pub ansi: [u32; 16],
    pub dim_ansi: Option<[u32; 8]>,
    pub divider: u32,
    pub accent: u32,
    pub selection_opacity: f32,
    pub(super) accent_hover: u32,
    pub(super) bg: u32,
    pub(super) bar: u32,
    pub(super) bar_text: u32,
    pub(super) active_tab: u32,
    pub(super) sidebar_bg: u32,
    pub(super) sidebar_toggle: u32,
    pub(super) sidebar_switch: SwitchColors,
    pub(super) settings_switch: SwitchColors,
    pub(super) surface: u32,
    pub(super) raised: u32,
    pub(super) hover: u32,
    pub(super) selected: u32,
    pub(super) line: u32,
    pub(super) edge: u32,
    pub(super) text: u32,
    pub(super) dim: u32,
    pub(super) quiet: u32,
    pub(super) bad: u32,
    pub(super) warn: u32,
    pub(super) info: u32,
    pub(super) soft: u32,
    pub(super) ink: u32,
    pub(super) danger_ink: u32,
    pub(super) folder: u32,
    pub(super) image: u32,
    pub(super) filename: u32,
    pub(super) overlay: u32,
    pub(super) input: InputColors,
}

// Adapted from Zed Industries' Ayu Dark, see THIRD_PARTY.md.
const AYU_BACKGROUND: u32 = 0x171818;
const AYU_SIDEBAR: u32 = 0x191e1e;
const AYU_ACCENT: u32 = 0x8ecbb8;
const AYU_SWITCH: SwitchColors = SwitchColors {
    track: AYU_BACKGROUND,
    selected: 0x303d3a,
};
pub const DARK: Palette = &Colors {
    term: AYU_BACKGROUND,
    fg: 0xc9cec6,
    bright_fg: 0xe3e7de,
    dim_fg: 0x8d9993,
    ansi: [
        AYU_BACKGROUND,
        0xe8877e,
        0xa7cc8c,
        0xe5b774,
        0x87b8cf,
        0xc1a2cf,
        AYU_ACCENT,
        0xc9cec6,
        0x77847e,
        0xffa69b,
        0xc0e6a5,
        0xf4cf91,
        0xa6d3e7,
        0xdbc0e5,
        0xace3d2,
        0xe3e7de,
    ],
    dim_ansi: Some([
        0x39413f, 0xab6964, 0x7d996c, 0xae8c5d, 0x698da0, 0x927c9e, 0x6e9c8e, 0x8d9993,
    ]),
    divider: 0x292f2e,
    accent: AYU_ACCENT,
    selection_opacity: 0x3d as f32 / 255.,
    accent_hover: 0xace3d2,
    bg: AYU_BACKGROUND,
    bar: 0x282e2d,
    bar_text: 0xc9cec6,
    active_tab: AYU_BACKGROUND,
    sidebar_bg: AYU_SIDEBAR,
    sidebar_toggle: AYU_SIDEBAR,
    sidebar_switch: AYU_SWITCH,
    settings_switch: AYU_SWITCH,
    surface: 0x202625,
    raised: 0x282f2e,
    hover: 0x343e3c,
    selected: AYU_SWITCH.selected,
    line: 0x37403e,
    edge: 0x65756f,
    text: 0xd4dad4,
    dim: 0xa3b0ab,
    quiet: 0x94a19c,
    bad: 0xe8877e,
    warn: 0xe5b774,
    info: 0x87b8cf,
    soft: 0x253936,
    ink: AYU_BACKGROUND,
    danger_ink: AYU_BACKGROUND,
    folder: 0x9cbeb1,
    image: 0xc1a2cf,
    filename: 0xadbbb5,
    overlay: 0x101414b5,
    input: InputColors {
        cursor: AYU_ACCENT,
        selection: (AYU_ACCENT << 8) | 0x3d,
        placeholder: Some(0x909e99),
    },
};

pub const LIGHT: Palette = &Colors {
    term: 0xf8fafb,
    fg: 0x1a2530,
    bright_fg: 0x1a2530,
    dim_fg: 0x1a2530,
    ansi: [
        0x3c4652, 0xb3261e, 0x0b6b4c, 0x7a5d00, 0x1257b8, 0x8b2c8f, 0x0c6b78, 0x5f6c7b, 0x5f6c7b,
        0xc2384c, 0x0a7a53, 0x85660a, 0x2a72d4, 0xa845ab, 0x0d7484, 0x1a2530,
    ],
    dim_ansi: None,
    divider: 0xdde2e8,
    accent: 0x0b7c5c,
    selection_opacity: 0.28,
    accent_hover: 0x096d52,
    bg: 0xf5f6f8,
    bar: 0xffffff,
    bar_text: 0x5f6c7b,
    active_tab: 0xeef1f5,
    sidebar_bg: 0xffffff,
    sidebar_toggle: 0xe3f2ed,
    sidebar_switch: SwitchColors {
        track: 0xf5f6f8,
        selected: 0xeef1f5,
    },
    settings_switch: SwitchColors {
        track: 0xeef1f5,
        selected: 0xffffff,
    },
    surface: 0xffffff,
    raised: 0xeef1f5,
    hover: 0xe3e8ef,
    selected: 0xffffff,
    line: 0xdfe3e9,
    edge: 0xa9b4c0,
    text: 0x131a22,
    dim: 0x4a5765,
    quiet: 0x5f6c7b,
    bad: 0xc2384c,
    warn: 0x9e5f08,
    info: 0x1f62be,
    soft: 0xe3f2ed,
    ink: 0xffffff,
    danger_ink: 0xffffff,
    folder: 0x0b7c5c,
    image: 0xbb8bdf,
    filename: 0x131a22,
    overlay: 0x131a2266,
    input: InputColors::DEFAULT,
};

// Zed Industries' Gruvbox Dark (standard contrast), see THIRD_PARTY.md.
const GRUVBOX_SWITCH: SwitchColors = SwitchColors {
    track: 0x312f2d,
    selected: 0x494340,
};
const GRUVBOX_SURFACE: u32 = 0x3a3735;
pub const GRUVBOX_DARK: Palette = &Colors {
    term: 0x282828,
    fg: 0xebdbb2,
    bright_fg: 0xfbf1c7,
    dim_fg: 0x766b5d,
    ansi: [
        0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984, 0x928374,
        0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xfbf1c7,
    ],
    dim_ansi: Some([
        0xfbf1c7, 0x8e1814, 0x6a6912, 0x966a17, 0x305d5f, 0x7c455e, 0x496e4a, 0x766b5d,
    ]),
    divider: 0x3a3735,
    accent: 0x83a598,
    selection_opacity: 0x3d as f32 / 255.,
    accent_hover: 0xaac5b2,
    bg: 0x282828,
    bar: 0x4c4642,
    bar_text: 0xfbf1c7,
    active_tab: GRUVBOX_SURFACE,
    sidebar_bg: GRUVBOX_SURFACE,
    sidebar_toggle: GRUVBOX_SURFACE,
    sidebar_switch: GRUVBOX_SWITCH,
    settings_switch: GRUVBOX_SWITCH,
    surface: GRUVBOX_SURFACE,
    raised: 0x494340,
    hover: 0x5b524c,
    selected: 0x282828,
    line: 0x5b534d,
    edge: 0xa89984,
    text: 0xfbf1c7,
    dim: 0xc5b597,
    quiet: 0xa89984,
    bad: 0xfb4a35,
    warn: 0xf9bd2f,
    info: 0x83a598,
    soft: 0x303a36,
    ink: 0x282828,
    danger_ink: 0x282828,
    folder: 0xc5b597,
    image: 0xd3869b,
    filename: 0xc5b597,
    overlay: 0x1d2021b5,
    input: InputColors {
        cursor: 0x83a598,
        selection: 0x83a5983d,
        placeholder: Some(0x998b78),
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_theme_indices_and_system_fallback() {
        use WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};
        for appearance in [Dark, Light, VibrantDark, VibrantLight] {
            let system = match appearance {
                Dark | VibrantDark => DARK,
                _ => LIGHT,
            };
            assert_eq!(resolve(0, appearance).term, system.term);
            assert_eq!(resolve(1, appearance).term, DARK.term);
            assert_eq!(resolve(2, appearance).term, LIGHT.term);
            assert_eq!(resolve(3, appearance).term, GRUVBOX_DARK.term);
            assert_eq!(resolve(usize::MAX, appearance).term, system.term);
        }
    }
}

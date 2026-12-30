use crate::input::InputColors;
use gpui::WindowAppearance;
use std::sync::LazyLock;

// Settings store the index. Profiles written by released builds carry the old
// 系统/深色/浅色/灰色 indices; prefs::load maps them to this order once.
pub(super) const THEMES: &[(&str, Palette)] = &[
    ("午夜", MIDNIGHT),
    ("墨松", DARK),
    ("檀木", GRUVBOX_DARK),
    ("晨山", LIGHT),
    ("星云", NEBULA),
];

// Only sort the picker. Existing settings refer to positions in THEMES.
pub(super) static DISPLAY_ORDER: LazyLock<Vec<usize>> = LazyLock::new(|| {
    let mut order: Vec<_> = (0..THEMES.len()).collect();
    let brightness = |i: usize| luminance(THEMES[i].1.term);
    order.sort_by(|&a, &b| brightness(a).total_cmp(&brightness(b)));
    order
});

fn luminance(color: u32) -> f32 {
    let channel = |shift: u32| {
        let c = ((color >> shift) & 255) as f32 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

pub(super) fn resolved_index(index: usize, appearance: WindowAppearance) -> usize {
    if index < THEMES.len() {
        return index;
    }
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => 1,
        _ => 3,
    }
}

pub(super) fn resolve(index: usize, appearance: WindowAppearance) -> Palette {
    THEMES[resolved_index(index, appearance)].1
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
    pub(super) logo_prompt: u32,
    pub(super) tab_bg: u32,
    pub(super) tab_hover: u32,
    pub(super) tab_accent: u32,
    pub(super) sidebar_bg: u32,
    pub(super) sidebar_switch: SwitchColors,
    pub(super) settings_switch: SwitchColors,
    pub(super) surface: u32,
    pub(super) raised: u32,
    pub(super) popup: u32,
    pub(super) field: u32,
    pub(super) online: u32,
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
    bar: AYU_SIDEBAR,
    bar_text: 0xc9cec6,
    logo_prompt: 0x40e8b1,
    tab_bg: 0x3a4946,
    tab_hover: 0x343e3c,
    tab_accent: 0xace3d2,
    sidebar_bg: AYU_SIDEBAR,
    sidebar_switch: AYU_SWITCH,
    settings_switch: AYU_SWITCH,
    surface: 0x202625,
    raised: 0x2a3431,
    popup: 0x232c2a,
    field: 0x171d1c,
    online: 0x96caa4,
    hover: 0x303836,
    selected: 0x334a43,
    line: 0x37403e,
    edge: 0x65756f,
    text: 0xd4dad4,
    dim: 0xa3b0ab,
    quiet: 0x99a6a1,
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
        placeholder: 0x909e99,
    },
};

const LIGHT_PAPER: u32 = 0xe5e4dc;
const LIGHT_ACCENT: u32 = 0x225f52;
const LIGHT_SWITCH: SwitchColors = SwitchColors {
    track: 0xc9d2ca,
    selected: 0xebece4,
};
pub const LIGHT: Palette = &Colors {
    term: LIGHT_PAPER,
    fg: 0x333c38,
    bright_fg: 0x222d29,
    dim_fg: 0x5b655f,
    ansi: [
        0x353c39, 0x993f38, 0x356349, 0x805719, 0x365c80, 0x794d74, 0x236467, 0x566460, 0x57665f,
        0xab3536, 0x176846, 0x92500c, 0x265e9b, 0x8b4183, 0x086b72, 0x222d29,
    ],
    dim_ansi: Some([
        0x505952, 0x8d5250, 0x4b6c58, 0x805e36, 0x4e6780, 0x775b73, 0x406d6b, 0x606760,
    ]),
    divider: 0xcccec5,
    accent: LIGHT_ACCENT,
    selection_opacity: 0.20,
    accent_hover: 0x194e44,
    bg: 0xe0e2da,
    bar: 0xd8ded8,
    bar_text: 0x364640,
    logo_prompt: 0x007254,
    tab_bg: 0xeff3ec,
    tab_hover: 0xc5d1c7,
    tab_accent: 0x194e44,
    sidebar_bg: 0xd8ded8,
    sidebar_switch: LIGHT_SWITCH,
    settings_switch: LIGHT_SWITCH,
    surface: 0xe9ebe3,
    raised: 0xd5dcd3,
    popup: 0xf2f4ec,
    field: 0xe1e6df,
    online: 0x37704e,
    hover: 0xcfd9d1,
    selected: 0xc3d9ce,
    line: 0xb9c2b9,
    edge: 0x76877e,
    text: 0x25332e,
    dim: 0x475852,
    quiet: 0x4d5b56,
    bad: 0x963b36,
    warn: 0x7e4a17,
    info: 0x30597d,
    soft: 0xbcd6c9,
    ink: 0xf2f3eb,
    danger_ink: 0xf2f3eb,
    folder: 0x386855,
    image: 0x794d74,
    filename: 0x34443e,
    overlay: 0x202e295c,
    input: InputColors {
        cursor: LIGHT_ACCENT,
        selection: (LIGHT_ACCENT << 8) | 0x33,
        placeholder: 0x566460,
    },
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
    bar: GRUVBOX_SURFACE,
    bar_text: 0xfbf1c7,
    logo_prompt: 0x40e8b1,
    tab_bg: 0x645c54,
    tab_hover: 0x5b524c,
    tab_accent: 0xb1d5c1,
    sidebar_bg: GRUVBOX_SURFACE,
    sidebar_switch: GRUVBOX_SWITCH,
    settings_switch: GRUVBOX_SWITCH,
    surface: GRUVBOX_SURFACE,
    raised: 0x504a45,
    popup: 0x413c38,
    field: 0x2c2a29,
    online: 0xb2c88f,
    hover: 0x49423d,
    selected: 0x445652,
    line: 0x5b534d,
    edge: 0xa89984,
    text: 0xfbf1c7,
    dim: 0xd1c4ac,
    quiet: 0xbfb095,
    bad: 0xff9b85,
    warn: 0xf9bd2f,
    info: 0x83a598,
    soft: 0x2e3734,
    ink: 0x282828,
    danger_ink: 0x282828,
    folder: 0xc5b597,
    image: 0xd3869b,
    filename: 0xc5b597,
    overlay: 0x1d2021b5,
    input: InputColors {
        cursor: 0x83a598,
        selection: 0x83a5983d,
        placeholder: 0xafa08c,
    },
};

// Midnight uses a single graphite frame around a cooler terminal surface.
const MIDNIGHT_BACKGROUND: u32 = 0x15181f;
const MIDNIGHT_SURFACE: u32 = 0x21252e;
const MIDNIGHT_ACCENT: u32 = 0xa3c3f6;
const MIDNIGHT_SWITCH: SwitchColors = SwitchColors {
    track: 0x181b22,
    selected: 0x394151,
};
pub const MIDNIGHT: Palette = &Colors {
    term: MIDNIGHT_BACKGROUND,
    fg: 0xd5d9e2,
    bright_fg: 0xe9e9ed,
    dim_fg: 0x6f6f77,
    ansi: [
        MIDNIGHT_BACKGROUND,
        0xe06c75,
        0x98c379,
        0xe5c07b,
        0x61afef,
        0xc678dd,
        0x56b6c2,
        0xa0a0a6,
        0x5c5c63,
        0xef8089,
        0xaedc92,
        0xe8cf8d,
        0x7fbdf5,
        0xd88ff0,
        0x74d1de,
        0xe9e9ed,
    ],
    dim_ansi: Some([
        0x3a3a3e, 0xa85c62, 0x74935c, 0xa98f5b, 0x4e82a8, 0x95619f, 0x478c96, 0x6f6f77,
    ]),
    divider: 0x2b2e35,
    accent: MIDNIGHT_ACCENT,
    selection_opacity: 0x3d as f32 / 255.,
    accent_hover: 0xbad3fb,
    bg: MIDNIGHT_BACKGROUND,
    bar: MIDNIGHT_SURFACE,
    bar_text: 0xe0e5ef,
    logo_prompt: 0x40e8b1,
    tab_bg: 0x3c475e,
    tab_hover: 0x303641,
    tab_accent: 0xc4d8fc,
    sidebar_bg: MIDNIGHT_SURFACE,
    sidebar_switch: MIDNIGHT_SWITCH,
    settings_switch: MIDNIGHT_SWITCH,
    surface: 0x20242d,
    raised: 0x363e4c,
    popup: 0x282d37,
    field: 0x191e27,
    online: 0x81ae9e,
    hover: 0x303642,
    selected: 0x354763,
    line: 0x323741,
    edge: 0x596477,
    text: 0xe0e5ef,
    dim: 0xb7bfce,
    quiet: 0x9ea9bb,
    bad: 0xf08b96,
    warn: 0xe3bd80,
    info: 0x84b8f0,
    soft: 0x303d52,
    ink: 0x10233d,
    danger_ink: 0x34131b,
    folder: 0xaccaff,
    image: 0xc678dd,
    filename: 0xd4d9e4,
    overlay: 0x05080e8c,
    input: InputColors {
        cursor: MIDNIGHT_ACCENT,
        selection: (MIDNIGHT_ACCENT << 8) | 0x3d,
        placeholder: 0x97a2b5,
    },
};

const NEBULA_BACKGROUND: u32 = 0x121314;
const NEBULA_FRAME: u32 = 0x191a1b;
const NEBULA_SURFACE: u32 = 0x202122;
const NEBULA_ACCENT: u32 = 0x297aa0;
const NEBULA_CYAN: u32 = 0x89b6b2;
const NEBULA_SWITCH: SwitchColors = SwitchColors {
    track: NEBULA_BACKGROUND,
    selected: 0x244456,
};
pub const NEBULA: Palette = &Colors {
    term: NEBULA_BACKGROUND,
    fg: 0xd6d9dc,
    bright_fg: 0xf1f4f6,
    dim_fg: 0x93999f,
    ansi: [
        NEBULA_BACKGROUND,
        0xff8585,
        0x8bdba0,
        0xf0c674,
        0x83aff7,
        0xa69bc7,
        NEBULA_CYAN,
        0xd6d9dc,
        0x788089,
        0xffa5a5,
        0xabedbd,
        0xffdf97,
        0xa6caff,
        0xc3b9df,
        0xa5d1cb,
        0xf1f4f6,
    ],
    dim_ansi: Some([
        0x393c3f, 0xb76464, 0x679f76, 0xae9057, 0x6281b4, 0x81799a, 0x698c89, 0x93999f,
    ]),
    divider: 0x2d3033,
    accent: NEBULA_ACCENT,
    selection_opacity: 0x66 as f32 / 255.,
    accent_hover: 0x246e91,
    bg: NEBULA_BACKGROUND,
    bar: NEBULA_FRAME,
    bar_text: 0xe3e6e9,
    logo_prompt: NEBULA_ACCENT,
    tab_bg: 0x213642,
    tab_hover: 0x2a2c2e,
    tab_accent: NEBULA_ACCENT,
    sidebar_bg: NEBULA_FRAME,
    sidebar_switch: NEBULA_SWITCH,
    settings_switch: NEBULA_SWITCH,
    surface: NEBULA_SURFACE,
    raised: 0x2d3033,
    popup: NEBULA_SURFACE,
    field: NEBULA_BACKGROUND,
    online: NEBULA_CYAN,
    hover: 0x2d3033,
    selected: 0x203e4c,
    line: 0x383b3e,
    edge: 0x646b71,
    text: 0xe3e6e9,
    dim: 0xb7bec5,
    quiet: 0x9ca4ac,
    bad: 0xff8585,
    warn: 0xf0c674,
    info: NEBULA_CYAN,
    soft: 0x1c2c34,
    ink: 0xffffff,
    danger_ink: NEBULA_BACKGROUND,
    folder: NEBULA_CYAN,
    image: 0xa69bc7,
    filename: 0xd6d9dc,
    overlay: 0x08090ab5,
    input: InputColors {
        cursor: NEBULA_ACCENT,
        selection: (NEBULA_ACCENT << 8) | 0x66,
        placeholder: 0x93999f,
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_orders_terminal_backgrounds_from_dark_to_light() {
        let mut indices = DISPLAY_ORDER.clone();
        indices.sort_unstable();
        assert_eq!(indices, (0..THEMES.len()).collect::<Vec<_>>());
        for pair in DISPLAY_ORDER.windows(2) {
            assert!(luminance(THEMES[pair[0]].1.term) <= luminance(THEMES[pair[1]].1.term));
        }
    }

    #[test]
    fn interface_text_stays_legible_across_themes() {
        for &(name, p) in THEMES {
            for (text, bg) in [
                (p.text, p.tab_bg),
                (p.text, p.selected),
                (p.dim, p.bar),
                (p.dim, p.hover),
                (p.quiet, p.surface),
                (p.quiet, p.hover),
                (p.quiet, p.sidebar_bg),
                (p.quiet, p.popup),
                (p.input.placeholder, p.field),
                (p.bad, p.popup),
                (p.warn, p.surface),
                (p.ink, p.accent),
                (p.ink, p.accent_hover),
                (p.danger_ink, p.bad),
            ] {
                let a = luminance(text) + 0.05;
                let b = luminance(bg) + 0.05;
                let ratio = a.max(b) / a.min(b);
                assert!(ratio >= 4.5, "{name} #{text:06x} on #{bg:06x}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn saved_theme_indices_and_system_fallback() {
        use WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};
        for appearance in [Dark, Light, VibrantDark, VibrantLight] {
            let system = match appearance {
                Dark | VibrantDark => DARK,
                _ => LIGHT,
            };
            assert_eq!(resolve(0, appearance).term, MIDNIGHT.term);
            assert_eq!(resolve(1, appearance).term, DARK.term);
            assert_eq!(resolve(2, appearance).term, GRUVBOX_DARK.term);
            assert_eq!(resolve(3, appearance).term, LIGHT.term);
            assert_eq!(resolve(4, appearance).term, NEBULA.term);
            assert_eq!(resolve(usize::MAX, appearance).term, system.term);
        }
    }
}

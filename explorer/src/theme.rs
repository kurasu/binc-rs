//! Colors, for light and dark windows

use gpui::{Global, Hsla, WindowAppearance, black, hsla, rgb, white};

#[derive(Clone)]
pub struct Theme {
    pub is_dark: bool,
    pub background: Hsla,
    /// Around the document
    pub panel: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub border: Hsla,
    pub accent: Hsla,
    /// Behind the selected row
    pub selected: Hsla,
    /// On top of anything, so partly transparent
    pub hover: Hsla,
    /// Selected text
    pub selection: Hsla,
    pub warning: Hsla,
    pub added: Hsla,
    pub removed: Hsla,
    pub changed: Hsla,
    /// Behind a dialog
    pub shade: Hsla,
}

impl Global for Theme {}

impl Theme {
    pub fn new(is_dark: bool) -> Theme {
        let color = |light: u32, dark: u32| rgb(if is_dark { dark } else { light }).into();
        let over: Hsla = if is_dark { white() } else { black() };
        Theme {
            is_dark,
            background: color(0xffffff, 0x1e1f22),
            panel: color(0xf5f6f7, 0x26282b),
            text: color(0x202226, 0xe3e5e8),
            muted: color(0x6b7078, 0x969da5),
            border: color(0xdcdee1, 0x3c3f44),
            accent: color(0x1b66c9, 0x7fb0f5),
            selected: color(0xd6e6fb, 0x2d4468),
            hover: over.opacity(0.06),
            selection: Hsla::from(rgb(0x4087ee)).opacity(0.35),
            warning: color(0xa8481a, 0xf0a878),
            added: color(0x1f7a3d, 0x7ccb92),
            removed: color(0xb3382c, 0xf0938a),
            changed: color(0x8a5d00, 0xe0b45c),
            shade: black().opacity(0.4),
        }
    }

    pub fn for_window(appearance: WindowAppearance) -> Theme {
        let dark = [WindowAppearance::Dark, WindowAppearance::VibrantDark];
        Theme::new(dark.contains(&appearance))
    }

    /// A color for each person, which is the same everywhere
    pub fn person(&self, name: &str) -> Hsla {
        let hash = name.bytes().fold(7u32, |hash, byte| {
            hash.wrapping_mul(31).wrapping_add(byte.into())
        });
        let lightness = if self.is_dark { 0.65 } else { 0.42 };
        hsla((hash % 360) as f32 / 360., 0.6, lightness, 1.)
    }
}

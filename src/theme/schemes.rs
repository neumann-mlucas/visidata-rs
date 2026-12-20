//! Built-in colorschemes besides `dark` and `light`. Each one is a palette of
//! 15 colours. [`Palette::theme`] gives every theme key its colour, so all
//! schemes use their colours for the same jobs.

use super::{Theme, from_rgb};
use crate::style::Color;

/// One scheme's colours. Backgrounds go from `bg` (the screen) up to
/// `border`; `fg` is the main text and `dim` the text of the bars.
struct Palette {
    bg: Color,
    /// The status line and the middle of the title bar.
    bar: Color,
    /// The cursor row.
    line: Color,
    /// Popup borders and the right end of the title bar.
    border: Color,
    fg: Color,
    dim: Color,
    /// Nulls and type badges.
    comment: Color,
    red: Color,
    green: Color,
    yellow: Color,
    orange: Color,
    blue: Color,
    magenta: Color,
    cyan: Color,
    /// The names of key columns.
    teal: Color,
}

/// `#rrggbb` as a constant.
const fn hex(v: u32) -> Color {
    from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// `pct` percent of the way from `a` to `b`. Both are RGB.
fn mix(a: Color, b: Color, pct: u16) -> Color {
    let (Color::Rgb(r0, g0, b0), Color::Rgb(r1, g1, b1)) = (a, b) else {
        return a;
    };
    let m = |x: u8, y: u8| ((x as u16 * (100 - pct) + y as u16 * pct) / 100) as u8;
    from_rgb(m(r0, r1), m(g0, g1), m(b0, b1))
}

impl Palette {
    fn theme(&self) -> Theme {
        let p = self;
        Theme {
            fg: p.fg,
            bg: p.bg,
            titlebar_left_fg: p.bg,
            titlebar_left_bg: p.blue,
            titlebar_mid_fg: p.dim,
            titlebar_mid_bg: p.bar,
            titlebar_right_fg: p.fg,
            titlebar_right_bg: p.border,
            statusbar_fg: p.dim,
            statusbar_bg: p.bar,
            toast_fg: p.red,
            header_fg: p.blue,
            header_bg: mix(p.bg, p.fg, 7),
            header_cursor_fg: p.bg,
            header_cursor_bg: p.yellow,
            key_fg: p.teal,
            row_stripe_bg: mix(p.bg, p.fg, 4),
            row_cursor_fg: p.fg,
            row_cursor_bg: p.line,
            cell_cursor_fg: p.bg,
            cell_cursor_bg: p.yellow,
            col_cursor_fg: p.yellow,
            selected_fg: p.fg,
            selected_bg: mix(p.bg, p.magenta, 30),
            null_fg: p.comment,
            search_match_fg: p.bg,
            search_match_bg: p.orange,
            num_fg: p.cyan,
            date_fg: p.magenta,
            bool_true_fg: p.green,
            bool_false_fg: p.red,
            dtype_badge_fg: p.comment,
            overlay_fg: p.fg,
            overlay_bg: mix(p.bg, p.fg, 7),
            overlay_border_fg: p.border,
            which_key_fg: p.yellow,
            plan_border_fg: p.green,
            ..Theme::dark()
        }
    }
}

/// `(name, palette)`, by name. Colours come from each scheme's published palette.
const SCHEMES: &[(&str, Palette)] = &[
    (
        "catppuccin-latte",
        Palette {
            bg: hex(0xeff1f5),
            bar: hex(0xccd0da),
            line: hex(0xbcc0cc),
            border: hex(0xacb0be),
            fg: hex(0x4c4f69),
            dim: hex(0x5c5f77),
            comment: hex(0x9ca0b0),
            red: hex(0xd20f39),
            green: hex(0x40a02b),
            yellow: hex(0xdf8e1d),
            orange: hex(0xfe640b),
            blue: hex(0x1e66f5),
            magenta: hex(0x8839ef),
            cyan: hex(0x04a5e5),
            teal: hex(0x179299),
        },
    ),
    (
        "catppuccin-mocha",
        Palette {
            bg: hex(0x1e1e2e),
            bar: hex(0x313244),
            line: hex(0x45475a),
            border: hex(0x585b70),
            fg: hex(0xcdd6f4),
            dim: hex(0xbac2de),
            comment: hex(0x6c7086),
            red: hex(0xf38ba8),
            green: hex(0xa6e3a1),
            yellow: hex(0xf9e2af),
            orange: hex(0xfab387),
            blue: hex(0x89b4fa),
            magenta: hex(0xcba6f7),
            cyan: hex(0x89dceb),
            teal: hex(0x94e2d5),
        },
    ),
    (
        "dracula",
        Palette {
            bg: hex(0x282a36),
            bar: hex(0x21222c),
            line: hex(0x44475a),
            border: hex(0x6272a4),
            fg: hex(0xf8f8f2),
            dim: hex(0xf8f8f2),
            comment: hex(0x6272a4),
            red: hex(0xff5555),
            green: hex(0x50fa7b),
            yellow: hex(0xf1fa8c),
            orange: hex(0xffb86c),
            blue: hex(0xbd93f9),
            magenta: hex(0xff79c6),
            cyan: hex(0x8be9fd),
            teal: hex(0x8be9fd),
        },
    ),
    (
        "everforest",
        Palette {
            bg: hex(0x2d353b),
            bar: hex(0x343f44),
            line: hex(0x3d484d),
            border: hex(0x475258),
            fg: hex(0xd3c6aa),
            dim: hex(0x9da9a0),
            comment: hex(0x7a8478),
            red: hex(0xe67e80),
            green: hex(0xa7c080),
            yellow: hex(0xdbbc7f),
            orange: hex(0xe69875),
            blue: hex(0x7fbbb3),
            magenta: hex(0xd699b6),
            cyan: hex(0x83c092),
            teal: hex(0x83c092),
        },
    ),
    (
        "gruvbox-dark",
        Palette {
            bg: hex(0x282828),
            bar: hex(0x3c3836),
            line: hex(0x504945),
            border: hex(0x665c54),
            fg: hex(0xebdbb2),
            dim: hex(0xd5c4a1),
            comment: hex(0x928374),
            red: hex(0xfb4934),
            green: hex(0xb8bb26),
            yellow: hex(0xfabd2f),
            orange: hex(0xfe8019),
            blue: hex(0x83a598),
            magenta: hex(0xd3869b),
            cyan: hex(0x8ec07c),
            teal: hex(0x8ec07c),
        },
    ),
    (
        "gruvbox-light",
        Palette {
            bg: hex(0xfbf1c7),
            bar: hex(0xebdbb2),
            line: hex(0xd5c4a1),
            border: hex(0xbdae93),
            fg: hex(0x3c3836),
            dim: hex(0x504945),
            comment: hex(0x928374),
            red: hex(0x9d0006),
            green: hex(0x79740e),
            yellow: hex(0xb57614),
            orange: hex(0xaf3a03),
            blue: hex(0x076678),
            magenta: hex(0x8f3f71),
            cyan: hex(0x427b58),
            teal: hex(0x427b58),
        },
    ),
    (
        "kanagawa",
        Palette {
            bg: hex(0x1f1f28),
            bar: hex(0x2a2a37),
            line: hex(0x363646),
            border: hex(0x54546d),
            fg: hex(0xdcd7ba),
            dim: hex(0xc8c093),
            comment: hex(0x727169),
            red: hex(0xe46876),
            green: hex(0x98bb6c),
            yellow: hex(0xe6c384),
            orange: hex(0xffa066),
            blue: hex(0x7e9cd8),
            magenta: hex(0x957fb8),
            cyan: hex(0x7fb4ca),
            teal: hex(0x7aa89f),
        },
    ),
    (
        "nord",
        Palette {
            bg: hex(0x2e3440),
            bar: hex(0x3b4252),
            line: hex(0x434c5e),
            border: hex(0x4c566a),
            fg: hex(0xeceff4),
            dim: hex(0xd8dee9),
            comment: hex(0x616e88),
            red: hex(0xbf616a),
            green: hex(0xa3be8c),
            yellow: hex(0xebcb8b),
            orange: hex(0xd08770),
            blue: hex(0x81a1c1),
            magenta: hex(0xb48ead),
            cyan: hex(0x88c0d0),
            teal: hex(0x8fbcbb),
        },
    ),
    (
        "onedark",
        Palette {
            bg: hex(0x282c34),
            bar: hex(0x21252b),
            line: hex(0x3e4451),
            border: hex(0x5c6370),
            fg: hex(0xabb2bf),
            dim: hex(0x9da5b4),
            comment: hex(0x5c6370),
            red: hex(0xe06c75),
            green: hex(0x98c379),
            yellow: hex(0xe5c07b),
            orange: hex(0xd19a66),
            blue: hex(0x61afef),
            magenta: hex(0xc678dd),
            cyan: hex(0x56b6c2),
            teal: hex(0x56b6c2),
        },
    ),
    (
        "rose-pine",
        Palette {
            bg: hex(0x191724),
            bar: hex(0x1f1d2e),
            line: hex(0x403d52),
            border: hex(0x524f67),
            fg: hex(0xe0def4),
            dim: hex(0x908caa),
            comment: hex(0x6e6a86),
            red: hex(0xeb6f92),
            green: hex(0x9ccfd8),
            yellow: hex(0xf6c177),
            orange: hex(0xebbcba),
            blue: hex(0xc4a7e7),
            magenta: hex(0xebbcba),
            cyan: hex(0x9ccfd8),
            teal: hex(0x31748f),
        },
    ),
    (
        "solarized-dark",
        Palette {
            bg: hex(0x002b36),
            bar: hex(0x073642),
            line: hex(0x0d4a5a),
            border: hex(0x586e75),
            fg: hex(0x93a1a1),
            dim: hex(0x839496),
            comment: hex(0x586e75),
            red: hex(0xdc322f),
            green: hex(0x859900),
            yellow: hex(0xb58900),
            orange: hex(0xcb4b16),
            blue: hex(0x268bd2),
            magenta: hex(0xd33682),
            cyan: hex(0x2aa198),
            teal: hex(0x2aa198),
        },
    ),
    (
        "solarized-light",
        Palette {
            bg: hex(0xfdf6e3),
            bar: hex(0xeee8d5),
            line: hex(0xe1d9c1),
            border: hex(0x93a1a1),
            fg: hex(0x586e75),
            dim: hex(0x657b83),
            comment: hex(0x93a1a1),
            red: hex(0xdc322f),
            green: hex(0x859900),
            yellow: hex(0xb58900),
            orange: hex(0xcb4b16),
            blue: hex(0x268bd2),
            magenta: hex(0xd33682),
            cyan: hex(0x2aa198),
            teal: hex(0x2aa198),
        },
    ),
];

/// Every built-in scheme name: `dark` (the default), `light`, then [`SCHEMES`].
pub fn names() -> impl Iterator<Item = &'static str> {
    ["dark", "light"].into_iter().chain(SCHEMES.iter().map(|(n, _)| *n))
}

/// The built-in scheme `name`.
pub fn named(name: &str) -> Option<Theme> {
    match name {
        "dark" => Some(Theme::dark()),
        "light" => Some(Theme::light()),
        _ => SCHEMES.iter().find(|(n, _)| *n == name).map(|(_, p)| p.theme()),
    }
}

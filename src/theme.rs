//! Centralised colour table. One `Theme` instance drives the whole TUI.
//! Option `theme` picks a colorscheme: a built-in one ([`schemes`]) or a Lua
//! file (`crate::plugins::colors`); `vd.set_theme { … }` patches its colours.

mod schemes;

pub use schemes::{named as builtin, names as builtin_names};

use crate::options::{Apply, OPTIONS};
use crate::style::{Color, Modifier, Style};

/// The colour fields by name and their (dark, light) colours: the struct field,
/// a `vd.set_theme { … }` key (S-40 G) and both palettes in one place.
macro_rules! theme {
    ($($(#[$doc:meta])* $f:ident: $dark:expr, $light:expr;)*) => {
        #[derive(Debug, Clone)]
        pub struct Theme {
            $($(#[$doc])* pub $f: Color,)*
            /// `vd.option("disp_float_fmt", "%.2f")` (S-32): decimals for float
            /// columns without their own precision; `None`: 15 significant digits.
            pub float_digits: Option<u8>,
            /// `disp_footer`, `:footer` (S-36 C): a row per `+` aggregator under
            /// the table; on by default, as VisiData.
            pub footer: bool,
            /// `disp_header_rule` (S-59): a `─` rule under the header row.
            pub header_rule: bool,
            /// `disp_graph_grid`, `:graph-grid`: dotted lines at a plot's axis ticks.
            pub graph_grid: bool,
            /// `disp_graph_labels`, `v` on a plot: its axis labels and legend.
            pub graph_labels: bool,
            /// `which_key_delay` (S-63): milliseconds before the which-key popup shows.
            pub which_key_delay: u64,
            /// `disp_hints` (S-63): key hints on the status line.
            pub hints: bool,
            /// `highlight_search` (S-69): the last search's matches marked in cells.
            pub highlight_search: bool,
            /// `command_menu` (S-114): the `:` prompt lists commands as a name is typed.
            pub command_menu: bool,
            /// `disp_date_fmt` (S-65 §3.2): strftime format of date columns
            /// without their own; empty: Polars' text.
            pub date_fmt: String,
            /// `default_width` (S-65 §3.2): the widest a column autosizes to.
            pub max_width: u16,
            /// `scroll_incr` (S-65 §3.2): rows per wheel step.
            pub scroll_incr: usize,
            /// `disp_splitwin_pct` (S-65 §3.2): the second pane's percent; 0: half.
            pub splitwin_pct: u16,
            /// `disp_scroll_context`: rows kept on screen above and below the
            /// cursor (vim `scrolloff`).
            pub scroll_context: usize,
            /// `disp_multiline_focus` (S-68): only the cursor row takes the
            /// row height; false: every row does.
            pub multiline_focus: bool,
            /// `disp_truncator` (S-65 §3.2): the mark of a cut cell.
            pub truncator: std::borrow::Cow<'static, str>,
            /// `plot_colors` (S-102): the series colours of a chart; empty: the
            /// theme's six.
            pub plot_colors: Vec<Color>,
        }

        impl Theme {
            /// Every colour key `vd.set_theme` takes.
            pub const COLOR_KEYS: &[&str] = &[$(stringify!($f)),*];

            pub fn color_mut(&mut self, key: &str) -> Option<&mut Color> {
                match key {
                    $(stringify!($f) => Some(&mut self.$f),)*
                    _ => None,
                }
            }

            /// `from`'s colours; the display settings stay.
            pub fn copy_colors(&mut self, from: &Theme) {
                $(self.$f = from.$f;)*
            }

            const fn palette(dark: bool) -> Self {
                Self {
                    $($f: if dark { $dark } else { $light },)*
                    float_digits: None,
                    footer: true,
                    header_rule: false,
                    graph_grid: false,
                    graph_labels: true,
                    which_key_delay: 0,
                    hints: true,
                    highlight_search: true,
                    command_menu: true,
                    date_fmt: String::new(),
                    max_width: 40,
                    scroll_incr: 3,
                    splitwin_pct: 0,
                    scroll_context: 0,
                    multiline_focus: true,
                    truncator: std::borrow::Cow::Borrowed("…"),
                    plot_colors: Vec::new(),
                }
            }
        }
    };
}

const fn from_rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

theme! {
    /// Text and background of the whole screen; `default`: the terminal's.
    fg: Color::Reset, Color::Reset;
    bg: Color::Reset, Color::Reset;

    // Chrome
    titlebar_left_fg: from_rgb(22, 24, 34), from_rgb(255, 255, 255);
    titlebar_left_bg: from_rgb(122, 162, 247), from_rgb(46, 91, 190);
    titlebar_mid_fg: from_rgb(169, 177, 214), from_rgb(52, 59, 88);
    titlebar_mid_bg: from_rgb(36, 40, 59), from_rgb(225, 228, 238);
    titlebar_right_fg: from_rgb(192, 202, 245), from_rgb(52, 59, 88);
    titlebar_right_bg: from_rgb(65, 72, 104), from_rgb(200, 206, 224);
    statusbar_fg: from_rgb(169, 177, 214), from_rgb(52, 59, 88);
    statusbar_bg: from_rgb(36, 40, 59), from_rgb(225, 228, 238);
    toast_fg: from_rgb(247, 118, 142), from_rgb(180, 30, 60);

    // Table
    header_fg: from_rgb(122, 162, 247), from_rgb(46, 91, 190);
    header_bg: from_rgb(30, 33, 48), from_rgb(236, 238, 245);
    header_cursor_fg: from_rgb(22, 24, 34), from_rgb(30, 30, 30);
    header_cursor_bg: from_rgb(224, 175, 104), from_rgb(245, 200, 90);
    /// A key column's name (VisiData `color_key_col`).
    key_fg: from_rgb(115, 218, 202), from_rgb(0, 120, 110);
    row_stripe_bg: from_rgb(26, 28, 40), from_rgb(244, 245, 249);
    row_cursor_fg: from_rgb(230, 233, 245), from_rgb(30, 34, 60);
    row_cursor_bg: from_rgb(51, 59, 91), from_rgb(205, 216, 245);
    cell_cursor_fg: from_rgb(22, 24, 34), from_rgb(30, 30, 30);
    cell_cursor_bg: from_rgb(224, 175, 104), from_rgb(245, 200, 90);
    col_cursor_fg: from_rgb(224, 175, 104), from_rgb(160, 90, 0);
    selected_fg: from_rgb(230, 220, 250), from_rgb(60, 30, 100);
    selected_bg: from_rgb(72, 56, 102), from_rgb(225, 210, 245);
    null_fg: from_rgb(86, 95, 137), from_rgb(150, 155, 175);
    search_match_fg: from_rgb(46, 91, 190), from_rgb(255, 255, 255);
    search_match_bg: from_rgb(230, 233, 245), from_rgb(46, 91, 190);

    // Dtype-aware tints (foreground only; applied when cell has no row/col/sel bg override)
    num_fg: from_rgb(125, 207, 255), from_rgb(0, 100, 130);
    date_fg: from_rgb(187, 154, 247), from_rgb(130, 40, 130);
    bool_true_fg: from_rgb(158, 206, 106), from_rgb(0, 120, 0);
    bool_false_fg: from_rgb(247, 118, 142), from_rgb(170, 0, 0);
    dtype_badge_fg: from_rgb(86, 95, 137), from_rgb(150, 155, 175);

    // Overlays
    overlay_fg: from_rgb(192, 202, 245), from_rgb(52, 59, 88);
    overlay_bg: from_rgb(30, 33, 48), from_rgb(245, 246, 250);
    overlay_border_fg: from_rgb(65, 72, 104), from_rgb(170, 175, 195);
    which_key_fg: from_rgb(224, 175, 104), from_rgb(46, 91, 190);
    plan_border_fg: from_rgb(158, 206, 106), from_rgb(40, 120, 60);
}

impl Theme {
    pub const fn dark() -> Self {
        Self::palette(true)
    }

    /// For light terminal backgrounds (`vd.set_theme("light")`).
    pub const fn light() -> Self {
        Self::palette(false)
    }

    /// The display options as `options` has them.
    pub fn display_from(&mut self, options: &crate::options::Options) {
        for o in OPTIONS.iter().filter(|o| matches!(o.apply, Apply::Theme | Apply::Cells)) {
            self.set_display(o.name, &options.value(o.name));
        }
    }

    /// Option `name` (`Apply::Theme` or `Apply::Cells`) = `v`, as
    /// `crate::options::check` passed it.
    pub fn set_display(&mut self, name: &str, v: &str) {
        let on = v == "true";
        match name {
            "command_menu" => self.command_menu = on,
            "default_width" => self.max_width = v.parse().unwrap_or(40),
            "disp_date_fmt" => self.date_fmt = v.to_string(),
            "disp_float_fmt" => self.float_digits = crate::numfmt::float_fmt_digits(v),
            "disp_footer" => self.footer = on,
            "disp_graph_grid" => self.graph_grid = on,
            "disp_graph_labels" => self.graph_labels = on,
            "disp_header_rule" => self.header_rule = on,
            "disp_hints" => self.hints = on,
            "disp_multiline_focus" => self.multiline_focus = on,
            "disp_scroll_context" => self.scroll_context = v.parse().unwrap_or(0),
            "disp_splitwin_pct" => self.splitwin_pct = v.parse::<u16>().unwrap_or(0).min(100),
            "disp_truncator" => self.truncator = v.to_string().into(),
            "highlight_search" => self.highlight_search = on,
            "plot_colors" => self.plot_colors = parse_colors(v).unwrap_or_default(),
            // VisiData's sign is the wheel's direction; the wheel keeps its own here
            "scroll_incr" => {
                self.scroll_incr = v.parse::<i64>().map_or(3, |n| n.unsigned_abs() as usize)
            }
            "which_key_delay" => self.which_key_delay = v.parse().unwrap_or(0),
            _ => {} // `every_theme_option_changes_the_theme` finds one with no arm
        }
    }

    pub fn titlebar_left(&self) -> Style {
        Style::default()
            .fg(self.titlebar_left_fg)
            .bg(self.titlebar_left_bg)
            .add_modifier(Modifier::BOLD)
    }
    pub fn titlebar_mid(&self) -> Style {
        Style::default().fg(self.titlebar_mid_fg).bg(self.titlebar_mid_bg)
    }
    pub fn titlebar_right(&self) -> Style {
        Style::default()
            .fg(self.titlebar_right_fg)
            .bg(self.titlebar_right_bg)
            .add_modifier(Modifier::BOLD)
    }
    pub fn statusbar(&self) -> Style {
        Style::default().fg(self.statusbar_fg).bg(self.statusbar_bg)
    }
    pub fn toast(&self) -> Style {
        Style::default().fg(self.toast_fg)
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

/// A `:color` style (S-27): comma-separated `red`, `fg=#ff8800`, `bg=yellow`,
/// `bold`, `italic`, `underline`, `reverse`; a bare color is the foreground.
/// `no_color` (`NO_COLOR` set): colors become reverse video.
pub fn parse_style(s: &str, no_color: bool) -> Result<Style, String> {
    let color = parse_color;
    let mut st = Style::default();
    let mut colored = false;
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        st = match part.split_once('=') {
            Some(("fg", c)) => st.fg(color(c)?),
            Some(("bg", c)) => st.bg(color(c)?),
            Some((k, _)) => return Err(format!("unknown style key: {k} (fg=, bg=)")),
            None => match part {
                "bold" => st.add_modifier(Modifier::BOLD),
                "italic" => st.add_modifier(Modifier::ITALIC),
                "underline" => st.add_modifier(Modifier::UNDERLINED),
                "reverse" => st.add_modifier(Modifier::REVERSED),
                c => st.fg(color(c)?),
            },
        };
        colored |= part.contains('=') || color(part).is_ok();
    }
    if st == Style::default() {
        return Err("empty style".into());
    }
    Ok(match no_color {
        true if colored => Style::default().add_modifier(st.add_modifier | Modifier::REVERSED),
        true => Style::default().add_modifier(st.add_modifier),
        false => st,
    })
}

/// `red`, `grey`, …, `default` (the terminal's) or `#rrggbb`.
pub fn parse_color(c: &str) -> Result<Color, String> {
    if let Some(hex) = c.strip_prefix('#')
        && hex.len() == 6
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        return Ok(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
    }
    Ok(match c {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" | "grey" => Color::Gray,
        "white" => Color::White,
        "default" => Color::Reset,
        _ => return Err(format!("unknown color: {c} (red, green, … or #rrggbb)")),
    })
}

/// Colors separated by commas or spaces, each as [`parse_color`] reads it.
pub fn parse_colors(v: &str) -> Result<Vec<Color>, String> {
    let words = v.split(|c: char| c == ',' || c.is_whitespace());
    words.filter(|w| !w.is_empty()).map(parse_color).collect()
}

/// RGB of a color `parse_color` makes (named ones: the xterm defaults).
pub fn rgb(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black => (0, 0, 0),
        Color::Red => (205, 0, 0),
        Color::Green => (0, 205, 0),
        Color::Yellow => (205, 205, 0),
        Color::Blue => (0, 0, 238),
        Color::Magenta => (205, 0, 205),
        Color::Cyan => (0, 205, 205),
        Color::Gray => (229, 229, 229),
        _ => (255, 255, 255),
    }
}

/// Colors the terminal can show (S-26 A4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorDepth {
    #[default]
    True,
    /// xterm's 256-color palette.
    Ansi256,
    /// `NO_COLOR`: none; the cursor shows in reverse video, the selection bold.
    None,
}

impl ColorDepth {
    /// `NO_COLOR` (non-empty) wins; `COLORTERM=truecolor|24bit` = 24-bit.
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Self {
        if var("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return Self::None;
        }
        match var("COLORTERM").as_deref() {
            Some("truecolor" | "24bit") => Self::True,
            _ => Self::Ansi256,
        }
    }
}

/// The frame as `depth` can show it: RGB → nearest 256-color index, or no
/// colors at all with the cursor and selection kept as reverse / bold.
pub fn downgrade(buf: &mut ratatui::buffer::Buffer, depth: ColorDepth, th: &Theme) {
    use ratatui::style::{Color, Modifier};
    let to256 = |c: Color| match c {
        Color::Rgb(r, g, b) => Color::Indexed(ansi256(r, g, b)),
        c => c,
    };
    let (row_bg, cell_bg, sel_bg) = (
        Color::from(th.row_cursor_bg),
        Color::from(th.cell_cursor_bg),
        Color::from(th.selected_bg),
    );
    for cell in buf.content.iter_mut() {
        match depth {
            ColorDepth::True => return,
            ColorDepth::Ansi256 => {
                cell.fg = to256(cell.fg);
                cell.bg = to256(cell.bg);
            }
            ColorDepth::None => {
                let bg = cell.bg;
                if bg == row_bg || bg == cell_bg {
                    cell.modifier.insert(Modifier::REVERSED);
                } else if bg == sel_bg {
                    cell.modifier.insert(Modifier::BOLD);
                }
                (cell.fg, cell.bg) = (Color::Reset, Color::Reset);
            }
        }
    }
}

/// Nearest xterm-256 index: the 6×6×6 cube or the 24-step gray ramp.
pub fn ansi256(r: u8, g: u8, b: u8) -> u8 {
    let level = |v: u8| match v {
        0..48 => 0,
        48..115 => 1,
        v => (v - 35) / 40,
    };
    let steps = [0u8, 95, 135, 175, 215, 255];
    let (cr, cg, cb) = (level(r), level(g), level(b));
    let dist = |x: (u8, u8, u8)| {
        let d = |a: u8, b: u8| (a as i32 - b as i32).pow(2);
        d(x.0, r) + d(x.1, g) + d(x.2, b)
    };
    let avg = ((r as u16 + g as u16 + b as u16) / 3) as u8;
    let gi = avg.saturating_sub(8) / 10;
    let gi = gi.min(23);
    let gv = 8 + 10 * gi;
    let cube = (steps[cr as usize], steps[cg as usize], steps[cb as usize]);
    match dist((gv, gv, gv)) < dist(cube) {
        true => 232 + gi,
        false => 16 + 36 * cr + 6 * cg + cb,
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;

    /// Each option drawing reads has an arm in `set_display`, and the
    /// defaults of the registry are the palette's.
    #[test]
    fn every_theme_option_changes_the_theme() {
        let text = |t: &Theme| format!("{t:?}");
        let mut options = crate::options::Options::default();
        let mut th = Theme::dark();
        th.display_from(&options);
        assert_eq!(text(&th), text(&Theme::dark()));
        for o in OPTIONS.iter().filter(|o| matches!(o.apply, Apply::Theme | Apply::Cells)) {
            let other = ["true", "false", "7", "%.2f", "red", "%b %d"]
                .into_iter()
                .find(|v| *v != o.default && crate::options::check(o.name, v).is_ok())
                .unwrap();
            options.apply(o.name, other);
            let mut th = Theme::dark();
            th.display_from(&options);
            assert_ne!(text(&th), text(&Theme::dark()), "{} = {other}", o.name);
            options.unset(o.name);
        }
    }

    #[test]
    fn color_depth_from_env_and_256_mapping() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| p.1.to_string())
        };
        let depth = |pairs| ColorDepth::from_env(env(pairs));
        assert_eq!(depth(&[("COLORTERM", "truecolor")]), ColorDepth::True);
        assert_eq!(depth(&[("COLORTERM", "24bit")]), ColorDepth::True);
        assert_eq!(depth(&[]), ColorDepth::Ansi256);
        assert_eq!(depth(&[("COLORTERM", "truecolor"), ("NO_COLOR", "1")]), ColorDepth::None);
        assert_eq!(depth(&[("NO_COLOR", "")]), ColorDepth::Ansi256);
        assert_eq!(ansi256(0, 0, 0), 16);
        assert_eq!(ansi256(255, 255, 255), 231);
        assert_eq!(ansi256(255, 0, 0), 196);
        assert_eq!(ansi256(128, 128, 128), 244);
        assert_eq!(ansi256(95, 135, 175), 67);
    }

    #[test]
    fn downgrade_maps_rgb_or_strips_colors() {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        use ratatui::style::{Color, Modifier};
        let th = Theme::dark();
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        buf[(0, 0)].set_bg(th.row_cursor_bg.into()).set_fg(Color::Rgb(255, 0, 0));
        buf[(1, 0)].set_bg(th.selected_bg.into());
        let mut b256 = buf.clone();
        downgrade(&mut b256, ColorDepth::Ansi256, &th);
        assert_eq!(b256[(0, 0)].fg, Color::Indexed(196));
        let rgb = |c: Color| matches!(c, Color::Rgb(..));
        assert!(b256.content.iter().all(|c| !rgb(c.fg) && !rgb(c.bg)));
        downgrade(&mut buf, ColorDepth::None, &th);
        assert_eq!((buf[(0, 0)].fg, buf[(0, 0)].bg), (Color::Reset, Color::Reset));
        assert!(buf[(0, 0)].modifier.contains(Modifier::REVERSED));
        assert!(buf[(1, 0)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn styles_parse_and_bad_names_are_refused() {
        let s = parse_style("bg=yellow,bold", false).unwrap();
        assert_eq!(s, Style::default().bg(Color::Yellow).add_modifier(Modifier::BOLD));
        assert_eq!(parse_style("red", false).unwrap(), Style::default().fg(Color::Red));
        assert_eq!(
            parse_style("fg=#ff8800", false).unwrap(),
            Style::default().fg(Color::Rgb(255, 136, 0))
        );
        assert_eq!(
            parse_style("rouge", false).unwrap_err(),
            "unknown color: rouge (red, green, … or #rrggbb)"
        );
        assert_eq!(parse_style("size=3", false).unwrap_err(), "unknown style key: size (fg=, bg=)");
        assert!(parse_style("", false).is_err());
        // NO_COLOR: colors read as reverse video
        assert_eq!(
            parse_style("red,bold", true).unwrap(),
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        );
    }
}

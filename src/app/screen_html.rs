//! A drawn screen as HTML: the guide's recordings and the web demo (S-104)
//! show the same markup, styled by `docs/guide.css`.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The screen as the guide's `<pre class="screen">`: one `.l` span per line,
/// runs of equal style as inline-styled spans.
pub fn screen_html(buf: &Buffer) -> String {
    let hex = |c: Color| match c {
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => None,
    };
    let mut out =
        String::from(r#"<pre class="screen" role="img" aria-label="vdrs terminal screen">"#);
    for y in 0..buf.area.height {
        let mut runs: Vec<(String, String)> = Vec::new();
        let mut x = 0;
        while x < buf.area.width {
            let cell = &buf[(x, y)];
            let mut css = Vec::new();
            if let Some(c) = hex(cell.bg) {
                css.push(format!("background:{c}"));
            }
            if let Some(c) = hex(cell.fg) {
                css.push(format!("color:{c}"));
            }
            if cell.modifier.contains(Modifier::BOLD) {
                css.push("font-weight:700".into());
            }
            let css = css.join(";");
            let sym = cell.symbol();
            let text = esc(sym);
            match runs.last_mut() {
                Some((c, t)) if *c == css => t.push_str(&text),
                _ => runs.push((css, text)),
            }
            x += sym.width().max(1) as u16;
        }
        out.push_str(r#"<span class="l">"#);
        for (css, text) in runs {
            if css.is_empty() {
                out.push_str(&text);
            } else {
                out.push_str(&format!(r#"<span style="{css}">{text}</span>"#));
            }
        }
        out.push_str("</span>");
    }
    out + "</pre>"
}

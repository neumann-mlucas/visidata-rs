//! Generated tables in the user guide (S-80). `docs/index.html` holds each
//! table between `<!-- generated:<name> -->` and `<!-- /generated -->`.
//! `golden_guide_screens` rewrites the blocks under `UPDATE_GOLDEN=1`, with
//! the golden screens, so one test writes the file.

use crate::key::Key;
use crate::keymap::default_keys;

pub const GUIDE: &str = "docs/index.html";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Guide markup to HTML: `` `x` `` is `<code>x</code>`, `[x]` is
/// `<kbd>x</kbd>`, the rest is text.
fn markup_html(doc: &str) -> String {
    let mut out = String::new();
    let mut rest = doc;
    while let Some(i) = rest.find(['`', '[']) {
        let (tag, close) = if rest[i..].starts_with('`') { ("code", '`') } else { ("kbd", ']') };
        let Some(len) = rest[i + 1..].find(close) else { break };
        out.push_str(&esc(&rest[..i]));
        out.push_str(&format!("<{tag}>{}</{tag}>", esc(&rest[i + 1..i + 1 + len])));
        rest = &rest[i + 2 + len..];
    }
    out + &esc(rest)
}

/// A key as the guide prints it: `<C-f>` is `Ctrl-f`, `<Down>` is `↓`.
fn key_label(key: &Key) -> String {
    let name = key.to_string();
    let Some(inner) = name.strip_prefix('<').and_then(|n| n.strip_suffix('>')) else {
        return name;
    };
    match inner {
        "Down" => "↓".into(),
        "Up" => "↑".into(),
        "Left" => "←".into(),
        "Right" => "→".into(),
        "BS" => "Backspace".into(),
        "CR" => "Enter".into(),
        _ => inner.replace("C-", "Ctrl-").replace("A-", "Alt-"),
    }
}

/// The key list: a heading row per group, a row per default binding.
fn key_table() -> String {
    let mut out = String::new();
    let mut group = "";
    for k in default_keys() {
        if k.group != group {
            group = k.group;
            out.push_str(&format!(
                "<tr class=\"kgroup\"><th colspan=\"2\">{}</th></tr>\n",
                esc(group)
            ));
        }
        let names: Vec<String> = k.chord.on.iter().map(Key::to_string).collect();
        let labels: String =
            k.chord.on.iter().map(|key| format!("<kbd>{}</kbd>", esc(&key_label(key)))).collect();
        let doc = k.doc.map_or_else(|| esc(&k.chord.desc), markup_html);
        out.push_str(&format!(
            "<tr data-keys=\"{}\"><td>{labels}</td><td>{doc}</td></tr>\n",
            esc(&names.join(" ")).replace('"', "&quot;")
        ));
    }
    out
}

/// `guide` with every generated block rendered again.
pub fn render_generated(guide: &str) -> String {
    const OPEN: &str = "<!-- generated:";
    const CLOSE: &str = "<!-- /generated -->";
    let mut out = String::new();
    let mut rest = guide;
    while let Some(i) = rest.find(OPEN) {
        let (head, tail) = rest.split_at(i);
        let end = tail.find(" -->").expect("generated marker closes");
        let name = &tail[OPEN.len()..end];
        let body = match name {
            "keys" => key_table(),
            _ => panic!("{GUIDE}: no generated table {name}"),
        };
        let close = tail.find(CLOSE).expect("generated block closes");
        out.push_str(head);
        out.push_str(&format!("{OPEN}{name} -->\n{body}"));
        rest = &tail[close..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_tables_are_current() {
        let guide = std::fs::read_to_string(GUIDE).unwrap();
        assert!(guide.contains("<!-- generated:keys -->"), "{GUIDE} has no key table block");
        assert!(
            render_generated(&guide) == guide,
            "{GUIDE}: generated tables are stale; run UPDATE_GOLDEN=1 just test golden_guide_screens"
        );
    }

    #[test]
    fn markup_and_labels() {
        assert_eq!(
            markup_html("press [q] for `a<b` & go"),
            "press <kbd>q</kbd> for <code>a&lt;b</code> &amp; go"
        );
        assert_eq!(markup_html("open [ alone"), "open [ alone");
        let label = |s: &str| key_label(&s.parse().unwrap());
        assert_eq!(label("<C-f>"), "Ctrl-f");
        assert_eq!(label("<A-+>"), "Alt-+");
        assert_eq!(label("<Down>"), "↓");
        assert_eq!(label("\""), "\"");
    }
}

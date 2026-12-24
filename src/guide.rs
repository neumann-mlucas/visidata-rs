//! The user guide's pages, and their generated tables (S-80). A page holds each
//! table between `<!-- generated:<name> -->` and `<!-- /generated -->`.
//! `golden_guide_screens` rewrites the blocks under `UPDATE_GOLDEN=1`, with
//! the golden screens, so one test writes the pages.

use crate::exline::SIGNATURES;
use crate::key::Key;
use crate::keymap::{Span, default_keys, label, spans};
use crate::plugins::{LEADER_GROUPS, LEADER_KEYS, VIM_KEYS, leader_default, leader_description};

/// The guide's pages.
pub const PAGES: [&str; 2] = ["docs/index.html", "docs/workflows.html"];

/// Every page's HTML, for tests that check the guide's examples.
pub const HTML: &str =
    concat!(include_str!("../docs/index.html"), include_str!("../docs/workflows.html"));

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A default key's text as HTML: code in `<code>`, keys in `<kbd>`.
fn markup_html(text: &str) -> String {
    spans(text)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) => esc(t),
            Span::Code(c) => format!("<code>{}</code>", esc(c)),
            Span::Key(k) => format!("<kbd>{}</kbd>", esc(k)),
        })
        .collect()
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
        let doc = markup_html(k.text);
        out.push_str(&format!(
            "<tr data-keys=\"{}\"><td>{labels}</td><td>{doc}</td></tr>\n",
            esc(&names.join(" ")).replace('"', "&quot;")
        ));
    }
    out
}

/// The vim profile's keys: the action, the default it replaces, a note.
fn vim_table() -> String {
    let defaults = default_keys();
    let mut out = String::new();
    for v in VIM_KEYS {
        let on: Vec<Key> = v.on.split(' ').map(|k| k.parse().expect("vim key name")).collect();
        let labels: String =
            on.iter().map(|key| format!("<kbd>{}</kbd>", esc(&key_label(key)))).collect();
        let action = v.action.map_or("unbound".into(), |a| format!("<code>{a}</code>"));
        let replaces = defaults
            .iter()
            .find(|d| d.chord.on == on)
            .map_or(String::new(), |d| esc(label(&d.chord.desc)));
        out.push_str(&format!(
            "<tr data-vim-keys=\"{}\"><td>{labels}</td><td>{action}</td><td>{replaces}</td><td>{}</td></tr>\n",
            esc(v.on).replace('"', "&quot;"),
            markup_html(v.note)
        ));
    }
    out
}

/// The leader tree (S-64): a row per leaf, under its group's name: the keys
/// after `<Space>`, what it does, and the default key that does the same
/// (or the ex command, when no default key does).
fn leader_table() -> String {
    let defaults = default_keys();
    let mut out = String::new();
    let mut group = "";
    for k in LEADER_KEYS {
        let keys: Vec<&str> = k.on.split(' ').collect();
        let at = &keys[..keys.len() - 1].join(" ");
        let name = LEADER_GROUPS.iter().find(|(on, _)| on == at).map_or("", |(_, n)| *n);
        if name != group {
            group = name;
            out.push_str(&format!(
                "<tr class=\"kgroup\"><th colspan=\"3\">{}</th></tr>\n",
                esc(name)
            ));
        }
        let labels: String = std::iter::once("<Space>")
            .chain(keys.iter().copied())
            .map(|key| {
                let key: Key = key.parse().expect("leader key name");
                format!("<kbd>{}</kbd>", esc(&key_label(&key)))
            })
            .collect();
        let same = match leader_default(k.action, &defaults) {
            Some(d) => d
                .chord
                .on
                .iter()
                .map(|key| format!("<kbd>{}</kbd>", esc(&key_label(key))))
                .collect(),
            None => format!("<code>:{}</code>", k.action.replace('_', "-")),
        };
        out.push_str(&format!(
            "<tr data-leader-keys=\"{}\"><td>{labels}</td><td>{}</td><td>{same}</td></tr>\n",
            esc(k.on),
            esc(label(&leader_description(k.action, &defaults)))
        ));
    }
    out
}

/// The ex table: a row per built-in command, in `SIGNATURES` order. The
/// command's name is code, its arguments text, so example checks skip them.
fn ex_table() -> String {
    let mut out = String::new();
    for s in SIGNATURES {
        let (head, args) = s.usage.split_once(' ').unwrap_or((s.usage, ""));
        let mut cell = format!("<code>{}</code>", esc(head));
        if !args.is_empty() {
            cell.push_str(&format!(" {}", esc(args)));
        }
        for alias in &s.names[1..] {
            if !s.usage.split_whitespace().any(|w| w == format!(":{alias}")) {
                cell.push_str(&format!(", <code>:{}</code>", esc(alias)));
            }
        }
        out.push_str(&format!(
            "<tr data-ex=\"{}\"><td>{cell}</td><td>{}</td></tr>\n",
            esc(s.names[0]),
            markup_html(s.text)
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
            "vim" => vim_table(),
            "leader" => leader_table(),
            "ex" => ex_table(),
            _ => panic!("guide: no generated table {name}"),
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
        assert!(HTML.contains("<!-- generated:keys -->"), "the guide has no key table block");
        for page in PAGES {
            let html = std::fs::read_to_string(page).unwrap();
            assert!(
                render_generated(&html) == html,
                "{page}: generated tables are stale; run UPDATE_GOLDEN=1 just test golden_guide_screens"
            );
        }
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

//! Seeded random keys through the real app. Fails on a panic or a broken
//! invariant; the assertion message gives the seed and the key tail to replay.

use super::scenario::{Harness, csv_text};

/// Prompt openers paired with what to type; a tenth of the steps use these.
const PROMPTS: &[(&str, &str)] = &[
    ("/", "a"),
    ("z |", "^[ab]"),
    ("|", "1"),
    ("^", "renamed"),
    (":", "derive d2 = id * 2"),
    (":", "setcol 7"),
    (":", "sql SELECT * FROM self LIMIT 3"),
    (":", "filter grp a"),
    (":", "sort -id"),
    (":", "type currency"),
    (":", "earlier 2"),
    (":", "later"),
    (":", "visual-block"), // <C-v> no longer reaches it (VisiData keys)
];

/// Prompts with completion, previews or history, edited by `EDITS` and then
/// cancelled: nothing typed here runs.
const EDITED: &[&str] = &[":", "+", "=", "/", "|", "c", "e", "^"];

/// Keys inside a prompt: completion, history, cursor moves, deletes. A
/// single char types it; `<Space>` is a blank. Wide and multi-byte text
/// checks byte offsets.
const EDITS: &[&str] = &[
    "<Tab>", "<Tab>", "<S-Tab>", "<Up>", "<Down>", "<BS>", "<Left>", "<Right>", "<Home>", "<End>",
    "<C-u>", "<C-w>", "<Space>", "a", "m", "s", "-", ",", "\"", "é", "名", "\u{a0}", "paste",
];

fn next(state: &mut u64) -> usize {
    // xorshift64: reproducible without a dependency
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state as usize
}

fn check_invariants(h: &Harness, seed: u64, log: &[&str]) {
    let s = h.app.sheets.active();
    let tail = &log[log.len().saturating_sub(12)..];
    let ctx = || format!("seed {seed}, last keys {tail:?}, sheet {:?}", s.name);
    if !s.is_loaded() {
        return; // a failed or dropped result: the next window restates this
    }
    let Some(df) = s.window() else { return };
    assert!(
        df.height() == 0 || s.view.row_cursor < df.height(),
        "row cursor {} past {} rows: {}",
        s.view.row_cursor,
        df.height(),
        ctx()
    );
    assert!(
        df.width() == 0 || s.view.col_cursor < df.width(),
        "col cursor {} past {} columns: {}",
        s.view.col_cursor,
        df.width(),
        ctx()
    );
    assert!(
        s.window_rids().is_empty() || s.window_rids().len() == df.height(),
        "{} row ids for {} rows: {}",
        s.window_rids().len(),
        df.height(),
        ctx()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn random_keys_keep_the_app_consistent() {
    // every default chord, so a new one is exercised the day it lands
    let keys = safe_chords(&crate::keymap::Keymap::defaults());
    for seed in 1..=8u64 {
        walk(Harness::new(40).await, seed, &keys).await;
    }
}

/// The same walk under `vd.option("keymap", "vim")`: operators, visual
/// mode and macros on top of the defaults.
#[tokio::test(flavor = "multi_thread")]
async fn random_vim_keys_keep_the_app_consistent() {
    let plugins = crate::plugins::Plugins::load_from_source(r#"vd.option("keymap", "vim")"#);
    let (keymap, _) = super::keymap_and_theme(Some(&plugins.unwrap()));
    let keys = safe_chords(&keymap);
    for seed in 1..=4u64 {
        let mut h = Harness::new(40).await;
        h.app.plugins = Some(
            crate::plugins::Plugins::load_from_source(r#"vd.option("keymap", "vim")"#).unwrap(),
        );
        (h.app.keymap, h.app.theme) = super::keymap_and_theme(h.app.plugins.as_ref());
        walk(h, seed, &keys).await;
    }
}

/// `keymap`'s sheet chords that neither write a file nor quit.
pub(super) fn safe_chords(keymap: &crate::keymap::Keymap) -> Vec<String> {
    (keymap.chords(crate::keymap::Layer::Sheet).iter())
        .filter(|c| !["shell", "save", "write", "quit"].iter().any(|w| c.desc.contains(w)))
        .map(|c| c.on.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(" "))
        .collect()
}

/// 250 seeded steps on `h`: chords from `keys`, prompts typed and run
/// (`PROMPTS`), and prompts edited then cancelled (`EDITED`).
async fn walk(mut h: Harness, seed: u64, keys: &[String]) {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut log: Vec<&str> = Vec::new();
    for _ in 0..250 {
        if next(&mut state).is_multiple_of(12) {
            let open = EDITED[next(&mut state) % EDITED.len()];
            log.push(open);
            h.keys(open).await;
            for _ in 0..next(&mut state) % 12 {
                if h.app.prompt.input.is_none() {
                    break;
                }
                let k = EDITS[next(&mut state) % EDITS.len()];
                log.push(k);
                match k {
                    "paste" => h.paste("am 名").await,
                    "<Space>" => h.type_no_enter(" ").await,
                    k if k.chars().count() == 1 => h.type_no_enter(k).await,
                    k => h.keys(k).await,
                }
            }
            for _ in 0..3 {
                if h.app.prompt.input.is_some() {
                    log.push("<Esc>");
                    h.keys("<Esc>").await;
                }
            }
        } else if next(&mut state).is_multiple_of(10) {
            let (open, text) = PROMPTS[next(&mut state) % PROMPTS.len()];
            log.extend([open, text]);
            h.keys(open).await;
            if h.app.prompt.input.is_some() {
                h.type_(text).await;
            }
        } else {
            let k = keys[next(&mut state) % keys.len()].as_str();
            log.push(k);
            h.keys(k).await;
            // what to type into a prompt is `PROMPTS`' job
            for _ in 0..3 {
                if h.app.prompt.input.is_some() || h.app.confirm.is_some() {
                    log.push("<Esc>");
                    h.keys("<Esc>").await;
                }
            }
        }
        h.app.quit = false; // `q` on the last sheet
        check_invariants(&h, seed, &log);
    }
}

/// Edits, then undo all of them: the view is what it was. Redo: the edits are back.
#[tokio::test(flavor = "multi_thread")]
async fn undo_then_redo_round_trips_the_view() {
    let mut h = Harness::new(30).await;
    let start = csv_text(h.app.sheets.active(), b',');
    let steps = [
        ("l", ""),
        ("-", ""),
        ("[", ""),
        ("z |", "1"),
        ("^", "renamed"),
        (":", "derive d2 = id * 2"),
        ("g s", ""),
        (":", "setcol 7"),
    ];
    for (keys, text) in steps {
        h.keys(keys).await;
        if h.app.prompt.input.is_some() {
            h.type_(text).await;
        }
    }
    let edited = csv_text(h.app.sheets.active(), b',');
    assert_ne!(start, edited);
    let depth = h.app.sheets.active().state.undo.depth();
    for _ in 0..depth {
        h.keys("U").await;
    }
    assert_eq!(start, csv_text(h.app.sheets.active(), b','));
    for _ in 0..depth {
        h.keys("R").await;
    }
    assert_eq!(edited, csv_text(h.app.sheets.active(), b','));
}

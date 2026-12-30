//! Vim grammar, visual and ex ranges, macros, the jumplist.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn macro_records_relative_steps_and_replays_on_another_sheet() {
    let mut h = Harness::new(30).await;
    h.keys("m").await;
    assert!(status(&h).starts_with("● rec"), "{:?}", h.screen());
    h.keys("l l F").await;
    assert!(title(&h).contains("freq(grp)"), "{}", title(&h));
    h.keys("q m").await; // `q` isn't recorded
    h.type_("<F5>").await;
    assert_eq!(status(&h), "macro on <F5>: 3 steps; saved");
    assert!(!h.screen().contains("● rec"));
    h.keys("0 l <F5>").await; // relative (M1): name → amt
    assert!(title(&h).contains("freq(amt)"), "{}", title(&h));
    // `.` repeats the whole macro, not its last step
    assert!(matches!(h.app.last_action.as_deref(), Some([Action::Macro(s)]) if s.len() == 3));
}

#[tokio::test(flavor = "multi_thread")]
async fn recording_on_a_terminal_narrower_than_the_rec_mark_draws() {
    let mut h = Harness::new(3).await;
    h.term = Terminal::new(ratatui::backend::TestBackend::new(4, 5)).unwrap();
    h.keys("m").await; // panicked: `area.width - rec.width()` underflowed
    assert!(h.app.recording.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn macro_playback_waits_for_jobs_between_steps() {
    let mut h = Harness::new(5000).await;
    h.keys("m l l F").await;
    h.keys("<CR>").await; // dive into the freq sheet's first row
    let dived = title(&h);
    assert!(dived.contains("grp="), "{dived}");
    h.prompt("q q m", "g <F6>").await;
    h.keys("0 g <F6>").await;
    assert_eq!(title(&h), dived);
}

/// Keys pressed while a replay waits on a job queue behind it: three
/// quick F5s of "edit, move down" check three different rows.
#[tokio::test(flavor = "multi_thread")]
async fn macro_pressed_again_mid_replay_queues_behind_it() {
    let mut h = csv(b"s\na\nb\nc\nd\ne\n").await;
    h.prompt("m e <C-u>", "x").await;
    h.prompt("j m", "<F5>").await;
    h.keys("<F5> <F5> <F5>").await;
    assert_eq!(view_csv(&h), "s\nx\nx\nx\nx\ne\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn macro_with_derive_and_edit_matches_typing_it() {
    let mut h = csv(b"id,qty\n1,2\n2,3\n").await;
    h.prompt("m :", "derive dbl = qty * 2").await;
    h.prompt("e <C-u>", "9").await;
    let typed = view_csv(&h);
    h.prompt("m", "<F7>").await;
    h.keys("U U").await; // each step its own undo entry
    assert_eq!(view_csv(&h), "id,qty\n1,2\n2,3\n");
    h.keys("<F7>").await;
    assert_eq!(view_csv(&h), typed);
}

#[tokio::test(flavor = "multi_thread")]
async fn macro_refuses_steps_without_ex_form_and_discards_on_empty_key() {
    let mut h = Harness::new(5).await;
    h.prompt("m |", "name_1").await;
    h.keys("j m <Esc>").await; // Esc keeps recording
    assert_eq!(status(&h), "● rec still recording; m to stop");
    h.prompt("m", "<F8>").await;
    assert_eq!(status(&h), "macro on <F8>: 1 steps, not recorded: SelectByRegex; saved");
    h.prompt("m j m", "").await;
    assert_eq!(status(&h), "macro discarded");
    assert!(h.app.recording.is_none());
}

/// Default `zz` is VisiData's scroll-middle on a sheet (zoom on a plot).
#[tokio::test(flavor = "multi_thread")]
async fn zz_scrolls_the_cursor_row_to_the_middle() {
    let mut h = Harness::new(100).await;
    h.keys("4 0 j z z").await;
    let v = &h.app.sheets.active().view;
    assert!(v.row_offset > 0);
    assert_eq!(v.row_cursor - v.row_offset, h.app.viewport_rows / 2);
}

/// S-26 A7: big jumps record where they left; `jump-back` / `jump-forward`
/// walk the list (vim's `<C-o>` / `<C-i>`), `:jumps` shows it.
#[tokio::test(flavor = "multi_thread")]
async fn jumplist_walks_back_and_forward() {
    let mut h = Harness::new(30).await;
    let row = |h: &Harness| {
        let t = title(h);
        t.split("row ").nth(1).unwrap().split('/').next().unwrap().to_string()
    };
    h.keys("G").await;
    h.ex("cursor 10").await;
    assert_eq!(row(&h), "10");
    for (cmd, want) in [("jump-back", "30"), ("jump-back", "1")] {
        h.ex(cmd).await;
        assert_eq!(row(&h), want, "{cmd}");
    }
    h.ex("jump-back").await;
    assert_eq!(status(&h), "at the oldest jump");
    for (cmd, want) in [("jump-forward", "30"), ("jump-forward", "10")] {
        h.ex(cmd).await;
        assert_eq!(row(&h), want, "{cmd}");
    }
    h.ex("jump-forward").await;
    assert_eq!(status(&h), "at the newest jump");
    h.ex("jumps").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    let rows: Vec<(bool, &str)> =
        t.lines().skip(1).map(|l| (l.starts_with('>'), l.rsplit('|').nth(1).unwrap())).collect();
    assert_eq!(rows, [(false, "1"), (false, "30"), (true, "10")], "{t}");
    // a new jump after going back drops what was ahead
    h.prompt("q :", "jump-back").await;
    h.keys("g g").await;
    assert_eq!(h.app.vim.jumps.len(), 2, "{:?}", h.app.vim.jumps);
}

/// S-26 B: ex ranges run a command on rows as if they were selected (the
/// user's selection comes back); `:g` / `:v` pick rows by regex, `:g{}` by
/// SQL; no command selects; `:normal` types keys on each row.
#[tokio::test(flavor = "multi_thread")]
async fn ex_ranges_global_and_normal() {
    let mut h = csv(b"id,name\n1,a1\n2,b2\n3,a3\n4,b4\n5,a5\n").await;
    let ids = |h: &Harness| {
        let t = csv_text(h.app.sheets.active(), b',');
        t.lines()
            .skip(1)
            .map(|l| l.split(',').next().unwrap().to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let sel = |h: &Harness| h.app.sheets.active().view.selected.len();
    h.keys("s").await; // the user's selection: row 1
    h.ex("2,3 d").await;
    assert_eq!(ids(&h), "1 4 5", "{}", h.screen());
    assert_eq!(sel(&h), 1, "selection restored");
    h.keys("U").await;
    assert_eq!(ids(&h), "1 2 3 4 5");
    h.ex("g/name=^a/d").await;
    assert_eq!(ids(&h), "2 4", "{}", h.screen());
    h.prompt("U :", "% y").await;
    assert_eq!(h.app.registers.unnamed.as_ref().unwrap().df.height(), 5);
    assert_eq!(sel(&h), 1);
    h.ex("v/name=^a/").await; // no command: select
    assert_eq!(status(&h), "selected 2 rows");
    assert_eq!(sel(&h), 3);
    h.prompt("g u :", "g{id >= 4}").await;
    assert_eq!(sel(&h), 2);
    h.keys("g u l :").await; // the name column
    h.type_("2,4 setcol z").await;
    let t = csv_text(h.app.sheets.active(), b',');
    assert_eq!(t, "id,name\n1,a1\n2,z\n3,z\n4,z\n5,a5\n");
    h.ex("4,$ normal s").await;
    assert_eq!(sel(&h), 2, "s typed on rows 4 and 5");
    h.ex("2,1000 normal s").await;
    assert!(status(&h).starts_with("normal: rows 2–1000 aren't all loaded"), "{}", status(&h));
}

/// A ranged delete on a derived sheet not all loaded: its copy comes first,
/// then the range's rows go, not the user's selection.
#[tokio::test(flavor = "multi_thread")]
async fn ex_range_on_a_big_derived_sheet_deletes_the_range() {
    let mut h = Harness::new(2000).await;
    h.ex("melt amt index=id").await; // more rows than a window: the copy is a job
    assert!(h.app.sheets.active().copy_plan().is_some());
    h.keys("1 0 j s").await; // the user's selection: row 11
    h.ex("1,5 d").await;
    h.pump().await;
    let t = csv_text(h.app.sheets.active(), b',');
    assert!(t.starts_with("id,Variable,Value\n6,amt,9.0\n"), "{}\n{t:.80}", status(&h));
    let s = h.app.sheets.active();
    assert_eq!(s.view.selected.len(), 1, "the user's selection stays");
    assert_eq!(s.row_count(), Some(1995));
}

/// S-26 C: `V` grows a row range with the cursor; a verb runs on it and
/// closes it; `:'<,'>` names it after; `:visual-block` (vim `<C-v>`) takes columns too.
#[tokio::test(flavor = "multi_thread")]
async fn visual_ranges_run_verbs_on_their_rows() {
    let mut h = csv(b"id,name,n\n1,a,1\n2,b,2\n3,c,3\n4,d,4\n5,e,5\n").await;
    let sel = |h: &Harness| h.app.sheets.active().view.selected.len();
    h.keys("j V j j").await; // rows 2–4
    assert!(status(&h).starts_with(" -- VISUAL -- rows 2–4"), "{}", status(&h));
    let screen = h.screen();
    let y = screen.lines().position(|l| l.contains(" 3 c")).unwrap() as u16;
    let rev = |h: &Harness, y| {
        h.term.backend().buffer()[(4, y)].modifier.contains(ratatui::style::Modifier::REVERSED)
    };
    assert!(rev(&h, y), "range highlighted:\n{screen}");
    h.keys("s").await;
    assert_eq!(sel(&h), 3);
    assert!(h.app.vim.visual.is_none(), "a verb closes it");
    assert!(!rev(&h, y));
    h.prompt("g u :", "'<,'> d").await;
    let t = csv_text(h.app.sheets.active(), b',');
    assert_eq!(t, "id,name,n\n1,a,1\n5,e,5\n", "'<,'> = the last range");
    h.keys("U").await;
    h.keys("g g V j <Esc>").await;
    assert!(h.app.vim.visual.is_none() && status(&h) != " -- VISUAL --");
    h.ex("visual-block").await;
    h.keys("l -").await; // block: columns id–name
    let t = csv_text(h.app.sheets.active(), b',');
    assert!(t.starts_with("n\n"), "{t}");
    h.ex("reselect").await;
    assert!(h.app.vim.visual.is_some());
}

/// A sort while `V` is open closes it: the range held view positions, and
/// they'd now name other rows.
#[tokio::test(flavor = "multi_thread")]
async fn visual_range_closes_on_sort() {
    let mut h = csv(b"id\n3\n1\n2\n").await;
    h.keys("V j ]").await; // ] sorts descending
    assert!(h.app.live_visual().is_none(), "{}", status(&h));
    assert!(!status(&h).contains("VISUAL"), "{}", status(&h));
    h.keys("s").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 1, "s is plain again");
    assert!(h.app.vim.visual.is_none());
}

/// S-26 D: the vim profile's motions and its `u` / `U` swap.
#[tokio::test(flavor = "multi_thread")]
async fn vim_profile_motions_and_undo_keys() {
    let mut h = csv(b"id,a,b,c\n1,x,,z\n1,y,,z\n2,y,q,\n3,,,\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    h.keys("w").await;
    assert_eq!(h.current_column(), "a");
    h.keys("w").await;
    assert_eq!(h.current_column(), "c", "w skips the empty b");
    h.keys("b b").await;
    assert_eq!(h.current_column(), "id");
    h.keys("e").await;
    assert_eq!(h.current_column(), "c", "e: the row's last non-empty cell");
    h.keys("0 }").await; // id 1, 1, 2: the next change is row 3
    assert!(title(&h).contains("row 3/4"), "{}", title(&h));
    h.keys("{").await;
    assert!(title(&h).contains("row 2/4"), "{}", title(&h));
    h.keys("L").await;
    assert!(title(&h).contains("row 4/4"), "{}", title(&h));
    h.keys("H").await;
    assert!(title(&h).contains("row 1/4"), "{}", title(&h));
    h.keys("l j *").await; // search a = y
    assert!(title(&h).contains("row 3/4"), "{}", title(&h));
    h.keys("$").await;
    assert_eq!(h.current_column(), "c");
    h.keys("s").await; // selects, cursor down (VisiData)
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);
    h.keys("k u").await; // S-64 G5: u unselects, as the default keys
    assert!(h.app.sheets.active().view.selected.is_empty(), "u unselects");
    h.keys("s U").await; // s moved down: unselect-row would act on the row below
    assert_eq!(h.app.sheets.active().view.selected.len(), 0, "U undid the s");
}

/// S-26 D2: in the vim profile `"a` names the register of the next yank or
/// paste; yanks also fill `0`, cuts the `1`–`9` ring; `:registers` lists them.
#[tokio::test(flavor = "multi_thread")]
async fn vim_registers_named_yank_ring_and_paste() {
    let mut h = csv(b"id\n1\n2\n3\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    let ids = |h: &Harness| csv_text(h.app.sheets.active(), b',').replace('\n', " ");
    h.keys("\" a y y").await; // row 1 into "a
    h.keys("j y y").await; // row 2 into "" and "0
    let reg = |h: &Harness, c: char| {
        h.app
            .registers
            .named
            .get(&c)
            .map(|r| crate::sheet::any_text(&r.df.columns()[0].get(0).unwrap()))
    };
    assert_eq!(reg(&h, 'a').as_deref(), Some("1"));
    assert_eq!(reg(&h, '0').as_deref(), Some("2"));
    h.keys("\" a p").await;
    assert_eq!(ids(&h), "id 1 2 1 3 ", "\"ap pastes row 1 after row 2");
    h.keys("p").await;
    assert_eq!(ids(&h), "id 1 2 1 2 3 ", "p: the unnamed register, still row 2");
    h.ex("cut-row").await;
    assert_eq!(reg(&h, '1').as_deref(), Some("2"), "a cut goes to \"1");
    h.keys("\" q p").await;
    assert_eq!(status(&h), "register \"q is empty");
    h.keys("\" + p").await;
    assert!(status(&h).starts_with("\"+ pastes cells"), "{}", status(&h));
    h.ex("registers").await;
    let df = h.app.sheets.active().window().unwrap().clone();
    let names: Vec<String> = df
        .column("register")
        .unwrap()
        .str()
        .unwrap()
        .iter()
        .map(|v| v.unwrap_or_default().to_string())
        .collect();
    assert_eq!(names, ["\"\"", "\"0", "\"1", "\"a"]);
}

/// S-26 E: in the vim profile `Esc` in a prompt is normal mode, `Esc` again
/// cancels, `Enter` submits from it.
#[tokio::test(flavor = "multi_thread")]
async fn vim_prompt_normal_mode() {
    let mut h = csv(b"id,v\n1,a\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    let text = |h: &Harness| csv_text(h.app.sheets.active(), b',').replace('\n', " ");
    h.keys("l i").await;
    h.type_no_enter("bc d").await;
    h.keys("<Esc>").await;
    assert!(status(&h).contains("-- NORMAL --"), "{}", status(&h));
    h.keys("b x").await;
    assert!(h.app.prompt.input.is_some(), "normal-mode keys don't leave the prompt");
    h.keys("<CR>").await;
    assert_eq!(text(&h), "id,v 1,bc d ");
    h.keys("i").await;
    h.type_no_enter("zz").await;
    h.keys("<Esc> <Esc>").await;
    assert!(h.app.prompt.input.is_none());
    assert_eq!(text(&h), "id,v 1,bc d ", "Esc Esc cancels");
    // the cell's value is the line: change its first word, drop the last
    h.prompt("i <C-u>", "hello big world").await;
    h.keys("i <Esc> 0 c w").await;
    h.type_no_enter("bye").await;
    h.keys("<Esc> $ b D u x <CR>").await;
    assert_eq!(text(&h), "id,v 1,bye big orld ", "u undid D, x cut the w");
}

/// S-26 D4: vim marks (`ma` / `'a`, across sheets) and register macros
/// (`Qa … Q`, `@a`, `@@`); `q` goes back, as the default keys (S-64 G5).
#[tokio::test(flavor = "multi_thread")]
async fn vim_marks_and_register_macros() {
    let mut h = csv(b"id\n1\n2\n3\n4\n5\n6\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    let row = |h: &Harness| h.app.sheets.active().view.row_cursor;
    h.keys("j j m a G").await;
    assert_eq!(row(&h), 5);
    h.keys("' a").await;
    assert_eq!(row(&h), 2, "'a goes back to the mark");
    h.keys("' z").await;
    assert_eq!(status(&h), "no mark z");
    h.keys("g g Q b j Q").await;
    assert_eq!(row(&h), 1);
    assert_eq!(status(&h), "macro @b: 1 steps");
    assert_eq!(h.app.sheets.len(), 1, "Q stops recording, doesn't pop");
    h.keys("@ b").await;
    assert_eq!(row(&h), 2);
    h.keys("@ @").await;
    assert_eq!(row(&h), 3, "@@ replays the last macro");
    h.keys("@ c").await;
    assert_eq!(status(&h), "register c holds no macro");
    // a ranged step replays on the cursor row, not on the selection
    h.keys("g g Q d d d Q").await;
    assert_eq!(h.app.vim.macros[&'d'], [":.,.+0 cut-row"]);
    h.keys("s s k").await; // ids 2, 3 selected, cursor on 3
    h.keys("@ d").await;
    let ids = csv_text(h.app.sheets.active(), b',').replace('\n', " ");
    assert_eq!(ids, "id 2 4 5 6 ", "@d cuts the cursor row only");
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);
}

/// A macro over a visual range replays from the cursor, not on the rows it
/// was recorded on (vim records the keys).
#[tokio::test(flavor = "multi_thread")]
async fn vim_macro_over_a_visual_range_is_relative() {
    let mut h = csv(b"id\n1\n2\n3\n4\n5\n6\n7\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    let ids = |h: &Harness| csv_text(h.app.sheets.active(), b',').replace('\n', " ");
    h.keys("j Q a V j d Q").await;
    assert_eq!(ids(&h), "id 1 4 5 6 7 ", "rows 2 and 3 cut");
    assert_eq!(h.app.vim.macros[&'a'], ["cursor_down", ":.-1,.+0 cut-row"]);
    h.keys("j @ a").await;
    assert_eq!(ids(&h), "id 1 4 5 ", "replayed from the cursor (row 6): 6 and 7");
}

/// S-26 B: a typed ranged command is what `.` (`:repeat-last`) repeats.
#[tokio::test(flavor = "multi_thread")]
async fn dot_repeats_a_typed_range() {
    let mut h = csv(b"id\n1\n2\n3\n4\n").await;
    h.ex(".,.+1 d").await;
    h.ex("repeat-last").await;
    assert_eq!(csv_text(h.app.sheets.active(), b','), "id\n");
}

/// S-26 D3: vim operators — `dd`, counts (`2dj` = 3 rows), `dG`, `.`
/// repeats, `yic` copies the column's cells, `ciw`-style `cir` sets a row,
/// `div` takes the run of equal values; a non-motion cancels.
#[tokio::test(flavor = "multi_thread")]
async fn vim_operators_motions_and_text_objects() {
    let mut h = csv(b"id,g\n1,a\n2,a\n3,b\n4,b\n5,b\n6,c\n7,c\n8,d\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    let ids = |h: &Harness| {
        let t = csv_text(h.app.sheets.active(), b',');
        t.lines()
            .skip(1)
            .map(|l| l.split(',').next().unwrap().to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    h.keys("y i c").await;
    let r = h.app.registers.unnamed.clone().unwrap();
    assert_eq!((r.kind, r.df.height()), (RegisterKind::Cells, 8), "yic: the column");
    h.keys("d d").await;
    assert_eq!(ids(&h), "2 3 4 5 6 7 8", "{}", h.screen());
    assert_eq!(h.app.registers.unnamed.as_ref().unwrap().df.height(), 1, "dd cuts");
    h.keys(".").await;
    assert_eq!(ids(&h), "3 4 5 6 7 8", ". repeats dd");
    h.keys("2 d j").await;
    assert_eq!(ids(&h), "6 7 8", "2dj: three rows");
    h.keys("j d G").await;
    assert_eq!(ids(&h), "6", "dG: to the end");
    h.keys("U U U U").await; // vim profile: U undoes, as the default keys
    assert_eq!(ids(&h), "1 2 3 4 5 6 7 8");
    h.keys("j j l d i v").await; // g = b on rows 3–5
    let t = csv_text(h.app.sheets.active(), b',');
    assert!(t.contains("3,\n4,\n5,\n"), "div empties the run: {t}");
    h.keys("c i r").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "'<,'> setcol ");
    h.type_("z").await;
    assert!(csv_text(h.app.sheets.active(), b',').contains("3,z\n4,\n"), "{}", h.screen());
    h.keys("d x").await;
    assert!(status(&h).starts_with("d needs a motion"), "{}", status(&h));
    h.keys("d <Esc> j").await;
    assert!(h.app.vim.operator.is_none());
}
/// A vim operator count past `usize` saturates: `d<huge>d` cuts to the end.
#[tokio::test(flavor = "multi_thread")]
async fn vim_huge_operator_count_saturates() {
    let mut h = csv(b"id\n1\n2\n3\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    let huge = vec!["9"; 20].join(" ");
    h.keys(&format!("j d {huge} d")).await;
    assert_eq!(csv_text(h.app.sheets.active(), b','), "id\n1\n", "{}", h.screen());
}

/// S-36 E: `gm` lists macros; `d` and `e` only mark (still bound, file as
/// it was), `q` asks first, `z<C-s>` commits: unbound, rebound, file lines
/// changed and a hand-written line kept.
#[tokio::test(flavor = "multi_thread")]
async fn macros_sheet_marks_then_commits() {
    let path = crate::plugins::macros_path().unwrap();
    let _ = std::fs::remove_file(&path);
    let mut h = Harness::new(30).await;
    h.prompt("m l l F q m", "<F5>").await;
    h.prompt("m l m", "<F6>").await;
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.insert_str(0, "-- by hand\n");
    std::fs::write(&path, &text).unwrap();
    // one from init.lua: listed, read-only
    h.app.keymap.append(
        Layer::Sheet,
        Chord {
            on: vec!["<F8>".parse().unwrap()],
            run: vec![Action::Macro(vec![Action::GotoTop])],
            desc: "mine".into(),
        },
    );
    h.keys("g m").await;
    assert!(title(&h).contains("macros"), "{}", title(&h));
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 3, "{}", h.screen());
    assert!(h.screen().contains("<F5>      3          cursor_right macros.lua"), "{}", h.screen());
    h.keys("d").await; // <F5>
    assert!(h.screen().contains("delete"), "{}", h.screen());
    h.prompt("j e <C-u>", "<F7>").await;
    assert!(h.screen().contains("bind <F7>"), "{}", h.screen());
    h.keys("j d").await;
    assert!(status(&h).contains("init.lua"), "{}", status(&h));
    // nothing changed yet
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    let bound = |h: &Harness, k: &str| {
        let on: Vec<Key> = vec![k.parse().unwrap()];
        h.app.keymap.chords(Layer::Sheet).iter().any(|c| c.on == on)
    };
    assert!(bound(&h, "<F5>") && !bound(&h, "<F7>"));
    h.keys("q").await;
    assert!(status(&h).contains("discard 2"), "{}", status(&h));
    h.keys("n").await;
    assert!(title(&h).contains("macros"), "{}", title(&h));
    // Enter: the macro's steps
    h.keys("g g <CR>").await;
    assert!(h.screen().contains("open_freq_table"), "{}", h.screen());
    h.keys("q z <C-s>").await;
    assert_eq!(status(&h), "macros: 2 committed");
    assert!(!bound(&h, "<F5>") && bound(&h, "<F7>") && !bound(&h, "<F6>"));
    let now = std::fs::read_to_string(&path).unwrap();
    assert!(now.starts_with("-- by hand\n"), "{now}");
    assert!(!now.contains("<F5>") && !now.contains("<F6>") && now.contains("<F7>"), "{now}");
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 2, "{}", h.screen());
    h.keys("q").await; // nothing pending: no question
    assert!(!title(&h).contains("macros"), "{}", title(&h));
    h.keys("g h <F7>").await; // the rebound macro still runs
    assert!(title(&h).contains(" 2/4"), "{}", title(&h));
}

/// S-64 CUJ 4: in the vim profile `q` goes back, as in the default keys,
/// less and lazygit.
#[tokio::test(flavor = "multi_thread")]
async fn vim_q_goes_back() {
    let mut h = csv(b"id,g\n1,a\n2,b\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    h.keys("l F").await;
    assert_eq!(h.app.sheets.len(), 2);
    h.keys("q").await;
    assert_eq!(h.app.sheets.len(), 1, "q pops the frequency sheet");
    assert!(h.app.recording.is_none());
}

/// `[` and `]` add to the sort in the vim profile; a second press keeps the
/// column and its place, on the columns sheet too.
#[tokio::test(flavor = "multi_thread")]
async fn sort_keys_add_to_the_sort() {
    let mut h = csv(b"b,a\n2,1\n1,2\n1,1\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    h.keys("[ l ] ]").await;
    assert_eq!(csv_text(h.app.sheets.active(), b','), "b,a\n1,2\n1,1\n2,1\n");
    h.keys("h ]").await;
    assert_eq!(csv_text(h.app.sheets.active(), b','), "b,a\n2,1\n1,2\n1,1\n");
    h.keys("C [ q").await;
    let t = csv_text(h.app.sheets.active(), b',');
    assert!(t.starts_with("a,b\n"), "{t}");
}

/// A ranged command's row ids name rows of the read that found them: a
/// reload that lands first renumbers them, so the command must not run.
#[tokio::test(flavor = "multi_thread")]
async fn ex_range_landing_after_a_reload_is_refused() {
    let mut h = csv(b"id\n1\n2\n3\n").await;
    let ranged = Action::ExCommand("1 d".into());
    h.app.dispatch(ranged.clone());
    h.app.sheets.active_mut().invalidate(crate::sheet::Reason::Plan);
    h.app.spawn_materialize();
    h.pump().await;
    assert_eq!(status(&h), "range: the rows changed meanwhile; run it again");
    assert_eq!(csv_text(h.app.sheets.active(), b','), "id\n1\n2\n3\n");
    h.ex("1 d").await;
    assert_eq!(csv_text(h.app.sheets.active(), b','), "id\n2\n3\n");
}

/// A commit reads the table again: a range job from before it must not take
/// the new rows for the ones it read.
#[tokio::test(flavor = "multi_thread")]
async fn ex_range_landing_after_a_commit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("c.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (k TEXT PRIMARY KEY, n INTEGER); \
         INSERT INTO t VALUES ('a', 1), ('b', 2), ('c', 3);",
    )
    .unwrap();
    let loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    let mut h = Harness::with_source(loaded, tempfile::NamedTempFile::new().unwrap()).await;
    let read_at = h.app.sheets.active().count_gen();
    h.keys("l e").await;
    h.type_("0").await;
    h.keys("z <C-s> y").await;
    h.pump().await;
    assert!(status(&h).starts_with("committed 1 changed"), "{}", status(&h));
    assert!(h.app.sheets.active().count_gen() > read_at, "the counter never repeats");
    // the job started before the edit lands now
    h.app.spawn_job("range", move || {
        Ok(JobDone::Ranged { rids: vec![0], cmd: "d".into(), read_at })
    });
    h.pump().await;
    assert_eq!(status(&h), "range: the rows changed meanwhile; run it again");
    assert_eq!(h.app.sheets.active().row_count(), Some(3));
}

/// A ranged edit that waits for its sheet's copy, with `queued` behind it.
async fn range_waiting_for_a_copy(queued: Action) -> Harness {
    let mut h = Harness::new(2000).await;
    h.ex("melt amt index=id").await; // more rows than a window: the copy is a job
    h.app.run_on_rows(vec![0, 1], "d");
    assert!(h.app.copy_wait.is_some(), "the copy job runs");
    h.app.dispatch(queued);
    h
}

/// The sheet changed while its copy was made: neither the range nor the
/// actions sent after it run, as they count on the range.
#[tokio::test(flavor = "multi_thread")]
async fn ex_range_whose_sheet_changes_during_the_copy_is_refused() {
    let mut h = range_waiting_for_a_copy(Action::DeleteRow).await;
    let melt = h.app.sheets.active().id;
    h.app.sheets.active_mut().invalidate(crate::sheet::Reason::Plan);
    h.app.spawn_materialize();
    h.pump().await;
    assert_eq!(
        status(&h),
        "range: the rows or the active sheet changed meanwhile; 2 action(s) dropped"
    );
    let s = h.app.sheets.find_by_id(melt).unwrap();
    assert_eq!(csv_text(s, b',').lines().count(), 2001, "nothing deleted");
}

/// Another sheet opened while the copy was made: the range's rows are not its.
#[tokio::test(flavor = "multi_thread")]
async fn ex_range_does_not_run_on_a_sheet_opened_during_the_copy() {
    let mut h = range_waiting_for_a_copy(Action::DeleteRow).await;
    let melt = h.app.sheets.active().id;
    let first = h.app.sheets.iter().find(|s| s.id != melt).unwrap().id;
    assert!(h.app.sheets.switch_to(first));
    h.app.spawn_materialize();
    h.pump().await;
    assert_eq!(
        status(&h),
        "range: the rows or the active sheet changed meanwhile; 2 action(s) dropped"
    );
    for s in h.app.sheets.iter() {
        assert_eq!(csv_text(s, b',').lines().count(), 2001, "{}", s.name);
    }
}

/// The same with no range: a key that waits for the copy is not for the
/// sheet that another job opened meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_waiting_for_a_copy_does_not_run_on_another_sheet() {
    let mut h = Harness::new(2000).await;
    h.ex("melt amt index=id").await; // more rows than a window: the copy is a job
    let melt = h.app.sheets.active().id;
    let first = h.app.sheets.iter().find(|s| s.id != melt).unwrap().id;
    h.app.dispatch(Action::DeleteRow);
    assert!(h.app.copy_wait.is_some(), "the copy job runs");
    assert!(h.app.sheets.switch_to(first));
    h.app.spawn_materialize();
    h.pump().await;
    assert_eq!(status(&h), "the active sheet changed meanwhile; 1 action(s) dropped");
    for s in h.app.sheets.iter() {
        assert_eq!(csv_text(s, b',').lines().count(), 2001, "{}", s.name);
    }
}

/// A command that fails on a range shows its own error, and the next macro
/// runs all its steps.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_range_does_not_stop_the_next_macro() {
    let mut h = csv(b"k,n\na,2\nb,1\n").await;
    h.ex("1,2 sort nosuch").await;
    assert_eq!(status(&h), "no column: nosuch");
    h.app.run_macro(vec![Action::DupSheet, Action::DupSheet]);
    h.pump().await;
    assert_eq!(h.app.sheets.len(), 3, "{}", status(&h));
}

/// The prompt is open when the range's job lands: the failure does not mark
/// the message of the command typed there.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_range_does_not_mark_a_later_message() {
    let mut h = csv(b"k,n\na,2\nb,1\n").await;
    for c in ":1,2 sort nosuch".chars() {
        h.app.on_key(Key::from(KeyCode::Char(c)));
    }
    h.app.on_key(Key::from(KeyCode::Enter));
    h.app.on_key(Key::from(KeyCode::Char(':')));
    assert_eq!(h.app.errors, 0, "the job has not landed");
    h.pump().await;
    assert_eq!(h.app.errors, 1, "it landed under the prompt");
    h.type_("g/a/").await;
    assert_eq!(status(&h), "selected 1 rows");
}

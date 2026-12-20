use super::*;
use crate::reader::{self, SourceKind};
use crate::sheet::Sheet;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::io::Write;

#[test]
fn floats_show_15_significant_digits() {
    assert_eq!(float_text(0.1 + 0.2), "0.3");
    assert_eq!(float_text(22827.670000000002), "22827.67");
    assert_eq!(float_text(1.00000001), "1.00000001");
    assert_eq!(float_text(123456789.125), "123456789.125");
    assert_eq!(float_text(1e300), "1e300");
    assert_eq!(float_text(f64::NAN), "NaN");
}

#[test]
fn data_bar_eighths_and_scale_endpoints() {
    // all positive: from the left edge, lo empty, hi full
    assert_eq!(bar_span(0.0, 0.0, 10.0, 4), (0, 0, false));
    assert_eq!(bar_span(5.0, 0.0, 10.0, 4), (0, 16, false));
    assert_eq!(bar_span(10.0, 0.0, 10.0, 4), (0, 32, false));
    assert_eq!(bar_span(5.0, 0.0, 10.0, 3), (0, 12, false));
    // both signs: from 0, a negative value to its left
    assert_eq!(bar_span(-5.0, -10.0, 10.0, 4), (8, 16, true));
    assert_eq!(bar_span(10.0, -10.0, 10.0, 4), (16, 32, false));
    assert_eq!(bar_span(0.0, -10.0, 10.0, 4), (16, 16, false));
    // 0 at 3/8 of a 3-cell bar moves to the cell edge at 1 cell; lengths stay
    assert_eq!(bar_span(0.0, -3.0, 5.0, 3), (8, 8, false));
    assert_eq!(bar_span(5.0, -3.0, 5.0, 3), (8, 23, false));
    // all negative: the mirror, from the right edge
    assert_eq!(bar_span(-10.0, -10.0, 0.0, 4), (0, 32, true));
    assert_eq!(bar_span(0.0, -10.0, 0.0, 4), (32, 32, true));
    assert_eq!((left_eighths(4), right_eighths(4), right_eighths(1)), ('▌', '▐', '▕'));
    let (a, b) = (Color::Rgb(0, 0, 0), Color::Rgb(200, 100, 50));
    assert_eq!(lerp(a, b, 0.0), a);
    assert_eq!(lerp(a, b, 1.0), b);
    assert_eq!(lerp(a, b, 0.5), Color::Rgb(100, 50, 25));
    assert_eq!(lerp(Color::Red, b, 0.0), Color::Rgb(205, 0, 0));
}

#[test]
fn renders_header_and_cells() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(tmp, "name,n\nalice,1\nbob,2\ncarol,3").unwrap();
    tmp.flush().unwrap();
    let loaded = reader::open(tmp.path().as_os_str(), Some(SourceKind::Csv)).unwrap();
    let mut sheet = Sheet::from_source(0, loaded);
    sheet.set_window(sheet.plan.clone().collect().unwrap());

    let backend = TestBackend::new(60, 6);
    let mut term = Terminal::new(backend).unwrap();
    let theme = Theme::dark();
    term.draw(|f| {
        f.render_widget(
            SheetWidget {
                sheet: &sheet,
                theme: &theme,
                render: None,
                noted: None,
                no_color: false,
                visual: None,
            },
            f.area(),
        )
    })
    .unwrap();

    let buf = term.backend().buffer();
    let dump: String = (0..buf.area().height)
        .map(|y| {
            (0..buf.area().width)
                .map(|x| buf.cell((x, y)).map(|c| c.symbol().to_string()).unwrap_or_default())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(dump.contains("name"), "header absent: {dump}");
    assert!(dump.contains("alice"));
    assert!(dump.contains("bob"));
    // dtype badge rendered
    assert!(dump.contains("str"), "str badge absent: {dump}");
    // numbers sit right, under a right-aligned header
    let lines: Vec<&str> = dump.lines().collect();
    let end = |line: &str, text: &str| line.find(text).map(|i| i + text.len());
    assert_eq!(end(lines[1], "1"), end(lines[2], "2"), "{dump}");
    assert!(dump.contains("i"), "int badge absent: {dump}");
}

#[test]
fn plot_ticks_are_round_and_at_least_two() {
    use super::chart::ticks;
    assert_eq!(ticks(0.0, 10.0, 5), [0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
    assert_eq!(ticks(1.5, 450.0, 2), [200.0, 400.0]);
    assert_eq!(ticks(-3.0, 3.0, 3), [-2.0, 0.0, 2.0]);
    assert!(ticks(1.0, 1.0, 3).is_empty());
}

/// S-68: words wrap at spaces, a long word is cut, `↵` breaks the line, and
/// past `max` lines the rest joins the last one.
#[test]
fn wrap_cell_wraps_words_and_breaks() {
    assert_eq!(wrap_cell("alpha beta gamma", 11, 4), ["alpha beta", "gamma"]);
    assert_eq!(wrap_cell("abcdefgh", 3, 4), ["abc", "def", "gh"]);
    assert_eq!(wrap_cell("one↵two↵three", 10, 4), ["one", "two", "three"]);
    assert_eq!(wrap_cell("one↵two↵three", 10, 2), ["one", "two three"]);
    assert_eq!(wrap_cell("日本語", 3, 4), ["日", "本", "語"]);
    assert_eq!(wrap_cell("x", 0, 4), ["x"]);
    assert_eq!(wrap_cell("", 5, 4), [""]);
}

/// S-68: the lines of a tall cursor row map to it; rows below shift up.
#[test]
fn row_at_maps_lines_past_a_tall_cursor_row() {
    let mut v = View::default();
    (v.row_offset, v.row_cursor, v.row_height) = (10, 12, 3);
    let rows: Vec<usize> = (0..7).map(|dy| row_at(&v, true, 20, dy)).collect();
    assert_eq!(rows, [10, 11, 12, 12, 12, 13, 14]);
    assert_eq!(body_rows(&v, true, 20), 18);
    v.row_height = 50; // at most the table
    assert_eq!((cursor_lines(&v, 20), body_rows(&v, true, 20)), (20, 1));
}

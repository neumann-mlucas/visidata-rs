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
    assert_eq!(bar_cells(0.0, 4), (0, None));
    assert_eq!(bar_cells(0.5, 4), (2, None));
    assert_eq!(bar_cells(1.0, 4), (4, None));
    assert_eq!(bar_cells(0.5, 3), (1, Some('▌')));
    assert_eq!(bar_cells(1.0 / 24.0, 3), (0, Some('▏')));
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

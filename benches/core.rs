//! Hot paths of the library: open, plan and collect, render, parse, export.
//! Run with `just bench`; compare two runs with `--save-baseline` / `--baseline`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::io::Write;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;
use visidata_rs::action::Action;
use visidata_rs::keymap::{Keymap, Layer};
use visidata_rs::reader::{self, SourceKind};
use visidata_rs::sheet::{Sheet, SortKey, SortOrder};
use visidata_rs::theme::Theme;
use visidata_rs::widget::{SheetWidget, refresh_widths};
use visidata_rs::{exline, export, session};

const ROWS: usize = 100_000;

/// A `rows`-row CSV: id,name,grp,amt,day.
fn csv_file(rows: usize) -> tempfile::NamedTempFile {
    let mut t = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    writeln!(t, "id,name,grp,amt,day").unwrap();
    for i in 1..=rows {
        let day = 1 + i % 28;
        writeln!(
            t,
            "{i},name_{i},g{},{},2024-03-{day:02}",
            i % 7,
            i as f64 * 1.5
        )
        .unwrap();
    }
    t.flush().unwrap();
    t
}

fn open_sheet(path: &Path) -> Sheet {
    Sheet::from_source(
        0,
        reader::open(path.as_os_str(), Some(SourceKind::Csv)).unwrap(),
    )
}

/// A sheet with a derived column, a filter and a sort.
fn shaped(path: &Path) -> Sheet {
    let mut s = open_sheet(path);
    s.derive("amt2", "amt * 2").unwrap();
    s.set_filter_expr(Some("grp <> 'g3'")).unwrap();
    s.view.sort.push(SortKey {
        column: "amt".into(),
        order: SortOrder::Desc,
    });
    s
}

fn bench_open(c: &mut Criterion) {
    let t = csv_file(ROWS);
    c.bench_function("open_csv_collect_window", |b| {
        b.iter(|| black_box(open_sheet(t.path()).window_plan().collect().unwrap()))
    });
    let bytes = std::fs::read(t.path()).unwrap();
    c.bench_function("parse_chunk_csv", |b| {
        b.iter(|| {
            black_box(reader::parse_chunk(SourceKind::Csv, bytes.clone(), None, true).unwrap())
        })
    });
}

fn bench_plan(c: &mut Criterion) {
    let t = csv_file(ROWS);
    let s = shaped(t.path());
    c.bench_function("window_sort_filter_derive", |b| {
        b.iter(|| black_box(s.window_plan().collect().unwrap()))
    });
    c.bench_function("count_plan", |b| {
        b.iter(|| black_box(s.count_plan().collect().unwrap()))
    });
    c.bench_function("build_plan_only", |b| b.iter(|| black_box(s.window_plan())));
}

fn bench_render(c: &mut Criterion) {
    let t = csv_file(2_000);
    let theme = Theme::default();
    let mut s = shaped(t.path());
    let df = s.window_plan().collect().unwrap();
    s.set_window(df);
    refresh_widths(&mut s, None, &theme);
    let area = Rect::new(0, 0, 200, 60);
    c.bench_function("render_sheet_200x60", |b| {
        b.iter(|| {
            let mut buf = Buffer::empty(area);
            SheetWidget {
                sheet: &s,
                theme: &theme,
                render: None,
                noted: None,
                no_color: false,
                visual: None,
            }
            .render(area, &mut buf);
            black_box(buf)
        })
    });
    c.bench_function("refresh_widths", |b| {
        b.iter(|| {
            refresh_widths(&mut s, None, &theme);
        })
    });
}

const EX_LINES: &[&str] = &[
    "select-all",
    "sort amt desc",
    "filter-expr amt > 10",
    "derive amt2 = amt * 2",
    "s/foo/bar/g",
    "set header 2",
    "hide name",
    "order id grp",
    "precision 3",
    "fmtstr %.2f",
    "addcol extra",
    "width 12",
    "note hello there",
    "capture (\\d+)-(\\d+)",
    "1,5d",
];

fn bench_parse(c: &mut Criterion) {
    c.bench_function("exline_parse", |b| {
        b.iter(|| {
            for l in EX_LINES {
                let _ = black_box(exline::parse(l));
            }
        })
    });
    c.bench_function("action_to_ex_named", |b| {
        b.iter(|| {
            for (_, a) in Action::NAMED {
                black_box(a.to_ex());
            }
        })
    });
    c.bench_function("keymap_defaults", |b| {
        b.iter(|| black_box(Keymap::defaults()))
    });
    let km = Keymap::defaults();
    let keys: Vec<_> = ["j", "g", "z", "<C-d>", "q", "s", "Y"]
        .iter()
        .map(|k| k.parse().unwrap())
        .collect();
    let g = "g".parse().unwrap();
    c.bench_function("keymap_resolve", |b| {
        b.iter(|| {
            for k in &keys {
                black_box(km.resolve(Layer::Sheet, &[], *k));
                black_box(km.resolve(Layer::Sheet, std::slice::from_ref(&g), *k));
            }
        })
    });
}

fn bench_export(c: &mut Criterion) {
    let t = csv_file(100);
    let s = shaped(t.path());
    c.bench_function("export_python", |b| {
        b.iter(|| black_box(export::to_python(&s).unwrap()))
    });
    c.bench_function("export_sql", |b| {
        b.iter(|| black_box(export::to_sql(&s).unwrap()))
    });
    c.bench_function("session_script", |b| {
        b.iter(|| black_box(session::script(std::iter::once(&s), None)))
    });
}

criterion_group!(
    benches,
    bench_open,
    bench_plan,
    bench_render,
    bench_parse,
    bench_export
);
criterion_main!(benches);

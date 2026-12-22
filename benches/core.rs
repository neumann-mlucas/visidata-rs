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

/// A `rows`-row CSV: id,name,grp,amt,day, each name `<name><id>`.
fn csv_file(rows: usize, name: &str) -> tempfile::NamedTempFile {
    let mut t = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    writeln!(t, "id,name,grp,amt,day").unwrap();
    for i in 1..=rows {
        let day = 1 + i % 28;
        writeln!(t, "{i},{name}{i},g{},{},2024-03-{day:02}", i % 7, i as f64 * 1.5).unwrap();
    }
    t.flush().unwrap();
    t
}

fn open_sheet(path: &Path) -> Sheet {
    Sheet::from_source(0, reader::open(path.as_os_str(), Some(SourceKind::Csv)).unwrap())
}

/// A sheet with a derived column, a filter and a sort.
fn shaped(path: &Path) -> Sheet {
    let mut s = open_sheet(path);
    s.derive("amt2", "amt * 2").unwrap();
    s.set_filter_expr(Some("grp <> 'g3'")).unwrap();
    s.view.sort.push(SortKey { column: "amt".into(), order: SortOrder::Desc });
    s
}

fn bench_open(c: &mut Criterion) {
    let t = csv_file(ROWS, "name_");
    c.bench_function("open_csv_collect_window", |b| {
        b.iter(|| black_box(open_sheet(t.path()).window_plan().collect().unwrap()))
    });
    let bytes = std::fs::read(t.path()).unwrap();
    // one `:tail` poll: every row but the first as new lines
    let opts = reader::ReadOpts::default();
    let ends: Vec<usize> = (bytes.iter().enumerate().filter(|(_, b)| **b == b'\n'))
        .map(|(i, _)| i + 1)
        .take(2)
        .collect();
    let first = reader::read_lines(SourceKind::Csv, &bytes[..ends[1]], &opts).unwrap();
    let more = &bytes[ends[1]..];
    c.bench_function("tail_poll_csv", |b| {
        b.iter(|| black_box(reader::read_more_lines(SourceKind::Csv, &first, more, &opts).unwrap()))
    });
    // The 1M-row CSV of the app benches: the open is mostly type inference
    // over the whole file. 10 samples: one takes seconds.
    let dir = std::env::var_os("VDRS_BENCH_DATA")
        .expect("set VDRS_BENCH_DATA, or run the benches with `just bench`");
    let big = Path::new(&dir).join("bench.csv");
    assert!(big.exists(), "{} is missing: run `just bench-data`", big.display());
    let mut g = c.benchmark_group("open_csv_1m_infer");
    g.sample_size(10);
    g.bench_function("open_csv_1m_infer", |b| {
        b.iter(|| black_box(reader::open(big.as_os_str(), Some(SourceKind::Csv)).unwrap()))
    });
    g.finish();
}

/// The [`csv_file`] table as JSON Lines.
fn jsonl_file(rows: usize) -> tempfile::NamedTempFile {
    let mut t = tempfile::Builder::new().suffix(".jsonl").tempfile().unwrap();
    for i in 1..=rows {
        let (day, amt) = (1 + i % 28, i as f64 * 1.5);
        let grp = i % 7;
        writeln!(
            t,
            r#"{{"id":{i},"name":"name_{i}","grp":"g{grp}","amt":{amt},"day":"2024-03-{day:02}"}}"#
        )
        .unwrap();
    }
    t.flush().unwrap();
    t
}

/// A GeoJSON `FeatureCollection` of `n` features, each `geometry(i)`.
fn geojson_file(n: usize, geometry: impl Fn(usize) -> String) -> tempfile::NamedTempFile {
    let mut t = tempfile::Builder::new().suffix(".geojson").tempfile().unwrap();
    write!(t, r#"{{"type":"FeatureCollection","features":["#).unwrap();
    for i in 0..n {
        let sep = if i > 0 { "," } else { "" };
        let g = geometry(i);
        write!(
            t,
            r#"{sep}{{"type":"Feature","geometry":{g},"properties":{{"i":{i},"name":"f{i}"}}}}"#
        )
        .unwrap();
    }
    writeln!(t, "]}}").unwrap();
    t.flush().unwrap();
    t
}

/// S-96: JSON Lines and GeoJSON opens. GeoJSON reads whole: 100,000 points,
/// and 1,000 polygons of 1,000 vertices; the map parses their shapes.
fn bench_formats(c: &mut Criterion) {
    let open = |p: &Path| Sheet::from_source(0, reader::open(p.as_os_str(), None).unwrap());
    let t = jsonl_file(ROWS);
    c.bench_function("open_jsonl_collect_window", |b| {
        b.iter(|| black_box(open(t.path()).window_plan().collect().unwrap()))
    });
    let points = geojson_file(ROWS, |i| {
        let (x, y) = ((i % 360) as f64 - 180.0, (i % 180) as f64 - 90.0);
        format!(r#"{{"type":"Point","coordinates":[{x},{y}]}}"#)
    });
    // built on first use: criterion runs every group's setup, even for
    // `--list` or another bench, and this setup alone took 640 MB (2026-12-20)
    let polygons = std::cell::LazyCell::new(|| {
        geojson_file(1_000, |i| {
            let (cx, cy) = ((i % 36) as f64 * 10.0 - 175.0, (i / 36) as f64 * 6.0 - 80.0);
            let ring: Vec<String> = (0..1_000)
                .map(|k| {
                    let a = std::f64::consts::TAU * k as f64 / 999.0;
                    format!("[{:.5},{:.5}]", cx + 2.0 * a.cos(), cy + 2.0 * a.sin())
                })
                .collect();
            format!(r#"{{"type":"Polygon","coordinates":[[{}]]}}"#, ring.join(","))
        })
    });
    let mut g = c.benchmark_group("geojson");
    g.sample_size(10);
    g.bench_function("open_geojson_points", |b| {
        b.iter(|| black_box(open(points.path()).window_plan().collect().unwrap()))
    });
    g.bench_function("open_geojson_polygons", |b| {
        b.iter(|| black_box(open(polygons.path()).window_plan().collect().unwrap()))
    });
    let s = std::cell::LazyCell::new(|| open(polygons.path()));
    g.bench_function("map_geojson_polygons", |b| {
        b.iter(|| {
            black_box(Sheet::shapes_from(&s, 1, "geometry", None, None, &[], [200, 80]).unwrap())
        })
    });
    g.finish();
}

fn bench_plan(c: &mut Criterion) {
    let t = csv_file(ROWS, "name_");
    let s = shaped(t.path());
    c.bench_function("window_sort_filter_derive", |b| {
        b.iter(|| black_box(s.window_plan().collect().unwrap()))
    });
    c.bench_function("count_plan", |b| b.iter(|| black_box(s.count_plan().collect().unwrap())));
    c.bench_function("build_plan_only", |b| b.iter(|| black_box(s.window_plan())));
}

/// The shaped sheet of a 2k-row CSV with names `<name><id>`, its window up,
/// and the CSV it reads.
fn rendered(name: &str, theme: &Theme) -> (Sheet, tempfile::NamedTempFile) {
    let t = csv_file(2_000, name);
    let mut s = shaped(t.path());
    let df = s.window_plan().collect().unwrap();
    s.set_window(df);
    refresh_widths(&mut s, None, theme);
    (s, t)
}

/// Draw `s` into a 200x60 buffer.
fn bench_draw(c: &mut Criterion, id: &str, s: &Sheet, theme: &Theme) {
    let area = Rect::new(0, 0, 200, 60);
    c.bench_function(id, |b| {
        b.iter(|| {
            let mut buf = Buffer::empty(area);
            SheetWidget {
                sheet: s,
                theme,
                render: None,
                noted: None,
                no_color: false,
                visual: None,
            }
            .render(area, &mut buf);
            black_box(buf)
        })
    });
}

fn bench_render(c: &mut Criterion) {
    let theme = Theme::default();
    let (mut s, _t) = rendered("name_", &theme);
    bench_draw(c, "render_sheet_200x60", &s, &theme);
    // Wide (CJK) and combining characters: not the ASCII fast path.
    let (u, _u) = rendered("名前_cafe\u{301}_", &theme);
    bench_draw(c, "render_sheet_unicode_200x60", &u, &theme);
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
    c.bench_function("keymap_defaults", |b| b.iter(|| black_box(Keymap::defaults())));
    let km = Keymap::defaults();
    let keys: Vec<_> =
        ["j", "g", "z", "<C-d>", "q", "s", "Y"].iter().map(|k| k.parse().unwrap()).collect();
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
    let t = csv_file(100, "name_");
    let s = shaped(t.path());
    c.bench_function("export_python", |b| b.iter(|| black_box(export::to_python(&s).unwrap())));
    c.bench_function("export_sql", |b| b.iter(|| black_box(export::to_sql(&s).unwrap())));
    c.bench_function("session_script", |b| {
        b.iter(|| black_box(session::script(std::iter::once(&s), None)))
    });
}

criterion_group!(
    benches,
    bench_open,
    bench_formats,
    bench_plan,
    bench_render,
    bench_parse,
    bench_export
);
criterion_main!(benches);

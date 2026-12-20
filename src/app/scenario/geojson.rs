//! GeoJSON sheets (S-96): `.` `g.` draw the shapes; `:save x.geojson`.

use super::*;
use crate::sheet::{GEO_MAX, PlotStyle};

const FC: &str = r#"{"type": "FeatureCollection", "features": [
  {"type": "Feature", "id": 1, "geometry": {"type": "Point", "coordinates": [10, 10]},
   "properties": {"name": "spot", "kind": "a"}},
  {"type": "Feature", "id": 2, "geometry": {"type": "LineString", "coordinates": [[-20, -10], [20, 10]]},
   "properties": {"name": "road", "kind": "b"}},
  {"type": "Feature", "geometry": {"type": "Polygon", "coordinates": [[[30, 30], [40, 30], [40, 40], [30, 30]]]},
   "properties": {"name": "field", "kind": "a"}},
  {"type": "Feature", "geometry": null, "properties": {"name": "nowhere", "kind": "c"}}]}"#;

/// A Harness on `text` saved as `name` in a folder it keeps.
async fn file(name: &str, text: &str) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    let loaded = crate::reader::open(path.as_os_str(), None).unwrap();
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let mut h = Harness::with_source(loaded, tmp).await;
    h.dir = Some(dir);
    h
}

fn shapes(h: &Harness) -> usize {
    let p = h.app.sheets.active().state.plot.as_ref();
    p.and_then(|p| p.shapes.as_ref()).map_or(0, |s| s.shapes.len())
}

/// `.` maps the cursor row's geometry, labelled with the cursor column's
/// value; the geometry column starts hidden.
#[tokio::test(flavor = "multi_thread")]
async fn dot_maps_the_cursor_rows_shape() {
    let mut h = file("places.geojson", FC).await;
    assert!(!h.screen().contains("geometry"), "{}", h.screen());
    assert!(title(&h).contains("hidden 1"), "{}", title(&h));
    h.keys("j .").await;
    let s = h.app.sheets.active();
    assert!(matches!(&s.origin, Origin::Plot { style: PlotStyle::Shapes, .. }), "{}", s.name);
    assert_eq!(shapes(&h), 1);
    assert!(h.screen().contains("road"), "{}", h.screen());
}

/// `g.` maps every row with a geometry, coloured by the first key column;
/// `s` selects the rows whose shape has a point in the cursor box; `_` fits.
#[tokio::test(flavor = "multi_thread")]
async fn g_dot_maps_every_shape_and_selects_in_the_box() {
    let mut h = file("places.geojson", FC).await;
    h.keys("l !").await; // key: kind
    h.keys("l g .").await; // the key column moved first: `l` is on name
    assert_eq!(shapes(&h), 3, "{}", h.screen());
    let screen = h.screen();
    assert!(screen.contains("spot") && screen.contains("field"), "{screen}");
    assert!(screen.contains('a') && screen.contains('b'), "legend: {screen}");
    // the box around the polygon only
    let v = h.app.sheets.active_mut().state.plot.as_mut().unwrap();
    v.cursor = [29.0, 29.0, 12.0, 12.0];
    h.keys("s").await;
    h.keys("q").await;
    let sel = h.app.sheets.active().view.selected.len();
    assert_eq!(sel, 1);
    h.keys("g .").await;
    let v = h.app.sheets.active_mut().state.plot.as_mut().unwrap();
    let fit = (v.x, v.y);
    v.x = [0.0, 1.0];
    h.keys("_").await;
    let v = h.app.sheets.active().state.plot.as_ref().unwrap();
    assert_eq!((v.x, v.y), fit);
}

/// A map draws at most `GEO_MAX` shapes and names how many it leaves out.
#[tokio::test(flavor = "multi_thread")]
async fn g_dot_leaves_out_past_the_cap() {
    let n = GEO_MAX as usize + 3;
    let features: Vec<String> = (0..n)
        .map(|i| {
            let x = (i % 360) as f64 - 180.0;
            format!(r#"{{"type":"Feature","geometry":{{"type":"Point","coordinates":[{x},0]}},"properties":{{"i":{i}}}}}"#)
        })
        .collect();
    let text = format!(r#"{{"type":"FeatureCollection","features":[{}]}}"#, features.join(","));
    let mut h = file("many.geojson", &text).await;
    h.keys("g .").await;
    assert_eq!(shapes(&h), GEO_MAX as usize);
    assert!(
        h.app.sheets.active().name.contains("3 more not drawn"),
        "{}",
        h.app.sheets.active().name
    );
}

/// `:save x.geojson` writes the features back: open, save, open again
/// gives the same table.
#[tokio::test(flavor = "multi_thread")]
async fn save_geojson_round_trips() {
    let mut h = file("places.geojson", FC).await;
    let out = h.dir.as_ref().unwrap().path().join("out.geojson");
    h.ex(&format!("save {}", out.display())).await;
    let back = crate::reader::open(out.as_os_str(), None).unwrap();
    let src = h.app.sheets.active().source.geo.clone();
    assert_eq!(back.geo, src);
    let want = h.app.sheets.active().source.lazy.clone().collect().unwrap();
    assert_eq!(back.lazy.collect().unwrap(), want);
}

/// A sheet with `lon` and `lat` but no geometry saves points; one with
/// neither is refused.
#[tokio::test(flavor = "multi_thread")]
async fn save_geojson_from_lon_lat() {
    let mut h = csv(b"name,lon,lat\nx,1.5,2.5\n").await;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("p.geojson");
    h.ex(&format!("save {}", out.display())).await;
    let back = crate::reader::open(out.as_os_str(), None).unwrap().lazy.collect().unwrap();
    let names: Vec<&str> = back.get_column_names().iter().map(|c| c.as_str()).collect();
    assert_eq!(names, ["name", "geometry", "lon", "lat"], "{back}");
    let mut h = csv(b"a\n1\n").await;
    h.ex(&format!("save {}", dir.path().join("q.geojson").display())).await;
    assert!(status(&h).contains("needs a geometry column"), "{}", status(&h));
}

/// An edited `lon` or `lat` moves its Point: the save writes the new place,
/// not the geometry text the file had.
#[tokio::test(flavor = "multi_thread")]
async fn save_geojson_moves_an_edited_point() {
    let mut h = file("places.geojson", FC).await;
    h.ex("goto-rightmost").await;
    h.ex("edit 99").await;
    let out = h.dir.as_ref().unwrap().path().join("out.geojson");
    h.ex(&format!("save {}", out.display())).await;
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains(r#""coordinates":[10.0,99.0]"#), "{text}");
}

/// Geometry text that isn't a GeoJSON object fails the save and names the
/// row; it never becomes a null geometry or the `lon` `lat` point.
#[tokio::test(flavor = "multi_thread")]
async fn save_geojson_refuses_bad_geometry_text() {
    let mut h = file("places.geojson", FC).await;
    h.ex("unhide-all").await;
    h.ex("goto-leftmost").await;
    h.ex("cursor-right").await;
    h.ex("cursor-right").await;
    h.ex("edit not json").await;
    let out = h.dir.as_ref().unwrap().path().join("out.geojson");
    h.ex(&format!("save {}", out.display())).await;
    assert!(status(&h).contains("row 1: geometry isn't GeoJSON"), "{}", status(&h));
    assert!(!out.exists());
}

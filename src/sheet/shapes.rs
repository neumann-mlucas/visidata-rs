//! GeoJSON shapes on a map (S-96): `.` and `g.` on a GeoJSON sheet draw the
//! geometry of the cursor row or of every row, as VisiData's `GeoJSONMap`.
//! The geometries are parsed once, when the map opens; the frame draws them.

use super::plot::{group_column, map_bounds, unique_name};
use super::*;

/// Most features a map draws; it says how many more it leaves out.
pub const GEO_MAX: u32 = 10_000;

/// One feature: the parent row it came from, its group (an index into
/// [`PlotView::series`], 0 without groups), its label, and its lines (polygon rings too) and points.
pub struct Shape {
    pub rid: u64,
    pub group: usize,
    pub label: String,
    pub lines: Vec<Vec<(f64, f64)>>,
    pub points: Vec<(f64, f64)>,
    /// lon min, lat min, lon max, lat max
    pub bbox: [f64; 4],
}

/// The features a map draws, parsed once.
pub struct Shapes {
    pub shapes: Vec<Shape>,
    /// The view that shows every shape (`_`).
    pub fit: [[f64; 2]; 2],
    /// What drew them, to draw them again: one row, or every row.
    pub only: Option<u64>,
    /// The column whose value marks each shape.
    pub label: Option<String>,
}

impl Shape {
    /// Whether a vertex or point lies in the x and y ranges `area`.
    pub fn touches(&self, [[x0, x1], [y0, y1]]: [[f64; 2]; 2]) -> bool {
        let inside = |&(x, y): &(f64, f64)| x >= x0 && x <= x1 && y >= y0 && y <= y1;
        self.points.iter().any(inside) || self.lines.iter().flatten().any(inside)
    }
}

/// A position: `[lon, lat, …]`.
fn position(v: &serde_json::Value) -> Option<(f64, f64)> {
    let p = v.as_array()?;
    Some((p.first()?.as_f64()?, p.get(1)?.as_f64()?))
}

fn path(v: &serde_json::Value) -> Vec<(f64, f64)> {
    v.as_array().map(|a| a.iter().filter_map(position).collect()).unwrap_or_default()
}

/// A geometry's lines and points: a polygon gives each ring as a line.
fn parts(g: &serde_json::Value, lines: &mut Vec<Vec<(f64, f64)>>, points: &mut Vec<(f64, f64)>) {
    let c = &g["coordinates"];
    let each = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    match g["type"].as_str().unwrap_or_default() {
        "Point" => points.extend(position(c)),
        "MultiPoint" => points.extend(path(c)),
        "LineString" => lines.push(path(c)),
        "MultiLineString" | "Polygon" => lines.extend(each(c).iter().map(path)),
        "MultiPolygon" => lines.extend(each(c).iter().flat_map(each).map(|r| path(&r))),
        "GeometryCollection" => {
            for g in each(&g["geometries"]) {
                parts(&g, lines, points);
            }
        }
        _ => {}
    }
}

impl Sheet {
    /// `.` (`only`: the cursor row's id) or `g.` on a GeoJSON sheet: a map
    /// of the geometries in `geometry`, at most [`GEO_MAX`]. `label` names
    /// the column whose value marks each shape; `by` colours them, as `:map`.
    pub fn shapes_from(
        parent: &Sheet,
        id: SheetId,
        geometry: &str,
        only: Option<u64>,
        label: Option<&str>,
        by: &[String],
        dots: [u32; 2],
    ) -> Result<Self, String> {
        let e = |e: PolarsError| e.to_string();
        let mut keep = vec![geometry.to_string()];
        keep.extend(label.map(String::from));
        let mut lf = parent.view_plan_keeping(true, &keep);
        let schema = lf.collect_schema().map_err(e)?;
        if let Some(rid) = only {
            lf = lf.filter(col(ROW_ID).eq(lit(rid)));
        }
        let group = group_column(&schema, "map", by, &[geometry], &[])?;
        let mut cols = vec![col(ROW_ID), col(geometry).cast(DataType::String)];
        cols.extend(label.map(|l| col(l).alias("__label")));
        cols.extend(group);
        let total = match only {
            Some(_) => 1,
            None => {
                let n = lf.clone().select([len()]).collect().map_err(e)?;
                n.column("len").ok().and_then(|c| c.get(0).ok()?.extract::<u64>()).unwrap_or(0)
            }
        };
        let df = lf.select(cols).limit(GEO_MAX).collect().map_err(e)?;
        let rids = df.column(ROW_ID).map_err(e)?.u64().map_err(e)?.clone();
        let texts = df.column(geometry).map_err(e)?.str().map_err(e)?.clone();
        let group_of = |i: usize| match by.is_empty() {
            true => String::new(),
            false => df
                .column(&group_name(by))
                .ok()
                .and_then(|c| c.get(i).ok())
                .map_or_else(String::new, |v| any_text(&v)),
        };
        let label_of = |i: usize| {
            let v = df.column("__label").ok().and_then(|c| c.get(i).ok());
            v.filter(|v| !v.is_null()).map_or_else(String::new, |v| any_text(&v))
        };
        let mut shapes = Vec::new();
        let mut groups: Vec<(String, u64)> = Vec::new();
        let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for i in 0..df.height() {
            let Some(g) = texts.get(i).and_then(|t| serde_json::from_str(t).ok()) else { continue };
            let (mut lines, mut points) = (Vec::new(), Vec::new());
            parts(&g, &mut lines, &mut points);
            let mut bbox = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            for &(x, y) in points.iter().chain(lines.iter().flatten()) {
                bbox = [bbox[0].min(x), bbox[1].min(y), bbox[2].max(x), bbox[3].max(y)];
            }
            if bbox[0] > bbox[2] {
                continue; // no coordinates
            }
            bounds = [
                bounds[0].min(bbox[0]),
                bounds[1].min(bbox[1]),
                bounds[2].max(bbox[2]),
                bounds[3].max(bbox[3]),
            ];
            let name = group_of(i);
            let group = match groups.iter().position(|(n, _)| *n == name) {
                Some(at) => at,
                None => {
                    groups.push((name, 0));
                    groups.len() - 1
                }
            };
            groups[group].1 += 1;
            let rid = rids.get(i).unwrap_or_default();
            shapes.push(Shape { rid, group, label: label_of(i), lines, points, bbox });
        }
        if shapes.is_empty() {
            return Err(format!("map: {geometry} has no shapes"));
        }
        if bounds[0] < -180.0 || bounds[2] > 180.0 || bounds[1] < -90.0 || bounds[3] > 90.0 {
            return Err(format!("map: {geometry} is not longitude and latitude"));
        }
        // most features first: the palette's colours go to the biggest groups
        let mut order: Vec<usize> = (0..groups.len()).collect();
        order.sort_by(|&a, &b| groups[b].1.cmp(&groups[a].1).then(groups[a].0.cmp(&groups[b].0)));
        let mut rank = vec![0; groups.len()];
        for (r, &g) in order.iter().enumerate() {
            rank[g] = r;
        }
        // the groups past the last colour share one series
        let top = TOP_GROUPS as usize;
        for s in &mut shapes {
            s.group = rank[s.group].min(top);
        }
        let mut series: Vec<String> = match by.is_empty() {
            true => Vec::new(),
            false => order.iter().take(top).map(|&g| groups[g].0.clone()).collect(),
        };
        if groups.len() > top {
            series.push(unique_name("other".into(), |n| series.iter().any(|s| s == n)));
        }
        let (x, y) = map_bounds([bounds[0], bounds[2]], [bounds[1], bounds[3]], dots);
        let left_out = total.saturating_sub(u64::from(GEO_MAX));
        let mut name = format!("map({geometry}): {}", parent.name);
        if left_out > 0 {
            name.push_str(&format!(" ({left_out} more not drawn)"));
        }
        let origin = Origin::Plot {
            parent: parent.id,
            x: geometry.into(),
            ys: Vec::new(),
            by: by.to_vec(),
            top: TOP_GROUPS,
            style: PlotStyle::Shapes,
        };
        let mut s = Self::meta(id, name, df.drop(ROW_ID).map_err(e)?, origin);
        let shapes =
            Some(Arc::new(Shapes { shapes, fit: [x, y], only, label: label.map(String::from) }));
        s.state.plot = Some(PlotView { shapes, ..PlotView::new(x, y, series, parent) });
        Ok(s)
    }
}

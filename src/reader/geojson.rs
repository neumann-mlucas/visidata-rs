//! GeoJSON (RFC 7946, S-96), as VisiData's `geojson` loader: a row per
//! feature, a column per property, the geometry as hidden GeoJSON text.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use polars::prelude::*;
use serde_json::{Map, Value};

use super::OpenError;
use super::cells::{self, Cell};

/// Whether the first JSON value in `path` is a GeoJSON object: its `type`
/// is `FeatureCollection` or `Feature`. Reads that value only, so a JSON
/// Lines file costs one line.
// ponytail: a GeoJSON `.json` is parsed twice (here, then `read`); name
// it `.geojson` to skip this. Pass the value on if big files show it.
pub(super) fn sniff(path: &Path) -> io::Result<bool> {
    let file = io::BufReader::new(std::fs::File::open(path)?);
    let first = serde_json::Deserializer::from_reader(file).into_iter::<Value>().next();
    Ok(matches!(
        first.and_then(Result::ok).as_ref().and_then(|v| v.get("type")?.as_str()),
        Some("FeatureCollection" | "Feature")
    ))
}

/// The columns of a sheet that GeoJSON reads or writes besides the
/// properties. The reader names them; a property with the same name keeps it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeoColumns {
    /// Each feature's geometry as GeoJSON text.
    pub geometry: Option<String>,
    /// The feature's `id` (RFC 7946 §3.2).
    pub id: Option<String>,
    /// A `Point`'s longitude and latitude.
    pub lon_lat: Option<(String, String)>,
}

impl GeoColumns {
    /// A point per row from columns `lon` and `lat`: a sheet read from
    /// another format.
    pub fn points() -> Self {
        Self { lon_lat: Some(("lon".into(), "lat".into())), ..Default::default() }
    }
}

/// The features of `path` as a frame, and the columns the reader made.
/// The file holds one GeoJSON object, or several one after another (one per
/// line, RFC 8142 without the separators).
pub(super) fn read(path: &Path) -> Result<(DataFrame, GeoColumns), OpenError> {
    let bytes = std::fs::read(path)?;
    let mut features = Vec::new();
    for v in serde_json::Deserializer::from_slice(&bytes).into_iter::<Value>() {
        let v = v.map_err(|e| err(format!("geojson: {e}")))?;
        push_features(v, &mut features)?;
    }
    frame(features)
}

fn err(m: String) -> OpenError {
    OpenError::Polars(polars_err!(ComputeError: "{m}"))
}

/// A `FeatureCollection` gives its features, a `Feature` itself, a
/// `GeometryCollection` a feature per geometry, a bare geometry one feature.
fn push_features(v: Value, out: &mut Vec<Value>) -> Result<(), OpenError> {
    let kind = v.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    let feature = |g: Value| serde_json::json!({ "type": "Feature", "geometry": g });
    match kind.as_str() {
        "FeatureCollection" => match v.get("features") {
            Some(Value::Array(fs)) => out.extend(fs.iter().cloned()),
            _ => return Err(err("geojson: a FeatureCollection without features".into())),
        },
        "Feature" => out.push(v),
        "GeometryCollection" => {
            let gs = v.get("geometries").and_then(Value::as_array).cloned().unwrap_or_default();
            out.extend(gs.into_iter().map(feature));
        }
        "Point" | "MultiPoint" | "LineString" | "MultiLineString" | "Polygon" | "MultiPolygon" => {
            out.push(feature(v))
        }
        k => return Err(err(format!("geojson: not a GeoJSON object (type {k:?})"))),
    }
    Ok(())
}

/// A property value as a cell: an object or a list as its JSON text.
fn cell(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Null,
        Value::Bool(b) => Cell::Bool(*b),
        Value::Number(n) => {
            n.as_i64().map_or_else(|| Cell::Num(n.as_f64().unwrap_or(f64::NAN)), Cell::Int)
        }
        Value::String(s) => Cell::Text(s.clone()),
        v => Cell::Text(v.to_string()),
    }
}

/// `name`, or with `_` in front until no property has it.
fn free_name(name: &str, taken: &HashMap<String, usize>) -> String {
    let mut n = name.to_string();
    while taken.contains_key(&n) {
        n.insert(0, '_');
    }
    n
}

/// Columns: each property in order of first appearance, `geometry` (its
/// GeoJSON text), `id` when a feature has one, and `lon` `lat` when one is a
/// `Point`. A property keeps its name; a column that would share it gets `_`
/// in front.
fn frame(features: Vec<Value>) -> Result<(DataFrame, GeoColumns), OpenError> {
    let n = features.len();
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut props: Vec<(String, Vec<Cell>)> = Vec::new();
    let (mut geometry, mut id) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let (mut lon, mut lat) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let (mut any_id, mut any_point) = (false, false);
    let empty = Map::new();
    for (row, f) in features.iter().enumerate() {
        let p = f.get("properties").and_then(Value::as_object).unwrap_or(&empty);
        for (k, v) in p {
            let at = *names.entry(k.clone()).or_insert_with(|| {
                props.push((k.clone(), (0..n).map(|_| Cell::Null).collect()));
                props.len() - 1
            });
            props[at].1[row] = cell(v);
        }
        let g = f.get("geometry").filter(|g| !g.is_null());
        geometry.push(g.map_or(Cell::Null, |g| Cell::Text(g.to_string())));
        let fid = f.get("id").map_or(Cell::Null, cell);
        any_id |= !matches!(fid, Cell::Null);
        id.push(fid);
        let point = g
            .filter(|g| g.get("type").and_then(Value::as_str) == Some("Point"))
            .and_then(|g| g.get("coordinates")?.as_array().cloned())
            .and_then(|c| Some((c.first()?.as_f64()?, c.get(1)?.as_f64()?)));
        any_point |= point.is_some();
        lon.push(point.map_or(Cell::Null, |p| Cell::Num(p.0)));
        lat.push(point.map_or(Cell::Null, |p| Cell::Num(p.1)));
    }
    let mut cols: Vec<Column> = props.iter().map(|(k, vals)| cells::column(k, vals)).collect();
    let mut geo =
        GeoColumns { geometry: Some(free_name("geometry", &names)), ..Default::default() };
    cols.push(cells::column(geo.geometry.as_deref().unwrap_or_default(), &geometry));
    if any_id {
        let name = free_name("id", &names);
        cols.push(cells::column(&name, &id));
        geo.id = Some(name);
    }
    if any_point {
        // the pair takes the same prefix, so `_lon` never sits beside `lat`
        let mut x = "lon".to_string();
        while names.contains_key(&x) || names.contains_key(&format!("{}lat", &x[..x.len() - 3])) {
            x.insert(0, '_');
        }
        let y = format!("{}lat", &x[..x.len() - 3]);
        cols.push(cells::column(&x, &lon));
        cols.push(cells::column(&y, &lat));
        geo.lon_lat = Some((x, y));
    }
    Ok((DataFrame::new_infer_height(cols)?, geo))
}

/// A cell as a JSON property value: a date, a list or a struct as text.
fn json_value(v: AnyValue) -> Value {
    match v {
        AnyValue::Null => Value::Null,
        AnyValue::Boolean(b) => Value::Bool(b),
        v if v.is_integer() => match v.extract::<i64>() {
            Some(i) => Value::from(i),
            None => v.extract::<u64>().map_or(Value::Null, Value::from),
        },
        AnyValue::Float32(_) | AnyValue::Float64(_) => v
            .extract::<f64>()
            .and_then(serde_json::Number::from_f64)
            .map_or(Value::Null, Value::Number),
        AnyValue::String(s) => Value::String(s.to_string()),
        AnyValue::StringOwned(s) => Value::String(s.to_string()),
        v => Value::String(crate::sheet::any_text(&v)),
    }
}

/// Row `i`'s geometry text as a GeoJSON object; empty text is no geometry.
/// Other text fails the save: writing it as null would drop the shape.
fn geometry_value(text: &str, i: usize) -> PolarsResult<Value> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    let why = match serde_json::from_str::<Value>(text) {
        Ok(v) if v.is_object() || v.is_null() => return Ok(v),
        Ok(_) => "not an object".to_string(),
        Err(e) => e.to_string(),
    };
    polars_bail!(ComputeError: "save: row {}: geometry isn't GeoJSON: {why}", i + 1)
}

/// `:save x.geojson` (S-96): `df` as a `FeatureCollection` written to `w`.
/// The geometry comes from `geo.geometry`'s text, or else from a point at
/// `geo.lon_lat`; a `Point` takes `geo.lon_lat` when they differ (an edit).
/// Text that isn't a GeoJSON object fails the save. Every other column but `geo.id` is a property.
pub fn write_geojson(df: &DataFrame, geo: &GeoColumns, w: &mut dyn io::Write) -> PolarsResult<()> {
    let has = |c: &Option<String>| c.as_ref().filter(|c| df.column(c).is_ok()).cloned();
    let (geometry, id) = (has(&geo.geometry), has(&geo.id));
    let lon_lat = geo.lon_lat.clone().filter(|(x, y)| df.column(x).is_ok() && df.column(y).is_ok());
    if geometry.is_none() && lon_lat.is_none() {
        return Err(
            polars_err!(ComputeError: "save: GeoJSON needs a geometry column, or lon and lat"),
        );
    }
    let mut special: Vec<&str> = Vec::new();
    special.extend(geometry.as_deref());
    special.extend(id.as_deref());
    // lon and lat are the point, or the reader's copy of it: not properties
    if let Some((x, y)) = &lon_lat {
        special.extend([x.as_str(), y.as_str()]);
    }
    let props: Vec<&Column> =
        df.columns().iter().filter(|c| !special.contains(&c.name().as_str())).collect();
    let get = |name: &Option<String>, i: usize| {
        name.as_ref().and_then(|n| df.column(n).ok()?.get(i).ok()).unwrap_or(AnyValue::Null)
    };
    let num = |name: &str, i: usize| df.column(name).ok()?.get(i).ok()?.extract::<f64>();
    w.write_all(br#"{"type":"FeatureCollection","features":["#)?;
    for i in 0..df.height() {
        let mut g = match get(&geometry, i) {
            AnyValue::String(t) => geometry_value(t, i)?,
            AnyValue::StringOwned(t) => geometry_value(&t, i)?,
            _ => Value::Null,
        };
        let point = lon_lat.as_ref().and_then(|(x, y)| Some((num(x, i)?, num(y, i)?)));
        if let Some((x, y)) = point {
            match &mut g {
                Value::Null => g = serde_json::json!({ "type": "Point", "coordinates": [x, y] }),
                // an edited lon or lat moves the point; an unchanged one keeps
                // the file's numbers (`10` stays `10`)
                Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("Point") => {
                    if let Some(Value::Array(c)) = o.get_mut("coordinates")
                        && c.len() >= 2
                        && (c[0].as_f64() != Some(x) || c[1].as_f64() != Some(y))
                    {
                        (c[0], c[1]) = (serde_json::json!(x), serde_json::json!(y));
                    }
                }
                _ => {}
            }
        }
        let properties: Map<String, Value> = props
            .iter()
            .map(|c| (c.name().to_string(), json_value(c.get(i).unwrap_or(AnyValue::Null))))
            .collect();
        let mut f =
            serde_json::json!({ "type": "Feature", "geometry": g, "properties": properties });
        let fid = json_value(get(&id, i));
        if !fid.is_null() {
            f["id"] = fid;
        }
        if i > 0 {
            w.write_all(b",")?;
        }
        w.write_all(b"\n")?;
        serde_json::to_writer(&mut *w, &f).map_err(|e| polars_err!(ComputeError: "save: {e}"))?;
    }
    w.write_all(b"\n]}\n")?;
    Ok(())
}

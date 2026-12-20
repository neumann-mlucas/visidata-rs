# S-96: GeoJSON

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-19
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

This spec adds the GeoJSON format (RFC 7946) as VisiData reads it. A
`.geojson` file opens as one row per feature, with a column per property.
`.` and `g.` draw the geometry of the cursor row or of every row on a map.
`:save x.geojson` writes the features back.

Today a `.geojson` file is unknown, and a GeoJSON `.json` file opens as one
row with a `features` list. Polars infers one type for `coordinates`, so a
file that mixes points and lines does not read.

## Terms

* **Feature:** one GeoJSON object of type `Feature`: a geometry and a
  `properties` object.
* **Geometry:** `Point`, `MultiPoint`, `LineString`, `MultiLineString`,
  `Polygon`, `MultiPolygon` or `GeometryCollection`.

## 1. VisiData behavior

`$VDRS_VISIDATA/visidata/loaders/geojson.py`:

* `open_geojson` reads the file with `json.load`. A `FeatureCollection`
  gives its features. A `Feature` gives itself. A `GeometryCollection`
  gives a feature per geometry. A bare geometry gives one feature.
* Each property name becomes a column, in order of first appearance. The
  feature itself is the hidden column `json_row`.
* `.` (`plot-row`) draws the cursor row's geometry on a `GeoJSONMap`
  canvas. `g.` (`plot-rows`) draws every row's. A point is a dot, a line a
  polyline, a polygon its rings. The label at the middle of the bounding
  box is the cursor column's value. The colour comes from the row key.
* `save_geojson` writes a `FeatureCollection`: the visible columns as
  properties, the geometry as read.

## 2. Reading

* `SourceKind::GeoJson` takes `.geojson`. A `.json` file whose top-level
  `type` is `FeatureCollection` or `Feature` also reads as GeoJSON.
* `reader/geojson.rs` parses with `serde_json`, which vdrs already uses.
  The author expects a native GeoJSON reader in Polars 0.56 or 0.57 (not
  checked). The Polars bump plan (`docs/subsystems/perf.md`) checks for it.
  If it exists, it replaces `reader/geojson.rs`, and the golden cases of §6
  must still pass.
  It does not add a dependency: the `geojson` crate gives typed geometries,
  but vdrs only passes them through.
* The columns, in order:
  1. A column per property, in order of first appearance. Each column gets
     the type that `vd.push_sheet` gives (integers, numbers, booleans,
     text). An object or list property is its JSON text.
  2. `geometry`, hidden: the geometry as GeoJSON text.
  3. `id`, when a feature has one, as RFC 7946 §3.2 allows.
  4. `lon` and `lat`, when a feature is a `Point`; null for other
     geometries. `:map lon lat` and `:plot` then work with no `g.`.
     VisiData has no such columns (decided 2026-12-19). A property already
     named `lon` or `lat` keeps its name; the new column gets a `_` prefix.
* The read is eager, as for a `.json` array. A GeoJSON file holds one
  object, so it does not stream.

Decision: geometry stays text, not a Polars struct. A struct needs one
schema for all rows, and real files mix geometry types.

## 3. The map

* `.` and `g.` on a GeoJSON sheet push a map sheet, as VisiData. On any
  other sheet the keys keep their meaning.
* The map reuses the `:map` widget (S-71): the equirectangular projection
  and the world outline. It adds lines and polygon rings. Polygons are not
  filled.
* A label shows the cursor column's value at the middle of each
  geometry's bounding box.
* The colour comes from the first key column, as `by=` on `:map`.
* The plot keys work as on `:map`: zoom, pan and `_`.
* `:map` bins points in two dimensions (S-71). A polygon layer can't be
  binned. The map draws the shapes of at most `GEO_MAX` (10,000) features
  and says how many it leaves out (decided 2026-12-19).

## 4. Writing

* `:save x.geojson` writes a `FeatureCollection`.
* Every visible column except `geometry` and `id` becomes a property.
* A sheet that has no `geometry` column, but has `lon` and `lat` columns,
  writes points. Other sheets are refused.

## 5. Benchmarks

* The big-file gate (S-82) stays CSV only (decided 2026-12-19).
* Criterion benches (`benches/core.rs`) read the smaller files:
  * JSON Lines: the S-62 bench table as `.jsonl`.
  * GeoJSON: 100,000 point features, and 1,000 polygons of 1,000 vertices
    each. A GeoJSON file is read whole, so 10M features (about 2 GB of
    text) is no bench.

## 6. Tests

* Golden cases: a `FeatureCollection` of mixed geometries; one `Feature`;
  a bare `Point`.
* A `Harness` test per key: `.` and `g.` push a map whose screen shows the
  shapes.
* Round trip: open, `:save`, open again, and compare.

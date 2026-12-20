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
  It does not add a dependency: the `geojson` crate gives typed geometries,
  but vdrs only passes them through.
* The columns, in order:
  1. A column per property, in order of first appearance. Each column gets
     the type that `vd.push_sheet` gives (integers, numbers, booleans,
     text). An object or list property is its JSON text.
  2. `geometry`, hidden: the geometry as GeoJSON text.
  3. `id`, when a feature has one, as RFC 7946 §3.2 allows.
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

Open: `:map` bins points in two dimensions (S-71). A polygon layer can't
be binned. Draw the shapes of at most `GEO_MAX` features (10,000) and say
how many the map leaves out.

## 4. Writing

* `:save x.geojson` writes a `FeatureCollection`.
* Every visible column except `geometry` and `id` becomes a property.
* A sheet that has no `geometry` column, but has `lon` and `lat` columns,
  writes points. Other sheets are refused.

## 5. Benchmarks

* The big-file gate (S-82) reads CSV only. A `load_jsonl` step on the
  same 10M rows as JSON Lines shows the JSON reader's cost. Its limit is
  the author's decision, in a dated S-82 entry.
* A GeoJSON file of 10M features is about 2 GB of text. It is read whole,
  so it is not a gate step. A criterion bench reads 100,000 point
  features and 1,000 polygons of 1,000 vertices each.

## 6. Tests

* Golden cases: a `FeatureCollection` of mixed geometries; one `Feature`;
  a bare `Point`.
* A `Harness` test per key: `.` and `g.` push a map whose screen shows the
  shapes.
* Round trip: open, `:save`, open again, and compare.

## Open questions

1. Should points also get `lon` and `lat` columns, so `:map` and `:plot`
   work without `g.`? VisiData has no such columns.
2. Is `GEO_MAX` (10,000 features) the right cap for the map?
3. Is a `load_jsonl` gate step needed now, or only with this spec?

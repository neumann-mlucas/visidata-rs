# S-70 — Fake data: generators, column masking, test and demo data

Status: **partly built 2026-12-05**: steps 1–4 and 6 (§5). Step 5, the test data and the demo dataset, is not built.
Depends on: S-69 §4 (`setcol-fake`), S-16 (Lua API), S-57 (property tests), S-62 (bench data).

## 1. Why

S-69 §4 picks the `fake` crate (fake-rs) for `setcol-fake`. The same generators serve
four more needs:

- Users mask a column before they share a file.
- Plugins generate data without their own word lists.
- Tests and property tests get realistic text: accents, wide characters, uneven lengths.
- The user guide gets one demo dataset that looks like real data.

## 2. One generator module

`src/fake.rs` owns the generator names and the seed. Every caller in §3 goes through it.

- `fake::kinds()` returns the generator names: `name`, `first_name`, `last_name`,
  `email`, `phone`, `address`, `city`, `country`, `company`, `job`, `word`,
  `sentence`, `uuid`, `ipv4`, `date`, `int`, `float`.
- `fake::value(kind, rng) -> AnyValue` returns one value. `date`, `int` and `float`
  return typed values. The others return text.
- `fake::column(kind, n, seed) -> Column` returns `n` values.
- The `fake_locale` option picks the locale (`en`, `fr_fr`, `pt_br`, `ja_jp`, …,
  as fake-rs supports). The default is `en`.
- The `fake_seed` option fixes the seed. If it is empty, each run uses a new seed.

The module is compiled only with the cargo feature `fake`. Without the feature, each
command in §3 reports `fake: build with --features fake`.

## 3. Uses

### 3.1 `setcol-fake` (S-69 §4)

`:setcol-fake <kind>` sets the selected rows of the current column. It is one undo
step. The prompt completes the names from `fake::kinds()`.

### 3.2 `:fake-mask <kind>`: mask a column

`:fake-mask <kind>` replaces every value of the current column with a fake value of
that kind. The same input value always gives the same fake value:

- The seed of each value is `hash(fake_seed, column name, value)`.
- Joins on the masked column still match across sheets with the same `fake_seed`.
- `F` on the masked column gives the same counts as before.
- Null stays null.

The step goes into the plan as a Rust map over the distinct values, then a join back.
It is one undo step and saves with the sheet. The masking is not a Polars expression,
so `:export` stops with an error that names the masking step.

Limits:

- Masking keeps the counts of each value. It is not anonymization against a reader who
  knows the counts. The guide says so.
- If `fake_seed` is empty, `:fake-mask` asks for one, so that the masking is repeatable.

### 3.3 Lua: `vd.fake(kind [, n])`

- `vd.fake("email")` returns one value.
- `vd.fake("email", 100)` returns a Lua table of 100 values.
- It uses the same seed and locale as §2.

A guide block shows a `vd.command` that fills a new column from `vd.fake`.

### 3.4 Test data

`fake` is also a dev-dependency, so tests use it in every build.

- `tests/common/fixtures.rs` writes a seeded table of realistic text: names with
  accents, wide characters, empty strings, long sentences, emails.
- Property tests (S-57) get a strategy `fake_text()` next to the random strings.
  It catches width and wrap bugs that random bytes rarely hit.
- `just bench-data` keeps DuckDB for the numeric tables (S-62). A new `text` table
  (100k rows) comes from a small bench binary that uses `fake`. It runs only if the
  `text` file is missing.

### 3.5 Demo dataset for the guide

`docs/fixtures/demo.csv`: 500 rows of orders with customer, email, city, country, date,
quantity and amount. A test with a fixed seed writes it. `UPDATE_GOLDEN=1` rewrites
it, as other fixtures. The guide's screens (`golden:docs-*`) use this file.

## 4. Plan

1. `src/fake.rs` behind the feature, `fake_seed`, `fake_locale`. — verify: unit test
   that one seed gives the same column twice.
2. `setcol-fake` (S-69 §4). — verify: Harness test with a fixed seed.
3. `:fake-mask`. — verify: Harness test that `F` counts are equal before and after, and
   that a join on two masked sheets matches.
4. `vd.fake`. — verify: plugin test; the guide's Lua block loads.
5. Test data and the demo dataset. — verify: `just check`; a proptest seed that finds a
   width bug is committed to `proptest-regressions/`.
6. CI builds with and without `--features fake`. — verify: both jobs pass.

Estimates: 1 day for steps 1–2, 1 day for step 3, 0.25 day for step 4,
1 day for step 5.

## 5. As built

- `src/fake.rs` holds `KINDS`, `LOCALES`, `column` (typed values for `vd.fake`), `mask`
  (a fake per distinct value) and `seed_of` (64-bit FNV-1a, the same in every build). The
  kinds without a fake-rs faker (`uuid`, `date`, `int`, `float`) come from the seeded RNG:
  a version-4 UUID, a date from 1970 to 2029, an int below 10,000, a float with 2 decimals.
- `setcol-fake` and `:fake-mask` share one path. It reads the rows' values in a job,
  makes the fakes, and writes them as one `SetCells` step, so exports and undo work as for
  `gzp`. `:fake-mask` is not a plan step over distinct values (§3.2): rows added after it
  keep their values. The fake text goes through the column's type, so `setcol-fake name`
  on a number column fails as an edit would.
- With `fake_seed` set, a value's fake comes from (`fake_seed`, column name, value). A join
  on two masked columns matches only when they have the same name.
- `vd.fake` call `i` (counting from 1 per Lua VM) uses the seed (`fake_seed`, `i`).
- `just test` and `just check-fast` build with `--features fake`. `just lint` runs clippy
  without and with it, so CI checks both builds (§4 step 6).
- Not built: §3.4 (fixtures, a `fake_text()` proptest strategy, the `text` bench table)
  and §3.5 (`docs/fixtures/demo.csv`). The binary size with the feature is not measured.

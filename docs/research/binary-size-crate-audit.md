# Binary size and crate audit

Measured 2026-12-04 on `master` @ `4bade31`, Linux x86_64, rustc stable.
Build: `CARGO_TARGET_DIR=~/.cache/vdrs/target-size cargo build --release --locked`
(release profile: thin LTO, `codegen-units = 1`).

## 1. Size

| Measure | Value |
|---|---|
| Release binary | 113.6 MiB |
| Stripped (`strip`) | 87.8 MiB |
| `.text` (code) | 68.8 MiB |
| `.eh_frame` + `.eh_frame_hdr` (unwind tables) | 6.3 MiB |
| `.rodata` | 3.3 MiB |
| Clean release build | 33 min 40 s |

Note: `~/.cache/vdrs/target/release/vdrs` (about 1 GB) is the bench build. The bench
profile writes to `target/release` too, without LTO and with line tables. Do not use
it to measure size.

## 2. Code by crate

Method: `nm -S -C --defined-only` on the unstripped binary, each symbol counted to
the first path segment of its name. Generic code counts where the generic is
defined, so `rayon_core` holds Polars' parallel closures. The numbers are rough.

| Crate | MiB | Note |
|---|---|---|
| `polars_*` | 31.2 | the engine |
| C code and unnamed symbols | 14.1 | of which unwind frames 5.6, GCC runtime 3.8, zstd 0.6, sqlite 0.2, ring 0.2 |
| `rayon_core`, `rayon` | 10.4 | mostly Polars generics |
| `core`, `alloc`, `std`, `hashbrown` | 8.3 | generics from every crate |
| `sqlparser` | 4.1 | one copy, shared with `polars-sql` |
| `visidata_rs` | 2.3 | this crate |
| `tokio` | 1.4 | |
| `brotli`, `brotli_decompressor` | 1.1 | Parquet, `.msgpackz` |
| HTTP and TLS: `rustls`, `h2`, `hyper_util`, `reqwest`, `object_store` | 1.2 | see §3 |
| `regex_*`, `aho_corasick` | 0.6 | |
| `calamine`, `html5ever`, `encoding_rs`, `mlua`, `clap_builder` | 1.1 | |

About 75% of the code is Polars and the generics it creates. The readers that
vdrs adds (`calamine`, `scraper`, `rusqlite`, `yaml-rust2`, `toml`, `rmp-serde`,
`quick-xml`, `zip`) are about 2 MiB together.

## 3. The HTTP and TLS stack is already in the binary

`polars-lazy` depends on `polars-stream`. `polars-stream` turns on the `polars-io`
feature `file_cache`, and `file_cache` turns on `cloud`: `object_store`, `reqwest`,
`rustls`, `ring`, `h2`, `hyper`. vdrs cannot turn this off without dropping the lazy
engine.

Effects on S-67:

- S3 adds only the AWS part of `object_store` and `polars-io/aws`: request
  signing and the credential chain. The HTTP client and TLS are already linked.
- Postgres with `tokio-postgres-rustls` reuses `tokio` and `rustls`, which are
  already linked. `postgres-native-tls` would add the system OpenSSL instead.

## 4. Dependencies

- 373 crates in the normal build. 27 direct dependencies.
- `cargo machete`: no unused direct dependency.
- Licenses: all permissive (MIT, Apache-2.0, BSD-3-Clause, ISC, Zlib, Unicode-3.0,
  Unlicense). No copyleft crate.
- C code built into the binary: Lua 5.4 (`mlua`, vendored), SQLite (`rusqlite`,
  bundled), zstd, `ring`.
- Two versions of one crate (`cargo tree -d`): `base64`, `cfg-if`, `encoding_rs`,
  `foldhash`, `getrandom` (three), `hashbrown` (three), `phf`, `quick-xml`
  (0.39 from `object_store`, 0.42 ours), `signal-hook`, `syn`. Each comes from a
  dependency that pins an older version. None is worth a patch.

### 4.1 Security advisories (`cargo deny check advisories`)

| ID | Crate | Issue | Reach in vdrs | Fix |
|---|---|---|---|---|
| RUSTSEC-2026-0194, -0195 | `quick-xml` 0.39.4 | slow parse, memory use on hostile XML | only through `object_store` cloud responses; vdrs reads no cloud source today | wait for `object_store`; recheck with S-67 S3 |
| RUSTSEC-2026-0592 | `url` 2.5.8 | stack overflow on nested `blob:` URLs | none: vdrs parses no URL today | `cargo update -p url` (≥ 2.5.9) |
| RUSTSEC-2026-0628 | `calamine` 0.38.0 | crafted `.xls`, `.xlsb`, `.ods` cause panics and large allocations | opening a hostile spreadsheet | no fixed version listed; upgrade when one exists |

`cargo deny` has no `deny.toml` in the repo yet, and `just check` does not run it.

## 5. Ways to make the binary smaller

In order of value for the effort:

1. `strip = true` in the release profile: 113.6 → 87.8 MiB, no runtime cost.
   Panics still print the message; backtraces lose function names.
2. Trim Polars features. `dtype-full` compiles kernels for every integer width,
   `Decimal`, `Array`, `Categorical` and more. Try `dtype-slim` plus the types the
   readers need, and measure. It may break reads of files with those types, so the
   golden and replay corpora decide.
3. `opt-level = "s"` for the Polars crates only (`[profile.release.package]`).
   Measure the size and the `just bench` times together.
4. `lto = "fat"`: often 5–10% smaller. The bench profile notes that LTO ran out of
   memory; check with the release profile.
5. `panic = "abort"` removes most of the 6.3 MiB of unwind tables. vdrs catches
   panics in jobs, so this changes behaviour. Not recommended.

Cargo features for the readers (`xlsx`, `html`, `sqlite`, `yaml`, …) would save
about 2 MiB together. They are not worth the extra build combinations. Optional
features fit sources with a large dependency or a network: Postgres, S3, fake data.

## 6. Build time

The clean release build takes 34 minutes, almost all in Polars with thin LTO and
one codegen unit. A workspace split (core library, binary, optional source crates)
helps incremental builds of vdrs code, not the Polars build. `sccache` or a shared
`CARGO_TARGET_DIR` (as the justfile does) helps more.

## 7. Next steps

- Done 2026-12-04: `strip = true`; `url` 2.5.9; `calamine` 0.39; `deny.toml` with
  `cargo deny check` in `just check` and CI (quick-xml ignored with its reason).
- Measure items 2–4 of §5, one build each, and record the numbers here.

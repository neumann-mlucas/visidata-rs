# S-76 — Statistics: skew, kurtosis, outliers, `describe_aggrs`, `:corr`, `:qq`

Status: **built 2026-12-07**.
Depends on: S-25 P4 (aggregators), S-23 C (plots), S-27 B (`:scale`).

## 1. Why

A user asked for simple statistical checks: the shape of a distribution, outliers,
correlation between columns, and a QQ plot against the normal distribution.

## 2. Design

### 2.1 Aggregators

| Name | Gives | Polars | DuckDB |
|---|---|---|---|
| `skew` | sample skewness | `skew(bias=false)` | `skewness` |
| `kurtosis` | sample excess kurtosis (0 for a normal) | `kurtosis(fisher=true, bias=false)` | `kurtosis` |
| `outliers` | values below Q1 − 1.5·IQR or above Q3 + 1.5·IQR (Tukey) | `filter(…).count()` | `len(list_filter(list(x), …))` |

- They are aggregators, so `+`, the footer, `F`, `W`, `:bar … agg` and both exports get them.
- Quartiles use linear interpolation, as `p25` and `p75` do.
- Both engines give the same values (checked on `1 2 3 4 100`: skew 2.2324, kurtosis 4.9869, 1 outlier).

### 2.2 `describe_aggrs`

- VisiData's option: the aggregators the describe sheet (`I`) adds as columns. Default
  `mean stdev`, so the describe sheet stays VisiData's.
- `vd.option("describe_aggrs", "mean stdev skew kurtosis outliers")` adds the new ones.
- Each is a float column; a non-numeric column gets an empty cell.
- `Derivation::Describe` keeps the list the sheet was made with, so refresh and export match it.

### 2.3 `:corr`

- A sheet with a row per visible numeric column and a column per visible numeric column:
  the Pearson correlation of each pair, over the rows in view. Rows with a null in either
  column of a pair are left out of that pair.
- The first column, `column`, is the key. `:scale` on a column colors it as a heatmap.
- No key: VisiData has no correlation command.
- Refresh and sessions run it again. `:export` refuses it, as a transposed sheet.

### 2.4 `:qq`

- On the cursor column. Pushes the rows with a number in it, sorted by it, plus
  `normal_quantile` (the normal quantile of plotting position `(i − 0.5) / n`) and
  `normal_fit` (`mean + stdev · x`). Then plots both against `normal_quantile`.
- The table is a snapshot, as a plot: no refresh, session or export.
- Points on the line: the column is about normal. Points that bend away at the ends:
  heavy or light tails. Pan, zoom, `s` and `Enter` work as on `:plot`.
- The inverse normal CDF is Acklam's rational approximation (relative error < 1.2e-9).
- No key: VisiData has no QQ plot.

## 3. Plan

1. Aggregators. — verify: golden case `freq-stats-aggregators` (app, Polars and DuckDB agree).
2. `describe_aggrs`. — verify: Harness test; golden case `describe-stats-aggrs`.
3. `:corr`. — verify: Harness test: diagonal 1, a perfectly anticorrelated pair −1.
4. `:qq`. — verify: unit test of the quantile function; Harness test of the sheet.
5. Guide and S-15. — verify: `just check`.

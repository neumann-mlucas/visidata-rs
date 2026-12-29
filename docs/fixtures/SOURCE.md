# Fixture sources

Each data file in this folder, with where it came from. The committed file is
the fixture. A command here documents how the file was made; running it again
may not give the same bytes.

## treasury.csv (S-84)

* **Origin:** US Treasury, daily par yield curve rates, 2023 and 2024.
* **URL:** `https://home.treasury.gov/resource-center/data-chart-center/interest-rates/daily-treasury-rates.csv/<year>/all?type=daily_treasury_yield_curve&field_tdr_date_value=<year>&page&_format=csv`
* **License:** public domain (a work of the US government).
* **Fetched:** 2026-12-15.
* **Changes:** the 2024 file, then the 2023 file without its header, each
  ending in a newline. Nothing else changes.

## quotes.csv (S-84)

* **Origin:** synthetic. A market factor `INDEX` and three stocks with
  beta 1.2 (`AAA`), 0.6 (`BBB`) and 1.0 (`CCC`). US market holidays have
  no rows, and `CCC` has no rows from 2024-03-11 to 2024-03-15.
* **License:** made for this repository.
* **Made:** 2026-12-15 with DuckDB v2.0.1. `hash()` can change across DuckDB
  versions.
* **Command:** in this folder, `duckdb < quotes.sql`, with `quotes.sql`:

```sql
-- docs/fixtures/quotes.csv (S-84). Run in docs/fixtures: duckdb < quotes.sql
CREATE TEMP TABLE days AS
SELECT d::DATE AS date FROM range(DATE '2023-01-02', DATE '2025-01-01', INTERVAL 1 DAY) t(d)
WHERE dayofweek(d) BETWEEN 1 AND 5
  AND d::DATE NOT IN (
    '2023-01-02', '2023-01-16', '2023-02-20', '2023-04-07', '2023-05-29', '2023-06-19',
    '2023-07-04', '2023-09-04', '2023-11-23', '2023-12-25',
    '2024-01-01', '2024-01-15', '2024-02-19', '2024-03-29', '2024-05-27', '2024-06-19',
    '2024-07-04', '2024-09-02', '2024-11-28', '2024-12-25');
-- a standard normal value per (date, name), from two uniform values of hash()
CREATE TEMP MACRO u(k) AS ((hash(k) % 1000000000)::DOUBLE + 0.5) / 1e9;
CREATE TEMP MACRO z(k) AS sqrt(-2 * ln(u(k || ':1'))) * cos(2 * pi() * u(k || ':2'));
CREATE TEMP TABLE market AS
SELECT date, 0.0003 + 0.010 * z(date::VARCHAR || ':INDEX') AS m FROM days;
CREATE TEMP TABLE stocks(ticker VARCHAR, beta DOUBLE, noise DOUBLE);
INSERT INTO stocks VALUES ('INDEX', 1.0, 0.0), ('AAA', 1.2, 0.008), ('BBB', 0.6, 0.006), ('CCC', 1.0, 0.015);
CREATE TEMP TABLE returns AS
SELECT date, ticker, beta * m + noise * z(date::VARCHAR || ':' || ticker) AS r
FROM market CROSS JOIN stocks;
COPY (
  SELECT date, ticker,
         round(100 * exp(sum(ln(1 + r)) OVER (PARTITION BY ticker ORDER BY date)), 2) AS close
  FROM returns
  QUALIFY NOT (ticker = 'CCC' AND date BETWEEN DATE '2024-03-11' AND DATE '2024-03-15')
  ORDER BY date, ticker
) TO 'quotes.csv' (HEADER);
```

## quakes.csv

* **Origin:** US Geological Survey, earthquake catalog, 2024.
* **URL:** `https://earthquake.usgs.gov/fdsnws/event/1/query?format=csv&starttime=2024-01-01&endtime=2025-01-01&minmagnitude=4.7&orderby=time-asc`
* **License:** public domain (a work of the US government). Credit: U.S.
  Geological Survey.
* **Fetched:** 2026-12-28.
* **Changes:** only rows of type `earthquake` with magnitude 5 or more, and six
  of the columns. Times are UTC, without a fraction of a second. `depth` has
  one decimal, `latitude` and `longitude` have two.

## iris.csv

* **Origin:** Fisher, R. (1936). Iris [Dataset]. UCI Machine Learning
  Repository. `https://doi.org/10.24432/C56C76`.
* **URL:** `https://raw.githubusercontent.com/mwaskom/seaborn-data/master/iris.csv`
* **License:** CC BY 4.0, as the UCI repository gives it.
* **Fetched:** 2026-12-28.
* **Changes:** none. This copy has the corrected values of samples 35 and 38,
  which the UCI page lists as errors in its own file.

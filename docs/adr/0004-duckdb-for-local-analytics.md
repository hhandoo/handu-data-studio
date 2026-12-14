# ADR-0004: DuckDB for file analytics

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

The Data Explorer must open CSV/TSV/Parquet/JSON files of arbitrary size, page, sort, search and profile them without loading them into memory, and offer SQL over files.

## Decision

Embed DuckDB through `duckdb` crate 1.20001 (DuckDB 2.0.1) with features `bundled, parquet, json` and `default-features = false`, so no library is downloaded at build time and no extension at run time. Every connection disables extension autoinstall/autoload. Results are consumed via `stream_arrow` (lazy, error-returning) rather than `query_arrow`, which panics on fetch errors.

## Consequences

Excellent scan performance and SQL; larger binary (~30–40 MB). Deep OFFSET paging over CSV rescans (documented trade-off). Formats DuckDB cannot read without extensions (Avro, Excel via DuckDB, remote files) are handled elsewhere or not at all.

# ADR-0005: calamine for spreadsheets

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

Excel/ODS support should not require Excel, LibreOffice or a DuckDB extension.

## Decision

Use `calamine` 0.40 (MIT) with the `dates` feature for XLSX/XLSM/XLSB/XLS/ODS, read-only, one sheet cached at a time.

## Consequences

Pure Rust, no network, robust. Formulas expose their cached values (we show formula text separately). Writing spreadsheets is out of scope for now; tests generate fixtures with `rust_xlsxwriter` (dev-dependency only).

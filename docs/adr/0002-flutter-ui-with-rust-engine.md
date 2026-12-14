# ADR-0002: Flutter UI with a Rust engine

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

The product needs a native-feeling desktop UI on Windows, macOS and Linux with secondary mobile targets, plus a high-performance, memory-safe engine for parsing, querying and cryptography. Alternatives considered: Electron/Tauri with a web UI (heavier or less mature for dense data grids on mobile), Qt/C++ (licensing and memory-safety costs), pure Dart (no mature columnar/analytical engines).

## Decision

Flutter (Dart 3.14, Flutter 3.50) for all UI, Rust (edition 2024, MSRV 1.89) for all domain logic. The UI talks to Rust only through a single `Engine` interface.

## Consequences

One UI codebase for five platforms; Rust crates are testable without Flutter. Two toolchains are required to build. Flutter 3.47+ moved Material to the `material_ui` package; we depend on it explicitly (see ADR-0010).

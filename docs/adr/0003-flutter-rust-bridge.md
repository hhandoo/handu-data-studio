# ADR-0003: flutter_rust_bridge for FFI

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

We evaluated flutter_rust_bridge 2.13 (Dart ≥ 3.9 compatible, verified against Dart 3.14.3), hand-written `dart:ffi` + cbindgen, and a local IPC server. A local server contradicts the "no server" rule; hand-written FFI is error-prone for async, streams and structured types.

## Decision

Use flutter_rust_bridge 2.13.0 (pinned with `=`), with cargokit (`apps/desktop/rust_builder`) building `crates/bridge` for each platform. API types are plain DTOs; we use `i64` instead of `u64` (FRB maps `u64` to `BigInt`) and avoid enums with payloads to keep the generated Dart free of extra codegen dependencies. Generated code is committed.

## Consequences

Async calls run on a Rust worker pool; streams (`StreamSink`) carry download progress. Regeneration is required after API changes (documented in CONTRIBUTING). The codegen version must match the runtime crate exactly.

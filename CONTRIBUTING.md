# Contributing to handuFORGE

Thank you for helping. By contributing you agree that your contributions are licensed under the Apache License 2.0.

## Ground rules

- **No fake functionality.** Don't add UI for features that don't work, hard-coded demo data, or placeholder implementations of core features. If something is not ready, leave it out or mark it clearly as planned and disabled.
- **No new network traffic.** The only permitted application-initiated network activity is listed in [SECURITY.md](SECURITY.md). Anything that contacts a host must go through `hds_core::NetworkPolicy`. No telemetry, analytics, crash reporting, or runtime downloads of drivers/extensions.
- **Never log or persist secrets.** Use `hds_credentials` and `Redacted<T>`.
- **Business logic lives in Rust or in controllers**, never in widgets. Widgets render state and forward intent.
- **Don't load whole datasets into memory.** Page, stream, or push work down to the engine.
- **Errors are surfaced, not swallowed.** Every failure must reach the user or the log with context.
- **Destructive operations require explicit confirmation**, and upgrades must never delete user data.
- **Dependencies** must have licenses compatible with Apache-2.0 (MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0 for unmodified use, Unicode). Record new ones in `docs/development/dependencies.md`.
- **Architectural decisions** get an ADR in `docs/adr/`.

## Workflow

1. Open an issue for anything larger than a small fix.
2. Create a branch from `dev`, keep commits focused, and write tests with the change.
3. Run the checks below locally. CI runs them, and more, on the pull request from `dev` to `main` that makes a release.
4. Update `DEVELOPMENT_STATUS.md` and `CHANGELOG.md` (Unreleased) when behaviour changes.
5. Open a pull request against `dev`, using the template.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

```bash
for p in packages/design_system packages/data_grid packages/sql_editor apps/desktop; do (cd $p && flutter analyze && flutter test); done
```

Dart code is formatted with `dart format -l 140`.

## Regenerating the bridge

After changing anything under `crates/bridge/src/api/`:

```bash
cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked
cd apps/desktop && flutter_rust_bridge_codegen generate
```

Commit the regenerated files.

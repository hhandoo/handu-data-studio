## Summary

<!-- What does this change and why? Link the issue. -->

## Checklist

- [ ] Tests added or updated; `cargo test --workspace` and `flutter test` pass locally
- [ ] `cargo fmt`, `cargo clippy -D warnings`, `flutter analyze` are clean
- [ ] No new network traffic outside `NetworkPolicy`; no telemetry; no runtime downloads
- [ ] No secrets in code, logs, fixtures or exported files
- [ ] Destructive actions require confirmation; no user data is deleted or overwritten implicitly
- [ ] Schema changes have an append-only migration with an upgrade test
- [ ] New dependencies have compatible licenses and are listed in `docs/development/dependencies.md`
- [ ] ADR added for architectural decisions
- [ ] `DEVELOPMENT_STATUS.md` / `CHANGELOG.md` updated

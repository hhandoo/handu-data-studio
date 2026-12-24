# Engineering instructions

Permanent guidance for anyone (human or AI) working in this repository. **A new session continuing earlier work: read [MASTER_PROMPT.md](MASTER_PROMPT.md) next — it holds the handover (what is done, what is left, how the owner works).** Read this first; then [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) for direction, [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) for what works, [ISSUE_REGISTER.md](ISSUE_REGISTER.md) for known defects, and [TEST_REPORT.md](TEST_REPORT.md) for verified results.

## Product

handuFORGE: a local-first desktop data workbench (Flutter UI + Rust engine). No telemetry, no accounts, and no network except user-configured databases, update checks, and user-initiated Git sync with HTTPS remotes (ADR-0023). See `docs/architecture/network-policy.md`.

## Layout and layering

- `crates/*`: Rust domain crates with no Flutter knowledge, each tested on its own. `crates/bridge` is the only FFI surface: it converts DTOs and manages handles, and holds no business logic.
- `apps/desktop/lib/src`: widgets render controller state only. Controllers (`ChangeNotifier`) call the abstract `Engine` (`engine/engine.dart`); `BridgeEngine` adapts generated bindings; tests use `test/fake_engine.dart`.
- `packages/*`: reusable Dart packages (`design_system`, `data_grid`, `sql_editor`).
- Every network path goes through `hds_core::NetworkPolicy::check(purpose)`.

## Commands

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# per Dart package and the app:
dart format -l 140 --output=none --set-exit-if-changed lib test
flutter analyze && flutter test
cd apps/desktop && flutter run -d windows   # or linux / macos
```

Branches: work is pushed to `dev` (no workflow runs there); `main` only changes by merging a `dev` → `main` pull request. CI runs on that pull request; merge only once it has passed. Each merge with a new version publishes a GitHub Release for Linux, Windows and macOS from the files CI tested (ADR-0056, ADR-0060; before a push, `scripts/dev/cross-check.sh` compile-checks the other two, `docs/release/release-checklist.md`). Never hand-edit generated bindings.

Regenerate bridge bindings after changing `crates/bridge/src/api/*`: `flutter_rust_bridge_codegen generate` (config in `apps/desktop/flutter_rust_bridge.yaml`).

## Rules

1. **Never fabricate.** No fake metrics, progress, logs, test results or "working" screens. Unbuilt features are shown disabled with "planned", or not at all.
2. **Verify before claiming.** A feature or fix is done only when a test exercising it passed (locally or in CI) and TEST_REPORT.md records the run.
3. **Preserve user data.** Metadata changes go through versioned, backup-first migrations (`hds_metadata::migrate`). Never delete user files without explicit confirmation. Destructive database operations need confirmation and are refused on read-only connections.
4. **Secrets** live only in the OS vault or the encrypted credential file. Never log SQL text, passwords, tokens or connection settings.
5. **Async UI safety:** after every `await` in a widget, check `mounted`/`context.mounted`. In models, check closed or disposed state before touching resources. Dispose every controller, subscription, timer and listener.
6. **No blocking on the UI isolate.** `#[frb(sync)]` functions must be trivially cheap.
7. **Large data is never materialised in Dart.** Use paged sources and row limits.
8. Generated SQL quotes identifiers and literals via `hds_file_engine::sql_text`; user values are validated against the schema.
9. Match existing style: Rust 2024 edition, `rustfmt` defaults, `unsafe_code = "deny"`, no `unwrap` outside tests; Dart `dart format -l 140` (tall style), `flutter_lints` + `prefer_final_locals`, `unawaited_futures`.
10. Keep docs in sync in the same change: DEVELOPMENT_STATUS.md, ISSUE_REGISTER.md, TEST_REPORT.md, CHANGELOG.md (Unreleased), and an ADR for architectural decisions.
11. Request authorisation before pushing, publishing releases, installing system software, or running elevated operations.

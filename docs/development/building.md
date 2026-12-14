# Building and running

## Toolchains

| Tool | Version used in development | Notes |
| --- | --- | --- |
| Rust | 1.97 (MSRV 1.88) | `rustup component add rustfmt clippy` |
| Flutter | 3.50.3 (Dart 3.14.3) | stable channel |
| flutter_rust_bridge_codegen | 2.13.0 | only needed to regenerate bindings |

### Linux packages (Debian/Ubuntu)

```bash
sudo apt-get install -y clang cmake ninja-build pkg-config libgtk-3-dev liblzma-dev libstdc++-12-dev libsecret-1-dev
```

### macOS

Xcode with command-line tools, CocoaPods. Builds for the host architecture (`arm64` or `x86_64`).

### Windows

Visual Studio 2022 with "Desktop development with C++". DuckDB compiles with MSVC; the first build takes several minutes.

## Rust workspace

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The first build compiles DuckDB and SQLite from source (5–15 minutes); later builds are incremental.

## Desktop app

```bash
cd apps/desktop
flutter pub get
flutter run -d linux        # or windows / macos
flutter build linux --release
```

The cargokit build hook compiles `crates/bridge` automatically for the target platform.

Useful environment variables:

| Variable | Effect |
| --- | --- |
| `HDS_DATA_DIR` | Use this directory for application data, logs and cache (development, portable runs, tests). |
| `HDS_LOG` | Log filter, e.g. `debug` or `hds_updater=trace`. |
| `HDS_GITHUB_OWNER`, `HDS_GITHUB_REPOSITORY`, `HDS_UPDATE_PUBLIC_KEY` | Build-time update source (see `docs/architecture/updater.md`). |

## Regenerating bindings

```bash
cd apps/desktop
flutter_rust_bridge_codegen generate
```

## Mobile (secondary)

Android and iOS runners exist (`flutter create` scaffolding) and the engine is portable, but mobile builds have **not yet been built or tested** in CI. They are tracked as Phase 8.

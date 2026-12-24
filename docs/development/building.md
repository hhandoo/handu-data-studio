# Building and running

## Toolchains

| Tool | Version used in development | Notes |
| --- | --- | --- |
| Rust | 1.97 (MSRV 1.89) | `rustup component add rustfmt clippy` |
| Flutter | 3.50.3 (Dart 3.14.3) | stable channel |
| flutter_rust_bridge_codegen | 2.13.0 | only needed to regenerate bindings |

### Linux packages (Debian/Ubuntu)

```bash
sudo apt-get install -y clang cmake ninja-build pkg-config libgtk-3-dev libx11-dev libxi-dev liblzma-dev libstdc++-12-dev libsecret-1-dev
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

The cargokit build hook compiles `crates/bridge` automatically for the target platform. A Dart build hook compiles `cnativeapi` (the C++ core under `window_manager`, ADR-0033) from source with the same C/C++ toolchain; it downloads nothing. On Linux it needs `gtk+-3.0`, `x11` and `xi` through `pkg-config`.

Useful environment variables:

| Variable | Effect |
| --- | --- |
| `HDS_DATA_DIR` | Use this directory for application data, logs and cache (development, portable runs, tests). |
| `HDS_LOG` | Log filter, e.g. `debug` or `hds_updater=trace`. |
| `HDS_SYSTEM_FRAME` | Windows and macOS: `1` keeps the operating system's title bar and buttons instead of the app-drawn window frame (ADR-0033). Linux always uses the system's frame (ADR-0057), for window managers that cannot move or resize an undecorated window. |
| `HDS_GITHUB_OWNER`, `HDS_GITHUB_REPOSITORY`, `HDS_UPDATE_PUBLIC_KEY` | Build-time update source (see `docs/architecture/updater.md`). |

### Versions recorded at build time

Settings > About > Components shows how the app was built. Two values cannot be asked at run time, so builds record them from the toolchain itself; nothing is typed by hand:

- `crates/bridge/build.rs` runs the compiler Cargo gives build scripts (`$RUSTC --version`) and reads the locked versions of flutter_rust_bridge, rusqlite, git2, duckdb, tokio-postgres and mysql from the workspace `Cargo.lock`. It reruns when either changes. A value it cannot read is recorded empty, and the page then says "not recorded by this build".
- The flutter tool defines `FLUTTER_VERSION` and `FLUTTER_CHANNEL` for every build, which the app reads through `FlutterVersion`. Dart's version is the running VM's (`Platform.version`).

DuckDB, SQLite and libgit2 report their own versions at run time. The bundled Python, Java and Spark are read from the bundle (`hds_kernel::bundle`): the interpreter is asked, and the JRE's `release` and Spark's `RELEASE` files are read. `HDS_TEST_BUNDLE=<bundle folder>` makes `cargo test -p hds-kernel bundle` check a real bundle made by `scripts/package/bundle_python.sh` and `bundle_spark.sh`.

## Regenerating bindings

```bash
cd apps/desktop
flutter_rust_bridge_codegen generate
```

## Mobile (secondary)

Android and iOS runners exist (`flutter create` scaffolding) and the engine is portable, but mobile builds have **not yet been built or tested** in CI. They are tracked as Phase 8.

## Running CI's checks locally

`scripts/dev/verify-local.sh` runs the checks of the `rust` and `app` CI jobs on your machine: PostgreSQL 16 (TLS), MySQL 8.4 and MariaDB 11.4 run in Docker with CI's images and settings. Use `quick`, `rust` or `app` to run a part. Build folders are kept between runs. Set `HDS_TEST_PYTHON` so the notebook tests run instead of skipping.

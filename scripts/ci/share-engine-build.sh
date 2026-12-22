#!/usr/bin/env bash
# Make the debug and release Flutter builds share one Rust build folder.
#   scripts/ci/share-engine-build.sh            # prints the shared folder
# With CARGOKIT_RUST_RELEASE=1, cargokit builds the engine (crates/bridge)
# with `cargo build --release` in every Flutter build mode, each mode in its
# own folder under
# apps/desktop/build/linux/x64/<mode>/plugins/hds_bridge/cargokit_build. Both
# are pointed at apps/desktop/build/linux/x64/engine-release, so the engine is
# compiled once: for the end-to-end tests (debug app, release engine) and then
# reused by the release build. The background runtime is built into the same
# folder (ADR-0056).
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
base="$root/apps/desktop/build/linux/x64"
shared="$base/engine-release"
mkdir -p "$shared"
for mode in debug release; do
  dir="$base/$mode/plugins/hds_bridge"
  mkdir -p "$dir"
  link="$dir/cargokit_build"
  if [[ -L "$link" ]]; then continue; fi
  if [[ -e "$link" ]]; then rm -rf "$link"; fi
  ln -s "$shared" "$link"
done
echo "$shared"

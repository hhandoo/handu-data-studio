#!/usr/bin/env bash
# Smoke test a Linux release bundle before it is kept for a release.
#   scripts/ci/smoke-bundle.sh <bundle-folder>
# Checks that it is a release (AOT) build with every library resolvable, that
# the background runtime reports the workspace version, and that the app
# starts and keeps running for 15 seconds under a virtual display, with its
# own empty home folder so no real user data is touched.
set -euo pipefail
bundle="$(cd "$1" && pwd)"
root="$(cd "$(dirname "$0")/../.." && pwd)"
version="$(awk '/^\[workspace.package\]/{f=1;next} /^\[/{f=0} f && /^version *=/{gsub(/"/,"",$3); print $3; exit}' "$root/Cargo.toml")"
fail() { echo "::error::smoke test: $*"; exit 1; }

for f in handu_forge lib/hds-runtime lib/libapp.so lib/libflutter_linux_gtk.so lib/libhds_bridge.so; do
  [[ -f "$bundle/$f" ]] || fail "missing $f"
done
[[ -x "$bundle/handu_forge" && -x "$bundle/lib/hds-runtime" ]] || fail "binaries are not executable"
# A debug build carries the kernel snapshot; an AOT (release) build has lib/libapp.so instead.
[[ ! -e "$bundle/data/flutter_assets/kernel_blob.bin" ]] || fail "not a release build (kernel_blob.bin present)"

missing="$(for f in "$bundle/handu_forge" "$bundle"/lib/*.so "$bundle/lib/hds-runtime"; do
  LD_LIBRARY_PATH="$bundle/lib" ldd "$f" | grep 'not found' | sed "s|^|${f#"$bundle"/}: |" || true
done)"
[[ -z "$missing" ]] || fail "unresolved libraries:
$missing"

got="$("$bundle/lib/hds-runtime" --version)"
[[ "$got" == "hds-runtime $version" ]] || fail "runtime reports '$got', expected 'hds-runtime $version'"

home="$(mktemp -d)"; trap 'rm -rf "$home"' EXIT
set +e
HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" XDG_CACHE_HOME="$home/.cache" \
  timeout --kill-after=5 15 xvfb-run -a "$bundle/handu_forge" > "$home/app.log" 2>&1
rc=$?
set -e
if [[ $rc -ne 124 ]]; then
  cat "$home/app.log"
  fail "the app exited with $rc within 15 seconds"
fi
echo "smoke test passed: release build, libraries resolved, runtime $version, app ran 15 s"

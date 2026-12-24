#!/usr/bin/env bash
# Smoke test a Linux release bundle before it is kept for a release.
#   scripts/ci/smoke-bundle.sh <bundle-folder>
# Checks that it is a release (AOT) build with every library resolvable, that
# the background runtime reports the workspace version, that the versions the
# app lists in Settings > About > Components (`handu_forge --print-components`)
# match the bundle's own files, and that the app starts and keeps running for
# 15 seconds under a virtual display, with its own empty home folder so no
# real user data is touched.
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

# Android's JNI helper needs a JVM no user has at the build machine's path (HDS-142).
[[ ! -e "$bundle/lib/libdartjni.so" ]] || fail "lib/libdartjni.so is in the bundle"

missing="$(for f in "$bundle/handu_forge" "$bundle"/lib/*.so "$bundle/lib/hds-runtime"; do
  LD_LIBRARY_PATH="$bundle/lib" ldd "$f" | grep 'not found' | sed "s|^|${f#"$bundle"/}: |" || true
done)"
[[ -z "$missing" ]] || fail "unresolved libraries:
$missing"

got="$("$bundle/lib/hds-runtime" --version)"
[[ "$got" == "hds-runtime $version" ]] || fail "runtime reports '$got', expected 'hds-runtime $version'"

home="$(mktemp -d)"; trap 'rm -rf "$home"' EXIT
run_app() {
  HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" XDG_CACHE_HOME="$home/.cache" \
    "$@"
}

# ---- Settings > About > Components against the bundle's files -----------------
# A runtime the bundle carries (python, jre, spark) must be listed with the
# version its own files name; one it lacks must be listed as not bundled.
components="$(run_app timeout --kill-after=5 60 xvfb-run -a "$bundle/handu_forge" --print-components 2>"$home/components.log")" \
  || { cat "$home/components.log"; fail "handu_forge --print-components failed"; }
expect() { # name version-or-empty (empty: not bundled)
  local line got
  line="$(grep -m1 -F -- "  $1: " <<<"$components")" || fail "the components list has no $1 row:
$components"
  got="${line#"  $1: "}" # "version (note)" as the app lists it
  if [[ -z "$2" ]]; then
    [[ "$got" == "— (not bundled in this build)" ]] || fail "$1 is not in the bundle but is listed as '$got'"
  else
    [[ "$got" == "$2 ("* ]] || fail "$1 is listed as '$got', but the bundle's files say $2"
  fi
}
expect "handuFORGE engine" "$version"
expect "Background runtime (hds-runtime)" "$version"
py="$bundle/python/bin/python3"
if [[ -d "$bundle/python" ]]; then
  [[ -x "$py" ]] || fail "python/bin/python3 is missing"
  pyv="$("$py" --version 2>&1)"; expect Python "${pyv#Python }"
  for pkg in ipykernel pandas pyarrow; do
    meta=("$bundle"/python/lib/python3.*/site-packages/"$pkg"-*.dist-info)
    [[ ${#meta[@]} -eq 1 && -d "${meta[0]}" ]] || fail "the bundled Python has no single $pkg-*.dist-info"
    v="${meta[0]##*/"$pkg"-}"; expect "$pkg" "${v%.dist-info}"
  done
else
  for name in Python ipykernel pandas pyarrow; do expect "$name" ""; done
fi
if [[ -d "$bundle/jre" ]]; then
  jv="$(sed -n 's/^JAVA_RUNTIME_VERSION="\(.*\)"$/\1/p' "$bundle/jre/release")"
  [[ -n "$jv" ]] || fail "jre/release names no JAVA_RUNTIME_VERSION"
  expect "Java runtime" "$jv"
else
  expect "Java runtime" ""
fi
if [[ -d "$bundle/spark" ]]; then
  read -r word sv _ < "$bundle/spark/RELEASE"
  [[ "$word" == Spark && -n "$sv" ]] || fail "spark/RELEASE names no Spark version"
  expect "Apache Spark" "$sv"
else
  expect "Apache Spark" ""
fi
# The toolchain the workflow pins, when it says which.
if [[ -n "${FLUTTER_VERSION:-}" ]]; then expect Flutter "$FLUTTER_VERSION"; fi
if [[ -n "${RUST_VERSION:-}" ]]; then expect "Rust compiler" "$RUST_VERSION"; fi
if grep -F -e ': — (unavailable' -e '(not recorded by this build)' <<<"$components"; then
  fail "a component's version could not be read"
fi
echo "components listed as the bundle's files say:"
sed -n '/^Bundled runtimes$/,/^$/p' <<<"$components"

set +e
run_app timeout --kill-after=5 15 xvfb-run -a "$bundle/handu_forge" > "$home/app.log" 2>&1
rc=$?
set -e
if [[ $rc -ne 124 ]]; then
  cat "$home/app.log"
  fail "the app exited with $rc within 15 seconds"
fi
echo "smoke test passed: release build, libraries resolved, runtime $version, components match the bundle, app ran 15 s"

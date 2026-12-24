#!/usr/bin/env bash
# Check the versions a Windows or macOS app lists (`--print-components`).
#   scripts/ci/check-components.sh <version> <program>
# These packages carry no Python, Java, Spark or background runtime
# (ADR-0060), so each must be listed as not bundled. The Linux bundle has its
# own check in smoke-bundle.sh.
set -euo pipefail
version="$1"; program="$2"
fail() { echo "::error::components: $*"; exit 1; }
list="$(mktemp)"
"$program" --print-components > "$list" & pid=$!
for _ in $(seq 1 60); do kill -0 "$pid" 2>/dev/null || break; sleep 1; done
if kill -0 "$pid" 2>/dev/null; then kill "$pid"; fail "--print-components did not finish within 60 seconds"; fi
wait "$pid" || fail "--print-components failed: $(cat "$list")"
tr -d '\r' < "$list" > "$list.txt"
cat "$list.txt"
expect() { # name, start of the text after it
  grep -qF -- "  $1: $2" "$list.txt" || fail "$1 is not listed as '$2'"
}
expect "handuFORGE engine" "$version ("
for name in "Background runtime (hds-runtime)" Python ipykernel pandas pyarrow "Java runtime" "Apache Spark"; do
  expect "$name" "— (not bundled in this build)"
done
if [[ -n "${FLUTTER_VERSION:-}" ]]; then expect Flutter "$FLUTTER_VERSION ("; fi
if [[ -n "${RUST_VERSION:-}" ]]; then expect "Rust compiler" "$RUST_VERSION ("; fi
if grep -F -e ': — (unavailable' -e '(not recorded by this build)' "$list.txt"; then fail "a version could not be read"; fi
rm -f "$list" "$list.txt"

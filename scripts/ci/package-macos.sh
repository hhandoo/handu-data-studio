#!/usr/bin/env bash
# Make the macOS .dmg from the release build, mount it and check the app in it.
#   scripts/ci/package-macos.sh <notices file> <outdir>     (on macOS)
# Requires: flutter build macos --release already run.
# Produces handu-forge-<version>-macos-<arch>.dmg with an ad-hoc signature: it
# is not signed by a known developer nor notarised (ADR-0060). FLUTTER_VERSION
# and RUST_VERSION, when set, are checked against the versions the app lists.
set -euo pipefail
notices="$1"; mkdir -p "$2"; out="$(cd "$2" && pwd)"
root="$(cd "$(dirname "$0")/../.." && pwd)"
version="$(awk '/^\[workspace.package\]/{f=1;next} /^\[/{f=0} f && /^version *=/{gsub(/"/,"",$3); print $3; exit}' "$root/Cargo.toml")"
app="$root/apps/desktop/build/macos/Build/Products/Release/handuFORGE.app"
fail() { echo "::error::macOS package: $*"; exit 1; }
[[ -d "$app" ]] || fail "no app at $app"
work="$(mktemp -d)"; mnt="$work/mnt"
trap 'hdiutil detach "$mnt" -force >/dev/null 2>&1 || true; rm -rf "$work"' EXIT

# Adding files breaks the seal of the build's own signature: sign again.
# The frameworks inside keep theirs.
cp "$notices" "$app/Contents/Resources/THIRD_PARTY_NOTICES.txt"
cp "$root/LICENSE" "$root/NOTICE" "$app/Contents/Resources/"
codesign --force --sign - --options runtime --entitlements "$root/apps/desktop/macos/Runner/Release.entitlements" "$app"
"$root/scripts/package/macos.sh" "$version" "$out"
dmg="$(ls "$out/handu-forge-$version-macos-"*.dmg)"

# ---- Check the app as users get it -------------------------------------------
mkdir -p "$mnt"
hdiutil attach "$dmg" -nobrowse -readonly -mountpoint "$mnt" >/dev/null
got="$mnt/handuFORGE.app"
codesign --verify --deep --strict --verbose=2 "$got" || fail "the signature is broken"
signature="$(codesign -d --entitlements - --verbose=2 "$got" 2>&1)"
grep -q 'flags=.*runtime' <<<"$signature" || fail "the hardened runtime is off"
if grep -q 'app-sandbox' <<<"$signature"; then fail "the app is sandboxed"; fi
echo "Gatekeeper's answer (a rejection is expected without a Developer ID):"
spctl -a -t exec -vv "$got" 2>&1 || true
[[ -f "$got/Contents/Resources/THIRD_PARTY_NOTICES.txt" ]] || fail "no third-party notices"
export HDS_DATA_DIR="$work/data"
"$root/scripts/ci/check-components.sh" "$version" "$got/Contents/MacOS/handuFORGE"
"$got/Contents/MacOS/handuFORGE" & pid=$!
sleep 15
kill -0 "$pid" 2>/dev/null || fail "the app stopped within 15 seconds"
kill "$pid"; wait "$pid" 2>/dev/null || true
echo "macOS package passed: signature intact, components listed, app ran 15 s: $(basename "$dmg")"

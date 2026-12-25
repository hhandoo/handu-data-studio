#!/usr/bin/env bash
# Make the Windows installer from the release build, install it and check it.
#   scripts/ci/package-windows.sh <notices file> <outdir>     (Git Bash, on Windows)
# Requires: flutter build windows --release already run.
# Produces handu-forge-<version>-windows-x64-setup.exe, not code-signed
# (ADR-0060). FLUTTER_VERSION and RUST_VERSION, when set, are checked against
# the versions the installed app lists.
set -euo pipefail
notices="$1"; mkdir -p "$2"; out="$(cd "$2" && pwd)"
root="$(cd "$(dirname "$0")/../.." && pwd)"
version="$(awk '/^\[workspace.package\]/{f=1;next} /^\[/{f=0} f && /^version *=/{gsub(/"/,"",$3); print $3; exit}' "$root/Cargo.toml")"
name="handu-forge-$version-windows-x64-setup"
bundle="$root/apps/desktop/build/windows/x64/runner/Release"
fail() { echo "::error::Windows package: $*"; exit 1; }
work="$(mktemp -d)"

for f in handu_forge.exe flutter_windows.dll hds_bridge.dll data/app.so vcruntime140.dll vcruntime140_1.dll msvcp140.dll; do
  [[ -f "$bundle/$f" ]] || fail "the build has no $f"
done
[[ ! -e "$bundle/dartjni.dll" ]] || fail "dartjni.dll is in the build (HDS-142)"
cp "$notices" "$bundle/THIRD_PARTY_NOTICES.txt"
cp "$root/LICENSE" "$root/NOTICE" "$bundle/"

# A fixed Inno Setup, checked against its SHA-256.
"$root/scripts/package/fetch_pinned.sh" \
  https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe \
  sha256 a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c "$work/innosetup.exe"
# From here on, options such as /DIR=... are not paths for Git Bash to
# translate. Not before: curl, a Windows program, needs its -o path translated.
export MSYS2_ARG_CONV_EXCL='*'
"$work/innosetup.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER "/DIR=$(cygpath -w "$work/inno")"
"$work/inno/ISCC.exe" "/DAppVersion=$version" "/DSourceDir=$(cygpath -w "$bundle")" "/DOutputDir=$(cygpath -w "$out")" \
  "/DOutputBase=$name" "$(cygpath -w "$root/scripts/package/windows.iss")"
[[ -s "$out/$name.exe" ]] || fail "Inno Setup made no $name.exe"

# ---- Install it and run what was installed -----------------------------------
app="$work/app"
"$out/$name.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER "/DIR=$(cygpath -w "$app")"
[[ -f "$app/handu_forge.exe" && -f "$app/THIRD_PARTY_NOTICES.txt" ]] || fail "the installer did not install the app"
HDS_DATA_DIR="$(cygpath -w "$work/data")"; export HDS_DATA_DIR
"$root/scripts/ci/check-components.sh" "$version" "$app/handu_forge.exe"
"$app/handu_forge.exe" & pid=$!
sleep 15
kill -0 "$pid" 2>/dev/null || fail "the installed app stopped within 15 seconds"
kill "$pid"; wait "$pid" 2>/dev/null || true
"$app/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
echo "Windows package passed: installed, components listed, app ran 15 s: $name.exe"

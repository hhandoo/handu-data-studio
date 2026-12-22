#!/usr/bin/env bash
# Package the macOS app bundle as a .dmg.
#   scripts/package/macos.sh <version> <outdir>
# Code signing / notarization run beforehand when credentials are configured.
set -euo pipefail
version="$1"; out="$2"
root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$(find "$root/apps/desktop/build/macos/Build/Products/Release" -maxdepth 1 -name '*.app' | head -1)"
[[ -d "$app" ]] || { echo "no .app found; run flutter build macos --release" >&2; exit 1; }
case "$(uname -m)" in arm64) arch=arm64 ;; x86_64) arch=x64 ;; *) echo "unsupported arch" >&2; exit 1 ;; esac
mkdir -p "$out"
stage="$(mktemp -d)"; trap 'rm -rf "$stage"' EXIT
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
# hdiutil fails now and then on CI machines ("Resource busy"): try again.
for attempt in 1 2 3; do
  hdiutil create -volname "handuFORGE" -srcfolder "$stage" -ov -format UDZO "$out/handu-forge-$version-macos-$arch.dmg" && exit 0
  echo "hdiutil failed (attempt $attempt), retrying" >&2; sleep 10
done
exit 1

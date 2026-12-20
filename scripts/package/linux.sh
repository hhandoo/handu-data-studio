#!/usr/bin/env bash
# Package the Linux release bundle as an AppImage and a .deb.
#   scripts/package/linux.sh <version> <outdir>
# Requires: flutter build linux --release already run; appimagetool on PATH;
# dpkg-deb. APPIMAGE_RUNTIME may name a checked AppImage runtime file, so
# appimagetool does not download one itself. Produces handu-data-studio-<version>-linux-x64.{AppImage,deb}.
set -euo pipefail
version="$1"; out="$(realpath -m "$2")"
root="$(cd "$(dirname "$0")/../.." && pwd)"
bundle="$root/apps/desktop/build/linux/x64/release/bundle"
bin="handu_data_studio"
name="handu-data-studio-$version-linux-x64"
[[ -x "$bundle/$bin" ]] || { echo "missing $bundle/$bin; run flutter build linux --release" >&2; exit 1; }
mkdir -p "$out"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT

# ---- AppImage ---------------------------------------------------------------
app="$work/AppDir"
mkdir -p "$app/usr/lib/handu-data-studio" "$app/usr/share/applications" "$app/usr/share/icons/hicolor/256x256/apps"
cp -a "$bundle/." "$app/usr/lib/handu-data-studio/"
install -m 0644 "$root/scripts/package/assets/handu-data-studio.desktop" "$app/usr/share/applications/"
install -m 0644 "$root/scripts/package/assets/handu-data-studio.desktop" "$app/"
install -m 0644 "$root/scripts/package/assets/handu-data-studio.png" "$app/usr/share/icons/hicolor/256x256/apps/"
install -m 0644 "$root/scripts/package/assets/handu-data-studio.png" "$app/"
cat > "$app/AppRun" <<'RUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/lib/handu-data-studio/handu_data_studio" "$@"
RUN
chmod +x "$app/AppRun"
runtime_args=()
if [[ -n "${APPIMAGE_RUNTIME:-}" ]]; then runtime_args=(--runtime-file "$APPIMAGE_RUNTIME"); fi
ARCH=x86_64 appimagetool --no-appstream "${runtime_args[@]}" "$app" "$out/$name.AppImage"

# ---- .deb -------------------------------------------------------------------
deb="$work/deb"
mkdir -p "$deb/DEBIAN" "$deb/opt/handu-data-studio" "$deb/usr/bin" "$deb/usr/share/applications" "$deb/usr/share/icons/hicolor/256x256/apps"
cp -a "$bundle/." "$deb/opt/handu-data-studio/"
ln -s /opt/handu-data-studio/$bin "$deb/usr/bin/handu-data-studio"
install -m 0644 "$root/scripts/package/assets/handu-data-studio.desktop" "$deb/usr/share/applications/"
install -m 0644 "$root/scripts/package/assets/handu-data-studio.png" "$deb/usr/share/icons/hicolor/256x256/apps/"
deb_version="${version/-/\~}"
cat > "$deb/DEBIAN/control" <<CTRL
Package: handu-data-studio
Version: $deb_version
Section: devel
Priority: optional
Architecture: amd64
Maintainer: Handu Corporation
Depends: libgtk-3-0, libsecret-1-0
Description: handu Data Studio - Model. Connect. Explore.
 Local-first data modeling, database connections, SQL and data exploration.
CTRL
dpkg-deb --build --root-owner-group "$deb" "$out/$name.deb"
ls -l "$out"

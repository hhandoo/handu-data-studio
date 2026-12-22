#!/usr/bin/env bash
# Package the Linux release bundle as an AppImage and a .deb.
#   scripts/package/linux.sh <version> <outdir>
# Requires: flutter build linux --release already run; cargo (all crates
# fetched: cargo fetch --locked); python3 and
# flutter (third-party notices, SBOM); appimagetool on PATH unless
# SKIP_APPIMAGE=1; dpkg-deb. APPIMAGE_RUNTIME may name a checked AppImage
# runtime file, so appimagetool does not download one itself.
# HDS_BUNDLE_PYTHON=0 leaves out the bundled Python (ADR-0051), which
# otherwise is downloaded and checked against its pins by bundle_python.sh.
# HDS_BUNDLE_SPARK=0 leaves out the bundled JRE and Spark (ADR-0053), which
# otherwise are downloaded and checked by bundle_spark.sh.
# Produces handu-forge-<version>-linux-x64.{AppImage,deb} and
# handu-forge-<version>-sbom.cdx.json (ADR-0046).
#
# The packages install program files only. User data lives in each user's
# data folder and is neither created nor removed by install, upgrade or
# uninstall.
set -euo pipefail
version="$1"; out="$(realpath -m "$2")"
root="$(cd "$(dirname "$0")/../.." && pwd)"
bundle="$root/apps/desktop/build/linux/x64/release/bundle"
bin="handu_forge"
name="handu-forge-$version-linux-x64"
[[ -x "$bundle/$bin" ]] || { echo "missing $bundle/$bin; run flutter build linux --release" >&2; exit 1; }
mkdir -p "$out"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT

# ---- Background runtime, notices, SBOM (ADR-0046) --------------------------
# hds-runtime goes into the bundle's lib folder, where the app looks for it.
# HDS_RUNTIME_PREBUILT=1 keeps the one already there: CI builds and tests the
# bundle with it, and the release packages that tested bundle as it is.
if [[ "${HDS_RUNTIME_PREBUILT:-}" == 1 ]]; then
  [[ -x "$bundle/lib/hds-runtime" ]] || { echo "HDS_RUNTIME_PREBUILT=1 but $bundle/lib/hds-runtime is missing" >&2; exit 1; }
else
  (cd "$root" && cargo build --locked --release -p hds-service --bin hds-runtime)
  install -m 0755 "$root/target/release/hds-runtime" "$bundle/lib/hds-runtime"
fi
python3 "$root/scripts/release/third_party.py" check
python3 "$root/scripts/release/third_party.py" notices "$bundle/THIRD_PARTY_NOTICES.txt"
# The app's own Python for notebooks and Python activities (ADR-0051).
if [[ "${HDS_BUNDLE_PYTHON:-1}" != 0 ]]; then
  "$root/scripts/package/bundle_python.sh" "$bundle" linux-x64
  printf '\nThe bundled Python runtime and its packages are listed, with their licences,\nin python/THIRD_PARTY_PYTHON.txt.\n' >> "$bundle/THIRD_PARTY_NOTICES.txt"
else
  rm -rf "$bundle/python"
fi
# A JRE and Spark for hds.spark() and Spark activities (ADR-0053).
if [[ "${HDS_BUNDLE_SPARK:-1}" != 0 ]]; then
  "$root/scripts/package/bundle_spark.sh" "$bundle" linux-x64
  printf '\nThe bundled Eclipse Temurin JRE and Apache Spark, with their licences, are\ndescribed in spark/THIRD_PARTY_SPARK.txt.\n' >> "$bundle/THIRD_PARTY_NOTICES.txt"
else
  rm -rf "$bundle/jre" "$bundle/spark"
fi
install -m 0644 "$root/LICENSE" "$root/NOTICE" "$bundle/"
python3 "$root/scripts/release/third_party.py" sbom "$out/handu-forge-$version-sbom.cdx.json"

# ---- AppImage ---------------------------------------------------------------
app="$work/AppDir"
mkdir -p "$app/usr/lib/handu-forge" "$app/usr/share/applications" "$app/usr/share/icons/hicolor/256x256/apps" "$app/usr/share/icons/hicolor/512x512/apps"
cp -a "$bundle/." "$app/usr/lib/handu-forge/"
install -m 0644 "$root/scripts/package/assets/handu-forge.desktop" "$app/usr/share/applications/"
install -m 0644 "$root/scripts/package/assets/handu-forge.desktop" "$app/"
install -m 0644 "$root/scripts/package/assets/handu-forge.png" "$app/usr/share/icons/hicolor/256x256/apps/"
install -m 0644 "$root/scripts/package/assets/handu-forge-512.png" "$app/usr/share/icons/hicolor/512x512/apps/handu-forge.png"
install -m 0644 "$root/scripts/package/assets/handu-forge.png" "$app/"
cat > "$app/AppRun" <<'RUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/lib/handu-forge/handu_forge" "$@"
RUN
chmod +x "$app/AppRun"
runtime_args=()
if [[ -n "${APPIMAGE_RUNTIME:-}" ]]; then runtime_args=(--runtime-file "$APPIMAGE_RUNTIME"); fi
if [[ "${SKIP_APPIMAGE:-}" != 1 ]]; then
  # appimagetool is itself an AppImage: it extracts and runs itself, so the
  # build machine needs no FUSE.
  ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 appimagetool --no-appstream "${runtime_args[@]}" "$app" "$out/$name.AppImage"
fi

# ---- .deb -------------------------------------------------------------------
deb="$work/deb"
mkdir -p "$deb/DEBIAN" "$deb/opt/handu-forge" "$deb/usr/bin" "$deb/usr/share/applications" "$deb/usr/share/icons/hicolor/256x256/apps" "$deb/usr/share/icons/hicolor/512x512/apps"
cp -a "$bundle/." "$deb/opt/handu-forge/"
ln -s /opt/handu-forge/$bin "$deb/usr/bin/handu-forge"
install -m 0644 "$root/scripts/package/assets/handu-forge.desktop" "$deb/usr/share/applications/"
install -m 0644 "$root/scripts/package/assets/handu-forge.png" "$deb/usr/share/icons/hicolor/256x256/apps/"
install -m 0644 "$root/scripts/package/assets/handu-forge-512.png" "$deb/usr/share/icons/hicolor/512x512/apps/handu-forge.png"
# Installed before the rename (ADR-0055), the app lived in
# /opt/handu-data-studio; a background-runtime unit written then still names
# that folder, so it stays as a link to the new one.
ln -s handu-forge "$deb/opt/handu-data-studio"
deb_version="${version/-/\~}"
cat > "$deb/DEBIAN/control" <<CTRL
Package: handu-forge
Version: $deb_version
Section: devel
Priority: optional
Architecture: amd64
Maintainer: Handu Corporation
Replaces: handu-data-studio
Conflicts: handu-data-studio
Provides: handu-data-studio
Depends: libgtk-3-0, libsecret-1-0
Description: handuFORGE - Model. Connect. Explore.
 Local-first data modeling, database connections, SQL and data exploration.
CTRL
# Before an upgrade or removal, ask running background runtimes to stop: on
# SIGTERM they start nothing new and let runs in progress finish (up to 60 s).
# A user's systemd unit starts the new runtime again. User data is left alone.
cat > "$deb/DEBIAN/prerm" <<'PRERM'
#!/bin/sh
set -e
if command -v pkill >/dev/null 2>&1; then
  pkill -TERM -x hds-runtime || true
  i=0
  while pgrep -x hds-runtime >/dev/null 2>&1 && [ "$i" -lt 90 ]; do sleep 1; i=$((i + 1)); done
fi
exit 0
PRERM
chmod 0755 "$deb/DEBIAN/prerm"
dpkg-deb --build --root-owner-group "$deb" "$out/$name.deb"
ls -l "$out"

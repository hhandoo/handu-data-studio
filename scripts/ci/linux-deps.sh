#!/usr/bin/env bash
# Make sure the system packages that CI and the release need are installed.
#   scripts/ci/linux-deps.sh
# On a GitHub-hosted runner this installs them. On a self-hosted runner that
# already has them it does nothing, so it needs no root; if any is missing it
# installs them when passwordless sudo is available, and otherwise names the
# missing packages and fails.
set -euo pipefail
packages=(
  # Rust crates: credential vault (libsecret, D-Bus), TLS test certificates.
  pkg-config libsecret-1-dev libdbus-1-dev openssl
  # Flutter desktop build and the native-assets packages (HDS-108).
  clang cmake ninja-build libgtk-3-dev libx11-dev libxi-dev liblzma-dev libstdc++-12-dev
  # End-to-end test on a virtual display.
  xvfb
  # Packaging: .deb (appimagetool runs without FUSE, see linux.sh).
  dpkg-dev
  # Downloads and archives.
  curl xz-utils
)
missing=()
for p in "${packages[@]}"; do
  status="$(dpkg-query -W -f='${Status}' "$p" 2>/dev/null || true)"
  [[ "$status" == "install ok installed" ]] || missing+=("$p")
done
if [[ ${#missing[@]} -eq 0 ]]; then
  echo "all ${#packages[@]} system packages are installed"
  exit 0
fi
echo "missing: ${missing[*]}"
if [[ $EUID -eq 0 ]]; then sudo=(); elif sudo -n true 2>/dev/null; then sudo=(sudo -n); else
  echo "::error::Install these packages on the runner (no passwordless sudo here): ${missing[*]}"
  exit 1
fi
"${sudo[@]}" apt-get update
"${sudo[@]}" env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${missing[@]}"

#!/usr/bin/env bash
# Put the pinned appimagetool and AppImage runtime in a folder.
#   scripts/package/appimage_tools.sh <dir>
# Writes <dir>/appimagetool and <dir>/runtime-x86_64. Both are checked against
# the SHA-256 below and cached by HDS_DOWNLOAD_CACHE when it is set.
# appimagetool is a fixed release; the runtime has no versioned releases, so
# the reviewed one is pinned and the build fails if upstream replaces it
# (update the hash after reviewing the new one).
set -euo pipefail
dir="$(realpath -m "$1")"; here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$dir"
"$here/fetch_pinned.sh" https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
  sha256 ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 "$dir/appimagetool"
"$here/fetch_pinned.sh" https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64 \
  sha256 617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46 "$dir/runtime-x86_64"
chmod 0755 "$dir/appimagetool"

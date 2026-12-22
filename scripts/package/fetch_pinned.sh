#!/usr/bin/env bash
# Download a pinned file and check it, reusing a cached copy when there is one.
#   scripts/package/fetch_pinned.sh <url> <algo: sha256|sha512> <checksum> <dest>
# HDS_DOWNLOAD_CACHE names a folder that keeps verified downloads between runs
# (the release workflow restores it with actions/cache). A cached file is used only if it still matches
# its pinned checksum, and a download is cached only after it matches.
set -euo pipefail
url="$1"; algo="$2"; sum="$3"; dest="$4"
case "$algo" in sha256|sha512) ;; *) echo "unsupported checksum $algo" >&2; exit 1;; esac
check() { echo "$sum  $1" | "${algo}sum" -c --quiet - >/dev/null 2>&1; }
cache="${HDS_DOWNLOAD_CACHE:-}"
if [[ -n "$cache" ]]; then
  cached="$cache/$algo-$sum"
  if [[ -f "$cached" ]] && check "$cached"; then
    cp "$cached" "$dest"
    echo "using cached $(basename "$url")"
    exit 0
  fi
fi
curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$dest" "$url"
check "$dest" || { echo "$(basename "$url") does not match its pinned ${algo^^}" >&2; exit 1; }
if [[ -n "$cache" ]]; then
  mkdir -p "$cache"
  cp "$dest" "$cached.part" && mv "$cached.part" "$cached"
fi

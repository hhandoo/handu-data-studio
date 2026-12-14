#!/usr/bin/env bash
# Verifies that the Rust workspace version and the Flutter app version agree,
# and (optionally) that they match a release tag such as v1.2.3 or v1.3.0-rc.1.
#
#   scripts/check_version.sh            # consistency only
#   scripts/check_version.sh v1.2.3     # also compare with the tag
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"

cargo_version="$(awk '/^\[workspace.package\]/{f=1;next} /^\[/{f=0} f && /^version *=/{gsub(/"/,"",$3); print $3; exit}' "$root/Cargo.toml")"
pubspec_version="$(awk '/^version:/{print $2; exit}' "$root/apps/desktop/pubspec.yaml")"
pubspec_semver="${pubspec_version%%+*}"

if [[ -z "$cargo_version" || -z "$pubspec_semver" ]]; then
  echo "error: could not read versions (Cargo.toml='$cargo_version', pubspec.yaml='$pubspec_version')" >&2
  exit 1
fi

if [[ "$cargo_version" != "$pubspec_semver" ]]; then
  echo "error: Cargo.toml version $cargo_version != apps/desktop/pubspec.yaml version $pubspec_semver" >&2
  exit 1
fi

if [[ $# -ge 1 ]]; then
  tag="${1#refs/tags/}"
  if [[ "${tag#v}" != "$cargo_version" ]]; then
    echo "error: tag $tag does not match version $cargo_version" >&2
    exit 1
  fi
fi

echo "version $cargo_version OK"

#!/usr/bin/env bash
# Put the app's own Python into a release bundle (ADR-0051).
#   scripts/package/bundle_python.sh <bundle-dir> [platform]
# platform: linux-x64 (the only one built so far).
#
# Runs at packaging time, never in the app. It downloads the pinned
# python-build-standalone runtime from its GitHub release and refuses it
# unless its SHA-256 matches python-runtime.lock. It then installs the
# hash-pinned wheels of python-requirements-<platform>.txt (ipykernel, pandas,
# pyarrow and their dependencies) from PyPI with --require-hashes.
# HDS_DOWNLOAD_CACHE keeps the verified runtime between runs (fetch_pinned.sh). The result
# is <bundle-dir>/python, where the app looks for it (python::bundled_candidate),
# with THIRD_PARTY_PYTHON.txt listing the runtime and package licences.
set -euo pipefail
bundle="$(realpath -m "$1")"
platform="${2:-linux-x64}"
here="$(cd "$(dirname "$0")" && pwd)"
lock="$here/python-runtime.lock"
reqs="$here/python-requirements-$platform.txt"
[[ -d "$bundle" ]] || { echo "no bundle folder $bundle" >&2; exit 1; }
[[ -f "$reqs" ]] || { echo "no pinned packages for $platform" >&2; exit 1; }
read -r _ release file sha < <(grep -E "^${platform}[[:space:]]" "$lock") \
  || { echo "no pinned runtime for $platform" >&2; exit 1; }

work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
url="https://github.com/astral-sh/python-build-standalone/releases/download/$release/${file//+/%2B}"
"$here/fetch_pinned.sh" "$url" sha256 "$sha" "$work/runtime.tar.gz"

rm -rf "$bundle/python"
tar -xzf "$work/runtime.tar.gz" -C "$work"
mv "$work/python" "$bundle/python"
py="$bundle/python/bin/python3"
# The runtime's dbm.bsddb module links Berkeley DB 6, which is AGPL-3.0. The
# app never uses it, and Python's dbm falls back to its pure-Python store
# without it, so it is not shipped (licence review, 2026-12-22).
rm -f "$bundle"/python/lib/python3.*/lib-dynload/_dbm.*.so
"$py" -I -m pip install --quiet --no-cache-dir --disable-pip-version-check --root-user-action=ignore \
  --require-hashes --only-binary :all: --no-deps -r "$reqs"
# Bytecode is compiled now, checked by hash, not timestamp: the AppImage is
# read-only and copying changes timestamps, so nothing is compiled at start.
"$py" -I -m compileall -q -j 0 --invalidation-mode unchecked-hash "$bundle/python/lib" >/dev/null
"$py" -I -c 'import ipykernel, pandas, pyarrow' \
  || { echo "the bundled Python cannot import its packages" >&2; exit 1; }

# Licences of everything bundled.
"$py" -I - "$bundle/python/THIRD_PARTY_PYTHON.txt" "$release" <<'PY'
import sys, sysconfig
from importlib import metadata
out, release = sys.argv[1], sys.argv[2]
lines = [
    "Python runtime and packages bundled with handuFORGE",
    "",
    f"CPython {sys.version.split()[0]} built by python-build-standalone release {release}",
    "https://github.com/astral-sh/python-build-standalone. CPython's own licence (PSF-2.0)",
    "is in lib/python3.*/LICENSE.txt. The libraries the runtime links (OpenSSL, libffi,",
    "ncurses, libedit, Tcl/Tk, xz, bzip2, zlib, SQLite, mpdecimal, expat, libuuid, X11/xcb)",
    "are under permissive licences; their texts are listed in python-build-standalone's",
    "release for the version above. The Berkeley DB module (_dbm) is not shipped.",
    "",
]
for d in sorted(metadata.distributions(), key=lambda d: d.metadata["Name"].lower()):
    m = d.metadata
    lic = m.get("License-Expression") or (m.get("License") or "").splitlines()[0:1]
    if isinstance(lic, list):
        lic = lic[0] if lic else ""
    if not lic:
        lic = "; ".join(c.split("::")[-1].strip() for c in m.get_all("Classifier") or [] if c.startswith("License ::")) or "see the package"
    lines.append(f"{m['Name']} {m['Version']}: {lic}")
open(out, "w", encoding="utf-8").write("\n".join(lines) + "\n")
PY
echo "bundled Python $("$py" -I -c 'import sys; print(sys.version.split()[0])') in $bundle/python"

#!/usr/bin/env bash
# Build Rust test programs for Windows from WSL and run them on the PC's Windows.
#
#   scripts/dev/windows-tests.sh hds-file-engine hds-git      # whole crates
#   scripts/dev/windows-tests.sh hds_bridge --test git        # one test program
#
# Finds wrong behaviour on Windows without a CI round. It is not the build CI
# makes: this one uses Zig and the GNU target, CI uses MSVC. It does not cover
# the Flutter app or the installer.
#
# Needs WSL with Windows interop, python3 with pip, and
# `rustup target add x86_64-pc-windows-gnu`. Zig and cargo-zigbuild are
# downloaded from PyPI into the build folder. The first run compiles DuckDB
# (10 to 15 minutes) and the folder grows to about 9 GB: delete it afterwards.
# HDS_WINDOWS_TARGET sets another folder (for example below /dev/shm).
set -uo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$root" || exit 1
[[ $# -gt 0 ]] || { sed -n "2,17p" "$0"; exit 2; }
cmd=/mnt/c/Windows/System32/cmd.exe # not always on PATH, for example under systemd-run
[[ -x "$cmd" ]] || { echo "Windows programs cannot be run from here (WSL interop is needed)"; exit 1; }
args=(); for a in "$@"; do if [[ "$a" == hds* && "${prev:-}" != --test ]]; then args+=(-p "$a"); else args+=("$a"); fi; prev="$a"; done

export CARGO_TARGET_DIR="${HDS_WINDOWS_TARGET:-$root/target/windows-tests}"
tools="$CARGO_TARGET_DIR/tools"; mkdir -p "$tools"
if [[ ! -x "$tools/ziglang/zig" ]]; then
  python3 -m pip download -q --no-deps --only-binary=:all: -d "$tools/wheels" ziglang==0.17.1 cargo-zigbuild==0.25.1 || exit 1
  for w in "$tools"/wheels/*.whl; do python3 -I -m zipfile -e "$w" "$tools" || exit 1; done
  chmod +x "$tools/ziglang/zig" "$tools"/cargo_zigbuild-*/scripts/cargo-zigbuild; rm -rf "$tools/wheels"
fi
zigbuild=("$tools"/cargo_zigbuild-*/scripts/cargo-zigbuild)
export CARGO_ZIGBUILD_ZIG_PATH="$tools/ziglang/zig" PATH="$tools/ziglang:$PATH" ZIG_GLOBAL_CACHE_DIR="$CARGO_TARGET_DIR/zig-cache"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0

log="$CARGO_TARGET_DIR/build.log"
"${zigbuild[0]}" test --no-run --locked --target x86_64-pc-windows-gnu "${args[@]}" 2>&1 | tee "$log"
[[ ${PIPESTATUS[0]} -eq 0 ]] || { echo "=== RESULT windows-tests: FAIL (build)"; exit 1; }
mapfile -t programs < <(grep -oE '\([^()]*\.exe\)' "$log" | tr -d '()')
[[ ${#programs[@]} -gt 0 ]] || { echo "=== RESULT windows-tests: FAIL (no test programs)"; exit 1; }

# An empty folder on a Windows drive: a \\wsl.localhost folder is a network path.
temp="$(cd /mnt/c && "$cmd" /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')"
work="$(mktemp -d "$(wslpath -u "$temp")/hds-tests-XXXXXX")" || exit 1
trap 'rm -rf "$work"' EXIT
fail=0
for p in "${programs[@]}"; do
  [[ "$p" == /* ]] || p="$root/$p"
  echo "=== $(basename "$p")"
  (cd "$work" && "$p") || { echo "=== RESULT $(basename "$p"): FAIL"; fail=1; }
done
if [[ $fail == 0 ]]; then echo "=== RESULT windows-tests: PASS (${#programs[@]} programs)"; else echo "=== RESULT windows-tests: FAIL"; fi
exit $fail

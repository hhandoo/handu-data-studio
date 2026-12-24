#!/usr/bin/env bash
# Compile-check the Rust code for Windows and macOS from Linux.
#   scripts/dev/cross-check.sh [target...]     # default: both targets below
# Runs clippy (which includes cargo check) for every crate and test. C and C++
# sources are not compiled: stand-in compilers write empty files. So this finds
# Rust compile errors and lints in Windows and macOS code, not link errors or
# wrong behaviour, which only a real build on those systems shows.
# Needs: rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
set -uo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$root" || exit 1
targets=("$@"); [[ ${#targets[@]} -gt 0 ]] || targets=(x86_64-pc-windows-gnu aarch64-apple-darwin)
tools="$(mktemp -d)"; trap 'rm -rf "$tools"' EXIT
cat > "$tools/cc" <<'CC'
#!/usr/bin/env bash
# Stand-in C compiler: preprocesses and answers questions with the real one,
# and writes an empty file instead of compiling.
out=
for ((i = 1; i <= $#; i++)); do
  case "${!i}" in
    -E|--version|-v|-dumpmachine|-dumpversion|-print-*) exec cc "$@" ;;
    -o) j=$((i + 1)); out="${!j}" ;;
    -o*) out="${!i#-o}" ;;
  esac
done
[[ -z "$out" ]] || : > "$out"
CC
cat > "$tools/ar" <<'AR'
#!/usr/bin/env bash
for a in "$@"; do case "$a" in *.a|*.lib) printf '!<arch>\n' > "$a"; exit 0 ;; esac; done
AR
chmod +x "$tools/cc" "$tools/ar"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 SDKROOT="$tools" MACOSX_DEPLOYMENT_TARGET=11.0
dir="${CARGO_TARGET_DIR:-$root/target}/cross"; fail=0
for t in "${targets[@]}"; do
  v="${t//-/_}"
  export "CC_$v=$tools/cc" "CXX_$v=$tools/cc" "AR_$v=$tools/ar" "RANLIB_$v=true"
  echo "=== $t"
  if CARGO_TARGET_DIR="$dir" cargo +1.100.1 clippy --workspace --all-targets --locked --keep-going --target "$t" -- -D warnings; then
    echo "=== RESULT cross-check $t: PASS"
  else echo "=== RESULT cross-check $t: FAIL"; fail=1; fi
done
exit $fail

#!/usr/bin/env bash
# Run CI's checks locally (the "rust" and "app" jobs of .github/workflows/ci.yml),
# so a pull request is only opened once everything passes here.
#
#   scripts/dev/verify-local.sh            # every step
#   scripts/dev/verify-local.sh quick      # version, fmt, clippy, Rust tests
#   scripts/dev/verify-local.sh rust       # quick + databases + MSRV
#   scripts/dev/verify-local.sh app        # Dart, licences, audit, e2e, build, smoke
#
# Needs: Rust 1.100.1 (rustup, with the 1.89 toolchain for MSRV), Flutter
# 3.50.3, Docker (PostgreSQL 16, MySQL 8.4 and MariaDB 11.4 run as containers,
# the images CI uses), xvfb-run, openssl, python3, cargo-audit, and the Linux
# build packages in scripts/ci/linux-deps.sh.
# Optional: HDS_TEST_PYTHON=/path/to/python (3.11+ with ipykernel) so the
# notebook tests run instead of skipping.
#
# Unlike CI, the build folders are kept between runs: a rerun after a small
# change takes minutes, not the full hour. Set CARGO_TARGET_DIR to use a
# different Rust build folder.
# shellcheck disable=SC2015 # "check && ok X PASS || ok X FAIL": ok always succeeds
set -uo pipefail
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}" CARGOKIT_RUST_RELEASE=1 CARGOKIT_TOOLCHAIN=1.100.1
R="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$R" || exit 1
what="${1:-all}"
fail=0
step() { echo; echo "=== STEP $1 ($(date -u +%H:%M:%S))"; }
ok() { echo "=== RESULT $1: $2"; [ "$2" = PASS ] || fail=1; }
want() { case "$what" in all) return 0 ;; quick) [ "$1" = quick ] ;; rust) [ "$1" = quick ] || [ "$1" = rust ] ;; app) [ "$1" = app ] ;; *) echo "unknown: $what"; exit 2 ;; esac; }

PGURL="host=127.0.0.1 port=5432 user=hds password=hds-test-pw dbname=hds_test"
MYURL="host=127.0.0.1 port=3306 user=hds password=hds-test-pw dbname=hds_test"
MARIAURL="host=127.0.0.1 port=3307 user=hds password=hds-test-pw dbname=hds_test"

if want quick; then
  step version; scripts/check_version.sh && ok version PASS || ok version FAIL
  step fmt; cargo fmt --all -- --check && ok fmt PASS || ok fmt FAIL
  step clippy; cargo clippy --workspace --all-targets --locked -- -D warnings && ok clippy PASS || ok clippy FAIL
  step rust-tests; cargo test --workspace --locked --no-fail-fast && ok rust-tests PASS || ok rust-tests FAIL
fi

if want rust; then
  step databases
  tls="$(mktemp -d)"
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=hds-test" -keyout "$tls/server.key" -out "$tls/server.crt" 2>/dev/null
  chmod 644 "$tls/server.crt"; chmod 600 "$tls/server.key"
  docker rm -f hds-local-pg hds-local-mysql hds-local-maria >/dev/null 2>&1
  # The postgres image runs as uid 999; give it the key through a copy it owns.
  docker run -d --name hds-local-pg -p 5432:5432 -e POSTGRES_USER=hds -e POSTGRES_PASSWORD=hds-test-pw -e POSTGRES_DB=hds_test \
    -v "$tls:/tls-src:ro" --entrypoint sh postgres:16 -c \
    'mkdir -p /tls && cp /tls-src/* /tls/ && chown postgres /tls/* && chmod 600 /tls/server.key && exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/tls/server.crt -c ssl_key_file=/tls/server.key' >/dev/null
  docker run -d --name hds-local-mysql -p 3306:3306 -e MYSQL_ROOT_PASSWORD=root-test-pw -e MYSQL_DATABASE=hds_test \
    -e MYSQL_USER=hds -e MYSQL_PASSWORD=hds-test-pw mysql:8.4 >/dev/null
  docker run -d --name hds-local-maria -p 3307:3306 -e MARIADB_ROOT_PASSWORD=root-test-pw -e MARIADB_DATABASE=hds_test \
    -e MARIADB_USER=hds -e MARIADB_PASSWORD=hds-test-pw mariadb:11.4 >/dev/null
  for _ in $(seq 1 90); do docker exec hds-local-pg pg_isready -U hds -d hds_test >/dev/null 2>&1 && break; sleep 2; done
  for _ in $(seq 1 90); do docker exec hds-local-mysql mysql -uroot -proot-test-pw -e "SELECT 1" >/dev/null 2>&1 && break; sleep 2; done
  for _ in $(seq 1 90); do docker exec hds-local-maria mariadb -uroot -proot-test-pw -e "SELECT 1" >/dev/null 2>&1 && break; sleep 2; done
  # As in CI ("Allow KILL QUERY and test functions for the test user").
  docker exec hds-local-mysql mysql -uroot -proot-test-pw -e "GRANT PROCESS ON *.* TO 'hds'@'%'; SET GLOBAL log_bin_trust_function_creators = 1" 2>/dev/null
  docker exec hds-local-maria mariadb -uroot -proot-test-pw -e "GRANT PROCESS ON *.* TO 'hds'@'%'; SET GLOBAL log_bin_trust_function_creators = 1"

  step connectors-postgres-mysql8
  HDS_TEST_PG="$PGURL" HDS_TEST_MYSQL="$MYURL" bash -c '
    cargo test -p hds-connectors --locked -- --include-ignored &&
    cargo test -p hds-modeler --locked --test migrate &&
    cargo test -p hds-governance --locked --test quality --test catalog &&
    cargo test -p hds-service --locked --test runtime --test scenario_a' \
    && ok connectors-postgres-mysql8 PASS || ok connectors-postgres-mysql8 FAIL
  step connectors-mariadb
  HDS_TEST_MYSQL="$MARIAURL" bash -c '
    cargo test -p hds-connectors --locked mysql -- --include-ignored &&
    cargo test -p hds-modeler --locked --test migrate mysql &&
    cargo test -p hds-governance --locked --test quality mysql' \
    && ok connectors-mariadb PASS || ok connectors-mariadb FAIL
  docker rm -f hds-local-pg hds-local-mysql hds-local-maria >/dev/null 2>&1; rm -rf "$tls"

  # Its own build folder, as in CI, so it never invalidates the main build.
  step msrv; CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$R/target}-msrv" cargo +1.89 check --workspace --locked && ok msrv PASS || ok msrv FAIL
fi

if want app; then
  step dart
  dfail=0
  for p in packages/design_system packages/data_grid packages/sql_editor apps/desktop; do
    echo "--- $p"
    (cd "$p" && flutter pub get >/dev/null) || dfail=1
    (cd "$p" && find lib test -name '*.dart' -not -path 'lib/src/rust/*' -print0 2>/dev/null | xargs -0 dart format -l 140 --output=none --set-exit-if-changed) || dfail=1
    (cd "$p" && flutter analyze && if [ -d test ]; then flutter test; fi) || dfail=1
  done
  [ $dfail = 0 ] && ok dart PASS || ok dart FAIL

  step licences; (cargo fetch --locked && python3 scripts/release/test_third_party.py && python3 scripts/release/third_party.py check) && ok licences PASS || ok licences FAIL
  step audit; cargo audit && ok audit PASS || ok audit FAIL

  step e2e
  eng=$(scripts/ci/share-engine-build.sh); echo "engine dir $eng"
  (cd apps/desktop && xvfb-run -a flutter test integration_test -d linux) && ok e2e PASS || ok e2e FAIL
  step build; (cd apps/desktop && flutter build linux --release) && ok build PASS || ok build FAIL
  step runtime
  cargo build --locked --release -p hds-service --bin hds-runtime --target x86_64-unknown-linux-gnu --target-dir "$eng" \
    && install -m 0755 "$eng/x86_64-unknown-linux-gnu/release/hds-runtime" apps/desktop/build/linux/x64/release/bundle/lib/hds-runtime \
    && ok runtime PASS || ok runtime FAIL
  step smoke
  FLUTTER_VERSION=3.50.3 RUST_VERSION=1.100.1 scripts/ci/smoke-bundle.sh apps/desktop/build/linux/x64/release/bundle \
    && ok smoke PASS || ok smoke FAIL
fi

echo; echo "=== ALL DONE fail=$fail ($(date -u +%H:%M:%S))"
exit $fail

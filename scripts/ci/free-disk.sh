#!/usr/bin/env bash
# Free disk space on GitHub's hosted Ubuntu runner before large builds.
#   scripts/ci/free-disk.sh
# The runner image has about 14 GB free; the Rust tests plus the MSRV check
# (each compiling DuckDB) need more (HDS-112). This removes preinstalled
# toolchains that no job here uses. Only for GitHub's ephemeral runners: it
# refuses to run anywhere else.
set -euo pipefail
if [[ "${GITHUB_ACTIONS:-}" != "true" || "${RUNNER_ENVIRONMENT:-}" != "github-hosted" ]]; then
  echo "free-disk.sh: only for GitHub-hosted runners; nothing removed" >&2
  exit 0
fi
df -h / | tail -1
sudo rm -rf \
  /usr/local/lib/android \
  /usr/share/dotnet \
  /opt/ghc /usr/local/.ghcup \
  /opt/hostedtoolcache/CodeQL \
  /usr/local/share/powershell \
  /usr/share/swift
df -h / | tail -1

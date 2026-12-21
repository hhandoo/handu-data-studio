#!/usr/bin/env bash
# Scenario G, offline operation, with traffic capture (Linux).
#
# Runs crates/bridge/tests/scenario_g.rs:
#   - in a new network namespace that has only a loopback interface, so
#     nothing can leave this computer, as if the network cable were pulled;
#   - under strace, which records every connect, sendto, sendmsg and
#     sendmmsg call of the test and every process it starts (Python kernels
#     and the programs they start included).
# The test binary is built with the official release source configured
# (the same values as .github/workflows/release.yml), so the update check
# really tries to reach GitHub.
#
# Then every recorded destination is checked:
#   - while offline mode is on: only Unix sockets, netlink, and loopback
#     (the app's own connection to its Python kernels) are allowed. A
#     connect that the Python network block refused (EACCES or EPERM, the
#     test tries one on purpose) never reached the network and is listed
#     apart. Anything else fails the run;
#   - after offline mode is turned off (the test marks the moment by trying
#     the Unix socket path in PHASE_MARKER): attempts to reach outside are
#     listed. They cannot succeed in the namespace, and the test checks that
#     the rest of the app still works.
#
# Needs: unshare (util-linux), ip (iproute2), strace, python3. Set
# HDS_TEST_PYTHON to include notebooks and Python scripts.
# Usage: scripts/scenario_g.sh [trace-file]
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
trace="${1:-$root/target/scenario-g.trace}"
cd "$root"

for tool in unshare ip strace python3; do
  command -v "$tool" >/dev/null || { echo "scenario_g: $tool is required" >&2; exit 2; }
done

export HDS_GITHUB_OWNER=hhandoo
export HDS_GITHUB_REPOSITORY=handu-data-studio
bin="$(cargo test --locked -p hds_bridge --test scenario_g --no-run --message-format=json 2>/dev/null |
  python3 -c 'import json,sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "scenario_g":
        print(m["executable"])')"
[ -x "$bin" ] || { echo "scenario_g: could not build the test" >&2; exit 2; }

rm -f "$trace"
echo "scenario_g: running $bin with no network route, under strace"
# No proxy either: a disconnected computer has none to reach.
env -u HTTPS_PROXY -u https_proxy -u HTTP_PROXY -u http_proxy -u ALL_PROXY -u all_proxy -u NO_PROXY -u no_proxy \
unshare --user --map-root-user --net sh -c '
  ip link set lo up
  exec strace -f -qq -s 256 -e trace=connect,sendto,sendmsg,sendmmsg -e signal=none -o "$1" \
    "$2" --exact the_app_works_offline_and_makes_no_outside_connection --nocapture
' scenario-g "$trace" "$bin"

python3 - "$trace" <<'PY'
import re, sys
marker = "/nonexistent/hds-scenario-g/offline-mode-off"
online = False
allowed, outside_offline, outside_online, refused = {}, [], [], []
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    if marker in line:
        online = True
        continue
    m = re.search(r'sa_family=(AF_\w+)', line)
    if not m:
        continue  # a send on a connected socket: its connect was recorded
    family = m.group(1)
    addr = re.search(r'sin6?_addr=(?:inet_addr\("([^"]+)"\)|inet_pton\(AF_INET6, "([^"]+)")', line)
    port = re.search(r'sin6?_port=htons\((\d+)\)', line)
    host = (addr.group(1) or addr.group(2)) if addr else ""
    if family in ("AF_UNIX", "AF_NETLINK", "AF_UNSPEC") or host in ("127.0.0.1", "::1", "::ffff:127.0.0.1"):
        key = family if family != "AF_INET" and family != "AF_INET6" else f"{family} loopback"
        allowed[key] = allowed.get(key, 0) + 1
        continue
    what = f"{family} {host}:{port.group(1) if port else '?'}"
    if re.search(r"= -1 (EACCES|EPERM)", line):
        refused.append(what)
        continue
    (outside_online if online else outside_offline).append(what)

print("scenario_g: local destinations:", ", ".join(f"{k} x{v}" for k, v in sorted(allowed.items())) or "none")
if not online:
    print("scenario_g: FAIL: the test did not reach its second phase")
    sys.exit(1)
if outside_offline:
    print("scenario_g: FAIL: outside connections while offline mode was on:")
    for w in outside_offline:
        print("  ", w)
    sys.exit(1)
print("scenario_g: refused by the Python network block before reaching the network: %d (%s)"
      % (len(refused), ", ".join(sorted(set(refused))) or "none"))
print("scenario_g: offline mode on: no connection outside this computer was attempted")
print("scenario_g: offline mode off, no internet: %d outside attempt(s), none could succeed: %s"
      % (len(outside_online), ", ".join(sorted(set(outside_online))) or "none"))
print("scenario_g: PASS")
PY

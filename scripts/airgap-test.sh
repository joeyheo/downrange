#!/usr/bin/env bash
# Air-gapped acceptance test.
#
# Builds Downrange with networking forbidden to cargo, then runs the full demo inside a
# network namespace whose only interface is loopback: receive, record, analyse, serve
# a client, replay, export. Fails if any step needs a network that is not there.
#
# Linux only (uses `unshare`). Needs root or unprivileged user namespaces and python3.
# Dependencies must already be in the cargo cache or vendored (`cargo vendor`).
#
#   scripts/airgap-test.sh
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${DOWNRANGE_AIRGAP_INNER:-}" != "1" ]; then
    echo "[airgap] 1/4 dependency audit: no network client libraries in the daemon"
    if cargo tree --offline --locked -p downranged -p downrange-core -p downrange-flight -p downrange-gen -e normal --prefix none 2>/dev/null \
        | sort -u | grep -Ei '^(reqwest|hyper|ureq|curl|openssl|rustls|native-tls|tonic|aws-|opentelemetry|sentry)' ; then
        echo "[airgap] FAIL: a network client library is in the dependency tree" >&2
        exit 1
    fi
    echo "[airgap] 2/4 offline build (cargo --offline --locked)"
    cargo build --release --offline --locked --workspace
    echo "[airgap] 3/4 entering a network namespace with loopback only"
    if [ "$(id -u)" = "0" ]; then
        exec env DOWNRANGE_AIRGAP_INNER=1 unshare -n -- "$0"
    else
        exec env DOWNRANGE_AIRGAP_INNER=1 unshare -r -n -- "$0"
    fi
fi

# Bring loopback up (SIOCSIFFLAGS) and list interfaces, without depending on iproute2.
ifaces=$(python3 -c "
import fcntl, socket, struct
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
fcntl.ioctl(s, 0x8914, struct.pack('16sH14s', b'lo', 0x1 | 0x40, b''))
print(' '.join(name for _, name in socket.if_nameindex()))")
# Prove the cage: nothing but loopback exists, and the outside is unreachable.
[ "$ifaces" = "lo" ] || { echo "[airgap] FAIL: interfaces present: $ifaces" >&2; exit 1; }
if python3 -c "import socket; socket.create_connection(('1.1.1.1', 53), timeout=2)" 2>/dev/null; then
    echo "[airgap] FAIL: the outside network is reachable; this is not an air gap" >&2
    exit 1
fi
echo "[airgap]     interfaces: $ifaces (outside unreachable, confirmed)"

work=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$work"' EXIT
bin=target/release
rec="$work/flight.mcap"

echo "[airgap] 4/4 demo: record a simulated flight with an injected accelerometer bias"
"$bin/downranged" run --mission missions/demo-rocket.toml --record "$rec" --duration 9 2>"$work/daemon.log" &
sleep 0.5
python3 examples/python/stream_client.py --seconds 6 --quiet >"$work/client.json" &
"$bin/downrange-gen" --seconds 85 --speed 20 --fault accel-bias=1.0@9.0 2>/dev/null
wait

"$bin/downranged" verify "$rec" >"$work/verify.json"
"$bin/downranged" export "$rec" --out "$work/export" >"$work/export.json"
"$bin/downranged" replay "$rec" --speed 0 --exit-at-end --tcp 127.0.0.1:0 2>"$work/replay.log"

python3 - "$work" <<'PY'
import json, os, sys
work = sys.argv[1]
def last_json(path):
    return json.loads(open(path).read().strip().splitlines()[-1])
live = last_json(f"{work}/daemon.log")
client = last_json(f"{work}/client.json")
verify = last_json(f"{work}/verify.json")
replay = last_json(f"{work}/replay.log")
export = last_json(f"{work}/export.json")
checks = {
    "telemetry received":                     live["rx_frames"] > 14000,
    "every frame decoded":                    live["decoded_frames"] == live["rx_frames"],
    "every frame recorded":                   live["rec_frames"] == live["rx_frames"] and live["rec_dropped"] == 0 and live["rec_state"] == 1,
    "nothing dropped in the daemon":          live["dec_dropped"] == 0 and live["ana_dropped"] == 0,
    "state estimated live":                   live["ana_state"] == 1 and live["ana_samples"] > 10000,
    "apogee predicted live":                  live["ana_predictions"] > 50,
    "injected bias detected live (1 event)":  live["ana_events"] == 1,
    "client received measured data":          client["measured"] > 10000,
    "client received estimates":              client["estimated"] > 10000,
    "client received predictions":            client["predictions"] > 0,
    "client received the monitor event":      client["events"] >= 1,
    "offline decode matches live":            verify["digest"] == live["digest"],
    "offline analysis matches live":          verify["analysis"]["digest"] == live["analysis_digest"],
    "replay decode matches live":             replay["digest"] == live["digest"],
    "replay analysis matches live":           replay["analysis_digest"] == live["analysis_digest"],
    "export wrote measured and analysis":     export["rows"] == live["decoded_frames"] and all(os.path.exists(f) for f in export["files"]) and len(export["files"]) == 8,
}
width = max(map(len, checks))
for name, ok in checks.items():
    print(f"[airgap]     {name:<{width}}  {'ok' if ok else 'FAIL'}")
if not all(checks.values()):
    sys.exit(1)
PY
echo "[airgap] PASS: built and ran with no network beyond loopback"

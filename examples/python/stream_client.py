#!/usr/bin/env python3
"""Read Downrange's client stream with nothing but the Python standard library.

Connects to downranged (live or replay), prints the mission, then prints the newest
value of a few channels, every prediction and every monitor event as they arrive.

    python3 examples/python/stream_client.py [--connect 127.0.0.1:48621] [--seconds 10]

The wire format is documented in crates/downrange-core/src/ipc.rs:

    message := len:u32 LE | kind:u8 | body
    kind 1 HELLO      JSON
    kind 2 DATA       health (N x u64) | n_blocks:u16 | block*     measured samples
    kind 3 ESTIMATED  n_blocks:u16 | block*                        estimated series
    kind 4 ANALYSIS   JSON: predictions, events, transitions
    kind 5 ALARMS     JSON: active limit violations and new changes (protocol 4)
    block  := id:u16 | first_index:u64 | skipped:u64 | n:u32 | n x t_us:i64 | n x value:f64 | n x quality:u8

The stream is one-way. This client never sends anything.
"""
import argparse
import json
import socket
import struct
import time


def read_exact(sock, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            raise ConnectionError("daemon closed the connection")
        buf += chunk
    return bytes(buf)


def read_message(sock):
    (length,) = struct.unpack("<I", read_exact(sock, 4))
    body = read_exact(sock, length)
    return body[0], body[1:]


def read_blocks(body, offset):
    (n_blocks,) = struct.unpack_from("<H", body, offset)
    offset += 2
    blocks = []
    for _ in range(n_blocks):
        channel, first_index, skipped, n = struct.unpack_from("<HQQI", body, offset)
        offset += 22
        times = struct.unpack_from(f"<{n}q", body, offset)
        offset += 8 * n
        values = struct.unpack_from(f"<{n}d", body, offset)
        offset += 8 * n
        quality = body[offset:offset + n]
        offset += n
        blocks.append((channel, times, values, quality))
    return blocks


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--connect", default="127.0.0.1:48621")
    ap.add_argument("--seconds", type=float, default=10.0)
    ap.add_argument("--quiet", action="store_true", help="print only the summary line")
    args = ap.parse_args()
    host, port = args.connect.rsplit(":", 1)
    sock = socket.create_connection((host, int(port)), timeout=5)

    kind, body = read_message(sock)
    assert kind == 1, "first message must be HELLO"
    hello = json.loads(body)
    names = {c["id"]: c["name"] for c in hello["channels"]}
    est_names = {s["id"]: s["name"] for s in hello.get("estimated", [])}
    n_health = len(hello["health_fields"])
    if not args.quiet:
        module = (hello.get("analysis") or {}).get("module")
        print(f"mission {hello['mission']} ({hello['source']}), {len(names)} measured channels, {len(est_names)} estimated series, analysis: {module}")

    counts = {"measured": 0, "estimated": 0, "predictions": 0, "events": 0}
    latest, health = {}, {}
    deadline = time.monotonic() + args.seconds
    last_print = 0.0
    while time.monotonic() < deadline:
        kind, body = read_message(sock)
        if kind == 2:
            health = dict(zip(hello["health_fields"], struct.unpack_from(f"<{n_health}Q", body, 0)))
            for channel, times, values, _ in read_blocks(body, 8 * n_health):
                counts["measured"] += len(values)
                if values:
                    latest[names[channel]] = values[-1]
        elif kind == 3:
            for series, times, values, _ in read_blocks(body, 0):
                counts["estimated"] += len(values)
                if values:
                    latest[est_names[series]] = values[-1]
        elif kind == 4:
            update = json.loads(body)
            counts["predictions"] += len(update["predictions"])
            counts["events"] += len(update["events"])
            if not args.quiet:
                for p in update["predictions"][-1:]:
                    print(f"  PREDICTED {p['quantity']} = {p['value']:.1f} {p['unit']} +/- {2 * p['sigma']:.1f} (2 sigma), {p['validity']}, model {p['model']}")
                for e in update["events"]:
                    print(f"  MONITORED [{e['claim']}] rev {e['revision']}: {e['summary']} (statistic {e['statistic']:.1f} > {e['threshold']:.1f})")
        elif kind == 5:
            update = json.loads(body)
            counts["alarm_changes"] = counts.get("alarm_changes", 0) + len(update["changes"])
            if not args.quiet:
                for c in update["changes"]:
                    level = ["ok", "WARN", "ALARM"][min(c["to"], 2)]
                    print(f"  LIMIT {names[c['channel']]} -> {level} at T+{c['t_us'] / 1e6:.2f} s, value {c['value']:.3f}")
        if not args.quiet and time.monotonic() - last_print > 1.0 and latest:
            last_print = time.monotonic()
            shown = ", ".join(f"{k}={v:.2f}" for k, v in list(latest.items())[:4])
            print(f"T+{health.get('t_vehicle_us', 0) / 1e6:8.2f} s  {shown}")
    print(json.dumps({**counts, "rx_frames": health.get("rx_frames"), "rec_state": health.get("rec_state"), "seq_lost": health.get("seq_lost")}))


if __name__ == "__main__":
    main()

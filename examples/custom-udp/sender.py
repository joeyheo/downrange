#!/usr/bin/env python3
"""Stands in for an existing flight computer. Standard library only.

Sends the two packed structs described in legacy-vehicle.toml over UDP.
Nothing here knows about Downrange: no Downrange header, no Downrange library.

    python3 examples/custom-udp/sender.py [--to 127.0.0.1:48620] [--seconds 30] [--speed 1.0]
"""
import argparse
import math
import socket
import struct
import time

NAV = struct.Struct("<BIff3hBH")   # id, ms, alt, vel, accel_mg[3], state, crc
PWR = struct.Struct("<BIHhb")      # id, ms, bus_mv, bus_ma, temp_c
assert NAV.size == 22 and PWR.size == 10


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--to", default="127.0.0.1:48620")
    ap.add_argument("--seconds", type=float, default=30.0)
    ap.add_argument("--speed", type=float, default=1.0, help="0 sends as fast as possible")
    args = ap.parse_args()
    host, port = args.to.rsplit(":", 1)
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.connect((host, int(port)))

    start = time.monotonic()
    sent = 0
    for tick in range(int(args.seconds * 50)):
        ms = tick * 20
        t = ms / 1000.0
        # A slow climb and descent, enough to see something move.
        alt = 500.0 * math.sin(math.pi * min(t / 30.0, 1.0)) ** 2
        vel = 500.0 * math.pi / 30.0 * math.sin(2 * math.pi * min(t / 30.0, 1.0))
        az_mg = int(1000 + 200 * math.sin(t))
        nav = NAV.pack(0x10, ms, alt, vel, 3, -2, az_mg, 2 if t < 15 else 3, sent & 0xFFFF)
        sock.send(nav)
        sent += 1
        if tick % 25 == 0:
            sock.send(PWR.pack(0x20, ms, int(11800 - 5 * t), 850, 31))
            sent += 1
        if args.speed > 0:
            wait = start + t / args.speed - time.monotonic()
            if wait > 0:
                time.sleep(wait)
    print(f"sent {sent} datagrams")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Publish your own telemetry into Downrange from Python. Standard library only.

This file is the whole "SDK": one class, 30 lines. Copy it next to your script.

    from downrange_publish import Publisher
    pub = Publisher("127.0.0.1", 48620)
    pub.send(packet_id=1, t_us=clock_us, fmt="<ff", values=(temperature, pressure))

`fmt` is a Python struct format, little-endian, in the order of the packet's fields in your
mission file. The mission file that goes with the demo below is bench.toml in this folder.

Run the demo (three terminals, from the repository root):

    downranged run --mission examples/publish/bench.toml --record bench.mcap
    python3 examples/publish/downrange_publish.py
    downrange-ui

What this is not: there is no acknowledgement and no retry. UDP on one computer does not lose
packets in practice, and Downrange counts any that go missing by sequence number, so a loss is
seen. It is not hidden. Send from another computer only through something that keeps the
daemon's port on loopback (an SSH tunnel carries TCP, not UDP: run the publisher on the same
machine as the daemon).
"""
import math
import socket
import struct
import time
import zlib


class Publisher:
    """Frames packets as VTP (crates/downrange-core/src/wire.rs) and sends them over UDP."""

    def __init__(self, host="127.0.0.1", port=48620):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.addr = (host, port)
        self.seq = 0

    def send(self, packet_id, t_us, fmt, values):
        payload = struct.pack(fmt, *values)
        if len(payload) > 1450:
            raise ValueError("payload too large for one frame")
        head = b"VT" + bytes([0, packet_id]) + struct.pack("<IQH", self.seq & 0xFFFFFFFF, int(t_us), len(payload))
        frame = head + payload
        self.sock.sendto(frame + struct.pack("<I", zlib.crc32(frame) & 0xFFFFFFFF), self.addr)
        self.seq += 1


def main():
    pub = Publisher()
    start = time.monotonic()
    print("publishing a simulated thermal bench to 127.0.0.1:48620. Ctrl-C to stop.")
    while True:
        t = time.monotonic() - start
        heater_on = 1 if (t % 40.0) < 20.0 else 0
        plate = 25.0 + 30.0 * (1 - math.exp(-(t % 40.0) / 8.0)) if heater_on else 25.0 + 30.0 * math.exp(-((t % 40.0) - 20.0) / 8.0)
        supply_v = 12.0 + 0.05 * math.sin(t)
        # Packet 1, "bench": plate temperature (f32), supply voltage (f32), heater state (u8).
        pub.send(1, t * 1e6, "<ffB", (plate, supply_v, heater_on))
        time.sleep(0.05)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass

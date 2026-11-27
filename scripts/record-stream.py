#!/usr/bin/env python3
"""Records what downranged sends the console during the rocket template's flight, for the
browser version to play (site/rocket.drstream). Run it after changing the daemon's stream
format or the rocket template, from the repository root, with release binaries built:

    cargo build --release && python3 scripts/record-stream.py

Format: for each message, milliseconds since the start (u32 LE), its length (u32 LE), then the
message as the daemon sent it, without its own length prefix.
"""
import socket
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/release"
SECONDS = 150
OUT = ROOT / "site/rocket.drstream"


def main():
    with tempfile.TemporaryDirectory() as tmp:
        ws = Path(tmp) / "rocket"
        subprocess.run([BIN / "downrange", "new", "--template", "rocket", "--name", "rocket", "--in", tmp], check=True, stdout=subprocess.DEVNULL)
        daemon = subprocess.Popen([BIN / "downranged", "run", "--mission", ws / "mission.toml", "--limits", ws / "limits.toml", "--record", Path(tmp) / "rec"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                try:
                    sock = socket.create_connection(("127.0.0.1", 48621), timeout=1)
                    break
                except OSError:
                    time.sleep(0.1)
            else:
                sys.exit("downranged did not start listening on 127.0.0.1:48621")
            gen = subprocess.Popen([BIN / "downrange-gen", "--scenario", "flight"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            sock.settimeout(5)

            def exact(k):
                b = b""
                while len(b) < k:
                    c = sock.recv(k - len(b))
                    if not c:
                        raise EOFError("downranged closed the stream")
                    b += c
                return b

            t0, n = time.monotonic(), 0
            with open(OUT, "wb") as out:
                while time.monotonic() - t0 < SECONDS:
                    length = struct.unpack("<I", exact(4))[0]
                    body = exact(length)
                    out.write(struct.pack("<II", int((time.monotonic() - t0) * 1000), length))
                    out.write(body)
                    n += 1
            gen.terminate()
        finally:
            daemon.terminate()
    print(f"{OUT.relative_to(ROOT)}: {n} messages, {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()

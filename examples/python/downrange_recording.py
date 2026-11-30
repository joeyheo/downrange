#!/usr/bin/env python3
"""Open a Downrange recording (.mcap) in pandas.

    import downrange_recording as dr
    rec = dr.load("data.mcap")
    rec.packets                      # {"tm": DataFrame, ...}, one per packet
    df = rec["tm"]                   # index: vehicle time in seconds
    df["tm.altitude"].max()
    rec.units["tm.altitude"]         # "m"
    rec.state_names("tm.state")      # the state column as names: THRUSTING, DROGUE, ...
    rec.to_parquet("out/")           # one .parquet file per packet (needs pyarrow)

Or from a terminal:

    python3 downrange_recording.py data.mcap                 # a summary of what's in it
    python3 downrange_recording.py data.mcap --parquet out/  # Parquet files

It runs `downranged export` (which must be on PATH, or give `downranged=`), so the values are
decoded exactly as the console decoded them, calibration and derived channels included. Columns
are named after the channels, without the unit; the units are in `rec.units` and in each
DataFrame's `attrs["units"]`.

Standard library and pandas only. Parquet needs pyarrow (or fastparquet) as well.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile


class Recording:
    def __init__(self, mission, packets, channels):
        self.mission = mission
        self.packets = packets
        self.channels = {c["name"]: c for c in channels}
        self.units = {c["name"]: c.get("unit", "") for c in channels}

    def __getitem__(self, packet):
        return self.packets[packet]

    def __repr__(self):
        parts = ", ".join(f"{k}: {len(v)} rows x {len(v.columns)}" for k, v in self.packets.items())
        return f"<Recording {self.mission}: {parts}>"

    def frame(self, channel):
        """The DataFrame holding a channel."""
        for df in self.packets.values():
            if channel in df.columns:
                return df
        raise KeyError(f"no channel {channel}; channels: {', '.join(self.channels)}")

    def state_names(self, channel):
        """A state channel's values as their names. Values without a name stay numbers."""
        names = {int(k): v for k, v in self.channels[channel].get("states", [])}
        if not names:
            raise ValueError(f"{channel} has no state names")
        col = self.frame(channel)[channel]
        return col.map(lambda v: names.get(int(v), v) if v == v else v)

    def to_parquet(self, out_dir):
        """One <packet>.parquet per packet. Units go in the file's metadata as JSON."""
        os.makedirs(out_dir, exist_ok=True)
        written = []
        for name, df in self.packets.items():
            path = os.path.join(out_dir, f"{name}.parquet")
            try:
                df.to_parquet(path)
            except ImportError as e:
                raise ImportError("Parquet needs pyarrow: pip install pyarrow") from e
            written.append(path)
        return written


def load(path, downranged=None):
    """Read a recording into one pandas DataFrame per packet."""
    import pandas as pd

    exe = downranged or shutil.which("downranged")
    if not exe:
        raise FileNotFoundError("downranged isn't on PATH; pass downranged='/path/to/downranged'")
    with tempfile.TemporaryDirectory(prefix="downrange-") as tmp:
        run = subprocess.run([exe, "export", str(path), "--out", tmp], capture_output=True, text=True)
        if run.returncode != 0:
            raise RuntimeError(f"downranged export failed: {run.stderr.strip()}")
        result = json.loads(run.stdout)
        with open(os.path.join(tmp, "channels.json")) as f:
            meta = json.load(f)
        units = {c["name"]: c.get("unit", "") for c in meta["channels"]}
        packets = {}
        for file in result["files"]:
            if not file.endswith(".csv"):
                continue
            name = os.path.splitext(os.path.basename(file))[0]
            df = pd.read_csv(file)
            # "tm.altitude [m]" -> "tm.altitude"; the unit is in rec.units.
            df.columns = [c.split(" [", 1)[0] for c in df.columns]
            df = df.set_index("t_vehicle_s")
            df.attrs["units"] = {c: units.get(c, "") for c in df.columns}
            packets[name] = df
    if result.get("truncated"):
        print("note: the recording ends early (it was cut off); this is what was saved", file=sys.stderr)
    return Recording(meta["mission"], packets, meta["channels"])


def main(argv):
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print(__doc__)
        return 0
    rec = load(argv[1])
    print(rec)
    for name, df in rec.packets.items():
        span = (df.index.min(), df.index.max()) if len(df) else (0, 0)
        print(f"\n{name}: {len(df)} rows, {span[0]:.3f} s to {span[1]:.3f} s")
        for col in df.columns:
            if col == "t_rx_s":
                continue
            s = df[col]
            unit = rec.units.get(col, "")
            print(f"  {col:32s} {unit:8s} min {s.min():.6g}  max {s.max():.6g}")
    if "--parquet" in argv:
        out = argv[argv.index("--parquet") + 1]
        for p in rec.to_parquet(out):
            print("wrote", p)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

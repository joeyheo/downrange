#!/usr/bin/env python3
"""A Downrange analysis plug-in in Python. Standard library only.

It does what apps/downranged/src/bin/downrange-plugin-demo.rs does: follows the highest altitude,
reports the turn from ascending to descending, and raises one event above a ceiling.

Mission file:

    [analysis]
    module = "external"
    plugin = "apogee-watch"
    inputs = { altitude = "baro.alt" }
    params = { drop_m = 5.0, ceiling_m = 450.0 }

Start the daemon with the program for that name:

    downranged run --mission my.toml --plugin apogee-watch="python3 examples/plugins/apogee_watch.py"

Rules of the protocol (docs/13-plugins.md): one JSON object per line. Answer every sample with
exactly one line, even if it is just {}. Flush after every line. Write nothing else to stdout;
use stderr for your own messages. Give the same answers for the same samples, or a replay of
the recording will not match the live run.
"""
import json
import sys


def main():
    hello = json.loads(sys.stdin.readline())
    params = hello.get("params", {})
    drop_m = params.get("drop_m", 5.0)
    ceiling_m = params.get("ceiling_m", float("inf"))
    of = next((i["channel"] for i in hello.get("inputs", []) if i["role"] == "altitude"), None)

    print(json.dumps({
        "name": "apogee-watch",
        "version": "0.1",
        "assumptions": ["Altitude is noisy by less than drop_m. A larger dip would look like apogee."],
        "series": [{"name": "ext.peak_alt", "unit": "m", "of": of}],
    }), flush=True)

    peak, descending, over = float("-inf"), False, False
    for line in sys.stdin:
        sample = json.loads(line)
        answer = {}
        if sample.get("r") == "altitude":
            v = sample["v"]
            peak = max(peak, v)
            answer["s"] = [[0, peak]]
            if not descending and v < peak - drop_m:
                descending = True
                answer["transition"] = {
                    "from": "ascending",
                    "to": "descending",
                    "evidence": f"altitude {v:.1f} m is {peak - v:.1f} m below the peak of {peak:.1f} m",
                }
            if not over and v > ceiling_m:
                over = True
                answer["event"] = {
                    "id": 0,
                    "claim": "anomaly",
                    "summary": f"altitude {v:.1f} m is above the ceiling of {ceiling_m:.1f} m",
                    "statistic": v,
                    "threshold": ceiling_m,
                    "rule": "altitude above params.ceiling_m",
                    "candidates": [
                        {"hypothesis": "the vehicle flew higher than planned", "check": "compare with GPS altitude"},
                        {"hypothesis": "the barometer reads high", "check": "compare with a second barometer"},
                    ],
                }
        print(json.dumps(answer), flush=True)


if __name__ == "__main__":
    main()

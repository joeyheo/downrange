//! A small analysis plug-in, as a reference for writing your own. The same thing in Python is
//! `examples/plugins/apogee_watch.py`. The protocol is described in docs/13-plugins.md.
//!
//! It reads one input, role "altitude". It writes one series, the highest altitude so far.
//! It reports "ascending" to "descending" once the altitude is `drop_m` below that peak, and
//! raises one event if the altitude ever exceeds `ceiling_m`.
//!
//! The --misbehave flags exist so Downrange's tests can check that a broken plug-in is contained:
//!   --misbehave hang|garbage|exit|flood   after 20 samples

use std::io::{BufRead, Write};

use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let misbehave = args.iter().position(|a| a == "--misbehave").and_then(|i| args.get(i + 1)).cloned();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    let mut lines = stdin.lock().lines();

    // 1. The daemon says who it is and what it will send.
    let hello: Value = match lines.next() {
        Some(Ok(l)) => serde_json::from_str(&l).unwrap_or(Value::Null),
        _ => return,
    };
    let param = |name: &str, default: f64| hello["params"][name].as_f64().unwrap_or(default);
    let (drop_m, ceiling_m) = (param("drop_m", 5.0), param("ceiling_m", f64::INFINITY));
    let of = hello["inputs"]
        .as_array()
        .and_then(|a| a.iter().find(|i| i["role"] == "altitude"))
        .map(|i| i["channel"].clone())
        .unwrap_or(Value::Null);

    // 2. This plug-in says who it is and what it will write.
    let me = json!({
        "name": "apogee-watch",
        "version": "0.1",
        "assumptions": ["Altitude is noisy by less than drop_m. A larger dip would look like apogee."],
        "series": [{ "name": "ext.peak_alt", "unit": "m", "of": of }]
    });
    writeln!(out, "{me}").and_then(|_| out.flush()).ok();

    // 3. One line in, one line out, for every sample.
    let (mut peak, mut descending, mut over, mut n) = (f64::NEG_INFINITY, false, false, 0u64);
    for line in lines {
        let Ok(line) = line else { return };
        let s: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        n += 1;
        if n > 20 {
            match misbehave.as_deref() {
                Some("hang") => std::thread::sleep(std::time::Duration::from_secs(3600)),
                Some("garbage") => {
                    writeln!(out, "this is not JSON").and_then(|_| out.flush()).ok();
                    continue;
                }
                Some("exit") => return,
                Some("flood") => loop {
                    if out.write_all(&[b'x'; 4096]).is_err() {
                        return;
                    }
                },
                _ => {}
            }
        }
        let mut answer = json!({});
        if let (Some("altitude"), Some(v)) = (s["r"].as_str(), s["v"].as_f64()) {
            peak = peak.max(v);
            answer["s"] = json!([[0, peak]]);
            if !descending && v < peak - drop_m {
                descending = true;
                answer["transition"] = json!({
                    "from": "ascending",
                    "to": "descending",
                    "evidence": format!("altitude {v:.1} m is {:.1} m below the peak of {peak:.1} m", peak - v)
                });
            }
            if !over && v > ceiling_m {
                over = true;
                answer["event"] = json!({
                    "id": 0,
                    "claim": "anomaly",
                    "summary": format!("altitude {v:.1} m is above the ceiling of {ceiling_m:.1} m"),
                    "statistic": v,
                    "threshold": ceiling_m,
                    "rule": "altitude above params.ceiling_m",
                    "candidates": [
                        { "hypothesis": "the vehicle flew higher than planned", "check": "compare with GPS altitude" },
                        { "hypothesis": "the barometer reads high", "check": "compare with a second barometer" }
                    ]
                });
            }
        }
        if writeln!(out, "{answer}").and_then(|_| out.flush()).is_err() {
            return;
        }
    }
}

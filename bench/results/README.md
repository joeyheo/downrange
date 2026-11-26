# Raw benchmark output

All runs: cloud VM, 2 vCPUs (Intel Xeon 2.30 GHz), 8 GB RAM, ext4 on a virtual disk, Linux 6.18, rustc 1.97.0, release profile. Sender, daemon and client shared the two cores. Rerun on your own hardware before quoting any of these.

- `phase2/`: 2026-11-23, before the Phase III store and analysis changes. Kept for the before and after comparison in `docs/05-benchmarks.md`.
- `phase3/`: 2026-11-23, before the Phase IV changes (default budget, sequence tracking, extra counters).
- `phase4/`: 2026-11-23, version 0.1.0-alpha.1. The five telemetry workloads with the default 512 MB budget, and the one-hour soak.

| File | Command |
|---|---|
| `w1a.json`, `w1b.json`, `w2.json`, `w3.json` | `downrange-bench --workload <id> --seconds 20` |
| `w3-retention60.json` (phase3) | `downrange-bench --workload w3 --seconds 20 --retention 60` |
| `w3-retention600-budget256.json` (phase3) | `downrange-bench --workload w3 --seconds 20 --retention 600 --budget-mb 256` |
| `blast.json` | `downrange-bench --workload blast --seconds 8` |
| `w2-norecord-noclient.json` | `downrange-bench --workload w2 --seconds 20 --no-record --no-client` |
| `decimate.json` | `downrange-bench --workload decimate` |
| `predict-time.txt` | `downrange-flight-demo time` |
| `flight-mc-500.txt` | `downrange-flight-demo mc --flights 500` |
| `analysis-cost.txt` (phase3) | `downranged verify` on a demo recording, with and without `--no-analysis`, 15 runs each |
| `soak-summary.json`, `soak-timeseries.csv` (phase4) | `downrange-soak --seconds 3600 --out bench/results/phase4` |

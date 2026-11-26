# Benchmarks: plan and results

## Rules

1. A number without a command to reproduce it doesn't go in this file.
2. Every result states hardware, operating system, workload and duration.
3. Report p50, p99 and max. Means hide the tail.
4. Loss is reported per stage, never as one total.
5. Nothing here is a comparison with other software. That needs the same workload run through an optimised Qt baseline on the same machine, and that baseline doesn't exist yet.

## Machine for the results below

Cloud VM, 2 vCPUs (Intel Xeon 2.30 GHz), 8 GB RAM, ext4 on a virtual disk, Linux 6.18, Rust 1.97, release build. Phase III numbers are from 2026-11-23, raw output in `bench/results/phase3/`. The Phase II numbers they replace are kept in `bench/results/phase2/`. Sender, daemon and one client all share the two cores, so these are pessimistic for the daemon and say nothing about real networks. Rerun on your laptop before quoting anything.

## Workload review

The Phase I workloads were retained and corrected.

| ID | Phase I definition | Problem | Definition used |
|---|---|---|---|
| W1 | 40 ch @ 1 kHz + 10 ch @ 10 Hz + 20 ch @ 10 Hz, "about 40k samples/s" | Arithmetic is right (40,300). The rate isn't realistic for a radio downlink. 40 channels at 1 kHz is on the order of 1 Mbit/s; hobby telemetry radios carry tens of kbit/s | Split. **W1a** radio: 12 ch @ 20 Hz, 8 @ 10 Hz, 10 @ 2 Hz = 340 samples/s, 32 frames/s. **W1b** wired or HIL: the original mix = 40,300 samples/s, 1,020 frames/s |
| W2 | 2,000 ch "mixed 1 Hz to 1 kHz, about 500k samples/s" | Mix unspecified, so not reproducible | 500 ch @ 1 kHz, 500 @ 100 Hz, 1,000 @ 1 Hz = 551,000 samples/s, 5,510 frames/s, 100 fields per frame |
| W3 | 10,000 ch @ 1 Hz, "1M burst" | Burst undefined | Once per second, 30 s of backlog (3,000 frames, 300,000 samples) arrives back to back |
| W4 | 1 h of W1, 144 M samples, open and zoom | Arithmetic right (145 M). Needs file-backed history, which isn't built | Replaced for now by the decimation microbenchmark at 10^5, 10^6, 10^7 samples |
| W5 | W2 + 16 plots x 8 traces + Monte Carlo + FFT | Needs UI frame timing and a predictor in the daemon | Not run. Harness design below |
| blast | (new) | | W2 frames with no pacing, to find where loss starts and check the accounting |

## Results: telemetry path

Command: `cargo run --release -p downranged --bin downrange-bench -- --workload <id> --seconds 20` (blast: 8 s). Recording on, one draining client connected. Latency is socket read to samples stored, measured inside the daemon. One run each, so treat differences under about 20% as noise.

| | W1a | W1b | W2 | W3 | W3, `--retention 60` | blast |
|---|---|---|---|---|---|---|
| Channels | 30 | 70 | 2,000 | 10,000 | 10,000 | 2,000 |
| Frames/s offered | 32 | 1,020 | 5,510 | 3,148 mean, bursts of 3,000 | same | 290,011 |
| Samples/s stored | 340 | 40,300 | 551,000 | 314,773 | 314,852 | 9,397,000 |
| Lost before the daemon | 0 | 0 | 0 | 0 | 0 | 570,124 (24.6%) |
| Dropped at recorder queue | 0 | 0 | 0 | 0 | 0 | 186,516 |
| Dropped at decoder queue | 0 | 0 | 0 | 0 | 0 | 998,222 |
| Peak queue depth of 8,192 | 2 | 0 | 19 | 1,893 | 1,986 | 8,192 |
| Latency p50 | 57 us | 30 us | 39 us | 24.1 ms | 4.7 ms | 83.9 ms |
| Latency p99 | 279 us | 98 us | 295 us | 90.5 ms | 24.1 ms | 151 ms |
| Latency max | 0.84 ms | 6.19 ms | 8.38 ms | 90.5 ms | 25.6 ms | 168 ms |
| Recording size / payload | 0.1 MB | 4.6 / 3.7 MB | 51.7 / 46.5 MB | 29.6 / 26.6 MB | 29.6 / 26.6 MB | 733 / 660 MB |
| Client received | 0.5 MB | 14.6 MB | 201 MB | 120 MB | 115 MB | 1,286 MB |
| CPU, whole process, of one core | 2.9% | 8.8% | 15.6% | 9.3% | 5.6% | 191.6% |
| RSS at start | 3 MB | 4 MB | 4 MB | 8 MB | 7 MB | 4 MB |
| Peak RSS | 4 MB | 18 MB | 208 MB | 221 MB | 35 MB | 697 MB |
| Store size if every ring fills | 33 MB | 78 MB | 2,228 MB | 11,141 MB | 11 MB | 2,228 MB |

W2 with recording and client off: p50 41 us, p99 229 us, max 9.7 ms, CPU 14.0%. A third W3 run with `--retention 600 --budget-mb 256`: store 102 MB when full, peak RSS 121 MB, p50 12.1 ms, p99 65.0 ms, zero loss.

Reading the table:

- W1a to W3 run with zero loss at every stage. W1a to W2 keep p99 under 0.3 ms.
- W3's latency is queueing during the burst. 3,000 frames arrive at once. The first burst also pays for 10,000 ring allocations, which is where the 90 ms maximum comes from.
- In blast, every frame is accounted for: sent 2,320,095 = received 1,749,971 + lost before the daemon 570,124. Received = recorded 1,563,455 + dropped at recorder 186,516, and = decoded 751,749 + dropped at decoder 998,222.
- The maximum latency for W1b and W2 is higher than in Phase II (2.2 and 3.8 ms then). Rings are now allocated on a channel's first sample and their pages are touched as data arrives, so page faults land on the decode path. p99 moved little. This is the cost of the memory fix below. It hasn't been profiled further.

### Memory: before and after

Phase II allocated a zeroed 65,536-sample ring for every channel at start. For 10,000 channels a probe showed the three arrays becoming resident immediately: time +1,328 MB, value +1,328 MB, quality +444 MB. The daemon sat at 2,668 MB before any data arrived.

Phase III changes:

1. Nothing is allocated until a channel's first sample. Then one unzeroed `reserve_exact` for the whole ring.
2. Capacity is per channel: `rate_hz x retention_s`, with a floor of 64 samples.
3. `memory_budget_mb` scales all capacities down if the total would exceed it. The daemon logs the scaling at start.

| W3, 10,000 channels | RSS at start | Peak RSS, 20 s | Store when full |
|---|---|---|---|
| Phase II | 2,668 MB | 2,680 MB | 11.1 GB reserved |
| Phase III, fixed 65,536 capacity | 8 MB | 221 MB | 11.1 GB |
| Phase III, `retention_s = 60` | 7 MB | 35 MB | 11 MB |
| Phase III, `retention_s = 600`, 256 MB budget | 7 MB | 121 MB | 102 MB |

The second row still reaches 11.1 GB if left running with no retention and no budget set. A mission file with 10,000 channels needs one of the two. The demo mission sets both.

A rejected variant: growing each ring by doubling. It cut peak memory early in a run but pushed W2's maximum latency from 4 ms to 46 to 57 ms, from the copies on each growth. Removed.

## Results: decimation

Command: `downrange-bench --workload decimate`. One trace, full range, single thread, 15 runs each. The code is unchanged since Phase II. Differences from those numbers are machine noise.

| Samples | Columns | Points out | Median | Max |
|---|---|---|---|---|
| 100,000 | 800 | 1,634 | 0.65 ms | 0.84 ms |
| 100,000 | 1,920 | 3,873 | 0.66 ms | 0.93 ms |
| 100,000 | 3,840 | 7,713 | 0.78 ms | 0.86 ms |
| 1,000,000 | 800 | 1,924 | 9.55 ms | 10.06 ms |
| 1,000,000 | 1,920 | 4,166 | 5.41 ms | 5.50 ms |
| 1,000,000 | 3,840 | 8,006 | 5.47 ms | 5.51 ms |
| 10,000,000 | 800 | 3,199 | 54.5 ms | 93.9 ms |
| 10,000,000 | 1,920 | 7,037 | 59.1 ms | 64.2 ms |
| 10,000,000 | 3,840 | 10,919 | 60.2 ms | 99.8 ms |

## Results: prediction and analysis cost

Command: `downrange-flight-demo time`.

- Unscented apogee prediction, 7 trajectories, RK4 at 10 ms, 8.3 s horizon: 650 us.
- Single trajectory: 92 us.

Analysis in the daemon, measured with `downranged verify` on a recording of the demo flight (14,446 frames, 12,748 analysis inputs, 87 predictions, 1 event), median of 15 runs, whole process including reading the file:

- Decode plus analysis: 42.8 ms.
- Decode only: 9.1 ms.
- Analysis: 33.7 ms for an 80 s flight, 2.64 us per input sample.

At the demo rate of about 160 analysis inputs per second, that is under 0.05% of one core. The live analysis thread has its own bounded queue, so a slow module drops analysis inputs (counted as `ana_dropped`) and can't slow decode or recording. A test covers that.

## Results: estimator, predictor, monitor

Command: `downrange-flight-demo mc --flights 500`. Tables are in doc 03, section 6. Raw output in `bench/results/phase3/flight-mc-500.txt`. It is byte-identical to the Phase II output, which confirms that moving the estimator behind the `FlightAnalyzer` interface changed no numbers.

## Results: offline operation

Command: `scripts/airgap-test.sh`. Runs the daemon, generator, recorder, replay, verify and export inside a network namespace that has only a loopback interface. 16 checks pass. Linux only.

## Phase IV: one-hour soak

Command: `cargo run --release -p downranged --bin downrange-soak -- --seconds 3600 --out bench/results/phase4`. Run on 2026-11-23, version 0.1.0-alpha.1, same 2-vCPU VM. Raw output: `bench/results/phase4/soak-summary.json` and `soak-timeseries.csv` (360 rows, one per 10 s).

What ran for the hour, in one process over loopback:

- W1b traffic: 70 channels, 1,020 frames/s, 40,300 samples/s.
- Recording on. One client connected and decoding every message.
- The `rocket-vertical` analysis module fed at 1 kHz from two of the channels: 45 simulated flights back to back, every fifth with a 1 m/s^2 accelerometer bias.
- A 32-bit vehicle clock that wrapped at 1,200 s, and a vehicle reboot (time and sequence back to zero) at 2,446 s.
- Afterwards the 834 MB recording was decoded and analysed offline and compared with the live run.

| | Result |
|---|---|
| Frames sent / received / recorded / decoded | 3,672,000 / 3,672,000 / 3,672,000 / 3,672,000 |
| Lost before the daemon, dropped at recorder, at decoder, at analysis | 0 / 0 / 0 / 0 |
| CRC, wire, decode errors | 0 |
| Samples stored | 145,080,000 |
| Peak queue depth of 8,192: decoder / recorder / analysis | 38 / 58 / 18 |
| Socket to stored: p50 / p95 / p99 / max | 30 us / 53 us / 86 us / 60.8 ms |
| Socket to analysis results published: p50 / p95 / p99 / max | 53 us / 90 us / 156 us / 60.8 ms |
| One analysis call: p50 / p95 / p99 / max | 0.6 us / 5.9 us / 7.4 us / 6.6 ms |
| Analysis inputs / dropped / predictions / events | 7,200,000 / 0 / 3,783 / 12 |
| CPU, whole process including the sender, of one core | 10.3% mean. Per 10 s: 8.1% to 14.4% |
| RSS: start / 5 min / 30 min / 60 min / peak | 5 / 192 / 195 / 196 / 196 MB |
| RSS slope over the second half | 2.7 MB per hour (1.4% per hour) |
| Channel store: allocated / when full / samples evicted | 181 MB / 181 MB / 134,414,240 |
| Recorder: state / segments / errors / slowest sync seen | recording / 1 / 0 / 4.0 ms |
| Clock: wraps / resets / drift at end | 1 / 1 / -0.04 ppm |
| Client: connects / errors / messages | 1 / 0 / 220,928 |
| Offline pass: frames, decode digest, analysis digest, epochs, wraps | all equal to live |

Reading it:

- **No loss anywhere for an hour, and the accounting identities held.** Sent = received = recorded = decoded.
- **p50, p95 and p99 match the 20-second runs.** W1b in the short benchmark: p50 32 us, p99 82 us. No drift with run length.
- **The maximum is 60.8 ms and its cause is not identified.** The cumulative maximum stepped up three times: to 9.5 ms in the first 20 s, to 31.7 ms near 150 s, and to 60.8 ms near 2,110 s. None lines up with the clock wrap, the reboot, a queue spike or a slow sync. The second coincides with other commands being run on the same two cores. The machine is a shared cloud VM with no real-time scheduling. Treat the maximum as "tens of milliseconds can happen on a busy 2-core VM" and not as a property of the daemon until it is rerun on an idle machine. The decoder queue never exceeded 38 frames, so nothing was at risk of being dropped.
- **Memory is bounded but not perfectly flat.** The store reached its 181 MB ceiling after five minutes and evicted 134 million old samples, all counted. RSS then grew 2 MB in 40 minutes. The likely source is the prediction history, which is capped at 4,096 entries and held 3,783 at the end, so it had not reached its cap. Not confirmed by profiling. The lists of monitor events and phase transitions have no cap. They grow by a few hundred bytes per flight. This misses the provisional "under 1% per hour" criterion below by a small margin and needs a longer run to see the plateau.
- **Clock handling held over the hour.** One wrap unwrapped, one reboot detected as a new epoch, and the offline pass found the same epoch and wrap from the recording alone.
- **The monitor raised 3 events on clean flights.** 9 of the 12 events are the 9 flights with the injected bias. The other 3 are false. See the next section.

## Phase IV: monitor false-event rate against sensor rate

The soak fed the analysis module at 1 kHz. The Monte Carlo behind the "1 false event in 500 flights" figure uses a 100 Hz accelerometer and a 50 Hz barometer. So the question was whether the rate matters. It does.

Command: `cargo run --release -p downrange-flight --example rate_sweep -- 300`. Clean flights only, seeds 0 to 299.

| Accelerometer | Barometer | Clean flights | Flights with a false event |
|---|---|---|---|
| 100 Hz | 50 Hz | 300 | 0 (0.0%) |
| 200 Hz | 100 Hz | 300 | 2 (0.7%) |
| 500 Hz | 500 Hz | 300 | 13 (4.3%) |
| 1,000 Hz | 1,000 Hz | 300 | 35 (11.7%) |

The CUSUM threshold is per sample, so more samples per second means more chances to cross it, and a tighter filter makes small model errors look larger. The thresholds are valid at the rates they were tuned for and nowhere else. This is a known limitation of 0.1.0-alpha.1. The module states it in its assumptions, which the workstation shows. Fixing it (thresholds per unit time, or decimating the monitor's input) is the first item on the post-release list.

## Phase IV: telemetry path with the default memory budget

Same commands as the Phase III table. The benchmark harness now uses the mission default of 512 MB instead of no limit. Raw output in `bench/results/phase4/`.

| | W1a | W1b | W2 | W3 | blast |
|---|---|---|---|---|---|
| In-daemon loss | 0 | 0 | 0 | 0 | counted, sums exact |
| Latency p50 | 39 us | 32 us | 37 us | 14.7 ms | 62.9 ms |
| Latency p99 | 172 us | 82 us | 229 us | 79.7 ms | 100.7 ms |
| Latency max | 1.5 ms | 3.4 ms | 15.7 ms | 80.1 ms | 107.6 ms |
| CPU of one core | 2.5% | 7.4% | 14.8% | 6.4% | 191.8% |
| Peak RSS | 4 MB | 18 MB | 169 MB | 228 MB | 310 MB |
| Store when full | 33 MB | 78 MB | 512 MB, scaled | 512 MB, scaled | 512 MB, scaled |
| Samples evicted from memory | 0 | 0 | 2,105,000 | 0 | 85,936,800 |

- **The 11.1 GB case is gone.** W3 with no retention and no budget given now tops out at 512 MB, and the daemon logs a warning that the buffers were scaled. Before, the harness passed "no limit".
- **Overload memory.** Peak RSS under blast fell from 697 MB to 310 MB.
- **Blast accounting.** Sent 2,589,055 = received 2,427,075 + lost before the daemon 161,980. Received = recorded 2,122,360 + dropped at recorder 304,715 = decoded 1,019,173 + dropped at decoder 1,407,902.
- W2's maximum (15.7 ms) is higher than in Phase III (8.4 ms). One run each, on a shared VM. p50 and p99 are unchanged or better. Not investigated.

## Not measured yet

| Quantity | Why not | How |
|---|---|---|
| UI frame time | Only run under software rendering in a virtual display | Log egui frame times to a histogram; run 6 plots at each window preset on the reference laptop |
| End-to-end display latency | No timestamp reaches the frame | Stamp the newest sample time drawn each frame; later a photodiode for glass-to-glass |
| GPU use | No GPU here | Platform tools on the reference laptop |
| Kernel-to-user delay | No `SO_TIMESTAMPNS` yet | Add kernel receive stamps on Linux |
| Memory growth over many hours | Longest run is 1 hour | 8 h soak at W1b with RSS sampled every minute |
| Disk faults on a real filesystem | Tests inject write failures through the `Sink` trait, including the OS "No space left on device" error. No real full disk yet | Run against a small tmpfs to fill it; a FUSE or dm-delay device for slow writes |
| Network jitter, reorder | Generator has loss, corruption, reorder, duplicate and bursts; jitter is missing | Add per-frame delay jitter to `Framer`; or `tc netem` on Linux |
| macOS, Windows, ARM | Not run | CI matrix covers build and tests; benchmarks by hand |
| Comparison with Qt | Baseline doesn't exist | See below |

## Harness design for the rest

Already in `downrange-bench`: deterministic generation, configurable packet sizes and channel counts through the workload mix, burst traffic, per-stage loss accounting, queue occupancy, latency percentiles, CPU and peak memory, recording throughput, with or without recording and client. Already in `downrange-gen`: seeded loss, corruption, reordering, duplication and bursts.

To add, in order:

1. `--jitter-ms` and `--disk <path>` options, and a JSON results schema with machine metadata so runs can be compared across commits.
2. An analysis load option: N unscented predictions per second and an FFT monitor, to produce W5. Analysis now runs inside the daemon, so this is unblocked.
3. UI frame-time export and a scripted camera (fixed window presets, fixed channel set) so UI runs are repeatable.
4. A Qt baseline: C++20, Qt 6 LTS, worker thread for decode, the same min/max decimation, a custom RHI line item, same wire protocol and workloads. Publish it and invite Qt developers to improve it before any comparison is quoted.

## Acceptance criteria for v0.1

Provisional. To be fixed after runs on the reference laptop.

| Criterion | Target |
|---|---|
| W1b and W2, 30 minutes | Zero in-daemon loss. p99 socket-to-stored under 1 ms. W1b met for 60 minutes with analysis on (p99 86 us). W2 not yet run long |
| W3 | Zero in-daemon loss with default queues |
| Overload | Accounting identities hold exactly. Receive thread never blocks |
| Crash | Everything up to the last sync is recovered |
| Replay | Digest equals live digest |
| UI | 6 plots, 1 h window at 100 Hz: frame time p99 under 16.7 ms on the reference laptop |
| Soak | RSS growth under 1% per hour after warm-up, 8 hours. Measured so far: 1.4% per hour over the second half of a 1-hour run |

## Re-measured on the Phase V branch (2026-11-24)

The numbers above were taken on 0.1.0-alpha.1. These were taken on branch `phase5-system-model` (0.2.0-alpha.1 plus the system-definition work), same kind of machine: a 2-vCPU cloud VM, Intel Xeon at 2.30 GHz, Linux, release build with debug info. One run of 10 s per workload. That is one repetition: treat differences from the table above of less than a factor of two as noise.

| Workload | Samples/s stored | Lost | rx-to-stored p50 | p99 | CPU of one core | Peak RSS |
|---|---|---|---|---|---|---|
| W1b, 70 ch wired | 40,300 | 0 | 27 us | 102 us | 6.9% | 12 MB |
| W2, 2,000 ch | 551,000 | 0 | 55 us | 426 us | 21.2% | 122 MB |
| W3, 10,000 ch in 30 s bursts | 329,700 | 0 | 29 ms | 134 ms | 10.5% | 191 MB |

W2's p99 is higher than the 229 us measured on 0.1 and its CPU is higher (21% against 15%). The decoder now also evaluates limits and the derived-channel hook on every frame. One run each does not separate that from machine noise. It is a regression to watch, not an established one.

Offline, with the model-based checks running: a 20-minute recording of the loop (120,000 frames, 600,000 samples including two derived channels, six checks) is verified in 0.24 s and its six requirements are evaluated in 0.23 s, single-threaded, including reading the file. That is about 500,000 frames per second through decode, derived channels, limits and checks.

Plug-in round trip with the Python example: p50 94 us, p99 0.9 ms per sample, from the daemon's own counters during one run.

### Not measured

The workload matrix asked for is mostly unfilled:

- No interface frame times. Nothing measures the workstation's frame rate with 6, 20 or 40 plots. The test machines render in software on a virtual display, which would say little about a real GPU.
- No 10 kHz channels, no 1,000,000 samples/s sustained beyond the 20 s overload run on 0.1.
- No video. Cameras are not recorded, so there is no recording overhead to measure.
- No replay seek (there is no seek).
- No run longer than the one-hour soak on 0.1. Not repeated.
- No hardware. Every number is the simulator on the same machine as the daemon. Nothing here is a latency guarantee, and none of it is real-time in the hard sense.
- One machine, one repetition.

No performance regression test was added to CI. The hosted runners' timing varies too much for a threshold to mean anything without many repetitions.

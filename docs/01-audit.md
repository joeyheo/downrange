# Deliverable A: architecture audit of the Phase I report

Scope: the ten assumptions in the Phase I report most likely to cost months if wrong. Each entry gives the assumption, why it's shaky, what breaks, the alternatives, the fastest experiment, and the call. Where an experiment was run in this phase, the result is given. Every measurement is from a 2-vCPU cloud VM (Intel Xeon 2.3 GHz, 8 GB, Linux 6.18). Treat them as order-of-magnitude until rerun on your laptop. Raw output is in `bench/results/`.

## Status after Phase III

The audit below is the Phase II text, kept as written. This table says what has happened to each open item since.

| Open item | Status now |
|---|---|
| 10,000 channels cost 2.7 GB at start | **Fixed.** Cause found by probe: zeroed allocations became partly resident (ADR-004 update). Buffers are now reserved on first use, sized per channel, under a memory budget. W3 starts at 7 MB. Numbers in doc 05 |
| Disk-full path coded but untested | **Fixed and extended.** Five tests, including the real `ENOSPC` from `/dev/full`. Unsynced frames are counted as lost. Recording resumes in a new segment when storage returns (ADR-005 update) |
| Vehicle clock reset needs a daemon restart | **Fixed.** Clock epochs, wrap handling, drift reporting (ADR-012) |
| Client stream unauthenticated | **Contained, not solved.** The daemon refuses non-loopback addresses. Authentication is still not built (ADR-011) |
| UI has no automated tests | **Partly fixed.** Everything the operator is told lives in a view model with 10 tests, plus 2 end-to-end model tests against a real daemon. A smoke script runs the workstation on a virtual display. No pixel comparison |
| macOS and Windows not validated | **Still open.** No access to those systems from the development environment. Steps are in doc 08, section 9 |
| `.github` directory | **Done.** `dot-github` was moved to `.github` in your folder |
| Analysis not connected to the daemon or UI | **Done.** Runs live on its own thread, streams typed results, is drawn in the workstation, and reproduces on replay (doc 03) |
| Decoder allocates two boxed frames per datagram | Open. Not a measured problem |
| Per-sample 128-bit divide in the decimator | Open |
| Kernel receive timestamps | Open |
| QML comparison | Open, deliberately. egui is adequate for the alpha (ADR-003) |
| Independent 6-DoF truth for the analysis | Open. The biggest gap in what the numbers mean |

Two things Phase III found that Phase II missed:

- **Recorded did not mean durable.** Frames were counted as recorded when handed to a buffered writer. A failing disk could lose up to a second of them while the counter said otherwise. Fixed: the count now drops back to what was synced.
- **JSON lost a bit.** A float sent through JSON came back 1 unit in the last place different, which broke bit-for-bit comparison of live and replayed events. Fixed with exact round-trip parsing.

One thing Phase III tried and reversed: growing channel buffers by doubling. It raised worst-case latency at W2 from 4 ms to about 50 ms. Measured, removed, documented in ADR-004.

## Verdict table

| Phase I decision | Verdict |
|---|---|
| Separate headless daemon and UI process | **Accept.** Built and tested. |
| Record raw bytes before decoding | **Accept.** Built and tested. |
| Rust for the runtime | **Accept.** |
| Classical estimation and monitoring before ML | **Accept.** |
| Measured / Estimated / Predicted / Monitored as distinct types | **Accept**, with a tighter contract (doc 03). |
| MCAP for raw recording | **Accept, provisional.** Crash recovery tested. Overhead measured. |
| Dual MIT / Apache-2.0, no relicensing CLA | **Accept.** |
| "P0 never drops", "zero raw loss" | **Reject** as worded. Replaced by an operating envelope and loss counters. |
| egui + wgpu as the UI stack | **Keep, provisional.** Not benchmarked against Qt. Cheap to reverse because of the socket boundary. |
| Custom wgpu plot renderer in weeks 1 to 2 | **Defer.** Decimation removes the need for line plots. |
| Arrow-style columnar buffers in live ingestion | **Change.** Plain columnar rings live. Arrow only at export. |
| Lock-free SPSC rings and shared memory between processes | **Change.** Bounded channels, one mutex, TCP. Measured to be enough. |
| Fixed-rate 200 Hz estimator tick | **Change.** Estimators are driven by samples in log order, or replay isn't reproducible. |
| 9-state EKF with baro bias, accel bias and ballistic coefficient | **Reject** for v0. Two of those states aren't observable with the sensors assumed. |
| CUSUM threshold h of about 5 | **Reject.** Gives a false alarm about every 10 s at 50 Hz. |
| 1-sigma and 2-sigma coverage "should be about 68% and 95%" | **Reject** as an expectation. It's a property to test. |
| Monte Carlo landing with N from 100 to 2,000 on a P3 budget | **Test.** Cost model below says N of 1,000 at 1 Hz takes most of a core. |
| 10 crates, 13 weeks, 3 OS installers, Qt baseline | **Reject.** 2 crates and 3 apps now. Two schedules in doc 06. |

## 1. "The acquisition path never loses raw packets"

**Assumption.** P0 threads plus raw-first recording mean zero loss.

**Why it's wrong.** Software owns only the stretch between the socket read and the write call. Loss happens outside that stretch:

| Where | Mechanism | Can the daemon prevent it? | Can it detect it? |
|---|---|---|---|
| RF link, network | Fading, collisions, router drops | No | Yes, by sequence gaps, if the protocol has a counter |
| Kernel socket buffer | Datagrams arrive faster than the process reads | Only by reading faster and asking for a larger buffer | Only indirectly, by sequence gaps |
| Process stall | Scheduler, page fault, GC-free but still preemptible | Reduce, not remove | Yes |
| Internal queues | Disk or decoder slower than arrival | Size the queue for the burst | Yes, exactly |
| Storage | Disk full, I/O error, slow fsync | No | Yes |
| Power loss, kill -9 | Bytes in user-space and page-cache buffers vanish | Bound it with fsync interval | After restart |
| Storage lying | Drive cache acknowledges fsync it hasn't done | No | No |
| Corruption | Bit flips past a 32-bit CRC, bad RAM | No | Probabilistically |

**Consequence if believed.** Nobody builds the counters, so loss is silent. An operator trusts a recording with holes.

**What replaced it.** An accounting identity that tests enforce:

```
received = recorded + dropped_at_recorder_queue + oversize
received = decoded  + dropped_at_decoder_queue + rejected (wire, crc, schema) + oversize
```

**Experiments run.**

- `blast`: 296,568 frames/s offered for 8 s (about 50 times W2). 12.0% lost in the kernel buffer before the daemon saw them. 8.4% of received frames dropped at the recorder queue. 47.1% dropped at the decoder queue. Both identities held to the frame.
- `w2`: 5,510 frames/s (551,000 samples/s) for 20 s. Zero loss at every stage. Peak queue depth 24 of 8,192.
- `w3`: 3,000 frames back to back once per second. Zero loss. Decoder queue peaked at 2,112.
- Crash test: 1,000 frames, sync, 300 more frames, then a copy of the file as a power cut would leave it. Exactly 1,000 frames recovered, flagged as truncated.

**Recommendation.** Publish the envelope (doc 02), never the word "never". Loss budget for v0.1: zero in-daemon loss inside the envelope; at most `sync_ms` (default 1,000 ms) of data lost on power failure; every loss outside the envelope counted.

**Not done yet.** Kernel receive timestamps (`SO_TIMESTAMPNS`). Today the timestamp is taken in user space after `recv` returns, so it includes scheduling delay. Disk-full behaviour is coded (recorder goes to FAILED, decode continues) but has no automated test.

## 2. egui and wgpu were chosen before any Qt comparison

**Assumption.** Rerun proves egui + wgpu works for this.

**Why it's incomplete.** Rerun proves a fast single-window data viewer. It doesn't prove a multi-monitor operator station with native menus, input methods, screen readers and print. egui's own README says immediate mode is "easier to use, but less powerful" and that advanced layout is at odds with the model. eframe 0.37 needs Rust 1.95, so the UI pins a very recent toolchain.

**Consequence if wrong.** A UI rewrite in year 2.

**Alternatives.** See ADR-003 for the four-way comparison. The short version: Slint's licence options are GPLv3, a royalty-free licence that excludes embedded use and requires attribution, or paid. That conflicts with an MIT/Apache-only dependency tree. Qt via CXX-Qt needs two toolchains; its bridge macro has been stable since 0.7 (October 2024) but `cxx-qt-lib` isn't at 1.0. Qt Graphs is GPLv3-only for open-source users.

**Fastest experiment.** Build the same three panels (channel table, six plots, health bar) in QML against the existing TCP protocol. The daemon doesn't change. Compare frame time, cold start, binary size, lines of code, and hours spent. Budget: 3 days.

**Recommendation.** Keep egui, marked provisional. The first UI slice is one 400-line file plus a 120-line link module, and it compiled and ran on the first attempt. That is evidence for development speed and nothing else. The daemon-to-UI boundary is a documented socket protocol with no shared memory, so a Qt front end can be added beside egui instead of replacing it.

## 3. A custom GPU plot engine is needed early

**Assumption.** egui_plot tessellates on the CPU and chokes at 500k points, so Downrange needs its own wgpu line renderer in weeks 1 and 2.

**Why it's incomplete.** A 1,920-pixel plot has 1,920 columns. With min/max decimation the renderer gets at most 4 points per column whatever the dataset size. The bottleneck moves from drawing to the range query.

**Measured** (`downrange-bench --workload decimate`, one trace, single thread, direct scan with no pyramid):

| Samples in view | Median time | Points out at 1,920 columns |
|---|---|---|
| 100,000 | 0.57 ms | 3,873 |
| 1,000,000 | 9.0 ms | 4,166 |
| 10,000,000 | 52.6 ms | 7,037 |

**Reading.** About 5 to 9 ns per sample. Six traces at 60 fps leaves roughly 2 ms each, so the direct scan is fine up to about 300,000 samples in view per trace. That's 50 minutes at 100 Hz or 5 minutes at 1 kHz. Beyond that a min/max pyramid makes the cost depend on columns only. The scan also does a 128-bit divide per sample, which is a cheap thing to remove first.

**Not measured.** egui_plot's own draw time for about 8,000 points per trace. The UI ran at interactive rates under software rendering in a virtual display, which isn't a benchmark.

**Recommendation.** No custom renderer now. Order of work: (1) remove the per-sample divide, (2) build the pyramid when a real workload exceeds 300k samples in view, (3) write a wgpu renderer only for things decimation can't fix: scatter, heatmaps, 3D trajectories. Correctness rules the decimator already enforces and tests: extremes are never dropped, gaps and non-finite values break the line, and the plot header says how many samples became how many points.

## 4. Arrow columnar buffers in the live path

**Assumption.** Arrow-style buffers everywhere give zero-copy export and Python interop.

**Why it's shaky.** Arrow arrays are immutable once built. A live ring buffer is the opposite: append and overwrite forever. Forcing one into the other means builders, chunking and compaction in the hot path, plus a large dependency in the daemon.

**What was built.** Three preallocated arrays per channel (`i64` time, `f64` value, `u8` quality) with a monotonically increasing sample index. That is already columnar. Converting a time range to Arrow or Parquet is a copy at export time, off the hot path.

**New problem found.** One global capacity per channel doesn't scale. For 10,000 channels at 65,536 samples each the store reserves 11.1 GB of address space, and the process showed 2.67 GB resident before any data arrived. Cause not investigated. Fix: size each ring from its packet rate and a retention time.

**Recommendation.** Keep plain columnar rings. Add `arrow` and `parquet` only in an export tool.

## 5. Lock-free queues and shared memory by default

**Assumption.** SPSC lock-free rings between stages and shared memory to the UI are needed for performance.

**Why it's shaky.** At W2 the daemon handles 5,510 frames/s. A mutex held for about a microsecond per frame is idle 99% of the time. Shared memory between processes needs unsafe code, a different API on each OS, and a story for a reader seeing a half-written record after a writer crash. It also welds the UI to the same machine.

**Measured with bounded std channels, one mutex around the store, and loopback TCP to one client:**

| Workload | Samples/s | Socket read to stored, p50 / p99 / max | In-daemon loss | CPU (sender + daemon + client) |
|---|---|---|---|---|
| W1a radio rocket | 340 | 41 us / 172 us / 0.34 ms | 0 | 2.4% of one core |
| W1b wired rocket | 40,300 | 25 us / 78 us / 2.2 ms | 0 | 7.3% |
| W2 2,000 channels | 551,000 | 37 us / 279 us / 3.8 ms | 0 | 15.0% |

Decode saturates near 138,000 frames/s (13.8 M samples/s) on this VM, about 25 times W2.

**Recommendation.** Keep the simple mechanisms. Revisit when a real workload shows p99 above 1 ms attributable to lock contention, or when a UI needs more than about 50 MB/s. Remote UIs come free with TCP.

## 6. "Deterministic processing" and "bit-for-bit replay"

**Assumption.** The runtime is deterministic and replay reproduces every alarm bit for bit.

**Why it's incomplete.** Live arrival timing isn't deterministic. Thread scheduling isn't. Floating point is reproducible for the same binary on the same CPU family, and not promised across compilers or architectures. The Phase I design also ran estimators on a fixed 200 Hz host timer, which makes their inputs depend on wall-clock timing and breaks replay outright.

**What can be promised.** Given the same recording, the same mission file and the same build, decode produces identical samples. Tested: the live digest, the offline digest and the replay digest match over 6,000 frames with loss, corruption, reordering and duplication injected.

**Recommendation.** Analysis code takes samples in recorded order and vehicle time. It never reads the host clock. Then "replay reproduces analysis" is the same promise as "replay reproduces decode". The flight module already follows this rule and has a bit-reproducibility test.

## 7. The nine-state EKF

**Assumption.** One EKF estimates position, velocity, barometer bias, accelerometer bias and ballistic coefficient from baro, GPS and an accelerometer.

**Problems.**

- With the accelerometer as the process input, drag is already inside the measurement. The filter doesn't need a ballistic coefficient to estimate state. Only the predictor needs one.
- Barometer bias is unobservable without an independent altitude. GPS altitude under high dynamics is slow, laggy and sometimes absent.
- Accelerometer bias and ballistic coefficient both act on vertical acceleration in coast. They separate only through the velocity dependence of drag, which is weak near apogee.
- The report doesn't say whether the accelerometer reading is specific force or inertial acceleration. On the pad an accelerometer reads +1 g, in free fall about zero. Get this wrong and the filter is off by 9.8 m/s^2.
- 1 kHz IMU data over a hobby radio isn't realistic. Typical links carry tens of packets per second, so the ground filter sees 10 to 50 Hz, with loss.

**What was built instead.** A two-state linear Kalman filter, altitude and vertical velocity, accelerometer as input, barometer as measurement. It's small enough to validate fully (doc 03). Its limits are written at the top of `kf.rs`.

**Fastest next experiment.** In coast, specific force is pure drag, so `beta = -rho * v * |v| / (2 f)` can be computed directly from the accelerometer and the velocity estimate with a recursive least-squares fit. No augmented state. Compare apogee error with fixed vs fitted beta under the 20% Cd spread case, where coverage is currently 67.8%.

**Recommendation.** Grow the estimator only when a measured failure demands it. Next step is a 3-D error-state filter when attitude and GPS are in the stream.

## 8. Uncertainty is assumed to be calibrated

**Assumption.** Sigma points give a covariance, so 2-sigma bands cover 95%.

**Measured** (500 seeded flights each, 2-sigma coverage of true apogee, prediction made 2 s after burnout):

| Case | 2-sigma coverage | Factor to fix it |
|---|---|---|
| Prior matches reality (Cd spread 10%, assumed 10%) | 94.8% | 1.02 |
| Prior overconfident (true spread 20%, assumed 10%) | 67.8% | 1.98 |
| Accelerometer bias 1 m/s^2, scored 5 s after burnout | 0.0% | 11.3 |

**Reading.** The band is exactly as good as the prior. A fault makes it meaningless while the reported sigma keeps shrinking (0.4 m against an 8 m error).

**Recommendation.** Coverage is an acceptance test (A2, A3). The Monte Carlo harness reports the recalibration factor. Predictions carry a validity field, and an open monitor event marks them suspect. The UI must show "model-conditional" next to every band.

## 9. Detector thresholds and Monte Carlo cost were never costed

**CUSUM.** The report suggested slack 0.5 and threshold about 5. Siegmund's approximation gives a one-sided in-control run length of about 940 samples. At 50 Hz, two-sided, that's a false alarm roughly every 10 s. Test `h_of_five_would_alarm_constantly` shows more than 90 of 100 clean 60-second runs alarming. The default is now 12 (about 1 in 140 clean flights by the same formula; measured 1 in 500).

**Alarm floods.** The first run with a persistent bias raised 528 events in one flight. Re-fires are now folded into one open event. One condition, one alarm.

**Monte Carlo cost.** Measured: one 8-second coast trajectory with RK4 at 10 ms costs 92 us. An unscented apogee prediction (7 trajectories) costs 653 us, so 10 Hz prediction uses 0.65% of a core. A landing trajectory with a 70-second parachute descent is about 9 times longer, so roughly 0.8 ms each. N of 1,000 is then 0.8 s of CPU per update, single-threaded. At 10 Hz only about 12 samples fit in a 10 ms budget. This is an estimate from the measured per-step cost, not a measurement of a landing model.

**Recommendation.** Unscented transform for apogee at 10 Hz. Monte Carlo landing at 1 Hz or slower, on its own thread, cancellable, with N chosen from the budget. See ADR-009.

## 10. Schedule and repository size

**Assumption.** One developer at 25 to 35 hours a week ships ten crates, a GPU renderer, an EKF, seven monitors, a Qt baseline app and installers for three operating systems in 13 weeks.

**Why it's wrong.** Each of the renderer, the Qt baseline and cross-platform packaging is a multi-week job for someone who has done it before. The week-1 exit test ("10 M points pan under 16 ms") assumed the renderer existed.

**What was done.** Two library crates and three apps. Nothing empty. The whole first slice plus the first intelligence increment is about 6,700 lines of Rust including tests.

**Recommendation.** Two schedules in doc 06, both built from pieces that are useful alone.

## Things Phase I got right and this phase kept

Process isolation, raw-first recording, schema-driven decode, Rust, MCAP, permissive licensing, classical methods first, ML and LLM out of process and read-only, and the four-level vocabulary of detection, isolation, diagnosis and prognosis. The audit changed mechanisms and numbers. It didn't change the shape.

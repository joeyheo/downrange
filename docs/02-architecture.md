# Deliverables B and C: architecture for the first working release

This describes what exists in the repository today. Anything not built is labelled.

## Process and thread layout (built)

```mermaid
flowchart LR
  subgraph vehicle [Vehicle or simulator]
    GEN[downrange-gen]
  end
  subgraph downranged [downranged process]
    RX[rx thread<br/>recv, timestamp]
    QR[(recorder queue<br/>8,192 frames)]
    QD[(decoder queue<br/>8,192 frames)]
    REC[recorder thread<br/>MCAP, fsync timer]
    DEC[decoder thread<br/>validate, clock, sequence, decode]
    ST[(channel store<br/>columnar rings, 1 mutex)]
    QA[(analysis queue<br/>8,192 batches)]
    ANA[analysis thread<br/>estimate, predict, monitor]
    AS[(analysis state<br/>series, predictions, events)]
    ACC[accept thread]
    C1[client thread 1]
    C2[client thread n]
  end
  subgraph ui [downrange-ui process]
    LK[link thread]
    MD[(local model)]
    DRAW[UI thread<br/>decimate, draw]
  end
  DISK[(recording.mcap)]

  GEN -- UDP, VTP frames --> RX
  RX -- try_send --> QR --> REC --> DISK
  RX -- try_send --> QD --> DEC --> ST
  DEC -- try_send, bound channels only --> QA --> ANA --> AS
  ACC --> C1 & C2
  ST -- copy new samples --> C1 & C2
  AS -- copy new results --> C1 & C2
  C1 -- TCP, daemon to client only --> LK --> MD --> DRAW
```

Four properties this layout gives, each with a test:

1. **The receive thread never waits.** It calls `try_send` on both queues. A full queue costs one counted frame, not a stall. (`full_queues_drop_and_count_instead_of_blocking`)
2. **Recording and decoding are independent.** A slow disk can't blind the UI. A decoder bug can't cost recorded bytes. Bad frames are recorded too. (`bad_input_is_counted_recorded_and_never_decoded`)
3. **Analysis can't hurt acquisition.** The decoder hands samples to the analysis thread with `try_send`. A slow module loses its own input. A panicking module is caught, dropped and reported. (`a_slow_analysis_module_loses_its_own_input_not_telemetry`, `a_crashing_analysis_module_cannot_stop_acquisition_or_recording`)
4. **Clients can't hurt acquisition.** Each client has its own thread and cursors. The store lock is released before any socket write. A client that stops reading is disconnected after 2 s. (`a_dead_or_stalled_client_does_not_affect_acquisition`)

## Data flow for one frame

```mermaid
sequenceDiagram
  participant K as Kernel socket buffer
  participant RX as rx
  participant REC as recorder
  participant DEC as decoder
  participant S as store
  participant C as client thread
  K->>RX: datagram
  Note over RX: stamp monotonic + wall clock<br/>reject if > 1,472 bytes (counted)
  RX->>REC: boxed frame (try_send)
  RX->>DEC: boxed frame (try_send)
  REC->>REC: append MCAP message, flush + fsync every sync_ms
  DEC->>DEC: magic, version, length, CRC-32
  DEC->>DEC: sequence tracker (gap, late)
  DEC->>S: lock, push samples, unlock
  loop every 33 ms
    C->>S: lock, copy samples after cursor, unlock
    C->>C: write to TCP (2 s timeout)
  end
```

## Execution model

| Thread | Owns | Blocks on | Deadline or period | On overload |
|---|---|---|---|---|
| rx | UDP socket | `recv`, 50 ms timeout | None. Runs when data arrives | Kernel buffer fills. Loss shows as sequence gaps |
| recorder | MCAP file | Queue, 50 ms timeout | Flush + fsync every `sync_ms` (1,000) | Queue fills. `rec_dropped` counts each frame |
| decoder | Clock tracker, sequence tracker, digest, latency histogram | Queue, 50 ms timeout | None | Queue fills. `dec_dropped` counts each frame |
| analysis | The analysis module and its outputs | Queue, 50 ms timeout | None. Driven by samples in log order, never by a timer | Queue fills. `ana_dropped` counts each sample. Module panic: caught, `ana_state` FAILED |
| accept | TCP listener | Non-blocking accept, 20 ms poll | | More than 8 clients are refused |
| client (each) | Its socket, its cursors | Socket write, 2 s timeout | 33 ms period | Sends at most 16,384 samples per channel and about 8 MB per message. Falls behind, then `skipped` tells the client what it missed |
| UI link | Its socket, local model | Socket read, 2 s timeout | | Reconnects every 0.5 s |
| UI draw | Nothing shared | Model mutex, once per frame | Display refresh | Decimation bounds work by pixels |

No thread has real-time priority and none pins a core. That is deliberate for v0: it runs unprivileged on a laptop on three operating systems. `SCHED_FIFO` and `mlockall` are a Linux-only option to add when a measured tail demands it.

Memory: a channel's buffer is reserved when its first sample arrives, sized from the packet's `rate_hz` times `store.retention_s`, capped at `store.capacity`, all under `store.memory_budget_mb`. Idle channels cost nothing. Queue slots are boxed 1.5 kB frames, two per datagram (one per queue). Those are the known allocations in the hot path.

Time: three times are kept apart (ADR-012). The raw vehicle timestamp stays in the recording untouched. Receive time (monotonic and wall clock, taken in user space) is recorded per frame. The store, the client stream and analysis use an aligned mission time computed from those two, which handles counter wrap and vehicle reboots without a restart. A sample older than the newest one stored for its channel is not inserted and is counted (`late_samples`). It is still in the raw recording.

Network exposure: telemetry input binds whatever address the mission file says. The client stream binds loopback only; anything else is refused at startup (ADR-011).

## Operating envelope (v0, measured on a 2-vCPU cloud VM)

Inside this envelope the daemon lost nothing in the runs below. Outside it, loss is counted.

| Quantity | Tested without in-daemon loss | Where it broke |
|---|---|---|
| Sustained frame rate | 5,510 frames/s, 428-byte frames, 20 s | Offered 296,568 frames/s: 47% dropped at the decoder queue, 8% at the recorder queue, 12% in the kernel |
| Sustained sample rate | 551,000 samples/s over 2,000 channels | Decode saturated near 13.8 M samples/s |
| Burst | 3,000 frames back to back, once per second | Queue peaked at 2,112 of 8,192. A burst over about 8,000 frames would overflow at default settings |
| Recording throughput | 2.6 MB/s sustained (W2) | 112 MB/s during blast, with one fsync taking 121 ms |
| Frame size | Up to 1,472 bytes | Larger datagrams are counted and discarded |
| Power loss | Everything up to the last sync recovered | Up to `sync_ms` of data plus queue contents can be lost |
| Storage failure | Decode, analysis and clients unaffected; loss counted; recording resumes in a new segment | Everything since the last sync, and everything until storage returns, is not saved |
| Vehicle clock | Reboot mid-session, 32-bit wrap, 5% reordering, +/-500 ppm drift | A backward jump under 1 s is treated as late data, not as a reset |
| Channels | 10,000: 8 MB resident at start, 228 MB after 20 s, 512 MB at most with default settings (the budget scales the buffers and logs a warning). With `retention_s = 60`: 11 MB store, 35 MB peak | First burst on 10,000 new channels costs about 80 ms once, for the allocations. A budget too small for 64 samples per channel is refused at load |
| Run length | 1 hour at W1b with analysis, recording and a client: zero loss, p99 86 us, RSS 196 MB | Maximum latency reached 60.8 ms once, cause not identified, on a shared 2-core VM |
| Clients | 1 draining client at 10 MB/s | Not tested beyond 2 |

Not yet tested: anything longer than 1 hour, a real small filesystem filling up, a real network with jitter, Windows, macOS, ARM.

## Failure scenarios

| Scenario | Behaviour | Status |
|---|---|---|
| UI crashes or is killed | Daemon logs a disconnect. Acquisition and recording continue. UI restarts, reconnects, receives up to 65,536 samples of backlog per channel | Tested |
| UI stops reading | Disconnected after 2 s. Other clients unaffected | Tested |
| Daemon stops | UI shows "DAEMON NOT CONNECTED" with the reason, keeps last values labelled as old, retries every 0.5 s, resets on reconnect | Tested (model level) |
| Telemetry stops | UI top bar shows a running "NO TELEMETRY FOR n s" clock after 1 s. Values turn grey after 2 s | Built, seen in screenshot runs, no automated test |
| Burst above queue size | Frames dropped at the full queue and counted. Receive thread keeps reading | Tested |
| High sustained rate | Same as burst. Health shows queue depth against capacity | Tested (blast) |
| Corrupt frame | Rejected by CRC, counted, still recorded raw | Tested, every single-bit flip |
| Unknown packet id or wrong payload size | `decode_errors` counted, frame recorded raw, decoding continues | Tested |
| Invalid mission file | Daemon refuses to start and prints the reason | Tested at schema level |
| Recording path exists | Daemon refuses to start. It never overwrites | Tested |
| Write or fsync error, full disk | Recorder state goes to FAILED with the OS error logged. Frames since the last sync move to `rec_dropped`. Decode, analysis and clients continue. The UI shows "RECORDING FAILED: data is NOT being saved" in red | Tested, including real `ENOSPC` on Linux |
| Storage comes back | Recorder opens `<name>.part2.mcap` and resumes. `rec_segments` increments. The UI keeps saying frames were lost | Tested with an injected sink |
| Partial writes | Retried until complete. Recording intact | Tested |
| Slow disk | Recorder queue grows, then drops and counts. `rec_sync_us` shows fsync time | Built, seen in blast, no fault-injection test |
| Power loss or kill -9 | File has no footer. Reader recovers complete chunks and reports `truncated` | Tested |
| Reordered or duplicated frames | Counted as `seq_late`. Their samples are not inserted if older than what is stored | Tested |
| Vehicle clock resets | Confirmed after 3 frames. New clock epoch, time keeps moving forward, first samples flagged, sequence tracker restarts. No daemon restart | Tested |
| Vehicle counter wraps | Unwrapped exactly when the mission declares the counter width | Tested, microsecond and millisecond counters |
| Clock drift between vehicle and host | Measured per epoch and reported. Not corrected | Tested at +200 and -500 ppm |
| Analysis module panics | Caught. Module stopped, `ana_state` FAILED, UI says estimates are frozen. Acquisition and recording continue | Tested |
| Analysis module too slow | Its input queue overflows and is counted. Decode is not delayed | Tested |
| Lossy link into the estimator | 5% loss, 2% reordering, 1% corruption: no divergence, no false event in the test flight | Tested, one seed |
| Client stream on a public address | Refused at startup | Tested |
| No network at all | Everything works with loopback only | Tested (`scripts/airgap-test.sh`) |

## Analysis data flow (built)

```mermaid
flowchart LR
  DEC[decoder] -- samples of bound channels, log order --> ANA[analysis thread]
  ANA --> E[estimated series<br/>own rings, own ids]
  ANA --> P[predictions<br/>records with model, validity, stale-after]
  ANA --> M[monitor events<br/>records with evidence, updated in place]
  ANA --> T[transitions]
  E -- kind 3 --> C[client threads]
  P & M & T -- kind 4, JSON --> C
  ST[(channel store)] -- kind 2 --> C
```

Analysis outputs are not written to the recording. They are recomputed from it: the same samples in the same order give the same outputs, and tests compare digests across live, offline and replay. The cost is that a recording made with one version of a module is re-analysed by whatever version reads it. Component versions are in every record so a difference can be traced.

Not built: a worker tier for budgeted jobs (Monte Carlo), an out-of-process tier for learned models and plugins (ADR-010), and writing analysis outputs into the recording for audit.

## Deployment shapes

| Shape | Processes | Notes |
|---|---|---|
| Laptop at a launch site | `downranged` + `downrange-ui` on one machine | The tested shape. No network needed |
| Headless recorder on a small computer, laptop as viewer | `downranged` on the recorder; `downrange-ui` on the laptop through `ssh -L` | Works by construction. Not tested on ARM |
| Beside an existing ground system | `downranged` listens on a copy of the telemetry stream; existing tools untouched | Raw framing example is tested. No adapter for any named ground system yet |
| Inside another application | Link `downranged` or `downrange-core` as a library | Rust only today |
| Several viewers | Up to 8 clients on loopback | Tested with 2 |
| Redundant daemons, multiple vehicles, relays | | Not built |

See ADR-013 for the boundaries these rely on.

## Technology decisions

| Area | Choice | Status | ADR |
|---|---|---|---|
| Language | Rust, stable toolchain | Accepted | 001 |
| Process split | Headless daemon + separate UI | Accepted, tested | 002 |
| UI | egui 0.37 / eframe (wgpu backend) + egui_plot 0.38 | Provisional | 003 |
| Buffering and transport | Bounded std channels, mutex-guarded columnar rings, TCP to clients | Accepted for v0, measured | 004 |
| Raw recording | MCAP, uncompressed, chunk closed and fsynced on a timer | Provisional | 005 |
| Plotting | CPU min/max decimation into egui_plot. No custom renderer | Accepted for v0, measured | 006 |
| Mission data types | Four distinct record types, not one generic value | Accepted, on the wire | 007 |
| State estimation | Linear 2-state vertical KF now. 3-D error-state filter later | Accepted for v0, runs live | 008 |
| Prediction scheduling | Unscented apogee at 10 Hz in-thread. Monte Carlo on a budgeted worker | Provisional | 009 |
| AI isolation | In-process trait for small deterministic modules; separate process for the rest | In-process tier built | 010 |
| Stream security | Loopback only, one-way, SSH for remote | Accepted, enforced | 011 |
| Time semantics | Raw, receive and aligned time kept apart; clock epochs | Accepted, tested | 012 |
| Deployment | Offline-first; standalone, integration, embedded | Accepted | 013 |

Direct dependencies today: `serde`, `serde_json`, `toml` (core); `mcap`, `socket2`, `ctrlc` (daemon); `eframe`, `egui_plot` (UI). The flight module has none. None of them makes network connections.

Decisions that still need a benchmark: UI framework (QML comparison, 3 days), MCAP against a plain append-only log for small frames, pyramid threshold on real data, and everything in the envelope on the three desktop operating systems.

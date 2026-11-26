# Audit before the model-driven work (Phase V)

Date: 2026-11-24. Audited: `main` at `3ab062e` (v0.2.0-alpha.1). Method: reading the code, running the test suite (200 passed), running the benchmarks and the demos. Line numbers are as of that commit unless a fix is named.

Not inspected: the `mcap` crate's internals beyond the two findings already recorded in `docs/10-fuzzing.md`, egui's internals, and behaviour on real macOS and Windows machines (CI only).

## The 0.2.0-alpha.1 claims

| Claim | Verdict | Evidence |
|---|---|---|
| Rust telemetry runtime, schema-driven decoding, bounded storage | Confirmed | `crates/downrange-core/src/{schema,store}.rs`; `reliability.rs` tests the memory budget |
| MCAP recording, deterministic replay | Confirmed for telemetry, limits and analysis outputs by digest | `tests/intelligence.rs`, `tests/mission2.rs` |
| Separate daemon and visualization processes | Confirmed | `downranged`, `downrange-ui`; loopback TCP stream, protocol 4 |
| Kalman filter, CUSUM, trajectory prediction | Confirmed, for one hard-wired module | `apps/downranged/src/rocket.rs`. Not a general framework: see finding A7 |
| Configurable layouts, P&ID widget, cameras, branding, multi-window | Implemented. **Verified by screenshot only** | No test drove a click or a drag before this phase |
| P&ID with components and telemetry bindings | Partly. It was a drawing with channel names on shapes | `layout.rs` `Item`: no ports, no connections, no identity beyond position |
| Camera freeze detection | Confirmed | `camera.rs` tests: stream end, half-written file |
| Explicit permissions for plug-ins and remote cameras | Confirmed | `tests/plugin.rs`, `camera.rs` `a_layout_cannot_make_this_computer_call_another_one` |
| Cross-platform CI and release automation | Confirmed. **And a hazard**: finding A9 | `.github/workflows/release.yml` |
| About 200 passing tests | Confirmed: 200 | `cargo test --release --workspace` |
| Performance | **Stale.** Numbers were from 0.1.0-alpha.1 | Re-measured in this phase: `docs/05-benchmarks.md` |

## Findings

Severity: **High** can show an operator something false or lose data silently. **Medium** degrades under load or misleads a developer. **Low** is debt.

| # | Sev | Finding | Evidence | Resolution |
|---|---|---|---|---|
| A1 | High | The schematic widget drew a valve as OPEN, in green, from a sample of any age. Old data looked current. | `apps/downrange-ui/src/dash.rs`, `schematic()`, the `on` closure read `cx.latest()` with no age check | **Fixed**: older than 2 s is "don't know", drawn amber. The new system diagram has explicit stale, no-data and invalid states |
| A2 | High | A sensor that stops sending raises nothing. Limits are evaluated on samples, so no samples means no alarm, and the alarm list stays green. | `crates/downrange-core/src/limits.rs`: `update()` is only called from the decode path | **Addressed** by the `missing` and `frozen` check methods in the system definition. Plain limits still have no staleness alarm: backlog |
| A3 | Medium | The camera's HTTP reader read header lines with no length limit. A server that never sent a newline could grow memory without bound. | `apps/downrange-ui/src/camera.rs`, `http_once()`, `read_line` | **Fixed**: 8 kB per header line |
| A4 | Medium | The daemon's monitor event list had no cap. A detector firing all day would grow it. | `apps/downranged/src/analysis.rs`, `apply()` | **Fixed**: 4,096 kept. Phase transitions are still unbounded (they are indexed by position on the wire: capping them needs a protocol change) |
| A5 | Medium | The workstation holds every vehicle's model mutex for the whole frame. The link thread waits while a frame draws. | `apps/downrange-ui/src/main.rs`, `ui()`: `models: Vec<MutexGuard>` | Open. Not measured as a problem at the rates tested. Fix: copy what a frame needs, or swap buffers |
| A6 | Medium | Analysis outputs are not recorded. Replay recomputes them, so "what the operator saw live" and "what this build computes now" cannot be told apart from the file. | `apps/downranged/src/record.rs` writes raw frames and metadata only | Open. Designed in ADR-017. This phase records the system definition with the run, so the recomputation at least uses the same definition |
| A7 | Medium | The intelligence layer was one module behind one trait, selected by name. Nothing general. | `apps/downranged/src/analysis.rs`, `build()` | **Addressed**: declarative checks from the system definition run through the same engine. The rocket module is unchanged |
| A8 | Medium | Engineering units were labels. Nothing compared them. | `schema.rs`: `unit: String`, never read by logic | **Addressed**: bindings and requirements in a system definition are refused when dimensions differ (`downrange_core::units`). Expressions are still not unit-checked |
| A9 | Medium | A version change in `Cargo.toml` on `main` publishes a public pre-release with no human step. | `.github/workflows/release.yml` | By design, at the maintainer's request. This phase works on a branch and does not change the version. Consider a manual approval step |
| A10 | Medium | No test had ever driven the interface. Every interaction claim rested on screenshots. | Absence: no input-event test before this phase | **Addressed in part**: three tests drive the diagram editor with synthetic pointer and key events (`sysview.rs`). Layout edit mode and pop-out windows are still untested by input |
| A11 | Low | The timeline widget walks every sample in its window each frame. | `dash.rs`, `timeline()` | Open. Capped at 2,000 runs, not at samples scanned |
| A12 | Low | A plug-in gets one line per sample, synchronously. Throughput is bounded by two pipe round trips. | `apps/downranged/src/plugin.rs` | Open. Measured p50 94 us per sample with the Python example |
| A13 | Low | Vehicle clock drift is estimated and shown, but timestamps are not corrected for it, and no uncertainty is attached to a timestamp. | `crates/downrange-core/src/clock.rs`; `Health.clock_drift_ppb` | Open. Documented in `docs/14-system-definition.md` under time |

## Looked for and not found

- Unbounded queues: all three are bounded with counted drops (`lib.rs`, `sync_channel`).
- Blocking on the receive thread: none. It uses `try_send` only.
- NaN and infinity: decoded values that are not finite are stored with a quality flag, never replaced; limits and checks skip them; requirements count them as invalid.
- Out-of-order and duplicate packets, clock resets and wraps: handled and counted (`wire.rs` `SeqTracker`, `clock.rs`), with tests.
- Silent recording loss: recorder drops are counted and a failed recorder is shown (`tests/reliability.rs`).
- Network listeners: loopback only, enforced at bind (`lib.rs`), tested.
- Tests that pass without checking anything: none found by reading. The weak area is absence of tests (A10), not empty ones.

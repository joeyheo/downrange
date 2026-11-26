# Roadmap and release checklist

Updated after Phase IV from what is in the repository and what its tests show. Hours are estimates. Dates are not given.

The checklist itself, with a status, a method and evidence for every requirement, is `RELEASE_CHECKLIST.toml` in the repository root. This document is the plan around it.

## Where things stand

| | |
|---|---|
| Version in `Cargo.toml` | 0.1.0-alpha.1, tagged `v0.1.0-alpha.1` on 2026-11-24 |
| Automated tests | 136 passing on Linux and macOS; the Windows subset passes in CI (114 after Phase III, 70 after Phase II) |
| Lint and format | `clippy -D warnings` clean, `rustfmt` clean |
| Air-gap acceptance | Passes: 16 checks in a loopback-only network namespace |
| Platform validation script | Linux: 11 of 11. Report in `docs/validation/` |
| Soak | One hour at W1b with analysis: zero loss, pass |
| Fuzzing | Mutation test, 4 million inputs per target, clean after three findings. libFuzzer not yet run |
| Platforms exercised | Linux x86-64; macOS 26 on an M1 Pro, including the workstation by hand |
| Real hardware | None yet |
| Repository | github.com/joeyheo/downrange. CI green on Linux, macOS and Windows |
| Blocking items open | None. The outside-user test is now an accepted limitation, still open |

What the Phase II plan called M1 and M2 is mostly done:

| Phase II item | Status |
|---|---|
| Per-channel buffer sizing | Done |
| Disk-full and write-failure tests | Done, plus recovery into a new segment |
| Vehicle clock reset rule | Done, plus wrap and drift |
| Analysis thread in the daemon, fed in log order | Done |
| Protocol messages for estimated, predicted, monitored | Done (protocol 2, now 3) |
| Mission-file binding of channels to the analysis module | Done |
| Workstation: state, prediction, alarms, overlays, evidence | Done as one analysis panel and plot overlays |
| Run on macOS | **Not done** |
| Serial input with COBS | Not done |
| Reorder buffer | Not done |
| UI frame-time histogram | Not done |
| 8-hour soak | Not done |
| Independent 6-DoF truth check | Not done |
| Investigate workspace | Not done (evidence card only) |

## Release targets

### Milestone A: developer preview (`v0.1.0-dev.1`)

Build from source, use with the sample rocket.

| Required | Status |
|---|---|
| Telemetry generator | Done |
| Daemon | Done |
| Workstation | Done |
| Live plots | Done |
| Recording | Done |
| Replay | Done |
| Documented setup | Done (README, evaluation guide, `scripts/demo.sh`) |

**Met on Linux.** What stands between the folder on your disk and a public preview is mechanical: `git init`, first commit, push, and one CI run. Label it Linux-only until macOS is checked.

### Milestone B: public `v0.1.0-alpha.1`

Something an outside engineer can install and evaluate. **Tagged 2026-11-24.** The outside-user test (item 4 below) was not done first: the maintainer moved it to the limitations list.

Closed in Phase IV (were B3, B4 in part, B5, and the launcher part of B6):

| Was | Result |
|---|---|
| B3 soak | One hour at W1b with recording, a client and analysis at 1 kHz. Zero loss. p99 86 us. Passed |
| B4 fuzzing | Six targets, mutation-fuzzed at 4 million inputs each, three findings handled. `deny.toml` written |
| B5 version keys | Mission schema, recording format, stream protocol 3, analysis models, `--version`. Eight tests. Policy in doc 09 |
| Memory default | 512 MB default budget, eviction counted, warnings for risky settings. The 11.1 GB benchmark case is 512 MB |
| First run | `downrange demo` starts and stops everything. `scripts/validate-platform.sh` produces a platform report |

Still blocking. Every one needs something outside a development session.

| # | Blocker | What closes it | Estimate |
|---|---|---|---|
| 1 | ~~macOS validation~~ | **Done.** 11 of 11 automated and 6 of 6 interactive on an M1 Pro. `docs/validation/macos-arm64-m1pro.txt` | |
| 2 | ~~First CI run~~ | **Done.** Five rounds, nine fixes. Green on Linux, macOS and Windows | |
| 3 | ~~Dependency advisory check~~ | **Done.** `cargo-deny` in CI: advisories, bans, licences and sources all ok | |
| 4 | **Two outside users** | Two people follow doc 08 with a stopwatch. Record time to first plot and where they got stuck. Fix serious problems | 3 to 4 h |

Then: set `ready_to_tag = true` and the four items to `done` in `RELEASE_CHECKLIST.toml`, push the tag `v0.1.0-alpha.1`, read the first run of the release workflow, publish the draft.

Total remaining: 3 to 4 hours, plus finding two people.

**Shortest credible path.** Items 1 and 2 can be done in one sitting on the Mac. Item 3 comes free with item 2. If item 4 can't be arranged within a week, the maintainer can move it to the limitations list and say so in the release notes: the release would then be honest but unproven for new users. Windows is listed as untested unless CI passes there, in which case it becomes "build and tests pass in CI, never used by a person".

Accepted limitations for this alpha, all stated in `RELEASE_NOTES.md`: Windows untested; workstation never checked by a person on a real display under Linux; libFuzzer not yet run; the monitor's sensor-rate limit; the 4 GB allocation on damaged recordings; one unexplained latency spike; one hour as the longest run; no authentication.

Not blockers, by decision: a custom GPU renderer, satellite or UAV support, learned models, a plugin system, remote access, dashboards from the schema, landing prediction, enterprise authentication, an independent truth check of the analysis. Until the last one is done, every analysis number in the docs carries the simulation-only caveat.

## After the alpha: first backlog

Ordered by what was measured or found in Phase IV, then by what evaluators are most likely to ask for. Reorder when real feedback arrives.

| # | Item | Why now | Done when |
|---|---|---|---|
| 1 | Monitor thresholds per unit time | Measured: 11.7% false events at 1 kHz | `rate_sweep` shows under 1% from 50 Hz to 1 kHz, detection delay not worse |
| 2 | Independent truth for the analysis (6-DoF simulator, then one real flight log) | Every analysis claim is simulation-only | Error, coverage and false-alarm rate reported against it |
| 3 | 8-hour soak on an idle machine; cap event and transition history | Unexplained 60.8 ms spike; memory not yet flat | Maximum explained; RSS flat after warm-up |
| 4 | Bounded recording reader | Finding F1 | `fuzz_recording` passes with the 256 MB limit; libFuzzer hour clean |
| 5 | Serial input (COBS) and one real flight computer | First thing a rocket team needs | A bench recording from real hardware replays |
| 6 | ~~Dashboards from the schema, saved layouts~~ | Done after the alpha, with limits, derived channels, map and 3-D views (docs/11, docs/12). Open: drag-and-drop editing, detached windows | |
| 7 | Python package for the stream and recordings; C header for the stream | Integration mode for existing Qt and Python stations | A 20-line Python script plots a live channel |
| 8 | MAVLink input | Largest existing user base | A PX4 SITL session decodes with a shipped mission file |
| 9 | Min/max pyramid and file-backed history | Hour-long windows at 1 kHz | 1-hour window under 16.7 ms per frame, measured |
| 10 | Flight comparison in replay; local post-flight report | The start of "intelligent replay" | Two recordings overlaid on mission time; one HTML report |

Added after the customization work, in the order they block real use:

| # | Item | Why | Done when |
|---|---|---|---|
| 11 | ~~Analysis plug-ins without recompiling~~ | Done as a separate process speaking JSON lines (docs/13). Open: a sandbox, more than one plug-in, a measured rate limit, restart after failure | |
| 12 | ~~Stateful derived channels~~ | Done: ten functions with memory, same digest live and on replay. Open: two inputs inside one such function | |
| 13 | ~~Several vehicles in one workstation~~ | Done: several daemons, a vehicle menu, a vehicle per widget. Open: a common time axis across vehicles, one daemon serving several vehicles | |
| 14 | ~~Layout editing in the window; detached windows~~ | Done. Open: undo, an automated click test of edit mode, popping out the Plots page | |
| 15 | Orbit tools: TLE input, propagation, ground-station passes, terminator | The globe only draws telemetry | A pass prediction checked against an independent tool |
| 16 | Translations | English and Korean; the Korean has had one reader, and the health and analysis panels are English only | Every string translated, each language checked by a second reader |
| 17 | Video, second step | Live camera tiles exist (MJPEG, rewritten file). Missing: recording with a vehicle timestamp, playback beside a replay, RTSP/H.264 without ffmpeg | A hot-fire replayed with its camera in step with the plots |
| 20 | Schematic editor and symbols | Schematics are typed as coordinates; the symbol set is small | A P&ID drawn in the window, with regulators, check and relief valves, instrument bubbles |
| 21 | Commanding, if ever | Real consoles open valves. Downrange is read-only on purpose | A written design for authorization, interlocks, two-person rules and an audit log, reviewed before any code |
| 18 | Shaded 3-D with hidden-line removal | The model view is line drawing | A CAD export that reads correctly from any angle |
| 19 | Dashboard variables and repeated panels | The part of Grafana that scales to many similar subsystems | One panel definition drawn once per engine |

### Backlog after the model-driven slice (branch `phase5-system-model`)

In priority order. Each is the smallest thing that removes a stated limitation.

| # | Item | Why | Done when |
|---|---|---|---|
| P1 | Replay with one timeline: pause, seek, rate, events to jump to | The largest gap against every system surveyed. Seek is a deterministic re-run, which is fast enough (docs/05) | Click an event, and every plot and the diagram show that moment |
| P2 | Record events, alarms and a run manifest in the MCAP (ADR-017) | "What did the operator see" cannot be answered from a file today | Recorded and recomputed events shown as two things |
| P3 | Staleness as a limit state | A dead sensor with only a plain limit stays green (audit A2) | A channel that stops raises a limit change without a check being written |
| P4 | Person-driven test of every interaction, then input-event tests for layout edit mode and pop-outs | Audit A10 | A checklist run on macOS and Windows, and tests for the rest |
| P5 | Validate the loop demonstration against something that does not share its equations | Every detection number is model-equals-simulator | A real pump on a bench, or an independent simulator |
| P6 | Workstation frame-time benchmark on a real GPU | Nothing measures the interface | Frame times for 6, 20, 40 plots on a named machine |
| P7 | Camera frames in the recording, with capture and arrival time | Video beside a replayed test | Seek to an event and see the frame |
| P8 | Edit checks, requirements, ports and parameters in the window | Today they are edited as text | A check added and tuned without leaving the app |
| P9 | A second adapter: serial (COBS) or CAN with DBC import | UDP only | A bench recording from real hardware |
| P10 | DEXPI or XTCE import | Nobody will retype a P&ID | A published example file loads as a system definition |
| P11 | Release gate: a manual approval before the tag | Audit A9 | A version bump alone does not publish |

Local AI-assisted analysis stays behind items 1 and 2. A language model explaining numbers nobody has validated would be worse than no explanation.

### Milestone C: expanded intelligent release

In priority order. Each has an exit test.

| Item | Exit test |
|---|---|
| Independent truth for the analysis: a 6-DoF simulator generates flights the filter doesn't share physics with | Apogee error, coverage and false-alarm rate reported against it, good or bad |
| Real hardware once: serial input with COBS, a mission file for a real flight computer | Its packets decode. A bench recording replays |
| Online drag fit in coast | Coverage under a 2x-wrong prior improves from 67.8%, measured with the existing harness |
| Second altitude source (GPS) in the estimator | Monitor can isolate barometer vs accelerometer in the bias scenarios; `claim` goes beyond "anomaly" only when the data supports it |
| Landing prediction with wind and a budgeted Monte Carlo worker (ADR-009) | Cost measured; prediction shown with its footprint |
| Prediction uncertainty view: band history, coverage statement | Operator can see how the band changed and that it is model-conditional |
| Dashboards from the schema; saved layouts | A new mission file produces a usable layout with no code |
| Investigate workspace, report export | An event can be stepped through and exported as one HTML file |
| More inputs: big-endian and bitfields, MAVLink, CCSDS | Each with a real capture in the test data |
| Min/max pyramid and file-backed history | 1-hour window at 1 kHz under 16.7 ms per frame |
| Out-of-process analysis tier (ADR-010) | A Python process contributes a typed record without being able to stall the daemon |
| Broader benchmarks: reference laptop, soak, Qt baseline | Published with raw data |
| Authenticated remote access (ADR-011) | A viewer on another machine without SSH |

## Tasks for the next session

1. Have someone run `downrange demo` by hand on a Windows machine and answer the six questions in `scripts/validate-platform.sh --ui`.
2. Give the evaluation guide to two people who have not seen Downrange. Time them to the first live plot. Write down where they got stuck.
3. Trigger the `fuzz` workflow by hand once (Actions tab). It has never run.
4. Check the draft release the tag produced (archives, checksums, notes) and publish it by hand when the repository goes public.
5. Start backlog item 1: monitor thresholds per unit time.

After the alpha: backlog items 1 to 3 above.

## Scope cuts if the alpha slips

Cut in this order: release archives (ship source only), Windows (list as unsupported), the timed user test (do it right after release instead). Never cut: the macOS run, the first CI run, the limitations sections. The soak and the fuzzing are done.

## Rules that outrank the schedule

1. Raw telemetry correctness is never traded for a feature.
2. A numerical component without a truth test doesn't merge.
3. If the UI and the recorder compete for a week, the recorder wins.
4. Nothing is called validated on a platform it hasn't run on.
5. Every release ends with a written list of what wasn't done.

## Longer term

| Step | Adds | Gate to start |
|---|---|---|
| v0.2 | Milestone C through landing prediction; 3-D error-state filter with attitude | v0.1 used on at least one real flight |
| v0.3 | MAVLink and CCSDS, schema importers, file-backed history, multiple-model fault isolation, satellite and UAV modules | A second vehicle type has a user |
| v0.4 | Out-of-process model host, first learned residual model, read-only assistant over a tool API, all local | Enough flights of one vehicle family to fit and hold out |
| v1.0 | Frozen mission file, recording and stream formats; signed builds; security review; authenticated remote clients | Three external teams running it |

## Platform generality check

| Interface | General today? | Note |
|---|---|---|
| Mission schema | Yes | Packets, fields, units, frames, rates. Nothing rocket-specific in core |
| Framing | Two (VTP, raw) | Needs a trait before MAVLink and CCSDS arrive |
| Channel store, decimation, client stream | Yes | Indexed by id and time only |
| Analysis boundary | Yes | `Analyzer` trait and generic records. The rocket module is one implementation, selected by name in the mission file |
| Flight phases | Rocket-only and kept inside `downrange-flight` | Core carries generic "transitions". A satellite module would report modes |
| Predicted quantities | Generic record with a quantity name and unit | Contact windows or energy remaining are new quantity names, not new plumbing |
| Time | Vehicle-agnostic | One clock source per link |
| Multi-vehicle, multi-link | No | Channel names need a vehicle prefix; the daemon needs more than one source |
| Distributed operation | Partly | Viewers can be remote over SSH. No relay, no redundancy |

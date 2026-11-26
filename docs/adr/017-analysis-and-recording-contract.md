# ADR-017: The analysis contract, and what a recording must hold

Date: 2026-11-24. Status: accepted in part. The analysis half is implemented. The recording half is a design.

## Analysis: what is implemented

Every analysis, built-in or declared, runs behind one interface (`Analyzer` in `apps/downranged/src/analysis.rs`) on one thread behind one bounded queue.

| Aspect | Rule |
|---|---|
| Inputs | Named channels, declared before any sample flows. The decoder taps exactly those |
| Outputs | Four record types, each labelled as computed: estimated series, predictions, events, transitions |
| Update | One call per input sample, in decode order |
| Time | The sample's vehicle time. No analysis reads a clock |
| Missing data | A sample that is not a number is not used. An input older than a stated age gates the evaluation, and the gating is counted |
| State | Owned by the analysis, explicit, reset when vehicle time goes backwards |
| Failure | A panic or a stall costs analysis input (counted), never decode or recording |
| Reproducibility | Same samples in the same order give the same outputs, bit for bit, checked by digest in tests |
| Trust | In-process analyses are compiled in. Anything else is a separate program the operator named (plug-ins) |

Three ways to add analysis, in order of trust and effort:
1. **Declared**: derived channels in the mission file, checks and requirements in the system definition. No code. Runs in the daemon. Cannot execute anything.
2. **Plug-in**: a separate process, JSON lines, permission by command line (docs/13-plugins.md).
3. **Built-in module**: Rust, compiled in. The rocket module.

Measured, estimated, predicted and derived values are different things on the wire and on screen: measured and derived channels share an id space (derived is flagged in the channel's `kind`), estimated series have their own, predictions and events are records.

## External models: the planned path

One path is implemented: the plug-in process. FMI is the planned second, through the same boundary:

- An FMU is native code from outside. It is never loaded into the daemon. A small host program (itself a plug-in) loads it.
- **Co-Simulation** FMUs carry their own solver and are advanced over a communication step. That matches one-call-per-sample.
- **Model Exchange** FMUs expose derivatives and need the host to own an integrator and event handling. That is a solver to write and validate, and it comes second, if at all.
- Replay needs the same FMU binary. The run manifest records its hash.
- Platform: an FMU ships binaries per platform. A recording made on Linux may not replay on macOS. The manifest says which platform ran it.

## Recording: the design, not yet built

Today a recording holds raw frames, the mission file and the system definition. Analysis outputs are recomputed on replay. That keeps files small and makes replay a test, but it cannot answer "what did the operator see on the day".

Planned, all inside MCAP, no private format:

| Content | MCAP form |
|---|---|
| Raw telemetry | Messages, one channel per link. As today |
| Mission and system definition | Metadata. As today |
| Run manifest | Metadata `downrange.run`: run id, software version, platform, system id and revision, analysis versions, plug-in and FMU hashes, clock mapping, start and end, completeness counters at close |
| Events, transitions, alarms as raised live | Messages on `downrange/events`, JSON, `log_time` = host time raised, `publish_time` = vehicle time |
| Operator annotations | Messages on `downrange/annotations` |
| Requirement results | Attachment at close, the same JSON `downranged evaluate` writes |
| Camera frames | Messages per camera, encoded as received (JPEG), `publish_time` = capture time when the source gives one, else arrival time, with the difference stated in the channel's metadata |

Replay will then show recorded events and recomputed events as two things, marked as such, and a difference between them is itself a finding.

Seeking: analyses are stateful, so a seek is a deterministic re-run from the start (or from a checkpoint) to the target time with output suppressed. At the measured offline rate of about 500,000 frames per second on the test machine, a 20-minute run at 100 frames per second re-runs in a quarter of a second, so checkpoints are not needed yet.

## Revisit when

A recording must be handed to someone as evidence of what was displayed, or a model cannot be made deterministic.

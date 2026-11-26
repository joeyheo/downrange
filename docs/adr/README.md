# Architecture decision records

| ADR | Decision | Status |
|---|---|---|
| [001](001-language.md) | Rust for everything Downrange owns | Accepted |
| [002](002-process-separation.md) | Headless daemon, separate UI process, one-way stream | Accepted |
| [003](003-ui-framework.md) | egui + eframe for the first UI | Provisional. Kept for the alpha |
| [004](004-buffering-transport.md) | Bounded channels, mutex-guarded rings, TCP | Accepted for v0. Memory sizing fixed in Phase III |
| [005](005-recording.md) | MCAP for raw recording | Provisional. Failure handling built in Phase III |
| [006](006-plotting.md) | CPU min/max decimation, no custom renderer yet | Accepted for v0 |
| [007](007-mission-data-types.md) | Four distinct record types | Accepted. All four are on the wire |
| [008](008-state-estimation.md) | Smallest validated estimator first | Accepted for v0. Runs live |
| [009](009-prediction-scheduling.md) | Budgeted, cancellable prediction | Provisional. Cheap path runs live; scheduler not built |
| [010](010-ai-isolation.md) | AI and plugins out of process, read-only | Accepted. In-process tier built; out-of-process tier not built |
| [011](011-stream-security.md) | Loopback-only client stream for the alpha | Accepted |
| [012](012-time-semantics.md) | Three times, clock epochs, no clock in decode | Accepted |
| [013](013-deployment-and-adoption.md) | Offline-first; standalone, integration, embedded | Accepted |
| [014](014-versioning.md) | One version number per format; refuse newer, never guess | Accepted |
| [015](015-console-platform.md) | The layout file is the product surface; widgets are the unit of extension; the workstation stays read-only | Accepted |
| [016](016-system-definition.md) | A system definition apart from layout and telemetry: ids, typed ports, kinds of connection, checks, requirements | Accepted |
| [017](017-analysis-and-recording-contract.md) | One analysis contract; what a recording must hold; the path for FMI | Accepted in part |
| [018](018-supervisory-commanding.md) | Commanding: architecture and threat model. Nothing is implemented | Proposed |
| [019](019-browser-console.md) | Browser console as plain HTML and JavaScript served by the daemon, loopback only | Accepted |

## Which decisions gate the release

| Must be settled before v0.1.0-alpha | Can stay provisional | Deferred |
|---|---|---|
| Data-loss behaviour and its counters (002, 004, 005) | UI framework (003) | Remote access with TLS (011) |
| Time semantics (012) | Plotting implementation (006) | Out-of-process AI tier (010) |
| Recording format and failure behaviour (005) | Prediction scheduler (009) | Plugin distribution |
| Security boundary (011) | Internal Rust APIs | Multi-vehicle, distributed operation |
| Offline operation (013) | Client stream layout before v1.0 | Custom GPU renderer |
| Platform support matrix (docs/08) | | |

Everything in the first column is decided and tested on Linux. What's open in that column is platform validation on macOS and Windows.

Statuses: **Accepted** means evidence exists in this repository. **Provisional** means the choice is in use and the deciding experiment hasn't been run. A decision is revisited when its "revisit when" condition is met, by editing the ADR in the same change.

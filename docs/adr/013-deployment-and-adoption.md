# ADR-013: Offline-first deployment and adoption modes

**Status.** Accepted. Standalone and integration modes are exercised by tests. Embedded mode is structural only.

**Context.** Downrange has to run on a laptop at a launch site with no network, inside a company network that forbids outbound connections, and next to software an organisation already owns.

**Decision 1: offline-first, enforced.**

- No account, licence server, update check or telemetry upload. The daemon, generator, flight module and UI contain no HTTP or TLS client. The air-gap test fails if one appears in the dependency tree.
- Every core function (ingest, record, decode, analyse, serve, replay, export, the UI) works with loopback as the only network interface. `scripts/airgap-test.sh` proves it in a network namespace and runs in CI.
- Builds work with `cargo --offline --locked` once dependencies are cached or vendored.
- Documentation ships as files in the repository.
- Anything that needs a network (cloud models, remote sync) will be a separate optional process. It can't become a dependency of the daemon because the daemon has no code path to call it.

**Decision 2: a portable core, and per-platform packages around it.**

| Layer | Crates | Needs |
|---|---|---|
| Portable core | `downrange-core`, `downrange-flight` | Rust std only. No threads, sockets, files or clocks in the logic. Candidate for embedded Linux and, later, WASM |
| Headless runtime | `downranged`, `downrange-gen` | An OS with UDP, TCP, files and threads. No GPU, no display. Targets servers, single-board computers, containers |
| Workstation | `downrange-ui` | A desktop with a GPU or software GL. Rust 1.95 |

Capabilities differ by layer and that is stated, not hidden. A headless edge box records, decodes, analyses and serves. It doesn't draw.

**Decision 3: three adoption modes on one boundary set.**

| Mode | What the user runs | Boundary used |
|---|---|---|
| Standalone | `downranged` + `downrange-ui` | Mission file in, recording out |
| Integration | `downranged` beside existing systems | **In:** UDP datagrams described by a mission file, including raw framing for packets an existing system already sends. **Out:** the one-way client stream (documented binary + JSON), MCAP recordings, CSV/JSON export |
| Embedded | Their application links Downrange crates | `downrange-core` (schema, decode, store, decimation, protocol), `downrange-flight` (estimator, predictor, monitor), `downranged` as a library (`Daemon`, `Analyzer` trait) |

The four stable boundaries, in order of how hard they'll be to change later:

1. **Mission file** (TOML). How a team describes its telemetry.
2. **Recording** (MCAP, raw datagrams + embedded mission).
3. **Client stream** (protocol 3).
4. **Analyzer trait** (in-process) and the client stream again (out-of-process analysis).

None is frozen before v1.0. Each carries a version (`downrange_schema` is still to be added to the mission file; the stream has `protocol`).

**Interfaces by ecosystem.**

| Ecosystem | Today | Path |
|---|---|---|
| Any language with sockets | Read the client stream. `examples/python/stream_client.py` does it in about 110 lines of stdlib | |
| Python, MATLAB | Stream client; CSV export; MCAP readers | A small `downrange` Python package wrapping the stream. MATLAB via its TCP client or CSV |
| C / C++ / Qt | Read the stream over TCP. A Qt app can show Downrange data without Rust | A C header for the stream structs; later a C ABI over `downrange-core` |
| Custom UDP protocols | Raw framing + mission file, no code | More field types (bitfields, big-endian, arrays) |
| Serial, CAN | Not built | A link trait next to the UDP source |
| MAVLink, CCSDS, ROS 2 | Not built | Framing adapters that produce (packet id, time, payload), plus schema importers (MAVLink XML, XTCE) |
| Existing ground systems (Yamcs, COSMOS, F Prime GDS) | Not built | Consume their UDP output; export to their formats |
| HIL and simulation | Works today over UDP; replay is deterministic | Lockstep time for faster-than-real-time HIL |

**Alternatives.** A cloud-first product: wrong for launch sites and air-gapped labs. A monolithic application: can't be embedded or run headless.

**Consequences.** No auto-update, no crash reporting. Users update by replacing binaries. Bug reports need the user to attach a recording.

**Evidence.** Air-gap test passes (16 checks). The legacy-vehicle example decodes an unmodified system's packets through raw framing, tested. A stdlib-only Python client reads all four record types.

**Revisit when.** A boundary needs to break. Then version it and keep reading the old one.

# ADR-002: Runtime and UI process separation

**Status.** Accepted.

**Context.** A GUI is the least reliable part of a ground station. A recording that dies with the GUI is worth nothing.

**Decision.** `downranged` is a headless process that receives, records, decodes and serves. `downrange-ui` is a separate process that connects over TCP and only reads. The protocol (version 2 since Phase III) has no client-to-daemon message, and the daemon only serves loopback addresses (ADR-011).

**Alternatives.** One process with a UI thread: simpler, shares fate. Shared memory between processes: faster, platform-specific, unsafe, same-machine only. gRPC: schema and tooling, heavy dependency for a one-way stream.

**Rationale.** Separate fate is the point. A one-way stream means no UI bug can change acquisition. TCP also gives remote UIs and non-Rust clients for free.

**Consequences.** One copy of new samples per client per 33 ms. Replay transport controls will need the first client-to-daemon message (a new protocol version), restricted to replay sessions.

**Risks.** The stream is unauthenticated and unencrypted. Bind to loopback or a trusted network until that changes.

**Evidence.** Tests: a stalled client and a disconnecting client don't affect 20,000 frames of decode and record. The UI model matches the daemon store sample for sample and survives a daemon restart. At W2 one client received 10 MB/s with zero loss upstream.

**Revisit when.** A UI needs more than about 50 MB/s, or latency from store to screen (not yet measured) proves to be dominated by the socket.

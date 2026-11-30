# Security policy

Downrange parses bytes that arrive over radio and network links. Treat every input as hostile.

## Reporting

Email the maintainer privately before opening a public issue. Until a project address exists, use the email on the maintainer's GitHub profile. Expect a reply within 7 days. Fixes for confirmed issues are released before details are published, with a 90-day ceiling.

## What counts

- A crash, hang or unbounded memory growth from any received datagram, recording file, mission file or client stream.
- Any path by which a client connection can change daemon state. The protocol has no client-to-daemon messages by design, and the daemon never reads from a client socket.
- The client stream being served on a non-loopback address.
- A recording being overwritten, truncated or silently incomplete.
- Any outbound network connection made by the daemon, generator, flight module, launcher or workstation.
- `downrange-feed` connecting anywhere but the address it was given. It connects out only to the device named on its command line or in `[input]`: a Dire Wolf TCP port, a Modbus device.
- `downrange-feed` writing to a Modbus device. It sends only function 3 and 4 requests, which read.
- A loss of data that no counter reports.

## Threat model for the alpha

| Who | Can reach | Can do | Defence |
|---|---|---|---|
| Anything on the telemetry network | The UDP input port | Inject, replay or flood frames. Feed hostile bytes to the parsers | Parsers are fuzzed. Bad frames are counted and recorded, never decoded. Overload drops and counts, never blocks. **No authentication: forged telemetry is accepted** |
| Anything on the radio, CAN bus or DAQ network a feed reads | A device stream into `downrange-feed`: KISS/APRS, TeleDongle lines, candump output, Modbus replies | Feed hostile bytes to the device readers | The readers are fuzzed. A crash takes down the feed process only; the daemon keeps running and recording |
| Whoever supplies a DBC, XTCE or vendor log file | The importers | Make an import fail | The importers are fuzzed, and every mission they write is loaded back before it is saved |
| A local user on the ground computer | The client stream on loopback, the recording files | Read all telemetry. Read recordings if file permissions allow | None beyond operating-system permissions. The machine is assumed single-user |
| A remote host | Nothing | Nothing. The client stream refuses to bind a non-loopback address | Enforced at startup and tested |
| Whoever supplies a mission file | The schema parser | Ask for memory up to the budget (512 MB by default). Nothing more | The budget is enforced before anything is allocated. Dangerous settings produce warnings. The parser is fuzzed |
| Whoever supplies a recording | The MCAP reader, then the same decode path as live | Make `verify`, `replay` or `export` fail. On a memory-limited system, make them abort (finding F1) | Reader panics are contained. The 4 GB allocation is an open upstream issue. **Only open recordings you trust** |
| A client connected to the stream | A one-way socket | Nothing. The daemon never reads from clients. A stalled client is dropped | Tested |
| The analysis module | Decoded samples | Produce wrong results. It cannot stop acquisition or recording | Own thread, bounded queue, panic containment. Tested |

Not in the model: a compromised operating system, physical access, supply-chain compromise of a dependency (mitigated only by `Cargo.lock`, `cargo-deny` and the banned-crate list).

Downrange sends no commands to a vehicle. There is no uplink in the alpha. Any future command path will need its own independently validated authorisation, and no analysis or language-model output will be allowed to issue a command by itself.

## Assumptions the alpha makes

- The ground-station computer is single-user and trusted. Any local user can read the client stream.
- The network the vehicle sends on is closed. Anyone who can reach the UDP telemetry port can inject frames. The VTP checksum detects corruption, not forgery. Raw framing detects neither.
- Remote viewing uses an SSH tunnel. Do not put a proxy in front of the client stream to expose it.
- Recordings are plain files protected by file permissions only.

## Current hardening, tested

- The client stream binds loopback only; other addresses are refused at startup (`the_client_stream_is_only_served_on_loopback`). A mission file that asks for a non-loopback stream address produces a warning that says the daemon will refuse to start.
- A mission file that binds the UDP input to a non-loopback address produces a warning that the input is unauthenticated.
- The wire parser rejects every single-bit corruption and every truncation of a valid frame.
- Ten fuzz entry points cover every place untrusted bytes are parsed: VTP, raw, CCSDS and CAN datagrams, the decode path, mission files, the client stream, recordings, device streams (APRS, TeleDongle, Modbus replies, candump) and imported files (DBC, XTCE, AltOS and CATS logs). A mutation test runs them on every CI build; 4 million inputs per target have been run by hand. The device and import targets found two crashes on their first run, both from slicing text at a byte that wasn't a character boundary, and both are fixed with tests.
- Client-stream decoding rejects truncated messages and oversized length fields without allocating.
- The recorder opens files with `create_new`. It cannot overwrite an existing recording.
- A panic inside an analysis module, or inside the MCAP reader, is contained.
- Channel memory is bounded by a budget with a 512 MB default. A budget too small for the channel count is an error at load time.
- `cargo-deny` bans HTTP, TLS and WebSocket clients from the dependency tree, and the air-gap test runs the whole pipeline in a network namespace with loopback only.
- Mission files and recordings from a newer format version are refused, never guessed at.

## Known gaps

- No authentication or encryption on the UDP input or the client stream.
- Coverage-guided fuzzing (libFuzzer) is set up but has not run yet. Only the mutation test has.
- Finding F1: a damaged recording can make the reader request up to 4 GB.
- Releases are unsigned until the signing secrets are set (docs/09-versioning.md). Archives come with SHA-256 sums and a CycloneDX bill of materials (`scripts/sbom.py`).
- No independent security review.

## Planned

Remote access through a separate relay process with mutual TLS, so the daemon never has a network-facing listener. Optional message authentication on the telemetry input.

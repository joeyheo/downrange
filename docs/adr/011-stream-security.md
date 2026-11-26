# ADR-011: Client stream security for the alpha

**Status.** Accepted for v0.1. Enforced in code and tested.

**Context.** The client stream (TCP) carries all telemetry and analysis results. It has no authentication and no encryption. Phase II left it bindable to any address, which would let anyone on the network read a mission.

**Decision.**

1. The daemon serves clients on loopback addresses only. `Daemon::start_live` and `start_replay` refuse any other address before binding and say why. There is no flag to override this.
2. The stream stays one-way. The daemon never reads from a client socket, so a client cannot change daemon state or inject data.
3. Remote viewing in the alpha goes through an SSH tunnel (`ssh -L 48621:127.0.0.1:48621 groundstation`). SSH supplies authentication and encryption that are already audited.
4. The UDP telemetry input may bind any address, because the vehicle is usually another device. It accepts data only. Anyone who can send datagrams to that port can inject frames. VTP's CRC detects corruption, not forgery.

**Alternatives.**

| Option | Why not now |
|---|---|
| Shared token in the HELLO exchange | Needs a client-to-daemon message, sent in clear text. Stops accidents, not attackers. False comfort |
| Unix domain sockets with file permissions | Good on Linux and macOS, awkward on Windows. Would give per-user access control on shared machines. Planned as an option |
| TLS with mutual certificates | The right answer for remote access. Needs key management, a TLS dependency and a threat model. After the alpha |
| OS firewall rules | Outside the program. Easy to get wrong |

**Rationale.** A rule the program enforces beats a rule in a README. Loopback plus SSH covers a launch site and a lab without new cryptography.

**Consequences.** On a shared multi-user machine every local user can read the stream. A remote UI needs SSH access to the ground station.

**Risks.** Telemetry injection on the UDP input. Mitigation today: bind the input to the interface facing the vehicle, keep that network closed.

**Evidence.** Test `the_client_stream_is_only_served_on_loopback`: `0.0.0.0`, a LAN address and `[::]` are refused for live and replay; loopback works.

**Future design (not built).** Remote access as a separate relay process that connects to the daemon on loopback and serves authenticated TLS (mutual certificates, per-client read scopes). The daemon itself never gains a network-facing listener. Input authentication (an HMAC trailer option in the framing) for links that need it.

**Revisit when.** A user needs multi-user isolation on one machine (add Unix sockets), or remote viewing without SSH.

# ADR-004: Telemetry buffering and transport

**Status.** Accepted for v0.

**Context.** Phase I proposed lock-free SPSC rings between stages, Arrow buffers in the store, and shared memory to the UI.

**Decision.**

| Hop | Pattern | Mechanism |
|---|---|---|
| rx to recorder, rx to decoder | Single producer, single consumer, bounded, drop on full | `std::sync::mpsc::sync_channel` with `try_send`, 8,192 frames each |
| decoder to store | One writer, few readers | `Mutex<ChannelStore>`, locked per frame |
| store to client | Fan-out, each reader at its own pace | Per-client cursor, copy under lock, write outside it |
| daemon to UI | One-way stream, possibly remote | TCP, length-prefixed binary, 30 Hz |
| Store layout | Append and overwrite | Three preallocated arrays per channel: `i64` time, `f64` value, `u8` quality |

**Alternatives.** Lock-free SPSC ring (`rtrb`): lower latency, same semantics, one more dependency. Shared memory ring: fastest, unsafe, per-OS code, torn reads after a crash. Unix sockets or named pipes: local only, no gain over loopback TCP at these rates. ZeroMQ, gRPC: features we don't use. Arrow arrays: immutable, awkward for a ring.

**Rationale.** Choose by communication pattern and measured rate, not by reputation. Nothing here is close to a limit.

**Consequences.** Two heap allocations per datagram. One mutex shared by decoder and client threads. One global ring capacity per channel.

**Risks.** A client thread holding the lock while copying 8 MB delays the decoder by milliseconds. The per-message cap bounds it.

**Evidence.** W2 at 551,000 samples/s: socket read to stored p50 37 us, p99 279 us, max 3.8 ms, zero loss, peak queue depth 24. Decode saturates near 13.8 M samples/s. 10,000 channels cost 2.7 GB resident at start, which is the one result here that demands a change.

**Revisit when.** p99 exceeds 1 ms at a real workload and profiling blames the lock or the allocator; or channel count times capacity exceeds available memory (fix: size rings from rate times retention).

## Phase III update: channel memory

**Finding.** The Phase II store allocated every channel's full ring at start with zeroed memory. For 10,000 channels of 65,536 samples that reserved 11.1 GB and 2.66 GB was resident before any data arrived. A probe that allocates the same arrays shows where it went: the two 512 kB arrays per channel became 1,328 MB resident each (25% of their size) and the 64 kB quality arrays 444 MB (69%), with nothing written to them. Zeroed allocations are not free on this allocator and kernel. Timestamps, metadata and queues were not the cause.

**Change.**

1. A ring allocates nothing until its first sample. That first sample reserves the channel's whole capacity in one step, without zeroing it, so the operating system supplies pages only as samples land on them. A channel that never reports costs no sample memory.
2. Capacity is per channel: `rate_hz * store.retention_s`, capped at `store.capacity`, floor 64 samples.
3. `store.memory_budget_mb` (default 1,024) is a ceiling. If the configured capacities exceed it, all are scaled down by one factor and the daemon logs that it did.
4. `store_bytes` and `store_bytes_max` are in the health record and the UI.

**Rejected on measurement: growing by doubling.** It was built first. At W2, when 500 channels doubled at the same moment, the worst socket-to-stored latency rose from 4 ms to 46 to 57 ms in three runs. Reserving once brought it back to 6 ms.

**Cost.** Address space for a channel's full capacity is reserved when it first reports. Resident memory follows the data on Linux. On systems that commit memory at allocation time the reservation counts in full, which is why the budget exists. The first sample on each channel pays for an allocation: 10,000 channels becoming active in one burst cost about 100 ms once.

**Evidence.** See docs/05-benchmarks.md for W3 before and after. Tests: `allocation_is_lazy_and_bounded_by_capacity`, `buffers_are_sized_from_rate_and_retention`, `memory_budget_scales_every_buffer`, `idle_channels_cost_no_sample_memory_and_the_budget_is_a_ceiling`.

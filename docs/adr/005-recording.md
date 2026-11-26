# ADR-005: Raw recording and storage

**Status.** Provisional.

**Context.** The recording is the product of a flight. It must survive crashes, be readable by other tools, and be decodable again after a decoder fix.

**Decision.** Record every accepted datagram, byte for byte, before validation, as an MCAP message on topic `vtp/raw`. `log_time` is wall-clock receive time, `publish_time` is monotonic receive time. The mission TOML is embedded as a metadata record. Chunks are uncompressed. Every `sync_ms` (default 1,000) the chunk is closed, flushed and fsynced. Files are opened with `create_new`.

**Alternatives.** Own append-only log with per-record CRC: smallest, trivially recoverable, no ecosystem. Parquet: columnar and compact, bad for append and crash recovery, so it's an export format. SQLite: transactional, slower appends. PCAP: universal for packets, no place for metadata.

**Rationale.** MCAP is an open container that existing robotics tools read. Its chunk structure gives a clean recovery point at every sync.

**Consequences.** Overhead depends on frame size. Measured file size over payload: 1.11 for 428-byte frames, 1.24 for W1b, 2.55 for the demo rocket's 27 to 38 byte frames. Derived data (estimates, events) will go on separate channels of the same file.

**Risks.** After power loss, anything since the last sync is gone, up to 1 s by default. A drive that lies about fsync can lose more. The reader loads the whole file into memory, fine for flights, not for day-long captures.

**Evidence.** Crash test: 1,000 frames synced, 300 unsynced, file snapshot taken as a power cut would leave it; exactly 1,000 frames recovered and flagged truncated. Cutting 1, 37, 500 or half the bytes off a finished file yields a clean prefix. Live digest equals offline digest equals replay digest.

**Revisit when.** Small-frame overhead matters (then compare with a plain log and with zstd chunks), or recordings outgrow memory (then use the MCAP index and mmap).

## Phase III update: storage failure

**What changed.**

1. The recorder writes to a `Sink` trait. Production uses a file. Tests substitute sinks that fill up, fail, or accept 7 bytes per call.
2. On a write or sync error the recorder state becomes FAILED and an error is logged with the operating system's own message. Decode, analysis and clients continue.
3. **Honest counting.** Frames handed to the writer since the last successful sync are in buffers, not on disk. On failure they move from `rec_frames` to `rec_dropped`. After a failure, `rec_frames` equals what can be read back from the files. A test checks that equality.
4. **Recovery.** A failed recorder tries every 2 s to open a new segment file (`flight.part2.mcap`, ...). If that succeeds recording resumes there, state returns to RECORDING, and `rec_segments` increments. Frames received in between stay counted as lost. Each segment embeds the mission and decodes on its own.
5. If the first file can't be created or written, the daemon refuses to start.

**What is not claimed.** Recording is not lossless once storage fails. The loss is bounded below by `sync_ms` of data and is always counted.

**Evidence.** `a_full_disk_fails_the_recorder_loudly_and_nothing_else`, `recording_resumes_in_a_new_segment_when_storage_comes_back`, `partial_writes_do_not_corrupt_a_recording`, `a_failed_recorder_reports_failure_from_every_call`, and on Linux `the_operating_systems_own_disk_full_error_is_handled` (real ENOSPC from `/dev/full`). The UI text for a failed recorder is tested in `downrange-ui`.

**Still open.** No free-space warning before the disk fills. No test with a real small filesystem. Replay of a multi-segment session takes each file separately.

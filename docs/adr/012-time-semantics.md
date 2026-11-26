# ADR-012: Time semantics and vehicle clock epochs

**Status.** Accepted. Built and tested.

**Context.** Every sample needs a place on one forward-moving time axis. The only timestamp that reflects when a measurement was taken is the vehicle's own counter. That counter wraps if it's narrow and restarts from zero when the flight computer reboots. In Phase II a reboot made every later sample look "late" and the daemon had to be restarted.

**Decision.** Three times are kept and never merged:

| Time | Source | Where it lives | Used for |
|---|---|---|---|
| Raw vehicle time | The frame, as sent | The recording, untouched | Truth about what the vehicle said |
| Receive time | Host monotonic and wall clocks at `recv` | The recording (per frame) | Latency, drift, aligning epochs |
| Aligned mission time | Computed by `ClockTracker` | Channel store, client stream, analysis | Plots, estimators, events |

Rules for the aligned axis:

1. **Wrap.** If the mission declares the counter width (`link.time_wrap_bits`), a wrap is undone exactly. The wrap period is in the counter's own unit, so a `uint32` millisecond counter wraps at 2^32 ms.
2. **Reset.** A backward jump larger than `link.clock_reset_s` (default 1 s) seen on 3 consecutive frames starts a new clock epoch. The first frame of the new epoch is placed after the last old sample by the host time that elapsed between them. The 2 frames held while waiting for confirmation are then stored. Samples at the epoch start carry the `EPOCH_START` quality bit. `clock_epochs` counts resets. The sequence tracker restarts with the vehicle.
3. **Stray old frame.** A backward jump not confirmed by the next frames is a late frame. It's counted and not stored. It never starts an epoch.
4. **Drift.** The vehicle clock rate against the host is reported per epoch (`clock_drift_ppb`). It's shown, not corrected.
5. **No clock is read during decode or analysis.** The tracker gets (raw vehicle time, recorded receive time). Replay therefore reproduces epochs exactly.

**Alignment uncertainty.** Within an epoch, relative times are as good as the vehicle clock. Across a reset they're as good as the host receive timestamps: network and scheduling jitter, typically milliseconds on a wired link, more over a radio with buffering. The UI says so when a reset has occurred.

**Alternatives.** Order by receive time: simple, but latency jitter becomes measurement-time jitter and bursts collapse onto each other. Restart the daemon on reset: loses the session. Fit a full clock model (offset and drift) and re-timestamp: better for multi-source fusion, more to get wrong, deferred.

**Consequences.** A reset that jumps backward by less than 1 s isn't detected as a reset; those samples are treated as late. Two time bases (two flight computers) on one link aren't supported.

**Evidence.** Core tests for wrap, reset, stray frames, drift at +200 and -500 ppm, repeated resets, and a millisecond counter. Daemon tests: a simulated reboot mid-session (1 epoch, 0 late samples, raw timestamps preserved, offline digest equals live), a live 32-bit wrap, and 5% reordering never triggering a reset.

**Revisit when.** A link carries more than one clock source, or sub-millisecond alignment across resets matters.

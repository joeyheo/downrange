# ADR-010: AI isolation and plugin boundaries

**Status.** Accepted. The in-process tier is built and tested. The worker and out-of-process tiers are not.

**Context.** Learned models, language models and third-party plugins are the least predictable code in the system: large dependencies, variable latency, occasional crashes. They must never cost telemetry.

**Decision.**

1. Three tiers by trust. **In-daemon**: deterministic, reviewed, allocation-bounded code only (decode, estimator, cheap predictor, monitors). **Worker thread**: budgeted native jobs (Monte Carlo). **Separate process**: anything learned, anything in Python, any plugin, any language model.
2. Out-of-process components connect as clients on the same one-way stream the UI uses. They can't block the daemon because they can't call into it.
3. Their outputs come back on a separate, authenticated socket as typed `Predicted` or `Monitored` records marked with origin `external`, model id and version. The daemon timestamps and records them. It never waits for them.
4. No component in the third tier can send a vehicle command. Not by policy: the code path doesn't exist.
5. A language model only calls tools that return records with provenance. Any number it shows is a link to a record.

**Alternatives.** In-process Python (PyO3): easy, shares fate and the GIL. WASM plugins: good sandbox for decoders and small monitors, planned as a middle tier. ONNX Runtime in-daemon: fast, large dependency in the critical process.

**Rationale.** Process boundaries are the only isolation an operating system enforces.

**Consequences.** Serialisation cost and one or two frames of latency for external results. A second socket and a small auth scheme to design.

**Risks.** Operators over-trusting external outputs. The UI gives them a distinct colour and a visible origin.

**Evidence.** The mechanism is the client stream, which tests show can't stall acquisition.

**Revisit when.** A learned model proves itself offline and needs sub-frame latency. Then consider promoting an exported, fixed-weight version to the worker tier.

## Phase III update: the inference interface

Built: `downranged::analysis::Analyzer`. A module gets decoded samples for the channels it asked for, in log order, and writes typed outputs (estimated series, predictions, events, transitions). It gets no clock, socket or file.

```rust
pub trait Analyzer: Send {
    fn info(&self) -> AnalysisInfo;                 // module, component versions, assumptions
    fn series(&self) -> Vec<SeriesInfo>;            // estimated series it writes
    fn on_sample(&mut self, sample: &Tap, out: &mut Out);
}
```

How the daemon protects itself, each with a test:

| Hazard | Mechanism | Test |
|---|---|---|
| Module panics | `catch_unwind`; module dropped; `ana_state` = FAILED; logged | `a_crashing_analysis_module_cannot_stop_acquisition_or_recording` |
| Module is slow | Own thread behind a bounded queue fed with `try_send`; overflow counted in `ana_dropped` | `a_slow_analysis_module_loses_its_own_input_not_telemetry` |
| Module misconfigured | Unknown module, unknown parameter, missing input: daemon refuses to start with the reason | `analysis_can_be_switched_off_and_unknown_modules_are_refused` |
| Outputs mistaken for measurements | Separate message kinds, id spaces, buffers and drawing styles | `measured_and_estimated_data_never_share_a_buffer` |

How future capabilities map onto this without touching acquisition:

| Capability | Tier | Notes |
|---|---|---|
| Online system identification, fault isolation, model-based diagnostics | In-process `Analyzer` | Deterministic, small, reproducible on replay |
| Monte Carlo trajectory forecasting | Worker thread with a budget (ADR-009) | Results enter through the same `Out` records |
| Time-series ML, satellite anomaly detection, physics-informed models | Separate process reading the client stream | Local runtime (for example ONNX). Returns typed records on an authenticated local socket. Not built |
| Natural-language queries, mission replay assistant | Separate process, post-flight or between phases | Calls tools that return records; shows numbers only as links to records. Local model first; an external service is optional and never required |
| Multi-vehicle analysis | Separate process, or one `Analyzer` per vehicle | Needs vehicle-scoped channel names first |

Nothing in any tier can send a vehicle command. That code path doesn't exist.

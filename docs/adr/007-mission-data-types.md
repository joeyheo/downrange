# ADR-007: Mission data type system

**Status.** Accepted. All four are on the wire since protocol 2 (now 3): measured samples (kind 2), estimated series (kind 3), predictions and monitor events (kind 4). The Rust definitions are in `downrange_core::analysis`.

**Context.** A number on a mission display is one of four different things: something a sensor reported, something a filter inferred, something a model forecast, or a finding about the other three. Mixing them is how an operator ends up trusting a prediction as a measurement.

**Decision.** Four record types with different fields, different streams and different drawing styles. No common "telemetry value" supertype. Full definitions are in `docs/03-intelligence-spec.md`.

- **Measured**: value, unit, frame, channel, vehicle time, receive time, quality bits, calibration id.
- **Estimated**: state vector, covariance, estimator id and version, input references, health.
- **Predicted**: initial estimate reference, model id, assumptions, horizon, distribution, validity, stale-after time.
- **Monitored**: detector id, claim level, statistic and threshold, time span, evidence, candidate explanations.

In Rust these are separate structs with no `From` conversions between them and no shared numeric trait. A function that plots a `Measured` series can't be handed an `Estimated` one. Units and frames become typed in a later step.

**Alternatives.** One generic sample with a "kind" tag: simple, and exactly the confusion to avoid. Arrow schema with metadata: flexible, checks nothing at compile time.

**Consequences.** More types and more plumbing. Each new record type needs its own stream id in the protocol.

**Risks.** Over-modelling before a second vehicle type exists. Mitigated by keeping rocket-specific fields in `downrange-flight`, not in core.

**Evidence.** In the bias demo the event carries its statistic, threshold, window and four unranked candidates, and every prediction after it is marked suspect (test A6).

**Revisit when.** A real estimator or model needs a field these records can't express.

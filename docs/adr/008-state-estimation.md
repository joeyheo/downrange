# ADR-008: State estimation architecture

**Status.** Accepted for v0. Runs live inside the daemon since Phase III, from the same code the acceptance tests exercise (`downrange_flight::analyzer`).

**Context.** Phase I specified a nine-state EKF. Two of its states aren't observable with the sensors assumed (audit, section 7).

**Decision.** Start with the smallest estimator that can be validated completely: a linear two-state Kalman filter (altitude, vertical velocity) with the accelerometer's specific force as input and barometric altitude as the measurement. Add states only when a measured failure requires them and the new state is observable.

Rules for every estimator: driven by samples in log order, never by a host timer; reports innovation and innovation variance for every update; checks its covariance each step and reports `Diverged` instead of numbers when it fails; has an id and version that travel with every output.

**Alternatives.** EKF with bias and drag states: more to tune, weakly observable. UKF: no Jacobians, same observability limits. Error-state KF (15 states): the right 3-D design once attitude and GPS are in the stream. Complementary filter: cheap, no covariance, so nothing for the monitor to test. Multiple-model (IMM): useful for fault isolation later.

**Rationale.** A filter you can't validate gives you numbers you can't trust. Linear means the textbook consistency tests apply exactly.

**Consequences.** Vertical flight only. No tilt, no wind, no horizontal position. Barometer bias is invisible. These limits are in the module header and the UI must not hide them.

**Risks.** Real boost-phase vibration is far from white. The filter inflates accelerometer noise by 3 during boost, a guess that needs flight data.

**Evidence.** 500 seeded flights: mean NIS 0.995, mean NEES 1.08 against an ideal 2 (conservative), RMSE 0.10 m and 0.04 m/s, no divergence. Truth and filter share one physics model, so this shows correct implementation, not real-world accuracy.

**Revisit when.** Attitude and GPS are in the telemetry (build the error-state filter), or an independent 6-DoF truth source shows the vertical assumption costs more than the reported sigma.

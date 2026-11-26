# ADR-009: Prediction scheduling

**Status.** Provisional. The cheap path is built. The scheduler is not.

**Context.** Predictions cost CPU, go stale, and differ in value by flight phase. Apogee two seconds out matters more than a landing ellipse a minute out.

**Decision.**

1. Every prediction is a job with a deadline, a budget and a stale-after time. A result that arrives late is discarded, not shown.
2. Cheap deterministic predictions run in the analysis thread: unscented apogee at 10 Hz in coast.
3. Expensive ones (Monte Carlo landing) run on one worker thread at low priority, one job at a time, newest request wins, cancellable between trajectories.
4. Fidelity ladder, picked per job from the budget: analytic ballistic, then 1-D numeric, then 3-DoF with wind, then Monte Carlo. A job that can't finish drops a rung instead of running late.
5. A prediction is issued only when its model applies. Outside that it says `NotApplicable` with the reason. When a monitor event is open on its inputs it says `Suspect`.

**Alternatives.** Fixed-rate everything: simple, wastes CPU on low-value updates. Particle methods: right for multimodal outcomes, expensive. Linearised covariance: cheapest, poor through the nonlinearity near apogee.

**Rationale.** Budgets make overload behaviour a design choice instead of an accident.

**Consequences.** A scheduler to write and test. Prediction rates vary with load, so the UI must show prediction age.

**Risks.** Priority inversion with the analysis thread if they share a lock. Keep the worker's input a copied snapshot.

**Evidence.** One coast trajectory (RK4, 10 ms step, 8.3 s) costs 92 us. Unscented apogee costs 653 us: 0.65% of a core at 10 Hz. Estimated from per-step cost, a landing trajectory is about 0.8 ms, so 1,000 samples cost about 0.8 s of one core.

**Revisit when.** The landing model exists and its real cost is measured.

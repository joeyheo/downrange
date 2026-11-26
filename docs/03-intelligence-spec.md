# Deliverable D: Measured, Estimated, Predicted, Monitored

This is the contract for Downrange's analysis pipeline. Section 1 defines the four record types. Sections 2 to 5 specify the first rocket implementation, which exists in `crates/downrange-flight` and runs today from the command line. Section 6 gives measured results. Section 7 lists what isn't done.

Status in one line: the numerics are built and tested against simulation truth, they run live inside `downranged`, and the workstation draws them. They have not been checked against an independent simulator or a real flight.

## 0. Live integration (built in Phase III)

**Configuration.** A mission file binds a module to channels. Remove the section and Downrange is a recorder and plotter.

```toml
[analysis]
module = "rocket-vertical"
[analysis.inputs]
accel = "imu.az"      # specific force along the thrust axis, m/s^2
baro  = "baro.alt"    # barometric altitude above the pad, m
[analysis.params]
beta = 880.0          # ballistic coefficient in coast, kg/m^2 (required)
beta_sigma_frac = 0.10
accel_sigma = 0.15
baro_sigma = 0.8
```

An unknown module, a missing input, a misspelt parameter or a non-positive value stops the daemon at startup with the reason.

**Execution.** The decoder forwards samples of the bound channels to the analysis thread in the order they were recorded. The module (`downrange_flight::analyzer::FlightAnalyzer`, the same code the Monte Carlo acceptance tests run) uses each sample's own timestamp. It never reads a clock. Accelerometer spacing is taken from the timestamps, so lost packets lengthen a step instead of corrupting it. A spacing over 0.25 s is treated as a data gap: velocity uncertainty is inflated by an assumed 5 m/s^2 of unknown acceleration and the monitor is muted for 0.3 s.

**What is published, and how each kind stays distinct.**

| Kind | Content | On the wire | In the workstation |
|---|---|---|---|
| Measured | Decoded channel samples | Message kind 2, channel ids | Coloured solid traces; "MEASURED" list |
| Estimated | `est.alt`, `est.alt_sigma`, `est.vel`, `est.vel_sigma`, `mon.baro_innovation`, `mon.cusum_high`, `mon.cusum_low` | Message kind 3, a separate id space; each series names its producer and, where it applies, the measured channel it estimates | White traces with a 2-sigma band; italic, under "ESTIMATED AND MONITOR SERIES (computed, not measured)" |
| Predicted | Apogee altitude with sigma, time to apogee with sigma, validity, reason, model, estimator, method, stale-after time | Message kind 4, JSON | Blue dashed line and band; panel text; greyed and labelled STALE after its stale-after time |
| Monitored | Events with claim, onset, detection, last firing, statistic, threshold, rule, window statistics, channels, estimator, candidates | Message kind 4, JSON, updated in place by id | Amber onset and red detection lines on every plot; "n OPEN ANOMALY" in the top bar; evidence card with candidates listed separately as unranked possibilities |

Numerical results and interpretation never share a field. The evidence lines are numbers. The candidate explanations are a separate list, and a test checks that no candidate text appears in the evidence.

**Re-arming.** After 3 s in the landed phase the module starts fresh for the next flight. Earlier events stay published.

**Reproducibility.** Analysis outputs are folded into a digest. Tests check that the live run, an offline pass over the recording and a replay session produce the same digest and the same event.

**Measured cost.** On the recorded demo flight (14,446 frames, 12,748 analysis inputs, 87 predictions, 1 event), offline decode plus analysis takes 42.8 ms and decode alone takes 9.1 ms, median of 15 runs. That is 33.7 ms for an 80 s flight, or 2.64 us per input sample with the predictions included. One unscented apogee prediction (7 trajectories, RK4 at 10 ms, 8.3 s horizon) takes 650 us. Machine: 2-vCPU cloud VM. Raw output: `bench/results/phase3/analysis-cost.txt`, `predict-time.txt`. Live, over one hour at 1 kHz input (7.2 million inputs, 3,783 predictions): one module call takes 0.6 us at p50, 7.4 us at p99 and 6.6 ms at worst, and results are published 53 us (p50) to 156 us (p99) after the socket read. No analysis input was dropped.

**Sensor-rate limit.** The monitor thresholds are per sample. They were tuned at a 100 Hz accelerometer and a 50 Hz barometer, where 300 clean simulated flights raise no event. At 500 Hz, 4.3% of clean flights raise a false event. At 1 kHz, 11.7% do. Table and command in docs/05-benchmarks.md. Use the monitor at the tuned rates until this is fixed.

**End-to-end tests** (`apps/downranged/tests/intelligence.rs`, `apps/downrange-ui/tests/link.rs`):

| Test | What it shows |
|---|---|
| `injected_accelerometer_bias_is_estimated_predicted_detected_live_and_again_on_replay` | One flight over UDP with a 1 m/s^2 bias from T+9 s. A client receives the estimate (within 3 m of the barometer before the fault), four phases with evidence, more than 60 predictions that are valid before the detection and suspect after it, and exactly one event detected before T+12 s. Offline and replay reproduce it bit for bit |
| `a_clean_flight_raises_no_event_and_predicts_apogee_within_two_percent` | No event. Prediction 2 s after burnout within 2% of the altitude reached |
| `analysis_survives_packet_loss_without_diverging` | 5% loss, 2% reordering, 1% corruption: estimates stay finite and track the barometer, no event raised |
| `a_crashing_analysis_module_cannot_stop_acquisition_or_recording` | A module that panics after 500 samples: every frame still decoded and recorded, clients told |
| `a_slow_analysis_module_loses_its_own_input_not_telemetry` | A module taking 2 ms per sample: decode finishes in under 5 s with nothing dropped; analysis input overflow is counted |
| `the_operator_view_shows_analysis_results_and_a_failed_recorder` | The workstation's model and view text against a real daemon with a failing disk |

## 1. Record types

Four streams. No shared supertype and no conversions between them.

The definitions that are compiled and on the wire are in `crates/downrange-core/src/analysis.rs` (`SeriesInfo`, `PredictionRec`, `EventRec`, `TransitionRec`). They implement the contract below with two simplifications: an estimate is published as time series (one per state and one per sigma) instead of a state-vector record, and input references are by channel name. The sketch below is the fuller target.

```rust
/// A value a sensor reported. Built: this is what the channel store holds.
pub struct Measured {
    pub channel: ChannelId,
    pub value: f64,                 // engineering units after calibration
    pub t_vehicle_us: i64,
    pub quality: u8,                // NON_FINITE, AFTER_GAP; more bits later
    // Per channel, from the mission schema, not per sample:
    //   unit, frame, calibration (scale, offset), schema hash
    // Per frame, in the raw recording, not per sample:
    //   rx monotonic ns, rx wall-clock ns, link sequence number
}

/// A state inferred from measurements.
pub struct Estimated<const N: usize> {
    pub t_vehicle_us: i64,          // time of the last input folded in
    pub estimator: ComponentId,     // "vertical-kf/0.1" + config hash
    pub state: [f64; N],
    pub covariance: [[f64; N]; N],
    pub labels: [StateLabel; N],    // name, unit, frame per state
    pub inputs: InputSpan,          // per input channel: first and last sample index used
    pub health: EstimatorHealth,    // Ok | Initialising | Diverged
    pub assumptions: &'static [&'static str],
}

/// A forecast of future behaviour.
pub struct Predicted {
    pub t_made_us: i64,
    pub model: ComponentId,         // "ballistic-1d-isa/0.1"
    pub from: EstimateRef,          // which Estimated record it started from
    pub horizon_s: f64,
    pub quantity: PredictedQuantity,// Apogee { m, sigma_m, in_s, sigma_s } | Trajectory {..} | ..
    pub control_assumption: &'static str,      // "no thrust, no control"
    pub environment_assumption: &'static str,  // "ISA, no wind"
    pub method: Method,             // Unscented { points: 7 } | MonteCarlo { n } | ..
    pub validity: Validity,         // Valid | NotApplicable(reason) | Suspect(reason)
    pub stale_after_us: i64,
}

/// A finding about the other three.
pub struct Monitored {
    pub detector: ComponentId,      // "baro-innovation-cusum/0.1"
    pub claim: Claim,               // Anomaly | FaultDetected | Isolated(..) : how much is being asserted
    pub t_onset_us: i64,
    pub t_detect_us: i64,
    pub t_last_us: i64,             // event stays open while the detector keeps firing
    pub refires: u32,
    pub statistic: f64,
    pub threshold: f64,
    pub rule: &'static str,         // "two-sided CUSUM, k = 0.5 sigma, h = 12 sigma"
    pub evidence: Evidence,         // channels, sample-index spans, mean residual in units and in sigmas, n
    pub severity: Severity,
    pub candidates: Vec<Candidate>, // hypothesis + the check that would support or rule it out
}
```

How confusion is prevented:

- Separate structs. A plot function takes `&[Measured]` or `&[Estimated]`, never a trait object covering both.
- Separate streams with separate ids on the wire. A client subscribes to each explicitly.
- Separate drawing styles fixed by type (doc 04). The author of a panel can't choose to draw a prediction as a solid line.
- `Claim` is an enum the detector must fill in. A two-sensor disagreement can only produce `Anomaly`.

Efficient UI access: Measured stays columnar in rings, as now. Estimated is stored the same way, one ring per state and one per sigma, so plotting an estimate with its band costs the same as plotting two channels. Predicted and Monitored are low-rate (at most tens per second) and travel as whole records. The UI reads all of them from its local model, locked once per frame.

Serialisation: on the client stream each type gets its own message kind with a fixed binary layout plus a JSON descriptor in HELLO (ids, labels, units). In the recording each type gets its own MCAP channel with a JSON schema record, so other tools can read them. Today only kind 2 (measured data) exists.

## 2. State estimation (built: `kf.rs`)

**Frame.** One axis: local vertical, up positive, origin at the pad. Assumes the body axis stays vertical.

**State.** `x = [h, v]`: altitude above the pad in m, vertical velocity in m/s.

**Input.** Accelerometer specific force `f` along the body axis, in m/s^2. Specific force is what an accelerometer reads: +g at rest on the pad, about 0 in free fall, thrust minus drag over mass in flight. Inertial acceleration is `a = f - g(h)`.

**Process model**, per accelerometer sample with period `dt`, using the mean of the last two inputs:

```
a_k   = (f_k + f_{k-1}) / 2 - g(h)          g(h) = g0 (R / (R + h + site))^2
h'    = h + v dt + a_k dt^2 / 2
v'    = v + a_k dt
P'    = F P F^T + G q_a G^T + diag(0, q_v dt)
F     = [[1, dt], [0, 1]]     G = [dt^2/2, dt]^T
q_a   = (sigma_accel * s_phase)^2     s_phase = 3 in boost, 1 otherwise
q_v   = (0.05 m/s per sqrt(s))^2
```

**Measurement.** Barometric altitude `z = h + noise`, `H = [1, 0]`, `R = sigma_baro^2`. Joseph-form update.

**Initialisation.** On the pad: `h = 0` with sigma 0.5 m, `v = 0` with sigma 0.05 m/s.

**Sensor model used in simulation.** Accelerometer 100 Hz, white noise 0.15 m/s^2. Barometer 50 Hz, white noise 0.8 m.

**Atmosphere and aero.** Not used by the estimator. Drag is inside the measured specific force.

**Propulsion.** Not modelled by the estimator, for the same reason.

**Phase handling.** A state machine (`phase.rs`) with persistence counts: pad to boost when `f > 2 g` for 3 samples; boost to coast when `f < 2 m/s^2` for 3 samples; coast to descent when `v < -1 m/s` for 3 samples; descent to landed when `|v| < 1.5 m/s` and `|f - g| < 2 m/s^2` for 100 samples. Every transition records the numbers that satisfied its rule. This machine belongs to the rocket module. Core has no notion of flight phase.

**Failure handling.** After every step the filter checks that state and covariance are finite and the covariance is positive definite. If not, health becomes `Diverged` and downstream predictions return `NotApplicable("estimator diverged")`.

**Observability limits.**

- Constant barometer bias: unobservable. It shifts `h` and nothing contradicts it.
- Accelerometer bias: not a state. It appears as a growing innovation, which the monitor catches.
- Tilt: unobservable. At 10 degrees the vertical acceleration error is 1.5%.
- Which of the two sensors is wrong: undecidable with two sensors.

**Why not more states.** A bias state would absorb exactly the fault the monitor is meant to expose, and it isn't separable from drag mismatch near apogee. More states come with more sensors (ADR-008).

## 3. Prediction (built: `predict.rs`)

**Model.** Point mass, vertical, quadratic drag, ISA density, no thrust:

```
dh/dt = v
dv/dt = -g(h) - rho(h) v |v| / (2 beta)        beta = m / (Cd A)   [kg/m^2]
```

RK4 at 10 ms. The final step is interpolated to `v = 0`.

**Uncertainty.** Unscented transform over `[h, v, beta]` with `kappa = 0`: 7 trajectories. `h` and `v` covariance come from the filter. `beta` sigma is a prior the user supplies (10% in the demo). The filter doesn't estimate `beta`.

**When it runs.** In coast only, at 10 Hz. In boost it would need a thrust model, so it returns nothing instead of a guess.

**Method comparison for apogee.**

| Method | Cost here | Verdict |
|---|---|---|
| Closed-form ballistic with constant density | Under 1 us | Good sanity check. Used in tests |
| Numeric 1-D, single trajectory | 92 us | Mean only |
| Linearised covariance | 4 trajectories (finite differences) | Poor through the square-law drag when `beta` is uncertain |
| Unscented, 7 trajectories | 653 us | **Chosen.** 0.65% of a core at 10 Hz |
| Monte Carlo, 1,000 trajectories | 92 ms | For landing dispersion, where wind makes the outcome non-Gaussian |
| 6-DoF | Not built | For validation offline, not for the ground loop |

## 4. Monitoring (built: `monitor.rs`)

**Signal.** Normalised barometer innovation `r = nu / sqrt(S)`. If the filter model holds, `r` is white, zero mean, unit variance.

**Detector.** Two-sided CUSUM: `g+ = max(0, g+ + r - k)`, `g- = max(0, g- - r - k)`, alarm when either exceeds `h`. `k = 0.5`, `h = 12`.

**Why h = 12.** Siegmund's approximation gives a one-sided in-control run length of about 940 samples at `h = 5` and about 1,000,000 at `h = 12`. At 50 Hz a 70-second flight has 3,500 samples. `h = 5` alarms several times per clean flight.

**Onset estimate.** The last time the statistic sat at zero.

**Muting, declared.** 0.3 s after each phase transition, and below 10 m in descent (touchdown is an impulse the model doesn't contain). Mutes are part of the detector config and must be drawn on the timeline.

**Event latching.** A re-fire on the same side within 3 s extends the open event (`t_last`, `refires`). One condition gives one event.

**What the event says.** `claim = Anomaly`. Four unranked candidates, each with the check that would discriminate it: accelerometer error, barometer error, tilt, timestamp misalignment. It never says which sensor failed.

**Effect on predictions.** Every prediction made while an event is open carries `Suspect`.

## 5. Latency and rate budget

| Stage | Rate | Measured cost | Budget |
|---|---|---|---|
| Decode and store, per frame | per frame | p50 25 us, p99 78 us (W1b, includes queue wait) | 1 ms p99 |
| KF predict + update | 100 Hz + 50 Hz | Not measured separately; a few dozen flops | 50 us |
| Phase machine | 100 Hz | Not measured; a few comparisons | 10 us |
| CUSUM | 50 Hz | Not measured; two adds and two compares | 10 us |
| Apogee prediction | 10 Hz | 653 us | 2 ms |
| Whole 73 s flight, all stages, 1 kHz truth | | About 40 ms wall time | |

## 6. Measured results

All from `downrange-flight-demo mc --flights 500` (raw output in `bench/results/flight-mc-500.txt`). Vehicle: 2.5 kg at liftoff, 150 N for 2 s, apogee about 473 m. Per flight, true drag varies with 10% sigma and thrust with 3% sigma. The ground station assumes nominal drag with 10% sigma.

**Estimator, nominal.** Mean NIS 0.995 (ideal 1). Mean NEES 1.08 (ideal 2, so the filter reports somewhat more uncertainty than it has). RMSE 0.10 m and 0.04 m/s. No divergence in 500 flights.

**Apogee prediction, nominal.**

| After burnout | Median abs error | 95th percentile | Median error | Mean sigma | 1-sigma coverage | 2-sigma coverage | Time-to-apogee error |
|---|---|---|---|---|---|---|---|
| 0.5 s | 4.13 m | 12.93 m | 0.89% | 6.16 m | 67.8% | 94.8% | 0.07 s |
| 2.0 s | 1.76 m | 5.53 m | 0.38% | 2.64 m | 66.8% | 94.8% | 0.04 s |
| 5.0 s | 0.21 m | 0.66 m | 0.04% | 0.38 m | 76.4% | 98.4% | 0.01 s |

**Coverage when the prior is wrong.** True drag spread 20%, assumed 10%: 2-sigma coverage falls to 67.6% at 0.5 s and 67.8% at 2 s. The harness reports the sigma multiplier that would restore 95%: 2.06 and 1.98.

**Monitor.**

| Scenario | Flights with an event | Detected after fault | Events before fault | Median delay | 95th percentile delay |
|---|---|---|---|---|---|
| Nominal | 1 of 500 | | | | |
| Accelerometer bias +1.0 m/s^2 at t = 6 s | 500 | 500 | 0 | 1.70 s | 2.00 s |
| Accelerometer bias +0.3 m/s^2 at t = 6 s | 500 | 500 | 0 | 3.58 s | 4.44 s |
| Barometer step +15 m at t = 6 s | 500 | 500 | 0 | 0.00 s (first sample) | 0.00 s |
| Accelerometer scale 1.05 from t = 0 | 500 | 500 | 0 | 2.64 s (0.6 s after liftoff) | 2.76 s |

**Effect of an undetected or pre-detection fault on prediction.** With the 1.0 m/s^2 bias, five seconds after burnout the median apogee error is 8.0 m while the reported sigma is 0.42 m. Coverage is 0%. The numbers alone look more confident as they get worse. Only the `Suspect` flag tells the operator.

**What these results don't show.** Truth and estimator share one physics model. Agreement shows the code implements the equations. It says nothing about a real rocket with vibration, transonic pressure error, tilt and wind. The first independent check is a 6-DoF simulator as truth. The second is recorded flight data.

## 7. Numerical acceptance tests

In `crates/downrange-flight/tests/acceptance.rs`, 120 seeded flights per test, deterministic.

| Test | Bound |
|---|---|
| A1 | No divergence. RMSE under 0.3 m and 0.3 m/s. Mean NIS in 0.9 to 1.1. Mean NEES in 0.5 to 2.4 |
| A2 | Median apogee error under 2%, 1%, 0.3% at 0.5, 2, 5 s after burnout. 2-sigma coverage above 87%. 1-sigma coverage in 55% to 82% |
| A3 | With a 2x overconfident prior, 2-sigma coverage below 82% and the reported repair factor in 1.5 to 2.6 |
| A4 | At most 3 of 120 clean flights raise an event |
| A5 | 1.0 m/s^2 bias detected in all flights, none early, median delay under 2.5 s, 95th percentile under 3.0 s |
| A6 | Exactly one event. Correct side. Both sensors among the candidates. Every later prediction suspect, none earlier. Error over 10 reported sigmas |
| A7 | 15 m barometer step detected within 0.2 s, opposite side, still only an anomaly claim |
| A8 | Same seed gives bit-identical estimates, predictions and events |
| A9 | Predictions exist only in coast and their sigma shrinks by at least 5x toward apogee |

## 8. Not done

- Any validation against an independent simulator or flight data. This is the largest gap.
- Landing prediction. It needs wind, a descent model and Monte Carlo.
- A second altitude source (GPS), which is what would allow a claim stronger than "anomaly".
- Online drag fit in coast (`beta = -rho v |v| / (2 f)` by recursive least squares).
- Estimates, predictions and events written into the recording. Today they are recomputed from it.
- An Investigate workspace. The evidence card exists in the analysis panel; stepping between events and exporting one does not.
- Typed units and frames on estimated series beyond a unit string.

## 9. AI roadmap beyond this increment

Ranked by expected value per unit of work, each tied to a problem the classical layer leaves open.

| Capability | Problem it solves | Why classical falls short | Data needed | Model | Cost, latency | Main failure mode | Metric |
|---|---|---|---|---|---|---|---|
| **1. Online parameter fit** (drag, thrust scale, wind) | Prediction error and overconfidence when the prior is off (67.8% coverage case) | A fixed prior can't learn from the flight | The flight itself | Recursive least squares, then a small Bayesian update | Microseconds | Fits a sensor fault as a parameter change | Coverage and error vs time-to-apogee under prior mismatch |
| **2. Multiple-model fault isolation** | "Which sensor?" is unanswered | One filter can detect, not attribute | Fault models, at least one redundant sensor | Bank of filters, one per hypothesis, Bayesian weights | N filters, still microseconds | Hypothesis set incomplete, so the true cause gets probability zero | Isolation accuracy, time to isolate |
| **3. Learned residual model** | Systematic model error: transonic drag rise, baro lag | Hand-built models miss repeatable structure | Tens of flights of one vehicle family, or high-fidelity simulation | Small MLP on residuals, physics as the base | Under 100 us on CPU via ONNX | Extrapolation outside training envelope | Residual RMS in and out of envelope, with an out-of-distribution gate |
| 4. Unsupervised detectors on long histories | Slow drifts across hundreds of channels | No model for every channel | Months of telemetry (satellites, test stands) | Isolation Forest first, LSTM forecaster second | Milliseconds, out of process | Alarm floods on operating-mode changes | Event-level precision and recall on ESA-ADB |
| 5. Mission assistant | Finding the right evidence fast | Operators can't write queries mid-flight | Tool API over records | Tool-calling language model, local first | Seconds, post-flight or between phases | States a number no tool returned | Fraction of numeric claims backed by a record |

The three to pursue after the first prototype are 1, 2 and 3, in that order. Item 1 is cheap, uses data already in hand, and attacks the worst measured weakness. Item 2 turns "anomaly" into "isolated" the moment a second altitude source exists. Item 3 is the first place a neural network earns its keep, and only once there's flight data to fit.

Deliberately not on the list: transformers on a single flight, any model in the acquisition path, anything that issues commands.

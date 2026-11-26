# Research direction

The software release is not the research contribution. A paper needs a question, a baseline, and a result that could have come out the other way.

## Ranking

Scores are 1 (weak) to 5 (strong). They are judgments, argued below, not measurements.

| Direction | Novelty | Difficulty fit | Aerospace relevance | Data available | Student feasible | Rigor possible | Useful to others | Defensible paper | Sum |
|---|---|---|---|---|---|---|---|---|---|
| A. Reproducible real-time rocket fault-detection benchmark, physics vs learned detectors with few or no fault labels | 4 | 4 | 4 | 4 | 5 | 5 | 5 | 4 | 35 |
| B. Online system identification for in-flight prediction | 3 | 4 | 5 | 3 | 4 | 4 | 3 | 4 | 30 |
| C. Prediction accuracy vs computational latency (UT vs MC vs linearised) | 2 | 5 | 4 | 5 | 5 | 5 | 3 | 3 | 32 |
| D. Evidence-linked fault diagnosis and operator performance | 5 | 2 | 4 | 2 | 2 | 3 | 4 | 3 | 25 |
| E. Low-latency telemetry processing and visualisation | 2 | 4 | 3 | 5 | 5 | 4 | 3 | 2 | 28 |
| F. Physics vs learned anomaly detection with limited fault data (as a method paper) | 3 | 3 | 4 | 3 | 4 | 4 | 3 | 3 | 27 |

Why the low scores:

- **D** needs a human-subjects study with 20 or more engineers and ethics approval. High novelty, wrong first project.
- **E** is engineering. Reviewers will ask what is new beyond "we built it carefully". It fits a software paper (JOSS) once others use Downrange.
- **C** is clean and finishable, but the expected answer (UT is enough for smooth unimodal problems, MC is needed for multimodal landing dispersion) is already folklore. It works better as a section inside A or B.
- **B** overlaps with your existing manuscripts on online drag estimation and runtime forecast reliability. A second paper on the same ground adds little. Downrange should be the harness that makes that work reproducible, not a competing project.
- **F** without a public benchmark is one more method paper on private data. With the benchmark it becomes A.

## Chosen direction: A

**Working title.** A reproducible benchmark for real-time fault detection in sounding-rocket telemetry, with physics-residual and learned baselines.

**Question.** With zero or very few labelled faults, how do model-residual detectors compare with unsupervised learned detectors on detection delay and false-alarm rate, under a streaming constraint, and how fast does each degrade as the physics model gets worse?

**Hypothesis.** H1: with a nominal model within 10% of truth, residual detectors (innovation CUSUM, parity checks) beat unsupervised learned detectors on delay at a matched false-alarm rate. H2: there is a model-error level beyond which the ordering flips, and that level can be measured. H3: no detector isolates the faulty sensor without redundancy, and the benchmark makes that visible by scoring isolation separately from detection.

H2 is the part that could come out either way. That is what makes it a result.

**Why it might be new.** Satellite telemetry has public anomaly benchmarks (SMAP and MSL from JPL, ESA-ADB). I do not know of an equivalent for rocket ascent, where flights last seconds, the dynamics are fast and non-stationary, and there is one flight of data. This claim needs a literature search before it goes in an abstract. Check AIAA SciTech, IEEE Aerospace, the PHM Society, and the FDI literature for launch vehicles.

**Method.**

1. Benchmark definition. Seeded scenarios: vehicle and motor variation, sensor noise, and a fault catalogue (accelerometer bias, scale and saturation; barometer step, drift and transonic pressure error; GPS dropout and lag; delayed and reordered packets; tilt). Each scenario ships as a raw recording plus truth and labels. The first three fault types already run in `downrange-flight`.
2. Two truth sources. The built-in 1-D simulator, and an independent 6-DoF simulator (RocketPy) so that detectors are not graded by the same model they assume. This guards against the circularity in the current acceptance tests.
3. Real-flight sanity set. Public amateur and university flight logs, used for false-alarm rate only, because they carry no fault labels. State this limit plainly.
4. Streaming protocol. Detectors see samples in recorded order and must decide within a time budget. Scoring is event-level: detection delay, false alarms per flight, missed events, and isolation accuracy as a separate score. No point-adjusted F1.
5. Model-error sweep. Degrade the detector's nominal model (drag, thrust, mass) in steps from 0% to 40% and re-score. This produces the H2 curve.

**Baselines.** Fixed thresholds per channel. Innovation CUSUM (exists, `baro-innovation-cusum/0.1`). Windowed chi-square on NIS. Parity residuals across redundant sensors. Isolation Forest and a small autoencoder trained on nominal simulated flights only. One-class SVM. Optionally a small LSTM forecaster with dynamic thresholds, trained on simulated nominal flights, to test whether the satellite recipe transfers.

**Metrics.** Detection delay distribution at false-alarm rates of 1 per 100 and 1 per 1,000 flights. Area under the delay vs false-alarm curve. Isolation accuracy where redundancy exists. Compute cost per sample on a fixed CPU.

**Threats to validity.** Simulated faults are cleaner than real ones. Simulated nominal flights are cleaner than real ones. Thresholds tuned on the same distribution they are tested on. Each needs a paragraph and, where possible, an experiment.

**Venues.** AIAA SciTech (GNC or Intelligent Systems tracks), IEEE Aerospace Conference, PHM Society annual conference. NCRC for an undergraduate presentation of the benchmark and first results. JOSS later for the software itself.

**First three steps.**

1. Literature search to confirm or kill the novelty claim. One week. Do this before writing any more detector code.
2. Freeze benchmark v0: scenario format, label format, scoring script. Publish it with the two existing detectors' scores.
3. Add the RocketPy truth source and re-score. If the residual detector's false-alarm rate jumps, that is the first finding.

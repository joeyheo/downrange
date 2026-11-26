//! Numerical acceptance tests for the first intelligence demonstration.
//!
//! Every test runs seeded simulated flights and checks a number against a bound.
//! The bounds are looser than the measured values (see docs/05-benchmarks.md) so
//! the tests catch regressions without being brittle. All runs are deterministic.
//!
//! What these tests do not show: accuracy on a real vehicle. The truth model and
//! the estimator share the same physics. Passing here means the software does what
//! the equations say. It does not mean the equations describe your rocket.

use downrange_flight::pipeline::{monte_carlo, run, McConfig, Scenario};
use downrange_flight::predict::Validity;
use downrange_flight::sim::{Fault, FaultKind};

const FLIGHTS: u32 = 120;

fn mc(f: impl FnOnce(&mut McConfig)) -> downrange_flight::pipeline::McResult {
    let mut c = McConfig {
        flights: FLIGHTS,
        ..Default::default()
    };
    f(&mut c);
    monte_carlo(&c)
}

#[test]
fn a1_estimator_is_accurate_and_consistent_on_nominal_flights() {
    let r = mc(|_| {});
    assert_eq!(r.diverged, 0);
    assert!(r.rmse_h_m < 0.3, "altitude RMSE {} m", r.rmse_h_m);
    assert!(r.rmse_v_mps < 0.3, "velocity RMSE {} m/s", r.rmse_v_mps);
    // Innovations: white with unit variance means mean NIS = 1.
    assert!(r.mean_nis > 0.9 && r.mean_nis < 1.1, "mean NIS {}", r.mean_nis);
    // State error vs reported covariance: ideal mean NEES = 2. Above 2 is overconfident, below is conservative.
    assert!(r.mean_nees > 0.5 && r.mean_nees < 2.4, "mean NEES {}", r.mean_nees);
}

#[test]
fn a2_apogee_prediction_error_and_coverage_with_a_matched_prior() {
    let r = mc(|_| {});
    let at = |s: f64| r.predictions.iter().find(|p| p.after_burnout_s == s).unwrap();
    for p in &r.predictions {
        assert_eq!(
            p.n, FLIGHTS,
            "every flight must produce a prediction {} s after burnout",
            p.after_burnout_s
        );
    }
    assert!(
        at(0.5).median_abs_err_pct < 2.0,
        "median error 0.5 s after burnout: {}%",
        at(0.5).median_abs_err_pct
    );
    assert!(
        at(2.0).median_abs_err_pct < 1.0,
        "median error 2 s after burnout: {}%",
        at(2.0).median_abs_err_pct
    );
    assert!(
        at(5.0).median_abs_err_pct < 0.3,
        "median error 5 s after burnout: {}%",
        at(5.0).median_abs_err_pct
    );
    // Empirical 2-sigma coverage. Nominal is 95.4%. With 120 flights the binomial 3-sigma band is about +/- 6 points.
    for s in [0.5, 2.0] {
        let c = at(s).cover_2s;
        assert!(c > 0.87 && c <= 1.0, "2-sigma coverage {s} s after burnout: {:.1}%", 100.0 * c);
        let c1 = at(s).cover_1s;
        assert!(c1 > 0.55 && c1 < 0.82, "1-sigma coverage {s} s after burnout: {:.1}%", 100.0 * c1);
    }
    assert!(at(2.0).median_tta_err_s < 0.15);
}

#[test]
fn a3_an_overconfident_prior_shows_up_as_undercoverage() {
    // Truth varies twice as much as the ground station assumes. The intervals must fail to cover,
    // and the harness must report the scale factor that would repair them.
    let r = mc(|c| c.truth_cd_sigma_frac = 0.20);
    let p = r.predictions.iter().find(|p| p.after_burnout_s == 2.0).unwrap();
    assert!(p.cover_2s < 0.82, "2-sigma coverage should collapse, got {:.1}%", 100.0 * p.cover_2s);
    assert!(
        p.sigma_scale_for_95 > 1.5 && p.sigma_scale_for_95 < 2.6,
        "recalibration factor {}",
        p.sigma_scale_for_95
    );
}

#[test]
fn a4_nominal_flights_rarely_raise_events() {
    let r = mc(|_| {});
    assert!(
        r.flights_with_event <= 3,
        "{} of {FLIGHTS} clean flights raised an event",
        r.flights_with_event
    );
}

#[test]
fn a5_accelerometer_bias_is_detected_in_every_flight_within_three_seconds() {
    let fault = Fault {
        kind: FaultKind::AccelBias(1.0),
        start_s: 6.0,
    };
    let r = mc(|c| c.fault = Some(fault));
    assert_eq!(r.detected, FLIGHTS);
    assert_eq!(r.early_events, 0, "no event may precede the fault");
    assert!(r.median_delay_s < 2.5, "median delay {} s", r.median_delay_s);
    assert!(r.p95_delay_s < 3.0, "p95 delay {} s", r.p95_delay_s);
}

#[test]
fn a6_event_carries_evidence_and_makes_no_isolation_claim() {
    let mut sc = Scenario::nominal(1);
    sc.fault = Some(Fault {
        kind: FaultKind::AccelBias(1.0),
        start_s: 6.0,
    });
    let log = run(&sc);
    assert_eq!(log.events.len(), 1, "one persistent condition must produce one event, not a flood");
    let e = &log.events[0];
    assert!(e.t_onset >= 6.0 && e.t_onset <= e.t_detect && e.t_detect < 9.0);
    assert!(e.statistic > e.threshold);
    assert!(e.samples >= 5);
    assert!(e.refires > 0 && e.t_last > e.t_detect);
    // A positive accelerometer bias makes the filter climb too fast, so the barometer reads low against it.
    assert_eq!(e.side, downrange_flight::monitor::Side::Low);
    assert!(e.mean_innovation_m < 0.0 && e.mean_normalized_innovation < -0.5);
    // Two sensors disagree. The event must offer both, plus the non-sensor explanations.
    assert_eq!(e.claim, downrange_flight::monitor::Claim::Anomaly);
    assert!(e.candidates.len() >= 4);
    assert!(e.candidates.iter().any(|c| c.hypothesis.contains("accelerometer")));
    assert!(e.candidates.iter().any(|c| c.hypothesis.contains("barometer")));

    // Every prediction made after the detection is marked suspect; none before it is.
    for p in &log.predictions {
        let suspect = matches!(p.validity, Validity::Suspect(_));
        assert_eq!(
            suspect,
            p.t_made >= e.t_detect,
            "prediction at t={} has validity {:?}",
            p.t_made,
            p.validity
        );
    }
    // And the fault really does damage the prediction: by apogee the error exceeds 10 reported sigmas.
    let late = log.predictions.iter().rev().find(|p| p.time_to_apogee_s > 1.0).unwrap();
    assert!(((late.apogee_m - log.truth_apogee_m) / late.apogee_sigma_m).abs() > 10.0);
}

#[test]
fn a7_a_barometer_step_is_also_detected_and_also_not_attributed() {
    let mut sc = Scenario::nominal(2);
    sc.fault = Some(Fault {
        kind: FaultKind::BaroBias(15.0),
        start_s: 6.0,
    });
    let log = run(&sc);
    let e = log.events.first().expect("event raised");
    assert!(e.t_detect >= 6.0 && e.t_detect < 6.2);
    assert_eq!(e.side, downrange_flight::monitor::Side::High);
    assert_eq!(e.claim, downrange_flight::monitor::Claim::Anomaly);
}

#[test]
fn a8_runs_are_bit_reproducible() {
    let mut sc = Scenario::nominal(77);
    sc.fault = Some(Fault {
        kind: FaultKind::AccelScale(1.05),
        start_s: 0.0,
    });
    sc.keep_rows = true;
    let (a, b) = (run(&sc), run(&sc));
    assert_eq!(a.rows.len(), b.rows.len());
    for (x, y) in a.rows.iter().zip(&b.rows) {
        assert_eq!(
            (x.est_h.to_bits(), x.est_v.to_bits(), x.sigma_h.to_bits()),
            (y.est_h.to_bits(), y.est_v.to_bits(), y.sigma_h.to_bits())
        );
    }
    assert_eq!(a.predictions.len(), b.predictions.len());
    for (x, y) in a.predictions.iter().zip(&b.predictions) {
        assert_eq!(x.apogee_m.to_bits(), y.apogee_m.to_bits());
    }
    assert_eq!(a.events.len(), b.events.len());
}

#[test]
fn a9_predictions_exist_only_in_coast() {
    let log = run(&Scenario::nominal(5));
    let burnout = log.burnout_t().unwrap();
    assert!(!log.predictions.is_empty());
    assert!(log
        .predictions
        .iter()
        .all(|p| p.t_made >= burnout && p.t_made <= log.truth_apogee_t + 1.0));
    assert!(log.predictions.iter().all(|p| p.validity == Validity::Valid));
    // Reported sigma shrinks as apogee approaches.
    let first = log.predictions.first().unwrap().apogee_sigma_m;
    let last = log.predictions.last().unwrap().apogee_sigma_m;
    assert!(last < first / 5.0, "sigma went from {first} to {last}");
}

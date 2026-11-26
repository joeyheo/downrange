//! End-to-end run: truth -> sensors -> estimator -> predictor -> monitor.
//! Also the Monte Carlo harness that turns "it looks right" into numbers.

use crate::analyzer::{AnalyzerConfig, FlightAnalyzer};
use crate::kf::{KfConfig, KfHealth};
use crate::monitor::{CusumConfig, MonitorEvent};
use crate::phase::{Phase, Transition};
use crate::predict::{ApogeePrediction, Validity};
use crate::rng::Rng;
use crate::sim::{Fault, SensorSuite, Sensors, Sim, Vehicle, TRUTH_DT};

#[derive(Debug, Clone)]
pub struct Scenario {
    pub seed: u64,
    /// The vehicle that actually flies.
    pub truth_vehicle: Vehicle,
    pub sensors: Sensors,
    pub pad_s: f64,
    pub fault: Option<Fault>,
    /// Ballistic coefficient the ground station believes, kg/m^2.
    pub beta_nominal: f64,
    /// Its assumed 1-sigma uncertainty as a fraction.
    pub beta_sigma_frac: f64,
    pub cusum: CusumConfig,
    /// Accelerometer noise inflation during boost.
    pub boost_sigma_scale: f64,
    /// Monitor is muted for this long after each phase transition. Declared, logged, visible.
    pub mute_after_transition_s: f64,
    /// A re-fire within this long of the previous one extends the open event instead of raising a new one.
    pub event_merge_s: f64,
    pub predict_hz: f64,
    pub keep_rows: bool,
}

impl Scenario {
    pub fn nominal(seed: u64) -> Self {
        let v = Vehicle::default();
        Scenario {
            seed,
            truth_vehicle: v,
            sensors: Sensors::default(),
            pad_s: 2.0,
            fault: None,
            beta_nominal: v.beta_coast(),
            beta_sigma_frac: 0.10,
            cusum: CusumConfig::default(),
            boost_sigma_scale: 3.0,
            mute_after_transition_s: 0.3,
            event_merge_s: 3.0,
            predict_hz: 10.0,
            keep_rows: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub t: f64,
    pub phase: Phase,
    pub truth_h: f64,
    pub truth_v: f64,
    pub accel: f64,
    pub baro: Option<f64>,
    pub est_h: f64,
    pub est_v: f64,
    pub sigma_h: f64,
    pub sigma_v: f64,
    pub innovation: Option<f64>,
    pub normalized_innovation: Option<f64>,
    pub cusum_high: f64,
    pub cusum_low: f64,
}

#[derive(Debug, Clone, Default)]
pub struct FlightLog {
    pub rows: Vec<Row>,
    pub predictions: Vec<ApogeePrediction>,
    pub events: Vec<MonitorEvent>,
    pub transitions: Vec<Transition>,
    pub truth_apogee_m: f64,
    pub truth_apogee_t: f64,
    pub nees_sum: f64,
    pub nees_n: u64,
    pub nis_sum: f64,
    pub nis_n: u64,
    pub sq_err_h: f64,
    pub sq_err_v: f64,
    pub diverged: bool,
}

impl FlightLog {
    pub fn burnout_t(&self) -> Option<f64> {
        self.transitions.iter().find(|t| t.to == Phase::Coast).map(|t| t.t)
    }
    /// First valid or suspect prediction made at or after `t`.
    pub fn prediction_at(&self, t: f64) -> Option<&ApogeePrediction> {
        self.predictions
            .iter()
            .find(|p| p.t_made >= t && !matches!(p.validity, Validity::NotApplicable(_)))
    }
}

impl Scenario {
    /// The analyzer configuration a ground station would use for this scenario.
    pub fn analyzer_config(&self) -> AnalyzerConfig {
        AnalyzerConfig {
            kf: KfConfig {
                accel_sigma: self.sensors.accel_sigma,
                baro_sigma: self.sensors.baro_sigma,
                extra_v_sigma: 0.05,
                site_alt_m: self.truth_vehicle.site_alt_m,
            },
            beta: self.beta_nominal,
            beta_sigma_frac: self.beta_sigma_frac,
            cusum: self.cusum,
            boost_sigma_scale: self.boost_sigma_scale,
            mute_after_transition_s: self.mute_after_transition_s,
            event_merge_s: self.event_merge_s,
            predict_hz: self.predict_hz,
            nominal_accel_dt: 1.0 / self.sensors.accel_hz as f64,
            max_gap_s: 0.25,
            gap_accel_sigma: 5.0,
        }
    }
}

pub fn run(sc: &Scenario) -> FlightLog {
    let mut sim = Sim::new(sc.truth_vehicle, sc.pad_s);
    let mut sensors = SensorSuite::new(sc.sensors, sc.fault, sc.seed);
    let mut an = FlightAnalyzer::new(sc.analyzer_config());
    let mut log = FlightLog::default();
    let mut pending_baro: Option<f64> = None;

    for _ in 0..(600.0 / TRUTH_DT) as u64 {
        let truth = sim.step();
        let s = sensors.sample(&truth);
        if let Some(z) = s.baro {
            pending_baro = Some(z);
        }
        let Some(f) = s.accel else { continue };
        let t = truth.t;

        if let Some(tr) = an.on_accel(t, f).transition {
            log.transitions.push(tr);
        }
        let (mut innov, mut norm) = (None, None);
        let baro = pending_baro.take();
        if let Some(z) = baro {
            if let Some(inn) = an.on_baro(t, z).innovation {
                innov = Some(inn.nu);
                norm = Some(inn.normalized());
            }
        }

        // Score the estimator only while the vehicle is flying. Touchdown is an impulse outside the model.
        if !matches!(truth.phase, crate::sim::TruthPhase::Pad | crate::sim::TruthPhase::Landed) {
            log.nees_sum += an.kf.nees(truth.h, truth.v);
            log.nees_n += 1;
            log.sq_err_h += (an.kf.x[0] - truth.h).powi(2);
            log.sq_err_v += (an.kf.x[1] - truth.v).powi(2);
        }

        if let Some(p) = an.predict_if_due(t) {
            log.predictions.push(p);
        }

        if sc.keep_rows {
            let (gp, gn) = an.cusum();
            log.rows.push(Row {
                t,
                phase: an.phase(),
                truth_h: truth.h,
                truth_v: truth.v,
                accel: f,
                baro,
                est_h: an.kf.x[0],
                est_v: an.kf.x[1],
                sigma_h: an.kf.p[0][0].sqrt(),
                sigma_v: an.kf.p[1][1].sqrt(),
                innovation: innov,
                normalized_innovation: norm,
                cusum_high: gp,
                cusum_low: gn,
            });
        }
        if sim.landed() {
            break;
        }
    }
    log.truth_apogee_m = sim.apogee_h;
    log.truth_apogee_t = sim.apogee_t;
    log.diverged = an.health() != KfHealth::Ok;
    log.nis_sum = an.nis_sum;
    log.nis_n = an.nis_n;
    log.events = an.events().to_vec();
    log
}

#[derive(Debug, Clone)]
pub struct McConfig {
    pub flights: u32,
    pub seed0: u64,
    /// True spread of Cd*A between flights, 1-sigma fraction.
    pub truth_cd_sigma_frac: f64,
    /// True spread of thrust between flights, 1-sigma fraction.
    pub truth_thrust_sigma_frac: f64,
    /// Spread the ground station assumes for the ballistic coefficient.
    pub assumed_beta_sigma_frac: f64,
    pub fault: Option<Fault>,
    pub sensors: Sensors,
    pub cusum: CusumConfig,
    /// Seconds after detected burnout at which predictions are scored.
    pub score_at_s: Vec<f64>,
}

impl Default for McConfig {
    fn default() -> Self {
        McConfig {
            flights: 200,
            seed0: 1,
            truth_cd_sigma_frac: 0.10,
            truth_thrust_sigma_frac: 0.03,
            assumed_beta_sigma_frac: 0.10,
            fault: None,
            sensors: Sensors::default(),
            cusum: CusumConfig::default(),
            score_at_s: vec![0.5, 2.0, 5.0],
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PredictionScore {
    pub after_burnout_s: f64,
    pub n: u32,
    pub median_abs_err_m: f64,
    pub p95_abs_err_m: f64,
    pub median_abs_err_pct: f64,
    pub mean_sigma_m: f64,
    /// Fraction of flights with truth inside mean +/- 1 sigma. Nominal 0.683.
    pub cover_1s: f64,
    /// Fraction inside +/- 2 sigma. Nominal 0.954.
    pub cover_2s: f64,
    /// Multiply reported sigma by this to make the 95th percentile of |z| equal 1.96.
    pub sigma_scale_for_95: f64,
    pub median_tta_err_s: f64,
}

#[derive(Debug, Clone, Default)]
pub struct McResult {
    pub flights: u32,
    pub diverged: u32,
    pub mean_nis: f64,
    pub mean_nees: f64,
    pub rmse_h_m: f64,
    pub rmse_v_mps: f64,
    pub mean_apogee_m: f64,
    pub predictions: Vec<PredictionScore>,
    /// Flights with at least one monitor event.
    pub flights_with_event: u32,
    /// With a fault configured: flights where an event was raised at or after fault start.
    pub detected: u32,
    /// Flights where an event was raised before the fault started (false alarms).
    pub early_events: u32,
    pub median_delay_s: f64,
    pub p95_delay_s: f64,
    /// Median shift of the predicted apogee error caused by the fault, scored 2 s after fault start. NaN without a fault.
    pub median_abs_pred_err_after_fault_m: f64,
}

fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = ((v.len() as f64 - 1.0) * q).round() as usize;
    v[i]
}

pub fn monte_carlo(mc: &McConfig) -> McResult {
    let mut out = McResult {
        flights: mc.flights,
        ..Default::default()
    };
    let mut errs: Vec<Vec<f64>> = vec![vec![]; mc.score_at_s.len()];
    let mut zs: Vec<Vec<f64>> = vec![vec![]; mc.score_at_s.len()];
    let mut sig: Vec<Vec<f64>> = vec![vec![]; mc.score_at_s.len()];
    let mut pct: Vec<Vec<f64>> = vec![vec![]; mc.score_at_s.len()];
    let mut tta: Vec<Vec<f64>> = vec![vec![]; mc.score_at_s.len()];
    let (mut nis_s, mut nis_n, mut nees_s, mut nees_n, mut eh, mut ev) = (0.0, 0u64, 0.0, 0u64, 0.0, 0.0);
    let mut delays = vec![];
    let mut fault_errs = vec![];
    let mut apogees = 0.0;
    for i in 0..mc.flights {
        let seed = mc.seed0 + i as u64;
        let mut draw = Rng::new(seed ^ 0xA5A5_5A5A_DEAD_BEEF);
        let nominal = Vehicle::default();
        let truth = Vehicle {
            cd_a_m2: nominal.cd_a_m2 * (1.0 + mc.truth_cd_sigma_frac * draw.normal()).max(0.3),
            thrust_n: nominal.thrust_n * (1.0 + mc.truth_thrust_sigma_frac * draw.normal()).max(0.5),
            ..nominal
        };
        let sc = Scenario {
            truth_vehicle: truth,
            sensors: mc.sensors,
            fault: mc.fault,
            beta_sigma_frac: mc.assumed_beta_sigma_frac,
            cusum: mc.cusum,
            ..Scenario::nominal(seed)
        };
        let log = run(&sc);
        if log.diverged {
            out.diverged += 1;
        }
        apogees += log.truth_apogee_m;
        nis_s += log.nis_sum;
        nis_n += log.nis_n;
        nees_s += log.nees_sum;
        nees_n += log.nees_n;
        eh += log.sq_err_h;
        ev += log.sq_err_v;
        if let Some(tb) = log.burnout_t() {
            for (k, dt) in mc.score_at_s.iter().enumerate() {
                if let Some(p) = log.prediction_at(tb + dt) {
                    let e = p.apogee_m - log.truth_apogee_m;
                    errs[k].push(e.abs());
                    pct[k].push(100.0 * e.abs() / log.truth_apogee_m);
                    zs[k].push((e / p.apogee_sigma_m).abs());
                    sig[k].push(p.apogee_sigma_m);
                    tta[k].push(((p.t_made + p.time_to_apogee_s) - log.truth_apogee_t).abs());
                }
            }
        }
        if !log.events.is_empty() {
            out.flights_with_event += 1;
        }
        if let Some(f) = mc.fault {
            if log.events.iter().any(|e| e.t_detect < f.start_s) {
                out.early_events += 1;
            }
            if let Some(e) = log.events.iter().find(|e| e.t_detect >= f.start_s) {
                out.detected += 1;
                delays.push(e.t_detect - f.start_s);
            }
            if let Some(p) = log.prediction_at(f.start_s + 2.0) {
                fault_errs.push((p.apogee_m - log.truth_apogee_m).abs());
            }
        }
    }
    out.mean_nis = nis_s / nis_n.max(1) as f64;
    out.mean_nees = nees_s / nees_n.max(1) as f64;
    out.rmse_h_m = (eh / nees_n.max(1) as f64).sqrt();
    out.rmse_v_mps = (ev / nees_n.max(1) as f64).sqrt();
    out.mean_apogee_m = apogees / mc.flights.max(1) as f64;
    for k in 0..mc.score_at_s.len() {
        let n = zs[k].len();
        let c1 = zs[k].iter().filter(|z| **z <= 1.0).count() as f64 / n.max(1) as f64;
        let c2 = zs[k].iter().filter(|z| **z <= 2.0).count() as f64 / n.max(1) as f64;
        out.predictions.push(PredictionScore {
            after_burnout_s: mc.score_at_s[k],
            n: n as u32,
            median_abs_err_m: quantile(&mut errs[k], 0.5),
            p95_abs_err_m: quantile(&mut errs[k], 0.95),
            median_abs_err_pct: quantile(&mut pct[k], 0.5),
            mean_sigma_m: sig[k].iter().sum::<f64>() / n.max(1) as f64,
            cover_1s: c1,
            cover_2s: c2,
            sigma_scale_for_95: quantile(&mut zs[k], 0.95) / 1.96,
            median_tta_err_s: quantile(&mut tta[k], 0.5),
        });
    }
    out.median_delay_s = quantile(&mut delays, 0.5);
    out.p95_delay_s = quantile(&mut delays, 0.95);
    out.median_abs_pred_err_after_fault_m = quantile(&mut fault_errs, 0.5);
    out
}

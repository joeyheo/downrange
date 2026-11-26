//! Streaming form of the rocket analysis chain: estimator, phase detection,
//! apogee prediction, innovation monitor.
//!
//! Feed it accelerometer and barometer samples in the order they were recorded,
//! each with its own timestamp. It never reads a clock. The same sequence of
//! samples always produces the same outputs, which is what makes live analysis
//! and replayed analysis identical.
//!
//! The Monte Carlo harness in `pipeline` and the live daemon both run this code.
//! The acceptance tests therefore test what flies.

use crate::kf::{Innovation, KfConfig, KfHealth, VerticalKf};
use crate::monitor::{candidates, Claim, Cusum, CusumConfig, MonitorEvent, DETECTOR_ID};
use crate::phase::{Phase, PhaseConfig, PhaseFsm, Transition};
use crate::predict::{predict_apogee, ApogeePrediction, Validity};

#[derive(Debug, Clone, Copy)]
pub struct AnalyzerConfig {
    pub kf: KfConfig,
    /// Ballistic coefficient the ground station believes, kg/m^2, and its 1-sigma fraction.
    pub beta: f64,
    pub beta_sigma_frac: f64,
    pub cusum: CusumConfig,
    /// Accelerometer noise inflation during boost.
    pub boost_sigma_scale: f64,
    /// The monitor is muted this long after a phase transition or a data gap.
    pub mute_after_transition_s: f64,
    /// A detector re-fire within this long extends the open event.
    pub event_merge_s: f64,
    pub predict_hz: f64,
    /// Accelerometer period assumed for the very first sample.
    pub nominal_accel_dt: f64,
    /// A spacing between accelerometer samples above this is a data gap.
    pub max_gap_s: f64,
    /// Unknown acceleration assumed across a data gap, 1-sigma, m/s^2.
    pub gap_accel_sigma: f64,
}

#[derive(Debug, Default)]
pub struct AccelOut {
    pub transition: Option<Transition>,
    /// The sample was not newer than the previous one and was ignored.
    pub ignored: bool,
    /// The sample followed a data gap.
    pub gap: bool,
}

#[derive(Debug, Default)]
pub struct BaroOut {
    pub innovation: Option<Innovation>,
    /// The monitor looked at this sample (it was not muted).
    pub monitored: bool,
    /// Index into `events()` of an event that was created or extended by this sample.
    pub event_changed: Option<usize>,
    pub event_is_new: bool,
}

pub struct FlightAnalyzer {
    pub cfg: AnalyzerConfig,
    pub kf: VerticalKf,
    fsm: PhaseFsm,
    cusum: Cusum,
    events: Vec<MonitorEvent>,
    t_accel: Option<f64>,
    t_predict_check: f64,
    mute_until: f64,
    window: Vec<(f64, f64, f64)>,
    pub nis_sum: f64,
    pub nis_n: u64,
    pub gaps: u64,
}

impl FlightAnalyzer {
    pub fn new(cfg: AnalyzerConfig) -> Self {
        FlightAnalyzer {
            cfg,
            kf: VerticalKf::new(cfg.kf, 0.5, 0.05),
            fsm: PhaseFsm::new(PhaseConfig::default()),
            cusum: Cusum::new(cfg.cusum),
            events: Vec::new(),
            t_accel: None,
            t_predict_check: f64::NEG_INFINITY,
            mute_until: 0.0,
            window: Vec::new(),
            nis_sum: 0.0,
            nis_n: 0,
            gaps: 0,
        }
    }

    pub fn phase(&self) -> Phase {
        self.fsm.phase
    }

    pub fn events(&self) -> &[MonitorEvent] {
        &self.events
    }

    /// (high side, low side) CUSUM statistics.
    pub fn cusum(&self) -> (f64, f64) {
        self.cusum.statistics()
    }

    pub fn health(&self) -> KfHealth {
        self.kf.health
    }

    /// One accelerometer sample: specific force along the up axis at time `t` seconds.
    pub fn on_accel(&mut self, t: f64, f: f64) -> AccelOut {
        let mut out = AccelOut::default();
        if !t.is_finite() || !f.is_finite() {
            out.ignored = true;
            return out;
        }
        let dt = match self.t_accel {
            None => self.cfg.nominal_accel_dt,
            Some(prev) if t > prev => t - prev,
            Some(_) => {
                out.ignored = true;
                return out;
            }
        };
        self.t_accel = Some(t);
        if let Some(tr) = self.fsm.step(t, f, self.kf.x[1]) {
            self.mute(t);
            out.transition = Some(tr);
        }
        let scale = if self.fsm.phase == Phase::Boost {
            self.cfg.boost_sigma_scale
        } else {
            1.0
        };
        self.kf.predict(f, dt, scale);
        if dt > self.cfg.max_gap_s {
            // Nothing is known about the acceleration during the gap. Say so in the covariance
            // and keep the monitor quiet until the filter has seen fresh data.
            out.gap = true;
            self.gaps += 1;
            if !matches!(self.fsm.phase, Phase::Pad | Phase::Landed) {
                self.kf.add_velocity_variance((self.cfg.gap_accel_sigma * dt).powi(2), dt);
            }
            self.mute(t);
        }
        out
    }

    fn mute(&mut self, t: f64) {
        self.mute_until = t + self.cfg.mute_after_transition_s;
        self.cusum.reset(t);
        self.window.clear();
    }

    /// One barometric altitude sample (metres above the pad) at time `t` seconds.
    pub fn on_baro(&mut self, t: f64, z: f64) -> BaroOut {
        let mut out = BaroOut::default();
        if !t.is_finite() || !z.is_finite() || self.t_accel.is_none() {
            return out;
        }
        let inn = self.kf.update_baro(z);
        out.innovation = Some(inn);
        // Mute near the ground in descent: touchdown is an impulse the model does not contain.
        let near_ground = self.fsm.phase == Phase::Descent && self.kf.x[0] < 10.0;
        if t < self.mute_until || near_ground || self.fsm.phase == Phase::Landed {
            return out;
        }
        out.monitored = true;
        self.nis_sum += inn.nis();
        self.nis_n += 1;
        let (gp, gn) = self.cusum.statistics();
        if gp == 0.0 && gn == 0.0 {
            self.window.clear();
        }
        self.window.push((t, inn.nu, inn.normalized()));
        let Some(d) = self.cusum.step(t, inn.normalized()) else { return out };
        let merge = self.cfg.event_merge_s;
        if let Some(e) = self.events.last_mut().filter(|e| d.side == e.side && d.t_detect - e.t_last <= merge) {
            e.t_last = d.t_detect;
            e.refires += 1;
            out.event_changed = Some(self.events.len() - 1);
        } else {
            let w: Vec<_> = self.window.iter().filter(|x| x.0 >= d.t_onset).collect();
            let n = w.len().max(1) as f64;
            self.events.push(MonitorEvent {
                detector: DETECTOR_ID,
                claim: Claim::Anomaly,
                side: d.side,
                t_onset: d.t_onset,
                t_detect: d.t_detect,
                t_last: d.t_detect,
                refires: 0,
                statistic: d.statistic,
                threshold: self.cfg.cusum.h,
                slack: self.cfg.cusum.k,
                mean_normalized_innovation: w.iter().map(|x| x.2).sum::<f64>() / n,
                mean_innovation_m: w.iter().map(|x| x.1).sum::<f64>() / n,
                samples: w.len() as u32,
                channels: ["baro.alt", "imu.az"],
                estimator: VerticalKf::ID,
                phase_at_detect: self.fsm.phase.name(),
                candidates: candidates(d.side),
            });
            out.event_changed = Some(self.events.len() - 1);
            out.event_is_new = true;
        }
        self.window.clear();
        out
    }

    /// True while a monitor event is open at time `t`: the detector fired within the merge window.
    pub fn event_open(&self, t: f64) -> bool {
        self.events.last().is_some_and(|e| t - e.t_last <= self.cfg.event_merge_s)
    }

    /// Call after each sample. Returns a prediction when one is due: in coast,
    /// each time `t` crosses a multiple of `1 / predict_hz`.
    pub fn predict_if_due(&mut self, t: f64) -> Option<ApogeePrediction> {
        let slot = |x: f64| (x * self.cfg.predict_hz + 1e-6).floor();
        let due = slot(t) > slot(self.t_predict_check);
        self.t_predict_check = t;
        if !due || self.fsm.phase != Phase::Coast {
            return None;
        }
        let c = &self.cfg;
        let mut p = predict_apogee(t, self.kf.x, self.kf.p, c.beta, c.beta * c.beta_sigma_frac, c.kf.site_alt_m, 0.01);
        if self.kf.health != KfHealth::Ok {
            p.validity = Validity::NotApplicable("estimator diverged");
        } else if !self.events.is_empty() && p.validity == Validity::Valid {
            p.validity = Validity::Suspect("innovation monitor raised an anomaly on the inputs");
        }
        Some(p)
    }
}

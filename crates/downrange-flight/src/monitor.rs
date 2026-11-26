//! Innovation monitor: a two-sided CUSUM on the normalized barometer innovation.
//!
//! If the filter model matches reality, normalized innovations are white with
//! zero mean and unit variance. A persistent mean shift says the accelerometer-
//! driven prediction and the barometer disagree. It does not say which is wrong.
//!
//! Threshold choice. Siegmund's approximation for the one-sided in-control
//! average run length with slack k and threshold h is
//!   ARL0 ~ (exp(2k(h + 1.166)) - 2k(h + 1.166) - 1) / (2 k^2).
//! With k = 0.5: h = 5 gives about 940 samples. At 50 Hz that is a false alarm
//! every 19 s per side. h = 12 gives about 1e6 samples. The default is h = 12.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Barometer reads higher than the prediction.
    High,
    /// Barometer reads lower than the prediction.
    Low,
}

#[derive(Debug, Clone, Copy)]
pub struct CusumConfig {
    /// Slack per sample, in sigmas. Shifts smaller than this are ignored.
    pub k: f64,
    /// Decision threshold, in sigmas.
    pub h: f64,
}

impl Default for CusumConfig {
    fn default() -> Self {
        CusumConfig { k: 0.5, h: 12.0 }
    }
}

impl CusumConfig {
    /// Siegmund approximation of the one-sided in-control average run length, in samples.
    pub fn arl0_one_sided(&self) -> f64 {
        let b = 2.0 * self.k * (self.h + 1.166);
        (b.exp() - b - 1.0) / (2.0 * self.k * self.k)
    }
}

#[derive(Debug, Clone)]
pub struct Cusum {
    pub cfg: CusumConfig,
    gp: f64,
    gn: f64,
    /// Time each side last sat at zero: the change-point estimate.
    zero_p: f64,
    zero_n: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct Detection {
    pub side: Side,
    pub statistic: f64,
    /// Estimated time the shift began (last time the statistic was zero).
    pub t_onset: f64,
    pub t_detect: f64,
}

impl Cusum {
    pub fn new(cfg: CusumConfig) -> Self {
        Cusum {
            cfg,
            gp: 0.0,
            gn: 0.0,
            zero_p: 0.0,
            zero_n: 0.0,
        }
    }

    pub fn reset(&mut self, t: f64) {
        self.gp = 0.0;
        self.gn = 0.0;
        self.zero_p = t;
        self.zero_n = t;
    }

    pub fn statistics(&self) -> (f64, f64) {
        (self.gp, self.gn)
    }

    /// Feed one normalized innovation. After a detection both sides reset.
    pub fn step(&mut self, t: f64, r: f64) -> Option<Detection> {
        if !r.is_finite() {
            return None;
        }
        self.gp = (self.gp + r - self.cfg.k).max(0.0);
        self.gn = (self.gn - r - self.cfg.k).max(0.0);
        if self.gp == 0.0 {
            self.zero_p = t;
        }
        if self.gn == 0.0 {
            self.zero_n = t;
        }
        let det = if self.gp > self.cfg.h {
            Some(Detection {
                side: Side::High,
                statistic: self.gp,
                t_onset: self.zero_p,
                t_detect: t,
            })
        } else if self.gn > self.cfg.h {
            Some(Detection {
                side: Side::Low,
                statistic: self.gn,
                t_onset: self.zero_n,
                t_detect: t,
            })
        } else {
            None
        };
        if det.is_some() {
            self.reset(t);
        }
        det
    }
}

/// What the monitor is entitled to say. Detection is not isolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// "These signals are inconsistent with the model." No cause identified.
    Anomaly,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub hypothesis: &'static str,
    /// What an engineer could check to support or rule out this hypothesis.
    pub check: &'static str,
}

#[derive(Debug, Clone)]
pub struct MonitorEvent {
    pub detector: &'static str,
    pub claim: Claim,
    pub side: Side,
    pub t_onset: f64,
    pub t_detect: f64,
    /// Last time the detector re-fired while this event was open.
    pub t_last: f64,
    /// Times the detector re-fired after the first detection. The condition is
    /// reported once and kept open, not raised again on every re-fire.
    pub refires: u32,
    pub statistic: f64,
    pub threshold: f64,
    pub slack: f64,
    /// Mean normalized innovation between onset and detection.
    pub mean_normalized_innovation: f64,
    /// Mean raw innovation (m) between onset and detection.
    pub mean_innovation_m: f64,
    pub samples: u32,
    pub channels: [&'static str; 2],
    pub estimator: &'static str,
    pub phase_at_detect: &'static str,
    pub candidates: Vec<Candidate>,
}

pub const DETECTOR_ID: &str = "baro-innovation-cusum/0.1";

/// Candidate explanations for a persistent baro-vs-inertial disagreement.
/// Listed, not ranked: with two sensors the data cannot rank them.
pub fn candidates(side: Side) -> Vec<Candidate> {
    let (acc, baro) = match side {
        Side::High => (
            "accelerometer reads low (negative bias or scale below 1)",
            "barometer reads high (pressure drop at the port, sensor drift)",
        ),
        Side::Low => (
            "accelerometer reads high (positive bias or scale above 1)",
            "barometer reads low (pressure rise at the port, sensor drift)",
        ),
    };
    vec![
        Candidate {
            hypothesis: acc,
            check: "compare with a second accelerometer or with GPS velocity",
        },
        Candidate {
            hypothesis: baro,
            check: "compare with GPS altitude or a second barometer",
        },
        Candidate {
            hypothesis: "vehicle axis is tilted away from vertical",
            check: "inspect attitude; a tilt of theta scales vertical acceleration by cos(theta)",
        },
        Candidate {
            hypothesis: "timestamps of the two sensors are misaligned",
            check: "inspect the clock-fit residual and packet latency",
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    #[test]
    fn detects_a_shift_near_the_theoretical_delay() {
        // Mean shift of 1.5 sigma with k = 0.5: expected delay ~ h / (delta - k) = 12 samples.
        let mut delays = vec![];
        for seed in 0..200 {
            let mut rng = Rng::new(seed);
            let mut c = Cusum::new(CusumConfig::default());
            for i in 0..2000 {
                let r = rng.normal() + if i >= 500 { 1.5 } else { 0.0 };
                if let Some(d) = c.step(i as f64, r) {
                    assert_eq!(d.side, Side::High);
                    assert!(i >= 500, "false alarm at {i} (seed {seed})");
                    delays.push((i - 500) as f64);
                    // Change-point estimate lands close to the true onset.
                    assert!((d.t_onset - 500.0).abs() < 40.0, "onset {}", d.t_onset);
                    break;
                }
            }
        }
        assert_eq!(delays.len(), 200);
        let mean = delays.iter().sum::<f64>() / 200.0;
        assert!(mean > 9.0 && mean < 17.0, "mean delay {mean}");
    }

    #[test]
    fn false_alarm_rate_matches_design() {
        // 400 runs of 3000 white samples (one 60 s flight at 50 Hz each).
        // Two-sided ARL0 ~ 5e5 samples predicts ~0.6% of runs alarm. Allow up to 2%.
        let mut alarms = 0;
        for seed in 1000..1400 {
            let mut rng = Rng::new(seed);
            let mut c = Cusum::new(CusumConfig::default());
            if (0..3000).any(|i| c.step(i as f64, rng.normal()).is_some()) {
                alarms += 1;
            }
        }
        assert!(alarms <= 8, "{alarms} of 400 clean runs alarmed");
    }

    #[test]
    fn h_of_five_would_alarm_constantly() {
        // The Phase I report suggested h ~ 5. This documents why that was rejected.
        let c5 = CusumConfig { k: 0.5, h: 5.0 };
        assert!(c5.arl0_one_sided() < 1000.0);
        assert!(CusumConfig::default().arl0_one_sided() > 5e5);
        let mut alarms = 0;
        for seed in 0..100 {
            let mut rng = Rng::new(seed);
            let mut c = Cusum::new(c5);
            if (0..3000).any(|i| c.step(i as f64, rng.normal()).is_some()) {
                alarms += 1;
            }
        }
        assert!(alarms > 90, "only {alarms} of 100");
    }

    #[test]
    fn low_side_and_nan_handling() {
        let mut c = Cusum::new(CusumConfig { k: 0.5, h: 4.0 });
        assert!(c.step(0.0, f64::NAN).is_none());
        let det = (0..10).find_map(|i| c.step(i as f64, -2.0));
        assert_eq!(det.unwrap().side, Side::Low);
        assert_eq!(c.statistics(), (0.0, 0.0));
    }
}

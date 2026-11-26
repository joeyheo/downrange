//! Adapter between the daemon's analysis boundary and the rocket module in `downrange-flight`.
//!
//! Mission file:
//! ```toml
//! [analysis]
//! module = "rocket-vertical"
//! [analysis.inputs]
//! accel = "imu.az"      # specific force along the thrust axis, m/s^2
//! baro  = "baro.alt"    # barometric altitude above the pad, m
//! [analysis.params]
//! beta = 880.0          # ballistic coefficient in coast, kg/m^2 (required)
//! ```

use downrange_core::analysis::{AnalysisInfo, Candidate, EventRec, PredictionRec, SeriesInfo, SeriesRole, TransitionRec, Validity};
use downrange_core::schema::{AnalysisSpec, Mission};
use downrange_core::ChannelId;
use downrange_flight::analyzer::{AnalyzerConfig, FlightAnalyzer};
use downrange_flight::kf::{KfConfig, VerticalKf};
use downrange_flight::monitor::{CusumConfig, MonitorEvent, Side};
use downrange_flight::phase::Phase;
use downrange_flight::predict::{self, ApogeePrediction};

use crate::analysis::{Analyzer, Out, Tap};

pub const MODULE: &str = "rocket-vertical";

const S_ALT: u16 = 0;
const S_ALT_SIGMA: u16 = 1;
const S_VEL: u16 = 2;
const S_VEL_SIGMA: u16 = 3;
const S_INNOVATION: u16 = 4;
const S_CUSUM_HIGH: u16 = 5;
const S_CUSUM_LOW: u16 = 6;

/// Seconds on the ground after landing before the analyzer re-arms for another flight.
const REARM_S: f64 = 3.0;
/// A prediction older than this should not be shown as current.
const PREDICTION_LIFE_US: i64 = 500_000;
/// Open events are re-published at most this often while the detector keeps firing.
const EVENT_UPDATE_US: i64 = 500_000;

pub struct RocketVertical {
    cfg: AnalyzerConfig,
    an: FlightAnalyzer,
    accel: ChannelId,
    baro: ChannelId,
    accel_name: String,
    baro_name: String,
    /// Events from earlier flights in this session, already published.
    events_before: u64,
    last_event_publish_us: i64,
    landed_since: Option<f64>,
    flights: u32,
}

impl RocketVertical {
    pub fn from_spec(spec: &AnalysisSpec, mission: &Mission) -> Result<Self, String> {
        let input = |role: &str| {
            spec.inputs
                .get(role)
                .copied()
                .ok_or_else(|| format!("analysis module '{MODULE}' needs analysis.inputs.{role}"))
        };
        let (accel, baro) = (input("accel")?, input("baro")?);
        const KNOWN: [&str; 8] = [
            "beta",
            "beta_sigma_frac",
            "accel_sigma",
            "baro_sigma",
            "site_alt_m",
            "cusum_k",
            "cusum_h",
            "accel_rate_hz",
        ];
        if let Some(k) = spec.params.keys().find(|k| !KNOWN.contains(&k.as_str())) {
            return Err(format!(
                "analysis.params.{k} is not a parameter of '{MODULE}' (known: {})",
                KNOWN.join(", ")
            ));
        }
        let p = |k: &str, default: f64| spec.params.get(k).copied().unwrap_or(default);
        let beta = *spec
            .params
            .get("beta")
            .ok_or_else(|| format!("analysis module '{MODULE}' needs analysis.params.beta (ballistic coefficient, kg/m^2)"))?;
        let cfg = AnalyzerConfig {
            kf: KfConfig {
                accel_sigma: p("accel_sigma", 0.15),
                baro_sigma: p("baro_sigma", 0.8),
                extra_v_sigma: 0.05,
                site_alt_m: p("site_alt_m", 0.0),
            },
            beta,
            beta_sigma_frac: p("beta_sigma_frac", 0.10),
            cusum: CusumConfig {
                k: p("cusum_k", 0.5),
                h: p("cusum_h", 12.0),
            },
            boost_sigma_scale: 3.0,
            mute_after_transition_s: 0.3,
            event_merge_s: 3.0,
            predict_hz: 10.0,
            nominal_accel_dt: 1.0 / p("accel_rate_hz", 100.0),
            max_gap_s: 0.25,
            gap_accel_sigma: 5.0,
        };
        let positive = [
            ("beta", cfg.beta),
            ("accel_sigma", cfg.kf.accel_sigma),
            ("baro_sigma", cfg.kf.baro_sigma),
            ("cusum_h", cfg.cusum.h),
            ("accel_rate_hz", p("accel_rate_hz", 100.0)),
        ];
        if let Some((k, v)) = positive.iter().find(|(_, v)| *v <= 0.0) {
            return Err(format!("analysis.params.{k} = {v} must be positive"));
        }
        let name = |ch: ChannelId| mission.channels[ch.0 as usize].name.clone();
        Ok(RocketVertical {
            cfg,
            an: FlightAnalyzer::new(cfg),
            accel,
            baro,
            accel_name: name(accel),
            baro_name: name(baro),
            events_before: 0,
            last_event_publish_us: i64::MIN,
            landed_since: None,
            flights: 0,
        })
    }

    fn event_rec(&self, index: usize, e: &MonitorEvent) -> EventRec {
        let us = |s: f64| (s * 1e6).round() as i64;
        let direction = match e.side {
            Side::High => "higher",
            Side::Low => "lower",
        };
        EventRec {
            id: self.events_before + index as u64,
            revision: 0,
            detector: e.detector.into(),
            claim: "anomaly".into(),
            summary: format!(
                "{} reads {direction} than the estimate driven by {}. The two are inconsistent. Cause not isolated.",
                self.baro_name, self.accel_name
            ),
            t_onset_us: us(e.t_onset),
            t_detect_us: us(e.t_detect),
            t_last_us: us(e.t_last),
            refires: e.refires,
            statistic: e.statistic,
            threshold: e.threshold,
            rule: format!(
                "two-sided CUSUM on normalized innovation, slack {} sigma, threshold {} sigma",
                e.slack, e.threshold
            ),
            mean_residual: e.mean_innovation_m,
            residual_unit: "m".into(),
            mean_residual_sigmas: e.mean_normalized_innovation,
            samples: e.samples,
            channels: vec![self.baro_name.clone(), self.accel_name.clone()],
            estimator: e.estimator.into(),
            context: format!("flight phase: {}", e.phase_at_detect),
            candidates: e
                .candidates
                .iter()
                .map(|c| Candidate {
                    hypothesis: c.hypothesis.into(),
                    check: c.check.into(),
                })
                .collect(),
        }
    }

    fn prediction_rec(&self, p: &ApogeePrediction) -> PredictionRec {
        let (validity, reason) = match p.validity {
            predict::Validity::Valid => (Validity::Valid, String::new()),
            predict::Validity::Suspect(why) => (Validity::Suspect, why.to_string()),
            predict::Validity::NotApplicable(why) => (Validity::NotApplicable, why.to_string()),
        };
        let t_made_us = (p.t_made * 1e6).round() as i64;
        PredictionRec {
            seq: 0,
            t_made_us,
            quantity: "apogee_altitude".into(),
            unit: "m".into(),
            value: p.apogee_m,
            sigma: p.apogee_sigma_m,
            eta_s: p.time_to_apogee_s,
            eta_sigma_s: p.time_to_apogee_sigma_s,
            validity,
            reason,
            model: predict::MODEL_ID.into(),
            estimator: VerticalKf::ID.into(),
            method: format!("unscented transform, {} trajectories", p.evaluations),
            stale_after_us: t_made_us + PREDICTION_LIFE_US,
        }
    }
}

impl Analyzer for RocketVertical {
    fn info(&self) -> AnalysisInfo {
        AnalysisInfo {
            module: MODULE.into(),
            components: vec![
                VerticalKf::ID.into(),
                predict::MODEL_ID.into(),
                downrange_flight::monitor::DETECTOR_ID.into(),
                "phase-fsm/0.1".into(),
            ],
            assumptions: vec![
                "Vertical flight: the accelerometer axis stays aligned with the local vertical.".into(),
                "Barometric altitude is unbiased. A constant barometer bias cannot be seen.".into(),
                "Predictions assume no thrust, no wind, ISA atmosphere, and the configured ballistic coefficient.".into(),
                "Two sensors can show a disagreement. They cannot show which one is wrong.".into(),
                "Monitor thresholds were set for a 100 Hz accelerometer and a 50 Hz barometer. At 1 kHz, about 1 clean simulated flight in 9 raises a false event.".into(),
            ],
        }
    }

    fn series(&self) -> Vec<SeriesInfo> {
        let s = |id: u16, name: &str, unit: &str, role: SeriesRole, of: Option<&String>, producer: &str| SeriesInfo {
            id,
            name: name.into(),
            unit: unit.into(),
            role,
            of: of.cloned(),
            producer: producer.into(),
        };
        let kf = VerticalKf::ID;
        let det = downrange_flight::monitor::DETECTOR_ID;
        vec![
            s(S_ALT, "est.alt", "m", SeriesRole::Estimate, Some(&self.baro_name), kf),
            s(S_ALT_SIGMA, "est.alt_sigma", "m", SeriesRole::Sigma, Some(&self.baro_name), kf),
            s(S_VEL, "est.vel", "m/s", SeriesRole::Estimate, None, kf),
            s(S_VEL_SIGMA, "est.vel_sigma", "m/s", SeriesRole::Sigma, None, kf),
            s(
                S_INNOVATION,
                "mon.baro_innovation",
                "sigma",
                SeriesRole::Residual,
                Some(&self.baro_name),
                kf,
            ),
            s(S_CUSUM_HIGH, "mon.cusum_high", "sigma", SeriesRole::Statistic, None, det),
            s(S_CUSUM_LOW, "mon.cusum_low", "sigma", SeriesRole::Statistic, None, det),
        ]
    }

    fn on_sample(&mut self, s: &Tap, out: &mut Out) {
        let t = s.t_us as f64 * 1e-6;
        if s.channel == self.accel {
            let r = self.an.on_accel(t, s.value);
            if r.ignored {
                return;
            }
            if let Some(tr) = r.transition {
                out.transitions.push(TransitionRec {
                    seq: 0,
                    t_us: s.t_us,
                    from: tr.from.name().into(),
                    to: tr.to.name().into(),
                    evidence: tr.evidence,
                });
            }
            let kf = &self.an.kf;
            out.series.push((S_ALT, s.t_us, kf.x[0]));
            out.series.push((S_ALT_SIGMA, s.t_us, kf.p[0][0].max(0.0).sqrt()));
            out.series.push((S_VEL, s.t_us, kf.x[1]));
            out.series.push((S_VEL_SIGMA, s.t_us, kf.p[1][1].max(0.0).sqrt()));
            // After landing, wait, then start fresh for the next flight. Earlier events stay published.
            if self.an.phase() == Phase::Landed {
                let since = *self.landed_since.get_or_insert(t);
                if t - since >= REARM_S {
                    self.events_before += self.an.events().len() as u64;
                    self.an = FlightAnalyzer::new(self.cfg);
                    self.landed_since = None;
                    self.flights += 1;
                    out.transitions.push(TransitionRec {
                        seq: 0,
                        t_us: s.t_us,
                        from: "landed".into(),
                        to: "pad".into(),
                        evidence: format!("{REARM_S} s on the ground; analysis re-armed for flight {}", self.flights + 1),
                    });
                }
            }
        } else if s.channel == self.baro {
            let r = self.an.on_baro(t, s.value);
            if let Some(inn) = r.innovation {
                out.series.push((S_INNOVATION, s.t_us, inn.normalized()));
                let (hi, lo) = self.an.cusum();
                out.series.push((S_CUSUM_HIGH, s.t_us, hi));
                out.series.push((S_CUSUM_LOW, s.t_us, lo));
            }
            if let Some(i) = r.event_changed {
                if r.event_is_new || s.t_us - self.last_event_publish_us >= EVENT_UPDATE_US {
                    self.last_event_publish_us = s.t_us;
                    out.events.push(self.event_rec(i, &self.an.events()[i]));
                }
            }
        } else {
            return;
        }
        if let Some(p) = self.an.predict_if_due(t) {
            out.predictions.push(self.prediction_rec(&p));
        }
    }
}

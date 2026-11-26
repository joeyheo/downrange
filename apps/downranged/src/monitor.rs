//! Model-based monitoring from a system definition (`downrange_core::system`).
//!
//! Each check compares one channel with what a model says it should read, in the operating mode
//! the model is valid for, using only inputs that are fresh. It runs on the analysis thread,
//! behind the same bounded queue as every other analysis module, and is stepped by samples and
//! their vehicle time alone. A replay gives the same events.
//!
//! Detection and isolation are kept apart. Detection: a statistic crossed its threshold for long
//! enough. Isolation: which explanations are still consistent with every other check that reads
//! the same channels. A sensor is cleared as a suspect only when another check that reads it is
//! being evaluated and is quiet. What is left is reported as a list. With more than one entry
//! the event says the cause is ambiguous, because it is.

use std::collections::BTreeMap;
use std::sync::Arc;

use downrange_core::analysis::{AnalysisInfo, Candidate, EventRec, SeriesInfo, SeriesRole};
use downrange_core::schema::Mission;
use downrange_core::system::{Bound, BoundExpr, Input, Method};

use crate::analysis::{Analyzer, Out, Tap};

pub const MODULE: &str = "system-checks";
/// `EventRec::detector` for an event from check `id`.
pub fn detector(id: &str) -> String {
    format!("check:{id}")
}

#[derive(Default)]
struct State {
    /// Samples in a row agreeing that the state should change.
    run: u32,
    active: bool,
    event_id: u64,
    onset_us: i64,
    detect_us: i64,
    last_emit_us: i64,
    cusum: (f64, f64),
    /// Frozen: the value last seen to change, and when.
    reference: Option<(i64, f64)>,
    /// Missing: when the channel last arrived. None until something has.
    last_seen_us: Option<i64>,
    /// When this check last ran with usable inputs and found nothing.
    quiet_us: Option<i64>,
    /// Sum of residuals and count since onset, for the mean.
    sum: f64,
    n: u32,
    suspects: Vec<String>,
    pub evaluated: u64,
    pub gated: u64,
}

pub struct SystemMonitor {
    bound: Arc<Bound>,
    names: Vec<String>,
    units: Vec<String>,
    /// Newest (time, value) of every watched channel.
    latest: BTreeMap<u16, (i64, f64)>,
    states: Vec<State>,
    /// First sample time seen on any watched channel.
    start_us: Option<i64>,
    next_event: u64,
    /// Checks to run when a sample of this channel arrives.
    by_observed: BTreeMap<u16, Vec<usize>>,
}

impl SystemMonitor {
    pub fn new(bound: Arc<Bound>, mission: &Mission) -> Self {
        let mut by_observed: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
        for (i, c) in bound.checks.iter().enumerate() {
            by_observed.entry(c.observed.0).or_default().push(i);
        }
        SystemMonitor {
            names: mission.channels.iter().map(|c| c.name.clone()).collect(),
            units: mission.channels.iter().map(|c| c.unit.clone()).collect(),
            latest: BTreeMap::new(),
            states: bound.checks.iter().map(|_| State::default()).collect(),
            start_us: None,
            next_event: 0,
            by_observed,
            bound,
        }
    }

    /// Evaluate an expression at time `t_us`. None if an input has not arrived or is too old.
    fn eval(&self, e: &BoundExpr, t_us: i64, max_age_us: i64) -> Option<f64> {
        let mut vars = [0.0f64; 32];
        if e.inputs.len() > vars.len() {
            return None;
        }
        for (slot, input) in vars.iter_mut().zip(&e.inputs) {
            *slot = match input {
                Input::Constant(c) => *c,
                Input::Channel(ch) => {
                    let (t, v) = *self.latest.get(&ch.0)?;
                    if t_us - t > max_age_us || !v.is_finite() {
                        return None;
                    }
                    v
                }
            };
        }
        Some(e.expr.eval(&vars[..e.inputs.len()]))
    }

    /// Channels check `i` reads: the one under test first, then its model's inputs.
    fn reads(&self, i: usize) -> Vec<u16> {
        let c = &self.bound.checks[i];
        let mut out = vec![c.observed.0];
        for ch in c.expected.iter().flat_map(|e| e.channels()) {
            if !out.contains(&ch.0) {
                out.push(ch.0);
            }
        }
        out
    }

    /// Isolation: the explanations for check `i` firing that the other checks do not rule out.
    fn candidates(&self, i: usize, t_us: i64) -> Vec<Candidate> {
        let c = &self.bound.checks[i];
        let mut out = Vec::new();
        if matches!(c.def.method, Method::Residual | Method::Cusum) {
            for ch in self.reads(i) {
                let name = &self.names[ch as usize];
                let others: Vec<usize> = (0..self.bound.checks.len())
                    .filter(|j| {
                        *j != i && matches!(self.bound.checks[*j].def.method, Method::Residual | Method::Cusum) && self.reads(*j).contains(&ch)
                    })
                    .collect();
                // Cleared only by a check that is running now and finds this channel consistent.
                let cleared = others
                    .iter()
                    .find(|j| !self.states[**j].active && self.states[**j].quiet_us.is_some_and(|q| t_us - q < 2_000_000));
                if cleared.is_some() {
                    continue;
                }
                let agreeing: Vec<&str> = others
                    .iter()
                    .filter(|j| self.states[**j].active)
                    .map(|j| self.bound.checks[*j].def.id.as_str())
                    .collect();
                let owners = Bound::owners(&self.bound.def, name);
                let who = if owners.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", owners.join(", "))
                };
                out.push(Candidate {
                    hypothesis: format!(
                        "the measurement {name}{who} is wrong{}",
                        if agreeing.is_empty() {
                            String::new()
                        } else {
                            format!(". Check {} also disagrees with it", agreeing.join(", "))
                        }
                    ),
                    check: if others.is_empty() {
                        "no other check reads this channel: compare it with an independent measurement".into()
                    } else {
                        "compare it with an independent measurement".into()
                    },
                });
            }
            out.push(Candidate {
                hypothesis: format!(
                    "component {} no longer behaves as its model says ({})",
                    c.def.component, c.def.description
                ),
                check: "inspect the component, or re-identify the model's parameters from a known-good run".into(),
            });
            out.push(Candidate {
                hypothesis: "the model or its parameters were wrong for this operating point from the start".into(),
                check: "check whether the same residual appears in earlier runs".into(),
            });
        } else {
            out.push(Candidate {
                hypothesis: format!("the sensor or its link stopped updating ({})", c.def.component),
                check: "check the sensor's power, wiring and the packet that carries it".into(),
            });
            if c.def.method == Method::Frozen {
                out.push(Candidate {
                    hypothesis: "the quantity really is constant to within the sensor's resolution".into(),
                    check: "compare with another measurement of the same quantity".into(),
                });
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(&mut self, i: usize, t_us: i64, statistic: f64, observed: f64, expected: Option<f64>, opened: bool, out: &mut Out) {
        let c = &self.bound.checks[i];
        let unit = &self.units[c.observed.0 as usize];
        let obs_name = &self.names[c.observed.0 as usize];
        let candidates = self.candidates(i, t_us);
        let suspects: Vec<String> = candidates.iter().map(|k| k.hypothesis.clone()).collect();
        let st = &self.states[i];
        // Say something only when there is something new: it opened, the suspects changed, or a second has passed.
        if !opened && suspects == st.suspects && t_us - st.last_emit_us < 1_000_000 {
            return;
        }
        let sigma = (c.def.sigma_measurement.powi(2) + c.def.sigma_model.powi(2)).sqrt();
        let (summary, rule) = match c.def.method {
            Method::Residual => (
                format!(
                    "{obs_name} reads {observed:.3} {unit}, the model expects {:.3} {unit}",
                    expected.unwrap_or(f64::NAN)
                ),
                format!(
                    "|observed - expected| / sigma above {} for {} samples, sigma = {sigma:.4} {unit}",
                    c.def.threshold, c.def.persist
                ),
            ),
            Method::Cusum => (
                format!(
                    "{obs_name} has run {} its model: reads {observed:.3} {unit}, expected {:.3} {unit}",
                    if st.cusum.0 >= st.cusum.1 { "above" } else { "below" },
                    expected.unwrap_or(f64::NAN)
                ),
                format!(
                    "two-sided CUSUM of the normalized residual, slack {} sigma, threshold {}",
                    c.def.slack, c.def.threshold
                ),
            ),
            Method::Frozen => (
                format!("{obs_name} has read {observed:.6} {unit} without changing for {statistic:.1} s"),
                format!(
                    "no change larger than {} within {} s while the mode applies",
                    c.def.min_change, c.def.window_s
                ),
            ),
            Method::Missing => (
                format!("{obs_name} has not arrived for {statistic:.1} s"),
                format!("no sample within {} s", c.def.window_s),
            ),
        };
        let verdict = match candidates.len() {
            1 => "One explanation fits.".to_string(),
            n => format!("Ambiguous: {n} explanations fit the measurements."),
        };
        let mean = if st.n > 0 { st.sum / st.n as f64 } else { 0.0 };
        out.events.push(EventRec {
            id: st.event_id,
            revision: 0,
            detector: detector(&c.def.id),
            claim: "anomaly".into(),
            summary: format!("{summary}. {verdict}"),
            t_onset_us: st.onset_us,
            t_detect_us: st.detect_us,
            t_last_us: t_us,
            refires: 0,
            statistic,
            threshold: if matches!(c.def.method, Method::Residual | Method::Cusum) {
                c.def.threshold
            } else {
                c.def.window_s
            },
            rule,
            mean_residual: mean,
            residual_unit: unit.clone(),
            mean_residual_sigmas: if sigma > 0.0 { mean / sigma } else { 0.0 },
            samples: st.n,
            channels: self.reads(i).iter().map(|ch| self.names[*ch as usize].clone()).collect(),
            estimator: format!("system {} rev {}", self.bound.def.system.id, self.bound.def.system.revision),
            context: format!(
                "check={}; components={}; mode={}; inputs fresh within {} s",
                c.def.id,
                c.components.join(","),
                c.def.when.as_deref().unwrap_or("always"),
                c.def.max_input_age_s
            ),
            candidates,
        });
        let st = &mut self.states[i];
        st.suspects = suspects;
        st.last_emit_us = t_us;
    }

    /// Step the open/closed state of check `i` with one verdict. Returns true if it just opened.
    fn step(&mut self, i: usize, t_us: i64, exceed: bool, clear: bool, residual: f64) -> bool {
        let persist = self.bound.checks[i].def.persist;
        let st = &mut self.states[i];
        st.evaluated += 1;
        if !st.active {
            if exceed {
                if st.run == 0 {
                    st.onset_us = t_us;
                    st.sum = 0.0;
                    st.n = 0;
                }
                st.run += 1;
                st.sum += residual;
                st.n += 1;
                if st.run >= persist {
                    st.active = true;
                    st.run = 0;
                    st.detect_us = t_us;
                    st.event_id = self.next_event;
                    self.next_event += 1;
                    st.suspects.clear();
                    return true;
                }
            } else {
                st.run = 0;
                st.quiet_us = Some(t_us);
            }
        } else {
            st.sum += residual;
            st.n = st.n.saturating_add(1);
            if clear {
                st.run += 1;
                if st.run >= persist {
                    st.active = false;
                    st.run = 0;
                    st.cusum = (0.0, 0.0);
                    st.quiet_us = Some(t_us);
                }
            } else {
                st.run = 0;
            }
        }
        false
    }

    /// Evaluations and mode-or-quality gatings per check, in definition order.
    pub fn counts(&self) -> Vec<(String, u64, u64)> {
        self.bound
            .checks
            .iter()
            .zip(&self.states)
            .map(|(c, s)| (c.def.id.clone(), s.evaluated, s.gated))
            .collect()
    }
}

impl Analyzer for SystemMonitor {
    fn info(&self) -> AnalysisInfo {
        let d = &self.bound.def;
        let mut assumptions: Vec<String> = self
            .bound
            .checks
            .iter()
            .map(|c| {
                format!(
                    "{}: {}. Evaluated when: {}",
                    c.def.id,
                    c.def.description,
                    c.def.when.as_deref().unwrap_or("always")
                )
            })
            .collect();
        assumptions.push("The models are static. They say nothing while the system is changing state, and the checks are not evaluated then.".into());
        assumptions.push("A check that fires shows a disagreement between measurements and a model. It does not show which is wrong.".into());
        AnalysisInfo {
            module: MODULE.into(),
            components: vec![
                format!("system {} rev {}", d.system.id, d.system.revision),
                "residual/0.1".into(),
                "cusum/0.1".into(),
                "frozen/0.1".into(),
                "missing/0.1".into(),
            ],
            assumptions,
        }
    }

    /// Two series per check: what the model expects (for residual and cusum), and the statistic.
    fn series(&self) -> Vec<SeriesInfo> {
        let mut out = Vec::new();
        for c in &self.bound.checks {
            let observed = &self.names[c.observed.0 as usize];
            let unit = &self.units[c.observed.0 as usize];
            let model = matches!(c.def.method, Method::Residual | Method::Cusum);
            out.push(SeriesInfo {
                id: out.len() as u16,
                name: format!("chk.{}.expected", c.def.id),
                unit: unit.clone(),
                role: SeriesRole::Estimate,
                of: model.then(|| observed.clone()),
                producer: format!("{}/0.1", format!("{:?}", c.def.method).to_lowercase()),
            });
            out.push(SeriesInfo {
                id: out.len() as u16,
                name: format!("chk.{}.stat", c.def.id),
                unit: if model { "sigma".into() } else { "s".into() },
                role: SeriesRole::Statistic,
                of: None,
                producer: format!("{}/0.1", format!("{:?}", c.def.method).to_lowercase()),
            });
        }
        out
    }

    fn on_sample(&mut self, s: &Tap, out: &mut Out) {
        let t = s.t_us;
        self.start_us.get_or_insert(t);
        if s.value.is_finite() {
            self.latest.insert(s.channel.0, (t, s.value));
        }
        // Missing: judged on every sample of anything, because the missing channel sends nothing to judge it by.
        for i in 0..self.bound.checks.len() {
            let c = &self.bound.checks[i];
            if c.def.method != Method::Missing {
                continue;
            }
            let window_us = (c.def.window_s * 1e6) as i64;
            if c.observed == s.channel && s.value.is_finite() {
                self.states[i].last_seen_us = Some(t);
            }
            let since = self.states[i].last_seen_us.or(self.start_us).unwrap_or(t);
            let gap_s = (t - since) as f64 * 1e-6;
            let missing = t - since > window_us;
            // One verdict per sample would count other channels' samples as persistence. Step once per state.
            if missing != self.states[i].active {
                self.states[i].run = self.bound.checks[i].def.persist.saturating_sub(1);
                if self.step(i, t, missing, !missing, 0.0) {
                    self.states[i].onset_us = since;
                }
            }
            if self.states[i].active {
                self.emit(i, t, gap_s, f64::NAN, None, self.states[i].detect_us == t, out);
            }
            out.series.push(((2 * i + 1) as u16, t, gap_s));
        }
        let Some(list) = self.by_observed.get(&s.channel.0).cloned() else {
            return;
        };
        for i in list {
            let c = self.bound.checks[i].clone();
            if c.def.method == Method::Missing {
                continue;
            }
            let max_age = (c.def.max_input_age_s * 1e6) as i64;
            // Data quality first: a sample that is not a number cannot be compared with anything.
            let usable = s.value.is_finite();
            let mode = match &c.when {
                None => Some(true),
                Some(w) => self.eval(w, t, max_age).map(|v| v != 0.0 && !v.is_nan()),
            };
            if !usable || mode != Some(true) {
                // Out of mode, or the mode cannot be known: forget partial evidence. An open event stays open.
                let st = &mut self.states[i];
                st.gated += 1;
                if !st.active {
                    st.run = 0;
                    st.cusum = (0.0, 0.0);
                }
                st.reference = None;
                st.quiet_us = None;
                continue;
            }
            match c.def.method {
                Method::Residual | Method::Cusum => {
                    let Some(expected) = c.expected.as_ref().and_then(|e| self.eval(e, t, max_age)).filter(|v| v.is_finite()) else {
                        self.states[i].gated += 1;
                        self.states[i].quiet_us = None;
                        continue;
                    };
                    let sigma = (c.def.sigma_measurement.powi(2) + c.def.sigma_model.powi(2)).sqrt();
                    let residual = s.value - expected;
                    let z = residual / sigma;
                    let stat = if c.def.method == Method::Cusum {
                        let st = &mut self.states[i];
                        st.cusum.0 = (st.cusum.0 + z - c.def.slack).max(0.0);
                        st.cusum.1 = (st.cusum.1 - z - c.def.slack).max(0.0);
                        st.cusum.0.max(st.cusum.1)
                    } else {
                        z.abs()
                    };
                    out.series.push(((2 * i) as u16, t, expected));
                    out.series
                        .push(((2 * i + 1) as u16, t, if c.def.method == Method::Cusum { stat } else { z }));
                    let opened = self.step(i, t, stat > c.def.threshold, stat < c.def.threshold - c.def.hysteresis, residual);
                    if self.states[i].active {
                        self.emit(i, t, stat, s.value, Some(expected), opened, out);
                    }
                }
                Method::Frozen => {
                    let st = &mut self.states[i];
                    let moved = st.reference.is_none_or(|(_, v)| (s.value - v).abs() > c.def.min_change);
                    if moved {
                        st.reference = Some((t, s.value));
                    }
                    let still_s = st.reference.map_or(0.0, |(t0, _)| (t - t0) as f64 * 1e-6);
                    out.series.push(((2 * i + 1) as u16, t, still_s));
                    let frozen = still_s > c.def.window_s;
                    if frozen != st.active {
                        st.run = c.def.persist.saturating_sub(1);
                    }
                    let onset = st.reference.map_or(t, |r| r.0);
                    let opened = self.step(i, t, frozen, !frozen, 0.0);
                    if opened {
                        self.states[i].onset_us = onset;
                    }
                    if self.states[i].active {
                        self.emit(i, t, still_s, s.value, None, opened, out);
                    }
                }
                Method::Missing => {}
            }
        }
    }
}

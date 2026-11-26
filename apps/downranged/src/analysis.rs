//! The analysis boundary: how an estimator, predictor or monitor plugs into the daemon.
//!
//! An [`Analyzer`] gets decoded samples for the channels it asked for, in the
//! order they were recorded, and writes typed outputs. It gets no clock, no
//! socket, no file and no way to call back into the daemon. That is what keeps
//! it reproducible and keeps it from blocking acquisition.
//!
//! This is the in-process tier, for small deterministic code. Slow or untrusted
//! analysis (learned models, plugins, language models) belongs in a separate
//! process that reads the client stream. See docs/adr/010-ai-isolation.md.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Mutex;

use downrange_core::analysis::{AnalysisInfo, AnalysisUpdate, EventRec, PredictionRec, SeriesInfo, TransitionRec};
use downrange_core::schema::{AnalysisSpec, Mission};
use downrange_core::store::ChannelStore;
use downrange_core::{ChannelId, Digest};

use crate::Stats;

/// One decoded sample handed to an analysis module.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tap {
    pub channel: ChannelId,
    /// Time on the aligned mission axis, microseconds.
    pub t_us: i64,
    pub value: f64,
    pub quality: u8,
}

/// Outputs of one `on_sample` call. Cleared by the engine before each call.
#[derive(Default)]
pub struct Out {
    /// (series id, time, value) for estimated series.
    pub series: Vec<(u16, i64, f64)>,
    pub predictions: Vec<PredictionRec>,
    /// New events, or new revisions of open events (same `id`).
    pub events: Vec<EventRec>,
    pub transitions: Vec<TransitionRec>,
}

pub trait Analyzer: Send {
    fn info(&self) -> AnalysisInfo;
    /// Estimated series this module writes. Ids must be 0..n in order.
    fn series(&self) -> Vec<SeriesInfo>;
    fn on_sample(&mut self, sample: &Tap, out: &mut Out);
}

/// Builds the module a mission asks for. New modules are registered here.
pub fn build(spec: &AnalysisSpec, mission: &Mission) -> Result<Box<dyn Analyzer>, String> {
    match spec.module.as_str() {
        crate::rocket::MODULE => Ok(Box::new(crate::rocket::RocketVertical::from_spec(spec, mission)?)),
        crate::plugin::MODULE => {
            let name = spec.plugin.as_deref().unwrap_or("");
            let command = crate::plugin::command_for(name).ok_or(format!(
                "this mission uses the plug-in '{name}', and no program was given for it. Start with --plugin {name}=<command>"
            ))?;
            Ok(Box::new(crate::plugin::External::start(spec, mission, &command)?))
        }
        other => Err(format!(
            "unknown analysis module '{other}' (available: {}, {})",
            crate::rocket::MODULE,
            crate::plugin::MODULE
        )),
    }
}

/// Module name and component versions the mission's analysis section resolves to in this build,
/// for example "rocket-vertical: vertical-kf/0.1, ...". Empty when the mission has no analysis
/// section or it does not build. Written into recordings so a later build can tell whether its
/// analysis results are comparable with the ones produced live.
pub fn model_versions(mission: &Mission) -> String {
    mission
        .analysis
        .as_ref()
        .and_then(|spec| {
            // A plug-in is not started just to read its version.
            if spec.module == crate::plugin::MODULE {
                return Some(format!("{}: plug-in {}", crate::plugin::MODULE, spec.plugin.as_deref().unwrap_or("")));
            }
            let i = build(spec, mission).ok()?.info();
            Some(format!("{}: {}", i.module, i.components.join(", ")))
        })
        .or_else(|| {
            let s = mission.system.as_ref().filter(|s| !s.checks.is_empty())?;
            Some(format!(
                "{}: system {} rev {}",
                crate::monitor::MODULE,
                s.def.system.id,
                s.def.system.revision
            ))
        })
        .unwrap_or_default()
}

/// How many predictions the daemon keeps for late-joining clients.
const PREDICTIONS_KEPT: usize = 4096;
/// Monitor events kept. The oldest go first. Phase transitions are few and are all kept.
pub const EVENTS_KEPT: usize = 4096;
/// Samples kept per estimated series.
const SERIES_CAPACITY: usize = 1 << 17;

/// Everything analysis has produced, shared with client threads.
pub struct AnalysisState {
    pub info: Option<AnalysisInfo>,
    pub series_info: Vec<SeriesInfo>,
    pub series: ChannelStore,
    pub predictions: VecDeque<PredictionRec>,
    pub next_prediction_seq: u64,
    pub events: Vec<EventRec>,
    /// Incremented on every event creation or update. Clients remember the last value they saw.
    pub event_revision: u64,
    pub transitions: Vec<TransitionRec>,
    pub digest: Digest,
}

impl AnalysisState {
    pub fn new(analyzer: Option<&dyn Analyzer>) -> Self {
        let series_info = analyzer.map(|a| a.series()).unwrap_or_default();
        AnalysisState {
            info: analyzer.map(|a| a.info()),
            series: ChannelStore::new(series_info.len(), SERIES_CAPACITY),
            series_info,
            predictions: VecDeque::new(),
            next_prediction_seq: 0,
            events: Vec::new(),
            event_revision: 0,
            transitions: Vec::new(),
            digest: Digest::default(),
        }
    }

    /// What a client that has seen up to the given cursors still needs.
    pub fn update_since(&self, prediction_seq: u64, event_revision: u64, transition_seq: u64) -> AnalysisUpdate {
        AnalysisUpdate {
            predictions: self.predictions.iter().filter(|p| p.seq >= prediction_seq).cloned().collect(),
            events: self.events.iter().filter(|e| e.revision > event_revision).cloned().collect(),
            transitions: self.transitions.iter().filter(|t| t.seq >= transition_seq).cloned().collect(),
        }
    }

    fn apply(&mut self, out: &mut Out) {
        for (id, t, v) in out.series.drain(..) {
            if (id as usize) < self.series.channels() {
                let ring = self.series.ring_mut(ChannelId(id));
                if ring.latest_time().is_none_or(|last| t >= last) {
                    ring.push(t, v, 0);
                    self.digest.sample(ChannelId(id), t, v, 0);
                }
            }
        }
        for mut p in out.predictions.drain(..) {
            p.seq = self.next_prediction_seq;
            self.next_prediction_seq += 1;
            self.digest.sample(ChannelId(u16::MAX), p.t_made_us, p.value, p.validity as u8);
            self.digest.sample(ChannelId(u16::MAX - 1), p.t_made_us, p.sigma, 0);
            if self.predictions.len() == PREDICTIONS_KEPT {
                self.predictions.pop_front();
            }
            self.predictions.push_back(p);
        }
        for mut e in out.events.drain(..) {
            self.event_revision += 1;
            e.revision = self.event_revision;
            self.digest.sample(ChannelId(u16::MAX - 2), e.t_last_us, e.statistic, 0);
            match self.events.iter_mut().find(|x| x.id == e.id) {
                Some(slot) => *slot = e,
                None => {
                    // Bounded: a detector that fires all day must not grow this without limit.
                    if self.events.len() >= EVENTS_KEPT {
                        self.events.remove(0);
                    }
                    self.events.push(e)
                }
            }
        }
        for mut t in out.transitions.drain(..) {
            t.seq = self.transitions.len() as u64;
            self.digest.sample(ChannelId(u16::MAX - 3), t.t_us, t.seq as f64, 0);
            self.transitions.push(t);
        }
    }
}

/// Runs an analyzer and contains its failures.
pub struct Engine {
    analyzer: Option<Box<dyn Analyzer>>,
    out: Out,
    /// Time inside each `on_sample` call. Timing only; it never feeds back into results.
    exec: downrange_core::hist::Histogram,
}

impl Engine {
    pub fn new(analyzer: Option<Box<dyn Analyzer>>) -> Self {
        Engine {
            analyzer,
            out: Out::default(),
            exec: downrange_core::hist::Histogram::new(),
        }
    }

    /// Copy the per-call timing percentiles into the daemon's counters.
    pub fn publish_timing(&self, stats: &Stats) {
        stats.ana_exec_p50_ns.store(self.exec.percentile(0.50), Relaxed);
        stats.ana_exec_p95_ns.store(self.exec.percentile(0.95), Relaxed);
        stats.ana_exec_p99_ns.store(self.exec.percentile(0.99), Relaxed);
        stats.ana_exec_max_ns.store(self.exec.max(), Relaxed);
    }

    pub fn active(&self) -> bool {
        self.analyzer.is_some()
    }

    /// Feed samples in order. A panic inside the module is caught: the module is
    /// dropped, analysis is marked failed, and the caller carries on.
    pub fn feed(&mut self, samples: &[Tap], state: &Mutex<AnalysisState>, stats: &Stats) {
        let Some(analyzer) = self.analyzer.as_mut() else { return };
        if samples.is_empty() {
            return;
        }
        let out = &mut self.out;
        let exec = &mut self.exec;
        let ok = catch_unwind(AssertUnwindSafe(|| {
            for s in samples {
                let t = std::time::Instant::now();
                analyzer.on_sample(s, out);
                exec.record(t.elapsed().as_nanos() as u64);
            }
        }))
        .is_ok();
        if !ok {
            self.analyzer = None;
            self.out = Out::default();
            crate::mark_ana_failed(stats);
            crate::log(
                "error",
                "analysis_failed",
                serde_json::json!({ "detail": "analysis module panicked and was stopped; telemetry acquisition and recording are unaffected" }),
            );
            return;
        }
        stats.ana_samples.fetch_add(samples.len() as u64, Relaxed);
        if out.series.is_empty() && out.predictions.is_empty() && out.events.is_empty() && out.transitions.is_empty() {
            return;
        }
        let mut st = state.lock().unwrap();
        st.apply(out);
        stats.ana_events.store(st.events.len() as u64, Relaxed);
        stats.ana_predictions.store(st.next_prediction_seq, Relaxed);
        stats.ana_digest.store(st.digest.0, Relaxed);
    }
}

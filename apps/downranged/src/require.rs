//! Requirements evaluation: each `[[requirement]]` of a system definition against one recording.
//!
//!   downranged evaluate flight.mcap [--system file.toml] [--out results.json]
//!
//! Four outcomes, and the difference between them is the point:
//!   PASS           the data was there and met the requirement
//!   FAIL           the data was there and did not
//!   INCONCLUSIVE   there was not enough usable data to say
//!   NOT_EVALUATED  the situation the requirement is about never arose in this run
//!
//! Missing data never produces a PASS.

use downrange_core::store::{ChannelRing, ChannelStore};
use downrange_core::system::{bind_expr, BoundExpr, Input, RequirementKind};
use downrange_core::ChannelId;
use serde::Serialize;

use crate::report::ReportData;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Pass,
    Fail,
    Inconclusive,
    NotEvaluated,
}

#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    /// The telemetry interval looked at, seconds of vehicle time.
    pub window_s: [f64; 2],
    pub channels: Vec<String>,
    /// Samples that counted: finite, inside the window, taken while the mode applied.
    pub samples_used: u64,
    /// Samples set aside because they were not numbers.
    pub samples_invalid: u64,
    pub violations: u64,
    /// The first sample that broke the requirement: time in seconds, and value.
    pub first_violation: Option<[f64; 2]>,
    /// Extremes of the samples used.
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Diagnostic events this result rests on.
    pub event_ids: Vec<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReqResult {
    pub id: String,
    pub version: u32,
    pub kind: String,
    pub component: Option<String>,
    pub text: String,
    pub outcome: Outcome,
    /// One sentence saying why, with numbers.
    pub reason: String,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize)]
pub struct Verification {
    pub system_id: String,
    pub system_revision: String,
    pub mission: String,
    pub software: String,
    pub recording_frames: u64,
    pub recording_truncated: bool,
    /// True if samples had aged out of memory before evaluation: results then cover what was kept.
    pub history_incomplete: bool,
    pub analysis: String,
    pub results: Vec<ReqResult>,
}

/// The newest sample of `ring` at or before `t_us`.
fn value_at(ring: &ChannelRing, t_us: i64) -> Option<f64> {
    let i = ring.lower_bound(t_us.saturating_add(1));
    if i <= ring.first() {
        return None;
    }
    ring.get(i - 1).map(|s| s.1)
}

fn eval_at(e: &BoundExpr, store: &ChannelStore, t_us: i64) -> Option<f64> {
    let mut vars = Vec::with_capacity(e.inputs.len());
    for input in &e.inputs {
        vars.push(match input {
            Input::Constant(c) => *c,
            Input::Channel(ch) => value_at(store.ring(*ch), t_us).filter(|v| v.is_finite())?,
        });
    }
    Some(e.expr.eval(&vars))
}

fn truth(v: Option<f64>) -> Option<bool> {
    v.map(|x| x != 0.0 && !x.is_nan())
}

fn samples(ring: &ChannelRing, t0: i64, t1: i64) -> impl Iterator<Item = (i64, f64)> + '_ {
    let (from, to) = (ring.lower_bound(t0), ring.lower_bound(t1.saturating_add(1)));
    (from..to).filter_map(move |i| ring.get(i).map(|s| (s.0, s.1)))
}

pub fn evaluate(d: &ReportData) -> Result<Verification, String> {
    let m = &d.mission;
    let sys = m
        .system
        .as_ref()
        .ok_or("no system definition: give --system <file.toml>, or use a recording made with one")?;
    let ch = |name: &str| m.channel_by_name(name).expect("bound against this mission");
    let mut results = Vec::new();
    for r in &sys.def.requirements {
        let (w0, w1) = match r.window_s {
            Some(w) => ((w[0] * 1e6) as i64, (w[1] * 1e6) as i64),
            None => (d.t0_us, d.t1_us),
        };
        let when = r.when.as_ref().map(|t| bind_expr(t, m, &Default::default())).transpose()?;
        let mut ev = Evidence {
            window_s: [w0 as f64 * 1e-6, w1 as f64 * 1e-6],
            channels: [&r.channel, &r.reference].into_iter().flatten().cloned().collect(),
            samples_used: 0,
            samples_invalid: 0,
            violations: 0,
            first_violation: None,
            min: None,
            max: None,
            event_ids: Vec::new(),
        };
        // Walk the channel's samples in the window that are numbers and in mode, calling `bad`
        // on each to ask whether it breaks the requirement. Returns how many were out of mode.
        let scan = |ev: &mut Evidence, id: ChannelId, t0: i64, t1: i64, bad: &mut dyn FnMut(i64, f64) -> Option<bool>| -> u64 {
            let mut out_of_mode = 0;
            for (t, v) in samples(d.store.ring(id), t0, t1) {
                if !v.is_finite() {
                    ev.samples_invalid += 1;
                    continue;
                }
                if let Some(w) = &when {
                    match truth(eval_at(w, &d.store, t)) {
                        Some(true) => {}
                        _ => {
                            out_of_mode += 1;
                            continue;
                        }
                    }
                }
                let Some(is_bad) = bad(t, v) else { continue };
                ev.samples_used += 1;
                ev.min = Some(ev.min.map_or(v, |m: f64| m.min(v)));
                ev.max = Some(ev.max.map_or(v, |m: f64| m.max(v)));
                if is_bad {
                    ev.violations += 1;
                    ev.first_violation.get_or_insert([t as f64 * 1e-6, v]);
                }
            }
            out_of_mode
        };
        let unit = if r.unit.is_empty() { String::new() } else { format!(" {}", r.unit) };
        let judged = |ev: &Evidence, out_of_mode: u64, what: String| -> (Outcome, String) {
            if ev.samples_used == 0 {
                return if out_of_mode > 0 {
                    (
                        Outcome::NotEvaluated,
                        format!(
                            "the mode `{}` never applied in the window ({out_of_mode} samples outside it)",
                            r.when.as_deref().unwrap_or("")
                        ),
                    )
                } else if ev.samples_invalid > 0 {
                    (
                        Outcome::Inconclusive,
                        format!("all {} samples in the window were not numbers", ev.samples_invalid),
                    )
                } else {
                    (Outcome::Inconclusive, "no samples of the channel in the window".to_string())
                };
            }
            match ev.first_violation {
                Some([t, v]) => (
                    Outcome::Fail,
                    format!(
                        "{} of {} samples {what}. First at T+{t:.3} s: {v:.4}{unit}",
                        ev.violations, ev.samples_used
                    ),
                ),
                None => (
                    Outcome::Pass,
                    format!(
                        "{} samples, {:.4} to {:.4}{unit}, none {what}",
                        ev.samples_used,
                        ev.min.unwrap_or(f64::NAN),
                        ev.max.unwrap_or(f64::NAN)
                    ),
                ),
            }
        };
        let (outcome, reason) = match r.kind {
            RequirementKind::Within => {
                let (lo, hi) = (r.min.unwrap_or(f64::NEG_INFINITY), r.max.unwrap_or(f64::INFINITY));
                let skipped = scan(&mut ev, ch(r.channel.as_deref().unwrap()), w0, w1, &mut |_, v| Some(v < lo || v > hi));
                judged(&ev, skipped, format!("outside {lo} to {hi}"))
            }
            RequirementKind::Tracks => {
                let reference = d.store.ring(ch(r.reference.as_deref().unwrap()));
                let tol = r.tolerance.unwrap();
                // A sample with no reference value before it cannot be judged, and is not counted.
                let skipped = scan(&mut ev, ch(r.channel.as_deref().unwrap()), w0, w1, &mut |t, v| {
                    value_at(reference, t).filter(|x| x.is_finite()).map(|x| (v - x).abs() > tol)
                });
                judged(&ev, skipped, format!("more than {tol} from {}", r.reference.as_deref().unwrap()))
            }
            RequirementKind::StateObserved => {
                let want = r.value.unwrap();
                let mut seen_at = None;
                scan(&mut ev, ch(r.channel.as_deref().unwrap()), w0, w1, &mut |t, v| {
                    if v == want {
                        seen_at.get_or_insert(t);
                    }
                    Some(false)
                });
                match (seen_at, ev.samples_used) {
                    (Some(t), _) => (Outcome::Pass, format!("first observed at T+{:.3} s", t as f64 * 1e-6)),
                    (None, 0) => (Outcome::Inconclusive, "no usable samples of the channel in the window".into()),
                    (None, n) => (Outcome::Fail, format!("never equal to {want} in {n} samples")),
                }
            }
            RequirementKind::Coverage => {
                let max_gap = (r.max_gap_s.unwrap() * 1e6) as i64;
                let (mut last, mut worst, mut worst_at) = (w0, 0i64, w0);
                for (t, v) in samples(d.store.ring(ch(r.channel.as_deref().unwrap())), w0, w1) {
                    if !v.is_finite() {
                        ev.samples_invalid += 1;
                        continue;
                    }
                    ev.samples_used += 1;
                    if t - last > worst {
                        (worst, worst_at) = (t - last, last);
                    }
                    last = t;
                }
                if w1 - last > worst {
                    (worst, worst_at) = (w1 - last, last);
                }
                if worst > max_gap {
                    ev.violations = 1;
                    ev.first_violation = Some([worst_at as f64 * 1e-6, worst as f64 * 1e-6]);
                    // No data at all is the clearest failure of a requirement to have data.
                    (
                        Outcome::Fail,
                        format!(
                            "a gap of {:.3} s starting at T+{:.3} s ({} valid samples in the window)",
                            worst as f64 * 1e-6,
                            worst_at as f64 * 1e-6,
                            ev.samples_used
                        ),
                    )
                } else {
                    (
                        Outcome::Pass,
                        format!("{} valid samples, longest gap {:.3} s", ev.samples_used, worst as f64 * 1e-6),
                    )
                }
            }
            RequirementKind::Settles => {
                let trigger = bind_expr(r.trigger.as_deref().unwrap(), m, &Default::default())?;
                let id = ch(r.channel.as_deref().unwrap());
                // The trigger is looked for at the channel's own sample times: first false-to-true.
                let (mut before, mut t_trig) = (None, None);
                for (t, _) in samples(d.store.ring(id), w0, w1) {
                    let now = truth(eval_at(&trigger, &d.store, t));
                    if now == Some(true) && before == Some(false) {
                        t_trig = Some(t);
                        break;
                    }
                    if now.is_some() {
                        before = now;
                    }
                }
                let any = samples(d.store.ring(id), w0, w1).any(|s| s.1.is_finite());
                match t_trig {
                    // No data is not the same as "the situation never arose".
                    None if !any => (Outcome::Inconclusive, "no usable samples of the channel in the window".to_string()),
                    None => (
                        Outcome::NotEvaluated,
                        format!("`{}` never went from false to true in the window", r.trigger.as_deref().unwrap()),
                    ),
                    Some(t_trig) => {
                        let from = t_trig + (r.settle_s.unwrap() * 1e6) as i64;
                        let to = from + (r.hold_s.unwrap_or(1.0) * 1e6) as i64;
                        ev.window_s = [from as f64 * 1e-6, to as f64 * 1e-6];
                        let (target, tol) = (r.target.unwrap(), r.tolerance.unwrap());
                        let skipped = scan(&mut ev, id, from, to, &mut |_, v| Some((v - target).abs() > tol));
                        // The recording has to reach the end of the hold, or the hold was not seen.
                        if d.store.ring(id).latest_time().is_none_or(|last| last < to) {
                            (
                                Outcome::Inconclusive,
                                format!(
                                    "triggered at T+{:.3} s, but the data ends before the hold does at T+{:.3} s",
                                    t_trig as f64 * 1e-6,
                                    to as f64 * 1e-6
                                ),
                            )
                        } else {
                            let (o, why) = judged(&ev, skipped, format!("more than {tol} from {target}"));
                            (o, format!("triggered at T+{:.3} s. {why}", t_trig as f64 * 1e-6))
                        }
                    }
                }
            }
            RequirementKind::EventOccurs | RequirementKind::NoEvent => {
                let check = r.check.as_deref().unwrap();
                let detector = crate::monitor::detector(check);
                let index = sys.checks.iter().position(|c| c.def.id == check).expect("validated");
                // The statistic series has one sample per evaluation of the check.
                let stat = d.analysis.series.ring(ChannelId((2 * index + 1) as u16));
                let evaluations = samples(stat, w0, w1).count() as u64;
                ev.samples_used = evaluations;
                ev.channels = sys.checks[index]
                    .def
                    .expected
                    .iter()
                    .cloned()
                    .chain([sys.checks[index].def.observed.clone()])
                    .collect();
                ev.event_ids = d
                    .analysis
                    .events
                    .iter()
                    .filter(|e| e.detector == detector && e.t_detect_us <= w1 && e.t_last_us >= w0)
                    .map(|e| e.id)
                    .collect();
                let first = d.analysis.events.iter().find(|e| e.detector == detector && ev.event_ids.contains(&e.id));
                if d.analysis.info.is_none() {
                    (Outcome::Inconclusive, "the checks were not run on this recording".into())
                } else if evaluations == 0 {
                    (
                        Outcome::Inconclusive,
                        format!("check '{check}' was never evaluated in the window: its mode never applied or its inputs never arrived"),
                    )
                } else {
                    match (r.kind, first) {
                        (RequirementKind::NoEvent, None) => (
                            Outcome::Pass,
                            format!("check '{check}' was evaluated {evaluations} times and raised nothing"),
                        ),
                        (RequirementKind::NoEvent, Some(e)) => {
                            ev.violations = ev.event_ids.len() as u64;
                            ev.first_violation = Some([e.t_detect_us as f64 * 1e-6, e.statistic]);
                            (
                                Outcome::Fail,
                                format!("event {} at T+{:.3} s: {}", e.id, e.t_detect_us as f64 * 1e-6, e.summary),
                            )
                        }
                        (_, Some(e)) => (Outcome::Pass, format!("event {} at T+{:.3} s", e.id, e.t_detect_us as f64 * 1e-6)),
                        (_, None) => (
                            Outcome::Fail,
                            format!("check '{check}' was evaluated {evaluations} times and raised nothing"),
                        ),
                    }
                }
            }
        };
        results.push(ReqResult {
            id: r.id.clone(),
            version: r.version,
            kind: format!("{:?}", r.kind),
            component: r.component.clone(),
            text: r.text.clone(),
            outcome,
            reason,
            evidence: ev,
        });
    }
    Ok(Verification {
        system_id: sys.def.system.id.clone(),
        system_revision: sys.def.system.revision.clone(),
        mission: m.name.clone(),
        software: downrange_core::version::APP.to_string(),
        recording_frames: d.info.frames,
        recording_truncated: d.info.truncated,
        history_incomplete: d.health.store_evicted > 0,
        analysis: crate::analysis::model_versions(m),
        results,
    })
}

/// The human-readable summary: one line per requirement, then the counts.
pub fn summary(v: &Verification) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    let _ = writeln!(
        s,
        "Verification of system {} rev {} against mission {}",
        v.system_id, v.system_revision, v.mission
    );
    if v.recording_truncated {
        let _ = writeln!(s, "NOTE: the recording was cut off. Results cover what was saved.");
    }
    if v.history_incomplete {
        let _ = writeln!(
            s,
            "NOTE: the recording is longer than the mission's memory settings keep. Results cover the kept part only."
        );
    }
    for r in &v.results {
        let tag = match r.outcome {
            Outcome::Pass => "PASS         ",
            Outcome::Fail => "FAIL         ",
            Outcome::Inconclusive => "INCONCLUSIVE ",
            Outcome::NotEvaluated => "NOT EVALUATED",
        };
        let _ = writeln!(s, "{tag}  {}  {}\n               {}", r.id, r.text, r.reason);
    }
    let count = |o: Outcome| v.results.iter().filter(|r| r.outcome == o).count();
    let _ = writeln!(
        s,
        "{} pass, {} fail, {} inconclusive, {} not evaluated",
        count(Outcome::Pass),
        count(Outcome::Fail),
        count(Outcome::Inconclusive),
        count(Outcome::NotEvaluated)
    );
    s
}

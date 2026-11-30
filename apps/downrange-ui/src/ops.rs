//! Operations time: what T-0 is, the planned sequence of a run, the clocks on screen, and the
//! conditions that move the sequence along and tick procedure steps by themselves.
//!
//! Everything here is plain data and arithmetic on vehicle time, so it is tested without a
//! display. Vehicle time is the time stamped on the telemetry, in microseconds. While a replay
//! is paused no new telemetry arrives, so every clock that counts in vehicle time stops with it.

use serde::{Deserialize, Serialize};

/// How a console keeps time. In the layout file as `[time]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeConfig {
    /// T-0 on the vehicle clock, in seconds: when liftoff or ignition is planned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t0: Option<f64>,
    /// T-0 as a UTC time, "2026-06-24T15:17:16Z", for a countdown to a real launch. Used when
    /// `t0` is not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t0_utc: Option<String>,
    /// A condition such as "flight.state == BOOST". The first time it is true, that moment
    /// becomes T-0, whatever the plan said: the clocks then count from what really happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t0_when: Option<String>,
    /// The plan repeats every this many seconds of vehicle time, as a simulator or a cyclic
    /// test does. Each cycle is its own run with its own T-0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_s: Option<f64>,
    /// The launch site's time zone: a name for the clock ("MDT") and its offset from UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_utc_offset_h: Option<f64>,
}

/// One step of the planned sequence. In the layout file as `[[sequence]]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeqStep {
    pub name: String,
    /// Planned start, seconds from T-0. Negative before it.
    pub at: f64,
    /// Planned length. Without it the step lasts until the next one starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    /// What shows the step has really started, such as "prop.state == FIRE". Without it the
    /// step starts on time, by the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// A built-in hold: the T- clock stops during it while the L- clock keeps running.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
}

/// The clocks a console can show. In the layout file as `[[clock]]`, with `kind` one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockKind {
    /// Coordinated Universal Time from this computer's clock. The common time for everyone.
    Utc,
    /// This computer's local time.
    Local,
    /// Local time at the launch site or test facility, from `[time] site_utc_offset_h`.
    Site,
    /// Mission time: T- before T-0, T+ after. On a test stand, time from ignition.
    Met,
    /// L-: the real time left to the planned T-0, holds included.
    LTime,
    /// T-: L- less the built-in holds still ahead. It stops during a hold.
    TTime,
    /// The vehicle's own clock, as stamped on its telemetry.
    Vehicle,
    /// Countdown to the next step of the sequence, named.
    Next,
    /// Time since a named step started, such as "since ignition" (phase elapsed time).
    Since,
    /// Time in the current step, against its planned length. A dwell or soak timer.
    Dwell,
    /// Time since the last telemetry arrived. Large means the link is quiet.
    DataAge,
    /// Time since this console started showing this run.
    Run,
}

impl ClockKind {
    pub const ALL: [ClockKind; 12] = [
        ClockKind::Utc,
        ClockKind::Local,
        ClockKind::Site,
        ClockKind::Met,
        ClockKind::LTime,
        ClockKind::TTime,
        ClockKind::Vehicle,
        ClockKind::Next,
        ClockKind::Since,
        ClockKind::Dwell,
        ClockKind::DataAge,
        ClockKind::Run,
    ];

    /// Short label for a clock of this kind that has none of its own.
    pub fn label(self) -> &'static str {
        match self {
            ClockKind::Utc => "UTC",
            ClockKind::Local => "LOCAL",
            ClockKind::Site => "SITE",
            ClockKind::Met => "MISSION",
            ClockKind::LTime => "L-TIME",
            ClockKind::TTime => "T-TIME",
            ClockKind::Vehicle => "VEHICLE",
            ClockKind::Next => "NEXT",
            ClockKind::Since => "SINCE",
            ClockKind::Dwell => "IN STEP",
            ClockKind::DataAge => "DATA AGE",
            ClockKind::Run => "RUN",
        }
    }

    /// One line on what the clock is, for the window where clocks are added.
    pub fn about(self) -> &'static str {
        match self {
            ClockKind::Utc => "Coordinated Universal Time. What the whole team, the range and the logs agree on.",
            ClockKind::Local => "This computer's own time zone.",
            ClockKind::Site => "Local time at the site, from the console's [time] settings.",
            ClockKind::Met => "T- counting down to T-0, then T+ counting up. The clock most decisions are called on.",
            ClockKind::LTime => "Real time left to the planned T-0, holds included. Keeps running through holds.",
            ClockKind::TTime => "Countdown less the holds still ahead. Stops during a built-in hold.",
            ClockKind::Vehicle => "The vehicle's own clock, as stamped on its telemetry (spacecraft clock).",
            ClockKind::Next => "Countdown to the next step of the sequence.",
            ClockKind::Since => "Time since a named step began: since ignition, since apogee, since AOS.",
            ClockKind::Dwell => "Time in the current step, against its planned length. For soaks and plateaus.",
            ClockKind::DataAge => "Time since the last telemetry arrived. Grows when the link drops.",
            ClockKind::Run => "Time since this console started showing the run.",
        }
    }
}

/// A clock on the console. In the layout file as `[[clock]]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockSpec {
    pub kind: ClockKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// For "since": the step whose start it counts from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

impl ClockSpec {
    pub fn new(kind: ClockKind) -> Self {
        ClockSpec {
            kind,
            label: None,
            step: None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Conditions

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
enum Rhs {
    Number(f64),
    State(String),
}

/// "channel OP value", where the value is a number or a state name: "prop.state == FIRE",
/// "baro.alt > 100", "tvac.pressure <= 1e-5".
#[derive(Debug, Clone, PartialEq)]
pub struct Cond {
    pub channel: String,
    op: Op,
    rhs: Rhs,
}

impl Cond {
    pub fn parse(text: &str) -> Result<Cond, String> {
        for (sym, op) in [
            ("==", Op::Eq),
            ("!=", Op::Ne),
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("<", Op::Lt),
            (">", Op::Gt),
            ("=", Op::Eq),
        ] {
            if let Some((a, b)) = text.split_once(sym) {
                let (channel, value) = (a.trim(), b.trim());
                if channel.is_empty() || value.is_empty() {
                    break;
                }
                let rhs = value.parse::<f64>().map(Rhs::Number).unwrap_or_else(|_| Rhs::State(value.to_string()));
                if matches!(rhs, Rhs::State(_)) && !matches!(op, Op::Eq | Op::Ne) {
                    return Err(format!("'{text}': a state name can only be compared with == or !="));
                }
                return Ok(Cond {
                    channel: channel.to_string(),
                    op,
                    rhs,
                });
            }
        }
        Err(format!("'{text}': expected a channel, a comparison (== != < <= > >=) and a value"))
    }

    /// True or false from the channel's newest value and its state name, if it has one. None
    /// when the channel has no data yet.
    pub fn eval(&self, value: Option<f64>, state: Option<&str>) -> Option<bool> {
        let v = value?;
        Some(match (&self.rhs, self.op) {
            (Rhs::State(s), Op::Eq) => state.is_some_and(|x| x.eq_ignore_ascii_case(s)),
            (Rhs::State(s), Op::Ne) => !state.is_some_and(|x| x.eq_ignore_ascii_case(s)),
            (Rhs::State(_), _) => false,
            (Rhs::Number(n), op) => match op {
                Op::Eq => v == *n,
                Op::Ne => v != *n,
                Op::Lt => v < *n,
                Op::Le => v <= *n,
                Op::Gt => v > *n,
                Op::Ge => v >= *n,
            },
        })
    }
}

// ---------------------------------------------------------------------------------------------
// The plan at run time

/// Where a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Ahead,
    Active,
    Done,
}

/// The sequence and T-0 of the run on screen, with what has really happened so far.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub time: TimeConfig,
    pub steps: Vec<SeqStep>,
    conds: Vec<Option<Cond>>,
    t0_cond: Option<Cond>,
    /// Which cycle the actual times below belong to.
    cycle: i64,
    /// Vehicle time T-0 really happened, from `t0_when`.
    t0_actual: Option<i64>,
    /// Vehicle time each step really started.
    started: Vec<Option<i64>>,
    /// Whether each condition (T-0's last) may fire. After a repeating run starts over, a
    /// condition must be seen false once first, so a state left over from the last run does
    /// not start the new one.
    armed: Vec<bool>,
    /// Whether each step's condition has been seen false since the last step started. Only
    /// such a condition may move the sequence past a step that was missed, so a state that
    /// is simply still true (driving before and after a checkpoint) can't.
    fresh: Vec<bool>,
    /// Parse problems, to show once in the console.
    pub problems: Vec<String>,
}

const US: f64 = 1e6;

impl Plan {
    pub fn new(time: TimeConfig, mut steps: Vec<SeqStep>) -> Plan {
        steps.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut problems = Vec::new();
        let conds = steps
            .iter()
            .map(|s| {
                s.when
                    .as_deref()
                    .and_then(|w| Cond::parse(w).map_err(|e| problems.push(format!("sequence step '{}': {e}", s.name))).ok())
            })
            .collect();
        let t0_cond = time
            .t0_when
            .as_deref()
            .and_then(|w| Cond::parse(w).map_err(|e| problems.push(format!("[time] t0_when: {e}"))).ok());
        let n = steps.len();
        Plan {
            time,
            steps,
            conds,
            t0_cond,
            cycle: 0,
            t0_actual: None,
            started: vec![None; n],
            armed: vec![true; n + 1],
            fresh: vec![false; n],
            problems,
        }
    }

    /// Is there anything to count from?
    pub fn has_t0(&self) -> bool {
        self.time.t0.is_some() || self.time.t0_utc.is_some() || self.time.t0_when.is_some()
    }

    /// Earliest planned start, seconds from T-0: where a run begins.
    fn first_at(&self) -> f64 {
        self.steps.first().map_or(0.0, |s| s.at.min(0.0))
    }

    /// Which cycle of a repeating plan `now_us` falls in. 0 without a period.
    pub fn cycle_of(&self, now_us: i64) -> i64 {
        match (self.time.t0, self.time.period_s) {
            (Some(t0), Some(p)) if p > 0.0 => (((now_us as f64 / US) - (t0 + self.first_at())) / p).floor() as i64,
            _ => 0,
        }
    }

    /// Planned T-0 for the cycle `now_us` is in, as vehicle microseconds. None if T-0 is only
    /// known as a UTC time or only from a condition.
    pub fn t0_planned_us(&self, now_us: i64) -> Option<i64> {
        let t0 = self.time.t0?;
        let shift = self.time.period_s.map_or(0.0, |p| p * self.cycle_of(now_us).max(0) as f64);
        Some(((t0 + shift) * US) as i64)
    }

    /// T-0 for the run on screen: what really happened if known, else the plan.
    pub fn t0_us(&self, now_us: i64) -> Option<i64> {
        if self.cycle_of(now_us) == self.cycle {
            if let Some(a) = self.t0_actual {
                return Some(a);
            }
        }
        self.t0_planned_us(now_us)
    }

    /// Seconds from T-0: negative before it. None if this console has no T-0.
    pub fn met(&self, now_us: i64) -> Option<f64> {
        self.t0_us(now_us).map(|t0| (now_us - t0) as f64 / US)
    }

    /// Look at the newest values and move the run along: record T-0 and step starts the first
    /// time their conditions hold, at the time of the sample that showed it. `lookup` gives a
    /// channel's newest sample time, value and state name.
    pub fn update(&mut self, now_us: i64, lookup: impl Fn(&str) -> Option<(i64, f64, Option<String>)>) {
        let cycle = self.cycle_of(now_us);
        if cycle != self.cycle {
            self.cycle = cycle;
            self.t0_actual = None;
            self.started.iter_mut().for_each(|s| *s = None);
            self.armed.iter_mut().for_each(|a| *a = false);
            self.fresh.iter_mut().for_each(|f| *f = false);
        }
        let at = |c: &Cond| -> Option<i64> {
            let (t, v, s) = lookup(&c.channel)?;
            c.eval(Some(v), s.as_deref()).unwrap_or(false).then_some(t.min(now_us))
        };
        let check = |c: &Cond| at(c).is_some();
        // Arm every condition that is false now.
        let n = self.steps.len();
        for (i, c) in self.conds.iter().enumerate() {
            if c.as_ref().is_some_and(|c| !check(c)) {
                self.armed[i] = true;
                self.fresh[i] = true;
            }
        }
        if self.t0_cond.as_ref().is_some_and(|c| !check(c)) {
            self.armed[n] = true;
        }
        // Only inside this cycle's window, so a condition left true from the last run does
        // not start the next one early.
        let planned = self.t0_planned_us(now_us);
        let window_open = planned.is_none_or(|t0| now_us as f64 >= t0 as f64 + (self.first_at() - 1.0) * US);
        if self.t0_actual.is_none() && window_open {
            if let Some(c) = &self.t0_cond {
                if self.armed[n] {
                    if let Some(t) = at(c) {
                        self.t0_actual = Some(t);
                    }
                }
            }
        }
        let mut i = 0;
        while i < n {
            if self.started[i].is_some() {
                i += 1;
                continue;
            }
            // Steps start in order. The first one not started yet starts on time or on its
            // event. A state that lasts one packet can be missed, at 1 Hz or when a packet is
            // lost, so when a later step's event happens first (its condition turned true after
            // the last step started), every event-driven step before it is taken as passed at
            // that moment. Steps that go by time are never jumped over.
            let mut fired = None;
            if window_open {
                for j in i..n {
                    let Some(c) = &self.conds[j] else { break };
                    if self.armed[j] && (j == i || self.fresh[j]) {
                        if let Some(t) = at(c) {
                            fired = Some((j, t));
                            break;
                        }
                    }
                }
            }
            if let Some((j, t)) = fired {
                self.started[i..=j].iter_mut().for_each(|s| *s = Some(t));
                // Later conditions count as seen false since this step started only if they
                // are false now, in the sample that started it. Waiting for the next look
                // instead would miss a state that has gone by then, which happens when data
                // arrives faster than the screen is drawn.
                for k in j + 1..n {
                    self.fresh[k] = self.conds[k].as_ref().is_some_and(|c| !check(c));
                }
                i = j + 1;
                continue;
            }
            if self.conds[i].is_none() {
                if let Some(t) = self.planned_start_us(i, now_us) {
                    if now_us >= t {
                        self.started[i] = Some(t);
                        for k in i + 1..n {
                            self.fresh[k] = self.conds[k].as_ref().is_some_and(|c| !check(c));
                        }
                        i += 1;
                        continue;
                    }
                }
            }
            break;
        }
    }

    /// The run as it stood at `t_us`: what had started by then and nothing later. For a held
    /// display, so the sequence on screen agrees with the data on screen.
    pub fn as_of(&self, t_us: i64) -> Plan {
        let mut p = self.clone();
        if p.t0_actual.is_some_and(|t| t > t_us) {
            p.t0_actual = None;
        }
        for s in p.started.iter_mut() {
            if s.is_some_and(|t| t > t_us) {
                *s = None;
            }
        }
        p
    }

    /// Planned start of step `i` in vehicle microseconds, from the run's T-0.
    pub fn planned_start_us(&self, i: usize, now_us: i64) -> Option<i64> {
        let t0 = self.t0_us(now_us)?;
        Some(t0 + (self.steps.get(i)?.at * US) as i64)
    }

    /// Planned end of step `i`: its duration, or the next step's planned start.
    pub fn planned_end_us(&self, i: usize, now_us: i64) -> Option<i64> {
        let start = self.planned_start_us(i, now_us)?;
        match self.steps[i].duration_s {
            Some(d) => Some(start + (d * US) as i64),
            None => match self.steps.get(i + 1) {
                Some(_) => self.planned_start_us(i + 1, now_us),
                None => Some(start + (10.0 * US) as i64),
            },
        }
    }

    /// When step `i` really started, if it has.
    pub fn actual_start_us(&self, i: usize) -> Option<i64> {
        self.started.get(i).copied().flatten()
    }

    /// Has the step named `name` started in this run?
    pub fn step_started(&self, name: &str) -> Option<i64> {
        let i = self.steps.iter().position(|s| s.name.eq_ignore_ascii_case(name))?;
        self.actual_start_us(i)
    }

    pub fn status(&self, i: usize) -> StepStatus {
        match self.actual_start_us(i) {
            None => StepStatus::Ahead,
            Some(_) => {
                if self.started.get(i + 1).copied().flatten().is_some() {
                    StepStatus::Done
                } else {
                    StepStatus::Active
                }
            }
        }
    }

    /// The step under way: the last one that has started.
    pub fn current(&self) -> Option<usize> {
        (0..self.steps.len()).rev().find(|&i| self.actual_start_us(i).is_some())
    }

    /// The next step not yet started.
    pub fn next(&self) -> Option<usize> {
        (0..self.steps.len()).find(|&i| self.actual_start_us(i).is_none())
    }

    /// Seconds of built-in hold still ahead of `now_us`.
    pub fn holds_ahead_s(&self, now_us: i64) -> f64 {
        self.steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.hold)
            .filter_map(|(i, s)| {
                let start = self.planned_start_us(i, now_us)?;
                let len = s.duration_s.unwrap_or(0.0);
                let end = start + (len * US) as i64;
                if now_us <= start {
                    Some(len)
                } else if now_us < end {
                    Some((end - now_us) as f64 / US)
                } else {
                    None
                }
            })
            .sum()
    }
}

// ---------------------------------------------------------------------------------------------
// Formatting and wall-clock time

/// Seconds as "T-00:01:05" or "T+00:00:12", the way countdown clocks are read out.
pub fn fmt_met(s: f64) -> String {
    let sign = if s < 0.0 { '-' } else { '+' };
    format!("T{sign}{}", fmt_hms(s.abs().floor()))
}

/// "hh:mm:ss" for a duration in seconds. Days are shown as more hours.
pub fn fmt_hms(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Axis label for seconds from T-0: "T-30", "T+0", "T+120". Long runs use minutes.
pub fn fmt_axis(s: f64, span_s: f64) -> String {
    let sign = if s < -0.0005 { "-" } else { "+" };
    let a = s.abs();
    if span_s > 1200.0 {
        let m = a / 60.0;
        if m >= 120.0 {
            format!("T{sign}{:.0}h", m / 60.0)
        } else {
            format!("T{sign}{m:.0}m")
        }
    } else if a >= 1.0 || a == 0.0 {
        format!("T{sign}{a:.0}")
    } else {
        format!("T{sign}{a:.1}")
    }
}

/// Seconds since 1970 in UTC as "hh:mm:ss", and the day of the year, as range clocks show.
pub fn fmt_utc(unix_s: f64, offset_h: f64) -> (String, String) {
    let t = unix_s + offset_h * 3600.0;
    let days = (t / 86400.0).floor() as i64;
    let secs = t - days as f64 * 86400.0;
    let (y, m, d) = civil_from_days(days);
    let doy = days - days_from_civil(y, 1, 1) + 1;
    (fmt_hms(secs), format!("{y:04}-{m:02}-{d:02} day {doy:03}"))
}

/// Unix seconds of an ISO time "YYYY-MM-DDThh:mm:ss[.fff]Z".
pub fn parse_utc(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches('Z');
    let (date, time) = s.split_once(['T', ' '])?;
    let mut d = date.split('-').map(|x| x.parse::<i64>());
    let (y, m, dd) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let mut t = time.split(':');
    let (h, mi) = (t.next()?.parse::<f64>().ok()?, t.next()?.parse::<f64>().ok()?);
    let sec = t.next().map_or(Some(0.0), |x| x.parse::<f64>().ok())?;
    Some(days_from_civil(y, m as u32, dd as u32) as f64 * 86400.0 + h * 3600.0 + mi * 60.0 + sec)
}

// Howard Hinnant's algorithms, public domain: civil dates to and from days since 1970.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// This computer's offset from UTC in hours, where the system says. None where it can't be
/// read: the local clock then says so instead of guessing.
pub fn local_offset_h() -> Option<f64> {
    #[cfg(unix)]
    {
        // SAFETY: localtime_r writes into the struct we own and reads only `now`.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return None;
            }
            Some(tm.tm_gmtoff as f64 / 3600.0)
        }
    }
    #[cfg(not(unix))]
    {
        std::env::var("DOWNRANGE_UTC_OFFSET_H").ok().and_then(|v| v.parse().ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, at: f64, when: Option<&str>) -> SeqStep {
        SeqStep {
            name: name.into(),
            at,
            when: when.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn conditions_read_numbers_and_state_names() {
        let c = Cond::parse("prop.state == FIRE").unwrap();
        assert_eq!(c.channel, "prop.state");
        assert_eq!(c.eval(Some(3.0), Some("FIRE")), Some(true));
        assert_eq!(c.eval(Some(2.0), Some("chill")), Some(false));
        assert_eq!(c.eval(None, None), None, "no data is not false");
        let c = Cond::parse("baro.alt >= 100").unwrap();
        assert_eq!(c.eval(Some(100.0), None), Some(true));
        assert_eq!(Cond::parse("tvac.p < 1e-5").unwrap().eval(Some(2e-6), None), Some(true));
        assert!(Cond::parse("prop.state > FIRE").is_err());
        assert!(Cond::parse("nothing here").is_err());
    }

    #[test]
    fn the_sequence_moves_on_time_or_on_what_happened() {
        let time = TimeConfig {
            t0: Some(60.0),
            ..Default::default()
        };
        let mut plan = Plan::new(
            time,
            vec![
                step("Terminal count", -30.0, None),
                step("Liftoff", 0.0, Some("f.state == BOOST")),
                step("Apogee", 25.0, Some("f.state == DROGUE")),
            ],
        );
        let s = |t: f64| (t * 1e6) as i64;
        let state = std::cell::RefCell::new("PAD".to_string());
        let look = |_: &str| Some((i64::MAX, 0.0, Some(state.borrow().clone())));
        plan.update(s(20.0), look);
        assert_eq!(plan.current(), None);
        assert_eq!(plan.met(s(20.0)), Some(-40.0));
        plan.update(s(31.0), look);
        assert_eq!(plan.current(), Some(0), "time-based step starts on time");
        // Liftoff is late: planned at 60 s, happens at 62.5 s.
        plan.update(s(61.0), look);
        assert_eq!(plan.status(1), StepStatus::Ahead);
        *state.borrow_mut() = "BOOST".into();
        plan.update(s(62.5), look);
        assert_eq!(plan.status(0), StepStatus::Done);
        assert_eq!(plan.status(1), StepStatus::Active);
        assert_eq!(plan.actual_start_us(1), Some(s(62.5)));
        assert_eq!(plan.next(), Some(2));
        assert_eq!(fmt_met(-65.0), "T-00:01:05");
        assert_eq!(fmt_met(12.7), "T+00:00:12");
    }

    #[test]
    fn a_missed_one_packet_state_does_not_stall_the_sequence() {
        let mut plan = Plan::new(
            TimeConfig {
                t0: Some(10.0),
                ..Default::default()
            },
            vec![
                step("Ascent", 0.0, Some("f.state == ASCENT")),
                step("Apogee", 10.0, Some("f.state == APOGEE")),
                step("Parachute", 11.0, Some("f.state == DESCENT")),
                step("Recovery", 300.0, None),
                step("Landed", 310.0, Some("f.state == LANDED")),
            ],
        );
        let s = |t: f64| (t * 1e6) as i64;
        let state = std::cell::RefCell::new("ASCENT".to_string());
        let look = |_: &str| Some((i64::MAX, 0.0, Some(state.borrow().clone())));
        plan.update(s(12.0), look);
        assert_eq!(plan.current(), Some(0));
        plan.update(s(15.0), look);
        // APOGEE came and went between two looks.
        *state.borrow_mut() = "DESCENT".into();
        plan.update(s(22.0), look);
        assert_eq!(plan.actual_start_us(1), Some(s(22.0)), "passed when the next event came");
        assert_eq!(plan.current(), Some(2));
        // A step that goes by time isn't jumped over, even when a later event is true.
        *state.borrow_mut() = "LANDED".into();
        plan.update(s(100.0), look);
        assert_eq!(plan.current(), Some(2));
        plan.update(s(310.5), look);
        assert_eq!(plan.current(), Some(4));

        // A state that is still true from the step before isn't an event.
        let mut plan = Plan::new(
            TimeConfig {
                t0: Some(10.0),
                ..Default::default()
            },
            vec![
                step("Driving", 0.0, Some("f.state == DRIVING")),
                step("Checkpoint", 100.0, Some("f.state == CHECKPOINT")),
                step("Afternoon", 110.0, Some("f.state == DRIVING")),
            ],
        );
        *state.borrow_mut() = "DRIVING".into();
        plan.update(s(10.0), look);
        plan.update(s(50.0), look);
        plan.update(s(150.0), look);
        assert_eq!(plan.current(), Some(0), "still driving, no checkpoint yet");

        // Data played faster than the screen draws: the look that starts one step can be the
        // last one before a later event, with the state between them never seen.
        let mut plan = Plan::new(
            TimeConfig {
                t0: Some(10.0),
                ..Default::default()
            },
            vec![
                step("Precharge", -11.0, Some("f.state == PRECHARGE")),
                step("Tractive system active", -8.0, Some("f.state == TS_ACTIVE")),
                step("Ready to drive", 0.0, Some("f.state == READY_TO_DRIVE")),
            ],
        );
        *state.borrow_mut() = "LV_ON".into();
        plan.update(s(1.0), look);
        *state.borrow_mut() = "PRECHARGE".into();
        plan.update(s(2.0), look);
        assert_eq!(plan.current(), Some(0));
        *state.borrow_mut() = "READY_TO_DRIVE".into();
        plan.update(s(10.0), look);
        assert_eq!(plan.current(), Some(2), "TS_ACTIVE was never seen");
    }

    #[test]
    fn t0_follows_the_event_and_a_repeating_plan_starts_fresh_each_cycle() {
        let time = TimeConfig {
            t0: Some(25.0),
            t0_when: Some("p.state == FIRE".into()),
            period_s: Some(60.0),
            ..Default::default()
        };
        let mut plan = Plan::new(time, vec![step("Press", -15.0, None), step("Fire", 0.0, Some("p.state == FIRE"))]);
        let s = |t: f64| (t * 1e6) as i64;
        let fire = std::cell::Cell::new(false);
        let look = |_: &str| Some((i64::MAX, 0.0, Some(if fire.get() { "FIRE" } else { "SAFE" }.to_string())));
        plan.update(s(24.0), look);
        assert_eq!(plan.met(s(24.0)), Some(-1.0));
        fire.set(true);
        plan.update(s(25.4), look);
        assert_eq!(plan.met(s(26.4)), Some(1.0), "T-0 moves to when it really happened");
        // The next cycle: 60 s later the plan starts over and FIRE from the last run doesn't count.
        plan.update(s(71.0), look);
        assert_eq!(plan.cycle_of(s(71.0)), 1);
        assert_eq!(plan.met(s(71.0)), Some(-14.0));
        assert_eq!(plan.status(1), StepStatus::Ahead);
        // It fires again once it has been seen false in this run.
        fire.set(false);
        plan.update(s(80.0), look);
        fire.set(true);
        plan.update(s(86.0), look);
        assert_eq!(plan.met(s(86.0)), Some(0.0));
        assert_eq!(plan.status(1), StepStatus::Active);
    }

    #[test]
    fn holds_take_time_off_the_t_clock_but_not_the_l_clock() {
        let time = TimeConfig {
            t0: Some(100.0),
            ..Default::default()
        };
        let hold = SeqStep {
            name: "Built-in hold".into(),
            at: -40.0,
            duration_s: Some(10.0),
            hold: true,
            ..Default::default()
        };
        let plan = Plan::new(time, vec![hold, step("Liftoff", 0.0, None)]);
        let s = |t: f64| (t * 1e6) as i64;
        assert_eq!(plan.holds_ahead_s(s(10.0)), 10.0);
        assert_eq!(plan.holds_ahead_s(s(64.0)), 6.0, "part of the hold left");
        assert_eq!(plan.holds_ahead_s(s(80.0)), 0.0);
    }

    #[test]
    fn a_held_display_sees_the_run_as_it_was() {
        let time = TimeConfig {
            t0: Some(10.0),
            ..Default::default()
        };
        let mut plan = Plan::new(time, vec![step("Press", -5.0, None), step("Fire", 0.0, None), step("Purge", 4.0, None)]);
        let s = |t: f64| (t * 1e6) as i64;
        plan.update(s(15.0), |_| None);
        assert_eq!(plan.current(), Some(2));
        let then = plan.as_of(s(11.0));
        assert_eq!(then.current(), Some(1), "Purge had not started at 11 s");
        assert_eq!(then.status(1), StepStatus::Active);
        assert_eq!(then.next(), Some(2));
        assert_eq!(plan.current(), Some(2), "the live plan is unchanged");
    }

    #[test]
    fn utc_dates_and_times() {
        let t = parse_utc("2022-06-24T15:17:16Z").unwrap();
        let (hms, day) = fmt_utc(t, 0.0);
        assert_eq!(hms, "15:17:16");
        assert_eq!(day, "2022-06-24 day 175");
        assert_eq!(fmt_utc(t, -6.0).0, "09:17:16");
        assert_eq!(fmt_axis(-30.0, 300.0), "T-30");
        assert_eq!(fmt_axis(0.0, 300.0), "T+0");
        assert_eq!(fmt_axis(7200.0, 40000.0), "T+2h");
    }
}

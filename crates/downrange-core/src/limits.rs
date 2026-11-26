//! Limit checking: warning and alarm bands per channel, with persistence and hysteresis.
//!
//! A limit is evaluated on every stored sample of its channel, in the decoder, from the sample
//! alone. Nothing here reads a clock. A recording replays to the same alarms in the same order.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

pub const OK: u8 = 0;
pub const WARN: u8 = 1;
pub const ALARM: u8 = 2;

pub fn level_name(level: u8) -> &'static str {
    match level {
        OK => "ok",
        WARN => "warn",
        _ => "alarm",
    }
}

/// Limit bands for one channel, as written in a mission file:
///
///   limit = { warn_high = 60, alarm_high = 75, persist = 3, hysteresis = 1.0 }
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarm_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warn_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warn_high: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarm_high: Option<f64>,
    /// Consecutive samples that must agree before the level changes. 1 means act on the first.
    #[serde(default = "one")]
    pub persist: u32,
    /// How far back inside a band the value must come before the level drops.
    #[serde(default)]
    pub hysteresis: f64,
}

fn one() -> u32 {
    1
}

impl LimitSpec {
    /// Check the bands make sense. `name` is for the message.
    pub fn validate(&self, name: &str) -> Result<(), String> {
        let bands = [self.alarm_low, self.warn_low, self.warn_high, self.alarm_high];
        if bands.iter().all(Option::is_none) {
            return Err(format!(
                "limit on '{name}' sets no band: give at least one of alarm_low, warn_low, warn_high, alarm_high"
            ));
        }
        if bands.iter().flatten().any(|v| !v.is_finite()) || !self.hysteresis.is_finite() || self.hysteresis < 0.0 {
            return Err(format!(
                "limit on '{name}' has a value that is not a finite number, or a negative hysteresis"
            ));
        }
        let ordered: Vec<f64> = bands.iter().flatten().copied().collect();
        if ordered.windows(2).any(|w| w[0] > w[1]) {
            return Err(format!(
                "limit on '{name}' is out of order: need alarm_low <= warn_low <= warn_high <= alarm_high"
            ));
        }
        if self.persist == 0 || self.persist > 100_000 {
            return Err(format!("limit on '{name}': persist must be between 1 and 100000 samples"));
        }
        Ok(())
    }

    /// Level a value is at, with every band moved by `margin` towards "ok".
    /// With margin 0 this is the plain level. With margin = hysteresis it is the level the value
    /// must still be outside of to keep the current state.
    fn level(&self, v: f64, margin: f64) -> (u8, Option<f64>) {
        if !v.is_finite() {
            // A value that is not a number cannot be shown to be inside any band.
            return (ALARM, None);
        }
        if let Some(l) = self.alarm_high.filter(|l| v > *l - margin) {
            return (ALARM, Some(l));
        }
        if let Some(l) = self.alarm_low.filter(|l| v < *l + margin) {
            return (ALARM, Some(l));
        }
        if let Some(l) = self.warn_high.filter(|l| v > *l - margin) {
            return (WARN, Some(l));
        }
        if let Some(l) = self.warn_low.filter(|l| v < *l + margin) {
            return (WARN, Some(l));
        }
        (OK, None)
    }
}

/// One change of level on one channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlarmRec {
    /// Counts from 1 in the order the changes happened.
    pub seq: u64,
    pub channel: u16,
    pub t_us: i64,
    pub from: u8,
    pub to: u8,
    /// The sample that completed the change.
    pub value: f64,
    /// The band that was crossed, if the new level is not ok.
    pub limit: Option<f64>,
}

/// A channel that is not ok right now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveAlarm {
    pub channel: u16,
    pub level: u8,
    pub since_t_us: i64,
    pub value: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct ChannelState {
    level: u8,
    since_t_us: i64,
    value: f64,
    /// Level the last samples have been asking for, and how many in a row.
    candidate: u8,
    run: u32,
}

/// How many level changes are kept for clients that connect later.
pub const LOG_KEPT: usize = 1024;

/// All limit state for a mission.
#[derive(Debug, Clone, Default)]
pub struct AlarmBook {
    specs: Vec<Option<LimitSpec>>,
    states: Vec<ChannelState>,
    /// Most recent level changes, oldest first.
    pub log: VecDeque<AlarmRec>,
    /// Sequence number of the newest change ever made. 0 if none.
    pub seq: u64,
    /// FNV-1a over every change, for comparing a live run with a replay.
    pub digest: u64,
}

impl AlarmBook {
    pub fn new(specs: Vec<Option<LimitSpec>>) -> Self {
        AlarmBook {
            states: vec![ChannelState::default(); specs.len()],
            specs,
            log: VecDeque::new(),
            seq: 0,
            digest: 0xcbf2_9ce4_8422_2325,
        }
    }

    /// Replace the limits while running. A channel whose limit was taken away goes back to OK,
    /// and that is logged like any other change. A channel whose limit changed keeps its level
    /// until its next sample is judged against the new bands.
    pub fn set_specs(&mut self, specs: Vec<Option<LimitSpec>>, t_us: i64) {
        self.states.resize(specs.len(), ChannelState::default());
        for (i, spec) in specs.iter().enumerate() {
            if spec.is_none() && self.states[i].level != OK {
                let from = self.states[i].level;
                let value = self.states[i].value;
                self.states[i] = ChannelState { value, ..Default::default() };
                self.record(i as u16, t_us, from, OK, value, None);
            }
        }
        self.specs = specs;
    }

    pub fn has_limits(&self) -> bool {
        self.specs.iter().any(Option::is_some)
    }

    pub fn level(&self, channel: u16) -> u8 {
        self.states.get(channel as usize).map_or(OK, |s| s.level)
    }

    /// (channels at warn, channels at alarm)
    pub fn counts(&self) -> (u64, u64) {
        let w = self.states.iter().filter(|s| s.level == WARN).count() as u64;
        let a = self.states.iter().filter(|s| s.level == ALARM).count() as u64;
        (w, a)
    }

    pub fn active(&self) -> Vec<ActiveAlarm> {
        self.states
            .iter()
            .enumerate()
            .filter(|(_, s)| s.level != OK)
            .map(|(i, s)| ActiveAlarm {
                channel: i as u16,
                level: s.level,
                since_t_us: s.since_t_us,
                value: s.value,
            })
            .collect()
    }

    /// Changes with a sequence number above `after`, oldest first.
    pub fn since(&self, after: u64) -> impl Iterator<Item = &AlarmRec> {
        self.log.iter().filter(move |r| r.seq > after)
    }

    /// Feed one stored sample. Returns true if the channel's level changed.
    pub fn update(&mut self, channel: u16, t_us: i64, v: f64) -> bool {
        let Some(Some(spec)) = self.specs.get(channel as usize) else {
            return false;
        };
        let st = &mut self.states[channel as usize];
        st.value = v;
        let (plain, limit) = spec.level(v, 0.0);
        // Going up needs the plain level. Coming down needs the value to clear the band by the hysteresis.
        let target = if plain >= st.level {
            plain
        } else {
            spec.level(v, spec.hysteresis).0.min(st.level)
        };
        if target == st.level {
            st.run = 0;
            return false;
        }
        if target == st.candidate {
            st.run += 1;
        } else {
            st.candidate = target;
            st.run = 1;
        }
        if st.run < spec.persist {
            return false;
        }
        let from = st.level;
        st.level = target;
        st.since_t_us = t_us;
        st.run = 0;
        self.record(channel, t_us, from, target, v, if target == OK { None } else { limit });
        true
    }

    fn record(&mut self, channel: u16, t_us: i64, from: u8, target: u8, v: f64, limit: Option<f64>) {
        self.seq += 1;
        let rec = AlarmRec {
            seq: self.seq,
            channel,
            t_us,
            from,
            to: target,
            value: v,
            limit,
        };
        for b in (channel as u64)
            .to_le_bytes()
            .iter()
            .chain(t_us.to_le_bytes().iter())
            .chain([from, target].iter())
            .chain(v.to_bits().to_le_bytes().iter())
        {
            self.digest ^= *b as u64;
            self.digest = self.digest.wrapping_mul(0x0000_0100_0000_01b3);
        }
        if self.log.len() == LOG_KEPT {
            self.log.pop_front();
        }
        self.log.push_back(rec);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_can_change_while_running() {
        let mut b = AlarmBook::new(vec![
            Some(LimitSpec {
                warn_high: Some(10.0),
                persist: 1,
                ..Default::default()
            }),
            None,
        ]);
        b.update(0, 0, 12.0);
        assert_eq!(b.level(0), WARN);
        // Raise the band: the next sample is judged against it and the warning clears.
        b.set_specs(
            vec![
                Some(LimitSpec {
                    warn_high: Some(20.0),
                    persist: 1,
                    ..Default::default()
                }),
                None,
            ],
            1,
        );
        b.update(0, 2, 12.0);
        assert_eq!(b.level(0), OK);
        // A new limit on a channel that had none starts working.
        b.set_specs(
            vec![
                None,
                Some(LimitSpec {
                    alarm_low: Some(5.0),
                    persist: 1,
                    ..Default::default()
                }),
            ],
            3,
        );
        b.update(1, 4, 1.0);
        assert_eq!((b.level(0), b.level(1)), (OK, ALARM));
        // Taking a limit away clears its alarm at once and logs the change.
        let before = b.seq;
        b.set_specs(vec![None, None], 5);
        assert_eq!(b.level(1), OK);
        assert_eq!(b.seq, before + 1);
        assert!(b.active().is_empty());
    }

    fn book(spec: LimitSpec) -> AlarmBook {
        AlarmBook::new(vec![Some(spec), None])
    }

    fn run(b: &mut AlarmBook, vals: &[f64]) -> Vec<u8> {
        vals.iter()
            .enumerate()
            .map(|(i, v)| {
                b.update(0, i as i64 * 1000, *v);
                b.level(0)
            })
            .collect()
    }

    #[test]
    fn warn_and_alarm_bands_on_both_sides() {
        let mut b = book(LimitSpec {
            alarm_low: Some(-10.0),
            warn_low: Some(0.0),
            warn_high: Some(60.0),
            alarm_high: Some(75.0),
            persist: 1,
            hysteresis: 0.0,
        });
        assert_eq!(
            run(&mut b, &[20.0, 61.0, 76.0, 61.0, 20.0, -1.0, -11.0, 5.0]),
            vec![OK, WARN, ALARM, WARN, OK, WARN, ALARM, OK]
        );
        assert_eq!(b.seq, 7);
        let first = &b.log[0];
        assert_eq!(
            (first.from, first.to, first.value, first.limit, first.t_us),
            (OK, WARN, 61.0, Some(60.0), 1000)
        );
        assert_eq!(b.log[1].limit, Some(75.0));
        assert_eq!(b.log[3].limit, None, "a return to ok crosses no band");
        assert!(b.active().is_empty());
    }

    #[test]
    fn persistence_ignores_a_single_spike_and_a_single_dip() {
        let mut b = book(LimitSpec {
            warn_high: Some(10.0),
            persist: 3,
            ..Default::default()
        });
        // One and two samples over do nothing. Three in a row raise it.
        assert_eq!(
            run(&mut b, &[11.0, 9.0, 11.0, 11.0, 9.0, 11.0, 11.0, 11.0]),
            vec![OK, OK, OK, OK, OK, OK, OK, WARN]
        );
        // Coming back also takes three in a row.
        assert_eq!(run(&mut b, &[9.0, 9.0, 11.0, 9.0, 9.0, 9.0]), vec![WARN, WARN, WARN, WARN, WARN, OK]);
    }

    #[test]
    fn hysteresis_stops_chatter_at_the_boundary() {
        let mut b = book(LimitSpec {
            warn_high: Some(10.0),
            persist: 1,
            hysteresis: 1.0,
            ..Default::default()
        });
        // 9.5 is under the limit but not by the full hysteresis, so the warning holds.
        assert_eq!(run(&mut b, &[10.5, 9.5, 10.5, 9.5, 8.9]), vec![WARN, WARN, WARN, WARN, OK]);
        assert_eq!(b.seq, 2, "two changes, not five");
    }

    #[test]
    fn alarm_drops_to_warn_not_straight_to_ok_when_the_value_is_between() {
        let mut b = book(LimitSpec {
            warn_high: Some(10.0),
            alarm_high: Some(20.0),
            persist: 1,
            hysteresis: 2.0,
            ..Default::default()
        });
        assert_eq!(run(&mut b, &[25.0, 19.0, 17.0, 9.0, 7.0]), vec![ALARM, ALARM, WARN, WARN, OK]);
    }

    #[test]
    fn a_value_that_is_not_a_number_is_an_alarm() {
        let mut b = book(LimitSpec {
            warn_high: Some(10.0),
            ..Default::default()
        });
        assert_eq!(run(&mut b, &[1.0, f64::NAN, 1.0, f64::INFINITY]), vec![OK, ALARM, OK, ALARM]);
    }

    #[test]
    fn active_list_counts_and_since() {
        let mut b = AlarmBook::new(vec![
            Some(LimitSpec {
                warn_high: Some(1.0),
                ..Default::default()
            }),
            Some(LimitSpec {
                alarm_low: Some(0.0),
                ..Default::default()
            }),
            None,
        ]);
        assert!(b.has_limits());
        b.update(0, 10, 2.0);
        b.update(1, 20, -1.0);
        assert!(!b.update(2, 30, 1e9), "a channel with no limit never alarms");
        assert_eq!(b.counts(), (1, 1));
        let a = b.active();
        assert_eq!((a[0].channel, a[0].level, a[0].since_t_us), (0, WARN, 10));
        assert_eq!((a[1].channel, a[1].level, a[1].value), (1, ALARM, -1.0));
        assert_eq!(b.since(1).map(|r| r.seq).collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn the_log_is_bounded_and_the_digest_depends_on_every_change() {
        let spec = LimitSpec {
            warn_high: Some(0.5),
            ..Default::default()
        };
        let mut a = book(spec);
        for i in 0..5000 {
            a.update(0, i, (i % 2) as f64);
        }
        // The first sample is already ok, so 4,999 of the 5,000 samples change the level.
        assert_eq!(a.log.len(), LOG_KEPT);
        assert_eq!(a.seq, 4999);
        assert_eq!(a.log.back().unwrap().seq, 4999);
        let mut b = book(spec);
        for i in 0..5000 {
            b.update(0, i, (i % 2) as f64);
        }
        assert_eq!(a.digest, b.digest);
        b.update(0, 5000, 0.0);
        assert_ne!(a.digest, b.digest);
    }

    #[test]
    fn validation_rejects_bands_that_make_no_sense() {
        let v = |s: LimitSpec| s.validate("ch").unwrap_err();
        assert!(v(LimitSpec::default()).contains("sets no band"));
        assert!(v(LimitSpec {
            warn_high: Some(5.0),
            alarm_high: Some(1.0),
            persist: 1,
            ..Default::default()
        })
        .contains("out of order"));
        assert!(v(LimitSpec {
            warn_high: Some(f64::NAN),
            persist: 1,
            ..Default::default()
        })
        .contains("finite"));
        assert!(v(LimitSpec {
            warn_high: Some(1.0),
            persist: 0,
            ..Default::default()
        })
        .contains("persist"));
        assert!(LimitSpec {
            alarm_low: Some(-1.0),
            warn_high: Some(1.0),
            persist: 2,
            hysteresis: 0.1,
            ..Default::default()
        }
        .validate("ch")
        .is_ok());
    }
}

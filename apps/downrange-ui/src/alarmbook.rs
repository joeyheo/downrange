//! Alarms as an operator handles them, after ISA-18.2 and the COSMOS Limits Monitor: an alarm
//! stays listed until someone acknowledges it, even after its channel is back in limits, so a
//! limit crossed for a second while nobody was looking is still there to see. Getting worse
//! (warning to alarm) needs acknowledging again. An alarm can be shelved for a while: hidden
//! from the list and the band, still recorded, and back when the time is up.
//!
//! The daemon decides what is out of limits. This only keeps what the operator has seen.

use downrange_core::limits::{ActiveAlarm, AlarmRec};

/// One channel's alarm, as the operator sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub channel: u16,
    /// Limit level now: 0 in limits, 1 warning, 2 alarm.
    pub level: u8,
    /// Worst level since it was last acknowledged.
    pub worst: u8,
    /// Vehicle time it first went out of limits, this time round.
    pub since_us: i64,
    /// Value at the last change.
    pub value: f64,
    pub acked: bool,
    /// Shelved until this many seconds on the console's clock.
    pub shelved_until: Option<f64>,
}

impl Entry {
    /// ISA-18.2's names for the four states.
    pub fn state(&self) -> &'static str {
        match (self.level > 0, self.acked) {
            (true, false) => "unacknowledged",
            (true, true) => "acknowledged",
            (false, false) => "back in limits, unacknowledged",
            (false, true) => "cleared",
        }
    }
}

#[derive(Debug, Default)]
pub struct AlarmBook {
    entries: Vec<Entry>,
    /// The newest limit change already taken in.
    seen_seq: u64,
}

impl AlarmBook {
    /// Take in limit changes the daemon reported since the last call, and the alarms active
    /// now (which covers an alarm already active when the console connected).
    pub fn update(&mut self, log: &[AlarmRec], active: &[ActiveAlarm]) {
        let from = self.seen_seq;
        for rec in log.iter().filter(|r| r.seq > from) {
            self.seen_seq = self.seen_seq.max(rec.seq);
            self.change(rec.channel, rec.to, rec.t_us, rec.value);
        }
        for a in active {
            if !self.entries.iter().any(|e| e.channel == a.channel) {
                self.change(a.channel, a.level, a.since_t_us, a.value);
            }
        }
        // Acknowledged and back in limits: nothing left to show.
        self.entries.retain(|e| !(e.acked && e.level == 0));
    }

    fn change(&mut self, channel: u16, to: u8, t_us: i64, value: f64) {
        match self.entries.iter_mut().find(|e| e.channel == channel) {
            Some(e) => {
                if to > e.worst || (to > 0 && e.level == 0 && e.acked) {
                    // Worse than anything acknowledged: it needs acknowledging again.
                    e.acked = false;
                }
                if to > 0 && e.level == 0 {
                    e.since_us = t_us;
                }
                e.worst = e.worst.max(to);
                e.level = to;
                e.value = value;
            }
            None if to > 0 => self.entries.push(Entry {
                channel,
                level: to,
                worst: to,
                since_us: t_us,
                value,
                acked: false,
                shelved_until: None,
            }),
            None => {}
        }
    }

    pub fn ack(&mut self, channel: u16) {
        for e in self.entries.iter_mut().filter(|e| e.channel == channel) {
            e.acked = true;
            e.worst = e.level;
        }
        self.entries.retain(|e| !(e.acked && e.level == 0));
    }

    pub fn ack_all(&mut self, now_s: f64) {
        let chans: Vec<u16> = self.shown(now_s).iter().map(|e| e.channel).collect();
        for c in chans {
            self.ack(c);
        }
    }

    pub fn shelve(&mut self, channel: u16, until_s: f64) {
        for e in self.entries.iter_mut().filter(|e| e.channel == channel) {
            e.shelved_until = Some(until_s);
        }
    }

    /// What the operator sees: not shelved, worst first, then oldest first.
    pub fn shown(&self, now_s: f64) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self.entries.iter().filter(|e| e.shelved_until.is_none_or(|u| u <= now_s)).collect();
        v.sort_by(|a, b| b.level.cmp(&a.level).then(a.acked.cmp(&b.acked)).then(a.since_us.cmp(&b.since_us)));
        v
    }

    pub fn shelved(&self, now_s: f64) -> usize {
        self.entries.iter().filter(|e| e.shelved_until.is_some_and(|u| u > now_s)).count()
    }

    pub fn unacked(&self, now_s: f64) -> usize {
        self.shown(now_s).iter().filter(|e| !e.acked).count()
    }

    /// Start over: a new connection or a new mission.
    pub fn clear(&mut self) {
        *self = AlarmBook::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(seq: u64, channel: u16, from: u8, to: u8) -> AlarmRec {
        AlarmRec {
            seq,
            channel,
            t_us: seq as i64 * 1_000_000,
            from,
            to,
            value: 1.0,
            limit: None,
        }
    }

    #[test]
    fn an_alarm_stays_until_acknowledged_even_back_in_limits() {
        let mut b = AlarmBook::default();
        b.update(&[rec(1, 3, 0, 1), rec(2, 3, 1, 0)], &[]);
        let e = b.shown(0.0);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].state(), "back in limits, unacknowledged");
        b.ack(3);
        assert!(b.shown(0.0).is_empty());
    }

    #[test]
    fn getting_worse_needs_a_new_acknowledgement() {
        let mut b = AlarmBook::default();
        b.update(&[rec(1, 3, 0, 1)], &[]);
        b.ack(3);
        assert_eq!(b.shown(0.0)[0].state(), "acknowledged");
        b.update(&[rec(1, 3, 0, 1), rec(2, 3, 1, 2)], &[]);
        assert_eq!(b.shown(0.0)[0].state(), "unacknowledged");
        assert_eq!(b.unacked(0.0), 1);
        // Easing from alarm to warning after an acknowledgement asks for nothing.
        b.ack(3);
        b.update(&[rec(3, 3, 2, 1)], &[]);
        assert_eq!(b.unacked(0.0), 0);
    }

    #[test]
    fn shelved_alarms_hide_until_their_time_is_up_and_the_worst_comes_first() {
        let mut b = AlarmBook::default();
        b.update(&[rec(1, 3, 0, 1), rec(2, 4, 0, 2)], &[]);
        assert_eq!(b.shown(0.0)[0].channel, 4);
        b.shelve(4, 900.0);
        assert_eq!(b.shown(10.0).len(), 1);
        assert_eq!(b.shelved(10.0), 1);
        assert_eq!(b.shown(901.0).len(), 2);
        // Active when the console connected: still listed.
        let mut c = AlarmBook::default();
        c.update(
            &[],
            &[ActiveAlarm {
                channel: 9,
                level: 2,
                since_t_us: 5,
                value: 0.0,
            }],
        );
        assert_eq!(c.shown(0.0)[0].channel, 9);
    }
}

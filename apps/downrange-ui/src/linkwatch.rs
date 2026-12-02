//! Link trouble as lines for the run log: frames that failed their CRC, could not be decoded
//! or never arrived, and silences on the link. Worked out in the console from the daemon's
//! health counters, so it covers the time this console has been watching, not before.
//!
//! Counters can climb every frame on a lossy link, so increases are gathered for a couple of
//! seconds and written as one line each: "12 frames failed CRC".

use downrange_core::ipc::Health;

/// One line of link trouble.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkLine {
    /// Vehicle time when it was seen, microseconds.
    pub t_us: i64,
    pub text: String,
    /// Data was lost or could not be used, rather than only late or quiet.
    pub lost: bool,
}

/// The counters watched, what a rise in each means, and whether data was lost.
const WATCHED: [(&str, &str, bool); 8] = [
    ("crc_errors", "failed CRC", true),
    ("decode_errors", "could not be decoded (unknown packet id or wrong length)", true),
    ("wire_errors", "rejected for a bad header", true),
    ("seq_lost", "never arrived (sequence gap)", true),
    ("rx_oversize", "too large to read", true),
    ("dec_dropped", "dropped: the decoder fell behind", true),
    ("rec_dropped", "missing from the recording: the recorder fell behind", true),
    ("rec_errors", "recording write errors", true),
];

fn field(h: &Health, name: &str) -> u64 {
    let arr = h.to_array();
    Health::FIELDS
        .iter()
        .position(|f| *f == name)
        .and_then(|i| arr.get(i).copied())
        .unwrap_or(0)
}

/// Silence on the link this long, milliseconds, is worth a line.
pub const QUIET_MS: u64 = 2000;
/// How long rises are gathered before they are written, seconds.
pub const GATHER_S: f64 = 2.0;

#[derive(Debug, Default)]
pub struct LinkWatch {
    prev: Option<[u64; WATCHED.len()]>,
    pending: [u64; WATCHED.len()],
    since: Option<f64>,
    /// The longest silence seen while quiet, milliseconds.
    quiet: Option<u64>,
    pub lines: Vec<LinkLine>,
}

impl LinkWatch {
    /// Look at the newest health. `now_s` is a monotonic clock in seconds.
    pub fn update(&mut self, h: &Health, now_s: f64) {
        let t_us = h.t_vehicle_us as i64;
        let cur: [u64; WATCHED.len()] = std::array::from_fn(|k| field(h, WATCHED[k].0));
        if let Some(prev) = self.prev {
            for k in 0..WATCHED.len() {
                // A counter that went down is a restarted daemon: start counting from there.
                if cur[k] > prev[k] {
                    self.pending[k] += cur[k] - prev[k];
                    self.since.get_or_insert(now_s);
                }
            }
        }
        self.prev = Some(cur);
        if self.since.is_some_and(|s| now_s - s >= GATHER_S) {
            self.flush(t_us);
        }
        // Silence: only once something has arrived, and said once until frames come back.
        let age = h.rx_age_ms;
        if h.rx_frames > 0 && age != u64::MAX {
            match self.quiet {
                None if age >= QUIET_MS => {
                    self.quiet = Some(age);
                    self.lines.push(LinkLine {
                        t_us,
                        text: format!("no frames for {:.0} s", age as f64 / 1000.0),
                        lost: false,
                    });
                }
                Some(longest) if age < 1000 => {
                    self.quiet = None;
                    self.lines.push(LinkLine {
                        t_us,
                        text: format!("frames again after {:.1} s", longest as f64 / 1000.0),
                        lost: false,
                    });
                }
                Some(longest) => self.quiet = Some(longest.max(age)),
                None => {}
            }
        }
        // Keep the log bounded on a link that has been bad for hours.
        if self.lines.len() > 2000 {
            self.lines.drain(..self.lines.len() - 2000);
        }
    }

    /// Write what has been gathered.
    pub fn flush(&mut self, t_us: i64) {
        for (&(field, what, lost), &n) in WATCHED.iter().zip(&self.pending) {
            if n > 0 {
                let noun = match (field, n) {
                    ("rec_errors", _) => "",
                    (_, 1) => "frame ",
                    _ => "frames ",
                };
                self.lines.push(LinkLine {
                    t_us,
                    text: format!("{n} {noun}{what}"),
                    lost,
                });
            }
        }
        self.pending = [0; WATCHED.len()];
        self.since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(crc: u64, lost: u64, age: u64, t_s: u64) -> Health {
        Health {
            crc_errors: crc,
            seq_lost: lost,
            rx_frames: 100,
            rx_age_ms: age,
            t_vehicle_us: t_s * 1_000_000,
            ..Default::default()
        }
    }

    #[test]
    fn rises_are_gathered_into_one_line_each() {
        let mut w = LinkWatch::default();
        w.update(&health(0, 0, 10, 1), 0.0);
        w.update(&health(3, 1, 10, 1), 0.5);
        w.update(&health(7, 1, 10, 2), 1.0);
        assert!(w.lines.is_empty(), "still gathering");
        w.update(&health(9, 2, 10, 3), 2.6);
        let text: Vec<&str> = w.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(text, vec!["9 frames failed CRC", "2 frames never arrived (sequence gap)"]);
        assert!(w.lines.iter().all(|l| l.lost && l.t_us == 3_000_000));
    }

    #[test]
    fn a_silence_is_said_once_and_its_end_too() {
        let mut w = LinkWatch::default();
        w.update(&health(0, 0, 10, 5), 0.0);
        w.update(&health(0, 0, 2500, 5), 3.0);
        w.update(&health(0, 0, 6100, 5), 6.0);
        w.update(&health(0, 0, 20, 6), 7.0);
        let text: Vec<&str> = w.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(text, vec!["no frames for 2 s", "frames again after 6.1 s"]);
    }

    #[test]
    fn a_restarted_daemon_is_not_counted_as_trouble() {
        let mut w = LinkWatch::default();
        w.update(&health(50, 0, 10, 9), 0.0);
        w.update(&health(0, 0, 10, 1), 1.0);
        w.update(&health(0, 0, 10, 2), 5.0);
        assert!(w.lines.is_empty(), "{:?}", w.lines);
    }
}

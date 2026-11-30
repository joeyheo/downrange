//! UTC from a GPS receiver's NMEA 0183 sentences, and how far this computer's clock is from it.
//!
//! Read: RMC (time, date, valid flag), ZDA (time and date) and GGA (fix quality only). Any talker
//! (GP, GN, GL, GA, BD, GB...). A sentence with a checksum must match it. ZDA has no valid flag,
//! and many receivers print it from their own clock before they have a fix, so ZDA only counts
//! while the last RMC or GGA said there was a fix.
//!
//! The sentence for a second arrives after that second has started, by however long the receiver
//! takes to print it and the serial line to carry it: tens to a few hundred milliseconds. The
//! offset is the smallest (host - GPS) in a window, which removes most of that delay but not all
//! of it. It is good to tens of milliseconds. Sub-millisecond time needs the receiver's PPS line
//! or PTP, disciplining the computer's clock itself (docs/20-operations-time.md).

/// One sentence, read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sentence {
    /// UTC in microseconds since 1970, and whether the receiver says it has a fix.
    Time { utc_us: i64, valid: bool, kind: Kind },
    /// GGA: whether there's a fix. Its time has no date, so it isn't used.
    Fix(bool),
    /// A well-formed sentence of a type not used here.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Rmc,
    Zda,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NmeaError {
    NotNmea,
    Checksum,
    Field(&'static str),
}

impl std::fmt::Display for NmeaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NmeaError::NotNmea => write!(f, "not an NMEA sentence"),
            NmeaError::Checksum => write!(f, "checksum does not match"),
            NmeaError::Field(w) => write!(f, "bad {w}"),
        }
    }
}

use crate::calib::days_from_civil;

fn num<T: std::str::FromStr>(s: &str, what: &'static str) -> Result<T, NmeaError> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(NmeaError::Field(what));
    }
    s.parse().map_err(|_| NmeaError::Field(what))
}

/// hhmmss or hhmmss.sss to microseconds into the day.
fn time_of_day(s: &str) -> Result<i64, NmeaError> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if whole.len() != 6 {
        return Err(NmeaError::Field("time"));
    }
    let h: i64 = num(&whole[0..2], "time")?;
    let m: i64 = num(&whole[2..4], "time")?;
    let sec: i64 = num(&whole[4..6], "time")?;
    // 60 is a leap second.
    if h > 23 || m > 59 || sec > 60 {
        return Err(NmeaError::Field("time"));
    }
    let mut us = 0i64;
    if !frac.is_empty() {
        let digits = &frac[..frac.len().min(6)];
        let f: i64 = num(digits, "time")?;
        us = f * 10i64.pow(6 - digits.len() as u32);
    }
    Ok(((h * 60 + m) * 60 + sec) * 1_000_000 + us)
}

fn date(y: i64, m: u32, d: u32) -> Result<i64, NmeaError> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(NmeaError::Field("date"));
    }
    Ok(days_from_civil(y, m, d))
}

/// Read one line. Leading and trailing whitespace is ignored.
pub fn parse(line: &str) -> Result<Sentence, NmeaError> {
    let line = line.trim();
    let body = line.strip_prefix('$').ok_or(NmeaError::NotNmea)?;
    if !body.is_ascii() {
        return Err(NmeaError::NotNmea);
    }
    let body = match body.split_once('*') {
        Some((b, cs)) => {
            let want = u8::from_str_radix(cs.get(..2).ok_or(NmeaError::Checksum)?, 16).map_err(|_| NmeaError::Checksum)?;
            if b.bytes().fold(0u8, |a, c| a ^ c) != want {
                return Err(NmeaError::Checksum);
            }
            b
        }
        None => body,
    };
    let f: Vec<&str> = body.split(',').collect();
    let tag = f[0];
    if tag.len() != 5 || !tag.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(NmeaError::NotNmea);
    }
    let get = |i: usize| f.get(i).copied().unwrap_or("");
    match &tag[2..] {
        "RMC" => {
            let tod = time_of_day(get(1))?;
            let valid = get(2) == "A";
            let d = get(9);
            if d.len() != 6 {
                return Err(NmeaError::Field("date"));
            }
            let dd: u32 = num(&d[0..2], "date")?;
            let mm: u32 = num(&d[2..4], "date")?;
            let yy: i64 = num(&d[4..6], "date")?;
            // Two-digit years: RMC can't say the century. 80-99 are 1980-1999, GPS's first decades.
            let y = if yy >= 80 { 1900 + yy } else { 2000 + yy };
            // NMEA 2.3 adds a mode field: N means not valid even with status A.
            let valid = valid && get(12) != "N";
            Ok(Sentence::Time {
                utc_us: date(y, mm, dd)? * 86_400_000_000 + tod,
                valid,
                kind: Kind::Rmc,
            })
        }
        "ZDA" => {
            let tod = time_of_day(get(1))?;
            let dd: u32 = num(get(2), "date")?;
            let mm: u32 = num(get(3), "date")?;
            if get(4).len() != 4 {
                return Err(NmeaError::Field("date"));
            }
            let y: i64 = num(get(4), "date")?;
            Ok(Sentence::Time {
                utc_us: date(y, mm, dd)? * 86_400_000_000 + tod,
                valid: true,
                kind: Kind::Zda,
            })
        }
        "GGA" => {
            let q = get(6);
            Ok(Sentence::Fix(!q.is_empty() && q != "0"))
        }
        _ => Ok(Sentence::Other),
    }
}

/// What a time source knows right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Estimate {
    /// This computer's clock minus GPS UTC, microseconds. Positive: this computer is ahead.
    pub offset_us: i64,
    /// Sentences the estimate is the smallest of.
    pub samples: usize,
}

/// Turns sentences and the times they arrived into an offset.
#[derive(Debug, Clone, Default)]
pub struct Tracker {
    fix: bool,
    window: std::collections::VecDeque<i64>,
    last_second: Option<i64>,
    pub good: u64,
    pub bad: u64,
    pub no_fix: u64,
}

/// Sentences the offset is the smallest of. At one a second, about half a minute.
pub const WINDOW: usize = 32;

impl Tracker {
    /// Feed one line and the host wall-clock time it arrived, microseconds since 1970.
    /// Returns true when the line gave a usable time.
    pub fn line(&mut self, line: &str, host_us: i64) -> bool {
        match parse(line) {
            Err(NmeaError::NotNmea) if line.trim().is_empty() => false,
            Err(_) => {
                self.bad += 1;
                false
            }
            Ok(Sentence::Fix(f)) => {
                self.fix = f;
                false
            }
            Ok(Sentence::Other) => false,
            Ok(Sentence::Time { utc_us, valid, kind }) => {
                if kind == Kind::Rmc {
                    self.fix = valid;
                }
                if !(valid && self.fix) {
                    self.no_fix += 1;
                    return false;
                }
                // RMC and ZDA for the same second: the first one to arrive is the less delayed.
                let second = utc_us.div_euclid(1_000_000);
                if self.last_second == Some(second) {
                    return false;
                }
                self.last_second = Some(second);
                self.good += 1;
                if self.window.len() == WINDOW {
                    self.window.pop_front();
                }
                self.window.push_back(host_us.saturating_sub(utc_us));
                true
            }
        }
    }

    /// Lost the receiver: start over.
    pub fn reset(&mut self) {
        self.window.clear();
        self.fix = false;
        self.last_second = None;
    }

    pub fn estimate(&self) -> Option<Estimate> {
        let min = *self.window.iter().min()?;
        Some(Estimate {
            offset_us: min,
            samples: self.window.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_cs(body: &str) -> String {
        format!("${body}*{:02X}", body.bytes().fold(0u8, |a, c| a ^ c))
    }

    #[test]
    fn rmc_and_zda_give_utc() {
        // 2026-11-29 12:34:56.50 UTC is 1795955696.5 s after 1970.
        let want = 1_795_955_696_500_000;
        let rmc = with_cs("GPRMC,123456.50,A,4807.038,N,01131.000,E,022.4,084.4,291126,003.1,W");
        assert_eq!(
            parse(&rmc).unwrap(),
            Sentence::Time {
                utc_us: want,
                valid: true,
                kind: Kind::Rmc
            }
        );
        let zda = with_cs("GNZDA,123456.50,29,11,2026,00,00");
        assert_eq!(
            parse(&zda).unwrap(),
            Sentence::Time {
                utc_us: want,
                valid: true,
                kind: Kind::Zda
            }
        );
        // A known sentence from the NMEA reference, checksum included.
        let r = parse("$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A").unwrap();
        let Sentence::Time { utc_us, .. } = r else { panic!() };
        assert_eq!(utc_us, (days_from_civil(1994, 3, 23) * 86_400 + 12 * 3600 + 35 * 60 + 19) * 1_000_000);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn bad_sentences_are_refused() {
        assert_eq!(
            parse("$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6B"),
            Err(NmeaError::Checksum)
        );
        assert_eq!(parse("hello"), Err(NmeaError::NotNmea));
        assert!(parse(&with_cs("GPRMC,996519,A,,,,,,,230394,,")).is_err());
        assert!(parse(&with_cs("GPRMC,123519,A,,,,,,,231394,,")).is_err());
        assert!(parse(&with_cs("GPRMC,12351é,A,,,,,,,230394,,")).is_err());
        assert!(parse("$GPZDA,1*").is_err());
        assert!(parse(&with_cs("GPZDA,123456.50,29,11,999999999999999999,00,00")).is_err());
        assert_eq!(parse(&with_cs("GPGSV,3,1,11")).unwrap(), Sentence::Other);
    }

    #[test]
    fn offset_is_the_least_delayed_sentence_and_needs_a_fix() {
        let mut t = Tracker::default();
        let base = 1_795_955_696_000_000i64;
        // No fix yet: ZDA from the receiver's own clock doesn't count.
        assert!(!t.line(&with_cs("GPZDA,123456.00,29,11,2026,00,00"), base + 5_000_000));
        assert!(t.estimate().is_none());
        // Host is 2.000 s ahead, and sentences arrive 80, 40 and 120 ms after their second.
        for (i, delay_ms) in [80, 40, 120].into_iter().enumerate() {
            let s = 57 + i;
            let rmc = with_cs(&format!("GPRMC,1234{s:02}.00,A,,,,,,,291126,,"));
            assert!(t.line(&rmc, base + (1 + i as i64) * 1_000_000 + 2_000_000 + delay_ms * 1000));
            // The ZDA for the same second arrives later and is skipped.
            assert!(!t.line(&with_cs(&format!("GPZDA,1234{s:02}.00,29,11,2026,00,00")), base + 2_500_000));
        }
        assert_eq!(
            t.estimate(),
            Some(Estimate {
                offset_us: 2_040_000,
                samples: 3
            })
        );
        // Status V: the receiver lost its fix.
        assert!(!t.line(&with_cs("GPRMC,123500.00,V,,,,,,,291126,,"), base));
        assert_eq!(t.no_fix, 2);
        t.line("$GPRMC,garbage*00", base);
        assert_eq!(t.bad, 1);
    }
}

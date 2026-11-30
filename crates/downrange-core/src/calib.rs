//! Calibration records: which sensor a channel comes from, when it was calibrated, and when it
//! is due again. The coefficients themselves are the field's `scale` and `offset`, `poly` or
//! `table`; this says where they came from.
//!
//!   [[packet.field]]
//!   name = "pc"
//!   type = "u16"
//!   poly = [-12.5, 0.0312]
//!   unit = "bar"
//!     [packet.field.sensor]
//!     model = "Kulite ETM-375"
//!     serial = "8841-12"
//!     calibrated = "2026-03-02"
//!     interval_days = 365          # or: due = "2027-03-02"
//!     by = "Stand team, dead-weight tester"
//!     certificate = "CAL-2026-014"
//!
//! The mission file goes into every recording, so the record is kept with every run.

use serde::{Deserialize, Serialize};

/// What a mission file says about a field's sensor.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SensorDef {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub serial: String,
    /// Date of the calibration the coefficients came from, YYYY-MM-DD.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub calibrated: String,
    /// When the next calibration is due, YYYY-MM-DD. Or give `interval_days`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub due: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_days: Option<u32>,
    /// Who calibrated it, or how.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub certificate: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// A sensor record as the daemon sends it: what the file said, the due date worked out, and the
/// field's conversion in words.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct SensorRecord {
    #[serde(flatten)]
    pub def: SensorDef,
    /// YYYY-MM-DD, from `due` or `calibrated` plus `interval_days`. Empty if neither is given.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub due_date: String,
    /// The field's conversion from raw to the value shown, e.g. "raw * 0.001 + 0".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub conversion: String,
}

/// Days within which a due date counts as coming up.
pub const DUE_SOON_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// No due date in the record.
    NoDueDate,
    /// Due in this many days, more than `DUE_SOON_DAYS`.
    Current(i64),
    /// Due in this many days, `DUE_SOON_DAYS` or fewer.
    DueSoon(i64),
    /// This many days past the due date.
    PastDue(i64),
    /// The data is from before the calibration date: these coefficients didn't exist yet.
    BeforeCalibration(i64),
}

impl Status {
    pub fn words(&self) -> String {
        match *self {
            Status::NoDueDate => "no due date".into(),
            Status::Current(d) => format!("current, due in {d} days"),
            Status::DueSoon(d) => format!("due in {d} days"),
            Status::PastDue(d) => format!("{d} days past due"),
            Status::BeforeCalibration(d) => format!("calibrated {d} days after this date"),
        }
    }
    /// Past due, or data from before the calibration: worth a warning.
    pub fn is_problem(&self) -> bool {
        matches!(self, Status::PastDue(_) | Status::BeforeCalibration(_))
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's days_from_civil).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day number, as YYYY-MM-DD.
pub fn civil_from_days(z: i64) -> String {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// A YYYY-MM-DD date as a day number. Anything else, or a date that doesn't exist, is an error.
pub fn parse_date(s: &str) -> Result<i64, String> {
    let bad = || format!("'{s}' is not a date: write it YYYY-MM-DD");
    let p: Vec<&str> = s.trim().split('-').collect();
    if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 {
        return Err(bad());
    }
    let y: i64 = p[0].parse().map_err(|_| bad())?;
    let m: u32 = p[1].parse().map_err(|_| bad())?;
    let d: u32 = p[2].parse().map_err(|_| bad())?;
    if !(1..=12).contains(&m) || d == 0 {
        return Err(bad());
    }
    let n = days_from_civil(y, m, d);
    // Round trip: catches the 31st of a 30-day month and 29 February in other years.
    if civil_from_days(n) != s.trim() {
        return Err(format!("'{s}' is not a date that exists"));
    }
    Ok(n)
}

/// The day number of a Unix time in seconds, UTC. The caller reads the clock: this crate also
/// runs in a browser tab, where `std::time::SystemTime::now` isn't available.
pub fn day_of(unix_secs: i64) -> i64 {
    unix_secs.div_euclid(86_400)
}

impl SensorDef {
    /// Checks the dates and works out the due date. `what` names the field for messages.
    pub fn record(&self, what: &str, conversion: String) -> Result<SensorRecord, String> {
        let cal = if self.calibrated.is_empty() {
            None
        } else {
            Some(parse_date(&self.calibrated).map_err(|e| format!("{what}: sensor calibrated {e}"))?)
        };
        let due = match (self.due.is_empty(), self.interval_days) {
            (false, Some(_)) => return Err(format!("{what}: sensor has both due and interval_days. Give one")),
            (false, None) => Some(parse_date(&self.due).map_err(|e| format!("{what}: sensor due {e}"))?),
            (true, Some(n)) => {
                let c = cal.ok_or(format!("{what}: sensor interval_days needs a calibrated date to count from"))?;
                Some(c + n as i64)
            }
            (true, None) => None,
        };
        if let (Some(c), Some(d)) = (cal, due) {
            if d <= c {
                return Err(format!("{what}: sensor is due on or before the day it was calibrated"));
            }
        }
        Ok(SensorRecord {
            def: self.clone(),
            due_date: due.map(civil_from_days).unwrap_or_default(),
            conversion,
        })
    }
}

impl SensorRecord {
    /// Where this calibration stands on day `on` (a day number).
    pub fn status(&self, on: i64) -> Status {
        if let Ok(c) = parse_date(&self.def.calibrated) {
            if on < c {
                return Status::BeforeCalibration(c - on);
            }
        }
        match parse_date(&self.due_date) {
            Err(_) => Status::NoDueDate,
            Ok(d) if on > d => Status::PastDue(on - d),
            Ok(d) if d - on <= DUE_SOON_DAYS => Status::DueSoon(d - on),
            Ok(d) => Status::Current(d - on),
        }
    }

    /// One line naming the sensor: model and serial, whichever are given.
    pub fn label(&self) -> String {
        match (self.def.model.is_empty(), self.def.serial.is_empty()) {
            (false, false) => format!("{} s/n {}", self.def.model, self.def.serial),
            (false, true) => self.def.model.clone(),
            (true, false) => format!("s/n {}", self.def.serial),
            (true, true) => "sensor".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip_and_bad_ones_are_refused() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), "1970-01-01");
        assert_eq!(parse_date("2024-02-29").unwrap() - parse_date("2024-02-28").unwrap(), 1);
        assert_eq!(parse_date("2026-03-01").unwrap() - parse_date("2026-02-28").unwrap(), 1);
        assert_eq!(civil_from_days(parse_date("2026-11-29").unwrap()), "2026-11-29");
        for bad in ["2026-02-29", "2026-04-31", "2026-13-01", "26-01-01", "2026/01/01", "soon"] {
            assert!(parse_date(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn status_through_the_year() {
        let s = SensorDef {
            calibrated: "2026-03-02".into(),
            interval_days: Some(365),
            ..Default::default()
        };
        let r = s.record("stand.pc", String::new()).unwrap();
        assert_eq!(r.due_date, "2027-03-02");
        let day = |d: &str| parse_date(d).unwrap();
        assert_eq!(r.status(day("2026-11-29")), Status::Current(93));
        assert_eq!(r.status(day("2027-02-20")), Status::DueSoon(10));
        assert_eq!(r.status(day("2027-03-02")), Status::DueSoon(0));
        assert_eq!(r.status(day("2027-03-12")), Status::PastDue(10));
        assert_eq!(r.status(day("2026-03-01")), Status::BeforeCalibration(1));
        assert!(r.status(day("2027-03-12")).is_problem() && !r.status(day("2027-02-20")).is_problem());
    }

    #[test]
    fn contradictions_are_errors() {
        let both = SensorDef {
            calibrated: "2026-01-01".into(),
            due: "2027-01-01".into(),
            interval_days: Some(1),
            ..Default::default()
        };
        assert!(both.record("x", String::new()).unwrap_err().contains("both due and interval_days"));
        let no_start = SensorDef {
            interval_days: Some(30),
            ..Default::default()
        };
        assert!(no_start.record("x", String::new()).unwrap_err().contains("needs a calibrated date"));
        let backwards = SensorDef {
            calibrated: "2026-05-01".into(),
            due: "2026-04-01".into(),
            ..Default::default()
        };
        assert!(backwards.record("x", String::new()).unwrap_err().contains("due on or before"));
        let bad = SensorDef {
            calibrated: "2026-02-30".into(),
            ..Default::default()
        };
        assert!(bad.record("x", String::new()).unwrap_err().contains("not a date that exists"));
        assert_eq!(SensorDef::default().record("x", String::new()).unwrap().status(0), Status::NoDueDate);
    }
}

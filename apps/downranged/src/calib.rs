//! Calibration status of a mission's sensors, on a given day: today for a live run, the day it
//! was recorded for a recording. Used by `downranged calibration`, the warnings at start, and the
//! report.

use downrange_core::calib::{self, SensorRecord, Status};
use downrange_core::schema::Mission;

use crate::record::FileInfo;

pub struct Row<'a> {
    pub channel: &'a str,
    pub sensor: &'a SensorRecord,
    pub status: Status,
}

/// Every channel that names a sensor, with where its calibration stands on `day`.
pub fn rows(mission: &Mission, day: i64) -> Vec<Row<'_>> {
    mission
        .channels
        .iter()
        .filter_map(|c| {
            c.sensor.as_ref().map(|s| Row {
                channel: &c.name,
                sensor: s,
                status: s.status(day),
            })
        })
        .collect()
}

/// Today, from this computer's clock, UTC.
pub fn today() -> i64 {
    let secs = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    calib::day_of(secs)
}

/// The day a recording was made, from its first frame's wall-clock time.
pub fn recorded_on(info: &FileInfo) -> Option<i64> {
    info.first_rx_wall_ns.map(|ns| calib::day_of((ns / 1_000_000_000) as i64))
}

/// One warning line for each sensor that is past due, due within 30 days, or calibrated after
/// the day in question.
pub fn warnings(mission: &Mission, day: i64) -> Vec<String> {
    rows(mission, day)
        .into_iter()
        .filter(|r| r.status.is_problem() || matches!(r.status, Status::DueSoon(_)))
        .map(|r| format!("{} ({}): calibration {}", r.channel, r.sensor.label(), r.status.words()))
        .collect()
}

/// The rows as JSON, for `downranged calibration --json` and other programs.
pub fn json(mission: &Mission, day: i64) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = rows(mission, day)
        .into_iter()
        .map(|r| {
            serde_json::json!({
                "channel": r.channel,
                "sensor": r.sensor,
                "status": r.status.words(),
                "problem": r.status.is_problem(),
            })
        })
        .collect();
    serde_json::json!({ "as_of": calib::civil_from_days(day), "sensors": rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: &str = r#"
downrange_schema = 2
[mission]
name = "cal"
[[packet]]
id = 1
name = "stand"
  [[packet.field]]
  name = "pc"
  type = "u16"
  poly = [-12.5, 0.0312]
  unit = "bar"
    [packet.field.sensor]
    model = "Kulite ETM-375"
    serial = "8841-12"
    calibrated = "2026-03-02"
    interval_days = 365
  [[packet.field]]
  name = "lc"
  type = "f32"
  unit = "N"
    [packet.field.sensor]
    serial = "LC-7"
    calibrated = "2025-01-10"
    due = "2026-01-10"
  [[packet.field]]
  name = "tc"
  type = "f32"
"#;

    #[test]
    fn statuses_and_warnings_on_a_day() {
        let m = Mission::from_toml(M).unwrap();
        let day = calib::parse_date("2026-11-29").unwrap();
        let r = rows(&m, day);
        assert_eq!(r.len(), 2, "tc names no sensor");
        assert_eq!(r[0].sensor.conversion, "poly [-12.5, 0.0312], lowest power first");
        assert_eq!(r[1].sensor.conversion, "raw * 1 + 0");
        assert_eq!(r[0].status, Status::Current(93));
        assert_eq!(r[1].status, Status::PastDue(323));
        let w = warnings(&m, day);
        assert_eq!(w, ["stand.lc (s/n LC-7): calibration 323 days past due"]);
        let j = json(&m, day);
        assert_eq!(j["as_of"], "2026-11-29");
        assert_eq!(j["sensors"][0]["sensor"]["due_date"], "2027-03-02");
        assert_eq!(j["sensors"][0]["sensor"]["model"], "Kulite ETM-375");
    }

    #[test]
    fn a_bad_record_stops_the_mission_loading() {
        let bad = M.replace("due = \"2026-01-10\"", "due = \"2026-02-30\"");
        assert!(Mission::from_toml(&bad).unwrap_err().to_string().contains("stand.lc: sensor due"));
        let unknown = M.replace("serial = \"LC-7\"", "serial = \"LC-7\"\n    serail = \"x\"");
        assert!(Mission::from_toml(&unknown).is_err(), "a misspelt key is refused, not ignored");
    }
}

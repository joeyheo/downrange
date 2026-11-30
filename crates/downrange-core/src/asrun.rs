//! As-run record: what happened to a procedure during a run, written as it happens.
//!
//! The console appends one JSON object a line to `as-run/<date>-<time>.jsonl` in the workspace:
//! when each step was ticked and by whom, the value of its channel at that moment, steps that
//! ticked themselves, unticks, resets, notes, and limits changed in the limits window. Appended
//! line by line, so a crash loses nothing already written. `downranged as-run` turns a file into
//! a report, and `downranged report --as-run <file>` puts it in the flight report.

use serde::{Deserialize, Serialize};

/// The kinds of event, as written.
pub const KINDS: [&str; 8] = ["start", "tick", "untick", "auto", "reset", "note", "limits", "operator"];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Wall-clock time, UTC: 2026-11-29T21:40:12Z.
    pub utc: String,
    /// One of `KINDS`.
    pub kind: String,
    /// Mission time as the console showed it, such as "T-00:02:10" or "T+12.3 s".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub met: String,
    /// Vehicle time, seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t_vehicle_s: Option<f64>,
    /// Step number, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    /// The step's text, the note, what changed in the limits, or for "start" the mission name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The operator at the console when it happened, as they typed their name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// The step's channel and its value at that moment.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// "start" only: every step of the procedure, in order, so steps nobody touched show up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
}

/// UTC time of a Unix time in seconds, ISO 8601 to the second.
pub fn utc(unix_secs: i64) -> String {
    let day = unix_secs.div_euclid(86_400);
    let s = unix_secs.rem_euclid(86_400);
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        crate::calib::civil_from_days(day),
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

/// File name for a new record: `20261129-214012.jsonl`, from its first event's time.
pub fn file_name(unix_secs: i64) -> String {
    let t = utc(unix_secs);
    format!("{}-{}.jsonl", t[..10].replace('-', ""), t[11..19].replace(':', ""))
}

/// Read a record. A line that doesn't parse is an error naming the line, not skipped: an as-run
/// record with a hole in it should say so.
pub fn parse(text: &str) -> Result<Vec<Event>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let e: Event = serde_json::from_str(line).map_err(|e| format!("line {}: {e}", n + 1))?;
        if !KINDS.contains(&e.kind.as_str()) {
            return Err(format!("line {}: kind '{}' is not one of {}", n + 1, e.kind, KINDS.join(", ")));
        }
        out.push(e);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_names() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        let t = (crate::calib::parse_date("2026-11-29").unwrap() * 86_400) + 21 * 3600 + 40 * 60 + 12;
        assert_eq!(utc(t), "2026-11-29T21:40:12Z");
        assert_eq!(file_name(t), "20261129-214012.jsonl");
    }

    #[test]
    fn a_record_round_trips_and_bad_lines_are_named() {
        let e = Event {
            utc: "2026-11-29T21:40:12Z".into(),
            kind: "tick".into(),
            met: "T-00:02:10".into(),
            t_vehicle_s: Some(12.5),
            step: Some(3),
            text: "Tanks pressurised".into(),
            by: "Joey".into(),
            value: "prop.lox_tank_p: 2310.000 kPa".into(),
            steps: Vec::new(),
        };
        let line = serde_json::to_string(&e).unwrap();
        let back = parse(&format!("{line}\n\n{line}\n")).unwrap();
        assert_eq!(back, vec![e.clone(), e]);
        assert!(parse("{\"utc\":\"x\",\"kind\":\"tick\"}\nnot json\n").unwrap_err().starts_with("line 2"));
        assert!(parse("{\"utc\":\"x\",\"kind\":\"fire\"}").unwrap_err().contains("kind 'fire'"));
    }
}

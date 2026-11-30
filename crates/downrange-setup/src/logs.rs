//! Flight computer logs in a vendor's own CSV layout, recognised by their header, so they open
//! with the right names, units and states and no questions. Anything else goes to the general
//! importer (`infer::propose`), as before.
//!
//! - AltOS CSV export: what AltosUI writes for a TeleMega, TeleMetrum, EasyMega and the rest. The
//!   header is one comment line, `#version,serial,flight,call,time,state,state_name,...`, which
//!   the general importer would skip as a comment. Checked against two real exports from the same
//!   flight (Prometheus, Spaceport America Cup 2022, from RocketPy's data, MIT licence).
//!
//! - CATS ground station log: what a CATS Vega's ground station writes to its SD card,
//!   `link,ts[deciseconds],state,...`. Layout and state numbers from CATS's own firmware
//!   (github.com/catsystems/cats-embedded, `recorder.cpp` and `flight_fsm_e`). Checked against
//!   the 22 ground station logs of EuRoC 2023 (github.com/catsystems/euroc23-team-data).
//!
//! What a format doesn't say is left unsaid: a column whose unit isn't known from the format
//! stays without one, and the notes say which.

use crate::csv::{self, Table};
use crate::infer::{self, Confidence, Proposal, Role};

/// The general reader, or a known format when the header says it is one.
pub fn read(text: &str, name: &str) -> Result<(Table, Proposal), String> {
    if let Some(t) = altos(text) {
        let (table, notes, states) = t?;
        let mut p = infer::propose(&table, name);
        for c in p.columns.iter_mut() {
            if c.name == "state" {
                c.ty = "u8".into();
                c.role = Role::State;
                c.used = true;
                c.states = states.clone();
                c.confidence = Confidence::High;
                c.reason = "AltOS flight state".into();
            } else if c.name == "gps_locked" {
                c.ty = "u8".into();
                c.role = Role::State;
                c.states = vec![(0, "NO FIX".into()), (1, "LOCKED".into())];
                c.confidence = Confidence::High;
                c.reason = "AltOS GPS lock".into();
            } else if ["accel_", "gyro_", "mag_"].iter().any(|p| c.name.starts_with(p)) && c.role == Role::State {
                // A sensor that read 0 or 1 all flight is still a sensor, not an on/off state.
                c.ty = "f32".into();
                c.role = infer::role_of(&c.name, &c.unit);
                c.reason = "AltOS IMU reading; only 0 and 1 in this file".into();
                c.confidence = Confidence::Medium;
            } else if c.confidence != Confidence::High && !c.unit.is_empty() {
                c.confidence = Confidence::High;
            }
        }
        let mut all = notes;
        all.append(&mut p.notes);
        p.notes = all;
        return Ok((table, p));
    }
    if let Some(t) = cats(text) {
        let (table, notes, states) = t?;
        let mut p = infer::propose(&table, name);
        for c in p.columns.iter_mut() {
            let set: Option<(&str, Vec<(i64, String)>)> = match c.name.as_str() {
                "state" => Some(("CATS flight state", states.clone())),
                "link" => Some(("which ground station receiver heard it", vec![(1, "LINK 1".into()), (2, "LINK 2".into())])),
                "pyro1" | "pyro2" => Some(("pyro channel continuity", vec![(0, "NONE".into()), (1, "CONTINUITY".into())])),
                _ => None,
            };
            if let Some((why, states)) = set {
                c.ty = "u8".into();
                c.role = Role::State;
                c.used = true;
                c.states = states;
                c.reason = why.into();
                c.confidence = Confidence::High;
            } else if c.name == "errors" {
                c.ty = "u8".into();
                c.role = Role::Other;
                c.reason = "the flight computer's error bits, as sent".into();
                c.confidence = Confidence::High;
            } else if !c.unit.is_empty() {
                c.confidence = Confidence::High;
            }
        }
        let mut all = notes;
        all.append(&mut p.notes);
        p.notes = all;
        return Ok((table, p));
    }
    let table = csv::parse(text)?;
    let p = infer::propose(&table, name);
    Ok((table, p))
}

const CATS_START: &str = "link,ts[deciseconds],state,errors,lat[deg/10000],lon[deg/10000],altitude[m],velocity[m/s],battery[decivolts],pyro1,pyro2";

/// CATS flight states, `flight_fsm_e` in the flight computer's firmware.
pub const CATS_STATES: [&str; 8] = ["INVALID", "CALIBRATING", "READY", "THRUSTING", "COASTING", "DROGUE", "MAIN", "TOUCHDOWN"];

fn cats(text: &str) -> Option<Result<Parsed, String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !text.lines().next()?.trim().starts_with(CATS_START) {
        return None;
    }
    Some(cats_table(text))
}

fn cats_table(text: &str) -> Result<Parsed, String> {
    let raw = csv::parse(text.trim_start_matches('\u{feff}'))?;
    if raw.headers.len() < 11 {
        return Err("a CATS log with fewer than 11 columns".into());
    }
    // Both receivers log every packet they hear, so most packets are in the file twice, and the
    // two arrive with different delays. Keep the first copy and put the rest in time order. The
    // timestamp is 15 bits of deciseconds and wraps at 3276.8 s.
    let mut seen = std::collections::HashSet::new();
    let (mut dups, mut wraps, mut bad) = (0usize, 0u32, 0usize);
    let (mut last, mut add) = (None::<i64>, 0i64);
    let mut out: Vec<(i64, Vec<String>)> = Vec::new();
    for r in &raw.rows {
        let Ok(ts) = r[1].trim().parse::<i64>() else {
            bad += 1;
            continue;
        };
        if let Some(l) = last {
            if ts + add < l - 16_384 {
                add += 32_768;
                wraps += 1;
            }
        }
        let t = ts + add;
        last = Some(t);
        if !seen.insert((t, r[2..].to_vec())) {
            dups += 1;
            continue;
        }
        let num = |i: usize| r[i].trim().parse::<f64>().ok();
        let (lat, lon) = (num(4), num(5));
        let fix = !(lat == Some(0.0) && lon == Some(0.0));
        let scaled = |v: Option<f64>, k: f64| v.filter(|_| fix).map(|v| format!("{}", v / k)).unwrap_or_default();
        out.push((
            t,
            vec![
                format!("{:.1}", t as f64 / 10.0),
                r[0].trim().into(),
                r[2].trim().into(),
                r[3].trim().into(),
                scaled(lat, 1e4),
                scaled(lon, 1e4),
                r[6].trim().into(),
                r[7].trim().into(),
                num(8).map(|v| format!("{}", v / 10.0)).unwrap_or_default(),
                r[9].trim().into(),
                r[10].trim().into(),
            ],
        ));
    }
    out.sort_by_key(|(t, _)| *t);
    let mut notes = vec![format!(
        "Read as a CATS ground station log: {} packets{}.",
        out.len(),
        if dups > 0 {
            format!(", after dropping {dups} heard by both receivers")
        } else {
            String::new()
        }
    )];
    if wraps > 0 {
        notes.push(format!("The 15-bit timestamp wrapped {wraps} time(s); times run on past 3276.8 s."));
    }
    if bad > 0 {
        notes.push(format!("{bad} rows had no readable timestamp and were left out."));
    }
    notes.push("Latitude and longitude of 0, 0 mean no GPS fix, and are left empty.".into());
    let headers = [
        "time [s]",
        "link",
        "state",
        "errors",
        "gps_lat [deg]",
        "gps_lon [deg]",
        "altitude [m]",
        "velocity [m/s]",
        "batt_v [V]",
        "pyro1",
        "pyro2",
    ];
    let states = CATS_STATES.iter().enumerate().map(|(i, s)| (i as i64, s.to_string())).collect();
    let table = Table {
        delimiter: ',',
        headers: headers.iter().map(|h| h.to_string()).collect(),
        headers_invented: false,
        units_row: None,
        rows: out.into_iter().map(|(_, r)| r).collect(),
        comments: raw.comments,
        ragged: raw.ragged,
        decimal_comma: false,
    };
    Ok((table, notes, states))
}

const ALTOS_START: &str = "#version,serial,flight,call,time,state,state_name";

/// AltOS column, its name here and its unit. None: left out, with the reason.
fn altos_column(name: &str, after_gps: bool) -> Result<(&'static str, &'static str), &'static str> {
    Ok(match name {
        "time" => ("time", "s"),
        "state" => ("state", ""),
        "acceleration" => ("accel", "m/s^2"),
        "pressure" => ("pressure", "Pa"),
        "altitude" if after_gps => ("gps_alt", "m"),
        "altitude" => ("baro_alt", "m"),
        "height" => ("height", "m"),
        "speed" => ("speed", "m/s"),
        "temperature" => ("temperature", "degC"),
        "drogue_voltage" => ("drogue_v", "V"),
        "main_voltage" => ("main_v", "V"),
        "battery_voltage" => ("batt_v", "V"),
        "pyro" => ("pyro_v", "V"),
        "igniter_a" => ("igniter_a_v", "V"),
        "igniter_b" => ("igniter_b_v", "V"),
        "igniter_c" => ("igniter_c_v", "V"),
        "igniter_d" => ("igniter_d_v", "V"),
        "tilt" => ("tilt", "deg"),
        "accel_x" => ("accel_x", ""),
        "accel_y" => ("accel_y", ""),
        "accel_z" => ("accel_z", ""),
        "gyro_roll" => ("gyro_roll", ""),
        "gyro_pitch" => ("gyro_pitch", ""),
        "gyro_yaw" => ("gyro_yaw", ""),
        "mag_x" => ("mag_x", ""),
        "mag_y" => ("mag_y", ""),
        "mag_z" => ("mag_z", ""),
        "locked" => ("gps_locked", ""),
        "nsat" => ("gps_nsat", ""),
        "latitude" => ("gps_lat", "deg"),
        "longitude" => ("gps_lon", "deg"),
        "pad_dist" => ("pad_dist", "m"),
        "pad_range" => ("pad_range", "m"),
        "pad_az" => ("pad_az", "deg"),
        "pad_el" => ("pad_el", "deg"),
        "version" | "serial" | "flight" | "call" => return Err("in the notes"),
        "state_name" => return Err("the state's name; the state column carries it"),
        "connected" => return Err("radio link flag"),
        "year" | "month" | "day" | "hour" | "minute" | "second" => return Err("GPS date; the first fix's is in the notes"),
        "pdop" | "hdop" | "vdop" => return Err("GPS dilution"),
        s if s.starts_with("sat") && s[3..].chars().all(|c| c.is_ascii_digit()) => return Err("per-satellite signal"),
        _ => return Err("not a column this reader knows"),
    })
}

/// AltOS writes this for a value it doesn't have, as in hdop before a fix.
const ALTOS_NONE: &str = "2147483647";

type Parsed = (Table, Vec<String>, Vec<(i64, String)>);

fn altos(text: &str) -> Option<Result<Parsed, String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first = text.lines().next()?;
    if !first.trim().starts_with(ALTOS_START) {
        return None;
    }
    Some(altos_table(text))
}

fn altos_table(text: &str) -> Result<Parsed, String> {
    // Take the '#' off the header so the CSV reader sees it as one.
    let body = text.trim_start_matches('\u{feff}').trim_start().trim_start_matches('#');
    let raw = csv::parse(body)?;
    let mut keep: Vec<(usize, String)> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut no_unit: Vec<&str> = Vec::new();
    let mut seen_lon = false;
    let at = |n: &str| raw.headers.iter().position(|h| h == n);
    for (i, h) in raw.headers.iter().enumerate() {
        if h == "longitude" {
            seen_lon = true;
        }
        match altos_column(h, seen_lon) {
            Ok((name, unit)) => {
                if unit.is_empty() && !matches!(name, "state" | "gps_locked" | "gps_nsat") {
                    no_unit.push(name);
                }
                keep.push((i, if unit.is_empty() { name.to_string() } else { format!("{name} [{unit}]") }));
            }
            Err("not a column this reader knows") => unknown.push(h.clone()),
            Err(_) => {}
        }
    }
    let locked = at("locked");
    let gps: Vec<usize> = ["latitude", "longitude"]
        .iter()
        .filter_map(|n| at(n))
        .chain(
            // The second altitude column is GPS altitude.
            raw.headers.iter().enumerate().filter(|(_, h)| *h == "altitude").map(|(i, _)| i).nth(1),
        )
        .collect();
    let rows: Vec<Vec<String>> = raw
        .rows
        .iter()
        .map(|r| {
            let no_fix = locked.is_some_and(|l| r[l].trim() == "0");
            keep.iter()
                .map(|(i, _)| {
                    let c = r[*i].trim();
                    if c == ALTOS_NONE || c.starts_with(&format!("{ALTOS_NONE}.")) || (no_fix && gps.contains(i)) {
                        String::new()
                    } else {
                        c.to_string()
                    }
                })
                .collect()
        })
        .collect();
    let first = raw.rows.first().ok_or("the file has a header and no rows")?;
    let cell = |n: &str| at(n).map(|i| first[i].trim().to_string()).unwrap_or_default();
    let mut notes = vec![format!(
        "Read as an AltOS CSV export: serial {}, flight {}, callsign {}, log format {}.",
        cell("serial"),
        cell("flight"),
        cell("call"),
        cell("version")
    )];
    if let Some(r) = raw.rows.iter().find(|r| locked.is_none_or(|l| r[l].trim() == "1")) {
        let g = |n: &str| at(n).map(|i| r[i].trim().to_string()).unwrap_or_default();
        if !g("year").is_empty() {
            notes.push(format!(
                "First GPS fix: {}-{:0>2}-{:0>2} {:0>2}:{:0>2}:{:0>2} UTC.",
                g("year"),
                g("month"),
                g("day"),
                g("hour"),
                g("minute"),
                g("second")
            ));
        }
    }
    if !no_unit.is_empty() {
        notes.push(format!(
            "The export doesn't say the units of {}, so they have none here. Add them in mission.toml if you know them.",
            no_unit.join(", ")
        ));
    }
    if !unknown.is_empty() {
        notes.push(format!("Left out, not known to this reader: {}.", unknown.join(", ")));
    }
    let states = crate::altos::FLIGHT_STATES
        .iter()
        .enumerate()
        .map(|(i, s)| (i as i64, s.to_ascii_uppercase()))
        .collect();
    let table = Table {
        delimiter: raw.delimiter,
        headers: keep.into_iter().map(|(_, h)| h).collect(),
        headers_invented: false,
        units_row: None,
        rows,
        comments: raw.comments,
        ragged: raw.ragged,
        decimal_comma: false,
    };
    Ok((table, notes, states))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header and two rows of the real TeleMetrum export, as AltosUI wrote them.
    const TELEMETRUM: &str = "#version,serial,flight,call,time,state,state_name,acceleration,pressure,altitude,height,speed,temperature,drogue_voltage,main_voltage,battery_voltage,connected,locked,nsat,latitude,longitude,altitude,year,month,day,hour,minute,second,pad_dist,pad_range,pad_az,pad_el,pdop,hdop,vdop,sat01,sat02\n\
6, 5115, 1,VA3NPN,    -0.30, 3,   boost,   -0.00,  86444.00, 1319.67,   -0.19,    0.00, 33.9, 0.00, 0.00, 3.87, 1, 1, 11,  32.9395046,-106.9114515,  1390.0, 2022,  6, 24, 15, 17, 16,        0,        0,   0,   0,   1.4,2147483647.0,2147483647.0,  0, 36\n\
6, 5115, 1,VA3NPN,    -0.29, 3,   boost,    0.10,  86440.00, 1320.00,   -0.10,    0.50, 33.9, 0.00, 0.00, 3.87, 1, 0,  0,   0.0000000,   0.0000000,     0.0, 2022,  6, 24, 15, 17, 16,        0,        0,   0,   0,   1.4,2147483647.0,2147483647.0,  0, 36\n";

    #[test]
    fn an_altos_export_opens_with_names_units_and_states() {
        let (t, p) = read(TELEMETRUM, "flight").unwrap();
        assert_eq!(p.time.index.map(|i| t.headers[i].as_str()), Some("time [s]"));
        let col = |n: &str| {
            p.columns
                .iter()
                .find(|c| c.name == n)
                .unwrap_or_else(|| panic!("{n}: {:?}", p.columns.iter().map(|c| &c.name).collect::<Vec<_>>()))
        };
        assert_eq!((col("height").unit.as_str(), col("pressure").unit.as_str()), ("m", "Pa"));
        assert_eq!((col("baro_alt").unit.as_str(), col("gps_alt").unit.as_str()), ("m", "m"));
        let s = col("state");
        assert_eq!((s.ty.as_str(), s.role), ("u8", Role::State));
        assert!(s.states.contains(&(3, "BOOST".into())) && s.states.contains(&(8, "LANDED".into())));
        assert!(!t.headers.iter().any(|h| h.starts_with("sat") || h.contains("dop") || h == "year"));
        // No fix on the second row: its zeros are not a position.
        let lat = t.headers.iter().position(|h| h == "gps_lat [deg]").unwrap();
        assert_eq!((t.rows[0][lat].as_str(), t.rows[1][lat].as_str()), ("32.9395046", ""));
        assert!(p.notes[0].contains("serial 5115, flight 1, callsign VA3NPN"), "{:?}", p.notes);
        assert!(p.notes.iter().any(|n| n.contains("2022-06-24 15:17:16 UTC")), "{:?}", p.notes);
    }

    /// Four rows of EuRoC 2023's 01_astg/GS_log_main_1.csv (GPL-3.0, CATS), and one made-up row
    /// after the timestamp wraps.
    const CATS: &str = "link,ts[deciseconds],state,errors,lat[deg/10000],lon[deg/10000],altitude[m],velocity[m/s],battery[decivolts],pyro1,pyro2\n\
1,992,3,0,393897,-82899,0,5,99,0,0\n\
2,992,3,0,393897,-82899,0,5,99,0,0\n\
1,994,3,0,0,0,12,40,99,0,0\n\
2,993,3,0,393897,-82899,3,22,99,0,0\n\
1,32767,5,0,393900,-82890,1500,-20,98,1,1\n\
1,5,6,0,393901,-82891,1400,-18,98,1,1\n";

    #[test]
    fn a_cats_ground_station_log_is_deduplicated_sorted_and_scaled() {
        let (t, p) = read(CATS, "gs").unwrap();
        assert_eq!(t.rows.len(), 5, "the second copy of ts 992 goes");
        let col = |n: &str| t.headers.iter().position(|h| h == n).unwrap();
        let times: Vec<&str> = t.rows.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(times, ["99.2", "99.3", "99.4", "3276.7", "3277.3"]);
        assert_eq!(t.rows[0][col("gps_lat [deg]")], "39.3897");
        assert_eq!(t.rows[0][col("gps_lon [deg]")], "-8.2899");
        assert_eq!(t.rows[2][col("gps_lat [deg]")], "", "0, 0 is no fix");
        assert_eq!(t.rows[0][col("batt_v [V]")], "9.9");
        let state = p.columns.iter().find(|c| c.name == "state").unwrap();
        assert_eq!(
            (state.ty.as_str(), state.states[3].1.as_str(), state.states[7].1.as_str()),
            ("u8", "THRUSTING", "TOUCHDOWN")
        );
        assert_eq!(p.time.index, Some(0));
        assert!(p.notes[0].contains("after dropping 1 heard by both"), "{:?}", p.notes);
        assert!(p.notes.iter().any(|n| n.contains("wrapped 1 time")), "{:?}", p.notes);
    }

    #[test]
    fn other_files_go_to_the_general_reader() {
        let (t, p) = read("# a comment\ntime_s,pc_psi\n0,1\n0.1,2\n", "x").unwrap();
        assert_eq!(t.headers, ["time_s", "pc_psi"]);
        assert!(!p.notes.iter().any(|n| n.contains("AltOS")));
    }
}

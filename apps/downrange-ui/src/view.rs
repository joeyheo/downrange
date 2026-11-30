//! View model: every decision about what the operator is told, as plain functions.
//! No drawing here. The drawing code in `main.rs` only lays these results out,
//! so the words and colours an operator sees are covered by tests.

use downrange_core::analysis::{EventRec, PredictionRec, SeriesRole, TransitionRec, Validity};
use downrange_core::ipc::{Health, Hello, ANA_FAILED, ANA_OFF, ANA_ON, REC_FAILED, REC_OFF, REC_ON, TIME_GPS, TIME_GPS_WAITING};
use downrange_core::quality;

use crate::link::Conn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Good,
    Normal,
    Dim,
    Warn,
    Bad,
    /// Reserved for predicted quantities.
    Predicted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub text: String,
    pub level: Level,
}

fn st(text: impl Into<String>, level: Level) -> Status {
    Status { text: text.into(), level }
}

/// A channel whose newest sample is this far behind the newest vehicle time is shown as stale.
pub const STALE_US: i64 = 2_000_000;

/// Whether the daemon is reachable and what it is serving.
pub fn connection(conn: &Conn, hello: Option<&Hello>, addr: &str) -> Vec<Status> {
    match (conn, hello) {
        (Conn::Connected, Some(h)) => {
            let source = if h.source == "replay" {
                st("REPLAY", Level::Warn)
            } else {
                st("LIVE", Level::Good)
            };
            vec![st(h.mission.clone(), Level::Normal), source]
        }
        (Conn::Lost(why), had) => {
            let mut v = vec![st(format!("DAEMON NOT CONNECTED ({addr}): {why}. Retrying."), Level::Bad)];
            if had.is_some() {
                v.push(st("Values below are the last ones received.", Level::Warn));
            }
            v
        }
        _ => vec![st(format!("connecting to {addr}"), Level::Warn)],
    }
}

/// Whether telemetry is arriving.
pub fn telemetry(h: &Health) -> Status {
    if h.rx_frames == 0 {
        st("NO TELEMETRY YET", Level::Warn)
    } else if h.rx_age_ms > 1000 {
        st(format!("NO TELEMETRY FOR {:.1} s", h.rx_age_ms as f64 / 1000.0), Level::Bad)
    } else {
        st("telemetry flowing", Level::Good)
    }
}

/// Recorder state. A failed recorder is never shown as anything but failed.
pub fn recorder(h: &Health) -> Status {
    match h.rec_state {
        REC_ON if h.rec_segments > 1 => st(
            format!(
                "RECORDING (resumed, file {} of this session; {} frames were not saved)",
                h.rec_segments, h.rec_dropped
            ),
            Level::Warn,
        ),
        REC_ON if h.rec_dropped > 0 => st(format!("RECORDING ({} frames were not saved)", h.rec_dropped), Level::Warn),
        REC_ON => st("RECORDING", Level::Good),
        REC_FAILED => st(
            format!("RECORDING FAILED: data is NOT being saved ({} frames lost so far)", h.rec_dropped),
            Level::Bad,
        ),
        REC_OFF => st("NOT RECORDING", Level::Warn),
        other => st(format!("recorder state {other}"), Level::Warn),
    }
}

/// Analysis module state.
pub fn analysis(h: &Health, module: Option<&str>) -> Status {
    match (h.ana_state, module) {
        (ANA_ON, Some(m)) if h.ana_dropped > 0 => st(format!("{m}: running, {} input samples skipped under load", h.ana_dropped), Level::Warn),
        (ANA_ON, Some(m)) => st(format!("{m}: running"), Level::Good),
        (ANA_FAILED, m) => st(
            format!(
                "{}: FAILED and stopped. Telemetry and recording are unaffected. Estimates and predictions below are frozen.",
                m.unwrap_or("analysis")
            ),
            Level::Bad,
        ),
        (ANA_OFF, _) | (_, None) => st("no analysis module configured", Level::Dim),
        (other, Some(m)) => st(format!("{m}: state {other}"), Level::Warn),
    }
}

/// Vehicle clock notes worth the operator's attention. Empty when the clock has behaved.
pub fn clock(h: &Health) -> Option<Status> {
    let drift = h.clock_drift_ppb as i64;
    if h.clock_epochs > 0 {
        Some(st(
            format!(
                "vehicle clock reset {} time(s): time axis across each reset is aligned by the host clock",
                h.clock_epochs
            ),
            Level::Warn,
        ))
    } else if drift >= 1_000_000_000 {
        // Ten times, sixty times: a simulator or a replay sped up, not a clock going wrong.
        let speed = 1.0 + drift as f64 / 1e9;
        Some(st(
            format!("vehicle clock runs {speed:.0} times faster than this computer, as a sped-up simulator or replay does"),
            Level::Dim,
        ))
    } else if drift.abs() > 1_000_000 {
        Some(st(
            format!("vehicle clock runs {:+.2}% against this computer", drift as f64 / 1e7),
            Level::Warn,
        ))
    } else {
        None
    }
}

/// Where UTC comes from, when the daemon has a GPS time source. None: this computer's clock, nothing to say.
pub fn time_source(h: &Health) -> Option<Status> {
    match h.time_source {
        TIME_GPS => {
            let ms = h.time_offset_us as i64 as f64 / 1e3;
            let side = if ms >= 0.0 { "ahead of" } else { "behind" };
            let level = if ms.abs() > 1000.0 { Level::Warn } else { Level::Good };
            Some(st(
                format!("time: GPS. This computer is {:.0} ms {side} it; UTC clocks are corrected", ms.abs()),
                level,
            ))
        }
        TIME_GPS_WAITING => Some(st("time: GPS has no fix. Clocks are this computer's, uncorrected", Level::Warn)),
        _ => None,
    }
}

/// This computer's clock minus GPS UTC in seconds, while the GPS is giving time.
pub fn gps_offset_s(h: &Health) -> Option<f64> {
    (h.time_source == TIME_GPS).then_some(h.time_offset_us as i64 as f64 * 1e-6)
}

/// Fixed-width text for a value. Never panics, never shows a non-finite number as a number.
pub fn format_value(v: f64) -> String {
    if v.is_nan() {
        format!("{:>12}", "NaN")
    } else if v.is_infinite() {
        format!("{:>12}", if v > 0.0 { "+inf" } else { "-inf" })
    } else if v != 0.0 && (v.abs() >= 1e8 || v.abs() < 1e-3) {
        format!("{v:>12.3e}")
    } else {
        format!("{v:>12.3}")
    }
}

/// A value as an operator reads it: at the channel's own precision when it has one (an integer
/// field never shows decimals), otherwise three significant figures, and whole numbers from 100
/// up. Never panics; a non-finite value is never shown as a number.
pub fn number(v: f64, decimals: Option<u8>) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "+inf" } else { "-inf" }.into();
    }
    let d = match decimals {
        Some(d) => d.min(9) as usize,
        // Exactly zero, with no precision of its own, is just 0.
        None if v == 0.0 => return "0".into(),
        None if v != 0.0 && (v.abs() >= 1e8 || v.abs() < 1e-3) => return format!("{v:.2e}"),
        None => match v.abs() {
            a if a >= 100.0 => 0,
            a if a >= 10.0 => 1,
            a if a >= 1.0 => 2,
            _ => 3,
        },
    };
    let s = format!("{v:.d$}");
    // "-0" and "-0.00" are zero.
    if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') {
        s[1..].to_string()
    } else {
        s
    }
}

/// A state name as people read it: "DRIVER_CHANGE" becomes "DRIVER CHANGE". Conditions and
/// files keep the name as written; only the screen changes.
pub fn state(name: &str) -> String {
    name.replace('_', " ")
}

/// Short names written in capitals when a channel name is tidied for display.
const ACRONYMS: &[&str] = &[
    "ac", "adc", "ams", "apps", "bms", "bspd", "can", "cvt", "dc", "ecu", "fl", "fr", "gnss", "gps", "hv", "id", "imd", "imu", "lv", "met", "mppt",
    "pwm", "rl", "rpm", "rr", "rssi", "rx", "snr", "soc", "tps", "tx", "utc",
];

/// The name a person reads: the mission file's `label`, or the field name tidied, so
/// `oil_temp` reads "Oil temp", `gps_sats` "GPS sats" and `cell_v_max` "Cell V max".
pub fn label(info: &downrange_core::schema::ChannelInfo) -> String {
    match &info.label {
        Some(l) if !l.trim().is_empty() => l.trim().to_string(),
        _ => tidy(info.name.split_once('.').map_or(info.name.as_str(), |(_, f)| f)),
    }
}

pub fn tidy(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for w in name.split(['_', ' ']).filter(|w| !w.is_empty()) {
        let lower = w.to_ascii_lowercase();
        words.push(
            if ACRONYMS.contains(&lower.as_str()) || (w.len() == 1 && w.chars().all(|c| c.is_ascii_alphabetic())) {
                w.to_ascii_uppercase()
            } else if w.chars().any(|c| c.is_ascii_uppercase()) {
                // Someone chose the case already: keep it.
                w.to_string()
            } else {
                lower
            },
        );
    }
    if let Some(first) = words.first_mut() {
        if first.chars().all(|c| !c.is_ascii_uppercase()) {
            let mut c = first.chars();
            if let Some(f) = c.next() {
                *first = f.to_uppercase().chain(c).collect();
            }
        }
    }
    if words.is_empty() {
        name.to_string()
    } else {
        words.join(" ")
    }
}

/// A unit as it is printed, not as it is typed in a mission file: degC is °C, m/s^2 is m/s²,
/// kohm is kΩ. Anything not recognised is left as it is.
pub fn unit(u: &str) -> String {
    let t = u.trim();
    let whole = match t {
        "degC" | "deg C" => Some("°C"),
        "degF" | "deg F" => Some("°F"),
        "deg" | "degrees" => Some("°"),
        "ohm" | "ohms" => Some("Ω"),
        "kohm" | "kohms" => Some("kΩ"),
        "Mohm" | "Mohms" => Some("MΩ"),
        "mohm" | "mohms" => Some("mΩ"),
        "us" => Some("µs"),
        "uA" => Some("µA"),
        "uV" => Some("µV"),
        "percent" | "pct" => Some("%"),
        _ => None,
    };
    if let Some(w) = whole {
        return w.to_string();
    }
    t.replace("deg/s^2", "°/s²")
        .replace('*', "·")
        .replace("deg/s", "°/s")
        .replace("degC", "°C")
        .replace("^-1", "⁻¹")
        .replace("^2", "²")
        .replace("^3", "³")
}

/// How a measured value should be coloured: invalid beats stale beats flagged.
pub fn value_level(v: f64, q: u8, age_us: i64) -> Level {
    if !v.is_finite() || q & quality::NON_FINITE != 0 {
        Level::Bad
    } else if age_us > STALE_US {
        Level::Dim
    } else if q != 0 {
        Level::Warn
    } else {
        Level::Normal
    }
}

pub fn quality_text(q: u8) -> String {
    let mut parts = vec![];
    if q & quality::NON_FINITE != 0 {
        parts.push("value is not a finite number");
    }
    if q & quality::AFTER_GAP != 0 {
        parts.push("first sample after lost packets");
    }
    if q & quality::EPOCH_START != 0 {
        parts.push("first sample after a vehicle clock reset");
    }
    if parts.is_empty() {
        "good".into()
    } else {
        parts.join("; ")
    }
}

/// Current phase or mode reported by the analysis module.
pub fn phase(transitions: &[TransitionRec]) -> Option<&str> {
    transitions.last().map(|t| t.to.as_str())
}

#[derive(Debug, Clone, PartialEq)]
pub struct PredictionView {
    pub headline: String,
    pub detail: String,
    pub status: Status,
    /// Draw it on plots as a current prediction.
    pub current: bool,
}

/// What to say about the newest prediction at vehicle time `now_us`.
pub fn prediction(p: Option<&PredictionRec>, now_us: i64) -> PredictionView {
    let Some(p) = p else {
        return PredictionView {
            headline: "no prediction".into(),
            detail: "The model issues predictions only when it applies.".into(),
            status: st("none", Level::Dim),
            current: false,
        };
    };
    let age_s = (now_us - p.t_made_us) as f64 * 1e-6;
    let name = p.quantity.replace('_', " ");
    let numbers = format!("{name} {:.1} {} +/- {:.1} (2 sigma)", p.value, p.unit, 2.0 * p.sigma);
    let detail = format!(
        "made at T+ {:.2} s by {} from {} ({}). The band is conditional on the model and its inputs being right.",
        p.t_made_us as f64 * 1e-6,
        p.model,
        p.estimator,
        p.method
    );
    if p.validity == Validity::NotApplicable {
        return PredictionView {
            headline: format!("{name}: not applicable"),
            detail: p.reason.clone(),
            status: st("not applicable", Level::Dim),
            current: false,
        };
    }
    if now_us > p.stale_after_us {
        return PredictionView {
            headline: format!("last {numbers}"),
            detail,
            status: st(format!("STALE: made {age_s:.1} s ago, no longer updated"), Level::Dim),
            current: false,
        };
    }
    let eta = format!("in {:.1} s +/- {:.1}", (p.eta_s - age_s).max(0.0), 2.0 * p.eta_sigma_s);
    match p.validity {
        Validity::Suspect => PredictionView {
            headline: format!("{numbers}, {eta}"),
            detail,
            status: st(format!("SUSPECT: {}", p.reason), Level::Warn),
            current: true,
        },
        _ => PredictionView {
            headline: format!("{numbers}, {eta}"),
            detail,
            status: st("valid", Level::Predicted),
            current: true,
        },
    }
}

/// One-line state of a monitor event at vehicle time `now_us`.
pub fn event_state(e: &EventRec, now_us: i64) -> Status {
    let since = (now_us - e.t_last_us) as f64 * 1e-6;
    if since < 3.0 {
        st(format!("OPEN since T+ {:.2} s", e.t_detect_us as f64 * 1e-6), Level::Bad)
    } else {
        st(
            format!(
                "T+ {:.2} s to {:.2} s (quiet for {since:.0} s)",
                e.t_detect_us as f64 * 1e-6,
                e.t_last_us as f64 * 1e-6
            ),
            Level::Warn,
        )
    }
}

/// The evidence behind an event, as lines of text. Numbers only. Interpretation is listed separately as candidates.
pub fn event_evidence(e: &EventRec) -> Vec<String> {
    vec![
        format!("claim: {} (detector {})", e.claim, e.detector),
        format!(
            "onset about T+ {:.2} s, detected T+ {:.2} s, last fired T+ {:.2} s ({} re-fires)",
            e.t_onset_us as f64 * 1e-6,
            e.t_detect_us as f64 * 1e-6,
            e.t_last_us as f64 * 1e-6,
            e.refires
        ),
        format!("statistic {:.2} crossed threshold {:.1}", e.statistic, e.threshold),
        format!("rule: {}", e.rule),
        format!(
            "over {} samples the mean residual was {:+.2} {} ({:+.2} sigma)",
            e.samples, e.mean_residual, e.residual_unit, e.mean_residual_sigmas
        ),
        format!("channels: {}; estimator {}; {}", e.channels.join(", "), e.estimator, e.context),
    ]
}

/// Estimated series that overlay a measured channel: (estimate id, sigma id).
pub fn overlay_for(hello: &Hello, channel_name: &str) -> Option<(usize, Option<usize>)> {
    let of = |role: SeriesRole| {
        hello
            .estimated
            .iter()
            .position(|s| s.role == role && s.of.as_deref() == Some(channel_name))
    };
    of(SeriesRole::Estimate).map(|e| (e, of(SeriesRole::Sigma)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_at_the_channel_s_precision() {
        assert_eq!(number(10880.0, Some(0)), "10880");
        assert_eq!(number(2.0, Some(0)), "2");
        assert_eq!(number(12.3456, Some(2)), "12.35");
        assert_eq!(number(-0.0001, Some(2)), "0.00");
        // A float with no precision of its own: three significant figures.
        assert_eq!(number(39.8, None), "39.8");
        assert_eq!(number(5.6041, None), "5.60");
        assert_eq!(number(1797.19, None), "1797");
        assert_eq!(number(138.2, None), "138");
        assert_eq!(number(0.704, None), "0.704");
        assert_eq!(number(f64::NAN, Some(0)), "NaN");
        assert!(number(2.5e-7, None).contains('e'));
    }

    #[test]
    fn names_and_units_read_as_words() {
        assert_eq!(tidy("oil_temp"), "Oil temp");
        assert_eq!(tidy("gps_sats"), "GPS sats");
        assert_eq!(tidy("cell_v_max"), "Cell V max");
        assert_eq!(tidy("team_id"), "Team ID");
        assert_eq!(tidy("rpm"), "RPM");
        assert_eq!(tidy("pc"), "Pc");
        assert_eq!(tidy("TEAM_ID"), "TEAM ID");
        assert_eq!(tidy("travel_rr"), "Travel RR");
        assert_eq!(state("DRIVER_CHANGE"), "DRIVER CHANGE");
        assert_eq!(state("LOCKED"), "LOCKED");
        assert_eq!(unit("degC"), "°C");
        assert_eq!(unit("m/s^2"), "m/s²");
        assert_eq!(unit("W/m^2"), "W/m²");
        assert_eq!(unit("deg/s"), "°/s");
        assert_eq!(unit("kohm"), "kΩ");
        assert_eq!(unit("bar"), "bar");
        assert_eq!(unit("N*s"), "N·s");
        assert_eq!(number(0.0, None), "0");
        let mut c = downrange_core::schema::ChannelInfo::plain(0, "engine.oil_temp", "degC");
        assert_eq!(label(&c), "Oil temp");
        c.label = Some("Oil temperature".into());
        assert_eq!(label(&c), "Oil temperature");
    }
    use downrange_core::analysis::{Candidate, SeriesInfo};
    use downrange_core::schema::ChannelInfo;

    fn hello(source: &str) -> Hello {
        Hello {
            protocol: 2,
            mission: "demo".into(),
            channels: vec![ChannelInfo::plain(0, "baro.alt", "m")],
            health_fields: vec![],
            source: source.into(),
            estimated: vec![
                SeriesInfo {
                    id: 0,
                    name: "est.alt".into(),
                    unit: "m".into(),
                    role: SeriesRole::Estimate,
                    of: Some("baro.alt".into()),
                    producer: "kf".into(),
                },
                SeriesInfo {
                    id: 1,
                    name: "est.alt_sigma".into(),
                    unit: "m".into(),
                    role: SeriesRole::Sigma,
                    of: Some("baro.alt".into()),
                    producer: "kf".into(),
                },
                SeriesInfo {
                    id: 2,
                    name: "est.vel".into(),
                    unit: "m/s".into(),
                    role: SeriesRole::Estimate,
                    of: None,
                    producer: "kf".into(),
                },
            ],
            analysis: None,
            daemon_version: String::new(),
        }
    }

    #[test]
    fn a_failed_recorder_is_shown_as_failed_and_nothing_else() {
        let h = Health {
            rec_state: REC_FAILED,
            rec_dropped: 420,
            rec_frames: 1000,
            ..Default::default()
        };
        let s = recorder(&h);
        assert_eq!(s.level, Level::Bad);
        assert!(s.text.contains("RECORDING FAILED") && s.text.contains("NOT being saved") && s.text.contains("420"));
        assert_eq!(
            recorder(&Health {
                rec_state: REC_ON,
                ..Default::default()
            }),
            st("RECORDING", Level::Good)
        );
        assert_eq!(
            recorder(&Health {
                rec_state: REC_OFF,
                ..Default::default()
            })
            .level,
            Level::Warn
        );
        // Recovered recordings still tell the operator that data was lost.
        let resumed = recorder(&Health {
            rec_state: REC_ON,
            rec_segments: 2,
            rec_dropped: 77,
            ..Default::default()
        });
        assert_eq!(resumed.level, Level::Warn);
        assert!(resumed.text.contains("77") && resumed.text.contains("resumed"));
        assert_eq!(
            recorder(&Health {
                rec_state: REC_ON,
                rec_dropped: 5,
                ..Default::default()
            })
            .level,
            Level::Warn
        );
        assert_eq!(
            recorder(&Health {
                rec_state: 9,
                ..Default::default()
            })
            .level,
            Level::Warn
        );
    }

    #[test]
    fn connection_and_telemetry_states() {
        let h = hello("live");
        assert_eq!(connection(&Conn::Connected, Some(&h), "x")[1], st("LIVE", Level::Good));
        assert_eq!(connection(&Conn::Connected, Some(&hello("replay")), "x")[1], st("REPLAY", Level::Warn));
        let lost = connection(&Conn::Lost("connection refused".into()), Some(&h), "127.0.0.1:48621");
        assert_eq!(lost[0].level, Level::Bad);
        assert!(lost[0].text.contains("connection refused") && lost[0].text.contains("127.0.0.1:48621"));
        assert!(lost[1].text.contains("last ones received"));
        assert_eq!(connection(&Conn::Lost("x".into()), None, "a").len(), 1);
        assert_eq!(connection(&Conn::Connecting, None, "a")[0].level, Level::Warn);

        assert_eq!(telemetry(&Health::default()).text, "NO TELEMETRY YET");
        let stopped = telemetry(&Health {
            rx_frames: 10,
            rx_age_ms: 3200,
            ..Default::default()
        });
        assert_eq!((stopped.text.as_str(), stopped.level), ("NO TELEMETRY FOR 3.2 s", Level::Bad));
        assert_eq!(
            telemetry(&Health {
                rx_frames: 10,
                rx_age_ms: 40,
                ..Default::default()
            })
            .level,
            Level::Good
        );
    }

    #[test]
    fn invalid_values_are_never_shown_as_numbers() {
        assert_eq!(format_value(f64::NAN).trim(), "NaN");
        assert_eq!(format_value(f64::INFINITY).trim(), "+inf");
        assert_eq!(format_value(f64::NEG_INFINITY).trim(), "-inf");
        assert_eq!(format_value(401.4191).trim(), "401.419");
        assert_eq!(format_value(-0.04).trim(), "-0.040");
        assert_eq!(format_value(0.0).trim(), "0.000");
        assert!(format_value(1.5e12).contains('e'));
        assert!(format_value(2.5e-7).contains('e'));
        for v in [f64::NAN, f64::MAX, f64::MIN_POSITIVE, -1e300, 1e-300, 12345.678] {
            assert_eq!(format_value(v).len(), 12, "{v}");
        }
        assert_eq!(value_level(f64::NAN, 0, 0), Level::Bad);
        assert_eq!(value_level(1.0, quality::NON_FINITE, 0), Level::Bad);
        assert_eq!(value_level(1.0, 0, STALE_US + 1), Level::Dim);
        assert_eq!(value_level(1.0, quality::AFTER_GAP, 0), Level::Warn);
        assert_eq!(value_level(1.0, 0, 0), Level::Normal);
        assert_eq!(quality_text(0), "good");
        assert!(quality_text(quality::EPOCH_START | quality::AFTER_GAP).contains("clock reset"));
    }

    fn pred(validity: Validity) -> PredictionRec {
        PredictionRec {
            seq: 1,
            t_made_us: 10_000_000,
            quantity: "apogee_altitude".into(),
            unit: "m".into(),
            value: 470.25,
            sigma: 1.5,
            eta_s: 5.0,
            eta_sigma_s: 0.1,
            validity,
            reason: if validity == Validity::Valid {
                String::new()
            } else {
                "open anomaly on inputs".into()
            },
            model: "ballistic/0.1".into(),
            estimator: "kf/0.1".into(),
            method: "unscented".into(),
            stale_after_us: 10_500_000,
        }
    }

    #[test]
    fn predictions_say_when_they_are_valid_suspect_stale_or_absent() {
        let v = prediction(Some(&pred(Validity::Valid)), 10_200_000);
        assert!(v.current);
        assert_eq!(v.status.level, Level::Predicted);
        assert!(v.headline.contains("470.2 m +/- 3.0 (2 sigma)"), "{}", v.headline);
        assert!(v.headline.contains("in 4.8 s"));
        assert!(v.detail.contains("conditional on the model"));

        let s = prediction(Some(&pred(Validity::Suspect)), 10_200_000);
        assert_eq!(s.status.level, Level::Warn);
        assert!(s.status.text.starts_with("SUSPECT") && s.status.text.contains("open anomaly"));
        assert!(s.current);

        // Past its stale-after time a prediction is history, whatever its validity was.
        let old = prediction(Some(&pred(Validity::Valid)), 14_000_000);
        assert!(!old.current);
        assert_eq!(old.status.level, Level::Dim);
        assert!(old.status.text.contains("STALE") && old.status.text.contains("4.0 s ago"));

        let na = prediction(Some(&pred(Validity::NotApplicable)), 10_200_000);
        assert!(!na.current && na.headline.contains("not applicable"));
        assert!(!prediction(None, 0).current);
    }

    #[test]
    fn events_show_numbers_as_evidence_and_keep_interpretation_separate() {
        let e = EventRec {
            id: 0,
            revision: 3,
            detector: "cusum/0.1".into(),
            claim: "anomaly".into(),
            summary: "s".into(),
            t_onset_us: 10_440_000,
            t_detect_us: 10_800_000,
            t_last_us: 12_000_000,
            refires: 9,
            statistic: 12.36,
            threshold: 12.0,
            rule: "two-sided CUSUM".into(),
            mean_residual: -0.87,
            residual_unit: "m".into(),
            mean_residual_sigmas: -1.1,
            samples: 19,
            channels: vec!["baro.alt".into(), "imu.az".into()],
            estimator: "kf/0.1".into(),
            context: "flight phase: coast".into(),
            candidates: vec![Candidate {
                hypothesis: "accelerometer reads high".into(),
                check: "compare with GPS".into(),
            }],
        };
        assert_eq!(event_state(&e, 12_500_000).level, Level::Bad);
        assert!(event_state(&e, 12_500_000).text.starts_with("OPEN since T+ 10.80"));
        assert_eq!(event_state(&e, 40_000_000).level, Level::Warn);
        let ev = event_evidence(&e).join("\n");
        for needle in [
            "anomaly",
            "10.44",
            "10.80",
            "12.36",
            "12.0",
            "19 samples",
            "-0.87 m",
            "-1.10 sigma",
            "baro.alt, imu.az",
            "coast",
        ] {
            assert!(ev.contains(needle), "evidence lacks {needle}: {ev}");
        }
        // The evidence lines never contain a candidate explanation.
        assert!(!ev.contains("accelerometer reads high"));
    }

    #[test]
    fn analysis_and_clock_status() {
        assert_eq!(
            analysis(
                &Health {
                    ana_state: ANA_ON,
                    ..Default::default()
                },
                Some("rocket")
            )
            .level,
            Level::Good
        );
        let failed = analysis(
            &Health {
                ana_state: ANA_FAILED,
                ..Default::default()
            },
            Some("rocket"),
        );
        assert_eq!(failed.level, Level::Bad);
        assert!(failed.text.contains("FAILED") && failed.text.contains("unaffected") && failed.text.contains("frozen"));
        assert_eq!(analysis(&Health::default(), None).level, Level::Dim);
        assert_eq!(
            analysis(
                &Health {
                    ana_state: ANA_ON,
                    ana_dropped: 3,
                    ..Default::default()
                },
                Some("r")
            )
            .level,
            Level::Warn
        );

        assert!(time_source(&Health::default()).is_none());
        let g = Health {
            time_source: TIME_GPS,
            time_offset_us: (-12_400i64) as u64,
            ..Health::default()
        };
        assert_eq!(
            time_source(&g).unwrap().text,
            "time: GPS. This computer is 12 ms behind it; UTC clocks are corrected"
        );
        assert_eq!(gps_offset_s(&g), Some(-0.0124));
        assert_eq!(
            time_source(&Health {
                time_source: TIME_GPS_WAITING,
                ..g
            })
            .unwrap()
            .level,
            Level::Warn
        );
        assert!(clock(&Health::default()).is_none());
        assert!(clock(&Health {
            clock_epochs: 1,
            ..Default::default()
        })
        .unwrap()
        .text
        .contains("reset 1 time"));
        assert!(clock(&Health {
            clock_drift_ppb: (-20_000_000i64) as u64,
            ..Default::default()
        })
        .unwrap()
        .text
        .contains("-2.00%"));
        assert!(clock(&Health {
            clock_drift_ppb: 200_000,
            ..Default::default()
        })
        .is_none());
    }

    #[test]
    fn overlays_and_phase() {
        let h = hello("live");
        assert_eq!(overlay_for(&h, "baro.alt"), Some((0, Some(1))));
        assert_eq!(overlay_for(&h, "imu.az"), None);
        assert_eq!(phase(&[]), None);
        let t = vec![TransitionRec {
            seq: 0,
            t_us: 1,
            from: "pad".into(),
            to: "boost".into(),
            evidence: String::new(),
        }];
        assert_eq!(phase(&t), Some("boost"));
    }
}

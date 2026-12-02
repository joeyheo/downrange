//! Look at a table and propose what each column is. Every guess has a reason and a confidence.

use serde::{Deserialize, Serialize};

use crate::csv::{is_missing, number, Table};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// One row per sample time, one column per channel.
    DataLog,
    /// One row per field: name, type, unit and so on.
    Definition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    State,
    Pressure,
    Temperature,
    Flow,
    Level,
    Force,
    Altitude,
    Speed,
    Acceleration,
    AngularRate,
    Angle,
    Quaternion,
    Latitude,
    Longitude,
    Voltage,
    Current,
    Power,
    Battery,
    Rotation,
    Mass,
    Signal,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub count: usize,
    pub missing: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Limit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarm_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warn_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warn_high: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarm_high: Option<f64>,
    /// Samples in a row that must agree before the level changes. None: the default, 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persist: Option<u32>,
    /// How far back inside a band before the level drops. None: the default, 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hysteresis: Option<f64>,
}

impl Limit {
    pub fn is_empty(&self) -> bool {
        self.alarm_low.is_none() && self.warn_low.is_none() && self.warn_high.is_none() && self.alarm_high.is_none()
    }
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    /// Column number in a data log; row number in a definition table.
    pub index: usize,
    /// The text as it was in the file.
    pub header: String,
    pub packet: String,
    pub name: String,
    #[serde(default)]
    pub unit: String,
    /// One of the mission file's field types: "f32", "f64", "u8", ...
    pub ty: String,
    pub role: Role,
    /// Names for integer values. For a text column, also how its words become numbers.
    #[serde(default)]
    pub states: Vec<(i64, String)>,
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    /// False: left out of the mission file. `reason` says why.
    pub used: bool,
    pub reason: String,
    pub confidence: Confidence,
    #[serde(default)]
    pub stats: Option<Stats>,
    /// A range seen in this file, widened. Never switched on by the importer.
    #[serde(default)]
    pub suggested_limit: Option<Limit>,
    /// Limits that will be written into the mission file. Set by the user, or by a definition
    /// table that states them.
    #[serde(default)]
    pub limit: Option<Limit>,
}

impl Column {
    pub fn channel(&self) -> String {
        format!("{}.{}", self.packet, self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeCol {
    /// The column holding time. None: there isn't one and row number over `rate_hz` is used.
    pub index: Option<usize>,
    /// "s", "ms", "us", "ns", "min", "datetime" or "clock".
    pub unit: String,
    pub reason: String,
    pub confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub source: Source,
    /// Mission name.
    pub name: String,
    pub rows: usize,
    pub time: TimeCol,
    pub rate_hz: f64,
    pub decimal_comma: bool,
    pub columns: Vec<Column>,
    /// Things the user should know about the file as a whole.
    pub notes: Vec<String>,
}

impl Proposal {
    pub fn used(&self) -> impl Iterator<Item = &Column> {
        self.columns.iter().filter(|c| c.used)
    }

    /// Packet names in first-use order.
    pub fn packets(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in self.used() {
            if !out.contains(&c.packet) {
                out.push(c.packet.clone());
            }
        }
        out
    }
}

/// Spellings people use, and the spelling the unit table has. Lower-case keys.
const UNIT_ALIASES: &[(&str, &str)] = &[
    ("psi", "psi"),
    ("psia", "psi"),
    ("psig", "psi"),
    ("kpa", "kPa"),
    ("mpa", "MPa"),
    ("pa", "Pa"),
    ("hpa", "hPa"),
    ("mbar", "hPa"),
    ("bar", "bar"),
    ("barg", "bar"),
    ("bara", "bar"),
    ("atm", "atm"),
    ("degc", "degC"),
    ("°c", "degC"),
    ("celsius", "degC"),
    ("c", "degC"),
    ("degf", "degF"),
    ("°f", "degF"),
    ("f", "degF"),
    ("k", "K"),
    ("kelvin", "K"),
    ("v", "V"),
    ("volt", "V"),
    ("volts", "V"),
    ("mv", "mV"),
    ("a", "A"),
    ("amp", "A"),
    ("amps", "A"),
    ("ma", "mA"),
    ("w", "W"),
    ("kw", "kW"),
    ("m", "m"),
    ("km", "km"),
    ("cm", "cm"),
    ("mm", "mm"),
    ("ft", "ft"),
    ("feet", "ft"),
    ("foot", "ft"),
    ("m/s", "m/s"),
    ("mps", "m/s"),
    ("km/h", "km/h"),
    ("kph", "km/h"),
    ("ft/s", "ft/s"),
    ("feet/sec", "ft/s"),
    ("feet/s", "ft/s"),
    ("fps", "ft/s"),
    ("mph", "mph"),
    ("m/s^2", "m/s^2"),
    ("m/s2", "m/s^2"),
    ("mps2", "m/s^2"),
    ("g", "g"),
    ("gs", "g"),
    ("deg", "deg"),
    ("degrees", "deg"),
    ("°", "deg"),
    ("rad", "rad"),
    ("deg/s", "deg/s"),
    ("dps", "deg/s"),
    ("rad/s", "rad/s"),
    ("rpm", "rpm"),
    ("n", "N"),
    ("kn", "kN"),
    ("lbf", "lbf"),
    ("kg", "kg"),
    ("lb", "lb"),
    ("lbs", "lb"),
    ("l/min", "L/min"),
    ("lpm", "L/min"),
    ("l/s", "L/s"),
    ("gpm", "gpm"),
    ("%", "%"),
    ("pct", "%"),
    ("percent", "%"),
    ("s", "s"),
    ("sec", "s"),
    ("seconds", "s"),
    ("ms", "ms"),
    ("us", "us"),
    ("ns", "ns"),
    ("min", "min"),
    ("hz", "Hz"),
    ("dbm", "dBm"),
    ("db", "dB"),
];

/// Suffixes too short to trust on their own: "valve_a" is not amps.
const WEAK_SUFFIX: &[&str] = &["c", "f", "k", "v", "a", "w", "m", "g", "n", "s"];

/// The unit table's spelling of a unit a person wrote, if we recognise it.
pub fn canonical_unit(text: &str) -> Option<&'static str> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    UNIT_ALIASES.iter().find(|(k, _)| *k == lower).map(|(_, v)| *v)
}

fn tokens(name: &str) -> Vec<String> {
    words(name, true).split('_').filter(|w| !w.is_empty()).map(String::from).collect()
}

/// A header as lower-case words joined by '_': "gpsLat" is gps_lat, "timeMPU" is time_mpu,
/// "MPUTemp" is mpu_temp. Words break at anything that isn't a letter or digit and where
/// camelCase starts a new word. Digits stay with their letters ("PT1" is pt1), as people name
/// sensors that way.
pub fn snake(name: &str) -> String {
    words(name, false)
}

fn words(name: &str, split_digits: bool) -> String {
    let chars: Vec<char> = name.trim().chars().collect();
    let mut out = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphanumeric() {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            continue;
        }
        if i > 0 && !out.is_empty() && !out.ends_with('_') {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
            let brk = (split_digits && prev.is_ascii_digit() != ch.is_ascii_digit() && prev.is_ascii_alphanumeric())
                || (prev.is_ascii_lowercase() && ch.is_ascii_uppercase())
                || (prev.is_ascii_uppercase() && ch.is_ascii_uppercase() && next_lower);
            if brk {
                out.push('_');
            }
        }
        out.push(ch.to_ascii_lowercase());
    }
    out.trim_end_matches('_').to_string()
}

/// A field name the mission file accepts, made from whatever the header said.
/// A state name short enough for a mission file (64 bytes), cut on a character boundary.
pub fn short_label(text: &str) -> String {
    let t = text.trim();
    if t.len() <= 64 {
        return t.to_string();
    }
    let mut end = 64;
    while !t.is_char_boundary(end) {
        end -= 1;
    }
    t[..end].trim_end().to_string()
}

/// Text as a TOML string, quotes and backslashes escaped.
pub fn toml_str(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

pub fn sanitize(text: &str) -> String {
    let mut out = String::new();
    for ch in text.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_string();
    match out.chars().next() {
        None => "field".into(),
        Some(c) if c.is_ascii_digit() => format!("c{out}"),
        _ => out,
    }
}

/// Split "P tank [bar]" into the name, the unit, and how sure we are of the unit.
pub fn split_header(header: &str) -> (String, String, Confidence, &'static str) {
    let h = header.trim();
    for (open, close) in [('[', ']'), ('(', ')'), ('<', '>')] {
        if let (Some(a), true) = (h.rfind(open), h.ends_with(close)) {
            let inner = h[a + 1..h.len() - 1].trim();
            let name = h[..a].trim();
            if !name.is_empty() && !inner.is_empty() && inner.len() <= 12 {
                return match canonical_unit(inner) {
                    Some(u) => (name.into(), u.into(), Confidence::High, "unit in brackets"),
                    None => (
                        name.into(),
                        inner.into(),
                        Confidence::Medium,
                        "unit in brackets, not one Downrange can convert",
                    ),
                };
            }
        }
    }
    // "pressure_psi", "temp-degC", "vbat V"
    if let Some(pos) = h.rfind(['_', '-', ' ']) {
        let (name, suffix) = (h[..pos].trim(), h[pos + 1..].trim());
        if !name.is_empty() {
            if let Some(u) = canonical_unit(suffix) {
                let lower = suffix.to_ascii_lowercase();
                if !WEAK_SUFFIX.contains(&lower.as_str()) {
                    return (name.into(), u.into(), Confidence::High, "unit at the end of the name");
                }
                // A one-letter ending counts only when the rest of the name agrees with it.
                let role = role_of(name, "");
                let agrees = matches!(
                    (u, role),
                    ("degC" | "degF" | "K", Role::Temperature)
                        | ("V", Role::Voltage | Role::Battery)
                        | ("A", Role::Current)
                        | ("W", Role::Power)
                        | ("m", Role::Altitude)
                        | ("g", Role::Acceleration)
                        | ("N", Role::Force)
                );
                if agrees {
                    return (
                        name.into(),
                        u.into(),
                        Confidence::Medium,
                        "one-letter unit at the end, and the name fits it",
                    );
                }
            }
        }
    }
    (h.into(), String::new(), Confidence::Low, "no unit in the header")
}

/// What kind of quantity this looks like, from the unit first and the name second.
pub fn role_of(name: &str, unit: &str) -> Role {
    let t = tokens(name);
    let has = |words: &[&str]| t.iter().any(|x| words.contains(&x.as_str()));
    let starts = |prefixes: &[&str]| t.iter().any(|x| prefixes.iter().any(|p| x.starts_with(p)));
    // Names that say more than a unit can.
    if has(&["lat", "latitude"]) {
        return Role::Latitude;
    }
    if has(&["lon", "lng", "long", "longitude"]) {
        return Role::Longitude;
    }
    if has(&["qw", "qx", "qy", "qz", "quat", "quaternion"])
        || (has(&["q"]) && t.iter().any(|x| ["0", "1", "2", "3", "w", "x", "y", "z"].contains(&x.as_str())))
    {
        return Role::Quaternion;
    }
    if has(&["alt", "altitude", "height", "agl", "msl", "apogee"]) {
        return Role::Altitude;
    }
    if has(&["soc", "battery", "batt"]) && unit == "%" {
        return Role::Battery;
    }
    if has(&["rssi", "snr", "lqi"]) || matches!(unit, "dBm" | "dB") {
        return Role::Signal;
    }
    match downrange_core::units::dimension(unit) {
        Some("pressure") => return Role::Pressure,
        Some("temperature") => return Role::Temperature,
        Some("voltage") => return Role::Voltage,
        Some("current") => return Role::Current,
        Some("power") => return Role::Power,
        Some("speed") => return Role::Speed,
        Some("acceleration") => return Role::Acceleration,
        Some("force") => return Role::Force,
        Some("mass") => return Role::Mass,
        Some("volume flow") => return Role::Flow,
        Some("angular rate") if unit == "rpm" => return Role::Rotation,
        Some("angular rate") => return Role::AngularRate,
        Some("angle") => return Role::Angle,
        _ => {}
    }
    if has(&[
        "state", "mode", "phase", "status", "flag", "armed", "enable", "enabled", "valve", "relay", "switch",
    ]) {
        return Role::State;
    }
    if starts(&["press", "pres"]) || has(&["pt", "pc", "chamber", "manifold"]) {
        return Role::Pressure;
    }
    if starts(&["temp", "therm"]) || has(&["tc", "rtd"]) {
        return Role::Temperature;
    }
    if starts(&["volt"]) || has(&["vbat", "vbus", "vcc", "vin"]) {
        return Role::Voltage;
    }
    if starts(&["curr", "amp"]) || has(&["ibat", "ibus"]) {
        return Role::Current;
    }
    if has(&["power", "watts"]) {
        return Role::Power;
    }
    if has(&["flow", "mdot"]) {
        return Role::Flow;
    }
    if has(&["level", "fill"]) {
        return Role::Level;
    }
    if has(&["thrust", "force", "load", "loadcell"]) {
        return Role::Force;
    }
    if starts(&["vel", "speed"]) || has(&["vx", "vy", "vz", "airspeed"]) {
        return Role::Speed;
    }
    if starts(&["acc"]) || has(&["ax", "ay", "az"]) {
        return Role::Acceleration;
    }
    if starts(&["gyro"]) || has(&["gx", "gy", "gz", "wx", "wy", "wz"]) {
        return Role::AngularRate;
    }
    if has(&["roll", "pitch", "yaw", "heading", "azimuth", "elevation", "angle", "tilt", "attitude"]) {
        return Role::Angle;
    }
    if has(&["rpm"]) {
        return Role::Rotation;
    }
    if has(&["battery", "batt", "soc"]) {
        return Role::Battery;
    }
    if has(&["mass", "weight"]) {
        return Role::Mass;
    }
    Role::Other
}

/// A unit for a column whose header has none, from what it measures and the values in it. A
/// guess, said to be one: the import shows it with low confidence and the reason.
fn guess_unit(role: Role, name: &str, min: f64, max: f64, median: f64) -> Option<(&'static str, &'static str)> {
    let span_in = |lo: f64, hi: f64| min >= lo && max <= hi;
    let t = tokens(name);
    let has = |w: &str| t.iter().any(|x| x == w);
    Some(match role {
        Role::Latitude if span_in(-90.0, 90.0) => ("deg", "latitude, in degrees by its range"),
        Role::Longitude if span_in(-180.0, 180.0) => ("deg", "longitude, in degrees by its range"),
        Role::Signal if has("rssi") && span_in(-150.0, 10.0) => ("dBm", "signal strength, guessed dBm from the negative values"),
        Role::Voltage if (1_000.0..100_000.0).contains(&max) && min >= 0.0 => ("mV", "a voltage in the thousands: guessed millivolts"),
        Role::Voltage if max < 1_000.0 => ("V", "a voltage, guessed volts from its size"),
        Role::Acceleration if (8.0..=11.5).contains(&median) => ("m/s^2", "acceleration that sits near 9.8 most of the time: guessed m/s^2"),
        Role::Acceleration if (0.7..=1.3).contains(&median) => ("g", "acceleration that sits near 1 most of the time: guessed g"),
        Role::AngularRate if max.abs().max(min.abs()) > 20.0 => ("deg/s", "angular rate past 20: guessed deg/s"),
        Role::AngularRate => ("rad/s", "small angular rates: guessed rad/s"),
        Role::Angle if max.abs().max(min.abs()) > 6.3 => ("deg", "an angle past 2 pi: guessed degrees"),
        Role::Temperature if span_in(-60.0, 150.0) => ("degC", "a temperature, guessed degC from its range"),
        Role::Pressure if span_in(20_000.0, 110_000.0) => ("Pa", "air pressure in the tens of thousands: guessed Pa"),
        Role::Pressure if span_in(200.0, 1_100.0) && !has("psi") => ("hPa", "pressure near 1000: guessed hPa (mbar)"),
        Role::Altitude => ("m", "no unit in the header: metres assumed. Change it to ft if the file is in feet"),
        Role::Speed => ("m/s", "no unit in the header: m/s assumed. Change it to ft/s if the file is in feet"),
        _ => return None,
    })
}

const TIME_NAMES: &[&str] = &[
    "t",
    "time",
    "timestamp",
    "ts",
    "elapsed",
    "millis",
    "micros",
    "seconds",
    "datetime",
    "date",
    "utc",
    "met",
    "tick",
    "ticks",
    "clock",
];

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn clock_seconds(s: &str) -> Option<f64> {
    let mut parts = s.split(':');
    let (h, m, sec) = (
        parts.next()?.trim().parse::<f64>().ok()?,
        parts.next()?.trim().parse::<f64>().ok()?,
        parts.next().unwrap_or("0").trim().parse::<f64>().ok()?,
    );
    if parts.next().is_some() || !(0.0..60.0).contains(&m) || !(0.0..61.0).contains(&sec) || h < 0.0 {
        return None;
    }
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// "2026-03-14T09:26:53.5Z" or "2026-03-14 09:26:53" as seconds since 1970, or "09:26:53.5" as
/// seconds since midnight. A time-zone offset is read; a missing one is taken as UTC.
pub fn parse_datetime(text: &str) -> Option<(f64, bool)> {
    let s = text.trim();
    if s.len() >= 10 && s.as_bytes().get(4) == Some(&b'-') && s.as_bytes().get(7) == Some(&b'-') {
        let (y, m, d) = (s[0..4].parse::<i64>().ok()?, s[5..7].parse::<i64>().ok()?, s[8..10].parse::<i64>().ok()?);
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        let mut secs = days_from_civil(y, m, d) as f64 * 86_400.0;
        let rest = s[10..].trim_start_matches(['T', ' ']);
        if !rest.is_empty() {
            let (clock, zone) = match rest.find(['Z', '+']).or_else(|| rest.rfind('-')) {
                Some(i) => (&rest[..i], &rest[i..]),
                None => (rest, ""),
            };
            secs += clock_seconds(clock)?;
            if zone.len() > 1 {
                let sign = if zone.starts_with('-') { 1.0 } else { -1.0 };
                secs += sign * clock_seconds(&zone[1..]).or_else(|| zone[1..].parse::<f64>().ok().map(|h| h * 3600.0))?;
            }
        }
        return Some((secs, true));
    }
    if s.contains(':') {
        return clock_seconds(s).map(|v| (v, false));
    }
    None
}

fn round_sig(v: f64, digits: i32) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let mag = 10f64.powi(digits - 1 - v.abs().log10().floor() as i32);
    (v * mag).round() / mag
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(v[v.len() / 2])
}

fn unique_names(columns: &mut [Column]) {
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    for c in columns.iter_mut().filter(|c| c.used) {
        let key = c.channel();
        let n = seen.entry(key).or_insert(0);
        *n += 1;
        if *n > 1 {
            c.name = format!("{}_{}", c.name, n);
        }
    }
}

const TRUE_WORDS: &[&str] = &["true", "on", "open", "yes", "high", "armed", "enabled"];
const FALSE_WORDS: &[&str] = &["false", "off", "closed", "no", "low", "safe", "disabled"];

/// Bytes one field of this type takes in a payload.
pub fn type_size(ty: &str) -> usize {
    match ty {
        "u8" | "i8" => 1,
        "u16" | "i16" => 2,
        "u64" | "i64" | "f64" => 8,
        _ => 4,
    }
}

/// Give each used column a packet, splitting so no payload passes the frame limit.
fn assign_packets(columns: &mut [Column]) {
    const BUDGET: usize = 1400;
    let dotted = columns.iter().filter(|c| c.used && c.header.contains('.')).count();
    let used = columns.iter().filter(|c| c.used).count().max(1);
    let by_prefix = dotted * 5 >= used * 4;
    let mut fill: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for c in columns.iter_mut().filter(|c| c.used) {
        let base = if by_prefix && c.header.contains('.') {
            let (p, f) = c.header.split_once('.').unwrap();
            let (fname, _, _, _) = split_header(f);
            c.name = sanitize(&fname);
            sanitize(p)
        } else {
            "tm".to_string()
        };
        let size = type_size(&c.ty);
        let entry = fill.entry(base.clone()).or_insert((1, 0));
        if entry.1 + size > BUDGET {
            *entry = (entry.0 + 1, 0);
        }
        entry.1 += size;
        c.packet = if entry.0 == 1 { base } else { format!("{base}{}", entry.0) };
    }
}

fn lower_headers(t: &Table) -> Vec<String> {
    t.headers.iter().map(|h| h.trim().to_ascii_lowercase()).collect()
}

fn find(headers: &[String], names: &[&str]) -> Option<usize> {
    headers.iter().position(|h| names.contains(&h.as_str()))
}

const DEF_NAME: &[&str] = &["name", "field", "channel", "signal", "parameter", "mnemonic", "tag"];
const DEF_TYPE: &[&str] = &["type", "dtype", "datatype", "data type", "data_type", "format"];

/// A definition table has a name column and a type column, and the names aren't numbers.
pub fn looks_like_definition(t: &Table) -> bool {
    let h = lower_headers(t);
    match (find(&h, DEF_NAME), find(&h, DEF_TYPE)) {
        (Some(n), Some(ty)) => {
            t.rows.iter().take(50).all(|r| !crate::csv::is_number(&r[n])) && t.rows.iter().take(50).any(|r| field_type(&r[ty]).is_some())
        }
        _ => false,
    }
}

/// The mission file's name for a type someone wrote as "uint16", "float", "double", ...
pub fn field_type(text: &str) -> Option<&'static str> {
    Some(match text.trim().to_ascii_lowercase().replace(['_', ' '], "").as_str() {
        "u8" | "uint8" | "uint8t" | "byte" | "uchar" | "bool" | "boolean" => "u8",
        "i8" | "int8" | "int8t" | "char" => "i8",
        "u16" | "uint16" | "uint16t" | "ushort" | "word" => "u16",
        "i16" | "int16" | "int16t" | "short" => "i16",
        "u32" | "uint32" | "uint32t" | "uint" | "dword" => "u32",
        "i32" | "int32" | "int32t" | "int" | "long" => "i32",
        "u64" | "uint64" | "uint64t" => "u64",
        "i64" | "int64" | "int64t" => "i64",
        "f32" | "float" | "float32" | "single" | "real" => "f32",
        "f64" | "double" | "float64" => "f64",
        _ => return None,
    })
}

/// "0=IDLE;1=RUN" or "0:IDLE|1:RUN".
fn parse_states(text: &str) -> Vec<(i64, String)> {
    let mut out = Vec::new();
    for part in text.split([';', '|']) {
        if let Some((k, v)) = part.split_once(['=', ':']) {
            if let (Ok(k), false) = (k.trim().parse::<i64>(), v.trim().is_empty()) {
                out.push((k, v.trim().to_string()));
            }
        }
    }
    out
}

fn propose_definition(t: &Table, name: &str) -> Proposal {
    let h = lower_headers(t);
    let col = |names: &[&str]| find(&h, names);
    let (c_name, c_type) = (col(DEF_NAME).unwrap(), col(DEF_TYPE).unwrap());
    let c_unit = col(&["unit", "units"]);
    let c_packet = col(&["packet", "message", "msg", "group", "frame"]);
    let c_scale = col(&["scale", "gain", "factor", "multiplier"]);
    let c_offset = col(&["offset", "bias"]);
    let c_states = col(&["states", "enum", "values"]);
    let c_rate = col(&["rate", "rate_hz", "hz"]);
    let lim = [
        col(&["alarm_low", "alarm low", "lolo", "red_low"]).or(col(&["min", "minimum"])),
        col(&["warn_low", "warn low", "lo", "yellow_low"]),
        col(&["warn_high", "warn high", "hi", "yellow_high"]),
        col(&["alarm_high", "alarm high", "hihi", "red_high"]).or(col(&["max", "maximum"])),
    ];
    let min_max_used = col(&["alarm_low", "alarm low", "lolo", "red_low"]).is_none() && col(&["min", "minimum"]).is_some()
        || col(&["alarm_high", "alarm high", "hihi", "red_high"]).is_none() && col(&["max", "maximum"]).is_some();
    let cell = |r: &Vec<String>, c: Option<usize>| c.map(|i| r[i].trim().to_string()).unwrap_or_default();
    let mut notes = Vec::new();
    let mut columns = Vec::new();
    let mut rates = Vec::new();
    for (i, r) in t.rows.iter().enumerate() {
        let raw_name = r[c_name].trim().to_string();
        let mut c = Column {
            index: i,
            header: raw_name.clone(),
            packet: {
                let p = cell(r, c_packet);
                if p.is_empty() {
                    "tm".into()
                } else if p.chars().all(|x| x.is_ascii_digit()) {
                    format!("p{p}")
                } else {
                    sanitize(&p)
                }
            },
            name: sanitize(&raw_name),
            unit: {
                let u = cell(r, c_unit);
                canonical_unit(&u).map(String::from).unwrap_or(u)
            },
            ty: "f32".into(),
            role: Role::Other,
            states: parse_states(&cell(r, c_states)),
            scale: number(&cell(r, c_scale), t.decimal_comma).unwrap_or(1.0),
            offset: number(&cell(r, c_offset), t.decimal_comma).unwrap_or(0.0),
            used: true,
            reason: "from the table".into(),
            confidence: Confidence::High,
            stats: None,
            suggested_limit: None,
            limit: None,
        };
        match field_type(&r[c_type]) {
            Some(ty) => c.ty = ty.into(),
            None => {
                c.used = false;
                c.confidence = Confidence::Low;
                c.reason = format!("type '{}' is not one Downrange reads", r[c_type].trim());
            }
        }
        if raw_name.is_empty() {
            c.used = false;
            c.reason = "no name".into();
        }
        c.role = if !c.states.is_empty() {
            Role::State
        } else {
            role_of(&raw_name, &c.unit)
        };
        let l = Limit {
            alarm_low: number(&cell(r, lim[0]), t.decimal_comma),
            warn_low: number(&cell(r, lim[1]), t.decimal_comma),
            warn_high: number(&cell(r, lim[2]), t.decimal_comma),
            alarm_high: number(&cell(r, lim[3]), t.decimal_comma),
            ..Default::default()
        };
        if !l.is_empty() {
            c.limit = Some(l);
        }
        if let Some(v) = number(&cell(r, c_rate), t.decimal_comma) {
            rates.push(v);
        }
        columns.push(c);
    }
    if min_max_used {
        notes.push("The table's min and max columns are written as alarm limits. Check that is what they mean.".into());
    }
    notes.push("Fields are laid out in the table's order, one after another, little-endian. If your packets have gaps or big-endian fields, edit mission.toml (keys `at` and `endian`).".into());
    unique_names(&mut columns);
    Proposal {
        source: Source::Definition,
        name: sanitize(name).replace('_', "-"),
        rows: t.rows.len(),
        time: TimeCol {
            index: None,
            unit: "us".into(),
            reason: "a definition table has no samples".into(),
            confidence: Confidence::High,
        },
        rate_hz: median(rates).unwrap_or(10.0),
        decimal_comma: t.decimal_comma,
        columns,
        notes,
    }
}

fn find_time(t: &Table, notes: &mut Vec<String>) -> TimeCol {
    let sample: Vec<&Vec<String>> = t.rows.iter().take(5000).collect();
    let mut best: Option<TimeCol> = None;
    for (i, header) in t.headers.iter().enumerate() {
        let (name, unit, _, _) = split_header(header);
        let toks = tokens(&name);
        let named = toks.iter().any(|x| TIME_NAMES.contains(&x.as_str()));
        // "t_vehicle_s": the last word of a time column's name is its unit.
        let tail = toks
            .last()
            .filter(|x| named && matches!(x.as_str(), "s" | "ms" | "us" | "ns" | "min"))
            .cloned()
            .unwrap_or(unit);
        let unit = t.units_row.as_ref().and_then(|u| canonical_unit(&u[i])).map(String::from).unwrap_or(tail);
        if !named && !(i == 0 && best.is_none()) {
            continue;
        }
        let cells: Vec<&str> = sample.iter().map(|r| r[i].as_str()).filter(|c| !is_missing(c)).collect();
        if cells.len() < 2 {
            continue;
        }
        let nums: Vec<f64> = cells.iter().filter_map(|c| number(c, t.decimal_comma)).collect();
        if nums.len() == cells.len() {
            let steps: Vec<f64> = nums.windows(2).map(|w| w[1] - w[0]).collect();
            let backwards = steps.iter().filter(|s| **s < 0.0).count();
            if backwards * 100 > steps.len() {
                continue;
            }
            let step = median(steps.iter().copied().filter(|s| *s > 0.0).collect()).unwrap_or(1.0);
            let all_int = nums.iter().all(|v| v.fract() == 0.0);
            let first = nums[0];
            let (u, conf, why): (&str, Confidence, String) = if matches!(unit.as_str(), "s" | "ms" | "us" | "ns" | "min") {
                (
                    ["s", "ms", "us", "ns", "min"].iter().find(|x| **x == unit).unwrap(),
                    Confidence::High,
                    format!("named like a time column and its header says {unit}"),
                )
            } else if toks.iter().any(|x| x == "millis") {
                ("ms", Confidence::High, "the name says milliseconds".into())
            } else if toks.iter().any(|x| x == "micros") {
                ("us", Confidence::High, "the name says microseconds".into())
            } else if (1e9..1e10).contains(&first) {
                ("s", Confidence::Medium, "values look like Unix time in seconds".into())
            } else if (1e12..1e13).contains(&first) {
                ("ms", Confidence::Medium, "values look like Unix time in milliseconds".into())
            } else if (1e15..1e16).contains(&first) {
                ("us", Confidence::Medium, "values look like Unix time in microseconds".into())
            } else if !all_int {
                ("s", Confidence::Medium, "fractional values that only go up; seconds assumed".into())
            } else if step >= 1000.0 {
                (
                    "us",
                    Confidence::Low,
                    format!("whole numbers stepping by about {step}; microseconds assumed"),
                )
            } else {
                (
                    "ms",
                    Confidence::Low,
                    format!("whole numbers stepping by about {step}; milliseconds assumed"),
                )
            };
            let conf = if named { conf } else { Confidence::Low };
            let why = if named {
                why
            } else {
                format!("first column, not named like time: {why}")
            };
            let cand = TimeCol {
                index: Some(i),
                unit: u.into(),
                reason: why,
                confidence: conf,
            };
            if named || best.is_none() {
                let stop = named;
                best = Some(cand);
                if stop {
                    break;
                }
            }
        } else if cells.iter().all(|c| parse_datetime(c).is_some()) {
            let dated = parse_datetime(cells[0]).unwrap().1;
            best = Some(TimeCol {
                index: Some(i),
                unit: if dated { "datetime" } else { "clock" }.into(),
                reason: if dated {
                    "date and time text".into()
                } else {
                    "time-of-day text; a run that crosses midnight will jump".into()
                },
                confidence: Confidence::High,
            });
            break;
        }
    }
    best.unwrap_or_else(|| {
        notes.push("No time column was found. Rows are spaced evenly at the rate below. Set the real rate before trusting any timing.".into());
        TimeCol {
            index: None,
            unit: "row".into(),
            reason: "no column looks like time".into(),
            confidence: Confidence::Low,
        }
    })
}

/// Seconds for one cell of the time column, before any zero is subtracted.
pub fn time_seconds(cell: &str, time: &TimeCol, decimal_comma: bool) -> Option<f64> {
    match time.unit.as_str() {
        "datetime" | "clock" => parse_datetime(cell).map(|x| x.0),
        u => {
            let v = number(cell, decimal_comma)?;
            Some(match u {
                "ms" => v * 1e-3,
                "us" => v * 1e-6,
                "ns" => v * 1e-9,
                "min" => v * 60.0,
                _ => v,
            })
        }
    }
}

/// Look at a parsed table and propose a setup for it. `name` is usually the file's name.
pub fn propose(t: &Table, name: &str) -> Proposal {
    if looks_like_definition(t) {
        return propose_definition(t, name);
    }
    let mut notes = Vec::new();
    if t.headers_invented {
        notes.push("The file has no header row. Columns are named col1, col2, ... Rename them in mission.toml.".into());
    }
    if t.ragged > 0 {
        notes.push(format!(
            "{} rows had the wrong number of cells. Missing cells are treated as no sample.",
            t.ragged
        ));
    }
    if t.decimal_comma {
        notes.push("Decimals are written with a comma in this file.".into());
    }
    let time = find_time(t, &mut notes);
    let mut columns = Vec::new();
    for (i, header) in t.headers.iter().enumerate() {
        if Some(i) == time.index {
            continue;
        }
        let (raw_name, mut unit, mut conf, mut why) = split_header(header);
        if let Some(u) = t.units_row.as_ref().map(|u| u[i].trim()).filter(|u| !u.is_empty()) {
            unit = canonical_unit(u).map(String::from).unwrap_or_else(|| u.to_string());
            conf = Confidence::High;
            why = "unit from the units row";
        }
        let mut c = Column {
            index: i,
            header: header.clone(),
            packet: "tm".into(),
            name: sanitize(&snake(&raw_name)),
            unit,
            ty: "f32".into(),
            role: Role::Other,
            states: Vec::new(),
            scale: 1.0,
            offset: 0.0,
            used: true,
            reason: String::new(),
            confidence: conf,
            stats: None,
            suggested_limit: None,
            limit: None,
        };
        let cells: Vec<&str> = t.rows.iter().map(|r| r[i].as_str()).collect();
        let present: Vec<&str> = cells.iter().copied().filter(|c| !is_missing(c)).collect();
        let missing = cells.len() - present.len();
        let nums: Vec<f64> = present.iter().filter_map(|c| number(c, t.decimal_comma)).collect();
        if present.is_empty() {
            c.used = false;
            c.confidence = Confidence::High;
            c.reason = "empty column".into();
            columns.push(c);
            continue;
        }
        // A second clock, such as a receive time next to the vehicle time. Not a measurement.
        let time_named = tokens(&raw_name).iter().any(|x| TIME_NAMES.contains(&x.as_str()));
        if time_named && time.index.is_some() && nums.len() == present.len() && nums.len() > 1 && nums.windows(2).all(|w| w[1] >= w[0]) {
            c.used = false;
            c.confidence = Confidence::Medium;
            c.reason = "looks like another time column".into();
            columns.push(c);
            continue;
        }
        // A few cells of rubbish don't turn a column of numbers into text.
        let stray = present.len() - nums.len();
        if stray * 20 <= present.len() && !nums.is_empty() {
            let (mut min, mut max, mut sum) = (f64::INFINITY, f64::NEG_INFINITY, 0.0);
            for v in &nums {
                min = min.min(*v);
                max = max.max(*v);
                sum += v;
            }
            c.stats = Some(Stats {
                count: nums.len(),
                missing,
                min,
                max,
                mean: sum / nums.len() as f64,
            });
            let all_int = nums.iter().all(|v| v.fract() == 0.0);
            let mut distinct: Vec<i64> = Vec::new();
            if all_int {
                for v in &nums {
                    let k = *v as i64;
                    if !distinct.contains(&k) {
                        distinct.push(k);
                        if distinct.len() > 16 {
                            break;
                        }
                    }
                }
            }
            c.role = role_of(&raw_name, &c.unit);
            if c.unit.is_empty() {
                let median = median(nums.iter().map(|v| v.abs()).collect()).unwrap_or(0.0);
                if let Some((u, guess)) = guess_unit(c.role, &raw_name, min, max, median) {
                    c.unit = u.into();
                    c.role = role_of(&raw_name, u);
                    c.confidence = Confidence::Low;
                    why = guess;
                }
            }
            let binary = all_int && distinct.len() <= 2 && min >= 0.0 && max <= 1.0;
            let named_state = c.role == Role::State;
            if all_int
                && c.unit.is_empty()
                && nums.len() >= 4
                && (named_state && distinct.len() <= 16 || binary && c.role == Role::Other)
                && (0.0..=255.0).contains(&min)
                && max <= 255.0
            {
                c.ty = "u8".into();
                c.role = Role::State;
                if named_state {
                    c.reason = format!(
                        "whole numbers with {} different values and a name that sounds like a state; {why}",
                        distinct.len()
                    );
                    c.confidence = Confidence::Medium;
                } else {
                    c.reason = "only 0 and 1; treated as an on/off state".into();
                    c.confidence = Confidence::Low;
                }
            } else {
                let wide = matches!(c.role, Role::Latitude | Role::Longitude) || nums.iter().any(|v| v.abs() >= 16_777_216.0);
                c.ty = if wide { "f64" } else { "f32" }.into();
                c.reason = format!("numbers from {} to {}; {why}", round_sig(min, 4), round_sig(max, 4));
                if min == max {
                    c.reason.push_str("; constant in this file");
                }
                let span = max - min;
                if span > 0.0 && nums.len() >= 50 && c.role != Role::State {
                    // Rounded outwards on a step a twentieth of the span, so a suggestion is a
                    // round number and still outside everything in the file: rounding to
                    // significant figures put 12.44 V at 12.4, inside a battery's own range.
                    let step = 10f64.powf((span / 20.0).log10().floor());
                    let up = |v: f64| (v / step).ceil() * step;
                    let down = |v: f64| (v / step).floor() * step;
                    // A low limit under zero for a quantity that never went negative says nothing.
                    let low = |v: f64| (min < 0.0 || v > 0.0).then(|| down(v));
                    c.suggested_limit = Some(Limit {
                        alarm_low: low(min - 0.25 * span),
                        warn_low: low(min - 0.10 * span),
                        warn_high: Some(up(max + 0.10 * span)),
                        alarm_high: Some(up(max + 0.25 * span)),
                        ..Default::default()
                    });
                }
            }
            if missing > 0 {
                c.reason.push_str(&format!("; {missing} empty cells"));
            }
            if stray > 0 {
                c.reason
                    .push_str(&format!("; {stray} cells are not numbers and are treated as no sample"));
            }
        } else {
            // Text. A handful of repeated words is a state; anything else can't be plotted.
            let mut words: Vec<String> = Vec::new();
            for p in &present {
                let w = p.trim().to_string();
                if !words.iter().any(|x| x.eq_ignore_ascii_case(&w)) {
                    words.push(w);
                    if words.len() > 16 {
                        break;
                    }
                }
            }
            if words.len() <= 16 && present.len() > words.len() {
                let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
                let boolish = lower
                    .iter()
                    .all(|w| TRUE_WORDS.contains(&w.as_str()) || FALSE_WORDS.contains(&w.as_str()));
                c.states = if boolish {
                    let mut s: Vec<(i64, String)> = words
                        .iter()
                        .zip(&lower)
                        .map(|(w, l)| (TRUE_WORDS.contains(&l.as_str()) as i64, w.to_ascii_uppercase()))
                        .collect();
                    s.sort();
                    s.dedup_by_key(|x| x.0);
                    s
                } else {
                    words.iter().enumerate().map(|(k, w)| (k as i64, w.clone())).collect()
                };
                c.ty = "u8".into();
                c.role = Role::State;
                c.confidence = Confidence::High;
                c.reason = format!("text with {} different values, numbered in the order they first appear", words.len());
            } else {
                c.used = false;
                c.confidence = Confidence::High;
                c.reason = "free text; Downrange channels are numbers".into();
            }
        }
        columns.push(c);
    }
    assign_packets(&mut columns);
    unique_names(&mut columns);
    // Sample rate from the time column.
    let mut rate_hz = 10.0;
    if time.index.is_some() {
        let ts: Vec<f64> = t
            .rows
            .iter()
            .take(20_000)
            .filter_map(|r| time_seconds(&r[time.index.unwrap()], &time, t.decimal_comma))
            .collect();
        if let Some(dt) = median(ts.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 0.0).collect()) {
            rate_hz = round_sig(1.0 / dt, 3);
        }
    }
    if columns.iter().filter(|c| c.used).count() == 0 {
        notes.push("No usable columns were found.".into());
    }
    Proposal {
        source: Source::DataLog,
        name: sanitize(name).replace('_', "-"),
        rows: t.rows.len(),
        time,
        rate_hz,
        decimal_comma: t.decimal_comma,
        columns,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv::parse;

    fn col<'a>(p: &'a Proposal, name: &str) -> &'a Column {
        p.columns
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no column {name}: {:?}", p.columns.iter().map(|c| &c.name).collect::<Vec<_>>()))
    }

    #[test]
    fn camel_case_headers_and_unit_guesses() {
        assert_eq!(
            (snake("gpsLat"), snake("timeMPU"), snake("MPUTemp"), snake("PT1"), snake("GS_RSSI")),
            ("gps_lat".into(), "time_mpu".into(), "mpu_temp".into(), "pt1".into(), "gs_rssi".into())
        );
        // A radio log's header, with made-up values.
        let mut text = String::from("GS_RSSI,timeMPU,gpsLat,gpsLng,altitude,speed,angle,accelGlob,battVolt\n");
        for k in 0..60 {
            text.push_str(&format!(
                "-{},{},32.94{k:02},-106.91{k:02},{},{},{},9.{},37{:02}\n",
                40 + k % 20,
                27_000 + k * 640,
                k * 3,
                k,
                10 + k % 30,
                6 + k % 4,
                k
            ));
        }
        let p = propose(&parse(&text).unwrap(), "radio");
        assert_eq!(p.time.index, Some(1));
        assert_eq!(p.time.unit, "ms");
        let unit = |n: &str| col(&p, n).unit.clone();
        assert_eq!(
            [
                unit("gs_rssi"),
                unit("gps_lat"),
                unit("altitude"),
                unit("angle"),
                unit("accel_glob"),
                unit("batt_volt")
            ],
            ["dBm", "deg", "m", "deg", "m/s^2", "mV"]
        );
        assert_eq!(
            (col(&p, "gps_lng").role, col(&p, "batt_volt").confidence),
            (Role::Longitude, Confidence::Low)
        );
        assert!(col(&p, "altitude").reason.contains("assumed"), "{}", col(&p, "altitude").reason);
    }

    #[test]
    fn labels_are_cut_to_64_bytes_and_quoted_safely() {
        let long = "é".repeat(40);
        let cut = short_label(&long);
        assert!(cut.len() <= 64 && cut.chars().all(|c| c == 'é'), "{cut}");
        for t in ["a \"b\" \\c", "it's", "both ' and \"", "line\nbreak"] {
            let v: toml::Value = toml::from_str(&format!("x = {}", toml_str(t))).unwrap();
            assert_eq!(v["x"].as_str(), Some(t));
        }
    }

    #[test]
    fn headers_split_into_name_and_unit() {
        assert_eq!(split_header("P tank [bar]").0, "P tank");
        assert_eq!(split_header("P tank [bar]").1, "bar");
        assert_eq!(split_header("chamber_pressure_psi").1, "psi");
        assert_eq!(split_header("Temp (°C)").1, "degC");
        assert_eq!(split_header("battery_v").1, "V");
        // One letter, and the name doesn't back it up: not a unit.
        assert_eq!(split_header("valve_a").1, "");
        assert_eq!(split_header("valve_a").0, "valve_a");
        assert_eq!(split_header("rate [counts]").1, "counts");
    }

    #[test]
    fn roles() {
        assert_eq!(role_of("PT-101", ""), Role::Pressure);
        assert_eq!(role_of("ox tank", "psi"), Role::Pressure);
        assert_eq!(role_of("gps_lat", "deg"), Role::Latitude);
        assert_eq!(role_of("q0", ""), Role::Quaternion);
        assert_eq!(role_of("quat_w", ""), Role::Quaternion);
        assert_eq!(role_of("flight_state", ""), Role::State);
        assert_eq!(role_of("accel_x", "g"), Role::Acceleration);
        assert_eq!(role_of("widget", ""), Role::Other);
    }

    #[test]
    fn a_static_fire_log() {
        let mut text = String::from("time_ms,PT-OX [psi],PT_FUEL_psi,tc1 (degC),thrust_lbf,valve_ox,state,operator_note\n");
        for i in 0..200 {
            let t = i * 10;
            let state = if i < 50 {
                "IDLE"
            } else if i < 150 {
                "FIRE"
            } else {
                "PURGE"
            };
            text.push_str(&format!(
                "{t},{:.2},{:.2},{:.1},{:.1},{},{state},n{i}\n",
                500.0 + i as f64,
                480.0 + i as f64,
                20.0 + 0.5 * i as f64,
                i as f64 * 3.0,
                (i > 40) as u8
            ));
        }
        let p = propose(&parse(&text).unwrap(), "static fire 3");
        assert_eq!(p.source, Source::DataLog);
        assert_eq!(p.name, "static-fire-3");
        assert_eq!((p.time.index, p.time.unit.as_str(), p.time.confidence), (Some(0), "ms", Confidence::High));
        assert_eq!(p.rate_hz, 100.0);
        let ox = col(&p, "pt_ox");
        assert_eq!((ox.unit.as_str(), ox.role, ox.ty.as_str()), ("psi", Role::Pressure, "f32"));
        assert!(ox.suggested_limit.is_some() && ox.limit.is_none(), "limits are suggested, never set");
        assert_eq!(col(&p, "pt_fuel").unit, "psi");
        assert_eq!(col(&p, "tc1").role, Role::Temperature);
        assert_eq!(col(&p, "thrust").role, Role::Force);
        let v = col(&p, "valve_ox");
        assert_eq!((v.ty.as_str(), v.role), ("u8", Role::State));
        let s = col(&p, "state");
        assert_eq!(s.states, vec![(0, "IDLE".to_string()), (1, "FIRE".into()), (2, "PURGE".into())]);
        let note = col(&p, "operator_note");
        assert!(!note.used && note.reason.contains("free text"));
        assert_eq!(p.packets(), ["tm"]);
    }

    #[test]
    fn datetime_and_no_time() {
        assert_eq!(parse_datetime("1970-01-02T00:00:01.5Z"), Some((86_401.5, true)));
        assert_eq!(
            parse_datetime("2026-03-14 09:26:53"),
            Some((days_from_civil(2026, 3, 14) as f64 * 86_400.0 + 9.0 * 3600.0 + 26.0 * 60.0 + 53.0, true))
        );
        assert_eq!(parse_datetime("1970-01-01T01:00:00+01:00"), Some((0.0, true)));
        assert_eq!(parse_datetime("00:01:02.5"), Some((62.5, false)));
        assert_eq!(parse_datetime("hello"), None);
        let p = propose(
            &parse("stamp,temp_degC\n2026-03-14T09:00:00Z,20\n2026-03-14T09:00:00.5Z,21\n2026-03-14T09:00:01Z,22\n").unwrap(),
            "x",
        );
        assert_eq!((p.time.unit.as_str(), p.rate_hz), ("datetime", 2.0));
        // A first column that goes up and down is not time.
        let p = propose(&parse("a,b\n5,1\n3,2\n9,3\n1,4\n").unwrap(), "x");
        assert_eq!(p.time.index, None);
        assert_eq!(p.time.confidence, Confidence::Low);
        assert!(p.notes.iter().any(|n| n.contains("No time column")));
        assert_eq!(p.used().count(), 2);
    }

    #[test]
    fn wide_files_split_into_packets_and_names_stay_unique() {
        let n = 400;
        let header: Vec<String> = std::iter::once("t".to_string()).chain((0..n).map(|i| format!("ch{}", i % 390))).collect();
        let mut text = header.join(",") + "\n";
        for r in 0..3 {
            text.push_str(&format!("{}{}\n", r as f64 * 0.1, ",1.5".repeat(n)));
        }
        let p = propose(&parse(&text).unwrap(), "wide");
        assert_eq!(p.packets(), ["tm", "tm2"]);
        let mut names: Vec<String> = p.used().map(|c| c.channel()).collect();
        let before = names.len();
        names.sort();
        names.dedup();
        assert_eq!((before, names.len()), (n, n));
        for pk in p.packets() {
            let bytes: usize = p.used().filter(|c| c.packet == pk).map(|c| type_size(&c.ty)).sum();
            assert!(bytes <= 1400, "{pk}: {bytes}");
        }
    }

    #[test]
    fn dotted_headers_become_packets() {
        let p = propose(&parse("t_s,eng.pc [bar],eng.temp,nav.alt_m\n0.0,1,2,3\n0.1,1,2,3\n").unwrap(), "x");
        assert_eq!(p.packets(), ["eng", "nav"]);
        assert_eq!(col(&p, "pc").channel(), "eng.pc");
        assert_eq!(col(&p, "alt").unit, "m");
    }

    #[test]
    fn a_definition_table() {
        let text = "Name,Type,Units,Packet,Scale,Offset,Min,Max,States\n\
                    chamber_p,uint16,psi,engine,0.1,0,0,900,\n\
                    tank_temp,float,degC,engine,,,,60,\n\
                    mode,uint8,,engine,,,,,0=SAFE;1=ARMED;2=FIRE\n\
                    blob,string,,engine,,,,,\n\
                    alt,double,m,2,,,,,\n";
        let t = parse(text).unwrap();
        assert!(looks_like_definition(&t));
        let p = propose(&t, "My Engine");
        assert_eq!(p.source, Source::Definition);
        let cp = col(&p, "chamber_p");
        assert_eq!((cp.ty.as_str(), cp.scale, cp.packet.as_str()), ("u16", 0.1, "engine"));
        assert_eq!(
            cp.limit,
            Some(Limit {
                alarm_low: Some(0.0),
                alarm_high: Some(900.0),
                ..Default::default()
            })
        );
        assert_eq!(col(&p, "mode").states.len(), 3);
        assert!(!col(&p, "blob").used);
        assert_eq!(col(&p, "alt").packet, "p2");
        assert!(p.notes.iter().any(|n| n.contains("min and max")));
        // A data log with a column called "type" is still a data log.
        assert!(!looks_like_definition(&parse("name,type\n1,2\n3,4\n").unwrap()));
    }
}

#[cfg(test)]
mod suggested_limit_tests {
    use super::*;
    use crate::csv::parse;

    #[test]
    fn a_suggested_limit_never_trips_on_the_file_it_came_from() {
        // A battery that only moves a fifth of a volt: suggestions must still sit outside it.
        let mut text = String::from("time_ms,vbat_V,pc_psi\n");
        for i in 0..200 {
            let v = 12.249 + 0.177 * ((i * 37 % 200) as f64 / 199.0);
            text.push_str(&format!("{},{v:.3},{}\n", i * 10, 10.0 + 320.0 * (i as f64 / 199.0)));
        }
        let p = propose(&parse(&text).unwrap(), "fire");
        for c in p.columns.iter().filter(|c| c.used && c.suggested_limit.is_some()) {
            let l = c.suggested_limit.unwrap();
            let st = c.stats.as_ref().unwrap();
            assert!(l.warn_high.unwrap() > st.max, "{}: {:?} vs max {}", c.name, l, st.max);
            if let Some(w) = l.warn_low {
                assert!(w < st.min, "{}: {:?} vs min {}", c.name, l, st.min);
            }
        }
        let vbat = p.columns.iter().find(|c| c.name == "vbat").unwrap();
        assert_eq!(vbat.suggested_limit.unwrap().warn_high, Some(12.444));
    }
}

//! Turn lines of text into frames the daemon accepts.
//!
//! The mission file says how each packet's payload is packed. This reads values by name and
//! packs them that way, so a sender only has to print CSV or JSON.

use std::collections::BTreeMap;

use downrange_core::schema::{FieldType, Framing, MissionFile};
use downrange_core::wire;

struct Field {
    ty: FieldType,
    scale: f64,
    offset: f64,
    /// Lower-case state name to value.
    states: Vec<(String, f64)>,
    /// Last value sent. An integer field with no new value repeats it.
    last: f64,
}

struct Packet {
    id: u8,
    /// Index of this packet's first field in `fields`.
    first: usize,
    count: usize,
}

/// "hh:mm:ss" or "hh:mm:ss.sss", as some senders print the time of day (the CanSat
/// competition's MISSION_TIME and GPS_TIME), to seconds since midnight.
pub fn clock_time(t: &str) -> Option<f64> {
    let mut parts = t.trim().split(':');
    let (h, m, sec) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || h.is_empty() || h.len() > 2 || m.len() != 2 || sec.len() < 2 {
        return None;
    }
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    let (whole, frac) = sec.split_once('.').unwrap_or((sec, "0"));
    if !(digits(h) && digits(m) && whole.len() == 2 && digits(whole) && digits(frac)) {
        return None;
    }
    let (h, m, s): (f64, f64, f64) = (h.parse().ok()?, m.parse().ok()?, format!("{whole}.{frac}").parse().ok()?);
    (h < 24.0 && m < 60.0 && s < 61.0).then_some(h * 3600.0 + m * 60.0 + s)
}

/// Packs named values into frames, following one mission file.
pub struct Encoder {
    packets: Vec<Packet>,
    fields: Vec<Field>,
    /// "packet.field", and "field" where only one packet has it.
    names: BTreeMap<String, usize>,
    seq: u32,
    payload: Vec<u8>,
}

fn write(ty: FieldType, raw: f64, out: &mut Vec<u8>) {
    let r = raw.round();
    match ty {
        FieldType::U8 => out.push(r.clamp(0.0, u8::MAX as f64) as u8),
        FieldType::I8 => out.push(r.clamp(i8::MIN as f64, i8::MAX as f64) as i8 as u8),
        FieldType::U16 => out.extend((r.clamp(0.0, u16::MAX as f64) as u16).to_le_bytes()),
        FieldType::I16 => out.extend((r.clamp(i16::MIN as f64, i16::MAX as f64) as i16).to_le_bytes()),
        FieldType::U32 => out.extend((r.clamp(0.0, u32::MAX as f64) as u32).to_le_bytes()),
        FieldType::I32 => out.extend((r.clamp(i32::MIN as f64, i32::MAX as f64) as i32).to_le_bytes()),
        FieldType::U64 => out.extend((r.max(0.0) as u64).to_le_bytes()),
        FieldType::I64 => out.extend((r as i64).to_le_bytes()),
        FieldType::F32 => out.extend((raw as f32).to_le_bytes()),
        FieldType::F64 => out.extend(raw.to_le_bytes()),
    }
}

fn is_float(ty: FieldType) -> bool {
    matches!(ty, FieldType::F32 | FieldType::F64)
}

impl Encoder {
    /// Build from mission file text. Refuses the mission features this packer can't write, by
    /// name, so nothing is packed wrongly in silence.
    pub fn from_mission(text: &str) -> Result<Encoder, String> {
        let file: MissionFile = toml::from_str(text).map_err(|e| format!("mission file: {e}"))?;
        if file.link.framing != Framing::Vtp {
            return Err("this mission uses raw framing. Text input only packs Downrange's own frames.".into());
        }
        let (mut packets, mut fields, mut names) = (Vec::new(), Vec::new(), BTreeMap::new());
        let mut short: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for p in &file.packets {
            let first = fields.len();
            let mut size = 0;
            for f in &p.fields {
                for (key, set) in [
                    ("bits", f.bits.is_some()),
                    ("at", f.at.is_some()),
                    ("poly", f.poly.is_some()),
                    ("table", f.table.is_some()),
                    ("time", f.time.is_some()),
                ] {
                    if set {
                        return Err(format!("field {}.{} uses `{key}`, which text input can't pack", p.name, f.name));
                    }
                }
                if f.endian.as_deref().is_some_and(|e| e != "little") {
                    return Err(format!("field {}.{} is big-endian, which text input can't pack", p.name, f.name));
                }
                if f.scale == 0.0 {
                    return Err(format!("field {}.{} has scale 0", p.name, f.name));
                }
                size += f.ty.size();
                names.insert(format!("{}.{}", p.name, f.name), fields.len());
                short.entry(f.name.clone()).or_default().push(fields.len());
                fields.push(Field {
                    ty: f.ty,
                    scale: f.scale,
                    offset: f.offset,
                    states: f
                        .states
                        .iter()
                        .flatten()
                        .filter_map(|(k, v)| Some((v.to_ascii_lowercase(), k.parse::<f64>().ok()?)))
                        .collect(),
                    last: 0.0,
                });
            }
            if size > wire::MAX_PAYLOAD {
                return Err(format!("packet {} is {size} bytes; one frame carries {}", p.name, wire::MAX_PAYLOAD));
            }
            packets.push(Packet {
                id: p.id,
                first,
                count: p.fields.len(),
            });
        }
        for (name, slots) in short {
            if slots.len() == 1 {
                names.entry(name).or_insert(slots[0]);
            }
        }
        Ok(Encoder {
            packets,
            fields,
            names,
            seq: 0,
            payload: Vec::new(),
        })
    }

    /// The field a column or key refers to: "packet.field", "field" if only one packet has it,
    /// or a header like "P tank [bar]" that the importer would have named that field.
    pub fn slot(&self, name: &str) -> Option<usize> {
        let n = name.trim();
        if let Some(s) = self.names.get(n) {
            return Some(*s);
        }
        let (bare, _, _, _) = crate::infer::split_header(n);
        self.names
            .get(&crate::infer::sanitize(&bare))
            .or_else(|| self.names.get(&crate::infer::sanitize(n)))
            .copied()
    }

    /// A cell of text as this field's value: a number, one of the field's state names, or a
    /// word like "open" or "off" for a field with no state names.
    pub fn value(&self, slot: usize, text: &str, decimal_comma: bool) -> Option<f64> {
        if let Some(v) = crate::csv::number(text, decimal_comma) {
            return Some(v);
        }
        let t = text.trim().to_ascii_lowercase();
        if t.is_empty() {
            return None;
        }
        if let Some((_, v)) = self.fields[slot].states.iter().find(|(k, _)| *k == t) {
            return Some(*v);
        }
        if let Some(s) = clock_time(&t) {
            return Some(s);
        }
        match t.as_str() {
            "true" | "on" | "open" | "yes" | "high" => Some(1.0),
            "false" | "off" | "closed" | "no" | "low" => Some(0.0),
            _ => None,
        }
    }

    /// One frame for each packet that has at least one value in `values`. A float field with no
    /// value is sent as NaN. An integer field with no value repeats its last one.
    pub fn encode(&mut self, t_us: u64, values: &[(usize, f64)], mut emit: impl FnMut(&[u8])) {
        let mut frame = Vec::with_capacity(256);
        for p in &self.packets {
            let range = p.first..p.first + p.count;
            if !values.iter().any(|(s, _)| range.contains(s)) {
                continue;
            }
            self.payload.clear();
            for slot in range {
                let f = &mut self.fields[slot];
                let given = values.iter().rev().find(|(s, _)| *s == slot).map(|(_, v)| *v);
                let v = match given {
                    Some(v) => {
                        f.last = v;
                        v
                    }
                    None if is_float(f.ty) => f64::NAN,
                    None => f.last,
                };
                write(f.ty, (v - f.offset) / f.scale, &mut self.payload);
            }
            frame.clear();
            wire::encode(p.id, self.seq, t_us, &self.payload, &mut frame);
            self.seq = self.seq.wrapping_add(1);
            emit(&frame);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// First line is the header, unless columns were given.
    Csv,
    /// One JSON object per line.
    Json,
    /// `name=value` pairs on each line, separated by spaces, commas or semicolons. `name:value`
    /// works too. What a lot of microcontroller code prints.
    Kv,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct FeedStats {
    pub lines: u64,
    pub frames: u64,
    /// Lines that could not be read at all.
    pub bad_lines: u64,
    /// Cells that were neither a number nor a known word.
    pub bad_values: u64,
    /// Column or key names with no field in the mission.
    pub unknown: Vec<String>,
}

/// Reads lines, sends frames. Bad input is counted, never fatal.
pub struct LineFeed {
    pub enc: Encoder,
    format: Format,
    /// Name of the time column or key. None: use the clock passed to `line`.
    time: Option<String>,
    /// Multiply the time value by this to get microseconds.
    time_to_us: f64,
    delimiter: Option<char>,
    columns: Option<Vec<Option<usize>>>,
    time_col: Option<usize>,
    pub stats: FeedStats,
    values: Vec<(usize, f64)>,
    /// Names in the incoming text, and the field each one is.
    aliases: BTreeMap<String, String>,
}

pub fn time_factor(unit: &str) -> Option<f64> {
    Some(match unit {
        "s" => 1e6,
        "ms" => 1e3,
        "us" => 1.0,
        "ns" => 1e-3,
        "min" => 6e7,
        _ => return None,
    })
}

impl LineFeed {
    pub fn new(enc: Encoder, format: Format, time: Option<(&str, &str)>) -> Result<LineFeed, String> {
        let (name, factor) = match time {
            Some((n, u)) => (
                Some(n.to_string()),
                time_factor(u).ok_or(format!("time unit '{u}': use s, ms, us, ns or min"))?,
            ),
            None => (None, 1.0),
        };
        Ok(LineFeed {
            enc,
            format,
            time: name,
            time_to_us: factor,
            delimiter: None,
            columns: None,
            time_col: None,
            stats: FeedStats::default(),
            values: Vec::new(),
            aliases: BTreeMap::new(),
        })
    }

    /// Say that the incoming name `from` is the field `to` ("packet.field"). Fails if the
    /// mission has no such field, so a typo is caught at start and not as silent missing data.
    pub fn map(&mut self, from: &str, to: &str) -> Result<(), String> {
        if self.enc.slot(to).is_none() {
            return Err(format!("--map {from}={to}: the mission has no field '{to}'"));
        }
        self.aliases.insert(from.trim().to_string(), to.trim().to_string());
        Ok(())
    }

    fn slot(&self, name: &str) -> Option<usize> {
        match self.aliases.get(name.trim()) {
            Some(to) => self.enc.slot(to),
            None => self.enc.slot(name),
        }
    }

    fn unknown(&mut self, name: &str) {
        let n = name.trim();
        if !n.is_empty() && self.stats.unknown.len() < 64 && !self.stats.unknown.iter().any(|u| u == n) {
            self.stats.unknown.push(n.to_string());
        }
    }

    /// Use these column names and treat every line as data.
    pub fn set_columns(&mut self, names: &[&str]) {
        self.header(names);
    }

    fn header(&mut self, names: &[&str]) {
        let mut cols = Vec::new();
        self.time_col = None;
        for (i, n) in names.iter().enumerate() {
            if self.time.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(n.trim())) {
                self.time_col = Some(i);
                cols.push(None);
                continue;
            }
            let slot = self.slot(n);
            if slot.is_none() {
                self.unknown(n);
            }
            cols.push(slot);
        }
        self.columns = Some(cols);
    }

    /// Handle one line. `now_us` is used as the time when the line carries none.
    pub fn line(&mut self, line: &str, now_us: u64, mut emit: impl FnMut(&[u8])) {
        let line = line.trim_end_matches(['\r', '\n']).trim_start_matches('\u{feff}');
        if line.trim().is_empty() || line.starts_with('#') {
            return;
        }
        self.stats.lines += 1;
        self.values.clear();
        let mut t_us = now_us;
        match self.format {
            Format::Csv => {
                let Ok(table) = crate::csv::parse(line) else {
                    self.stats.bad_lines += 1;
                    return;
                };
                let delimiter = *self.delimiter.get_or_insert(table.delimiter);
                // `parse` treats a numeric first row as data and anything else as a header.
                let cells: Vec<String> = if table.delimiter == delimiter {
                    if table.headers_invented {
                        table.rows.into_iter().next().unwrap_or_default()
                    } else {
                        table.headers
                    }
                } else {
                    line.split(delimiter).map(|c| c.trim().to_string()).collect()
                };
                let Some(cols) = &self.columns else {
                    let names: Vec<&str> = cells.iter().map(|c| c.as_str()).collect();
                    self.header(&names);
                    self.stats.lines -= 1;
                    return;
                };
                for (i, cell) in cells.iter().enumerate() {
                    if Some(i) == self.time_col {
                        match crate::csv::number(cell, false) {
                            Some(v) if v >= 0.0 => t_us = (v * self.time_to_us) as u64,
                            _ => {
                                self.stats.bad_lines += 1;
                                return;
                            }
                        }
                    } else if let Some(Some(slot)) = cols.get(i) {
                        if crate::csv::is_missing(cell) {
                            continue;
                        }
                        match self.enc.value(*slot, cell, false) {
                            Some(v) => self.values.push((*slot, v)),
                            None => self.stats.bad_values += 1,
                        }
                    }
                }
            }
            Format::Kv => {}
            Format::Json => {
                let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(line) else {
                    self.stats.bad_lines += 1;
                    return;
                };
                for (k, v) in &map {
                    if self.time.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(k)) {
                        match v.as_f64() {
                            Some(x) if x >= 0.0 => t_us = (x * self.time_to_us) as u64,
                            _ => {
                                self.stats.bad_lines += 1;
                                return;
                            }
                        }
                        continue;
                    }
                    let Some(slot) = self.slot(k) else {
                        self.unknown(k);
                        continue;
                    };
                    let value = match v {
                        serde_json::Value::Number(n) => n.as_f64(),
                        serde_json::Value::Bool(b) => Some(*b as u8 as f64),
                        serde_json::Value::String(s) => self.enc.value(slot, s, false),
                        serde_json::Value::Null => continue,
                        _ => None,
                    };
                    match value {
                        Some(x) => self.values.push((slot, x)),
                        None => self.stats.bad_values += 1,
                    }
                }
            }
        }
        if self.format == Format::Kv {
            let mut pairs = 0;
            for part in line.split([' ', '\t', ',', ';']).filter(|p| !p.is_empty()) {
                let Some((k, v)) = part.split_once(['=', ':']) else { continue };
                pairs += 1;
                if self.time.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(k.trim())) {
                    match crate::csv::number(v, false) {
                        Some(x) if x >= 0.0 => t_us = (x * self.time_to_us) as u64,
                        _ => {
                            self.stats.bad_lines += 1;
                            return;
                        }
                    }
                    continue;
                }
                let Some(slot) = self.slot(k) else {
                    self.unknown(k);
                    continue;
                };
                match self.enc.value(slot, v, false) {
                    Some(x) => self.values.push((slot, x)),
                    None => self.stats.bad_values += 1,
                }
            }
            if pairs == 0 {
                self.stats.bad_lines += 1;
                return;
            }
        }
        if self.values.is_empty() {
            return;
        }
        let frames = &mut self.stats.frames;
        self.enc.encode(t_us, &self.values, |f| {
            *frames += 1;
            emit(f)
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_of_day_read_as_seconds_since_midnight() {
        assert_eq!(clock_time("13:04:05"), Some(47045.0));
        assert_eq!(clock_time("00:00:01.5"), Some(1.5));
        assert_eq!(clock_time("9:30:00"), Some(34200.0));
        for bad in ["13:04", "25:00:00", "12:60:00", "12:00:5", "a:00:00", "12:00:00:00", "1:2:3", ":00:00"] {
            assert_eq!(clock_time(bad), None, "{bad}");
        }
    }

    use super::*;
    use downrange_core::schema::Mission;

    const MISSION: &str = r#"
downrange_schema = 2
[mission]
name = "t"
[[packet]]
id = 1
name = "eng"
  [[packet.field]]
  name = "pc"
  type = "u16"
  unit = "psi"
  scale = 0.1
  [[packet.field]]
  name = "temp"
  type = "f32"
  [[packet.field]]
  name = "mode"
  type = "u8"
  states = { "0" = "SAFE", "1" = "ARMED" }
[[packet]]
id = 2
name = "nav"
  [[packet.field]]
  name = "alt"
  type = "f64"
"#;

    fn decode(m: &Mission, frame: &[u8]) -> (u64, Vec<(String, f64)>) {
        let (h, payload) = wire::parse(frame).unwrap();
        let mut out = Vec::new();
        m.decode(&h, payload, |ch, v| out.push((m.channels[ch.0 as usize].name.clone(), v)))
            .unwrap();
        (h.t_vehicle_us, out)
    }

    #[test]
    fn csv_lines_become_frames_the_decoder_reads_back() {
        let m = Mission::from_toml(MISSION).unwrap();
        let mut feed = LineFeed::new(Encoder::from_mission(MISSION).unwrap(), Format::Csv, Some(("time_ms", "ms"))).unwrap();
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let mut push = |l: &str, f: &mut LineFeed| f.line(l, 0, |b| frames.push(b.to_vec()));
        push("time_ms,pc [psi],eng.temp,mode,alt,mystery\n", &mut feed);
        push("100,512.3,20.5,armed,1000.25,7\n", &mut feed);
        push("# a comment\n", &mut feed);
        push("200,,21.5,,,\n", &mut feed);
        push("oops,1,2,3,4,5\n", &mut feed);
        push("300,abc,22.5,SAFE,,\n", &mut feed);
        assert_eq!(
            feed.stats,
            FeedStats {
                lines: 4,
                frames: 4,
                bad_lines: 1,
                bad_values: 1,
                unknown: vec!["mystery".into()]
            }
        );
        assert_eq!(frames.len(), 4);
        let (t, v) = decode(&m, &frames[0]);
        assert_eq!(t, 100_000);
        assert!((v[0].1 - 512.3).abs() < 0.05 && v[0].0 == "eng.pc");
        assert_eq!((v[1].1, v[2].1), (20.5, 1.0));
        assert_eq!(decode(&m, &frames[1]).1, vec![("nav.alt".to_string(), 1000.25)]);
        // Second data line: only temp was given. The integer fields repeat, and nav sends nothing.
        let (t, v) = decode(&m, &frames[2]);
        assert_eq!((t, v[1].1, v[2].1), (200_000, 21.5, 1.0));
        assert!((v[0].1 - 512.3).abs() < 0.05);
        assert_eq!(decode(&m, &frames[3]).1[2].1, 0.0);
        // Sequence numbers count up across packets.
        let seqs: Vec<u32> = frames.iter().map(|f| wire::parse(f).unwrap().0.seq).collect();
        assert_eq!(seqs, [0, 1, 2, 3]);
    }

    #[test]
    fn json_lines_and_a_missing_float() {
        let m = Mission::from_toml(MISSION).unwrap();
        let mut feed = LineFeed::new(Encoder::from_mission(MISSION).unwrap(), Format::Json, Some(("t", "s"))).unwrap();
        let mut frames: Vec<Vec<u8>> = Vec::new();
        for l in [
            r#"{"t": 1.5, "pc": 300, "mode": "ARMED", "extra": 1}"#,
            "not json",
            r#"{"alt": 5}"#,
            r#"[1,2]"#,
        ] {
            feed.line(l, 42, |b| frames.push(b.to_vec()));
        }
        assert_eq!(
            (feed.stats.frames, feed.stats.bad_lines, feed.stats.unknown.clone()),
            (2, 2, vec!["extra".to_string()])
        );
        let (t, v) = decode(&m, &frames[0]);
        assert_eq!(t, 1_500_000);
        assert!(v[1].1.is_nan(), "a float with no value is sent as NaN");
        assert_eq!(v[2].1, 1.0);
        // No time in the line: the caller's clock is used.
        assert_eq!(decode(&m, &frames[1]).0, 42);
    }

    #[test]
    fn name_value_lines_and_renamed_inputs() {
        let m = Mission::from_toml(MISSION).unwrap();
        let mut feed = LineFeed::new(Encoder::from_mission(MISSION).unwrap(), Format::Kv, Some(("ms", "ms"))).unwrap();
        feed.map("PT1", "eng.pc").unwrap();
        feed.map("T", "temp").unwrap();
        assert!(feed.map("X", "eng.nothing").unwrap_err().contains("no field"));
        let mut frames: Vec<Vec<u8>> = Vec::new();
        for l in ["ms=250 PT1=300.5, T:21.5; mode=ARMED junk=1", "hello world", "ms=300 alt=12.5"] {
            feed.line(l, 0, |b| frames.push(b.to_vec()));
        }
        assert_eq!(
            (feed.stats.frames, feed.stats.bad_lines, feed.stats.unknown.clone()),
            (2, 1, vec!["junk".to_string()])
        );
        let (t, v) = decode(&m, &frames[0]);
        assert_eq!(t, 250_000);
        assert!((v[0].1 - 300.5).abs() < 0.05);
        assert_eq!((v[1].1, v[2].1), (21.5, 1.0));
        assert_eq!(decode(&m, &frames[1]), (300_000, vec![("nav.alt".to_string(), 12.5)]));
        // CSV headers go through the same renaming.
        let mut csv = LineFeed::new(Encoder::from_mission(MISSION).unwrap(), Format::Csv, None).unwrap();
        csv.map("Chamber", "eng.pc").unwrap();
        let mut out = Vec::new();
        csv.line("Chamber,temp", 0, |b: &[u8]| out.push(b.to_vec()));
        csv.line("120.0,20", 7, |b: &[u8]| out.push(b.to_vec()));
        assert!((decode(&m, &out[0]).1[0].1 - 120.0).abs() < 0.05);
    }

    #[test]
    fn missions_this_cannot_pack_are_refused_by_name() {
        let raw = MISSION.replace("[mission]", "[link]\nframing = \"raw\"\n[mission]");
        assert!(Encoder::from_mission(&raw).err().unwrap().contains("raw framing"));
        let bits = MISSION.replace("type = \"u8\"", "type = \"u8\"\n  bits = [0, 2]");
        assert!(Encoder::from_mission(&bits).err().unwrap().contains("eng.mode uses `bits`"));
    }
}

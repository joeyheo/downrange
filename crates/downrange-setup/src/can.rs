//! CAN: DBC files to a mission file, and candump output to the datagrams `framing = "can"` reads.
//!
//! DBC: each `BO_` message becomes a packet with its `can_id`, each `SG_` signal a field.
//! Intel (`@1`, little-endian) and Motorola (`@0`, big-endian) signals of any start bit and length
//! up to 64 bits are placed in the smallest 1, 2, 4 or 8-byte word that holds them, as a `bits`
//! field, with `signed = true` for `-` signals. Scale, offset and unit come across, and `VAL_`
//! tables become state names. IEEE float signals (`SIG_VALTYPE_`) on byte boundaries become f32
//! or f64 fields. Multiplexed signals (`m<n>`) are left out, with a note: a mission field is in
//! every frame of its packet, and those signals aren't.
//!
//! candump: the log format (`(1700000000.123456) can0 123#DEADBEEF`, from `candump -L`) and the
//! default format (`  can0  123   [4]  DE AD BE EF`). CAN FD frames (`##`) are read too; remote
//! and error frames are skipped.

use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq)]
struct Signal {
    name: String,
    start: u32,
    len: u32,
    intel: bool,
    signed: bool,
    scale: f64,
    offset: f64,
    unit: String,
    mux: Option<String>,
}

#[derive(Debug, Clone)]
struct Message {
    id: u32,
    extended: bool,
    name: String,
    dlc: u32,
    signals: Vec<Signal>,
}

/// Where a signal goes in a frame: byte offset, word bytes, lowest bit in the word, and whether
/// the word is read big-endian. None if no 1, 2, 4 or 8-byte word inside the frame holds it.
pub fn place(start: u32, len: u32, intel: bool, dlc: u32) -> Option<(u32, u32, u32, bool)> {
    if len == 0 || len > 64 {
        return None;
    }
    // The signal's bits as (byte, bit in byte), most significant first.
    let bits: Vec<(u32, u32)> = if intel {
        (0..len).rev().map(|i| ((start + i) / 8, (start + i) % 8)).collect()
    } else {
        // Motorola: the start bit is the most significant; count down through the byte, then on
        // to bit 7 of the next byte.
        let mut v = Vec::with_capacity(len as usize);
        let (mut byte, mut bit) = (start / 8, start % 8);
        for _ in 0..len {
            v.push((byte, bit));
            if bit == 0 {
                byte += 1;
                bit = 7;
            } else {
                bit -= 1;
            }
        }
        v
    };
    let first = bits.iter().map(|b| b.0).min()?;
    let last = bits.iter().map(|b| b.0).max()?;
    if last >= dlc {
        return None;
    }
    for w in [1u32, 2, 4, 8] {
        if w > dlc || last - first + 1 > w {
            continue;
        }
        // Start the word at the signal's first byte, or earlier if the frame ends too soon.
        let at = first.min(dlc - w);
        let pos = |(k, j): (u32, u32)| if intel { (k - at) * 8 + j } else { (at + w - 1 - k) * 8 + j };
        let lo = pos(*bits.last()?);
        // Every bit must land where a straight shift and mask will find it.
        if bits.iter().rev().enumerate().all(|(i, b)| pos(*b) == lo + i as u32) {
            return Some((at, w, lo, !intel));
        }
    }
    None
}

/// Per (message id, signal name): value labels, and SIG_VALTYPE_ (1 float, 2 double).
type ValueTables = HashMap<(u32, String), Vec<(i64, String)>>;
type FloatSignals = HashMap<(u32, String), u32>;

fn parse_dbc(text: &str) -> Result<(Vec<Message>, ValueTables, FloatSignals), String> {
    let mut msgs: Vec<Message> = Vec::new();
    let mut vals = ValueTables::new();
    let mut float_sigs = FloatSignals::new();
    for (n, line) in text.lines().enumerate() {
        let t = line.trim();
        let bad = |what: &str| format!("line {}: {what}: {t}", n + 1);
        if let Some(rest) = t.strip_prefix("BO_ ") {
            // BO_ 1343 Target64: 8 Vector__XXX
            let (head, tail) = rest.split_once(':').ok_or_else(|| bad("a message without a ':'"))?;
            let mut h = head.split_whitespace();
            let raw: u32 = h
                .next()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| bad("a message id that isn't a number"))?;
            let name = h.next().ok_or_else(|| bad("a message without a name"))?.to_string();
            let dlc: u32 = tail
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| bad("a message length that isn't a number"))?;
            msgs.push(Message {
                id: raw & 0x1fff_ffff,
                extended: raw & 0x8000_0000 != 0,
                name,
                dlc,
                signals: Vec::new(),
            });
        } else if let Some(rest) = t.strip_prefix("SG_ ") {
            // SG_ NAME [M|m3] : 53|14@0- (0.01,0) [-81.92|81.91] "m/s" Vector__XXX
            let Some(m) = msgs.last_mut() else {
                return Err(bad("a signal before any message"));
            };
            let (head, tail) = rest
                .split_once(" :")
                .or_else(|| rest.split_once(':'))
                .ok_or_else(|| bad("a signal without a ':'"))?;
            let mut h = head.split_whitespace();
            let name = h.next().ok_or_else(|| bad("a signal without a name"))?.to_string();
            let mux = h.next().map(str::to_string);
            let tail = tail.trim();
            let (layout, rest) = tail.split_once(' ').ok_or_else(|| bad("a signal without its layout"))?;
            let (start, rest_l) = layout.split_once('|').ok_or_else(|| bad("a signal layout without '|'"))?;
            let (len, order) = rest_l.split_once('@').ok_or_else(|| bad("a signal layout without '@'"))?;
            let start: u32 = start.parse().map_err(|_| bad("a start bit that isn't a number"))?;
            let len: u32 = len.parse().map_err(|_| bad("a length that isn't a number"))?;
            let intel = order.starts_with('1');
            let signed = order.ends_with('-');
            let factor = rest
                .split_once('(')
                .and_then(|(_, r)| r.split_once(')'))
                .map(|(f, _)| f)
                .ok_or_else(|| bad("a signal without (scale,offset)"))?;
            let (scale, offset) = factor.split_once(',').ok_or_else(|| bad("a signal without (scale,offset)"))?;
            let scale: f64 = scale.trim().parse().map_err(|_| bad("a scale that isn't a number"))?;
            let offset: f64 = offset.trim().parse().map_err(|_| bad("an offset that isn't a number"))?;
            let unit = rest.split('"').nth(1).unwrap_or("").to_string();
            m.signals.push(Signal {
                name,
                start,
                len,
                intel,
                signed,
                scale,
                offset,
                unit,
                mux,
            });
        } else if let Some(rest) = t.strip_prefix("VAL_ ") {
            // VAL_ 34 Signal 1 "Fault Present" 0 "No Fault" ;
            let mut it = rest.splitn(3, ' ');
            let (Some(id), Some(sig), Some(tail)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let Ok(id) = id.parse::<u32>() else { continue };
            let mut out = Vec::new();
            let mut parts = tail.split('"');
            while let (Some(v), Some(label)) = (parts.next(), parts.next()) {
                if let Ok(v) = v.trim().parse::<i64>() {
                    out.push((v, label.trim().to_string()));
                }
            }
            out.sort();
            vals.insert((id & 0x1fff_ffff, sig.to_string()), out);
        } else if let Some(rest) = t.strip_prefix("SIG_VALTYPE_ ") {
            // SIG_VALTYPE_ 100 Speed : 1;
            let mut it = rest.split_whitespace();
            if let (Some(id), Some(sig)) = (it.next().and_then(|v| v.parse::<u32>().ok()), it.next()) {
                let kind = rest
                    .rsplit(':')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .parse::<u32>()
                    .unwrap_or(0);
                float_sigs.insert((id & 0x1fff_ffff, sig.to_string()), kind);
            }
        }
    }
    Ok((msgs, vals, float_sigs))
}

#[derive(Debug)]
pub struct Imported {
    pub mission_toml: String,
    pub packets: usize,
    pub fields: usize,
    pub notes: Vec<String>,
}

/// A mission file from a DBC file's text. `name` names the mission.
pub fn dbc_to_mission(text: &str, name: &str) -> Result<Imported, String> {
    let (msgs, vals, floats) = parse_dbc(text)?;
    if msgs.is_empty() {
        return Err("no BO_ messages in this file; is it a DBC file?".into());
    }
    let mut notes = Vec::new();
    let mut toml = String::new();
    let _ = writeln!(
        toml,
        "# Made by `downranged dbc` from a DBC file. Read the notes it printed: they list what\n# didn't come across. One CAN frame per datagram: `downrange-feed --candump` sends them.\n\ndownrange_schema = 2\n\n[mission]\nname = \"{}\"\n\n[link]\nframing = \"can\"\n",
        crate::infer::sanitize(name)
    );
    let (mut pid, mut total) = (0u8, 0usize);
    let (mut too_many, mut shortened) = (0, 0);
    for m in &msgs {
        // Vector's placeholder message for signals that belong to no frame.
        if m.name == "VECTOR__INDEPENDENT_SIG_MSG" {
            continue;
        }
        if m.dlc == 0 || m.dlc > 64 {
            notes.push(format!("{}: {} data bytes; left out.", m.name, m.dlc));
            continue;
        }
        // A multiplexed message is one packet per multiplexor value, picked by `select`: the
        // signals every frame has, plus that value's own.
        let mux_sig = m.signals.iter().find(|s| s.mux.as_deref() == Some("M"));
        let mut values: Vec<u64> = m
            .signals
            .iter()
            .filter_map(|s| s.mux.as_deref()?.strip_prefix('m')?.parse::<u64>().ok())
            .collect();
        values.sort_unstable();
        values.dedup();
        let mux_place = mux_sig.and_then(|ms| place(ms.start, ms.len, ms.intel, m.dlc).map(|p| (ms, p)));
        let variants: Vec<Option<u64>> = if mux_place.is_some() && !values.is_empty() {
            values.iter().map(|v| Some(*v)).collect()
        } else {
            vec![None]
        };
        for variant in variants {
            if pid == 255 {
                too_many += 1;
                continue;
            }
            let mut fields = String::new();
            let (mut count, mut skipped, mut names) = (0, Vec::new(), Vec::<String>::new());
            let mut muxed = 0;
            for s in &m.signals {
                if let Some(x) = s.mux.as_deref().filter(|x| x.starts_with('m')) {
                    // This variant's own signals come in; another value's, or a nested mux's, don't.
                    if variant.is_none() || x != format!("m{}", variant.unwrap_or(0)) {
                        if variant.is_none() || x.ends_with('M') {
                            muxed += 1;
                        }
                        continue;
                    }
                }
                let float = floats.get(&(m.id, s.name.clone())).copied().unwrap_or(0);
                let mut fname = crate::infer::sanitize(&s.name);
                let base = fname.clone();
                let mut k = 2;
                while names.contains(&fname) {
                    fname = format!("{base}_{k}");
                    k += 1;
                }
                let Some((at, w, lo, big)) = place(s.start, s.len, s.intel, m.dlc) else {
                    skipped.push(format!(
                        "{} (no 1, 2, 4 or 8-byte word in the frame holds bits {}..{})",
                        s.name, s.start, s.len
                    ));
                    continue;
                };
                let whole = lo == 0 && s.len == w * 8;
                let ty = match (float, w, whole) {
                    (1, 4, true) => "f32".to_string(),
                    (2, 8, true) => "f64".to_string(),
                    (1 | 2, _, _) => {
                        skipped.push(format!("{} (a float that isn't a whole aligned word)", s.name));
                        continue;
                    }
                    (_, w, true) if s.signed => format!("i{}", w * 8),
                    (_, w, _) => format!("u{}", w * 8),
                };
                names.push(fname.clone());
                count += 1;
                let _ = writeln!(fields, "  [[packet.field]]\n  name = \"{fname}\"\n  type = \"{ty}\"\n  at = {at}");
                if !whole {
                    let _ = writeln!(fields, "  bits = [{lo}, {}]", s.len);
                    if s.signed {
                        let _ = writeln!(fields, "  signed = true");
                    }
                }
                if big && w > 1 {
                    let _ = writeln!(fields, "  endian = \"big\"");
                }
                if s.scale != 1.0 {
                    let _ = writeln!(fields, "  scale = {:?}", s.scale);
                }
                if s.offset != 0.0 {
                    let _ = writeln!(fields, "  offset = {:?}", s.offset);
                }
                if !s.unit.is_empty() {
                    let u = crate::infer::canonical_unit(&s.unit).map(String::from).unwrap_or_else(|| s.unit.clone());
                    let _ = writeln!(fields, "  unit = {}", crate::infer::toml_str(&u));
                }
                if let Some(v) = vals.get(&(m.id, s.name.clone())).filter(|v| !v.is_empty() && v.len() <= 256) {
                    let st: Vec<String> = v
                        .iter()
                        .map(|(k, l)| {
                            let label = crate::infer::short_label(l);
                            if label.len() < l.len() {
                                shortened += 1;
                            }
                            format!("\"{k}\" = {}", crate::infer::toml_str(&label))
                        })
                        .collect();
                    let _ = writeln!(fields, "  states = {{ {} }}", st.join(", "));
                }
            }
            let label = match variant {
                Some(v) => format!("{} (multiplexor {v})", m.name),
                None => m.name.clone(),
            };
            if muxed > 0 {
                notes.push(format!("{label}: {muxed} multiplexed signal(s) left out."));
            }
            if !skipped.is_empty() {
                notes.push(format!("{label}: left out {}.", skipped.join("; ")));
            }
            if count == 0 {
                notes.push(format!("{label}: no signals that could be placed; left out."));
                continue;
            }
            pid += 1;
            let pname = match variant {
                Some(v) => format!("{}_m{v}", crate::infer::sanitize(&m.name)),
                None => crate::infer::sanitize(&m.name),
            };
            // A field must cover the whole frame for the length check; pad with a last byte if not.
            let _ = writeln!(toml, "[[packet]]\nid = {pid}\nname = \"{pname}\"\ncan_id = {}", m.id);
            if let (Some(v), Some((ms, (at, w, lo, big)))) = (variant, mux_place) {
                let mut sel = format!("{{ at = {at}, type = \"u{}\", value = {v}", w * 8);
                if lo != 0 || ms.len != w * 8 {
                    sel.push_str(&format!(", bits = [{lo}, {}]", ms.len));
                }
                if big && w > 1 {
                    sel.push_str(", endian = \"big\"");
                }
                let _ = writeln!(toml, "select = [{sel} }}]");
            }
            if m.extended && m.id <= 0x7ff {
                let _ = writeln!(toml, "can_extended = true");
            }
            toml.push_str(&fields);
            let _ = writeln!(toml, "  [[packet.field]]\n  name = \"_end\"\n  type = \"u8\"\n  at = {}\n", m.dlc - 1);
            total += count;
        }
    }
    if too_many > 0 {
        notes.push(format!(
            "{too_many} message(s) past the 255th left out: a mission has at most 255 packets. Split the DBC into two missions."
        ));
    }
    if shortened > 0 {
        notes.push(format!("{shortened} value label(s) longer than 64 characters were cut to 64."));
    }
    if pid == 0 {
        return Err(format!("no message had a signal that could be placed. {}", notes.join(" ")));
    }
    downrange_core::schema::Mission::from_toml(&toml)
        .map_err(|e| format!("the mission made from this file doesn't load ({e}). That's a bug in the importer; please report it with the file"))?;
    Ok(Imported {
        mission_toml: toml,
        packets: pid as usize,
        fields: total,
        notes,
    })
}

/// One CAN frame from a line of candump output: (seconds, identifier with bit 31 set if
/// extended, data). None for anything else: remote and error frames, headers, blank lines.
pub fn candump_line(line: &str) -> Option<(Option<f64>, u32, Vec<u8>)> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    // Log format: (1700000000.123456) can0 123#DEADBEEF, or ...123##1DEADBEEF for CAN FD.
    if let Some(rest) = t.strip_prefix('(') {
        let (ts, rest) = rest.split_once(')')?;
        let frame = rest.split_whitespace().nth(1)?;
        let (id, data) = frame.split_once('#')?;
        if data.starts_with('R') {
            return None;
        }
        // CAN FD: a flags nibble after the second '#'.
        let data = data.strip_prefix('#').map(|d| d.get(1..).unwrap_or("")).unwrap_or(data);
        let raw = u32::from_str_radix(id, 16).ok()?;
        if raw & 0x2000_0000 != 0 {
            return None; // error frame
        }
        let id = if id.len() > 3 { (raw & 0x1fff_ffff) | 0x8000_0000 } else { raw };
        let bytes = hex(data)?;
        return Some((ts.trim().parse().ok(), id, bytes));
    }
    // Default format: can0  123   [4]  DE AD BE EF   (or [04] for FD, and "remote request")
    let mut it = t.split_whitespace();
    let _iface = it.next()?;
    let id = it.next()?;
    let n = it.next()?.trim_start_matches('[').trim_end_matches(']').parse::<usize>().ok()?;
    let rest: Vec<&str> = it.collect();
    if rest.first().is_some_and(|r| r.starts_with("remote")) || rest.len() < n {
        return None;
    }
    let raw = u32::from_str_radix(id, 16).ok()?;
    let id = if id.len() > 3 { (raw & 0x1fff_ffff) | 0x8000_0000 } else { raw };
    let bytes = rest[..n].iter().map(|b| u8::from_str_radix(b, 16).ok()).collect::<Option<Vec<u8>>>()?;
    Some((None, id, bytes))
}

fn hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// The datagram `framing = "can"` reads: the identifier, 4 bytes big-endian, then the data.
pub fn datagram(id: u32, data: &[u8]) -> Vec<u8> {
    let mut d = id.to_be_bytes().to_vec();
    d.extend_from_slice(data);
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn signal_placement_by_hand() {
        // Intel 12 bits from bit 4: bytes 0 and 1, little-endian word, shift 4.
        assert_eq!(place(4, 12, true, 8), Some((0, 2, 4, false)));
        // Motorola start 15 (bit 7 of byte 1), 12 bits: all of byte 1 and the top of byte 2.
        assert_eq!(place(15, 12, false, 8), Some((1, 2, 4, true)));
        // Motorola start 7, 16 bits: bytes 0 and 1 big-endian, whole.
        assert_eq!(place(7, 16, false, 8), Some((0, 2, 0, true)));
        // Motorola start 3, 4 bits: the low nibble of byte 0.
        assert_eq!(place(3, 4, false, 8), Some((0, 1, 0, true)));
        // Intel across 3 bytes (bits 20..43): a 4-byte word.
        assert_eq!(place(20, 24, true, 8), Some((2, 4, 4, false)));
        // At the end of a 3-byte frame the word starts earlier.
        assert_eq!(place(16, 8, true, 3), Some((2, 1, 0, false)));
        assert_eq!(place(12, 16, true, 3), None, "bits 12..27 run past a 3-byte frame");
    }

    /// A second way to read a signal, bit by bit. Intel: bit p is bit p%8 of byte p/8, least
    /// significant first. Motorola: turn the start bit into a network bit number (byte-major,
    /// most significant bit of each byte first) and read `len` bits forward from there.
    fn reference(data: &[u8], start: u32, len: u32, intel: bool) -> Option<u64> {
        let mut v: u64 = 0;
        if intel {
            for i in 0..len {
                let p = start + i;
                let b = (*data.get((p / 8) as usize)? >> (p % 8)) & 1;
                v |= (b as u64) << i;
            }
        } else {
            let msb = 8 * (start / 8) + (7 - start % 8);
            for i in 0..len {
                let n = msb + i;
                let b = (*data.get((n / 8) as usize)? >> (7 - n % 8)) & 1;
                v = (v << 1) | b as u64;
            }
        }
        Some(v)
    }

    fn by_place(data: &[u8], start: u32, len: u32, intel: bool) -> Option<u64> {
        let (at, w, lo, big) = place(start, len, intel, data.len() as u32)?;
        let mut le = [0u8; 8];
        let bytes = &data[at as usize..(at + w) as usize];
        if big {
            for (i, b) in bytes.iter().rev().enumerate() {
                le[i] = *b;
            }
        } else {
            le[..w as usize].copy_from_slice(bytes);
        }
        let mask = if len == 64 { u64::MAX } else { (1u64 << len) - 1 };
        Some((u64::from_le_bytes(le) >> lo) & mask)
    }

    #[test]
    fn placement_agrees_with_a_bit_by_bit_reading_everywhere_in_a_frame() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut checked = 0;
        for _ in 0..4 {
            let mut data = [0u8; 8];
            for b in data.iter_mut() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *b = seed as u8;
            }
            for intel in [true, false] {
                for start in 0..64 {
                    for len in 1..=64 {
                        let r = reference(&data, start, len, intel);
                        let p = by_place(&data, start, len, intel);
                        if r.is_some() {
                            // Every signal inside an 8-byte frame has a place.
                            assert_eq!(p, r, "intel={intel} start={start} len={len}");
                            checked += 1;
                        } else {
                            assert_eq!(p, None, "intel={intel} start={start} len={len} runs past the frame");
                        }
                    }
                }
            }
        }
        assert!(checked > 10_000, "{checked}");
    }

    const DBC: &str = r#"VERSION ""
BO_ 291 ENGINE: 8 ECU
 SG_ RPM : 7|16@0+ (0.25,0) [0|16383.75] "rpm" Vector__XXX
 SG_ COOLANT : 16|8@1- (1,-40) [-168|87] "degC" Vector__XXX
 SG_ GEAR : 31|4@0+ (1,0) [0|15] "" Vector__XXX
 SG_ TORQUE : 36|12@1- (0.5,0) [-1024|1023.5] "N*m" Vector__XXX
BO_ 2565865471 BMS_EXT: 4 BMS
 SG_ PACK_V : 0|16@1+ (0.01,0) [0|655.35] "V" Vector__XXX
 SG_ MUX : 16|8@1+ (1,0) [0|255] "" Vector__XXX
 SG_ CELL_A m0 : 24|8@1+ (0.02,0) [0|5.1] "V" Vector__XXX
VAL_ 291 GEAR 0 "P" 1 "R" 2 "N" 3 "D" ;
"#;

    #[test]
    fn a_dbc_becomes_a_mission_that_decodes_a_frame() {
        let imp = dbc_to_mission(DBC, "car").unwrap();
        assert_eq!((imp.packets, imp.fields), (2, 6), "{}", imp.mission_toml);
        assert!(imp.notes.iter().any(|n| n.contains("BMS_EXT: 1 multiplexed")), "{:?}", imp.notes);
        let m = Mission::from_toml(&imp.mission_toml).unwrap();
        // RPM 3000 (12000 raw, big-endian in bytes 0-1); coolant 50 degC (90 raw, signed, byte 2);
        // gear D (3): Motorola start bit 31 is bit 7 of byte 3, so the high nibble; torque -100.5 N*m (-201 raw, 12 bits
        // from bit 36, Intel).
        let mut data = [0u8; 8];
        data[0..2].copy_from_slice(&12_000u16.to_be_bytes());
        data[2] = 90;
        data[3] = 0x30;
        let t = (-201i32 as u32) & 0xfff;
        let word = u16::from_le_bytes([data[4], data[5]]) | ((t as u16) << 4);
        data[4..6].copy_from_slice(&word.to_le_bytes());
        let dg = datagram(291, &data);
        let (h, _) = m.can_header(&dg).unwrap();
        let mut got = Vec::new();
        m.decode(&h, &dg[4..], |c, v| got.push((m.channels[c.0 as usize].name.clone(), v)))
            .unwrap();
        let get = |n: &str| got.iter().find(|g| g.0 == n).unwrap_or_else(|| panic!("{n}: {got:?}")).1;
        assert_eq!(get("engine.rpm"), 3000.0);
        assert_eq!(get("engine.coolant"), 50.0);
        assert_eq!(get("engine.gear"), 3.0);
        assert_eq!(get("engine.torque"), -100.5);
        let gear = m.channels.iter().find(|c| c.name == "engine.gear").unwrap();
        assert_eq!(gear.state_name(3.0), Some("D"));
        // The extended frame is found by its 29-bit identifier.
        let (h, _) = m
            .can_header(&datagram((2565865471u32 & 0x1fff_ffff) | 0x8000_0000, &[0x10, 0x27, 0, 0]))
            .unwrap();
        let mut v = Vec::new();
        m.decode(&h, &[0x10, 0x27, 0, 0], |_, x| v.push(x)).unwrap();
        assert!((v[0] - 100.0).abs() < 1e-9);
        assert!(m.can_header(&datagram(292, &data)).is_err());
        assert!(m.can_header(&datagram(291, &data[..7])).is_err(), "a short frame is a length error");
    }

    #[test]
    fn a_multiplexed_message_is_a_packet_per_multiplexor_value() {
        let dbc = r#"BO_ 400 CELLS: 8 BMS
 SG_ PACK_I : 0|16@1- (0.1,0) [0|0] "A" X
 SG_ GROUP M : 16|8@1+ (1,0) [0|255] "" X
 SG_ CELL1 m0 : 24|16@1+ (0.001,0) [0|5] "V" X
 SG_ CELL2 m0 : 40|16@1+ (0.001,0) [0|5] "V" X
 SG_ CELL3 m1 : 24|16@1+ (0.001,0) [0|5] "V" X
"#;
        let imp = dbc_to_mission(dbc, "bms").unwrap();
        assert_eq!((imp.packets, imp.fields), (2, 7), "{}\n{:?}", imp.mission_toml, imp.notes);
        let m = Mission::from_toml(&imp.mission_toml).unwrap();
        let frame = |group: u8, cell: u16| {
            let mut d = [0u8; 8];
            d[0..2].copy_from_slice(&(-125i16).to_le_bytes());
            d[2] = group;
            d[3..5].copy_from_slice(&cell.to_le_bytes());
            datagram(400, &d)
        };
        let read = |dg: &[u8]| {
            let (h, _) = m.can_header(dg).unwrap();
            let mut got = Vec::new();
            m.decode(&h, &dg[4..], |c, v| got.push((m.channels[c.0 as usize].name.clone(), v)))
                .unwrap();
            got
        };
        let g0 = read(&frame(0, 3_712));
        assert!(g0.iter().any(|(n, v)| n == "cells_m0.cell1" && (*v - 3.712).abs() < 1e-9), "{g0:?}");
        assert!(g0.iter().any(|(n, v)| n == "cells_m0.pack_i" && (*v + 12.5).abs() < 1e-9));
        let g1 = read(&frame(1, 3_650));
        assert!(g1.iter().any(|(n, v)| n == "cells_m1.cell3" && (*v - 3.65).abs() < 1e-9), "{g1:?}");
        assert!(m.can_header(&frame(7, 0)).is_err(), "a multiplexor value the DBC doesn't have");
    }

    #[test]
    fn candump_both_formats() {
        assert_eq!(
            candump_line("(1700000000.250000) can0 123#DEADBEEF"),
            Some((Some(1_700_000_000.25), 0x123, vec![0xde, 0xad, 0xbe, 0xef]))
        );
        assert_eq!(
            candump_line("(0.0) can0 18FEF100#00"),
            Some((Some(0.0), 0x18fef100 | 0x8000_0000, vec![0]))
        );
        assert_eq!(
            candump_line("  can0  123   [4]  DE AD BE EF"),
            Some((None, 0x123, vec![0xde, 0xad, 0xbe, 0xef]))
        );
        assert_eq!(
            candump_line("(1.0) can0 123##1AABB"),
            Some((Some(1.0), 0x123, vec![0xaa, 0xbb])),
            "CAN FD"
        );
        assert_eq!(candump_line("(1.0) can0 123#R"), None, "remote frame");
        assert_eq!(candump_line("  can0  123   [4]  remote request"), None);
        assert_eq!(candump_line("(1.0) can0 20000080#0000000000000000"), None, "error frame");
        assert_eq!(candump_line("garbage"), None);
    }
}

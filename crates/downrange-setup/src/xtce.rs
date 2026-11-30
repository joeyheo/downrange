//! XTCE (OMG XML Telemetric and Command Exchange) to a mission file, for CCSDS space packets.
//!
//! What it reads: the telemetry side of every SpaceSystem in the file. Each concrete
//! SequenceContainer whose chain of base containers restricts a parameter named like APID to a
//! value becomes a packet with that `apid`. The first 48 bits of the root container are the CCSDS
//! primary header, which `framing = "ccsds"` reads itself, so its entries are left out and field
//! offsets count from the data field.
//!
//! Parameter types: integer, enumerated, boolean and float encodings of a fixed size, and
//! aggregates of those. Big-endian, as XTCE's default. An integer that isn't a whole 8, 16, 32 or
//! 64 bits on a byte boundary becomes a `bits` field of the word holding it, `signed` if it is. Calibration:
//! polynomial, and linear spline as a table. Units, enumeration labels and default static alarm
//! ranges come across.
//!
//! What it doesn't: commands, strings, variable-length entries, include conditions, context
//! alarms, math-operation calibrators, little-endian encodings, and headers that aren't a CCSDS
//! primary header. Every one it meets is
//! named in the notes, with the container or parameter, so nothing is dropped silently.

use std::collections::HashMap;
use std::fmt::Write as _;

use roxmltree::Node;

#[derive(Debug, Clone)]
enum Enc {
    Int { bits: u32, signed: bool },
    Float { bits: u32 },
    Agg(Vec<(String, String)>),
    Unsupported(String),
}

#[derive(Debug, Clone)]
struct Type {
    enc: Enc,
    unit: String,
    states: Vec<(i64, String)>,
    poly: Option<Vec<f64>>,
    table: Option<Vec<[f64; 2]>>,
    cal_note: Option<String>,
    /// warn low, warn high, alarm low, alarm high
    alarm: [Option<f64>; 4],
}

#[derive(Debug, Clone)]
struct Entry {
    param: String,
    /// A ContainerRefEntry: the container whose entries go here.
    container: Option<String>,
    /// (relative to container start?, bits)
    location: Option<(bool, i64)>,
}

#[derive(Debug, Clone)]
struct Container {
    abstract_: bool,
    entries: Vec<Entry>,
    unsupported_entries: Vec<String>,
    base: Option<(String, Vec<(String, String)>)>,
}

/// The last part of a reference: "/BogusSAT/SC001/X" and "Agg.Member" style paths keep the
/// part a lookup by name needs.
fn short(r: &str) -> String {
    r.rsplit('/').next().unwrap_or(r).to_string()
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

fn descendants<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.descendants().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn num(n: Node, attr: &str) -> Option<f64> {
    n.attribute(attr).and_then(|v| v.trim().parse().ok())
}

fn parse_type(n: Node) -> Type {
    let kind = n.tag_name().name();
    let unit = child(n, "UnitSet")
        .and_then(|u| child(u, "Unit"))
        .and_then(|u| u.text())
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let mut t = Type {
        enc: Enc::Unsupported(String::new()),
        unit,
        states: Vec::new(),
        poly: None,
        table: None,
        cal_note: None,
        alarm: [None; 4],
    };
    let int_enc = |e: Node, signed_default: bool| -> Enc {
        let bits = e.attribute("sizeInBits").and_then(|v| v.parse().ok()).unwrap_or(8);
        let encoding = e
            .attribute("encoding")
            .unwrap_or(if signed_default { "twosComplement" } else { "unsigned" });
        if e.attribute("byteOrder").is_some_and(|b| b.contains("least")) {
            return Enc::Unsupported("a little-endian integer encoding".into());
        }
        match encoding {
            "unsigned" => Enc::Int { bits, signed: false },
            "twosComplement" | "twosCompliment" => Enc::Int { bits, signed: true },
            other => Enc::Unsupported(format!("integer encoding {other}")),
        }
    };
    match kind {
        "IntegerParameterType" | "EnumeratedParameterType" | "BooleanParameterType" => {
            let signed = n.attribute("signed").map(|s| s == "true").unwrap_or(false);
            t.enc = match child(n, "IntegerDataEncoding") {
                Some(e) => int_enc(e, signed),
                None => Enc::Unsupported(format!("{kind} without an integer encoding")),
            };
            if kind == "EnumeratedParameterType" {
                if let Some(l) = child(n, "EnumerationList") {
                    for e in l.children().filter(|c| c.tag_name().name() == "Enumeration") {
                        if let (Some(v), Some(label)) = (e.attribute("value").and_then(|v| v.parse::<i64>().ok()), e.attribute("label")) {
                            t.states.push((v, label.to_string()));
                        }
                    }
                }
            }
            if kind == "BooleanParameterType" {
                t.states = vec![
                    (0, n.attribute("zeroStringValue").unwrap_or("False").to_string()),
                    (1, n.attribute("oneStringValue").unwrap_or("True").to_string()),
                ];
            }
        }
        "FloatParameterType" => {
            t.enc = match (child(n, "FloatDataEncoding"), child(n, "IntegerDataEncoding")) {
                (Some(e), _) => {
                    let bits = e.attribute("sizeInBits").and_then(|v| v.parse().ok()).unwrap_or(32);
                    match e.attribute("encoding").unwrap_or("IEEE754_1985") {
                        "IEEE754_1985" | "IEEE754" if bits == 32 || bits == 64 => Enc::Float { bits },
                        other => Enc::Unsupported(format!("float encoding {other} of {bits} bits")),
                    }
                }
                // A float parameter carried as a raw integer and calibrated.
                (None, Some(e)) => int_enc(e, false),
                (None, None) => Enc::Unsupported("a float type without an encoding".into()),
            };
        }
        "AggregateParameterType" => {
            let members = child(n, "MemberList")
                .map(|l| {
                    l.children()
                        .filter(|c| c.tag_name().name() == "Member")
                        .filter_map(|m| Some((m.attribute("name")?.to_string(), short(m.attribute("typeRef")?))))
                        .collect()
                })
                .unwrap_or_default();
            t.enc = Enc::Agg(members);
        }
        other => t.enc = Enc::Unsupported(other.trim_end_matches("ParameterType").to_lowercase() + " parameters"),
    }
    // Calibration, from the encoding's DefaultCalibrator.
    let enc_node = child(n, "IntegerDataEncoding").or_else(|| child(n, "FloatDataEncoding"));
    if let Some(cal) = enc_node.and_then(|e| child(e, "DefaultCalibrator")) {
        if let Some(p) = child(cal, "PolynomialCalibrator") {
            let terms: Vec<(usize, f64)> = p
                .children()
                .filter(|c| c.tag_name().name() == "Term")
                .filter_map(|c| Some((num(c, "exponent")? as usize, num(c, "coefficient")?)))
                .collect();
            let max = terms.iter().map(|t| t.0).max().unwrap_or(0);
            if max >= 8 {
                t.cal_note = Some(format!("a polynomial of degree {max}; Downrange takes up to 7"));
            } else {
                let mut c = vec![0.0; max + 1];
                for (e, k) in terms {
                    c[e] += k;
                }
                t.poly = Some(c);
            }
        } else if let Some(s) = child(cal, "SplineCalibrator") {
            let order = num(s, "order").unwrap_or(1.0);
            let mut pts: Vec<[f64; 2]> = s
                .children()
                .filter(|c| c.tag_name().name() == "SplinePoint")
                .filter_map(|c| Some([num(c, "raw")?, num(c, "calibrated")?]))
                .collect();
            pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
            if order != 1.0 {
                t.cal_note = Some(format!("a spline of order {order}; Downrange takes linear (order 1)"));
            } else if pts.len() < 2 || pts.windows(2).any(|w| w[0][0] == w[1][0]) {
                t.cal_note = Some("a spline without two distinct raw points".into());
            } else {
                t.table = Some(pts);
            }
        } else {
            let what = cal
                .children()
                .find(|c| c.is_element())
                .map(|c| c.tag_name().name().to_string())
                .unwrap_or_default();
            t.cal_note = Some(format!("a {what}, which isn't imported"));
        }
    }
    // Default static alarm ranges. Exclusive and inclusive bounds are both taken as the bound.
    if let Some(ranges) = child(n, "DefaultAlarm").and_then(|a| child(a, "StaticAlarmRanges")) {
        let bound = |r: Option<Node>, lo: bool| -> Option<f64> {
            let r = r?;
            if lo {
                num(r, "minInclusive").or_else(|| num(r, "minExclusive"))
            } else {
                num(r, "maxInclusive").or_else(|| num(r, "maxExclusive"))
            }
        };
        let (w, c) = (child(ranges, "WarningRange"), child(ranges, "CriticalRange"));
        t.alarm = [bound(w, true), bound(w, false), bound(c, true), bound(c, false)];
    }
    t
}

fn parse_container(n: Node) -> Container {
    let mut entries = Vec::new();
    let mut unsupported = Vec::new();
    if let Some(list) = child(n, "EntryList") {
        for e in list.children().filter(|c| c.is_element()) {
            let name = e.tag_name().name();
            if name == "ContainerRefEntry" && child(e, "IncludeCondition").is_none() {
                let location = child(e, "LocationInContainerInBits").and_then(|l| {
                    let from_start = l.attribute("referenceLocation").unwrap_or("previousEntry") == "containerStart";
                    let v = descendants(l, "FixedValue").next()?.text()?.trim().parse::<i64>().ok()?;
                    Some((from_start, v))
                });
                entries.push(Entry {
                    param: String::new(),
                    container: Some(short(e.attribute("containerRef").unwrap_or(""))),
                    location,
                });
                continue;
            }
            if name != "ParameterRefEntry" {
                unsupported.push(format!(
                    "{name} {}",
                    e.attribute("containerRef").or(e.attribute("parameterRef")).unwrap_or("")
                ));
                continue;
            }
            if child(e, "IncludeCondition").is_some() {
                unsupported.push(format!("{} (only included on a condition)", e.attribute("parameterRef").unwrap_or("")));
                continue;
            }
            let location = child(e, "LocationInContainerInBits").and_then(|l| {
                let from_start = l.attribute("referenceLocation").unwrap_or("previousEntry") == "containerStart";
                let v = descendants(l, "FixedValue").next()?.text()?.trim().parse::<i64>().ok()?;
                Some((from_start, v))
            });
            entries.push(Entry {
                param: short(e.attribute("parameterRef").unwrap_or("")),
                container: None,
                location,
            });
        }
    }
    let base = child(n, "BaseContainer").map(|b| {
        let comps = descendants(b, "Comparison")
            .filter_map(|c| {
                let op = c.attribute("comparisonOperator").unwrap_or("==");
                let value = c.attribute("value")?.to_string();
                // An operator other than equality can't pick a packet; keep it so it can be named.
                Some((
                    c.attribute("parameterRef")?.to_string(),
                    if op == "==" { value } else { format!("{op}{value}") },
                ))
            })
            .collect();
        (short(b.attribute("containerRef").unwrap_or("")), comps)
    });
    Container {
        abstract_: n.attribute("abstract") == Some("true"),
        entries,
        unsupported_entries: unsupported,
        base,
    }
}

type Placed = Vec<(i64, String, String)>;

/// Lay out entries from bit `start`, continuing at `pos`, into (bit, leaf name, type). A
/// ContainerRefEntry places that container's entries in line. An error names what can't be placed.
#[allow(clippy::too_many_arguments)]
fn place_entries(
    entries: &[Entry],
    containers: &HashMap<&str, &Container>,
    params: &HashMap<String, String>,
    types: &HashMap<String, Type>,
    start: i64,
    pos: &mut i64,
    placed: &mut Placed,
    depth: u32,
) -> Result<(), String> {
    if depth > 8 {
        return Err("containers included more than 8 deep".into());
    }
    for e in entries {
        let p = match e.location {
            Some((true, v)) => start + v,
            Some((false, v)) => *pos + v,
            None => *pos,
        };
        if let Some(cname) = &e.container {
            let c = containers
                .get(cname.as_str())
                .ok_or(format!("included container {cname} isn't in the file"))?;
            if !c.unsupported_entries.is_empty() {
                return Err(format!(
                    "included container {cname} has entries that can't be placed: {}",
                    c.unsupported_entries.join(", ")
                ));
            }
            *pos = p;
            place_entries(&c.entries, containers, params, types, p, pos, placed, depth + 1)?;
            continue;
        }
        let tname = params.get(&e.param).ok_or(format!("{}: parameter isn't defined", e.param))?;
        let mut ls = Vec::new();
        leaves(types, tname, &e.param, 0, &mut ls).map_err(|why| format!("{}: {why}", e.param))?;
        let mut at = p;
        for (lname, lt) in ls {
            let b = match &types.get(&lt).ok_or(format!("type {lt} isn't defined"))?.enc {
                Enc::Int { bits, .. } | Enc::Float { bits } => *bits,
                Enc::Unsupported(why) => return Err(format!("{lname}: {why}")),
                Enc::Agg(_) => return Err(format!("{lname}: an aggregate")),
            };
            placed.push((at, lname, lt));
            at += b as i64;
        }
        *pos = at;
    }
    Ok(())
}

/// Bits of a parameter type, and its leaves: (name suffix, type) for aggregates.
fn leaves(types: &HashMap<String, Type>, tname: &str, prefix: &str, depth: u32, out: &mut Vec<(String, String)>) -> Result<(), String> {
    let t = types.get(tname).ok_or(format!("type {tname} isn't defined"))?;
    match &t.enc {
        Enc::Agg(m) if depth < 8 => {
            for (mname, mt) in m {
                leaves(types, mt, &format!("{prefix}_{mname}"), depth + 1, out)?;
            }
            Ok(())
        }
        Enc::Agg(_) => Err("aggregates nested too deep".into()),
        _ => {
            out.push((prefix.to_string(), tname.to_string()));
            Ok(())
        }
    }
}

/// A mission file from XTCE text, with notes on everything that didn't come across.
#[derive(Debug)]
pub struct Imported {
    pub mission_toml: String,
    pub packets: usize,
    pub fields: usize,
    pub notes: Vec<String>,
}

pub fn convert(xml: &str) -> Result<Imported, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("not XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "SpaceSystem" {
        return Err(format!("the root element is {}, not an XTCE SpaceSystem", root.tag_name().name()));
    }
    let mission_name = crate::infer::sanitize(root.attribute("name").unwrap_or("xtce"));
    let (mut types, mut params, mut containers) = (HashMap::new(), HashMap::new(), Vec::<(String, Container)>::new());
    for tm in descendants(root, "TelemetryMetaData") {
        if let Some(set) = child(tm, "ParameterTypeSet") {
            for t in set.children().filter(|c| c.is_element()) {
                if let Some(name) = t.attribute("name") {
                    types.entry(name.to_string()).or_insert_with(|| parse_type(t));
                }
            }
        }
        if let Some(set) = child(tm, "ParameterSet") {
            for p in set.children().filter(|c| c.tag_name().name() == "Parameter") {
                if let (Some(name), Some(tr)) = (p.attribute("name"), p.attribute("parameterTypeRef")) {
                    params.entry(name.to_string()).or_insert_with(|| short(tr));
                }
            }
        }
        if let Some(set) = child(tm, "ContainerSet") {
            for c in set.children().filter(|c| c.tag_name().name() == "SequenceContainer") {
                if let Some(name) = c.attribute("name") {
                    containers.push((name.to_string(), parse_container(c)));
                }
            }
        }
    }
    let by_name: HashMap<&str, &Container> = containers.iter().map(|(n, c)| (n.as_str(), c)).collect();
    let mut notes = Vec::new();
    let bits_of = |tname: &str| -> Result<u32, String> {
        match &types.get(tname).ok_or(format!("type {tname} isn't defined"))?.enc {
            Enc::Int { bits, .. } | Enc::Float { bits } => Ok(*bits),
            Enc::Unsupported(why) => Err(why.clone()),
            Enc::Agg(_) => Err("an aggregate".into()),
        }
    };
    let mut toml = String::new();
    let _ = writeln!(
        toml,
        "# Made by `downranged xtce` from an XTCE file. Read the notes it printed: they list what\n# didn't come across. CCSDS space packets, one per datagram; field offsets count from the\n# data field, after the 6-byte primary header.\n\ndownrange_schema = 2\n\n[mission]\nname = \"{mission_name}\"\n\n[link]\nframing = \"ccsds\"\n"
    );
    let (mut packet_id, mut total_fields) = (0u8, 0usize);
    // (APID, picked by select)
    let mut used_apids: Vec<(u16, bool)> = Vec::new();
    for (cname, c) in &containers {
        if c.abstract_ {
            continue;
        }
        // The chain from the root down to this container.
        let mut chain = vec![(cname.as_str(), c)];
        let mut comps: Vec<(String, String)> = Vec::new();
        let mut cur = c;
        let mut broken = None;
        while let Some((b, cs)) = &cur.base {
            comps.extend(cs.iter().cloned());
            match by_name.get(b.as_str()) {
                Some(bc) if chain.len() < 16 => {
                    chain.push((b.as_str(), bc));
                    cur = bc;
                }
                _ => {
                    broken = Some(format!("its base container {b} isn't in the file"));
                    break;
                }
            }
        }
        if let Some(why) = broken {
            notes.push(format!("Container {cname} left out: {why}."));
            continue;
        }
        chain.reverse();
        let apid = comps.iter().find(|(r, _)| {
            let last = r.rsplit(['/', '.']).next().unwrap_or(r).to_ascii_lowercase();
            last.contains("apid")
        });
        let Some((_, apid)) = apid else {
            if c.base.is_some() || !c.entries.is_empty() {
                notes.push(format!(
                    "Container {cname} left out: nothing in its base containers restricts an APID, so a CCSDS packet can't be matched to it."
                ));
            }
            continue;
        };
        let Ok(apid) = apid.trim().parse::<u16>() else {
            notes.push(format!("Container {cname} left out: its APID '{apid}' isn't a number."));
            continue;
        };
        if apid > 2047 {
            notes.push(format!("Container {cname} left out: APID {apid} is past 2047."));
            continue;
        }
        // Lay out every entry from bit 0 of the packet.
        let mut placed: Vec<(i64, String, String)> = Vec::new(); // (bit, name, type)
        let mut skipped: Vec<String> = Vec::new();
        let mut pos: i64 = 0;
        let mut layout_ok = true;
        for (_, cc) in &chain {
            let start = pos;
            for u in &cc.unsupported_entries {
                skipped.push(format!("{u}: not a plain parameter entry"));
            }
            if let Err(why) = place_entries(&cc.entries, &by_name, &params, &types, start, &mut pos, &mut placed, 0) {
                skipped.push(why);
                layout_ok = false;
            }
            if !layout_ok {
                break;
            }
        }
        if !layout_ok {
            notes.push(format!("Container {cname} left out: {}.", skipped.join("; ")));
            continue;
        }
        packet_id = packet_id.checked_add(1).ok_or("more than 255 packets")?;
        // The other restrictions in the chain become select conditions on the data field: a PUS
        // service and subservice, say. Ones in the primary header (version, type) are what CCSDS
        // framing reads already.
        let mut selects: Vec<String> = Vec::new();
        let mut select_problem = None;
        for (r, v) in &comps {
            let last = r.rsplit(['/', '.']).next().unwrap_or(r).to_ascii_lowercase();
            if last.contains("apid") {
                continue;
            }
            let norm = r.trim_start_matches('/').replace(['/', '.'], "_");
            let found = placed.iter().find(|(_, n, _)| *n == norm).or_else(|| {
                placed
                    .iter()
                    .find(|(_, n, _)| norm.ends_with(&format!("_{n}")) || n.ends_with(&format!("_{norm}")))
            });
            let Some((bit, lname, tname)) = found else {
                select_problem = Some(format!("its restriction on {r} names a parameter that isn't in the packet"));
                break;
            };
            if *bit < 48 {
                continue;
            }
            let t = &types[tname];
            let Enc::Int { bits, signed: false } = t.enc else {
                select_problem = Some(format!("its restriction on {lname} isn't on an unsigned integer"));
                break;
            };
            let value = match v.trim().parse::<u64>() {
                Ok(n) => n,
                Err(_) => match t.states.iter().find(|(_, l)| l == v.trim()) {
                    Some((n, _)) if *n >= 0 => *n as u64,
                    _ => {
                        select_problem = Some(format!("its restriction {lname} {v} isn't an equality with a number or label"));
                        break;
                    }
                },
            };
            let b = bit - 48;
            let (start, off) = ((b / 8) as u32, (b % 8) as u32);
            let Some(word) = [8u32, 16, 32, 64].into_iter().find(|w| off + bits <= *w) else {
                select_problem = Some(format!("its restriction on {lname} spans too many bytes"));
                break;
            };
            let mut sel = format!("{{ at = {start}, type = \"u{word}\", value = {value}");
            if off != 0 || bits != word {
                sel.push_str(&format!(", bits = [{}, {bits}]", word - off - bits));
            }
            if word > 8 {
                sel.push_str(", endian = \"big\"");
            }
            sel.push_str(" }");
            selects.push(sel);
        }
        if let Some(why) = select_problem {
            packet_id -= 1;
            notes.push(format!("Container {cname} left out: {why}."));
            continue;
        }
        if selects.is_empty() && used_apids.iter().any(|(a, sel)| *a == apid && !sel) {
            packet_id -= 1;
            notes.push(format!(
                "Container {cname} left out: another packet already has APID {apid}, and nothing in the data field tells them apart."
            ));
            continue;
        }
        used_apids.push((apid, !selects.is_empty()));
        let pname = crate::infer::sanitize(cname);
        let _ = writeln!(toml, "[[packet]]\nid = {packet_id}\nname = \"{pname}\"\napid = {apid}");
        if !selects.is_empty() {
            let _ = writeln!(toml, "select = [{}]", selects.join(", "));
        }
        let mut names: Vec<String> = Vec::new();
        let mut fields = 0;
        // Entries placed with LocationInContainerInBits can land on top of others. Say so rather
        // than guess which reading of the position the file meant.
        let mut spans: Vec<(i64, i64, &str)> = placed
            .iter()
            .filter(|(b, ..)| *b >= 48)
            .filter_map(|(b, n, t)| bits_of(t).ok().map(|w| (*b, b + w as i64, n.as_str())))
            .collect();
        spans.sort_by_key(|s| s.0);
        let overlaps: Vec<String> = spans
            .iter()
            .enumerate()
            .flat_map(|(i, a)| {
                spans[i + 1..]
                    .iter()
                    .filter(move |b| b.0 < a.1)
                    .map(move |b| format!("{} and {}", a.2, b.2))
            })
            .take(5)
            .collect();
        if !overlaps.is_empty() {
            notes.push(format!(
                "{pname}: fields overlap ({}). Check their LocationInContainerInBits: Downrange counts containerStart from where this container's own entries begin.",
                overlaps.join(", ")
            ));
        }
        for (bit, lname, tname) in &placed {
            if *bit < 48 {
                continue; // the primary header
            }
            let t = &types[tname];
            let b = bit - 48;
            let (start, off) = (b / 8, (b % 8) as u32);
            let (ty, bits, endian) = match t.enc {
                Enc::Float { bits } if off == 0 => (if bits == 32 { "f32" } else { "f64" }, None, true),
                Enc::Int { bits, signed } if off == 0 && [8, 16, 32, 64].contains(&bits) => {
                    let ty = match (bits, signed) {
                        (8, false) => "u8",
                        (8, true) => "i8",
                        (16, false) => "u16",
                        (16, true) => "i16",
                        (32, false) => "u32",
                        (32, true) => "i32",
                        (64, false) => "u64",
                        _ => "i64",
                    };
                    (ty, None, bits > 8)
                }
                Enc::Int { bits, signed } if off + bits <= 64 => {
                    let word = [8u32, 16, 32, 64].into_iter().find(|w| off + bits <= *w).unwrap_or(64);
                    let ty = match word {
                        8 => "u8",
                        16 => "u16",
                        32 => "u32",
                        _ => "u64",
                    };
                    (ty, Some([word - off - bits, bits, signed as u32]), word > 8)
                }
                _ => {
                    skipped.push(format!("{lname}: a value Downrange can't place at bit {b} of the data field"));
                    continue;
                }
            };
            let mut fname = crate::infer::sanitize(lname);
            if fname.is_empty() {
                fname = format!("f{fields}");
            }
            let base = fname.clone();
            let mut k = 2;
            while names.contains(&fname) {
                fname = format!("{base}_{k}");
                k += 1;
            }
            names.push(fname.clone());
            fields += 1;
            let _ = writeln!(toml, "  [[packet.field]]\n  name = \"{fname}\"\n  type = \"{ty}\"\n  at = {start}");
            if let Some([lo, n, signed]) = bits {
                let _ = writeln!(toml, "  bits = [{lo}, {n}]");
                if signed == 1 {
                    let _ = writeln!(toml, "  signed = true");
                }
            }
            if endian {
                let _ = writeln!(toml, "  endian = \"big\"");
            }
            if !t.unit.is_empty() {
                let u = crate::infer::canonical_unit(&t.unit).map(String::from).unwrap_or_else(|| t.unit.clone());
                let _ = writeln!(toml, "  unit = {}", crate::infer::toml_str(&u));
            }
            if let Some(p) = &t.poly {
                let _ = writeln!(toml, "  poly = {p:?}");
            } else if let Some(tb) = &t.table {
                let pts: Vec<String> = tb.iter().map(|p| format!("[{:?}, {:?}]", p[0], p[1])).collect();
                let _ = writeln!(toml, "  table = [{}]", pts.join(", "));
            }
            if let Some(n) = &t.cal_note {
                notes.push(format!("{pname}.{fname}: its calibrator is {n}; raw values are shown."));
            }
            if !t.states.is_empty() {
                let s: Vec<String> = t
                    .states
                    .iter()
                    .map(|(v, l)| format!("\"{v}\" = {}", crate::infer::toml_str(&crate::infer::short_label(l))))
                    .collect();
                let _ = writeln!(toml, "  states = {{ {} }}", s.join(", "));
            }
            let [wl, wh, al, ah] = t.alarm;
            let ordered = {
                let v: Vec<f64> = [al, wl, wh, ah].into_iter().flatten().collect();
                v.windows(2).all(|w| w[0] <= w[1])
            };
            if [wl, wh, al, ah].iter().any(|x| x.is_some()) {
                if ordered {
                    let _ = writeln!(toml, "  [packet.field.limit]");
                    for (k, v) in [("alarm_low", al), ("warn_low", wl), ("warn_high", wh), ("alarm_high", ah)] {
                        if let Some(v) = v {
                            let _ = writeln!(toml, "  {k} = {v:?}");
                        }
                    }
                } else {
                    notes.push(format!(
                        "{pname}.{fname}: its alarm ranges aren't nested (critical outside warning), so they were left out."
                    ));
                }
            }
        }
        if !skipped.is_empty() {
            notes.push(format!("{pname}: left out {}.", skipped.join("; ")));
        }
        if fields == 0 {
            notes.push(format!("{pname}: no fields in its data field could be placed."));
        }
        total_fields += fields;
        toml.push('\n');
    }
    if packet_id == 0 {
        return Err(format!(
            "no telemetry container in this file is told apart by an APID, so there are no CCSDS packets to import.{}",
            if notes.is_empty() {
                String::new()
            } else {
                format!(" {}", notes.join(" "))
            }
        ));
    }
    let context = xml.matches("ContextAlarm").count() / 2;
    if context > 0 {
        notes.push(format!("{context} context alarm(s) left out: only default alarm ranges are imported."));
    }
    downrange_core::schema::Mission::from_toml(&toml)
        .map_err(|e| format!("the mission made from this file doesn't load ({e}). That's a bug in the importer; please report it with the file"))?;
    Ok(Imported {
        mission_toml: toml,
        packets: packet_id as usize,
        fields: total_fields,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    /// A small XTCE file written for this test, in the shape most CCSDS databases take: a header
    /// container, a telemetry base, and packets restricted by APID through an aggregate member.
    const XTCE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<SpaceSystem xmlns="http://www.omg.org/spec/XTCE/20180204" name="TestSat">
  <TelemetryMetaData>
    <ParameterTypeSet>
      <IntegerParameterType name="U3" signed="false"><IntegerDataEncoding sizeInBits="3"/></IntegerParameterType>
      <IntegerParameterType name="U1" signed="false"><IntegerDataEncoding sizeInBits="1"/></IntegerParameterType>
      <IntegerParameterType name="U11" signed="false"><IntegerDataEncoding sizeInBits="11"/></IntegerParameterType>
      <IntegerParameterType name="U2" signed="false"><IntegerDataEncoding sizeInBits="2"/></IntegerParameterType>
      <IntegerParameterType name="U14" signed="false"><IntegerDataEncoding sizeInBits="14"/></IntegerParameterType>
      <IntegerParameterType name="U16" signed="false"><IntegerDataEncoding sizeInBits="16"/></IntegerParameterType>
      <AggregateParameterType name="PacketIdType">
        <MemberList>
          <Member name="Version" typeRef="U3"/><Member name="Type" typeRef="U1"/>
          <Member name="SecHdr" typeRef="U1"/><Member name="APID" typeRef="U11"/>
        </MemberList>
      </AggregateParameterType>
      <IntegerParameterType name="VbatType" signed="false">
        <UnitSet><Unit>V</Unit></UnitSet>
        <IntegerDataEncoding sizeInBits="16">
          <DefaultCalibrator><PolynomialCalibrator><Term exponent="0" coefficient="-0.5"/><Term exponent="1" coefficient="0.001"/></PolynomialCalibrator></DefaultCalibrator>
        </IntegerDataEncoding>
        <DefaultAlarm><StaticAlarmRanges><WarningRange minInclusive="6.8" maxInclusive="8.4"/><CriticalRange minInclusive="6.4" maxInclusive="8.6"/></StaticAlarmRanges></DefaultAlarm>
      </IntegerParameterType>
      <FloatParameterType name="TempType">
        <UnitSet><Unit>degC</Unit></UnitSet>
        <FloatDataEncoding sizeInBits="32"/>
      </FloatParameterType>
      <EnumeratedParameterType name="ModeType">
        <IntegerDataEncoding sizeInBits="4"/>
        <EnumerationList><Enumeration value="0" label="SAFE"/><Enumeration value="1" label="NOMINAL"/><Enumeration value="2" label="SCIENCE"/></EnumerationList>
      </EnumeratedParameterType>
      <IntegerParameterType name="ThermType" signed="false">
        <IntegerDataEncoding sizeInBits="12">
          <DefaultCalibrator><SplineCalibrator><SplinePoint raw="4095" calibrated="-40"/><SplinePoint raw="0" calibrated="125"/></SplineCalibrator></DefaultCalibrator>
        </IntegerDataEncoding>
      </IntegerParameterType>
      <StringParameterType name="NameType"><StringDataEncoding/></StringParameterType>
    </ParameterTypeSet>
    <ParameterSet>
      <Parameter name="CCSDS_Packet_ID" parameterTypeRef="PacketIdType"/>
      <Parameter name="SeqFlags" parameterTypeRef="U2"/>
      <Parameter name="SeqCount" parameterTypeRef="U14"/>
      <Parameter name="Length" parameterTypeRef="U16"/>
      <Parameter name="Vbat" parameterTypeRef="VbatType"/>
      <Parameter name="BoardTemp" parameterTypeRef="TempType"/>
      <Parameter name="Mode" parameterTypeRef="ModeType"/>
      <Parameter name="Therm" parameterTypeRef="ThermType"/>
      <Parameter name="Label" parameterTypeRef="NameType"/>
    </ParameterSet>
    <ContainerSet>
      <SequenceContainer name="CCSDSPacket" abstract="true">
        <EntryList>
          <ParameterRefEntry parameterRef="CCSDS_Packet_ID"/><ParameterRefEntry parameterRef="SeqFlags"/>
          <ParameterRefEntry parameterRef="SeqCount"/><ParameterRefEntry parameterRef="Length"/>
        </EntryList>
      </SequenceContainer>
      <SequenceContainer name="Housekeeping">
        <EntryList>
          <ParameterRefEntry parameterRef="Vbat"/><ParameterRefEntry parameterRef="BoardTemp"/>
          <ParameterRefEntry parameterRef="Mode"/><ParameterRefEntry parameterRef="Therm"/>
        </EntryList>
        <BaseContainer containerRef="CCSDSPacket">
          <RestrictionCriteria><Comparison parameterRef="CCSDS_Packet_ID/APID" value="100"/></RestrictionCriteria>
        </BaseContainer>
      </SequenceContainer>
      <SequenceContainer name="Names">
        <EntryList><ParameterRefEntry parameterRef="Label"/></EntryList>
        <BaseContainer containerRef="CCSDSPacket">
          <RestrictionCriteria><Comparison parameterRef="CCSDS_Packet_ID/APID" value="101"/></RestrictionCriteria>
        </BaseContainer>
      </SequenceContainer>
    </ContainerSet>
  </TelemetryMetaData>
</SpaceSystem>"#;

    #[test]
    fn a_ccsds_database_becomes_a_mission_that_decodes_a_packet() {
        let imp = convert(XTCE).unwrap();
        assert_eq!((imp.packets, imp.fields), (1, 4), "{}\n{:?}", imp.mission_toml, imp.notes);
        assert!(
            imp.notes.iter().any(|n| n.contains("Names left out") && n.contains("string")),
            "{:?}",
            imp.notes
        );
        let m = Mission::from_toml(&imp.mission_toml).unwrap();
        // Data field: Vbat u16 BE, BoardTemp f32 BE, then Mode (4 bits) and Therm (12 bits) in one u16.
        let mut data = 7_900u16.to_be_bytes().to_vec();
        data.extend_from_slice(&21.5f32.to_be_bytes());
        data.extend_from_slice(&(((2u16) << 12) | 4095).to_be_bytes());
        let mut pkt = vec![0x00, 100, 0xc0, 0x07];
        pkt.extend_from_slice(&((data.len() - 1) as u16).to_be_bytes());
        pkt.extend_from_slice(&data);
        let (h, ..) = m.ccsds_header(&pkt).unwrap();
        let mut got = Vec::new();
        m.decode(&h, &pkt[6..], |c, v| got.push((m.channels[c.0 as usize].name.clone(), v)))
            .unwrap();
        let get = |n: &str| got.iter().find(|g| g.0 == n).unwrap_or_else(|| panic!("{n} in {got:?}")).1;
        assert!((get("housekeeping.vbat") - 7.4).abs() < 1e-9);
        assert_eq!(get("housekeeping.boardtemp"), 21.5);
        assert_eq!(get("housekeeping.mode"), 2.0);
        assert!((get("housekeeping.therm") + 40.0).abs() < 1e-9);
        let vbat = m.channels.iter().find(|c| c.name == "housekeeping.vbat").unwrap();
        assert_eq!(vbat.unit, "V");
        let l = vbat.limit.unwrap();
        assert_eq!(
            (l.alarm_low, l.warn_low, l.warn_high, l.alarm_high),
            (Some(6.4), Some(6.8), Some(8.4), Some(8.6))
        );
        let mode = m.channels.iter().find(|c| c.name == "housekeeping.mode").unwrap();
        assert_eq!(mode.states[2], (2, "SCIENCE".into()));
    }

    #[test]
    fn pus_packets_on_one_apid_are_told_apart_and_included_containers_placed() {
        let xml = r#"<SpaceSystem name="Pus"><TelemetryMetaData>
  <ParameterTypeSet>
    <IntegerParameterType name="U11"><IntegerDataEncoding sizeInBits="11"/></IntegerParameterType>
    <IntegerParameterType name="U5"><IntegerDataEncoding sizeInBits="5"/></IntegerParameterType>
    <IntegerParameterType name="U32"><IntegerDataEncoding sizeInBits="32"/></IntegerParameterType>
    <IntegerParameterType name="U8"><IntegerDataEncoding sizeInBits="8"/></IntegerParameterType>
    <EnumeratedParameterType name="SvcType"><IntegerDataEncoding sizeInBits="8"/>
      <EnumerationList><Enumeration value="3" label="HOUSEKEEPING"/><Enumeration value="5" label="EVENT"/></EnumerationList>
    </EnumeratedParameterType>
    <IntegerParameterType name="U16"><IntegerDataEncoding sizeInBits="16"/></IntegerParameterType>
  </ParameterTypeSet>
  <ParameterSet>
    <Parameter name="Head" parameterTypeRef="U5"/><Parameter name="APID" parameterTypeRef="U11"/><Parameter name="Rest" parameterTypeRef="U32"/>
    <Parameter name="Service" parameterTypeRef="SvcType"/><Parameter name="Subservice" parameterTypeRef="U8"/>
    <Parameter name="Vbat" parameterTypeRef="U16"/><Parameter name="Code" parameterTypeRef="U8"/><Parameter name="Spare" parameterTypeRef="U8"/>
  </ParameterSet>
  <ContainerSet>
    <SequenceContainer name="Primary" abstract="true"><EntryList>
      <ParameterRefEntry parameterRef="Head"/><ParameterRefEntry parameterRef="APID"/><ParameterRefEntry parameterRef="Rest"/>
    </EntryList></SequenceContainer>
    <SequenceContainer name="PusHeader"><EntryList>
      <ParameterRefEntry parameterRef="Service"/><ParameterRefEntry parameterRef="Subservice"/>
    </EntryList></SequenceContainer>
    <SequenceContainer name="Pus" abstract="true"><EntryList><ContainerRefEntry containerRef="PusHeader"/></EntryList>
      <BaseContainer containerRef="Primary"><RestrictionCriteria><Comparison parameterRef="APID" value="77"/></RestrictionCriteria></BaseContainer>
    </SequenceContainer>
    <SequenceContainer name="Hk"><EntryList><ParameterRefEntry parameterRef="Vbat"/></EntryList>
      <BaseContainer containerRef="Pus"><RestrictionCriteria><ComparisonList>
        <Comparison parameterRef="Service" value="HOUSEKEEPING"/><Comparison parameterRef="Subservice" value="25"/>
      </ComparisonList></RestrictionCriteria></BaseContainer>
    </SequenceContainer>
    <SequenceContainer name="Event"><EntryList><ParameterRefEntry parameterRef="Code"/><ParameterRefEntry parameterRef="Spare"/></EntryList>
      <BaseContainer containerRef="Pus"><RestrictionCriteria><Comparison parameterRef="Service" value="5"/></RestrictionCriteria></BaseContainer>
    </SequenceContainer>
  </ContainerSet>
</TelemetryMetaData></SpaceSystem>"#;
        let imp = convert(xml).unwrap();
        assert_eq!(imp.packets, 2, "{}\n{:?}", imp.mission_toml, imp.notes);
        let m = Mission::from_toml(&imp.mission_toml).unwrap();
        let pkt = |data: &[u8]| {
            let mut p = vec![0x00, 77, 0xc0, 0, 0, (data.len() - 1) as u8];
            p.extend_from_slice(data);
            p
        };
        let hk = pkt(&[3, 25, 0x1e, 0xdc]);
        let (h, ..) = m.ccsds_header(&hk).unwrap();
        let mut got = Vec::new();
        m.decode(&h, &hk[6..], |c, v| got.push((m.channels[c.0 as usize].name.clone(), v)))
            .unwrap();
        assert!(got.iter().any(|(n, v)| n == "hk.vbat" && *v == 7900.0), "{got:?}");
        assert!(got.iter().any(|(n, v)| n == "hk.service" && *v == 3.0));
        let (h, ..) = m.ccsds_header(&pkt(&[5, 1, 42, 0])).unwrap();
        assert_eq!(
            m.channels
                .iter()
                .find(|c| c.id as usize == m.channels.iter().position(|c| c.name == "event.code").unwrap())
                .map(|c| c.name.as_str()),
            Some("event.code")
        );
        assert_eq!(h.packet_id, 2);
        assert!(
            m.ccsds_header(&pkt(&[3, 26, 0, 0])).is_err(),
            "housekeeping subservice 26 isn't described"
        );
    }

    #[test]
    fn files_that_arent_ccsds_say_so() {
        assert!(convert("<a/>").unwrap_err().contains("not an XTCE SpaceSystem"));
        let no_apid = XTCE.replace("CCSDS_Packet_ID/APID", "CCSDS_Packet_ID/Type");
        assert!(convert(&no_apid).unwrap_err().contains("no telemetry container"));
        assert!(convert("not xml").unwrap_err().starts_with("not XML"));
    }
}

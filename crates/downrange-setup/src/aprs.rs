//! APRS position reports from GPS trackers, as a KISS TNC hands them over.
//!
//! Most rocketry GPS trackers on 2 m and 70 cm send APRS (Big Red Bee, Altus Metrum with APRS
//! turned on, many home-built ones). A radio's audio goes into Dire Wolf, or a hardware TNC, and
//! either gives the AX.25 frames over KISS: Dire Wolf on TCP port 8001 by default, a TNC on a
//! serial port. This module takes those bytes and gives positions.
//!
//! Three steps, each one standard:
//!
//! 1. KISS: frames between FEND (0xC0) bytes, with FESC escapes. The first byte is the port and
//!    command; only data frames (command 0) are kept.
//! 2. AX.25 UI frames: a destination, a source and up to eight digipeater addresses, then
//!    control 0x03 and PID 0xF0, then the APRS text.
//! 3. APRS position formats from APRS Protocol Reference 1.0.1: uncompressed (`!` `=` `/` `@`),
//!    compressed, objects (`;`) and Mic-E (`` ` `` and `'`). Altitude from `/A=` (feet), from
//!    the compressed altitude, or from Mic-E's `}` field (metres).
//!
//! Not decoded: messages, weather, telemetry (`T#`), items, status-only reports, NMEA. They are
//! counted as "not a position" and dropped.

/// One position report.
#[derive(Debug, Clone, PartialEq)]
pub struct Fix {
    /// Sender's callsign with SSID, e.g. "KD9XYZ-11". For an object, the object's name.
    pub from: String,
    pub lat_deg: f64,
    pub lon_deg: f64,
    pub alt_m: Option<f64>,
    pub course_deg: Option<f64>,
    pub speed_mps: Option<f64>,
    pub comment: String,
}

const FEND: u8 = 0xC0;
const FESC: u8 = 0xDB;
const TFEND: u8 = 0xDC;
const TFESC: u8 = 0xDD;

/// Splits a KISS byte stream into frames. Feed it bytes as they arrive, in any chunks.
#[derive(Debug, Default)]
pub struct Kiss {
    buf: Vec<u8>,
    esc: bool,
    inside: bool,
}

impl Kiss {
    /// The data frames (port and command byte removed) completed by `bytes`.
    pub fn push(&mut self, bytes: &[u8], mut frame: impl FnMut(&[u8])) {
        for &b in bytes {
            match b {
                FEND => {
                    if self.inside && self.buf.len() > 1 && self.buf[0] & 0x0F == 0 {
                        frame(&self.buf[1..]);
                    }
                    self.buf.clear();
                    self.esc = false;
                    self.inside = true;
                }
                _ if !self.inside => {}
                FESC => self.esc = true,
                _ => {
                    let b = match (self.esc, b) {
                        (true, TFEND) => FEND,
                        (true, TFESC) => FESC,
                        _ => b,
                    };
                    self.esc = false;
                    // An AX.25 frame is at most a few hundred bytes. Anything longer is noise.
                    if self.buf.len() < 1024 {
                        self.buf.push(b);
                    }
                }
            }
        }
    }
}

/// Wraps a frame in KISS framing, as a TNC sends it. Used by tests and simulators.
pub fn kiss_frame(ax25: &[u8]) -> Vec<u8> {
    let mut out = vec![FEND, 0x00];
    for &b in ax25 {
        match b {
            FEND => out.extend([FESC, TFEND]),
            FESC => out.extend([FESC, TFESC]),
            _ => out.push(b),
        }
    }
    out.push(FEND);
    out
}

fn address(b: &[u8]) -> String {
    let call: String = b[..6].iter().map(|c| (c >> 1) as char).collect::<String>().trim_end().to_string();
    let ssid = (b[6] >> 1) & 0x0F;
    if ssid == 0 {
        call
    } else {
        format!("{call}-{ssid}")
    }
}

/// An AX.25 UI frame: (destination, source, information field). None if it isn't one.
pub fn ax25(frame: &[u8]) -> Option<(String, String, &[u8])> {
    if frame.len() < 16 {
        return None;
    }
    let mut i = 0;
    // Addresses run until one has the extension bit set; two at least, ten at most.
    loop {
        if i + 7 > frame.len() || i / 7 >= 10 {
            return None;
        }
        let last = frame[i + 6] & 1 == 1;
        i += 7;
        if last {
            break;
        }
    }
    if i < 14 || i + 2 > frame.len() || frame[i] != 0x03 || frame[i + 1] != 0xF0 {
        return None;
    }
    Some((address(&frame[..7]), address(&frame[7..14]), &frame[i + 2..]))
}

/// Builds an AX.25 UI frame. Used by tests and simulators.
pub fn ax25_frame(dest: &str, src: &str, info: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, a) in [dest, src].into_iter().enumerate() {
        let (call, ssid) = a.split_once('-').map_or((a, 0u8), |(c, s)| (c, s.parse().unwrap_or(0)));
        let mut c: Vec<u8> = call.bytes().take(6).collect();
        c.resize(6, b' ');
        out.extend(c.iter().map(|b| b << 1));
        out.push(0x60 | (ssid & 0x0F) << 1 | u8::from(k == 1));
    }
    out.extend([0x03, 0xF0]);
    out.extend_from_slice(info);
    out
}

const KNOT: f64 = 0.514_444;
const FOOT: f64 = 0.3048;

fn b91(s: &[u8]) -> Option<f64> {
    s.iter()
        .try_fold(0f64, |acc, &c| (33..=124).contains(&c).then(|| acc * 91.0 + (c - 33) as f64))
}

/// "DDMM.hh" or "DDDMM.hh" with N/S/E/W. Spaces (position ambiguity) read as zeros.
fn dm(s: &[u8], deg_digits: usize) -> Option<f64> {
    // Found by the fuzzer: a byte past 127 here became a two-byte character and the slicing
    // below landed inside it. A position is ASCII; anything else isn't one.
    if !s.is_ascii() || s.len() <= deg_digits + 1 {
        return None;
    }
    let t: String = s.iter().map(|&c| if c == b' ' { '0' } else { c as char }).collect();
    let (d, rest) = t.split_at(deg_digits);
    let hemi = rest.chars().last()?;
    let min: f64 = rest[..rest.len() - 1].parse().ok()?;
    let mut v = d.parse::<f64>().ok()? + min / 60.0;
    if matches!(hemi, 'S' | 'W' | 's' | 'w') {
        v = -v;
    } else if !matches!(hemi, 'N' | 'E' | 'n' | 'e') {
        return None;
    }
    Some(v)
}

/// `/A=001234` in a comment: feet above sea level.
fn altitude_tag(comment: &str) -> Option<f64> {
    let i = comment.find("/A=")?;
    let digits = comment.get(i + 3..i + 9)?;
    Some(digits.trim().parse::<f64>().ok()? * FOOT)
}

/// A position after the data type (and timestamp): uncompressed or compressed.
fn position(from: &str, p: &[u8]) -> Option<Fix> {
    let first = *p.first()?;
    if first.is_ascii_digit() || first == b' ' {
        // Uncompressed: 8 latitude, table, 9 longitude, symbol, then the comment.
        if p.len() < 19 {
            return None;
        }
        let lat = dm(&p[..8], 2)?;
        let lon = dm(&p[9..18], 3)?;
        let mut rest = String::from_utf8_lossy(&p[19..]).into_owned();
        let (mut course, mut speed) = (None, None);
        // Course and speed: "ddd/sss" in degrees and knots, first in the comment.
        let b = rest.as_bytes();
        if b.len() >= 7 && b[3] == b'/' && b[..3].iter().chain(&b[4..7]).all(u8::is_ascii_digit) {
            let c: f64 = rest[..3].parse().ok()?;
            let s: f64 = rest[4..7].parse().ok()?;
            course = (c > 0.0).then_some(c % 360.0);
            speed = Some(s * KNOT);
            rest = rest[7..].to_string();
        }
        return Some(Fix {
            from: from.into(),
            lat_deg: lat,
            lon_deg: lon,
            alt_m: altitude_tag(&rest),
            course_deg: course,
            speed_mps: speed,
            comment: rest.trim().to_string(),
        });
    }
    // Compressed: table, 4 latitude, 4 longitude, symbol, 2 course/speed or altitude, type.
    if p.len() < 13 {
        return None;
    }
    let lat = 90.0 - b91(&p[1..5])? / 380_926.0;
    let lon = -180.0 + b91(&p[5..9])? / 190_463.0;
    let (c, s, t) = (p[10], p[11], p[12]);
    let (mut alt, mut course, mut speed) = (None, None, None);
    if c != b' ' && (33..=124).contains(&c) && (33..=124).contains(&s) && (33..=124).contains(&t) {
        let (cv, sv) = ((c - 33) as f64, (s - 33) as f64);
        if ((t - 33) >> 3) & 3 == 2 {
            alt = Some(1.002f64.powf(cv * 91.0 + sv) * FOOT);
        } else if cv <= 89.0 {
            course = (cv > 0.0).then_some(cv * 4.0);
            speed = Some((1.08f64.powf(sv) - 1.0) * KNOT);
        }
    }
    let rest = String::from_utf8_lossy(&p[13..]).into_owned();
    Some(Fix {
        from: from.into(),
        lat_deg: lat,
        lon_deg: lon,
        alt_m: alt.or_else(|| altitude_tag(&rest)),
        course_deg: course,
        speed_mps: speed,
        comment: rest.trim().to_string(),
    })
}

/// Mic-E: latitude in the destination address, longitude, speed and course in the text.
fn mic_e(from: &str, dest: &str, p: &[u8]) -> Option<Fix> {
    let d = dest.split('-').next()?.as_bytes();
    if d.len() != 6 || p.len() < 9 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'J' => Some(c - b'A'),
        b'P'..=b'Y' => Some(c - b'P'),
        b'K' | b'L' | b'Z' => Some(0),
        _ => None,
    };
    let ds: Vec<u8> = d.iter().map(|&c| digit(c)).collect::<Option<_>>()?;
    let high = |c: u8| matches!(c, b'P'..=b'Z');
    let mut lat = (ds[0] * 10 + ds[1]) as f64 + ((ds[2] * 10 + ds[3]) as f64 + (ds[4] * 10 + ds[5]) as f64 / 100.0) / 60.0;
    if !high(d[3]) {
        lat = -lat;
    }
    let mut deg = p[1] as i32 - 28;
    if high(d[4]) {
        deg += 100;
    }
    if (180..=189).contains(&deg) {
        deg -= 80;
    } else if (190..=199).contains(&deg) {
        deg -= 190;
    }
    let mut min = p[2] as i32 - 28;
    if min >= 60 {
        min -= 60;
    }
    let hund = p[3] as i32 - 28;
    let mut lon = deg as f64 + (min as f64 + hund as f64 / 100.0) / 60.0;
    if high(d[5]) {
        lon = -lon;
    }
    let (sp, dc, se) = (p[4] as i32 - 28, p[5] as i32 - 28, p[6] as i32 - 28);
    let mut speed = sp * 10 + dc / 10;
    if speed >= 800 {
        speed -= 800;
    }
    let mut course = (dc % 10) * 100 + se;
    if course >= 400 {
        course -= 400;
    }
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let rest = &p[9..];
    // Altitude: three base-91 characters then `}`, metres above -10000, near the start.
    let alt = (0..=1usize.min(rest.len())).find_map(|k| {
        let w = rest.get(k..k + 4)?;
        (w[3] == b'}').then(|| b91(&w[..3]).map(|v| v - 10_000.0)).flatten()
    });
    Some(Fix {
        from: from.into(),
        lat_deg: lat,
        lon_deg: lon,
        alt_m: alt,
        course_deg: (course > 0).then_some(course as f64),
        speed_mps: Some(speed as f64 * KNOT),
        comment: String::from_utf8_lossy(rest).trim().to_string(),
    })
}

/// The position in an APRS information field, if it has one.
pub fn parse(dest: &str, src: &str, info: &[u8]) -> Option<Fix> {
    let (&dti, p) = info.split_first()?;
    match dti {
        b'!' | b'=' => position(src, p),
        b'/' | b'@' if p.len() > 7 => position(src, &p[7..]),
        b';' if p.len() > 17 => {
            let name = String::from_utf8_lossy(&p[..9]).trim().to_string();
            // Killed objects ('_') are not positions any more.
            (p[9] == b'*').then(|| position(&name, &p[17..])).flatten()
        }
        b'`' | b'\'' | 0x1c | 0x1d => mic_e(src, dest, info),
        _ => None,
    }
}

/// KISS in, positions out: everything above in one place.
#[derive(Debug, Default)]
pub struct Receiver {
    kiss: Kiss,
    pub frames: u64,
    pub not_ax25: u64,
    pub not_position: u64,
}

impl Receiver {
    pub fn push(&mut self, bytes: &[u8], out: &mut Vec<Fix>) {
        let Receiver {
            kiss,
            frames,
            not_ax25,
            not_position,
        } = self;
        kiss.push(bytes, |f| {
            *frames += 1;
            match ax25(f) {
                None => *not_ax25 += 1,
                Some((dest, src, info)) => match parse(&dest, &src, info) {
                    Some(fix) => out.push(fix),
                    None => *not_position += 1,
                },
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn a_position_with_a_byte_past_127_is_rejected_not_a_crash() {
        assert_eq!(dm(b"3259.0\xa2N", 2), None);
        assert!(parse("APRS", "N0CALL", b"!3259.0\xa2N/10658.50WO").is_none());
    }

    #[test]
    fn uncompressed_with_course_speed_and_altitude() {
        // APRS 1.0.1 chapter 8's position, with course/speed and an altitude tag added.
        let f = parse("APRS", "N0CALL-9", b"!4903.50N/07201.75W>088/036/A=001234 test").unwrap();
        assert!(close(f.lat_deg, 49.058_333, 1e-6) && close(f.lon_deg, -72.029_167, 1e-6));
        assert!(close(f.course_deg.unwrap(), 88.0, 1e-9));
        assert!(close(f.speed_mps.unwrap(), 36.0 * KNOT, 1e-9));
        assert!(close(f.alt_m.unwrap(), 1234.0 * FOOT, 1e-9));
        assert_eq!(f.from, "N0CALL-9");
    }

    #[test]
    fn timestamped_and_southern_eastern() {
        let f = parse("APRS", "VK2ABC", b"@092345z3352.10S/15112.30E-").unwrap();
        assert!(close(f.lat_deg, -(33.0 + 52.10 / 60.0), 1e-9));
        assert!(close(f.lon_deg, 151.0 + 12.30 / 60.0, 1e-9));
        assert_eq!(f.alt_m, None);
    }

    #[test]
    fn compressed_position_and_altitude() {
        // APRS 1.0.1 chapter 9: "5L!!" is 49.5 N and "<*e7" is 72.75 W. "S]" with a GGA type
        // byte is 1.002^4610 feet, about 10004 ft.
        let f = parse("APRS", "N0CALL", b"=/5L!!<*e7>S]Q").unwrap();
        // Compressed longitude steps are 1/190463 of a degree, about 5e-6.
        assert!(close(f.lat_deg, 49.5, 1e-5) && close(f.lon_deg, -72.75, 1e-5), "{f:?}");
        assert!(close(f.alt_m.unwrap() / FOOT, 10_004.0, 1.0), "{:?}", f.alt_m);
        let g = parse("APRS", "N0CALL", b"=/5L!!<*e7>7P[").unwrap();
        assert_eq!(g.alt_m, None);
        assert!(g.course_deg.is_some() && g.speed_mps.is_some());
    }

    /// Mic-E built by hand from the rules in APRS 1.0.1 chapter 10, then read back.
    fn mic_e_encode(lat: f64, lon: f64, speed_kt: u32, course: u32, alt_m: Option<f64>) -> (String, Vec<u8>) {
        let a = lat.abs();
        let (dd, mm) = (a.trunc() as u32, (a.fract() * 60.0 * 100.0).round() as u32);
        let digits = format!("{dd:02}{:02}{:02}", mm / 100, mm % 100);
        let o = lon.abs();
        let (deg, lm) = (o.trunc() as u32, (o.fract() * 60.0 * 100.0).round() as u32);
        let offset = deg >= 100 || deg <= 9;
        let dest: String = digits
            .bytes()
            .enumerate()
            .map(|(i, c)| {
                let flag = match i {
                    3 => lat >= 0.0,
                    4 => offset,
                    5 => lon < 0.0,
                    _ => false,
                };
                (if flag { c - b'0' + b'P' } else { c }) as char
            })
            .collect();
        let d = match deg {
            0..=9 => deg + 118,
            10..=99 => deg + 28,
            100..=109 => deg + 8,
            _ => deg - 100 + 28,
        };
        let m = if lm / 100 < 10 { lm / 100 + 88 } else { lm / 100 + 28 };
        let mut info = vec![b'`', d as u8, m as u8, (lm % 100 + 28) as u8];
        info.push((speed_kt / 10 + 108) as u8);
        info.push(((speed_kt % 10) * 10 + course / 100 + 32) as u8);
        info.push((course % 100 + 28) as u8);
        info.extend(b">/");
        if let Some(a) = alt_m {
            let mut v = (a + 10_000.0).round() as u32;
            let mut s = [0u8; 3];
            for c in s.iter_mut().rev() {
                *c = (v % 91) as u8 + 33;
                v /= 91;
            }
            info.extend(s);
            info.push(b'}');
        }
        info.extend(b"rocket");
        (dest, info)
    }

    #[test]
    fn mic_e_round_trips_across_hemispheres_and_degree_ranges() {
        for (lat, lon, alt) in [
            (32.0 + 59.0 / 60.0, -106.0 - 58.5 / 60.0, Some(1402.0)),
            (-33.5, 151.25, None),
            (40.0, -5.5, Some(3048.0)),
            (35.25, 139.75, Some(-50.0)),
            (63.1, -150.2, Some(12000.0)),
        ] {
            let (dest, info) = mic_e_encode(lat, lon, 123, 271, alt);
            let f = parse(&dest, "KD9XYZ-11", &info).unwrap_or_else(|| panic!("{dest} {info:?}"));
            assert!(close(f.lat_deg, lat, 1e-4), "{lat} {}", f.lat_deg);
            assert!(close(f.lon_deg, lon, 1e-4), "{lon} {}", f.lon_deg);
            assert!(close(f.speed_mps.unwrap(), 123.0 * KNOT, 1e-9));
            assert_eq!(f.course_deg, Some(271.0));
            match alt {
                Some(a) => assert!(close(f.alt_m.unwrap(), a, 0.5)),
                None => assert_eq!(f.alt_m, None),
            }
        }
    }

    #[test]
    fn kiss_and_ax25_from_a_byte_stream_in_pieces() {
        let info = b"!4903.50N/07201.75W-";
        let mut stream = kiss_frame(&ax25_frame("APRS", "N0CALL-7", info));
        // A frame whose bytes need escaping, and a non-data KISS command, around it.
        let odd = ax25_frame("APRS", "N0CALL-7", b"!4903.50N/07201.75W-\xC0\xDB");
        stream.extend(kiss_frame(&odd));
        stream.extend([FEND, 0x01, 0x10, FEND]);
        stream.extend(kiss_frame(&ax25_frame("APRS", "N0CALL-7", b":N0CALL   :hello{1")));
        let mut r = Receiver::default();
        let mut out = Vec::new();
        for chunk in stream.chunks(5) {
            r.push(chunk, &mut out);
        }
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].from, "N0CALL-7");
        // The escaped bytes came through: same position, and the frame wasn't cut short.
        assert!(close(out[1].lat_deg, out[0].lat_deg, 1e-12));
        assert_eq!((r.frames, r.not_position), (3, 1));
    }

    #[test]
    fn objects_and_rubbish() {
        let f = parse("APRS", "N0CALL", b";ROCKET1  *111111z4903.50N/07201.75WO/A=005000").unwrap();
        assert_eq!(f.from, "ROCKET1");
        assert!(close(f.alt_m.unwrap(), 5000.0 * FOOT, 1e-9));
        assert!(parse("APRS", "N0CALL", b";ROCKET1  _111111z4903.50N/07201.75WO").is_none());
        assert!(parse("APRS", "N0CALL", b"!garbage").is_none());
        assert!(parse("APRS", "N0CALL", b"").is_none());
        assert!(ax25(&[0u8; 10]).is_none());
    }
}

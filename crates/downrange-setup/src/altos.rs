//! Altus Metrum telemetry, as a TeleDongle (or TeleBT over USB) prints it on its serial port.
//!
//! Each packet the dongle hears becomes one text line: `TELEM ` and hex. The bytes are a
//! length (0x22), the 32-byte AltOS packet, RSSI, LQI (bit 7 set: the radio's CRC passed), and
//! a checksum, 0x5a plus bytes 1 to 34, mod 256. Packet layouts follow
//! https://altusmetrum.org/AltOS/doc/telemetry.html. Multi-byte fields are little-endian; the
//! worked example line on that page decodes to a fix at 45.47 N 122.74 W that way and to
//! nonsense the other way.
//!
//! Decoded here: TeleMetrum v2+ sensor (0x0A), TeleMega IMU (0x08, 0x12, 0x13, 0x14) for
//! pressure and temperature, TeleMega Kalman and voltage (0x09, 0x15), GPS location (0x05) and
//! configuration (0x04). Other packet types are counted and skipped.

/// AltOS flight states in order, from Altus Metrum's own manuals. `state` fields carry the index.
pub const FLIGHT_STATES: [&str; 10] = ["startup", "idle", "pad", "boost", "fast", "coast", "drogue", "main", "landed", "invalid"];

#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    /// Flight computer state and Kalman outputs. Pressure and temperature when the board sends them here.
    Flight {
        state: Option<u8>,
        height_m: f64,
        speed_mps: f64,
        accel_mps2: f64,
    },
    /// Barometer readings.
    Baro {
        pres_pa: f64,
        temp_c: f64,
    },
    /// TeleMega battery and pyro battery, volts.
    Power {
        batt_v: f64,
        pyro_v: f64,
    },
    Gps {
        nsats: u8,
        valid: bool,
        lat_deg: f64,
        lon_deg: f64,
        alt_m: f64,
        /// Present when the receiver says ground speed, course and climb are valid.
        motion: Option<(f64, f64, f64)>,
    },
    Config {
        flight: u16,
        callsign: String,
        version: String,
    },
    /// A packet type this module does not read.
    Other(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Telem {
    pub serial: u16,
    /// Device time, seconds (1/100 s ticks, wrapping at 655.36 s).
    pub tick_s: f64,
    pub rssi_dbm: f64,
    pub packets: Vec<Packet>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LineError {
    NotTelem,
    BadHex,
    BadLength(usize),
    Checksum,
    /// The radio's own CRC failed: the dongle passed it on, but the bytes can't be trusted.
    RadioCrc,
}

fn u16le(p: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([p[o], p[o + 1]])
}
fn i16le(p: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([p[o], p[o + 1]])
}
fn i32le(p: &[u8], o: usize) -> i32 {
    i32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]])
}
fn text(b: &[u8]) -> String {
    b.iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as char)
        .collect::<String>()
        .trim()
        .to_string()
}

/// TeleMega voltage: a 12-bit ADC on 3.3 V behind a 100k over `lo` divider.
fn mega_volts(raw: i16, lo_k: f64) -> f64 {
    raw as f64 / 4095.0 * 3.3 * (100.0 + lo_k) / lo_k
}

/// One 32-byte AltOS packet.
pub fn decode(p: &[u8; 32]) -> Telem {
    let serial = u16le(p, 0);
    let tick_s = u16le(p, 2) as f64 / 100.0;
    let mut packets = Vec::new();
    match p[4] {
        0x0A => {
            packets.push(Packet::Flight {
                state: Some(p[5]),
                accel_mps2: i16le(p, 14) as f64 / 16.0,
                speed_mps: i16le(p, 16) as f64 / 16.0,
                height_m: i16le(p, 18) as f64,
            });
            packets.push(Packet::Baro {
                pres_pa: i32le(p, 8) as f64 / 10.0,
                temp_c: i16le(p, 12) as f64 / 100.0,
            });
        }
        0x08 | 0x12 | 0x13 | 0x14 => {
            packets.push(Packet::Baro {
                pres_pa: i32le(p, 8) as f64 / 10.0,
                temp_c: i16le(p, 12) as f64 / 100.0,
            });
        }
        t @ (0x09 | 0x15) => {
            let lo = if t == 0x09 { 27.0 } else { 12.0 };
            packets.push(Packet::Flight {
                state: Some(p[5]),
                accel_mps2: i16le(p, 26) as f64 / 16.0,
                speed_mps: i16le(p, 28) as f64 / 16.0,
                height_m: i16le(p, 30) as f64,
            });
            packets.push(Packet::Power {
                batt_v: mega_volts(i16le(p, 6), lo),
                pyro_v: mega_volts(i16le(p, 8), lo),
            });
        }
        0x05 => {
            let flags = p[5];
            packets.push(Packet::Gps {
                nsats: flags & 0x0f,
                valid: flags & 0x10 != 0,
                alt_m: i16le(p, 6) as f64,
                lat_deg: i32le(p, 8) as f64 / 1e7,
                lon_deg: i32le(p, 12) as f64 / 1e7,
                motion: (flags & 0x80 != 0).then(|| (u16le(p, 26) as f64 / 100.0, p[30] as f64 * 2.0, i16le(p, 28) as f64 / 100.0)),
            });
        }
        0x04 => packets.push(Packet::Config {
            flight: u16le(p, 6),
            callsign: text(&p[16..24]),
            version: text(&p[24..32]),
        }),
        t => packets.push(Packet::Other(t)),
    }
    Telem {
        serial,
        tick_s,
        rssi_dbm: 0.0,
        packets,
    }
}

/// One line from the dongle.
pub fn parse_line(line: &str) -> Result<Telem, LineError> {
    let hex = line.trim().strip_prefix("TELEM").ok_or(LineError::NotTelem)?.trim();
    // Byte slicing below needs ASCII: a stray non-ASCII byte is bad hex, not a crash.
    if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return Err(LineError::BadHex);
    }
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<_, _>>()
        .map_err(|_| LineError::BadHex)?;
    if bytes.len() != 36 || bytes[0] != 0x22 {
        return Err(LineError::BadLength(bytes.len()));
    }
    let sum = bytes[1..35].iter().fold(0x5au8, |a, &b| a.wrapping_add(b));
    if sum != bytes[35] {
        return Err(LineError::Checksum);
    }
    if bytes[34] & 0x80 == 0 {
        return Err(LineError::RadioCrc);
    }
    let mut p = [0u8; 32];
    p.copy_from_slice(&bytes[1..33]);
    let mut t = decode(&p);
    t.rssi_dbm = bytes[33] as f64 / 2.0 - 74.0;
    Ok(t)
}

/// Bytes from the serial port in, decoded packets out. Counts what it couldn't use.
#[derive(Debug, Default)]
pub struct Receiver {
    line: Vec<u8>,
    pub telem: u64,
    /// Lines that weren't telemetry: the dongle's prompts and command echoes.
    pub other_lines: u64,
    pub bad: u64,
    pub radio_crc: u64,
}

impl Receiver {
    pub fn push(&mut self, bytes: &[u8], out: &mut Vec<Telem>) {
        for &b in bytes {
            if b == b'\n' || b == b'\r' {
                if !self.line.is_empty() {
                    let line = String::from_utf8_lossy(&self.line).into_owned();
                    self.line.clear();
                    match parse_line(&line) {
                        Ok(t) => {
                            self.telem += 1;
                            out.push(t)
                        }
                        Err(LineError::NotTelem) => self.other_lines += 1,
                        Err(LineError::RadioCrc) => self.radio_crc += 1,
                        Err(_) => self.bad += 1,
                    }
                }
            } else if self.line.len() < 512 {
                self.line.push(b);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The worked example on altusmetrum.org/AltOS/doc/telemetry.html.
    const EXAMPLE: &str = "TELEM 224f01080b05765e00701f1a1bbeb8d7b60b070605140c000600000000000000003fa988";

    #[test]
    fn the_published_example_line_decodes() {
        let t = parse_line(EXAMPLE).unwrap();
        assert_eq!(t.serial, 335);
        assert!((t.tick_s - 28.24).abs() < 1e-9);
        assert!((t.rssi_dbm + 42.5).abs() < 1e-9);
        let Packet::Gps {
            nsats,
            valid,
            lat_deg,
            lon_deg,
            alt_m,
            motion,
        } = &t.packets[0]
        else {
            panic!("{t:?}")
        };
        assert_eq!((*nsats, *valid, *alt_m), (6, true, 94.0));
        assert!((lat_deg - 45.4696816).abs() < 1e-9, "{lat_deg}");
        assert!((lon_deg + 122.737645).abs() < 1e-9, "{lon_deg}");
        assert_eq!(*motion, None, "course_valid is clear in the example");
    }

    #[test]
    fn checksum_crc_and_junk_are_told_apart() {
        let mut bad = EXAMPLE.to_string();
        bad.replace_range(bad.len() - 2.., "00");
        assert_eq!(parse_line(&bad), Err(LineError::Checksum));
        // Clear LQI bit 7 and fix up the checksum: the radio CRC failed.
        let no_crc = "TELEM 224f01080b05765e00701f1a1bbeb8d7b60b070605140c000600000000000000003f2908";
        assert_eq!(parse_line(no_crc), Err(LineError::RadioCrc));
        assert_eq!(parse_line("TELEM 22zz").err(), Some(LineError::BadHex));
        // Found by the fuzzer: a multi-byte character where a hex digit should be.
        assert_eq!(parse_line("TELEM 22\u{fffd}0").err(), Some(LineError::BadHex));
        assert_eq!(parse_line("ao> "), Err(LineError::NotTelem));
        let mut rx = Receiver::default();
        let mut out = Vec::new();
        rx.push(format!("ao> m\r\n{EXAMPLE}\r\n{bad}\n{no_crc}\n{}", &EXAMPLE[..20]).as_bytes(), &mut out);
        rx.push(&EXAMPLE.as_bytes()[20..], &mut out);
        rx.push(b"\n", &mut out);
        assert_eq!((out.len(), rx.other_lines, rx.bad, rx.radio_crc), (2, 1, 1, 1));
    }

    fn line(p: &[u8; 32]) -> String {
        let mut b = vec![0x22];
        b.extend_from_slice(p);
        b.extend_from_slice(&[0x60, 0x80]);
        b.push(b[1..35].iter().fold(0x5au8, |a, &x| a.wrapping_add(x)));
        format!("TELEM {}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
    }

    #[test]
    fn telemetrum_v2_sensor_fields_scale_as_documented() {
        let mut p = [0u8; 32];
        p[4] = 0x0A;
        p[5] = 3; // boost
        p[8..12].copy_from_slice(&845_000i32.to_le_bytes()); // 84500.0 Pa
        p[12..14].copy_from_slice(&2150i16.to_le_bytes()); // 21.50 C
        p[14..16].copy_from_slice(&(-160i16).to_le_bytes()); // -10 m/s²
        p[16..18].copy_from_slice(&3200i16.to_le_bytes()); // 200 m/s
        p[18..20].copy_from_slice(&1234i16.to_le_bytes());
        let t = parse_line(&line(&p)).unwrap();
        assert!((t.rssi_dbm + 26.0).abs() < 1e-9);
        assert_eq!(
            t.packets[0],
            Packet::Flight {
                state: Some(3),
                height_m: 1234.0,
                speed_mps: 200.0,
                accel_mps2: -10.0
            }
        );
        assert_eq!(
            t.packets[1],
            Packet::Baro {
                pres_pa: 84500.0,
                temp_c: 21.5
            }
        );
        assert_eq!(FLIGHT_STATES[3], "boost");
    }

    #[test]
    fn telemega_voltages_and_gps_motion() {
        let mut p = [0u8; 32];
        p[4] = 0x09;
        p[6..8].copy_from_slice(&1000i16.to_le_bytes());
        let t = decode(&p);
        let Packet::Power { batt_v, .. } = t.packets[1] else { panic!() };
        assert!((batt_v - 1000.0 / 4095.0 * 3.3 * 127.0 / 27.0).abs() < 1e-12);

        let mut g = [0u8; 32];
        g[4] = 0x05;
        g[5] = 0x80 | 0x10 | 9;
        g[26..28].copy_from_slice(&1250u16.to_le_bytes());
        g[28..30].copy_from_slice(&(-500i16).to_le_bytes());
        g[30] = 45;
        let Packet::Gps { nsats, motion, .. } = decode(&g).packets[0].clone() else {
            panic!()
        };
        assert_eq!((nsats, motion), (9, Some((12.5, 90.0, -5.0))));

        let mut c = [0u8; 32];
        c[4] = 0x04;
        c[6..8].copy_from_slice(&12u16.to_le_bytes());
        c[16..22].copy_from_slice(b"KD9XYZ");
        c[24..30].copy_from_slice(b"1.9.18");
        assert_eq!(
            decode(&c).packets[0],
            Packet::Config {
                flight: 12,
                callsign: "KD9XYZ".into(),
                version: "1.9.18".into()
            }
        );
    }
}

//! Ground equipment that speaks its own format, packed into frames for a mission that comes
//! with it. No mission file to write: pick the device, and its mission and layout come along.
//!
//! - `aprs`: a KISS TNC's byte stream (Dire Wolf on TCP 8001, or a TNC on a serial port), from
//!   a GPS tracker sending APRS. Mission: `missions/gps-tracker.toml`.
//! - `altos`: a TeleDongle's `TELEM` lines, from an Altus Metrum flight computer.
//!   Mission: `missions/altus-metrum.toml`. `only` is the flight computer's serial number.
//!
//! A device decoder gives named values; the mission's `Encoder` packs them, exactly as text
//! lines are packed. So a recording made from a device replays like any other.

use std::collections::BTreeMap;

use crate::altos;
use crate::aprs;
use crate::feed::Encoder;

pub const GPS_TRACKER_MISSION: &str = include_str!("../../../missions/gps-tracker.toml");
pub const GPS_TRACKER_LAYOUT: &str = include_str!("../../../templates/devices/gps-tracker.layout.toml");
pub const ALTUS_METRUM_MISSION: &str = include_str!("../../../missions/altus-metrum.toml");
pub const ALTUS_METRUM_LAYOUT: &str = include_str!("../../../templates/devices/altus-metrum.layout.toml");

/// A device Downrange reads directly: its name, what it is, and the mission and layout it uses.
pub struct Device {
    pub id: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    pub mission: &'static str,
    pub layout: &'static str,
    /// Where it is usually found, for the setup screen and `--help`.
    pub usual_address: &'static str,
    /// What `only` matches, for the setup screen.
    pub pick_by: &'static str,
}

pub const DEVICES: &[Device] = &[
    Device {
        id: "aprs",
        title: "GPS tracker over APRS",
        what: "Position, altitude, speed and course from an APRS tracker, through Dire Wolf or a KISS TNC",
        mission: GPS_TRACKER_MISSION,
        layout: GPS_TRACKER_LAYOUT,
        usual_address: "tcp 127.0.0.1:8001 (Dire Wolf)",
        pick_by: "Callsign",
    },
    Device {
        id: "altos",
        title: "Altus Metrum through a TeleDongle",
        what: "State, height, speed, GPS and batteries from a TeleMetrum or TeleMega, through a TeleDongle's serial port",
        mission: ALTUS_METRUM_MISSION,
        layout: ALTUS_METRUM_LAYOUT,
        usual_address: "serial /dev/ttyACM0 (Linux) or /dev/cu.usbmodem… (Mac)",
        pick_by: "Serial",
    },
];

pub fn device(id: &str) -> Option<&'static Device> {
    DEVICES.iter().find(|d| d.id == id)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct DeviceStats {
    pub bytes: u64,
    /// Messages the device decoder understood, and frames packed from them.
    pub readings: u64,
    pub frames: u64,
    /// Readings from a sender other than the one asked for.
    pub ignored: u64,
    /// Everyone heard, and how many readings from each. For picking a callsign.
    pub heard: BTreeMap<String, u64>,
    /// Device messages that were not something this mission takes (APRS messages, weather...).
    pub other: u64,
}

enum Decoder {
    Aprs(aprs::Receiver),
    Altos(altos::Receiver),
}

/// Bytes from a device in, frames for its mission out.
pub struct DeviceFeed {
    enc: Encoder,
    dec: Decoder,
    slots: Vec<usize>,
    only: Option<String>,
    pub stats: DeviceStats,
}

const APRS_FIELDS: &[&str] = &["trk.lat", "trk.lon", "trk.alt", "trk.speed", "trk.course"];
const ALTOS_FIELDS: &[&str] = &[
    "flt.state",
    "flt.height",
    "flt.speed",
    "flt.accel",
    "flt.rssi",
    "baro.pres",
    "baro.temp",
    "gps.lat",
    "gps.lon",
    "gps.alt",
    "gps.nsats",
    "gps.speed",
    "gps.course",
    "gps.climb",
    "pwr.batt",
    "pwr.pyro",
];

impl DeviceFeed {
    /// `mission` is the device's own mission text unless another is given; it must have the
    /// fields the device fills. `only`: take readings from this sender alone (an APRS callsign
    /// with SSID, like `KD9XYZ-11`).
    pub fn new(device: &str, mission: Option<&str>, only: Option<String>) -> Result<DeviceFeed, String> {
        let d = self::device(device).ok_or_else(|| {
            let ids: Vec<&str> = DEVICES.iter().map(|d| d.id).collect();
            format!("no device called '{device}'. Devices: {}", ids.join(", "))
        })?;
        let enc = Encoder::from_mission(mission.unwrap_or(d.mission))?;
        let (dec, fields) = match d.id {
            "aprs" => (Decoder::Aprs(aprs::Receiver::default()), APRS_FIELDS),
            "altos" => (Decoder::Altos(altos::Receiver::default()), ALTOS_FIELDS),
            _ => unreachable!("every device in DEVICES has a decoder"),
        };
        let slots = fields
            .iter()
            .map(|f| {
                enc.slot(f)
                    .ok_or(format!("the mission has no field {f}, which the {} device fills", d.id))
            })
            .collect::<Result<_, _>>()?;
        Ok(DeviceFeed {
            enc,
            dec,
            slots,
            only: only.map(|s| s.trim().to_ascii_uppercase()).filter(|s| !s.is_empty()),
            stats: DeviceStats::default(),
        })
    }

    /// Bytes as they arrive, in any chunks. Each reading becomes frames stamped `now_us`.
    pub fn push(&mut self, bytes: &[u8], now_us: u64, mut emit: impl FnMut(&[u8])) {
        self.stats.bytes += bytes.len() as u64;
        match &mut self.dec {
            Decoder::Aprs(rx) => {
                let mut fixes = Vec::new();
                let before = rx.not_position + rx.not_ax25;
                rx.push(bytes, &mut fixes);
                self.stats.other += rx.not_position + rx.not_ax25 - before;
                for f in fixes {
                    *self.stats.heard.entry(f.from.clone()).or_default() += 1;
                    if self.only.as_deref().is_some_and(|c| !f.from.eq_ignore_ascii_case(c)) {
                        self.stats.ignored += 1;
                        continue;
                    }
                    self.stats.readings += 1;
                    let mut v = vec![(self.slots[0], f.lat_deg), (self.slots[1], f.lon_deg)];
                    for (slot, x) in [(self.slots[2], f.alt_m), (self.slots[3], f.speed_mps), (self.slots[4], f.course_deg)] {
                        if let Some(x) = x {
                            v.push((slot, x));
                        }
                    }
                    let frames = &mut self.stats.frames;
                    self.enc.encode(now_us, &v, |b| {
                        *frames += 1;
                        emit(b)
                    });
                }
            }
            Decoder::Altos(rx) => {
                let mut got = Vec::new();
                let before = rx.other_lines + rx.bad + rx.radio_crc;
                rx.push(bytes, &mut got);
                self.stats.other += rx.other_lines + rx.bad + rx.radio_crc - before;
                let s = &self.slots;
                for t in got {
                    let who = t.serial.to_string();
                    *self.stats.heard.entry(who.clone()).or_default() += 1;
                    if self.only.as_deref().is_some_and(|c| c != who) {
                        self.stats.ignored += 1;
                        continue;
                    }
                    let mut v = Vec::new();
                    for p in &t.packets {
                        match *p {
                            altos::Packet::Flight {
                                state,
                                height_m,
                                speed_mps,
                                accel_mps2,
                            } => {
                                if let Some(st) = state {
                                    v.push((s[0], st as f64));
                                }
                                v.extend([(s[1], height_m), (s[2], speed_mps), (s[3], accel_mps2), (s[4], t.rssi_dbm)]);
                            }
                            altos::Packet::Baro { pres_pa, temp_c } => v.extend([(s[5], pres_pa), (s[6], temp_c)]),
                            // A fix the receiver calls invalid is left out rather than drawn at 0, 0.
                            altos::Packet::Gps {
                                nsats,
                                valid,
                                lat_deg,
                                lon_deg,
                                alt_m,
                                motion,
                            } => {
                                v.push((s[10], nsats as f64));
                                if valid {
                                    v.extend([(s[7], lat_deg), (s[8], lon_deg), (s[9], alt_m)]);
                                }
                                if let Some((speed, course, climb)) = motion {
                                    v.extend([(s[11], speed), (s[12], course), (s[13], climb)]);
                                }
                            }
                            altos::Packet::Power { batt_v, pyro_v } => v.extend([(s[14], batt_v), (s[15], pyro_v)]),
                            altos::Packet::Config { .. } | altos::Packet::Other(_) => {}
                        }
                    }
                    if v.is_empty() {
                        self.stats.other += 1;
                        continue;
                    }
                    self.stats.readings += 1;
                    let frames = &mut self.stats.frames;
                    self.enc.encode(now_us, &v, |b| {
                        *frames += 1;
                        emit(b)
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn the_device_missions_and_layouts_load() {
        for d in DEVICES {
            let m = Mission::from_toml(d.mission).unwrap_or_else(|e| panic!("{}: {e}", d.id));
            assert!(!m.channels.is_empty());
            assert!(toml::from_str::<toml::Value>(d.layout).is_ok(), "{}", d.id);
        }
    }

    #[test]
    fn aprs_bytes_become_tracker_frames_for_the_chosen_callsign() {
        let mut feed = DeviceFeed::new("aprs", None, Some("kd9xyz-11".into())).unwrap();
        let mut bytes = Vec::new();
        bytes.extend(aprs::kiss_frame(&aprs::ax25_frame(
            "APRS",
            "KD9XYZ-11",
            b"!3259.00N/10658.50WO090/050/A=004600",
        )));
        bytes.extend(aprs::kiss_frame(&aprs::ax25_frame("APRS", "W5OTHER", b"!3300.00N/10700.00W-")));
        bytes.extend(aprs::kiss_frame(&aprs::ax25_frame("APRS", "KD9XYZ-11", b">status only")));
        let mut frames = Vec::new();
        feed.push(&bytes, 1_000_000, |b| frames.push(b.to_vec()));
        assert_eq!(frames.len(), 1);
        assert_eq!((feed.stats.readings, feed.stats.ignored, feed.stats.other), (1, 1, 1));
        assert_eq!(feed.stats.heard.len(), 2);
        // The frame decodes, through the mission, back to the tracker's position.
        let mission = Mission::from_toml(GPS_TRACKER_MISSION).unwrap();
        let (h, payload) = downrange_core::wire::parse(&frames[0]).unwrap();
        let mut got = Vec::new();
        mission
            .decode(&h, payload, |ch, v| got.push((mission.channels[ch.0 as usize].name.clone(), v)))
            .unwrap();
        let get = |name: &str| got.iter().find(|g| g.0 == name).unwrap().1;
        assert!((get("trk.lat") - (32.0 + 59.0 / 60.0)).abs() < 1e-9);
        assert!((get("trk.lon") + 106.0 + 58.5 / 60.0).abs() < 1e-9);
        assert!((get("trk.alt") - 4600.0 * 0.3048).abs() < 0.01);
        assert!((get("trk.course") - 90.0).abs() < 1e-6);
    }

    #[test]
    fn altos_lines_become_flight_frames_for_the_chosen_serial() {
        let mut feed = DeviceFeed::new("altos", None, Some("335".into())).unwrap();
        // The published example line: GPS from serial 335. Then one from another serial, and a prompt.
        let ex = "TELEM 224f01080b05765e00701f1a1bbeb8d7b60b070605140c000600000000000000003fa988";
        // Serial 0x4f -> 0x2f (303): the checksum drops by 0x20 with it.
        let sum = u8::from_str_radix(&ex[ex.len() - 2..], 16).unwrap().wrapping_sub(0x20);
        let other = format!("TELEM 222f{}{sum:02x}", &ex[10..ex.len() - 2]);
        let mut frames = Vec::new();
        feed.push(format!("ao> \r\n{ex}\r\n{other}\r\n").as_bytes(), 1_000_000, |b| frames.push(b.to_vec()));
        assert_eq!((feed.stats.readings, feed.stats.ignored, feed.stats.other), (1, 1, 1), "{:?}", feed.stats);
        let mission = Mission::from_toml(ALTUS_METRUM_MISSION).unwrap();
        let mut got = Vec::new();
        for f in &frames {
            let (h, payload) = downrange_core::wire::parse(f).unwrap();
            mission
                .decode(&h, payload, |ch, v| got.push((mission.channels[ch.0 as usize].name.clone(), v)))
                .unwrap();
        }
        let get = |name: &str| got.iter().find(|g| g.0 == name).unwrap_or_else(|| panic!("{name} in {got:?}")).1;
        assert!((get("gps.lat") - 45.4696816).abs() < 1e-9);
        assert!((get("gps.lon") + 122.737645).abs() < 1e-9);
        assert_eq!((get("gps.alt"), get("gps.nsats")), (94.0, 6.0));
    }

    #[test]
    fn a_mission_without_the_fields_is_refused_by_name() {
        let e = DeviceFeed::new("aprs", Some(crate::workspace::blank_files("x").unwrap().0.as_str()), None)
            .err()
            .unwrap();
        assert!(e.contains("trk.lat"), "{e}");
        assert!(DeviceFeed::new("nope", None, None).err().unwrap().contains("aprs"));
    }
}

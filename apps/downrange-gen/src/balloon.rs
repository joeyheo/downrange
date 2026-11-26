//! A high-altitude balloon flight: a latex balloon with a small payload, released near Hancock,
//! Maryland, rising at about 5 m/s to burst near 31 km, then down under a parachute, drifting
//! east on the winds aloft.
//!
//! Air pressure and temperature follow the 1976 US Standard Atmosphere. The wind is a made-up
//! profile with a jet stream near 11 km, so the track bends the way real ones do. The descent
//! rate is a parachute's: fast in thin air, about 5.5 m/s at the ground.
//! One flight takes about two and a half hours of vehicle time, and a new one starts every
//! 9,300 s. The template plays it 10 times faster than real time.
//!
//! Packets match `missions/demo-balloon.toml`:
//!   1 gps     1 Hz  latitude, longitude, altitude, vertical and ground speed, satellites
//!   2 sensors 1 Hz  pressure, outside and inside temperature, battery, radio signal, state

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_BALLOON_MISSION_TOML: &str = include_str!("../../../missions/demo-balloon.toml");

pub const LAUNCH_LAT: f64 = 39.699;
pub const LAUNCH_LON: f64 = -78.180;
const LAUNCH_ALT: f64 = 140.0;
/// Seconds on the ground before release, and one whole flight, landing and wait included.
pub const PAD_S: f64 = 300.0;
pub const PERIOD_S: f64 = 9300.0;
const BURST_M: f64 = 31_000.0;

/// US Standard Atmosphere 1976 below 47 km: (temperature K, pressure Pa, density kg/m3).
pub fn atmosphere(h: f64) -> (f64, f64, f64) {
    const LAYERS: [(f64, f64, f64); 4] = [
        (0.0, 288.15, -0.0065),
        (11_000.0, 216.65, 0.0),
        (20_000.0, 216.65, 0.001),
        (32_000.0, 228.65, 0.0028),
    ];
    let (g0, r) = (9.80665, 287.053);
    let mut p = 101_325.0;
    let mut out = (288.15, p);
    for (i, &(base, t_base, lapse)) in LAYERS.iter().enumerate() {
        let top = LAYERS.get(i + 1).map_or(47_000.0, |l| l.0);
        let dh = (h.min(top) - base).max(0.0);
        let t = t_base + lapse * dh;
        let p_top = if lapse == 0.0 {
            p * (-g0 * dh / (r * t_base)).exp()
        } else {
            p * (t / t_base).powf(-g0 / (lapse * r))
        };
        out = (t, p_top);
        if h <= top {
            break;
        }
        p = p_top;
    }
    (out.0, out.1, out.1 / (r * out.0))
}

/// Wind at height `h`: (east, north) m/s. A jet stream near 11 km.
fn wind(h: f64) -> (f64, f64) {
    let jet = (-((h - 11_000.0) / 3_500.0).powi(2)).exp();
    (3.0 + 20.0 * jet + 3.0 * (h / 30_000.0), -1.0 - 2.0 * jet)
}

pub struct Balloon {
    noise: Rng,
    tick: u64,
    epoch: f64,
    alt: f64,
    lat: f64,
    lon: f64,
    state: u8,
    battery: f64,
    inside: f64,
    queue: std::collections::VecDeque<Packet>,
}

impl Balloon {
    pub fn new(seed: u64) -> Self {
        let mut b = Balloon {
            noise: Rng::new(seed ^ 0xBA11),
            tick: 0,
            epoch: 0.0,
            alt: 0.0,
            lat: 0.0,
            lon: 0.0,
            state: 0,
            battery: 0.0,
            inside: 0.0,
            queue: Default::default(),
        };
        b.reset(0.0);
        b
    }

    fn reset(&mut self, epoch: f64) {
        self.epoch = epoch;
        self.alt = LAUNCH_ALT;
        self.lat = LAUNCH_LAT;
        self.lon = LAUNCH_LON;
        self.state = 0;
        self.battery = 8.2;
        self.inside = 18.0;
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let dt = 1.0;
            let vt = self.tick as f64 * dt;
            let epoch = (vt / PERIOD_S).floor() * PERIOD_S;
            if epoch != self.epoch {
                self.reset(epoch);
            }
            let t = vt - self.epoch - PAD_S;
            let (temp_k, pressure, rho) = atmosphere(self.alt - LAUNCH_ALT * 0.0);
            // 0 ground, 1 ascent, 2 descent, 3 landed.
            let vz = match self.state {
                0 if t >= 0.0 => {
                    self.state = 1;
                    5.0
                }
                1 => {
                    if self.alt >= BURST_M {
                        self.state = 2;
                    }
                    // A latex balloon speeds up a little as it climbs.
                    4.8 + 0.6 * (self.alt / BURST_M) + 0.15 * self.noise.normal()
                }
                2 => {
                    if self.alt <= LAUNCH_ALT {
                        self.state = 3;
                        self.alt = LAUNCH_ALT;
                    }
                    -5.5 * (1.225 / rho).sqrt()
                }
                _ => 0.0,
            };
            if self.state == 1 || self.state == 2 {
                self.alt = (self.alt + vz * dt).max(LAUNCH_ALT);
                let (e, n) = wind(self.alt);
                self.lat += (n * dt / 6_371_000.0).to_degrees();
                self.lon += (e * dt / (6_371_000.0 * self.lat.to_radians().cos())).to_degrees();
            }
            let (e, n) = if self.state == 1 || self.state == 2 {
                wind(self.alt)
            } else {
                (0.0, 0.0)
            };
            let ground = (e * e + n * n).sqrt();
            let outside = temp_k - 273.15 + 0.3 * self.noise.normal();
            // The payload box keeps some of its warmth; the battery runs down slowly.
            self.inside += ((outside + 35.0).min(25.0) - self.inside) * dt / 900.0;
            self.battery -= 0.00004 * dt * (1.0 + (10.0 - self.inside).max(0.0) / 20.0);
            let t_us = (vt * 1e6) as u64;
            let mut p = Vec::with_capacity(33);
            p.extend_from_slice(&self.lat.to_le_bytes());
            p.extend_from_slice(&self.lon.to_le_bytes());
            for v in [self.alt + 3.0 * self.noise.normal(), if self.state == 3 { 0.0 } else { vz }, ground] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            p.push(9 + (self.noise.uniform() * 4.0) as u8);
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });

            // The radio is heard well up high and poorly once the payload is down behind hills.
            let range_km =
                ((self.lat - LAUNCH_LAT).to_radians() * 6371.0).hypot((self.lon - LAUNCH_LON).to_radians() * 6371.0 * LAUNCH_LAT.to_radians().cos());
            let slant = range_km.hypot((self.alt - LAUNCH_ALT) / 1000.0).max(0.05);
            let horizon = if self.alt < 600.0 { 18.0 } else { 0.0 };
            let rssi = -38.0 - 20.0 * slant.log10() - horizon + 1.5 * self.noise.normal();
            let mut p = Vec::with_capacity(21);
            for v in [pressure / 100.0, outside, self.inside, self.battery, rssi] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            p.push(self.state);
            self.queue.push_back(Packet {
                t_us,
                packet_id: 2,
                payload: p,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn the_standard_atmosphere_matches_its_tables() {
        let (t, p, _) = atmosphere(0.0);
        assert!((t - 288.15).abs() < 1e-9 && (p - 101_325.0).abs() < 1e-6);
        let (t, p, _) = atmosphere(11_000.0);
        assert!((t - 216.65).abs() < 1e-6 && (p - 22_632.0).abs() < 5.0, "{p}");
        let (_, p, _) = atmosphere(20_000.0);
        assert!((p - 5_474.9).abs() < 5.0, "{p}");
        let (t, p, _) = atmosphere(31_000.0);
        assert!((t - 227.65).abs() < 0.01 && (p - 1_013.0).abs() < 10.0, "{p}");
    }

    #[test]
    fn a_flight_rises_bursts_drifts_east_and_lands() {
        let m = Mission::from_toml(DEMO_BALLOON_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut b = Balloon::new(2);
        let (mut top, mut states, mut last_lon) = (0.0f32, std::collections::BTreeSet::new(), 0.0);
        for _ in 0..(2 * 11_000) {
            let p = b.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            if p.packet_id == 1 {
                top = top.max(f32::from_le_bytes(p.payload[16..20].try_into().unwrap()));
            } else {
                states.insert(p.payload[20]);
            }
            if b.state == 3 {
                last_lon = b.lon;
                break;
            }
        }
        assert!(top > 30_900.0 && top < 31_200.0, "burst near 31 km: {top}");
        assert_eq!(states.into_iter().collect::<Vec<_>>(), vec![0, 1, 2]);
        let east_km = (last_lon - LAUNCH_LON).to_radians() * 6371.0 * LAUNCH_LAT.to_radians().cos();
        assert!(east_km > 40.0 && east_km < 120.0, "drifted {east_km} km east");
    }
}

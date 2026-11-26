//! A simulated satellite in low Earth orbit, for the map, globe and attitude views.
//!
//! Circular orbit at 500 km and 51.64 degrees, with the J2 drift of the orbit plane. The Earth is a
//! sphere here: latitude is geocentric and altitude is distance from the centre minus 6378.137 km.
//! That is good enough to draw a ground track. It is not an orbit determination tool.
//!
//! Packets match `missions/demo-orbit.toml`:
//!   1 nav  1 Hz  lat, lon (1e-7 deg), alt_km, ECEF x y z in km, speed in km/s
//!   2 att  5 Hz  quaternion w x y z, body to ECEF. Nadir-pointing with a slow 4 degree roll wobble
//!   3 eps  1 Hz  battery mV, solar current mA, panel temperature, flags (bit 0 eclipse, bits 1-2 mode)

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_ORBIT_MISSION_TOML: &str = include_str!("../../../missions/demo-orbit.toml");

const MU: f64 = 398_600.441_8; // km^3/s^2
const RE: f64 = 6378.137; // km
const J2: f64 = 1.082_626_68e-3;
const OMEGA_E: f64 = 7.292_115_9e-5; // rad/s
const A: f64 = RE + 500.0;
const INC: f64 = 51.64 * std::f64::consts::PI / 180.0;

pub struct OrbitSat {
    noise: Rng,
    /// Vehicle time in units of 0.2 s.
    tick: u64,
    vbat: f64,
    panel_c: f64,
    queue: std::collections::VecDeque<Packet>,
}

/// Position in ECI and ECEF (km), and velocity direction in ECEF, at `t` seconds.
pub fn state(t: f64) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let n = (MU / (A * A * A)).sqrt();
    let raan = -1.5 * J2 * (RE / A).powi(2) * n * INC.cos() * t;
    let u = n * t;
    let pos = |u: f64| {
        [
            A * (raan.cos() * u.cos() - raan.sin() * u.sin() * INC.cos()),
            A * (raan.sin() * u.cos() + raan.cos() * u.sin() * INC.cos()),
            A * (u.sin() * INC.sin()),
        ]
    };
    let to_ecef = |p: [f64; 3], t: f64| {
        let th = OMEGA_E * t;
        [p[0] * th.cos() + p[1] * th.sin(), -p[0] * th.sin() + p[1] * th.cos(), p[2]]
    };
    let eci = pos(u);
    let ecef = to_ecef(eci, t);
    // Along-track direction in the rotating frame, by a small step forward.
    let ahead = to_ecef(pos(u + n * 0.5), t + 0.5);
    let d = [ahead[0] - ecef[0], ahead[1] - ecef[1], ahead[2] - ecef[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    (eci, ecef, [d[0] / len, d[1] / len, d[2] / len])
}

/// True when the satellite is in the Earth's shadow, with the Sun fixed along +X of ECI.
pub fn in_eclipse(eci: [f64; 3]) -> bool {
    eci[0] < 0.0 && (eci[1] * eci[1] + eci[2] * eci[2]).sqrt() < RE
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Quaternion (w, x, y, z) of the rotation whose matrix has the given columns.
fn quat_from_columns(x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> [f64; 4] {
    let (m00, m11, m22) = (x[0], y[1], z[2]);
    let tr = m00 + m11 + m22;
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [0.25 * s, (y[2] - z[1]) / s, (z[0] - x[2]) / s, (x[1] - y[0]) / s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [(y[2] - z[1]) / s, 0.25 * s, (y[0] + x[1]) / s, (z[0] + x[2]) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(z[0] - x[2]) / s, (y[0] + x[1]) / s, 0.25 * s, (z[1] + y[2]) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(x[1] - y[0]) / s, (z[0] + x[2]) / s, (z[1] + y[2]) / s, 0.25 * s]
    };
    // One sign convention, so the stream does not flip between q and -q.
    if q[0] < 0.0 {
        [-q[0], -q[1], -q[2], -q[3]]
    } else {
        q
    }
}

impl OrbitSat {
    pub fn new(seed: u64) -> Self {
        OrbitSat {
            noise: Rng::new(seed ^ 0x0B17),
            tick: 0,
            vbat: 8.1,
            panel_c: 20.0,
            queue: Default::default(),
        }
    }

    /// Next packet in vehicle-time order.
    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let t = self.tick as f64 * 0.2;
            let t_us = self.tick * 200_000;
            let (eci, ecef, along) = state(t);
            let r = (ecef[0] * ecef[0] + ecef[1] * ecef[1] + ecef[2] * ecef[2]).sqrt();

            // Attitude: body z to the Earth, body x along track, with a slow roll about x.
            let zb = [-ecef[0] / r, -ecef[1] / r, -ecef[2] / r];
            let y0 = cross(zb, along);
            let yl = (y0[0] * y0[0] + y0[1] * y0[1] + y0[2] * y0[2]).sqrt();
            let y0 = [y0[0] / yl, y0[1] / yl, y0[2] / yl];
            let xb = cross(y0, zb);
            let roll = (4.0f64).to_radians() * (t / 37.0).sin();
            let yb = [
                y0[0] * roll.cos() + zb[0] * roll.sin(),
                y0[1] * roll.cos() + zb[1] * roll.sin(),
                y0[2] * roll.cos() + zb[2] * roll.sin(),
            ];
            let zr = cross(xb, yb);
            let q = quat_from_columns(xb, yb, zr);
            let mut p = Vec::with_capacity(16);
            for v in q {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            self.queue.push_back(Packet {
                t_us,
                packet_id: 2,
                payload: p,
            });

            if self.tick.is_multiple_of(5) {
                let lat = (ecef[2] / r).asin().to_degrees();
                let lon = ecef[1].atan2(ecef[0]).to_degrees();
                let mut p = Vec::with_capacity(28);
                p.extend_from_slice(&((lat * 1e7).round() as i32).to_le_bytes());
                p.extend_from_slice(&((lon * 1e7).round() as i32).to_le_bytes());
                p.extend_from_slice(&((r - RE) as f32).to_le_bytes());
                for v in ecef {
                    p.extend_from_slice(&(v as f32).to_le_bytes());
                }
                p.extend_from_slice(&((MU / A).sqrt() as f32).to_le_bytes());
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 1,
                    payload: p,
                });

                // Power and thermal: one-second steps.
                let eclipse = in_eclipse(eci);
                let i_solar = if eclipse { 0.0 } else { 1.45 + 0.02 * self.noise.normal() };
                // Charge towards 8.35 V in sunlight, sag towards 7.15 V in shadow.
                let (target, tau) = if eclipse { (7.15, 1500.0) } else { (8.35, 900.0) };
                self.vbat += (target - self.vbat) / tau;
                let panel_target = if eclipse { -45.0 } else { 62.0 };
                self.panel_c += (panel_target - self.panel_c) / 420.0;
                let mode: u8 = if self.vbat < 7.3 {
                    0
                } else if lat.abs() < 30.0 && !eclipse {
                    2
                } else {
                    1
                };
                let mut p = Vec::with_capacity(7);
                p.extend_from_slice(&(((self.vbat + 0.004 * self.noise.normal()) * 1000.0).round() as u16).to_le_bytes());
                p.extend_from_slice(&((i_solar * 1000.0).round() as i16).to_le_bytes());
                p.extend_from_slice(&(((self.panel_c + 0.2 * self.noise.normal()) * 100.0).round() as i16).to_le_bytes());
                p.push(u8::from(eclipse) | (mode << 1));
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 3,
                    payload: p,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_orbit_is_circular_inclined_and_takes_about_94_minutes() {
        let period = 2.0 * std::f64::consts::PI / (MU / (A * A * A)).sqrt();
        assert!((period / 60.0 - 94.6).abs() < 0.2, "{}", period / 60.0);
        let mut max_lat = 0.0f64;
        for k in 0..6000 {
            let (eci, ecef, along) = state(k as f64);
            let r = (ecef[0] * ecef[0] + ecef[1] * ecef[1] + ecef[2] * ecef[2]).sqrt();
            assert!((r - A).abs() < 1e-6);
            let re = (eci[0] * eci[0] + eci[1] * eci[1] + eci[2] * eci[2]).sqrt();
            assert!((re - A).abs() < 1e-6);
            max_lat = max_lat.max((ecef[2] / r).asin().to_degrees().abs());
            let dot = along[0] * ecef[0] + along[1] * ecef[1] + along[2] * ecef[2];
            assert!((dot / r).abs() < 0.01, "velocity is across the radius");
        }
        assert!((max_lat - 51.64).abs() < 0.05, "{max_lat}");
    }

    #[test]
    fn about_a_third_of_each_orbit_is_in_shadow() {
        let dark = (0..5676).filter(|k| in_eclipse(state(*k as f64).0)).count() as f64 / 5676.0;
        assert!((0.30..0.42).contains(&dark), "{dark}");
    }

    #[test]
    fn packets_decode_against_the_mission_file_and_the_quaternion_is_a_unit_nadir_frame() {
        let m = downrange_core::schema::Mission::from_toml(DEMO_ORBIT_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut sat = OrbitSat::new(1);
        let (mut counts, mut last_q) = ([0u32; 4], [0.0f64; 4]);
        let mut last_t = 0;
        for _ in 0..7 * 600 {
            let p = sat.next_packet();
            assert!(p.t_us >= last_t);
            last_t = p.t_us;
            assert_eq!(m.payload_len(p.packet_id), Some(p.payload.len()), "packet {}", p.packet_id);
            counts[p.packet_id as usize] += 1;
            let h = downrange_core::wire::Header {
                packet_id: p.packet_id,
                seq: 0,
                t_vehicle_us: p.t_us,
                payload_len: p.payload.len() as u16,
            };
            let mut vals = std::collections::BTreeMap::new();
            m.decode(&h, &p.payload, |ch, v| {
                vals.insert(m.channels[ch.0 as usize].name.clone(), v);
            })
            .unwrap();
            if p.packet_id == 2 {
                let q = [vals["att.qw"], vals["att.qx"], vals["att.qy"], vals["att.qz"]];
                let n: f64 = q.iter().map(|v| v * v).sum::<f64>().sqrt();
                assert!((n - 1.0).abs() < 1e-5, "{n}");
                if last_q != [0.0; 4] {
                    let dot: f64 = q.iter().zip(last_q).map(|(a, b)| a * b).sum();
                    assert!(dot > 0.999, "attitude moves smoothly, no sign flips: {dot}");
                }
                last_q = q;
            }
            if p.packet_id == 1 {
                assert!((vals["nav.alt_km"] - 500.0).abs() < 0.01);
                assert!(vals["nav.lat"].abs() <= 51.7 && vals["nav.lon"].abs() <= 180.0);
                assert!((vals["nav.speed"] - 7.6127).abs() < 0.001);
            }
            if p.packet_id == 3 {
                assert!((6.9..8.5).contains(&vals["eps.vbat"]));
                assert!(vals["eps.mode"] <= 2.0);
            }
        }
        assert_eq!(counts[2], counts[1] * 5);
        assert_eq!(counts[1], counts[3]);
    }
}

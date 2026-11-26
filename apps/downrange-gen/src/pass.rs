//! A CubeSat ground-station pass: a 3U CubeSat in a 520 km sun-synchronous orbit going over a
//! university ground station, heard on UHF at 437.2 MHz.
//!
//! The station's own telemetry (antenna pointing, receiver lock, signal) comes all the time.
//! The satellite's beacon comes only while it is above 5 degrees and the receiver is locked,
//! so between passes the satellite is silent, as it is in real life.
//!
//! The pass geometry is a straight ground track past the station on a round earth, which is
//! close to the real thing for one pass. A real 520 km orbit gives a station four to six
//! passes a day. Here one pass follows another every 20 minutes of vehicle time, and the
//! template plays it 10 times faster than real time, so there is something to watch.
//!
//! Packets match `missions/demo-pass.toml`:
//!   1 station 2 Hz   antenna azimuth and elevation, range, range rate, Doppler, signal, lock
//!   2 beacon  1 Hz   battery, solar current, temperatures, mode, frame counter (in view only)

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_PASS_MISSION_TOML: &str = include_str!("../../../missions/demo-pass.toml");

const R_KM: f64 = 6371.0;
const H_KM: f64 = 520.0;
/// Ground speed of the sub-satellite point at 520 km, km/s.
const V_KM_S: f64 = 7.06;
/// Highest elevation this pass reaches, degrees.
const MAX_EL_DEG: f64 = 62.0;
/// Heading of the ground track: going south, a little east (a descending pass).
const TRACK_DEG: f64 = 168.0;
const F0_HZ: f64 = 437.2e6;
/// One pass every this many seconds of vehicle time.
pub const PERIOD_S: f64 = 1200.0;
/// Time of closest approach in each cycle.
pub const TCA_S: f64 = 600.0;

/// Elevation (deg) and slant range (km) of the satellite, from the ground distance to the
/// point under it.
fn el_range(ground_km: f64) -> (f64, f64) {
    let lam = ground_km / R_KM;
    let rs = R_KM + H_KM;
    let range = (R_KM * R_KM + rs * rs - 2.0 * R_KM * rs * lam.cos()).sqrt();
    let el = (lam.cos() - R_KM / rs).atan2(lam.sin()).to_degrees();
    (el, range)
}

/// Cross-track ground distance that gives the highest elevation `MAX_EL_DEG`.
fn cross_track_km() -> f64 {
    static D: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *D.get_or_init(solve_cross_track)
}

fn solve_cross_track() -> f64 {
    let (mut lo, mut hi) = (0.0, 3000.0);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if el_range(mid).0 > MAX_EL_DEG {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

/// Azimuth, elevation (deg), range (km) at `t` seconds from closest approach.
pub fn look(t: f64) -> (f64, f64, f64) {
    let d = cross_track_km();
    let x = V_KM_S * t;
    let h = TRACK_DEG.to_radians();
    // Along-track and cross-track directions, east-north. Cross-track to the west of the station.
    let (ue, un) = (h.sin(), h.cos());
    let (ce, cn) = (-h.cos(), h.sin());
    let (e, n) = (x * ue + d * ce, x * un + d * cn);
    let (el, range) = el_range((e * e + n * n).sqrt());
    (e.atan2(n).to_degrees().rem_euclid(360.0), el, range)
}

/// Seconds from closest approach when the satellite rises above the horizon.
pub fn rise_s() -> f64 {
    (0..2400).map(|k| -1200.0 + k as f64 * 0.5).find(|s| look(*s).1 > 0.0).unwrap_or(-300.0)
}

pub struct Pass {
    noise: Rng,
    park_az: f64,
    /// Vehicle time in units of 0.5 s.
    tick: u64,
    frames: u32,
    battery: f64,
    temp_c: f64,
    queue: std::collections::VecDeque<Packet>,
}

impl Pass {
    pub fn new(seed: u64) -> Self {
        Pass {
            noise: Rng::new(seed ^ 0xCB5A7),
            park_az: look(rise_s()).0,
            tick: 0,
            frames: 0,
            battery: 7.9,
            temp_c: 12.0,
            queue: Default::default(),
        }
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let vt = self.tick as f64 * 0.5;
            let t_us = self.tick * 500_000;
            let t = vt % PERIOD_S - TCA_S;
            let (az, el, range) = look(t);
            let (_, _, r2) = look(t + 0.5);
            let rate = (r2 - range) / 0.5;
            let doppler = -F0_HZ * rate / 299_792.458;
            // The antenna parks at the point where the satellite will rise, then follows it.
            let in_view = el > 0.0;
            let (ant_az, ant_el) = if in_view { (az, el) } else { (self.park_az, 0.0) };
            // Received signal: free-space loss plus a little fading. Locked above 5 degrees.
            let fspl = 20.0 * (range * 1000.0).log10() + 20.0 * F0_HZ.log10() - 147.55;
            let rssi = if in_view {
                30.0 + 12.0 - fspl + 2.0 - 4.0 * (1.0 - el / 90.0) + 1.2 * self.noise.normal()
            } else {
                -128.0 + self.noise.normal()
            };
            let locked = in_view && el > 5.0 && rssi > -118.0;
            let link: u8 = if locked {
                2
            } else if in_view {
                1
            } else {
                0
            };
            let mut p = Vec::with_capacity(29);
            for v in [
                ant_az,
                ant_el,
                if in_view { range } else { f64::NAN },
                if in_view { rate } else { f64::NAN },
                if in_view { doppler } else { f64::NAN },
                rssi,
            ] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            p.push(link);
            let snr = if locked { (rssi + 128.0).max(0.0) } else { 0.0 };
            p.extend_from_slice(&(snr as f32).to_le_bytes());
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });

            // The satellite comes out of eclipse part way through each cycle.
            let sunlit = (vt % PERIOD_S) > 300.0;
            let solar = if sunlit { 0.62 + 0.05 * self.noise.normal() } else { 0.0 };
            self.battery += ((if sunlit { 8.3 } else { 7.4 }) - self.battery) * 0.0004;
            self.temp_c += ((if sunlit { 24.0 } else { -6.0 }) - self.temp_c) * 0.0008;
            if locked && self.tick.is_multiple_of(2) {
                self.frames = self.frames.wrapping_add(1);
                let mut p = Vec::with_capacity(17);
                for v in [
                    self.battery + 0.01 * self.noise.normal(),
                    solar.max(0.0),
                    self.temp_c + 0.2 * self.noise.normal(),
                    self.temp_c * 0.6 + 4.0,
                ] {
                    p.extend_from_slice(&(v as f32).to_le_bytes());
                }
                p.push(if sunlit { 1 } else { 2 });
                p.extend_from_slice(&self.frames.to_le_bytes());
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 2,
                    payload: p,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn the_pass_rises_peaks_and_sets() {
        let (_, el, range) = look(0.0);
        assert!((el - MAX_EL_DEG).abs() < 0.01, "peak {el}");
        assert!(range > H_KM && range < 600.0, "range at the top {range}");
        let rise = rise_s();
        // A 62 degree pass at 520 km is in view for about 10 minutes.
        assert!(rise < -250.0 && rise > -400.0, "rises at {rise} s");
        assert!(look(-600.0).1 < 0.0 && look(600.0).1 < 0.0);
        // Rising in the north, setting in the south.
        let (az_rise, _, _) = look(rise);
        assert!(!(90.0..270.0).contains(&az_rise), "rises at azimuth {az_rise}");
    }

    #[test]
    fn packets_match_the_mission_and_the_beacon_is_heard_only_in_view() {
        let m = Mission::from_toml(DEMO_PASS_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut s = Pass::new(1);
        let mut beacons = Vec::new();
        loop {
            let p = s.next_packet();
            if p.t_us as f64 * 1e-6 > PERIOD_S {
                break;
            }
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            if p.packet_id == 2 {
                beacons.push(p.t_us as f64 * 1e-6);
            }
        }
        let (first, last) = (beacons[0] - TCA_S, beacons[beacons.len() - 1] - TCA_S);
        assert!(first > -350.0 && first < -200.0, "first beacon {first}");
        assert!(last < 350.0 && last > 200.0, "last beacon {last}");
    }
}

//! A CanSat competition flight, sending the telemetry packet the 2026 mission guide asks for:
//! once a second, the fields in the guide's order. The rocket lifts the CanSat to about 725 m;
//! the container comes down under a parachute at 15 m/s; at 80% of the peak altitude the payload
//! leaves it and glides down at 5 m/s; the instrument is let go 2 m above the ground.
//!
//! Altitude comes from pressure, zeroed on the pad (the guide's CAL command). About 3% of the
//! packets are lost on the way down, as a real radio link loses some, so the ground station's
//! received and lost counts have something to count. A new flight every 6 minutes, in real time.
//!
//! Packets match `missions/demo-cansat.toml`: one packet, `tm`, at 1 Hz.

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_CANSAT_MISSION_TOML: &str = include_str!("../../../missions/demo-cansat.toml");

/// Near Monterey, Virginia, where the 2026 competition launches. The flight is made up, and so
/// is the pad: a pasture north-east of the town, placed so the drift east-north-east crosses
/// open farmland in the USGS imagery the template uses.
pub const SITE_LAT: f64 = 38.4194;
pub const SITE_LON: f64 = -79.5784;
pub const SITE_ALT_M: f64 = 880.0;
pub const PERIOD_S: u64 = 360;
pub const TEAM_ID: u16 = 1000;
const PAD_S: f64 = 120.0;
const BOOST_S: f64 = 10.0;
const APOGEE_M: f64 = 725.0;

pub const LAUNCH_PAD: u8 = 0;
pub const ASCENT: u8 = 1;
pub const APOGEE: u8 = 2;
pub const DESCENT: u8 = 3;
pub const PROBE_RELEASE: u8 = 4;
pub const PAYLOAD_RELEASE: u8 = 5;
pub const LANDED: u8 = 6;

pub struct Cansat {
    noise: Rng,
    tick: u64,
    count: u32,
    pub state: u8,
    alt: f64,
    peak: f64,
    e: f64,
    n: f64,
    yaw: f64,
    still: u32,
    pub lost: u32,
}

impl Cansat {
    pub fn new(seed: u64) -> Self {
        Cansat {
            noise: Rng::new(seed ^ 0xCA25),
            tick: 0,
            count: 0,
            state: LAUNCH_PAD,
            alt: 0.0,
            peak: 0.0,
            e: 0.0,
            n: 0.0,
            yaw: 0.0,
            still: 0,
            lost: 0,
        }
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            self.tick += 1;
            let vt = self.tick as f64;
            let t = (self.tick % PERIOD_S) as f64;
            if t == 0.0 {
                let keep = std::mem::replace(&mut self.noise, Rng::new(0));
                let (tick, count, lost) = (self.tick, self.count, self.lost);
                *self = Cansat::new(0);
                self.noise = keep;
                self.tick = tick;
                self.count = count;
                self.lost = lost;
            }
            if let Some(p) = self.step(vt, t) {
                return p;
            }
        }
    }

    fn step(&mut self, vt: f64, t: f64) -> Option<Packet> {
        let dt = 1.0;
        let gliding = matches!(self.state, PROBE_RELEASE | PAYLOAD_RELEASE);
        if t < PAD_S {
            self.state = LAUNCH_PAD;
            self.alt = 0.0;
        } else if t < PAD_S + BOOST_S {
            self.state = ASCENT;
            let k = (t - PAD_S) / BOOST_S;
            self.alt = APOGEE_M * (1.0 - (1.0 - k) * (1.0 - k));
        } else if self.state == ASCENT {
            self.state = APOGEE;
            self.alt = APOGEE_M;
        } else if self.alt > 0.0 {
            // Under the parachute at 15 m/s; after separation, the paraglider at 5 m/s.
            let rate = if gliding { 5.0 } else { 15.0 };
            self.alt = (self.alt - rate * dt).max(0.0);
            self.state = if self.state == APOGEE {
                DESCENT
            } else if self.state == DESCENT && self.alt <= 0.8 * self.peak {
                PROBE_RELEASE
            } else if self.state == PROBE_RELEASE && self.alt <= 2.0 {
                PAYLOAD_RELEASE
            } else {
                self.state
            };
            if self.alt <= 0.0 {
                // The instrument goes 2 m up, inside this last second.
                self.state = PAYLOAD_RELEASE;
            }
        } else if self.state == PAYLOAD_RELEASE {
            // Landed once the altitude has stayed put for three seconds, as flight software decides.
            self.still += 1;
            if self.still >= 3 {
                self.state = LANDED;
            }
        }
        self.peak = self.peak.max(self.alt);
        // Drift with a 3 m/s wind from the west; the paraglider glides north-east as well.
        if self.alt > 0.0 && self.state != ASCENT {
            self.e += 3.0 * dt + if gliding { 4.0 * dt } else { 0.0 };
            self.n += if gliding { 3.0 * dt } else { 0.5 * dt };
        }
        let (gr, gp, gy) = match self.state {
            ASCENT => (180.0 + 40.0 * self.noise.normal(), 8.0 * self.noise.normal(), 8.0 * self.noise.normal()),
            APOGEE | DESCENT => (25.0 * self.noise.normal(), 25.0 * self.noise.normal(), 40.0 + 20.0 * self.noise.normal()),
            PROBE_RELEASE | PAYLOAD_RELEASE => (6.0 * self.noise.normal(), 4.0 * self.noise.normal(), 12.0 + 4.0 * self.noise.normal()),
            _ => (0.3 * self.noise.normal(), 0.3 * self.noise.normal(), 0.3 * self.noise.normal()),
        };
        self.yaw = (self.yaw + gy * dt).rem_euclid(360.0);
        let (ar, ap, ay) = match self.state {
            ASCENT => (
                0.5 * self.noise.normal(),
                0.5 * self.noise.normal(),
                -9.81 - 60.0 * (1.0 - (t - PAD_S) / BOOST_S),
            ),
            LAUNCH_PAD | LANDED => (0.05 * self.noise.normal(), 0.05 * self.noise.normal(), -9.81),
            _ => (1.5 * self.noise.normal(), 1.5 * self.noise.normal(), -9.81 + 2.0 * self.noise.normal()),
        };
        let yr = self.yaw.to_radians();
        let (mr, mp, my) = (0.2 * yr.cos(), -0.2 * yr.sin(), 0.45);
        // Pressure from the standard atmosphere over the site; altitude back from it, as the
        // flight software does, with the sensor's noise.
        let p_kpa = 101.325 * (1.0 - 2.25577e-5 * (SITE_ALT_M + self.alt)).powf(5.25588) + 0.004 * self.noise.normal();
        let p0 = 101.325 * (1.0 - 2.25577e-5 * SITE_ALT_M).powf(5.25588);
        let alt_meas = 44_330.0 * (1.0 - (p_kpa / p0).powf(1.0 / 5.255)) + 0.3 * self.noise.normal();
        let temp = 24.0 - 0.0065 * self.alt + 0.1 * self.noise.normal();
        let volts = 8.15 - 0.0009 * t + 0.01 * self.noise.normal();
        let (lat, lon) = crate::track::to_latlon(SITE_LAT, SITE_LON, self.e, self.n);
        let utc = 14.0 * 3600.0 + vt; // 10:00 EDT, 14:00 UTC
        let gps_alt = SITE_ALT_M + self.alt + 2.0 * self.noise.normal();
        let sats = 9 + (self.noise.uniform() * 4.0) as u8;
        self.count += 1;
        // The radio loses a few packets once the CanSat is in the air.
        let airborne = !matches!(self.state, LAUNCH_PAD | LANDED);
        if airborne && self.noise.uniform() < 0.03 {
            self.lost += 1;
            return None;
        }
        let mut p = Vec::with_capacity(96);
        p.extend_from_slice(&TEAM_ID.to_le_bytes());
        p.extend_from_slice(&(utc as u32).to_le_bytes());
        p.extend_from_slice(&self.count.to_le_bytes());
        p.push(0); // MODE: F, flight
        p.push(self.state);
        for v in [alt_meas.max(-5.0), temp, p_kpa, volts, gr, gp, gy, ar, ap, ay, mr, mp, my, 0.0] {
            p.extend_from_slice(&(v as f32).to_le_bytes());
        }
        p.extend_from_slice(&(utc as u32).to_le_bytes());
        p.extend_from_slice(&(gps_alt as f32).to_le_bytes());
        p.extend_from_slice(&lat.to_le_bytes());
        p.extend_from_slice(&lon.to_le_bytes());
        p.push(sats);
        Some(Packet {
            t_us: (vt * 1e6) as u64,
            packet_id: 1,
            payload: p,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn a_flight_goes_through_the_guide_s_states_at_its_descent_rates() {
        let m = Mission::from_toml(DEMO_CANSAT_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut c = Cansat::new(9);
        let mut states = Vec::new();
        let (mut peak, mut sep_alt, mut received, mut last_count) = (0.0f32, 0.0f32, 0u32, 0u32);
        let mut times = Vec::new();
        loop {
            let p = c.next_packet();
            if p.t_us > (PERIOD_S - 1) * 1_000_000 {
                break;
            }
            assert_eq!(Some(p.payload.len()), m.payload_len(1));
            let f = |i: usize| f32::from_le_bytes(p.payload[i..i + 4].try_into().unwrap());
            let count = u32::from_le_bytes(p.payload[6..10].try_into().unwrap());
            assert!(count > last_count);
            last_count = count;
            received += 1;
            let state = p.payload[11];
            let alt = f(12);
            peak = peak.max(alt);
            if states.last() != Some(&state) {
                states.push(state);
                if state == PROBE_RELEASE {
                    sep_alt = alt;
                }
            }
            times.push((p.t_us, alt, state));
        }
        assert_eq!(states, vec![LAUNCH_PAD, ASCENT, APOGEE, DESCENT, PROBE_RELEASE, PAYLOAD_RELEASE, LANDED]);
        // Altitude comes back from pressure with the usual sea-level formula, zeroed on the pad:
        // a couple of percent high at the top, as teams see in flight.
        assert!((peak - 725.0).abs() < 25.0, "peak {peak} m");
        assert!((sep_alt / peak - 0.8).abs() < 0.04, "separated at {sep_alt} m of {peak}");
        assert_eq!(received + c.lost, last_count, "every packet counted is either received or lost");
        assert!(c.lost > 0 && c.lost < 15, "{} lost", c.lost);
        // The glide: 5 m/s on average from separation to the ground.
        let glide: Vec<_> = times.iter().filter(|x| x.2 == PROBE_RELEASE).collect();
        let (a, b) = (glide.first().unwrap(), glide.last().unwrap());
        let rate = (a.1 - b.1) / ((b.0 - a.0) as f32 / 1e6);
        assert!((rate - 5.0).abs() < 0.6, "glide {rate} m/s");
    }
}

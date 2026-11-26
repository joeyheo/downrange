//! International Standard Atmosphere, troposphere and lower stratosphere.

pub const G0: f64 = 9.80665;
const R_EARTH: f64 = 6_356_766.0;
const T0: f64 = 288.15;
const P0: f64 = 101_325.0;
const LAPSE: f64 = 0.0065;
const R_AIR: f64 = 287.052_87;
const H_TROPO: f64 = 11_000.0;

/// Air density in kg/m^3 at altitude `h_m` above mean sea level.
/// Valid from -500 m to 20 km. Clamped outside that range.
///
/// ISA is defined on geopotential altitude. This function is called with
/// geometric altitude and does not convert. The two differ by 0.16% at 10 km,
/// which changes density by about 0.2% there. Negligible next to a 10% Cd prior.
pub fn density(h_m: f64) -> f64 {
    let h = h_m.clamp(-500.0, 20_000.0);
    if h <= H_TROPO {
        let t = T0 - LAPSE * h;
        let p = P0 * (t / T0).powf(G0 / (LAPSE * R_AIR));
        p / (R_AIR * t)
    } else {
        let t11 = T0 - LAPSE * H_TROPO;
        let p11 = P0 * (t11 / T0).powf(G0 / (LAPSE * R_AIR));
        let p = p11 * (-G0 * (h - H_TROPO) / (R_AIR * t11)).exp();
        p / (R_AIR * t11)
    }
}

/// Gravitational acceleration magnitude at altitude, inverse-square.
pub fn gravity(h_m: f64) -> f64 {
    let r = R_EARTH / (R_EARTH + h_m);
    G0 * r * r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_isa_table() {
        // Reference values from the 1976 US Standard Atmosphere, tabulated by geopotential altitude.
        for (h, rho) in [(0.0, 1.2250), (1000.0, 1.1117), (5000.0, 0.7364), (11_000.0, 0.3639), (15_000.0, 0.1937)] {
            let got = density(h);
            assert!((got - rho).abs() / rho < 2e-3, "h={h}: got {got}, table {rho}");
        }
    }

    #[test]
    fn gravity_falls_with_altitude() {
        assert!((gravity(0.0) - G0).abs() < 1e-12);
        assert!((gravity(10_000.0) - 9.7759).abs() < 1e-3);
    }
}

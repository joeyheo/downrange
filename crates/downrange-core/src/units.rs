//! Engineering units Downrange knows the dimension of. Used to convert for display and to refuse a
//! binding that mixes dimensions (a pressure channel bound where a flow is expected).
//!
//! This is a short table, not a unit system. It does not parse compound units, and a unit it
//! does not know is not an error: it is reported as "not checked". UCUM would be the standard
//! to follow if this grows.

/// (unit, dimension name, size in the dimension's base unit). Temperature is handled apart.
const TABLE: [(&str, &str, f64); 45] = [
    ("m", "length", 1.0),
    ("km", "length", 1000.0),
    ("cm", "length", 0.01),
    ("mm", "length", 0.001),
    ("ft", "length", 0.3048),
    ("mi", "length", 1609.344),
    ("nmi", "length", 1852.0),
    ("m/s", "speed", 1.0),
    ("km/s", "speed", 1000.0),
    ("km/h", "speed", 1.0 / 3.6),
    ("ft/s", "speed", 0.3048),
    ("mph", "speed", 0.44704),
    ("kn", "speed", 1852.0 / 3600.0),
    ("m/s^2", "acceleration", 1.0),
    ("g", "acceleration", 9.80665),
    ("Pa", "pressure", 1.0),
    ("kPa", "pressure", 1e3),
    ("hPa", "pressure", 100.0),
    ("MPa", "pressure", 1e6),
    ("bar", "pressure", 1e5),
    ("psi", "pressure", 6_894.757_293_168),
    ("atm", "pressure", 101_325.0),
    ("rad", "angle", 1.0),
    ("deg", "angle", std::f64::consts::PI / 180.0),
    ("rad/s", "angular rate", 1.0),
    ("deg/s", "angular rate", std::f64::consts::PI / 180.0),
    ("rpm", "angular rate", std::f64::consts::PI / 30.0),
    ("N", "force", 1.0),
    ("kN", "force", 1e3),
    ("lbf", "force", 4.448_221_615_260_5),
    ("kg", "mass", 1.0),
    ("lb", "mass", 0.453_592_37),
    ("m^3/s", "volume flow", 1.0),
    ("L/s", "volume flow", 1e-3),
    ("L/min", "volume flow", 1e-3 / 60.0),
    ("gpm", "volume flow", 6.309_019_64e-5),
    ("V", "voltage", 1.0),
    ("mV", "voltage", 1e-3),
    ("A", "current", 1.0),
    ("mA", "current", 1e-3),
    ("W", "power", 1.0),
    ("kW", "power", 1e3),
    ("s", "time", 1.0),
    ("ms", "time", 1e-3),
    ("%", "fraction", 0.01),
];

fn is_temperature(u: &str) -> bool {
    matches!(u, "K" | "degC" | "C" | "degF" | "F")
}

/// The dimension of a unit, by name, or None if the unit is not in the table.
pub fn dimension(unit: &str) -> Option<&'static str> {
    if is_temperature(unit) {
        return Some("temperature");
    }
    TABLE.iter().find(|t| t.0 == unit).map(|t| t.1)
}

/// Some(true): same dimension. Some(false): different. None: one of them is not known.
pub fn compatible(a: &str, b: &str) -> Option<bool> {
    if a == b {
        return Some(true);
    }
    Some(dimension(a)? == dimension(b)?)
}

/// Convert a value between two units of the same dimension. None if the pair is not known.
pub fn convert(v: f64, from: &str, to: &str) -> Option<f64> {
    if from == to {
        return Some(v);
    }
    if is_temperature(from) && is_temperature(to) {
        let k = match from {
            "K" => v,
            "degC" | "C" => v + 273.15,
            _ => (v - 32.0) * 5.0 / 9.0 + 273.15,
        };
        return Some(match to {
            "K" => k,
            "degC" | "C" => k - 273.15,
            _ => (k - 273.15) * 9.0 / 5.0 + 32.0,
        });
    }
    let a = TABLE.iter().find(|t| t.0 == from)?;
    let b = TABLE.iter().find(|t| t.0 == to)?;
    (a.1 == b.1).then(|| v * a.2 / b.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_and_conversions() {
        assert_eq!(compatible("kPa", "psi"), Some(true));
        assert_eq!(compatible("kPa", "L/min"), Some(false));
        assert_eq!(compatible("kPa", "furlongs"), None);
        assert_eq!(compatible("counts", "counts"), Some(true), "an unknown unit still equals itself");
        assert!((convert(60.0, "L/min", "L/s").unwrap() - 1.0).abs() < 1e-12);
        assert!((convert(100.0, "degC", "degF").unwrap() - 212.0).abs() < 1e-9);
        assert_eq!(convert(1.0, "m", "kg"), None);
        // No unit appears twice with different meanings.
        for (i, t) in TABLE.iter().enumerate() {
            assert!(TABLE[..i].iter().all(|u| u.0 != t.0), "{}", t.0);
        }
    }
}

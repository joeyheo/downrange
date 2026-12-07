//! Geometry for the map, globe, trajectory and attitude views. Plain math, no drawing, so it is
//! under test. Everything here works offline: the only map data is a coastline built into the binary.

use std::sync::OnceLock;

pub type V3 = [f64; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// Rotate `v` by the unit quaternion `q` = (w, x, y, z). A quaternion that is not close to unit
/// length is normalised first. A zero or non-finite one gives None.
pub fn quat_rotate(q: [f64; 4], v: V3) -> Option<V3> {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if !n.is_finite() || n < 1e-9 {
        return None;
    }
    let (w, x, y, z) = (q[0] / n, q[1] / n, q[2] / n, q[3] / n);
    Some([
        (1.0 - 2.0 * (y * y + z * z)) * v[0] + 2.0 * (x * y - w * z) * v[1] + 2.0 * (x * z + w * y) * v[2],
        2.0 * (x * y + w * z) * v[0] + (1.0 - 2.0 * (x * x + z * z)) * v[1] + 2.0 * (y * z - w * x) * v[2],
        2.0 * (x * z - w * y) * v[0] + 2.0 * (y * z + w * x) * v[1] + (1.0 - 2.0 * (x * x + y * y)) * v[2],
    ])
}

/// The quaternion (w, x, y, z) of roll, pitch and yaw in degrees, aerospace Z-Y-X: the
/// inverse of `quat_to_euler_deg`.
pub fn euler_deg_to_quat(roll: f64, pitch: f64, yaw: f64) -> [f64; 4] {
    let (r, p, y) = (roll.to_radians() / 2.0, pitch.to_radians() / 2.0, yaw.to_radians() / 2.0);
    let (cr, sr, cp, sp, cy, sy) = (r.cos(), r.sin(), p.cos(), p.sin(), y.cos(), y.sin());
    [
        cr * cp * cy + sr * sp * sy,
        sr * cp * cy - cr * sp * sy,
        cr * sp * cy + sr * cp * sy,
        cr * cp * sy - sr * sp * cy,
    ]
}

/// Roll, pitch, yaw in degrees (aerospace Z-Y-X) from a quaternion (w, x, y, z).
pub fn quat_to_euler_deg(q: [f64; 4]) -> Option<[f64; 3]> {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if !n.is_finite() || n < 1e-9 {
        return None;
    }
    let (w, x, y, z) = (q[0] / n, q[1] / n, q[2] / n, q[3] / n);
    let roll = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
    let pitch = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
    let yaw = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
    Some([roll.to_degrees(), pitch.to_degrees(), yaw.to_degrees()])
}

pub const EARTH_RADIUS_KM: f64 = 6378.137;

/// Latitude and longitude in degrees and height in km to Earth-fixed x, y, z in km, on a sphere.
pub fn lla_to_ecef_km(lat_deg: f64, lon_deg: f64, alt_km: f64) -> V3 {
    let (lat, lon) = (lat_deg.to_radians(), lon_deg.to_radians());
    let r = EARTH_RADIUS_KM + alt_km;
    [r * lat.cos() * lon.cos(), r * lat.cos() * lon.sin(), r * lat.sin()]
}

/// East, north, up in metres of a point relative to an origin, both as latitude, longitude in
/// degrees and height in metres. Flat-Earth approximation, good to a few tens of kilometres.
pub fn enu_m(origin: [f64; 3], p: [f64; 3]) -> V3 {
    let m_per_deg = 111_320.0;
    [
        (p[1] - origin[1]) * m_per_deg * origin[0].to_radians().cos(),
        (p[0] - origin[0]) * m_per_deg,
        p[2] - origin[2],
    ]
}

/// An orbiting camera looking at the origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Rotation about the vertical axis, radians.
    pub yaw: f64,
    /// Elevation above the horizontal plane, radians. Kept inside +-89 degrees.
    pub pitch: f64,
    /// Distance from the origin, in the same units as the scene.
    pub dist: f64,
}

impl Camera {
    pub fn new(yaw_deg: f64, pitch_deg: f64, dist: f64) -> Self {
        Camera {
            yaw: yaw_deg.to_radians(),
            pitch: pitch_deg.to_radians(),
            dist,
        }
    }

    pub fn orbit(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * 0.01;
        self.pitch = (self.pitch + dy * 0.01).clamp(-1.553, 1.553);
    }

    pub fn zoom(&mut self, factor: f64, min: f64, max: f64) {
        self.dist = (self.dist * factor).clamp(min, max);
    }

    /// Scene point (z up) to camera space: x right, y up, z = distance in front of the camera.
    pub fn view(&self, p: V3) -> V3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        // Rotate the scene by -yaw about z, then tilt by pitch.
        let x = p[0] * cy + p[1] * sy;
        let y = -p[0] * sy + p[1] * cy;
        let z = p[2];
        // Camera sits on the -y side, raised by pitch, looking at the origin.
        let depth = y * cp - z * sp + self.dist;
        let up = y * sp + z * cp;
        [x, up, depth]
    }

    /// The direction the camera looks along, in scene axes. A surface whose normal has a
    /// negative dot product with this faces the camera.
    pub fn forward(&self) -> V3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [-sy * cp, cy * cp, -sp]
    }

    /// Perspective projection into a square of half-size 1. None if the point is behind the camera.
    pub fn project(&self, p: V3) -> Option<(f64, f64, f64)> {
        let v = self.view(p);
        if v[2] <= self.dist * 0.02 {
            return None;
        }
        // 40 degree half field of view.
        let f = 1.0 / (40.0f64).to_radians().tan();
        Some((v[0] * f / v[2], v[1] * f / v[2], v[2]))
    }
}

/// The built-in coastline: Natural Earth 1:110m, public domain. Each line is (lon, lat) in degrees.
pub fn coastline() -> &'static [Vec<(f32, f32)>] {
    static COAST: OnceLock<Vec<Vec<(f32, f32)>>> = OnceLock::new();
    COAST.get_or_init(|| {
        let b: &[u8] = include_bytes!("../assets/coast110.bin");
        let mut out = Vec::new();
        let mut i = 0;
        while i + 2 <= b.len() {
            let n = u16::from_le_bytes([b[i], b[i + 1]]) as usize;
            i += 2;
            if i + n * 4 > b.len() {
                break;
            }
            let mut line = Vec::with_capacity(n);
            for k in 0..n {
                let o = i + k * 4;
                let lon = i16::from_le_bytes([b[o], b[o + 1]]) as f32 / 100.0;
                let lat = i16::from_le_bytes([b[o + 2], b[o + 3]]) as f32 / 100.0;
                line.push((lon, lat));
            }
            i += n * 4;
            out.push(line);
        }
        out
    })
}

/// A latitude/longitude window for the flat map, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    pub lon0: f64,
    pub lon1: f64,
    pub lat0: f64,
    pub lat1: f64,
}

impl MapView {
    pub const WORLD: MapView = MapView {
        lon0: -180.0,
        lon1: 180.0,
        lat0: -90.0,
        lat1: 90.0,
    };

    /// A window that holds every (lat, lon) point with a margin, at the aspect ratio
    /// `width / height` of the drawing area. A track that spans most of the globe gets the world.
    pub fn fit(points: impl Iterator<Item = (f64, f64)>, aspect: f64) -> MapView {
        let (mut lat0, mut lat1, mut lon0, mut lon1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        let mut any = false;
        for (lat, lon) in points.filter(|(a, b)| a.is_finite() && b.is_finite()) {
            any = true;
            lat0 = lat0.min(lat);
            lat1 = lat1.max(lat);
            lon0 = lon0.min(lon);
            lon1 = lon1.max(lon);
        }
        if !any || lon1 - lon0 > 120.0 || lat1 - lat0 > 60.0 {
            return MapView::WORLD;
        }
        let mid_lat = (lat0 + lat1) / 2.0;
        // A degree of longitude is shorter than a degree of latitude away from the equator.
        let squash = mid_lat.to_radians().cos().max(0.05);
        let mut h = ((lat1 - lat0) * 1.4).max(0.002);
        let mut w = ((lon1 - lon0) * 1.4).max(0.002 / squash);
        if w * squash / h > aspect {
            h = w * squash / aspect;
        } else {
            w = h * aspect / squash;
        }
        let (h, w) = (h.min(180.0), w.min(360.0));
        let mid_lon = (lon0 + lon1) / 2.0;
        MapView {
            lon0: mid_lon - w / 2.0,
            lon1: mid_lon + w / 2.0,
            lat0: (mid_lat - h / 2.0).max(-90.0),
            lat1: (mid_lat + h / 2.0).min(90.0),
        }
    }

    /// (lat, lon) to a position in 0..1 across and down the drawing area.
    pub fn to_unit(&self, lat: f64, lon: f64) -> (f64, f64) {
        ((lon - self.lon0) / (self.lon1 - self.lon0), (self.lat1 - lat) / (self.lat1 - self.lat0))
    }

    /// Width of the window in kilometres at its middle latitude.
    pub fn width_km(&self) -> f64 {
        (self.lon1 - self.lon0) * 111.32 * ((self.lat0 + self.lat1) / 2.0).to_radians().cos()
    }
}

/// A round number of kilometres or metres for a scale bar about a quarter of `width_km` wide.
pub fn scale_bar(width_km: f64) -> (f64, String) {
    let target = (width_km / 4.0).max(1e-6);
    let mag = 10f64.powf(target.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].iter().map(|k| k * mag).rfind(|v| *v <= target).unwrap_or(mag);
    let label = if step >= 1.0 {
        format!("{step:.0} km")
    } else {
        format!("{:.0} m", step * 1000.0)
    };
    (step, label)
}

#[cfg(test)]
mod tests {
    #[test]
    fn euler_angles_and_quaternions_go_both_ways() {
        for (r, p, y) in [(10.0, 20.0, 30.0), (-170.0, 45.0, 90.0), (0.0, -80.0, -120.0)] {
            let e = super::quat_to_euler_deg(super::euler_deg_to_quat(r, p, y)).unwrap();
            assert!((e[0] - r).abs() < 1e-9 && (e[1] - p).abs() < 1e-9 && (e[2] - y).abs() < 1e-9, "{e:?}");
        }
    }

    use super::*;

    fn close(a: V3, b: V3) -> bool {
        norm(sub(a, b)) < 1e-9
    }

    #[test]
    fn quaternion_rotation_and_euler_angles() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        // 90 degrees about z takes x to y.
        assert!(close(quat_rotate([h, 0.0, 0.0, h], [1.0, 0.0, 0.0]).unwrap(), [0.0, 1.0, 0.0]));
        // 90 degrees about x takes y to z.
        assert!(close(quat_rotate([h, h, 0.0, 0.0], [0.0, 1.0, 0.0]).unwrap(), [0.0, 0.0, 1.0]));
        // Not normalised: same rotation.
        assert!(close(quat_rotate([2.0, 0.0, 0.0, 2.0], [1.0, 0.0, 0.0]).unwrap(), [0.0, 1.0, 0.0]));
        assert_eq!(quat_rotate([0.0; 4], [1.0, 0.0, 0.0]), None);
        assert_eq!(quat_rotate([f64::NAN, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), None);
        let e = quat_to_euler_deg([h, 0.0, 0.0, h]).unwrap();
        assert!(e[0].abs() < 1e-9 && e[1].abs() < 1e-9 && (e[2] - 90.0).abs() < 1e-9);
        let e = quat_to_euler_deg([(15f64).to_radians().cos(), (15f64).to_radians().sin(), 0.0, 0.0]).unwrap();
        assert!((e[0] - 30.0).abs() < 1e-9);
        assert_eq!(quat_to_euler_deg([0.0; 4]), None);
    }

    #[test]
    fn positions_on_the_sphere_and_local_offsets() {
        assert!(close(lla_to_ecef_km(0.0, 0.0, 0.0), [EARTH_RADIUS_KM, 0.0, 0.0]));
        assert!(norm(sub(lla_to_ecef_km(0.0, 90.0, 0.0), [0.0, EARTH_RADIUS_KM, 0.0])) < 1e-6);
        assert!(norm(sub(lla_to_ecef_km(90.0, 0.0, 500.0), [0.0, 0.0, EARTH_RADIUS_KM + 500.0])) < 1e-6);
        let e = enu_m([42.0, -71.0, 10.0], [42.001, -71.0, 110.0]);
        assert!(e[0].abs() < 1e-6 && (e[1] - 111.32).abs() < 1e-6 && (e[2] - 100.0).abs() < 1e-9);
        let e = enu_m([60.0, 0.0, 0.0], [60.0, 0.001, 0.0]);
        assert!((e[0] - 55.66).abs() < 0.01, "a degree of longitude is half as long at 60 north: {}", e[0]);
    }

    #[test]
    fn camera_projection() {
        let c = Camera::new(0.0, 0.0, 10.0);
        // Looking along +y from -y: +x is right, +z is up, the origin is in the centre.
        let (x, y, d) = c.project([0.0, 0.0, 0.0]).unwrap();
        assert!(x.abs() < 1e-12 && y.abs() < 1e-12 && (d - 10.0).abs() < 1e-12);
        assert!(c.project([1.0, 0.0, 0.0]).unwrap().0 > 0.0);
        assert!(c.project([0.0, 0.0, 1.0]).unwrap().1 > 0.0);
        // Nearer things look bigger.
        let near = c.project([1.0, -5.0, 0.0]).unwrap().0;
        let far = c.project([1.0, 5.0, 0.0]).unwrap().0;
        assert!(near > far);
        // Behind the camera is not drawn.
        assert_eq!(c.project([0.0, -11.0, 0.0]), None);
        // From above, +y is up on screen.
        let top = Camera::new(0.0, 89.0, 10.0);
        assert!(top.project([0.0, 1.0, 0.0]).unwrap().1 > 0.0);
        let mut c2 = c;
        c2.orbit(0.0, 1e6);
        assert!(c2.pitch < 1.56, "pitch stops short of straight down");
        c2.zoom(1e-9, 2.0, 50.0);
        assert_eq!(c2.dist, 2.0);
    }

    #[test]
    fn the_built_in_coastline_loads_and_is_on_the_globe() {
        let c = coastline();
        assert_eq!(c.len(), 134);
        assert_eq!(c.iter().map(Vec::len).sum::<usize>(), 5127);
        assert!(c.iter().flatten().all(|(lon, lat)| lon.abs() <= 180.0 && lat.abs() <= 90.0));
        // Some coast near Boston and some near Busan.
        let near = |lon: f32, lat: f32| c.iter().flatten().any(|(a, b)| (a - lon).abs() < 2.0 && (b - lat).abs() < 2.0);
        assert!(near(-71.0, 42.3) && near(129.0, 35.1));
    }

    #[test]
    fn map_window_fits_a_small_track_and_falls_back_to_the_world() {
        // A 300 m launch-site track: the window is a few hundred metres wide, not zero.
        let v = MapView::fit([(42.2930, -71.2640), (42.2932, -71.2600)].into_iter(), 1.5);
        assert!(v.lon0 < -71.2640 && v.lon1 > -71.2600 && v.lat0 < 42.2930 && v.lat1 > 42.2932);
        assert!((0.2..2.0).contains(&v.width_km()), "{}", v.width_km());
        let (x, y) = v.to_unit(42.2931, -71.2620);
        assert!((0.3..0.7).contains(&x) && (0.3..0.7).contains(&y));
        // The drawing area's aspect ratio is respected in kilometres.
        let h_km = (v.lat1 - v.lat0) * 111.32;
        assert!((v.width_km() / h_km - 1.5).abs() < 0.01);
        // An orbit covers the globe.
        assert_eq!(MapView::fit([(51.0, -170.0), (-51.0, 170.0)].into_iter(), 2.0), MapView::WORLD);
        assert_eq!(MapView::fit(std::iter::empty(), 2.0), MapView::WORLD);
        assert_eq!(MapView::fit([(f64::NAN, 0.0)].into_iter(), 2.0), MapView::WORLD);
        assert_eq!(MapView::WORLD.to_unit(90.0, -180.0), (0.0, 0.0));
        assert_eq!(MapView::WORLD.to_unit(-90.0, 180.0), (1.0, 1.0));
    }

    #[test]
    fn scale_bars_are_round_numbers() {
        assert_eq!(scale_bar(40_000.0).1, "10000 km");
        assert_eq!(scale_bar(100.0).1, "20 km");
        assert_eq!(scale_bar(1.0).1, "200 m");
        assert_eq!(scale_bar(0.3).1, "50 m");
    }
}

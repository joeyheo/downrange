//! Web Mercator tiles: the usual 256-pixel XYZ scheme, x east and y south from the top left.

use std::collections::BTreeSet;

/// One tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

/// Latitude limit of Web Mercator.
pub const MAX_LAT: f64 = 85.051_128_78;

/// Fractional tile position of a point at zoom `z`.
pub fn tile_xy(lat: f64, lon: f64, z: u8) -> (f64, f64) {
    let n = 2f64.powi(z as i32);
    let lat = lat.clamp(-MAX_LAT, MAX_LAT).to_radians();
    let x = (lon + 180.0) / 360.0 * n;
    let y = (1.0 - lat.tan().asinh() / std::f64::consts::PI) / 2.0 * n;
    (x, y)
}

/// The point at fractional tile position `x`, `y` at zoom `z`: (lat, lon).
pub fn tile_lat_lon(x: f64, y: f64, z: u8) -> (f64, f64) {
    let n = 2f64.powi(z as i32);
    let lon = x / n * 360.0 - 180.0;
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n)).sinh().atan().to_degrees();
    (lat, lon)
}

/// Ground metres per pixel of a 256-pixel tile at `lat` and zoom `z`.
pub fn metres_per_pixel(lat: f64, z: u8) -> f64 {
    156_543.033_92 * lat.to_radians().cos() / 2f64.powi(z as i32)
}

/// A box in degrees: west, south, east, north.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl Bounds {
    /// The box `radius_km` either side of a point.
    pub fn around(lat: f64, lon: f64, radius_km: f64) -> Bounds {
        let dlat = radius_km / 111.32;
        let dlon = radius_km / (111.32 * lat.to_radians().cos().max(0.01));
        Bounds {
            west: lon - dlon,
            south: lat - dlat,
            east: lon + dlon,
            north: lat + dlat,
        }
    }

    /// The smallest box holding every point, with `margin_m` round it.
    pub fn of(points: &[(f64, f64)], margin_m: f64) -> Option<Bounds> {
        let first = points.first()?;
        let mut b = Bounds {
            west: first.1,
            south: first.0,
            east: first.1,
            north: first.0,
        };
        for &(lat, lon) in points {
            b.west = b.west.min(lon);
            b.east = b.east.max(lon);
            b.south = b.south.min(lat);
            b.north = b.north.max(lat);
        }
        let dlat = margin_m / 111_320.0;
        let dlon = margin_m / (111_320.0 * ((b.south + b.north) / 2.0).to_radians().cos().max(0.01));
        Some(Bounds {
            west: b.west - dlon,
            south: b.south - dlat,
            east: b.east + dlon,
            north: b.north + dlat,
        })
    }

    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        (self.south..=self.north).contains(&lat) && (self.west..=self.east).contains(&lon)
    }

    pub fn centre(&self) -> (f64, f64) {
        ((self.south + self.north) / 2.0, (self.west + self.east) / 2.0)
    }
}

/// Every tile that touches `b` at each zoom from `z0` to `z1`, inclusive.
pub fn tiles_in(b: &Bounds, z0: u8, z1: u8) -> Vec<Tile> {
    let mut out = Vec::new();
    for z in z0..=z1 {
        let n = 1u32 << z;
        let (xa, ya) = tile_xy(b.north, b.west, z);
        let (xb, yb) = tile_xy(b.south, b.east, z);
        let (x0, x1) = (xa.floor().max(0.0) as u32, (xb.floor() as u32).min(n - 1));
        let (y0, y1) = (ya.floor().max(0.0) as u32, (yb.floor() as u32).min(n - 1));
        for x in x0..=x1 {
            for y in y0..=y1 {
                out.push(Tile { z, x, y });
            }
        }
    }
    out
}

/// The tiles within `buffer_m` of a path, at each zoom from `z0` to `z1`. A route 600 km long
/// and 2 km either side needs a few percent of the tiles its bounding box would.
pub fn tiles_along(path: &[(f64, f64)], buffer_m: f64, z0: u8, z1: u8) -> Vec<Tile> {
    let mut set = BTreeSet::new();
    for z in z0..=z1 {
        let n = 1u32 << z;
        // Step along the path no further than half a tile, marking the tiles round each step.
        let lat0 = path.first().map(|p| p.0).unwrap_or(0.0);
        let tile_m = metres_per_pixel(lat0, z) * 256.0;
        let reach = (buffer_m / tile_m).ceil() as i64;
        let mut mark = |lat: f64, lon: f64| {
            let (x, y) = tile_xy(lat, lon, z);
            let (x, y) = (x.floor() as i64, y.floor() as i64);
            for dx in -reach..=reach {
                for dy in -reach..=reach {
                    let (tx, ty) = (x + dx, y + dy);
                    if tx >= 0 && ty >= 0 && (tx as u64) < n as u64 && (ty as u64) < n as u64 {
                        set.insert(Tile {
                            z,
                            x: tx as u32,
                            y: ty as u32,
                        });
                    }
                }
            }
        };
        for w in path.windows(2).chain(std::iter::once(&path[path.len().saturating_sub(1)..])) {
            let (a, b) = (w[0], *w.last().unwrap_or(&w[0]));
            let d = metres(a, b);
            let steps = ((d / (tile_m / 2.0)).ceil() as usize).max(1);
            for k in 0..=steps {
                let t = k as f64 / steps as f64;
                mark(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
        }
    }
    set.into_iter().collect()
}

/// Great-circle distance in metres between two (lat, lon) points.
pub fn metres(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la1, la2) = (a.0.to_radians(), b.0.to_radians());
    let dla = la2 - la1;
    let dlo = (b.1 - a.1).to_radians();
    let h = (dla / 2.0).sin().powi(2) + la1.cos() * la2.cos() * (dlo / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().asin()
}

/// PMTiles tile id: all the tiles of lower zooms, then the Hilbert-curve index within the zoom.
pub fn tile_id(t: Tile) -> u64 {
    let mut acc = 0u64;
    for z in 0..t.z {
        acc += 1u64 << (2 * z as u64);
    }
    let n = 1u64 << t.z;
    let (mut x, mut y) = (t.x as u64, t.y as u64);
    let mut d = 0u64;
    let mut s = n / 2;
    while s > 0 {
        let rx = u64::from(x & s > 0);
        let ry = u64::from(y & s > 0);
        d += s * s * ((3 * rx) ^ ry);
        // Only the bits below `s` matter from here on.
        x &= s - 1;
        y &= s - 1;
        if ry == 0 {
            if rx == 1 {
                x = s - 1 - x;
                y = s - 1 - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        s /= 2;
    }
    acc + d
}

/// The tile a PMTiles tile id stands for.
pub fn tile_of(id: u64) -> Option<Tile> {
    let mut acc = 0u64;
    for z in 0u8..32 {
        let count = 1u64 << (2 * z as u64);
        if id < acc + count {
            let mut d = id - acc;
            let n = 1u64 << z;
            let (mut x, mut y) = (0u64, 0u64);
            let mut s = 1u64;
            while s < n {
                let rx = 1 & (d / 2);
                let ry = 1 & (d ^ rx);
                if ry == 0 {
                    if rx == 1 {
                        x = s - 1 - x;
                        y = s - 1 - y;
                    }
                    std::mem::swap(&mut x, &mut y);
                }
                x += s * rx;
                y += s * ry;
                d /= 4;
                s *= 2;
            }
            return Some(Tile { z, x: x as u32, y: y as u32 });
        }
        acc += count;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_ids_match_the_pmtiles_reference_values() {
        // Values from the PMTiles specification's test suite.
        assert_eq!(tile_id(Tile { z: 0, x: 0, y: 0 }), 0);
        assert_eq!(tile_id(Tile { z: 1, x: 0, y: 0 }), 1);
        assert_eq!(tile_id(Tile { z: 1, x: 0, y: 1 }), 2);
        assert_eq!(tile_id(Tile { z: 1, x: 1, y: 1 }), 3);
        assert_eq!(tile_id(Tile { z: 1, x: 1, y: 0 }), 4);
        assert_eq!(tile_id(Tile { z: 2, x: 0, y: 0 }), 5);
        assert_eq!(tile_id(Tile { z: 12, x: 3423, y: 1763 }), 19078479);
    }

    #[test]
    fn tile_ids_go_round_the_curve_and_back() {
        for z in 0..9u8 {
            let n = 1u32 << z;
            let mut seen = std::collections::HashSet::new();
            for x in 0..n {
                for y in 0..n {
                    let t = Tile { z, x, y };
                    let id = tile_id(t);
                    assert_eq!(tile_of(id), Some(t), "{t:?}");
                    assert!(seen.insert(id));
                }
            }
        }
        let t = Tile { z: 16, x: 17431, y: 24310 };
        assert_eq!(tile_of(tile_id(t)), Some(t));
    }

    #[test]
    fn a_point_lands_in_the_tile_the_maths_says() {
        // The Formula SAE site's tile at zoom 16, from the USGS server's own index.
        let (x, y) = tile_xy(42.0700, -84.2440, 16);
        assert_eq!((x as u32, y as u32), (17431, 24310));
        let (lat, lon) = tile_lat_lon(x, y, 16);
        assert!((lat - 42.07).abs() < 1e-9 && (lon + 84.244).abs() < 1e-9);
    }

    #[test]
    fn a_corridor_needs_far_fewer_tiles_than_its_box() {
        // 600 km due west along 39 N, 2 km either side, zooms 8 to 12.
        let path: Vec<(f64, f64)> = (0..=60).map(|k| (39.0, -96.0 - k as f64 * 0.115)).collect();
        let along = tiles_along(&path, 2000.0, 8, 12).len();
        let boxed = tiles_in(&Bounds::around(39.0, -99.45, 320.0), 8, 12).len();
        assert!(along * 5 < boxed, "{along} along, {boxed} in the box");
        // Every tile under the path itself is there.
        for &(lat, lon) in &path {
            let (x, y) = tile_xy(lat, lon, 12);
            assert!(tiles_along(&path, 2000.0, 12, 12).contains(&Tile {
                z: 12,
                x: x as u32,
                y: y as u32
            }));
        }
    }
}

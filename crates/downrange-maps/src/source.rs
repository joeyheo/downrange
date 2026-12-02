//! Imagery a map can draw from: a PMTiles pack, or a folder of `z/x/y` tiles such as QGIS,
//! gdal2tiles or `scripts/fetch-tiles.py` write. Both read the same way.
//!
//! In a browser there is no disk: only packs, already in memory, are opened, and the folder
//! code goes unused there.
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]

use std::path::{Path, PathBuf};

use crate::pmtiles::{About, Pack};
use crate::tile::{Bounds, Tile};

/// What `source.toml` beside a tile folder says. Every field may be missing.
#[derive(Debug, Clone, Default, serde::Deserialize)]
struct FolderToml {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    credit: Option<String>,
    #[serde(default)]
    licence: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    zoom: Option<[u8; 2]>,
    #[serde(default)]
    centre: Option<[f64; 2]>,
    #[serde(default)]
    radius_km: Option<f64>,
    /// "xyz" (y down from the north, the default) or "tms" (y up from the south).
    #[serde(default)]
    scheme: Option<String>,
}

enum Store {
    Pack(Box<Pack>),
    Folder { dir: PathBuf, tms: bool },
}

/// One set of imagery, open for reading.
pub struct Imagery {
    pub name: String,
    /// The credit to draw on the map. Empty when the source gave none.
    pub credit: String,
    pub licence: String,
    pub source: String,
    pub min_zoom: u8,
    pub max_zoom: u8,
    /// Where it has tiles, when that is known.
    pub bounds: Option<Bounds>,
    store: Store,
}

impl Imagery {
    /// A pack already in memory (the browser fetches whole packs).
    pub fn from_pack_bytes(name: &str, bytes: Vec<u8>) -> Result<Imagery, String> {
        Ok(Imagery::from_pack(name, Pack::open(Box::new(bytes))?))
    }

    fn from_pack(name: &str, pack: Pack) -> Imagery {
        let h = &pack.header;
        let [w, s, e, n] = h.bounds;
        let bounds = (e > w && n > s).then_some(Bounds {
            west: w,
            south: s,
            east: e,
            north: n,
        });
        let about: About = pack.about.clone();
        Imagery {
            name: if about.name.is_empty() { name.to_string() } else { about.name.clone() },
            credit: about.attribution.clone(),
            licence: about.licence.clone(),
            source: about.source.clone(),
            min_zoom: h.min_zoom,
            max_zoom: h.max_zoom,
            bounds,
            store: Store::Pack(Box::new(pack)),
        }
    }

    /// A `.pmtiles` file or a tile folder.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &Path) -> Result<Imagery, String> {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_file() {
            return Ok(Imagery::from_pack(&stem, Pack::open_file(path)?));
        }
        if !path.is_dir() {
            return Err(format!("{}: no such file or folder", path.display()));
        }
        let meta: FolderToml = std::fs::read_to_string(path.join("source.toml"))
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
        // Zooms from the folder names when source.toml doesn't say.
        let mut zooms: Vec<u8> = std::fs::read_dir(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u8>().ok())
            .collect();
        zooms.sort_unstable();
        let [min_zoom, max_zoom] = meta.zoom.unwrap_or([*zooms.first().unwrap_or(&0), *zooms.last().unwrap_or(&0)]);
        if zooms.is_empty() {
            return Err(format!("{}: no zoom folders (0, 1, 2 ...) in it", path.display()));
        }
        let tms = meta.scheme.as_deref() == Some("tms");
        let bounds = match (meta.centre, meta.radius_km) {
            (Some([lat, lon]), Some(r)) => Some(Bounds::around(lat, lon, r)),
            _ => folder_bounds(path, max_zoom, tms),
        };
        Ok(Imagery {
            name: meta.name.unwrap_or(stem),
            credit: meta.credit.unwrap_or_default(),
            licence: meta.licence.unwrap_or_default(),
            source: meta.url.unwrap_or_default(),
            min_zoom,
            max_zoom,
            bounds,
            store: Store::Folder {
                dir: path.to_path_buf(),
                tms,
            },
        })
    }

    /// The bytes of one tile, if there is one.
    pub fn get(&self, t: Tile) -> Option<Vec<u8>> {
        match &self.store {
            Store::Pack(p) => p.get(t).ok().flatten(),
            Store::Folder { dir, tms } => {
                let y = if *tms { (1u32 << t.z) - 1 - t.y } else { t.y };
                let base = dir.join(t.z.to_string()).join(t.x.to_string());
                ["jpg", "jpeg", "png", "webp"]
                    .iter()
                    .find_map(|ext| std::fs::read(base.join(format!("{y}.{ext}"))).ok())
            }
        }
    }

    /// Whether it has tiles round this point.
    pub fn covers(&self, lat: f64, lon: f64) -> bool {
        self.bounds.is_none_or(|b| b.contains(lat, lon))
    }

    /// Ground metres per pixel of its sharpest tiles, at `lat`.
    pub fn sharpest_m(&self, lat: f64) -> f64 {
        crate::tile::metres_per_pixel(lat, self.max_zoom)
    }

    /// Every tile it holds, for repacking a folder. Packs answer from their directory instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn folder_tiles(&self) -> Vec<(Tile, PathBuf)> {
        let Store::Folder { dir, tms } = &self.store else { return Vec::new() };
        let mut out = Vec::new();
        let num = |e: &std::fs::DirEntry| e.file_name().to_str().and_then(|s| s.split('.').next()?.parse::<u32>().ok());
        for z in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Some(z_n) = num(&z).and_then(|v| u8::try_from(v).ok()) else {
                continue;
            };
            for x in std::fs::read_dir(z.path()).into_iter().flatten().flatten() {
                let Some(x_n) = num(&x) else { continue };
                for y in std::fs::read_dir(x.path()).into_iter().flatten().flatten() {
                    let Some(y_n) = num(&y) else { continue };
                    let y_n = if *tms { (1u32 << z_n) - 1 - y_n } else { y_n };
                    out.push((Tile { z: z_n, x: x_n, y: y_n }, y.path()));
                }
            }
        }
        out.sort();
        out
    }
}

/// Bounds of the tiles in the highest zoom folder.
#[cfg(not(target_arch = "wasm32"))]
fn folder_bounds(dir: &Path, z: u8, tms: bool) -> Option<Bounds> {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for x in std::fs::read_dir(dir.join(z.to_string())).ok()?.flatten() {
        let Some(xv) = x.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        for y in std::fs::read_dir(x.path()).ok()?.flatten() {
            if let Some(yv) = y.file_name().to_str().and_then(|s| s.split('.').next()?.parse::<u32>().ok()) {
                xs.push(xv);
                ys.push(if tms { (1u32 << z) - 1 - yv } else { yv });
            }
        }
    }
    let (x0, x1) = (*xs.iter().min()?, *xs.iter().max()? + 1);
    let (y0, y1) = (*ys.iter().min()?, *ys.iter().max()? + 1);
    let (north, west) = crate::tile::tile_lat_lon(x0 as f64, y0 as f64, z);
    let (south, east) = crate::tile::tile_lat_lon(x1 as f64, y1 as f64, z);
    Some(Bounds { west, south, east, north })
}

/// The imagery in a library folder: every `.pmtiles` file and every tile folder in it.
#[cfg(not(target_arch = "wasm32"))]
pub fn library(dir: &Path) -> Vec<(PathBuf, Result<Imagery, String>)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.starts_with('.') || name.ends_with(".part") {
            continue;
        }
        let is_pack = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pmtiles"));
        if is_pack || p.is_dir() {
            out.push((p.clone(), Imagery::open(&p)));
        }
    }
    out
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_folder_and_the_pack_made_from_it_read_alike() {
        let dir = std::env::temp_dir().join(format!("downrange-maps-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tiles = crate::tile::tiles_in(&Bounds::around(38.5, -121.8, 1.0), 13, 15);
        for t in &tiles {
            let p = dir.join(t.z.to_string()).join(t.x.to_string());
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join(format!("{}.jpg", t.y)), [0xFF, 0xD8, 0xFF, t.z, t.x as u8, t.y as u8]).unwrap();
        }
        std::fs::write(dir.join("source.toml"), "credit = \"Imagery: test\"\n").unwrap();
        let folder = Imagery::open(&dir).unwrap();
        assert_eq!((folder.min_zoom, folder.max_zoom, folder.credit.as_str()), (13, 15, "Imagery: test"));
        assert!(folder.covers(38.5, -121.8) && !folder.covers(40.0, -121.8));
        let all: Vec<(Tile, Vec<u8>)> = folder.folder_tiles().into_iter().map(|(t, p)| (t, std::fs::read(p).unwrap())).collect();
        assert_eq!(all.len(), tiles.len());
        let about = crate::pmtiles::About {
            attribution: folder.credit.clone(),
            ..Default::default()
        };
        let pack_path = dir.with_extension("pmtiles");
        std::fs::write(&pack_path, crate::pmtiles::write(&all, &about).unwrap()).unwrap();
        let pack = Imagery::open(&pack_path).unwrap();
        for t in &tiles {
            assert_eq!(pack.get(*t), folder.get(*t), "{t:?}");
        }
        assert_eq!(pack.credit, "Imagery: test");
        // The library lists both.
        let parent = std::env::temp_dir().join(format!("downrange-maps-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&parent).unwrap();
        std::fs::copy(&pack_path, parent.join("site.pmtiles")).unwrap();
        std::fs::write(parent.join("notes.txt"), "not imagery").unwrap();
        let lib = library(&parent);
        assert_eq!(lib.len(), 1);
        assert!(lib[0].1.is_ok());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&pack_path);
        let _ = std::fs::remove_dir_all(&parent);
    }
}

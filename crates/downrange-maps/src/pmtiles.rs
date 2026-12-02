//! PMTiles version 3: a whole tile set in one file, readable from the start without an index
//! server. Specification: github.com/protomaps/PMTiles/blob/main/spec/v3/spec.md
//!
//! Layout: a 127-byte header, the root directory, JSON metadata, leaf directories, tile data.
//! A directory lists tile ids (Hilbert order) with where their bytes are; identical tiles are
//! stored once and a run of identical neighbours is one entry.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Mutex;

use crate::tile::{tile_id, Tile};

pub const HEADER_LEN: usize = 127;
/// The header and root directory must fit in the first 16 KiB.
const ROOT_LIMIT: usize = 16_384 - HEADER_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileType {
    Unknown = 0,
    Mvt = 1,
    Png = 2,
    Jpeg = 3,
    Webp = 4,
    Avif = 5,
}

impl TileType {
    fn from_u8(v: u8) -> TileType {
        match v {
            1 => TileType::Mvt,
            2 => TileType::Png,
            3 => TileType::Jpeg,
            4 => TileType::Webp,
            5 => TileType::Avif,
            _ => TileType::Unknown,
        }
    }

    /// What the bytes of one tile are, from their first bytes.
    pub fn sniff(b: &[u8]) -> TileType {
        if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
            TileType::Jpeg
        } else if b.starts_with(&[0x89, b'P', b'N', b'G']) {
            TileType::Png
        } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
            TileType::Webp
        } else {
            TileType::Unknown
        }
    }
}

/// Compression codes in the header.
const NONE: u8 = 1;
const GZIP: u8 = 2;

/// The header, decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub root_offset: u64,
    pub root_length: u64,
    pub metadata_offset: u64,
    pub metadata_length: u64,
    pub leaf_offset: u64,
    pub leaf_length: u64,
    pub data_offset: u64,
    pub data_length: u64,
    pub addressed_tiles: u64,
    pub tile_entries: u64,
    pub tile_contents: u64,
    pub clustered: bool,
    pub internal_compression: u8,
    pub tile_compression: u8,
    pub tile_type: TileType,
    pub min_zoom: u8,
    pub max_zoom: u8,
    /// West, south, east, north, degrees.
    pub bounds: [f64; 4],
    pub centre_zoom: u8,
    /// Longitude, latitude, degrees.
    pub centre: [f64; 2],
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or([0; 8]))
}

fn e7_at(b: &[u8], at: usize) -> f64 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap_or([0; 4])) as f64 / 1e7
}

impl Header {
    pub fn parse(b: &[u8]) -> Result<Header, String> {
        if b.len() < HEADER_LEN || &b[0..7] != b"PMTiles" {
            return Err("not a PMTiles file".into());
        }
        if b[7] != 3 {
            return Err(format!("PMTiles version {} (only version 3 is read)", b[7]));
        }
        Ok(Header {
            root_offset: u64_at(b, 8),
            root_length: u64_at(b, 16),
            metadata_offset: u64_at(b, 24),
            metadata_length: u64_at(b, 32),
            leaf_offset: u64_at(b, 40),
            leaf_length: u64_at(b, 48),
            data_offset: u64_at(b, 56),
            data_length: u64_at(b, 64),
            addressed_tiles: u64_at(b, 72),
            tile_entries: u64_at(b, 80),
            tile_contents: u64_at(b, 88),
            clustered: b[96] == 1,
            internal_compression: b[97],
            tile_compression: b[98],
            tile_type: TileType::from_u8(b[99]),
            min_zoom: b[100],
            max_zoom: b[101],
            bounds: [e7_at(b, 102), e7_at(b, 106), e7_at(b, 110), e7_at(b, 114)],
            centre_zoom: b[118],
            centre: [e7_at(b, 119), e7_at(b, 123)],
        })
    }

    fn write(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(HEADER_LEN);
        b.extend_from_slice(b"PMTiles");
        b.push(3);
        for v in [
            self.root_offset,
            self.root_length,
            self.metadata_offset,
            self.metadata_length,
            self.leaf_offset,
            self.leaf_length,
            self.data_offset,
            self.data_length,
            self.addressed_tiles,
            self.tile_entries,
            self.tile_contents,
        ] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.push(u8::from(self.clustered));
        b.push(self.internal_compression);
        b.push(self.tile_compression);
        b.push(self.tile_type as u8);
        b.push(self.min_zoom);
        b.push(self.max_zoom);
        let e7 = |v: f64| ((v * 1e7).round() as i32).to_le_bytes();
        for v in self.bounds {
            b.extend_from_slice(&e7(v));
        }
        b.push(self.centre_zoom);
        for v in self.centre {
            b.extend_from_slice(&e7(v));
        }
        debug_assert_eq!(b.len(), HEADER_LEN);
        b
    }
}

/// One directory entry. `run_length` 0 means `offset` and `length` point at a leaf directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub tile_id: u64,
    pub offset: u64,
    pub length: u32,
    pub run_length: u32,
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn get_varint(b: &[u8], at: &mut usize) -> Result<u64, String> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*at).ok_or("directory ends early")?;
        *at += 1;
        v |= ((byte & 0x7F) as u64) << shift;
        if byte < 0x80 {
            return Ok(v);
        }
    }
    Err("varint too long".into())
}

fn encode_directory(entries: &[Entry]) -> Vec<u8> {
    let mut b = Vec::new();
    put_varint(&mut b, entries.len() as u64);
    let mut last = 0;
    for e in entries {
        put_varint(&mut b, e.tile_id - last);
        last = e.tile_id;
    }
    for e in entries {
        put_varint(&mut b, e.run_length as u64);
    }
    for e in entries {
        put_varint(&mut b, e.length as u64);
    }
    for (i, e) in entries.iter().enumerate() {
        let follows = i > 0 && e.offset == entries[i - 1].offset + entries[i - 1].length as u64;
        put_varint(&mut b, if follows { 0 } else { e.offset + 1 });
    }
    b
}

fn decode_directory(b: &[u8]) -> Result<Vec<Entry>, String> {
    let mut at = 0;
    let n = get_varint(b, &mut at)? as usize;
    if n > 10_000_000 {
        return Err("directory too large".into());
    }
    let mut entries = vec![
        Entry {
            tile_id: 0,
            offset: 0,
            length: 0,
            run_length: 0
        };
        n
    ];
    let mut last = 0u64;
    for e in entries.iter_mut() {
        last += get_varint(b, &mut at)?;
        e.tile_id = last;
    }
    for e in entries.iter_mut() {
        e.run_length = get_varint(b, &mut at)? as u32;
    }
    for e in entries.iter_mut() {
        e.length = get_varint(b, &mut at)? as u32;
    }
    for i in 0..n {
        let v = get_varint(b, &mut at)?;
        entries[i].offset = if v == 0 && i > 0 {
            entries[i - 1].offset + entries[i - 1].length as u64
        } else {
            v.saturating_sub(1)
        };
    }
    Ok(entries)
}

fn decompress(b: &[u8], how: u8) -> Result<Vec<u8>, String> {
    match how {
        0 | NONE => Ok(b.to_vec()),
        GZIP => {
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(b).read_to_end(&mut out).map_err(|e| format!("gzip: {e}"))?;
            Ok(out)
        }
        3 => Err("brotli-compressed PMTiles are not read; convert with `pmtiles convert`".into()),
        4 => Err("zstd-compressed PMTiles are not read; convert with `pmtiles convert`".into()),
        n => Err(format!("unknown compression {n}")),
    }
}

fn gzip(b: &[u8]) -> Vec<u8> {
    let mut g = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = g.write_all(b);
    g.finish().unwrap_or_default()
}

/// What a pack says about itself, kept in its JSON metadata.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct About {
    #[serde(default)]
    pub name: String,
    /// The credit drawn on the map, as the source asks for it.
    #[serde(default)]
    pub attribution: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub licence: String,
    /// Where the tiles came from: a URL template or a description.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// Write a pack from tiles. Identical tiles are stored once.
pub fn write(tiles: &[(Tile, Vec<u8>)], about: &About) -> Result<Vec<u8>, String> {
    if tiles.is_empty() {
        return Err("no tiles to pack".into());
    }
    let mut sorted: Vec<(u64, Tile, &Vec<u8>)> = tiles.iter().map(|(t, b)| (tile_id(*t), *t, b)).collect();
    sorted.sort_by_key(|s| s.0);
    sorted.dedup_by_key(|s| s.0);
    let kind = TileType::sniff(sorted[0].2);
    // Tile data, each distinct content once, in tile-id order.
    let mut data = Vec::new();
    let mut seen: HashMap<&[u8], (u64, u32)> = HashMap::new();
    let mut entries: Vec<Entry> = Vec::new();
    for (id, _, bytes) in &sorted {
        let (offset, length) = *seen.entry(bytes.as_slice()).or_insert_with(|| {
            let at = data.len() as u64;
            data.extend_from_slice(bytes);
            (at, bytes.len() as u32)
        });
        match entries.last_mut() {
            Some(last) if last.offset == offset && last.tile_id + last.run_length as u64 == *id => last.run_length += 1,
            _ => entries.push(Entry {
                tile_id: *id,
                offset,
                length,
                run_length: 1,
            }),
        }
    }
    // The root directory, with leaves when it would not fit in the first 16 KiB.
    let mut leaves = Vec::new();
    let mut root = gzip(&encode_directory(&entries));
    let mut per_leaf = 4096;
    while root.len() > ROOT_LIMIT {
        leaves.clear();
        let mut pointers = Vec::new();
        for chunk in entries.chunks(per_leaf) {
            let leaf = gzip(&encode_directory(chunk));
            pointers.push(Entry {
                tile_id: chunk[0].tile_id,
                offset: leaves.len() as u64,
                length: leaf.len() as u32,
                run_length: 0,
            });
            leaves.extend_from_slice(&leaf);
        }
        root = gzip(&encode_directory(&pointers));
        per_leaf *= 2;
    }
    let meta = gzip(serde_json::to_string(about).unwrap_or_default().as_bytes());
    let zooms = sorted.iter().map(|s| s.1.z);
    let (min_zoom, max_zoom) = (zooms.clone().min().unwrap_or(0), zooms.max().unwrap_or(0));
    // Bounds from the tiles at the highest zoom.
    let top: Vec<Tile> = sorted.iter().filter(|s| s.1.z == max_zoom).map(|s| s.1).collect();
    let (mut w, mut s, mut e, mut n) = (180.0f64, 90.0f64, -180.0f64, -90.0f64);
    for t in &top {
        let (north, west) = crate::tile::tile_lat_lon(t.x as f64, t.y as f64, t.z);
        let (south, east) = crate::tile::tile_lat_lon(t.x as f64 + 1.0, t.y as f64 + 1.0, t.z);
        w = w.min(west);
        e = e.max(east);
        s = s.min(south);
        n = n.max(north);
    }
    let root_offset = HEADER_LEN as u64;
    let metadata_offset = root_offset + root.len() as u64;
    let leaf_offset = metadata_offset + meta.len() as u64;
    let data_offset = leaf_offset + leaves.len() as u64;
    let header = Header {
        root_offset,
        root_length: root.len() as u64,
        metadata_offset,
        metadata_length: meta.len() as u64,
        leaf_offset,
        leaf_length: leaves.len() as u64,
        data_offset,
        data_length: data.len() as u64,
        addressed_tiles: sorted.len() as u64,
        tile_entries: entries.len() as u64,
        tile_contents: seen.len() as u64,
        clustered: true,
        internal_compression: GZIP,
        tile_compression: NONE,
        tile_type: kind,
        min_zoom,
        max_zoom,
        bounds: [w, s, e, n],
        centre_zoom: max_zoom.saturating_sub(2).max(min_zoom),
        centre: [(w + e) / 2.0, (s + n) / 2.0],
    };
    let mut out = header.write();
    out.extend_from_slice(&root);
    out.extend_from_slice(&meta);
    out.extend_from_slice(&leaves);
    out.extend_from_slice(&data);
    Ok(out)
}

/// Somewhere a pack's bytes can be read from: a file, or the whole pack in memory.
pub trait Bytes: Send + Sync {
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String>;
}

impl Bytes for Vec<u8> {
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        let a = offset as usize;
        self.get(a..a + len)
            .map(|s| s.to_vec())
            .ok_or_else(|| "read past the end of the pack".to_string())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Bytes for Mutex<std::fs::File> {
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        use std::io::Seek;
        let mut f = self.lock().map_err(|_| "pack file lock poisoned")?;
        f.seek(std::io::SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        let mut buf = vec![0; len];
        f.read_exact(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }
}

/// A pack opened for reading.
pub struct Pack {
    bytes: Box<dyn Bytes>,
    pub header: Header,
    pub about: About,
    root: Vec<Entry>,
    leaves: Mutex<HashMap<u64, Vec<Entry>>>,
}

impl Pack {
    pub fn open(bytes: Box<dyn Bytes>) -> Result<Pack, String> {
        let header = Header::parse(&bytes.read(0, HEADER_LEN)?)?;
        let root_bytes = bytes.read(header.root_offset, header.root_length as usize)?;
        let root = decode_directory(&decompress(&root_bytes, header.internal_compression)?)?;
        let about = if header.metadata_length > 0 {
            let m = bytes.read(header.metadata_offset, header.metadata_length as usize)?;
            let json = decompress(&m, header.internal_compression)?;
            parse_about(&json)
        } else {
            About::default()
        };
        Ok(Pack {
            bytes,
            header,
            about,
            root,
            leaves: Mutex::new(HashMap::new()),
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_file(path: &std::path::Path) -> Result<Pack, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Pack::open(Box::new(Mutex::new(f)))
    }

    /// The bytes of one tile, if the pack has it.
    pub fn get(&self, t: Tile) -> Result<Option<Vec<u8>>, String> {
        if t.z < self.header.min_zoom || t.z > self.header.max_zoom {
            return Ok(None);
        }
        let id = tile_id(t);
        let mut dir = self.root.clone();
        for _ in 0..4 {
            let Some(e) = find(&dir, id) else { return Ok(None) };
            if e.run_length > 0 {
                return if id < e.tile_id + e.run_length as u64 {
                    let b = self.bytes.read(self.header.data_offset + e.offset, e.length as usize)?;
                    Ok(Some(decompress(&b, self.header.tile_compression)?))
                } else {
                    Ok(None)
                };
            }
            // A leaf directory.
            let at = self.header.leaf_offset + e.offset;
            let cached = self.leaves.lock().ok().and_then(|l| l.get(&at).cloned());
            dir = match cached {
                Some(d) => d,
                None => {
                    let raw = self.bytes.read(at, e.length as usize)?;
                    let d = decode_directory(&decompress(&raw, self.header.internal_compression)?)?;
                    if let Ok(mut l) = self.leaves.lock() {
                        l.insert(at, d.clone());
                    }
                    d
                }
            };
        }
        Err("directories nested too deep".into())
    }
}

/// The last entry at or before `id`.
fn find(dir: &[Entry], id: u64) -> Option<Entry> {
    let i = dir.partition_point(|e| e.tile_id <= id);
    (i > 0).then(|| dir[i - 1])
}

/// Our own fields, or the usual ones other tools write (`name`, `attribution`, `description`).
fn parse_about(json: &[u8]) -> About {
    let v: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    About {
        name: s("name"),
        attribution: s("attribution"),
        licence: s("licence"),
        source: s("source"),
        description: s("description"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(t: Tile) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8, 0xFF];
        b.extend_from_slice(format!("{}/{}/{}", t.z, t.x, t.y).as_bytes());
        b
    }

    #[test]
    fn a_pack_gives_back_every_tile_it_was_given() {
        let tiles: Vec<(Tile, Vec<u8>)> = crate::tile::tiles_in(&crate::tile::Bounds::around(42.07, -84.244, 3.0), 10, 16)
            .into_iter()
            .map(|t| (t, fake(t)))
            .collect();
        let about = About {
            name: "test".into(),
            attribution: "nobody".into(),
            ..Default::default()
        };
        let bytes = write(&tiles, &about).unwrap();
        let pack = Pack::open(Box::new(bytes)).unwrap();
        assert_eq!(pack.header.tile_type, TileType::Jpeg);
        assert_eq!((pack.header.min_zoom, pack.header.max_zoom), (10, 16));
        assert_eq!(pack.about, about);
        for (t, b) in &tiles {
            assert_eq!(pack.get(*t).unwrap().as_ref(), Some(b), "{t:?}");
        }
        assert_eq!(pack.get(Tile { z: 16, x: 0, y: 0 }).unwrap(), None);
        assert!(pack.header.bounds[0] < -84.244 && pack.header.bounds[2] > -84.244);
    }

    #[test]
    fn identical_tiles_are_stored_once_and_a_big_pack_gets_leaf_directories() {
        // 30,000 tiles of open sea: one copy of the bytes, and too many entries for the root.
        let sea = vec![0xFF, 0xD8, 0xFF, 1, 2, 3];
        let mut tiles = Vec::new();
        for x in 0..200u32 {
            for y in 0..150u32 {
                // Every other tile differs, so runs don't collapse the directory.
                let b = if (x + y) % 2 == 0 { sea.clone() } else { fake(Tile { z: 14, x, y }) };
                tiles.push((Tile { z: 14, x, y }, b));
            }
        }
        let bytes = write(&tiles, &About::default()).unwrap();
        let pack = Pack::open(Box::new(bytes)).unwrap();
        assert!(pack.header.leaf_length > 0, "leaves");
        assert_eq!(pack.header.addressed_tiles, 30_000);
        assert_eq!(pack.header.tile_contents, 15_001);
        for (t, b) in tiles.iter().step_by(97) {
            assert_eq!(pack.get(*t).unwrap().as_ref(), Some(b), "{t:?}");
        }
    }

    #[test]
    fn a_directory_survives_encoding() {
        let d = vec![
            Entry {
                tile_id: 5,
                offset: 0,
                length: 10,
                run_length: 1,
            },
            Entry {
                tile_id: 6,
                offset: 10,
                length: 7,
                run_length: 3,
            },
            Entry {
                tile_id: 20,
                offset: 0,
                length: 10,
                run_length: 1,
            },
        ];
        assert_eq!(decode_directory(&encode_directory(&d)).unwrap(), d);
    }

    #[test]
    fn something_that_isnt_a_pack_is_refused() {
        assert!(Pack::open(Box::new(b"not a pack at all, just some bytes".repeat(10))).is_err());
    }
}

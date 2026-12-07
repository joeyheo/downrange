//! Loads a 3-D model of the vehicle for the attitude view: Wavefront OBJ, or STL (binary or text).
//!
//! The model is drawn as lines: outline edges, edges where the surface bends by more than a set
//! angle, and, on curved surfaces, the silhouette as seen from the camera. That gives a clean
//! drawing of a CAD export without a GPU scene.
//! The model's own x, y, z are used as the body axes. It is centred and scaled to fit.

use std::collections::HashMap;

use crate::geo::V3;

/// Files larger than this are refused before being read.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_TRIANGLES: usize = 4_000_000;
/// More edges than this are not drawn: the painter would stall the interface.
pub const MAX_EDGES: usize = 60_000;

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    /// Line segments in body axes, centred, largest half-extent 1. Always drawn.
    pub edges: Vec<[V3; 2]>,
    /// Edges on curved surfaces, each with the normals of its two faces. Drawn only where one
    /// face looks towards the camera and the other away: the silhouette.
    pub smooth: Vec<([V3; 2], [V3; 2])>,
    pub triangles: usize,
    pub vertices: usize,
    /// Feature edges found before the `MAX_EDGES` cap.
    pub edges_found: usize,
    /// Where the file's own coordinates had their centre, and the half-extent they were
    /// divided by: a point p in the file is at (p - centre) / half here.
    pub centre: V3,
    pub half: f64,
}

type Tris = (Vec<V3>, Vec<[u32; 3]>);

pub fn parse_obj(text: &str) -> Result<Tris, String> {
    let (mut verts, mut faces): (Vec<V3>, Vec<[u32; 3]>) = (Vec::new(), Vec::new());
    for (n, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let mut p = [0.0; 3];
                for c in &mut p {
                    *c = it
                        .next()
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                        .ok_or(format!("line {}: a vertex needs three numbers", n + 1))?;
                }
                verts.push(p);
            }
            Some("f") => {
                let mut idx = Vec::with_capacity(4);
                for tok in it {
                    let i: i64 = tok
                        .split('/')
                        .next()
                        .and_then(|s| s.parse().ok())
                        .ok_or(format!("line {}: bad face index '{tok}'", n + 1))?;
                    // OBJ counts from 1. Negative counts back from the last vertex so far.
                    let at = if i > 0 { i - 1 } else { verts.len() as i64 + i };
                    if at < 0 || at >= verts.len() as i64 {
                        return Err(format!("line {}: face index {i} is outside the vertex list", n + 1));
                    }
                    idx.push(at as u32);
                }
                for k in 1..idx.len().saturating_sub(1) {
                    faces.push([idx[0], idx[k], idx[k + 1]]);
                }
                if faces.len() > MAX_TRIANGLES {
                    return Err(format!("more than {MAX_TRIANGLES} triangles"));
                }
            }
            _ => {}
        }
    }
    Ok((verts, faces))
}

pub fn parse_stl(bytes: &[u8]) -> Result<Tris, String> {
    let mut verts: Vec<V3> = Vec::new();
    // Binary: 80-byte header, u32 count, then 50 bytes per triangle. Checked by exact length,
    // because binary files may also begin with the word "solid".
    if bytes.len() >= 84 {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if n <= MAX_TRIANGLES && bytes.len() == 84 + n * 50 {
            for t in 0..n {
                let base = 84 + t * 50 + 12;
                for v in 0..3 {
                    let mut p = [0.0; 3];
                    for (c, slot) in p.iter_mut().enumerate() {
                        let o = base + v * 12 + c * 4;
                        let f = f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
                        if !f.is_finite() {
                            return Err(format!("triangle {t} has a coordinate that is not a number"));
                        }
                        *slot = f as f64;
                    }
                    verts.push(p);
                }
            }
            let faces = (0..n as u32).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
            return Ok((verts, faces));
        }
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "not a binary STL of the stated length and not text".to_string())?;
    if !text.trim_start().starts_with("solid") {
        return Err("not an STL file".into());
    }
    for line in text.lines() {
        let mut it = line.split_whitespace();
        if it.next() == Some("vertex") {
            let mut p = [0.0; 3];
            for c in &mut p {
                *c = it
                    .next()
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                    .ok_or("a vertex needs three numbers")?;
            }
            verts.push(p);
            if verts.len() > MAX_TRIANGLES * 3 {
                return Err(format!("more than {MAX_TRIANGLES} triangles"));
            }
        }
    }
    if !verts.len().is_multiple_of(3) {
        return Err("the number of vertices is not a multiple of three".into());
    }
    let faces = (0..(verts.len() / 3) as u32).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    Ok((verts, faces))
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Build the drawing: weld equal vertices, centre and scale, keep outline and sharp edges.
pub fn build(verts: &[V3], faces: &[[u32; 3]], sharp_deg: f64) -> Result<Mesh, String> {
    if verts.is_empty() || faces.is_empty() {
        return Err("the file has no triangles".into());
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for v in verts {
        for c in 0..3 {
            lo[c] = lo[c].min(v[c]);
            hi[c] = hi[c].max(v[c]);
        }
    }
    let half = (0..3).map(|c| (hi[c] - lo[c]) / 2.0).fold(0.0, f64::max);
    if half.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) || !half.is_finite() {
        return Err("the model has no size".into());
    }
    let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    // Weld: STL repeats every vertex per triangle, so shared edges are found by position.
    let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
    let mut pts: Vec<V3> = Vec::new();
    let remap: Vec<u32> = verts
        .iter()
        .map(|v| {
            let p = [(v[0] - centre[0]) / half, (v[1] - centre[1]) / half, (v[2] - centre[2]) / half];
            let key = [(p[0] * 1e5).round() as i64, (p[1] * 1e5).round() as i64, (p[2] * 1e5).round() as i64];
            *ids.entry(key).or_insert_with(|| {
                pts.push(p);
                pts.len() as u32 - 1
            })
        })
        .collect();
    // For each edge: the normal of the first face on it, how many faces share it, and whether
    // any of them bends away from the first by more than the angle.
    let cos = sharp_deg.to_radians().cos();
    let mut edges: HashMap<(u32, u32), (V3, u32, bool, V3)> = HashMap::new();
    let mut triangles = 0;
    for f in faces {
        let [a, b, c] = [remap[f[0] as usize], remap[f[1] as usize], remap[f[2] as usize]];
        if a == b || b == c || a == c {
            continue;
        }
        let (u, v) = (sub(pts[b as usize], pts[a as usize]), sub(pts[c as usize], pts[a as usize]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len < 1e-14 {
            continue;
        }
        let n = [n[0] / len, n[1] / len, n[2] / len];
        triangles += 1;
        for (p, q) in [(a, b), (b, c), (c, a)] {
            let key = (p.min(q), p.max(q));
            let e = edges.entry(key).or_insert((n, 0, false, n));
            e.1 += 1;
            e.3 = n;
            // Compare without caring which way each face winds.
            if (e.0[0] * n[0] + e.0[1] * n[1] + e.0[2] * n[2]).abs() < cos {
                e.2 = true;
            }
        }
    }
    let mut keep: Vec<(u32, u32)> = edges.iter().filter(|(_, e)| e.1 == 1 || e.2).map(|(k, _)| *k).collect();
    keep.sort_unstable();
    let edges_found = keep.len();
    // Too many to draw: take an even sample so the whole shape is still outlined.
    if keep.len() > MAX_EDGES {
        let step = keep.len().div_ceil(MAX_EDGES);
        keep = keep.into_iter().step_by(step).collect();
    }
    // Curved surfaces: edges shared by exactly two faces that bend a little. Flat ones can never
    // be a silhouette and are left out.
    let mut curved: Vec<(u32, u32)> = edges
        .iter()
        .filter(|(_, e)| e.1 == 2 && !e.2 && (e.0[0] * e.3[0] + e.0[1] * e.3[1] + e.0[2] * e.3[2]).abs() < 0.999_99)
        .map(|(k, _)| *k)
        .collect();
    curved.sort_unstable();
    if curved.len() > MAX_EDGES * 2 {
        let step = curved.len().div_ceil(MAX_EDGES * 2);
        curved = curved.into_iter().step_by(step).collect();
    }
    Ok(Mesh {
        smooth: curved
            .iter()
            .map(|k| ([pts[k.0 as usize], pts[k.1 as usize]], [edges[k].0, edges[k].3]))
            .collect(),
        edges: keep.iter().map(|(p, q)| [pts[*p as usize], pts[*q as usize]]).collect(),
        triangles,
        vertices: pts.len(),
        edges_found,
        centre,
        half,
    })
}

/// Read a model file. The format is taken from the extension: .obj or .stl.
pub fn load(path: &std::path::Path) -> Result<Mesh, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("{} is larger than {} MB", path.display(), MAX_FILE_BYTES / 1024 / 1024));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let (verts, faces) = match ext.as_str() {
        "obj" => parse_obj(std::str::from_utf8(&bytes).map_err(|_| "the OBJ file is not text".to_string())?)?,
        "stl" => parse_stl(&bytes)?,
        _ => return Err(format!("{}: use a .obj or .stl file", path.display())),
    };
    build(&verts, &faces, 25.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE: &str = "
v 0 0 0
v 2 0 0
v 2 2 0
v 0 2 0
v 0 0 2
v 2 0 2
v 2 2 2
v 0 2 2
f 1 2 3 4
f 5 6 7 8
f 1 2 6 5
f 2 3 7 6
f 3 4 8 7
f 4/1/1 1/2/1 5/3/1 -1
";

    #[test]
    fn a_cube_draws_as_its_twelve_edges_centred_and_scaled() {
        let (v, f) = parse_obj(CUBE).unwrap();
        assert_eq!((v.len(), f.len()), (8, 12));
        let m = build(&v, &f, 25.0).unwrap();
        // The diagonals that split each square face are flat, so they are not drawn.
        assert_eq!((m.edges.len(), m.triangles, m.vertices), (12, 12, 8));
        assert!(m.smooth.is_empty(), "a cube has no curved surface");
        for e in &m.edges {
            for p in e {
                assert!(p.iter().all(|c| (c.abs() - 1.0).abs() < 1e-9), "{p:?}");
            }
        }
    }

    fn stl_of(tris: &[[V3; 3]]) -> Vec<u8> {
        let mut b = vec![0u8; 80];
        b[..5].copy_from_slice(b"solid");
        b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for t in tris {
            b.extend_from_slice(&[0u8; 12]);
            for v in t {
                for c in v {
                    b.extend_from_slice(&(*c as f32).to_le_bytes());
                }
            }
            b.extend_from_slice(&[0, 0]);
        }
        b
    }

    #[test]
    fn binary_and_text_stl_weld_their_repeated_vertices() {
        // A tetrahedron: 4 triangles, 12 stored vertices, 4 real ones, 6 edges, all sharp.
        let p: [V3; 4] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let tris = [[p[0], p[1], p[2]], [p[0], p[1], p[3]], [p[1], p[2], p[3]], [p[0], p[2], p[3]]];
        let (v, f) = parse_stl(&stl_of(&tris)).unwrap();
        let m = build(&v, &f, 25.0).unwrap();
        assert_eq!((v.len(), m.vertices, m.edges.len()), (12, 4, 6));

        let mut text = String::from("solid t\n");
        for t in &tris {
            text.push_str("facet normal 0 0 0\nouter loop\n");
            for v in t {
                text.push_str(&format!("vertex {} {} {}\n", v[0], v[1], v[2]));
            }
            text.push_str("endloop\nendfacet\n");
        }
        let (v, f) = parse_stl(text.as_bytes()).unwrap();
        assert_eq!(build(&v, &f, 25.0).unwrap().edges.len(), 6);
    }

    #[test]
    fn a_cylinder_keeps_its_rims_and_offers_its_side_edges_as_silhouette() {
        // 24 flat sides, 15 degrees apart: under the 25 degree threshold, so the side edges are "curved".
        let n = 24;
        let mut text = String::new();
        for k in 0..n {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            text.push_str(&format!("v {} {} 0\nv {} {} 3\n", a.cos(), a.sin(), a.cos(), a.sin()));
        }
        for k in 0..n {
            let (a, b) = (2 * k + 1, 2 * ((k + 1) % n) + 1);
            text.push_str(&format!("f {} {} {} {}\n", a, b, b + 1, a + 1));
        }
        let (v, f) = parse_obj(&text).unwrap();
        let m = build(&v, &f, 25.0).unwrap();
        assert_eq!(m.edges.len(), 2 * n, "the two open rims");
        assert_eq!(m.smooth.len(), n, "one side edge per facet");
        // Seen from +x, exactly two side edges separate a front face from a back face.
        let view = [-1.0, 0.0, 0.0];
        let dot = |a: V3| a[0] * view[0] + a[1] * view[1] + a[2] * view[2];
        let silhouette = m.smooth.iter().filter(|s| dot(s.1[0]) * dot(s.1[1]) < 0.0).count();
        assert_eq!(silhouette, 2);
    }

    #[test]
    fn broken_files_are_refused_with_a_reason() {
        assert!(parse_obj("v 1 2\n").unwrap_err().contains("line 1"));
        assert!(parse_obj("v 0 0 0\nf 1 2 3\n").unwrap_err().contains("outside"));
        assert!(parse_obj("v 0 0 nan\n").is_err());
        assert!(parse_stl(b"hello").is_err());
        assert!(parse_stl(&[0u8; 90]).is_err());
        assert!(build(&[], &[], 25.0).is_err());
        // Every vertex in one place: no size.
        assert!(build(&[[1.0; 3]; 3], &[[0, 1, 2]], 25.0).is_err());
        assert!(load(std::path::Path::new("/no/such/model.obj")).is_err());
        assert!(load(std::path::Path::new("Cargo.toml")).unwrap_err().contains(".obj or .stl"));
    }

    #[test]
    fn a_huge_model_is_sampled_not_drawn_whole() {
        // A strip of separate triangles: every edge is an outline edge.
        let n = MAX_EDGES;
        let mut v = Vec::new();
        for k in 0..n {
            let x = k as f64 * 3.0;
            v.extend_from_slice(&[[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]);
        }
        let f: Vec<[u32; 3]> = (0..n as u32).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
        let m = build(&v, &f, 25.0).unwrap();
        assert_eq!(m.edges_found, n * 3);
        assert!(m.edges.len() <= MAX_EDGES && m.edges.len() > MAX_EDGES / 2);
    }
}

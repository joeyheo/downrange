//! The map widget: imagery tiles when the layout has them, otherwise a plain grid in metres
//! (never a made-up map), with the path, the vehicle, laps and a channel painted along the path.
//! Analysing, it pans, zooms and answers the pointer, and shows where the other widgets point.

use super::*;
use downrange_ui::impact::{self, Impact};
use downrange_ui::laps::{self, Session};

/// How a map widget is looked at: zoom over the layout's view, and how far it is panned,
/// metres east and north.
#[derive(Clone, Copy)]
pub(super) struct MapCam {
    zoom: f64,
    east: f64,
    north: f64,
}

impl Default for MapCam {
    fn default() -> Self {
        MapCam {
            zoom: 1.0,
            east: 0.0,
            north: 0.0,
        }
    }
}

/// Latitude and longitude to the screen and back.
#[derive(Clone, Copy)]
enum Proj {
    /// Web Mercator at a tile zoom, for imagery: world pixels times `s` is screen points.
    Merc {
        z: u32,
        s: f32,
        cwx: f64,
        cwy: f64,
        c: Pos2,
        m_per_world_px: f64,
    },
    /// A flat plane in metres around a centre: good for the few kilometres a track or a
    /// recovery field covers.
    Local { lat0: f64, lon0: f64, px_per_m: f64, c: Pos2 },
}

const M_PER_DEG: f64 = 111_195.0;

impl Proj {
    fn project(self, lat: f64, lon: f64) -> Pos2 {
        match self {
            Proj::Merc { z, s, cwx, cwy, c, .. } => {
                let (x, y) = merc(lat, lon, z);
                Pos2::new(c.x + ((x - cwx) as f32) * s, c.y + ((y - cwy) as f32) * s)
            }
            Proj::Local { lat0, lon0, px_per_m, c } => {
                let e = (lon - lon0) * M_PER_DEG * lat0.to_radians().cos();
                let n = (lat - lat0) * M_PER_DEG;
                Pos2::new(c.x + (e * px_per_m) as f32, c.y - (n * px_per_m) as f32)
            }
        }
    }

    fn unproject(self, p: Pos2) -> [f64; 2] {
        match self {
            Proj::Merc { z, s, cwx, cwy, c, .. } => {
                let n = 256.0 * 2f64.powi(z as i32);
                let x = cwx + ((p.x - c.x) / s) as f64;
                let y = cwy + ((p.y - c.y) / s) as f64;
                let lon = x / n * 360.0 - 180.0;
                let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n)).sinh().atan().to_degrees();
                [lat, lon]
            }
            Proj::Local { lat0, lon0, px_per_m, c } => {
                let e = (p.x - c.x) as f64 / px_per_m;
                let n = -(p.y - c.y) as f64 / px_per_m;
                [lat0 + n / M_PER_DEG, lon0 + e / (M_PER_DEG * lat0.to_radians().cos())]
            }
        }
    }

    fn px_per_m(self) -> f64 {
        match self {
            Proj::Merc { s, m_per_world_px, .. } => s as f64 / m_per_world_px,
            Proj::Local { px_per_m, .. } => px_per_m,
        }
    }
}

/// (time, latitude, longitude) of every fix in the widget's window that is a real position.
pub(super) fn fixes(cx: &Ctx<'_>, w: &Widget, max: usize) -> Vec<(i64, f64, f64)> {
    let (Some(lat), Some(lon)) = (w.lat.as_deref(), w.lon.as_deref()) else {
        return Vec::new();
    };
    let lats = cx.series(lat, w.window_s, max);
    let lons = cx.series(lon, w.window_s, max);
    // Fields of one packet share timestamps: pair them by time, so a lost sample in one
    // never shifts the other.
    let mut out = Vec::with_capacity(lats.len());
    let mut j = 0;
    for &(t, a) in &lats {
        while j < lons.len() && lons[j].0 < t {
            j += 1;
        }
        if j < lons.len() && lons[j].0 == t {
            let b = lons[j].1;
            if a.is_finite() && b.is_finite() && a.abs() <= 90.0 && b.abs() <= 180.0 && (a, b) != (0.0, 0.0) {
                out.push((t, a, b));
            }
        }
    }
    out
}

/// Fixes with altitude in metres, paired by time, for the impact point.
pub(super) fn fixes3(cx: &Ctx<'_>, w: &Widget, fx: &[(i64, f64, f64)]) -> Vec<impact::Fix> {
    let Some(alt) = w.alt.as_deref() else { return Vec::new() };
    let scale = match cx.ch(alt).map(|i| cx.hello.channels[i].unit.as_str()) {
        Some("km") => 1000.0,
        Some("ft") => 0.3048,
        _ => 1.0,
    };
    let alts = cx.series(alt, w.window_s, 200_000);
    let mut out = Vec::with_capacity(fx.len());
    let mut j = 0;
    for &(t, a, b) in fx {
        while j < alts.len() && alts[j].0 < t {
            j += 1;
        }
        if j < alts.len() && alts[j].0 == t && alts[j].1.is_finite() {
            out.push((t, a, b, alts[j].1 * scale));
        }
    }
    out
}

/// The impact point now, the trail of earlier ones, and the ground altitude used: the
/// altitude of the first fix in view, where the vehicle started.
pub(super) fn impacts(cx: &Ctx<'_>, w: &Widget, fx: &[(i64, f64, f64)]) -> Option<(Result<Impact, impact::Why>, Vec<Impact>, f64)> {
    if !w.impact {
        return None;
    }
    let f3 = fixes3(cx, w, fx);
    let ground = f3.first().map_or(0.0, |f| f.3);
    let now = if f3.is_empty() {
        Err(impact::Why::NoFixes)
    } else {
        impact::impact_at(&f3, f3.len() - 1, ground)
    };
    Some((now, impact::trail(&f3, ground), ground))
}

/// The laps in the widget's data, when it names a lap counter.
pub(super) fn session(cx: &Ctx<'_>, w: &Widget, fx: &[(i64, f64, f64)]) -> Option<Session> {
    let counter = cx.series(w.lap.as_deref()?, w.window_s, 200_000);
    let timer = w.lap_timer.as_deref().map(|n| cx.series(n, w.window_s, 200_000)).unwrap_or_default();
    Some(laps::analyse(fx, &counter, &timer))
}

/// Blue for low, through yellow, to red for high: `f` from 0 to 1.
pub(super) fn ramp(f: f64) -> Color32 {
    // A sequential ramp that rises in lightness, violet to blue to near white on dark ground
    // (the reverse on light), so low and high read without a legend. It keeps clear of red,
    // amber and green: on this console those mean a limit, and a fast corner is not an alarm.
    const DARK: [[u8; 3]; 4] = [[88, 62, 168], [52, 120, 220], [64, 196, 226], [226, 246, 255]];
    const LIGHT: [[u8; 3]; 4] = [[150, 170, 230], [52, 110, 210], [40, 60, 170], [26, 18, 92]];
    let stops = if is_light() { LIGHT } else { DARK };
    let f = if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.0 } * 3.0;
    let k = (f.floor() as usize).min(2);
    let u = f - k as f64;
    let (a, b) = (stops[k], stops[k + 1]);
    let mix = |i: usize| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * u).round() as u8;
    Color32::from_rgb(mix(0), mix(1), mix(2))
}

/// The newest sample at or before `t` in a time-sorted series, if it is no older than `max_us`.
fn value_at(series: &[(i64, f64)], t: i64, max_us: i64) -> Option<f64> {
    let k = series.partition_point(|s| s.0 <= t);
    let s = series.get(k.checked_sub(1)?)?;
    (t - s.0 <= max_us && s.1.is_finite()).then_some(s.1)
}

/// A round grid step in metres: about `want` metres.
pub(super) fn round_m(want: f64) -> f64 {
    let mag = 10f64.powf(want.max(1e-3).log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|k| k * mag).find(|v| *v >= want).unwrap_or(10.0 * mag)
}

pub(super) fn map(ui: &mut egui::Ui, painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect, key: (usize, usize), state: &mut DashState) {
    let p = pal();
    let fx = fixes(cx, w, 60_000);
    // The imagery: what `tiles` names, or else whatever the imagery library has round the
    // vehicle (or the map's centre).
    let spec = w.tiles.clone().or_else(|| {
        let at = fx.first().map(|f| (f.1, f.2)).or(w.centre.map(|c| (c[0], c[1])))?;
        library_for(at.0, at.1)
    });
    let meta = spec.and_then(|key| {
        if !state.sources.contains_key(&key) {
            // Kept once known; asked again each frame while a browser is still fetching it.
            if let Some(found) = open_source(ui.ctx(), &key) {
                state.sources.insert(key.clone(), found);
            }
        }
        state.sources.get(&key).cloned().flatten().map(|(src, m)| (key, src, m))
    });
    // Without imagery, a track spread over more than a city is better on the coastline map.
    if meta.is_none() {
        let wide = fx
            .first()
            .is_some_and(|a| fx.iter().any(|b| laps::metres([a.1, a.2], [b.1, b.2]) > 40_000.0));
        if (fx.is_empty() && w.centre.is_none()) || wide || w.predict {
            coast_map(painter, cx, w, r);
            if w.tiles.is_some() && !cfg!(target_arch = "wasm32") {
                // Short of the scale bar at the top right.
                let font = prop(10.0);
                let room = r.width() - 110.0;
                let note = fit_text("no imagery yet: More, Map imagery...", room, |t| text_w(painter, t, &font));
                painter.text(r.left_top() + Vec2::new(4.0, 18.0), Align2::LEFT_TOP, note, font, p.dim);
            }
            return;
        }
    }
    let analyze = cx.analyze();
    let id = ui.scope_id().with(("map", key.0, key.1));
    let resp = ui.interact(r, id, if analyze { Sense::click_and_drag() } else { Sense::hover() });
    let cam = state.map_cams.entry(key).or_default();
    // The layout's view, or the data's.
    let fit = || -> Option<([f64; 2], f64)> {
        let (mut a0, mut a1, mut o0, mut o1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for f in &fx {
            a0 = a0.min(f.1);
            a1 = a1.max(f.1);
            o0 = o0.min(f.2);
            o1 = o1.max(f.2);
        }
        let c = [(a0 + a1) / 2.0, (o0 + o1) / 2.0];
        let half = laps::metres([a0, o0], [a1, o1]) / 2.0;
        (!fx.is_empty()).then_some((c, (half * 1.15).max(60.0)))
    };
    let data_fit = fit();
    let centre0 = w
        .centre
        .or(meta.as_ref().and_then(|m| m.2.centre))
        .or(data_fit.map(|f| f.0))
        .unwrap_or([0.0, 0.0]);
    let radius0 = w
        .radius_m
        .or(meta.as_ref().and_then(|m| m.2.radius_km.map(|k| k * 1000.0)))
        .or(data_fit.map(|f| f.1))
        .unwrap_or(2000.0)
        .max(10.0);
    if analyze {
        if resp.double_clicked() {
            *cam = MapCam::default();
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                cam.zoom = (cam.zoom * (1.0 + scroll as f64 * 0.002).clamp(0.8, 1.25)).clamp(0.25, 40.0);
            }
        }
    }
    let radius_m = radius0 / cam.zoom;
    let half = (r.width().min(r.height()) / 2.0).max(1.0);
    let want = radius_m / half as f64; // metres per screen point
    if analyze && resp.dragged() {
        let d = resp.drag_delta();
        cam.east -= d.x as f64 * want;
        cam.north += d.y as f64 * want;
    }
    let centre = [
        centre0[0] + cam.north / M_PER_DEG,
        centre0[1] + cam.east / (M_PER_DEG * centre0[0].to_radians().cos().max(0.05)),
    ];
    let cam = *cam;
    let painter = painter.with_clip_rect(r);
    let proj = match &meta {
        Some((_, _, m)) => {
            let [z_lo, z_hi] = m.zoom.unwrap_or([0, 18]);
            let m_per_px0 = 156_543.033_92 * centre[0].to_radians().cos();
            // The finest tiles that are still no sharper than the screen, within those on disk.
            let z = ((m_per_px0 / want).log2().floor() as i64).clamp(z_lo as i64, z_hi as i64) as u32;
            let m_per_world_px = m_per_px0 / 2f64.powi(z as i32);
            let s = (m_per_world_px / want) as f32;
            let (cwx, cwy) = merc(centre[0], centre[1], z);
            Proj::Merc {
                z,
                s,
                cwx,
                cwy,
                c: r.center(),
                m_per_world_px,
            }
        }
        None => Proj::Local {
            lat0: centre[0],
            lon0: centre[1],
            px_per_m: 1.0 / want,
            c: r.center(),
        },
    };
    // The ground: imagery, or a grid that says it is only a grid.
    match (&meta, proj) {
        (Some((dir, src, _)), Proj::Merc { z, s, cwx, cwy, .. }) => {
            painter.rect_filled(r, 0.0, Color32::from_rgb(20, 24, 28));
            let span_x = (r.width() / 2.0 / s) as f64;
            let span_y = (r.height() / 2.0 / s) as f64;
            let (tx0, tx1) = (((cwx - span_x) / 256.0).floor() as i64, ((cwx + span_x) / 256.0).floor() as i64);
            let (ty0, ty1) = (((cwy - span_y) / 256.0).floor() as i64, ((cwy + span_y) / 256.0).floor() as i64);
            let max_index = 2i64.pow(z) - 1;
            let mut drawn = 0;
            for ty in ty0.max(0)..=ty1.min(max_index) {
                for tx in tx0.max(0)..=tx1.min(max_index) {
                    let key = (dir.clone(), z, tx as u32, ty as u32);
                    if !state.tiles.contains_key(&key) {
                        if let Some(t) = tile_texture(ui.ctx(), src, dir, z, tx as u32, ty as u32) {
                            state.tiles.insert(key.clone(), t);
                        }
                    }
                    let tex = state.tiles.get(&key).cloned().flatten();
                    if let Some(tex) = tex {
                        let min = Pos2::new(
                            r.center().x + ((tx as f64 * 256.0 - cwx) as f32) * s,
                            r.center().y + ((ty as f64 * 256.0 - cwy) as f32) * s,
                        );
                        let rect = Rect::from_min_size(min, Vec2::splat(256.0 * s));
                        // Darkened a little, so the path and labels stay the brightest things.
                        painter.image(
                            tex.id(),
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::from_gray(200),
                        );
                        drawn += 1;
                    }
                }
            }
            if drawn == 0 {
                label_on(
                    &painter,
                    r.center(),
                    Align2::CENTER_CENTER,
                    "no imagery tiles for this view".into(),
                    prop(11.0),
                    p.dim,
                );
            }
        }
        _ => {
            painter.rect_filled(r, 0.0, p.background);
            let step = round_m(radius_m / 2.5);
            let px = (step * proj.px_per_m()) as f32;
            if px > 6.0 {
                let o = proj.project(centre0[0], centre0[1]);
                let first = |c: f32, lo: f32| c - ((c - lo) / px).floor() * px;
                let mut x = first(o.x, r.min.x);
                while x <= r.max.x {
                    painter.line_segment(
                        [Pos2::new(x, r.min.y), Pos2::new(x, r.max.y)],
                        Stroke::new(1.0, p.grid.gamma_multiply(0.7)),
                    );
                    x += px;
                }
                let mut y = first(o.y, r.min.y);
                while y <= r.max.y {
                    painter.line_segment(
                        [Pos2::new(r.min.x, y), Pos2::new(r.max.x, y)],
                        Stroke::new(1.0, p.grid.gamma_multiply(0.7)),
                    );
                    y += px;
                }
            }
            let size = if step >= 1000.0 {
                format!("{} km", step / 1000.0)
            } else {
                format!("{step} m")
            };
            // The browser version has no folder to fetch imagery into: no script to point at.
            let note = if w.tiles.is_some() && !cfg!(target_arch = "wasm32") {
                format!("{size} grid, no imagery yet (More, Map imagery...)")
            } else {
                format!("{size} grid, no imagery")
            };
            painter.text(r.left_bottom() + Vec2::new(6.0, -6.0), Align2::LEFT_BOTTOM, note, prop(10.0), p.dim);
        }
    }
    let to = |lat: f64, lon: f64| proj.project(lat, lon);
    // Range rings go round the pad on an impact map, round the layout's site otherwise.
    let site = match (w.impact, fx.first()) {
        (true, Some(f)) => to(f.1, f.2),
        _ => to(centre0[0], centre0[1]),
    };
    let sess = session(cx, w, &fx);
    // Range rings for a recovery map; a lap map has the line instead.
    // Over imagery white reads best; on the bare grid, the theme's own text colour.
    let ink = if meta.is_some() { Color32::WHITE } else { p.text };
    if sess.is_none() {
        let ring = round_m(radius_m / 2.0);
        let px_per_m = proj.px_per_m() as f32;
        for kmul in [1.0, 2.0] {
            let d = ring * kmul;
            let rr = d as f32 * px_per_m;
            painter.circle_stroke(site, rr, Stroke::new(1.0, ink.gamma_multiply(0.35)));
            let label = if d < 1000.0 {
                format!("{d:.0} m")
            } else {
                format!("{:.1} km", d / 1000.0).replace(".0 km", " km")
            };
            // On the ring at 45 degrees up and right, or at another diagonal when that one is
            // off the map, so the label is never cut in half at the edge.
            let size = painter.layout_no_wrap(label.clone(), mono(10.0), ink).size();
            let spot = [(1.0, -1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .into_iter()
                .find_map(|(sx, sy): (f32, f32)| {
                    let at = site + Vec2::new(sx * (rr * 0.71 + 3.0), sy * (rr * 0.71 + 3.0));
                    let align = Align2([
                        if sx > 0.0 { egui::Align::Min } else { egui::Align::Max },
                        if sy < 0.0 { egui::Align::Max } else { egui::Align::Min },
                    ]);
                    r.contains_rect(align.anchor_size(at, size)).then_some((at, align))
                });
            if let Some((at, align)) = spot {
                painter.text(at, align, label, mono(10.0), ink.gamma_multiply(0.75));
            }
        }
        // The site the distances are measured from: the pad, the field, home.
        painter.circle_stroke(site, 5.0, Stroke::new(2.0, ink));
        painter.line_segment([site - Vec2::X * 9.0, site + Vec2::X * 9.0], Stroke::new(1.0, ink));
        painter.line_segment([site - Vec2::Y * 9.0, site + Vec2::Y * 9.0], Stroke::new(1.0, ink));
    }
    // Where the flight started, on an impact map: the rings' centre.
    if let (true, Some(f)) = (w.impact, fx.first()) {
        painter.text(to(f.1, f.2) + Vec2::new(8.0, 6.0), Align2::LEFT_TOP, "pad", prop(10.0), ink);
    }
    // A channel painted along the path.
    let paint = w.color_by.as_deref().and_then(|name| {
        let i = cx.ch(name)?;
        let series = cx.series(name, w.window_s, 200_000);
        let vals: Vec<Option<f64>> = fx.iter().map(|f| value_at(&series, f.0, 2_000_000)).collect();
        let (lo, hi) = vals
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        (lo.is_finite() && hi > lo).then_some((i, vals, lo, hi))
    });
    // Older laps faint, the lap being driven bright, and the lap before it too while the
    // new one has barely started.
    let current_from = sess.as_ref().and_then(|s| {
        let n = s.laps.len();
        let last = s.laps.last()?;
        let k = if !last.complete() && last.progress() < 0.15 && n >= 2 {
            n - 2
        } else {
            n - 1
        };
        Some(s.laps[k].start_us)
    });
    let pts: Vec<Pos2> = fx.iter().map(|f| to(f.1, f.2)).collect();
    if pts.len() >= 2 {
        // A dark edge first so the path reads over any ground.
        painter.add(egui::Shape::line(pts.clone(), Stroke::new(4.5, Color32::from_black_alpha(120))));
        for k in 1..pts.len() {
            let (a, b) = (fx[k - 1], fx[k]);
            // A gap in the fixes is not a road: no line across it.
            if b.0 - a.0 > 5_000_000 {
                continue;
            }
            let old = current_from.is_some_and(|c| b.0 <= c);
            let colour = match &paint {
                Some((_, vals, lo, hi)) => vals[k].map_or(p.dim, |v| ramp((v - lo) / (hi - lo))),
                None => p.track,
            };
            let (width, colour) = if old { (1.5, colour.gamma_multiply(0.35)) } else { (2.6, colour) };
            painter.line_segment([pts[k - 1], pts[k]], Stroke::new(width, colour));
        }
    }
    // The line, square to the way the car crosses it, and where each sector starts.
    if let Some(s) = &sess {
        if let (Some(at), Some(hd)) = (s.line, s.line_heading) {
            let q = to(at[0], at[1]);
            // Travel at bearing b is (sin b, -cos b) on screen; square to it is (cos b, sin b).
            let normal = Vec2::angled((hd as f32).to_radians());
            let ends = [q - normal * 11.0, q + normal * 11.0];
            painter.line_segment(ends, Stroke::new(5.0, Color32::BLACK));
            painter.line_segment(ends, Stroke::new(3.0, Color32::WHITE));
            label_on(
                &painter,
                ends[1] + normal * 4.0,
                Align2::CENTER_CENTER,
                "S/F".into(),
                prop(10.0),
                Color32::WHITE,
            );
        }
        let reference = s.best().or(s.last_complete());
        if let Some(lap) = reference.map(|k| &s.laps[k]) {
            let splits = w.sectors.clone().unwrap_or_else(|| vec![1.0 / 3.0, 2.0 / 3.0]);
            for (n, f) in splits.iter().enumerate() {
                let Some(t) = lap.time_at(f * lap.length_m()) else { continue };
                let Some(at) = lap.pos_at(t) else { continue };
                let q = to(at[0], at[1]);
                painter.circle_filled(q, 4.0, Color32::BLACK);
                painter.circle_stroke(q, 4.0, Stroke::new(1.5, Color32::WHITE));
                label_on(
                    &painter,
                    q + Vec2::new(7.0, -7.0),
                    Align2::LEFT_BOTTOM,
                    format!("S{}", n + 2),
                    prop(10.0),
                    Color32::WHITE,
                );
            }
        }
    }
    // Corners, numbered as the lap chart numbers them, from the channel the path is painted by.
    if let (Some(s), Some(cb)) = (&sess, w.color_by.as_deref()) {
        let samples = cx.series(cb, w.window_s, 200_000);
        for (n, (_, at)) in laps::corners(s, &samples).iter().enumerate() {
            let q = to(at[0], at[1]);
            label_on(
                &painter,
                q + Vec2::new(0.0, -8.0),
                Align2::CENTER_BOTTOM,
                format!("T{}", n + 1),
                prop(10.0),
                Color32::WHITE,
            );
        }
    }
    if let Some(st) = w.station {
        let q = to(st[0], st[1]);
        painter.circle_stroke(q, 5.0, Stroke::new(2.0, Color32::from_rgb(120, 200, 255)));
        if let Some(last) = pts.last() {
            painter.line_segment([q, *last], Stroke::new(1.5, Color32::from_white_alpha(170)));
        }
    }
    // Where another widget points: a plot, the lap chart.
    let origin = cx.plot_origin_us();
    if let Some(h) = state.hover.filter(|_| analyze) {
        let t = origin + (h * 1e6) as i64;
        let k = fx.partition_point(|f| f.0 <= t);
        if k > 0 && k < fx.len() && fx[k].0 - fx[k - 1].0 <= 5_000_000 {
            let (a, b) = (fx[k - 1], fx[k]);
            let u = (t - a.0) as f64 / (b.0 - a.0).max(1) as f64;
            let q = to(a.1 + (b.1 - a.1) * u, a.2 + (b.2 - a.2) * u);
            painter.circle_stroke(q, 7.0, Stroke::new(2.0, Color32::BLACK));
            painter.circle_stroke(q, 7.0, Stroke::new(1.2, Color32::WHITE));
        }
    }
    // The impact point: the trail of earlier predictions as dots, older ones fainter, so the
    // scatter shows how much the prediction has been moving. Then the one now.
    let iip = impacts(cx, w, &fx);
    if let Some((now, trail, _)) = &iip {
        let n = trail.len();
        for (k, imp) in trail.iter().enumerate() {
            let q = to(imp.at[0], imp.at[1]);
            let fresh = (k + 1) as f32 / n.max(1) as f32;
            painter.circle_filled(q, 2.0, p.bad.gamma_multiply(0.2 + 0.6 * fresh));
        }
        if let (Ok(imp), Some(&veh)) = (now, pts.last()) {
            let q = to(imp.at[0], imp.at[1]);
            painter.extend(egui::Shape::dashed_line(&[veh, q], Stroke::new(1.2, ink.gamma_multiply(0.7)), 6.0, 4.0));
            for d in [Vec2::new(7.0, 7.0), Vec2::new(7.0, -7.0)] {
                painter.line_segment([q - d, q + d], Stroke::new(4.0, Color32::BLACK));
                painter.line_segment([q - d, q + d], Stroke::new(2.0, p.bad));
            }
            label_on(&painter, q + Vec2::new(10.0, 8.0), Align2::LEFT_TOP, "IIP".into(), prop(10.0), p.bad);
        }
    }
    // The vehicle: an arrow along its heading, from the heading channel or the last stretch.
    if let (Some(&last), Some(&q)) = (fx.last(), pts.last()) {
        let measured = w
            .heading
            .as_deref()
            .and_then(|h| cx.latest(h))
            .filter(|s| s.1.is_finite() && (last.0 - s.0).abs() <= 2_000_000)
            .map(|s| s.1);
        let from_path = || {
            let back = fx.iter().rev().find(|f| laps::metres([f.1, f.2], [last.1, last.2]) > 3.0)?;
            let (dn, de) = (last.1 - back.1, (last.2 - back.2) * last.1.to_radians().cos());
            Some(de.atan2(dn).to_degrees())
        };
        match measured.or_else(from_path) {
            Some(hd) => {
                let f = Vec2::angled((hd as f32 - 90.0).to_radians());
                let side = Vec2::new(-f.y, f.x);
                let tip = q + f * 10.0;
                let shape = vec![tip, q - f * 6.0 + side * 6.0, q - f * 3.0, q - f * 6.0 - side * 6.0];
                painter.add(egui::Shape::convex_polygon(shape, p.warn, Stroke::new(1.5, Color32::BLACK)));
            }
            None => {
                painter.circle_filled(q, 6.0, p.warn);
                painter.circle_stroke(q, 6.0, Stroke::new(1.5, Color32::BLACK));
            }
        }
    }
    // What the map says in words: the recovery read-out, or the lap and the fix age.
    let words = if let Some(s) = &sess {
        let mut t = String::new();
        if let Some(l) = s.laps.last() {
            if !l.complete() {
                t = format!("lap {}, {:.0} m round", l.number, l.length_m());
            }
        }
        if let Some((tl, _, _)) = w.lat.as_deref().and_then(|l| cx.latest(l)) {
            let age = (cx.reading_us() - tl).max(0) as f64 / 1e6;
            if age >= 2.0 {
                t.push_str(&format!("{}fix {} old", if t.is_empty() { "" } else { "\n" }, age_text(age)));
            }
        }
        (!t.is_empty()).then_some((t, if fx.is_empty() { p.dim } else { Color32::WHITE }))
    } else {
        let pts3 = track(cx, w, 4000);
        // With the impact point on, distances are from the pad, where the first fix is, so
        // they agree with the trajectory views.
        let from = if w.impact { None } else { Some(centre0) };
        let mut out = recovery_text(cx, w, &pts3, from).unwrap_or(("no position data yet".into(), Color32::WHITE));
        if w.impact && w.station.is_none() {
            out.0 = out.0.replace(" from first fix,", " from pad,");
        }
        Some(out)
    };
    let words = match (&iip, words) {
        (Some((now, _, _)), Some((mut text, colour))) => {
            text.push_str("\n\n");
            let (from, what) = match (w.station, fx.first()) {
                (Some(st), _) => (st, "station"),
                (None, Some(f)) => ([f.1, f.2], "pad"),
                (None, None) => (centre0, "site"),
            };
            text.push_str(&impact_words(now, from, what));
            Some((text, colour))
        }
        (_, words) => words,
    };
    if let Some((text, colour)) = words {
        label_on(&painter, r.left_top() + Vec2::new(6.0, 6.0), Align2::LEFT_TOP, text, mono(11.0), colour);
    }
    // Legend for the painted channel: its name, unit and the values at each end.
    if let Some((i, _, lo, hi)) = &paint {
        let info = &cx.hello.channels[*i];
        let unit = view::unit(&info.unit);
        // Above the bottom line of text when the ground is a bare grid.
        let lift = if meta.is_some() { 0.0 } else { 18.0 };
        let bar = Rect::from_min_size(Pos2::new(r.max.x - 138.0, r.max.y - 30.0 - lift), Vec2::new(120.0, 7.0));
        let back = Rect::from_min_max(bar.min - Vec2::new(8.0, 20.0), Pos2::new(r.max.x - 4.0, r.max.y - 4.0 - lift));
        painter.rect_filled(back, 3.0, Color32::from_black_alpha(170));
        let n = 24;
        for k in 0..n {
            let x0 = bar.min.x + bar.width() * k as f32 / n as f32;
            let x1 = bar.min.x + bar.width() * (k + 1) as f32 / n as f32;
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, bar.min.y), Pos2::new(x1 + 0.5, bar.max.y)),
                0.0,
                ramp((k as f64 + 0.5) / n as f64),
            );
        }
        painter.text(
            bar.left_top() - Vec2::new(0.0, 3.0),
            Align2::LEFT_BOTTOM,
            if unit.is_empty() {
                view::label(info)
            } else {
                format!("{} ({unit})", view::label(info))
            },
            prop(10.0),
            Color32::WHITE,
        );
        let d = info.decimals.or(Some(end_decimals(None, hi - lo)));
        painter.text(
            bar.left_bottom() + Vec2::new(0.0, 2.0),
            Align2::LEFT_TOP,
            view::number(*lo, d),
            mono(9.5),
            Color32::from_white_alpha(220),
        );
        painter.text(
            bar.right_bottom() + Vec2::new(0.0, 2.0),
            Align2::RIGHT_TOP,
            view::number(*hi, d),
            mono(9.5),
            Color32::from_white_alpha(220),
        );
    }
    // North, scale and credit.
    let north = Pos2::new(r.max.x - 18.0, r.min.y + 22.0);
    let edge = if meta.is_some() { Color32::BLACK } else { p.background };
    painter.add(egui::Shape::convex_polygon(
        vec![north + Vec2::new(0.0, -12.0), north + Vec2::new(6.0, 6.0), north + Vec2::new(-6.0, 6.0)],
        ink,
        Stroke::new(1.0, edge),
    ));
    painter.text(north + Vec2::new(0.0, 8.0), Align2::CENTER_TOP, "N", prop(10.0), ink);
    let (km, label) = geo::scale_bar(r.width() as f64 * want / 1000.0);
    let bar = (km * 1000.0 * proj.px_per_m()) as f32;
    let y = if meta.is_some() { r.max.y - 24.0 } else { r.max.y - 26.0 };
    let x0 = r.min.x + 10.0;
    if meta.is_some() {
        painter.line_segment(
            [Pos2::new(x0, y), Pos2::new(x0 + bar, y)],
            Stroke::new(4.0, Color32::from_black_alpha(170)),
        );
    }
    painter.line_segment([Pos2::new(x0, y), Pos2::new(x0 + bar, y)], Stroke::new(2.0, ink));
    for x in [x0, x0 + bar] {
        painter.line_segment([Pos2::new(x, y - 3.0), Pos2::new(x, y + 3.0)], Stroke::new(1.5, ink));
    }
    painter.text(Pos2::new(x0 + bar + 6.0, y), Align2::LEFT_CENTER, label, mono(10.0), ink);
    if let Some(credit) = meta.as_ref().and_then(|m| m.2.credit.clone()) {
        label_on(
            &painter,
            r.right_bottom() + Vec2::new(-4.0, -4.0),
            Align2::RIGHT_BOTTOM,
            credit,
            prop(9.5),
            Color32::from_white_alpha(220),
        );
    }
    // The pointer: where it is, and the nearest fix with its time and painted value.
    if analyze {
        if let Some(pos) = resp.hover_pos() {
            let near = pts
                .iter()
                .enumerate()
                .map(|(k, q)| (k, q.distance(pos)))
                .filter(|(_, d)| *d <= 12.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| k);
            let text = match near {
                Some(k) => {
                    let f = fx[k];
                    state.hover_next = Some((f.0 - origin) as f64 / 1e6);
                    let mut t = format!("{}\n{:.6}, {:.6}", cx.when(f.0), f.1, f.2);
                    if let Some((i, vals, _, _)) = &paint {
                        if let Some(v) = vals[k] {
                            let info = &cx.hello.channels[*i];
                            t.push_str(&format!(
                                "\n{} {} {}",
                                view::label(info),
                                view::number(v, info.decimals),
                                view::unit(&info.unit)
                            ));
                        }
                    }
                    if let Some(s) = &sess {
                        if let Some(l) = s.lap_at(f.0).map(|j| &s.laps[j]) {
                            if let Some(d) = l.dist_at(f.0) {
                                t.push_str(&format!("\nlap {}, {:.0} m round", l.number, d));
                            }
                        }
                    }
                    t
                }
                None => {
                    let g = proj.unproject(pos);
                    format!("{:.6}, {:.6}", g[0], g[1])
                }
            };
            let anchor = if pos.x > r.center().x {
                Align2::RIGHT_BOTTOM
            } else {
                Align2::LEFT_BOTTOM
            };
            label_on(
                &painter,
                pos + Vec2::new(if pos.x > r.center().x { -12.0 } else { 12.0 }, -10.0),
                anchor,
                text,
                mono(10.5),
                Color32::WHITE,
            );
        }
        if cam.zoom != 1.0 || cam.east != 0.0 || cam.north != 0.0 {
            painter.text(
                r.right_top() + Vec2::new(-34.0, 6.0),
                Align2::RIGHT_TOP,
                tr("double-click to reset"),
                prop(10.0),
                Color32::from_white_alpha(200),
            );
        }
    }
}

/// The impact point in words: the model, how far and which way from `from`, and how long to
/// the ground. Or why there is none.
pub(super) fn impact_words(now: &Result<Impact, impact::Why>, from: [f64; 2], what: &str) -> String {
    match now {
        Ok(imp) => {
            let (d, b) = range_bearing(from, imp.at);
            let dist = if d < 1000.0 {
                format!("{d:.0} m")
            } else {
                format!("{:.2} km", d / 1000.0)
            };
            format!(
                "impact point ({})\n{dist} from {what}, bearing {b:03.0}°, {:.0} s to ground\nfrom fixes {:.1} s apart",
                imp.model.describe(),
                imp.to_ground_s,
                imp.baseline_s
            )
        }
        Err(why) => why.describe().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_projections_go_there_and_back() {
        let c = Pos2::new(200.0, 150.0);
        let local = Proj::Local {
            lat0: 42.07,
            lon0: -84.244,
            px_per_m: 0.8,
            c,
        };
        let (z, lat, lon) = (16, 42.07, -84.244);
        let (cwx, cwy) = merc(lat, lon, z);
        let m_per_world_px = 156_543.033_92 * lat.to_radians().cos() / 2f64.powi(z as i32);
        let tiles = Proj::Merc {
            z,
            s: 1.3,
            cwx,
            cwy,
            c,
            m_per_world_px,
        };
        for proj in [local, tiles] {
            let q = proj.project(42.0712, -84.2421);
            let g = proj.unproject(q);
            assert!((g[0] - 42.0712).abs() < 1e-6 && (g[1] + 84.2421).abs() < 1e-6, "{g:?}");
            // 100 m north is 100 m worth of points up the screen, in either projection.
            let a = proj.project(42.07, -84.244);
            let b = proj.project(42.07 + 100.0 / M_PER_DEG, -84.244);
            let want = 100.0 * proj.px_per_m() as f32;
            assert!((a.y - b.y - want).abs() < want * 0.01, "{} vs {want}", a.y - b.y);
        }
    }

    #[test]
    fn the_colour_ramp_rises_in_lightness_and_keeps_clear_of_status_colours() {
        assert_eq!(ramp(0.0), Color32::from_rgb(88, 62, 168));
        assert_eq!(ramp(1.0), Color32::from_rgb(226, 246, 255));
        assert_eq!(ramp(f64::NAN), ramp(0.0));
        let light = |c: Color32| 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
        let mut last = -1.0;
        for k in 0..=40 {
            let c = ramp(k as f64 / 40.0);
            assert!(light(c) > last, "lightness falls at {k}/40");
            last = light(c);
            // Red, amber and green mean a limit on this console: no step of the ramp is one.
            let (r, g, b) = (c.r() as i32, c.g() as i32, c.b() as i32);
            assert!(!(r > g + 60 && r > b + 60), "{c:?} reads as red or amber");
            assert!(!(g > r + 60 && g > b + 60), "{c:?} reads as green");
        }
        assert_eq!(round_m(37.0), 50.0);
        assert_eq!(round_m(120.0), 200.0);
    }
}

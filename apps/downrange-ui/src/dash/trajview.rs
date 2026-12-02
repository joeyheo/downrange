//! The flight path in three dimensions around the pad, or from the side: height against
//! distance from the pad. Marks the pad, each change of the flight computer's state, apogee,
//! the landing, and the impact point when the layout asks for it. Analysing, the 3-D view
//! turns and zooms, the side view answers the pointer, and either can be switched to the other.

use super::mapview::{fixes, fixes3, impact_words, impacts};
use super::*;
use downrange_ui::impact::Fix;

/// Points of the path in metres east, north and up from the pad, with their times.
struct Path {
    t: Vec<i64>,
    enu: Vec<V3>,
    /// The pad: the station if the layout gives one, else the first fix. Altitude from the
    /// first fix.
    pad: [f64; 3],
    pad_name: &'static str,
}

fn path(cx: &Ctx<'_>, w: &Widget) -> (Path, Vec<Fix>, Vec<(i64, f64, f64)>) {
    let fx = fixes(cx, w, 6000);
    let f3 = fixes3(cx, w, &fx);
    let (pad, pad_name) = match (w.station, f3.first()) {
        (Some(s), Some(f)) => ([s[0], s[1], f.3], "station"),
        (Some(s), None) => ([s[0], s[1], 0.0], "station"),
        (None, Some(f)) => ([f.1, f.2, f.3], "pad"),
        (None, None) => ([0.0; 3], "pad"),
    };
    let enu = f3.iter().map(|f| geo::enu_m(pad, [f.1, f.2, f.3])).collect();
    let t = f3.iter().map(|f| f.0).collect();
    (Path { t, enu, pad, pad_name }, f3, fx)
}

/// State changes of the widget's `channel`: (time, new state name).
fn events(cx: &Ctx<'_>, w: &Widget) -> Vec<(i64, String)> {
    let Some(name) = w.channel.as_deref() else { return Vec::new() };
    let Some(i) = cx.ch(name) else { return Vec::new() };
    let info = &cx.hello.channels[i];
    let mut out = Vec::new();
    let mut prev: Option<f64> = None;
    for (t, v) in cx.series(name, w.window_s, 200_000) {
        if prev.is_some_and(|p| p != v) {
            out.push((t, info.state_name(v).map(view::state).unwrap_or_else(|| view::number(v, info.decimals))));
        }
        prev = Some(v);
    }
    out
}

/// The path point at time `t`, by linear interpolation between fixes.
fn at_time(p: &Path, t: i64) -> Option<V3> {
    let k = p.t.partition_point(|x| *x <= t);
    if k == 0 || k >= p.t.len() {
        return None;
    }
    let (a, b) = (p.enu[k - 1], p.enu[k]);
    let u = (t - p.t[k - 1]) as f64 / (p.t[k] - p.t[k - 1]).max(1) as f64;
    Some([a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u])
}

fn metres_text(m: f64) -> String {
    let m = if m.abs() < 0.5 { 0.0 } else { m };
    if m.abs() >= 10_000.0 {
        format!("{:.1} km", m / 1000.0)
    } else {
        format!("{m:.0} m")
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn trajectory(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    cx: &Ctx<'_>,
    w: &Widget,
    r: Rect,
    cam: Camera,
    key: (usize, usize),
    state: &mut DashState,
) {
    let p = pal();
    let painter = painter.with_clip_rect(r);
    let (pth, _f3, fx) = path(cx, w);
    if pth.enu.is_empty() {
        painter.text(r.center(), Align2::CENTER_CENTER, "no position data", prop(13.0), p.dim);
        return;
    }
    // Switch between the 3-D view and the side view.
    // The layout's choice, switched by a click while analysing.
    let side = w.side != state.side_views.contains(&key);
    if cx.analyze() {
        let label = if side { "3-D view" } else { "side view" };
        let g = painter.layout_no_wrap(label.into(), prop(10.5), p.accent);
        let rect = Rect::from_min_size(r.left_top() + Vec2::new(2.0, 2.0), g.size() + Vec2::new(10.0, 6.0));
        let resp = ui.interact(rect, ui.scope_id().with(("side", key.0, key.1)), Sense::click());
        painter.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, if resp.hovered() { p.accent } else { p.grid }),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + Vec2::new(5.0, 3.0), g, p.accent);
        if resp.clicked() {
            if side {
                state.side_views.remove(&key);
            } else {
                state.side_views.insert(key);
            }
        }
    }
    let evs = events(cx, w);
    let apex = (0..pth.enu.len()).max_by(|&a, &b| pth.enu[a][2].total_cmp(&pth.enu[b][2])).unwrap_or(0);
    let iip = impacts(cx, w, &fx);
    // The words: where it is now and, with the impact point on, where it would come down.
    let last = pth.enu[pth.enu.len() - 1];
    let peak = pth.enu[apex][2];
    let mut text = format!(
        "up {}  (apogee {})\n{} from {}, bearing {:03.0}°",
        metres_text(last[2]),
        metres_text(peak),
        metres_text((last[0] * last[0] + last[1] * last[1]).sqrt()),
        pth.pad_name,
        last[0].atan2(last[1]).to_degrees().rem_euclid(360.0)
    );
    if let Some((now, _, _)) = &iip {
        text.push('\n');
        text.push_str(&impact_words(now, [pth.pad[0], pth.pad[1]], pth.pad_name));
    }
    let words = painter.layout_no_wrap(text, mono(10.5), p.text);
    let room = Rect::from_min_max(r.min, Pos2::new(r.max.x, r.max.y - words.size().y - 4.0));
    if side {
        side_view(ui, &painter, cx, room, &pth, &evs, apex, iip.as_ref().and_then(|i| i.0.ok()), state);
    } else {
        three_d(&painter, cx, w, r, &cam, &pth, &evs, apex, iip.as_ref());
    }
    painter.galley(r.left_bottom() + Vec2::new(2.0, -2.0 - words.size().y), words, p.text);
}

#[allow(clippy::too_many_arguments)]
fn three_d(
    painter: &egui::Painter,
    cx: &Ctx<'_>,
    w: &Widget,
    r: Rect,
    cam: &Camera,
    pth: &Path,
    evs: &[(i64, String)],
    apex: usize,
    iip: Option<&(
        Result<downrange_ui::impact::Impact, downrange_ui::impact::Why>,
        Vec<downrange_ui::impact::Impact>,
        f64,
    )>,
) {
    let p = pal();
    let enu = &pth.enu;
    // One scale for all three axes, so shapes are true. The impact points count too.
    let to_enu = |at: [f64; 2]| geo::enu_m(pth.pad, [at[0], at[1], pth.pad[2]]);
    let mut extent = enu.iter().fold(1.0f64, |m, v| m.max(v[0].abs()).max(v[1].abs()).max(v[2].abs()));
    if let Some((Ok(imp), _, _)) = iip {
        let g = to_enu(imp.at);
        extent = extent.max(g[0].abs()).max(g[1].abs());
    }
    let grid_step = {
        let mag = 10f64.powf((extent / 2.0).log10().floor());
        [1.0, 2.0, 5.0, 10.0].iter().map(|k| k * mag).rfind(|s| *s <= extent / 2.0).unwrap_or(mag)
    };
    let s = 1.0 / extent;
    let lift = -0.5;
    let to = |v: V3| [v[0] * s, v[1] * s, v[2] * s + lift];
    let n = (extent / grid_step).floor() as i32;
    for k in -n..=n {
        let d = k as f64 * grid_step;
        let stroke = Stroke::new(1.0, p.grid.gamma_multiply(if k == 0 { 1.0 } else { 0.5 }));
        line3(painter, r, cam, to([d, -extent, 0.0]), to([d, extent, 0.0]), stroke);
        line3(painter, r, cam, to([-extent, d, 0.0]), to([extent, d, 0.0]), stroke);
    }
    if let Some((px, _)) = to_px(r, cam, to([0.0, extent * 0.95, 0.0])) {
        painter.text(px, Align2::CENTER_BOTTOM, "N", prop(11.0), p.dim);
    }
    if let Some((px, _)) = to_px(r, cam, to([extent * 0.95, 0.0, 0.0])) {
        painter.text(px, Align2::CENTER_BOTTOM, format!("grid {}", metres_text(grid_step)), prop(10.0), p.dim);
    }
    // The pad.
    if let Some((px, _)) = to_px(r, cam, to([0.0, 0.0, 0.0])) {
        painter.circle_stroke(px, 5.0, Stroke::new(1.5, p.text));
        painter.text(px + Vec2::new(7.0, 2.0), Align2::LEFT_TOP, pth.pad_name, prop(10.0), p.text);
    }
    // Ground shadow, then the path: bright going up, lighter coming down.
    let shadow: Vec<V3> = enu.iter().map(|v| to([v[0], v[1], 0.0])).collect();
    poly3(painter, r, cam, &shadow, Stroke::new(1.0, p.dim.gamma_multiply(0.6)));
    let path: Vec<V3> = enu.iter().map(|v| to(*v)).collect();
    poly3(painter, r, cam, &path[..=apex], Stroke::new(2.0, p.track));
    poly3(painter, r, cam, &path[apex..], Stroke::new(1.4, p.track.gamma_multiply(0.6)));
    // Events on the path, labelled, skipping labels that would land on another.
    let mut placed: Vec<Pos2> = to_px(r, cam, to([0.0, 0.0, 0.0])).map(|q| q.0).into_iter().collect();
    let mut mark = |v: V3, text: String, colour: Color32| {
        if let Some((px, _)) = to_px(r, cam, to(v)) {
            painter.circle_filled(px, 3.0, colour);
            if placed.iter().all(|q| q.distance(px) > 34.0) {
                painter.text(px + Vec2::new(6.0, -2.0), Align2::LEFT_BOTTOM, text, prop(10.0), colour);
                placed.push(px);
            }
        }
    };
    mark(enu[apex], format!("apogee {}", metres_text(enu[apex][2])), p.text);
    for (t, name) in evs {
        if let Some(v) = at_time(pth, *t) {
            mark(v, name.clone(), p.dim);
        }
    }
    // The impact point on the ground: the trail, and the one now with a line from the vehicle.
    if let Some((now, trail, _)) = iip {
        for imp in trail {
            if let Some((px, _)) = to_px(r, cam, to(to_enu(imp.at))) {
                painter.circle_filled(px, 1.6, p.bad.gamma_multiply(0.45));
            }
        }
        if let Ok(imp) = now {
            let g = to_enu(imp.at);
            let last = enu[enu.len() - 1];
            if let (Some((a, _)), Some((b, _))) = (to_px(r, cam, to(last)), to_px(r, cam, to(g))) {
                painter.extend(egui::Shape::dashed_line(&[a, b], Stroke::new(1.0, p.bad.gamma_multiply(0.7)), 5.0, 4.0));
                for d in [Vec2::new(5.0, 5.0), Vec2::new(5.0, -5.0)] {
                    painter.line_segment([b - d, b + d], Stroke::new(2.0, p.bad));
                }
                painter.text(b + Vec2::new(7.0, 0.0), Align2::LEFT_CENTER, "IIP", prop(10.0), p.bad);
            }
        }
    }
    // The vehicle, a drop line to the ground, and its axes when the layout has an attitude.
    let last = enu[enu.len() - 1];
    line3(painter, r, cam, to(last), to([last[0], last[1], 0.0]), Stroke::new(1.0, p.dim));
    if let Some((px, _)) = to_px(r, cam, to(last)) {
        painter.circle_filled(px, 4.5, p.warn);
    }
    if let Some(q) = quat_of(cx, w) {
        body_axes(painter, r, cam, to(last), q, 0.12);
    }
}

#[allow(clippy::too_many_arguments)]
fn side_view(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    cx: &Ctx<'_>,
    r: Rect,
    pth: &Path,
    evs: &[(i64, String)],
    apex: usize,
    iip_now: Option<downrange_ui::impact::Impact>,
    state: &mut DashState,
) {
    let p = pal();
    // Distance from the pad along the line to where the vehicle went furthest, so drifting
    // back towards the pad reads as coming back.
    let far = pth
        .enu
        .iter()
        .max_by(|a, b| (a[0].hypot(a[1])).total_cmp(&b[0].hypot(b[1])))
        .copied()
        .unwrap_or([1.0, 0.0, 0.0]);
    let dir = {
        let n = far[0].hypot(far[1]);
        if n > 1.0 {
            [far[0] / n, far[1] / n]
        } else {
            [1.0, 0.0]
        }
    };
    let along = |v: V3| v[0] * dir[0] + v[1] * dir[1];
    let xs: Vec<f64> = pth.enu.iter().map(|v| along(*v)).collect();
    let iip_x = iip_now.map(|i| along(geo::enu_m(pth.pad, [i.at[0], i.at[1], pth.pad[2]])));
    let (mut x0, mut x1) = xs.iter().chain(iip_x.iter()).fold((0.0f64, 0.0f64), |(a, b), x| (a.min(*x), b.max(*x)));
    let pad = ((x1 - x0) * 0.08).max(20.0);
    x0 -= pad;
    x1 += pad;
    let top = pth.enu.iter().fold(10.0f64, |m, v| m.max(v[2])) * 1.08;
    let plot = Rect::from_min_max(r.min + Vec2::new(44.0, 26.0), r.max - Vec2::new(8.0, 30.0));
    if plot.width() < 40.0 || plot.height() < 30.0 {
        return;
    }
    let px = |x: f64, z: f64| {
        Pos2::new(
            plot.min.x + ((x - x0) / (x1 - x0)) as f32 * plot.width(),
            plot.max.y - (z / top) as f32 * plot.height(),
        )
    };
    // Axes with round steps.
    let step_z = super::mapview::round_m(top / 5.0);
    let mut z = 0.0;
    while z <= top {
        let y = px(x0, z).y;
        painter.line_segment(
            [Pos2::new(plot.min.x, y), Pos2::new(plot.max.x, y)],
            Stroke::new(1.0, p.grid.gamma_multiply(if z == 0.0 { 1.4 } else { 0.6 })),
        );
        painter.text(Pos2::new(plot.min.x - 4.0, y), Align2::RIGHT_CENTER, metres_text(z), mono(9.5), p.dim);
        z += step_z;
    }
    let step_x = super::mapview::round_m((x1 - x0) / 5.0);
    let mut x = (x0 / step_x).ceil() * step_x;
    while x <= x1 {
        let q = px(x, 0.0);
        painter.line_segment(
            [Pos2::new(q.x, plot.min.y), Pos2::new(q.x, plot.max.y)],
            Stroke::new(1.0, p.grid.gamma_multiply(0.4)),
        );
        painter.text(Pos2::new(q.x, plot.max.y + 3.0), Align2::CENTER_TOP, metres_text(x), mono(9.5), p.dim);
        x += step_x;
    }
    painter.text(
        plot.left_top() - Vec2::new(0.0, 4.0),
        Align2::LEFT_BOTTOM,
        "height above the pad",
        prop(10.0),
        p.dim,
    );
    painter.text(
        Pos2::new(plot.max.x, plot.max.y + 14.0),
        Align2::RIGHT_TOP,
        "distance from the pad, along the flight",
        prop(10.0),
        p.dim,
    );
    // The path, bright up to apogee and lighter after.
    let pts: Vec<Pos2> = pth.enu.iter().zip(&xs).map(|(v, x)| px(*x, v[2])).collect();
    painter.add(egui::Shape::line(pts[..=apex].to_vec(), Stroke::new(2.0, p.track)));
    painter.add(egui::Shape::line(pts[apex..].to_vec(), Stroke::new(1.4, p.track.gamma_multiply(0.6))));
    let mut placed: Vec<Pos2> = vec![px(0.0, 0.0)];
    let mut mark = |q: Pos2, text: String, colour: Color32| {
        painter.circle_filled(q, 3.0, colour);
        if placed.iter().all(|o| o.distance(q) > 34.0) {
            // Right of the point, or left of it when that would run past the widget's edge.
            let width = painter.layout_no_wrap(text.clone(), prop(10.0), colour).size().x;
            if q.x + 5.0 + width > r.max.x - 4.0 {
                painter.text(q + Vec2::new(-5.0, -3.0), Align2::RIGHT_BOTTOM, text, prop(10.0), colour);
            } else {
                painter.text(q + Vec2::new(5.0, -3.0), Align2::LEFT_BOTTOM, text, prop(10.0), colour);
            }
            placed.push(q);
        }
    };
    mark(pts[apex], format!("apogee {}", metres_text(pth.enu[apex][2])), p.text);
    for (t, name) in evs {
        if let Some(v) = at_time(pth, *t) {
            mark(px(along(v), v[2]), name.clone(), p.dim);
        }
    }
    let q0 = px(0.0, 0.0);
    painter.circle_stroke(q0, 4.0, Stroke::new(1.5, p.text));
    painter.text(q0 + Vec2::new(0.0, -6.0), Align2::CENTER_BOTTOM, pth.pad_name, prop(10.0), p.text);
    if let (Some(xi), Some(&veh)) = (iip_x, pts.last()) {
        let q = px(xi, 0.0);
        painter.extend(egui::Shape::dashed_line(&[veh, q], Stroke::new(1.0, p.bad.gamma_multiply(0.7)), 5.0, 4.0));
        for d in [Vec2::new(5.0, 5.0), Vec2::new(5.0, -5.0)] {
            painter.line_segment([q - d, q + d], Stroke::new(2.0, p.bad));
        }
        painter.text(q + Vec2::new(0.0, -8.0), Align2::CENTER_BOTTOM, "IIP", prop(10.0), p.bad);
    }
    if let Some(&veh) = pts.last() {
        painter.circle_filled(veh, 4.5, p.warn);
    }
    // The pointer: the nearest point's time and height, shared with the other widgets.
    let origin = cx.plot_origin_us();
    if cx.analyze() {
        let resp = ui.interact(plot, ui.scope_id().with(("side-plot", r.min.x as i32, r.min.y as i32)), Sense::hover());
        if let Some(pos) = resp.hover_pos() {
            if let Some(k) = (0..pts.len())
                .filter(|&k| pts[k].distance(pos) < 14.0)
                .min_by(|&a, &b| pts[a].distance(pos).total_cmp(&pts[b].distance(pos)))
            {
                state.hover_next = Some((pth.t[k] - origin) as f64 / 1e6);
                label_on(
                    painter,
                    pts[k] + Vec2::new(10.0, 10.0),
                    Align2::LEFT_TOP,
                    format!("{}\nup {}, {} along", cx.when(pth.t[k]), metres_text(pth.enu[k][2]), metres_text(xs[k])),
                    mono(10.5),
                    Color32::WHITE,
                );
            }
        } else if let Some(h) = state.hover {
            if let Some(v) = at_time(pth, origin + (h * 1e6) as i64) {
                let q = px(along(v), v[2]);
                painter.circle_stroke(q, 6.0, Stroke::new(1.2, p.text));
            }
        }
    }
}

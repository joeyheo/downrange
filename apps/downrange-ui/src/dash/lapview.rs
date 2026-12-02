//! The lap chart: every lap with its sector times, and two laps against distance round the
//! lap. The time one gains or loses on the other at each point, and channels such as speed,
//! throttle and brake for both, so a team can see where the time went. Analysing, a click on
//! a lap picks it, a right-click picks the lap to compare against, and the pointer shows the
//! same point on the map and in the plots.

use super::mapview::{fixes, session};
use super::*;
use downrange_ui::laps::{self, Lap};

/// Fastest lap and sectors, the colour timing screens use for it.
const PURPLE: Color32 = Color32::from_rgb(181, 128, 255);

/// "58.21" or "1:02.34".
pub(super) fn lap_time_text(s: f64) -> String {
    // Rounded to hundredths first, so 119.999 reads 2:00.00 and never 1:60.00.
    let cs = (s * 100.0).round() as u64;
    if cs >= 6000 {
        format!("{}:{:02}.{:02}", cs / 6000, cs % 6000 / 100, cs % 100)
    } else {
        format!("{}.{:02}", cs / 100, cs % 100)
    }
}

/// The lap a default pick lands on: the lap being driven once it is under way, else the last.
fn default_a(laps: &[Lap]) -> Option<usize> {
    let running = laps.iter().position(|l| !l.complete()).filter(|&k| laps[k].progress() >= 0.15);
    running.or_else(|| (0..laps.len()).rev().find(|&k| laps[k].complete()))
}

/// The lap to compare against: the fastest usable lap that is not `a`.
fn default_b(laps: &[Lap], a: Option<usize>) -> Option<usize> {
    (0..laps.len())
        .filter(|&k| Some(k) != a && laps[k].usable())
        .min_by(|&x, &y| laps[x].time_s().partial_cmp(&laps[y].time_s()).unwrap())
}

/// A sample's value at a share of the lap: the nearest sample, never one made up between two.
fn nearest(trace: &[(f64, f64)], f: f64, within: f64) -> Option<f64> {
    let k = trace.partition_point(|s| s.0 < f);
    [k.checked_sub(1), Some(k)]
        .into_iter()
        .flatten()
        .filter_map(|j| trace.get(j))
        .filter(|s| (s.0 - f).abs() <= within)
        .min_by(|a, b| (a.0 - f).abs().total_cmp(&(b.0 - f).abs()))
        .map(|s| s.1)
}

pub(super) fn laps_widget(ui: &mut egui::Ui, painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect, key: (usize, usize), state: &mut DashState) {
    let p = pal();
    let painter = painter.with_clip_rect(r);
    let fx = fixes(cx, w, 200_000);
    let Some(sess) = session(cx, w, &fx) else {
        painter.text(
            r.center(),
            Align2::CENTER_CENTER,
            "needs lap = \"<lap counter channel>\"",
            prop(12.0),
            p.dim,
        );
        return;
    };
    if sess.laps.is_empty() {
        let why = if fx.is_empty() {
            "no position fixes yet"
        } else {
            "no laps yet: a lap starts where the lap counter goes up"
        };
        painter.text(r.center(), Align2::CENTER_CENTER, why, prop(12.0), p.dim);
        return;
    }
    let analyze = cx.analyze();
    let id = ui.scope_id().with(("laps", key.0, key.1));
    let resp = ui.interact(r, id, if analyze { Sense::click() } else { Sense::hover() });
    let pick = state.lap_pick.entry(key).or_default();
    let find = |s: Option<i64>| s.and_then(|t| sess.laps.iter().position(|l| l.start_us == t));
    let a = find(pick.0).or_else(|| default_a(&sess.laps));
    let b = find(pick.1).filter(|k| Some(*k) != a).or_else(|| default_b(&sess.laps, a));
    let splits = w.sectors.clone().unwrap_or_else(|| vec![1.0 / 3.0, 2.0 / 3.0]);
    let nsec = splits.len() + 1;
    let a_col = series_color(0);
    let b_col = p.text.gamma_multiply(0.45);

    // The list of laps, newest first, beside the chart when there is room.
    let list_w = if r.width() >= 560.0 {
        (r.width() * 0.34).clamp(230.0, 330.0)
    } else {
        0.0
    };
    let mut rows: Vec<(Rect, i64)> = Vec::new();
    if list_w > 0.0 {
        let font = mono(11.0);
        let row_h = 18.0;
        let col_lap = r.min.x + 22.0;
        let col_time = r.min.x + 56.0;
        // With room, how far each lap is off the best, as timing screens show it.
        let show_gap = list_w >= 280.0;
        let col_gap = r.min.x + 160.0;
        let sec0 = if show_gap { 166.0 } else { 118.0 };
        let col_sec0 = r.min.x + sec0;
        let sec_w = ((list_w - sec0) / nsec as f32).max(36.0);
        let head_y = r.min.y;
        painter.text(Pos2::new(col_lap, head_y), Align2::LEFT_TOP, "Lap", prop(10.5), p.dim);
        painter.text(Pos2::new(col_time, head_y), Align2::LEFT_TOP, "Time", prop(10.5), p.dim);
        if show_gap {
            painter.text(Pos2::new(col_gap, head_y), Align2::RIGHT_TOP, "Gap", prop(10.5), p.dim);
        }
        for s in 0..nsec {
            painter.text(
                Pos2::new(col_sec0 + sec_w * (s as f32 + 1.0) - 6.0, head_y),
                Align2::RIGHT_TOP,
                format!("S{}", s + 1),
                prop(10.5),
                p.dim,
            );
        }
        let sector_times: Vec<Option<Vec<f64>>> = sess
            .laps
            .iter()
            .map(|l| l.usable().then(|| laps::sectors(l, &splits)).flatten())
            .collect();
        let best_lap = sess.best();
        let best_sec: Vec<Option<f64>> = (0..nsec)
            .map(|s| sector_times.iter().flatten().map(|v| v[s]).min_by(|x, y| x.total_cmp(y)))
            .collect();
        let mut y = head_y + row_h;
        for k in (0..sess.laps.len()).rev() {
            if y + row_h > r.max.y {
                break;
            }
            let lap = &sess.laps[k];
            let row = Rect::from_min_size(Pos2::new(r.min.x, y - 1.0), Vec2::new(list_w, row_h));
            rows.push((row, lap.start_us));
            if Some(k) == a {
                painter.rect_filled(row, 2.0, a_col.gamma_multiply(0.16));
                painter.text(Pos2::new(r.min.x + 4.0, y), Align2::LEFT_TOP, "A", prop(10.5), a_col);
            } else if Some(k) == b {
                painter.rect_filled(row, 2.0, Color32::from_white_alpha(12));
                painter.text(Pos2::new(r.min.x + 4.0, y), Align2::LEFT_TOP, "B", prop(10.5), p.text);
            }
            painter.text(Pos2::new(col_lap, y), Align2::LEFT_TOP, lap.number.to_string(), font.clone(), p.text);
            match lap.time_s() {
                Some(t) => {
                    let colour = if Some(k) == best_lap { PURPLE } else { p.text };
                    painter.text(Pos2::new(col_time, y), Align2::LEFT_TOP, lap_time_text(t), font.clone(), colour);
                    let best_t = best_lap.and_then(|b| sess.laps[b].time_s());
                    if let (true, Some(bt), true) = (show_gap, best_t, lap.usable()) {
                        let (text, colour) = if Some(k) == best_lap {
                            ("best".to_string(), PURPLE)
                        } else {
                            (format!("+{:.2}", t - bt), p.text)
                        };
                        painter.text(Pos2::new(col_gap, y), Align2::RIGHT_TOP, text, font.clone(), colour);
                    }
                }
                None => {
                    let so_far = (cx.now_us - lap.start_us).max(0) as f64 / 1e6;
                    painter.text(Pos2::new(col_time, y), Align2::LEFT_TOP, lap_time_text(so_far), font.clone(), p.dim);
                }
            }
            match &sector_times[k] {
                Some(st) => {
                    for (s, v) in st.iter().enumerate() {
                        let colour = if best_sec[s].is_some_and(|b| (b - v).abs() < 0.005) {
                            PURPLE
                        } else {
                            p.text
                        };
                        painter.text(
                            Pos2::new(col_sec0 + sec_w * (s as f32 + 1.0) - 6.0, y),
                            Align2::RIGHT_TOP,
                            format!("{v:.2}"),
                            font.clone(),
                            colour,
                        );
                    }
                }
                None if lap.complete() => {
                    // Complete, but a gap in the fixes: its distance round the lap is not trusted.
                    painter.text(Pos2::new(col_sec0, y), Align2::LEFT_TOP, "gap in the fixes", prop(10.0), p.warn);
                }
                None => {
                    painter.text(Pos2::new(col_sec0, y), Align2::LEFT_TOP, "running", prop(10.0), p.dim);
                }
            }
            y += row_h;
        }
        painter.line_segment(
            [Pos2::new(r.min.x + list_w + 5.0, r.min.y), Pos2::new(r.min.x + list_w + 5.0, r.max.y)],
            Stroke::new(1.0, p.grid),
        );
    }
    if analyze {
        if let Some(pos) = resp.interact_pointer_pos() {
            if let Some((_, start)) = rows.iter().find(|(rr, _)| rr.contains(pos)) {
                if resp.clicked() {
                    pick.0 = Some(*start);
                } else if resp.secondary_clicked() {
                    pick.1 = Some(*start);
                }
            }
        }
    }

    // The chart: delta, then one strip per channel, against distance round the lap.
    let cr = Rect::from_min_max(Pos2::new(r.min.x + list_w + if list_w > 0.0 { 14.0 } else { 0.0 }, r.min.y), r.max);
    let Some(la) = a.map(|k| &sess.laps[k]) else {
        painter.text(cr.center(), Align2::CENTER_CENTER, "no lap to show yet", prop(12.0), p.dim);
        return;
    };
    let lb = b.map(|k| &sess.laps[k]);
    // Header: which laps, and how far apart they are.
    let a_text = match la.time_s() {
        Some(t) => format!("Lap {}  {}", la.number, lap_time_text(t)),
        None => format!("Lap {}  running", la.number),
    };
    let head = painter.text(cr.left_top(), Align2::LEFT_TOP, &a_text, mono(11.5), a_col);
    let mut x = head.max.x + 16.0;
    if let Some(lb) = lb {
        let b_text = format!("vs lap {}  {}", lb.number, lb.time_s().map_or("".into(), lap_time_text));
        let placed = painter.text(Pos2::new(x, cr.min.y), Align2::LEFT_TOP, b_text, mono(11.5), p.text);
        x = placed.max.x + 16.0;
        // Complete: the lap time apart. Running: how far apart they are at this point.
        let apart = match (la.time_s(), lb.time_s()) {
            (Some(ta), Some(tb)) => Some((ta - tb, String::new())),
            _ => {
                let f = la.progress();
                la.elapsed_at_frac(f)
                    .zip(lb.elapsed_at_frac(f))
                    .filter(|_| f > 0.0)
                    .map(|(ta, tb)| (ta - tb, format!(" at {:.0} m", la.length_m())))
            }
        };
        if let Some((d, at)) = apart {
            painter.text(
                Pos2::new(x, cr.min.y),
                Align2::LEFT_TOP,
                format!("{d:+.2} s{at}"),
                mono(11.5),
                if d > 0.0 { p.bad } else { p.good },
            );
        }
    }
    painter.text(
        cr.right_top(),
        Align2::RIGHT_TOP,
        format!("timed by the {}", sess.timed_by),
        prop(10.0),
        p.dim,
    );
    let plot = Rect::from_min_max(Pos2::new(cr.min.x, cr.min.y + 34.0), Pos2::new(cr.max.x, cr.max.y - 16.0));
    if plot.height() < 40.0 || plot.width() < 80.0 {
        return;
    }
    let names: Vec<&str> = w.channels.iter().map(String::as_str).take(4).collect();
    // Weights: delta 0.8, the first channel 1.4, the rest 1.
    let weights: Vec<f32> = std::iter::once(0.8)
        .chain(names.iter().enumerate().map(|(k, _)| if k == 0 { 1.4 } else { 1.0 }))
        .collect();
    let total: f32 = weights.iter().sum();
    let gap = 6.0;
    let usable_h = plot.height() - gap * (weights.len() as f32 - 1.0);
    let mut strips = Vec::new();
    let mut y = plot.min.y;
    for wt in &weights {
        let h = usable_h * wt / total;
        strips.push(Rect::from_min_size(Pos2::new(plot.min.x, y), Vec2::new(plot.width(), h)));
        y += h + gap;
    }
    let fx_of = |f: f64| plot.min.x + (f.clamp(0.0, 1.0) as f32) * plot.width();
    // Sector edges through every strip, and the sector names along the top.
    let mut edges = vec![0.0];
    edges.extend(splits.iter().copied());
    edges.push(1.0);
    for (s, e) in edges.windows(2).enumerate() {
        if s > 0 {
            painter.line_segment(
                [Pos2::new(fx_of(e[0]), plot.min.y), Pos2::new(fx_of(e[0]), plot.max.y)],
                Stroke::new(1.0, p.grid),
            );
        }
        painter.text(
            Pos2::new((fx_of(e[0]) + fx_of(e[1])) / 2.0, plot.min.y - 2.0),
            Align2::CENTER_BOTTOM,
            format!("S{}", s + 1),
            prop(10.0),
            p.dim,
        );
    }
    // Pointer, or a time pointed at elsewhere that falls in lap A.
    let origin = cx.plot_origin_us();
    let mut cursor: Option<f64> = None;
    if analyze {
        if let Some(pos) = resp.hover_pos().filter(|q| plot.contains(*q)) {
            let f = ((pos.x - plot.min.x) / plot.width()) as f64;
            cursor = Some(f);
            if let Some(t) = la.time_at(f * la.whole_m()) {
                state.hover_next = Some((t - origin) as f64 / 1e6);
            }
        } else if let Some(h) = state.hover {
            cursor = la.frac_at(origin + (h * 1e6) as i64);
        }
    }
    let line = |pts: &[Pos2], colour: Color32, width: f32| {
        if pts.len() >= 2 {
            painter.add(egui::Shape::line(pts.to_vec(), Stroke::new(width, colour)));
        }
    };
    // Delta strip.
    // Every strip has its name in a band above the trace, so the two never overlap.
    const BAND: f32 = 14.0;
    let band = |st: Rect| Rect::from_min_max(st.min + Vec2::new(0.0, BAND), st.max);
    let ds = band(strips[0]);
    painter.rect_stroke(ds, 0.0, Stroke::new(1.0, p.grid), egui::StrokeKind::Inside);
    painter.text(
        strips[0].left_top() + Vec2::new(1.0, 0.0),
        Align2::LEFT_TOP,
        "Time delta (s)",
        prop(10.0),
        p.dim,
    );
    match lb {
        Some(lb) => {
            let d = laps::delta(la, lb, (plot.width() as usize / 2).clamp(50, 600));
            let m = d.iter().map(|q| q.1.abs()).fold(0.1f64, f64::max) * 1.15;
            let y_of = |v: f64| ds.center().y - (v / m) as f32 * (ds.height() / 2.0 - 3.0);
            painter.line_segment(
                [Pos2::new(ds.min.x, ds.center().y), Pos2::new(ds.max.x, ds.center().y)],
                Stroke::new(1.0, p.dim.gamma_multiply(0.6)),
            );
            for q in d.windows(2) {
                let (x0, x1) = (fx_of(q[0].0), fx_of(q[1].0));
                let (y0, y1) = (y_of(q[0].1), y_of(q[1].1));
                let colour = if q[0].1 + q[1].1 > 0.0 { p.bad } else { p.good };
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(x0, ds.center().y),
                        Pos2::new(x0, y0),
                        Pos2::new(x1, y1),
                        Pos2::new(x1, ds.center().y),
                    ],
                    colour.gamma_multiply(0.16),
                    Stroke::NONE,
                ));
                painter.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], Stroke::new(1.6, colour));
            }
            let top = view::number(m / 1.15, Some(2));
            painter.text(
                strips[0].right_top() + Vec2::new(-1.0, 0.0),
                Align2::RIGHT_TOP,
                format!("up: A behind, to +{top} s. Down: A ahead"),
                prop(10.0),
                p.dim,
            );
            if let Some(f) = cursor {
                if let Some(v) = d.iter().min_by(|x, y| (x.0 - f).abs().total_cmp(&(y.0 - f).abs())).map(|q| q.1) {
                    label_on(
                        &painter,
                        Pos2::new(ds.max.x - 4.0, ds.min.y + 3.0),
                        Align2::RIGHT_TOP,
                        format!("{v:+.2} s"),
                        mono(10.5),
                        if v > 0.0 { p.bad } else { p.good },
                    );
                }
            }
        }
        None => {
            painter.text(
                ds.center(),
                Align2::CENTER_CENTER,
                "no other complete lap to compare with yet",
                prop(10.5),
                p.dim,
            );
        }
    }
    // A strip per channel: A in the first series colour, B in grey under it.
    for (k, name) in names.iter().enumerate() {
        let whole = strips[k + 1];
        let st = band(whole);
        painter.rect_stroke(st, 0.0, Stroke::new(1.0, p.grid), egui::StrokeKind::Inside);
        let Some(i) = cx.ch(name) else {
            painter.text(
                whole.left_top() + Vec2::new(1.0, 0.0),
                Align2::LEFT_TOP,
                format!("{name}: not in this mission"),
                prop(10.0),
                p.warn,
            );
            continue;
        };
        let info = &cx.hello.channels[i];
        let samples = cx.series(name, w.window_s, 200_000);
        let ta = laps::along(la, &samples);
        let tb = lb.map(|l| laps::along(l, &samples)).unwrap_or_default();
        let (lo, hi) = ta
            .iter()
            .chain(&tb)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), s| (a.min(s.1), b.max(s.1)));
        let unit = view::unit(&info.unit);
        let label = if unit.is_empty() {
            view::label(info)
        } else {
            format!("{} ({unit})", view::label(info))
        };
        let title = painter.text(whole.left_top() + Vec2::new(1.0, 0.0), Align2::LEFT_TOP, label, prop(10.0), p.dim);
        if !(lo.is_finite() && hi.is_finite()) {
            painter.text(st.center(), Align2::CENTER_CENTER, "no samples on this lap", prop(10.0), p.dim);
            continue;
        }
        let pad = ((hi - lo) * 0.06).max(1e-9);
        let (lo, hi) = (lo - pad, hi + pad);
        let y_of = |v: f64| st.max.y - 2.0 - ((v - lo) / (hi - lo)) as f32 * (st.height() - 4.0);
        let d = end_decimals(info.decimals, hi - lo);
        painter.text(
            Pos2::new(title.max.x + 10.0, whole.min.y + 1.0),
            Align2::LEFT_TOP,
            format!("{} to {}", view::number(lo + pad, Some(d)), view::number(hi - pad, Some(d))),
            mono(9.5),
            p.dim.gamma_multiply(0.8),
        );
        let pa: Vec<Pos2> = ta.iter().map(|s| Pos2::new(fx_of(s.0), y_of(s.1))).collect();
        let pb: Vec<Pos2> = tb.iter().map(|s| Pos2::new(fx_of(s.0), y_of(s.1))).collect();
        line(&pb, b_col, 1.2);
        line(&pa, a_col, 1.6);
        // Corners on the first channel (speed, usually): the lowest value through each, for
        // both laps.
        if k == 0 && st.height() > 50.0 {
            let numbered = laps::corners(&sess, &samples);
            let mut last_x = f32::MIN;
            for (f, v) in laps::low_points(&ta, 0.15, 0.04) {
                let x = fx_of(f);
                if x - last_x < 46.0 {
                    continue;
                }
                last_x = x;
                let q = Pos2::new(x, y_of(v));
                painter.circle_filled(q, 2.5, a_col);
                let other = laps::low_points(&tb, 0.15, 0.04)
                    .into_iter()
                    .find(|o| (o.0 - f).abs() < 0.03)
                    .map(|o| o.1);
                let mut text = view::number(v, info.decimals);
                if let Some(n) = numbered.iter().position(|c| (c.0 - f).abs() < 0.03) {
                    text = format!("T{} {text}", n + 1);
                }
                if let Some(o) = other {
                    text.push_str(&format!(" / {}", view::number(o, info.decimals)));
                }
                let g = painter.layout_no_wrap(text, mono(9.5), p.text);
                let left = (q.x - g.size().x / 2.0).clamp(st.min.x + 2.0, st.max.x - g.size().x - 2.0);
                painter.galley(Pos2::new(left, q.y + 4.0), g, p.text);
            }
        }
        if let Some(f) = cursor {
            let va = nearest(&ta, f, 0.01);
            let vb = nearest(&tb, f, 0.01);
            let mut text = String::new();
            if let Some(v) = va {
                text.push_str(&format!("A {}", view::number(v, info.decimals)));
            }
            if let Some(v) = vb {
                text.push_str(&format!("  B {}", view::number(v, info.decimals)));
            }
            if !text.is_empty() {
                painter.text(
                    whole.right_top() + Vec2::new(-1.0, 0.0),
                    Align2::RIGHT_TOP,
                    text.trim(),
                    mono(10.0),
                    p.text,
                );
            }
        }
    }
    // Distance along the bottom, in metres of lap A.
    let len = la.whole_m();
    if len > 0.0 {
        let step = super::mapview::round_m(len / 6.0);
        let mut m = 0.0;
        while m <= len {
            let f = m / len;
            let x = fx_of(f);
            painter.line_segment([Pos2::new(x, plot.max.y), Pos2::new(x, plot.max.y + 3.0)], Stroke::new(1.0, p.dim));
            painter.text(Pos2::new(x, plot.max.y + 3.0), Align2::CENTER_TOP, format!("{m:.0}"), mono(9.5), p.dim);
            m += step;
        }
        painter.text(plot.right_bottom() + Vec2::new(0.0, 3.0), Align2::RIGHT_TOP, "m", prop(10.0), p.dim);
    }
    if let Some(f) = cursor {
        let x = fx_of(f);
        painter.line_segment(
            [Pos2::new(x, plot.min.y), Pos2::new(x, plot.max.y)],
            Stroke::new(1.0, p.text.gamma_multiply(0.7)),
        );
        painter.text(
            Pos2::new(x + 4.0, plot.max.y - 2.0),
            Align2::LEFT_BOTTOM,
            format!("{:.0} m", f * la.whole_m()),
            mono(10.0),
            p.text,
        );
    }
    if analyze && list_w > 0.0 && r.height() > 120.0 {
        painter.text(
            r.left_bottom(),
            Align2::LEFT_BOTTOM,
            "click: lap A   right-click: lap B",
            prop(9.5),
            p.dim,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lap_times_read_as_timing_screens_show_them() {
        assert_eq!(lap_time_text(58.214), "58.21");
        assert_eq!(lap_time_text(62.346), "1:02.35");
        assert_eq!(lap_time_text(119.999), "2:00.00");
        assert_eq!(lap_time_text(600.0), "10:00.00");
    }

    #[test]
    fn hovered_values_are_samples_not_made_up() {
        let trace = vec![(0.10, 40.0), (0.20, 50.0)];
        assert_eq!(nearest(&trace, 0.11, 0.02), Some(40.0));
        assert_eq!(nearest(&trace, 0.19, 0.02), Some(50.0));
        // Half way between two samples far apart: nothing, rather than an average.
        assert_eq!(nearest(&trace, 0.15, 0.02), None);
    }
}

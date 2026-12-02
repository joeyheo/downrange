//! The playback bar along the bottom of the console: pause, play back at a chosen speed, drag
//! to any moment kept in memory, and go back to live. Every widget follows, because playing
//! back only moves the moment the display is held at.
//!
//! Nothing here touches the data or the daemon. Telemetry keeps arriving and being recorded
//! while the display is held or played back.

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::dash::{mono, pal, prop};

/// Speeds offered, times real time.
pub const SPEEDS: [f64; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 16.0];

/// Play state of the bar. The held moment itself lives with the session.
pub struct Transport {
    pub playing: bool,
    pub speed: f64,
    last: Option<web_time::Instant>,
}

impl Default for Transport {
    fn default() -> Self {
        Transport {
            playing: false,
            speed: 1.0,
            last: None,
        }
    }
}

/// What the operator asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// Follow live data again.
    Live,
    /// Hold the display at this vehicle time, microseconds.
    HoldAt(i64),
}

/// Something worth finding on the bar: T-0, a step, a limit crossed.
pub struct Mark {
    pub t_us: i64,
    pub colour: Color32,
    pub name: String,
}

impl Transport {
    /// Move a playing display on by the time since the last frame. Reaching the newest data
    /// goes back to live.
    pub fn advance(&mut self, held_at: Option<i64>, now_us: i64) -> Option<Act> {
        let held = held_at.filter(|_| self.playing);
        let Some(t) = held else {
            self.last = None;
            if held_at.is_none() {
                self.playing = false;
            }
            return None;
        };
        let now = web_time::Instant::now();
        let dt = self.last.map_or(0.0, |l| now.duration_since(l).as_secs_f64()).min(0.25);
        self.last = Some(now);
        let next = t + (dt * self.speed * 1e6) as i64;
        if next >= now_us {
            self.playing = false;
            self.last = None;
            Some(Act::Live)
        } else {
            Some(Act::HoldAt(next))
        }
    }
}

/// A square button with a painted symbol, so it does not depend on the font having it.
fn icon(ui: &mut egui::Ui, draw: impl Fn(&egui::Painter, Rect, Color32), tip: &str) -> egui::Response {
    let h = ui.spacing().interact_size.y;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(h + 6.0, h), Sense::click());
    let p = pal();
    let fill = if resp.hovered() { p.grid } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(r, CornerRadius::same(4), fill);
    draw(ui.painter(), r.shrink(h * 0.28), p.text);
    resp.on_hover_text(tip)
}

fn play_shape(painter: &egui::Painter, r: Rect, c: Color32) {
    painter.add(egui::Shape::convex_polygon(
        vec![r.left_top(), Pos2::new(r.right(), r.center().y), r.left_bottom()],
        c,
        Stroke::NONE,
    ));
}

fn pause_shape(painter: &egui::Painter, r: Rect, c: Color32) {
    let w = r.width() * 0.34;
    painter.rect_filled(Rect::from_min_size(r.min, Vec2::new(w, r.height())), 1.0, c);
    painter.rect_filled(Rect::from_min_size(Pos2::new(r.max.x - w, r.min.y), Vec2::new(w, r.height())), 1.0, c);
}

fn start_shape(painter: &egui::Painter, r: Rect, c: Color32) {
    painter.rect_filled(Rect::from_min_size(r.min, Vec2::new(2.5, r.height())), 0.0, c);
    painter.add(egui::Shape::convex_polygon(
        vec![Pos2::new(r.left() + 3.5, r.center().y), r.right_top(), r.right_bottom()],
        c,
        Stroke::NONE,
    ));
}

fn speed_text(s: f64) -> String {
    if s < 1.0 {
        format!("{s}x")
    } else {
        format!("{s:.0}x")
    }
}

/// The bar. `start_us` and `now_us` are the oldest and newest data kept; `held` is where the
/// display is held, None when live; `when` writes a vehicle time the way the clocks do.
pub fn bar(
    ui: &mut egui::Ui,
    tr: &mut Transport,
    start_us: i64,
    now_us: i64,
    held: Option<i64>,
    marks: &[Mark],
    when: &dyn Fn(i64) -> String,
) -> Option<Act> {
    let p = pal();
    let mut act = None;
    let span = (now_us - start_us).max(1);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if icon(ui, start_shape, "Go back to the oldest data kept in memory").clicked() {
            act = Some(Act::HoldAt(start_us));
            tr.playing = false;
        }
        let playing = tr.playing && held.is_some();
        if playing {
            if icon(ui, pause_shape, "Stop playing back and hold here (Space)").clicked() {
                tr.playing = false;
            }
        } else if held.is_some() {
            if icon(ui, play_shape, "Play back from here at the speed chosen").clicked() {
                tr.playing = true;
            }
        } else if icon(ui, pause_shape, "Hold the display at this moment (Space)").clicked() {
            act = Some(Act::HoldAt(now_us));
        }
        for s in SPEEDS {
            if ui
                .selectable_label(tr.speed == s, speed_text(s))
                .on_hover_text("Playback speed, times real time")
                .clicked()
            {
                tr.speed = s;
            }
        }
        ui.add_space(6.0);
        let at = held.unwrap_or(now_us);
        ui.label(
            egui::RichText::new(when(at))
                .font(mono(13.0))
                .color(if held.is_some() { p.warn } else { p.text }),
        );
        // The live button's width is kept on the right.
        let live_w = 58.0;
        let h = ui.spacing().interact_size.y;
        let w = (ui.available_width() - live_w - 8.0).max(60.0);
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click_and_drag());
        let painter = ui.painter_at(r.expand(2.0));
        let x_of = |t: i64| r.left() + 8.0 + (r.width() - 16.0) * ((t - start_us) as f32 / span as f32).clamp(0.0, 1.0);
        let t_of = |x: f32| start_us + (((x - r.left() - 8.0) / (r.width() - 16.0)).clamp(0.0, 1.0) as f64 * span as f64) as i64;
        let cy = r.center().y;
        let track = Rect::from_min_max(Pos2::new(r.left() + 8.0, cy - 2.0), Pos2::new(r.right() - 8.0, cy + 2.0));
        painter.rect_filled(track, 2.0, p.grid);
        let cur = x_of(at);
        painter.rect_filled(
            Rect::from_min_max(track.min, Pos2::new(cur, track.max.y)),
            2.0,
            p.accent.gamma_multiply(0.7),
        );
        // Marks: a short tick each, coloured by kind. Hovering names the nearest.
        for m in marks {
            if m.t_us < start_us || m.t_us > now_us {
                continue;
            }
            let x = x_of(m.t_us);
            painter.line_segment([Pos2::new(x, cy - 7.0), Pos2::new(x, cy + 7.0)], Stroke::new(2.0, m.colour));
        }
        painter.circle_filled(Pos2::new(cur, cy), 6.0, p.text);
        painter.circle_stroke(Pos2::new(cur, cy), 6.0, Stroke::new(2.0, p.accent));
        if let Some(pos) = resp.hover_pos() {
            let t = t_of(pos.x);
            painter.line_segment([Pos2::new(pos.x, r.top()), Pos2::new(pos.x, r.bottom())], Stroke::new(1.0, p.dim));
            let near = marks
                .iter()
                .filter(|m| (x_of(m.t_us) - pos.x).abs() <= 5.0)
                .min_by_key(|m| (x_of(m.t_us) - pos.x).abs() as i64);
            let text = match near {
                Some(m) => format!("{}  {}", when(m.t_us), m.name),
                None => when(t),
            };
            resp.clone().on_hover_text_at_pointer(text);
        }
        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = t_of(pos.x);
                // Snap to a mark under the pointer, so a step can be found exactly.
                let t = marks.iter().find(|m| (x_of(m.t_us) - pos.x).abs() <= 4.0).map_or(t, |m| m.t_us);
                act = Some(Act::HoldAt(t));
                if resp.drag_started() {
                    tr.playing = false;
                }
            }
        }
        let live = held.is_none();
        let (lr, lresp) = ui.allocate_exact_size(Vec2::new(live_w, h), Sense::click());
        // Live is the normal state, so it's quiet: an outline and a small lit dot. Held, the
        // button is plain, and the amber band above says the display isn't live.
        let fill = if lresp.hovered() { p.grid } else { Color32::TRANSPARENT };
        ui.painter().rect(
            lr,
            CornerRadius::same(3),
            fill,
            Stroke::new(1.0, if live { p.text.gamma_multiply(0.6) } else { p.grid }),
            egui::StrokeKind::Inside,
        );
        let dot = Pos2::new(lr.left() + 11.0, lr.center().y);
        if live {
            ui.painter().circle_filled(dot, 3.5, p.good);
        } else {
            ui.painter().circle_stroke(dot, 3.5, Stroke::new(1.0, p.dim));
        }
        ui.painter().text(
            Pos2::new(dot.x + 9.0, lr.center().y),
            Align2::LEFT_CENTER,
            "LIVE",
            prop(12.0),
            if live { p.text } else { p.dim },
        );
        if lresp.on_hover_text("Follow live data again").clicked() {
            act = Some(Act::Live);
            tr.playing = false;
        }
    });
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_reaches_live_and_stops() {
        let mut tr = Transport {
            playing: true,
            speed: 16.0,
            last: None,
        };
        // First frame only starts the clock.
        assert_eq!(tr.advance(Some(1_000_000), 2_000_000), Some(Act::HoldAt(1_000_000)));
        std::thread::sleep(std::time::Duration::from_millis(80));
        // 80 ms at 16x is 1.28 s: past the newest data, so live again.
        assert_eq!(tr.advance(Some(1_000_000), 2_000_000), Some(Act::Live));
        assert!(!tr.playing);
        // Live: nothing to do.
        assert_eq!(tr.advance(None, 2_000_000), None);
    }
}

//! The run log: the run as a terminal shows it. Every alarm and return to limits (from the
//! daemon's own log, so it is the same after a replay), each sequence step as it started,
//! procedure ticks and notes from the as-run record, and link trouble: frames lost, failed
//! CRC or decoding, silences. Timestamped, newest at the bottom, filterable, and copied as
//! plain text with one click.

use super::*;
use downrange_core::limits;
use egui::RichText;

/// Filters: which tags each shows.
const FILTERS: [(&str, &[LogTag]); 5] = [
    ("all", &[]),
    ("alarms", &[LogTag::Alarm, LogTag::Warn, LogTag::Ok, LogTag::Limits]),
    ("steps", &[LogTag::Step]),
    ("procedure", &[LogTag::Proc, LogTag::Note]),
    ("link", &[LogTag::Lost, LogTag::Link]),
];

fn tag_text(t: LogTag) -> &'static str {
    match t {
        LogTag::Alarm => "ALARM",
        LogTag::Warn => "WARN",
        LogTag::Ok => "OK",
        LogTag::Step => "STEP",
        LogTag::Proc => "PROC",
        LogTag::Note => "NOTE",
        LogTag::Limits => "LIMITS",
        LogTag::Lost => "LINK",
        LogTag::Link => "LINK",
    }
}

fn tag_colour(t: LogTag, p: &Pal) -> Color32 {
    match t {
        LogTag::Alarm | LogTag::Lost => p.bad,
        LogTag::Warn => p.warn,
        LogTag::Ok => p.good,
        LogTag::Step => p.accent,
        LogTag::Proc | LogTag::Limits => p.text,
        LogTag::Note | LogTag::Link => p.dim,
    }
}

/// An alarm change as a line: "Chamber pressure 1832 kPa, above alarm 1800".
pub(super) fn alarm_line(cx: &Ctx<'_>, r: &limits::AlarmRec) -> LogLine {
    let info = cx.hello.channels.get(r.channel as usize);
    let (label, value) = match info {
        Some(i) => {
            let unit = view::unit(&i.unit);
            (view::label(i), format!("{} {unit}", view::number(r.value, i.decimals)).trim().to_string())
        }
        None => (format!("channel {}", r.channel), view::number(r.value, None)),
    };
    let tag = match r.to {
        limits::OK => LogTag::Ok,
        limits::WARN => LogTag::Warn,
        _ => LogTag::Alarm,
    };
    let text = match (r.to, r.limit) {
        (limits::OK, _) => format!("{label} back in limits, {value}"),
        (_, _) if !r.value.is_finite() => format!("{label}: no valid reading (not a number)"),
        (to, Some(edge)) => {
            let side = if r.value >= edge { "above" } else { "below" };
            let down = if r.to < r.from { ", down from alarm" } else { "" };
            format!("{label} {value}, {side} {} {}{down}", limits::level_name(to), short_num(edge))
        }
        (to, None) => format!("{label} {value}, {}", limits::level_name(to)),
    };
    LogLine {
        t_us: Some(r.t_us),
        tag,
        text,
    }
}

/// Every line, oldest first.
pub(super) fn lines(cx: &Ctx<'_>) -> Vec<LogLine> {
    let mut all: Vec<LogLine> = cx.m.alarm_log.iter().map(|r| alarm_line(cx, r)).collect();
    if let Some(o) = cx.ops {
        all.extend(o.log.iter().cloned());
    }
    // Lines with no vehicle time go where they were added: after everything so far.
    all.sort_by_key(|l| l.t_us.unwrap_or(i64::MAX));
    all
}

/// A vehicle time to the hundredth: "T+00:00:31.25", or "763.25 s" with no T-0.
pub(super) fn when_fine(cx: &Ctx<'_>, t_us: i64) -> String {
    match cx.plan().and_then(|pl| pl.t0_us(cx.now_us)) {
        Some(t0) => {
            let s = (t_us - t0) as f64 / 1e6;
            let cs = ((s.abs() * 100.0).round() as u64) % 100;
            let whole = if s < 0.0 { -(s.abs().floor()) } else { s.floor() };
            format!("{}.{cs:02}", ops::fmt_met(whole))
        }
        None => format!("{:.2} s", t_us as f64 / 1e6),
    }
}

pub(super) fn log_widget(ui: &mut egui::Ui, cx: &Ctx<'_>, r: Rect, key: (usize, usize), state: &mut DashState) {
    let p = pal();
    let all = lines(cx);
    let filter = *state.log_filter.entry(key).or_insert(0) as usize;
    let (_, shown_tags) = FILTERS[filter.min(FILTERS.len() - 1)];
    let shown: Vec<&LogLine> = all.iter().filter(|l| shown_tags.is_empty() || shown_tags.contains(&l.tag)).collect();
    let count = |t: &[LogTag]| all.iter().filter(|l| t.contains(&l.tag)).count();
    let (alarms, warns, lost) = (count(&[LogTag::Alarm]), count(&[LogTag::Warn]), count(&[LogTag::Lost]));
    let mut chosen = filter;
    let mut copy = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (k, (name, _)) in FILTERS.iter().enumerate() {
                if ui.selectable_label(chosen == k, RichText::new(*name).size(11.0)).clicked() {
                    chosen = k;
                }
            }
            if ui.small_button("copy").on_hover_text("Copies the lines shown as plain text").clicked() {
                copy = true;
            }
            // The counts, when the row has room for them after the filters.
            if ui.available_width() < 150.0 {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut parts = Vec::new();
                if alarms > 0 {
                    parts.push(RichText::new(format!("{alarms} alarm")).color(p.bad));
                }
                if warns > 0 {
                    parts.push(RichText::new(format!("{warns} warn")).color(p.warn));
                }
                if lost > 0 {
                    parts.push(RichText::new(format!("{lost} link")).color(p.bad));
                }
                if parts.is_empty() {
                    ui.label(RichText::new("nothing out of limits").size(11.0).color(p.good));
                }
                for part in parts.into_iter().rev() {
                    ui.label(part.size(11.0));
                }
            });
        });
        let frame = egui::Frame::new().fill(p.background).stroke(Stroke::new(1.0, p.grid)).inner_margin(4.0);
        frame.show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            egui::ScrollArea::vertical()
                .id_salt(("runlog", key.0, key.1))
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if shown.is_empty() {
                        ui.label(RichText::new("nothing yet").font(prop(11.0)).color(p.dim));
                    }
                    // Time and tag in columns of fixed width, so they line up down the log.
                    let font = prop(10.5);
                    let probe = |t: &str| ui.painter().layout_no_wrap(t.to_string(), font.clone(), p.dim).size();
                    let time_w = probe("T+00:00:00.00").x + 10.0;
                    let tag_w = probe("LIMITS").x + 10.0;
                    let row_h = probe("0").y;
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for l in &shown {
                        // The message wraps beside the columns, so a long line never runs back
                        // under the time.
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let t = l.t_us.map_or_else(|| "-".to_string(), |t| when_fine(cx, t));
                            let (cell, _) = ui.allocate_exact_size(Vec2::new(time_w, row_h), Sense::hover());
                            ui.painter()
                                .text(cell.right_top() - Vec2::new(10.0, 0.0), Align2::RIGHT_TOP, t, font.clone(), p.dim);
                            let (cell, _) = ui.allocate_exact_size(Vec2::new(tag_w, row_h), Sense::hover());
                            ui.painter()
                                .text(cell.left_top(), Align2::LEFT_TOP, tag_text(l.tag), font.clone(), tag_colour(l.tag, &p));
                            let body = if matches!(l.tag, LogTag::Alarm | LogTag::Lost) {
                                p.text
                            } else {
                                p.text.gamma_multiply(0.85)
                            };
                            // The message in the text face: it's read, not lined up.
                            ui.add(egui::Label::new(RichText::new(&l.text).font(prop(11.5)).color(body)).wrap());
                        });
                    }
                });
        });
    });
    state.log_filter.insert(key, chosen as u8);
    if copy {
        let text: String = shown
            .iter()
            .map(|l| {
                let t = l.t_us.map_or_else(|| "-".to_string(), |t| when_fine(cx, t));
                format!("{t}\t{}\t{}\n", tag_text(l.tag), l.text)
            })
            .collect();
        ui.ctx().copy_text(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tag_has_a_word_and_a_filter() {
        for t in [
            LogTag::Alarm,
            LogTag::Warn,
            LogTag::Ok,
            LogTag::Step,
            LogTag::Proc,
            LogTag::Note,
            LogTag::Limits,
            LogTag::Lost,
            LogTag::Link,
        ] {
            assert!(!tag_text(t).is_empty());
            assert!(FILTERS[1..].iter().any(|f| f.1.contains(&t)), "{t:?} is in no filter");
        }
    }
}

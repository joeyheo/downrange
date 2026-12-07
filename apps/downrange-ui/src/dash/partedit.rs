//! The attitude widget's parts and arrows, edited in the widget window: add one from a preset,
//! then set its shape, where it sits, its channel and how it moves.

use downrange_ui::layout::{self, Arrow, Frame, Motion, Part, Widget, PART_SHAPES};
use downrange_ui::vehicle;
use eframe::egui::{self, RichText};

use super::pal;

fn channel_box(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, channels: &[String], slot: &mut Option<String>) {
    egui::ComboBox::from_id_salt(salt)
        .selected_text(slot.clone().unwrap_or_else(|| "(none)".into()))
        .width(200.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(slot.is_none(), "(none)").clicked() {
                *slot = None;
            }
            for c in channels {
                if ui.selectable_label(slot.as_deref() == Some(c.as_str()), c).clicked() {
                    *slot = Some(c.clone());
                }
            }
        });
}

fn xyz(ui: &mut egui::Ui, v: &mut [f64; 3], speed: f64) {
    for (c, label) in ["x", "y", "z"].into_iter().enumerate() {
        ui.label(RichText::new(label).small().color(pal().dim));
        ui.add(egui::DragValue::new(&mut v[c]).speed(speed).max_decimals(4));
    }
}

/// Two numbers, or none, behind a tick box.
fn pair(ui: &mut egui::Ui, on_label: &str, slot: &mut Option<[f64; 2]>, default: [f64; 2], speed: f64) {
    let mut on = slot.is_some();
    ui.checkbox(&mut on, on_label);
    let mut v = slot.unwrap_or(default);
    ui.add_enabled(on, egui::DragValue::new(&mut v[0]).speed(speed).max_decimals(4));
    ui.label("to");
    ui.add_enabled(on, egui::DragValue::new(&mut v[1]).speed(speed).max_decimals(4));
    *slot = on.then_some(v);
}

/// One part's fields. `step` is a drag step that suits the vehicle's size.
fn part_fields(ui: &mut egui::Ui, k: usize, p: &mut Part, channels: &[String], step: f64) {
    egui::Grid::new(("part-grid", k)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("name");
        ui.text_edit_singleline(&mut p.name);
        ui.end_row();

        ui.label("shape");
        ui.horizontal(|ui| {
            let file = p.is_file();
            egui::ComboBox::from_id_salt(("shape", k))
                .selected_text(if file { "model file" } else { p.shape.as_str() })
                .show_ui(ui, |ui| {
                    for s in PART_SHAPES {
                        if ui.selectable_label(p.shape == s, s).clicked() {
                            p.shape = s.into();
                        }
                    }
                    if ui.selectable_label(file, "model file (.stl, .obj)").clicked() && !file {
                        p.shape = "parts/part.stl".into();
                    }
                });
            if file {
                ui.add(
                    egui::TextEdit::singleline(&mut p.shape)
                        .desired_width(200.0)
                        .hint_text("parts/airbrake.stl"),
                );
            }
        });
        ui.end_row();

        ui.label("at");
        ui.horizontal(|ui| xyz(ui, &mut p.at, step));
        ui.end_row();
        if !p.is_file() {
            ui.label("size");
            ui.horizontal(|ui| {
                xyz(ui, &mut p.size, step);
                for v in &mut p.size {
                    *v = v.max(0.0);
                }
            });
            ui.end_row();
        }
        if matches!(p.shape.as_str(), "cylinder" | "cone" | "ring") {
            ui.label("arc, deg");
            ui.horizontal(|ui| {
                let mut on = p.arc.is_some();
                ui.checkbox(&mut on, "part of it");
                let mut a = p.arc.unwrap_or(180.0);
                ui.add_enabled(on, egui::DragValue::new(&mut a).range(1.0..=360.0).speed(1.0));
                p.arc = on.then_some(a);
            });
            ui.end_row();
        }
        ui.label("roll, deg");
        ui.add(egui::DragValue::new(&mut p.roll).speed(1.0).range(-360.0..=360.0));
        ui.end_row();
        ui.label("copies round the axis");
        let mut n = p.copies as u32;
        if ui.add(egui::DragValue::new(&mut n).range(1..=16)).changed() {
            p.copies = n as u8;
            if !p.channels.is_empty() {
                p.channels.resize(p.copies as usize, String::new());
            }
        }
        ui.end_row();

        ui.label("channel");
        ui.vertical(|ui| {
            let mut each = !p.channels.is_empty();
            if p.copies > 1 && ui.checkbox(&mut each, "one per copy").changed() {
                if each {
                    let first = p.channel.take().unwrap_or_default();
                    p.channels = vec![first; p.copies as usize];
                } else {
                    p.channel = p.channels.first().cloned().filter(|c| !c.is_empty());
                    p.channels.clear();
                }
            }
            if p.channels.is_empty() {
                channel_box(ui, ("part-ch", k), channels, &mut p.channel);
            } else {
                for (c, slot) in p.channels.iter_mut().enumerate() {
                    let mut s = Some(slot.clone()).filter(|s| !s.is_empty());
                    ui.horizontal(|ui| {
                        ui.label(format!("{}", c + 1));
                        channel_box(ui, ("part-ch", k, c), channels, &mut s);
                    });
                    *slot = s.unwrap_or_default();
                }
            }
        });
        ui.end_row();

        ui.label("moves");
        egui::ComboBox::from_id_salt(("move", k))
            .selected_text(p.motion.name())
            .show_ui(ui, |ui| {
                for m in Motion::ALL {
                    let tip = match m {
                        Motion::Fixed => "doesn't move; can still light up",
                        Motion::Turn => "turns about the axis by the value in degrees: fins, canards, servos",
                        Motion::Slide => "slides along the axis: airbrake tabs, fairing halves",
                        Motion::Show => "drawn only while active: a parachute, a flame",
                        Motion::Hide => "drawn only while not active: a stage that has gone",
                    };
                    ui.selectable_value(&mut p.motion, m, m.name()).on_hover_text(tip);
                }
            });
        ui.end_row();
        if matches!(p.motion, Motion::Turn | Motion::Slide) {
            ui.label("axis");
            ui.horizontal(|ui| {
                let mut a = p.axis.unwrap_or([1.0, 0.0, 0.0]);
                xyz(ui, &mut a, 0.05);
                p.axis = (a != [1.0, 0.0, 0.0]).then_some(a);
            });
            ui.end_row();
        }
        if p.motion == Motion::Turn {
            ui.label("pivot");
            ui.horizontal(|ui| {
                let mut on = p.pivot.is_some();
                ui.checkbox(&mut on, "");
                let mut v = p.pivot.unwrap_or(p.at);
                ui.add_enabled_ui(on, |ui| xyz(ui, &mut v, step));
                p.pivot = on.then_some(v);
            });
            ui.end_row();
        }
        if matches!(p.motion, Motion::Turn | Motion::Slide) {
            ui.label("value");
            ui.horizontal(|ui| pair(ui, "maps from", &mut p.input, [1000.0, 2000.0], 1.0));
            ui.end_row();
            ui.label(if p.motion == Motion::Turn { "to degrees" } else { "to distance" });
            ui.horizontal(|ui| {
                pair(
                    ui,
                    "",
                    &mut p.output,
                    if p.motion == Motion::Turn { [-20.0, 20.0] } else { [0.0, step * 10.0] },
                    step,
                )
            });
            ui.end_row();
        }
        ui.label("on when");
        ui.vertical(|ui| {
            let mut t = p.active.clone().unwrap_or_default();
            if ui
                .add(egui::TextEdit::singleline(&mut t).desired_width(160.0).hint_text("> 0.5, == 2, DEPLOYED"))
                .changed()
            {
                p.active = Some(t.trim().to_string()).filter(|s| !s.is_empty());
            }
            if let Some(a) = &p.active {
                if let Err(e) = vehicle::Rule::parse(a) {
                    ui.colored_label(pal().bad, e);
                }
            }
        });
        ui.end_row();
        ui.label("colour");
        let mut c = p.color.clone().unwrap_or_default();
        if ui
            .add(egui::TextEdit::singleline(&mut c).desired_width(90.0).hint_text("#f0a030"))
            .changed()
        {
            p.color = Some(c.trim().to_string()).filter(|s| !s.is_empty());
        }
        ui.end_row();
    });
}

/// A drag step that suits the vehicle: the built-in rocket is about 2 long, a model file or
/// a parts-only vehicle may be in millimetres.
fn drag_step(w: &Widget) -> f64 {
    let biggest = w
        .parts
        .iter()
        .flat_map(|p| p.at.iter().chain(&p.size))
        .map(|v| v.abs())
        .fold(0.0, f64::max);
    if biggest > 50.0 {
        1.0
    } else {
        0.005
    }
}

/// Everything about the parts and arrows, under the widget's other settings.
pub fn editor(ui: &mut egui::Ui, w: &mut Widget, channels: &[String]) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong(format!("Parts ({})", w.parts.len()));
        ui.menu_button("Add part", |ui| {
            for (label, part) in vehicle::presets() {
                if ui.button(label).clicked() {
                    w.parts.push(part);
                    ui.close();
                }
            }
        });
    });
    ui.label(
        RichText::new("On the built-in rocket: radius 0.14, tail at z = -0.9, nose at 1.0. With a model file, use its units. With model \"none\", the parts are the vehicle.")
            .small()
            .color(pal().dim),
    );
    if let Err(e) = layout::check_parts(w) {
        ui.colored_label(pal().bad, e);
    }
    let step = drag_step(w);
    let mut remove = None;
    let mut swap = None;
    let mut copy = None;
    egui::ScrollArea::vertical().max_height(360.0).id_salt("parts-scroll").show(ui, |ui| {
        let n = w.parts.len();
        for (k, p) in w.parts.iter_mut().enumerate() {
            let what = format!(
                "{}  {}{}{}",
                if p.name.is_empty() { format!("part {}", k + 1) } else { p.name.clone() },
                if p.is_file() { "model" } else { p.shape.as_str() },
                if p.copies > 1 { format!(" x{}", p.copies) } else { String::new() },
                if p.motion == Motion::Fixed {
                    String::new()
                } else {
                    format!(", {}", p.motion.name())
                },
            );
            egui::CollapsingHeader::new(what).id_salt(("part", k)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("up").clicked() && k > 0 {
                        swap = Some((k, k - 1));
                    }
                    if ui.small_button("down").clicked() && k + 1 < n {
                        swap = Some((k, k + 1));
                    }
                    if ui.small_button("duplicate").clicked() {
                        copy = Some(k);
                    }
                    if ui.small_button("remove").clicked() {
                        remove = Some(k);
                    }
                });
                part_fields(ui, k, p, channels, step);
            });
        }
    });
    if let Some((a, b)) = swap {
        w.parts.swap(a, b);
    }
    if let Some(k) = copy {
        let mut p = w.parts[k].clone();
        if !p.name.is_empty() {
            p.name.push_str(" copy");
        }
        w.parts.insert(k + 1, p);
    }
    if let Some(k) = remove {
        w.parts.remove(k);
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.strong(format!("Arrows ({})", w.vectors.len()));
        if ui.button("Add arrow").on_hover_text("velocity, acceleration, a force").clicked() {
            w.vectors.push(Arrow {
                name: "velocity".into(),
                channels: Default::default(),
                frame: Frame::World,
                at: None,
                full: None,
                color: None,
            });
        }
    });
    let mut remove = None;
    for (k, a) in w.vectors.iter_mut().enumerate() {
        egui::CollapsingHeader::new(if a.name.is_empty() { format!("arrow {}", k + 1) } else { a.name.clone() })
            .id_salt(("arrow", k))
            .show(ui, |ui| {
                egui::Grid::new(("arrow-grid", k)).num_columns(2).show(ui, |ui| {
                    ui.label("name");
                    ui.text_edit_singleline(&mut a.name);
                    ui.end_row();
                    for (c, axis) in ["x", "y", "z"].into_iter().enumerate() {
                        ui.label(axis);
                        let mut s = Some(a.channels[c].clone()).filter(|s| !s.is_empty());
                        channel_box(ui, ("arrow-ch", k, c), channels, &mut s);
                        a.channels[c] = s.unwrap_or_default();
                        ui.end_row();
                    }
                    ui.label("axes");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut a.frame, Frame::World, "world")
                            .on_hover_text("the attitude's reference, usually the pad's: z up");
                        ui.selectable_value(&mut a.frame, Frame::Body, "body")
                            .on_hover_text("the vehicle's own: turns with it");
                    });
                    ui.end_row();
                    ui.label("full length at");
                    ui.horizontal(|ui| {
                        let mut on = a.full.is_some();
                        ui.checkbox(&mut on, "").on_hover_text("off: the largest seen in the window");
                        let mut f = a.full.unwrap_or(100.0);
                        ui.add_enabled(on, egui::DragValue::new(&mut f).range(1e-6..=1e9).speed(1.0));
                        a.full = on.then_some(f);
                    });
                    ui.end_row();
                    ui.label("colour");
                    let mut c = a.color.clone().unwrap_or_default();
                    if ui
                        .add(egui::TextEdit::singleline(&mut c).desired_width(90.0).hint_text("#40c0ff"))
                        .changed()
                    {
                        a.color = Some(c.trim().to_string()).filter(|s| !s.is_empty());
                    }
                    ui.end_row();
                });
                if ui.small_button("remove").clicked() {
                    remove = Some(k);
                }
            });
    }
    if let Some(k) = remove {
        w.vectors.remove(k);
    }
}

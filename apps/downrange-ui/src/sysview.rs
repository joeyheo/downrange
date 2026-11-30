//! The system diagram: a system definition drawn as components, ports and connections, each
//! component showing the state of the telemetry bound to it. In edit mode it is an editor.
//!
//! Monitoring and editing are different modes with different looks. Monitoring never changes the
//! definition. Editing never touches hardware: there is nothing here that could.
//!
//! A component's box says what is known about its data, not whether the hardware is healthy:
//!   no telemetry   nothing is bound to it                    thin grey outline
//!   unknown        a bound channel has never arrived         dashed outline, "NO DATA"
//!   stale          a bound channel stopped arriving          grey outline, "STALE"
//!   invalid        a bound channel is not a number           red outline, "INVALID"
//!   normal / warning / alarm   from the channels' limits     outline in that colour
//! and, separately, a mark when a model-based check that involves the component is firing.

use std::collections::BTreeMap;

use downrange_core::limits;
use downrange_core::system::{ComponentType, ConnectionKind, SystemDef, COMPONENT_TYPES};
use downrange_ui::sysedit::{Editor, Places};
use downrange_ui::view::{self, STALE_US};
use eframe::egui::{self, Align2, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use crate::dash::{pal, Ctx};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Health {
    NoTelemetry,
    Normal,
    Warn,
    Alarm,
    Stale,
    Unknown,
    Invalid,
}

pub struct SysView {
    pub editor: Editor,
    path: String,
    /// Why the file could not be loaded.
    pub problem: Option<String>,
    pan: Vec2,
    zoom: f32,
    search: String,
    /// Drag in progress: total movement in diagram units.
    drag: Option<Vec2>,
    bind_role: String,
    bind_channel: String,
    bind_unit: String,
    note: Option<String>,
    /// Set when positions changed, so the page can store them in the layout.
    pub places_changed: bool,
}

const BOX: Vec2 = Vec2::new(14.0, 9.0);

impl SysView {
    pub fn load(path: &str, places: Places) -> SysView {
        let (def, problem) = match downrange_ui::files::read_to_string(path)
            .map_err(|e| format!("{path}: {e}"))
            .and_then(|t| SystemDef::from_toml(&t).map_err(|e| e.message))
        {
            Ok(d) => (d, None),
            Err(e) => (
                SystemDef::from_toml("[system]\nid = \"empty\"\n").expect("a minimal definition is valid"),
                Some(e),
            ),
        };
        SysView {
            editor: Editor::new(def, places),
            path: path.to_string(),
            problem,
            pan: Vec2::ZERO,
            zoom: 1.0,
            search: String::new(),
            drag: None,
            bind_role: String::new(),
            bind_channel: String::new(),
            bind_unit: String::new(),
            note: None,
            places_changed: false,
        }
    }
}

/// What the telemetry bound to a component says, and the worst of it.
fn health(cx: &Ctx<'_>, def: &SystemDef, id: &str) -> Health {
    let Some(c) = def.component(id) else { return Health::NoTelemetry };
    let mut worst = Health::NoTelemetry;
    for m in &c.measurements {
        let h = match cx.sample(&m.channel) {
            None => Health::Unknown,
            Some((t, v, q)) => match view::value_level(v, q, cx.now_us - t) {
                view::Level::Bad => Health::Invalid,
                view::Level::Dim => Health::Stale,
                _ => match cx.limit_level(&m.channel) {
                    limits::ALARM => Health::Alarm,
                    limits::WARN => Health::Warn,
                    _ => Health::Normal,
                },
            },
        };
        worst = worst.max(h);
    }
    worst
}

/// Ids of checks that are firing now and name this component.
fn firing(cx: &Ctx<'_>, id: &str) -> Vec<String> {
    cx.m.events
        .iter()
        .filter(|e| cx.now_us - e.t_last_us < STALE_US)
        .filter(|e| {
            e.context
                .split(';')
                .find_map(|part| part.trim().strip_prefix("components="))
                .is_some_and(|list| list.split(',').any(|c| c.trim() == id))
        })
        .filter_map(|e| e.detector.strip_prefix("check:").map(str::to_string))
        .collect()
}

fn symbol(painter: &egui::Painter, ty: ComponentType, r: Rect, stroke: Stroke) {
    let c = r.center();
    let s = r.height() * 0.32;
    match ty {
        ComponentType::Pump | ComponentType::Motor | ComponentType::Sensor => {
            painter.circle_stroke(c, s, stroke);
            let letter = match ty {
                ComponentType::Motor => "M",
                ComponentType::Sensor => "S",
                _ => "",
            };
            if letter.is_empty() {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        c + Vec2::new(-s * 0.4, -s * 0.6),
                        c + Vec2::new(s * 0.7, 0.0),
                        c + Vec2::new(-s * 0.4, s * 0.6),
                    ],
                    stroke.color,
                    Stroke::NONE,
                ));
            } else {
                painter.text(c, Align2::CENTER_CENTER, letter, FontId::proportional(s * 1.1), stroke.color);
            }
        }
        ComponentType::Valve => {
            for sign in [-1.0, 1.0] {
                painter.add(egui::Shape::closed_line(
                    vec![c, c + Vec2::new(sign * s * 1.3, -s * 0.8), c + Vec2::new(sign * s * 1.3, s * 0.8)],
                    stroke,
                ));
            }
        }
        ComponentType::Tank => {
            painter.rect_stroke(
                Rect::from_center_size(c, Vec2::new(s * 1.8, s * 2.1)),
                s * 0.5,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        ComponentType::Source => {
            painter.line_segment([c + Vec2::new(-s * 0.3, -s), c + Vec2::new(-s * 0.3, s)], stroke);
            painter.line_segment(
                [c + Vec2::new(s * 0.3, -s * 0.5), c + Vec2::new(s * 0.3, s * 0.5)],
                Stroke::new(stroke.width * 2.0, stroke.color),
            );
        }
        ComponentType::Pipe => {
            painter.line_segment(
                [r.left_center() + Vec2::new(4.0, 0.0), r.right_center() - Vec2::new(4.0, 0.0)],
                Stroke::new(stroke.width * 2.0, stroke.color),
            );
        }
        ComponentType::Controller | ComponentType::Processor | ComponentType::Subsystem => {
            painter.rect_stroke(
                Rect::from_center_size(c, Vec2::new(s * 2.2, s * 1.4)),
                2.0,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
    }
}

/// The drawing area, the pixel position of the diagram's origin, and pixels per diagram unit.
/// The definition's extent is fitted to the area, then the user's pan and zoom are applied.
pub fn frame(rect: Rect, edit: bool, v: &SysView) -> (Rect, Pos2, f32) {
    let mut canvas = rect;
    if edit {
        canvas.min.y += 52.0;
        canvas.max.y -= 24.0;
    }
    let extent = v
        .editor
        .places
        .values()
        .fold(Vec2::new(60.0, 40.0), |m, q| m.max(Vec2::new(q[0] + BOX.x, q[1] + BOX.y + 8.0)));
    let unit = (canvas.width() / extent.x).min(canvas.height() / extent.y).clamp(1.0, 14.0) * v.zoom;
    (canvas, canvas.min + v.pan, unit)
}

pub fn box_rect(places: &Places, origin: Pos2, unit: f32, cid: &str) -> Rect {
    let q = places.get(cid).copied().unwrap_or([10.0, 10.0]);
    Rect::from_min_size(origin + Vec2::new(q[0], q[1]) * unit, BOX * unit)
}

/// Where a port is drawn: ports alternate left and right down the sides of the box.
pub fn port_pos(def: &SystemDef, places: &Places, origin: Pos2, unit: f32, cid: &str, port: &str) -> Option<Pos2> {
    let c = def.component(cid)?;
    let k = c.ports.iter().position(|x| x.id == port)?;
    let r = box_rect(places, origin, unit, cid);
    let (side, row) = (k % 2, k / 2);
    let rows = c.ports.len().div_ceil(2) as f32;
    let y = r.min.y + r.height() * (row as f32 + 1.0) / (rows + 1.0);
    Some(Pos2::new(if side == 0 { r.min.x } else { r.max.x }, y))
}

/// Draw the diagram. `edit` turns it into the editor.
pub fn draw(ui: &mut egui::Ui, cx: &Ctx<'_>, rect: Rect, edit: bool, key: (usize, usize), v: &mut SysView) {
    let p = pal();
    let painter = ui.painter().with_clip_rect(rect);
    if let Some(why) = &v.problem {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!("system definition not loaded: {why}"),
            FontId::proportional(12.0),
            p.bad,
        );
        return;
    }
    let id = ui.scope_id().with(("sys", key.0, key.1));
    let (canvas, origin, unit) = frame(rect, edit, v);
    let to_px = |q: [f32; 2]| origin + Vec2::new(q[0], q[1]) * unit;

    // Background: pan by dragging it, zoom with the wheel.
    let bg = ui.interact(canvas, id.with("bg"), Sense::click_and_drag());
    if bg.dragged() {
        v.pan += bg.drag_delta();
    }
    if bg.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            v.zoom = (v.zoom * (1.0 + scroll * 0.002)).clamp(0.3, 4.0);
        }
    }
    if bg.clicked() {
        v.editor.selected.clear();
        v.editor.pending = None;
    }
    if edit {
        // The grid is only shown while editing: it is a tool, not information.
        let step = sysedit_grid() * unit * 5.0;
        if step > 12.0 {
            let mut x = origin.x + ((canvas.min.x - origin.x) / step).ceil() * step;
            while x < canvas.max.x {
                painter.line_segment(
                    [Pos2::new(x, canvas.min.y), Pos2::new(x, canvas.max.y)],
                    Stroke::new(1.0, p.grid.gamma_multiply(0.5)),
                );
                x += step;
            }
            let mut y = origin.y + ((canvas.min.y - origin.y) / step).ceil() * step;
            while y < canvas.max.y {
                painter.line_segment(
                    [Pos2::new(canvas.min.x, y), Pos2::new(canvas.max.x, y)],
                    Stroke::new(1.0, p.grid.gamma_multiply(0.5)),
                );
                y += step;
            }
        }
    }
    let shown: Vec<String> = v.editor.matches(&v.search);
    let drag = v.drag.unwrap_or(Vec2::ZERO);
    // Geometry is worked out from a copy taken now. The loop below changes the selection and
    // the definition, and the picture for this frame should not shift under it.
    let (places_now, selected_now, def_now) = (v.editor.places.clone(), v.editor.selected.clone(), v.editor.def.clone());
    let place = |cid: &str| -> Rect {
        let mut r = box_rect(&places_now, origin, unit, cid);
        if selected_now.iter().any(|s| s == cid) {
            r = r.translate(drag * unit);
        }
        r
    };
    let port_at = |cid: &str, port: &str| -> Option<Pos2> {
        let shift = if selected_now.iter().any(|s| s == cid) {
            drag * unit
        } else {
            Vec2::ZERO
        };
        port_pos(&def_now, &places_now, origin, unit, cid, port).map(|p| p + shift)
    };
    let _ = to_px;

    // Connections first, under the boxes. The line style says what kind of relationship it is.
    for k in &def_now.connections {
        let end = |e: &str| -> Option<Pos2> {
            match e.split_once('.') {
                Some((c, port)) => port_at(c, port),
                None => Some(place(e).center()),
            }
        };
        let (Some(a), Some(b)) = (end(&k.from), end(&k.to)) else { continue };
        let (width, colour, dash) = match k.kind {
            ConnectionKind::Material => (2.5, p.text, None),
            ConnectionKind::Mechanical => (4.0, p.dim, None),
            ConnectionKind::Electrical => (1.5, p.text, Some((6.0, 4.0))),
            ConnectionKind::Signal => (1.2, p.dim, Some((2.0, 3.0))),
            ConnectionKind::Logical => (1.0, p.dim.gamma_multiply(0.7), Some((1.0, 5.0))),
        };
        // Leave each port sideways, then join: reads as plumbing rather than as a web.
        let mid = (a.x + b.x) / 2.0;
        let path = vec![a, Pos2::new(mid, a.y), Pos2::new(mid, b.y), b];
        match dash {
            None => {
                painter.add(egui::Shape::line(path, Stroke::new(width, colour)));
            }
            Some((on, off)) => {
                painter.extend(egui::Shape::dashed_line(&path, Stroke::new(width, colour), on, off));
            }
        }
    }

    let mut released = false;
    let ids: Vec<String> = def_now.components.iter().map(|c| c.id.clone()).collect();
    for cid in &ids {
        let Some(c) = def_now.component(cid).cloned() else { continue };
        let selected = selected_now.contains(cid);
        let r = place(cid);
        if !canvas.intersects(r) {
            continue;
        }
        let h = health(cx, &def_now, cid);
        let faded = !shown.contains(cid);
        let (colour, width, tag) = match h {
            Health::NoTelemetry => (p.dim, 1.0, ""),
            Health::Unknown => (p.dim, 1.0, "NO DATA"),
            Health::Stale => (p.dim, 1.5, "STALE"),
            Health::Invalid => (p.bad, 2.0, "INVALID"),
            Health::Normal => (p.text, 1.5, ""),
            Health::Warn => (p.warn, 2.5, "WARN"),
            Health::Alarm => (p.bad, 3.0, "ALARM"),
        };
        let colour = if faded { colour.gamma_multiply(0.3) } else { colour };
        painter.rect_filled(r, 3.0, p.panel);
        if h == Health::Unknown {
            let pts = vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            painter.extend(egui::Shape::dashed_line(&pts, Stroke::new(width, colour), 4.0, 4.0));
        } else {
            painter.rect_stroke(r, 3.0, Stroke::new(width, colour), egui::StrokeKind::Inside);
        }
        if selected {
            painter.rect_stroke(r.expand(3.0), 4.0, Stroke::new(1.5, p.accent), egui::StrokeKind::Outside);
        }
        let font = (unit * 1.7).clamp(8.0, 13.0);
        symbol(
            &painter,
            c.ty,
            Rect::from_min_max(r.min + Vec2::new(0.0, font + 2.0), r.max),
            Stroke::new(1.3, colour),
        );
        painter.text(
            r.left_top() + Vec2::new(4.0, 2.0),
            Align2::LEFT_TOP,
            &c.id,
            FontId::monospace(font),
            colour,
        );
        if !tag.is_empty() {
            painter.text(
                r.right_top() + Vec2::new(-4.0, 2.0),
                Align2::RIGHT_TOP,
                tag,
                FontId::proportional(font * 0.85),
                colour,
            );
        }
        // A firing check is shown apart from the data state: a different question, a different mark.
        let checks = firing(cx, cid);
        if !checks.is_empty() && !edit {
            let d = r.right_bottom() + Vec2::new(-9.0, -9.0);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    d + Vec2::new(0.0, -7.0),
                    d + Vec2::new(7.0, 0.0),
                    d + Vec2::new(0.0, 7.0),
                    d + Vec2::new(-7.0, 0.0),
                ],
                p.warn,
                Stroke::new(1.0, p.background),
            ));
            painter.text(d, Align2::CENTER_CENTER, "!", FontId::proportional(10.0), p.background);
        }
        // Readouts: each bound value, and what a model expects it to be when a check supplies that.
        if !edit && unit > 3.0 {
            // Readouts stay in their own column, so a long line cannot run into the next component.
            let painter = painter
                .with_clip_rect(Rect::from_min_max(Pos2::new(r.min.x, r.max.y), Pos2::new(r.max.x + 9.0 * unit, canvas.max.y)).intersect(canvas));
            let mut y = r.max.y + 2.0;
            for m in &c.measurements {
                let s = cx.reading(&m.channel);
                let mut line = format!("{} {} {}", view::tidy(&m.role), s.0, s.1);
                for chk in def_now.checks.iter().filter(|k| k.observed == m.channel && k.expected.is_some()) {
                    if let Some(e) = cx.estimate(&format!("chk.{}.expected", chk.id)) {
                        line.push_str(&format!("   model {}", view::number(e, None)));
                        break;
                    }
                }
                painter.text(
                    Pos2::new(r.min.x, y),
                    Align2::LEFT_TOP,
                    line,
                    FontId::monospace(font * 0.85),
                    if faded { s.2.gamma_multiply(0.3) } else { s.2 },
                );
                y += font;
            }
            if !checks.is_empty() {
                painter.text(
                    Pos2::new(r.min.x, y),
                    Align2::LEFT_TOP,
                    format!("check: {}", checks.join(", ")),
                    FontId::proportional(font * 0.85),
                    p.warn,
                );
            }
        }
        let resp = ui.interact(
            r,
            id.with(("c", cid.as_str())),
            if edit { Sense::click_and_drag() } else { Sense::click() },
        );
        if resp.clicked() || resp.drag_started() {
            let extend = ui.input(|i| i.modifiers.shift || i.modifiers.command);
            if !selected {
                if !extend {
                    v.editor.selected.clear();
                }
                v.editor.selected.push(cid.clone());
            } else if extend && resp.clicked() {
                v.editor.selected.retain(|s| s != cid);
            }
        }
        if edit && resp.dragged() {
            v.drag = Some(v.drag.unwrap_or(Vec2::ZERO) + resp.drag_delta() / unit);
        }
        if edit && resp.drag_stopped() {
            released = true;
        }
        if !c.name.is_empty() {
            resp.on_hover_text(format!("{} ({:?})\n{}", c.name, c.ty, c.description).to_lowercase());
        }
        // Ports: dots on the sides. In edit mode, click one and then another to connect them.
        for port in &c.ports {
            let Some(at) = port_at(cid, &port.id) else { continue };
            let end = format!("{cid}.{}", port.id);
            let pending = v.editor.pending.as_deref() == Some(end.as_str());
            painter.circle(
                at,
                if pending { 5.0 } else { 3.0 },
                if pending { p.accent } else { p.panel },
                Stroke::new(1.2, colour),
            );
            if edit {
                let hit = ui.interact(
                    Rect::from_center_size(at, Vec2::splat(12.0)),
                    id.with(("p", end.as_str())),
                    Sense::click(),
                );
                if hit.clicked() {
                    v.editor.click_port(&end);
                }
                hit.on_hover_text(format!("{end} ({:?})", port.medium).to_lowercase());
            }
        }
    }
    if released {
        if let Some(d) = v.drag.take() {
            if v.editor.move_selected([d.x, d.y]) {
                v.places_changed = true;
            }
        }
    }
    if !edit {
        return;
    }

    // Keys, only while the pointer is over the diagram and no text box has focus.
    let typing = ui.ctx().memory(|m| m.focused().is_some());
    if !typing && ui.rect_contains_pointer(rect) {
        let (undo, redo, dup, del) = ui.input(|i| {
            let cmd = i.modifiers.command;
            (
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                cmd && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                cmd && i.key_pressed(egui::Key::D),
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
            )
        });
        let changed =
            (undo && v.editor.undo()) || (redo && v.editor.redo()) || (dup && v.editor.duplicate_selected()) || (del && v.editor.delete_selected());
        v.places_changed |= changed;
    }

    // Palette and tools along the top.
    let bar = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + 50.0));
    let mut top = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::top_down(egui::Align::Min)));
    top.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("EDITING").strong().color(p.accent));
        for ty in COMPONENT_TYPES {
            if ui.small_button(format!("+ {ty:?}").to_lowercase()).clicked() {
                let centre = (canvas.center() - origin) / unit;
                if v.editor.add(ty, [centre.x - BOX.x / 2.0, centre.y - BOX.y / 2.0]).is_some() {
                    v.places_changed = true;
                }
            }
        }
    });
    top.horizontal_wrapped(|ui| {
        if ui.add_enabled(v.editor.can_undo(), egui::Button::new("undo").small()).clicked() {
            v.places_changed |= v.editor.undo();
        }
        if ui.add_enabled(v.editor.can_redo(), egui::Button::new("redo").small()).clicked() {
            v.places_changed |= v.editor.redo();
        }
        if ui
            .add_enabled(!v.editor.selected.is_empty(), egui::Button::new("duplicate").small())
            .clicked()
        {
            v.places_changed |= v.editor.duplicate_selected();
        }
        if ui
            .add_enabled(!v.editor.selected.is_empty(), egui::Button::new("delete").small())
            .clicked()
        {
            v.places_changed |= v.editor.delete_selected();
        }
        ui.add(egui::TextEdit::singleline(&mut v.search).hint_text("find").desired_width(90.0));
        let save = ui.add_enabled(v.editor.dirty, egui::Button::new("save system file").small());
        if save.clicked() {
            v.note = Some(match downrange_ui::files::write(&v.path, &v.editor.def.to_toml()) {
                Ok(()) => {
                    v.editor.dirty = false;
                    format!("saved {}", v.path)
                }
                Err(e) => format!("not saved: {e}"),
            });
        }
        // The inspector for one selected component: its name and its bindings.
        if let [only] = v.editor.selected.as_slice() {
            let only = only.clone();
            ui.separator();
            ui.label(&only);
            let mut name = v.editor.def.component(&only).map(|c| c.name.clone()).unwrap_or_default();
            if ui
                .add(egui::TextEdit::singleline(&mut name).hint_text("name").desired_width(110.0))
                .changed()
            {
                v.editor.rename(&only, &name);
            }
            ui.add(egui::TextEdit::singleline(&mut v.bind_role).hint_text("role").desired_width(60.0));
            egui::ComboBox::from_id_salt(id.with("bind"))
                .selected_text(if v.bind_channel.is_empty() { "channel" } else { v.bind_channel.as_str() })
                .width(130.0)
                .show_ui(ui, |ui| {
                    for ch in &cx.hello.channels {
                        if ui.selectable_label(v.bind_channel == ch.name, &ch.name).clicked() {
                            v.bind_channel = ch.name.clone();
                            v.bind_unit = ch.unit.clone();
                        }
                    }
                });
            if ui.small_button("bind").clicked() {
                v.editor.bind(&only, &v.bind_role.clone(), &v.bind_channel.clone(), &v.bind_unit.clone());
            }
            let bound: Vec<(String, String)> = v
                .editor
                .def
                .component(&only)
                .map(|c| c.measurements.iter().map(|m| (m.role.clone(), m.channel.clone())).collect())
                .unwrap_or_default();
            for (role, channel) in bound {
                if ui
                    .small_button(format!("{role}={channel} x"))
                    .on_hover_text("Remove this binding")
                    .clicked()
                {
                    v.editor.bind(&only, &role, "", "");
                }
            }
        }
    });
    // What the editor has to say, along the bottom: a refusal, a pending connection, or how to use it.
    let status = match (&v.editor.refused, &v.editor.pending, &v.note) {
        (Some(why), _, _) => (format!("Not done: {why}"), p.bad),
        (None, Some(port), _) => (
            format!("Connecting from {port}. Click another port, or the background to cancel."),
            p.accent,
        ),
        (None, None, Some(note)) => (note.clone(), p.dim),
        _ => (
            "Drag to move. Click a port, then another, to connect. Delete, Ctrl+D, Ctrl+Z, Ctrl+Y. Nothing here reaches hardware.".to_string(),
            p.dim,
        ),
    };
    painter.text(
        rect.left_bottom() + Vec2::new(4.0, -4.0),
        Align2::LEFT_BOTTOM,
        status.0,
        FontId::proportional(11.0),
        status.1,
    );
    if v.editor.dirty {
        painter.text(
            rect.right_bottom() + Vec2::new(-4.0, -4.0),
            Align2::RIGHT_BOTTOM,
            "unsaved changes",
            FontId::proportional(11.0),
            p.warn,
        );
    }
}

fn sysedit_grid() -> f32 {
    downrange_ui::sysedit::GRID
}

/// Positions as stored in a layout.
pub fn places_of(v: &SysView) -> BTreeMap<String, [f32; 2]> {
    v.editor.places.clone()
}

#[cfg(test)]
mod tests {
    //! The editor driven the way a person drives it: pointer and key events fed to egui, with no
    //! window. These check that a click selects, a drag moves, two port clicks connect and the
    //! keys undo. They do not check what the diagram looks like.
    use super::*;
    use downrange_core::ipc::Hello;
    use downrange_core::schema::Mission;
    use downrange_ui::link::Model;

    const AREA: Rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1200.0, 800.0));

    struct Rig {
        ctx: egui::Context,
        model: Model,
        hello: Hello,
        view: SysView,
        t: f64,
    }

    impl Rig {
        fn new() -> Rig {
            let m = Mission::from_toml(include_str!("../../../missions/demo-loop.toml")).unwrap();
            let def = SystemDef::from_toml(include_str!("../../../systems/demo-loop.system.toml")).unwrap();
            let mut view = SysView::load("/nonexistent", Places::new());
            view.problem = None;
            view.editor = Editor::new(def, Places::new());
            Rig {
                ctx: egui::Context::default(),
                model: Model::default(),
                hello: Hello {
                    protocol: downrange_core::ipc::PROTOCOL,
                    mission: m.name.clone(),
                    channels: m.channels.clone(),
                    health_fields: Vec::new(),
                    source: "live".into(),
                    estimated: Vec::new(),
                    analysis: None,
                    daemon_version: String::new(),
                },
                view,
                t: 0.0,
            }
        }

        /// One frame with these input events.
        fn frame(&mut self, events: Vec<egui::Event>, edit: bool) {
            self.t += 0.05;
            // egui learns which modifiers are held from its own event, not from the key event.
            let held = events.iter().find_map(|e| match e {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            });
            let mut events = events;
            if let Some(m) = held {
                events.insert(0, egui::Event::ModifiersChanged(m));
            }
            let input = egui::RawInput {
                screen_rect: Some(AREA),
                time: Some(self.t),
                events,
                ..Default::default()
            };
            let cx = Ctx::new(&self.model, &self.hello, 1);
            let view = &mut self.view;
            let mut out = self.ctx.run_ui(input, |ui| draw(ui, &cx, AREA, edit, (0, 0), view));
            // No renderer here to take the font textures. egui asserts in debug builds that
            // they were handled, so say they were.
            out.textures_delta.clear();
        }

        fn press(&mut self, at: Pos2, down: bool, edit: bool) {
            self.frame(
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: down,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                edit,
            );
        }

        fn click(&mut self, at: Pos2, edit: bool) {
            self.frame(vec![egui::Event::PointerMoved(at)], edit);
            self.press(at, true, edit);
            self.press(at, false, edit);
            self.frame(Vec::new(), edit);
        }

        fn centre(&self, cid: &str, edit: bool) -> Pos2 {
            let (_, origin, unit) = frame(AREA, edit, &self.view);
            box_rect(&self.view.editor.places, origin, unit, cid).center()
        }

        fn port(&self, cid: &str, port: &str) -> Pos2 {
            let (_, origin, unit) = frame(AREA, true, &self.view);
            port_pos(&self.view.editor.def, &self.view.editor.places, origin, unit, cid, port).unwrap()
        }
    }

    #[test]
    fn a_click_selects_and_monitoring_mode_cannot_change_the_definition() {
        let mut r = Rig::new();
        let before = r.view.editor.def.clone();
        let at = r.centre("P1", false);
        r.click(at, false);
        assert_eq!(r.view.editor.selected, vec!["P1".to_string()]);
        // Dragging in monitoring mode moves nothing.
        r.press(at, true, false);
        for k in 1..=6 {
            r.frame(vec![egui::Event::PointerMoved(at + Vec2::new(15.0 * k as f32, 0.0))], false);
        }
        r.press(at + Vec2::new(90.0, 0.0), false, false);
        assert_eq!(r.view.editor.def, before);
        assert!(!r.view.editor.dirty && !r.view.editor.can_undo());
        // A click on empty background clears the selection.
        r.click(Pos2::new(1150.0, 700.0), false);
        assert!(r.view.editor.selected.is_empty());
    }

    #[test]
    fn a_drag_moves_a_component_by_whole_grid_steps_and_ctrl_z_puts_it_back() {
        let mut r = Rig::new();
        let start = r.view.editor.places["M1"];
        let at = r.centre("M1", true);
        let (_, _, unit) = frame(AREA, true, &r.view);
        r.frame(vec![egui::Event::PointerMoved(at)], true);
        r.press(at, true, true);
        let far = at + Vec2::new(10.0 * unit, 4.0 * unit);
        for k in 1..=8 {
            r.frame(vec![egui::Event::PointerMoved(at + (far - at) * (k as f32 / 8.0))], true);
        }
        r.press(far, false, true);
        r.frame(Vec::new(), true);
        let moved = r.view.editor.places["M1"];
        assert!(
            (moved[0] - start[0] - 10.0).abs() <= 2.0 && (moved[1] - start[1] - 4.0).abs() <= 2.0,
            "{start:?} -> {moved:?}"
        );
        assert_eq!(moved[0] % 2.0, 0.0, "on the grid");
        assert!(r.view.places_changed && r.view.editor.can_undo());
        // Ctrl+Z with the pointer over the diagram.
        r.frame(
            vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            true,
        );
        assert_eq!(r.view.editor.places["M1"], start);
        assert!(r.view.editor.can_redo());
    }

    #[test]
    fn two_port_clicks_connect_and_an_impossible_connection_is_refused_on_screen() {
        let mut r = Rig::new();
        let id = r.view.editor.add(ComponentType::Valve, [86.0, 30.0]).unwrap();
        let n = r.view.editor.def.connections.len();
        // The new valve's inlet to the flow meter's outlet: liquid to liquid.
        let (a, b) = (r.port(&id, "in"), r.port("FT1", "out"));
        r.click(a, true);
        assert_eq!(r.view.editor.pending.as_deref(), Some(format!("{id}.in").as_str()));
        r.click(b, true);
        assert_eq!(r.view.editor.def.connections.len(), n + 1);
        assert!(r.view.editor.pending.is_none());
        // Its outlet to the motor's electrical supply: refused, nothing added, and the reason is kept to show.
        let (a, b) = (r.port(&id, "out"), r.port("M1", "supply"));
        r.click(a, true);
        r.click(b, true);
        assert_eq!(r.view.editor.def.connections.len(), n + 1);
        assert!(
            r.view.editor.refused.as_deref().is_some_and(|w| w.contains("cannot join")),
            "{:?}",
            r.view.editor.refused
        );
        // The Delete key removes the selected component and the connection with it.
        r.view.editor.selected = vec![id.clone()];
        let over = r.centre("TK1", true);
        r.frame(vec![egui::Event::PointerMoved(over)], true);
        r.frame(
            vec![egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
        );
        assert!(r.view.editor.def.component(&id).is_none());
        assert_eq!(r.view.editor.def.connections.len(), n);
    }
}

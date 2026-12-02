//! The start screen. What a person sees when they open Downrange with nothing running: the
//! workspaces they used lately, templates to start from, a blank one to design, and updates.
//!
//! It only chooses. Opening a workspace is handed to the `downrange` launcher, which starts the
//! daemon and the console for it and brings this screen back when the console is closed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};

use downrange_setup::workspace::{self, Info, Recent, TEMPLATES};
use eframe::egui::{self, Color32, RichText};

/// How a workspace is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Replay its recording if it has one, otherwise listen.
    Default,
    /// Listen for live data even if there is a recording.
    Live,
    /// Open with the layout editor on.
    Edit,
}

enum Update {
    Idle,
    Running(&'static str, Receiver<Result<String, String>>),
    /// What the check said, and whether there is something to install.
    Checked(String, bool),
    Done(String),
    Failed(String),
}

pub struct Home {
    recent: Vec<(workspace::RecentEntry, Result<Info, String>)>,
    workspaces: PathBuf,
    new_name: String,
    message: String,
    /// Good news for the message line: shown plainly, not in the error colour.
    notice: String,
    update: Update,
    /// Set when the person has chosen. The window then closes.
    pub chosen: Option<(PathBuf, Mode)>,
    gallery: Gallery,
    /// What was typed for each device on the start screen: address, and callsign to follow.
    device_addr: std::collections::HashMap<&'static str, String>,
    device_call: std::collections::HashMap<&'static str, String>,
}

/// The templates as cards with their pictures, and one shown large before it is opened.
/// The start screen on a computer and the one in a browser tab both show this.
#[derive(Default)]
pub struct Gallery {
    /// The template shown large, before it is opened.
    pub selected: Option<&'static str>,
    /// Template pictures, loaded on first draw.
    pictures: std::collections::HashMap<&'static str, egui::TextureHandle>,
}

/// A picture of each template's first page, built into the program.
const PICTURES: &[(&str, &[u8])] = &[
    ("rocket", include_bytes!("../assets/previews/rocket.jpg")),
    ("orbit", include_bytes!("../assets/previews/orbit.jpg")),
    ("stand", include_bytes!("../assets/previews/stand.jpg")),
    ("loop", include_bytes!("../assets/previews/loop.jpg")),
    ("pass", include_bytes!("../assets/previews/pass.jpg")),
    ("tvac", include_bytes!("../assets/previews/tvac.jpg")),
    ("balloon", include_bytes!("../assets/previews/balloon.jpg")),
    ("drone", include_bytes!("../assets/previews/drone.jpg")),
    ("fsae", include_bytes!("../assets/previews/fsae.jpg")),
    ("fsae-ev", include_bytes!("../assets/previews/fsae-ev.jpg")),
    ("baja", include_bytes!("../assets/previews/baja.jpg")),
    ("solar", include_bytes!("../assets/previews/solar.jpg")),
    ("cansat", include_bytes!("../assets/previews/cansat.jpg")),
];

/// Where a template's data comes from, in a few words.
pub(crate) fn source_of(id: &str) -> &'static str {
    match id {
        "rocket" => "Real flight data",
        "orbit" => "Simulated, plays 60 times fast",
        "loop" => "Simulated, with model checks",
        "pass" | "tvac" | "balloon" => "Simulated, plays 10 times fast",
        "baja" => "Simulated, plays 4 times fast",
        "solar" => "Simulated, plays 60 times fast",
        _ => "Simulated, real time",
    }
}

// The start screen's colours: the console's dark theme.
pub(crate) const BG: Color32 = Color32::from_rgb(11, 13, 17);
pub(crate) const PANEL: Color32 = Color32::from_rgb(19, 23, 29);
pub(crate) const LINE: Color32 = Color32::from_rgb(42, 49, 58);
pub(crate) const TEXT: Color32 = Color32::from_rgb(222, 227, 233);
pub(crate) const DIM: Color32 = Color32::from_rgb(122, 133, 146);
pub(crate) const ACCENT: Color32 = Color32::from_rgb(77, 163, 255);

/// Where feedback goes. Issue forms there ask what was tried and what happened.
pub const FEEDBACK_URL: &str = "https://github.com/joeyheo/downrange/issues/new/choose";
/// The source code, which the AGPL says users of the program must be able to get.
pub const SOURCE_URL: &str = "https://github.com/joeyheo/downrange";

/// Open a web page in a new browser tab. Nothing is sent unless the person sends it there.
#[cfg(target_arch = "wasm32")]
pub fn open_link(url: &str) {
    if let Some(w) = eframe::web_sys::window() {
        let _ = w.open_with_url_and_target(url, "_blank");
    }
}

/// Open a web page in the system browser. Nothing is sent unless the person sends it there.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_link(url: &str) {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let _ = cmd.spawn();
}

/// Feedback, source and the notice the AGPL asks an interactive program to show.
pub fn about(ui: &mut egui::Ui) {
    let dim = Color32::from_gray(150);
    ui.horizontal(|ui| {
        if ui.button("Send feedback").on_hover_text(FEEDBACK_URL).clicked() {
            open_link(FEEDBACK_URL);
        }
        if ui.button("Source code").on_hover_text(SOURCE_URL).clicked() {
            open_link(SOURCE_URL);
        }
    });
    ui.label(
        RichText::new(format!(
            "Downrange {}. Copyright 2026 Sunghyun Heo. Free software under the GNU Affero General Public License v3: you may share and change it under its terms. It comes with no warranty. Not certified for flight; don't base safety decisions on it.",
            downrange_core::version::APP
        ))
        .small()
        .color(dim),
    );
}

fn sibling(name: &str) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let p = exe.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("{} is not next to this program", p.display()))
    }
}

fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} min ago", s / 60),
        5400..=129_599 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86_400),
    }
}

impl Gallery {
    fn picture(&mut self, ctx: &egui::Context, id: &'static str) -> Option<egui::TextureHandle> {
        if let Some(t) = self.pictures.get(id) {
            return Some(t.clone());
        }
        let bytes = PICTURES.iter().find(|p| p.0 == id)?.1;
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let tex = ctx.load_texture(
            format!("template-{id}"),
            egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
            egui::TextureOptions::LINEAR,
        );
        self.pictures.insert(id, tex.clone());
        Some(tex)
    }

    /// One template as a card: its picture, name, where its data comes from. Returns true
    /// when it is clicked.
    fn card(&mut self, ui: &mut egui::Ui, t: &'static workspace::Template, width: f32) -> bool {
        let pic_h = width * 0.589;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, pic_h + 78.0), egui::Sense::click());
        let painter = ui.painter_at(rect);
        let hot = resp.hovered() || self.selected == Some(t.id);
        painter.rect_filled(rect, 8.0, PANEL);
        let pic = egui::Rect::from_min_size(rect.min, egui::vec2(width, pic_h));
        if let Some(tex) = self.picture(ui.ctx(), t.id) {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(tex.id(), pic.shrink(1.0), uv, Color32::WHITE);
        }
        painter.rect_stroke(
            rect,
            8.0,
            egui::Stroke::new(if hot { 2.0 } else { 1.0 }, if hot { ACCENT } else { LINE }),
            egui::StrokeKind::Inside,
        );
        let x = rect.min.x + 12.0;
        painter.text(
            egui::pos2(x, pic.max.y + 10.0),
            egui::Align2::LEFT_TOP,
            t.title,
            egui::FontId::proportional(16.0),
            TEXT,
        );
        painter.text(
            egui::pos2(x, pic.max.y + 32.0),
            egui::Align2::LEFT_TOP,
            source_of(t.id),
            egui::FontId::proportional(12.5),
            if t.id == "rocket" { ACCENT } else { DIM },
        );
        painter.text(
            egui::pos2(x, pic.max.y + 52.0),
            egui::Align2::LEFT_TOP,
            "Preview",
            egui::FontId::proportional(12.0),
            if hot { ACCENT } else { DIM },
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp.clicked()
    }

    /// The chosen template large, with what it shows and the button that opens it. Returns
    /// true when that button is pressed. `footer` says what opening it does.
    fn preview(&mut self, ui: &mut egui::Ui, id: &'static str, footer: &str) -> bool {
        let Some(t) = TEMPLATES.iter().find(|t| t.id == id) else { return false };
        let mut open = false;
        let mut back = false;
        egui::Frame::new()
            .fill(PANEL)
            .stroke(egui::Stroke::new(1.0, LINE))
            .corner_radius(8.0)
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.title).size(22.0).color(TEXT));
                    ui.label(RichText::new(source_of(id)).color(if id == "rocket" { ACCENT } else { DIM }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Back to all templates").clicked() {
                            back = true;
                        }
                        let go = egui::Button::new(RichText::new(format!("Open {}", t.title)).size(15.0).color(Color32::BLACK)).fill(ACCENT);
                        if ui.add(go).clicked() {
                            open = true;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(RichText::new(t.what).color(TEXT));
                ui.add_space(10.0);
                if let Some(tex) = self.picture(ui.ctx(), id) {
                    let w = ui.available_width();
                    let size = tex.size_vec2();
                    let h = w * size.y / size.x;
                    ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(w, h)).corner_radius(6.0));
                }
                ui.add_space(8.0);
                ui.label(RichText::new(footer).color(DIM));
            });
        if open || back {
            self.selected = None;
        }
        open
    }

    /// The cards, or the selected one large. Returns the template to open.
    pub fn show(&mut self, ui: &mut egui::Ui, footer: &str) -> Option<&'static str> {
        if let Some(id) = self.selected {
            return self.preview(ui, id, footer).then_some(id);
        }
        let gap = 14.0;
        let width = ui.available_width();
        let per_row = ((width + gap) / (260.0 + gap)).floor().clamp(1.0, 4.0) as usize;
        let card_w = (width - gap * (per_row as f32 - 1.0)) / per_row as f32;
        let mut clicked = None;
        for row in TEMPLATES.chunks(per_row) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for t in row {
                    if self.card(ui, t, card_w) {
                        clicked = Some(t.id);
                    }
                }
            });
            ui.add_space(gap);
        }
        if clicked.is_some() {
            self.selected = clicked;
        }
        None
    }
}

impl Home {
    pub fn new(workspaces: PathBuf) -> Home {
        let list = Recent::load(&workspace::recent_path());
        let recent = list.entries.into_iter().map(|e| (e.clone(), workspace::inspect(&e.dir))).collect();
        Home {
            recent,
            workspaces,
            new_name: String::new(),
            message: String::new(),
            notice: String::new(),
            update: Update::Idle,
            chosen: None,
            gallery: Gallery::default(),
            device_addr: Default::default(),
            device_call: Default::default(),
        }
    }

    fn choose(&mut self, dir: PathBuf, mode: Mode) {
        self.chosen = Some((dir, mode));
    }

    pub fn use_template(&mut self, id: &str) {
        match workspace::create_from_template(id, &self.workspaces) {
            Ok(dir) => self.choose(dir, Mode::Default),
            Err(e) => self.message = e,
        }
    }

    pub fn create_blank(&mut self) {
        let name = if self.new_name.trim().is_empty() {
            "My console".to_string()
        } else {
            self.new_name.trim().to_string()
        };
        match workspace::create_blank(&name, &self.workspaces) {
            Ok(dir) => self.choose(dir, Mode::Edit),
            Err(e) => self.message = e,
        }
    }

    /// Several things dropped at once. CSV files go into one workspace, lined up on one clock,
    /// as a flight computer's logs and a second one's of the same flight. Anything else: the first.
    pub fn dropped_all(&mut self, paths: &[PathBuf]) {
        let tables: Vec<&PathBuf> = paths.iter().filter(|p| is_table(p)).collect();
        if paths.len() < 2 || tables.len() != paths.len() {
            if let Some(p) = paths.first() {
                self.dropped(p);
            }
            return;
        }
        let folder = paths[0]
            .parent()
            .and_then(|d| d.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("flight")
            .to_string();
        let out = workspace::free_dir(&self.workspaces, &folder);
        let run = sibling("downranged").and_then(|v| {
            Command::new(v)
                .arg("import")
                .args(paths)
                .arg("--out")
                .arg(&out)
                .arg("--name")
                .arg(&folder)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| e.to_string())
        });
        match run {
            Ok(o) if o.status.success() => self.choose(out, Mode::Default),
            Ok(o) => {
                self.message = format!(
                    "Could not import those {} files: {}",
                    paths.len(),
                    String::from_utf8_lossy(&o.stderr).trim()
                )
            }
            Err(e) => self.message = format!("Could not import those {} files: {e}", paths.len()),
        }
    }

    /// Something was dropped on the window: a workspace folder to open, or a CSV to import.
    pub fn dropped(&mut self, path: &Path) {
        if path.is_dir() {
            match workspace::inspect(path) {
                Ok(_) => self.choose(path.to_path_buf(), Mode::Default),
                Err(e) => self.message = e,
            }
            return;
        }
        if !is_table(path) {
            self.message = format!("{} is not a workspace folder or a CSV file.", path.display());
            return;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("import");
        let out = workspace::free_dir(&self.workspaces, stem);
        let run = sibling("downranged").and_then(|v| {
            Command::new(v)
                .arg("import")
                .arg(path)
                .arg("--out")
                .arg(&out)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| e.to_string())
        });
        match run {
            Ok(o) if o.status.success() => self.choose(out, Mode::Default),
            Ok(o) => self.message = format!("Could not import {}: {}", path.display(), String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => self.message = format!("Could not import {}: {e}", path.display()),
        }
    }

    /// `downranged hotfire` on a workspace's recording, into its hotfire folder, then the page
    /// opened in the browser. The figures go in the message line.
    fn static_fire(&mut self, dir: &Path) {
        let out = dir.join("hotfire");
        let run = sibling("downranged").and_then(|v| {
            Command::new(v)
                .arg("hotfire")
                .arg(dir.join("data.mcap"))
                .arg("--out")
                .arg(&out)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| e.to_string())
        });
        match run {
            Ok(o) if o.status.success() => {
                let j: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
                let n = |k: &str| j[k].as_f64().unwrap_or(f64::NAN);
                self.message.clear();
                self.notice = format!(
                    "Static fire: {:.1} N·s, class {}, burn {:.2} s, peak {:.0} N. Written to {}.",
                    n("total_impulse_ns"),
                    j["class"].as_str().unwrap_or("?"),
                    n("burn_time_s"),
                    n("peak_thrust_n"),
                    out.display()
                );
                if let Some(page) = j["html"].as_str() {
                    open_link(page);
                }
            }
            Ok(o) => {
                self.notice.clear();
                self.message = format!("Could not make the report: {}", String::from_utf8_lossy(&o.stderr).trim())
            }
            Err(e) => {
                self.notice.clear();
                self.message = format!("Could not make the report: {e}")
            }
        }
    }

    fn forget(&mut self, dir: &Path) {
        let mut list = Recent::load(&workspace::recent_path());
        list.forget(dir);
        let _ = list.save(&workspace::recent_path());
        self.recent.retain(|(e, _)| e.dir != dir);
    }

    fn run_updater(&mut self, what: &'static str, args: &'static [&'static str]) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = sibling("downrange-update")
                .and_then(|p| Command::new(p).args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string()))
                .and_then(|o| {
                    if o.status.success() {
                        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
                    } else {
                        Err(String::from_utf8_lossy(&o.stderr)
                            .trim()
                            .trim_start_matches("downrange-update: ")
                            .to_string())
                    }
                });
            let _ = tx.send(result);
        });
        self.update = Update::Running(what, rx);
    }

    fn poll_update(&mut self) {
        let Update::Running(what, rx) = &self.update else { return };
        let Ok(result) = rx.try_recv() else { return };
        self.update = match (result, *what) {
            (Ok(text), "check") => {
                let available = text.contains("is available");
                Update::Checked(text.lines().take(14).collect::<Vec<_>>().join("\n"), available)
            }
            (Ok(text), _) => Update::Done(text),
            (Err(e), _) => Update::Failed(e),
        };
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        self.poll_update();
        let now = workspace::now_unix();
        let dim = Color32::from_gray(150);
        let mut picked: Option<(PathBuf, Mode)> = None;
        let mut forget: Option<PathBuf> = None;
        let mut report: Option<PathBuf> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Downrange").size(34.0).family(crate::fonts::display()).color(TEXT));
                ui.label(RichText::new(format!("{}  early preview", downrange_core::version::APP)).color(DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Send feedback").on_hover_text(FEEDBACK_URL).clicked() {
                        open_link(FEEDBACK_URL);
                    }
                });
            });
            ui.label(
                RichText::new("A ground station for rockets, satellites, test stands and anything else that sends telemetry. It runs on this computer and needs no account or network.")
                    .size(15.0)
                    .color(TEXT),
            );
            ui.add_space(12.0);
            // Three steps, in the order a new person takes them.
            ui.columns(3, |cols| {
                for (k, (head, body)) in [
                    ("See one working", "Pick a template below. It opens with data already flowing, so you can see a whole console before you build anything."),
                    ("Connect your vehicle", "Point a workspace at its serial port, UDP address, CAN bus or ground station radio, then Go live. Logs from earlier tests: drop the CSV on this window."),
                    ("Make it yours", "Press edit to move, resize and add widgets, set limits and clocks, then save the layout. It is a plain text file."),
                ]
                .into_iter()
                .enumerate()
                {
                    egui::Frame::new().fill(PANEL).stroke(egui::Stroke::new(1.0, LINE)).corner_radius(8.0).inner_margin(12.0).show(&mut cols[k], |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(70.0);
                        // Ragged right, not justified: easier to read in a narrow box.
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{}", k + 1)).size(18.0).strong().color(ACCENT));
                                ui.label(RichText::new(head).size(15.0).strong().color(TEXT));
                            });
                            ui.label(RichText::new(body).color(DIM));
                        });
                    });
                }
            });
            if !self.message.is_empty() {
                ui.add_space(6.0);
                ui.colored_label(Color32::from_rgb(248, 81, 73), &self.message);
            }
            if !self.notice.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(&self.notice).color(TEXT));
            }
            if !self.recent.is_empty() {
                ui.add_space(18.0);
                ui.label(RichText::new("Pick up where you left off").size(19.0).strong().color(TEXT));
            }
            for (entry, info) in &self.recent {
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    let mut detail = String::new();
                    ui.horizontal(|ui| {
                        match info {
                            Ok(i) => {
                                if ui.button(RichText::new(&i.name).size(16.0).strong()).on_hover_text("Open").clicked() {
                                    picked = Some((entry.dir.clone(), Mode::Default));
                                }
                                let kind = if i.has_recording {
                                    "has a recording"
                                } else if i.input.is_some() {
                                    "live input set up"
                                } else if i.simulator.is_some() {
                                    "simulated data"
                                } else {
                                    "waiting for data"
                                };
                                detail = format!("{} channels, {kind}, opened {}", i.channels, ago(entry.opened, now));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("forget").on_hover_text("Take it off this list. The folder is not touched.").clicked() {
                                        forget = Some(entry.dir.clone());
                                    }
                                    if ui.button("Edit layout").clicked() {
                                        picked = Some((entry.dir.clone(), Mode::Edit));
                                    }
                                    if i.has_recording && ui.button("Go live").on_hover_text("Listen for new data instead of replaying the recording").clicked() {
                                        picked = Some((entry.dir.clone(), Mode::Live));
                                    }
                                    if i.has_recording
                                        && i.has_force
                                        && ui
                                            .button("Static fire report")
                                            .on_hover_text("The IREC CSV, plots, total impulse, burn time and motor class, from the recording. Written to the hotfire folder in the workspace.")
                                            .clicked()
                                    {
                                        report = Some(entry.dir.clone());
                                    }
                                });
                            }
                            Err(why) => {
                                ui.label(RichText::new(&entry.name).size(16.0).color(dim));
                                detail = why.clone();
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("forget").clicked() {
                                        forget = Some(entry.dir.clone());
                                    }
                                });
                            }
                        }
                    });
                    let colour = if info.is_ok() { dim } else { Color32::from_rgb(227, 179, 65) };
                    ui.label(RichText::new(detail).color(colour));
                    ui.label(RichText::new(entry.dir.display().to_string()).small().color(dim));
                });
            }

            ui.add_space(18.0);
            ui.label(RichText::new("Start from a template").size(19.0).strong().color(TEXT));
            ui.label(RichText::new("Click one to see it large. Each is a complete console: pages, limits, a planned sequence, clocks and a procedure.").color(DIM));
            ui.add_space(8.0);
            if let Some(id) = self.gallery.show(
                ui,
                "It is copied into a new folder that is yours to change. It opens with data already flowing. To connect your own vehicle, describe its packets in the workspace's mission file and say where they come from in workspace.toml.",
            ) {
                self.use_template(id);
            }
            ui.add_space(16.0);
            ui.label(RichText::new("Design a new one").size(18.0).strong());
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("My console").desired_width(220.0));
                if ui.button("Create and open the editor").clicked() {
                    self.create_blank();
                }
            });
            ui.label(RichText::new("You get a small mission file to rename and an empty layout in edit mode. Or drop a CSV log on this window: Downrange proposes the mission file and the pages from it.").color(dim));
            ui.label(RichText::new(format!("New workspaces go in {}", self.workspaces.display())).small().color(dim));

            ui.add_space(16.0);
            ui.label(RichText::new("Connect a device").size(18.0).strong());
            ui.label(RichText::new("Ground equipment Downrange reads in its own format. No mission file to write: the console comes with it.").color(dim));
            for d in downrange_setup::devices::DEVICES {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(d.title).strong());
                    ui.label(RichText::new(d.what).color(dim));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Address");
                    let addr = self.device_addr.entry(d.id).or_insert_with(|| d.usual_address.split_whitespace().nth(1).unwrap_or("").to_string());
                    ui.add(egui::TextEdit::singleline(addr).desired_width(160.0));
                    ui.label(d.pick_by);
                    let call = self.device_call.entry(d.id).or_default();
                    ui.add(egui::TextEdit::singleline(call).hint_text("any").desired_width(110.0));
                    if ui.button("Set up and listen").clicked() {
                        let (addr, call) = (addr.clone(), call.clone());
                        // An address with a colon is a TCP port (Dire Wolf); anything else is a serial device.
                        let source = if addr.contains(':') && !addr.starts_with("COM") { "tcp" } else { "serial" };
                        match workspace::create_device(d.id, source, &addr, &call, &self.workspaces) {
                            Ok(dir) => self.choose(dir, Mode::Live),
                            Err(e) => self.message = e,
                        }
                    }
                });
            }

            ui.add_space(16.0);
            ui.label(RichText::new("Updates").size(18.0).strong());
            ui.label(RichText::new("Downrange only looks for an update when you press this. Nothing else it does uses a network.").color(dim));
            let mut start: Option<(&'static str, &'static [&'static str])> = None;
            match &self.update {
                Update::Idle => {
                    if ui.button("Check for updates").clicked() {
                        start = Some(("check", &["check"]));
                    }
                }
                Update::Running(what, _) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if *what == "check" { "Asking for the release list ..." } else { "Downloading and installing ..." });
                    });
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
                }
                Update::Checked(text, available) => {
                    ui.label(text);
                    if *available && ui.button("Download and install").on_hover_text("The old version is kept. `downrange update rollback` puts it back.").clicked() {
                        start = Some(("install", &["install", "--yes"]));
                    }
                }
                Update::Done(text) => {
                    ui.label(text);
                    ui.colored_label(Color32::from_rgb(63, 185, 80), "Close Downrange and open it again to use the new version.");
                }
                Update::Failed(why) => {
                    ui.colored_label(Color32::from_rgb(248, 81, 73), why);
                    if ui.button("Try again").clicked() {
                        start = Some(("check", &["check"]));
                    }
                }
            }
            if let Some((what, args)) = start {
                self.run_updater(what, args);
            }
            ui.add_space(16.0);
            ui.separator();
            about(ui);
            ui.add_space(20.0);
        });
        if let Some(dir) = forget {
            self.forget(&dir);
        }
        if let Some(dir) = report {
            self.static_fire(&dir);
        }
        if let Some((dir, mode)) = picked {
            self.choose(dir, mode);
        }
    }
}

fn is_table(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["csv", "tsv", "txt"].contains(&e.to_ascii_lowercase().as_str()))
}

struct HomeApp(Home);

impl eframe::App for HomeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.0.dropped_all(&dropped);
        }
        egui::Frame::new().inner_margin(18.0).show(ui, |ui| self.0.draw(ui));
        if let Some((dir, mode)) = self.0.chosen.take() {
            // Hand over to the launcher, which comes back here when the console is closed.
            let mut cmd = match sibling("downrange") {
                Ok(p) => Command::new(p),
                Err(e) => {
                    self.0.message = e;
                    return;
                }
            };
            cmd.arg("open").arg(&dir).arg("--then-home");
            match mode {
                Mode::Live => {
                    cmd.arg("--live");
                }
                Mode::Edit => {
                    cmd.arg("--edit");
                }
                Mode::Default => {}
            }
            match cmd.spawn() {
                Ok(_) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.0.message = format!("Could not open {}: {e}", dir.display()),
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Downrange")
        .with_inner_size([1180.0, 860.0])
        .with_min_inner_size([640.0, 420.0]);
    if let Some(icon) = crate::icon::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Downrange",
        options,
        Box::new(|cc| {
            let mut v = egui::Visuals::dark();
            v.panel_fill = BG;
            v.window_fill = PANEL;
            v.extreme_bg_color = BG;
            v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
            v.hyperlink_color = ACCENT;
            cc.egui_ctx.set_visuals(v);
            crate::fonts::install(&cc.egui_ctx);
            Ok(Box::new(HomeApp(Home::new(workspace::default_workspaces_dir()))))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("downrange-home-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_start_screen_draws_and_its_choices_make_workspaces() {
        let dir = tmp("screen");
        let mut home = Home::new(dir.clone());
        // A broken entry and a good one both draw.
        let good = workspace::create_from_template("loop", &dir).unwrap();
        home.recent = vec![
            (
                workspace::RecentEntry {
                    dir: good.clone(),
                    name: "Loop".into(),
                    opened: 0,
                },
                workspace::inspect(&good),
            ),
            (
                workspace::RecentEntry {
                    dir: dir.join("gone"),
                    name: "Gone".into(),
                    opened: 0,
                },
                workspace::inspect(&dir.join("gone")),
            ),
        ];
        home.message = "a message".into();
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| home.draw(ui));
            out.textures_delta.clear();
        }
        assert!(home.chosen.is_none(), "nothing is chosen until the person chooses");

        home.use_template("orbit");
        let (made, mode) = home.chosen.take().unwrap();
        assert_eq!(mode, Mode::Default);
        assert!(workspace::inspect(&made).unwrap().has_layout);

        home.new_name = "Hot Fire Rig".into();
        home.create_blank();
        let (made, mode) = home.chosen.take().unwrap();
        assert!(made.ends_with("hot-fire-rig") && mode == Mode::Edit);

        // Dropping a workspace folder opens it. Dropping something else explains itself.
        home.dropped(&good);
        assert_eq!(home.chosen.take().unwrap().0, good);
        home.dropped(&dir);
        assert!(home.chosen.is_none() && home.message.contains("mission.toml"));
        std::fs::write(dir.join("photo.png"), "x").unwrap();
        home.dropped(&dir.join("photo.png"));
        assert!(home.message.contains("not a workspace folder or a CSV"));

        assert_eq!(ago(100, 130), "just now");
        assert_eq!(ago(0, 600), "10 min ago");
        assert_eq!(ago(0, 7200), "2 h ago");
        assert_eq!(ago(0, 400_000), "4 days ago");
    }
}

//! The start screen in a browser tab, and what the console keeps about the workspace open in
//! it. The desktop start screen hands its choice to the `downrange` launcher, which starts a
//! daemon. Here the choice opens straight away, with the daemon's code running in the tab.

use downrange_ui::intab::{self, Feed, Opened as File, Workspace};
use downrange_ui::link::Link;
use eframe::egui::{self, Color32, RichText};

use crate::home::{self, Gallery, ACCENT, DIM, LINE, PANEL, TEXT};
use crate::{web, App};

/// The workspace open in the console, and the tab's own controls for it.
pub struct Opened {
    pub ws: Workspace,
    /// Set by the "workspaces" button: back to the start screen.
    pub go_home: bool,
    pub show_input: bool,
    pub baud: String,
    pub format: &'static str,
    /// What the last save, download or port change did.
    pub message: String,
}

impl Opened {
    pub fn new(ws: Workspace) -> Opened {
        let device = ws
            .input
            .as_ref()
            .and_then(|i| downrange_setup::devices::DEVICES.iter().find(|d| d.id == i.device));
        let format = match (device, ws.input.as_ref().map(|i| i.format.as_str())) {
            (Some(d), _) => d.id,
            (None, Some("kv")) => "kv",
            (None, Some("json") | Some("jsonl")) => "json",
            _ => "csv",
        };
        let baud = ws.input.as_ref().and_then(|i| i.baud).unwrap_or(115_200).to_string();
        Opened {
            ws,
            go_home: false,
            show_input: false,
            baud,
            format,
            message: String::new(),
        }
    }

    /// Keep the workspace, with whatever was just changed in it, in this browser.
    pub fn save(&mut self) -> Result<(), String> {
        web::save(&self.ws)
    }
}

/// Open a workspace in the console. The daemon starts in the tab, fed by `frames` if there
/// are any, by the workspace's simulator otherwise.
fn open(ws: Workspace, frames: Vec<(u64, Vec<u8>)>, note: Option<String>, edit: bool) -> Result<App, String> {
    let mut feed = Feed::new(&ws, frames)?;
    if web::embedded() {
        if let Some(s) = web::start_at_s() {
            feed.clock.catch_up_to_ns = s * 1e9;
        }
    }
    let link = Link::in_tab(ws.name.clone(), feed, 1 << 18);
    web::set_hash(&ws.key);
    // Kept straight away, as a computer keeps a workspace folder: it is on the start screen
    // next time, with any changes saved into it. Not when it's a demo inside the website.
    let embedded = web::embedded();
    let kept = if embedded { Ok(()) } else { web::save(&ws) };
    downrange_ui::files::set_workspace(ws.system.iter().map(|t| ("system.toml".to_string(), t.clone())).collect());
    let mut app = App::open_web(ws, link, note);
    if let Err(e) = kept {
        app.note = Some(format!("Not kept in this browser: {e}"));
    }
    if embedded {
        // The width the templates are laid out and photographed at.
        app.fit_width = Some(1600.0);
    }
    app.edit = edit;
    Ok(app)
}

/// A file the person picked or dropped, as a workspace with its data.
fn open_file(name: &str, bytes: &[u8]) -> Result<App, String> {
    let lower = name.to_ascii_lowercase();
    let text = || String::from_utf8_lossy(bytes).into_owned();
    let opened: File = if lower.ends_with(".mcap") {
        intab::open_recording(name, bytes)?
    } else if lower.ends_with(".toml") {
        let t = text();
        if t.contains("downrange_layout") {
            return Err(format!("{name} is a layout. Open the workspace it is for, then use Layout, Edit this page to change its pages; layouts can't be loaded on their own here yet."));
        }
        intab::open_mission(name, &t)?
    } else if [".csv", ".tsv", ".txt"].iter().any(|e| lower.ends_with(e)) {
        let t = text();
        let mut o = intab::import_csv(name, &t)?;
        if !o.frames.is_empty() && !web::keep_csv(&o.workspace.key, name, &t) {
            o.note
                .push_str(" The file is too big to keep in this browser, so after a reload drop it again to replay it.");
        }
        o
    } else {
        return Err(format!("{name}: open a CSV log, a recording (.mcap) or a mission file (.toml)"));
    };
    open(opened.workspace, opened.frames, Some(opened.note), false)
}

/// A workspace kept in this browser, opened again. An import replays its kept CSV.
fn reopen(ws: Workspace) -> Result<App, String> {
    if ws.key.starts_with("import-") {
        if let Some((name, text)) = web::kept_csv(&ws.key) {
            let o = intab::import_csv(&name, &text)?;
            return open(ws, o.frames, Some(o.note), false);
        }
        let note = format!(
            "The data of {} wasn't kept in this browser. Drop the file on the page to replay it.",
            ws.name
        );
        return open(ws, Vec::new(), Some(note), false);
    }
    if ws.key.starts_with("recording-") {
        let note = format!("Recordings aren't kept in the browser. Drop {}.mcap on the page to replay it.", ws.name);
        return open(ws, Vec::new(), Some(note), false);
    }
    open(ws, Vec::new(), None, false)
}

pub struct Shell {
    app: Option<App>,
    gallery: Gallery,
    saved: Vec<Workspace>,
    new_name: String,
    message: String,
}

impl Shell {
    /// The start screen, or the workspace the address names (`#template-stand`, `#device-altos`,
    /// or a key kept in this browser).
    pub fn new() -> Shell {
        let mut s = Shell {
            app: None,
            gallery: Gallery::default(),
            saved: web::saved(),
            new_name: String::new(),
            message: String::new(),
        };
        let h = web::hash();
        // Embedded, a template always opens as it ships, whatever this browser kept of it.
        let kept = if web::embedded() { None } else { web::load(&h) };
        let wanted = kept
            .or_else(|| Workspace::template(h.trim_start_matches("template-")))
            .or_else(|| Workspace::device(h.strip_prefix("device-")?))
            .filter(|_| !h.is_empty());
        if let Some(ws) = wanted {
            s.show(reopen(ws));
        }
        s
    }

    fn show(&mut self, r: Result<App, String>) {
        match r {
            Ok(app) => {
                self.app = Some(app);
                self.message.clear();
            }
            Err(e) => self.message = e,
        }
    }

    fn home(&mut self, ui: &mut egui::Ui) {
        let mut chosen: Option<Result<App, String>> = None;
        let mut forget: Option<String> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(6.0);
            // Everything here wraps: on a phone the screen is narrower than this header.
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Downrange").size(34.0).family(crate::fonts::display()).color(TEXT));
                ui.label(RichText::new(format!("{}  in this browser tab", downrange_core::version::APP)).color(DIM));
            });
            ui.label(
                RichText::new("The same console as the desktop app, running in this tab. Files you open are read here and never uploaded. What you save stays in this browser.")
                    .size(15.0)
                    .color(TEXT),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add(egui::Button::new(RichText::new("Open a file").size(15.0).color(Color32::BLACK)).fill(ACCENT)).clicked() {
                    web::pick_file(ui.ctx());
                }
                ui.label(RichText::new("A CSV log, a recording (.mcap) or a mission file. Or drop one on this page.").color(DIM));
            });
            if !self.message.is_empty() {
                ui.add_space(6.0);
                ui.colored_label(Color32::from_rgb(248, 81, 73), &self.message);
            }
            if !self.saved.is_empty() {
                ui.add_space(18.0);
                ui.label(RichText::new("Opened in this browser").size(19.0).strong().color(TEXT));
                for ws in &self.saved {
                    egui::Frame::new().fill(PANEL).stroke(egui::Stroke::new(1.0, LINE)).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(RichText::new(&ws.name).size(16.0).strong()).on_hover_text("Open").clicked() {
                                chosen = Some(reopen(ws.clone()));
                            }
                            // What was changed and saved here, against what it started as.
                            let start = ws.key.strip_prefix("template-").and_then(Workspace::template);
                            let mut what = Vec::new();
                            if start.is_some_and(|t| t.layout != ws.layout) {
                                what.push("layout");
                            }
                            if ws.limits.is_some() {
                                what.push("limits");
                            }
                            if !what.is_empty() {
                                ui.label(RichText::new(format!("your {} saved", what.join(" and "))).color(DIM));
                            }
                            if ui.small_button("forget").on_hover_text("Take it and its saved changes off this browser").clicked() {
                                forget = Some(ws.key.clone());
                            }
                        });
                        ui.label(RichText::new(&ws.about).color(DIM));
                    });
                    ui.add_space(4.0);
                }
            }
            let records = web::kept_asruns();
            if !records.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new("As-run records in this browser").size(16.0).strong().color(TEXT));
                ui.label(RichText::new("The procedure panel's record of each run. The file is the one `downranged as-run` turns into a page.").color(DIM));
                for (name, text) in &records {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).monospace());
                        ui.label(RichText::new(format!("{} events", text.lines().count())).color(DIM));
                        if ui.small_button("download").clicked() {
                            if let Err(e) = web::download(name, text.as_bytes(), "application/x-ndjson") {
                                self.message = e;
                            }
                        }
                        if ui.small_button("forget").on_hover_text("Take it off this browser").clicked() {
                            web::forget_asrun(name);
                        }
                    });
                }
            }
            ui.add_space(18.0);
            ui.label(RichText::new("Start from a template").size(19.0).strong().color(TEXT));
            ui.label(RichText::new("Click one to see it large. Each is a complete console: pages, limits, a planned sequence, clocks and a procedure.").color(DIM));
            ui.add_space(8.0);
            if let Some(id) = self.gallery.show(
                ui,
                "It opens with its simulator running in this tab. Change anything; save the layout and limits and they stay in this browser.",
            ) {
                let saved = self.saved.iter().find(|w| w.key == format!("template-{id}")).cloned();
                chosen = Some(match saved.or_else(|| Workspace::template(id)) {
                    Some(ws) => reopen(ws),
                    None => Err(format!("no template called {id}")),
                });
            }
            ui.add_space(16.0);
            ui.label(RichText::new("Your own data").size(18.0).strong().color(TEXT));
            ui.label(RichText::new("A CSV log becomes a mission file and pages the way `downranged import` makes them, and its rows replay. A recording from the desktop app or from this tab replays as it was received. A mission file opens a console that waits for a serial port.").color(DIM));
            ui.add_space(16.0);
            ui.label(RichText::new("A ground device").size(18.0).strong().color(TEXT));
            ui.label(RichText::new("Its own console, read straight from its serial port in this tab. Chrome, Edge and Opera on a computer have Web Serial.").color(DIM));
            ui.horizontal_wrapped(|ui| {
                for d in downrange_setup::devices::DEVICES {
                    if ui.button(d.title).on_hover_text(d.what).clicked() {
                        chosen = Some(match self.saved.iter().find(|w| w.key == format!("device-{}", d.id)).cloned().or_else(|| Workspace::device(d.id)) {
                            Some(ws) => reopen(ws),
                            None => Err(format!("no device called {}", d.id)),
                        });
                    }
                }
            });
            ui.add_space(16.0);
            ui.label(RichText::new("Design a new one").size(18.0).strong().color(TEXT));
            ui.horizontal_wrapped(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("My console").desired_width(220.0));
                if ui.button("Create and open the editor").clicked() {
                    chosen = Some(Workspace::blank(&self.new_name).and_then(|ws| open(ws, Vec::new(), None, true)));
                }
            });
            ui.label(RichText::new("You get a small mission file to rename and an empty layout in edit mode. Feed it from a serial port.").color(DIM));
            ui.add_space(16.0);
            ui.separator();
            home::about(ui);
            ui.add_space(20.0);
        });
        if let Some(key) = forget {
            web::forget(&key);
            self.saved = web::saved();
        }
        if let Some(r) = chosen {
            self.show(r);
        }
    }
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        web::take_dropped(&ctx);
        // A file opens as its own workspace, in place of the one open now, as dropping a CSV
        // on the desktop app does.
        for (name, bytes) in web::arrived() {
            let r = bytes.and_then(|b| open_file(&name, &b));
            self.show(r);
        }
        match &mut self.app {
            Some(app) => {
                app.ui(ui, frame);
                if app.web.as_ref().is_some_and(|w| w.go_home) {
                    self.app = None;
                    self.saved = web::saved();
                    web::serial::close();
                    web::set_hash("");
                }
            }
            None => {
                // The console may have left a light theme behind. The start screen is dark.
                ctx.set_visuals(egui::Visuals::dark());
                ctx.set_zoom_factor(1.0);
                egui::Frame::new()
                    .fill(home::BG)
                    .inner_margin(egui::Margin::symmetric(24, 16))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        self.home(ui);
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
    }
}

/// The console's controls that only a browser tab has: back to the start screen, the replay
/// transport, recording to a download, the serial port, and files to download.
impl App {
    /// A widget wrote one of the workspace's files: keep it with the workspace.
    pub(crate) fn keep_web_files(&mut self) {
        let changed = downrange_ui::files::take_changed();
        let Some(w) = self.web.as_mut() else { return };
        for (name, text) in changed {
            if name == "system.toml" {
                w.ws.system = Some(text);
                if let Err(e) = w.save() {
                    self.note = Some(format!("system.toml not kept in this browser: {e}"));
                }
            }
        }
    }

    pub(crate) fn save_web_limits(&mut self, text: String) -> Result<(), String> {
        let map = intab::parse_limits(&text)?;
        if let Some(s) = self.sessions.get(self.active) {
            s.link.local(|f| f.tab.set_limits(&map))?;
        }
        let w = self.web.as_mut().ok_or("no workspace is open")?;
        w.ws.limits = Some(text);
        w.save().map_err(|e| format!("In force now, but not kept in this browser: {e}"))
    }

    /// Drawn in the tab row, right to left, where the desktop's replay transport goes.
    pub(crate) fn web_controls(&mut self, ui: &mut egui::Ui, source: &str, mission: &str) {
        // Taken out and put back at the end, so the rest of the console can be read meanwhile.
        let Some(mut web) = self.web.take() else { return };
        self.web_controls_with(ui, source, mission, &mut web);
        self.web = Some(web);
    }

    fn web_controls_with(&mut self, ui: &mut egui::Ui, source: &str, mission: &str, w: &mut Opened) {
        let Some(link) = self.sessions.get(self.active).map(|s| &s.link) else {
            return;
        };
        if ui
            .button("workspaces")
            .on_hover_text("Back to the start screen. What you saved stays in this browser.")
            .clicked()
        {
            w.go_home = true;
        }
        ui.menu_button("download", |ui| {
            let files: [(&str, Option<String>); 4] = [
                ("layout.toml", Some(self.layout_now().to_toml())),
                ("limits.toml", w.ws.limits.clone()),
                ("mission.toml", Some(w.ws.mission.clone())),
                ("system.toml", w.ws.system.clone()),
            ];
            for (name, text) in files {
                if let Some(text) = text {
                    if ui.button(name).clicked() {
                        w.message = web::download(name, text.as_bytes(), "application/toml").err().unwrap_or_default();
                        ui.close();
                    }
                }
            }
            ui.label(RichText::new("Put them in a folder to open it with the desktop app.").small().color(DIM));
        });
        let (recording, bytes) = link.local(|f| (f.tab.is_recording(), f.tab.recorded_bytes()));
        let label = if recording {
            format!("stop recording ({:.1} MB)", bytes as f64 / 1e6)
        } else {
            "record".into()
        };
        if ui
            .selectable_label(recording, label)
            .on_hover_text(
                "Record the raw frames, as the daemon's --record does. Stopping downloads the .mcap; it replays here or in the desktop app.",
            )
            .clicked()
        {
            w.message = if recording {
                match link.local(|f| f.tab.stop_recording()) {
                    Some(Ok(b)) => web::download(&format!("{mission}.mcap"), &b, "application/octet-stream")
                        .err()
                        .unwrap_or_else(|| format!("Downloaded {mission}.mcap, {:.1} MB.", b.len() as f64 / 1e6)),
                    Some(Err(e)) => format!("The recording could not be finished: {e}"),
                    None => String::new(),
                }
            } else {
                link.local(|f| f.tab.start_recording()).err().unwrap_or_default()
            };
        }
        if ui
            .selectable_label(w.show_input, "input")
            .on_hover_text("Where the data comes from: the simulator, a file, or a serial port")
            .clicked()
        {
            w.show_input = !w.show_input;
        }
        if source == "replay" {
            ui.separator();
            let (progress, ended) = link.local(|f| (f.progress(), f.ended()));
            if let Some((at, total)) = progress {
                ui.label(
                    RichText::new(if ended {
                        format!("ended, {total:.0} s")
                    } else {
                        format!("{:.0} / {total:.0} s", at.min(total))
                    })
                    .color(DIM),
                );
            }
            for (label, add) in [("+60 s", 60.0), ("+10 s", 10.0)] {
                if ui
                    .button(label)
                    .on_hover_text("Skip ahead. What is skipped is still decoded, so limits and events stay right.")
                    .clicked()
                {
                    link.local(|f| f.skip(add));
                }
            }
            for sp in [16.0, 4.0, 1.0, 0.25] {
                if ui.selectable_label(self.replay_speed == sp, format!("{sp}x")).clicked() {
                    self.replay_speed = sp;
                    link.local(|f| f.clock.speed = sp);
                }
            }
            if ui.button(if self.replay_paused { "Play" } else { "Pause" }).clicked() {
                self.replay_paused = !self.replay_paused;
                crate::REPLAY_PAUSED.store(self.replay_paused, std::sync::atomic::Ordering::Relaxed);
                let p = self.replay_paused;
                link.local(|f| f.clock.paused = p);
            }
        }
        ui.separator();
    }

    /// Where the data comes from, and the serial port.
    pub(crate) fn input_window(&mut self, ctx: &egui::Context) {
        let Some(link) = self.sessions.get(self.active).map(|s| &s.link) else {
            return;
        };
        let Some(w) = self.web.as_mut() else { return };
        if !w.show_input {
            return;
        }
        let mut open = true;
        egui::Window::new("Input").open(&mut open).resizable(false).default_width(420.0).show(ctx, |ui| {
            let (lines, sim) = link.local(|f| (f.reads_lines(), f.progress().is_none()));
            let now = if lines {
                "a serial port, read in this tab".to_string()
            } else if !sim {
                "a file, replayed in this tab".to_string()
            } else if let Some(s) = &w.ws.simulator {
                format!("the {s} simulator, running in this tab")
            } else {
                "nothing yet: connect a serial port".to_string()
            };
            ui.label(format!("Data comes from {now}."));
            ui.add_space(8.0);
            ui.label(RichText::new("Serial port").strong());
            if !web::serial::supported() {
                ui.label(RichText::new("This browser has no Web Serial. Chrome, Edge and Opera on a computer do. Or use the desktop app, which reads serial, TCP and UDP.").color(dash_warn()));
                return;
            }
            ui.label(
                RichText::new("Lines of text, packed into frames the way downrange-feed does: a CSV header line then values, name=value pairs, or one JSON object per line. Names are the mission's fields. Or a ground device in its own format, as downrange-feed --device reads it: a KISS TNC for APRS, a TeleDongle for Altus Metrum.")
                    .color(DIM),
            );
            ui.horizontal(|ui| {
                ui.label("Baud");
                ui.add(egui::TextEdit::singleline(&mut w.baud).desired_width(80.0));
                ui.label("Format");
                for f in ["csv", "kv", "json"] {
                    ui.selectable_value(&mut w.format, f, f);
                }
                for d in downrange_setup::devices::DEVICES {
                    ui.selectable_value(&mut w.format, d.id, d.id).on_hover_text(d.title);
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Choose a port and connect").clicked() {
                    let device = downrange_setup::devices::device(w.format);
                    let baud = w.baud.trim().parse::<u32>().map_err(|_| format!("Baud '{}' is not a number", w.baud.trim()));
                    let started = baud.and_then(|baud| match device {
                        Some(d) => {
                            let only = w.ws.input.as_ref().map(|i| i.callsign.clone()).filter(|c| !c.is_empty());
                            let feed = downrange_setup::devices::DeviceFeed::new(d.id, Some(&w.ws.mission), only)?;
                            link.local(|f| f.use_device(feed));
                            web::serial::open(baud, true);
                            Ok(())
                        }
                        None => {
                            let feed = w.ws.line_feed(Some(w.format))?;
                            link.local(|f| f.use_lines(feed));
                            web::serial::open(baud, false);
                            Ok(())
                        }
                    });
                    w.message = started.err().unwrap_or_default();
                }
                if ui.button("Disconnect").clicked() {
                    web::serial::close();
                }
            });
            let status = web::serial::status();
            if !status.is_empty() {
                ui.label(RichText::new(format!("Port: {status}")).color(DIM));
            }
            if let Some(s) = link.local(|f| f.device_stats().map(|s| (s.bytes, s.readings, s.frames, s.other, s.ignored))) {
                ui.label(format!(
                    "{} bytes, {} readings, {} frames, {} other packets or lines, {} from other senders",
                    s.0, s.1, s.2, s.3, s.4
                ));
            }
            if let Some(s) = link.local(|f| f.line_stats().cloned()) {
                ui.label(format!(
                    "{} lines, {} frames, {} lines unreadable, {} values unreadable",
                    s.lines, s.frames, s.bad_lines, s.bad_values
                ));
                if !s.unknown.is_empty() {
                    ui.label(RichText::new(format!("Names with no field in the mission: {}", s.unknown.join(", "))).color(dash_warn()));
                }
            }
            if !w.message.is_empty() {
                ui.label(RichText::new(&w.message).color(ACCENT));
            }
        });
        if let Some(w) = self.web.as_mut() {
            w.show_input &= open;
        }
    }
}

fn dash_warn() -> Color32 {
    crate::dash::pal().warn
}

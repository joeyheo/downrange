//! Map imagery...: the imagery library, adding imagery you already have, and downloading an
//! area for use with no network. Downloads run `downrange-tiles`, a separate program: the
//! console itself has no HTTP client.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, RichText};

/// One entry in the library, as listed.
struct Entry {
    path: PathBuf,
    name: String,
    credit: String,
    zooms: (u8, u8),
    centre: Option<(f64, f64)>,
    bytes: u64,
    problem: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Src {
    Usgs,
    S2,
    Url,
}

/// What a running download reports.
#[derive(Default)]
struct Progress {
    done: usize,
    total: usize,
    bytes: usize,
    last: String,
    finished: Option<Result<String, String>>,
}

pub struct ImageryWindow {
    pub open: bool,
    entries: Vec<Entry>,
    listed: bool,
    src: Src,
    url: String,
    credit: String,
    licence: String,
    lat: f64,
    lon: f64,
    radius_km: f64,
    z0: u8,
    z1: u8,
    name: String,
    add_path: String,
    note: String,
    confirm_remove: Option<PathBuf>,
    child: Option<Child>,
    progress: Arc<Mutex<Progress>>,
    /// Set when the library changed, so maps look again.
    pub changed: bool,
}

impl Default for ImageryWindow {
    fn default() -> Self {
        ImageryWindow {
            open: false,
            entries: Vec::new(),
            listed: false,
            src: Src::Usgs,
            url: String::new(),
            credit: String::new(),
            licence: String::new(),
            lat: 0.0,
            lon: 0.0,
            radius_km: 1.0,
            z0: 12,
            z1: 16,
            name: String::new(),
            add_path: String::new(),
            note: String::new(),
            confirm_remove: None,
            child: None,
            progress: Arc::new(Mutex::new(Progress::default())),
            changed: false,
        }
    }
}

fn library_dir() -> PathBuf {
    downrange_setup::workspace::imagery_dir()
}

/// `downrange-tiles` beside this program, or on the PATH.
fn downloader() -> PathBuf {
    let exe = if cfg!(windows) { "downrange-tiles.exe" } else { "downrange-tiles" };
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(exe)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(exe))
}

fn size_of(p: &Path) -> u64 {
    if p.is_file() {
        return p.metadata().map(|m| m.len()).unwrap_or(0);
    }
    std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| size_of(&e.path())).sum()
}

fn mb(b: u64) -> String {
    if b >= 10_000_000 {
        format!("{:.0} MB", b as f64 / 1e6)
    } else {
        format!("{:.1} MB", b as f64 / 1e6)
    }
}

impl ImageryWindow {
    /// Open it with the download area set round a point, such as the vehicle's last fix.
    pub fn open_at(&mut self, at: Option<(f64, f64)>) {
        self.open = true;
        self.listed = false;
        if let Some((lat, lon)) = at {
            if self.lat == 0.0 && self.lon == 0.0 {
                (self.lat, self.lon) = (lat, lon);
            }
        }
    }

    fn list(&mut self) {
        self.entries = downrange_maps::source::library(&library_dir())
            .into_iter()
            .map(|(path, img)| {
                let bytes = size_of(&path);
                match img {
                    Ok(i) => Entry {
                        name: i.name.clone(),
                        credit: i.credit.clone(),
                        zooms: (i.min_zoom, i.max_zoom),
                        centre: i.bounds.map(|b| b.centre()),
                        bytes,
                        problem: None,
                        path,
                    },
                    Err(e) => Entry {
                        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                        credit: String::new(),
                        zooms: (0, 0),
                        centre: None,
                        bytes,
                        problem: Some(e),
                        path,
                    },
                }
            })
            .collect();
        self.listed = true;
    }

    /// Copy a pack or a tile folder into the library.
    fn add(&mut self, from: &Path) {
        let lib = library_dir();
        let result = (|| -> Result<PathBuf, String> {
            // Open it first: refuse what no map could draw.
            downrange_maps::Imagery::open(from)?;
            std::fs::create_dir_all(&lib).map_err(|e| format!("{}: {e}", lib.display()))?;
            let name = from.file_name().ok_or("no file name")?;
            let to = lib.join(name);
            if to.exists() {
                return Err(format!("{} is already in the library", name.to_string_lossy()));
            }
            if from.is_dir() {
                copy_dir(from, &to).map_err(|e| e.to_string())?;
            } else {
                std::fs::copy(from, &to).map_err(|e| e.to_string())?;
            }
            Ok(to)
        })();
        self.note = match result {
            Ok(to) => {
                self.changed = true;
                format!("Added {}", to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
            }
            Err(e) => format!("Not added: {e}"),
        };
        self.listed = false;
    }

    fn tiles_wanted(&self) -> usize {
        let b = downrange_maps::Bounds::around(self.lat, self.lon, self.radius_km);
        downrange_maps::tile::tiles_in(&b, self.z0, self.z1).len()
    }

    fn start(&mut self) {
        let lib = library_dir();
        if let Err(e) = std::fs::create_dir_all(&lib) {
            self.note = format!("{}: {e}", lib.display());
            return;
        }
        let name: String = self
            .name
            .trim()
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect();
        let name = if name.is_empty() {
            format!("area-{:.3}-{:.3}", self.lat, self.lon)
        } else {
            name
        };
        let out = lib.join(format!("{name}.pmtiles"));
        let mut cmd = Command::new(downloader());
        cmd.arg("fetch");
        match self.src {
            Src::Usgs => {
                cmd.args(["--source", "usgs"]);
            }
            Src::S2 => {
                cmd.args(["--source", "s2cloudless"]);
            }
            Src::Url => {
                cmd.args(["--source", self.url.trim(), "--credit", self.credit.trim()]);
                if !self.licence.trim().is_empty() {
                    cmd.args(["--licence", self.licence.trim()]);
                }
            }
        }
        cmd.arg("--around")
            .arg(format!("{},{}", self.lat, self.lon))
            .arg("--radius-km")
            .arg(self.radius_km.to_string())
            .arg("--zoom")
            .arg(format!("{}-{}", self.z0, self.z1))
            .arg("--out")
            .arg(&out)
            .arg("--name")
            .arg(&name)
            .arg("--progress")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match cmd.spawn() {
            Ok(mut child) => {
                *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = Progress::default();
                let out_pipe = child.stdout.take();
                let err_pipe = child.stderr.take();
                let progress = self.progress.clone();
                std::thread::spawn(move || {
                    let mut errors = String::new();
                    if let Some(e) = err_pipe {
                        // Read stderr on its own thread so a chatty failure can't block stdout.
                        let (tx, rx) = std::sync::mpsc::channel();
                        std::thread::spawn(move || {
                            let mut all = String::new();
                            for l in std::io::BufReader::new(e).lines().map_while(Result::ok) {
                                all.push_str(&l);
                                all.push('\n');
                            }
                            let _ = tx.send(all);
                        });
                        if let Some(o) = out_pipe {
                            for line in std::io::BufReader::new(o).lines().map_while(Result::ok) {
                                let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
                                let w: Vec<&str> = line.split_whitespace().collect();
                                if w.first() == Some(&"progress") && w.len() == 4 {
                                    p.done = w[1].parse().unwrap_or(p.done);
                                    p.total = w[2].parse().unwrap_or(p.total);
                                    p.bytes = w[3].parse().unwrap_or(p.bytes);
                                } else {
                                    p.last = line.clone();
                                }
                            }
                        }
                        errors = rx.recv().unwrap_or_default();
                    }
                    let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
                    p.finished = Some(if p.last.starts_with("done") {
                        Ok(p.last.clone())
                    } else {
                        Err(errors.lines().last().unwrap_or("the download stopped").to_string())
                    });
                });
                self.child = Some(child);
                self.note.clear();
            }
            Err(e) => {
                self.note = format!(
                    "Could not start {}: {e}. It ships beside the console; reinstall if it is missing.",
                    downloader().display()
                );
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        if !self.listed {
            self.list();
        }
        // A pack or folder dropped on the window while it is open goes into the library.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped
            .iter()
            .filter(|p| p.is_dir() || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pmtiles")))
        {
            self.add(p);
        }
        let mut open = self.open;
        egui::Window::new("Map imagery").open(&mut open).default_width(560.0).show(ctx, |ui| {
            let lib = library_dir();
            ui.label(format!(
                "Maps draw imagery from here with no network: {}. A map with no tiles of its own uses whatever here covers its area.",
                lib.display()
            ));
            ui.add_space(6.0);
            ui.heading("In the library");
            if self.entries.is_empty() {
                ui.label(RichText::new("Nothing yet. Download an area below, or add a pack you already have.").weak());
            }
            let mut remove = None;
            egui::Grid::new("imagery_list").striped(true).num_columns(4).show(ui, |ui| {
                for e in &self.entries {
                    ui.label(RichText::new(&e.name).strong());
                    match &e.problem {
                        Some(p) => {
                            ui.label(RichText::new(format!("can't be read: {p}")).color(ui.visuals().warn_fg_color));
                        }
                        None => {
                            let at = e.centre.map(|(a, b)| format!("{a:.4}, {b:.4}, ")).unwrap_or_default();
                            ui.label(format!("{at}zoom {}–{}", e.zooms.0, e.zooms.1)).on_hover_text(&e.credit);
                        }
                    }
                    ui.label(mb(e.bytes));
                    let sure = self.confirm_remove.as_ref() == Some(&e.path);
                    if ui.small_button(if sure { "Remove: sure?" } else { "Remove" }).clicked() {
                        if sure {
                            remove = Some(e.path.clone());
                        } else {
                            self.confirm_remove = Some(e.path.clone());
                        }
                    }
                    ui.end_row();
                }
            });
            if let Some(p) = remove {
                let r = if p.is_dir() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
                self.note = match r {
                    Ok(()) => format!("Removed {}", p.display()),
                    Err(e) => format!("Not removed: {e}"),
                };
                self.confirm_remove = None;
                self.listed = false;
                self.changed = true;
            }
            ui.horizontal(|ui| {
                ui.label("Add a .pmtiles file or a z/x/y tile folder:");
                ui.text_edit_singleline(&mut self.add_path);
                if ui.button("Add").clicked() && !self.add_path.trim().is_empty() {
                    let p = PathBuf::from(self.add_path.trim());
                    self.add(&p);
                }
            })
            .response
            .on_hover_text(
                "From QGIS, gdal2tiles, `pmtiles convert` (MBTiles to PMTiles) or another Downrange. You can also drop it on this window.",
            );
            ui.separator();
            ui.heading("Download an area");
            ui.label(
                RichText::new("The only time Downrange uses the network: it runs downrange-tiles, a separate program, and keeps the result here.")
                    .weak(),
            );
            egui::Grid::new("imagery_form").num_columns(2).show(ui, |ui| {
                ui.label("Source");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.src, Src::Usgs, "USGS")
                        .on_hover_text("United States, about 1 m per pixel, public domain");
                    ui.selectable_value(&mut self.src, Src::S2, "Sentinel-2 cloudless")
                        .on_hover_text("Worldwide, about 10 m per pixel, CC BY 4.0");
                    ui.selectable_value(&mut self.src, Src::Url, "Your tile server")
                        .on_hover_text("Any XYZ tile URL whose terms let you keep tiles offline");
                });
                ui.end_row();
                if self.src == Src::Url {
                    ui.label("URL");
                    ui.add(egui::TextEdit::singleline(&mut self.url).hint_text("https://tiles.example.org/{z}/{x}/{y}.jpg"));
                    ui.end_row();
                    ui.label("Credit");
                    ui.add(egui::TextEdit::singleline(&mut self.credit).hint_text("what its terms ask you to show on the map"));
                    ui.end_row();
                    ui.label("Licence");
                    ui.text_edit_singleline(&mut self.licence);
                    ui.end_row();
                }
                ui.label("Centre");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.lat)
                            .range(-85.0..=85.0)
                            .speed(0.0005)
                            .fixed_decimals(5)
                            .prefix("lat "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.lon)
                            .range(-180.0..=180.0)
                            .speed(0.0005)
                            .fixed_decimals(5)
                            .prefix("lon "),
                    );
                });
                ui.end_row();
                ui.label("Radius");
                ui.add(egui::DragValue::new(&mut self.radius_km).range(0.1..=200.0).speed(0.05).suffix(" km"));
                ui.end_row();
                ui.label("Zoom");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.z0).range(0..=22));
                    ui.label("to");
                    ui.add(egui::DragValue::new(&mut self.z1).range(0..=22));
                    let m = downrange_maps::tile::metres_per_pixel(self.lat, self.z1);
                    ui.label(RichText::new(format!("sharpest {m:.1} m per pixel")).weak());
                });
                ui.end_row();
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("site, test stand, route..."));
                ui.end_row();
            });
            self.z0 = self.z0.min(self.z1);
            let n = self.tiles_wanted();
            ui.label(format!("{n} tiles, about {} (20 kB a tile).", mb(n as u64 * 20_000)));
            let running = self.child.is_some();
            let ready = !running && n > 0 && (self.src != Src::Url || (!self.url.trim().is_empty() && !self.credit.trim().is_empty()));
            ui.horizontal(|ui| {
                if ui.add_enabled(ready, egui::Button::new("Download")).clicked() {
                    self.start();
                }
                if running && ui.button("Cancel").clicked() {
                    if let Some(mut c) = self.child.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    self.note = "Cancelled. Nothing was kept.".into();
                    let lib = library_dir();
                    if let Ok(rd) = std::fs::read_dir(&lib) {
                        for e in rd.flatten() {
                            if e.path().to_string_lossy().ends_with(".pmtiles.part") {
                                let _ = std::fs::remove_file(e.path());
                            }
                        }
                    }
                }
            });
            if running {
                let p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
                let frac = if p.total > 0 { p.done as f32 / p.total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).text(format!("{} of {} tiles, {}", p.done, p.total, mb(p.bytes as u64))));
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            if !self.note.is_empty() {
                ui.label(&self.note);
            }
        });
        self.open = open;
        // A finished download.
        let finished = self.progress.lock().ok().and_then(|mut p| p.finished.take());
        if let Some(r) = finished {
            if let Some(mut c) = self.child.take() {
                let _ = c.wait();
            }
            self.note = match r {
                Ok(line) => {
                    self.changed = true;
                    line.replacen("done", "Downloaded", 1)
                }
                Err(e) => format!("Download failed: {e}"),
            };
            self.listed = false;
        }
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

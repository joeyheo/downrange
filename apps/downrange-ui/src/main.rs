// No console window behind the app on Windows. Errors still go to the log files.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Downrange workstation: live values, plots, link and recorder health, and the
//! analysis layer (estimates, predictions, monitor events) kept visibly apart
//! from measurements.
//!
//!   downrange-ui [--connect 127.0.0.1:48621]... [--layout <file.toml>] [--page <name>]
//!             [--theme dark|light] [--lang en|ko] [--kiosk] [--size 1600x950] [--edit] [--view] [--allow-remote-cameras]
//!
//! `--connect` may be given more than once: one vehicle per daemon, picked in the tab row.
//!
//! Pages: "Plots" is the time-series page with the channel list and the analysis panel. The
//! others are dashboards, from the layout file or generated from the mission (docs/12-dashboards.md).
//! Any dashboard page can be popped out into its own window.
//!
//! Keys: Space pauses or resumes the plots. 1..5 pick the time window. PageUp and PageDown
//! change page. F11 toggles full screen. E toggles edit mode. Escape leaves it.
//!
//! This file only lays things out. What is said and in which colour is decided
//! in `downrange_ui::view`, which is under test.

use downrange_core::decimate;
use downrange_core::ipc::Health;
use downrange_core::store::ChannelRing;
use downrange_ui::asrun::AsRun;
use downrange_ui::i18n::{self, tr};
use downrange_ui::layout::{self, Kind, Layout, Page, Show, Theme, UiSettings, Widget, WindowDef};
use downrange_ui::link::{Link, Model};
use downrange_ui::ops;
use downrange_ui::view::{self, Level, Status};
use eframe::egui::{self, Color32, RichText};
use egui_plot::{HLine, Line, LineStyle, Plot, VLine};

mod camera;
mod dash;
mod fonts;
// In a browser tab only the template gallery and the about lines are used; web_home.rs is
// the start screen there.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod home;
mod icon;
#[cfg(not(target_arch = "wasm32"))]
mod imagery;
mod playback;
mod sysview;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
mod web_home;

/// Predicted quantities are always this blue and always dashed.
const PREDICTED: Color32 = Color32::from_rgb(100, 170, 255);
const TRACE: [Color32; 6] = [
    Color32::from_rgb(255, 160, 90),
    Color32::from_rgb(130, 210, 140),
    Color32::from_rgb(220, 130, 220),
    Color32::from_rgb(240, 210, 100),
    Color32::from_rgb(120, 210, 210),
    Color32::from_rgb(200, 150, 120),
];
const WINDOWS: [(f64, &str); 5] = [(10.0, "10 s"), (30.0, "30 s"), (60.0, "1 min"), (300.0, "5 min"), (3600.0, "1 h")];
const MAX_PLOTS: usize = 6;

fn color(level: Level) -> Color32 {
    match level {
        Level::Good => dash::pal().good,
        Level::Normal => dash::pal().text,
        Level::Dim => dash::pal().dim,
        Level::Warn => dash::pal().warn,
        Level::Bad => dash::pal().bad,
        Level::Predicted => PREDICTED,
    }
}

fn status(ui: &mut egui::Ui, s: &Status) {
    let t = RichText::new(&s.text).color(color(s.level));
    ui.label(if matches!(s.level, Level::Bad) { t.strong() } else { t });
}

/// Command-line choices that shape the window.
struct UiOptions {
    layout: Option<std::path::PathBuf>,
    page: Option<String>,
    theme: Option<Theme>,
    lang: Option<String>,
    kiosk: bool,
    /// Start in edit mode, or with the view window open.
    edit: bool,
    view: bool,
    /// Let camera widgets connect to hosts other than this computer.
    remote_cameras: bool,
}

/// One connected vehicle: its link and everything the operator has chosen for it.
struct Session {
    link: Link,
    generation: u64,
    selected: Vec<bool>,
    selected_est: Vec<bool>,
    filter: String,
    window: usize,
    paused: bool,
    /// Visible time range in seconds of vehicle time. Follows live data unless paused.
    view: (f64, f64),
    open_event: Option<u64>,
    /// Dashboard pages for this vehicle: from the layout file, or generated from its mission.
    pages: Vec<Page>,
    /// 0 is the plots page. 1.. are dashboard pages.
    page: usize,
    /// The planned sequence of this vehicle's run, with what has really happened, and which
    /// version of the layout's plan it was built from.
    plan: ops::Plan,
    plan_rev: u64,
    /// While paused, the vehicle time the display is held at.
    hold_us: i64,
    /// Newest vehicle time seen, and when it last changed, for the data-age clock.
    last_now: i64,
    last_data: Option<web_time::Instant>,
    /// Vehicle time of the first telemetry of this connection.
    run_started: Option<i64>,
    /// Link trouble seen since this console connected, for the run log.
    watch: downrange_ui::linkwatch::LinkWatch,
    /// Sequence steps as they started, every cycle, for the run log: (step, vehicle time).
    steps_seen: Vec<(usize, i64)>,
    /// Alarms as the operator has handled them: acknowledged, shelved, or still to see.
    alarms: downrange_ui::alarmbook::AlarmBook,
}

/// A page shown in its own window.
struct Win {
    id: u64,
    session: usize,
    page: usize,
    size: [f32; 2],
}

struct App {
    sessions: Vec<Session>,
    active: usize,
    theme: Theme,
    brand: layout::Brand,
    /// The brand's logo, once loaded, and the path it came from.
    logo: Option<egui::TextureHandle>,
    logo_from: Option<String>,
    ui: UiSettings,
    /// Pages from the layout file. None: generate them from each mission.
    file_pages: Option<Vec<Page>>,
    layout_file: Option<std::path::PathBuf>,
    /// Problems with the layout, shown above the pages.
    note: Option<String>,
    start_page: Option<String>,
    start_windows: Vec<WindowDef>,
    windows: Vec<Win>,
    next_win: u64,
    dash: dash::DashState,
    edit: bool,
    /// Widget open in the editor: (page index from 0, widget index).
    editing: Option<(usize, usize)>,
    show_view: bool,
    #[cfg(not(target_arch = "wasm32"))]
    imagery: imagery::ImageryWindow,
    /// T-0, the planned sequence and the clocks, from the layout. `plan_rev` changes when
    /// they do, so each vehicle's plan is built again.
    time: ops::TimeConfig,
    sequence: Vec<ops::SeqStep>,
    clocks: Vec<ops::ClockSpec>,
    plan_rev: u64,
    show_clocks: bool,
    /// Width the controls right of the page tabs took last frame, so a narrow window
    /// can put them on their own row instead of drawing them over the tabs.
    tabs_right_w: f32,
    /// Analysis mode: plots follow the pointer, 3-D views turn, time ranges can change. Off
    /// (operating), everything is fixed and only the data moves.
    analyze: bool,
    /// The procedure panel: its steps, when each was ticked this run, and whether it is open.
    procedure: Vec<layout::Step>,
    proc_done: Vec<Option<String>>,
    /// Which steps ticked themselves, and the run they were ticked in.
    proc_auto: Vec<bool>,
    proc_cycle: i64,
    show_proc: bool,
    /// Whether the operator opened or closed the procedure panel by hand. Until they do, it
    /// opens on its own only while steps are left and the window has room beside the page.
    proc_choice: Option<bool>,
    proc_new: String,
    /// What happens to the procedure this run, written to the workspace as it happens.
    asrun: AsRun,
    /// The limits window: four text boxes per channel, in the mission's channel order.
    show_limits: bool,
    limit_edit: Vec<[String; 4]>,
    limit_note: String,
    /// Limits just saved, to show in this window's own bars and bands from the next frame.
    limit_pending: Option<Vec<Option<downrange_core::limits::LimitSpec>>>,
    /// Replay transport: the control file the daemon reads, and what was last written to it.
    replay_ctl: Option<std::path::PathBuf>,
    replay_paused: bool,
    replay_speed: f64,
    replay_n: u64,
    /// The playback bar: playing or not, and how fast.
    transport: playback::Transport,
    /// The channel whose detail window is open: (session, channel).
    inspect: Option<(usize, String)>,
    /// Wall display: the page alone, larger, for a screen the room reads from a distance.
    wall: bool,
    /// The go/no-go poll: open or not, and each station's answer by name (true: go).
    poll_open: bool,
    poll: Vec<(String, Option<bool>)>,
    /// A screenshot asked for, for the run record: the page it was of.
    snap_pending: Option<String>,
    /// The alarm band shows every alarm, over as many lines as it takes, instead of one line.
    band_open: bool,
    /// A snapshot written, or why not, from the thread that got the pixels.
    snap_done: std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>,
    /// Settings changed since they were last applied to egui.
    dirty: bool,
    /// Font paths already installed, so a file is read once.
    fonts: (Option<String>, Option<String>),
    fullscreen: bool,
    /// In a browser tab: the workspace open here and the tab's own controls.
    #[cfg(target_arch = "wasm32")]
    web: Option<web_home::Opened>,
    /// Embedded in a web page: zoom so a layout this many points wide fits the frame, as a
    /// screenshot would, instead of reflowing into a phone layout.
    #[cfg(target_arch = "wasm32")]
    fit_width: Option<f32>,
}

/// Read a font file and check it parses. egui panics on a font it cannot parse, so nothing
/// unchecked may reach it.
fn read_font(path: &str) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    if meta.len() > 64 * 1024 * 1024 {
        return Err(format!("{path}: larger than 64 MB"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    skrifa::FontRef::from_index(&bytes, 0).map_err(|e| format!("{path}: not a usable .ttf or .otf font ({e})"))?;
    Ok(bytes)
}

/// A monotonic clock for gathering link trouble into lines.
static LOG_CLOCK: std::sync::LazyLock<web_time::Instant> = std::sync::LazyLock::new(web_time::Instant::now);

/// The lines a run log shows besides the alarm changes the daemon keeps: sequence steps as
/// they started, link trouble, and the as-run record's ticks and notes.
fn run_log(s: &Session, asrun: &[downrange_core::asrun::Event]) -> Vec<dash::LogLine> {
    let mut out = Vec::new();
    for &(k, t) in &s.steps_seen {
        if let Some(step) = s.plan.steps.get(k) {
            out.push(dash::LogLine {
                t_us: Some(t),
                tag: dash::LogTag::Step,
                text: format!("{} started", step.name),
            });
        }
    }
    for l in &s.watch.lines {
        out.push(dash::LogLine {
            t_us: Some(l.t_us),
            tag: if l.lost { dash::LogTag::Lost } else { dash::LogTag::Link },
            text: l.text.clone(),
        });
    }
    for e in asrun {
        let (tag, what) = match e.kind.as_str() {
            "tick" => (dash::LogTag::Proc, "ticked"),
            "auto" => (dash::LogTag::Proc, "ticked itself"),
            "untick" => (dash::LogTag::Proc, "unticked"),
            "reset" => (dash::LogTag::Proc, ""),
            "note" => (dash::LogTag::Note, ""),
            "limits" => (dash::LogTag::Limits, ""),
            "ack" => (dash::LogTag::Alarm, ""),
            "poll" => (dash::LogTag::Step, ""),
            "snapshot" => (dash::LogTag::Note, ""),
            _ => continue,
        };
        let head = match (e.step, what.is_empty()) {
            (Some(n), false) => format!("step {n} {what}: "),
            (Some(n), true) => format!("step {n}: "),
            (None, false) => format!("{what}: "),
            (None, true) => String::new(),
        };
        let mut text = format!("{head}{}", e.text);
        if !e.value.is_empty() {
            text.push_str(&format!(" ({})", e.value));
        }
        if !e.by.is_empty() {
            text.push_str(&format!(", {}", e.by));
        }
        out.push(dash::LogLine {
            t_us: e.t_vehicle_s.map(|v| (v * 1e6) as i64),
            tag,
            text,
        });
    }
    out
}

impl Session {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(addr: String, ctx: egui::Context) -> Session {
        Session::with_link(Link::spawn(addr, 1 << 18, move || ctx.request_repaint()))
    }

    fn with_link(link: Link) -> Session {
        Session {
            link,
            generation: 0,
            selected: Vec::new(),
            selected_est: Vec::new(),
            filter: String::new(),
            window: 1,
            paused: false,
            view: (0.0, 30.0),
            open_event: None,
            pages: Vec::new(),
            page: 0,
            plan: ops::Plan::default(),
            plan_rev: u64::MAX,
            hold_us: 0,
            last_now: 0,
            last_data: None,
            run_started: None,
            watch: Default::default(),
            steps_seen: Vec::new(),
            alarms: Default::default(),
        }
    }

    /// Hold the display at this moment, or let it follow live data again. Nothing on screen
    /// moves while held: plots, values and clocks all show the moment the hold began.
    fn toggle_hold(&mut self, now_us: i64) {
        self.paused = !self.paused;
        if self.paused {
            self.hold_us = now_us;
            let t1 = now_us as f64 * 1e-6;
            self.view = (t1 - WINDOWS[self.window].0, t1);
        }
    }

    /// Hold the display at `t_us`, or move a held display there.
    fn hold_at(&mut self, t_us: i64) {
        self.paused = true;
        self.hold_us = t_us;
        let t1 = t_us as f64 * 1e-6;
        self.view = (t1 - WINDOWS[self.window].0, t1);
    }

    /// A new connection or a new mission: start the per-connection choices over.
    /// Returns a note for the operator if the layout does not fit this mission.
    fn reset_for(&mut self, m: &Model, file_pages: Option<&Vec<Page>>, start_page: Option<&str>) -> Option<String> {
        self.generation = m.generation;
        let h = m.hello.as_ref()?;
        let defaults = ["baro.alt", "imu.az", "gps.vel_up"];
        self.selected = h.channels.iter().map(|c| defaults.contains(&c.name.as_str())).collect();
        if !self.selected.iter().any(|s| *s) {
            for s in self.selected.iter_mut().take(3) {
                *s = true;
            }
        }
        self.selected_est = h.estimated.iter().map(|s| s.name == "mon.baro_innovation").collect();
        self.paused = false;
        self.plan_rev = u64::MAX;
        self.run_started = None;
        self.last_data = None;
        self.open_event = None;
        self.alarms.clear();
        let mut note = None;
        match file_pages {
            None => self.pages = Layout::auto(h).pages,
            Some(pages) => {
                // Keep edits made in this run across a reconnect.
                if self.pages.is_empty() {
                    self.pages = pages.clone();
                }
                let probe = Layout {
                    procedure: Vec::new(),
                    pages: self.pages.clone(),
                    ..Default::default()
                };
                let missing = probe.missing(h);
                if !missing.is_empty() {
                    note = Some(format!("The layout names channels this mission does not have: {}", missing.join(", ")));
                }
            }
        }
        if let Some(name) = start_page {
            if let Some(i) = self.pages.iter().position(|p| p.name.eq_ignore_ascii_case(name)) {
                self.page = i + 1;
            }
        }
        self.page = self.page.min(self.pages.len());
        note
    }
}

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(cc: &eframe::CreationContext<'_>, addrs: Vec<String>, opts: UiOptions) -> Self {
        fonts::install(&cc.egui_ctx);
        let mut note = None;
        let mut layout = Layout::default();
        let mut from_file = false;
        if let Some(path) = &opts.layout {
            match std::fs::read_to_string(path)
                .map_err(|e| e.to_string())
                .and_then(|t| Layout::from_toml(&t))
            {
                Ok(mut l) => {
                    // Paths in the file are relative to the file, not to wherever the program was started.
                    if let Some(dir) = path.canonicalize().ok().as_deref().and_then(std::path::Path::parent) {
                        l.resolve_paths(dir);
                    }
                    layout = l;
                    from_file = true;
                }
                Err(e) => note = Some(format!("{}: {e}. Using a generated layout.", path.display())),
            }
        }
        let sessions = addrs.into_iter().map(|a| Session::new(a, cc.egui_ctx.clone())).collect();
        Self::build(sessions, layout, from_file, note, opts)
    }

    /// A workspace opened in this browser tab, with the daemon running in the tab.
    #[cfg(target_arch = "wasm32")]
    fn open_web(ws: downrange_ui::intab::Workspace, link: Link, note: Option<String>) -> Self {
        let (mut layout, mut from_file, mut note) = (Layout::default(), false, note);
        if let Some(text) = &ws.layout {
            match Layout::from_toml(text) {
                Ok(l) => {
                    layout = l;
                    from_file = true;
                }
                Err(e) => note = Some(format!("layout.toml: {e}. Using a generated layout.")),
            }
        }
        let opts = UiOptions {
            layout: None,
            // As `downrange open` does: the layout's own first page, built to be the whole
            // picture, and not the built-in plots page.
            page: from_file.then(|| layout.pages.first().map(|p| p.name.clone())).flatten(),
            theme: None,
            lang: None,
            kiosk: false,
            edit: false,
            view: false,
            remote_cameras: false,
        };
        let mut app = Self::build(vec![Session::with_link(link)], layout, from_file, note, opts);
        // On a phone the procedure panel would take the whole screen. The next step stays on a
        // line at the bottom, and the whole list is one tap away.
        if web::narrow() {
            app.show_proc = false;
            app.proc_choice = Some(false);
        }
        app.web = Some(web_home::Opened::new(ws));
        app
    }

    fn build(sessions: Vec<Session>, mut layout: Layout, from_file: bool, note: Option<String>, opts: UiOptions) -> Self {
        if let Some(t) = opts.theme {
            layout.theme = t;
        }
        if let Some(l) = opts.lang.filter(|l| i18n::LANGUAGES.iter().any(|k| k.0 == l)) {
            layout.ui.language = l;
        }
        if opts.kiosk {
            layout.ui.top_bar = false;
            layout.ui.health_bar = false;
            layout.ui.banners = false;
            layout.ui.hints = false;
        }
        App {
            sessions,
            active: 0,
            theme: layout.theme,
            brand: layout.brand,
            logo: None,
            logo_from: None,
            ui: layout.ui,
            file_pages: from_file.then_some(layout.pages),
            layout_file: opts.layout.clone().filter(|_| from_file),
            note,
            start_page: opts.page,
            show_proc: !layout.procedure.is_empty(),
            proc_choice: None,
            proc_done: vec![None; layout.procedure.len()],
            proc_auto: vec![false; layout.procedure.len()],
            proc_cycle: 0,
            time: layout.time,
            sequence: layout.sequence,
            clocks: layout.clocks,
            plan_rev: 0,
            show_clocks: false,
            tabs_right_w: 0.0,
            analyze: false,
            procedure: layout.procedure,
            proc_new: String::new(),
            asrun: AsRun::new(
                opts.layout
                    .as_ref()
                    .filter(|_| from_file)
                    .and_then(|p| p.canonicalize().ok())
                    .and_then(|p| p.parent().map(|d| d.join("as-run"))),
            ),
            show_limits: false,
            limit_edit: Vec::new(),
            limit_note: String::new(),
            limit_pending: None,
            replay_ctl: std::env::var_os("DOWNRANGE_REPLAY_CONTROL").map(std::path::PathBuf::from),
            replay_paused: false,
            replay_speed: 1.0,
            replay_n: 0,
            transport: playback::Transport::default(),
            inspect: None,
            wall: false,
            poll_open: false,
            poll: Vec::new(),
            snap_pending: None,
            band_open: false,
            snap_done: Default::default(),
            start_windows: layout.windows,
            windows: Vec::new(),
            next_win: 1,
            dash: dash::DashState::with_cameras(camera::Cameras::new(opts.remote_cameras)),
            edit: opts.edit,
            editing: None,
            show_view: opts.view,
            #[cfg(not(target_arch = "wasm32"))]
            imagery: Default::default(),
            dirty: true,
            fonts: (None, None),
            fullscreen: opts.kiosk,
            #[cfg(target_arch = "wasm32")]
            web: None,
            #[cfg(target_arch = "wasm32")]
            fit_width: None,
        }
    }

    /// Push the settings into egui and the dashboard style. Cheap, but only done when they change.
    fn apply_settings(&mut self, ctx: &egui::Context) {
        self.dirty = false;
        if let Err(e) = self.ui.validate() {
            self.note = Some(e);
            self.ui = UiSettings::default();
        }
        i18n::set(&self.ui.language);
        dash::set_light(self.theme == Theme::Light);
        dash::restyle(&self.ui, &self.brand);
        let mut visuals = if dash::is_light() {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        let pal = dash::pal();
        visuals.panel_fill = pal.background;
        visuals.window_fill = pal.panel;
        visuals.extreme_bg_color = pal.background;
        visuals.faint_bg_color = pal.panel;
        visuals.window_stroke = egui::Stroke::new(1.0, pal.grid);
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, pal.grid);
        visuals.widgets.noninteractive.fg_stroke.color = pal.text;
        // Controls are drawn as quiet outlines on the panel colour, so they don't compete with
        // the data. Hovered, they lighten a step.
        visuals.widgets.inactive.weak_bg_fill = pal.panel;
        visuals.widgets.inactive.bg_fill = pal.grid;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, pal.grid);
        visuals.widgets.inactive.fg_stroke.color = pal.text;
        visuals.widgets.hovered.weak_bg_fill = pal.grid;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, pal.dim);
        visuals.widgets.active.weak_bg_fill = pal.grid;
        // What is selected (the open tab, a chosen option) is a lit outline in the accent with a
        // faint tint, not a block of colour.
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * 0.22).round() as u8;
        visuals.selection.bg_fill = egui::Color32::from_rgb(
            m(pal.panel.r(), pal.accent.r()),
            m(pal.panel.g(), pal.accent.g()),
            m(pal.panel.b(), pal.accent.b()),
        );
        visuals.selection.stroke = egui::Stroke::new(1.0, pal.text);
        visuals.hyperlink_color = pal.accent;
        visuals.window_corner_radius = egui::CornerRadius::same(4);
        visuals.menu_corner_radius = egui::CornerRadius::same(4);
        for w in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            w.corner_radius = egui::CornerRadius::same(3);
        }
        ctx.set_visuals(visuals);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.brand.display_name().to_string()));
        if self.brand.logo != self.logo_from {
            self.logo_from = self.brand.logo.clone();
            self.logo = None;
            if let Some(path) = self.brand.logo.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
                match camera::load_image(ctx, path) {
                    Ok(t) => self.logo = Some(t),
                    Err(e) => self.note = Some(format!("Logo not loaded. {e}")),
                }
            }
        }
        // A wall display reads from across the room: everything a third larger.
        ctx.set_zoom_factor(self.ui.scale * if self.wall { 1.35 } else { 1.0 });
        for (path, family, name, done) in [
            (
                self.ui.font.clone(),
                egui::FontFamily::Proportional,
                "user-proportional",
                &mut self.fonts.0,
            ),
            (
                self.ui.mono_font.clone(),
                egui::FontFamily::Monospace,
                "user-monospace",
                &mut self.fonts.1,
            ),
        ] {
            if path == *done {
                continue;
            }
            *done = path.clone();
            let Some(path) = path.filter(|p| !p.trim().is_empty()) else { continue };
            match read_font(path.trim()) {
                Ok(bytes) => ctx.add_font(egui::epaint::text::FontInsert::new(
                    name,
                    egui::FontData::from_owned(bytes),
                    vec![egui::epaint::text::InsertFontFamily {
                        family,
                        priority: egui::epaint::text::FontPriority::Highest,
                    }],
                )),
                Err(e) => self.note = Some(format!("Font not loaded. {e}")),
            }
        }
    }

    fn layout_now(&self) -> Layout {
        Layout {
            downrange_layout: layout::LAYOUT_VERSION,
            theme: self.theme,
            brand: self.brand.clone(),
            ui: self.ui.clone(),
            windows: self
                .windows
                .iter()
                .filter_map(|w| {
                    let s = self.sessions.get(w.session)?;
                    Some(WindowDef {
                        page: s.pages.get(w.page)?.name.clone(),
                        vehicle: (self.sessions.len() > 1).then(|| (w.session + 1).to_string()),
                        size: w.size,
                    })
                })
                .collect(),
            pages: self.sessions.get(self.active).map(|s| s.pages.clone()).unwrap_or_default(),
            procedure: self.procedure.clone(),
            time: self.time.clone(),
            sequence: self.sequence.clone(),
            clocks: self.clocks.clone(),
        }
    }

    fn save_layout(&mut self, mission: &str) {
        #[cfg(target_arch = "wasm32")]
        if let Some(mut w) = self.web.take() {
            w.ws.layout = Some(self.layout_now().to_toml());
            self.note = Some(match w.save() {
                Ok(()) => "Layout saved in this browser. It opens with this workspace next time. Use \"download\" to get the file.".into(),
                Err(e) => format!("Layout not saved: {e}"),
            });
            self.web = Some(w);
            return;
        }
        let path = self
            .layout_file
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from(format!("{mission}.layout.toml")));
        self.note = Some(match std::fs::write(&path, self.layout_now().to_toml()) {
            Ok(()) => format!(
                "Layout saved to {}. Load it with: downrange-ui --layout {}",
                path.display(),
                path.display()
            ),
            Err(e) => format!("Could not save {}: {e}", path.display()),
        });
    }

    /// The row of page tabs and the controls on its right.
    fn tabs(&mut self, ui: &mut egui::Ui, models: &[std::sync::MutexGuard<'_, Model>]) {
        let m = &models[self.active];
        let mission = m.hello.as_ref().map_or("mission".to_string(), |h| h.mission.clone());
        ui.horizontal_wrapped(|ui| {
            if self.sessions.len() > 1 {
                egui::ComboBox::from_id_salt("vehicle")
                    .selected_text(format!("{} {}: {}", tr("Vehicle"), self.active + 1, mission))
                    .show_ui(ui, |ui| {
                        for (i, mm) in models.iter().enumerate() {
                            let name = mm.hello.as_ref().map_or(self.sessions[i].link.addr.clone(), |h| h.mission.clone());
                            if ui.selectable_label(self.active == i, format!("{}: {name}", i + 1)).clicked() {
                                self.active = i;
                                self.editing = None;
                            }
                        }
                    });
                ui.separator();
            }
            let s = &mut self.sessions[self.active];
            if ui.selectable_label(s.page == 0, tr("Plots")).clicked() {
                s.page = 0;
            }
            // A page with a `menu` shares one drop-down with the others that name it, where
            // the first of them would have its tab.
            let mut menus_done: Vec<&str> = Vec::new();
            let mut pick_page = None;
            for (i, p) in s.pages.iter().enumerate() {
                match p.menu.as_deref() {
                    None => {
                        let level = self.dash.rollup.get(i).map_or(0, |r| r.1);
                        if ui.selectable_label(s.page == i + 1, tab_text(&p.name, level)).clicked() {
                            pick_page = Some(i + 1);
                        }
                    }
                    Some(menu) if !menus_done.contains(&menu) => {
                        menus_done.push(menu);
                        let members: Vec<usize> = (0..s.pages.len()).filter(|&k| s.pages[k].menu.as_deref() == Some(menu)).collect();
                        let open_one = members.iter().find(|&&k| s.page == k + 1);
                        let label = match open_one {
                            Some(&k) => format!("{menu}: {}", s.pages[k].name),
                            None => menu.to_string(),
                        };
                        let level = members.iter().filter_map(|&k| self.dash.rollup.get(k)).map(|r| r.1).max().unwrap_or(0);
                        let text = tab_text(&label, level);
                        egui::ComboBox::from_id_salt(("page-menu", menu)).selected_text(text).show_ui(ui, |ui| {
                            for &k in &members {
                                let level = self.dash.rollup.get(k).map_or(0, |r| r.1);
                                if ui.selectable_label(s.page == k + 1, tab_text(&s.pages[k].name, level)).clicked() {
                                    pick_page = Some(k + 1);
                                }
                            }
                        });
                    }
                    Some(_) => {}
                }
            }
            if let Some(n) = pick_page {
                s.page = n;
            }
            ui.separator();
            let (warn, alarm) = (m.health.alarms_warn, m.health.alarms_alarm);
            if alarm > 0 {
                ui.label(RichText::new(format!("{alarm} {}", tr("ALARM"))).color(dash::pal().bad).strong());
            }
            if warn > 0 {
                ui.label(RichText::new(format!("{warn} {}", tr("warning"))).color(dash::pal().warn));
            }
            if self.tabs_right_w > 0.0 && ui.available_size_before_wrap().x < self.tabs_right_w + 8.0 {
                ui.end_row();
            }
            let (avail, row_h) = (ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
            let right = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true), |ui| {
                // Right to left: the things used least sit at the far right, in menus.
                ui.menu_button("More", |ui| {
                    if ui
                        .button(tr("View settings (V)"))
                        .on_hover_text("Bars, text size, fonts, colours, language")
                        .clicked()
                    {
                        self.show_view = !self.show_view;
                        ui.close();
                    }
                    if ui
                        .button(tr("Wall display (W)"))
                        .on_hover_text("This page alone, a third larger, for a screen the room reads. W or Esc to leave.")
                        .clicked()
                    {
                        self.wall = true;
                        self.dirty = true;
                        ui.close();
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if ui
                        .button(tr("Map imagery..."))
                        .on_hover_text("Satellite imagery kept on this computer for maps: download an area, or add a pack you have")
                        .clicked()
                    {
                        let at = self
                            .layout_now()
                            .pages
                            .iter()
                            .flat_map(|p| p.widgets.iter())
                            .find_map(|w| w.centre.map(|c| (c[0], c[1])));
                        self.imagery.open_at(at);
                        ui.close();
                    }
                    if ui
                        .selectable_label(self.show_clocks, tr("Choose clocks"))
                        .on_hover_text("Choose the clocks shown under the top bar")
                        .clicked()
                    {
                        self.show_clocks = !self.show_clocks;
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(tr("Send feedback"))
                        .on_hover_text("Opens a page in your browser where you can report a problem or ask for something")
                        .clicked()
                    {
                        home::open_link(home::FEEDBACK_URL);
                        ui.close();
                    }
                });
                let page = self.sessions[self.active].page;
                ui.menu_button(tr("Layout"), |ui| {
                    if page > 0 {
                        if ui
                            .selectable_label(self.edit, tr("Edit this page (E)"))
                            .on_hover_text("Add, move, resize and change widgets on this page")
                            .clicked()
                        {
                            self.edit = !self.edit;
                            self.editing = None;
                            ui.close();
                        }
                        if ui
                            .button(tr("Pop out this page"))
                            .on_hover_text("Open this page in its own window. Put it on another monitor if you like.")
                            .clicked()
                            && self.windows.len() < 8
                        {
                            self.windows.push(Win {
                                id: self.next_win,
                                session: self.active,
                                page: page - 1,
                                size: [900.0, 600.0],
                            });
                            self.next_win += 1;
                            ui.close();
                        }
                    }
                    if ui
                        .button(tr("Save layout"))
                        .on_hover_text("Write the pages, windows and view settings to a TOML file")
                        .clicked()
                    {
                        self.save_layout(&mission);
                        ui.close();
                    }
                });
                if self.edit && page > 0 {
                    let done = egui::Button::new(RichText::new(tr("Done editing")).color(Color32::from_rgb(12, 12, 14))).fill(dash::pal().accent);
                    if ui.add(done).on_hover_text("Leave edit mode (E)").clicked() {
                        self.edit = false;
                        self.editing = None;
                    }
                }
                ui.separator();
                if ui
                    .selectable_label(self.show_limits, tr("limits"))
                    .on_hover_text("Set warning and alarm levels for each channel")
                    .clicked()
                {
                    self.show_limits = !self.show_limits;
                }
                if ui
                    .selectable_label(self.poll_open, tr("poll"))
                    .on_hover_text("Go/no-go: ask each station in turn before a step. Answers go in the run record.")
                    .clicked()
                {
                    self.poll_open = !self.poll_open;
                }
                if ui
                    .selectable_label(self.show_proc, tr("procedure"))
                    .on_hover_text("Steps to tick off during a run. Saved with the layout.")
                    .clicked()
                {
                    self.show_proc = !self.show_proc;
                    self.proc_choice = Some(self.show_proc);
                }
                ui.separator();
                #[cfg(target_arch = "wasm32")]
                {
                    let source = m.hello.as_ref().map_or("", |h| h.source.as_str()).to_string();
                    self.web_controls(ui, &source, &mission);
                }
                // A replay file can be paused, sped up and skipped ahead. Going back means
                // opening the workspace again: the daemon decodes forward only. This is how
                // fast the file is read; the bar at the bottom moves the display.
                if let (Some(path), true) = (self.replay_ctl.clone(), m.hello.as_ref().is_some_and(|h| h.source == "replay")) {
                    let mut skip: Option<f64> = None;
                    let mut changed = false;
                    let speed = self.replay_speed;
                    let label = if self.replay_paused {
                        "File: paused".to_string()
                    } else {
                        format!("File: {speed}x")
                    };
                    ui.menu_button(label, |ui| {
                        ui.label(RichText::new("How fast the replay file is read").small().color(dash::pal().dim));
                        for sp in [16.0, 4.0, 1.0, 0.25] {
                            if ui.selectable_label(self.replay_speed == sp, format!("{sp}x")).clicked() {
                                self.replay_speed = sp;
                                changed = true;
                            }
                        }
                        if ui.button(if self.replay_paused { "Carry on reading" } else { "Pause reading" }).clicked() {
                            self.replay_paused = !self.replay_paused;
                            REPLAY_PAUSED.store(self.replay_paused, std::sync::atomic::Ordering::Relaxed);
                            changed = true;
                        }
                        ui.separator();
                        // A finished flight read in one go: then the bar at the bottom replays it
                        // and analysis mode reads values anywhere in it.
                        if ui
                            .button("Read it all now")
                            .on_hover_text(
                                "Read the rest of the file at once. Then replay it with the bar at the bottom, or press analyze and point at a plot.",
                            )
                            .clicked()
                        {
                            skip = Some(1e7);
                        }
                        for (label, add) in [("Skip 10 s", 10.0), ("Skip 60 s", 60.0)] {
                            if ui
                                .button(label)
                                .on_hover_text("Skip ahead. What is skipped is still decoded, so limits and events stay right.")
                                .clicked()
                            {
                                skip = Some(add);
                            }
                        }
                    });
                    if skip.is_some() {
                        self.replay_n += 1;
                    }
                    if changed || skip.is_some() {
                        let text = format!(
                            "paused={}\nspeed={}\nskip={}\nn={}\n",
                            self.replay_paused as u8,
                            self.replay_speed,
                            skip.unwrap_or(0.0),
                            self.replay_n
                        );
                        let _ = std::fs::write(&path, text);
                    }
                    ui.separator();
                }
                // One time range for every plot on every page, as a dashboard should have.
                // Only while analysing: operating, every plot keeps the axis it was laid out with.
                if self.analyze && page > 0 {
                    let label = match self.dash.range_s {
                        None => tr("Time range").to_string(),
                        Some(s) => WINDOWS.iter().find(|w| w.0 == s).map_or(format!("{s} s"), |w| w.1.to_string()),
                    };
                    egui::ComboBox::from_id_salt("range").selected_text(label).width(90.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.dash.range_s, None, "per widget");
                        for (s, name) in WINDOWS {
                            ui.selectable_value(&mut self.dash.range_s, Some(s), name);
                        }
                    });
                }
                // The two ways of working, as one switch.
                if ui
                    .selectable_label(self.analyze, "analyze")
                    .on_hover_text("Plots answer the pointer, maps and 3-D views move, and the time range can change. For looking back at data.")
                    .clicked()
                {
                    self.analyze = true;
                }
                if ui
                    .selectable_label(!self.analyze, "operate")
                    .on_hover_text("Everything stays where it is and only the data moves. Nothing scrolls, zooms or pans.")
                    .clicked()
                {
                    self.analyze = false;
                    self.dash.range_s = None;
                }
                ui.min_rect()
            });
            // One row: that is the width they need. Wrapped: more than they had, so next
            // frame they start a row of their own.
            let r = right.inner;
            self.tabs_right_w = if r.height() > row_h * 1.6 { avail + 9.0 } else { r.width() };
        });
        if self.edit && self.sessions[self.active].page > 0 {
            ui.horizontal_wrapped(|ui| {
                let s = &mut self.sessions[self.active];
                let n = s.page - 1;
                if let Some(p) = s.pages.get_mut(n) {
                    ui.label(tr("Page"));
                    ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(140.0));
                    ui.label(tr("Columns"));
                    ui.add(egui::DragValue::new(&mut p.columns).range(1..=12));
                    ui.label("row height");
                    ui.add(egui::DragValue::new(&mut p.row_height).range(40.0..=1000.0));
                }
                if ui.button(tr("add page")).clicked() && s.pages.len() < 32 {
                    s.pages.push(Page {
                        name: format!("Page {}", s.pages.len() + 1),
                        menu: None,
                        columns: 4,
                        row_height: 150.0,
                        widgets: Vec::new(),
                    });
                    s.page = s.pages.len();
                }
                if ui.button("delete page").clicked() && n < s.pages.len() {
                    s.pages.remove(n);
                    s.page = s.page.min(s.pages.len());
                    self.windows.retain(|w| w.session != self.active || w.page != n);
                    self.editing = None;
                }
                ui.label(
                    RichText::new(
                        "Drag a widget by its grey bar to move it. Changes are kept until you quit; Layout, Save layout writes them to a file.",
                    )
                    .small()
                    .color(dash::pal().dim),
                );
            });
        }
        if let Some(note) = &self.note {
            ui.label(RichText::new(note).color(dash::pal().warn).small());
        }
    }

    /// Apply what edit mode asked for to a page.
    fn apply(&mut self, session: usize, page: usize, actions: Vec<dash::Action>, first_channel: Option<String>) {
        let Some(p) = self.sessions.get_mut(session).and_then(|s| s.pages.get_mut(page)) else {
            return;
        };
        for a in actions {
            match a {
                dash::Action::Pin(k, at) if k < p.widgets.len() => {
                    // First in the list, so it gets exactly the cell it was dropped on and
                    // anything already there moves down.
                    let mut w = p.widgets.remove(k);
                    w.at = Some(at);
                    p.widgets.insert(0, w);
                    self.editing = None;
                }
                dash::Action::Move { from, to } if from < p.widgets.len() && to < p.widgets.len() => {
                    // Reordering the flow, so a moved widget stops being pinned.
                    let mut w = p.widgets.remove(from);
                    w.at = None;
                    p.widgets.insert(to, w);
                    self.editing = None;
                }
                dash::Action::Remove(k) if k < p.widgets.len() => {
                    p.widgets.remove(k);
                    self.editing = None;
                }
                dash::Action::Span(k, span) if k < p.widgets.len() => p.widgets[k].span = span,
                dash::Action::Edit(k) => self.editing = Some((page, k)),
                dash::Action::Place(k, places) if k < p.widgets.len() => p.widgets[k].place = places,
                dash::Action::Add if p.widgets.len() < 200 => {
                    let w = match &first_channel {
                        Some(c) => Widget::new(Kind::Value).on(c),
                        None => Widget {
                            text: Some("New widget".into()),
                            ..Widget::new(Kind::Text)
                        },
                    };
                    p.widgets.push(w);
                    self.editing = Some((page, p.widgets.len() - 1));
                }
                _ => {}
            }
        }
    }

    /// The limits window: warning and alarm levels for each channel, written to `limits.toml`
    /// beside the layout. The daemon checks limits, which re-reads the file within a second of a save.
    /// Tick procedure steps that say when they are done: when a step of the sequence starts, or
    /// when a condition on the telemetry first holds. A repeating run starts the list over.
    fn auto_tick(&mut self, models: &[std::sync::MutexGuard<'_, Model>]) {
        let active = self.active;
        let Some(mm) = models.get(active) else { return };
        let Some(h) = mm.hello.as_ref() else { return };
        let s = &self.sessions[active];
        let plan = &s.plan;
        let now = mm.health.t_vehicle_us as i64;
        self.proc_done.resize(self.procedure.len(), None);
        self.proc_auto.resize(self.procedure.len(), false);
        if plan.time.period_s.is_some() {
            let c = plan.cycle_of(now);
            if c != self.proc_cycle {
                self.proc_cycle = c;
                if self.proc_done.iter().any(|d| d.is_some()) {
                    self.asrun.mission = h.mission.clone();
                    self.asrun.log(
                        "reset",
                        "",
                        Some(now as f64 / 1e6),
                        None,
                        &format!("run {c} of the repeating sequence starts"),
                        "",
                    );
                }
                self.proc_done.iter_mut().for_each(|d| *d = None);
                self.proc_auto.iter_mut().for_each(|d| *d = false);
            }
        }
        let probe = dash::Ctx::new(mm, h, active + 1);
        let met_of = |t: i64| {
            plan.t0_us(now)
                .map(|t0| ops::fmt_met((t - t0) as f64 / 1e6))
                .unwrap_or_else(|| format!("T+{:.1} s", t as f64 / 1e6))
        };
        let mut ticked: Vec<(usize, i64)> = Vec::new();
        for (i, step) in self.procedure.iter().enumerate() {
            if self.proc_done[i].is_some() {
                continue;
            }
            if let Some(name) = step.after.as_deref() {
                if let Some(t) = plan.step_started(name) {
                    self.proc_done[i] = Some(format!("{} ({name})", met_of(t)));
                    self.proc_auto[i] = true;
                    ticked.push((i, t));
                }
                continue;
            }
            if let Some(c) = step.when.as_deref().and_then(|w| ops::Cond::parse(w).ok()) {
                if let Some((t, v, st)) = probe.lookup(&c.channel) {
                    if c.eval(Some(v), st.as_deref()) == Some(true) {
                        self.proc_done[i] = Some(met_of(t));
                        self.proc_auto[i] = true;
                        ticked.push((i, t));
                    }
                }
            }
        }
        for (i, t) in ticked {
            let step = &self.procedure[i];
            let value = step_value(&probe, h, step.channel.as_deref());
            self.asrun.mission = h.mission.clone();
            let met = self.proc_done[i].clone().unwrap_or_default();
            self.asrun.log("auto", &met, Some(t as f64 / 1e6), Some(i + 1), &step.text, &value);
        }
    }

    /// Add, remove, rename and reorder the clocks in the strip under the top bar.
    fn clocks_window(&mut self, ctx: &egui::Context) {
        if !self.show_clocks {
            return;
        }
        let mut open = true;
        let steps: Vec<String> = self.sequence.iter().map(|s| s.name.clone()).collect();
        egui::Window::new("Clocks")
            .open(&mut open)
            .resizable(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Shown under the top bar on every page, left to right. Layout, Save layout keeps them.")
                        .small()
                        .color(dash::pal().dim),
                );
                ui.separator();
                let mut remove = None;
                let mut swap = None;
                let n = self.clocks.len();
                egui::Grid::new("clock-grid").num_columns(5).show(ui, |ui| {
                    for (i, c) in self.clocks.iter_mut().enumerate() {
                        ui.label(RichText::new(c.kind.label()).strong()).on_hover_text(c.kind.about());
                        let mut label = c.label.clone().unwrap_or_default();
                        if ui
                            .add(egui::TextEdit::singleline(&mut label).desired_width(110.0).hint_text("label"))
                            .changed()
                        {
                            c.label = Some(label.trim().to_uppercase()).filter(|s| !s.is_empty());
                        }
                        if c.kind == ops::ClockKind::Since {
                            egui::ComboBox::from_id_salt(("since", i))
                                .selected_text(c.step.clone().unwrap_or_else(|| "which step?".into()))
                                .show_ui(ui, |ui| {
                                    for s in &steps {
                                        if ui.selectable_label(c.step.as_deref() == Some(s.as_str()), s).clicked() {
                                            c.step = Some(s.clone());
                                        }
                                    }
                                });
                        } else {
                            ui.label("");
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("<").clicked() && i > 0 {
                                swap = Some((i, i - 1));
                            }
                            if ui.small_button(">").clicked() && i + 1 < n {
                                swap = Some((i, i + 1));
                            }
                        });
                        if ui.small_button("remove").clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
                if let Some((a, b)) = swap {
                    self.clocks.swap(a, b);
                }
                if let Some(i) = remove {
                    self.clocks.remove(i);
                }
                ui.separator();
                ui.label("Add a clock:");
                for kind in ops::ClockKind::ALL {
                    ui.horizontal(|ui| {
                        if ui.button(kind.label()).clicked() && self.clocks.len() < 12 {
                            let mut c = ops::ClockSpec::new(kind);
                            if kind == ops::ClockKind::Since {
                                c.step = steps.first().cloned();
                            }
                            self.clocks.push(c);
                        }
                        ui.label(RichText::new(kind.about()).small().color(dash::pal().dim));
                    });
                }
            });
        if !open {
            self.show_clocks = false;
        }
    }

    fn limits_window(&mut self, ctx: &egui::Context, channels: &[downrange_core::schema::ChannelInfo]) {
        if !self.show_limits {
            return;
        }
        let show = |v: Option<f64>| v.map(|x| format!("{x}")).unwrap_or_default();
        if self.limit_edit.len() != channels.len() {
            self.limit_edit = channels
                .iter()
                .map(|c| {
                    let l = c.limit.unwrap_or_default();
                    [show(l.alarm_low), show(l.warn_low), show(l.warn_high), show(l.alarm_high)]
                })
                .collect();
        }
        let dir = self
            .layout_file
            .as_ref()
            .and_then(|p| p.canonicalize().ok())
            .and_then(|p| p.parent().map(std::path::PathBuf::from));
        // In a browser tab the limits go to the daemon in the tab and are kept with the workspace.
        #[cfg(target_arch = "wasm32")]
        let can_save = dir.is_some() || self.web.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        let can_save = dir.is_some();
        let mut open = true;
        let mut save = false;
        egui::Window::new(tr("Limits")).open(&mut open).default_size([560.0, 520.0]).show(ctx, |ui| {
            ui.label("A value past a warn level turns amber. Past an alarm level it turns red, and a band across the top of the window says so. Leave a box empty for no limit on that side.");
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                egui::Grid::new("limits-grid").num_columns(6).striped(true).show(ui, |ui| {
                    for h in ["channel", "alarm below", "warn below", "warn above", "alarm above", ""] {
                        ui.label(RichText::new(h).small().color(dash::pal().dim));
                    }
                    ui.end_row();
                    for (c, boxes) in channels.iter().zip(self.limit_edit.iter_mut()) {
                        ui.label(mono(c.name.clone()));
                        for b in boxes.iter_mut() {
                            let bad = !b.trim().is_empty() && b.trim().parse::<f64>().is_err();
                            let mut edit = egui::TextEdit::singleline(b).desired_width(70.0);
                            if bad {
                                edit = edit.text_color(dash::pal().bad);
                            }
                            ui.add(edit);
                        }
                        ui.label(RichText::new(c.unit.clone()).color(dash::pal().dim));
                        ui.end_row();
                    }
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(can_save, egui::Button::new(tr("save limits"))).clicked() {
                    save = true;
                }
                if !can_save {
                    ui.label(RichText::new("Open a workspace (downrange open <folder>) to save limits. This console was started without one.").color(dash::pal().warn));
                }
            });
            if !self.limit_note.is_empty() {
                ui.label(RichText::new(self.limit_note.clone()).color(dash::pal().accent));
            }
        });
        #[cfg(target_arch = "wasm32")]
        if save && self.web.is_some() {
            save = false;
            self.limit_note = match limits_toml(channels, &self.limit_edit) {
                Ok(text) => match self.save_web_limits(text) {
                    Ok(()) => {
                        self.limit_pending = Some(limit_specs(channels, &self.limit_edit));
                        "In force from the next sample, and kept in this browser with the workspace.".into()
                    }
                    Err(e) => e,
                },
                Err(e) => e,
            };
        }
        if save {
            self.limit_note = match limits_toml(channels, &self.limit_edit) {
                Ok(text) => {
                    let path = dir.unwrap().join("limits.toml");
                    match std::fs::write(&path, text) {
                        Ok(()) => {
                            let new = limit_specs(channels, &self.limit_edit);
                            let old: Vec<Option<downrange_core::limits::LimitSpec>> =
                                self.limit_pending.clone().unwrap_or_else(|| channels.iter().map(|c| c.limit).collect());
                            let what = limit_changes(channels, &old, &new);
                            if !what.is_empty() {
                                self.asrun.log("limits", "", None, None, &what, "");
                            }
                            self.limit_pending = Some(new);
                            format!(
                                "Saved to {}. The daemon picks the change up within a second. No need to reopen.",
                                path.display()
                            )
                        }
                        Err(e) => format!("Could not write {}: {e}", path.display()),
                    }
                }
                Err(e) => e,
            };
        }
        self.show_limits = open;
    }

    /// The "view" window: every look-and-feel setting, live.
    fn view_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_view;
        let before = (self.ui.clone(), self.theme, self.brand.clone());
        egui::Window::new(tr("View")).open(&mut open).resizable(false).show(ctx, |ui| {
            let u = &mut self.ui;
            egui::Grid::new("view-grid").num_columns(2).show(ui, |ui| {
                ui.label(tr("Theme"));
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.theme, Theme::Dark, tr("dark"));
                    ui.selectable_value(&mut self.theme, Theme::Light, tr("light"));
                });
                ui.end_row();
                ui.label(tr("Viewing"));
                ui.horizontal(|ui| {
                    // One press for a screen read in sunlight or from across the room: light
                    // background, larger text, thick plot lines. Every part can still be changed below.
                    if ui.button(tr("outdoors")).on_hover_text("Light theme, larger text, thick lines").clicked() {
                        self.theme = Theme::Light;
                        u.text_scale = 1.35;
                        u.line_width = 3.5;
                    }
                    if ui
                        .button(tr("wall screen"))
                        .on_hover_text("Dark theme, larger text, thicker lines")
                        .clicked()
                    {
                        self.theme = Theme::Dark;
                        u.text_scale = 1.5;
                        u.line_width = 2.5;
                    }
                    if ui.button(tr("desk")).on_hover_text("The defaults").clicked() {
                        self.theme = Theme::Dark;
                        u.text_scale = 1.0;
                        u.line_width = 1.4;
                    }
                });
                ui.end_row();
                ui.label("Console name");
                ui.add(
                    egui::TextEdit::singleline(&mut self.brand.name)
                        .hint_text("Downrange")
                        .desired_width(260.0)
                        .char_limit(60),
                );
                ui.end_row();
                ui.label("Logo file");
                let mut f = self.brand.logo.clone().unwrap_or_default();
                if ui
                    .add(egui::TextEdit::singleline(&mut f).hint_text("/path/to/logo.png").desired_width(260.0))
                    .lost_focus()
                {
                    self.brand.logo = Some(f.trim().to_string()).filter(|s| !s.is_empty());
                }
                ui.end_row();
                ui.label("Accent");
                ui.horizontal(|ui| {
                    let now = dash::pal().accent;
                    let mut rgb = [now.r(), now.g(), now.b()];
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        self.brand.accent = Some(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
                    }
                    if self.brand.accent.is_some() && ui.small_button("reset").clicked() {
                        self.brand.accent = None;
                    }
                });
                ui.end_row();
                ui.label(tr("Language"));
                ui.horizontal(|ui| {
                    for (code, name) in i18n::LANGUAGES {
                        ui.selectable_value(&mut u.language, code.to_string(), name);
                    }
                });
                ui.end_row();
                ui.label(tr("Units")).on_hover_text(
                    "What readings are shown in: each channel's own unit, or one system for all, so two devices that log in feet and metres read alike. The data and the recording don't change.",
                );
                ui.horizontal(|ui| {
                    for (code, name) in [("", "as recorded"), ("metric", "metric"), ("imperial", "imperial")] {
                        ui.selectable_value(&mut u.units, code.to_string(), tr(name));
                    }
                });
                ui.end_row();
                for (label, flag) in [
                    ("Top bar", &mut u.top_bar),
                    ("Health bar", &mut u.health_bar),
                    ("Page tabs", &mut u.tabs),
                    ("Banners", &mut u.banners),
                    ("Widget titles", &mut u.titles),
                    ("Hints", &mut u.hints),
                    ("Colour only when abnormal", &mut u.quiet),
                    ("Let pages scroll", &mut u.scroll),
                ] {
                    ui.label(tr(label));
                    ui.checkbox(flag, "");
                    ui.end_row();
                }
                for (label, show) in [("Channel list", &mut u.channel_panel), ("Analysis panel", &mut u.analysis_panel)] {
                    ui.label(tr(label));
                    ui.horizontal(|ui| {
                        ui.selectable_value(show, Show::Auto, "auto");
                        ui.selectable_value(show, Show::Always, "always");
                        ui.selectable_value(show, Show::Never, "never");
                    });
                    ui.end_row();
                }
                ui.label(tr("Interface scale"));
                ui.add(egui::Slider::new(&mut u.scale, 0.6..=2.5).step_by(0.05));
                ui.end_row();
                ui.label(tr("Text size"));
                ui.add(egui::Slider::new(&mut u.text_scale, 0.7..=2.0).step_by(0.05));
                ui.end_row();
                ui.label(tr("Line thickness"));
                ui.add(egui::Slider::new(&mut u.line_width, 0.5..=6.0).step_by(0.1));
                ui.end_row();
                ui.label(tr("Corner radius"));
                ui.add(egui::Slider::new(&mut u.rounding, 0.0..=24.0));
                ui.end_row();
                ui.label(tr("Spacing"));
                ui.add(egui::Slider::new(&mut u.gap, 0.0..=40.0));
                ui.end_row();
                ui.label(tr("Font file"));
                let mut f = u.font.clone().unwrap_or_default();
                if ui
                    .add(egui::TextEdit::singleline(&mut f).hint_text("/path/to/font.ttf").desired_width(260.0))
                    .lost_focus()
                {
                    u.font = Some(f.trim().to_string()).filter(|s| !s.is_empty());
                }
                ui.end_row();
                ui.label(tr("Number font file"));
                let mut f = u.mono_font.clone().unwrap_or_default();
                if ui
                    .add(egui::TextEdit::singleline(&mut f).hint_text("/path/to/mono.ttf").desired_width(260.0))
                    .lost_focus()
                {
                    u.mono_font = Some(f.trim().to_string()).filter(|s| !s.is_empty());
                }
                ui.end_row();
                for name in layout::COLOR_NAMES {
                    ui.label(name);
                    ui.horizontal(|ui| {
                        let now = match name {
                            "text" => dash::pal().text,
                            "dim" => dash::pal().dim,
                            "good" => dash::pal().good,
                            "warn" => dash::pal().warn,
                            "bad" => dash::pal().bad,
                            "panel" => dash::pal().panel,
                            "grid" => dash::pal().grid,
                            "track" => dash::pal().track,
                            "land" => dash::pal().land,
                            _ => dash::pal().background,
                        };
                        let mut rgb = [now.r(), now.g(), now.b()];
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            u.colors.insert(name.to_string(), format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
                        }
                        if u.colors.contains_key(name) && ui.small_button("reset").clicked() {
                            u.colors.remove(name);
                        }
                    });
                    ui.end_row();
                }
            });
            ui.separator();
            home::about(ui);
            ui.label(
                RichText::new("With the tab row hidden, press V to open this window again.")
                    .small()
                    .color(dash::pal().dim),
            );
        });
        self.show_view = open;
        if before != (self.ui.clone(), self.theme, self.brand.clone()) {
            self.dirty = true;
        }
    }

    /// The editor for one widget.
    fn widget_window(&mut self, ctx: &egui::Context, channels: &[String], units: &[(String, String)]) {
        let Some((page, k)) = self.editing else { return };
        let Some(w) = self
            .sessions
            .get_mut(self.active)
            .and_then(|s| s.pages.get_mut(page))
            .and_then(|p| p.widgets.get_mut(k))
        else {
            self.editing = None;
            return;
        };
        let mut open = true;
        let mut reload = None;
        egui::Window::new(format!("{} {}", tr("Widget"), k + 1))
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("widget-grid").num_columns(2).show(ui, |ui| {
                    ui.label(tr("Kind"));
                    egui::ComboBox::from_id_salt("kind")
                        .selected_text(format!("{:?}", w.kind).to_lowercase())
                        .show_ui(ui, |ui| {
                            for kind in [
                                Kind::Value,
                                Kind::Stat,
                                Kind::Bar,
                                Kind::Gauge,
                                Kind::Light,
                                Kind::Table,
                                Kind::Plot,
                                Kind::Timeline,
                                Kind::Alarms,
                                Kind::Attitude,
                                Kind::Map,
                                Kind::Trajectory,
                                Kind::Globe,
                                Kind::Camera,
                                Kind::Text,
                                Kind::Clock,
                                Kind::Horizon,
                                Kind::Sky,
                                Kind::Laps,
                                Kind::Log,
                                Kind::Status,
                            ] {
                                ui.selectable_value(&mut w.kind, kind, format!("{kind:?}").to_lowercase());
                            }
                        });
                    ui.end_row();
                    ui.label(tr("Title"));
                    let mut t = w.title.clone().unwrap_or_default();
                    if ui.text_edit_singleline(&mut t).changed() {
                        w.title = Some(t).filter(|s| !s.is_empty());
                    }
                    ui.end_row();
                    let pick = |ui: &mut egui::Ui, salt: &str, slot: &mut Option<String>| {
                        egui::ComboBox::from_id_salt(salt)
                            .selected_text(slot.clone().unwrap_or_else(|| "(none)".into()))
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for c in channels {
                                    if ui.selectable_label(slot.as_deref() == Some(c.as_str()), c).clicked() {
                                        *slot = Some(c.clone());
                                    }
                                }
                            });
                    };
                    match w.kind {
                        Kind::Value | Kind::Stat | Kind::Bar | Kind::Gauge | Kind::Light | Kind::Timeline => {
                            ui.label(tr("Channel"));
                            pick(ui, "ch", &mut w.channel);
                            ui.end_row();
                        }
                        Kind::Table | Kind::Plot => {
                            ui.label(tr("Channels"));
                            ui.vertical(|ui| {
                                let mut text = w.channels.join(", ");
                                if ui
                                    .add(egui::TextEdit::singleline(&mut text).desired_width(260.0).hint_text("eps.vbat, imu.*"))
                                    .changed()
                                {
                                    w.channels = text.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                                }
                                let mut add = None;
                                pick(ui, "add-ch", &mut add);
                                if let Some(c) = add.filter(|c| !w.channels.contains(c)) {
                                    w.channels.push(c);
                                }
                            });
                            ui.end_row();
                        }
                        Kind::Map | Kind::Trajectory | Kind::Globe => {
                            for (label, slot) in [("lat", &mut w.lat), ("lon", &mut w.lon), ("alt", &mut w.alt)] {
                                ui.label(label);
                                pick(ui, label, slot);
                                ui.end_row();
                            }
                            if w.kind == Kind::Map {
                                for (label, slot) in [
                                    ("colour by", &mut w.color_by),
                                    ("heading", &mut w.heading),
                                    ("lap counter", &mut w.lap),
                                    ("lap timer", &mut w.lap_timer),
                                ] {
                                    ui.label(label);
                                    pick(ui, label, slot);
                                    ui.end_row();
                                }
                            }
                        }
                        Kind::Laps => {
                            for (label, slot) in [
                                ("lat", &mut w.lat),
                                ("lon", &mut w.lon),
                                ("lap counter", &mut w.lap),
                                ("lap timer", &mut w.lap_timer),
                            ] {
                                ui.label(label);
                                pick(ui, label, slot);
                                ui.end_row();
                            }
                            ui.label(tr("Channels"));
                            ui.vertical(|ui| {
                                let mut text = w.channels.join(", ");
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut text)
                                            .desired_width(260.0)
                                            .hint_text("chassis.speed, engine.throttle"),
                                    )
                                    .changed()
                                {
                                    w.channels = text.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                                }
                                let mut add = None;
                                pick(ui, "add-lap-ch", &mut add);
                                if let Some(c) = add.filter(|c| !w.channels.contains(c)) {
                                    w.channels.push(c);
                                }
                            });
                            ui.end_row();
                        }
                        Kind::Text => {
                            ui.label("text");
                            let mut t = w.text.clone().unwrap_or_default();
                            if ui.text_edit_singleline(&mut t).changed() {
                                w.text = Some(t);
                            }
                            ui.end_row();
                        }
                        Kind::Camera => {
                            ui.label("source");
                            let mut t = w.source.clone().unwrap_or_default();
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut t)
                                        .desired_width(260.0)
                                        .hint_text("frame.jpg or http://127.0.0.1:8080/stream"),
                                )
                                .changed()
                            {
                                w.source = Some(t.trim().to_string()).filter(|s| !s.is_empty());
                            }
                            ui.end_row();
                        }
                        Kind::Clock => {
                            ui.label("clocks");
                            ui.vertical(|ui| {
                                ui.label(RichText::new("none ticked: the console's own clocks").small().color(dash::pal().dim));
                                for kind in ops::ClockKind::ALL {
                                    let mut on = w.clocks.contains(&kind);
                                    if ui.checkbox(&mut on, kind.label()).on_hover_text(kind.about()).changed() {
                                        if on {
                                            w.clocks.push(kind);
                                        } else {
                                            w.clocks.retain(|k| *k != kind);
                                        }
                                    }
                                }
                            });
                            ui.end_row();
                        }
                        Kind::Horizon | Kind::Sky | Kind::Attitude => {
                            let names: &[&str] = match w.kind {
                                Kind::Sky => &["azimuth", "elevation"],
                                // Without a quaternion: Euler angles in degrees (or rad).
                                Kind::Attitude => &["roll", "pitch", "yaw"],
                                _ => &["roll", "pitch", "heading"],
                            };
                            let mut a = w.angles.clone().unwrap_or_default();
                            a.resize(names.len(), String::new());
                            for (n, label) in names.iter().enumerate() {
                                ui.label(*label);
                                let mut slot = Some(a[n].clone()).filter(|s| !s.is_empty());
                                pick(ui, label, &mut slot);
                                a[n] = slot.unwrap_or_default();
                                ui.end_row();
                            }
                            while a.last().is_some_and(|x| x.is_empty()) {
                                a.pop();
                            }
                            w.angles = (!a.is_empty()).then_some(a);
                        }
                        // A schematic's symbols are placed in the layout file. A system diagram is edited on the diagram.
                        Kind::Alarms | Kind::Log | Kind::Schematic | Kind::System | Kind::Status => {}
                    }
                    if w.kind == Kind::Map {
                        ui.label("imagery folder");
                        let mut t = w.tiles.clone().unwrap_or_default();
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut t)
                                    .desired_width(220.0)
                                    .hint_text("tiles (made by scripts/fetch-tiles.py)"),
                            )
                            .changed()
                        {
                            w.tiles = Some(t.trim().to_string()).filter(|s| !s.is_empty());
                        }
                        ui.end_row();
                        ui.label("radius, m");
                        ui.horizontal(|ui| {
                            let mut on = w.radius_m.is_some();
                            ui.checkbox(&mut on, "");
                            let mut v = w.radius_m.unwrap_or(2000.0);
                            ui.add_enabled(on, egui::DragValue::new(&mut v).range(10.0..=2_000_000.0).speed(10.0));
                            w.radius_m = on.then_some(v);
                        });
                        ui.end_row();
                    }
                    if matches!(w.kind, Kind::Plot | Kind::Timeline) {
                        ui.label("time axis from T-0, s");
                        ui.horizontal(|ui| {
                            let mut on = w.x_range.is_some();
                            ui.checkbox(&mut on, "fixed");
                            let mut r = w.x_range.unwrap_or([-30.0, 120.0]);
                            ui.add_enabled(on, egui::DragValue::new(&mut r[0]).speed(1.0));
                            ui.label("to");
                            ui.add_enabled(on, egui::DragValue::new(&mut r[1]).speed(1.0));
                            w.x_range = (on && r[1] > r[0]).then_some(r);
                        });
                        ui.end_row();
                    }
                    if w.kind == Kind::Plot {
                        ui.label("log value axis");
                        ui.checkbox(&mut w.log, "");
                        ui.end_row();
                    }
                    if w.kind == Kind::Plot {
                        ui.label("values beside plot");
                        ui.checkbox(&mut w.values, "");
                        ui.end_row();
                    }
                    if matches!(w.kind, Kind::Attitude | Kind::Globe | Kind::Horizon) {
                        let mut q = w.quat.clone().unwrap_or_default();
                        for (n, label) in ["quat w", "quat x", "quat y", "quat z"].into_iter().enumerate() {
                            ui.label(label);
                            let mut slot = Some(q[n].clone()).filter(|s| !s.is_empty());
                            pick(ui, label, &mut slot);
                            q[n] = slot.unwrap_or_default();
                            ui.end_row();
                        }
                        w.quat = Some(q).filter(|q| q.iter().all(|s| !s.is_empty()));
                    }
                    if w.kind == Kind::Attitude {
                        ui.label(tr("3-D model file"));
                        ui.horizontal(|ui| {
                            let mut t = w.model.clone().unwrap_or_default();
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut t)
                                        .desired_width(220.0)
                                        .hint_text("rocket, satellite, axes, none, or /path/model.stl"),
                                )
                                .changed()
                            {
                                w.model = Some(t.trim().to_string()).filter(|s| !s.is_empty());
                            }
                            if ui.small_button("reload").clicked() {
                                reload = w.model.clone();
                            }
                        });
                        ui.end_row();
                    }
                    if matches!(w.kind, Kind::Value | Kind::Stat | Kind::Bar | Kind::Gauge) {
                        ui.label(tr("Unit"));
                        let mut t = w.unit.clone().unwrap_or_default();
                        if ui
                            .add(egui::TextEdit::singleline(&mut t).desired_width(80.0).hint_text("ft, psi, degF"))
                            .changed()
                        {
                            w.unit = Some(t.trim().to_string()).filter(|s| !s.is_empty());
                        }
                        // A display unit only means something if the channel's own unit can be
                        // converted to it. Say so here, where it was typed.
                        if let Some(to) = &w.unit {
                            let from = w
                                .channel
                                .as_ref()
                                .and_then(|c| units.iter().find(|u| &u.0 == c))
                                .map(|u| u.1.as_str())
                                .unwrap_or("");
                            if downrange_core::units::compatible(from, to) != Some(true) {
                                let why = if from.is_empty() {
                                    format!("this channel has no unit, so it can't be shown in {to}")
                                } else {
                                    format!("can't convert {from} to {to}; the value is shown in {from}")
                                };
                                ui.colored_label(dash::pal().warn, why);
                            }
                        }
                        ui.end_row();
                    }
                    if matches!(w.kind, Kind::Bar | Kind::Gauge | Kind::Plot) {
                        for (label, slot) in [("min", &mut w.min), ("max", &mut w.max)] {
                            ui.label(label);
                            ui.horizontal(|ui| {
                                let mut on = slot.is_some();
                                ui.checkbox(&mut on, "");
                                let mut v = slot.unwrap_or(0.0);
                                ui.add_enabled(on, egui::DragValue::new(&mut v).speed(0.1));
                                *slot = on.then_some(v).filter(|v| v.is_finite());
                            });
                            ui.end_row();
                        }
                    }
                    if matches!(
                        w.kind,
                        Kind::Plot | Kind::Stat | Kind::Timeline | Kind::Map | Kind::Trajectory | Kind::Globe
                    ) {
                        ui.label("window, s");
                        ui.horizontal(|ui| {
                            let mut on = w.window_s.is_some();
                            ui.checkbox(&mut on, "");
                            let mut v = w.window_s.unwrap_or(60.0);
                            ui.add_enabled(on, egui::DragValue::new(&mut v).range(1.0..=86400.0));
                            w.window_s = on.then_some(v);
                        });
                        ui.end_row();
                    }
                    ui.label(tr("Columns"));
                    ui.add(egui::DragValue::new(&mut w.span[0]).range(1..=12));
                    ui.end_row();
                    ui.label(tr("Rows"));
                    ui.add(egui::DragValue::new(&mut w.span[1]).range(1..=layout::MAX_ROWS));
                    ui.end_row();
                    ui.label(tr("When space runs out"));
                    ui.horizontal(|ui| {
                        let now = w.keep();
                        for (p, name, tip) in [
                            (1u8, "keep", "Stays on screen as long as anything does"),
                            (2, "normal", "Left out after the priority 3 widgets"),
                            (3, "leave out first", "The first to go when the window is too small"),
                        ] {
                            if ui.selectable_label(now == p, name).on_hover_text(tip).clicked() {
                                w.priority = Some(p);
                            }
                        }
                    });
                    ui.end_row();
                });
                if w.kind == Kind::Attitude {
                    dash::partedit::editor(ui, w, channels);
                }
            });
        if let Some(path) = reload {
            self.dash.reload_model(&path);
        }
        if !open {
            self.editing = None;
        }
    }
}

/// The limits file for what is typed in the limits window. Refuses text that isn't a number
/// and bands that are out of order, naming the channel.
fn limits_toml(channels: &[downrange_core::schema::ChannelInfo], boxes: &[[String; 4]]) -> Result<String, String> {
    let mut out = String::from("# Limits set in the Downrange limits window. They replace the mission file's for these channels.\n# The daemon reads this with --limits. `downrange open` passes it when the file is here.\n");
    for (c, b) in channels.iter().zip(boxes) {
        let mut v = [None; 4];
        for (k, text) in b.iter().enumerate() {
            let t = text.trim();
            if !t.is_empty() {
                v[k] = Some(
                    t.parse::<f64>()
                        .ok()
                        .filter(|x| x.is_finite())
                        .ok_or(format!("{}: '{t}' is not a number", c.name))?,
                );
            }
        }
        // A channel with no limit yet starts from one sample of persistence, the mission file's default.
        let before = c.limit.unwrap_or(downrange_core::limits::LimitSpec {
            persist: 1,
            ..Default::default()
        });
        let spec = downrange_core::limits::LimitSpec {
            alarm_low: v[0],
            warn_low: v[1],
            warn_high: v[2],
            alarm_high: v[3],
            ..before
        };
        if (spec.alarm_low, spec.warn_low, spec.warn_high, spec.alarm_high)
            == (before.alarm_low, before.warn_low, before.warn_high, before.alarm_high)
        {
            continue;
        }
        // Every box empty means: take this channel's limit away.
        if v.iter().any(|x| x.is_some()) {
            spec.validate(&c.name)?;
        }
        out.push_str(&format!("\n[limits.\"{}\"]\n", c.name));
        for (key, val) in [("alarm_low", v[0]), ("warn_low", v[1]), ("warn_high", v[2]), ("alarm_high", v[3])] {
            if let Some(x) = val {
                out.push_str(&format!("{key} = {x:?}\n"));
            }
        }
        if spec.persist != 1 {
            out.push_str(&format!("persist = {}\n", spec.persist));
        }
        if spec.hysteresis != 0.0 {
            out.push_str(&format!("hysteresis = {:?}\n", spec.hysteresis));
        }
    }
    Ok(out)
}

/// What the limits window holds, per channel, for this window's own drawing. Boxes that
/// don't parse are treated as empty, and an empty row keeps what the channel had; `limits_toml` has already refused those before a save.
fn limit_specs(channels: &[downrange_core::schema::ChannelInfo], boxes: &[[String; 4]]) -> Vec<Option<downrange_core::limits::LimitSpec>> {
    channels
        .iter()
        .zip(boxes)
        .map(|(c, b)| {
            let v: Vec<Option<f64>> = b.iter().map(|t| t.trim().parse::<f64>().ok()).collect();
            let before = c.limit.unwrap_or(downrange_core::limits::LimitSpec {
                persist: 1,
                ..Default::default()
            });
            if v.iter().any(|x| x.is_some()) {
                Some(downrange_core::limits::LimitSpec {
                    alarm_low: v[0],
                    warn_low: v[1],
                    warn_high: v[2],
                    alarm_high: v[3],
                    ..before
                })
            } else {
                c.limit
            }
        })
        .collect()
}

/// Set by the replay controls, read by the header.
static REPLAY_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The dashboard context of vehicle `i`: its data, its run's plan and clocks, and the moment
/// its display is held at, if it is.
fn ctx_for<'a>(models: &'a [std::sync::MutexGuard<'_, Model>], ops: &'a [dash::OpsCtx], holds: &[Option<i64>], i: usize) -> Option<dash::Ctx<'a>> {
    let mm: &Model = models.get(i)?;
    let h = mm.hello.as_ref()?;
    let mut cx = dash::Ctx::new(mm, h, i + 1);
    cx.ops = ops.get(i);
    if let Some(t) = holds.get(i).copied().flatten() {
        cx.now_us = t;
        cx.held = true;
    }
    Some(cx)
}

/// A page tab's text: its name, after a dot in the colour of the worst limit level on the page
/// when anything there is out of limits, as space operations displays roll status up.
fn tab_text(name: &str, level: u8) -> egui::WidgetText {
    if level == 0 {
        return name.into();
    }
    let p = dash::pal();
    let colour = if level >= 2 { p.bad } else { p.warn };
    let mut job = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Button.resolve(&egui::Style::default());
    job.append("\u{25CF} ", 0.0, egui::TextFormat::simple(font.clone(), colour));
    job.append(name, 0.0, egui::TextFormat::simple(font, p.text));
    job.into()
}

fn mono(s: impl Into<String>) -> RichText {
    RichText::new(s).monospace()
}

fn top_bar(ui: &mut egui::Ui, m: &Model, addr: &str, brand: &str, logo: Option<&egui::TextureHandle>) {
    // Wraps onto a second line in a narrow window rather than running off the edge.
    ui.horizontal_wrapped(|ui| {
        if let Some(logo) = logo {
            // Fitted to the bar's height, whatever the file's size.
            let size = logo.size_vec2();
            let h = 22.0;
            ui.add(egui::Image::new((logo.id(), egui::vec2(size.x / size.y.max(1.0) * h, h))));
        }
        ui.label(RichText::new(brand).strong().size(15.0));
        ui.separator();
        let parts = view::connection(&m.conn, m.hello.as_ref(), addr);
        for p in &parts {
            status(ui, p);
        }
        if matches!(m.conn, downrange_ui::link::Conn::Connected) {
            ui.separator();
            // A paused replay sends nothing on purpose. Say that, not "no telemetry".
            if REPLAY_PAUSED.load(std::sync::atomic::Ordering::Relaxed) && m.hello.as_ref().is_some_and(|h| h.source == "replay") {
                status(
                    ui,
                    &view::Status {
                        text: "REPLAY PAUSED".into(),
                        level: view::Level::Warn,
                    },
                );
            } else if m.hello.as_ref().is_some_and(|h| h.source == "replay") && m.health.rx_frames > 0 && m.health.rx_age_ms > 1000 {
                // A file read to its end, or to a gap in it, is not a lost link.
                status(
                    ui,
                    &view::Status {
                        text: format!("nothing new from the file for {:.0} s", m.health.rx_age_ms as f64 / 1000.0),
                        level: view::Level::Normal,
                    },
                );
            } else {
                status(ui, &view::telemetry(&m.health));
            }
            ui.separator();
            ui.label(RichText::new("vehicle clock").color(dash::pal().dim));
            ui.label(mono(format!("{:.1} s", m.health.t_vehicle_us as f64 * 1e-6)));
            if let Some(p) = view::phase(&m.transitions) {
                ui.separator();
                ui.label(RichText::new(format!("phase: {}", p.to_uppercase())).strong());
            }
            let open = m
                .events
                .iter()
                .filter(|e| view::event_state(e, m.health.t_vehicle_us as i64).level == Level::Bad)
                .count();
            if open > 0 {
                ui.separator();
                ui.label(RichText::new(format!("{open} OPEN ANOMALY")).color(dash::pal().bad).strong());
            }
            if let Some(c) = view::clock(&m.health) {
                ui.separator();
                status(ui, &c);
            }
            if let Some(t) = view::time_source(&m.health) {
                ui.separator();
                status(ui, &t);
            }
        }
    });
}

fn health_cell(ui: &mut egui::Ui, label: &str, value: String, color: Option<Color32>) {
    ui.label(RichText::new(label).color(dash::pal().dim));
    let t = mono(value);
    ui.label(match color {
        Some(c) => t.color(c),
        None => t,
    });
}

fn flag(n: u64, bad: Color32) -> Option<Color32> {
    (n > 0).then_some(bad)
}

fn health_panel(ui: &mut egui::Ui, h: &Health, skipped: u64) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("recorder").color(dash::pal().dim));
        status(ui, &view::recorder(h));
    });
    egui::Grid::new("health").num_columns(12).spacing([14.0, 2.0]).show(ui, |ui| {
        health_cell(ui, "received", h.rx_frames.to_string(), None);
        health_cell(ui, "decoded", h.decoded_frames.to_string(), None);
        health_cell(ui, "samples", h.samples.to_string(), None);
        health_cell(ui, "lost upstream", h.seq_lost.to_string(), flag(h.seq_lost, dash::pal().warn));
        health_cell(ui, "crc errors", h.crc_errors.to_string(), flag(h.crc_errors, dash::pal().warn));
        let bad = h.wire_errors + h.decode_errors + h.rx_oversize;
        health_cell(ui, "bad frames", bad.to_string(), flag(bad, dash::pal().warn));
        ui.end_row();
        health_cell(ui, "recorded", format!("{} ({:.1} MB)", h.rec_frames, h.rec_bytes as f64 / 1e6), None);
        health_cell(
            ui,
            "dropped in daemon",
            format!("rec {} dec {}", h.rec_dropped, h.dec_dropped),
            flag(h.rec_dropped + h.dec_dropped, dash::pal().bad),
        );
        let q_warn = (h.rec_queue.max(h.dec_queue) * 2 > h.queue_capacity) as u64;
        health_cell(
            ui,
            "queues",
            format!("rec {} dec {} / {}", h.rec_queue, h.dec_queue, h.queue_capacity),
            flag(q_warn, dash::pal().warn),
        );
        health_cell(
            ui,
            "rx to stored",
            format!(
                "p50 {:.0} us  p99 {:.0} us  max {:.1} ms",
                h.lat_p50_ns as f64 / 1e3,
                h.lat_p99_ns as f64 / 1e3,
                h.lat_max_ns as f64 / 1e6
            ),
            None,
        );
        health_cell(
            ui,
            "late / missed by UI",
            format!("{} / {}", h.late_samples, skipped),
            flag(skipped, dash::pal().warn),
        );
        health_cell(
            ui,
            "store memory",
            format!("{:.1} of {:.0} MB", h.store_bytes as f64 / 1e6, h.store_bytes_max as f64 / 1e6),
            None,
        );
        if h.cam_frames + h.cam_dropped > 0 {
            health_cell(
                ui,
                "camera frames",
                format!("{} kept, {} dropped", h.cam_frames, h.cam_dropped),
                flag(h.cam_dropped, dash::pal().warn),
            );
        }
        ui.end_row();
    });
}

fn channel_list(ui: &mut egui::Ui, m: &Model, selected: &mut [bool], selected_est: &mut [bool], filter: &mut String) {
    ui.horizontal(|ui| {
        ui.label("filter");
        ui.text_edit_singleline(filter);
    });
    ui.add_space(4.0);
    let Some(hello) = &m.hello else { return };
    let now_us = m.health.t_vehicle_us as i64;
    let needle = filter.to_lowercase();
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.label(RichText::new("MEASURED").color(dash::pal().dim).small());
        egui::Grid::new("channels")
            .num_columns(4)
            .striped(true)
            .spacing([10.0, 2.0])
            .show(ui, |ui| {
                for (i, ch) in hello.channels.iter().enumerate() {
                    if !needle.is_empty() && !ch.name.to_lowercase().contains(&needle) {
                        continue;
                    }
                    ui.checkbox(&mut selected[i], "");
                    match &ch.sensor {
                        None => {
                            ui.label(&ch.name);
                        }
                        Some(sr) => {
                            // Live: judged against today. A replay is judged when it is recorded
                            // (downranged calibration, the report), so it gets no mark here.
                            let live = hello.source != "replay";
                            let status = sr.status(today_day());
                            let mut tip = format!(
                                "{}\ncalibrated {} by {}{}\ndue {}\nconversion {}",
                                sr.label(),
                                if sr.def.calibrated.is_empty() { "?" } else { &sr.def.calibrated },
                                if sr.def.by.is_empty() { "?" } else { &sr.def.by },
                                if sr.def.certificate.is_empty() {
                                    String::new()
                                } else {
                                    format!(", certificate {}", sr.def.certificate)
                                },
                                if sr.due_date.is_empty() { "?" } else { &sr.due_date },
                                sr.conversion
                            );
                            if live {
                                tip.push_str(&format!("\ntoday: {}", status.words()));
                            }
                            ui.horizontal(|ui| {
                                ui.label(&ch.name).on_hover_text(&tip);
                                if live && status.is_problem() {
                                    ui.label(RichText::new("CAL").small().strong().color(dash::pal().warn))
                                        .on_hover_text(format!("calibration {}", status.words()));
                                }
                            });
                        }
                    }
                    match m.rings[i].latest() {
                        Some((t, v, q)) => {
                            let level = view::value_level(v, q, now_us - t);
                            let shown = format!("{:>12}", view::number(v, hello.channels[i].decimals));
                            ui.label(mono(shown).color(color(level))).on_hover_text(format!(
                                "measured. vehicle time {:.3} s, {:.1} s behind newest. quality: {}",
                                t as f64 * 1e-6,
                                (now_us - t) as f64 * 1e-6,
                                view::quality_text(q)
                            ));
                        }
                        None => {
                            ui.label(mono(format!("{:>12}", "no data")).color(dash::pal().dim));
                        }
                    }
                    ui.label(RichText::new(view::unit(&ch.unit)).color(dash::pal().dim));
                    ui.end_row();
                }
            });
        if !hello.estimated.is_empty() {
            ui.add_space(8.0);
            ui.label(
                RichText::new("ESTIMATED AND MONITOR SERIES (computed, not measured)")
                    .color(dash::pal().dim)
                    .small(),
            );
            egui::Grid::new("estimated")
                .num_columns(4)
                .striped(true)
                .spacing([10.0, 2.0])
                .show(ui, |ui| {
                    for (i, s) in hello.estimated.iter().enumerate() {
                        if !needle.is_empty() && !s.name.to_lowercase().contains(&needle) {
                            continue;
                        }
                        ui.checkbox(&mut selected_est[i], "");
                        ui.label(RichText::new(&s.name).italics());
                        match m.est_rings[i].latest() {
                            Some((t, v, _)) => {
                                let level = if now_us - t > view::STALE_US { Level::Dim } else { Level::Normal };
                                ui.label(mono(view::format_value(v)).color(color(level)).italics()).on_hover_text(format!(
                                    "computed by {} at vehicle time {:.3} s",
                                    s.producer,
                                    t as f64 * 1e-6
                                ));
                            }
                            None => {
                                ui.label(mono(format!("{:>12}", "no data")).color(dash::pal().dim));
                            }
                        }
                        ui.label(RichText::new(&s.unit).color(dash::pal().dim));
                        ui.end_row();
                    }
                });
        }
    });
}

fn analysis_panel(ui: &mut egui::Ui, m: &Model, open_event: &mut Option<u64>) {
    let Some(hello) = &m.hello else { return };
    let now_us = m.health.t_vehicle_us as i64;
    let info = hello.analysis.as_ref();
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.label(RichText::new("ANALYSIS").color(dash::pal().dim).small());
        status(ui, &view::analysis(&m.health, info.map(|i| i.module.as_str())));
        let Some(info) = info else { return };
        ui.add_space(6.0);

        ui.label(RichText::new("ESTIMATED STATE").color(dash::pal().dim).small());
        let est = |name: &str| hello.estimated.iter().position(|s| s.name == name).and_then(|i| m.est_rings[i].latest());
        egui::Grid::new("state").num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
            for (label, value, sigma, unit) in [
                ("altitude", "est.alt", "est.alt_sigma", "m"),
                ("vertical velocity", "est.vel", "est.vel_sigma", "m/s"),
            ] {
                ui.label(label);
                match (est(value), est(sigma)) {
                    (Some((t, v, _)), Some((_, s, _))) => {
                        let level = if now_us - t > view::STALE_US { Level::Dim } else { Level::Normal };
                        ui.label(mono(format!("{v:9.2} +/- {:.2} {unit}", 2.0 * s)).color(color(level)));
                    }
                    _ => {
                        ui.label(mono("no estimate").color(dash::pal().dim));
                    }
                }
                ui.end_row();
            }
        });
        ui.label(
            RichText::new("+/- is 2 sigma, as reported by the estimator")
                .color(dash::pal().dim)
                .small(),
        );
        ui.add_space(6.0);

        ui.label(RichText::new("PREDICTED").color(PREDICTED).small());
        let pv = view::prediction(m.predictions.last(), now_us);
        ui.label(mono(&pv.headline).color(if pv.current { PREDICTED } else { dash::pal().dim }));
        status(ui, &pv.status);
        ui.label(RichText::new(&pv.detail).color(dash::pal().dim).small());
        ui.add_space(6.0);

        ui.label(
            RichText::new(format!("MONITOR EVENTS ({})", m.events.len()))
                .color(dash::pal().dim)
                .small(),
        );
        if m.events.is_empty() {
            ui.label(RichText::new("none").color(dash::pal().dim));
        }
        for e in m.events.iter().rev() {
            let st = view::event_state(e, now_us);
            let open = *open_event == Some(e.id);
            ui.horizontal(|ui| {
                if ui.selectable_label(open, if open { "v" } else { ">" }).clicked() {
                    *open_event = if open { None } else { Some(e.id) };
                }
                status(ui, &st);
            });
            ui.label(&e.summary);
            if open {
                ui.label(RichText::new("Evidence").color(dash::pal().dim).small());
                for line in view::event_evidence(e) {
                    ui.label(mono(line).small());
                }
                ui.label(
                    RichText::new("Possible explanations. Not ranked. The data cannot tell them apart.")
                        .color(dash::pal().warn)
                        .small(),
                );
                for c in &e.candidates {
                    ui.label(RichText::new(format!("- {}", c.hypothesis)).small());
                    ui.label(RichText::new(format!("    check: {}", c.check)).color(dash::pal().dim).small());
                }
            }
            ui.separator();
        }

        ui.add_space(6.0);
        ui.collapsing("What this module assumes", |ui| {
            for a in &info.assumptions {
                ui.label(RichText::new(format!("- {a}")).small());
            }
            ui.label(
                RichText::new(format!("components: {}", info.components.join(", ")))
                    .color(dash::pal().dim)
                    .small(),
            );
        });
        ui.collapsing("Phase history", |ui| {
            for t in m.transitions.iter().rev().take(12) {
                ui.label(mono(format!("T+ {:8.2}  {} -> {}", t.t_us as f64 * 1e-6, t.from, t.to)).small());
                ui.label(RichText::new(format!("    {}", t.evidence)).color(dash::pal().dim).small());
            }
        });
    });
}

#[derive(Clone, Copy)]
enum Item {
    Measured(usize),
    Estimated(usize),
}

fn gap_threshold(ring: &ChannelRing, t0_us: i64, t1_us: i64) -> i64 {
    // Break the line where the spacing exceeds 5x the typical spacing in view.
    let (a, b) = (ring.lower_bound(t0_us), ring.lower_bound(t1_us.saturating_add(1)));
    let n = b - a;
    match (ring.get(a), ring.get(b.wrapping_sub(1))) {
        (Some(first), Some(last)) if n > 2 => (((last.0 - first.0) / (n as i64 - 1)) * 5).max(50_000),
        _ => i64::MAX,
    }
}

impl Session {
    fn plots(&mut self, ui: &mut egui::Ui, m: &Model, analyze: bool) {
        ui.horizontal(|ui| {
            for (i, (_, label)) in WINDOWS.iter().enumerate() {
                if ui.selectable_label(self.window == i && !self.paused, *label).clicked() {
                    self.window = i;
                    self.paused = false;
                }
            }
            ui.separator();
            if ui
                .selectable_label(self.paused, if self.paused { "HELD (Space)" } else { "hold (Space)" })
                .clicked()
            {
                self.toggle_hold(m.health.t_vehicle_us as i64);
            }
            if self.paused {
                let how = if analyze {
                    " Drag to pan, scroll to zoom."
                } else {
                    " Switch to analyze to pan and zoom."
                };
                ui.label(RichText::new(format!("held; data is still being received and recorded.{how}")).color(dash::pal().warn));
            }
            ui.separator();
            ui.label(RichText::new("solid colour: measured").color(TRACE[0]).small());
            ui.label(RichText::new("white: estimated, with 2-sigma band").color(dash::pal().estimated).small());
            ui.label(RichText::new("blue dashed: predicted").color(PREDICTED).small());
            ui.label(
                RichText::new("amber/red lines: monitor event onset/detection")
                    .color(dash::pal().warn)
                    .small(),
            );
        });
        let Some(hello) = &m.hello else {
            ui.label("Waiting for the daemon.");
            return;
        };
        let mut chosen: Vec<Item> = self
            .selected
            .iter()
            .enumerate()
            .filter(|(_, s)| **s)
            .map(|(i, _)| Item::Measured(i))
            .collect();
        chosen.extend(self.selected_est.iter().enumerate().filter(|(_, s)| **s).map(|(i, _)| Item::Estimated(i)));
        if chosen.is_empty() {
            ui.label("Tick a channel on the left to plot it.");
            return;
        }
        if chosen.len() > MAX_PLOTS {
            ui.label(RichText::new(format!("Showing the first {MAX_PLOTS} selected series.")).color(dash::pal().warn));
            chosen.truncate(MAX_PLOTS);
        }
        let now_us = m.health.t_vehicle_us as i64;
        if !self.paused {
            let t1 = now_us as f64 * 1e-6;
            self.view = (t1 - WINDOWS[self.window].0, t1);
        }
        let (t0, t1) = self.view;
        let (t0_us, t1_us) = ((t0 * 1e6) as i64, (t1 * 1e6) as i64);
        let columns = ui.available_width().max(100.0) as usize;
        let height = ((ui.available_height() - 8.0) / chosen.len() as f32 - 22.0).max(80.0);
        let group = egui::Id::unique("downrange-time-axis");
        let mut new_view = self.view;
        let pred = view::prediction(m.predictions.last(), now_us);
        let pred_rec = m.predictions.last().filter(|_| pred.current);
        for (k, item) in chosen.iter().enumerate() {
            let (name, unit, ring, trace, overlay) = match *item {
                Item::Measured(i) => {
                    let ch = &hello.channels[i];
                    (
                        ch.name.clone(),
                        ch.unit.clone(),
                        &m.rings[i],
                        TRACE[k % TRACE.len()],
                        view::overlay_for(hello, &ch.name),
                    )
                }
                Item::Estimated(i) => {
                    let s = &hello.estimated[i];
                    (
                        format!("{} (computed)", s.name),
                        s.unit.clone(),
                        &m.est_rings[i],
                        dash::pal().estimated,
                        None,
                    )
                }
            };
            let d = decimate::minmax(ring, t0_us, t1_us, columns, gap_threshold(ring, t0_us, t1_us));
            let unit_text = if unit.is_empty() {
                String::new()
            } else {
                format!(" ({})", view::unit(&unit))
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{name}{unit_text}")).color(trace));
                let mut note = format!("{} samples in view, drawn as {} points", d.samples_in, d.points_out());
                if d.points_out() < d.samples_in {
                    note.push_str(" (min/max per pixel column)");
                }
                ui.label(RichText::new(note).color(dash::pal().dim).small());
                if d.gaps > 0 {
                    ui.label(RichText::new(format!("{} gap(s) in view", d.gaps)).color(dash::pal().warn).small());
                }
                if d.non_finite > 0 {
                    ui.label(RichText::new(format!("{} non-finite", d.non_finite)).color(dash::pal().bad).small());
                }
                if overlay.is_some() {
                    ui.label(RichText::new("+ estimate").color(dash::pal().estimated).small());
                }
            });
            // Estimate and its 2-sigma band, for measured channels that have one.
            let mut est_lines: Vec<(Vec<Vec<[f64; 2]>>, f32)> = Vec::new();
            if let Some((e, sigma)) = overlay {
                let er = &m.est_rings[e];
                let est = decimate::minmax(er, t0_us, t1_us, columns, i64::MAX);
                if let Some(sr) = sigma.map(|s| &m.est_rings[s]) {
                    // Band edges at the decimated estimate points, using the sigma at the same time.
                    for sign in [2.0, -2.0] {
                        let band: Vec<Vec<[f64; 2]>> = est
                            .segments
                            .iter()
                            .map(|seg| {
                                seg.iter()
                                    .filter_map(|p| {
                                        let i = sr.lower_bound((p[0] * 1e6) as i64);
                                        sr.get(i.min(sr.head().saturating_sub(1))).map(|s| [p[0], p[1] + sign * s.1])
                                    })
                                    .collect()
                            })
                            .collect();
                        est_lines.push((band, 0.6));
                    }
                }
                est_lines.push((est.segments, 1.0));
            }
            let paused = self.paused;
            let movable = paused && analyze;
            let is_estimated = matches!(item, Item::Estimated(_));
            let draw_prediction = pred_rec.filter(|p| overlay.is_some() && p.unit == unit);
            let resp = Plot::new(("plot", k, is_estimated))
                .height(height)
                .allow_drag([movable, false])
                .allow_zoom([movable, false])
                .allow_scroll([movable, false])
                .allow_boxed_zoom(false)
                .allow_double_click_reset(false)
                .link_axis(group, [true, false])
                .link_cursor(group, [true, false])
                .auto_bounds([false, true])
                .y_axis_min_width(64.0)
                .show(ui, |pui| {
                    // Always the view chosen here, held or not, so a hold stays exactly where it
                    // was and the plots never jump back to bounds remembered from another frame.
                    pui.set_plot_bounds_x(t0..=t1);
                    for seg in d.segments {
                        pui.line(
                            Line::new(name.clone(), seg)
                                .color(trace)
                                .width(if is_estimated { 1.0 } else { dash::line_width() }),
                        );
                    }
                    for (segs, width) in est_lines {
                        for seg in segs {
                            pui.line(
                                Line::new("estimate", seg)
                                    .color(dash::pal().estimated.gamma_multiply(if width < 1.0 { 0.45 } else { 0.9 }))
                                    .width(width),
                            );
                        }
                    }
                    if let Some(p) = draw_prediction {
                        pui.hline(
                            HLine::new("predicted", p.value)
                                .color(PREDICTED)
                                .style(LineStyle::dashed_dense())
                                .width(1.4),
                        );
                        for sign in [2.0, -2.0] {
                            pui.hline(
                                HLine::new("predicted 2 sigma", p.value + sign * p.sigma)
                                    .color(PREDICTED.gamma_multiply(0.5))
                                    .style(LineStyle::dashed_loose()),
                            );
                        }
                        let t_event = (p.t_made_us as f64) * 1e-6 + p.eta_s;
                        pui.vline(
                            VLine::new("predicted time", t_event)
                                .color(PREDICTED.gamma_multiply(0.7))
                                .style(LineStyle::dashed_dense()),
                        );
                    }
                    for e in &m.events {
                        pui.vline(
                            VLine::new("event onset", e.t_onset_us as f64 * 1e-6)
                                .color(dash::pal().warn)
                                .style(LineStyle::dashed_loose()),
                        );
                        pui.vline(VLine::new("event detected", e.t_detect_us as f64 * 1e-6).color(dash::pal().bad));
                    }
                });
            // The bounds after this frame's drag or zoom, if any.
            if movable && k == 0 {
                let r = resp.transform.bounds().range_x();
                new_view = (*r.start(), *r.end());
            }
        }
        if self.paused && new_view.1 > new_view.0 {
            self.view = new_view;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // In a browser tab the daemon runs in the tab: lines from the serial port go in, then
        // it is moved to now and what it sends is read, a frame at a time.
        #[cfg(target_arch = "wasm32")]
        for s in &self.sessions {
            let lines = web::serial::lines();
            if !lines.is_empty() {
                s.link.local(|f| lines.into_iter().for_each(|l| f.line(l)));
            }
            let chunks = web::serial::chunks();
            if !chunks.is_empty() {
                s.link.local(|f| chunks.into_iter().for_each(|c| f.bytes(c)));
            }
            s.link.pump();
        }
        // Limits saved in the limits window: show them in this window's own bars and bands now.
        if let Some(specs) = self.limit_pending.take() {
            if let Some(session) = self.sessions.get(self.active) {
                if let Some(h) = session.link.model.lock().unwrap().hello.as_mut() {
                    for (c, spec) in h.channels.iter_mut().zip(specs) {
                        c.limit = spec;
                    }
                }
            }
            self.limit_edit.clear();
        }
        let ctx = ui.ctx().clone();
        // Lock every vehicle's model for the frame. The link threads wait a few milliseconds at most.
        let arcs: Vec<_> = self.sessions.iter().map(|s| s.link.model.clone()).collect();
        let models: Vec<std::sync::MutexGuard<'_, Model>> = arcs.iter().map(|a| a.lock().unwrap()).collect();
        self.active = self.active.min(self.sessions.len() - 1);
        for (i, m) in models.iter().enumerate() {
            if m.generation != self.sessions[i].generation {
                let note = self.sessions[i].reset_for(m, self.file_pages.as_ref(), self.start_page.as_deref());
                if i == self.active && note.is_some() {
                    self.note = note;
                }
            }
        }
        // Windows the layout file asked for, once the pages they name exist.
        if !self.start_windows.is_empty() && models.iter().all(|m| m.hello.is_some()) {
            for def in std::mem::take(&mut self.start_windows) {
                let session = def
                    .vehicle
                    .as_deref()
                    .and_then(|v| match v.trim().parse::<usize>() {
                        Ok(n) => n.checked_sub(1).filter(|n| *n < models.len()),
                        Err(_) => models
                            .iter()
                            .position(|m| m.hello.as_ref().is_some_and(|h| h.mission.eq_ignore_ascii_case(v.trim()))),
                    })
                    .unwrap_or(0);
                match self.sessions[session].pages.iter().position(|p| p.name.eq_ignore_ascii_case(&def.page)) {
                    Some(page) if self.windows.len() < 8 => {
                        self.windows.push(Win {
                            id: self.next_win,
                            session,
                            page,
                            size: def.size,
                        });
                        self.next_win += 1;
                    }
                    _ => self.note = Some(format!("[[window]]: there is no page named '{}'", def.page)),
                }
            }
        }
        // The zoom keys change egui's zoom directly. Keep it inside the allowed range and remember it.
        // Not when embedded: then the zoom follows the frame's width.
        #[cfg(target_arch = "wasm32")]
        let fitted = self.fit_width.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        let fitted = false;
        // Zoom changed by the keyboard becomes the setting. A wall display's extra third is
        // not part of it.
        let wall = if self.wall { 1.35 } else { 1.0 };
        let zoom = ctx.zoom_factor() / wall;
        if (zoom - self.ui.scale).abs() > 1e-3 && !self.dirty && !fitted {
            self.ui.scale = zoom.clamp(0.6, 2.5);
            self.dirty = (zoom - self.ui.scale).abs() > 1e-3;
        }
        if self.dirty {
            self.apply_settings(&ctx);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(w) = self.fit_width {
            // The frame's width in CSS pixels, whatever the zoom is now.
            let px = ctx.content_rect().width() * ctx.zoom_factor();
            let z = (px / w).clamp(0.35, 1.0);
            if (ctx.zoom_factor() - z).abs() > 1e-3 {
                ctx.set_zoom_factor(z);
            }
        }
        self.dash.begin_frame();

        let typing = ctx.memory(|mem| mem.focused().is_some());
        if !typing {
            let pages = self.sessions[self.active].pages.len();
            ui.input(|i| {
                let s = &mut self.sessions[self.active];
                if i.key_pressed(egui::Key::Space) {
                    let now = models[self.active].health.t_vehicle_us as i64;
                    if self.transport.playing && s.paused {
                        self.transport.playing = false;
                    } else {
                        s.toggle_hold(now);
                    }
                }
                // Held: the arrow keys step through time, a second at a time, ten with Shift.
                if s.paused {
                    let step = if i.modifiers.shift { 10_000_000 } else { 1_000_000 };
                    let now = models[self.active].health.t_vehicle_us as i64;
                    if i.key_pressed(egui::Key::ArrowLeft) {
                        self.transport.playing = false;
                        s.hold_at(s.hold_us - step);
                    }
                    if i.key_pressed(egui::Key::ArrowRight) {
                        self.transport.playing = false;
                        if s.hold_us + step >= now {
                            s.paused = false;
                        } else {
                            s.hold_at(s.hold_us + step);
                        }
                    }
                }
                for (n, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5]
                    .into_iter()
                    .enumerate()
                {
                    if i.key_pressed(key) {
                        s.window = n;
                        s.paused = false;
                    }
                }
                if i.key_pressed(egui::Key::PageDown) {
                    s.page = (s.page + 1) % (pages + 1);
                }
                if i.key_pressed(egui::Key::PageUp) {
                    s.page = (s.page + pages) % (pages + 1);
                }
                if i.key_pressed(egui::Key::E) && s.page > 0 {
                    self.edit = !self.edit;
                    self.editing = None;
                }
                if i.key_pressed(egui::Key::V) {
                    self.show_view = !self.show_view;
                }
                if i.key_pressed(egui::Key::W) {
                    self.wall = !self.wall;
                    self.dirty = true;
                }
                if i.key_pressed(egui::Key::Escape) && self.wall {
                    self.wall = false;
                    self.dirty = true;
                }
                if i.key_pressed(egui::Key::Escape) {
                    self.edit = false;
                    self.editing = None;
                    self.dash.unpin();
                }
                if i.key_pressed(egui::Key::F11) {
                    self.fullscreen = !self.fullscreen;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                }
            });
        }

        // Move each vehicle's run along: T-0 and step starts from what the telemetry shows.
        let wall = web_time::Instant::now();
        for (i, s) in self.sessions.iter_mut().enumerate() {
            let Some(mm) = models.get(i) else { continue };
            let Some(h) = mm.hello.as_ref() else { continue };
            if s.plan_rev != self.plan_rev {
                s.plan = ops::Plan::new(self.time.clone(), self.sequence.clone());
                s.plan_rev = self.plan_rev;
            }
            let now = mm.health.t_vehicle_us as i64;
            if now != s.last_now {
                s.last_now = now;
                s.last_data = Some(wall);
            }
            if s.run_started.is_none() && mm.rings.iter().any(|r| r.latest().is_some()) {
                s.run_started = Some(now);
            }
            let probe = dash::Ctx::new(mm, h, i + 1);
            s.plan.update(now, |n| probe.lookup(n));
            s.watch.update(&mm.health, LOG_CLOCK.elapsed().as_secs_f64());
            for k in 0..s.plan.steps.len() {
                if let Some(t) = s.plan.actual_start_us(k) {
                    if !s.steps_seen.contains(&(k, t)) {
                        s.steps_seen.push((k, t));
                        if s.steps_seen.len() > 4000 {
                            s.steps_seen.drain(..1000);
                        }
                    }
                }
            }
        }
        // A display being played back moves on by this frame's share of time.
        {
            let s = &mut self.sessions[self.active];
            let now = models[self.active].health.t_vehicle_us as i64;
            match self.transport.advance(s.paused.then_some(s.hold_us), now) {
                Some(playback::Act::Live) => s.paused = false,
                Some(playback::Act::HoldAt(t)) => s.hold_at(t),
                None => {}
            }
            if self.transport.playing {
                ctx.request_repaint();
            }
        }
        self.auto_tick(&models);
        let replay_held = REPLAY_PAUSED.load(std::sync::atomic::Ordering::Relaxed);
        // A snapshot finished on another thread: into the record, or say why not.
        let snap = self.snap_done.lock().unwrap().take();
        if let Some(r) = snap {
            let page = self.snap_pending.take().unwrap_or_default();
            let t_s = Some(models[self.active].health.t_vehicle_us as f64 / 1e6);
            match r {
                Ok(file) => self.asrun.log("snapshot", "", t_s, None, &format!("snapshot of {page}"), &file),
                Err(e) => self.asrun.error = format!("Snapshot not saved: {e}"),
            }
        }
        // Alarms the operator still has to see, and every page's worst state for the tabs and
        // the overview.
        for (k, s) in self.sessions.iter_mut().enumerate() {
            if let Some(m) = models.get(k) {
                s.alarms.update(&m.alarm_log, &m.alarms_active);
            }
        }
        self.dash.rollup = {
            let m = &models[self.active];
            match &m.hello {
                Some(h) => {
                    let names: Vec<&str> = h.channels.iter().map(|c| c.name.as_str()).collect();
                    let level: std::collections::HashMap<&str, u8> = m
                        .alarms_active
                        .iter()
                        .filter_map(|a| h.channels.get(a.channel as usize).map(|c| (c.name.as_str(), a.level)))
                        .collect();
                    let label = |n: &String| h.channels.iter().find(|c| &c.name == n).map_or_else(|| n.clone(), view::label);
                    self.sessions[self.active]
                        .pages
                        .iter()
                        .map(|p| {
                            let (worst, out) = layout::rollup(p, &names, |n| level.get(n).copied().unwrap_or(0));
                            let overview = p.widgets.iter().any(|w| w.kind == Kind::Status);
                            (p.name.clone(), worst, out.iter().map(label).collect(), overview)
                        })
                        .collect()
                }
                None => Vec::new(),
            }
        };
        let ops_ctx: Vec<dash::OpsCtx> = self
            .sessions
            .iter()
            .map(|s| dash::OpsCtx {
                plan: if s.paused { s.plan.as_of(s.hold_us) } else { s.plan.clone() },
                clocks: self.clocks.clone(),
                analyze: self.analyze,
                paused: s.paused || replay_held,
                run_started: s.run_started,
                last_data: s.last_data,
                log: run_log(s, &self.asrun.events),
            })
            .collect();
        let holds: Vec<Option<i64>> = self.sessions.iter().map(|s| s.paused.then_some(s.hold_us)).collect();

        let active = self.active;
        let m = &models[active];
        let addr = self.sessions[active].link.addr.clone();
        // Below these widths the side panels would leave no room for the plots.
        let width = ctx.content_rect().width();
        let page = self.sessions[active].page;
        if self.ui.top_bar {
            egui::Panel::top("top").show(ui, |ui| {
                ui.add_space(4.0);
                top_bar(ui, m, &addr, self.brand.display_name(), self.logo.as_ref());
                ui.add_space(4.0);
            });
        }
        // The clocks, the same on every page, in one fixed strip.
        if !self.clocks.is_empty() {
            if let Some(cx) = ctx_for(&models, &ops_ctx, &holds, active) {
                egui::Panel::top("clocks")
                    .frame(egui::Frame::new().fill(dash::pal().panel).inner_margin(egui::Margin::symmetric(6, 2)))
                    .show(ui, |ui| {
                        let h = 46.0 * self.ui.text_scale.max(0.8);
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
                        dash::clock_strip(ui.painter(), &cx, &self.clocks, rect, 20.0);
                    });
            }
        }
        if let Some(t) = holds.get(active).copied().flatten() {
            let p = dash::pal();
            let at = ops_ctx[active]
                .plan
                .met(t)
                .map(ops::fmt_met)
                .unwrap_or_else(|| format!("vehicle time {:.1} s", t as f64 / 1e6));
            egui::Panel::top("hold")
                .frame(egui::Frame::new().fill(p.warn).inner_margin(6.0))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let ink = Color32::from_rgb(12, 12, 14);
                        let head = if self.transport.playing {
                            format!("PLAYING BACK AT {}x: {at}", self.transport.speed)
                        } else {
                            format!("DISPLAY HELD AT {at}")
                        };
                        ui.label(RichText::new(head).size(17.0).strong().color(ink));
                        ui.label(
                            RichText::new(
                                "Telemetry is still being received and recorded. The limit band stays live. LIVE, below, to follow live data.",
                            )
                            .color(ink),
                        );
                    });
                });
        }
        if self.ui.health_bar && !self.wall {
            egui::Panel::bottom("health").show(ui, |ui| {
                ui.add_space(4.0);
                // Scrolls sideways in a narrow window: every counter stays reachable.
                egui::ScrollArea::horizontal().show(ui, |ui| health_panel(ui, &m.health, m.skipped));
                ui.add_space(4.0);
            });
        }
        // The playback bar: hold, play back, drag to any moment kept, back to live.
        if m.hello.is_some() && !self.wall {
            let p = dash::pal();
            let s = &self.sessions[active];
            let now = m.health.t_vehicle_us as i64;
            let start = m.rings.iter().filter_map(|r| r.get(r.first()).map(|x| x.0)).min().unwrap_or(now).min(now);
            let plan = &s.plan;
            let mut marks = Vec::new();
            if let Some(t0) = plan.t0_us(now) {
                marks.push(playback::Mark {
                    t_us: t0,
                    colour: p.accent,
                    name: "T-0".into(),
                });
            }
            for &(k, t) in &s.steps_seen {
                if let Some(st) = plan.steps.get(k) {
                    marks.push(playback::Mark {
                        t_us: t,
                        colour: p.text.gamma_multiply(0.7),
                        name: st.name.clone(),
                    });
                }
            }
            if let Some(h) = &m.hello {
                for a in m.alarm_log.iter().rev().take(300).filter(|a| a.to > a.from) {
                    let name = h.channels.get(a.channel as usize).map_or_else(|| "?".to_string(), view::label);
                    let (colour, word) = if a.to >= 2 { (p.bad, "alarm") } else { (p.warn, "warning") };
                    marks.push(playback::Mark {
                        t_us: a.t_us,
                        colour,
                        name: format!("{name} {word}"),
                    });
                }
            }
            let held = s.paused.then_some(s.hold_us);
            let when = |t: i64| plan.met(t).map(ops::fmt_met).unwrap_or_else(|| format!("{:.1} s", t as f64 / 1e6));
            let transport = &mut self.transport;
            let act = egui::Panel::bottom("playback")
                .show(ui, |ui| {
                    ui.add_space(3.0);
                    let a = playback::bar(ui, transport, start, now, held, &marks, &when);
                    ui.add_space(3.0);
                    a
                })
                .inner;
            match act {
                Some(playback::Act::Live) => self.sessions[active].paused = false,
                Some(playback::Act::HoldAt(t)) => self.sessions[active].hold_at(t.clamp(start, now)),
                None => {}
            }
        }
        // Out of limits: a band across the whole window, in the colour of the worst level. It
        // can't be scrolled away or covered by a page. Each alarm stays on it until someone
        // acknowledges it, even back in limits (ISA-18.2), and can be shelved for 15 minutes.
        {
            let now_s = dash::unix_now();
            let book = &self.sessions[active].alarms;
            let shown: Vec<downrange_ui::alarmbook::Entry> = book.shown(now_s).into_iter().cloned().collect();
            let (shelved, unacked) = (book.shelved(now_s), book.unacked(now_s));
            let mut acks: Vec<u16> = Vec::new();
            let mut shelve: Vec<u16> = Vec::new();
            let mut ack_all = false;
            if !shown.is_empty() || shelved > 0 {
                let p = dash::pal();
                let worst = shown.iter().map(|e| e.level).max().unwrap_or(0);
                let (fill, word, ink) = match worst {
                    2.. => (p.bad, "ALARM", Color32::from_rgb(12, 12, 14)),
                    1 => (p.warn, "WARNING", Color32::from_rgb(12, 12, 14)),
                    // Only alarms that have cleared but not been seen, or shelved ones: quiet.
                    _ if !shown.is_empty() => (p.panel, "CLEARED", p.text),
                    _ => (p.panel, "", p.dim),
                };
                let name = |ch: u16| {
                    m.hello
                        .as_ref()
                        .and_then(|h| h.channels.get(ch as usize))
                        .map(|c| (view::label(c), c.decimals, view::unit(&c.unit)))
                };
                let band_open = self.band_open;
                let mut toggle = false;
                egui::Panel::top("alarm-band")
                    .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(8, 6)))
                    .show(ui, |ui| {
                        // One line unless opened: as many alarms as fit, worst first, then how
                        // many more. Opened, every one, wrapping.
                        let mut body = |ui: &mut egui::Ui| {
                            if !word.is_empty() {
                                ui.label(RichText::new(word).size(22.0).strong().color(ink));
                            }
                            let mut drawn = 0;
                            for e in shown.iter() {
                                let (label, dec, unit) = name(e.channel).unwrap_or_else(|| ("?".into(), None, String::new()));
                                let live = m.alarms_active.iter().find(|a| a.channel == e.channel).map_or(e.value, |a| a.value);
                                let state = match (e.level, e.acked) {
                                    (0, _) => "back in limits".to_string(),
                                    (l, a) => format!("{}{}", if l >= 2 { "alarm" } else { "warn" }, if a { ", acknowledged" } else { "" }),
                                };
                                let colour = if e.level == 0 && worst > 0 { ink.gamma_multiply(0.75) } else { ink };
                                let text = format!("{label}  {} {unit}  ({state})", view::number(live, dec));
                                let font = egui::FontId::proportional(17.0);
                                let need = ui.painter().layout_no_wrap(text.clone(), font.clone(), colour).size().x + 240.0;
                                if !band_open && drawn > 0 && ui.available_width() < need + 150.0 {
                                    break;
                                }
                                ui.label(RichText::new(text).font(font).strong().color(colour));
                                if !e.acked
                                    && ui
                                        .small_button("Acknowledge")
                                        .on_hover_text("Seen it. It goes from this band once it is back in limits.")
                                        .clicked()
                                {
                                    acks.push(e.channel);
                                }
                                if ui
                                    .small_button("Shelve 15 min")
                                    .on_hover_text("Hide it from this band for 15 minutes. It is still recorded.")
                                    .clicked()
                                {
                                    shelve.push(e.channel);
                                }
                                ui.add_space(12.0);
                                drawn += 1;
                            }
                            if drawn < shown.len()
                                && ui
                                    .small_button(format!("{} more", shown.len() - drawn))
                                    .on_hover_text("Show every alarm")
                                    .clicked()
                            {
                                toggle = true;
                            }
                            if band_open && shown.len() > 1 && ui.small_button("one line").clicked() {
                                toggle = true;
                            }
                            if unacked > 1 && ui.small_button(format!("Acknowledge all {unacked}")).clicked() {
                                ack_all = true;
                            }
                            if shelved > 0 {
                                ui.label(RichText::new(format!("{shelved} shelved")).size(13.0).color(ink.gamma_multiply(0.8)));
                            }
                        };
                        if band_open {
                            ui.horizontal_wrapped(|ui| body(ui));
                        } else {
                            ui.horizontal(|ui| body(ui));
                        }
                    });
                if toggle {
                    self.band_open = !self.band_open;
                }
            }
            let label_of = |ch: u16| {
                m.hello
                    .as_ref()
                    .and_then(|h| h.channels.get(ch as usize))
                    .map_or_else(|| "?".to_string(), view::label)
            };
            let t_s = Some(m.health.t_vehicle_us as f64 / 1e6);
            let book = &mut self.sessions[active].alarms;
            if ack_all {
                book.ack_all(now_s);
                self.asrun.log("ack", "", t_s, None, "acknowledged every alarm shown", "");
            }
            for ch in acks {
                book.ack(ch);
                self.asrun.log("ack", "", t_s, None, &format!("acknowledged {}", label_of(ch)), "");
            }
            for ch in shelve {
                book.shelve(ch, now_s + 900.0);
                self.asrun
                    .log("ack", "", t_s, None, &format!("shelved {} for 15 minutes", label_of(ch)), "");
            }
        }
        let steps_left = (0..self.procedure.len()).any(|i| self.proc_done.get(i).is_none_or(|d| d.is_none()));
        if self.proc_choice.is_none() {
            // The full list takes 320 points beside the page. Below this width that would squeeze
            // the page, so the next step goes on one line at the bottom instead.
            self.show_proc = steps_left && ui.ctx().content_rect().width() >= PROC_PANEL_MIN_WIDTH;
        }
        if !self.show_proc && !self.wall && !self.procedure.is_empty() {
            let held_at = holds.get(active).copied().flatten();
            let now_us = m.health.t_vehicle_us as i64;
            let now = ops_ctx
                .get(active)
                .and_then(|o| o.plan.met(now_us))
                .map(ops::fmt_met)
                .unwrap_or_else(|| format!("T+{:.1} s", now_us as f64 / 1e6));
            self.proc_done.resize(self.procedure.len(), None);
            self.proc_auto.resize(self.procedure.len(), false);
            let count = self.procedure.len();
            let next = (0..count).find(|&i| self.proc_done[i].is_none());
            let mut tick = None;
            egui::Panel::bottom("procedure_line").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let p = dash::pal();
                    match next {
                        Some(i) => {
                            ui.label(RichText::new(format!("{} {} / {count}", tr("next step"), i + 1)).color(p.dim));
                            let text = &self.procedure[i].text;
                            ui.add(egui::Label::new(RichText::new(text).size(15.0).strong()).truncate());
                            if let Some(h) = m.hello.as_ref() {
                                let v = step_value_now(m, h, self.procedure[i].channel.as_deref(), held_at);
                                if !v.is_empty() {
                                    ui.label(mono(v).color(p.accent));
                                }
                            }
                            if ui.button(tr("done")).on_hover_text("Tick this step").clicked() {
                                tick = Some(i);
                            }
                        }
                        None => {
                            ui.label(RichText::new(format!("{} {count} / {count}", tr("Procedure done"))).color(p.dim));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(tr("all steps"))
                            .on_hover_text("Open the whole procedure beside the page")
                            .clicked()
                        {
                            self.show_proc = true;
                            self.proc_choice = Some(true);
                        }
                    });
                });
            });
            if let Some(i) = tick {
                self.proc_done[i] = Some(now.clone());
                self.proc_auto[i] = false;
                let value = match m.hello.as_ref() {
                    Some(h) => {
                        self.asrun.mission = h.mission.clone();
                        step_value_now(m, h, self.procedure[i].channel.as_deref(), held_at)
                    }
                    None => String::new(),
                };
                self.asrun.log(
                    "tick",
                    &now,
                    Some(now_us as f64 / 1e6),
                    Some(i + 1),
                    &self.procedure[i].text.clone(),
                    &value,
                );
            }
        }
        if self.show_proc && !self.wall {
            let now_us = m.health.t_vehicle_us as i64;
            let now = ops_ctx
                .get(active)
                .and_then(|o| o.plan.met(now_us))
                .map(ops::fmt_met)
                .unwrap_or_else(|| format!("T+{:.1} s", now_us as f64 / 1e6));
            let last_auto = self.proc_auto.iter().rposition(|a| *a);
            let held_at = holds.get(active).copied().flatten();
            let editing = self.edit;
            egui::Panel::right("procedure").default_size(320.0).show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Procedure")).size(16.0).strong());
                    let done = self.proc_done.iter().filter(|d| d.is_some()).count();
                    ui.label(RichText::new(format!("{done} / {}", self.procedure.len())).color(dash::pal().dim));
                    if ui
                        .small_button(tr("reset"))
                        .on_hover_text("Untick every step, for the next run")
                        .clicked()
                    {
                        self.proc_done.iter_mut().for_each(|d| *d = None);
                        self.proc_auto.iter_mut().for_each(|d| *d = false);
                        self.asrun.log("reset", &now, Some(now_us as f64 / 1e6), None, "every step unticked", "");
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Operator").color(dash::pal().dim));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.asrun.operator)
                            .hint_text("your name, for the record")
                            .desired_width(180.0),
                    );
                });
                ui.separator();
                self.proc_done.resize(self.procedure.len(), None);
                self.proc_auto.resize(self.procedure.len(), false);
                let mut remove = None;
                let mut swap = None;
                let mut changed: Vec<(usize, bool)> = Vec::new();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(ui.available_height() - 150.0)
                    .show(ui, |ui| {
                        let count = self.procedure.len();
                        for (i, step) in self.procedure.iter_mut().enumerate() {
                            ui.horizontal_wrapped(|ui| {
                                let mut ticked = self.proc_done[i].is_some();
                                if ui.checkbox(&mut ticked, "").changed() {
                                    self.proc_done[i] = ticked.then(|| now.clone());
                                    self.proc_auto[i] = false;
                                    changed.push((i, ticked));
                                }
                                if editing {
                                    ui.add(egui::TextEdit::singleline(&mut step.text).desired_width(170.0));
                                    if ui.small_button("^").clicked() && i > 0 {
                                        swap = Some((i, i - 1));
                                    }
                                    if ui.small_button("v").clicked() && i + 1 < count {
                                        swap = Some((i, i + 1));
                                    }
                                    if ui.small_button("x").clicked() {
                                        remove = Some(i);
                                    }
                                } else {
                                    let text = RichText::new(format!("{}. {}", i + 1, step.text)).size(15.0);
                                    ui.label(if ticked { text.color(dash::pal().dim).strikethrough() } else { text });
                                }
                            });
                            let live = step.channel.as_ref().and_then(|c| {
                                let h = m.hello.as_ref()?;
                                let info = h.channels.iter().find(|x| &x.name == c)?;
                                let ring = m.rings.get(info.id as usize)?;
                                // While the display is held, the value at that moment.
                                let (_, v, _) = match held_at {
                                    Some(t) => ring.get(ring.lower_bound(t.saturating_add(1)).checked_sub(1).filter(|k| *k >= ring.first())?)?,
                                    None => ring.latest()?,
                                };
                                Some(match info.state_name(v) {
                                    Some(s) => format!("{}: {s}", view::label(info)),
                                    None => format!("{}: {} {}", view::label(info), view::number(v, info.decimals), view::unit(&info.unit)),
                                })
                            });
                            if let Some(text) = live {
                                ui.label(mono(format!("      {text}")).color(dash::pal().accent));
                            }
                            let auto = match (&step.after, &step.when) {
                                (Some(a), _) => Some(format!("ticks itself when {a} starts")),
                                (None, Some(w)) => Some(format!("ticks itself when {w}")),
                                _ => None,
                            };
                            if let Some(when) = &self.proc_done[i] {
                                let how = if self.proc_auto[i] { "ticked itself at" } else { "done at" };
                                ui.label(RichText::new(format!("      {how} {when}")).small().color(dash::pal().dim));
                            } else if last_auto.is_some_and(|l| l > i) && auto.is_none() {
                                // A later step has happened and this one was never ticked.
                                ui.label(
                                    RichText::new("      not ticked, and a later step has happened")
                                        .small()
                                        .color(dash::pal().warn),
                                );
                            } else if let Some(a) = auto {
                                ui.label(RichText::new(format!("      {a}")).small().color(dash::pal().dim));
                            }
                        }
                        if count == 0 {
                            ui.label(
                                RichText::new(
                                    "No steps yet. Type one below. Steps are kept in the layout file, so the next person gets the same list.",
                                )
                                .color(dash::pal().dim),
                            );
                        }
                    });
                // Logged whether or not the daemon is connected: the operator did it either way.
                for (i, on) in changed {
                    let value = match m.hello.as_ref() {
                        Some(h) => {
                            self.asrun.mission = h.mission.clone();
                            step_value_now(m, h, self.procedure[i].channel.as_deref(), held_at)
                        }
                        None => String::new(),
                    };
                    let kind = if on { "tick" } else { "untick" };
                    self.asrun.log(
                        kind,
                        &now,
                        Some(now_us as f64 / 1e6),
                        Some(i + 1),
                        &self.procedure[i].text.clone(),
                        &value,
                    );
                }
                if let Some((a, b)) = swap {
                    self.procedure.swap(a, b);
                    self.proc_done.swap(a, b);
                    self.proc_auto.swap(a, b);
                }
                if let Some(i) = remove {
                    self.procedure.remove(i);
                    self.proc_done.remove(i);
                    self.proc_auto.remove(i);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.proc_new)
                            .hint_text("add a step, then Enter")
                            .desired_width(220.0),
                    );
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button("+").clicked() || enter) && !self.proc_new.trim().is_empty() {
                        // "check tank pressure @ prop.lox_tank_p" shows that channel under the step.
                        let (text, channel) = match self.proc_new.split_once('@') {
                            Some((t, c)) => (t.trim().to_string(), Some(c.trim().to_string()).filter(|c| !c.is_empty())),
                            None => (self.proc_new.trim().to_string(), None),
                        };
                        self.procedure.push(layout::Step {
                            text,
                            channel,
                            when: None,
                            after: None,
                        });
                        self.proc_done.push(None);
                        self.proc_auto.push(false);
                        self.proc_new.clear();
                    }
                });
                ui.label(
                    RichText::new(
                        "End a step with @ and a channel name to show its value. Layout, Edit this page lets you reword or reorder. Layout, Save layout keeps the list.",
                    )
                    .small()
                    .color(dash::pal().dim),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.asrun.note)
                            .hint_text("a note for the record, then Enter")
                            .desired_width(220.0),
                    );
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    #[cfg(not(target_arch = "wasm32"))]
                    if ui
                        .button("snapshot")
                        .on_hover_text("A picture of the window now, saved beside the as-run record and listed in it")
                        .clicked()
                    {
                        let name = self.sessions[active]
                            .page
                            .checked_sub(1)
                            .and_then(|k| self.sessions[active].pages.get(k))
                            .map_or_else(|| "Plots".to_string(), |p| p.name.clone());
                        if let Some(h) = m.hello.as_ref() {
                            self.asrun.mission = h.mission.clone();
                        }
                        // The record's file opens with its first line, so it has a name to
                        // put the picture beside.
                        if self.asrun.events.is_empty() {
                            self.asrun.log("note", &now, Some(now_us as f64 / 1e6), None, "record opened for a snapshot", "");
                        }
                        match self.asrun.snapshot_path() {
                            None => self.asrun.error = "A snapshot needs a workspace folder to go in.".into(),
                            Some(path) => {
                                self.snap_pending = Some(name);
                                let (done, again) = (self.snap_done.clone(), ctx.clone());
                                ctx.request_screenshot(move |img| {
                                    let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                                    let r = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, px)
                                        .ok_or_else(|| "the picture came back the wrong size".to_string())
                                        .and_then(|im| im.save(&path).map_err(|e| e.to_string()))
                                        .map(|()| path.display().to_string());
                                    *done.lock().unwrap() = Some(r);
                                    again.request_repaint();
                                });
                            }
                        }
                    }
                    if (ui.button("log").clicked() || enter) && !self.asrun.note.trim().is_empty() {
                        if let Some(h) = m.hello.as_ref() {
                            self.asrun.mission = h.mission.clone();
                        }
                        let note = std::mem::take(&mut self.asrun.note);
                        self.asrun.log("note", &now, Some(now_us as f64 / 1e6), None, note.trim(), "");
                    }
                });
                // A browser tab has no folder: the lines go into the browser's storage as they're
                // written, and the record downloads as the file a computer would have made.
                #[cfg(target_arch = "wasm32")]
                if let Some(name) = self.asrun.file_name() {
                    if !self.asrun.unsaved.is_empty() {
                        let lines = std::mem::take(&mut self.asrun.unsaved);
                        self.asrun.error = match web::keep_asrun(&name, &lines) {
                            Ok(()) => String::new(),
                            Err(e) => format!("Not kept in this browser: {e}. Download the record now."),
                        };
                    }
                    if ui.small_button("download as-run").clicked() {
                        if let Err(e) = web::download(&name, self.asrun.jsonl().as_bytes(), "application/x-ndjson") {
                            self.asrun.error = e;
                        }
                    }
                }
                let colour = if self.asrun.error.is_empty() {
                    dash::pal().dim
                } else {
                    dash::pal().warn
                };
                ui.label(RichText::new(self.asrun.where_it_goes()).small().color(colour));
            });
        }
        let wide = |show: Show, need: f32| match show {
            Show::Always => true,
            Show::Never => false,
            Show::Auto => width >= need,
        };
        if page == 0 && wide(self.ui.channel_panel, 820.0) {
            let s = &mut self.sessions[active];
            egui::Panel::left("channels")
                .default_size(330.0_f32.min(width * 0.4))
                .max_size(width * 0.5)
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    channel_list(ui, m, &mut s.selected, &mut s.selected_est, &mut s.filter);
                });
        }
        if page == 0 && m.hello.as_ref().is_some_and(|h| h.analysis.is_some()) && wide(self.ui.analysis_panel, 1250.0) {
            let s = &mut self.sessions[active];
            egui::Panel::right("analysis")
                .default_size(380.0_f32.min(width * 0.35))
                .max_size(width * 0.45)
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    analysis_panel(ui, m, &mut s.open_event);
                });
        }
        // One context per connected vehicle, numbered as in the vehicle menu.
        let cursor = self.dash.cursor_s();
        let cxs: Vec<dash::Ctx<'_>> = (0..models.len())
            .filter_map(|i| ctx_for(&models, &ops_ctx, &holds, i))
            .map(|cx| cx.with_cursor(cursor))
            .collect();
        let cx_of = |session: usize| cxs.iter().find(|c| c.number == session + 1);
        let channels: Vec<String> = m
            .hello
            .as_ref()
            .map(|h| h.channels.iter().map(|c| c.name.clone()).collect())
            .unwrap_or_default();
        let limit_channels: Vec<downrange_core::schema::ChannelInfo> = m.hello.as_ref().map(|h| h.channels.clone()).unwrap_or_default();
        if let Some(h) = m.hello.as_ref() {
            if self.asrun.mission.is_empty() {
                self.asrun.mission = h.mission.clone();
            }
        }
        if self.asrun.events.is_empty() {
            self.asrun.steps = self.procedure.iter().map(|s| s.text.clone()).collect();
        }
        let units: Vec<(String, String)> = m
            .hello
            .as_ref()
            .map(|h| h.channels.iter().map(|c| (c.name.clone(), c.unit.clone())).collect())
            .unwrap_or_default();

        let mut pending: Vec<(usize, usize, Vec<dash::Action>)> = Vec::new();
        egui::CentralPanel::default().show(ui, |ui| {
            if self.ui.tabs && !self.wall {
                self.tabs(ui, &models);
                ui.add_space(2.0);
            }
            let page = self.sessions[active].page;
            match (page, cx_of(active)) {
                (0, _) | (_, None) => self.sessions[active].plots(ui, m, self.analyze),
                (n, Some(cx)) => {
                    if self.ui.banners && dash::is_stale(cx) && m.health.rx_frames > 0 {
                        ui.label(
                            RichText::new(tr("No new telemetry for more than 2 s. Values shown are the last received.")).color(dash::pal().warn),
                        );
                    }
                    if let Some(p) = self.sessions[active].pages.get(n - 1) {
                        let acts = dash::page(ui, &cxs, cx, p, active * 100 + n - 1, self.edit, &mut self.dash);
                        if !acts.is_empty() {
                            pending.push((active, n - 1, acts));
                        }
                    }
                }
            }
        });

        // An overview tile asked for its page; a click on a value asked for its detail.
        if let Some(name) = self.dash.goto.take() {
            let s = &mut self.sessions[self.active];
            if let Some(i) = s.pages.iter().position(|p| p.name == name) {
                s.page = i + 1;
            }
        }
        if let Some((number, ch)) = self.dash.inspect.take() {
            self.inspect = Some((number.saturating_sub(1), ch));
        }
        if let Some((si, ch)) = self.inspect.clone() {
            let mut open = true;
            if let Some(cx) = cx_of(si) {
                let title = cx.hello.channels.iter().find(|c| c.name == ch).map_or_else(|| ch.clone(), view::label);
                egui::Window::new(title)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.content_rect().center())
                    .open(&mut open)
                    .default_size([520.0, 400.0])
                    .show(&ctx, |ui| dash::detail(ui, cx, &ch));
            }
            if !open {
                self.inspect = None;
            }
        }

        // The go/no-go poll: the flight director's round of the room before a step. Each page
        // is a station; beside it, what the console sees there. The answer is the station's.
        if self.poll_open {
            let stations: Vec<(String, u8, usize)> = self.dash.rollup.iter().filter(|r| !r.3).map(|r| (r.0.clone(), r.1, r.2.len())).collect();
            for st in &stations {
                if !self.poll.iter().any(|p| p.0 == st.0) {
                    self.poll.push((st.0.clone(), None));
                }
            }
            self.poll.retain(|p| stations.iter().any(|s| s.0 == p.0));
            let (mut open, mut said, mut fresh) = (true, Vec::<String>::new(), false);
            let poll = &mut self.poll;
            egui::Window::new(tr("Go / no-go poll"))
                .open(&mut open)
                .default_width(400.0)
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(ctx.content_rect().center())
                .show(&ctx, |ui| {
                let p = dash::pal();
                ui.label(
                    RichText::new("Ask each station in turn. Beside each is what this console sees on its page; the answer is the station's. Every answer goes in the run record.")
                        .small()
                        .color(p.dim),
                );
                ui.add_space(4.0);
                egui::Grid::new("poll-grid").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
                    for st in &stations {
                        ui.label(RichText::new(&st.0).font(dash::bold(13.0)).color(p.text));
                        let (seen, colour) = match st.1 {
                            0 => ("in limits".to_string(), p.dim),
                            1 => (format!("{} past warn", st.2), p.warn),
                            _ => (format!("{} past alarm", st.2), p.bad),
                        };
                        ui.label(RichText::new(seen).color(colour));
                        let Some(ans) = poll.iter_mut().find(|p| p.0 == st.0) else { continue };
                        if ui.selectable_label(ans.1 == Some(true), "GO").clicked() {
                            ans.1 = Some(true);
                            said.push(format!("{} GO", st.0));
                        }
                        if ui.selectable_label(ans.1 == Some(false), "NO GO").clicked() {
                            ans.1 = Some(false);
                            said.push(format!("{} NO GO", st.0));
                        }
                        ui.end_row();
                    }
                });
                ui.separator();
                let nogo: Vec<&str> = poll.iter().filter(|p| p.1 == Some(false)).map(|p| p.0.as_str()).collect();
                let waiting = poll.iter().filter(|p| p.1.is_none()).count();
                let go = poll.len() - nogo.len() - waiting;
                let (text, colour) = if !nogo.is_empty() {
                    (format!("NO GO: {}", nogo.join(", ")), p.bad)
                } else if waiting == 0 && !poll.is_empty() {
                    ("ALL GO".to_string(), p.good)
                } else {
                    (format!("{go} of {} go, {waiting} still to ask", poll.len()), p.text)
                };
                ui.label(RichText::new(text).font(dash::bold(18.0)).color(colour));
                if ui.button(tr("New poll")).on_hover_text("Clear every answer, for the next step").clicked() {
                    fresh = true;
                }
            });
            let t_s = Some(models[self.active].health.t_vehicle_us as f64 / 1e6);
            if fresh {
                for p in &mut self.poll {
                    p.1 = None;
                }
                self.asrun.log("poll", "", t_s, None, "new go/no-go poll", "");
            }
            for line in said {
                self.asrun.log("poll", "", t_s, None, &format!("poll: {line}"), "");
            }
            if !open {
                self.poll_open = false;
            }
        }

        // Popped-out pages. Each is a real window: move it to another monitor, resize it, close it.
        let mut closed = Vec::new();
        for w in &mut self.windows {
            let (Some(cx), Some(p)) = (cx_of(w.session), self.sessions.get(w.session).and_then(|s| s.pages.get(w.page))) else {
                continue;
            };
            let title = if self.sessions.len() > 1 {
                format!("{}: {} ({})", self.brand.display_name(), p.name, cx.hello.mission)
            } else {
                format!("{}: {}", self.brand.display_name(), p.name)
            };
            let mut builder = egui::ViewportBuilder::default()
                .with_title(title)
                .with_inner_size(w.size)
                .with_min_inner_size(layout::MIN_WINDOW)
                .with_max_inner_size(layout::MAX_WINDOW);
            if let Some(icon) = icon::window_icon() {
                builder = builder.with_icon(icon);
            }
            let key = 10_000 * w.id as usize + w.page;
            let (banners, dash_state) = (self.ui.banners, &mut self.dash);
            let (close, size) = ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("downrange-window", w.id)), builder, |ui, _class| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if banners && dash::is_stale(cx) && cx.m.health.rx_frames > 0 {
                        ui.label(
                            RichText::new(tr("No new telemetry for more than 2 s. Values shown are the last received.")).color(dash::pal().warn),
                        );
                    }
                    dash::page(ui, &cxs, cx, p, key, false, dash_state);
                });
                let size = ui.ctx().content_rect().size();
                (ui.input(|i| i.viewport().close_requested()), [size.x, size.y])
            });
            if size[0] >= layout::MIN_WINDOW[0] - 1.0 {
                w.size = size;
            }
            if close {
                closed.push(w.id);
            }
        }
        self.windows.retain(|w| !closed.contains(&w.id));
        drop(cxs);
        let first = channels.first().cloned();
        for (session, page, acts) in pending {
            self.apply(session, page, acts, first.clone());
        }
        drop(models);
        self.view_window(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.imagery.show(&ctx);
            if std::mem::take(&mut self.imagery.changed) {
                dash::library_changed(&mut self.dash);
            }
        }
        self.clocks_window(&ctx);
        self.widget_window(&ctx, &channels, &units);
        self.limits_window(&ctx, &limit_channels);
        #[cfg(target_arch = "wasm32")]
        {
            self.input_window(&ctx);
            self.keep_web_files();
        }
        // Keep the "no telemetry for N s" clock and stale markers moving even if the stream stops.
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start(|cc| {
        fonts::install(&cc.egui_ctx);
        Box::new(web_home::Shell::new())
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{}", downrange_core::version::banner("downrange-ui"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--home") {
        return home::run();
    }
    // One --connect per vehicle. At most eight: every one holds its history in memory.
    let mut addrs: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "--connect")
        .filter_map(|(i, _)| args.get(i + 1).cloned())
        .collect();
    addrs.dedup();
    addrs.truncate(8);
    if addrs.is_empty() {
        addrs.push("127.0.0.1:48621".into());
    }
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let opts = UiOptions {
        layout: value("--layout").map(std::path::PathBuf::from),
        page: value("--page"),
        theme: match value("--theme").as_deref() {
            Some("light") => Some(Theme::Light),
            Some("dark") => Some(Theme::Dark),
            _ => None,
        },
        lang: value("--lang"),
        kiosk: args.iter().any(|a| a == "--kiosk"),
        edit: args.iter().any(|a| a == "--edit"),
        view: args.iter().any(|a| a == "--view"),
        remote_cameras: args.iter().any(|a| a == "--allow-remote-cameras"),
    };
    // The window cannot be made smaller than the interface can be read at, or larger than 8K.
    // Asked-for sizes are pulled into the same range.
    let size = value("--size")
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?])
        })
        .filter(|s| s.iter().all(|v| v.is_finite()))
        .map_or([1600.0, 950.0], |s| {
            [
                s[0].clamp(layout::MIN_WINDOW[0], layout::MAX_WINDOW[0]),
                s[1].clamp(layout::MIN_WINDOW[1], layout::MAX_WINDOW[1]),
            ]
        });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Downrange")
        .with_inner_size(size)
        .with_min_inner_size(layout::MIN_WINDOW)
        .with_max_inner_size(layout::MAX_WINDOW);
    if let Some(icon) = icon::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    if opts.kiosk {
        viewport = viewport.with_fullscreen(true);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native("Downrange", options, Box::new(move |cc| Ok(Box::new(App::new(cc, addrs, opts)))))
}

/// Today's day number (days since 1970-01-01, UTC), for calibration due dates.
fn today_day() -> i64 {
    let secs = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    downrange_core::calib::day_of(secs)
}

/// "stand.pc: 34.000 bar", or a state's name, for a step's channel at its newest sample.
fn step_value(probe: &dash::Ctx<'_>, h: &downrange_core::ipc::Hello, channel: Option<&str>) -> String {
    let Some(c) = channel else { return String::new() };
    let Some((_, v, st)) = probe.lookup(c) else {
        return format!("{c}: no data");
    };
    let unit = h.channels.iter().find(|x| x.name == c).map(|x| x.unit.as_str()).unwrap_or("");
    match st {
        Some(s) => format!("{c}: {s}"),
        None => format!("{c}: {v:.3} {unit}").trim_end().to_string(),
    }
}

/// The same from the rings directly, at the held moment when the display is held.
/// Narrowest window, in points, that opens the procedure panel on its own.
const PROC_PANEL_MIN_WIDTH: f32 = 1400.0;

fn step_value_now(m: &Model, h: &downrange_core::ipc::Hello, channel: Option<&str>, held_at: Option<i64>) -> String {
    let Some(c) = channel else { return String::new() };
    let Some(info) = h.channels.iter().find(|x| x.name == c) else {
        return format!("{c}: not a channel");
    };
    let Some(ring) = m.rings.get(info.id as usize) else {
        return format!("{c}: no data");
    };
    let sample = match held_at {
        Some(t) => ring
            .lower_bound(t.saturating_add(1))
            .checked_sub(1)
            .filter(|k| *k >= ring.first())
            .and_then(|k| ring.get(k)),
        None => ring.latest(),
    };
    match sample {
        None => format!("{c}: no data"),
        Some((_, v, _)) => match info.state_name(v) {
            Some(s) => format!("{c}: {s}"),
            None => format!("{c}: {v:.3} {}", info.unit).trim_end().to_string(),
        },
    }
}

/// What changed between two sets of limits, one channel a clause: "stand.pc alarm above 450 -> 480".
fn limit_changes(
    channels: &[downrange_core::schema::ChannelInfo],
    old: &[Option<downrange_core::limits::LimitSpec>],
    new: &[Option<downrange_core::limits::LimitSpec>],
) -> String {
    let show = |v: Option<f64>| v.map_or("none".to_string(), |x| format!("{x}"));
    let mut out = Vec::new();
    for (i, c) in channels.iter().enumerate() {
        let (a, b) = (
            old.get(i).copied().flatten().unwrap_or_default(),
            new.get(i).copied().flatten().unwrap_or_default(),
        );
        for (label, x, y) in [
            ("alarm below", a.alarm_low, b.alarm_low),
            ("warn below", a.warn_low, b.warn_low),
            ("warn above", a.warn_high, b.warn_high),
            ("alarm above", a.alarm_high, b.alarm_high),
        ] {
            if x != y {
                out.push(format!("{} {label} {} -> {}", c.name, show(x), show(y)));
            }
        }
    }
    out.join("; ")
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use downrange_core::limits::LimitSpec;
    use downrange_core::schema::{ChannelInfo, Mission};

    #[test]
    fn the_limits_window_writes_a_file_the_daemon_accepts() {
        let mut a = ChannelInfo::plain(0, "tm.pc", "psi");
        a.limit = Some(LimitSpec {
            warn_high: Some(300.0),
            persist: 3,
            ..Default::default()
        });
        let b = ChannelInfo::plain(1, "tm.temp", "degC");
        let c = ChannelInfo::plain(2, "tm.v", "V");
        let chans = [a, b, c];
        let boxes = |x: [&str; 4]| x.map(String::from);
        // pc: alarm added, warn kept. temp: untouched, so not written. v: a low alarm.
        let text = limits_toml(
            &chans,
            &[boxes(["", "", "300", "350"]), boxes(["", "", "", ""]), boxes(["10.5", "", "", ""])],
        )
        .unwrap();
        assert!(
            text.contains("[limits.\"tm.pc\"]") && text.contains("alarm_high = 350.0") && text.contains("persist = 3"),
            "{text}"
        );
        assert!(!text.contains("tm.temp") && text.contains("alarm_low = 10.5"));
        // What it wrote is what the daemon reads: same table shape, same validation.
        #[derive(serde::Deserialize)]
        struct File {
            limits: std::collections::BTreeMap<String, LimitSpec>,
        }
        let file: File = toml::from_str(&text).unwrap();
        let mission = Mission::from_toml("downrange_schema = 2\n[mission]\nname = \"t\"\n[[packet]]\nid = 1\nname = \"tm\"\n[[packet.field]]\nname = \"pc\"\ntype = \"f32\"\n[[packet.field]]\nname = \"temp\"\ntype = \"f32\"\n[[packet.field]]\nname = \"v\"\ntype = \"f32\"\n").unwrap();
        let m = mission.with_limits(&file.limits).unwrap();
        assert_eq!(m.limits[0].unwrap().alarm_high, Some(350.0));
        assert_eq!((m.limits[1], m.limits[2].unwrap().alarm_low), (None, Some(10.5)));
        // Rubbish and bands out of order are refused with the channel's name.
        assert!(
            limits_toml(&chans, &[boxes(["", "", "abc", ""]), boxes(["", "", "", ""]), boxes(["", "", "", ""])])
                .unwrap_err()
                .contains("tm.pc")
        );
        assert!(limits_toml(&chans, &[boxes(["", "", "400", "350"]), boxes(["", "", "", ""]), boxes(["", "", "", ""])]).is_err());
        // Clearing every box removes a limit the mission file had.
        let cleared = limits_toml(&chans, &[boxes(["", "", "", ""]), boxes(["", "", "", ""]), boxes(["", "", "", ""])]).unwrap();
        let file: File = toml::from_str(&cleared).unwrap();
        let m = Mission::from_toml("downrange_schema = 2\n[mission]\nname = \"t\"\n[[packet]]\nid = 1\nname = \"tm\"\n[[packet.field]]\nname = \"pc\"\ntype = \"f32\"\nlimit = { warn_high = 300.0 }\n").unwrap().with_limits(&file.limits).unwrap();
        assert_eq!(m.limits[0], None);
        assert!(m
            .clone()
            .with_limits(&[("tm.nope".to_string(), LimitSpec::default())].into_iter().collect())
            .unwrap_err()
            .contains("not a channel"));
    }

    #[test]
    fn procedure_steps_and_line_width_live_in_the_layout_file() {
        let text = "downrange_layout = 1\n[ui]\nline_width = 40.0\n[[procedure]]\ntext = \"Open the vent\"\n[[procedure]]\ntext = \"Check tank pressure\"\nchannel = \"prop.lox_tank_p\"\n[[page]]\nname = \"P\"\n";
        let l = Layout::from_toml(text).unwrap();
        assert_eq!(l.procedure.len(), 2);
        assert_eq!(l.procedure[1].channel.as_deref(), Some("prop.lox_tank_p"));
        assert_eq!(l.ui.line_width, 6.0, "kept inside 0.5 to 6");
        let again = Layout::from_toml(&l.to_toml()).unwrap();
        assert_eq!(again.procedure, l.procedure);
        // A layout with no procedure writes none, and old files still load.
        assert!(!Layout::from_toml("downrange_layout = 1\n[[page]]\nname = \"P\"\n")
            .unwrap()
            .to_toml()
            .contains("procedure"));
    }
}

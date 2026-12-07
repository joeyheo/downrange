//! Dashboard pages: draws the widgets a `Layout` describes.
//!
//! Everything is drawn with lines, circles and text through egui's painter. The 3-D views are
//! projected in `downrange_ui::geo`, in plain code, so there is no GPU scene, no shader and no map
//! tile server. The only map data is the coastline built into the binary.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::RwLock;

use downrange_core::decimate;
use downrange_core::ipc::Hello;
use downrange_core::limits::{self, LimitSpec};
use downrange_ui::geo::{self, Camera, MapView, V3};
use downrange_ui::i18n::tr;
use downrange_ui::layout::{self, Kind, Page, UiSettings, Widget};
use downrange_ui::link::Model;
use downrange_ui::mesh::{self, Mesh};
use downrange_ui::ops;
use downrange_ui::orbit;
use downrange_ui::vehicle;
use downrange_ui::view::{self, STALE_US};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use egui_plot::{GridMark, HLine, Line, LineStyle, Plot, PlotBounds, PlotPoint, Points, Text, VLine};

mod lapview;
mod logview;
mod mapview;
pub mod partedit;
mod trajview;

static LIGHT: AtomicBool = AtomicBool::new(false);

pub fn set_light(on: bool) {
    LIGHT.store(on, Relaxed);
}

pub fn is_light() -> bool {
    LIGHT.load(Relaxed)
}

/// Colours for the current theme. Status colours keep their meaning in both themes.
#[derive(Clone, Copy)]
pub struct Pal {
    pub text: Color32,
    pub dim: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub panel: Color32,
    pub grid: Color32,
    pub estimated: Color32,
    pub track: Color32,
    pub land: Color32,
    pub background: Color32,
    /// Highlights: the selected tab, sliders, flowing pipes. The brand's accent, or `track`.
    pub accent: Color32,
}

/// What the layout's `[ui]` table sets, in the form the drawing code reads every frame.
struct Style {
    /// Colour overrides in the order of `layout::COLOR_NAMES`.
    over: [Option<Color32>; 10],
    accent: Option<Color32>,
    series: Vec<Color32>,
    text_scale: f32,
    line_width: f32,
    quiet: bool,
    rounding: f32,
    gap: f32,
    titles: bool,
    hints: bool,
    min_column: f32,
    max_column: f32,
    scroll: bool,
    /// "metric", "imperial" or "": the units readings are shown in.
    units: String,
}

static STYLE: RwLock<Style> = RwLock::new(Style {
    over: [None; 10],
    accent: None,
    series: Vec::new(),
    text_scale: 1.0,
    line_width: 1.4,
    quiet: true,
    rounding: 6.0,
    gap: 8.0,
    titles: true,
    hints: true,
    min_column: 170.0,
    max_column: 900.0,
    scroll: false,
    units: String::new(),
});

/// Take the look from the layout's settings. Call after loading or changing them.
pub fn restyle(ui: &UiSettings, brand: &layout::Brand) {
    let rgb = |h: &String| layout::parse_hex(h).map(|c| Color32::from_rgb(c[0], c[1], c[2]));
    let mut st = STYLE.write().unwrap();
    st.accent = brand.accent.as_ref().and_then(rgb);
    st.over = [None; 10];
    for (k, name) in layout::COLOR_NAMES.iter().enumerate() {
        st.over[k] = ui.colors.get(*name).and_then(rgb);
    }
    st.series = ui.series.iter().filter_map(rgb).collect();
    st.text_scale = ui.text_scale;
    st.line_width = ui.line_width;
    st.quiet = ui.quiet;
    st.rounding = ui.rounding;
    st.gap = ui.gap;
    st.titles = ui.titles;
    st.hints = ui.hints;
    st.min_column = ui.min_column_width;
    st.max_column = ui.max_column_width;
    st.scroll = ui.scroll;
    st.units = ui.units.clone();
}

/// The unit a reading in `own` is shown in: the widget's `unit` when it has one, otherwise the
/// console's units system, otherwise its own.
fn display_unit(w: &Widget, own: &str) -> String {
    if let Some(u) = w.unit.as_deref().filter(|u| !u.contains(',')) {
        return u.to_string();
    }
    let sys = STYLE.read().unwrap().units.clone();
    layout::system_unit(own, &sys).map_or_else(|| own.to_string(), String::from)
}

/// Thickness for plotted data lines, from the layout's settings.
pub fn line_width() -> f32 {
    STYLE.read().unwrap().line_width
}

pub fn pal() -> Pal {
    // Grey surfaces, as process-control and space-operations guidance asks (ISA-101, the ASM
    // Consortium, Astro UXDS): normal is quiet, so the only saturated colours on a screen are
    // a limit crossed or the data itself. Status colours are never used for data series.
    let mut p = if is_light() {
        Pal {
            text: Color32::from_rgb(24, 27, 31),
            dim: Color32::from_rgb(88, 95, 104),
            good: Color32::from_rgb(26, 122, 58),
            warn: Color32::from_rgb(178, 106, 0),
            bad: Color32::from_rgb(198, 28, 28),
            panel: Color32::from_rgb(236, 238, 240),
            grid: Color32::from_rgb(190, 195, 201),
            estimated: Color32::from_rgb(50, 54, 60),
            track: Color32::from_rgb(24, 96, 186),
            land: Color32::from_rgb(120, 128, 122),
            background: Color32::from_rgb(214, 218, 222),
            accent: Color32::from_rgb(24, 96, 186),
        }
    } else {
        Pal {
            // Charcoal, not black: a dark control room's grey, with panels a step lighter and
            // hairline edges.
            text: Color32::from_rgb(221, 225, 230),
            dim: Color32::from_rgb(141, 149, 160),
            good: Color32::from_rgb(98, 200, 122),
            warn: Color32::from_rgb(255, 179, 2),
            bad: Color32::from_rgb(255, 72, 66),
            panel: Color32::from_rgb(37, 41, 47),
            grid: Color32::from_rgb(58, 64, 72),
            estimated: Color32::from_rgb(235, 238, 242),
            track: Color32::from_rgb(92, 176, 255),
            land: Color32::from_rgb(128, 142, 136),
            background: Color32::from_rgb(27, 30, 35),
            accent: Color32::from_rgb(92, 176, 255),
        }
    };
    let st = STYLE.read().unwrap();
    let slots = [
        &mut p.text,
        &mut p.dim,
        &mut p.good,
        &mut p.warn,
        &mut p.bad,
        &mut p.panel,
        &mut p.grid,
        &mut p.track,
        &mut p.land,
        &mut p.background,
    ];
    for (slot, over) in slots.into_iter().zip(st.over) {
        if let Some(c) = over {
            *slot = c;
        }
    }
    p.accent = st.accent.unwrap_or(p.track);
    p
}

/// Data colours, in order. None is red, amber or green, the colours a limit uses, so a trace
/// can never be mistaken for an alarm.
const SERIES: [Color32; 6] = [
    Color32::from_rgb(92, 176, 255),
    Color32::from_rgb(190, 146, 255),
    Color32::from_rgb(255, 128, 196),
    Color32::from_rgb(70, 206, 198),
    Color32::from_rgb(226, 230, 236),
    Color32::from_rgb(150, 160, 255),
];
const SERIES_LIGHT: [Color32; 6] = [
    Color32::from_rgb(24, 96, 186),
    Color32::from_rgb(118, 66, 196),
    Color32::from_rgb(186, 36, 128),
    Color32::from_rgb(0, 124, 118),
    Color32::from_rgb(56, 60, 66),
    Color32::from_rgb(66, 76, 196),
];

/// Colour of the k-th line or state.
pub fn series_color(k: usize) -> Color32 {
    let st = STYLE.read().unwrap();
    if st.series.is_empty() {
        if is_light() {
            SERIES_LIGHT[k % SERIES_LIGHT.len()]
        } else {
            SERIES[k % SERIES.len()]
        }
    } else {
        st.series[k % st.series.len()]
    }
}

fn level_color(level: u8) -> Color32 {
    let p = pal();
    match level {
        limits::OK => p.good,
        limits::WARN => p.warn,
        _ => p.bad,
    }
}

/// View state that must survive between frames.
#[derive(Default)]
pub struct DashState {
    /// One camera per 3-D widget.
    cameras: HashMap<(usize, usize), Camera>,
    /// Vehicle time under the pointer in some plot, seconds. Every plot draws a line there.
    hover: Option<f64>,
    hover_next: Option<f64>,
    /// A moment clicked on a plot in analysis mode, seconds on the plots' axis. Readings stay
    /// there when the pointer leaves the plots. Clicking again moves it.
    pin: Option<f64>,
    /// Time range for every plot and timeline, seconds. None: each widget's own.
    pub range_s: Option<f64>,
    /// Loaded 3-D models by path. A failed load is kept so the file is not re-read every frame.
    meshes: HashMap<String, Result<Mesh, String>>,
    /// Widget being dragged in edit mode: (page key, index).
    dragging: Option<(usize, usize)>,
    /// System diagrams by (page key, widget index).
    systems: HashMap<(usize, usize), crate::sysview::SysView>,
    /// True while the page being drawn is in edit mode.
    editing: bool,
    /// Camera feeds, and the sources drawn this frame so unused feeds can be stopped.
    pub feeds: Option<crate::camera::Cameras>,
    cameras_used: Vec<String>,
    /// Value range each plot has needed this run: (run, low, high). It only grows, so the
    /// scale does not move while it is read.
    yrange: HashMap<(usize, usize), (i64, f64, f64)>,
    /// Map imagery: tiles by (folder, zoom, x, y), loaded once. None: no such tile on disk.
    tiles: HashMap<(String, u32, u32, u32), Option<egui::TextureHandle>>,
    /// Imagery each map's `tiles` names, once opened (or known to be missing).
    sources: HashMap<String, Option<(MapSource, TileMeta)>>,
    /// Zoom and pan of each map, by (page key, widget index).
    map_cams: HashMap<(usize, usize), mapview::MapCam>,
    /// Laps picked on each lap chart: (lap A, lap B) by the time each started.
    lap_pick: HashMap<(usize, usize), (Option<i64>, Option<i64>)>,
    /// Which lines each run log shows: everything, or one kind.
    log_filter: HashMap<(usize, usize), u8>,
    /// Trajectory widgets switched away from the view their layout opens them in.
    side_views: std::collections::HashSet<(usize, usize)>,
    /// A channel clicked for its detail: (vehicle number, channel). Taken by the app.
    pub inspect: Option<(usize, String)>,
    /// A page an overview tile asked to open, by name. Taken by the app.
    pub goto: Option<String>,
    /// Every page's status for the overview and the tabs: (name, worst level, channels out
    /// of limits, whether it is itself an overview), in page order. Filled by the app each frame.
    pub rollup: Vec<(String, u8, Vec<String>, bool)>,
    /// A widget left out to fit the window, opened on its own: (page key, widget index).
    popout: Option<(usize, usize)>,
    /// Window height not given to the page while operating: bars, clocks, tabs.
    page_chrome: Option<f32>,
}

impl DashState {
    pub fn with_cameras(cameras: crate::camera::Cameras) -> Self {
        DashState {
            feeds: Some(cameras),
            ..Default::default()
        }
    }

    /// Call once per frame before drawing any page.
    pub fn begin_frame(&mut self) {
        self.hover = self.hover_next.take();
        if let Some(c) = &mut self.feeds {
            c.keep_only(&self.cameras_used);
        }
        self.cameras_used.clear();
    }

    /// The shared plot pointer, seconds on the plots' axis, while it is over a plot.
    pub fn cursor_s(&self) -> Option<f64> {
        self.hover.or(self.pin)
    }

    /// Let go of the pinned moment, so readings follow the newest data again.
    pub fn unpin(&mut self) {
        self.pin = None;
    }

    /// Forget a loaded model so the file is read again.
    pub fn reload_model(&mut self, path: &str) {
        self.meshes.remove(path);
    }
}

/// A change to a page asked for in edit mode. The caller owns the layout and applies it.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Put widget `k` at this [column, row].
    Pin(usize, [usize; 2]),
    Move {
        from: usize,
        to: usize,
    },
    Remove(usize),
    Span(usize, [usize; 2]),
    Edit(usize),
    Add,
    /// A system diagram's component positions changed.
    Place(usize, std::collections::BTreeMap<String, [f32; 2]>),
}

/// What the widgets need to read, gathered once per frame.
pub struct Ctx<'a> {
    pub m: &'a Model,
    pub hello: &'a Hello,
    index: HashMap<&'a str, usize>,
    levels: HashMap<u16, u8>,
    /// Newest vehicle time in the stream, microseconds.
    pub now_us: i64,
    /// Which connected vehicle this is, from 1.
    pub number: usize,
    /// The run's plan and clocks, and whether the console is operating or analysing.
    pub ops: Option<&'a OpsCtx>,
    /// The display is held at `now_us`: every widget shows the data as it was then, even
    /// though newer data keeps arriving and being recorded.
    pub held: bool,
    /// Analysis mode, pointer over a plot: the moment under it, microseconds. Values, gauges
    /// and plot readings show the data at that moment, so a value can be read anywhere.
    pub cursor_us: Option<i64>,
}

impl<'a> Ctx<'a> {
    pub fn new(m: &'a Model, hello: &'a Hello, number: usize) -> Self {
        Ctx {
            m,
            hello,
            index: hello.channels.iter().enumerate().map(|(i, c)| (c.name.as_str(), i)).collect(),
            levels: m.alarms_active.iter().map(|a| (a.channel, a.level)).collect(),
            now_us: m.health.t_vehicle_us as i64,
            number,
            ops: None,
            held: false,
            cursor_us: None,
        }
    }

    /// Point the readings at the moment under the pointer, in analysis mode. `cursor_s` is
    /// the shared plot pointer, seconds on the plots' axis.
    pub fn with_cursor(mut self, cursor_s: Option<f64>) -> Self {
        if self.analyze() {
            self.cursor_us = cursor_s.map(|s| self.plot_origin_us() + (s * 1e6).round() as i64);
        }
        self
    }

    /// Newest sample of channel `i` that is on screen: the newest of all, or when the display
    /// is held, the newest at or before the moment it was held.
    fn at(&self, i: usize) -> Option<(i64, f64, u8)> {
        if self.cursor_us.is_none() {
            return self.newest_shown(i);
        }
        let ring = self.m.rings.get(i)?;
        let k = ring.lower_bound(self.reading_us().saturating_add(1));
        if k <= ring.first() {
            return None;
        }
        ring.get(k - 1)
    }

    /// The moment readings are taken at: the analysis pointer when there is one, otherwise
    /// the newest data on screen. Ages and staleness are measured from here.
    pub fn reading_us(&self) -> i64 {
        self.cursor_us.map_or(self.now_us, |c| c.min(self.now_us))
    }

    /// Newest sample of channel `i` on screen, ignoring the analysis pointer.
    fn newest_shown(&self, i: usize) -> Option<(i64, f64, u8)> {
        let ring = self.m.rings.get(i)?;
        if !self.held {
            return ring.latest();
        }
        let k = ring.lower_bound(self.now_us.saturating_add(1));
        if k <= ring.first() {
            return None;
        }
        ring.get(k - 1)
    }

    /// Analysis mode: plots answer the pointer and 3-D views turn. Off while operating.
    pub fn analyze(&self) -> bool {
        self.ops.is_some_and(|o| o.analyze)
    }

    /// Where plot time is measured from, microseconds: T-0 when the run has one, otherwise
    /// the start of the vehicle clock. The pointer is shared between widgets in these units.
    fn plot_origin_us(&self) -> i64 {
        self.plan().and_then(|p| p.t0_us(self.now_us)).unwrap_or(0)
    }

    /// The planned sequence and T-0 of the run, if the console has one.
    pub fn plan(&self) -> Option<&ops::Plan> {
        self.ops.map(|o| &o.plan).filter(|p| p.has_t0() || !p.steps.is_empty())
    }

    /// A vehicle time as people read it: "T+00:12:43" when the run has a T-0, otherwise
    /// seconds on the vehicle clock, "763 s".
    pub fn when(&self, t_us: i64) -> String {
        match self.plan().and_then(|pl| pl.t0_us(self.now_us)) {
            Some(t0) => ops::fmt_met((t_us - t0) as f64 / 1e6),
            // Rounded first, so a moment just before zero reads "0 s", not "-0 s".
            None => format!("{:.0} s", (t_us as f64 / 1e6).round() + 0.0),
        }
    }

    /// Newest sample of a channel: its time, value and state name, for sequence conditions.
    pub fn lookup(&self, name: &str) -> Option<(i64, f64, Option<String>)> {
        let i = self.ch(name)?;
        let (t, v, _) = self.at(i)?;
        Some((t, v, self.hello.channels[i].state_name(v).map(str::to_string)))
    }

    fn ch(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }

    fn latest(&self, name: &str) -> Option<(i64, f64, u8)> {
        self.ch(name).and_then(|i| self.at(i))
    }

    /// Newest (time, value, quality) of a channel by name.
    pub fn sample(&self, name: &str) -> Option<(i64, f64, u8)> {
        self.latest(name)
    }

    /// Limit level of a channel by name. OK if it has no limit or is not known.
    pub fn limit_level(&self, name: &str) -> u8 {
        self.ch(name).map_or(limits::OK, |i| self.level(i))
    }

    /// A channel's value as text, its unit, and the colour that says how far to trust it.
    pub fn reading(&self, name: &str) -> (String, String, Color32) {
        let s = shown(self, &Widget::new(Kind::Value), name);
        (s.state.unwrap_or(s.text), s.unit, s.color)
    }

    /// Newest value of an estimated series by name, if it is fresh.
    pub fn estimate(&self, series: &str) -> Option<f64> {
        let i = self.hello.estimated.iter().position(|s| s.name == series)?;
        let (t, v, _) = self.m.est_rings.get(i)?.latest()?;
        (self.now_us - t <= STALE_US && v.is_finite()).then_some(v)
    }

    fn level(&self, i: usize) -> u8 {
        self.levels.get(&(i as u16)).copied().unwrap_or(limits::OK)
    }

    /// (time, value) samples of a channel newer than `window_s` seconds, thinned to at most `max` points.
    fn series(&self, name: &str, window_s: Option<f64>, max: usize) -> Vec<(i64, f64)> {
        let Some(ring) = self.ch(name).and_then(|i| self.m.rings.get(i)) else {
            return Vec::new();
        };
        let from = match window_s {
            Some(w) => ring.lower_bound(self.now_us - (w * 1e6) as i64),
            None => ring.first(),
        };
        let n = ring.head().saturating_sub(from) as usize;
        let step = n.div_ceil(max.max(1)).max(1) as u64;
        let mut out = Vec::with_capacity(n / step as usize + 2);
        let mut i = from;
        while i < ring.head() {
            if let Some((t, v, _)) = ring.get(i) {
                if self.held && t > self.now_us {
                    break;
                }
                out.push((t, v));
            }
            i += step;
        }
        // Always end on the newest sample shown, so the marker is where the vehicle is.
        if let Some((t, v, _)) = self.ch(name).and_then(|i| self.newest_shown(i)) {
            if out.last().is_none_or(|l| l.0 != t) {
                out.push((t, v));
            }
        }
        out
    }
}

/// Operations state the widgets read: the plan of the run, the console's clocks and its mode.
/// The caller keeps one per vehicle and updates the plan every frame.
#[derive(Default)]
pub struct OpsCtx {
    pub plan: ops::Plan,
    pub clocks: Vec<ops::ClockSpec>,
    /// Analysis mode. Off: everything on screen is fixed and only the data moves.
    pub analyze: bool,
    /// The display is held: no new telemetry is being shown.
    pub paused: bool,
    /// Vehicle time this run started, for the run clock.
    pub run_started: Option<i64>,
    /// When new telemetry last reached the screen, for the data-age clock.
    pub last_data: Option<web_time::Instant>,
    /// Sequence steps, link trouble and as-run lines for the run log. Alarm changes come
    /// from the daemon's own log.
    pub log: Vec<LogLine>,
}

/// What a run log line is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogTag {
    Alarm,
    Warn,
    Ok,
    Step,
    Proc,
    Note,
    Limits,
    /// Data lost or unusable on the link.
    Lost,
    /// The link went quiet or came back.
    Link,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    /// Vehicle time, microseconds. None for a line with no vehicle time.
    pub t_us: Option<i64>,
    pub tag: LogTag,
    pub text: String,
}

/// Figures. From 18 points up, bold: a readout meant to be read from across the room.
pub(crate) fn mono(size: f32) -> FontId {
    let family = if size >= 18.0 {
        crate::fonts::mono_bold()
    } else {
        egui::FontFamily::Monospace
    };
    FontId::new(size * STYLE.read().unwrap().text_scale, family)
}
/// Bold text: titles.
pub(crate) fn bold(size: f32) -> FontId {
    FontId::new(size * STYLE.read().unwrap().text_scale, crate::fonts::bold())
}
pub(crate) fn prop(size: f32) -> FontId {
    FontId::proportional(size * STYLE.read().unwrap().text_scale)
}

/// The vehicle a widget names: by number from 1, or by mission name.
fn pick<'a, 'b>(cxs: &'b [Ctx<'a>], name: &str) -> Option<&'b Ctx<'a>> {
    match name.trim().parse::<usize>() {
        Ok(n) => cxs.iter().find(|c| c.number == n),
        Err(_) => cxs.iter().find(|c| c.hello.mission.eq_ignore_ascii_case(name.trim())),
    }
}

/// Draw one page. Scrolls vertically if the widgets need more room than the window has.
///
/// `cx` is the vehicle the page belongs to. `cxs` is every connected vehicle, for widgets that
/// name another one. `page_key` must differ between pages and between windows.
/// Returns the changes asked for in edit mode.
pub fn page(ui: &mut egui::Ui, cxs: &[Ctx<'_>], cx: &Ctx<'_>, page: &Page, page_key: usize, edit: bool, state: &mut DashState) -> Vec<Action> {
    let (gap, min_column, max_column) = {
        let st = STYLE.read().unwrap();
        (st.gap, st.min_column, st.max_column)
    };
    let mut actions = Vec::new();
    state.editing = edit;
    let scroll = STYLE.read().unwrap().scroll;
    // The page fills the window and never scrolls, unless it is being edited or Settings says
    // pages may scroll. Each kind of widget has a smallest readable height. When the window
    // can't give every widget that, the widgets that matter least are left out, so the rest
    // stay readable instead of all shrinking until their words collide. With scrolling on, no
    // row gets shorter than three quarters of the layout's row height.
    let mut avail = ui.available_size();
    // Editing adds a toolbar above the page. Judge what fits by the height the page gets
    // while operating, measured the last time it was drawn that way.
    let window_h = ui.ctx().content_rect().height();
    if edit {
        if let Some(chrome) = state.page_chrome {
            avail.y = window_h - chrome;
        }
    } else {
        state.page_chrome = Some(window_h - avail.y);
    }
    let floor = (page.row_height * 0.75).max(30.0);
    let strip = 28.0;
    let text_scale = STYLE.read().unwrap().text_scale;
    let fitted = |h: f32| page.fit(avail.x.max(1.0), h.max(1.0), gap, min_column, text_scale);
    let mut fit = fitted(avail.y);
    if !fit.hidden().is_empty() {
        // Room for the line that names what was left out.
        fit = fitted(avail.y - strip);
    }
    let left_out = if scroll { Vec::new() } else { fit.hidden() };
    let scrolls = edit || scroll;
    let area_h = if scrolls || left_out.is_empty() { avail.y } else { avail.y - strip };
    egui::ScrollArea::vertical()
        .id_salt(("page", page_key))
        .auto_shrink([false, false])
        .max_height(area_h.max(1.0))
        .scroll_source(if scrolls {
            egui::scroll_area::ScrollSource::ALL
        } else {
            egui::scroll_area::ScrollSource::NONE
        })
        .scroll_bar_visibility(if scrolls {
            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
        } else {
            egui::scroll_area::ScrollBarVisibility::AlwaysHidden
        })
        .show(ui, |ui| {
            if edit && !left_out.is_empty() {
                let names: Vec<String> = left_out.iter().map(|k| widget_name(&page.widgets[*k])).collect();
                ui.label(
                    egui::RichText::new(format!(
                        "At this window size {} of {} widgets don't fit and are left out while operating: {}. Remove or shrink some, or set priority 1 on the ones that must stay.",
                        left_out.len(),
                        page.widgets.len(),
                        names.join(", ")
                    ))
                    .color(pal().warn),
                );
            }
            let width = ui.available_width().max(1.0);
            // Responsive: a narrow window gets fewer columns, a very wide one stops stretching.
            let (columns, cells, rows) = if scrolls {
                let columns = page.fit_columns(width, gap, min_column);
                let (cells, rows) = page.place_some(columns, &vec![true; page.widgets.len()]);
                (columns, cells, rows)
            } else {
                (fit.columns, fit.cells.clone(), fit.rows)
            };
            let fill = ((area_h - gap * rows.saturating_sub(1) as f32) / rows.max(1) as f32).max(8.0);
            let row_h = if edit {
                page.row_height
            } else if scroll {
                fill.max(floor)
            } else {
                fill
            };
            let cell_w = ((width - gap * (columns as f32 - 1.0)) / columns as f32).clamp(1.0, max_column);
            let used = cell_w * columns as f32 + gap * (columns as f32 - 1.0);
            let left = ((width - used) / 2.0).max(0.0);
            let total_h = rows as f32 * row_h + gap * rows.saturating_sub(1) as f32;
            let (area, _) = ui.allocate_exact_size(Vec2::new(width, total_h.max(1.0)), Sense::hover());
            for (k, (w, c)) in page.widgets.iter().zip(&cells).enumerate() {
                let Some(c) = c else { continue };
                let min = Pos2::new(
                    area.min.x + left + c.col as f32 * (cell_w + gap),
                    area.min.y + c.row as f32 * (row_h + gap),
                );
                let size = Vec2::new(
                    c.cols as f32 * cell_w + gap * (c.cols as f32 - 1.0),
                    c.rows as f32 * row_h + gap * (c.rows as f32 - 1.0),
                );
                let rect = Rect::from_min_size(min, size);
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                match w.vehicle.as_deref().map(|v| (v, pick(cxs, v))) {
                    None => widget(ui, cx, w, rect, (page_key, k), state),
                    Some((_, Some(other))) => widget(ui, other, w, rect, (page_key, k), state),
                    Some((name, None)) => {
                        let p = pal();
                        ui.painter().rect_filled(rect, STYLE.read().unwrap().rounding, p.panel);
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            format!("vehicle '{name}' is not connected"),
                            prop(12.0),
                            p.warn,
                        );
                    }
                }
                if edit {
                    edit_bar(ui, w, k, columns, rect, page_key, state, &mut actions);
                    if left_out.contains(&k) {
                        let p = pal();
                        dashed(ui.painter(), rect.shrink(3.0), Stroke::new(1.5, p.warn));
                        let tag = ui.painter().layout_no_wrap("left out at this window size".into(), prop(11.0), p.warn);
                        let at = Rect::from_min_size(rect.left_bottom() + Vec2::new(8.0, -12.0 - tag.size().y), tag.size() + Vec2::new(8.0, 4.0));
                        ui.painter().rect_filled(at, 3.0, p.panel);
                        ui.painter().galley(at.min + Vec2::new(4.0, 2.0), tag, p.warn);
                    }
                }
                if let Some(v) = state.systems.get_mut(&(page_key, k)).filter(|v| v.places_changed) {
                    v.places_changed = false;
                    actions.push(Action::Place(k, crate::sysview::places_of(v)));
                }
            }
            if edit {
                // Drop: the widget under the pointer when the drag ends takes the dragged one's place.
                if let Some((key, from)) = state.dragging {
                    if key == page_key {
                        // Free placement: the widget goes to the grid cell under the pointer, wherever
                        // that is, and the others flow around it. The outline shows where it will land.
                        let pointer = ui.input(|i| i.pointer.interact_pos());
                        let target = pointer.filter(|p| area.expand(40.0).contains(*p)).and_then(|p| {
                            let span = page.widgets.get(from)?.span;
                            let cols = span[0].clamp(1, columns);
                            let col = (((p.x - area.min.x - left) / (cell_w + gap)).floor().max(0.0) as usize).min(columns - cols);
                            let row = ((p.y - area.min.y) / (row_h + gap)).floor().max(0.0) as usize;
                            let min = Pos2::new(area.min.x + left + col as f32 * (cell_w + gap), area.min.y + row as f32 * (row_h + gap));
                            let size = Vec2::new(
                                cols as f32 * cell_w + (cols as f32 - 1.0) * gap,
                                span[1] as f32 * row_h + (span[1] as f32 - 1.0) * gap,
                            );
                            Some(([col, row], Rect::from_min_size(min, size)))
                        });
                        if let Some((_, outline)) = target {
                            ui.painter()
                                .rect_stroke(outline, 6.0, Stroke::new(2.0, pal().track), egui::StrokeKind::Inside);
                        }
                        if ui.input(|i| i.pointer.any_released()) {
                            state.dragging = None;
                            // Only when all the page's columns are showing: in a narrowed window
                            // positions are not kept, so there is nothing to pin to.
                            if let (Some((at, _)), true) = (target, columns == page.columns.clamp(1, 12)) {
                                actions.push(Action::Pin(from, at));
                            }
                        }
                    }
                }
                // A page that already leaves widgets out at this size takes no more.
                let full = !left_out.is_empty();
                let add = ui
                    .add_enabled(!full, egui::Button::new(tr("add widget")))
                    .on_disabled_hover_text("This page is full at this window size. Remove a widget or make one smaller first, or turn on Let pages scroll in Settings.");
                if add.clicked() {
                    actions.push(Action::Add);
                }
            }
        });
    if !scrolls && !left_out.is_empty() {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("Left out to fit this window:")).color(pal().dim))
                .on_hover_text("Widen the window to bring them back, or turn on Let pages scroll in Settings.");
            // As many names as fit on the line; the rest under "N more".
            let font = egui::TextStyle::Button.resolve(ui.style());
            let pad = ui.spacing().button_padding.x * 2.0 + ui.spacing().item_spacing.x;
            let mut room = ui.available_width() - 90.0;
            let mut shown = 0;
            for &k in &left_out {
                let name = widget_name(&page.widgets[k]);
                let w = ui.painter().layout_no_wrap(name.clone(), font.clone(), Color32::WHITE).size().x + pad;
                let last = shown + 1 == left_out.len();
                if w > room + if last { 90.0 } else { 0.0 } {
                    break;
                }
                room -= w;
                shown += 1;
                if ui.small_button(name).on_hover_text("Open it in its own window").clicked() {
                    state.popout = Some((page_key, k));
                }
            }
            if shown < left_out.len() {
                ui.menu_button(format!("{} more", left_out.len() - shown), |ui| {
                    for &k in &left_out[shown..] {
                        if ui.button(widget_name(&page.widgets[k])).clicked() {
                            state.popout = Some((page_key, k));
                            ui.close();
                        }
                    }
                });
            }
        });
    }
    // A left-out widget opened on its own, over the page.
    if let Some((key, k)) = state.popout.filter(|(key, _)| *key == page_key) {
        match page.widgets.get(k) {
            Some(w) if !edit => {
                let mut open = true;
                let ctx = ui.ctx().clone();
                egui::Window::new(widget_name(w))
                    .open(&mut open)
                    .resizable(true)
                    .default_size([560.0, 340.0])
                    .show(&ctx, |ui| {
                        let (rect, _) = ui.allocate_exact_size(ui.available_size().max(Vec2::new(240.0, 140.0)), Sense::hover());
                        let target = w.vehicle.as_deref().and_then(|v| pick(cxs, v)).unwrap_or(cx);
                        widget(ui, target, w, rect, (key, k), state);
                    });
                if !open {
                    state.popout = None;
                }
            }
            _ => state.popout = None,
        }
    }
    actions
}

/// A dashed outline round `r`.
fn dashed(painter: &egui::Painter, r: Rect, stroke: Stroke) {
    let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    painter.extend(egui::Shape::dashed_line(&c, stroke, 6.0, 4.0));
}

/// What to call a widget where it has to be named: its title, or what kind it is.
fn widget_name(w: &Widget) -> String {
    match w.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None => {
            let kind = format!("{:?}", w.kind).to_lowercase();
            match w.channel.as_deref() {
                Some(c) => format!("{kind} {c}"),
                None => kind,
            }
        }
    }
}

/// The strip of edit controls over a widget: drag handle, move, resize, edit, delete.
#[allow(clippy::too_many_arguments)]
fn edit_bar(ui: &mut egui::Ui, w: &Widget, k: usize, columns: usize, rect: Rect, page_key: usize, state: &mut DashState, actions: &mut Vec<Action>) {
    let p = pal();
    ui.painter().rect_stroke(rect, 6.0, Stroke::new(1.0, p.dim), egui::StrokeKind::Inside);
    let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 24.0));
    ui.painter().rect_filled(bar, 6.0, p.grid);
    // Whatever is left of the buttons is the drag handle.
    let handle = Rect::from_min_max(bar.min, Pos2::new((bar.max.x - 190.0).max(bar.min.x + 20.0), bar.max.y));
    let resp = ui.interact(handle, ui.scope_id().with(("drag", page_key, k)), Sense::drag());
    if resp.drag_started() {
        state.dragging = Some((page_key, k));
    }
    if resp.hovered() || state.dragging == Some((page_key, k)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    ui.painter().with_clip_rect(handle).text(
        handle.left_center() + Vec2::new(6.0, 0.0),
        Align2::LEFT_CENTER,
        format!("{}  {:?}", k + 1, w.kind).to_lowercase(),
        FontId::proportional(11.0),
        p.text,
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar.shrink2(Vec2::new(4.0, 2.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 2.0;
    let [cols, rows] = w.span;
    if child.small_button("x").on_hover_text("Delete this widget").clicked() {
        actions.push(Action::Remove(k));
    }
    if child.small_button(tr("edit")).on_hover_text("Change what this widget shows").clicked() {
        actions.push(Action::Edit(k));
    }
    if child.small_button("h+").on_hover_text("Taller").clicked() && rows < layout::MAX_ROWS {
        actions.push(Action::Span(k, [cols, rows + 1]));
    }
    if child.small_button("h-").on_hover_text("Shorter").clicked() && rows > 1 {
        actions.push(Action::Span(k, [cols, rows - 1]));
    }
    if child.small_button("w+").on_hover_text("Wider").clicked() && cols < columns {
        actions.push(Action::Span(k, [cols + 1, rows]));
    }
    if child.small_button("w-").on_hover_text("Narrower").clicked() && cols > 1 {
        actions.push(Action::Span(k, [cols - 1, rows]));
    }
    if child.small_button(">").on_hover_text("Move later").clicked() {
        actions.push(Action::Move { from: k, to: k + 1 });
    }
    if child.small_button("<").on_hover_text("Move earlier").clicked() && k > 0 {
        actions.push(Action::Move { from: k, to: k - 1 });
    }
}

fn default_title(w: &Widget) -> String {
    match w.kind {
        Kind::Value | Kind::Gauge | Kind::Light | Kind::Stat | Kind::Bar | Kind::Timeline => w.channel.clone().unwrap_or_default(),
        Kind::Table | Kind::Plot => w.channels.join(", "),
        Kind::Alarms => tr("Limits").into(),
        Kind::Attitude => tr("Attitude").into(),
        Kind::Map => tr("Ground track").into(),
        Kind::Trajectory => tr("Trajectory").into(),
        Kind::Globe => tr("Orbit").into(),
        Kind::Camera => "Camera".into(),
        Kind::Schematic | Kind::System => String::new(),
        Kind::Text => String::new(),
        Kind::Clock => String::new(),
        Kind::Horizon => tr("Attitude").into(),
        Kind::Sky => "Sky".into(),
        Kind::Laps => tr("Laps").into(),
        Kind::Status => "Status".into(),
        Kind::Log => tr("Run log").into(),
    }
}

fn widget(ui: &mut egui::Ui, cx: &Ctx<'_>, w: &Widget, rect: Rect, key: (usize, usize), state: &mut DashState) {
    let p = pal();
    let (rounding, titles, hints) = {
        let st = STYLE.read().unwrap();
        (st.rounding, st.titles, st.hints)
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, rounding, p.panel);
    painter.rect_stroke(rect, rounding, Stroke::new(1.0, p.grid), egui::StrokeKind::Inside);
    let title = w.title.clone().unwrap_or_else(|| default_title(w));
    // Small widgets give up their padding before they give up their content.
    let mut body = rect.shrink(if rect.width() < 120.0 || rect.height() < 70.0 { 3.0 } else { 8.0 });
    if titles && !title.is_empty() && w.kind != Kind::Text && body.height() > 44.0 {
        // The title as written, in bold: it names the panel, so it reads first. Not capitals,
        // which slow reading and say nothing more.
        painter.text(body.min, Align2::LEFT_TOP, title, bold(12.5), p.text.gamma_multiply(0.88));
        body.min.y += 21.0 * STYLE.read().unwrap().text_scale;
    }
    if body.width() < 8.0 || body.height() < 8.0 {
        return;
    }
    // Places that open a channel's detail when clicked: a row of a table, or the whole of a
    // one-channel widget.
    let mut hits: Vec<(Rect, String)> = Vec::new();
    match w.kind {
        Kind::Value => value(&painter, cx, w, body),
        Kind::Gauge => gauge(&painter, cx, w, body),
        Kind::Light => light(&painter, cx, w, body),
        Kind::Table => hits = table(&painter, cx, w, body),
        Kind::Status => status(ui, &painter, w, body, key, state),
        Kind::Alarms => alarms(&painter, cx, body),
        Kind::Text => {
            painter.text(
                body.left_center(),
                Align2::LEFT_CENTER,
                w.text.as_deref().unwrap_or(""),
                prop(18.0),
                p.text,
            );
        }
        Kind::Plot => plot(ui, cx, w, body, key, state),
        Kind::Camera => camera(ui, w, body, state),
        Kind::Schematic => schematic(&painter, cx, w, body),
        Kind::System => {
            let path = w.system.clone().unwrap_or_default();
            let edit = state.editing;
            let view = state
                .systems
                .entry(key)
                .or_insert_with(|| crate::sysview::SysView::load(&path, w.place.clone()));
            // In edit mode the widget's own bar sits on top: leave it room.
            let area = if edit {
                Rect::from_min_max(body.min + Vec2::new(0.0, 22.0), body.max)
            } else {
                body
            };
            crate::sysview::draw(ui, cx, area, edit, key, view);
        }
        Kind::Stat => stat(&painter, cx, w, body),
        Kind::Bar => bar(&painter, cx, w, body),
        Kind::Timeline => timeline(&painter, cx, w, body, if cx.analyze() { state.range_s } else { None }),
        Kind::Map => mapview::map(ui, &painter, cx, w, body, key, state),
        Kind::Laps => lapview::laps_widget(ui, &painter, cx, w, body, key, state),
        Kind::Log => logview::log_widget(ui, cx, body, key, state),
        Kind::Clock => clocks(&painter, cx, w, body),
        Kind::Horizon => horizon(&painter, cx, w, body),
        Kind::Sky => sky(&painter, cx, w, body),
        Kind::Attitude | Kind::Trajectory | Kind::Globe => {
            // Fixed while operating. Analysing, drag turns the view and scroll zooms.
            let id = ui.scope_id().with(("cam", key.0, key.1));
            let resp = ui.interact(body, id, if cx.analyze() { Sense::drag() } else { Sense::hover() });
            let cam = state.cameras.entry(key).or_insert_with(|| match w.kind {
                Kind::Globe => Camera::new(-40.0, 25.0, 2.7),
                Kind::Trajectory => Camera::new(-35.0, 22.0, 3.2),
                _ => Camera::new(-30.0, 18.0, 4.2),
            });
            // Operating, the globe turns to keep the spacecraft facing the screen, as an
            // operator wants. Analysing, it stays where it is put, starting from there.
            if w.kind == Kind::Globe && !cx.analyze() {
                let at = |n: &Option<String>| n.as_deref().and_then(|n| cx.latest(n)).map(|s| s.1).filter(|v| v.is_finite());
                if let (Some(lat), Some(lon)) = (at(&w.lat), at(&w.lon)) {
                    cam.yaw = (lon + 90.0).to_radians();
                    cam.pitch = lat.clamp(-60.0, 60.0).to_radians();
                }
            }
            if resp.dragged() {
                let d = resp.drag_delta();
                cam.orbit(d.x as f64, d.y as f64);
            }
            if resp.hovered() && cx.analyze() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    cam.zoom((1.0 - scroll as f64 * 0.002).clamp(0.8, 1.25), 1.6, 40.0);
                }
            }
            let cam = *cam;
            match w.kind {
                Kind::Attitude => {
                    let mesh = w.model.as_deref().filter(|m| is_model_file(m)).map(|path| {
                        state
                            .meshes
                            .entry(path.to_string())
                            .or_insert_with(|| mesh::load(std::path::Path::new(path)))
                            .clone()
                    });
                    for part in w.parts.iter().filter(|p| p.is_file()) {
                        state
                            .meshes
                            .entry(part.shape.clone())
                            .or_insert_with(|| mesh::load(std::path::Path::new(&part.shape)));
                    }
                    attitude(&painter, cx, w, body, cam, mesh, &state.meshes)
                }
                Kind::Trajectory => trajview::trajectory(ui, &painter, cx, w, body, cam, key, state),
                _ => globe(&painter, cx, w, body, cam),
            }
            let flat = w.kind == Kind::Trajectory && (w.side != state.side_views.contains(&key));
            if hints && cx.analyze() && body.width() > 220.0 && !flat {
                painter.text(body.right_top(), Align2::RIGHT_TOP, tr("drag to turn, scroll to zoom"), prop(10.0), p.dim);
            }
        }
    }
    // A one-channel widget opens its channel's detail anywhere on it.
    if matches!(w.kind, Kind::Value | Kind::Gauge | Kind::Light | Kind::Stat | Kind::Bar) {
        if let Some(ch) = &w.channel {
            hits.push((body, ch.clone()));
        }
    }
    // A widget whose channels have all stopped while others carry on: a dashed edge and how
    // long it has been, so an old value isn't read as a live one (Open MCT does the same).
    let reads = !matches!(
        w.kind,
        Kind::Text | Kind::Clock | Kind::Status | Kind::Log | Kind::Alarms | Kind::Timeline | Kind::Camera | Kind::System
    );
    if reads {
        if let Some(age) = stale_age(cx, w) {
            dashed(&painter, rect, Stroke::new(1.5, p.text.gamma_multiply(0.7)));
            label_on(
                &painter,
                rect.right_top() + Vec2::new(-6.0, 5.0),
                Align2::RIGHT_TOP,
                format!("no data for {}", age_text(age)),
                prop(11.0),
                Color32::WHITE,
            );
        }
    }
    // Click a value for its history and limits: the detail view, as Open MCT and ISA-101's
    // level 4 have it. Not while editing, when a click picks the widget up.
    if !state.editing && !hits.is_empty() {
        let id = ui.scope_id().with(("inspect", key.0, key.1));
        let resp = ui.interact(body, id, Sense::click());
        if let Some(pos) = resp.hover_pos() {
            if let Some((hr, _)) = hits.iter().find(|h| h.0.contains(pos)) {
                painter.rect_stroke(hr.expand(1.0), 2.0, Stroke::new(1.0, p.dim.gamma_multiply(0.6)), egui::StrokeKind::Inside);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some((_, ch)) = hits.iter().find(|h| h.0.contains(pos)) {
                    state.inspect = Some((cx.number, ch.clone()));
                }
            }
        }
    }
}

/// How long a channel may go without a sample before it counts as quiet, from its usual gap
/// between samples: three gaps, and never less than 2 s.
fn quiet_after(gap: Option<f64>) -> f64 {
    gap.filter(|g| g.is_finite() && *g > 0.0).map_or(2.0, |g| (3.0 * g).max(2.0))
}

/// Seconds since the newest sample of a widget's channels, when every one of them has gone
/// quiet while the rest of the stream carries on: a sensor or packet that stopped. A channel
/// counts as quiet after three of its usual gaps between samples, and never before 2 s. None
/// while any of them is fresh, or for a widget with no channels.
fn stale_age(cx: &Ctx<'_>, w: &Widget) -> Option<f64> {
    let all: Vec<&str> = cx.hello.channels.iter().map(|c| c.name.as_str()).collect();
    let mut youngest: Option<f64> = None;
    for n in w.channel_names(&all) {
        let Some(i) = cx.ch(&n) else { continue };
        if cx.at(i).is_none() {
            continue;
        }
        let age = quiet_for(cx, i)?;
        youngest = Some(youngest.map_or(age, |y: f64| y.min(age)));
    }
    youngest
}

/// Seconds since channel `i`'s last sample, if it has gone quiet (see `quiet_after`).
fn quiet_for(cx: &Ctx<'_>, i: usize) -> Option<f64> {
    let (t, _, _) = cx.at(i)?;
    let gap = cx.m.rings.get(i).and_then(|r| {
        let h = r.head();
        (h >= 2)
            .then(|| r.get(h - 1).zip(r.get(h - 2)).map(|(a, b)| (a.0 - b.0) as f64 / 1e6))
            .flatten()
    });
    let age = (cx.reading_us() - t).max(0) as f64 / 1e6;
    (age > quiet_after(gap)).then_some(age)
}

/// The overview: a tile per page with its worst limit state. In limits, a tile is quiet: the
/// page name and "in limits" in grey. Out of limits, it takes the colour of the level, names
/// the channels, and moves to the front. Clicking a tile opens the page.
fn status(ui: &mut egui::Ui, painter: &egui::Painter, w: &Widget, r: Rect, key: (usize, usize), state: &mut DashState) {
    let p = pal();
    // `channels` here names pages, to show only those. Overview pages don't get a tile.
    let mut tiles: Vec<(String, u8, Vec<String>)> = state
        .rollup
        .iter()
        .filter(|t| !t.3 && (w.channels.is_empty() || w.channels.iter().any(|c| c.eq_ignore_ascii_case(&t.0))))
        .map(|t| (t.0.clone(), t.1, t.2.clone()))
        .collect();
    if tiles.is_empty() {
        painter.text(r.center(), Align2::CENTER_CENTER, "no pages to show", prop(12.0), p.dim);
        return;
    }
    // Worst first; pages in limits keep their order.
    tiles.sort_by_key(|t| std::cmp::Reverse(t.1));
    let n = tiles.len();
    let cols = ((r.width() / 190.0).floor() as usize).clamp(1, n);
    let rows = n.div_ceil(cols);
    let gap = 6.0;
    let tw = (r.width() - gap * (cols as f32 - 1.0)) / cols as f32;
    let th = ((r.height() - gap * (rows as f32 - 1.0)) / rows as f32).min(110.0);
    let id = ui.scope_id().with(("status", key.0, key.1));
    let resp = ui.interact(r, id, Sense::click());
    for (k, (name, level, out)) in tiles.iter().enumerate() {
        let (c, row) = (k % cols, k / cols);
        let t = Rect::from_min_size(
            Pos2::new(r.min.x + c as f32 * (tw + gap), r.min.y + row as f32 * (th + gap)),
            Vec2::new(tw, th),
        );
        let colour = level_color(*level);
        let hovered = resp.hover_pos().is_some_and(|q| t.contains(q));
        let edge = if *level > 0 {
            colour
        } else if hovered {
            p.dim
        } else {
            p.grid
        };
        painter.rect(
            t,
            3.0,
            p.background,
            Stroke::new(if *level > 0 { 2.0 } else { 1.0 }, edge),
            egui::StrokeKind::Inside,
        );
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let inner = t.shrink(8.0);
        painter.text(inner.left_top(), Align2::LEFT_TOP, name, bold(13.0), p.text);
        let (word, wc) = match level {
            0 => ("in limits".to_string(), p.dim),
            1 => (format!("WARN  {}", out.len()), colour),
            _ => (format!("ALARM  {}", out.len()), colour),
        };
        painter.text(inner.left_top() + Vec2::new(0.0, 20.0), Align2::LEFT_TOP, word, prop(12.0), wc);
        if *level > 0 && inner.height() > 52.0 {
            let lines = ((inner.height() - 40.0) / 15.0).floor().max(0.0) as usize;
            for (j, ch) in out.iter().take(lines).enumerate() {
                let t = fit_text(ch, inner.width(), |s| text_w(painter, s, &prop(11.0)));
                painter.text(
                    inner.left_top() + Vec2::new(0.0, 40.0 + j as f32 * 15.0),
                    Align2::LEFT_TOP,
                    t,
                    prop(11.0),
                    p.text,
                );
            }
        }
        if resp.clicked() && resp.interact_pointer_pos().is_some_and(|q| t.contains(q)) {
            state.goto = Some(name.clone());
        }
    }
}

/// What to show for one channel: text, unit, colour, and whether there is data at all.
struct Shown {
    text: String,
    /// As printed: °C, not degC.
    unit: String,
    color: Color32,
    value: Option<f64>,
    state: Option<String>,
    limit: Option<LimitSpec>,
    /// Decimal places the value is shown with, for scales and ends that go with it.
    decimals: Option<u8>,
}

fn shown(cx: &Ctx<'_>, w: &Widget, name: &str) -> Shown {
    let p = pal();
    let Some(i) = cx.ch(name) else {
        return Shown {
            text: "no such channel".into(),
            unit: String::new(),
            color: p.bad,
            value: None,
            state: None,
            limit: None,
            decimals: None,
        };
    };
    let info = &cx.hello.channels[i];
    let Some((t, v, q)) = cx.at(i) else {
        return Shown {
            text: "no data".into(),
            unit: view::unit(&info.unit),
            color: p.dim,
            value: None,
            state: None,
            limit: info.limit,
            decimals: info.decimals,
        };
    };
    // Display unit: only if the conversion is known. Otherwise the channel's own unit, unchanged.
    // A converted value loses the channel's own precision: its decimals belong to the old unit.
    let to = display_unit(w, &info.unit);
    let (shown_v, unit, own) = match (to != info.unit)
        .then(|| layout::convert(v, &info.unit, &to).map(|c| (c, to.clone())))
        .flatten()
    {
        Some((c, u)) => (c, u, None),
        None => (v, info.unit.clone(), info.decimals),
    };
    let decimals = w.decimals.or(own);
    let level = cx.level(i);
    let color = match view::value_level(v, q, cx.reading_us() - t) {
        view::Level::Bad => p.bad,
        view::Level::Dim => p.dim,
        // In range and quiet: plain text. Colour is kept for what needs attention.
        _ if info.limit.is_some() && level == 0 && STYLE.read().unwrap().quiet => p.text,
        _ if info.limit.is_some() => level_color(level),
        view::Level::Warn => p.warn,
        _ => p.text,
    };
    // Converted, the value and its limits are both in the unit shown, so a dial's bands and
    // its needle agree.
    let converted = unit != info.unit;
    let conv = |x: f64| {
        if converted {
            layout::convert(x, &info.unit, &unit).unwrap_or(x)
        } else {
            x
        }
    };
    let limit = info.limit.map(|l| downrange_core::limits::LimitSpec {
        alarm_low: l.alarm_low.map(conv),
        warn_low: l.warn_low.map(conv),
        warn_high: l.warn_high.map(conv),
        alarm_high: l.alarm_high.map(conv),
        hysteresis: (conv(l.hysteresis) - conv(0.0)).abs(),
        ..l
    });
    Shown {
        text: view::number(shown_v, decimals),
        unit: view::unit(&unit),
        color,
        value: Some(shown_v),
        state: info.state_name(v).map(view::state),
        limit,
        decimals,
    }
}

fn value(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let s = shown(cx, w, w.channel.as_deref().unwrap_or(""));
    // As large as the box allows, by height and by the width the text needs.
    let longest = s.state.as_ref().map_or(s.text.len(), |n| n.len()).max(3) as f32;
    // The caption line under the value has its own strip, so larger text never runs into it.
    let ts = STYLE.read().unwrap().text_scale.max(1.0);
    // A box too short for both lines shows only the big one.
    let caption = r.height() >= 15.0 * ts + 18.0;
    let top = if caption {
        Rect::from_min_max(r.min, Pos2::new(r.max.x, r.max.y - 15.0 * ts))
    } else {
        r
    };
    let big = (top.height() * 0.75).min(r.width() / (longest * 0.68)).clamp(10.0, 110.0) / ts;
    match &s.state {
        // A state is its name. The number behind it is in the channel's tooltip and tables.
        Some(name) => {
            painter.text(r.center(), Align2::CENTER_CENTER, name, prop(big * 0.9), s.color);
        }
        None => {
            painter.text(top.center(), Align2::CENTER_CENTER, &s.text, mono(big), s.color);
            if caption {
                painter.text(r.center_bottom(), Align2::CENTER_BOTTOM, &s.unit, prop(12.0), p.dim);
            }
        }
    }
}

fn light(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let s = shown(cx, w, w.channel.as_deref().unwrap_or(""));
    let color = match (s.value, s.limit) {
        (None, _) => p.dim,
        // A lamp is the one place "good" is shown in colour: that is what a lamp is for.
        (Some(_), Some(_)) if s.color == p.text => p.good,
        (Some(_), Some(_)) => s.color,
        (Some(v), None) => {
            if v != 0.0 && v.is_finite() {
                p.good
            } else {
                p.grid
            }
        }
    };
    let radius = (r.height().min(r.width()) * 0.28).max(6.0);
    let c = Pos2::new(r.center().x, r.center().y - 6.0);
    painter.circle_filled(c, radius, color);
    painter.circle_stroke(c, radius, Stroke::new(1.0, p.dim));
    let label = s.state.unwrap_or(format!("{} {}", s.text, s.unit));
    painter.text(r.center_bottom(), Align2::CENTER_BOTTOM, label.trim(), mono(11.0), p.dim);
}

fn arc(painter: &egui::Painter, c: Pos2, radius: f32, a0: f32, a1: f32, stroke: Stroke) {
    let n = (((a1 - a0).abs() / 0.08).ceil() as usize).max(2);
    let pts: Vec<Pos2> = (0..=n)
        .map(|k| {
            let a = a0 + (a1 - a0) * k as f32 / n as f32;
            Pos2::new(c.x + radius * a.cos(), c.y - radius * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(pts, stroke));
}

fn gauge(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let s = shown(cx, w, w.channel.as_deref().unwrap_or(""));
    // Dial range: given, or from the limit bands with a margin, or around the value.
    let bands: Vec<f64> = s
        .limit
        .iter()
        .flat_map(|l| [l.alarm_low, l.warn_low, l.warn_high, l.alarm_high])
        .flatten()
        .collect();
    let (mut lo, mut hi) = match (bands.iter().copied().reduce(f64::min), bands.iter().copied().reduce(f64::max)) {
        (Some(a), Some(b)) if b > a => {
            // Limits on one side only: leave more room on the open side, where the value normally sits.
            let l = s.limit.unwrap_or_default();
            let low_only = l.warn_high.is_none() && l.alarm_high.is_none();
            let high_only = l.warn_low.is_none() && l.alarm_low.is_none();
            (
                a - (b - a) * if high_only { 1.5 } else { 0.25 },
                b + (b - a) * if low_only { 1.5 } else { 0.25 },
            )
        }
        (Some(a), _) => (a - a.abs().max(1.0) * 0.5, a + a.abs().max(1.0) * 0.5),
        _ => match s.value.filter(|v| v.is_finite()) {
            Some(v) => (v - v.abs().max(1.0), v + v.abs().max(1.0)),
            None => (0.0, 1.0),
        },
    };
    // Keep the needle on the dial when a one-sided limit leaves the value outside the guessed range.
    if let Some(v) = s.value.filter(|v| v.is_finite()) {
        if w.min.is_none() && v < lo {
            lo = v - (hi - v) * 0.1;
        }
        if w.max.is_none() && v > hi {
            hi = v + (v - lo) * 0.1;
        }
    }
    let lo = w.min.unwrap_or(lo);
    let hi = w.max.unwrap_or(hi).max(lo + 1e-12);
    // The readout sits under the dial, below the ends of the arc, where the needle never goes.
    let size = ((r.width().min(r.height())) * 0.13).clamp(11.0, 26.0);
    let radius = (r.width() * 0.46).min((r.height() - size - 10.0) / 1.5).max(12.0) - 4.0;
    let c = Pos2::new(r.center().x, r.min.y + radius + 6.0);
    // 240 degree sweep, from lower left to lower right.
    let (start, sweep) = (210f32.to_radians(), -240f32.to_radians());
    let angle = |v: f64| start + sweep * (((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32);
    let band = |a: f64, b: f64, color: Color32| {
        if b > a {
            arc(painter, c, radius, angle(a), angle(b), Stroke::new(5.0, color));
        }
    };
    band(lo, hi, p.grid);
    if let Some(l) = s.limit {
        let (al, wl) = (l.alarm_low.unwrap_or(f64::NEG_INFINITY), l.warn_low.unwrap_or(f64::NEG_INFINITY));
        let (wh, ah) = (l.warn_high.unwrap_or(f64::INFINITY), l.alarm_high.unwrap_or(f64::INFINITY));
        // In limits is the normal case: shown, but quiet.
        band(wl.max(al).max(lo), wh.min(ah).min(hi), p.dim.gamma_multiply(0.75));
        band(al.max(lo), wl.min(hi), p.warn);
        band(wh.max(lo), ah.min(hi), p.warn);
        band(lo, al.min(hi), p.bad);
        band(ah.max(lo), hi, p.bad);
    }
    if let Some(v) = s.value.filter(|v| v.is_finite()) {
        let a = angle(v);
        let tip = Pos2::new(c.x + (radius - 2.0) * a.cos(), c.y - (radius - 2.0) * a.sin());
        painter.line_segment([c, tip], Stroke::new(2.0, s.color));
        painter.circle_filled(c, 3.0, s.color);
    }
    // The value, with its unit smaller beside it, centred under the dial.
    let at = Pos2::new(c.x, c.y + radius * 0.5 + 4.0);
    let value = painter.layout_no_wrap(s.state.clone().unwrap_or(s.text.clone()), mono(size), s.color);
    let unit = painter.layout_no_wrap(if s.state.is_some() { String::new() } else { s.unit.clone() }, prop(size * 0.5), p.dim);
    let gap = if unit.size().x > 0.0 { size * 0.25 } else { 0.0 };
    let x0 = at.x - (value.size().x + gap + unit.size().x) / 2.0;
    let unit_y = at.y + value.size().y - unit.size().y - size * 0.08;
    let reading = Rect::from_min_size(Pos2::new(x0, at.y), Vec2::new(value.size().x + gap + unit.size().x, value.size().y)).expand(3.0);
    painter.galley(Pos2::new(x0, at.y), value.clone(), s.color);
    painter.galley(Pos2::new(x0 + value.size().x + gap, unit_y), unit, p.dim);
    // The scale's ends, just outside the arc. In a small dial they would sit on the reading:
    // then the reading wins and the ends are left out.
    let end = |a: f32| Pos2::new(c.x + (radius + 2.0) * a.cos(), c.y - (radius + 2.0) * a.sin() + 4.0);
    let ends = Some(end_decimals(s.decimals, hi - lo));
    for (a, v) in [(start, lo), (start + sweep, hi)] {
        let g = painter.layout_no_wrap(view::number(v, ends), prop(10.0), p.dim);
        let at = Align2::CENTER_TOP.anchor_size(end(a), g.size());
        if !at.intersects(reading) && r.contains_rect(at) {
            painter.galley(at.min, g, p.dim);
        }
    }
}

fn table(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) -> Vec<(Rect, String)> {
    let mut hits = Vec::new();
    let p = pal();
    let names: Vec<String> = w
        .channels
        .iter()
        .flat_map(|pat| {
            let found = layout::expand(pat, cx.hello.channels.iter().map(|c| c.name.as_str()));
            if found.is_empty() {
                vec![pat.clone()]
            } else {
                found
            }
        })
        .collect();
    // Rows are as tall as the text needs, then grow to use the box: a table with room to
    // spare gets larger text, not a blank lower half. Never more than twice the base size.
    let ts = STYLE.read().unwrap().text_scale;
    let base = 16.0 * ts;
    let fit_base = ((r.height() / base).floor() as usize).max(1);
    // Width one row needs at the base size: the longest name, a value and a unit. A monospace
    // digit is 0.65 of the font size in B612, 7.8 points at 12.
    let longest = series_labels(cx, &names).iter().map(|l| l.chars().count()).max().unwrap_or(8) as f32;
    let need = (longest + 16.0) * 7.8 * ts;
    // The part of a column left for text once the range bar, if any, has its share.
    let text_part = |w: f32| if w > 240.0 { w - (w * 0.22).clamp(52.0, 120.0) } else { w };
    // Two columns of rows when there are more channels than fit in one, and both columns
    // have room for their text. With large text the second column waits for a wider box.
    let cols = if names.len() > fit_base && text_part(r.width() / 2.0) >= need {
        2
    } else {
        1
    };
    let per_col = names.len().div_ceil(cols).max(1);
    let grow = (r.height() / (per_col as f32 * base)).clamp(1.0, 2.0);
    let col_w = r.width() / cols as f32;
    let grow = grow.min((text_part(col_w) / need).max(1.0));
    // When width stops the text growing, spread the rows to use the height that is left.
    let row_h = (r.height() / per_col as f32).clamp(base * grow, base * grow * 1.6);
    let fit = ((r.height() / row_h).floor() as usize).max(1);
    let (name_size, unit_size, unit_w) = (12.0 * grow, 11.0 * grow, 48.0 * grow * ts);
    let labels = series_labels(cx, &names);
    for (k, name) in names.iter().enumerate().take(fit * cols) {
        let (col, row) = (k / fit, k % fit);
        let x0 = r.min.x + col as f32 * col_w;
        let y = r.min.y + row as f32 * row_h;
        hits.push((Rect::from_min_size(Pos2::new(x0, y), Vec2::new(col_w, row_h)), name.clone()));
        // The channel's own precision, or three significant figures: enough to act on, and the
        // digits that only flicker are gone.
        let mut plain = Widget::new(Kind::Value);
        plain.decimals = w.decimals;
        // `unit` on a table is a list, "ft, ft/s, g": each row in the first that its own unit
        // converts to, so two devices' readings line up. A row with none keeps its own.
        if let (Some(list), Some(i)) = (w.unit.as_deref(), cx.ch(name)) {
            let own = &cx.hello.channels[i].unit;
            plain.unit = list
                .split(',')
                .map(str::trim)
                .find(|u| !u.is_empty() && !own.is_empty() && layout::convert(1.0, own, u).is_some())
                .map(String::from);
        }
        let mut s = shown(cx, &plain, name);
        // A row whose channel has stopped: its value greyed, and how long, where the bar goes.
        let quiet = cx.ch(name).and_then(|i| quiet_for(cx, i));
        if quiet.is_some() {
            s.color = p.dim;
        }
        let short = cx.ch(name).map_or_else(
            || name.split_once('.').map_or(name.clone(), |(_, f)| f.to_string()),
            |_| labels[k].clone(),
        );
        // The name never runs under the value: in a box too narrow for both, it is cut short.
        let text_len = match &s.state {
            Some(st) => st.chars().count(),
            None => s.text.chars().count(),
        } as f32;
        let bar_space = if col_w > 240.0 { (col_w * 0.22).clamp(52.0, 120.0) } else { 0.0 };
        let value_left = x0 + col_w - bar_space - unit_w - 6.0 - text_len * 7.8 * grow * ts - 6.0;
        // Cut with "…" where the value starts, rather than chopped mid-letter.
        let room = (value_left - x0 - 4.0).max(8.0);
        let short = fit_text(&short, room, |t| text_w(painter, t, &prop(name_size)));
        painter.text(Pos2::new(x0, y), Align2::LEFT_TOP, short, prop(name_size), p.dim);
        // Where the value sits against its limits, at a glance: a track, the normal band, the
        // warning bands, and a marker. Only for channels that have limits, and only with room.
        let bar_w = if col_w > 240.0 { (col_w * 0.22).clamp(52.0, 120.0) } else { 0.0 };
        if let (true, Some(age)) = (bar_w > 0.0, quiet) {
            painter.text(
                Pos2::new(x0 + col_w - bar_w + 4.0, y + 2.0 * grow),
                Align2::LEFT_TOP,
                format!("no data {}", age_text(age)),
                prop(10.0 * grow.min(1.3)),
                p.text.gamma_multiply(0.8),
            );
        } else if let (true, Some(l), Some(v)) = (bar_w > 0.0, s.limit, s.value) {
            let edges = [l.alarm_low, l.warn_low, l.warn_high, l.alarm_high];
            let lo = edges.iter().flatten().fold(f64::MAX, |a, b| a.min(*b));
            let hi = edges.iter().flatten().fold(f64::MIN, |a, b| a.max(*b));
            // One-sided limits: the scale starts at zero, or at the value if it is below zero.
            let (lo, hi) = if l.alarm_low.or(l.warn_low).is_none() {
                (v.min(0.0).min(lo), hi)
            } else if l.alarm_high.or(l.warn_high).is_none() {
                (lo, v.max(hi))
            } else {
                (lo, hi)
            };
            let span = (hi - lo).abs().max(1e-9);
            let (a, b) = (lo - 0.12 * span, hi + 0.12 * span);
            let bar = Rect::from_min_size(Pos2::new(x0 + col_w - bar_w, y + row_h * 0.3), Vec2::new(bar_w - 4.0, row_h * 0.4));
            let at = |q: f64| bar.min.x + (((q - a) / (b - a)).clamp(0.0, 1.0) as f32) * bar.width();
            painter.rect_filled(bar, 2.0, p.grid);
            let band = |from: f64, to: f64, c: Color32| {
                if to > from {
                    painter.rect_filled(Rect::from_min_max(Pos2::new(at(from), bar.min.y), Pos2::new(at(to), bar.max.y)), 0.0, c);
                }
            };
            band(a, l.alarm_low.unwrap_or(a), p.bad.gamma_multiply(0.45));
            band(
                l.alarm_low.unwrap_or(a),
                l.warn_low.unwrap_or(l.alarm_low.unwrap_or(a)),
                p.warn.gamma_multiply(0.45),
            );
            band(
                l.warn_high.unwrap_or(l.alarm_high.unwrap_or(b)),
                l.alarm_high.unwrap_or(b),
                p.warn.gamma_multiply(0.45),
            );
            band(l.alarm_high.unwrap_or(b), b, p.bad.gamma_multiply(0.45));
            let x = at(v);
            painter.line_segment(
                [Pos2::new(x, bar.min.y - 2.0), Pos2::new(x, bar.max.y + 2.0)],
                Stroke::new(2.5, if s.color == p.text { p.text } else { s.color }),
            );
        }
        let col_w = col_w - bar_w;
        let text = match &s.state {
            Some(st) => st.clone(),
            None => s.text.clone(),
        };
        painter.text(Pos2::new(x0 + col_w - unit_w - 6.0, y), Align2::RIGHT_TOP, text, mono(name_size), s.color);
        painter.text(Pos2::new(x0 + col_w - unit_w, y), Align2::LEFT_TOP, &s.unit, prop(unit_size), p.dim);
    }
    if names.len() > fit * cols {
        painter.text(
            r.right_bottom(),
            Align2::RIGHT_BOTTOM,
            format!("+{} more", names.len() - fit * cols),
            prop(10.0),
            p.dim,
        );
    }
    hits
}

fn alarms(painter: &egui::Painter, cx: &Ctx<'_>, r: Rect) {
    let p = pal();
    let ts = STYLE.read().unwrap().text_scale;
    // Characters of 11.5-point monospace that fit across the box.
    let name = |ch: u16| cx.hello.channels.get(ch as usize).map_or("?".into(), view::label);
    let unit = |ch: u16| cx.hello.channels.get(ch as usize).map_or(String::new(), |c| view::unit(&c.unit));
    let num = |ch: u16, v: f64| view::number(v, cx.hello.channels.get(ch as usize).and_then(|c| c.decimals));
    let mut y = r.min.y;
    let limited = cx.hello.channels.iter().filter(|c| c.limit.is_some()).count();
    if limited == 0 {
        painter.text(r.min, Align2::LEFT_TOP, "This mission sets no limits.", prop(12.0), p.dim);
        return;
    }
    if cx.m.alarms_active.is_empty() {
        painter.text(
            Pos2::new(r.min.x, y),
            Align2::LEFT_TOP,
            format!("All {limited} limited channels in range"),
            prop(13.0),
            p.text,
        );
        y += 20.0 * ts;
        // With nothing wrong, the useful question is what is nearest to going wrong.
        let mut near: Vec<(f64, String, String)> = Vec::new();
        for c in cx.hello.channels.iter() {
            let (Some(l), Some((_, v, _))) = (c.limit, cx.at(c.id as usize)) else {
                continue;
            };
            if !v.is_finite() {
                continue;
            }
            let edges = [
                (l.warn_low, "warn below"),
                (l.alarm_low, "alarm below"),
                (l.warn_high, "warn above"),
                (l.alarm_high, "alarm above"),
            ];
            let nearest = edges
                .iter()
                .filter_map(|(e, what)| e.map(|e| ((e - v).abs() / e.abs().max(1e-9), e, *what)))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((frac, edge, what)) = nearest {
                // How far there is to go, in the channel's own unit: "0.7 V to warn below 7.2".
                let short = view::label(c);
                let gap = format!("{} {}", view::number((edge - v).abs(), c.decimals), view::unit(&c.unit));
                let edge = short_num(edge);
                let rest = format!("{} to {what} {edge}", gap.trim());
                near.push((frac, short, rest));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !near.is_empty() && y + 30.0 * ts < r.max.y {
            painter.text(Pos2::new(r.min.x, y), Align2::LEFT_TOP, "nearest to a limit", prop(10.5), p.dim);
            y += 14.0 * ts;
            let font = prop(11.5);
            let name_w = near
                .iter()
                .map(|n| text_w(painter, &n.1, &font))
                .fold(0.0, f32::max)
                .min(r.width() * 0.45);
            for (frac, short, rest) in near.iter() {
                if y + 15.0 * ts > r.max.y {
                    break;
                }
                let colour = if *frac < 0.1 { p.warn } else { p.text };
                columns(
                    painter,
                    r,
                    y,
                    &[(short.clone(), name_w + 10.0, p.dim), (rest.clone(), 0.0, colour)],
                    &font,
                );
                y += 15.0 * ts;
            }
        }
    }
    // Three columns, each as wide as its widest entry: level or time, channel, the rest.
    let (font11, font12) = (prop(11.0), prop(12.0));
    let names: Vec<String> =
        cx.m.alarms_active
            .iter()
            .map(|a| a.channel)
            .chain(cx.m.alarm_log.iter().rev().take(12).map(|r| r.channel))
            .map(name)
            .collect();
    let name_w = names.iter().map(|n| text_w(painter, n, &font12)).fold(0.0, f32::max).min(r.width() * 0.4) + 10.0;
    let lvl_w = text_w(painter, "ALARM", &font12) + 10.0;
    let when_w =
        cx.m.alarm_log
            .iter()
            .rev()
            .take(12)
            .map(|rec| text_w(painter, &cx.when(rec.t_us), &font11))
            .fold(lvl_w - 10.0, f32::max)
            + 10.0;
    let lvl_w = lvl_w.max(when_w);
    for a in &cx.m.alarms_active {
        if y + 16.0 * ts > r.max.y {
            break;
        }
        let live = cx.at(a.channel as usize).map_or(a.value, |l| l.1);
        let colour = level_color(a.level);
        let rest = format!("{} {}  since {}", num(a.channel, live), unit(a.channel), cx.when(a.since_t_us));
        let level = limits::level_name(a.level).to_uppercase();
        columns(
            painter,
            r,
            y,
            &[(level, lvl_w, colour), (name(a.channel), name_w, colour), (rest, 0.0, colour)],
            &font12,
        );
        y += 16.0 * ts;
    }
    y += 6.0;
    painter.line_segment([Pos2::new(r.min.x, y), Pos2::new(r.max.x, y)], Stroke::new(1.0, p.grid));
    y += 4.0;
    // Newest change first.
    for rec in cx.m.alarm_log.iter().rev() {
        if y + 14.0 > r.max.y {
            break;
        }
        let colour = level_color(rec.to).gamma_multiply(0.85);
        let rest = format!(
            "{} -> {}  at {} {}",
            limits::level_name(rec.from),
            limits::level_name(rec.to),
            num(rec.channel, rec.value),
            unit(rec.channel)
        );
        columns(
            painter,
            r,
            y,
            &[
                (cx.when(rec.t_us), when_w, colour),
                (name(rec.channel), name_w, colour),
                (rest, 0.0, colour),
            ],
            &font11,
        );
        y += 14.0;
    }
}

/// Where a time axis starts and ends, and what it counts from. Worked out once per frame
/// from the data and the plan, never from the pointer: the axis does not move under the
/// operator's hand.
#[derive(Clone, Copy)]
struct TimeAxis {
    /// Ends of the axis, vehicle microseconds.
    x0: i64,
    x1: i64,
    /// T-0, when the console has one: the axis then reads T- and T+ seconds.
    origin: Option<i64>,
    /// Length, seconds.
    span: f64,
    /// Which run of a repeating plan this is.
    run: i64,
}

impl TimeAxis {
    fn for_widget(cx: &Ctx<'_>, w: &Widget, window_override: Option<f64>, first_us: Option<i64>) -> TimeAxis {
        let now = cx.now_us;
        let plan = cx.plan();
        let origin = plan.and_then(|p| p.t0_us(now));
        let run = plan.map_or(0, |p| p.cycle_of(now));
        if let (Some([a, b]), Some(o)) = (w.x_range, origin) {
            if b > a && window_override.is_none() {
                return TimeAxis {
                    x0: o + (a * 1e6) as i64,
                    x1: o + (b * 1e6) as i64,
                    origin,
                    span: b - a,
                    run,
                };
            }
        }
        let window = window_override.or(w.window_s).unwrap_or(60.0).max(0.5);
        let wus = (window * 1e6) as i64;
        // Where this run's data begins: the plan's first step, else the oldest sample shown.
        let start = plan
            .and_then(|p| Some(p.t0_us(now)? + (p.steps.first().map_or(0.0, |s| s.at.min(0.0)) * 1e6) as i64))
            .filter(|s| *s <= now)
            .or(first_us)
            .unwrap_or(now - wus);
        // Fill from the left, then move on, as a strip chart does. The data never starts
        // squashed against the right-hand edge of an empty plot.
        let (x0, x1) = if now - start <= wus { (start, start + wus) } else { (now - wus, now) };
        TimeAxis {
            x0,
            x1,
            origin,
            span: window,
            run,
        }
    }

    /// Plot x of a vehicle time: seconds from T-0, or vehicle seconds.
    fn x(&self, t_us: i64) -> f64 {
        (t_us - self.origin.unwrap_or(0)) as f64 * 1e-6
    }

    /// A moment on this axis to the hundredth of a second: T+26.60 s, or 26.60 s with no T-0.
    fn at_text(&self, x: f64) -> String {
        match self.origin {
            Some(_) if x < 0.0 => format!("T-{:.2} s", -x),
            Some(_) => format!("T+{x:.2} s"),
            None => format!("{x:.2} s"),
        }
    }

    fn tick(&self, x: f64) -> String {
        match self.origin {
            Some(_) => ops::fmt_axis(x, self.span),
            None if self.span > 1200.0 => format!("{:.0} min", x / 60.0),
            None => format!("{x:.0} s"),
        }
    }
}

/// Grid lines at round steps, each one labelled: at least 56 points apart on a time axis and
/// 19 on a value axis, so a plot of ordinary height has five to ten values up its side.
fn round_marks(input: egui_plot::GridInput, time: bool) -> Vec<GridMark> {
    let (lo, hi) = input.bounds;
    let span = (hi - lo).abs().max(1e-12);
    // The spacer is told the data size of 8 points.
    let per_point = input.base_step_size / 8.0;
    let (min_px, most) = if time { (56.0, 8.0) } else { (19.0, 10.0) };
    let want = (per_point * min_px).max(span / most);
    let major = if time {
        [
            0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0, 21600.0, 43200.0,
            86400.0,
        ]
        .into_iter()
        .find(|s| *s >= want)
        .unwrap_or(86400.0)
    } else {
        let mag = 10f64.powf(want.log10().floor());
        [1.0, 2.0, 2.5, 5.0, 10.0]
            .into_iter()
            .map(|k| k * mag)
            .find(|s| *s >= want)
            .unwrap_or(10.0 * mag)
    };
    // Only the labelled lines: a finer grid behind a small plot is clutter.
    let mut out = Vec::new();
    let mut k = (lo / major).ceil() as i64;
    while (k as f64) * major <= hi + major * 1e-9 && out.len() < 200 {
        let v = k as f64 * major;
        out.push(GridMark {
            value: if v.abs() < major * 1e-9 { 0.0 } else { v },
            step_size: major,
        });
        k += 1;
    }
    out
}

/// A reading for a plot label: as many digits as a glance needs. 2269, 76.8, 0.452.
fn plot_num(v: f64) -> String {
    let a = v.abs();
    if !v.is_finite() {
        "--".into()
    } else if a >= 1000.0 {
        format!("{v:.0}")
    } else if a >= 100.0 {
        format!("{v:.1}")
    } else if a >= 1.0 {
        format!("{v:.2}")
    } else {
        short_num(v)
    }
}

/// What a plot label says for a channel: its state name, or its value and unit.
fn plot_reading(cx: &Ctx<'_>, w: &Widget, name: &str) -> String {
    let s = shown(cx, w, name);
    match (s.state, s.value, s.decimals) {
        (Some(st), _, _) => st,
        // A float with no precision of its own: as many digits as a glance needs.
        (None, Some(v), None) if w.unit.is_none() => format!("{} {}", plot_num(v), s.unit),
        _ => format!("{} {}", s.text.trim(), s.unit),
    }
}

/// A number without trailing zeros: 1800, 0.45, 2.5e-5.
fn short_num(v: f64) -> String {
    if v != 0.0 && (v.abs() < 1e-3 || v.abs() >= 1e7) {
        return format!("{v:.2e}");
    }
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// Decimal places that tell a scale's marks apart, for a scale `span` wide.
fn nice_decimals(span: f64) -> u8 {
    let step = nice_step(span, 5.0);
    (-step.log10().floor()).clamp(0.0, 6.0) as u8
}

/// Decimal places for the ends of a scale: no more than the span needs, and no more than the
/// channel resolves.
fn end_decimals(own: Option<u8>, span: f64) -> u8 {
    let nice = nice_decimals(span);
    own.map_or(nice, |d| d.min(nice))
}

/// A round step for about `n` divisions of `span`.
fn nice_step(span: f64, n: f64) -> f64 {
    let raw = (span / n).abs().max(1e-12);
    let mag = 10f64.powf(raw.log10().floor());
    let f = raw / mag;
    mag * if f < 1.5 {
        1.0
    } else if f < 3.5 {
        2.0
    } else if f < 7.5 {
        5.0
    } else {
        10.0
    }
}

/// The value range a plot shows: fixed if the layout says so, otherwise what the data and
/// the limits have needed so far this run, rounded out to whole steps. It only ever grows
/// within a run, so the scale stays put while it is read.
#[allow(clippy::too_many_arguments)]
fn y_range(
    cx: &Ctx<'_>,
    w: &Widget,
    names: &[String],
    axis: &TimeAxis,
    key: (usize, usize),
    state: &mut DashState,
    tf: &dyn Fn(f64) -> f64,
    cvt: &dyn Fn(usize, f64) -> f64,
) -> (f64, f64) {
    if let (Some(a), Some(b)) = (w.min, w.max) {
        if b > a {
            return (tf(a), tf(b));
        }
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (si, name) in names.iter().enumerate() {
        let Some(i) = cx.ch(name) else { continue };
        let Some(ring) = cx.m.rings.get(i) else { continue };
        let from = ring.lower_bound(axis.x0);
        let to = ring.lower_bound(cx.now_us.min(axis.x1).saturating_add(1));
        let n = to.saturating_sub(from);
        let step = (n / 4000).max(1);
        let mut k = from;
        while k < to {
            if let Some((_, v, _)) = ring.get(k) {
                let v = tf(cvt(si, v));
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            k += step;
        }
        // One channel: its limit lines belong on the scale too.
        if names.len() == 1 {
            if let Some(l) = cx.hello.channels[i].limit {
                for v in [l.alarm_low, l.warn_low, l.warn_high, l.alarm_high].into_iter().flatten() {
                    lo = lo.min(tf(v));
                    hi = hi.max(tf(v));
                }
            }
        }
    }
    if let Some(a) = w.min {
        lo = tf(a);
    }
    if let Some(b) = w.max {
        hi = tf(b);
    }
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0);
    }
    if hi - lo < 1e-9 {
        let pad = lo.abs().max(1.0) * 0.1;
        lo -= pad;
        hi += pad;
    }
    let step = nice_step(hi - lo, 5.0);
    let (lo, hi) = (
        if w.min.is_some() { lo } else { (lo / step).floor() * step },
        if w.max.is_some() { hi } else { (hi / step).ceil() * step },
    );
    let e = state.yrange.entry(key).or_insert((axis.run, lo, hi));
    if e.0 != axis.run {
        *e = (axis.run, lo, hi);
    } else {
        e.1 = e.1.min(lo);
        e.2 = e.2.max(hi);
    }
    (e.1, e.2)
}

/// Channels against time. While operating nothing here moves except the data: the axes are
/// worked out from the plan and the data, every axis is labelled with what it measures, and
/// the plot ignores the pointer. In analysis mode the shared time cursor comes back.
fn plot(ui: &mut egui::Ui, cx: &Ctx<'_>, w: &Widget, r: Rect, key: (usize, usize), state: &mut DashState) {
    let p = pal();
    let names: Vec<String> = w
        .channels
        .iter()
        .flat_map(|pat| layout::expand(pat, cx.hello.channels.iter().map(|c| c.name.as_str())))
        .collect();
    let analyze = cx.analyze();
    let first_us = names
        .iter()
        .filter_map(|n| cx.ch(n))
        .filter_map(|i| cx.m.rings.get(i))
        .filter_map(|ring| ring.get(ring.first()).map(|x| x.0))
        .min();
    let axis = TimeAxis::for_widget(cx, w, if analyze { state.range_s } else { None }, first_us);
    let (t0, t1) = (axis.x0, axis.x1);
    let columns = (r.width() as usize).max(16);
    let hover = if analyze { state.hover.or(state.pin) } else { None };
    let units: Vec<String> = names
        .iter()
        .filter_map(|n| cx.ch(n))
        .map(|i| view::unit(&cx.hello.channels[i].unit))
        .collect();
    let mut unit = units.first().cloned().unwrap_or_default();
    let mut mixed = units.iter().any(|u| *u != unit);
    // Channels in different units of one quantity (ft and m, g and m/s^2) are drawn in one
    // unit, the widget's own or else the first channel's, so traces from two flight computers
    // can be laid over each other. Readings follow. A lone channel with limits stays as it is,
    // since its limit lines are in its own unit.
    let own: Vec<String> = names
        .iter()
        .map(|n| cx.ch(n).map(|i| cx.hello.channels[i].unit.clone()).unwrap_or_default())
        .collect();
    let target = own.first().map(|u| display_unit(w, u)).unwrap_or_default();
    let lone_with_limits = names.len() == 1 && cx.ch(&names[0]).is_some_and(|i| cx.hello.channels[i].limit.is_some());
    let froms: Vec<Option<String>> =
        if !target.is_empty() && !lone_with_limits && own.iter().all(|u| *u == target || layout::convert(1.0, u, &target).is_some()) {
            own.iter().map(|u| (*u != target).then(|| u.clone())).collect()
        } else {
            vec![None; names.len()]
        };
    let converting = froms.iter().any(Option::is_some);
    let wr = if converting {
        unit = view::unit(&target);
        mixed = false;
        Widget {
            unit: Some(target.clone()),
            ..w.clone()
        }
    } else {
        w.clone()
    };
    let cvt = move |k: usize, v: f64| match froms.get(k).and_then(|f| f.as_deref()) {
        Some(from) => layout::convert(v, from, &target).unwrap_or(v),
        None => v,
    };
    let labels = series_labels(cx, &names);
    // A column of names and newest values beside the plot, as on a launch console.
    let mut r = r;
    if w.values && r.width() > 330.0 {
        let col = Rect::from_min_size(r.min, Vec2::new((r.width() * 0.30).clamp(120.0, 220.0), r.height()));
        r.min.x = col.max.x + 6.0;
        let painter = ui.painter().with_clip_rect(col);
        let row = (15.0 * STYLE.read().unwrap().text_scale).max(11.0);
        let prefix = names
            .first()
            .and_then(|n| n.split_once('.'))
            .map(|x| format!("{}.", x.0))
            .filter(|pre| names.len() > 1 && names.iter().all(|n| n.starts_with(pre.as_str())));
        for (k, name) in names.iter().enumerate() {
            let y = col.min.y + k as f32 * row * 2.0;
            if y + row * 2.0 > col.max.y {
                break;
            }
            let s = shown(cx, &wr, name);
            let short = match (&prefix, cx.ch(name)) {
                (_, Some(_)) => labels[k].clone(),
                (Some(pre), None) => name.strip_prefix(pre.as_str()).unwrap_or(name).to_string(),
                (None, None) => name.clone(),
            };
            painter.circle_filled(Pos2::new(col.min.x + 4.0, y + row / 2.0), 3.5, series_color(k));
            painter.text(Pos2::new(col.min.x + 12.0, y), Align2::LEFT_TOP, short, prop(11.0), p.dim);
            let value = s.state.clone().unwrap_or_else(|| format!("{} {}", s.text.trim(), s.unit));
            painter.text(Pos2::new(col.max.x, y + row), Align2::RIGHT_TOP, value.trim(), mono(13.0), s.color);
        }
    }
    // Small: no axes, but the reading along the top stays, since it's what a small plot is
    // read for. Tiny: the trace alone.
    let small = r.width() < 200.0 || r.height() < 80.0;
    let tiny = r.width() < 110.0 || r.height() < 40.0;
    let head_h = if tiny {
        0.0
    } else if small {
        16.0
    } else {
        20.0
    } * STYLE.read().unwrap().text_scale;
    // A strip along the top for the unit and, with several channels, their names and values.
    let head = Rect::from_min_size(r.min, Vec2::new(r.width(), head_h));
    r.min.y = head.max.y;
    let logy = w.log;
    let tf = move |v: f64| if logy { v.max(1e-15).log10() } else { v };
    let (lo, hi) = y_range(cx, w, &names, &axis, key, state, &tf, &cvt);
    let tall = r.height() >= 150.0;
    let y_title = if tiny {
        String::new()
    } else if mixed {
        units.join(", ")
    } else {
        unit.clone()
    };
    let plan = cx.plan();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
    let mut plot = Plot::new(("dash-plot", key.0, key.1))
        .height(r.height())
        .width(r.width())
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
        .allow_axis_zoom_drag(false)
        .show_x(false)
        .show_y(false)
        .show_axes([!small, !small])
        // Level lines only: time is read off the axis, and upright lines behind a trace are noise.
        .show_grid([false, true])
        .x_grid_spacer(|g| round_marks(g, true))
        .y_grid_spacer(move |g| {
            if logy {
                egui_plot::log_grid_spacer(10)(g)
            } else {
                round_marks(g, false)
            }
        });
    // Tick labels closer together than egui_plot's default, so a narrow plot still has a few.
    // No axis titles: the ticks read T-15, T+0, and the unit sits above the value axis. The
    // value axis is as wide as its numbers and no wider.
    let x_hint = egui_plot::AxisHints::new_x()
        .formatter(move |m: GridMark, _| axis.tick(m.value))
        .label_spacing(46.0..=56.0);
    let y_hint = egui_plot::AxisHints::new_y()
        .min_thickness(26.0)
        .label_spacing(15.0..=18.0)
        .formatter(move |m: GridMark, _| {
            if !logy {
                short_num(m.value)
            } else if (m.value - m.value.round()).abs() < 1e-6 {
                format!("1e{:.0}", m.value)
            } else {
                String::new()
            }
        });
    plot = plot.custom_x_axes(vec![x_hint]).custom_y_axes(vec![y_hint]);
    let roomy = r.width() >= 460.0;
    let shown_plot = plot.show(&mut child, |pui| {
        pui.set_plot_bounds(PlotBounds::from_min_max([axis.x(t0), lo], [axis.x(t1), hi]));
        let (xa, xb) = (axis.x(t0), axis.x(t1));
        // The plan's steps, so a change in a trace can be read against what was happening.
        // Named along the bottom where there is room, never one name over another.
        if let (Some(pl), false) = (plan, small) {
            let px_per_s = r.width() as f64 / (xb - xa).max(1e-9);
            let mut free_from = f64::MIN;
            for (i, st) in pl.steps.iter().enumerate() {
                let Some(t) = pl.actual_start_us(i).or_else(|| pl.planned_start_us(i, cx.now_us)) else {
                    continue;
                };
                if t < t0 || t > t1 {
                    continue;
                }
                let x = axis.x(t);
                pui.vline(
                    VLine::new("", x)
                        .color(p.grid.gamma_multiply(1.6))
                        .style(LineStyle::dotted_loose())
                        .width(1.0),
                );
                let px = (x - xa) * px_per_s;
                let need = st.name.chars().count() as f64 * 6.0 + 10.0;
                if tall && roomy && px >= free_from && px + need < r.width() as f64 {
                    free_from = px + need;
                    pui.text(
                        Text::new("", PlotPoint::new(x, lo), egui::RichText::new(format!(" {}", st.name)).size(10.0))
                            .anchor(Align2::LEFT_BOTTOM)
                            .color(p.dim),
                    );
                }
            }
        }
        for (k, name) in names.iter().enumerate() {
            let Some(i) = cx.ch(name) else { continue };
            let Some(ring) = cx.m.rings.get(i) else { continue };
            let d = decimate::minmax(ring, t0, t1.min(cx.now_us), columns, i64::MAX);
            let shift = axis.origin.unwrap_or(0) as f64 * 1e-6;
            for seg in d.segments {
                let pts: Vec<[f64; 2]> = seg.into_iter().map(|q| [q[0] - shift, tf(cvt(k, q[1]))]).collect();
                pui.line(Line::new(name.clone(), pts).color(series_color(k)).width(line_width()));
            }
            // Where the trace is now: a dot. Its value is read in the strip over the plot, never
            // written over the data.
            if let Some((t, v, _)) = cx.at(i).filter(|l| l.0 >= t0 && l.0 <= t1) {
                pui.points(Points::new("", vec![[axis.x(t), tf(cvt(k, v))]]).radius(3.5).color(series_color(k)));
            }
            // Limits, when the plot is about one channel: what lies past a limit is faintly
            // shaded, each limit is a thin line, and its value is written at the right edge
            // unless another limit's label is already within a line of it.
            if names.len() == 1 {
                if let Some(l) = cx.hello.channels[i].limit {
                    let shade = |a: f64, b: f64, c: Color32| {
                        let (a, b) = (tf(a).clamp(lo, hi), tf(b).clamp(lo, hi));
                        if b > a {
                            Some(
                                egui_plot::Polygon::new("", vec![[xa, a], [xb, a], [xb, b], [xa, b]])
                                    .fill_color(c.gamma_multiply(0.10))
                                    .stroke(Stroke::NONE),
                            )
                        } else {
                            None
                        }
                    };
                    let (below, above) = (lo.min(-1e300), hi.max(1e300));
                    let regions = [
                        l.warn_low.map(|w| (l.alarm_low.unwrap_or(below).max(below), w, p.warn)),
                        l.alarm_low.map(|a| (below, a, p.bad)),
                        l.warn_high.map(|w| (w, l.alarm_high.unwrap_or(above), p.warn)),
                        l.alarm_high.map(|a| (a, above, p.bad)),
                    ];
                    for (a, b, c) in regions.into_iter().flatten() {
                        if let Some(poly) = shade(a, b, c) {
                            pui.polygon(poly);
                        }
                    }
                    let px_per_unit = r.height() as f64 / (hi - lo).max(1e-12);
                    let mut labelled: Vec<f64> = Vec::new();
                    for (v, c, word) in [
                        (l.alarm_high, p.bad, "alarm"),
                        (l.warn_high, p.warn, "warn"),
                        (l.warn_low, p.warn, "warn"),
                        (l.alarm_low, p.bad, "alarm"),
                    ] {
                        let Some(v) = v else { continue };
                        pui.hline(HLine::new("", tf(v)).color(c.gamma_multiply(0.7)).width(1.0));
                        let y = tf(v);
                        let free = labelled.iter().all(|o| (o - y).abs() * px_per_unit > 13.0);
                        if tall && free && y > lo && y < hi {
                            labelled.push(y);
                            pui.text(
                                Text::new(
                                    "",
                                    PlotPoint::new(xb, y),
                                    egui::RichText::new(format!("{word} {} {unit} ", short_num(v))).size(10.0),
                                )
                                .anchor(Align2::RIGHT_BOTTOM)
                                .color(c),
                            );
                        }
                    }
                }
            }
            for rec in cx.m.alarm_log.iter().filter(|a| a.channel as usize == i && a.t_us >= t0 && a.t_us <= t1) {
                pui.vline(VLine::new("", axis.x(rec.t_us)).color(level_color(rec.to)).width(1.0));
            }
        }
        for e in cx.m.events.iter().filter(|e| e.t_detect_us >= t0 && e.t_detect_us <= t1) {
            pui.vline(
                VLine::new("", axis.x(e.t_detect_us))
                    .color(p.estimated)
                    .style(LineStyle::dotted_dense())
                    .width(1.0),
            );
        }
        let hover_x = hover.map(|t| {
            pui.vline(VLine::new("", t).color(p.dim).width(1.0));
            pui.screen_from_plot(egui_plot::PlotPoint::new(t, 0.0)).x
        });
        let pointer = if analyze && pui.response().hovered() {
            pui.pointer_coordinate().map(|c| c.x)
        } else {
            None
        };
        let clicked = analyze && pui.response().clicked();
        (pointer, hover_x, clicked)
    });
    // The moment the readings are from, on the pointer line, so a number read off this
    // console says when it was.
    if let (Some(t), Some(x)) = (hover, shown_plot.inner.1) {
        let area = shown_plot.response.rect;
        if x >= area.min.x && x <= area.max.x {
            let painter = ui.painter().with_clip_rect(area);
            let text = axis.at_text(t);
            let galley = painter.layout_no_wrap(text, mono(10.5), p.text);
            let size = galley.size() + Vec2::new(6.0, 2.0);
            let left = if x + 4.0 + size.x <= area.max.x { x + 4.0 } else { x - 4.0 - size.x };
            let tag = Rect::from_min_size(Pos2::new(left, area.min.y + 2.0), size);
            painter.rect_filled(tag, 2.0, p.panel);
            painter.galley(tag.min + Vec2::new(3.0, 1.0), galley, p.text);
        }
    }
    // The unit, over the value axis.
    if !tiny {
        let painter = ui.painter().with_clip_rect(head);
        painter.text(head.left_top(), Align2::LEFT_TOP, &y_title, prop(10.5), p.dim);
        // One channel: its reading at the right of the strip, in the trace's colour.
        if names.len() == 1 && !w.values {
            let reading = plot_reading(cx, &wr, &names[0]);
            painter.text(head.right_top(), Align2::RIGHT_TOP, reading.trim(), mono(12.0), series_color(0));
        }
    }
    // Series names and their newest values along the top, when there is no column for them.
    // Names go first when they don't all fit; the values never do.
    if !tiny && names.len() > 1 && !w.values {
        let painter = ui.painter().with_clip_rect(head);
        // Just right of the unit, which sits over the value axis.
        let unit_w = painter.layout_no_wrap(y_title.clone(), prop(10.5), p.dim).size().x;
        let x_start = head.min.x + (unit_w + 14.0).max(26.0);
        let items: Vec<(String, String)> = names
            .iter()
            .enumerate()
            .map(|(k, name)| {
                let short = cx.ch(name).map_or_else(|| name.clone(), |_| labels[k].clone());
                (short, plot_reading(cx, &wr, name))
            })
            .collect();
        let width = |with_names: bool| -> f32 {
            items
                .iter()
                .map(|(n, v)| {
                    let name_w = if with_names {
                        painter.layout_no_wrap(n.clone(), prop(10.5), p.dim).size().x + 4.0
                    } else {
                        10.0
                    };
                    name_w + painter.layout_no_wrap(v.trim().to_string(), mono(10.5), p.text).size().x + 14.0
                })
                .sum()
        };
        let with_names = x_start + width(true) <= head.max.x;
        let mut x = x_start;
        for (k, (short, value)) in items.iter().enumerate() {
            let placed = if with_names {
                painter.text(Pos2::new(x, head.min.y), Align2::LEFT_TOP, short, prop(10.5), series_color(k))
            } else {
                // No room for names: a swatch in the series colour stands in, and the name is in
                // the plot's tooltip and its edit view.
                let sw = Rect::from_min_size(Pos2::new(x, head.min.y + 3.0), Vec2::new(6.0, 8.0));
                painter.rect_filled(sw, 1.0, series_color(k));
                sw
            };
            let placed = painter.text(
                Pos2::new(placed.max.x + 4.0, head.min.y),
                Align2::LEFT_TOP,
                value.trim(),
                mono(10.5),
                p.text,
            );
            x = placed.max.x + 14.0;
        }
    }
    if let Some(t) = shown_plot.inner.0 {
        state.hover_next = Some(t);
        if shown_plot.inner.2 {
            state.pin = Some(t);
        }
    }
}

/// Each series' short name. Two that would read the same, as the speed from two flight computers
/// does, get their packet's name in front.
fn series_labels(cx: &Ctx<'_>, names: &[String]) -> Vec<String> {
    let short: Vec<String> = names
        .iter()
        .map(|n| cx.ch(n).map_or_else(|| n.clone(), |i| view::label(&cx.hello.channels[i])))
        .collect();
    short
        .iter()
        .zip(names)
        .map(|(s, n)| {
            if short.iter().filter(|o| *o == s).count() > 1 {
                match n.split_once('.') {
                    Some((packet, _)) => format!("{} {}", view::tidy(packet), s.to_lowercase()),
                    None => s.clone(),
                }
            } else {
                s.clone()
            }
        })
        .collect()
}

/// A large value over a sparkline of the recent past.
fn stat(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let name = w.channel.as_deref().unwrap_or("");
    let s = shown(cx, w, name);
    let big = (r.height() * 0.30).clamp(14.0, 40.0);
    let text = s.state.clone().unwrap_or_else(|| s.text.clone());
    painter.text(r.left_top(), Align2::LEFT_TOP, &text, mono(big), s.color);
    if s.state.is_none() {
        painter.text(r.right_top() + Vec2::new(0.0, 4.0), Align2::RIGHT_TOP, &s.unit, prop(12.0), p.dim);
    }
    let area = Rect::from_min_max(Pos2::new(r.min.x, r.min.y + big * 1.25 + 4.0), r.max);
    if area.height() < 12.0 {
        return;
    }
    let pts = cx.series(name, Some(w.window_s.unwrap_or(60.0)), (area.width() as usize).max(8));
    if pts.len() < 2 {
        return;
    }
    let (lo, hi) = pts
        .iter()
        .filter(|q| q.1.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |a, q| (a.0.min(q.1), a.1.max(q.1)));
    if !(hi - lo).is_finite() {
        return;
    }
    let span = (hi - lo).max(1e-12);
    let (t0, t1) = (pts[0].0 as f64, pts[pts.len() - 1].0 as f64);
    let line: Vec<Pos2> = pts
        .iter()
        .filter(|q| q.1.is_finite())
        .map(|q| {
            Pos2::new(
                area.min.x + ((q.0 as f64 - t0) / (t1 - t0).max(1.0)) as f32 * area.width(),
                area.max.y - ((q.1 - lo) / span) as f32 * area.height(),
            )
        })
        .collect();
    painter.add(egui::Shape::line(line, Stroke::new(line_width(), s.color)));
}

/// The range a bar or dial covers: given, or from the limit bands, or around the value.
fn range_of(w: &Widget, limit: Option<LimitSpec>, value: Option<f64>) -> (f64, f64) {
    let bands: Vec<f64> = limit
        .iter()
        .flat_map(|l| [l.alarm_low, l.warn_low, l.warn_high, l.alarm_high])
        .flatten()
        .collect();
    let (lo, hi) = match (bands.iter().copied().reduce(f64::min), bands.iter().copied().reduce(f64::max)) {
        (Some(a), Some(b)) if b > a => (a - (b - a) * 0.5, b + (b - a) * 0.5),
        (Some(a), _) => (a - a.abs().max(1.0), a + a.abs().max(1.0)),
        _ => {
            let v = value.unwrap_or(0.0);
            (v.min(0.0), if v > 0.0 { v * 1.5 } else { 1.0 })
        }
    };
    let (lo, hi) = (w.min.unwrap_or(lo), w.max.unwrap_or(hi));
    if hi > lo && (hi - lo).is_finite() {
        (lo, hi)
    } else {
        (lo, lo + 1.0)
    }
}

/// A horizontal bar against the channel's range, with the limit bands marked.
fn bar(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let s = shown(cx, w, w.channel.as_deref().unwrap_or(""));
    let (lo, hi) = range_of(w, s.limit, s.value);
    let x = |v: f64| r.min.x + (((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32) * r.width();
    let h = (r.height() * 0.32).clamp(6.0, 26.0);
    let track = Rect::from_min_size(Pos2::new(r.min.x, r.center().y - h / 2.0), Vec2::new(r.width(), h));
    painter.rect_filled(track, 3.0, p.grid);
    if let Some(v) = s.value.filter(|v| v.is_finite()) {
        painter.rect_filled(Rect::from_min_max(track.min, Pos2::new(x(v), track.max.y)), 3.0, s.color);
    }
    if let Some(l) = s.limit {
        for (v, c) in [(l.alarm_low, p.bad), (l.warn_low, p.warn), (l.warn_high, p.warn), (l.alarm_high, p.bad)] {
            if let Some(v) = v.filter(|v| *v >= lo && *v <= hi) {
                painter.line_segment(
                    [Pos2::new(x(v), track.min.y - 4.0), Pos2::new(x(v), track.max.y + 4.0)],
                    Stroke::new(2.0, c),
                );
            }
        }
    }
    let text = s.state.clone().unwrap_or_else(|| format!("{} {}", s.text, s.unit));
    painter.text(
        Pos2::new(r.min.x, track.min.y - 6.0),
        Align2::LEFT_BOTTOM,
        text.trim(),
        mono(14.0),
        s.color,
    );
    painter.text(
        track.left_bottom() + Vec2::new(0.0, 5.0),
        Align2::LEFT_TOP,
        view::number(lo, Some(end_decimals(s.decimals, hi - lo))),
        prop(10.0),
        p.dim,
    );
    painter.text(
        track.right_bottom() + Vec2::new(0.0, 5.0),
        Align2::RIGHT_TOP,
        view::number(hi, Some(end_decimals(s.decimals, hi - lo))),
        prop(10.0),
        p.dim,
    );
}

/// The planned sequence on a fixed time axis, with a line at now moving across it, so the
/// whole run can be read before it happens: what comes next, when, and what has slipped.
/// With a state channel, what really happened is drawn underneath on the same axis.
fn timeline(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect, range_s: Option<f64>) {
    let p = pal();
    let ts = STYLE.read().unwrap().text_scale;
    let now = cx.now_us;
    let plan = cx.plan().filter(|pl| !pl.steps.is_empty() && pl.t0_us(now).is_some());
    let chan = w.channel.as_deref().and_then(|n| cx.ch(n));
    if plan.is_none() && chan.is_none() {
        painter.text(
            r.center(),
            Align2::CENTER_CENTER,
            "no sequence planned and no state channel",
            prop(12.0),
            p.dim,
        );
        return;
    }
    // The axis: the whole plan, fixed. Without a plan, the state channel as a strip chart.
    let (x0, x1, origin) = match plan {
        Some(pl) => {
            let t0 = pl.t0_us(now).unwrap_or(now);
            let (a, b) = match w.x_range {
                Some([a, b]) if b > a => (a, b),
                _ => {
                    let first = pl.steps[0].at;
                    let last = (0..pl.steps.len())
                        .map(|i| {
                            let s = &pl.steps[i];
                            s.at + s.duration_s.unwrap_or_else(|| pl.steps.get(i + 1).map_or(10.0, |n| n.at - s.at))
                        })
                        .fold(f64::MIN, f64::max);
                    let pad = ((last - first) * 0.03).max(1.0);
                    (first - pad, last + pad)
                }
            };
            (t0 + (a * 1e6) as i64, t0 + (b * 1e6) as i64, Some(t0))
        }
        None => {
            let i = chan.unwrap_or(0);
            let first = cx.m.rings.get(i).and_then(|ring| ring.get(ring.first()).map(|x| x.0));
            let axis = TimeAxis::for_widget(cx, w, range_s, first);
            (axis.x0, axis.x1, None)
        }
    };
    let span_us = (x1 - x0).max(1);
    let header_h = 20.0 * ts;
    let axis_h = 16.0 * ts;
    let lanes = Rect::from_min_max(Pos2::new(r.min.x, r.min.y + header_h), Pos2::new(r.max.x, r.max.y - axis_h));
    // The header: where the run is and what comes next. Drawn first, so a timeline too
    // short for its lanes still says it.
    let head = Pos2::new(r.min.x, r.min.y);
    match plan {
        Some(pl) => {
            let met = pl.met(now).map(ops::fmt_met).unwrap_or_default();
            let cur = pl
                .current()
                .map(|i| pl.steps[i].name.clone())
                .unwrap_or_else(|| "before the first step".into());
            let left = painter.text(head, Align2::LEFT_TOP, format!("{met}   {cur}"), mono(12.5), p.text);
            // What comes next, shortened until it fits beside the left part, or left out.
            let (long, short) = match pl.next() {
                Some(i) => {
                    let due = pl.planned_start_us(i, now).map(|t| (t - now) as f64 / 1e6).unwrap_or(0.0);
                    let when = if due >= 0.0 {
                        format!("in {}", ops::fmt_hms(due.ceil()))
                    } else {
                        format!("due {} ago", ops::fmt_hms((-due).floor()))
                    };
                    (format!("next  {}  {when}", pl.steps[i].name), format!("next {when}"))
                }
                None => ("sequence complete".into(), "complete".into()),
            };
            let late = pl.next().and_then(|i| pl.planned_start_us(i, now)).is_some_and(|t| t < now);
            let ink = if late { p.warn } else { p.accent };
            let room = r.max.x - left.max.x - 12.0;
            if let Some(next) = [long, short]
                .into_iter()
                .find(|t| painter.layout_no_wrap(t.clone(), mono(12.5), ink).size().x <= room)
            {
                painter.text(Pos2::new(r.max.x, r.min.y), Align2::RIGHT_TOP, next, mono(12.5), ink);
            }
        }
        None => {
            painter.text(
                head,
                Align2::LEFT_TOP,
                "as it happens (no planned sequence in this layout)",
                prop(10.5),
                p.dim,
            );
        }
    }
    if lanes.height() < 10.0 {
        return;
    }
    let xpos = |t: i64| lanes.min.x + (((t - x0) as f64 / span_us as f64).clamp(0.0, 1.0) as f32) * lanes.width();
    let (plan_lane, state_lane) = match (plan.is_some(), chan.is_some()) {
        (true, true) => {
            let split = lanes.min.y + lanes.height() * 0.74;
            (
                Some(Rect::from_min_max(lanes.min, Pos2::new(lanes.max.x, split - 2.0))),
                Some(Rect::from_min_max(Pos2::new(lanes.min.x, split + 2.0), lanes.max)),
            )
        }
        (true, false) => (Some(lanes), None),
        _ => (None, Some(lanes)),
    };
    // What really happened: one block per run of equal values of the state channel.
    if let (Some(lane), Some(i)) = (state_lane, chan) {
        let info = &cx.hello.channels[i];
        if let Some(ring) = cx.m.rings.get(i) {
            let mut runs: Vec<(i64, f64)> = Vec::new();
            let mut k = ring.lower_bound(x0);
            while k < ring.head() && runs.len() < 2000 {
                if let Some((t, v, _)) = ring.get(k) {
                    if t > x1 || t > now {
                        break;
                    }
                    if runs.last().is_none_or(|l| l.1 != v) {
                        runs.push((t, v));
                    }
                }
                k += 1;
            }
            for (n, (t, v)) in runs.iter().enumerate() {
                let end = runs.get(n + 1).map_or(now.min(x1), |next| next.0);
                let block = Rect::from_min_max(Pos2::new(xpos(*t), lane.min.y), Pos2::new(xpos(end).max(xpos(*t) + 1.0), lane.max.y));
                let colour = match info.states.iter().position(|s| s.0 as f64 == *v) {
                    Some(idx) => series_color(idx),
                    None => p.grid,
                };
                painter.rect_filled(block, 2.0, colour.gamma_multiply(0.7));
                let label = info.state_name(*v).map(view::state).unwrap_or_else(|| view::number(*v, info.decimals));
                let label_w = painter.layout_no_wrap(label.clone(), prop(10.0), Color32::BLACK).size().x;
                if block.width() > label_w + 6.0 && lane.height() > 12.0 {
                    painter.text(block.center(), Align2::CENTER_CENTER, label, prop(10.0), Color32::BLACK);
                }
            }
        }
    }
    // The plan: every step from the start. Names and planned times above, in as many rows as
    // they need not to overlap; a bar for each step below, outlined until the step starts and
    // filled once it has.
    if let (Some(lane), Some(pl)) = (plan_lane, plan) {
        let row_h = 13.0 * ts;
        let rows = (((lane.height() - 10.0) / row_h).floor() as usize).clamp(0, 3);
        let bar = Rect::from_min_max(Pos2::new(lane.min.x, lane.min.y + rows as f32 * row_h + 2.0), lane.max);
        let mut free = vec![f32::MIN; rows];
        // Where the last slip note on the bar ended, so two never print over each other.
        let mut note_free = f32::MIN;
        let span_s = (x1 - x0) as f64 / 1e6;
        for (i, st) in pl.steps.iter().enumerate() {
            let (Some(ps), Some(pe)) = (pl.planned_start_us(i, now), pl.planned_end_us(i, now)) else {
                continue;
            };
            let status = pl.status(i);
            // Quiet: steps are grey, the one under way is in the accent colour, a hold in amber.
            let colour = match status {
                _ if st.hold => p.warn,
                ops::StepStatus::Active => p.accent,
                _ => p.dim,
            };
            let block = Rect::from_min_max(Pos2::new(xpos(ps), bar.min.y), Pos2::new(xpos(pe).max(xpos(ps) + 2.0), bar.max.y));
            let fill = match status {
                ops::StepStatus::Ahead => colour.gamma_multiply(0.18),
                ops::StepStatus::Active => colour.gamma_multiply(0.95),
                ops::StepStatus::Done => colour.gamma_multiply(0.5),
            };
            painter.rect_filled(block, 2.0, fill);
            painter.rect_stroke(
                block,
                2.0,
                Stroke::new(if status == ops::StepStatus::Active { 2.0 } else { 1.0 }, colour),
                egui::StrokeKind::Inside,
            );
            // Name and planned time, in the first row with room at this x.
            let name = if st.hold { format!("HOLD {}", st.name) } else { st.name.clone() };
            let text = format!("{name} {}", ops::fmt_axis(st.at, span_s));
            let ink = match status {
                ops::StepStatus::Ahead => p.text,
                ops::StepStatus::Active => colour,
                ops::StepStatus::Done => p.dim,
            };
            // Where the label can start: at its step, or pulled left at the right edge. If every
            // row is taken there, it goes in the row that frees up first, joined to its step.
            let x = block.min.x;
            // Measured, not guessed from the number of characters: a guess lets labels overlap.
            let width = painter.layout_no_wrap(text.clone(), prop(10.5), ink).size().x + 8.0;
            let start = x.min(r.max.x - width).max(r.min.x);
            let row = (0..rows)
                .find(|&k| free[k] <= start)
                .or_else(|| (0..rows).min_by(|a, b| free[*a].total_cmp(&free[*b])));
            if let Some(row) = row {
                let tx = start.max(free[row]);
                if tx + width <= r.max.x + 2.0 {
                    free[row] = tx + width;
                    let y = lane.min.y + row as f32 * row_h;
                    let lead = Stroke::new(1.0, colour.gamma_multiply(0.6));
                    // A label moved off its step is joined to it along the bottom of its row,
                    // so the joining line passes under the labels beside it, not through them.
                    let yl = if (tx - x).abs() > 2.0 { y + row_h } else { y + row_h * 0.5 };
                    painter.line_segment([Pos2::new(x, yl), Pos2::new(x, bar.min.y)], lead);
                    if (tx - x).abs() > 2.0 {
                        painter.line_segment([Pos2::new(x, yl), Pos2::new(tx, yl)], lead);
                    }
                    painter.text(Pos2::new(tx + 3.0, y), Align2::LEFT_TOP, text, prop(10.5), ink);
                }
            }
            // A step that started off plan: a mark where it really started, and by how much.
            if let Some(a) = pl.actual_start_us(i) {
                let slip = (a - ps) as f64 / 1e6;
                if slip.abs() >= 0.5 {
                    let x = xpos(a);
                    painter.line_segment([Pos2::new(x, bar.min.y - 2.0), Pos2::new(x, bar.max.y + 2.0)], Stroke::new(2.0, p.text));
                    // Written on the bar only when it fits inside this step's block.
                    let note = painter.layout_no_wrap(format!("{slip:+.1} s"), mono(9.5), p.text);
                    if bar.height() > 10.0 && x + 3.0 + note.size().x < block.max.x - 2.0 && x >= note_free {
                        note_free = x + 3.0 + note.size().x + 6.0;
                        painter.text(
                            Pos2::new(x + 3.0, bar.center().y),
                            Align2::LEFT_CENTER,
                            format!("{slip:+.1} s"),
                            mono(9.5),
                            if slip > 0.0 { p.warn } else { p.text },
                        );
                    }
                }
            }
        }
    }
    // Now: a line that moves along the plan.
    if now >= x0 && now <= x1 {
        let x = xpos(now);
        painter.line_segment(
            [Pos2::new(x, lanes.min.y - 3.0), Pos2::new(x, lanes.max.y + 3.0)],
            Stroke::new(2.5, p.text),
        );
        painter.circle_filled(Pos2::new(x, lanes.min.y - 3.0), 3.5, p.text);
    }
    // The time axis, with round steps labelled.
    let span_s = span_us as f64 / 1e6;
    let step = [
        1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 14400.0, 28800.0,
    ]
    .into_iter()
    .find(|s| span_s / s <= 9.0)
    .unwrap_or(28800.0);
    let base = origin.unwrap_or(0);
    let rel0 = (x0 - base) as f64 / 1e6;
    let mut tick = (rel0 / step).ceil() * step;
    while tick <= rel0 + span_s {
        let t = base + (tick * 1e6) as i64;
        let x = xpos(t);
        painter.line_segment([Pos2::new(x, lanes.max.y), Pos2::new(x, lanes.max.y + 4.0)], Stroke::new(1.0, p.dim));
        let label = match origin {
            Some(_) => ops::fmt_axis(tick, span_s),
            None => format!("{tick:.0} s"),
        };
        painter.text(Pos2::new(x, lanes.max.y + 4.0), Align2::CENTER_TOP, label, mono(10.0), p.dim);
        tick += step;
    }
}

/// The newest frame of a camera, fitted to the widget. A camera that stops must look stopped.
fn camera(ui: &mut egui::Ui, w: &Widget, r: Rect, state: &mut DashState) {
    let p = pal();
    let painter = ui.painter().with_clip_rect(r);
    painter.rect_filled(r, 2.0, Color32::BLACK);
    let (Some(source), Some(cameras)) = (w.source.as_deref(), state.feeds.as_mut()) else {
        return;
    };
    let view = cameras.view(ui.ctx(), source, w.fps.unwrap_or(15.0));
    state.cameras_used.push(source.to_string());
    let banner = |text: String, colour: Color32| {
        let at = r.left_bottom() + Vec2::new(6.0, -6.0);
        let galley = painter.layout_no_wrap(text, prop(11.5), colour);
        let back = Rect::from_min_size(at - Vec2::new(3.0, galley.size().y + 3.0), galley.size() + Vec2::new(6.0, 6.0));
        painter.rect_filled(back, 3.0, Color32::from_black_alpha(200));
        painter.galley(at - Vec2::new(0.0, galley.size().y), galley, colour);
    };
    match &view.texture {
        Some(tex) => {
            let size = tex.size_vec2();
            let scale = (r.width() / size.x).min(r.height() / size.y);
            let fitted = Rect::from_center_size(r.center(), size * scale);
            painter.image(tex.id(), fitted, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            // Past 2 s without a new frame the picture is history. Say so on top of it.
            match (&view.problem, view.age) {
                (Some(why), _) => banner(format!("FROZEN: {why}"), p.bad),
                (None, Some(age)) if age.as_secs_f32() > 2.0 => banner(format!("FROZEN: no new frame for {:.0} s", age.as_secs_f32()), p.bad),
                _ => {}
            }
        }
        None => {
            let text = view.problem.clone().unwrap_or_else(|| "waiting for the first frame".into());
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                text,
                prop(12.0),
                if view.problem.is_some() { p.warn } else { p.dim },
            );
        }
    }
    // The age text has to keep counting even when nothing else changes.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
}

/// A schematic: symbols bound to channels. Read-only. Nothing here can be clicked to command anything.
fn schematic(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    use layout::ItemKind;
    let p = pal();
    let grid = w.grid.unwrap_or([100.0, 60.0]);
    // Scale to what is drawn, not to the declared grid: a diagram that uses the middle of its
    // grid still fills its box. The margin leaves room for labels beside the symbols.
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for it in &w.items {
        let half = it.size.map_or([6.0, 6.0], |s| [s[0] / 2.0, s[1] / 2.0]);
        let mut grow = |q: [f32; 2], h: [f32; 2]| {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k] - h[k]);
                hi[k] = hi[k].max(q[k] + h[k]);
            }
        };
        if it.points.is_empty() {
            grow(it.at, half);
        }
        for q in &it.points {
            grow(*q, [0.0, 0.0]);
        }
    }
    let (lo, hi) = if lo[0] > hi[0] {
        ([0.0, 0.0], grid)
    } else {
        ([lo[0] - 9.0, lo[1] - 3.0], [hi[0] + 9.0, hi[1] + 3.0])
    };
    let span = [(hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0)];
    let u = (r.width() / span[0]).min(r.height() / span[1]).max(0.01);
    let origin = r.center() - Vec2::new(lo[0] + span[0] / 2.0, lo[1] + span[1] / 2.0) * u;
    let px = |q: [f32; 2]| origin + Vec2::new(q[0], q[1]) * u;
    // A schematic is read at a glance: four significant figures unless the widget says otherwise.
    let figures = |v: Option<f64>| match v.map(f64::abs) {
        Some(a) if a >= 1000.0 => 0,
        Some(a) if a >= 100.0 => 1,
        Some(a) if a >= 10.0 => 2,
        _ => 3,
    };
    let reading = |name: &str| {
        let first = shown(cx, &Widget::new(Kind::Value), name);
        let mut plain = Widget::new(Kind::Value);
        plain.decimals = Some(w.decimals.unwrap_or(figures(first.value)));
        shown(cx, &plain, name)
    };
    let small = (u * 2.3).clamp(8.0, 13.0);
    // None: no channel bound. Some(None): bound, no usable data. Some(Some(on)): known.
    let on = |it: &layout::Item| -> Option<Option<bool>> {
        let name = it.channel.as_deref()?;
        // A valve drawn open on a value from a minute ago would be a lie. Old data is "don't know".
        Some(
            cx.latest(name)
                .filter(|s| s.1.is_finite() && cx.reading_us() - s.0 <= STALE_US)
                .map(|s| match it.open_when {
                    Some(v) => s.1 == v,
                    None => s.1 != 0.0,
                }),
        )
    };
    // What an on/off symbol is drawn in: lit, off, or "don't know".
    let tone = |state: Option<Option<bool>>| match state {
        Some(Some(true)) => (p.good, true),
        Some(Some(false)) | None => (p.dim, false),
        Some(None) => (p.warn, false),
    };
    // Pipes first, so symbols sit on top of them.
    for it in w.items.iter().filter(|i| i.kind == ItemKind::Pipe) {
        let state = on(it);
        let (colour, width) = match state {
            Some(Some(true)) => (p.accent, (u * 0.7).clamp(2.0, 5.0)),
            Some(None) => (p.warn, (u * 0.4).clamp(1.5, 3.0)),
            _ => (p.grid.gamma_multiply(1.6), (u * 0.4).clamp(1.5, 3.0)),
        };
        painter.add(egui::Shape::line(it.points.iter().map(|q| px(*q)).collect(), Stroke::new(width, colour)));
    }
    // Words are placed after every symbol, most important first, each in the first of its
    // places that is clear of symbols and words already down. One that fits nowhere is left
    // out rather than drawn over another: in a small widget the tags go first, values last.
    // Each symbol's own words may sit on it (a tank's level inside the tank); nobody else's.
    let mut taken: Vec<(Rect, Option<usize>)> = Vec::new();
    #[allow(clippy::type_complexity)]
    let mut later: Vec<(u8, Option<usize>, Vec<(Pos2, Align2)>, String, FontId, Color32)> = Vec::new();
    for (own, it) in w.items.iter().enumerate().filter(|(_, i)| i.kind != ItemKind::Pipe) {
        let own = Some(own);
        let c = px(it.at);
        let label = it.label.as_deref().unwrap_or("");
        match it.kind {
            ItemKind::Tank => {
                let size = it.size.unwrap_or([10.0, 20.0]);
                let body = Rect::from_center_size(c, Vec2::new(size[0], size[1]) * u);
                let round = (size[0] * u * 0.35).min(size[1] * u * 0.25);
                painter.rect_filled(body, round, p.background);
                if let Some(name) = it.channel.as_deref() {
                    let s = reading(name);
                    if let Some(v) = s.value.filter(|v| v.is_finite()) {
                        let (lo, hi) = (it.min.unwrap_or(0.0), it.max.unwrap_or(100.0));
                        let frac = if hi > lo { ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32 } else { 0.0 };
                        let level = Rect::from_min_max(Pos2::new(body.min.x, body.max.y - body.height() * frac), body.max);
                        painter
                            .with_clip_rect(level.intersect(painter.clip_rect()))
                            .rect_filled(body, round, s.color.gamma_multiply(0.45));
                    }
                    later.push((
                        0,
                        own,
                        vec![(body.center(), Align2::CENTER_CENTER)],
                        format!("{} {}", s.text, s.unit).trim().to_string(),
                        mono(small),
                        s.color,
                    ));
                }
                painter.rect_stroke(body, round, Stroke::new(1.5, p.text), egui::StrokeKind::Inside);
                taken.push((body, own));
                // Inside the vessel, so a pipe entering the top does not run through the name.
                let at = if it.channel.is_some() {
                    body.center_top() + Vec2::new(0.0, round.max(4.0))
                } else {
                    body.center()
                };
                let anchor = if it.channel.is_some() {
                    Align2::CENTER_TOP
                } else {
                    Align2::CENTER_CENTER
                };
                if !label.is_empty() {
                    later.push((
                        2,
                        own,
                        vec![(at, anchor), (body.center_bottom() + Vec2::new(0.0, 3.0), Align2::CENTER_TOP)],
                        label.to_string(),
                        prop(small),
                        p.text,
                    ));
                }
            }
            ItemKind::Valve => {
                let (colour, lit) = tone(on(it));
                let (a, b) = (u * 2.4, u * 1.5);
                // A bow tie: two triangles meeting at the centre, along the pipe.
                let tri = |sign: f32| -> Vec<Pos2> {
                    if it.vertical {
                        vec![c, c + Vec2::new(-b, sign * a), c + Vec2::new(b, sign * a)]
                    } else {
                        vec![c, c + Vec2::new(sign * a, -b), c + Vec2::new(sign * a, b)]
                    }
                };
                for sign in [-1.0, 1.0] {
                    let fill = if lit { colour } else { p.background };
                    painter.add(egui::Shape::convex_polygon(tri(sign), fill, Stroke::new(1.5, colour)));
                }
                let state = it.channel.as_deref().map(&reading).map(|s| s.state.unwrap_or(s.text));
                let below = if it.vertical {
                    c + Vec2::new(b + 4.0, 0.0)
                } else {
                    c + Vec2::new(0.0, b + 3.0)
                };
                let anchor = if it.vertical { Align2::LEFT_CENTER } else { Align2::CENTER_TOP };
                let text = match state {
                    Some(s) if !label.is_empty() => format!("{label}  {s}"),
                    Some(s) => s,
                    None => label.to_string(),
                };
                taken.push((Rect::from_center_size(c, Vec2::new(2.0 * a, 2.0 * b)), own));
                let above = if it.vertical {
                    (c - Vec2::new(b + 4.0, 0.0), Align2::RIGHT_CENTER)
                } else {
                    (c - Vec2::new(0.0, b + 3.0), Align2::CENTER_BOTTOM)
                };
                later.push((1, own, vec![(below, anchor), above], text, prop(small), if lit { colour } else { p.text }));
            }
            ItemKind::Pump => {
                let (colour, lit) = tone(on(it));
                let rad = u * 2.2;
                painter.circle(
                    c,
                    rad,
                    if lit { colour.gamma_multiply(0.35) } else { p.background },
                    Stroke::new(1.5, colour),
                );
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        c + Vec2::new(-rad * 0.45, -rad * 0.6),
                        c + Vec2::new(rad * 0.7, 0.0),
                        c + Vec2::new(-rad * 0.45, rad * 0.6),
                    ],
                    colour,
                    Stroke::NONE,
                ));
                taken.push((Rect::from_center_size(c, Vec2::splat(2.0 * rad)), own));
                later.push((
                    2,
                    own,
                    vec![
                        (c + Vec2::new(0.0, rad + 3.0), Align2::CENTER_TOP),
                        (c - Vec2::new(0.0, rad + 3.0), Align2::CENTER_BOTTOM),
                    ],
                    label.to_string(),
                    prop(small),
                    p.text,
                ));
            }
            ItemKind::Engine => {
                let (_, lit) = tone(on(it));
                let (top, bottom, h) = (u * 1.6, u * 3.6, u * 6.0);
                let bell = vec![
                    c + Vec2::new(-top, -h / 2.0),
                    c + Vec2::new(top, -h / 2.0),
                    c + Vec2::new(bottom, h / 2.0),
                    c + Vec2::new(-bottom, h / 2.0),
                ];
                if lit {
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            c + Vec2::new(-bottom * 0.8, h / 2.0),
                            c + Vec2::new(bottom * 0.8, h / 2.0),
                            c + Vec2::new(0.0, h / 2.0 + u * 7.0),
                        ],
                        p.warn.gamma_multiply(0.8),
                        Stroke::NONE,
                    ));
                }
                painter.add(egui::Shape::convex_polygon(bell, p.background, Stroke::new(1.5, p.text)));
                taken.push((Rect::from_center_size(c, Vec2::new(2.0 * bottom, h)), own));
                later.push((
                    2,
                    own,
                    vec![
                        (c + Vec2::new(bottom + 4.0, 0.0), Align2::LEFT_CENTER),
                        (c - Vec2::new(bottom + 4.0, 0.0), Align2::RIGHT_CENTER),
                    ],
                    label.to_string(),
                    prop(small),
                    p.text,
                ));
            }
            ItemKind::Sensor => {
                let s = it.channel.as_deref().map(&reading);
                let text = s.as_ref().map_or("?".to_string(), |s| {
                    s.state.clone().unwrap_or_else(|| format!("{} {}", s.text, s.unit).trim().to_string())
                });
                let colour = s.as_ref().map_or(p.dim, |s| s.color);
                let galley = painter.layout_no_wrap(text, mono(small), colour);
                let frame = Rect::from_center_size(c, galley.size() + Vec2::new(10.0, 6.0));
                painter.rect(frame, 3.0, p.background, Stroke::new(1.0, colour), egui::StrokeKind::Inside);
                painter.galley(frame.min + Vec2::new(5.0, 3.0), galley, colour);
                taken.push((frame, own));
                if !label.is_empty() {
                    later.push((
                        3,
                        own,
                        vec![
                            (frame.center_top() - Vec2::new(0.0, 2.0), Align2::CENTER_BOTTOM),
                            (frame.center_bottom() + Vec2::new(0.0, 2.0), Align2::CENTER_TOP),
                            (frame.left_center() - Vec2::new(3.0, 0.0), Align2::RIGHT_CENTER),
                            (frame.right_center() + Vec2::new(3.0, 0.0), Align2::LEFT_CENTER),
                        ],
                        label.to_string(),
                        prop(small * 0.9),
                        p.dim,
                    ));
                }
            }
            ItemKind::Label => {
                later.push((2, own, vec![(c, Align2::CENTER_CENTER)], label.to_string(), prop(small * 1.15), p.text));
            }
            ItemKind::Pipe => {}
        }
    }
    later.sort_by_key(|l| l.0);
    for (_, owner, spots, text, font, colour) in later {
        if text.is_empty() {
            continue;
        }
        let g = painter.layout_no_wrap(text, font, colour);
        for (at, anchor) in spots {
            let rect = anchor.anchor_size(at, g.size());
            let clear = !taken.iter().any(|(t, o)| (o.is_none() || *o != owner) && t.shrink(1.0).intersects(rect));
            if r.contains_rect(rect) && clear {
                painter.galley(rect.min, g, colour);
                taken.push((rect.expand(1.0), None));
                break;
            }
        }
    }
}

/// True when an attitude widget's `model` names a file rather than a built-in outline.
pub fn is_model_file(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    m.ends_with(".obj") || m.ends_with(".stl")
}

/// Scene point to a pixel inside `r`, with the scene's unit square filling the smaller dimension.
fn to_px(r: Rect, cam: &Camera, p: V3) -> Option<(Pos2, f64)> {
    let (x, y, depth) = cam.project(p)?;
    let half = r.width().min(r.height()) * 0.5;
    Some((
        Pos2::new(r.center().x + x as f32 * half * 1.9, r.center().y - y as f32 * half * 1.9),
        depth,
    ))
}

fn line3(painter: &egui::Painter, r: Rect, cam: &Camera, a: V3, b: V3, stroke: Stroke) {
    if let (Some((pa, _)), Some((pb, _))) = (to_px(r, cam, a), to_px(r, cam, b)) {
        painter.line_segment([pa, pb], stroke);
    }
}

fn poly3(painter: &egui::Painter, r: Rect, cam: &Camera, pts: &[V3], stroke: Stroke) {
    for w in pts.windows(2) {
        line3(painter, r, cam, w[0], w[1], stroke);
    }
}

fn quat_of(cx: &Ctx<'_>, w: &Widget) -> Option<[f64; 4]> {
    let names = w.quat.as_ref()?;
    let mut q = [0.0; 4];
    for (k, n) in names.iter().enumerate() {
        q[k] = cx.latest(n)?.1;
    }
    Some(q)
}

/// Outline of a vehicle in body axes, as line strips. x forward for the satellite, z up the rocket.
fn model_lines(model: &str) -> Vec<Vec<V3>> {
    let ring = |z: f64, rad: f64| -> Vec<V3> {
        (0..=16)
            .map(|k| {
                let a = k as f64 / 16.0 * std::f64::consts::TAU;
                [rad * a.cos(), rad * a.sin(), z]
            })
            .collect()
    };
    match model {
        "satellite" => {
            let (a, b, c) = (0.35, 0.35, 0.45);
            let mut out = Vec::new();
            for z in [-c, c] {
                out.push(vec![[-a, -b, z], [a, -b, z], [a, b, z], [-a, b, z], [-a, -b, z]]);
            }
            for (x, y) in [(-a, -b), (a, -b), (a, b), (-a, b)] {
                out.push(vec![[x, y, -c], [x, y, c]]);
            }
            // Two solar panels along body y, with cell lines.
            for s in [-1.0, 1.0] {
                let (y0, y1) = (s * b, s * (b + 1.1));
                out.push(vec![[-0.3, y0, 0.0], [-0.3, y1, 0.0], [0.3, y1, 0.0], [0.3, y0, 0.0]]);
                for k in 1..4 {
                    let y = y0 + (y1 - y0) * k as f64 / 4.0;
                    out.push(vec![[-0.3, y, 0.0], [0.3, y, 0.0]]);
                }
            }
            // Antenna boresight along +z (towards the Earth when nadir-pointing).
            out.push(vec![[0.0, 0.0, c], [0.0, 0.0, c + 0.35]]);
            out.push(ring(c + 0.35, 0.12));
            out
        }
        "axes" | "none" => Vec::new(),
        _ => {
            // Rocket: body tube, nose cone, four fins. Long axis is body z.
            let (rad, z0, z1, tip) = (0.14, -0.9, 0.55, 1.0);
            let mut out = vec![ring(z0, rad), ring(z1, rad), ring((z0 + z1) / 2.0, rad)];
            for k in 0..8 {
                let a = k as f64 / 8.0 * std::f64::consts::TAU;
                let (x, y) = (rad * a.cos(), rad * a.sin());
                out.push(vec![[x, y, z0], [x, y, z1], [0.0, 0.0, tip]]);
            }
            for k in 0..4 {
                let a = k as f64 / 4.0 * std::f64::consts::TAU;
                let (cx, sy) = (a.cos(), a.sin());
                out.push(vec![
                    [rad * cx, rad * sy, z0 + 0.35],
                    [0.45 * cx, 0.45 * sy, z0 - 0.05],
                    [0.45 * cx, 0.45 * sy, z0 - 0.18],
                    [rad * cx, rad * sy, z0],
                ]);
            }
            out
        }
    }
}

fn body_axes(painter: &egui::Painter, r: Rect, cam: &Camera, origin: V3, q: [f64; 4], len: f64) {
    for (axis, color, label) in [
        ([1.0, 0.0, 0.0], Color32::from_rgb(230, 90, 80), "x"),
        ([0.0, 1.0, 0.0], Color32::from_rgb(110, 200, 110), "y"),
        ([0.0, 0.0, 1.0], Color32::from_rgb(100, 150, 255), "z"),
    ] {
        if let Some(d) = geo::quat_rotate(q, axis) {
            let tip = geo::add(origin, geo::scale(d, len));
            line3(painter, r, cam, origin, tip, Stroke::new(2.0, color));
            if let Some((px, _)) = to_px(r, cam, tip) {
                painter.text(px, Align2::LEFT_BOTTOM, label, prop(11.0), color);
            }
        }
    }
}

/// The vehicle's attitude: from its quaternion, from roll, pitch and yaw, or upright when the
/// widget has neither and only shows its parts. Err: there are channels but no good sample.
fn orientation(cx: &Ctx<'_>, w: &Widget) -> Result<Option<[f64; 4]>, &'static str> {
    if w.quat.is_some() {
        return quat_of(cx, w).map(Some).ok_or("no attitude data");
    }
    if let Some(a) = w.angles.as_ref().filter(|a| a.len() == 3) {
        let mut deg = [0.0; 3];
        for (k, n) in a.iter().enumerate() {
            let v = cx.latest(n).ok_or("no attitude data")?.1;
            let rad = cx.ch(n).is_some_and(|i| cx.hello.channels[i].unit == "rad");
            deg[k] = if rad { v.to_degrees() } else { v };
        }
        return Ok(Some(geo::euler_deg_to_quat(deg[0], deg[1], deg[2])));
    }
    Ok(None)
}

fn part_colour(part: &layout::Part, fallback: Color32) -> Color32 {
    part.color
        .as_deref()
        .and_then(layout::parse_hex)
        .map_or(fallback, |c| Color32::from_rgb(c[0], c[1], c[2]))
}

fn attitude(
    painter: &egui::Painter,
    cx: &Ctx<'_>,
    w: &Widget,
    r: Rect,
    cam: Camera,
    mesh: Option<Result<Mesh, String>>,
    meshes: &HashMap<String, Result<Mesh, String>>,
) {
    let p = pal();
    // Reference frame: a ground ring and dim axes that do not move.
    let ring: Vec<V3> = (0..=48)
        .map(|k| {
            let a = k as f64 / 48.0 * std::f64::consts::TAU;
            [1.5 * a.cos(), 1.5 * a.sin(), 0.0]
        })
        .collect();
    poly3(painter, r, &cam, &ring, Stroke::new(1.0, p.grid));
    for axis in [[1.5, 0.0, 0.0], [0.0, 1.5, 0.0], [0.0, 0.0, 1.5]] {
        line3(painter, r, &cam, [0.0; 3], axis, Stroke::new(1.0, p.grid));
    }
    let q = match orientation(cx, w) {
        Ok(Some(q)) => q,
        Ok(None) => [1.0, 0.0, 0.0, 0.0],
        Err(why) => {
            painter.text(r.center(), Align2::CENTER_CENTER, tr(why), prop(13.0), p.dim);
            return;
        }
    };
    let Some(e) = geo::quat_to_euler_deg(q) else {
        painter.text(r.center(), Align2::CENTER_CENTER, "attitude quaternion is not valid", prop(13.0), p.bad);
        return;
    };
    let mesh_of = |path: &str| meshes.get(path).and_then(|m| m.as_ref().ok());
    // The vehicle's frame to the view's: the body model's own, or the parts' when they are
    // the whole vehicle.
    let fit = match (&mesh, w.model.as_deref()) {
        (Some(Ok(m)), _) => vehicle::Fit::of_mesh(m),
        (_, Some("none")) if !w.parts.is_empty() => vehicle::Fit::of_parts(&w.parts, &mesh_of),
        _ => vehicle::Fit::SAME,
    };
    let view = |v: V3| geo::quat_rotate(q, fit.apply(v));
    match &mesh {
        Some(Ok(m)) => {
            // The user's own model, drawn as its feature edges.
            let stroke = Stroke::new(1.0, p.text);
            for e in &m.edges {
                if let (Some(a), Some(b)) = (geo::quat_rotate(q, e[0]), geo::quat_rotate(q, e[1])) {
                    line3(painter, r, &cam, a, b, stroke);
                }
            }
            // Silhouette of curved surfaces. The view direction is turned into body axes once,
            // so each edge costs two dot products.
            if let Some(f) = geo::quat_rotate([q[0], -q[1], -q[2], -q[3]], cam.forward()) {
                let dot = |n: V3| n[0] * f[0] + n[1] * f[1] + n[2] * f[2];
                for (e, n) in &m.smooth {
                    if dot(n[0]) * dot(n[1]) < 0.0 {
                        if let (Some(a), Some(b)) = (geo::quat_rotate(q, e[0]), geo::quat_rotate(q, e[1])) {
                            line3(painter, r, &cam, a, b, stroke);
                        }
                    }
                }
            }
            if m.edges_found > m.edges.len() {
                painter.text(
                    r.left_top(),
                    Align2::LEFT_TOP,
                    format!("model simplified: {} of {} edges drawn", m.edges.len(), m.edges_found),
                    prop(10.0),
                    p.warn,
                );
            }
        }
        Some(Err(why)) => {
            painter.text(r.left_top(), Align2::LEFT_TOP, format!("model not loaded: {why}"), prop(11.0), p.bad);
            for strip in model_lines("rocket") {
                let pts: Vec<V3> = strip.iter().filter_map(|v| geo::quat_rotate(q, *v)).collect();
                poly3(painter, r, &cam, &pts, Stroke::new(1.4, p.text));
            }
        }
        None => {
            for strip in model_lines(w.model.as_deref().unwrap_or("rocket")) {
                let pts: Vec<V3> = strip.iter().filter_map(|v| geo::quat_rotate(q, *v)).collect();
                poly3(painter, r, &cam, &pts, Stroke::new(1.4, p.text));
            }
        }
    }
    // The parts, each as its channel has it at the moment being read.
    let read = |name: &str| {
        let (_, value, state) = cx.lookup(name)?;
        let unit = cx.ch(name).map(|i| cx.hello.channels[i].unit.clone()).unwrap_or_default();
        Some(vehicle::Reading { value, state, unit })
    };
    let placed = vehicle::place_all(&w.parts, &read, &mesh_of);
    for pl in placed.iter().filter(|pl| pl.visible) {
        let part = &w.parts[pl.part];
        let waiting = part.channel_of(pl.copy).is_some() && pl.reading.is_none();
        let stroke = match pl.on {
            Some(true) => Stroke::new(2.4, part_colour(part, p.good)),
            _ if waiting => Stroke::new(1.2, p.dim),
            _ => Stroke::new(1.3, part_colour(part, p.text)),
        };
        for strip in &pl.strips {
            let pts: Vec<V3> = strip.iter().filter_map(|v| view(*v)).collect();
            poly3(painter, r, &cam, &pts, stroke);
        }
    }
    for (k, a) in w.vectors.iter().enumerate() {
        arrow(painter, cx, w, a, k, r, &cam, q, &fit);
    }
    body_axes(painter, r, &cam, [0.0; 3], q, 1.3);
    if w.quat.is_some() || w.angles.is_some() {
        painter.text(
            r.left_bottom(),
            Align2::LEFT_BOTTOM,
            format!("roll {:>7.1}  pitch {:>7.1}  yaw {:>7.1} deg", e[0], e[1], e[2]),
            mono(11.0),
            p.text,
        );
    }
    parts_legend(painter, cx, w, &placed, r);
}

/// One `vector` arrow from the vehicle, scaled to its `full` size or the largest in view.
#[allow(clippy::too_many_arguments)]
fn arrow(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, a: &layout::Arrow, k: usize, r: Rect, cam: &Camera, q: [f64; 4], fit: &vehicle::Fit) {
    let mut v = [0.0; 3];
    for (c, n) in a.channels.iter().enumerate() {
        let Some(s) = cx.latest(n) else { return };
        v[c] = s.1;
    }
    let dir = match a.frame {
        layout::Frame::Body => geo::quat_rotate(q, v),
        layout::Frame::World => Some(v),
    };
    let Some(dir) = dir else { return };
    let mag = geo::norm(dir);
    let full = a.full.unwrap_or_else(|| {
        let s: Vec<Vec<(i64, f64)>> = a.channels.iter().map(|n| cx.series(n, w.window_s, 400)).collect();
        let n = s.iter().map(Vec::len).min().unwrap_or(0);
        (0..n)
            .map(|i| (s[0][i].1.powi(2) + s[1][i].1.powi(2) + s[2][i].1.powi(2)).sqrt())
            .fold(mag, f64::max)
    });
    let (len, held) = vehicle::arrow_length(mag, full);
    let colour = a
        .color
        .as_deref()
        .and_then(layout::parse_hex)
        .map_or(series_color(k + 2), |c| Color32::from_rgb(c[0], c[1], c[2]));
    let origin = a.at.map_or(Some([0.0; 3]), |at| geo::quat_rotate(q, fit.apply(at)));
    let Some(origin) = origin else { return };
    let tip = geo::add(origin, geo::scale(dir, len / mag.max(1e-12)));
    let (Some((pa, _)), Some((pb, _))) = (to_px(r, cam, origin), to_px(r, cam, tip)) else {
        return;
    };
    if len > 0.0 {
        painter.arrow(pa, pb - pa, Stroke::new(2.5, colour));
    }
    let unit = cx.ch(&a.channels[0]).map(|i| cx.hello.channels[i].unit.clone()).unwrap_or_default();
    let name = if a.name.is_empty() {
        format!("vector {}", k + 1)
    } else {
        a.name.clone()
    };
    let more = if held { "+" } else { "" };
    label_on(
        painter,
        pb + Vec2::new(6.0, -4.0),
        Align2::LEFT_BOTTOM,
        format!("{name} {mag:.1}{more} {unit}"),
        prop(11.0),
        colour,
    );
}

/// Each part with a channel, its reading and whether it is on, at the right of the view.
/// Copies with their own channels are listed one by one.
fn parts_legend(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, placed: &[vehicle::Placed], r: Rect) {
    let p = pal();
    let rows: Vec<&vehicle::Placed> = placed
        .iter()
        .filter(|pl| {
            let part = &w.parts[pl.part];
            part.channel_of(pl.copy).is_some() && (pl.copy == 0 || !part.channels.is_empty())
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    if r.width() < 300.0 {
        let on = rows.iter().filter(|pl| pl.on == Some(true)).count();
        let ruled = rows.iter().filter(|pl| w.parts[pl.part].active.is_some()).count();
        if ruled > 0 {
            painter.text(
                r.right_top(),
                Align2::RIGHT_TOP,
                format!("{on} of {ruled} on"),
                mono(11.0),
                if on > 0 { p.good } else { p.dim },
            );
        }
        return;
    }
    let font = mono(10.5);
    let line = 14.0;
    let mut y = r.top() + 16.0;
    for pl in rows.iter().take(((r.height() - 40.0) / line).max(1.0) as usize) {
        let part = &w.parts[pl.part];
        let mut name = if part.name.is_empty() {
            format!("part {}", pl.part + 1)
        } else {
            part.name.clone()
        };
        if !part.channels.is_empty() {
            name = format!("{name} {}", pl.copy + 1);
        }
        let channel = part.channel_of(pl.copy).unwrap_or_default();
        let value = match &pl.reading {
            None => "--".to_string(),
            Some(_) => {
                let (text, unit, _) = cx.reading(channel);
                // A mapped turn also says how far it has turned: 1527 us is +1.1 degrees.
                let turned = match (part.motion, part.input, pl.amount) {
                    (layout::Motion::Turn, Some(_), Some(deg)) => format!("  {deg:+.1}°"),
                    _ => String::new(),
                };
                format!("{text} {unit}{turned}").trim().to_string()
            }
        };
        let (tag, colour) = match pl.on {
            Some(true) => ("ON ", p.good),
            Some(false) => ("off", p.dim),
            None if pl.reading.is_none() => ("   ", p.dim),
            None => ("   ", p.text),
        };
        let x = r.right() - 6.0;
        painter.text(Pos2::new(x, y), Align2::RIGHT_TOP, tag, font.clone(), colour);
        painter.text(
            Pos2::new(x - 30.0, y),
            Align2::RIGHT_TOP,
            value,
            font.clone(),
            if pl.reading.is_some() { p.text } else { p.dim },
        );
        painter.text(Pos2::new(x - 150.0, y), Align2::RIGHT_TOP, name, font.clone(), part_colour(part, p.text));
        y += line;
    }
}

/// The track as (lat, lon, height) with the height in metres, and the newest point's time.
fn track(cx: &Ctx<'_>, w: &Widget, max: usize) -> Vec<[f64; 3]> {
    let (Some(lat), Some(lon)) = (w.lat.as_deref(), w.lon.as_deref()) else {
        return Vec::new();
    };
    let lats = cx.series(lat, w.window_s, max);
    let lons = cx.series(lon, w.window_s, max);
    let alts = w.alt.as_deref().map(|a| cx.series(a, w.window_s, max)).unwrap_or_default();
    let alt_scale = match w.alt.as_deref().and_then(|a| cx.ch(a)).map(|i| cx.hello.channels[i].unit.as_str()) {
        Some("km") => 1000.0,
        Some("ft") => 0.3048,
        _ => 1.0,
    };
    // Position fields of one packet share timestamps, so the three series line up by index.
    // If they do not (different packets), pair by position anyway: a drawing aid, not a measurement.
    let n = if alts.is_empty() {
        lats.len().min(lons.len())
    } else {
        lats.len().min(lons.len()).min(alts.len())
    };
    (0..n)
        .map(|k| [lats[k].1, lons[k].1, alts.get(k).map_or(0.0, |a| a.1 * alt_scale)])
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .collect()
}

/// Distance in metres and bearing in degrees from `a` to `b`, on a sphere. Good to well under
/// 1% at the few kilometres a recovery walk covers.
pub fn range_bearing(a: [f64; 2], b: [f64; 2]) -> (f64, f64) {
    let (la, lb) = (a[0].to_radians(), b[0].to_radians());
    let dlat = lb - la;
    let dlon = (b[1] - a[1]).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + la.cos() * lb.cos() * (dlon / 2.0).sin().powi(2);
    let dist = 2.0 * 6_371_008.8 * h.sqrt().min(1.0).asin();
    let brg = (dlon.sin() * lb.cos()).atan2(la.cos() * lb.sin() - la.sin() * lb.cos() * dlon.cos());
    (dist, brg.to_degrees().rem_euclid(360.0))
}

/// "12 s", "4 min 05 s", "2 h 10 min".
fn age_text(s: f64) -> String {
    let s = s.max(0.0) as u64;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min {:02} s", s / 60, s % 60),
        _ => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

/// What a recovery team reads off the map: where the last fix is, how far and which way from
/// the station, and how old it is. The colour turns to a warning once the fix is 30 s old.
fn recovery_text(cx: &Ctx<'_>, w: &Widget, pts: &[[f64; 3]], site: Option<[f64; 2]>) -> Option<(String, Color32)> {
    let last = pts.last()?;
    let (from, what) = match (w.station, site) {
        (Some(s), _) => (s, "station"),
        (None, Some(c)) => (c, "site"),
        (None, None) => ([pts[0][0], pts[0][1]], "first fix"),
    };
    let (dist, brg) = range_bearing(from, [last[0], last[1]]);
    let dist = if dist < 1000.0 {
        format!("{dist:.0} m")
    } else {
        format!("{:.2} km", dist / 1000.0)
    };
    let mut text = format!("{:.5}, {:.5}\n{dist} from {what}, bearing {brg:03.0}°", last[0], last[1]);
    if w.alt.is_some() {
        text.push_str(&format!("\naltitude {:.0} m", last[2]));
    }
    let mut colour = Color32::WHITE;
    if let Some((t, _, _)) = w.lat.as_deref().and_then(|l| cx.latest(l)) {
        let age = (cx.reading_us() - t).max(0) as f64 / 1e6;
        text.push_str(&format!("\nfix {} old", age_text(age)));
        if age >= 30.0 {
            colour = pal().warn;
        }
    }
    Some((text, colour))
}

/// The track on the built-in coastline, fitted to the track.
fn coast_map(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let pts = track(cx, w, 4000);
    // An orbit's ground track goes round the world: show all of it.
    let view = if w.predict {
        MapView::WORLD
    } else {
        MapView::fit(pts.iter().map(|q| (q[0], q[1])), (r.width() / r.height().max(1.0)) as f64)
    };
    // Keep the world map's 2:1 shape inside the widget.
    let area = if view == MapView::WORLD {
        let h = r.height().min(r.width() / 2.0);
        Rect::from_center_size(r.center(), Vec2::new(h * 2.0, h))
    } else {
        r
    };
    let painter = painter.with_clip_rect(area);
    let px = |lat: f64, lon: f64| {
        let (u, v) = view.to_unit(lat, lon);
        Pos2::new(area.min.x + u as f32 * area.width(), area.min.y + v as f32 * area.height())
    };
    // The Earth's picture under it, while the view is wide enough that the picture isn't
    // blown up past four screen points to one of its pixels (about 2000 km across in a
    // 500-point widget). Closer in it would be a blur.
    let blow_up = area.width() as f64 / ((view.lon1 - view.lon0) / 360.0 * 2048.0);
    let imagery = blow_up <= 4.0
        && earth_texture(painter.ctx()).is_some_and(|tex| {
            let world = Rect::from_min_max(px(90.0, -180.0), px(-90.0, 180.0));
            painter.image(tex.id(), world, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), earth_tint());
            true
        });
    if imagery {
        earth_credit(&painter, area);
    }
    painter.rect_stroke(area, 0.0, Stroke::new(1.0, p.grid), egui::StrokeKind::Inside);
    // Graticule at a step that gives a handful of lines.
    let span = (view.lon1 - view.lon0).max(view.lat1 - view.lat0);
    let step = [30.0, 10.0, 5.0, 1.0, 0.5, 0.1, 0.05, 0.01, 0.005, 0.001]
        .into_iter()
        .find(|s| span / s >= 3.0)
        .unwrap_or(0.001);
    let mut lon = (view.lon0 / step).ceil() * step;
    while lon <= view.lon1 {
        painter.line_segment([px(view.lat0, lon), px(view.lat1, lon)], Stroke::new(1.0, p.grid.gamma_multiply(0.6)));
        lon += step;
    }
    let mut lat = (view.lat0 / step).ceil() * step;
    while lat <= view.lat1 {
        painter.line_segment([px(lat, view.lon0), px(lat, view.lon1)], Stroke::new(1.0, p.grid.gamma_multiply(0.6)));
        lat += step;
    }
    for line in geo::coastline().iter().filter(|_| !imagery) {
        for s in line.windows(2) {
            let (a, b) = (s[0], s[1]);
            if (a.0 - b.0).abs() > 180.0 {
                continue;
            }
            let outside = |q: (f32, f32)| {
                (q.0 as f64) < view.lon0 - 5.0 || (q.0 as f64) > view.lon1 + 5.0 || (q.1 as f64) < view.lat0 - 5.0 || (q.1 as f64) > view.lat1 + 5.0
            };
            if outside(a) && outside(b) {
                continue;
            }
            painter.line_segment([px(a.1 as f64, a.0 as f64), px(b.1 as f64, b.0 as f64)], Stroke::new(1.0, p.land));
        }
    }
    if pts.is_empty() {
        painter.text(area.center(), Align2::CENTER_CENTER, "no position data", prop(13.0), p.dim);
        return;
    }
    let last = pts[pts.len() - 1];
    // The ground that sees the spacecraft, and the next revolution, under the track flown.
    let footprint = w.footprint_el.and_then(|el| orbit::footprint_deg(last[2] / 1000.0, el).map(|d| (el, d)));
    if let Some((_, deg)) = footprint {
        let ring = orbit::small_circle(last[0], last[1], deg, 120);
        let pts: Vec<Pos2> = ring.iter().map(|q| px(q[0], q[1])).collect();
        for (k, s) in ring.windows(2).enumerate() {
            if (s[0][1] - s[1][1]).abs() < 180.0 {
                painter.line_segment([pts[k], pts[k + 1]], Stroke::new(1.6, p.good));
            }
        }
    }
    let orbit = w.predict.then(|| orbit_now(cx, w));
    if let Some(Ok(o)) = &orbit {
        for (k, s) in o.ahead.windows(2).enumerate() {
            if k % 2 == 0 && (s[0][1] - s[1][1]).abs() < 180.0 {
                painter.line_segment(
                    [px(s[0][0], s[0][1]), px(s[1][0], s[1][1])],
                    Stroke::new(1.4, p.track.gamma_multiply(0.75)),
                );
            }
        }
    }
    for s in pts.windows(2) {
        // A track that crosses the date line would otherwise draw a line across the whole map.
        if (s[0][1] - s[1][1]).abs() > 180.0 {
            continue;
        }
        painter.line_segment([px(s[0][0], s[0][1]), px(s[1][0], s[1][1])], Stroke::new(2.0, p.track));
    }
    let first = pts[0];
    painter.circle_stroke(px(first[0], first[1]), 4.0, Stroke::new(1.5, p.dim));
    painter.circle_filled(px(last[0], last[1]), 4.5, p.warn);
    if let Some(s) = w.station {
        let q = px(s[0], s[1]);
        painter.circle_stroke(q, 5.0, Stroke::new(2.0, p.text));
        painter.line_segment([q, px(last[0], last[1])], Stroke::new(1.0, p.text.gamma_multiply(0.6)));
    }
    if let Some(o) = &orbit {
        label_on(
            &painter,
            area.left_bottom() + Vec2::new(4.0, -4.0),
            Align2::LEFT_BOTTOM,
            orbit_words(o, footprint, true),
            mono(11.0),
            Color32::WHITE,
        );
    } else if let Some((text, colour)) = recovery_text(cx, w, &pts, w.centre) {
        painter.text(
            area.left_bottom() + Vec2::new(4.0, -4.0),
            Align2::LEFT_BOTTOM,
            text,
            mono(11.0),
            if colour == Color32::WHITE { p.text } else { colour },
        );
    }
    // Scale bar, from the window's width at its middle latitude.
    let (km, label) = geo::scale_bar(view.width_km());
    let bar = (km / view.width_km()) as f32 * area.width();
    let (x1, y) = (area.max.x - 8.0, area.min.y + 12.0);
    painter.line_segment([Pos2::new(x1 - bar, y), Pos2::new(x1, y)], Stroke::new(2.0, p.text));
    painter.text(Pos2::new(x1, y + 3.0), Align2::RIGHT_TOP, label, mono(10.0), p.text);
    if view != MapView::WORLD {
        painter.text(
            area.left_top() + Vec2::new(4.0, 4.0),
            Align2::LEFT_TOP,
            "coastline only, no terrain or streets",
            prop(10.0),
            p.dim,
        );
    }
}

/// The orbit through the newest fixes and where it goes over the next revolution.
pub(crate) struct OrbitNow {
    pub el: orbit::Elements,
    /// Latitude, longitude in degrees and height in km, from now to one period ahead.
    pub ahead: Vec<[f64; 3]>,
}

/// The orbit for a widget with `predict`, from its lat, lon and alt channels. Uses what the
/// display shows, so a held or played-back display predicts from that moment.
pub(crate) fn orbit_now(cx: &Ctx<'_>, w: &Widget) -> Result<OrbitNow, orbit::Why> {
    let fx = mapview::fixes(cx, w, 4000);
    let f3 = mapview::fixes3(cx, w, &fx);
    let st = orbit::state(&f3)?;
    let el = orbit::elements(&st)?;
    let step = (el.period_s / 240.0).max(5.0);
    let ahead = orbit::predict(&st, el.period_s, step).iter().map(|(_, q)| orbit::lla(*q)).collect();
    Ok(OrbitNow { el, ahead })
}

/// The orbit in words: the lines under a globe or a ground track with `predict`.
/// `short`: two lines, for a small widget or a second view of the same orbit.
pub(crate) fn orbit_words(o: &Result<OrbitNow, orbit::Why>, footprint: Option<(f64, f64)>, short: bool) -> String {
    if short {
        return match o {
            Ok(o) => format!(
                "period {:.1} min, {:.0} to {:.0} km up\ndashed: next revolution (two-body)",
                o.el.period_s / 60.0,
                o.el.perigee_km,
                o.el.apogee_km
            ),
            Err(why) => why.words(),
        };
    }
    let mut t = match o {
        Ok(o) => {
            let e = &o.el;
            // Osculating: the two-body orbit through this one state. Perturbations make it
            // swing by kilometres round the orbit, so a circular orbit reads a little elliptic.
            let height = if (e.apogee_km - e.perigee_km).abs() < 2.0 {
                format!("height {:.0} km", (e.apogee_km + e.perigee_km) / 2.0)
            } else {
                format!("perigee {:.0} km, apogee {:.0} km", e.perigee_km, e.apogee_km)
            };
            format!(
                "{height}, inclination {:.1}\u{b0}\nperiod {:.1} min, {:.2} revolutions a day\ninertial speed {:.2} km/s",
                e.incl_deg,
                e.period_s / 60.0,
                86_400.0 / e.period_s,
                e.speed_kms
            )
        }
        Err(why) => why.words(),
    };
    if let Some((el, deg)) = footprint {
        let across = 2.0 * deg.to_radians() * geo::EARTH_RADIUS_KM;
        t.push_str(&format!("\nseen above {el:.0}\u{b0} from {across:.0} km of ground across"));
    }
    if o.is_ok() {
        t.push_str("\nosculating, two-body. Dashed: the next revolution, no drag or J2");
    }
    t
}

/// The Earth as one picture, for the globe and the world map: Natural Earth II, public domain,
/// 2048 x 1024, equirectangular. See assets/earth/README.md.
fn earth_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    static EARTH: std::sync::OnceLock<Option<egui::TextureHandle>> = std::sync::OnceLock::new();
    EARTH
        .get_or_init(|| {
            let img = image::load_from_memory(include_bytes!("../assets/earth/natural-earth-2.jpg"))
                .ok()?
                .to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let colour = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            Some(ctx.load_texture("earth", colour, egui::TextureOptions::LINEAR))
        })
        .clone()
}

/// Earth imagery drawn under data: dimmed on the dark theme so the track and the limits stay
/// the brightest things on the screen.
fn earth_tint() -> Color32 {
    if is_light() {
        Color32::from_gray(235)
    } else {
        Color32::from_gray(150)
    }
}

/// The credit for the Earth picture, along the bottom right of `r`, on a backing so it reads
/// over ice as well as over the panel.
fn earth_credit(painter: &egui::Painter, r: Rect) {
    label_on(
        painter,
        r.right_bottom() + Vec2::new(-6.0, -5.0),
        Align2::RIGHT_BOTTOM,
        "Natural Earth".into(),
        prop(9.0),
        Color32::from_white_alpha(200),
    );
}

/// The Earth's picture wrapped on the globe: a 4-degree grid of quads, the side facing the
/// camera only. Corners just past the horizon are pulled out to the limb so the edge is round.
fn earth_on_globe(painter: &egui::Painter, r: Rect, cam: &Camera, centre: Pos2, limb: f32) -> bool {
    let Some(tex) = earth_texture(painter.ctx()) else { return false };
    const STEP: usize = 4;
    let (rows, cols) = (180 / STEP, 360 / STEP);
    let horizon = cam.dist - 1.0 / cam.dist;
    let tint = earth_tint();
    let mut mesh = egui::Mesh::with_texture(tex.id());
    let mut front = Vec::with_capacity((rows + 1) * (cols + 1));
    for i in 0..=rows {
        let lat = 90.0 - (i * STEP) as f64;
        for j in 0..=cols {
            let lon = (j * STEP) as f64 - 180.0;
            let v = geo::scale(geo::lla_to_ecef_km(lat, lon, 0.0), 1.0 / geo::EARTH_RADIUS_KM);
            let seen = cam.view(v)[2] < horizon;
            let mut pos = to_px(r, cam, v).map(|q| q.0).unwrap_or(centre);
            if !seen {
                let d = pos - centre;
                pos = centre + d.normalized() * limb;
            }
            front.push(seen);
            mesh.vertices.push(egui::epaint::Vertex {
                pos,
                uv: Pos2::new(j as f32 / cols as f32, i as f32 / rows as f32),
                color: tint,
            });
        }
    }
    let at = |i: usize, j: usize| (i * (cols + 1) + j) as u32;
    for i in 0..rows {
        for j in 0..cols {
            let q = [at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)];
            if q.iter().any(|&k| front[k as usize]) {
                mesh.add_triangle(q[0], q[1], q[2]);
                mesh.add_triangle(q[0], q[2], q[3]);
            }
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    true
}

fn globe(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect, cam: Camera) {
    let p = pal();
    let re = geo::EARTH_RADIUS_KM;
    // A point is hidden by the Earth if it is on the far side and inside the Earth's outline.
    let hidden = |v: V3| {
        let c = cam.view(v);
        c[2] > cam.dist && (c[0] * c[0] + c[1] * c[1]).sqrt() < 1.0
    };
    let seg = |a: V3, b: V3, stroke: Stroke| {
        if !hidden(a) && !hidden(b) {
            line3(painter, r, &cam, a, b, stroke);
        }
    };
    let unit = |lat: f64, lon: f64, rad: f64| geo::scale(geo::lla_to_ecef_km(lat, lon, 0.0), rad / re);
    let mut imagery = false;
    // The Earth's disc first, so the far side of the track reads as behind it. Seen from
    // `dist` the unit sphere's outline subtends asin(1 / dist).
    if let Some((c, _)) = to_px(r, &cam, [0.0, 0.0, 0.0]) {
        let f = 1.0 / 40f64.to_radians().tan();
        let rad = (1.0 / cam.dist).clamp(-1.0, 1.0).asin().tan() * f;
        let px = rad as f32 * r.width().min(r.height()) * 0.5 * 1.9;
        let sea = lerp_colour(p.panel, p.accent, 0.10);
        painter.circle_filled(c, px, sea);
        imagery = earth_on_globe(painter, r, &cam, c, px);
        painter.circle_stroke(c, px, Stroke::new(1.2, lerp_colour(p.panel, p.accent, 0.35)));
        if imagery {
            earth_credit(painter, r);
        }
    }
    // Graticule every 30 degrees.
    for k in 0..12 {
        let lon = k as f64 * 30.0 - 180.0;
        for j in 0..36 {
            let (a, b) = (j as f64 * 5.0 - 90.0, j as f64 * 5.0 - 85.0);
            seg(unit(a, lon, 1.0), unit(b, lon, 1.0), Stroke::new(1.0, p.grid.gamma_multiply(0.55)));
        }
    }
    for k in 1..6 {
        let lat = k as f64 * 30.0 - 90.0;
        for j in 0..72 {
            let (a, b) = (j as f64 * 5.0 - 180.0, j as f64 * 5.0 - 175.0);
            let stroke = Stroke::new(1.0, p.grid.gamma_multiply(if lat == 0.0 { 1.0 } else { 0.55 }));
            seg(unit(lat, a, 1.0), unit(lat, b, 1.0), stroke);
        }
    }
    // The picture already shows the coasts; the outline is for when it isn't there.
    for line in geo::coastline().iter().filter(|_| !imagery) {
        for s in line.windows(2) {
            seg(
                unit(s[0].1 as f64, s[0].0 as f64, 1.0),
                unit(s[1].1 as f64, s[1].0 as f64, 1.0),
                Stroke::new(1.2, p.land),
            );
        }
    }
    let pts = track(cx, w, 3000);
    if pts.is_empty() {
        painter.text(r.center_bottom(), Align2::CENTER_BOTTOM, "no position data", prop(13.0), p.dim);
        return;
    }
    let ecef: Vec<V3> = pts
        .iter()
        .map(|q| geo::scale(geo::lla_to_ecef_km(q[0], q[1], q[2] / 1000.0), 1.0 / re))
        .collect();
    let ll = pts[pts.len() - 1];
    // The ground that sees the spacecraft: a ring on the surface round the point below it.
    let footprint = w.footprint_el.and_then(|el| orbit::footprint_deg(ll[2] / 1000.0, el).map(|d| (el, d)));
    if let Some((_, deg)) = footprint {
        let ring = orbit::small_circle(ll[0], ll[1], deg, 96);
        for s in ring.windows(2) {
            seg(unit(s[0][0], s[0][1], 1.0), unit(s[1][0], s[1][1], 1.0), Stroke::new(1.6, p.good));
        }
    }
    let orbit = w.predict.then(|| orbit_now(cx, w));
    if let Some(Ok(o)) = &orbit {
        let ahead: Vec<V3> = o
            .ahead
            .iter()
            .map(|q| geo::scale(geo::lla_to_ecef_km(q[0], q[1], q[2]), 1.0 / re))
            .collect();
        // Dashed: every other short piece.
        for (k, s) in ahead.windows(2).enumerate() {
            if k % 2 == 0 {
                seg(s[0], s[1], Stroke::new(1.4, p.track.gamma_multiply(0.75)));
            }
        }
    }
    for s in ecef.windows(2) {
        // Skip joins across a gap in the data.
        if geo::norm(geo::sub(s[0], s[1])) < 0.3 {
            seg(s[0], s[1], Stroke::new(2.0, p.track));
        }
    }
    let last = ecef[ecef.len() - 1];
    let ground = geo::scale(last, 1.0 / geo::norm(last));
    seg(last, ground, Stroke::new(1.0, p.dim));
    if !hidden(last) {
        if let Some((px, _)) = to_px(r, &cam, last) {
            painter.circle_filled(px, 5.0, p.warn);
            painter.circle_stroke(px, 5.0, Stroke::new(1.2, Color32::BLACK));
        }
        if let Some(q) = quat_of(cx, w) {
            body_axes(painter, r, &cam, last, q, 0.22);
        }
    }
    painter.text(
        r.left_bottom(),
        Align2::LEFT_BOTTOM,
        format!(
            "lat {:>7.2}  lon {:>8.2}  height {:.0} km{}",
            ll[0],
            ll[1],
            ll[2] / 1000.0,
            if hidden(last) { "   (behind the Earth)" } else { "" }
        ),
        mono(11.0),
        p.text,
    );
    let mut words = String::from("Earth-fixed frame: the ground track is what moves");
    if let Some(o) = &orbit {
        // A small globe gets the short form, so the words don't cover the Earth.
        let short = r.width() < 640.0 || r.height() < 420.0;
        words = if short {
            orbit_words(o, footprint, true)
        } else {
            format!("{}\n{words}", orbit_words(o, footprint, false))
        };
    } else if let Some((el, deg)) = footprint {
        words.push_str(&format!(
            "\ngreen: seen above {el:.0}\u{b0}, {:.0} km across",
            2.0 * deg.to_radians() * re
        ));
    }
    label_on(
        painter,
        r.left_top() + Vec2::new(4.0, 4.0),
        Align2::LEFT_TOP,
        words,
        mono(11.0),
        Color32::WHITE,
    );
}

/// A colour `t` of the way from `a` to `b`.
fn lerp_colour(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Seconds since the newest sample of any channel, for a "data is old" note. Unused channels count.
pub fn is_stale(cx: &Ctx<'_>) -> bool {
    cx.m.rings
        .iter()
        .filter_map(|r| r.latest_time())
        .max()
        .is_some_and(|t| cx.now_us - t > STALE_US)
}

/// Width of a line of text in a font, in points.
fn text_w(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    painter.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x
}

/// `text`, or as much of it as fits in `room` with "…" in place of the rest, by a measure of
/// width.
fn fit_text(text: &str, room: f32, width: impl Fn(&str) -> f32) -> String {
    if width(text) <= room {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for keep in (1..chars.len()).rev() {
        let t = chars[..keep].iter().collect::<String>() + "…";
        if width(&t) <= room {
            return t;
        }
    }
    "…".into()
}

/// One line of text in columns: each cell starts where the one before it ends (its width),
/// and the last runs to the edge of `r`, cut with "…" if it doesn't fit.
fn columns(painter: &egui::Painter, r: Rect, y: f32, cells: &[(String, f32, Color32)], font: &FontId) {
    let mut x = r.min.x;
    for (k, (text, w, colour)) in cells.iter().enumerate() {
        let last = k + 1 == cells.len();
        let room = if last { r.max.x - x } else { *w };
        let t = fit_text(text, room, |t| text_w(painter, t, font));
        painter.text(Pos2::new(x, y), Align2::LEFT_TOP, t, font.clone(), *colour);
        x += w;
        if x >= r.max.x {
            break;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Clocks

/// Seconds since 1970 from this computer's clock.
pub fn unix_now() -> f64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// UTC now, in seconds since 1970: this computer's clock, corrected by the daemon's GPS time
/// source while it has one. The second value says which.
pub fn utc_now(cx: &Ctx<'_>) -> (f64, bool) {
    match crate::view::gps_offset_s(&cx.m.health) {
        Some(off) => (unix_now() - off, true),
        None => (unix_now(), false),
    }
}

/// What one clock reads now: its label, its value, a second line, and a colour.
pub fn clock_reading(cx: &Ctx<'_>, spec: &ops::ClockSpec) -> (String, String, String, Color32) {
    use ops::ClockKind as K;
    let p = pal();
    let label = spec.label.clone().unwrap_or_else(|| match (spec.kind, &spec.step) {
        (K::Since, Some(s)) => format!("SINCE {}", s.to_uppercase()),
        (K::Site, _) => cx
            .ops
            .and_then(|o| o.plan.time.site_zone.clone())
            .map_or_else(|| "SITE".into(), |z| format!("SITE {}", z.to_uppercase())),
        (k, _) => k.label().to_string(),
    });
    let none = |why: &str| (label.clone(), "--:--:--".to_string(), why.to_string(), p.dim);
    let now = cx.now_us;
    let plan = cx.plan();
    // T-0 on the vehicle clock, or a UTC T-0 counted on this computer's clock.
    let met = plan.and_then(|pl| pl.met(now)).or_else(|| {
        let t0 = plan?.time.t0_utc.as_deref().and_then(ops::parse_utc)?;
        Some(utc_now(cx).0 - t0)
    });
    let (wall, gps) = utc_now(cx);
    let src = if gps { "  GPS" } else { "" };
    match spec.kind {
        K::Utc => {
            let (t, d) = ops::fmt_utc(wall, 0.0);
            (label, t, format!("{d}{src}"), p.text)
        }
        K::Local => match ops::local_offset_h() {
            Some(off) => {
                let (t, d) = ops::fmt_utc(wall, off);
                (label, t, format!("{d}  UTC{off:+.0}{src}"), p.text)
            }
            None => none("time zone unknown"),
        },
        K::Site => match plan.and_then(|pl| pl.time.site_utc_offset_h) {
            Some(off) => {
                let (t, d) = ops::fmt_utc(wall, off);
                (label, t, format!("{d}  UTC{off:+}{src}"), p.text)
            }
            None => none("no site_utc_offset_h in [time]"),
        },
        K::Met => match met {
            Some(s) => (
                label,
                ops::fmt_met(s),
                if s < 0.0 { "to T-0".into() } else { "from T-0".into() },
                if s < 0.0 { p.text } else { p.accent },
            ),
            None => none("no T-0 in [time]"),
        },
        K::LTime | K::TTime => match (met, plan) {
            (Some(s), Some(pl)) if s < 0.0 => {
                let holds = pl.holds_ahead_s(now);
                let left = -s;
                let shown = if spec.kind == K::TTime { (left - holds).max(0.0) } else { left };
                let holding = spec.kind == K::TTime && pl.current().is_some_and(|i| pl.steps[i].hold && pl.status(i) == ops::StepStatus::Active);
                let sub = if holding {
                    "holding".to_string()
                } else if holds > 0.0 {
                    format!("{} of holds ahead", ops::fmt_hms(holds))
                } else {
                    "no holds ahead".into()
                };
                let short = if spec.kind == K::TTime { "T-" } else { "L-" };
                (
                    label,
                    format!("{short}{}", ops::fmt_hms(shown.ceil())),
                    sub,
                    if holding { p.warn } else { p.text },
                )
            }
            (Some(s), Some(_)) => (label, ops::fmt_met(s), "past T-0".into(), p.accent),
            _ => none("no T-0 in [time]"),
        },
        K::Vehicle => {
            if cx.m.rings.iter().all(|r| r.latest().is_none()) {
                return none("no telemetry yet");
            }
            let s = now as f64 / 1e6;
            (label, format!("{s:.1} s"), ops::fmt_hms(s.floor()), p.text)
        }
        K::Next => match plan {
            Some(pl) if !pl.steps.is_empty() => match pl.next() {
                Some(i) => match pl.planned_start_us(i, now) {
                    Some(t) => {
                        let due = (t - now) as f64 / 1e6;
                        let name = pl.steps[i].name.clone();
                        if due >= 0.0 {
                            (label, ops::fmt_hms(due.ceil()), name, p.accent)
                        } else {
                            (label, format!("+{}", ops::fmt_hms((-due).floor())), format!("{name} late"), p.warn)
                        }
                    }
                    None => none("no T-0 in [time]"),
                },
                None => (label, "--:--:--".into(), "sequence complete".into(), p.dim),
            },
            _ => none("no sequence planned"),
        },
        K::Since => {
            let Some(step) = spec.step.as_deref() else {
                return none("which step? set step = \"...\"");
            };
            match plan.and_then(|pl| pl.step_started(step)) {
                Some(t) => (label, ops::fmt_hms(((now - t) as f64 / 1e6).floor()), "elapsed".into(), p.text),
                None => none("not yet"),
            }
        }
        K::Dwell => match plan.and_then(|pl| Some((pl, pl.current()?))) {
            Some((pl, i)) => {
                let t = pl.actual_start_us(i).unwrap_or(now);
                let in_step = (now - t) as f64 / 1e6;
                let planned = pl
                    .planned_end_us(i, now)
                    .zip(pl.planned_start_us(i, now))
                    .map(|(e, s)| (e - s) as f64 / 1e6);
                let over = planned.is_some_and(|l| in_step > l && pl.steps[i].duration_s.is_some());
                let sub = match planned.filter(|_| pl.steps[i].duration_s.is_some()) {
                    Some(l) => format!("{} of {}", pl.steps[i].name, ops::fmt_hms(l)),
                    None => pl.steps[i].name.clone(),
                };
                (label, ops::fmt_hms(in_step.floor()), sub, if over { p.warn } else { p.text })
            }
            None => none("no step under way"),
        },
        K::DataAge => match cx.ops.and_then(|o| o.last_data) {
            Some(at) => {
                let age = at.elapsed().as_secs_f64();
                let colour = if age > 10.0 {
                    p.bad
                } else if age > 2.0 {
                    p.warn
                } else {
                    p.text
                };
                let sub = if cx.held {
                    "display held".to_string()
                } else if cx.ops.is_some_and(|o| o.paused) {
                    "replay paused".to_string()
                } else {
                    "since new telemetry".into()
                };
                (label, format!("{age:.1} s"), sub, colour)
            }
            None => none("no telemetry yet"),
        },
        K::Run => match cx.ops.and_then(|o| o.run_started) {
            Some(t) => (
                label,
                ops::fmt_hms(((now - t) as f64 / 1e6).max(0.0).floor()),
                "vehicle time".into(),
                p.text,
            ),
            None => none("no telemetry yet"),
        },
    }
}

/// A row of clocks, each a small label over a large reading. Wraps to more rows when narrow.
pub fn clock_strip(painter: &egui::Painter, cx: &Ctx<'_>, specs: &[ops::ClockSpec], r: Rect, big: f32) {
    if specs.is_empty() {
        painter.text(
            r.center(),
            Align2::CENTER_CENTER,
            "no clocks: add some with Clocks...",
            prop(11.0),
            pal().dim,
        );
        return;
    }
    let p = pal();
    let ts = STYLE.read().unwrap().text_scale;
    let cell_w = (big * 6.4 * ts).max(110.0);
    let per_row = ((r.width() / cell_w).floor() as usize).clamp(1, specs.len());
    // More rows only when each still has room for a label over a reading. Otherwise one row
    // of the clocks that matter most, in their own order, and the rest left out.
    let wanted = specs.len().div_ceil(per_row);
    let specs: Vec<&ops::ClockSpec> = if wanted > 1 && r.height() / (wanted as f32) < 40.0 * ts {
        let mut pick: Vec<usize> = (0..specs.len()).collect();
        pick.sort_by_key(|&k| (clock_rank(specs[k].kind), k));
        pick.truncate(per_row);
        pick.sort_unstable();
        pick.into_iter().map(|k| &specs[k]).collect()
    } else {
        specs.iter().collect()
    };
    let rows = specs.len().div_ceil(per_row);
    let cell_h = r.height() / rows as f32;
    let w = r.width() / per_row.min(specs.len()) as f32;
    for (k, spec) in specs.iter().copied().enumerate() {
        let (row, col) = (k / per_row, k % per_row);
        let cell = Rect::from_min_size(Pos2::new(r.min.x + col as f32 * w, r.min.y + row as f32 * cell_h), Vec2::new(w, cell_h));
        let (label, value, sub, colour) = clock_reading(cx, spec);
        // The label and the value both fit in the cell: a label is 11 px, a value about 1.3 times its size.
        let size = big.min((cell_h / ts - 24.0) / 1.3).max(10.0);
        let painter = painter.with_clip_rect(cell.shrink(2.0));
        if col > 0 {
            painter.line_segment(
                [Pos2::new(cell.min.x, cell.min.y + 4.0), Pos2::new(cell.min.x, cell.max.y - 4.0)],
                Stroke::new(1.0, p.grid),
            );
        }
        let x = cell.min.x + 8.0;
        let top = cell.center().y - (size * 1.3 + 22.0) * ts / 2.0;
        painter.text(Pos2::new(x, top), Align2::LEFT_TOP, label, prop(9.5), p.dim);
        painter.text(Pos2::new(x, top + 11.0 * ts), Align2::LEFT_TOP, value, mono(size), colour);
        if cell_h > (size * 1.3 + 26.0) * ts {
            painter.text(Pos2::new(x, top + (12.0 + size * 1.3) * ts), Align2::LEFT_TOP, sub, prop(9.5), p.dim);
        }
    }
}

/// Which clocks stay when there is room for only some: mission time first, the wall clocks last.
fn clock_rank(kind: ops::ClockKind) -> u8 {
    use ops::ClockKind::*;
    match kind {
        Met | TTime | LTime => 0,
        Next | Dwell | Since | Run | DataAge => 1,
        Vehicle => 2,
        Utc | Site | Local => 3,
    }
}

fn clocks(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let specs: Vec<ops::ClockSpec> = if w.clocks.is_empty() {
        cx.ops.map(|o| o.clocks.clone()).unwrap_or_default()
    } else {
        w.clocks.iter().map(|k| ops::ClockSpec::new(*k)).collect()
    };
    let big = (r.height() * 0.42).clamp(13.0, 34.0);
    clock_strip(painter, cx, &specs, r, big);
}

// ---------------------------------------------------------------------------------------------
// Artificial horizon

/// Roll, pitch and heading in degrees: from the quaternion, else the angle channels.
fn rph(cx: &Ctx<'_>, w: &Widget) -> Option<[f64; 3]> {
    if let Some(q) = quat_of(cx, w) {
        let e = geo::quat_to_euler_deg(q)?;
        return Some([e[0], e[1], e[2].rem_euclid(360.0)]);
    }
    let a = w.angles.as_ref()?;
    let get = |k: usize| a.get(k).and_then(|n| cx.latest(n)).map(|x| x.1);
    Some([get(0)?, get(1)?, get(2).unwrap_or(f64::NAN)])
}

/// Keep the part of a convex polygon on the far side of a line through `h` with normal `n`.
fn clip_half(poly: &[Pos2], h: Pos2, n: Vec2) -> Vec<Pos2> {
    let side = |q: Pos2| (q - h).dot(n);
    let mut out = Vec::new();
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            out.push(a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            out.push(a + (b - a) * t);
        }
    }
    out
}

/// An attitude indicator: sky over ground, pitch ladder, bank scale and a heading tape, as on
/// an aircraft or drone ground station.
fn horizon(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let Some([roll, pitch, hdg]) = rph(cx, w) else {
        painter.text(r.center(), Align2::CENTER_CENTER, "no attitude data", prop(13.0), p.dim);
        return;
    };
    let tape_h = if hdg.is_finite() { 26.0 } else { 0.0 };
    let ball = Rect::from_min_max(r.min, Pos2::new(r.max.x, r.max.y - tape_h));
    let painter = painter.with_clip_rect(ball);
    let c = ball.center();
    let k = (ball.height() / 2.0 / 35.0).max(0.5); // pixels per degree of pitch: about ±35° shown
    let phi = (roll as f32).to_radians();
    let u = Vec2::new(phi.cos(), -phi.sin());
    let n = Vec2::new(phi.sin(), phi.cos());
    let h = c + n * (pitch as f32 * k);
    let sky = Color32::from_rgb(38, 92, 150);
    let ground = Color32::from_rgb(112, 78, 44);
    painter.rect_filled(ball, 0.0, sky);
    let corners = [ball.left_top(), ball.right_top(), ball.right_bottom(), ball.left_bottom()];
    let g = clip_half(&corners, h, n);
    if g.len() >= 3 {
        painter.add(egui::Shape::convex_polygon(g, ground, Stroke::NONE));
    }
    let far = ball.width().max(ball.height()) * 2.0;
    painter.line_segment([h - u * far, h + u * far], Stroke::new(2.0, Color32::WHITE));
    // Pitch ladder every 5°, numbered every 10°.
    let mut ladder = ((pitch - 30.0) / 5.0).ceil() as i64 * 5;
    while (ladder as f64) <= pitch + 30.0 {
        if ladder != 0 && ladder.abs() <= 90 {
            let at = c + n * ((pitch - ladder as f64) as f32 * k);
            let half = if ladder % 10 == 0 {
                ball.width().min(300.0) * 0.14
            } else {
                ball.width().min(300.0) * 0.07
            };
            painter.line_segment([at - u * half, at + u * half], Stroke::new(1.2, Color32::WHITE));
            if ladder % 10 == 0 {
                let text = format!("{}", ladder.abs());
                painter.text(at + u * (half + 4.0), Align2::LEFT_CENTER, &text, mono(10.0), Color32::WHITE);
                painter.text(at - u * (half + 4.0), Align2::RIGHT_CENTER, &text, mono(10.0), Color32::WHITE);
            }
        }
        ladder += 5;
    }
    // Bank scale: fixed ticks along an arc, and a pointer that turns with the horizon.
    let rad = ball.height().min(ball.width()) * 0.42;
    for a in [-60.0f32, -45.0, -30.0, -20.0, -10.0, 0.0, 10.0, 20.0, 30.0, 45.0, 60.0] {
        let t = a.to_radians();
        let dir = Vec2::new(t.sin(), -t.cos());
        let len = if a == 0.0 || a.abs() == 30.0 || a.abs() == 60.0 { 10.0 } else { 6.0 };
        painter.line_segment([c + dir * rad, c + dir * (rad + len)], Stroke::new(1.5, Color32::WHITE));
    }
    let up = -n;
    let tip = c + up * (rad - 1.0);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, tip - up * 10.0 + u * 6.0, tip - up * 10.0 - u * 6.0],
        p.warn,
        Stroke::NONE,
    ));
    // The vehicle: fixed at the centre.
    let wing = ball.width().min(300.0) * 0.18;
    let sym = Stroke::new(3.0, p.warn);
    painter.line_segment([c - Vec2::new(wing, 0.0), c - Vec2::new(wing * 0.35, 0.0)], sym);
    painter.line_segment([c - Vec2::new(wing * 0.35, 0.0), c + Vec2::new(0.0, 8.0)], sym);
    painter.line_segment([c + Vec2::new(0.0, 8.0), c + Vec2::new(wing * 0.35, 0.0)], sym);
    painter.line_segment([c + Vec2::new(wing * 0.35, 0.0), c + Vec2::new(wing, 0.0)], sym);
    painter.circle_filled(c, 2.5, p.warn);
    // Readouts in the corners, on a dark backing so they read on sky and ground alike.
    let back = Color32::from_black_alpha(150);
    for (pos, align, text) in [
        (ball.left_top() + Vec2::new(4.0, 4.0), Align2::LEFT_TOP, format!("roll {roll:+.1}°")),
        (ball.right_top() + Vec2::new(-4.0, 4.0), Align2::RIGHT_TOP, format!("pitch {pitch:+.1}°")),
    ] {
        let g = painter.layout_no_wrap(text, mono(12.0), Color32::WHITE);
        let rect = align.anchor_size(pos, g.size()).expand(3.0);
        painter.rect_filled(rect, 3.0, back);
        painter.galley(rect.min + Vec2::splat(3.0), g, Color32::WHITE);
    }
    // Heading tape.
    if hdg.is_finite() {
        let tape = Rect::from_min_max(Pos2::new(r.min.x, ball.max.y), r.max);
        let tp = pal();
        let tpainter = ui_painter_clip(&painter, tape);
        tpainter.rect_filled(tape, 0.0, tp.background);
        let per_deg = tape.width() / 90.0;
        let mut d = ((hdg - 45.0) / 5.0).ceil() * 5.0;
        while d <= hdg + 45.0 {
            let x = tape.center().x + ((d - hdg) as f32) * per_deg;
            let deg = d.rem_euclid(360.0).round() as i64;
            let major = deg % 30 == 0;
            tpainter.line_segment(
                [Pos2::new(x, tape.min.y), Pos2::new(x, tape.min.y + if major { 8.0 } else { 4.0 })],
                Stroke::new(1.0, tp.dim),
            );
            if major {
                let name = match deg {
                    0 => "N".to_string(),
                    90 => "E".to_string(),
                    180 => "S".to_string(),
                    270 => "W".to_string(),
                    _ => format!("{:02}", deg / 10),
                };
                tpainter.text(Pos2::new(x, tape.min.y + 9.0), Align2::CENTER_TOP, name, mono(10.0), tp.dim);
            }
            d += 5.0;
        }
        let bx = Rect::from_center_size(Pos2::new(tape.center().x, tape.center().y), Vec2::new(48.0, tape.height() - 4.0));
        tpainter.rect_filled(bx, 3.0, tp.panel);
        tpainter.rect_stroke(bx, 3.0, Stroke::new(1.0, tp.text), egui::StrokeKind::Inside);
        tpainter.text(
            bx.center(),
            Align2::CENTER_CENTER,
            format!("{:03.0}°", hdg.rem_euclid(360.0)),
            mono(12.0),
            tp.text,
        );
    }
}

fn ui_painter_clip(painter: &egui::Painter, r: Rect) -> egui::Painter {
    let mut q = painter.clone();
    q.set_clip_rect(r);
    q
}

// ---------------------------------------------------------------------------------------------
// Sky plot

/// Where a satellite is in the sky over the ground station: north up, east right, the zenith
/// in the middle and the horizon at the rim, with the pass drawn so far.
fn sky(painter: &egui::Painter, cx: &Ctx<'_>, w: &Widget, r: Rect) {
    let p = pal();
    let Some([az_n, el_n]) = w.angles.as_deref().and_then(|a| Some([a.first()?.clone(), a.get(1)?.clone()])) else {
        painter.text(r.center(), Align2::CENTER_CENTER, "set angles = [azimuth, elevation]", prop(12.0), p.dim);
        return;
    };
    let rad = (r.height().min(r.width()) / 2.0 - 16.0).max(10.0);
    let c = Pos2::new(r.min.x + 16.0 + rad, r.center().y);
    let at = |az: f64, el: f64| {
        let d = ((90.0 - el.clamp(-5.0, 90.0)) / 90.0) as f32 * rad;
        let a = (az as f32).to_radians();
        c + Vec2::new(a.sin(), -a.cos()) * d
    };
    painter.circle_filled(c, rad, p.background);
    for el in [0.0, 30.0, 60.0] {
        let d = ((90.0 - el) / 90.0) as f32 * rad;
        painter.circle_stroke(c, d, Stroke::new(1.0, if el == 0.0 { p.dim } else { p.grid }));
        if el > 0.0 {
            painter.text(c + Vec2::new(3.0, -d), Align2::LEFT_BOTTOM, format!("{el:.0}°"), mono(9.5), p.dim);
        }
    }
    for (az, name) in [(0.0, "N"), (90.0, "E"), (180.0, "S"), (270.0, "W")] {
        painter.line_segment([c, at(az, 0.0)], Stroke::new(1.0, p.grid));
        let a = (az as f32).to_radians();
        painter.text(
            c + Vec2::new(a.sin(), -a.cos()) * (rad + 9.0),
            Align2::CENTER_CENTER,
            name,
            prop(11.0),
            p.dim,
        );
    }
    let az = cx.series(&az_n, w.window_s, 4000);
    let el = cx.series(&el_n, w.window_s, 4000);
    // Azimuth and elevation of one packet share a time: pair them by it.
    let mut pts: Vec<(i64, f64, f64)> = Vec::with_capacity(az.len());
    let mut j = 0;
    for &(t, a) in &az {
        while j < el.len() && el[j].0 < t {
            j += 1;
        }
        if j < el.len() && el[j].0 == t {
            pts.push((t, a, el[j].1));
        }
    }
    let pass = orbit::newest_pass(&pts);
    let this_pass_from = pass.aos.map(|a| a.0).or(pass.top.map(|_| i64::MIN)).unwrap_or(i64::MAX);
    let mut last: Option<Pos2> = None;
    for &(t, a, e) in &pts {
        if !a.is_finite() || !e.is_finite() || e <= 0.0 {
            last = None;
            continue;
        }
        let q = at(a, e);
        if let Some(l) = last {
            // Earlier passes faint, this one bright.
            let colour = if t >= this_pass_from { p.track } else { p.track.gamma_multiply(0.3) };
            painter.line_segment([l, q], Stroke::new(2.0, colour));
        }
        last = Some(q);
    }
    // Marks for rise, top and set. A label goes outward from the centre, off the track; if
    // that spot is taken (the compass letters, another label) it tries the other sides, and is
    // left out if none is clear. The dot always stays.
    let mut taken: Vec<Rect> = ["N", "E", "S", "W"]
        .iter()
        .zip([0.0f32, 90.0, 180.0, 270.0])
        .map(|(_, az)| {
            let a = az.to_radians();
            Rect::from_center_size(c + Vec2::new(a.sin(), -a.cos()) * (rad + 9.0), Vec2::splat(14.0))
        })
        .collect();
    for el in [30.0f32, 60.0] {
        let d = (90.0 - el) / 90.0 * rad;
        taken.push(Align2::LEFT_BOTTOM.anchor_size(c + Vec2::new(3.0, -d), Vec2::new(26.0, 12.0)));
    }
    // The spacecraft's marker is drawn after; keep labels off it too.
    if let Some(&(_, a, e)) = pts.last().filter(|s| s.1.is_finite() && s.2.is_finite()) {
        taken.push(Rect::from_center_size(at(a, e.max(0.0)), Vec2::splat(22.0)));
    }
    let mut mark = |az: f64, el: f64, name: String| {
        let q = at(az, el);
        painter.circle_filled(q, 3.5, p.text);
        let out = (q - c).normalized();
        let out = if out.is_finite() { out } else { Vec2::new(0.0, -1.0) };
        let side = |v: Vec2| {
            let ax = |x: f32| {
                if x > 0.3 {
                    egui::Align::Min
                } else if x < -0.3 {
                    egui::Align::Max
                } else {
                    egui::Align::Center
                }
            };
            (q + v * 9.0, Align2([ax(v.x), ax(v.y)]))
        };
        let g = painter.layout_no_wrap(name.clone(), prop(10.0), Color32::WHITE);
        for v in [out, Vec2::new(out.y, -out.x), Vec2::new(-out.y, out.x), -out] {
            let (pos, align) = side(v);
            let rect = align.anchor_size(pos, g.size()).expand(3.0);
            if r.contains_rect(rect) && !taken.iter().any(|t| t.intersects(rect)) {
                label_on(painter, pos, align, name, prop(10.0), Color32::WHITE);
                taken.push(rect);
                break;
            }
        }
    };
    if let Some((_, a)) = pass.aos {
        mark(a, 0.0, "AOS".into());
    }
    if let Some((_, a)) = pass.los {
        mark(a, 0.0, "LOS".into());
    }
    if let Some((_, a, e)) = pass.top {
        if e > 1.0 {
            mark(a, e, format!("max {e:.0}\u{b0}"));
        }
    }
    let now = pts.last().map(|s| (s.1, s.2)).filter(|s| s.0.is_finite() && s.1.is_finite());
    let text_x = c.x + rad + 22.0;
    match now {
        Some((a, e)) => {
            let up = e > 0.0;
            let q = at(a, e.max(0.0));
            if up {
                painter.circle_filled(q, 6.0, p.warn);
                painter.circle_stroke(q, 9.0, Stroke::new(1.5, p.warn));
            } else {
                painter.circle_stroke(q, 5.0, Stroke::new(1.5, p.dim));
            }
            if text_x + 120.0 < r.max.x {
                let mut y = r.min.y + 4.0;
                let row = |y: &mut f32, label: &str, value: String, colour: Color32, size: f32| {
                    painter.text(Pos2::new(text_x, *y), Align2::LEFT_TOP, label, prop(10.0), p.dim);
                    painter.text(Pos2::new(text_x, *y + 12.0), Align2::LEFT_TOP, value, mono(size), colour);
                    *y += 16.0 + size * 1.25;
                };
                row(&mut y, "azimuth", format!("{a:.1}\u{b0}"), p.text, 18.0);
                row(&mut y, "elevation", format!("{e:.1}\u{b0}"), if up { p.text } else { p.dim }, 18.0);
                let state = if up { "in view" } else { "below the horizon" };
                painter.text(
                    Pos2::new(text_x, y - 4.0),
                    Align2::LEFT_TOP,
                    state,
                    prop(11.0),
                    if up { p.good } else { p.dim },
                );
                y += 22.0;
                if let Some((t, a)) = pass.aos {
                    row(&mut y, "rose (AOS)", format!("{}  az {a:.0}\u{b0}", cx.when(t)), p.text, 12.0);
                }
                if let Some((t, a, e)) = pass.top {
                    let label = if pass.los.is_some() { "highest" } else { "highest so far" };
                    row(&mut y, label, format!("{e:.1}\u{b0} at {}  az {a:.0}\u{b0}", cx.when(t)), p.text, 12.0);
                }
                if let Some((t, a)) = pass.los {
                    row(&mut y, "set (LOS)", format!("{}  az {a:.0}\u{b0}", cx.when(t)), p.text, 12.0);
                }
                if let (Some((t0, _)), end) = (pass.aos, pass.los.map(|l| l.0)) {
                    let secs = (end.unwrap_or(cx.now_us) - t0).max(0) / 1_000_000;
                    let what = if end.is_some() { "in view for" } else { "in view so far" };
                    row(&mut y, what, format!("{}:{:02}", secs / 60, secs % 60), p.text, 12.0);
                }
            } else {
                painter.text(
                    r.right_top(),
                    Align2::RIGHT_TOP,
                    format!("az {a:.0}\u{b0}  el {e:.0}\u{b0}"),
                    mono(11.0),
                    p.text,
                );
            }
        }
        None => {
            painter.text(c, Align2::CENTER_CENTER, "no pointing data", prop(12.0), p.dim);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Map with imagery tiles

/// What `source.toml` beside a tile folder says about it.
#[derive(Debug, Clone, Default, serde::Deserialize)]
struct TileMeta {
    #[serde(default)]
    credit: Option<String>,
    #[serde(default)]
    zoom: Option<[u32; 2]>,
    #[serde(default)]
    centre: Option<[f64; 2]>,
    #[serde(default)]
    radius_km: Option<f64>,
}

/// Imagery a map draws from.
#[derive(Clone)]
pub(crate) enum MapSource {
    /// A pack or a tile folder, opened.
    Open(std::sync::Arc<downrange_maps::Imagery>),
    /// A tile folder on the site that serves the page (browser only), fetched tile by tile.
    #[allow(dead_code)]
    WebFolder(String),
}

/// What the map needs to know about imagery to frame and credit it.
fn meta_of(img: &downrange_maps::Imagery) -> TileMeta {
    let (centre, radius_km) = match img.bounds {
        Some(b) => {
            let (lat, lon) = b.centre();
            let half_ns = (b.north - b.south) / 2.0 * 111.32;
            let half_ew = (b.east - b.west) / 2.0 * 111.32 * lat.to_radians().cos();
            (Some([lat, lon]), Some(half_ns.min(half_ew)))
        }
        None => (None, None),
    };
    TileMeta {
        credit: Some(img.credit.clone()).filter(|c| !c.is_empty()),
        zoom: Some([img.min_zoom as u32, img.max_zoom as u32]),
        centre,
        radius_km,
    }
}

/// Open the imagery a map's `tiles` names: a `.pmtiles` pack or a tile folder (a path, or the
/// name of something in the imagery library). `None` while a browser is still fetching it,
/// `Some(None)` when there is none.
#[cfg(not(target_arch = "wasm32"))]
fn open_source(_ctx: &egui::Context, spec: &str) -> Option<Option<(MapSource, TileMeta)>> {
    let lib = downrange_setup::workspace::imagery_dir();
    let candidates = [std::path::PathBuf::from(spec), lib.join(spec), lib.join(format!("{spec}.pmtiles"))];
    let found = candidates.iter().find(|p| p.exists());
    Some(found.and_then(|p| downrange_maps::Imagery::open(p).ok()).map(|img| {
        let meta = meta_of(&img);
        (MapSource::Open(std::sync::Arc::new(img)), meta)
    }))
}

#[cfg(target_arch = "wasm32")]
fn open_source(ctx: &egui::Context, spec: &str) -> Option<Option<(MapSource, TileMeta)>> {
    if spec.ends_with(".pmtiles") {
        // A pack is one file: fetched whole, then read from memory.
        let bytes = crate::web::fetched(ctx, spec)?;
        return Some(bytes.and_then(|b| downrange_maps::Imagery::from_pack_bytes(spec, b).ok()).map(|img| {
            let meta = meta_of(&img);
            (MapSource::Open(std::sync::Arc::new(img)), meta)
        }));
    }
    let meta = tile_meta(ctx, spec)?;
    Some(meta.map(|m| (MapSource::WebFolder(spec.to_string()), m)))
}

/// A tile of `src` as a texture: `None` while still being fetched, `Some(None)` if missing.
fn tile_texture(ctx: &egui::Context, src: &MapSource, key: &str, z: u32, x: u32, y: u32) -> Option<Option<egui::TextureHandle>> {
    match src {
        MapSource::Open(img) => {
            let t = downrange_maps::Tile { z: z as u8, x, y };
            Some(img.get(t).and_then(|b| decode_tile(ctx, &format!("{key}/{z}/{x}/{y}"), &b)))
        }
        MapSource::WebFolder(dir) => load_tile(ctx, dir, z, x, y),
    }
}

fn decode_tile(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

#[cfg(not(target_arch = "wasm32"))]
type LibraryEntry = (String, Option<downrange_maps::Bounds>, u8);
#[cfg(not(target_arch = "wasm32"))]
static LIBRARY_SEEN: std::sync::Mutex<Option<(web_time::Instant, Vec<LibraryEntry>)>> = std::sync::Mutex::new(None);

/// The library entry with the sharpest imagery round a point, for a map that names none.
/// The library is looked at again every few seconds, so a download shows up by itself.
#[cfg(not(target_arch = "wasm32"))]
fn library_for(lat: f64, lon: f64) -> Option<String> {
    let mut seen = LIBRARY_SEEN.lock().ok()?;
    let stale = seen.as_ref().is_none_or(|(when, _)| when.elapsed().as_secs_f64() > 5.0);
    if stale {
        let lib = downrange_setup::workspace::imagery_dir();
        let list = downrange_maps::source::library(&lib)
            .into_iter()
            .filter_map(|(p, img)| img.ok().map(|i| (p.to_string_lossy().into_owned(), i.bounds, i.max_zoom)))
            .collect();
        *seen = Some((web_time::Instant::now(), list));
    }
    let (_, list) = seen.as_ref()?;
    list.iter()
        .filter(|(_, b, _)| b.is_some_and(|b| b.contains(lat, lon)))
        .max_by_key(|(_, _, z)| *z)
        .map(|(p, _, _)| p.clone())
}

#[cfg(target_arch = "wasm32")]
fn library_for(_lat: f64, _lon: f64) -> Option<String> {
    None
}

/// Forget the library listing, so the next map looks again (after a download or a removal).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn library_changed(state: &mut DashState) {
    if let Ok(mut seen) = LIBRARY_SEEN.lock() {
        *seen = None;
    }
    state.sources.clear();
    state.tiles.clear();
}

/// What `source.toml` in a tile folder says: `None` while it is still being fetched (in a
/// browser), `Some(None)` if there is none.
#[cfg(target_arch = "wasm32")]
fn tile_meta(ctx: &egui::Context, dir: &str) -> Option<Option<TileMeta>> {
    let text = read_tile_file(ctx, dir, "source.toml")?;
    Some(text.and_then(|b| toml::from_str(std::str::from_utf8(&b).ok()?).ok()))
}

/// One file of a tile folder. On the desktop it is read from disk. In a browser the folder is
/// on the site that serves the page and the file is fetched: `None` until it arrives.
#[cfg(not(target_arch = "wasm32"))]
fn read_tile_file(_ctx: &egui::Context, dir: &str, file: &str) -> Option<Option<Vec<u8>>> {
    Some(std::fs::read(std::path::Path::new(dir).join(file)).ok())
}

#[cfg(target_arch = "wasm32")]
fn read_tile_file(ctx: &egui::Context, dir: &str, file: &str) -> Option<Option<Vec<u8>>> {
    crate::web::fetched(ctx, &format!("{}/{file}", dir.trim_end_matches('/')))
}

/// Web Mercator: world pixels at zoom `z`, 256 to a tile.
fn merc(lat: f64, lon: f64, z: u32) -> (f64, f64) {
    let n = 256.0 * 2f64.powi(z as i32);
    let lat = lat.clamp(-85.05, 85.05).to_radians();
    (
        (lon + 180.0) / 360.0 * n,
        (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0 * n,
    )
}

/// Tile `z/x/y.jpg` of a tile folder as a texture: `None` while it is still being fetched,
/// `Some(None)` if there is no such tile.
fn load_tile(ctx: &egui::Context, dir: &str, z: u32, x: u32, y: u32) -> Option<Option<egui::TextureHandle>> {
    let name = format!("{z}/{x}/{y}.jpg");
    let bytes = read_tile_file(ctx, dir, &name)?;
    Some(bytes.and_then(|b| {
        let img = image::load_from_memory(&b).ok()?.to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
        Some(ctx.load_texture(format!("{dir}/{name}"), color, egui::TextureOptions::LINEAR))
    }))
}

/// Text on a dark backing, so it reads over imagery.
fn label_on(painter: &egui::Painter, pos: Pos2, align: Align2, text: String, font: FontId, colour: Color32) -> Rect {
    let g = painter.layout_no_wrap(text, font, colour);
    let rect = align.anchor_size(pos, g.size()).expand(3.0);
    painter.rect_filled(rect, 3.0, Color32::from_black_alpha(170));
    painter.galley(rect.min + Vec2::splat(3.0), g, colour);
    rect
}

/// The ground track over satellite imagery kept beside the layout, at a fixed scale around
/// the site. Nothing is fetched while the console runs: without the tiles it says so and
/// draws the coastline map instead.
#[cfg(test)]
mod recovery_tests {
    use super::range_bearing;

    #[test]
    fn range_and_bearing_are_right_on_known_offsets() {
        // 0.01 degree north is 1111.95 m on this sphere; due east at the equator likewise.
        let (d, b) = range_bearing([32.9395, -106.9114], [32.9495, -106.9114]);
        assert!((d - 1111.95).abs() < 0.1 && b.abs() < 1e-6, "{d} {b}");
        let (d, b) = range_bearing([0.0, 0.0], [0.0, 0.01]);
        assert!((d - 1111.95).abs() < 0.1 && (b - 90.0).abs() < 1e-6, "{d} {b}");
        let (_, b) = range_bearing([39.3897, -8.2899], [39.3800, -8.3000]);
        assert!((180.0..270.0).contains(&b), "south-west is {b}");
    }
}

#[cfg(test)]
mod scale_tests {
    use super::{end_decimals, fit_text, quiet_after};

    #[test]
    fn a_channel_is_quiet_after_three_of_its_gaps_and_never_before_two_seconds() {
        assert_eq!(quiet_after(None), 2.0);
        assert_eq!(quiet_after(Some(0.1)), 2.0);
        assert_eq!(quiet_after(Some(1.0)), 3.0);
        assert_eq!(quiet_after(Some(5.0)), 15.0);
        assert_eq!(quiet_after(Some(f64::NAN)), 2.0);
    }

    #[test]
    fn scale_ends_use_no_more_places_than_the_span_or_the_channel() {
        // A -30 to 90 kW gauge on a channel shown to 1 place reads "-30" and "90".
        assert_eq!(end_decimals(Some(1), 120.0), 0);
        // A 0 to 1 scale needs a place even when the channel has none set.
        assert_eq!(end_decimals(None, 1.0), 1);
        // A channel shown as whole numbers never gets places on its scale.
        assert_eq!(end_decimals(Some(0), 1.0), 0);
    }

    #[test]
    fn long_lines_are_cut_with_an_ellipsis() {
        let chars = |t: &str| t.chars().count() as f32;
        assert_eq!(fit_text("WARN TC4 68.8 °C", 40.0, chars), "WARN TC4 68.8 °C");
        assert_eq!(fit_text("WARN TC4 68.8 °C", 9.0, chars), "WARN TC4…");
        assert_eq!(fit_text("WARN", 0.5, chars), "…");
    }
}

/// A channel in detail, for the window a click on a value opens: what it reads, its limits,
/// how it has moved over the last ten minutes kept, and its recent limit changes. ISA-101's
/// level 4; Open MCT's "view historical data".
pub fn detail(ui: &mut egui::Ui, cx: &Ctx<'_>, name: &str) {
    let p = pal();
    let Some(i) = cx.ch(name) else {
        ui.label(format!("{name} is not in this mission."));
        return;
    };
    let info = &cx.hello.channels[i];
    let plain = Widget::new(Kind::Value);
    let s = shown(cx, &plain, name);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(view::label(info)).font(bold(16.0)).color(p.text));
        ui.label(egui::RichText::new(name).font(prop(11.0)).color(p.dim));
    });
    ui.horizontal(|ui| {
        let text = s.state.clone().unwrap_or_else(|| s.text.clone());
        ui.label(egui::RichText::new(text).font(mono(28.0)).color(s.color));
        ui.label(egui::RichText::new(&s.unit).font(prop(14.0)).color(p.dim));
        let level = cx.level(i);
        if level > 0 {
            ui.label(
                egui::RichText::new(limits::level_name(level).to_uppercase())
                    .font(bold(13.0))
                    .color(level_color(level)),
            );
        }
    });
    match cx.at(i) {
        Some((t, _, _)) => {
            let age = (cx.reading_us() - t).max(0) as f64 / 1e6;
            ui.label(
                egui::RichText::new(format!("last sample {} ({} ago)", cx.when(t), age_text(age)))
                    .font(prop(11.0))
                    .color(p.dim),
            );
        }
        None => {
            ui.label(egui::RichText::new("no samples yet").font(prop(11.0)).color(p.dim));
        }
    }
    let num = |v: f64| view::number(v, info.decimals);
    let unit = view::unit(&info.unit);
    if let Some(l) = info.limit {
        let mut parts = Vec::new();
        for (v, what) in [
            (l.alarm_low, "alarm below"),
            (l.warn_low, "warn below"),
            (l.warn_high, "warn above"),
            (l.alarm_high, "alarm above"),
        ] {
            if let Some(v) = v {
                parts.push(format!("{what} {} {unit}", num(v)));
            }
        }
        let mut text = parts.join(",  ");
        if l.persist > 1 {
            text.push_str(&format!(".  Changes after {} samples agree", l.persist));
        }
        ui.label(egui::RichText::new(text).font(prop(12.0)).color(p.text));
    } else {
        ui.label(egui::RichText::new("no limits set").font(prop(12.0)).color(p.dim));
    }
    let samples = cx.series(name, Some(600.0), 4000);
    let finite: Vec<f64> = samples.iter().map(|s| s.1).filter(|v| v.is_finite()).collect();
    if !finite.is_empty() {
        let (lo, hi) = finite.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let mean = finite.iter().sum::<f64>() / finite.len() as f64;
        ui.label(
            egui::RichText::new(format!(
                "last 10 min kept: low {} , high {} , mean {} {unit}",
                num(lo),
                num(hi),
                num(mean)
            ))
            .font(prop(12.0))
            .color(p.text),
        );
    }
    let now = cx.now_us;
    let pts: Vec<[f64; 2]> = samples
        .iter()
        .filter(|s| s.1.is_finite())
        .map(|s| [(s.0 - now) as f64 / 1e6, s.1])
        .collect();
    egui_plot::Plot::new(("detail", name))
        .height(200.0)
        .allow_scroll(false)
        .allow_zoom(false)
        .allow_drag(false)
        .x_axis_label("seconds before now")
        .show(ui, |pui| {
            if let Some(l) = info.limit {
                for (v, c) in [(l.alarm_low, p.bad), (l.warn_low, p.warn), (l.warn_high, p.warn), (l.alarm_high, p.bad)] {
                    if let Some(v) = v {
                        pui.hline(egui_plot::HLine::new("", v).color(c.gamma_multiply(0.8)).width(1.0));
                    }
                }
            }
            pui.line(
                egui_plot::Line::new(view::label(info), egui_plot::PlotPoints::from(pts))
                    .color(series_color(0))
                    .width(line_width()),
            );
        });
    let changes: Vec<&limits::AlarmRec> = cx.m.alarm_log.iter().rev().filter(|r| r.channel as usize == i).take(6).collect();
    if !changes.is_empty() {
        ui.add_space(4.0);
        ui.label(egui::RichText::new("Limit changes, newest first").font(bold(12.0)).color(p.text));
        for r in changes {
            ui.label(
                egui::RichText::new(format!(
                    "{}   {} to {}   at {} {unit}",
                    cx.when(r.t_us),
                    limits::level_name(r.from),
                    limits::level_name(r.to),
                    num(r.value)
                ))
                .font(prop(11.5))
                .color(level_color(r.to)),
            );
        }
    }
}

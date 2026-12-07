//! Dashboards: pages of widgets, read from a layout file or generated from the mission's channels.
//!
//!   theme = "dark"
//!
//!   [[page]]
//!   name = "Power"
//!   columns = 4
//!     [[page.widget]]
//!     kind = "gauge"
//!     channel = "eps.vbat"
//!     min = 6.5
//!     max = 8.5
//!     [[page.widget]]
//!     kind = "plot"
//!     channels = ["eps.vbat", "eps.i_solar"]
//!     span = [3, 2]
//!
//! No layout file is needed: `Layout::auto` builds pages from the channel list the daemon sends.
//! "Save layout" writes that generated layout out as a file to edit. See docs/12-dashboards.md.

use downrange_core::ipc::Hello;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// One channel as a large number, with its unit, state name and limit colour.
    Value,
    /// One channel on a dial with its limit bands.
    Gauge,
    /// One channel as a lamp: green, amber or red by limit level. Without a limit, lit when non-zero.
    Light,
    /// Several channels, one row each: value, unit, limit level.
    Table,
    /// Several channels against time.
    Plot,
    /// Channels out of limits now, and the log of changes.
    Alarms,
    /// A vehicle outline turned by an attitude quaternion.
    Attitude,
    /// A latitude/longitude track on a flat map with coastlines.
    Map,
    /// A latitude/longitude/height track in three dimensions around its starting point.
    Trajectory,
    /// The Earth with a track around it, for orbits.
    Globe,
    /// A fixed line of text: a heading or a note.
    Text,
    /// One channel as a large number over a sparkline of its recent history.
    Stat,
    /// One channel as a horizontal bar against its range, with limit bands marked.
    Bar,
    /// A state channel against time: one coloured block per state, named.
    Timeline,
    /// A camera: the newest frame from an image file or an MJPEG stream.
    Camera,
    /// A schematic (P&ID): tanks, valves, pumps, pipes and sensors bound to channels.
    Schematic,
    /// A diagram drawn from a system definition file: components, ports and connections, each
    /// showing the state of its telemetry. Editable in edit mode.
    System,
    /// Clocks in large type: the console's `[[clock]]` list, or the kinds named in `clocks`.
    Clock,
    /// An artificial horizon with a heading scale, from an attitude quaternion or from roll,
    /// pitch and heading channels: the instrument a pilot reads.
    Horizon,
    /// Where a satellite is in the sky above the ground station: azimuth around, elevation in.
    Sky,
    /// Laps against distance round the lap: a list of laps with sector times, the time gained
    /// or lost on one lap against another, and channels such as speed and throttle for both.
    Laps,
    /// The run as a terminal shows it: every alarm and return to limits, sequence steps,
    /// procedure ticks and notes, and link trouble, timestamped, newest at the bottom.
    Log,
    /// The overview: one tile per page with the worst limit state on it, out-of-limits pages
    /// first. Quiet while everything is in limits. Clicking a tile opens that page. `channels`
    /// may list page names to show only those.
    Status,
}

/// A symbol on a schematic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// A vessel. With a channel: filled to its value between `min` and `max`.
    Tank,
    /// A valve. With a channel: open when the value is not zero (or equals `open_when`).
    Valve,
    /// A pump. With a channel: running when the value is not zero.
    Pump,
    /// An engine or thruster. With a channel: firing when the value is not zero.
    Engine,
    /// A line through `points`. With a channel: drawn as flowing when the value is not zero.
    Pipe,
    /// A boxed live value at a point, coloured by its limit level.
    Sensor,
    /// Fixed text.
    Label,
}

/// One symbol. Positions are in the schematic's own grid units (see `Widget::grid`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub kind: ItemKind,
    /// Centre of the symbol. Not used by a pipe.
    #[serde(default)]
    pub at: [f32; 2],
    /// Width and height, for a tank. Default [10, 20].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    /// The corners of a pipe, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Tank: the values that mean empty and full. Default 0 and 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Valve, pump, engine, pipe: the value that means open or on. Default: anything but zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_when: Option<f64>,
    /// Valve: draw it for a vertical line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vertical: bool,
}

/// Whose console this is. Replaces the Downrange name in the window.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Brand {
    /// Shown at the left of the top bar and in window titles. Empty: "Downrange".
    pub name: String,
    /// Path to a PNG or JPEG shown before the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// "#rrggbb": selected tabs, sliders and other highlights.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
}

impl Brand {
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            "Downrange"
        } else {
            self.name.trim()
        }
    }
}

/// The layout file format this build writes. A file with a higher number is refused.
pub const LAYOUT_VERSION: u32 = 1;

/// When a side panel of the Plots page is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    /// Shown when the window is wide enough.
    #[default]
    Auto,
    Always,
    Never,
}

/// How the workstation looks. Everything here can also be changed in the "view" window and is
/// written out by Layout, Save layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct UiSettings {
    /// The line with the mission name and connection state.
    pub top_bar: bool,
    /// The link, recorder and memory counters along the bottom.
    pub health_bar: bool,
    /// The row of page tabs. Without it, change page with PageUp and PageDown.
    pub tabs: bool,
    /// Notes above a page, such as "no new telemetry". Alarm counts stay in the tab row.
    pub banners: bool,
    /// The title line of each widget.
    pub titles: bool,
    /// Small hints such as "drag to turn".
    pub hints: bool,
    /// Colour only what is abnormal. A value inside its limits is drawn in plain text colour,
    /// so amber and red are the only colours on a healthy page. Lamps stay green when good.
    pub quiet: bool,
    pub channel_panel: Show,
    pub analysis_panel: Show,
    /// Whole-interface zoom. Kept between 0.6 and 2.5.
    pub scale: f32,
    /// Text size factor for dashboards. Kept between 0.7 and 2.0.
    pub text_scale: f32,
    /// Path to a .ttf or .otf file used for proportional text.
    pub font: Option<String>,
    /// Path to a .ttf or .otf file used for numbers and monospace text.
    pub mono_font: Option<String>,
    /// "en" or "ko".
    pub language: String,
    /// Thickness of plotted lines, points. Kept between 0.5 and 6. Thicker reads better in
    /// sunlight and from across a room.
    pub line_width: f32,
    /// Corner radius of widgets, points.
    pub rounding: f32,
    /// Space between widgets, points.
    pub gap: f32,
    /// A page drops columns until each is at least this wide, so a narrow window stays readable.
    pub min_column_width: f32,
    /// Columns stop growing at this width, so a very wide window does not stretch widgets.
    pub max_column_width: f32,
    /// Let a page scroll when the window is too small for it. Off: the page always fits the
    /// window, and the widgets that matter least are hidden until there is room for them.
    pub scroll: bool,
    /// Units every reading is shown in: "metric", "imperial", or "" for each channel's own.
    /// A widget's own `unit` comes first. The data and the recording never change.
    pub units: String,
    /// Plot line colours, "#rrggbb". Empty: the built-in six.
    pub series: Vec<String>,
    /// Colour overrides, "#rrggbb", by name: text dim good warn bad panel grid track land background.
    pub colors: std::collections::BTreeMap<String, String>,
}

impl Default for UiSettings {
    fn default() -> Self {
        UiSettings {
            top_bar: true,
            health_bar: true,
            tabs: true,
            banners: true,
            titles: true,
            hints: true,
            quiet: true,
            channel_panel: Show::Auto,
            analysis_panel: Show::Auto,
            scale: 1.0,
            text_scale: 1.0,
            line_width: 1.4,
            font: None,
            mono_font: None,
            language: "en".into(),
            rounding: 6.0,
            gap: 8.0,
            min_column_width: 170.0,
            max_column_width: 900.0,
            scroll: false,
            units: String::new(),
            series: Vec::new(),
            colors: Default::default(),
        }
    }
}

pub const COLOR_NAMES: [&str; 10] = ["text", "dim", "good", "warn", "bad", "panel", "grid", "track", "land", "background"];

/// "#rrggbb" or "rrggbb" to [r, g, b].
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

impl UiSettings {
    /// Pull every number into its allowed range and reject what cannot be repaired.
    /// Nobody should be able to make the interface unusable from a config file.
    pub fn validate(&mut self) -> Result<(), String> {
        let fix = |v: &mut f32, lo: f32, hi: f32, default: f32| {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { default };
        };
        fix(&mut self.scale, 0.6, 2.5, 1.0);
        fix(&mut self.text_scale, 0.7, 2.0, 1.0);
        fix(&mut self.line_width, 0.5, 6.0, 1.4);
        fix(&mut self.rounding, 0.0, 24.0, 6.0);
        fix(&mut self.gap, 0.0, 40.0, 8.0);
        fix(&mut self.min_column_width, 80.0, 600.0, 170.0);
        fix(&mut self.max_column_width, 200.0, 4000.0, 900.0);
        self.max_column_width = self.max_column_width.max(self.min_column_width);
        if !crate::i18n::LANGUAGES.iter().any(|l| l.0 == self.language) {
            return Err(format!("[ui] language '{}' is not known. Use one of: en, ko", self.language));
        }
        for (name, hex) in &self.colors {
            if !COLOR_NAMES.contains(&name.as_str()) {
                return Err(format!("[ui.colors] '{name}' is not a colour name. Use: {}", COLOR_NAMES.join(" ")));
            }
            if parse_hex(hex).is_none() {
                return Err(format!("[ui.colors] {name} = \"{hex}\" is not a colour. Write it as \"#rrggbb\""));
            }
        }
        if self.series.len() > 16 || self.series.iter().any(|h| parse_hex(h).is_none()) {
            return Err("[ui] series must be at most 16 colours written as \"#rrggbb\"".into());
        }
        Ok(())
    }
}

/// A second window showing one page. `[[window]]` in a layout file opens it at start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowDef {
    /// Page name.
    pub page: String,
    /// Which vehicle, when the workstation is connected to several: its mission name or its number from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vehicle: Option<String>,
    /// Inner size in points.
    #[serde(default = "window_size")]
    pub size: [f32; 2],
}

fn layout_version() -> u32 {
    LAYOUT_VERSION
}

fn window_size() -> [f32; 2] {
    [900.0, 600.0]
}

/// The smallest and largest window the workstation allows, in points.
/// The most rows one widget can span. Columns stop at 12; rows go further, because a page
/// with short rows (`row_height`) needs tall spans to give a map or a plot its height.
pub const MAX_ROWS: usize = 64;

pub const MIN_WINDOW: [f32; 2] = [640.0, 420.0];
pub const MAX_WINDOW: [f32; 2] = [7680.0, 4320.0];

fn one_by_one() -> [usize; 2] {
    [1, 1]
}

/// How a part moves with its channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    /// It doesn't: a body tube, a fixed fin, a camera that only lights up.
    #[default]
    Fixed,
    /// Turns about `axis` through `pivot` by the channel's value in degrees: a servo, a fin,
    /// a canard, an airbrake flap on a hinge.
    Turn,
    /// Moves along `axis` by the channel's value: airbrake tabs, fairing halves, a slider.
    Slide,
    /// Drawn only while `active`: a parachute, a camera that is recording, a flame.
    Show,
    /// Drawn only while not `active`: a fairing that has gone, a stage that has separated.
    Hide,
}

impl Motion {
    pub const ALL: [Motion; 5] = [Motion::Fixed, Motion::Turn, Motion::Slide, Motion::Show, Motion::Hide];
    pub fn name(self) -> &'static str {
        match self {
            Motion::Fixed => "fixed",
            Motion::Turn => "turn",
            Motion::Slide => "slide",
            Motion::Show => "show",
            Motion::Hide => "hide",
        }
    }
}

fn is_fixed(m: &Motion) -> bool {
    *m == Motion::Fixed
}
fn default_shape() -> String {
    "box".into()
}
fn unit_size() -> [f64; 3] {
    [0.1, 0.1, 0.1]
}
fn one_copy() -> u8 {
    1
}
fn is_one(n: &u8) -> bool {
    *n == 1
}
fn is_zero(x: &f64) -> bool {
    *x == 0.0
}
fn is_origin(v: &[f64; 3]) -> bool {
    *v == [0.0; 3]
}

/// attitude: one part of the vehicle, drawn in the 3-D view and, if it has a channel, moved
/// or lit by it. Positions and sizes are in the vehicle's units: the built-in rocket's (1.9
/// long, 0.28 across, z up its long axis), the model file's own units when `model` is a file,
/// or any unit you like with `model = "none"`, when the parts are the whole vehicle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// box, cylinder, cone, fin, plate, ring, or the path of a .stl or .obj file in the
    /// vehicle's units. Cylinders and cones stand on their base along +z; a fin's root is on
    /// the z axis and it spans along +x; a plate lies across x, facing out along +x.
    #[serde(default = "default_shape")]
    pub shape: String,
    /// Where its base or centre goes, before `roll`.
    #[serde(default, skip_serializing_if = "is_origin")]
    pub at: [f64; 3],
    /// [x, y, z] extents. A cylinder's or cone's x is its diameter; a fin's is its span and its
    /// z its root chord. Not used by a model file.
    #[serde(default = "unit_size")]
    pub size: [f64; 3],
    /// Turned this many degrees about the vehicle's long axis (z), with everything it does.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub roll: f64,
    /// Cylinder, cone, ring: only this many degrees of it, centred on +x. 180 is a fairing half.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<f64>,
    /// Repeated this many times evenly round the long axis: 4 fins, 2 fairing halves.
    #[serde(default = "one_copy", skip_serializing_if = "is_one")]
    pub copies: u8,
    /// The channel that moves or lights it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// One channel per copy, in order round the axis, when each has its own: four fin servos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<String>,
    #[serde(default, rename = "move", skip_serializing_if = "is_fixed")]
    pub motion: Motion,
    /// The axis it turns about or slides along, in its own frame before `roll`. Default x:
    /// outward from the long axis, which is a fin's span and the way an airbrake opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<[f64; 3]>,
    /// The point it turns about, in its own frame before `roll`. Default: `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 3]>,
    /// Channel values that map to `output`, such as a servo's [1000, 2000] microseconds.
    /// Values outside are held at the ends. Without it the value is used as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<[f64; 2]>,
    /// What `input` maps to: degrees for a turn, vehicle units for a slide. With `active` and
    /// no `input`: where it rests and where it goes when active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<[f64; 2]>,
    /// When the part counts as on, lit in the view and listed as ON: "> 0.5", "!= 0", "== 3",
    /// or a state name such as "DEPLOYED".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    /// "#rrggbb". Default: the text colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Part {
    pub fn new(shape: &str) -> Self {
        Part {
            name: String::new(),
            shape: shape.into(),
            at: [0.0; 3],
            size: unit_size(),
            roll: 0.0,
            arc: None,
            copies: 1,
            channel: None,
            channels: Vec::new(),
            motion: Motion::Fixed,
            axis: None,
            pivot: None,
            input: None,
            output: None,
            active: None,
            color: None,
        }
    }

    /// A shape that is a model file rather than a built-in one.
    pub fn is_file(&self) -> bool {
        let l = self.shape.to_ascii_lowercase();
        l.ends_with(".stl") || l.ends_with(".obj")
    }

    /// The channel of copy `k`.
    pub fn channel_of(&self, k: usize) -> Option<&str> {
        self.channels.get(k).or(self.channel.as_ref()).map(String::as_str)
    }
}

/// The shapes a part can be, besides a model file.
pub const PART_SHAPES: [&str; 6] = ["box", "cylinder", "cone", "fin", "plate", "ring"];

/// Which axes an arrow's three channels are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Frame {
    /// The frame the attitude is measured from, usually the pad's: z up.
    #[default]
    World,
    /// The vehicle's own axes: it turns with the vehicle.
    Body,
}

fn is_world(f: &Frame) -> bool {
    *f == Frame::World
}

/// attitude: an arrow drawn from the vehicle, such as its velocity or the thrust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arrow {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// x, y and z components.
    pub channels: [String; 3],
    #[serde(default, skip_serializing_if = "is_world")]
    pub frame: Frame,
    /// Where it starts, in the vehicle's units. Default: the middle of the vehicle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// The size drawn full length, in the channels' unit. Default: the largest in the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// value, gauge, light.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// table, plot. A name, or a pattern ending in ".*" for every channel of a packet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<String>,
    /// [columns, rows] this widget covers.
    #[serde(default = "one_by_one")]
    pub span: [usize; 2],
    /// Which widgets stay when the window is too small for the whole page: 1 stays longest,
    /// 3 goes first. Default: 1 for single readings, alarms and the overview, 2 for plots,
    /// tables, maps and diagrams, 3 for text and the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// [column, row] of its top-left cell, counted from 0, when it has been put somewhere by
    /// hand. Without it the widget takes the first free spot. Ignored when a narrow window has
    /// dropped columns: then everything flows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[usize; 2]>,
    /// gauge: ends of the dial. Default: from the limit bands, or the data seen so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// value, gauge: show in this unit instead of the channel's own, e.g. "ft" for a channel in "m".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// plot: seconds of history. map, trajectory, globe: seconds of track drawn. Default: all held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_s: Option<f64>,
    /// map, trajectory, globe: channels in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lon: Option<String>,
    /// trajectory, globe: height channel. Its unit (m or km) is read from the mission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    /// attitude (and globe, to draw body axes): quaternion channels, scalar first: [w, x, y, z].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quat: Option<[String; 4]>,
    /// attitude: "rocket", "satellite" or "axes".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Digits after the decimal point. Default: chosen from the size of the number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    /// Draw this widget from another connected vehicle: its mission name or its number from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vehicle: Option<String>,
    /// plot: list the channels and their newest values beside the plot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub values: bool,
    /// camera: an image file that some other program keeps rewriting, or an MJPEG stream
    /// ("http://127.0.0.1:8080/stream").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// camera: most frames shown per second, 1 to 60. Default 15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f32>,
    /// schematic: width and height of the drawing in its own units. Default [100, 60].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<[f32; 2]>,
    /// schematic: the symbols.
    #[serde(default, rename = "item", skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    /// system: path to the system definition file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// system: where each component sits on this diagram, by component id. The definition
    /// itself holds no positions, so the same system can be drawn several ways.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub place: std::collections::BTreeMap<String, [f32; 2]>,
    /// plot, timeline: a fixed time axis, seconds from T-0, such as [-30, 240] for a whole
    /// flight. Without it the axis is `window_s` long, fills from the left, then moves on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_range: Option<[f64; 2]>,
    /// plot: a logarithmic value axis, for vacuum pressure and other values across decades.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log: bool,
    /// map: a folder of imagery tiles (z/x/y.jpg), relative to the layout file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiles: Option<String>,
    /// map: a fixed view, [latitude, longitude] of its centre, and `radius_m` around it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_m: Option<f64>,
    /// map: [latitude, longitude] of the ground station or pad. Distance and bearing to the last
    /// fix are from here. Without it, from `centre`, and without that, from the first fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<[f64; 2]>,
    /// clock: which clocks, by kind ("met", "utc", "next"...). Empty: the console's own list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clocks: Vec<crate::ops::ClockKind>,
    /// horizon: roll, pitch and heading channels in degrees, when there is no quaternion.
    /// sky: azimuth and elevation channels in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angles: Option<Vec<String>>,
    /// map: colour the path by this channel, with a legend in its unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_by: Option<String>,
    /// map: heading channel in degrees from north, for the arrow on the vehicle. Without it
    /// the arrow points along the last stretch of the path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// map, laps: the lap counter channel. Laps run from where it goes up to where it goes up
    /// again. On a map it marks the line and the sectors and fades laps before this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lap: Option<String>,
    /// map, laps: the car's own time-into-lap channel, seconds. Crossings are then timed as
    /// well as the car times them, not only as often as the counter is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lap_timer: Option<String>,
    /// map, laps: where sectors end, as shares of the lap. Default [0.333, 0.667], three sectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sectors: Option<Vec<f64>>,
    /// map, trajectory: show the instantaneous impact point worked out from the fixes, and how
    /// it moved. Needs `alt`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub impact: bool,
    /// trajectory: open in the side view, height against distance from the pad.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub side: bool,
    /// globe, map: where the orbit goes over the next revolution, and its period and height,
    /// worked out from the fixes (two-body: no drag, no J2). Needs `alt`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub predict: bool,
    /// globe, map: outline the ground that sees the spacecraft at least this many degrees above
    /// the horizon. Needs `alt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_el: Option<f64>,
    /// attitude: the vehicle's parts, drawn on or instead of `model`, and moved by channels.
    #[serde(default, rename = "part", skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    /// attitude: arrows such as velocity, acceleration or a force.
    #[serde(default, rename = "vector", skip_serializing_if = "Vec::is_empty")]
    pub vectors: Vec<Arrow>,
}

/// What a parts list must get right, named by part, so a typo says where it is.
pub fn check_parts(w: &Widget) -> Result<(), String> {
    if w.parts.len() > 64 {
        return Err("an attitude widget takes at most 64 parts".into());
    }
    for (k, p) in w.parts.iter().enumerate() {
        let who = if p.name.is_empty() {
            format!("part {}", k + 1)
        } else {
            format!("part '{}'", p.name)
        };
        if !p.is_file() && !PART_SHAPES.contains(&p.shape.as_str()) {
            return Err(format!(
                "{who}: shape '{}' isn't one of {} or a .stl or .obj file",
                p.shape,
                PART_SHAPES.join(", ")
            ));
        }
        let finite = |v: &[f64]| v.iter().all(|x| x.is_finite());
        if !finite(&p.at) || !finite(&p.size) || !p.roll.is_finite() || p.size.iter().any(|x| *x < 0.0) {
            return Err(format!("{who}: at, size and roll must be numbers, and size not negative"));
        }
        if !(1..=16).contains(&p.copies) {
            return Err(format!("{who}: copies must be 1 to 16"));
        }
        if !p.channels.is_empty() && p.channels.len() != p.copies as usize {
            return Err(format!(
                "{who}: channels lists {} but there are {} copies; give one each, or one channel",
                p.channels.len(),
                p.copies
            ));
        }
        if p.arc.is_some_and(|a| !(a > 0.0 && a <= 360.0)) {
            return Err(format!("{who}: arc is degrees, more than 0 and up to 360"));
        }
        if p.axis.is_some_and(|a| !finite(&a) || a.iter().map(|x| x * x).sum::<f64>() < 1e-12) {
            return Err(format!("{who}: axis must be a direction, such as [0, 1, 0]"));
        }
        if p.input.is_some_and(|i| !finite(&i) || i[0] == i[1]) || p.output.is_some_and(|o| !finite(&o)) {
            return Err(format!("{who}: input must be two different numbers, and output two numbers"));
        }
        if p.input.is_some() && p.output.is_none() {
            return Err(format!("{who}: input needs output, what those values become"));
        }
        let has_channel = p.channel.is_some() || !p.channels.is_empty();
        if p.motion != Motion::Fixed && !has_channel {
            return Err(format!("{who}: move = \"{}\" needs a channel", p.motion.name()));
        }
        if matches!(p.motion, Motion::Show | Motion::Hide) && p.active.is_none() {
            return Err(format!(
                "{who}: move = \"{}\" needs active, the rule for when it is on, such as \"> 0.5\"",
                p.motion.name()
            ));
        }
        if p.active.is_some() && !has_channel {
            return Err(format!("{who}: active needs a channel"));
        }
        if let Some(a) = &p.active {
            crate::vehicle::Rule::parse(a).map_err(|e| format!("{who}: active = \"{a}\": {e}"))?;
        }
        if p.color.as_deref().is_some_and(|c| parse_hex(c).is_none()) {
            return Err(format!("{who}: color must be \"#rrggbb\""));
        }
    }
    for (k, a) in w.vectors.iter().enumerate() {
        let who = if a.name.is_empty() {
            format!("vector {}", k + 1)
        } else {
            format!("vector '{}'", a.name)
        };
        if a.channels.iter().any(|c| c.trim().is_empty()) {
            return Err(format!("{who}: channels needs the x, y and z channels"));
        }
        if a.full.is_some_and(|f| !(f > 0.0 && f.is_finite())) {
            return Err(format!("{who}: full must be more than 0"));
        }
        if a.color.as_deref().is_some_and(|c| parse_hex(c).is_none()) {
            return Err(format!("{who}: color must be \"#rrggbb\""));
        }
    }
    Ok(())
}

impl Widget {
    /// Shortest this widget can be drawn, in points at text size 1, before its words collide
    /// or its plot has no room left for data.
    pub fn min_height(&self) -> f32 {
        match self.kind {
            Kind::Text => 20.0,
            Kind::Light => 36.0,
            Kind::Clock | Kind::Bar => 44.0,
            Kind::Value => 52.0,
            Kind::Stat | Kind::Status => 60.0,
            Kind::Alarms | Kind::Log | Kind::Table => 72.0,
            // A title, the header line, a lane and the time axis.
            Kind::Timeline => 90.0,
            Kind::Gauge => 96.0,
            Kind::Plot | Kind::Camera => 100.0,
            Kind::Horizon | Kind::Attitude => 110.0,
            Kind::Map | Kind::Globe | Kind::Trajectory | Kind::Sky => 120.0,
            Kind::Schematic | Kind::System => 140.0,
            Kind::Laps => 160.0,
        }
    }

    /// `priority`, or the default for its kind: 1 stays longest when space runs out.
    pub fn keep(&self) -> u8 {
        self.priority.map(|p| p.clamp(1, 3)).unwrap_or(match self.kind {
            Kind::Value | Kind::Gauge | Kind::Light | Kind::Stat | Kind::Bar | Kind::Alarms | Kind::Status | Kind::Clock | Kind::Horizon => 1,
            Kind::Text | Kind::Log => 3,
            _ => 2,
        })
    }

    /// Every channel this widget reads, with `.*` patterns expanded against `all`.
    pub fn channel_names(&self, all: &[&str]) -> Vec<String> {
        let mut out: Vec<String> = [
            &self.channel,
            &self.lat,
            &self.lon,
            &self.alt,
            &self.color_by,
            &self.heading,
            &self.lap,
            &self.lap_timer,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .chain(self.items.iter().filter_map(|i| i.channel.clone()))
        .chain(self.angles.iter().flatten().cloned())
        .chain(self.quat.iter().flatten().cloned())
        .chain(self.parts.iter().flat_map(|p| p.channel.iter().chain(&p.channels).cloned()))
        .chain(self.vectors.iter().flat_map(|v| v.channels.clone()))
        .collect();
        // An overview's `channels` names pages, not channels.
        let lists: &[String] = if self.kind == Kind::Status { &[] } else { &self.channels };
        for pat in lists {
            if pat.ends_with(".*") {
                out.extend(expand(pat, all.iter().copied()));
            } else {
                out.push(pat.clone());
            }
        }
        out.sort();
        out.dedup();
        out
    }

    pub fn new(kind: Kind) -> Self {
        Widget {
            kind,
            title: None,
            channel: None,
            channels: Vec::new(),
            at: None,
            span: [1, 1],
            priority: None,
            min: None,
            max: None,
            unit: None,
            window_s: None,
            lat: None,
            lon: None,
            alt: None,
            quat: None,
            model: None,
            text: None,
            decimals: None,
            vehicle: None,
            values: false,
            source: None,
            fps: None,
            grid: None,
            items: Vec::new(),
            system: None,
            place: Default::default(),
            x_range: None,
            log: false,
            tiles: None,
            centre: None,
            radius_m: None,
            station: None,
            clocks: Vec::new(),
            angles: None,
            color_by: None,
            heading: None,
            lap: None,
            lap_timer: None,
            sectors: None,
            impact: false,
            side: false,
            predict: false,
            footprint_el: None,
            parts: Vec::new(),
            vectors: Vec::new(),
        }
    }
    pub fn on(mut self, channel: &str) -> Self {
        self.channel = Some(channel.into());
        self
    }
    fn with(mut self, channels: &[&str]) -> Self {
        self.channels = channels.iter().map(|s| s.to_string()).collect();
        self
    }
    fn span(mut self, cols: usize, rows: usize) -> Self {
        self.span = [cols, rows];
        self
    }
    fn titled(mut self, t: &str) -> Self {
        self.title = Some(t.into());
        self
    }
}

fn four() -> usize {
    4
}
fn default_row() -> f32 {
    150.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub name: String,
    /// Put this page in a drop-down on the tab row under this name, with the other pages that
    /// name it, instead of giving it a tab of its own. For detail pages an operator opens now
    /// and then: `menu = "Channels"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<String>,
    /// Number of equal columns across the page.
    #[serde(default = "four")]
    pub columns: usize,
    /// Height of one row in points.
    #[serde(default = "default_row")]
    pub row_height: f32,
    #[serde(default, rename = "widget")]
    pub widgets: Vec<Widget>,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            procedure: Vec::new(),
            downrange_layout: LAYOUT_VERSION,
            theme: Theme::default(),
            brand: Brand::default(),
            ui: UiSettings::default(),
            windows: Vec::new(),
            pages: Vec::new(),
            time: Default::default(),
            sequence: Vec::new(),
            clocks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// Format of this file. Missing: 1.
    #[serde(default = "layout_version", alias = "vectra_layout")]
    pub downrange_layout: u32,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub brand: Brand,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default, rename = "window", skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<WindowDef>,
    #[serde(default, rename = "page")]
    pub pages: Vec<Page>,
    /// Steps of a procedure, shown in a side panel to tick off during a run. Written once,
    /// followed by whoever runs it next.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub procedure: Vec<Step>,
    /// What T-0 is, and the site's time zone.
    #[serde(default, skip_serializing_if = "is_default_time")]
    pub time: crate::ops::TimeConfig,
    /// The planned sequence of a run, from T-0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequence: Vec<crate::ops::SeqStep>,
    /// The clocks along the top of the console.
    #[serde(default, rename = "clock", skip_serializing_if = "Vec::is_empty")]
    pub clocks: Vec<crate::ops::ClockSpec>,
}

fn is_default_time(t: &crate::ops::TimeConfig) -> bool {
    *t == crate::ops::TimeConfig::default()
}

/// One line of the procedure panel.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub text: String,
    /// A channel whose newest value is shown beside the step, for "check tank pressure" steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Ticks itself when this is true, such as "prop.lox_tank_p >= 2300".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Ticks itself when this step of the sequence starts, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Where a widget goes: column, row, columns wide, rows tall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub col: usize,
    pub row: usize,
    pub cols: usize,
    pub rows: usize,
}

impl Page {
    /// Place widgets left to right, top to bottom, each in the first free space it fits.
    /// Returns one cell per widget and the number of rows used.
    pub fn place(&self) -> (Vec<Cell>, usize) {
        self.place_in(self.columns)
    }

    /// How many columns fit in `width` points when none may be narrower than `min_column`.
    /// Never more than the page asks for, never fewer than one.
    pub fn fit_columns(&self, width: f32, gap: f32, min_column: f32) -> usize {
        let full = self.columns.clamp(1, 12);
        // Columns may go a quarter under the minimum before the page reflows: a laptop screen
        // keeps the layout as drawn.
        let fit = ((width + gap) / (min_column * 0.75 + gap)).floor();
        let fit = (if fit.is_finite() { fit as usize } else { 1 }).clamp(1, full);
        // Reflow to a third, a sixth or a half of the columns, so the spans of a twelve-column
        // layout (3, 4, 6, 8, 9) still add up across a row and leave no holes.
        let steps = [
            Some(full),
            full.is_multiple_of(3).then_some(full / 3),
            full.is_multiple_of(6).then_some(full / 6),
            (full.is_multiple_of(2) && !full.is_multiple_of(3)).then_some(full / 2),
            Some(1),
        ];
        steps.into_iter().flatten().find(|&c| c <= fit).unwrap_or(1)
    }

    /// `place` with a different column count: a narrow window gets fewer columns and more rows.
    pub fn place_in(&self, columns: usize) -> (Vec<Cell>, usize) {
        let (cells, rows) = self.place_some(columns, &vec![true; self.widgets.len()]);
        (cells.into_iter().flatten().collect(), rows)
    }

    /// The page in a `width` by `height` space without scrolling. Every widget needs a
    /// smallest readable height for its kind (`Widget::min_height`, times `text_scale`). When
    /// the rows can't give every widget that much, the widgets that matter least are left out,
    /// highest `priority` number first and later widgets before earlier ones, and the rest
    /// flow up into the room they leave. At least one widget always stays.
    pub fn fit(&self, width: f32, height: f32, gap: f32, min_column: f32, text_scale: f32) -> Fit {
        let columns = self.fit_columns(width, gap, min_column);
        let mut keep = vec![true; self.widgets.len()];
        loop {
            let (cells, rows) = self.place_some(columns, &keep);
            let row_h = (height - gap * rows.saturating_sub(1) as f32) / rows.max(1) as f32;
            let short: Vec<bool> = self
                .widgets
                .iter()
                .zip(&cells)
                .map(|(w, c)| c.is_some_and(|c| c.rows as f32 * row_h + gap * (c.rows as f32 - 1.0) < w.min_height() * text_scale))
                .collect();
            let kept = keep.iter().filter(|k| **k).count();
            if !short.contains(&true) || kept <= 1 {
                return Fit { columns, cells, rows };
            }
            // From the least important widgets still showing, the last one that is too short,
            // or the last one if none of them is.
            let worst = (0..keep.len()).filter(|&k| keep[k]).map(|k| self.widgets[k].keep()).max().unwrap_or(1);
            let class: Vec<usize> = (0..keep.len()).filter(|&k| keep[k] && self.widgets[k].keep() == worst).collect();
            let k = class.iter().rev().find(|&&k| short[k]).or(class.last()).copied();
            match k {
                Some(k) => keep[k] = false,
                None => return Fit { columns, cells, rows },
            }
        }
    }

    /// `place_in` for the widgets marked in `keep`; the others get no cell.
    pub fn place_some(&self, columns: usize, keep: &[bool]) -> (Vec<Option<Cell>>, usize) {
        let columns = columns.clamp(1, 12);
        let mut taken: Vec<Vec<bool>> = Vec::new();
        let mut cells: Vec<Option<Cell>> = vec![None; self.widgets.len()];
        // Widgets placed by hand go first, in file order, each at its own cell or the nearest
        // free one below it. The rest then flow into the first free spots around them.
        // With widgets left out, the rest flow up into the room they leave.
        let pinned = columns == self.columns.clamp(1, 12) && keep.iter().all(|k| *k);
        for pass in [true, false] {
            for (k, w) in self.widgets.iter().enumerate() {
                let at = w.at.filter(|_| pinned);
                if at.is_some() != pass || !keep.get(k).copied().unwrap_or(true) {
                    continue;
                }
                // Fewer columns than laid out: each widget keeps its share of the width, so a
                // quarter-width widget stays a quarter and the rows still fill, instead of every
                // span being cut to the new width and leaving holes beside wide widgets.
                let full = self.columns.clamp(1, 12);
                let cols = if columns < full {
                    ((w.span[0] as f32 * columns as f32 / full as f32).round() as usize).clamp(1, columns)
                } else {
                    w.span[0].clamp(1, columns)
                };
                // Rows aren't capped at 12 like columns: a page with short rows needs tall spans.
                let rows = w.span[1].clamp(1, MAX_ROWS);
                let mut row = at.map_or(0, |a| a[1].min(500));
                let only = at.map(|a| a[0].min(columns - cols));
                let cell = 'search: loop {
                    while taken.len() < row + rows {
                        taken.push(vec![false; columns]);
                    }
                    for col in only.map_or(0..=columns - cols, |c| c..=c) {
                        if (row..row + rows).all(|r| (col..col + cols).all(|c| !taken[r][c])) {
                            break 'search Cell { col, row, cols, rows };
                        }
                    }
                    row += 1;
                };
                for row in taken.iter_mut().skip(cell.row).take(cell.rows) {
                    for slot in row.iter_mut().skip(cell.col).take(cell.cols) {
                        *slot = true;
                    }
                }
                cells[k] = Some(cell);
            }
        }
        let used = cells.iter().flatten().map(|c| c.row + c.rows).max().unwrap_or(0);
        if !pinned {
            // Widgets left out, or a narrower window, leave holes. The widgets beside a hole
            // grow into it: down first, then right, so nothing sits next to dead space.
            for _ in 0..2 {
                for cell in cells.iter_mut() {
                    let Some(c) = cell else { continue };
                    while c.row + c.rows < used && taken[c.row + c.rows][c.col..c.col + c.cols].iter().all(|t| !t) {
                        taken[c.row + c.rows][c.col..c.col + c.cols].fill(true);
                        c.rows += 1;
                    }
                    while c.col + c.cols < columns && (c.row..c.row + c.rows).all(|y| !taken[y][c.col + c.cols]) {
                        for row in taken.iter_mut().skip(c.row).take(c.rows) {
                            row[c.col + c.cols] = true;
                        }
                        c.cols += 1;
                    }
                }
            }
        }
        (cells, used)
    }
}

/// A page fitted to a window: one cell per widget, `None` for those left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub columns: usize,
    pub cells: Vec<Option<Cell>>,
    pub rows: usize,
}

impl Fit {
    /// Indexes of the widgets left out.
    pub fn hidden(&self) -> Vec<usize> {
        self.cells.iter().enumerate().filter(|(_, c)| c.is_none()).map(|(k, _)| k).collect()
    }
}

/// Channel names matching a name or a "packet.*" pattern, in mission order.
pub fn expand<'a>(pattern: &str, names: impl Iterator<Item = &'a str>) -> Vec<String> {
    match pattern.strip_suffix(".*") {
        Some(prefix) => names
            .filter(|n| n.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('.')))
            .map(str::to_string)
            .collect(),
        None => names.filter(|n| *n == pattern).map(str::to_string).collect(),
    }
}

impl Layout {
    /// The `[time]`, `[[sequence]]`, `[[clock]]` and procedure conditions all read.
    pub fn check_timing(&self) -> Result<(), String> {
        // Timing: every condition must read, and the plan must be in order and finite.
        for st in &self.sequence {
            if st.name.trim().is_empty() || !st.at.is_finite() || st.duration_s.is_some_and(|d| !d.is_finite() || d < 0.0) {
                return Err(format!(
                    "sequence step '{}': needs a name, a finite `at` and a duration of 0 or more",
                    st.name
                ));
            }
            if let Some(w) = &st.when {
                crate::ops::Cond::parse(w).map_err(|e| format!("sequence step '{}': {e}", st.name))?;
            }
        }
        for (k, st) in self.procedure.iter().enumerate() {
            if let Some(w) = &st.when {
                crate::ops::Cond::parse(w).map_err(|e| format!("procedure step {}: {e}", k + 1))?;
            }
            if let Some(a) = &st.after {
                if !self.sequence.iter().any(|s| s.name.eq_ignore_ascii_case(a)) {
                    return Err(format!("procedure step {}: after = \"{a}\" names no step of the sequence", k + 1));
                }
            }
        }
        if let Some(w) = &self.time.t0_when {
            crate::ops::Cond::parse(w).map_err(|e| format!("[time] t0_when: {e}"))?;
        }
        if let Some(u) = &self.time.t0_utc {
            if crate::ops::parse_utc(u).is_none() {
                return Err(format!("[time] t0_utc = \"{u}\": expected 2026-06-24T15:17:16Z"));
            }
        }
        if self.time.period_s.is_some_and(|p| !(p.is_finite() && p > 0.0)) {
            return Err("[time] period_s must be more than 0".into());
        }
        for c in &self.clocks {
            if c.kind == crate::ops::ClockKind::Since && c.step.is_none() {
                return Err("a \"since\" clock needs step = \"<name of a sequence step>\"".into());
            }
        }
        Ok(())
    }

    pub fn from_toml(text: &str) -> Result<Layout, String> {
        let mut l: Layout = toml::from_str(text).map_err(|e| e.to_string())?;
        l.check_timing()?;
        if l.downrange_layout == 0 || l.downrange_layout > LAYOUT_VERSION {
            return Err(format!(
                "downrange_layout = {} is not a format this build reads (it reads 1 to {LAYOUT_VERSION}). The file was written by a newer Downrange",
                l.downrange_layout
            ));
        }
        l.ui.validate()?;
        if l.brand.name.chars().count() > 60 {
            return Err("[brand] name is longer than 60 characters".into());
        }
        if l.brand.accent.as_deref().is_some_and(|a| parse_hex(a).is_none()) {
            return Err("[brand] accent must be written as \"#rrggbb\"".into());
        }
        if l.windows.len() > 8 {
            return Err("more than 8 windows".into());
        }
        for w in &mut l.windows {
            w.size = [
                w.size[0].clamp(MIN_WINDOW[0], MAX_WINDOW[0]),
                w.size[1].clamp(MIN_WINDOW[1], MAX_WINDOW[1]),
            ];
        }
        if l.pages.len() > 32 {
            return Err("more than 32 pages".into());
        }
        for p in &l.pages {
            if p.name.trim().is_empty() {
                return Err("a page has no name".into());
            }
            if p.columns == 0 || p.columns > 12 {
                return Err(format!("page '{}': columns must be 1 to 12", p.name));
            }
            if !(40.0..=1000.0).contains(&p.row_height) {
                return Err(format!("page '{}': row_height must be 40 to 1000", p.name));
            }
            if p.widgets.len() > 200 {
                return Err(format!("page '{}': more than 200 widgets", p.name));
            }
            for w in &p.widgets {
                let need = |ok: bool, what: &str| {
                    if ok {
                        Ok(())
                    } else {
                        Err(format!("page '{}': a {:?} widget needs {what}", p.name, w.kind).to_lowercase())
                    }
                };
                if (w.predict || w.footprint_el.is_some()) && w.alt.is_none() {
                    return Err(format!(
                        "page '{}': predict and footprint_el need alt = \"...\" as well as lat and lon",
                        p.name
                    ));
                }
                if let Some(el) = w.footprint_el {
                    if !(0.0..90.0).contains(&el) {
                        return Err(format!(
                            "page '{}': footprint_el is an elevation in degrees, from 0 up to 90, not {el}",
                            p.name
                        ));
                    }
                }
                if w.impact && w.alt.is_none() {
                    return Err(format!("page '{}': the impact point needs alt = \"...\" as well as lat and lon", p.name));
                }
                if let Some(sp) = &w.sectors {
                    if sp.len() > 11 || sp.iter().any(|x| !(*x > 0.0 && *x < 1.0)) || sp.windows(2).any(|x| x[1] <= x[0]) {
                        return Err(format!(
                            "page '{}': sectors must be shares of the lap between 0 and 1, rising, such as [0.33, 0.67]",
                            p.name
                        ));
                    }
                }
                match w.kind {
                    Kind::Value | Kind::Gauge | Kind::Light | Kind::Stat | Kind::Bar => need(w.channel.is_some(), "channel = \"...\"")?,
                    // A timeline without a channel shows the planned sequence alone.
                    Kind::Timeline | Kind::Clock => {}
                    Kind::Horizon => need(
                        w.quat.is_some() || w.angles.as_ref().is_some_and(|a| a.len() >= 2),
                        "quat = [w, x, y, z] or angles = [roll, pitch, heading]",
                    )?,
                    Kind::Sky => need(w.angles.as_ref().is_some_and(|a| a.len() == 2), "angles = [azimuth, elevation]")?,
                    Kind::Table | Kind::Plot => need(!w.channels.is_empty(), "channels = [...]")?,
                    Kind::Map => need(w.lat.is_some() && w.lon.is_some(), "lat and lon")?,
                    Kind::Laps => {
                        need(w.lat.is_some() && w.lon.is_some(), "lat and lon")?;
                        need(w.lap.is_some(), "lap = \"<lap counter channel>\"")?;
                        need(!w.channels.is_empty(), "channels = [...] to compare, such as speed")?;
                    }
                    Kind::Trajectory | Kind::Globe => need(w.lat.is_some() && w.lon.is_some() && w.alt.is_some(), "lat, lon and alt")?,
                    Kind::Attitude => {
                        need(
                            w.quat.is_some() || w.angles.as_ref().is_some_and(|a| a.len() == 3) || !w.parts.is_empty(),
                            "quat = [w, x, y, z], angles = [roll, pitch, yaw], or parts to show",
                        )?;
                        check_parts(w).map_err(|e| format!("page '{}': {e}", p.name))?;
                    }
                    Kind::Text => need(w.text.is_some(), "text = \"...\"")?,
                    Kind::Alarms | Kind::Log | Kind::Status => {}
                    Kind::Camera => {
                        need(
                            w.source.as_deref().is_some_and(|s| !s.trim().is_empty()),
                            "source = \"<file or http:// url>\"",
                        )?;
                        if w.fps.is_some_and(|f| !(1.0..=60.0).contains(&f)) {
                            return Err(format!("page '{}': camera fps must be 1 to 60", p.name));
                        }
                    }
                    Kind::System => {
                        need(
                            w.system.as_deref().is_some_and(|s| !s.trim().is_empty()),
                            "system = \"<file.system.toml>\"",
                        )?;
                        if w.place.len() > 5000 || w.place.values().any(|p| p.iter().any(|c| !c.is_finite() || c.abs() > 1e5)) {
                            return Err(format!("page '{}': a system diagram has a position that cannot be drawn", p.name));
                        }
                    }
                    Kind::Schematic => {
                        need(!w.items.is_empty(), "at least one [[page.widget.item]]")?;
                        if w.items.len() > 500 {
                            return Err(format!("page '{}': a schematic has more than 500 items", p.name));
                        }
                        let ok = |v: &[f32; 2]| v.iter().all(|c| c.is_finite() && c.abs() <= 1e5);
                        if w.grid.is_some_and(|g| !ok(&g) || g[0] < 1.0 || g[1] < 1.0) {
                            return Err(format!("page '{}': schematic grid must be two numbers of at least 1", p.name));
                        }
                        for it in &w.items {
                            let bad = !ok(&it.at)
                                || it.size.is_some_and(|s| !ok(&s))
                                || it.points.len() > 64
                                || it.points.iter().any(|q| !ok(q))
                                || (it.kind == ItemKind::Pipe && it.points.len() < 2)
                                || [it.min, it.max, it.open_when].into_iter().flatten().any(|v| !v.is_finite());
                            if bad {
                                return Err(format!(
                                    "page '{}': a schematic {:?} has a position or number that cannot be drawn (a pipe needs 2 to 64 points)",
                                    p.name, it.kind
                                )
                                .to_lowercase());
                            }
                        }
                    }
                }
                if w.span[0] == 0 || w.span[1] == 0 {
                    return Err(format!("page '{}': span must be at least [1, 1]", p.name));
                }
            }
        }
        Ok(l)
    }

    /// Make the file paths in the layout absolute, taking relative ones from `base`, the folder
    /// the layout file is in. A console is then a folder you can move: layout, logo, fonts, model.
    pub fn resolve_paths(&mut self, base: &std::path::Path) {
        let fix = |p: &mut String| {
            let path = std::path::Path::new(p.trim());
            if !p.trim().is_empty() && path.is_relative() {
                *p = base.join(path).to_string_lossy().to_string();
            }
        };
        for slot in [&mut self.brand.logo, &mut self.ui.font, &mut self.ui.mono_font].into_iter().flatten() {
            fix(slot);
        }
        for w in self.pages.iter_mut().flat_map(|p| p.widgets.iter_mut()) {
            if let Some(m) = w.model.as_mut().filter(|m| {
                let l = m.to_ascii_lowercase();
                l.ends_with(".stl") || l.ends_with(".obj")
            }) {
                fix(m);
            }
            if let Some(s) = w.source.as_mut().filter(|s| !s.contains("://")) {
                fix(s);
            }
            for part in w.parts.iter_mut().filter(|p| p.is_file()) {
                fix(&mut part.shape);
            }
            if let Some(s) = w.system.as_mut() {
                fix(s);
            }
            if let Some(s) = w.tiles.as_mut() {
                fix(s);
            }
        }
    }

    pub fn to_toml(&self) -> String {
        let body = toml::to_string_pretty(self).unwrap_or_default();
        format!("# Downrange dashboard layout. Edit and load with: downrange-ui --layout <this file>\n# Widget kinds: value stat bar gauge light table plot timeline alarms attitude map trajectory globe camera schematic system text\n# Everything is described in docs/12-dashboards.md\n\n{body}")
    }

    /// Channels the layout names that the mission does not have. Shown to the operator, not fatal.
    pub fn missing(&self, hello: &Hello) -> Vec<String> {
        let has = |n: &str| hello.channels.iter().any(|c| c.name == n);
        let mut out = Vec::new();
        for p in &self.pages {
            for w in p.widgets.iter().filter(|w| w.kind != Kind::Status) {
                let items = w.items.iter().filter_map(|i| i.channel.clone());
                let singles = [&w.channel, &w.lat, &w.lon, &w.alt, &w.color_by, &w.heading, &w.lap, &w.lap_timer]
                    .into_iter()
                    .flatten()
                    .cloned()
                    .chain(items)
                    .chain(w.angles.iter().flatten().cloned());
                let quats = w.quat.iter().flatten().cloned();
                let lists = w.channels.iter().filter(|c| !c.ends_with(".*")).cloned();
                for name in singles.chain(quats).chain(lists) {
                    if !has(&name) && !out.contains(&name) {
                        out.push(name);
                    }
                }
                for pat in w.channels.iter().filter(|c| c.ends_with(".*")) {
                    if expand(pat, hello.channels.iter().map(|c| c.name.as_str())).is_empty() && !out.contains(pat) {
                        out.push(pat.clone());
                    }
                }
            }
        }
        out
    }

    /// Build a layout from the channel list alone.
    ///
    /// - "Overview": the alarm list, a value tile for every channel with a limit or state names
    ///   (up to twelve), and one table per packet.
    /// - "Map & 3-D", if the mission has `<p>.lat` and `<p>.lon`: a map, a trajectory or globe if
    ///   there is a height channel, and an attitude view if there are `<p>.qw .. qz`.
    pub fn auto(hello: &Hello) -> Layout {
        let names: Vec<&str> = hello.channels.iter().map(|c| c.name.as_str()).collect();
        let has = |n: &str| names.contains(&n);
        let mut groups: Vec<&str> = Vec::new();
        for n in &names {
            let g = n.split('.').next().unwrap_or(n);
            if !groups.contains(&g) {
                groups.push(g);
            }
        }

        let mut overview = Page {
            name: "Overview".into(),
            menu: None,
            columns: 6,
            row_height: 120.0,
            widgets: Vec::new(),
        };
        let any_limits = hello.channels.iter().any(|c| c.limit.is_some());
        if any_limits {
            overview.widgets.push(Widget::new(Kind::Alarms).span(2, 2));
        }
        for c in hello.channels.iter().filter(|c| c.limit.is_some() || !c.states.is_empty()).take(12) {
            let kind = if c.limit.is_some() && c.states.is_empty() {
                Kind::Gauge
            } else {
                Kind::Value
            };
            overview.widgets.push(Widget::new(kind).on(&c.name));
        }
        for g in &groups {
            let n = names.iter().filter(|n| n.split('.').next() == Some(g)).count();
            overview.widgets.push(
                Widget::new(Kind::Table)
                    .with(&[&format!("{g}.*")])
                    .titled(g)
                    .span(2, n.div_ceil(4).clamp(1, 4)),
            );
        }
        let mut pages = vec![overview];

        // Position and attitude.
        let pos = groups.iter().find(|g| has(&format!("{g}.lat")) && has(&format!("{g}.lon")));
        let att = groups.iter().find(|g| ["qw", "qx", "qy", "qz"].iter().all(|q| has(&format!("{g}.{q}"))));
        if pos.is_some() || att.is_some() {
            let mut page = Page {
                name: "Map & 3-D".into(),
                menu: None,
                columns: 6,
                row_height: 210.0,
                widgets: Vec::new(),
            };
            // Three views share the row two columns each. Two views get three columns each.
            let wide = if pos.is_some() && att.is_some() { 2 } else { 3 };
            if let Some(g) = pos {
                let (lat, lon) = (format!("{g}.lat"), format!("{g}.lon"));
                let alt = [format!("{g}.alt_km"), format!("{g}.alt")].into_iter().find(|a| has(a));
                let orbital = alt.as_deref().is_some_and(|a| a.ends_with("alt_km"));
                let mut map = Widget::new(Kind::Map).span(wide, 2);
                map.lat = Some(lat.clone());
                map.lon = Some(lon.clone());
                page.widgets.push(map);
                if let Some(alt) = alt {
                    let mut w = Widget::new(if orbital { Kind::Globe } else { Kind::Trajectory }).span(wide, 2);
                    w.lat = Some(lat);
                    w.lon = Some(lon);
                    w.alt = Some(alt);
                    if orbital {
                        w.quat = att.map(|g| ["qw", "qx", "qy", "qz"].map(|q| format!("{g}.{q}")));
                    }
                    page.widgets.push(w);
                }
            }
            if let Some(g) = att {
                let mut w = Widget::new(Kind::Attitude).span(wide, 2);
                w.quat = Some(["qw", "qx", "qy", "qz"].map(|q| format!("{g}.{q}")));
                w.model = Some(
                    if pos.is_some_and(|p| has(&format!("{p}.alt_km"))) {
                        "satellite"
                    } else {
                        "rocket"
                    }
                    .into(),
                );
                page.widgets.push(w);
            }
            pages.push(page);
        }
        Layout {
            procedure: Vec::new(),
            downrange_layout: LAYOUT_VERSION,
            theme: Theme::Dark,
            brand: Brand::default(),
            ui: UiSettings::default(),
            windows: Vec::new(),
            pages,
            time: Default::default(),
            sequence: Vec::new(),
            clocks: Vec::new(),
        }
    }
}

/// Convert a value between units for display. None if the pair is not known.
/// The stored data never changes: this is only how a widget shows it.
pub fn convert(v: f64, from: &str, to: &str) -> Option<f64> {
    if from == to {
        return Some(v);
    }
    // Temperature is not a pure scale.
    let to_kelvin = |v: f64, u: &str| match u {
        "K" => Some(v),
        "degC" | "C" => Some(v + 273.15),
        "degF" | "F" => Some((v - 32.0) * 5.0 / 9.0 + 273.15),
        _ => None,
    };
    if let (Some(k), Some(_)) = (to_kelvin(v, from), to_kelvin(0.0, to)) {
        return match to {
            "K" => Some(k),
            "degC" | "C" => Some(k - 273.15),
            _ => Some((k - 273.15) * 9.0 / 5.0 + 32.0),
        };
    }
    // (unit, dimension, size in the dimension's base unit)
    const TABLE: [(&str, u8, f64); 37] = [
        ("m", 0, 1.0),
        ("km", 0, 1000.0),
        ("cm", 0, 0.01),
        ("mm", 0, 0.001),
        ("ft", 0, 0.3048),
        ("mi", 0, 1609.344),
        ("nmi", 0, 1852.0),
        ("m/s", 1, 1.0),
        ("km/s", 1, 1000.0),
        ("km/h", 1, 1.0 / 3.6),
        ("ft/s", 1, 0.3048),
        ("mph", 1, 0.44704),
        ("kn", 1, 1852.0 / 3600.0),
        ("m/s^2", 2, 1.0),
        ("g", 2, 9.80665),
        ("Pa", 3, 1.0),
        ("kPa", 3, 1e3),
        ("MPa", 3, 1e6),
        ("bar", 3, 1e5),
        ("psi", 3, 6_894.757_293_168),
        ("atm", 3, 101_325.0),
        ("rad", 4, 1.0),
        ("deg", 4, std::f64::consts::PI / 180.0),
        ("rad/s", 5, 1.0),
        ("deg/s", 5, std::f64::consts::PI / 180.0),
        ("rpm", 5, std::f64::consts::PI / 30.0),
        ("N", 6, 1.0),
        ("kN", 6, 1e3),
        ("lbf", 6, 4.448_221_615_260_5),
        ("kg", 7, 1.0),
        ("lb", 7, 0.453_592_37),
        ("hPa", 3, 100.0),
        ("V", 8, 1.0),
        ("mV", 8, 1e-3),
        ("A", 9, 1.0),
        ("mA", 9, 1e-3),
        ("in", 0, 0.0254),
    ];
    let a = TABLE.iter().find(|t| t.0 == from)?;
    let b = TABLE.iter().find(|t| t.0 == to)?;
    (a.1 == b.1).then(|| v * a.2 / b.2)
}

/// The unit a channel in `own` is shown in under a units system: "metric" or "imperial". None:
/// keep its own. Millivolts and milliamps read as volts and amps in both, and g stays g, as
/// rocketry reads it either way.
pub fn system_unit(own: &str, system: &str) -> Option<&'static str> {
    let to = match (system, own) {
        ("metric" | "imperial", "mV") => "V",
        ("metric" | "imperial", "mA") => "A",
        ("metric", "ft" | "in") => "m",
        ("metric", "mi") => "km",
        ("metric", "ft/s") => "m/s",
        ("metric", "mph") => "km/h",
        ("metric", "degF") => "degC",
        ("metric", "psi" | "atm") => "kPa",
        ("metric", "lbf") => "N",
        ("metric", "lb") => "kg",
        ("imperial", "m" | "cm" | "mm") => "ft",
        ("imperial", "km") => "mi",
        ("imperial", "m/s") => "ft/s",
        ("imperial", "km/h") => "mph",
        ("imperial", "degC" | "K") => "degF",
        ("imperial", "Pa" | "hPa" | "kPa" | "MPa" | "bar" | "atm") => "psi",
        ("imperial", "N" | "kN") => "lbf",
        ("imperial", "kg") => "lb",
        _ => return None,
    };
    (to != own).then_some(to)
}

/// A page's status rolled up, as an overview shows it: the worst limit level of any channel on
/// it (0 in limits, 1 warning, 2 alarm) and the channels out of limits, worst first.
pub fn rollup(page: &Page, all: &[&str], level_of: impl Fn(&str) -> u8) -> (u8, Vec<String>) {
    let mut out: Vec<(u8, String)> = Vec::new();
    for w in &page.widgets {
        for n in w.channel_names(all) {
            let l = level_of(&n);
            if l > 0 && !out.iter().any(|o| o.1 == n) {
                out.push((l, n));
            }
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.0));
    (out.first().map_or(0, |o| o.0), out.into_iter().map(|o| o.1).collect())
}

#[cfg(test)]
mod tests {

    const PARTS: &str = r##"
[[page]]
name = "Vehicle"

  [[page.widget]]
  kind = "attitude"
  quat = ["att.qw", "att.qx", "att.qy", "att.qz"]
  model = "none"

  [[page.widget.part]]
  name = "Body"
  shape = "cylinder"
  at = [0.0, 0.0, -0.9]
  size = [0.28, 0.0, 1.45]

  [[page.widget.part]]
  name = "Fins"
  shape = "fin"
  at = [0.14, 0.0, -0.9]
  size = [0.3, 0.0, 0.32]
  copies = 4
  channels = ["fc.s1", "fc.s2", "fc.s3", "fc.s4"]
  move = "turn"
  input = [1000.0, 2000.0]
  output = [-20.0, 20.0]

  [[page.widget.part]]
  name = "Chute"
  shape = "cone"
  channel = "fc.state"
  move = "show"
  active = "MAIN"
  color = "#f0a030"

  [[page.widget.vector]]
  name = "velocity"
  channels = ["nav.vx", "nav.vy", "nav.vz"]
  frame = "body"
"##;

    #[test]
    fn parts_and_arrows_load_check_and_save_back() {
        let l = Layout::from_toml(PARTS).unwrap();
        let w = &l.pages[0].widgets[0];
        assert_eq!((w.parts.len(), w.vectors.len()), (3, 1));
        assert_eq!(
            (w.parts[1].copies, w.parts[1].motion, w.parts[1].channel_of(2)),
            (4, Motion::Turn, Some("fc.s3"))
        );
        assert_eq!(w.vectors[0].frame, Frame::Body);
        let names = w.channel_names(&[]);
        assert!(names.contains(&"fc.s4".to_string()) && names.contains(&"fc.state".to_string()) && names.contains(&"nav.vz".to_string()));
        let again = Layout::from_toml(&l.to_toml()).unwrap();
        assert_eq!(again.pages[0].widgets[0], *w);
        // Parts alone are enough for an attitude widget: a servo bench with no attitude.
        let bench = PARTS.replace("  quat = [\"att.qw\", \"att.qx\", \"att.qy\", \"att.qz\"]\n", "");
        assert!(Layout::from_toml(&bench).is_ok());
    }

    #[test]
    fn a_part_that_cant_work_says_which_and_why() {
        let bad = |from: &str, to: &str| Layout::from_toml(&PARTS.replacen(from, to, 1)).unwrap_err();
        assert!(bad("shape = \"fin\"", "shape = \"wing\"").contains("part 'Fins': shape 'wing'"));
        assert!(bad("copies = 4", "copies = 3").contains("channels lists 4 but there are 3 copies"));
        assert!(bad("active = \"MAIN\"", "active = \"> fast\"").contains("isn't a number"));
        assert!(bad("  active = \"MAIN\"\n", "").contains("needs active"));
        assert!(bad("  input = [1000.0, 2000.0]\n", "  input = [1000.0, 1000.0]\n").contains("two different numbers"));
        assert!(bad("color = \"#f0a030\"", "color = \"orange\"").contains("#rrggbb"));
        assert!(bad("move = \"turn\"", "move = \"spin\"").contains("spin"));
        assert!(bad("  channels = [\"fc.s1\", \"fc.s2\", \"fc.s3\", \"fc.s4\"]\n", "").contains("needs a channel"));
    }
    #[test]
    fn a_page_rolls_up_to_its_worst_channel() {
        let toml = r#"
[[page]]
name = "Engine"
  [[page.widget]]
  kind = "table"
  channels = ["eng.*", "fuel.p"]
  [[page.widget]]
  kind = "value"
  channel = "eng.oil_t"
"#;
        let l: Layout = toml::from_str(toml).unwrap();
        let all = ["eng.oil_t", "eng.oil_p", "fuel.p", "cell.v"];
        let level = |n: &str| match n {
            "eng.oil_p" => 1,
            "fuel.p" => 2,
            "cell.v" => 2,
            _ => 0,
        };
        let (worst, out) = rollup(&l.pages[0], &all, level);
        assert_eq!(worst, 2);
        // Worst first; cell.v is not on this page.
        assert_eq!(out, vec!["fuel.p".to_string(), "eng.oil_p".to_string()]);
    }

    use super::*;

    #[test]
    fn a_layout_from_before_the_rename_loads() {
        let l = Layout::from_toml("vectra_layout = 1\n[[page]]\nname = \"P\"\n").unwrap();
        assert_eq!(l.downrange_layout, 1);
        assert_eq!(l.pages[0].name, "P");
    }
    use downrange_core::limits::LimitSpec;
    use downrange_core::schema::ChannelInfo;

    fn hello(channels: &[(&str, &str, bool)]) -> Hello {
        Hello {
            protocol: downrange_core::ipc::PROTOCOL,
            mission: "t".into(),
            source: "live".into(),
            channels: channels
                .iter()
                .enumerate()
                .map(|(i, (n, u, limited))| {
                    let mut c = ChannelInfo::plain(i as u16, n, u);
                    if *limited {
                        c.limit = Some(LimitSpec {
                            warn_high: Some(1.0),
                            ..Default::default()
                        });
                    }
                    c
                })
                .collect(),
            health_fields: vec![],
            estimated: vec![],
            analysis: None,
            daemon_version: String::new(),
        }
    }

    #[test]
    fn a_layout_file_round_trips_and_mistakes_are_named() {
        let text = r#"
theme = "light"
[[page]]
name = "Power"
columns = 3
  [[page.widget]]
  kind = "gauge"
  channel = "eps.vbat"
  min = 6.5
  max = 8.5
  unit = "V"
  [[page.widget]]
  kind = "plot"
  channels = ["eps.vbat", "eps.*"]
  span = [2, 2]
  window_s = 600
  [[page.widget]]
  kind = "attitude"
  quat = ["att.qw", "att.qx", "att.qy", "att.qz"]
  model = "satellite"
"#;
        let l = Layout::from_toml(text).unwrap();
        assert_eq!(l.theme, Theme::Light);
        assert_eq!(l.pages[0].widgets[1].span, [2, 2]);
        assert_eq!(l.pages[0].widgets[0].span, [1, 1]);
        assert_eq!(Layout::from_toml(&l.to_toml()).unwrap(), l, "what is saved loads back the same");

        let err = |t: &str| Layout::from_toml(t).unwrap_err();
        assert!(err("[[page]]\nname = \"p\"\n[[page.widget]]\nkind = \"gauge\"\n").contains("gauge widget needs channel"));
        assert!(err("[[page]]\nname = \"p\"\n[[page.widget]]\nkind = \"map\"\nlat = \"a\"\n").contains("map widget needs lat and lon"));
        assert!(err("[[page]]\nname = \"p\"\n[[page.widget]]\nkind = \"dial\"\n").contains("dial"));
        assert!(err("[[page]]\nname = \"p\"\ncolumns = 0\n").contains("columns must be 1 to 12"));
        assert!(err("[[page]]\nname = \"p\"\n[[page.widget]]\nkind = \"alarms\"\nspan = [0, 1]\n").contains("span"));
        assert!(err("[[page]]\nname = \"p\"\n[[page.widget]]\nkind = \"alarms\"\ncolour = 1\n").contains("colour"));
        assert!(err("[[page]]\nname = \" \"\n").contains("no name"));
    }

    #[test]
    fn widgets_pack_into_the_first_space_they_fit() {
        let w = |c, r| Widget::new(Kind::Alarms).span(c, r);
        let page = Page {
            name: "p".into(),
            menu: None,
            columns: 4,
            row_height: 100.0,
            widgets: vec![w(2, 2), w(1, 1), w(1, 1), w(3, 1), w(1, 1), w(9, 1)],
        };
        let (cells, rows) = page.place();
        let at = |i: usize| (cells[i].col, cells[i].row, cells[i].cols, cells[i].rows);
        assert_eq!(at(0), (0, 0, 2, 2));
        assert_eq!(at(1), (2, 0, 1, 1));
        assert_eq!(at(2), (3, 0, 1, 1));
        assert_eq!(at(3), (0, 2, 3, 1), "three wide does not fit beside the 2x2, so it goes below");
        assert_eq!(at(4), (2, 1, 1, 1), "a later small widget fills the gap left above");
        assert_eq!(at(5), (0, 3, 4, 1), "wider than the page is clipped to the page");
        assert_eq!(rows, 4);
        // No two widgets overlap.
        for (i, a) in cells.iter().enumerate() {
            for b in &cells[i + 1..] {
                let apart = a.col + a.cols <= b.col || b.col + b.cols <= a.col || a.row + a.rows <= b.row || b.row + b.rows <= a.row;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn a_tall_widget_keeps_its_rows_beyond_twelve() {
        // The rocket's Recovery page: a map 16 rows tall beside two 8-row widgets. Rows used to
        // stop at 12, so the map ended three quarters of the way down with nothing under it.
        let at = |c, r, x, y| Widget {
            at: Some([x, y]),
            ..Widget::new(Kind::Alarms).span(c, r)
        };
        let page = Page {
            name: "p".into(),
            menu: None,
            columns: 12,
            row_height: 48.0,
            widgets: vec![at(7, 16, 0, 0), at(5, 8, 7, 0), at(5, 8, 7, 8)],
        };
        let (cells, rows) = page.place();
        assert_eq!((cells[0].rows, rows), (16, 16));
        assert_eq!(
            cells[0].row + cells[0].rows,
            cells[2].row + cells[2].rows,
            "the map and the right column end together"
        );
    }

    #[test]
    fn a_page_too_big_for_its_window_leaves_out_widgets_instead_of_shrinking_them() {
        let page = Page {
            name: "p".into(),
            menu: None,
            columns: 2,
            row_height: 100.0,
            widgets: vec![
                Widget::new(Kind::Value), // keep 1
                Widget::new(Kind::Plot),  // keep 2
                Widget::new(Kind::Log),   // keep 3
                Widget::new(Kind::Plot),  // keep 2
                Widget {
                    priority: Some(1),
                    ..Widget::new(Kind::Plot)
                }, // set to 1
                Widget::new(Kind::Value), // keep 1
            ],
        };
        // Room for everything: two columns, three rows of plots at 100 points or more.
        let f = page.fit(600.0, 340.0, 8.0, 170.0, 1.0);
        assert_eq!((f.hidden(), f.columns, f.rows), (vec![], 2, 3));
        // Room for two rows of plots: the log goes first, then the later of the plots left at
        // priority 2. The one set to priority 1 stays.
        let f = page.fit(600.0, 220.0, 8.0, 170.0, 1.0);
        assert_eq!((f.hidden(), f.rows), (vec![2, 3], 2));
        // Bigger text needs taller widgets, so more go.
        let f = page.fit(600.0, 220.0, 8.0, 170.0, 1.6);
        assert!(f.hidden().len() > 2 && !f.hidden().contains(&0), "{:?}", f.hidden());
        // However small the window, one widget always stays.
        let f = page.fit(600.0, 10.0, 8.0, 170.0, 1.0);
        assert_eq!(f.cells.iter().flatten().count(), 1);
        assert!(f.cells[0].is_some(), "the first of the most important");
    }

    #[test]
    fn widgets_left_beside_a_gap_grow_into_it() {
        let w = |c, r| Widget::new(Kind::Value).span(c, r);
        let page = Page {
            name: "p".into(),
            menu: None,
            columns: 4,
            row_height: 100.0,
            widgets: vec![w(2, 2), w(2, 1), w(2, 1)],
        };
        // The middle one left out: the one below it moves up and the hole it leaves is taken
        // by its neighbour growing down. No cell of the grid is left empty.
        let (cells, rows) = page.place_some(4, &[true, false, true]);
        let at = |i: usize| cells[i].map(|c| (c.col, c.row, c.cols, c.rows));
        assert_eq!((at(0), at(1), at(2), rows), (Some((0, 0, 2, 2)), None, Some((2, 0, 2, 2)), 2));
    }

    #[test]
    fn scrolling_is_off_unless_asked_for() {
        assert!(!UiSettings::default().scroll);
        let l = Layout::from_toml("[ui]\nscroll = true\n[[page]]\nname = \"P\"\n").unwrap();
        assert!(l.ui.scroll);
    }

    #[test]
    fn a_widget_put_somewhere_by_hand_stays_there_and_the_rest_flow_around_it() {
        let w = |c, r| Widget::new(Kind::Alarms).span(c, r);
        let pin = |c, r, at: [usize; 2]| Widget { at: Some(at), ..w(c, r) };
        let mut page = Page {
            name: "p".into(),
            menu: None,
            columns: 4,
            row_height: 100.0,
            // The pinned one is last in the file and still gets its cell first.
            widgets: vec![w(2, 1), w(2, 1), w(1, 1), pin(2, 2, [2, 0])],
        };
        let (cells, rows) = page.place();
        let at = |cells: &[Cell], i: usize| (cells[i].col, cells[i].row, cells[i].cols, cells[i].rows);
        assert_eq!(at(&cells, 3), (2, 0, 2, 2), "exactly where it was dropped");
        assert_eq!(at(&cells, 0), (0, 0, 2, 1));
        assert_eq!(at(&cells, 1), (0, 1, 2, 1), "no room beside the pinned one, so the next row");
        assert_eq!(at(&cells, 2), (0, 2, 1, 1));
        assert_eq!(rows, 3);
        // An empty row can be left on purpose: nothing is pulled up into it.
        page.widgets = vec![pin(4, 1, [0, 3])];
        let (cells, rows) = page.place();
        assert_eq!((at(&cells, 0), rows), ((0, 3, 4, 1), 4));
        // Two pinned to the same cell: the first in the file keeps it, the other goes below.
        // A column past the edge is pulled back in.
        page.widgets = vec![pin(2, 1, [1, 0]), pin(2, 1, [1, 0]), pin(2, 1, [9, 0])];
        let (cells, _) = page.place();
        assert_eq!(at(&cells, 0), (1, 0, 2, 1));
        assert_eq!(at(&cells, 1), (1, 1, 2, 1));
        assert_eq!(at(&cells, 2), (2, 2, 2, 1));
        // A narrow window that drops columns ignores the pins and flows everything, each
        // widget keeping at least one column.
        page.widgets = vec![w(1, 1), pin(2, 1, [2, 5])];
        let (cells, rows) = page.place_in(2);
        assert_eq!((at(&cells, 0), at(&cells, 1), rows), ((0, 0, 1, 1), (1, 0, 1, 1), 1));
    }

    #[test]
    fn a_pinned_cell_is_saved_and_an_unpinned_widget_writes_nothing_new() {
        let plain = toml::to_string(&Widget::new(Kind::Alarms)).unwrap();
        assert!(!plain.contains("at"), "{plain}");
        let pinned = Widget {
            at: Some([3, 7]),
            ..Widget::new(Kind::Alarms)
        };
        let back: Widget = toml::from_str(&toml::to_string(&pinned).unwrap()).unwrap();
        assert_eq!(back.at, Some([3, 7]));
    }

    #[test]
    fn patterns_expand_to_one_packet_only() {
        let names = ["eps.vbat", "eps.mode", "epsilon.x", "nav.lat"];
        assert_eq!(expand("eps.*", names.iter().copied()), vec!["eps.vbat", "eps.mode"]);
        assert_eq!(expand("nav.lat", names.iter().copied()), vec!["nav.lat"]);
        assert!(expand("gps.*", names.iter().copied()).is_empty());
    }

    #[test]
    fn a_rocket_mission_gets_an_overview_a_map_and_a_trajectory() {
        let h = hello(&[
            ("imu.az", "m/s^2", false),
            ("baro.alt", "m", false),
            ("gps.lat", "deg", false),
            ("gps.lon", "deg", false),
            ("gps.alt", "m", false),
            ("status.battery", "V", true),
        ]);
        let l = Layout::auto(&h);
        assert_eq!(l.pages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Overview", "Map & 3-D"]);
        let kinds = |p: usize| l.pages[p].widgets.iter().map(|w| w.kind).collect::<Vec<_>>();
        assert_eq!(
            kinds(0),
            vec![Kind::Alarms, Kind::Gauge, Kind::Table, Kind::Table, Kind::Table, Kind::Table]
        );
        assert_eq!(l.pages[0].widgets[1].channel.as_deref(), Some("status.battery"));
        assert_eq!(kinds(1), vec![Kind::Map, Kind::Trajectory]);
        assert_eq!(l.pages[1].widgets[1].alt.as_deref(), Some("gps.alt"));
        assert!(l.missing(&h).is_empty(), "a generated layout only names channels that exist");
        assert_eq!(Layout::from_toml(&l.to_toml()).unwrap(), l, "a generated layout can be saved and loaded");
    }

    #[test]
    fn a_satellite_mission_gets_a_globe_and_an_attitude_view() {
        let h = hello(&[
            ("nav.lat", "deg", false),
            ("nav.lon", "deg", false),
            ("nav.alt_km", "km", true),
            ("att.qw", "", false),
            ("att.qx", "", false),
            ("att.qy", "", false),
            ("att.qz", "", false),
        ]);
        let l = Layout::auto(&h);
        let page = &l.pages[1];
        assert_eq!(
            page.widgets.iter().map(|w| w.kind).collect::<Vec<_>>(),
            vec![Kind::Map, Kind::Globe, Kind::Attitude]
        );
        assert_eq!(page.widgets[2].model.as_deref(), Some("satellite"));
        assert!(page.widgets[1].quat.is_some(), "the globe draws the body axes at the satellite");
        assert!(l.missing(&h).is_empty());
    }

    #[test]
    fn a_mission_with_nothing_special_gets_only_tables() {
        let l = Layout::auto(&hello(&[("a.x", "", false), ("a.y", "", false), ("b.z", "", false)]));
        assert_eq!(l.pages.len(), 1);
        assert!(l.pages[0].widgets.iter().all(|w| w.kind == Kind::Table));
    }

    #[test]
    fn a_layout_written_for_another_mission_reports_what_is_missing() {
        let l = Layout::from_toml(
            "[[page]]\nname = \"p\"\n[[page.widget]]\nkind = \"value\"\nchannel = \"eng.pc\"\n[[page.widget]]\nkind = \"table\"\nchannels = [\"a.*\", \"zz.*\", \"a.x\"]\n",
        )
        .unwrap();
        assert_eq!(l.missing(&hello(&[("a.x", "", false)])), vec!["eng.pc".to_string(), "zz.*".to_string()]);
    }

    #[test]
    fn display_unit_conversion() {
        let c = |v, a, b| convert(v, a, b).unwrap();
        assert!((c(1000.0, "m", "ft") - 3_280.839_895).abs() < 1e-6);
        assert!((c(3712.0, "mV", "V") - 3.712).abs() < 1e-9);
        assert_eq!(system_unit("m", "imperial"), Some("ft"));
        assert_eq!(system_unit("ft", "metric"), Some("m"));
        assert_eq!(system_unit("mV", "metric"), Some("V"));
        assert_eq!(
            (system_unit("g", "imperial"), system_unit("m", "metric"), system_unit("m", "")),
            (None, None, None)
        );
        assert!((c(101_325.0, "Pa", "psi") - 14.695_95).abs() < 1e-5);
        assert!((c(1.0, "g", "m/s^2") - 9.80665).abs() < 1e-12);
        assert!((c(180.0, "deg", "rad") - std::f64::consts::PI).abs() < 1e-12);
        assert!((c(100.0, "degC", "degF") - 212.0).abs() < 1e-9);
        assert!((c(0.0, "degC", "K") - 273.15).abs() < 1e-12);
        assert!((c(7.6, "km/s", "km/h") - 27_360.0).abs() < 1e-6);
        assert_eq!(convert(1.0, "m", "V"), None, "different dimensions");
        assert_eq!(convert(1.0, "m", "furlong"), None, "unknown unit");
        assert_eq!(convert(5.0, "V", "V"), Some(5.0), "same unit always works, known or not");
    }

    #[test]
    fn a_narrow_window_gets_fewer_columns_and_never_none() {
        let mut p = Page {
            name: "p".into(),
            menu: None,
            columns: 6,
            row_height: 100.0,
            widgets: (0..6).map(|_| Widget::new(Kind::Alarms)).collect(),
        };
        p.widgets[0].span = [4, 1];
        assert_eq!(p.fit_columns(1600.0, 8.0, 170.0), 6, "wide: what the page asked for");
        // Narrower: a third of the columns, so a six-column page's spans still add up.
        assert_eq!(p.fit_columns(640.0, 8.0, 170.0), 2);
        assert_eq!(p.fit_columns(100.0, 8.0, 170.0), 1);
        for w in [0.0, -5.0, f32::NAN, f32::INFINITY] {
            assert!((1..=6).contains(&p.fit_columns(w, 8.0, 170.0)), "width {w}");
        }
        // With half the columns, each widget keeps its share of the width: four of six becomes
        // two of three. Nothing overlaps.
        let (cells, rows) = p.place_in(3);
        assert_eq!((cells[0].cols, rows), (2, 3));
        for (i, a) in cells.iter().enumerate() {
            assert!(a.col + a.cols <= 3);
            for b in &cells[..i] {
                let apart = a.col + a.cols <= b.col || b.col + b.cols <= a.col || a.row + a.rows <= b.row || b.row + b.rows <= a.row;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn view_settings_are_clamped_and_bad_ones_refused() {
        let l = Layout::from_toml(
            r##"
[ui]
scale = 40.0
text_scale = 0.01
gap = -3.0
min_column_width = 5000.0
max_column_width = 1.0
top_bar = false
language = "ko"
series = ["#ff0000", "00ff00"]
[ui.colors]
panel = "#101418"
[[window]]
page = "A"
size = [5.0, 99999.0]
[[page]]
name = "A"
"##,
        )
        .unwrap();
        let u = &l.ui;
        assert_eq!((u.scale, u.text_scale, u.gap), (2.5, 0.7, 0.0));
        assert_eq!((u.min_column_width, u.max_column_width), (600.0, 600.0));
        assert!(!u.top_bar && u.health_bar, "what is not written keeps its default");
        assert_eq!(l.windows[0].size, [MIN_WINDOW[0], MAX_WINDOW[1]]);
        assert_eq!(Layout::from_toml(&l.to_toml()).unwrap(), l, "settings and windows survive a save");

        for (bad, why) in [
            ("[ui]\nlanguage = \"xx\"", "language"),
            ("[ui.colors]\npanel = \"blue\"", "#rrggbb"),
            ("[ui.colors]\nsky = \"#000000\"", "colour name"),
            ("[ui]\nseries = [\"red\"]", "series"),
            ("[ui]\nwobble = 1", "unknown field"),
        ] {
            let e = Layout::from_toml(bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
        assert_eq!(parse_hex("#0a10ff"), Some([10, 16, 255]));
        assert_eq!(parse_hex("#0a10f"), None);
        assert_eq!(parse_hex("ééé"), None);
    }

    #[test]
    fn the_shipped_example_layouts_load() {
        for file in ["rocket-console", "two-vehicles", "stand-console", "loop-console"] {
            let path = format!("{}/../../examples/layouts/{file}.layout.toml", env!("CARGO_MANIFEST_DIR"));
            let l = Layout::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert!(!l.pages.is_empty());
        }
    }

    #[test]
    fn brand_version_cameras_and_schematics_are_checked() {
        let ok = r##"
downrange_layout = 1
[brand]
name = "ACME"
accent = "#ff8800"
[[page]]
name = "A"
  [[page.widget]]
  kind = "camera"
  source = "http://127.0.0.1:8080/s"
  fps = 10.0
  [[page.widget]]
  kind = "schematic"
    [[page.widget.item]]
    kind = "valve"
    at = [10.0, 10.0]
    channel = "a.b"
    [[page.widget.item]]
    kind = "pipe"
    points = [[0.0, 0.0], [10.0, 10.0]]
"##;
        let l = Layout::from_toml(ok).unwrap();
        assert_eq!((l.brand.display_name(), Layout::default().brand.display_name()), ("ACME", "Downrange"));
        assert_eq!(Layout::from_toml(&l.to_toml()).unwrap(), l);
        assert!(l.to_toml().contains("downrange_layout = 1"));
        // An item's channel counts as a channel the mission must have.
        let hello = hello(&[]);
        assert_eq!(l.missing(&hello), vec!["a.b".to_string()]);
        for (from, to, why) in [
            ("downrange_layout = 1", "downrange_layout = 2", "newer Downrange"),
            ("accent = \"#ff8800\"", "accent = \"orange\"", "accent"),
            ("fps = 10.0", "fps = 500.0", "fps"),
            ("source = \"http://127.0.0.1:8080/s\"", "source = \" \"", "source"),
            ("points = [[0.0, 0.0], [10.0, 10.0]]", "points = [[0.0, 0.0]]", "pipe"),
            ("at = [10.0, 10.0]", "at = [1e30, 10.0]", "cannot be drawn"),
            ("channel = \"a.b\"", "open_when = nan", "cannot be drawn"),
        ] {
            assert!(ok.contains(from), "{from}");
            let e = Layout::from_toml(&ok.replace(from, to)).unwrap_err();
            assert!(e.contains(why), "{to}: {e}");
        }
    }

    #[test]
    fn relative_paths_are_taken_from_the_layout_files_folder() {
        let mut l = Layout::from_toml(
            r##"
[brand]
logo = "logo.png"
[ui]
font = "/abs/font.ttf"
[[page]]
name = "A"
  [[page.widget]]
  kind = "camera"
  source = "cam/frame.jpg"
  [[page.widget]]
  kind = "camera"
  source = "http://127.0.0.1:1/x"
  [[page.widget]]
  kind = "attitude"
  quat = ["a", "b", "c", "d"]
  model = "ship.STL"
  [[page.widget]]
  kind = "attitude"
  quat = ["a", "b", "c", "d"]
  model = "rocket"
"##,
        )
        .unwrap();
        let base = std::path::Path::new("/consoles/acme");
        l.resolve_paths(base);
        let join = |s: &str| base.join(s).to_string_lossy().to_string();
        assert_eq!(l.brand.logo.as_deref(), Some(join("logo.png").as_str()));
        assert_eq!(l.ui.font.as_deref(), Some("/abs/font.ttf"), "absolute paths are left alone");
        let w = &l.pages[0].widgets;
        assert_eq!(w[0].source.as_deref(), Some(join("cam/frame.jpg").as_str()));
        assert_eq!(w[1].source.as_deref(), Some("http://127.0.0.1:1/x"));
        assert_eq!(w[2].model.as_deref(), Some(join("ship.STL").as_str()));
        assert_eq!(w[3].model.as_deref(), Some("rocket"), "a built-in model name is not a path");
    }
}

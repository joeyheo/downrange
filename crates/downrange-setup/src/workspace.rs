//! Workspaces: a folder that holds everything one console needs, the list of the ones opened
//! lately, and the templates a new one can start from.
//!
//! A workspace folder has `mission.toml` and usually `layout.toml`. It may have `system.toml`,
//! recordings, and `workspace.toml`, which says how live data gets in.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const WORKSPACE_VERSION: u32 = 1;
/// How many recently opened workspaces are remembered.
pub const RECENT_KEPT: usize = 12;

/// How text lines reach the daemon for this workspace. `downrange open --live` starts
/// `downrange-feed` with these. Leave the section out if your sender packs binary frames itself.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Input {
    /// "serial", "tcp", "udp", "file" or "modbus".
    pub source: String,
    /// Device path, host:port, listen address or file path, by source.
    pub address: String,
    /// Serial only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baud: Option<u32>,
    /// "csv" (default), "json" or "kv" (`name=value` pairs).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub format: String,
    /// "<column>:<unit>", for example "time_ms:ms". Empty: stamp lines on arrival.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub time: String,
    /// CSV with no header line: the column names, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    /// Names in the incoming text, and the field each one is: `"PT1" = "tm.pt_ox"`.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub map: std::collections::BTreeMap<String, String>,
    /// A ground device read in its own format instead of text lines: one of `devices::DEVICES`,
    /// e.g. "aprs". `format`, `time`, `columns` and `map` don't apply then.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// With a device: take readings from this sender only (an APRS callsign with SSID).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub callsign: String,
    /// Modbus: polls a second. `map` then names registers: `"AIN0" = "stand.pc"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_hz: Option<f64>,
    /// Modbus unit id. Default 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_id: Option<u8>,
    /// Modbus: "swapped" for devices that send 32-bit values low word first.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub word_order: String,
}

impl Input {
    /// The `downrange-feed` arguments that go after `--mission <file>`.
    pub fn feed_args(&self) -> Result<Vec<String>, String> {
        let mut a: Vec<String> = Vec::new();
        if self.address.trim().is_empty() {
            return Err("[input] needs an address".into());
        }
        match self.source.as_str() {
            "serial" => {
                a.extend(["--serial".into(), self.address.clone()]);
                if let Some(b) = self.baud {
                    a.extend(["--baud".into(), b.to_string()]);
                }
            }
            "tcp" => a.extend(["--tcp".into(), self.address.clone()]),
            "udp" => a.extend(["--udp".into(), self.address.clone()]),
            "file" => a.extend(["--file".into(), self.address.clone(), "--follow".into()]),
            "modbus" => {
                if self.map.is_empty() {
                    return Err("[input] modbus needs [input.map] with registers and fields, like \"AIN0\" = \"stand.pc\"".into());
                }
                a.extend(["--modbus".into(), self.address.clone()]);
                for (reg, field) in &self.map {
                    crate::modbus::parse_reg(reg).map_err(|e| format!("[input.map] {e}"))?;
                    a.extend(["--register".into(), format!("{reg}={field}")]);
                }
                if let Some(h) = self.poll_hz {
                    a.extend(["--poll-hz".into(), h.to_string()]);
                }
                if let Some(u) = self.unit_id {
                    a.extend(["--unit".into(), u.to_string()]);
                }
                if !self.word_order.is_empty() {
                    a.extend(["--word-order".into(), self.word_order.clone()]);
                }
                return Ok(a);
            }
            other => return Err(format!("[input] source '{other}': use serial, tcp, udp, file or modbus")),
        }
        if !self.device.is_empty() {
            crate::devices::device(&self.device).ok_or(format!("[input] device '{}' isn't one Downrange reads", self.device))?;
            if self.source == "udp" {
                return Err("[input] a device is read from tcp, serial or file, not udp".into());
            }
            // A device stream is bytes, not lines: a file is read once, not followed.
            a.retain(|x| x != "--follow");
            a.extend(["--device".into(), self.device.clone()]);
            if !self.callsign.is_empty() {
                a.extend(["--callsign".into(), self.callsign.clone()]);
            }
            return Ok(a);
        }
        if !self.format.is_empty() {
            a.extend(["--format".into(), self.format.clone()]);
        }
        if !self.time.is_empty() {
            a.extend(["--time".into(), self.time.clone()]);
        }
        if !self.columns.is_empty() {
            a.extend(["--columns".into(), self.columns.join(",")]);
        }
        for (from, to) in &self.map {
            a.extend(["--map".into(), format!("{from}={to}")]);
        }
        Ok(a)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WorkspaceFile {
    /// `vectra_workspace`, from before the project was renamed, is read the same way.
    #[serde(alias = "vectra_workspace")]
    pub downrange_workspace: u32,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// A built-in simulator that feeds this workspace, one of `SIMULATORS`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simulator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Input>,
}

/// What is in a workspace folder, without loading any data.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub dir: PathBuf,
    pub name: String,
    pub about: String,
    pub channels: usize,
    pub has_layout: bool,
    pub has_system: bool,
    /// `data.mcap`: a recording to replay.
    pub has_recording: bool,
    /// A channel in a force unit, so a static fire report can be made from the recording.
    pub has_force: bool,
    pub simulator: Option<String>,
    pub input: Option<Input>,
}

/// Look at a folder. An error says in plain words why it is not a usable workspace.
pub fn inspect(dir: &Path) -> Result<Info, String> {
    let mission_path = dir.join("mission.toml");
    let text = std::fs::read_to_string(&mission_path).map_err(|e| format!("{} has no readable mission.toml ({e})", dir.display()))?;
    let mission = downrange_core::schema::Mission::from_toml(&text).map_err(|e| format!("{}: {e}", mission_path.display()))?;
    let ws_path = dir.join("workspace.toml");
    let file: WorkspaceFile = match std::fs::read_to_string(&ws_path) {
        Ok(t) => toml::from_str(&t).map_err(|e| format!("{}: {e}", ws_path.display()))?,
        Err(_) => WorkspaceFile::default(),
    };
    if file.downrange_workspace > WORKSPACE_VERSION {
        return Err(format!(
            "{} is workspace format {}; this build reads up to {WORKSPACE_VERSION}. Update Downrange.",
            ws_path.display(),
            file.downrange_workspace
        ));
    }
    if let Some(s) = &file.simulator {
        if !SIMULATORS.iter().any(|k| k.0 == s) {
            let names: Vec<&str> = SIMULATORS.iter().map(|k| k.0).collect();
            return Err(format!("{}: simulator '{s}' is not one of {}", ws_path.display(), names.join(", ")));
        }
    }
    if let Some(i) = &file.input {
        i.feed_args().map_err(|e| format!("{}: {e}", ws_path.display()))?;
    }
    Ok(Info {
        dir: dir.to_path_buf(),
        name: if file.name.trim().is_empty() {
            mission.name.clone()
        } else {
            file.name.trim().to_string()
        },
        about: file.about,
        channels: mission.channels.len(),
        has_layout: dir.join("layout.toml").is_file(),
        has_system: dir.join("system.toml").is_file(),
        has_recording: dir.join("data.mcap").is_file(),
        has_force: mission.channels.iter().any(|c| newtons_per(&c.unit).is_some()),
        simulator: file.simulator,
        input: file.input,
    })
}

/// Newtons per unit of force, for the units mission files use. None: not a force unit.
pub fn newtons_per(unit: &str) -> Option<f64> {
    Some(match unit.trim() {
        "N" => 1.0,
        "kN" => 1e3,
        "mN" => 1e-3,
        "lbf" | "lb" | "lbs" => 4.448_221_615_260_5,
        "kgf" => 9.806_65,
        "gf" | "g" => 9.806_65e-3,
        _ => return None,
    })
}

/// The simulators `downrange-gen --scenario` has, and how much faster than real time a workspace
/// plays each one. Kept the same as `downrange_gen::SCENARIOS`; a test in downranged checks.
pub const SIMULATORS: &[(&str, f64)] = &[
    ("rocket", 1.0),
    ("flight", 1.0),
    ("orbit", 60.0),
    ("stand", 1.0),
    ("loop", 1.0),
    ("pass", 10.0),
    ("tvac", 10.0),
    ("balloon", 10.0),
    ("drone", 1.0),
    ("fsae", 1.0),
    ("fsae-ev", 1.0),
    ("baja", 4.0),
    ("solar", 60.0),
    ("cansat", 1.0),
];

pub struct Template {
    pub id: &'static str,
    pub title: &'static str,
    /// Who it is for and what the first page shows.
    pub what: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

macro_rules! template_files {
    ($id:literal $(, $extra:literal)*) => {
        &[
            ("mission.toml", include_str!(concat!("../../../templates/", $id, "/mission.toml"))),
            ("layout.toml", include_str!(concat!("../../../templates/", $id, "/layout.toml"))),
            ("workspace.toml", include_str!(concat!("../../../templates/", $id, "/workspace.toml"))),
            $(($extra, include_str!(concat!("../../../templates/", $id, "/", $extra))),)*
        ]
    };
}

/// Built into the program, so they are there with no repository and no network.
pub const TEMPLATES: &[Template] = &[
    Template {
        id: "rocket",
        title: "Sounding rocket",
        what: "A real flight, Prometheus at Spaceport America Cup 2022: the flight computer's state, a map of the range, the flight sequence, height and speed, igniter voltages, a simulated attitude.",
        files: template_files!("rocket"),
    },
    Template {
        id: "orbit",
        title: "Satellite",
        what: "Power mode and eclipse on top; a 3-D globe with the orbit and a 3-D attitude view beside power plots; limit lamps, ground track and alarms.",
        files: template_files!("orbit"),
    },
    Template {
        id: "stand",
        title: "Engine test stand",
        what: "Sequence state, chamber pressure and thrust on top; the P&ID with live values beside pressure and thrust plots; valve lamps, limit lamps and alarms.",
        files: template_files!("stand"),
    },
    Template {
        id: "loop",
        title: "Pump loop with model checks",
        what: "State, speed, flow and pressure on top; the system diagram with each part's data state beside flow and pressure plots; limit lamps and alarms.",
        files: template_files!("loop", "system.toml"),
    },
    Template {
        id: "pass",
        title: "CubeSat ground pass",
        what: "A CubeSat going over a ground station: a sky plot, the pass from AOS to LOS, signal, range and Doppler, the beacon's battery and temperatures.",
        files: template_files!("pass"),
    },
    Template {
        id: "tvac",
        title: "Thermal vacuum test",
        what: "A small satellite in a vacuum chamber: pressure on a log scale, the hot and cold plateaus with a dwell clock, thermocouples, the chamber's pumps.",
        files: template_files!("tvac"),
    },
    Template {
        id: "balloon",
        title: "High-altitude balloon",
        what: "A balloon to 31 km and back: the flight path on a map, altitude, vertical speed, air pressure and temperature, the radio link.",
        files: template_files!("balloon"),
    },
    Template {
        id: "drone",
        title: "Survey drone",
        what: "A quadcopter mapping a field: an attitude indicator, the survey on a map, height, battery and current, the RC link.",
        files: template_files!("drone"),
    },
    Template {
        id: "fsae",
        title: "Formula SAE",
        what: "A 600 cc car on track: the session on top, the lap on a map, speed, engine speed, throttle and brakes, lap times, coolant and oil; dampers, wheel speeds and g on the next page.",
        files: template_files!("fsae"),
    },
    Template {
        id: "fsae-ev",
        title: "Formula SAE Electric",
        what: "An electric car in endurance: the vehicle state and the shutdown circuit's devices, power against the 80 kW limit, state of charge, the hottest and the weakest cell, a driver change.",
        files: template_files!("fsae-ev"),
    },
    Template {
        id: "baja",
        title: "Baja SAE",
        what: "A Baja car in endurance on a dirt loop: engine speed against the governor, the CVT's ratio and belt temperature, suspension travel, fuel, laps and a refuelling stop.",
        files: template_files!("baja"),
    },
    Template {
        id: "solar",
        title: "Solar car",
        what: "A race day from the chase car: the battery against the strategy's plan, array and motor power, target and real speed, the sun, the route.",
        files: template_files!("solar"),
    },
    Template {
        id: "cansat",
        title: "CanSat Competition",
        what: "A ground station laid out the way the 2026 mission guide asks: one light page, the guide's telemetry packet, altitude, voltage, acceleration and rotation plots, packets received and lost.",
        files: template_files!("cansat"),
    },
];

/// A folder name that is safe everywhere, from whatever a person typed.
pub fn folder_name(text: &str) -> String {
    let n = crate::infer::sanitize(text).replace('_', "-");
    if n == "field" {
        "workspace".into()
    } else {
        n
    }
}

/// A folder under `parent` that does not exist yet: `name`, then `name-2`, `name-3`, ...
/// Nothing of the user's is ever written over.
pub fn free_dir(parent: &Path, name: &str) -> PathBuf {
    let name = folder_name(name);
    let mut dir = parent.join(&name);
    let mut n = 2;
    while dir.exists() {
        dir = parent.join(format!("{name}-{n}"));
        n += 1;
    }
    dir
}

fn write_all(dir: &Path, files: &[(&str, &str)]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for (name, text) in files {
        let p = dir.join(name);
        std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    }
    Ok(())
}

/// Copy a template into a new folder under `parent` and return the folder.
pub fn create_from_template(id: &str, parent: &Path) -> Result<PathBuf, String> {
    let t = TEMPLATES.iter().find(|t| t.id == id).ok_or(format!("no template called '{id}'"))?;
    let dir = free_dir(parent, t.id);
    write_all(&dir, t.files)?;
    // Map imagery is too big to build into the program. It ships beside it as one pack per
    // template, and is copied in when it is there. Without it the map says so and draws a grid
    // or the coastline instead.
    if let Some(src) = template_imagery(t.id) {
        std::fs::copy(&src, dir.join("imagery.pmtiles")).map_err(|e| format!("cannot copy map imagery from {}: {e}", src.display()))?;
    } else if let Some(src) = template_tiles(t.id) {
        copy_dir(&src, &dir.join("tiles")).map_err(|e| format!("cannot copy map tiles from {}: {e}", src.display()))?;
    }
    inspect(&dir)?;
    Ok(dir)
}

/// Where the map tiles for template `id` are, if this installation has them: `DOWNRANGE_TILES`,
/// beside the program (`share/tiles/<id>`, or the app bundle's resources), or in the source tree
/// this was built from.
pub fn template_tiles(id: &str) -> Option<PathBuf> {
    let mut places = Vec::new();
    if let Some(root) = std::env::var_os("DOWNRANGE_TILES") {
        places.push(PathBuf::from(root).join(id));
    }
    if let Some(bin) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        for up in ["share/tiles", "../share/tiles", "../Resources/tiles"] {
            places.push(bin.join(up).join(id));
        }
    }
    places.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates").join(id).join("tiles"));
    places.into_iter().find(|p| p.join("source.toml").is_file())
}

/// Where the imagery pack for template `id` is, if this installation has it: `DOWNRANGE_TILES`
/// (`<id>.pmtiles`), beside the program (`share/imagery`, or the app bundle's resources), or in
/// the source tree this was built from (`templates/<id>/imagery.pmtiles`).
pub fn template_imagery(id: &str) -> Option<PathBuf> {
    let mut places = Vec::new();
    if let Some(root) = std::env::var_os("DOWNRANGE_TILES") {
        places.push(PathBuf::from(root).join(format!("{id}.pmtiles")));
    }
    if let Some(bin) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        for up in ["share/imagery", "../share/imagery", "../Resources/imagery"] {
            places.push(bin.join(up).join(format!("{id}.pmtiles")));
        }
    }
    places.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../templates")
            .join(id)
            .join("imagery.pmtiles"),
    );
    places.into_iter().find(|p| p.is_file())
}

/// The imagery library: packs and tile folders any map can draw from, kept for use offline.
/// `downrange-tiles` and Map imagery... in the console put downloads here. `DOWNRANGE_IMAGERY`
/// overrides it.
pub fn imagery_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DOWNRANGE_IMAGERY") {
        return PathBuf::from(d);
    }
    if cfg!(any(target_os = "macos", windows)) {
        return config_dir().join("imagery");
    }
    let home = home().unwrap_or_else(|| PathBuf::from("."));
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"))
        .join("downrange/imagery")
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

/// A new workspace with a small example mission to edit, and no layout: the workstation makes
/// pages from the channel list until you design your own.
/// The two files of a new, blank workspace: a small mission file to rename, and
/// workspace.toml with the [input] section written out as comments.
pub fn blank_files(name: &str) -> Result<(String, String), String> {
    let mission_name = folder_name(name);
    let mission = format!(
        "# Your mission file. It says what arrives and what each number means.\n# Every key is described in docs/11-mission-file.md. Start by renaming these fields.\n\ndownrange_schema = 2\n\n[mission]\nname = \"{mission_name}\"\n\n[link]\nudp = \"127.0.0.1:48620\"\n\n[server]\ntcp = \"127.0.0.1:48621\"\n\n[[packet]]\nid = 1\nname = \"tm\"\nrate_hz = 10.0\n  [[packet.field]]\n  name = \"value_a\"\n  type = \"f32\"\n  unit = \"V\"\n  [[packet.field]]\n  name = \"value_b\"\n  type = \"f32\"\n  [[packet.field]]\n  name = \"state\"\n  type = \"u8\"\n  states = {{ \"0\" = \"IDLE\", \"1\" = \"RUN\" }}\n"
    );
    let ws = WorkspaceFile {
        downrange_workspace: WORKSPACE_VERSION,
        name: name.trim().to_string(),
        ..Default::default()
    };
    let mut ws_text = toml::to_string(&ws).map_err(|e| e.to_string())?;
    ws_text.push_str(
        "\n# How live text lines get in. Uncomment and edit, then `downrange open <folder> --live`.\n# [input]\n# source = \"serial\"            # serial, tcp, udp or file\n# address = \"/dev/tty.usbmodem101\"\n# baud = 115200\n# format = \"csv\"               # csv, json or kv (name=value pairs)\n# time = \"time_ms:ms\"          # leave out to stamp lines on arrival\n# [input.map]                  # names in your text, and the field each one is\n# \"PT1\" = \"tm.value_a\"\n",
    );
    Ok((mission, ws_text))
}

pub fn create_blank(name: &str, parent: &Path) -> Result<PathBuf, String> {
    let dir = free_dir(parent, name);
    let (mission, ws_text) = blank_files(name)?;
    write_all(&dir, &[("mission.toml", &mission), ("workspace.toml", &ws_text)])?;
    inspect(&dir)?;
    Ok(dir)
}

/// A workspace for a ground device: its mission and layout, and [input] pointing at where the
/// device is usually found (`address`, e.g. Dire Wolf's KISS port). Opens live.
pub fn create_device(device: &str, source: &str, address: &str, callsign: &str, parent: &Path) -> Result<PathBuf, String> {
    let d = crate::devices::device(device).ok_or(format!("no device called '{device}'"))?;
    let input = Input {
        source: source.into(),
        address: address.into(),
        device: d.id.into(),
        callsign: callsign.trim().into(),
        ..Default::default()
    };
    input.feed_args()?;
    let ws = WorkspaceFile {
        downrange_workspace: 1,
        name: d.title.into(),
        about: d.what.into(),
        simulator: None,
        input: Some(input),
    };
    let ws_text = format!(
        "# A ground device read directly. Change [input] to where yours is. docs/18-workspaces.md\n{}",
        toml::to_string(&ws).map_err(|e| e.to_string())?
    );
    let dir = free_dir(parent, d.title);
    write_all(
        &dir,
        &[("mission.toml", d.mission), ("layout.toml", d.layout), ("workspace.toml", &ws_text)],
    )?;
    inspect(&dir)?;
    Ok(dir)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentEntry {
    pub dir: PathBuf,
    pub name: String,
    /// Seconds since 1970 when it was last opened.
    pub opened: u64,
}

/// The workspaces opened lately, newest first. Kept in one small file in the user's settings
/// folder. It holds folder paths and names and nothing else, and never leaves the computer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Recent {
    #[serde(default, rename = "workspace")]
    pub entries: Vec<RecentEntry>,
}

impl Recent {
    /// A missing or unreadable file is an empty list, not an error.
    pub fn load(path: &Path) -> Recent {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// Put this workspace at the top.
    pub fn touch(&mut self, dir: &Path, name: &str, now: u64) {
        let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        self.entries.retain(|e| e.dir != dir);
        self.entries.insert(
            0,
            RecentEntry {
                dir,
                name: name.to_string(),
                opened: now,
            },
        );
        self.entries.truncate(RECENT_KEPT);
    }

    pub fn forget(&mut self, dir: &Path) {
        self.entries.retain(|e| e.dir != dir);
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// Where Downrange keeps its own small settings files. `DOWNRANGE_CONFIG_DIR` overrides it.
pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DOWNRANGE_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    let home = home().unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/downrange")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(home).join("downrange")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("downrange")
    }
}

pub fn recent_path() -> PathBuf {
    config_dir().join("recent.toml")
}

/// Where new workspaces go unless the user says otherwise. `DOWNRANGE_WORKSPACES` overrides it.
pub fn default_workspaces_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DOWNRANGE_WORKSPACES") {
        return PathBuf::from(d);
    }
    let home = home().unwrap_or_else(|| PathBuf::from("."));
    let docs = home.join("Documents");
    if docs.is_dir() { docs } else { home }.join("Downrange Workspaces")
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("downrange-ws-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn every_template_makes_a_workspace_that_loads() {
        let parent = tmp("templates");
        for t in TEMPLATES {
            let dir = create_from_template(t.id, &parent).unwrap();
            let info = inspect(&dir).unwrap();
            assert!(info.channels > 5 && info.has_layout, "{}", t.id);
            // Each template plays its own simulator; the sounding rocket plays a real flight.
            let sim = if t.id == "rocket" { "flight" } else { t.id };
            assert_eq!(info.simulator.as_deref(), Some(sim));
            assert_eq!(info.has_system, t.id == "loop");
            // The layout is self-contained: nothing in it points outside the folder.
            let layout = std::fs::read_to_string(dir.join("layout.toml")).unwrap();
            assert!(!layout.contains("../"), "{} points outside its folder", t.id);
            // The first page has a spatial view, a plot and the alarm list on it: an alarms
            // widget, or the run log, which carries every alarm change and more.
            let first = layout.split("[[page]]").nth(1).unwrap();
            let spatial = ["trajectory", "globe", "attitude", "schematic", "system", "map", "sky", "horizon"]
                .iter()
                .any(|k| first.contains(&format!("kind = \"{k}\"")));
            assert!(
                spatial && first.contains("kind = \"plot\"") && (first.contains("kind = \"alarms\"") || first.contains("kind = \"log\"")),
                "{}",
                t.id
            );
        }
        // Using a template twice makes a second folder and leaves the first alone.
        let again = create_from_template("rocket", &parent).unwrap();
        assert!(again.ends_with("rocket-2"));
        assert!(create_from_template("submarine", &parent).is_err());
    }

    #[test]
    fn a_blank_workspace_loads_and_bad_ones_say_why() {
        let parent = tmp("blank");
        let dir = create_blank("My Stand #2", &parent).unwrap();
        assert!(dir.ends_with("my-stand-2"));
        let info = inspect(&dir).unwrap();
        assert_eq!(
            (info.name.as_str(), info.channels, info.has_layout, info.has_recording),
            ("My Stand #2", 3, false, false)
        );
        assert!(info.input.is_none() && info.simulator.is_none());
        assert!(inspect(&parent).unwrap_err().contains("no readable mission.toml"));
        std::fs::write(dir.join("workspace.toml"), "downrange_workspace = 9\n").unwrap();
        assert!(inspect(&dir).unwrap_err().contains("Update Downrange"));
        std::fs::write(dir.join("workspace.toml"), "downrange_workspace = 1\nsimulator = \"warp\"\n").unwrap();
        assert!(inspect(&dir).unwrap_err().contains("not one of"));
        std::fs::write(
            dir.join("workspace.toml"),
            "downrange_workspace = 1\n[input]\nsource = \"carrier pigeon\"\naddress = \"x\"\n",
        )
        .unwrap();
        assert!(inspect(&dir).unwrap_err().contains("use serial, tcp, udp, file or modbus"));
    }

    #[test]
    fn input_settings_become_feed_arguments() {
        let ws: WorkspaceFile = toml::from_str(
            "downrange_workspace = 1\nname = \"x\"\n[input]\nsource = \"serial\"\naddress = \"/dev/ttyACM0\"\nbaud = 115200\nformat = \"kv\"\ntime = \"t:ms\"\n[input.map]\n\"PT1\" = \"tm.pt_ox\"\n",
        )
        .unwrap();
        assert_eq!(
            ws.input.unwrap().feed_args().unwrap(),
            [
                "--serial",
                "/dev/ttyACM0",
                "--baud",
                "115200",
                "--format",
                "kv",
                "--time",
                "t:ms",
                "--map",
                "PT1=tm.pt_ox"
            ]
        );
        let file = Input {
            source: "file".into(),
            address: "log.csv".into(),
            columns: vec!["a".into(), "b".into()],
            ..Default::default()
        };
        assert_eq!(file.feed_args().unwrap(), ["--file", "log.csv", "--follow", "--columns", "a,b"]);
        assert!(Input::default().feed_args().is_err());
        let aprs = Input {
            source: "tcp".into(),
            address: "127.0.0.1:8001".into(),
            device: "aprs".into(),
            callsign: "KD9XYZ-11".into(),
            format: "kv".into(),
            ..Default::default()
        };
        assert_eq!(
            aprs.feed_args().unwrap(),
            ["--tcp", "127.0.0.1:8001", "--device", "aprs", "--callsign", "KD9XYZ-11"]
        );
        assert!(Input {
            device: "nope".into(),
            ..aprs.clone()
        }
        .feed_args()
        .is_err());
        assert!(Input {
            source: "udp".into(),
            ..aprs
        }
        .feed_args()
        .is_err());
        let mut mb = Input {
            source: "modbus".into(),
            address: "192.168.1.50".into(),
            poll_hz: Some(100.0),
            ..Default::default()
        };
        assert!(mb.feed_args().is_err(), "no registers");
        mb.map.insert("AIN0".into(), "stand.pc".into());
        mb.map.insert("10:u16".into(), "stand.status".into());
        assert_eq!(
            mb.feed_args().unwrap().join(" "),
            "--modbus 192.168.1.50 --register 10:u16=stand.status --register AIN0=stand.pc --poll-hz 100"
        );
        mb.map.insert("bogus".into(), "x".into());
        assert!(mb.feed_args().unwrap_err().contains("bogus"));
        let parent = std::env::temp_dir().join(format!("downrange-device-ws-{}", std::process::id()));
        let dir = create_device("aprs", "tcp", "127.0.0.1:8001", "KD9XYZ-11", &parent).unwrap();
        let info = inspect(&dir).unwrap();
        assert!(info.has_layout && info.channels == 5);
        let back: WorkspaceFile = toml::from_str(&std::fs::read_to_string(dir.join("workspace.toml")).unwrap()).unwrap();
        assert_eq!(back.input.unwrap().device, "aprs");
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn recent_list_keeps_newest_first_and_survives_a_bad_file() {
        let dir = tmp("recent");
        let path = dir.join("settings/recent.toml");
        assert!(Recent::load(&path).entries.is_empty());
        let mut r = Recent::default();
        for i in 0..15 {
            let w = dir.join(format!("w{i}"));
            std::fs::create_dir_all(&w).unwrap();
            r.touch(&w, &format!("W{i}"), i);
        }
        assert_eq!(r.entries.len(), RECENT_KEPT);
        assert_eq!(r.entries[0].name, "W14");
        r.touch(&dir.join("w5"), "W5 again", 99);
        assert_eq!((r.entries[0].name.as_str(), r.entries.len()), ("W5 again", RECENT_KEPT));
        assert_eq!(r.entries.iter().filter(|e| e.dir.ends_with("w5")).count(), 1);
        r.save(&path).unwrap();
        assert_eq!(Recent::load(&path), r);
        std::fs::write(&path, "not toml [").unwrap();
        assert!(Recent::load(&path).entries.is_empty());
    }
}

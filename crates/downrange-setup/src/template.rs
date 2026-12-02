//! Page templates. Each looks at the proposed channels and builds a page from the ones that
//! fit it. A template never writes a widget for a channel that isn't there.

use serde::Serialize;

use crate::emit::{num, q};
use crate::infer::{Column, Proposal, Role};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Offer {
    pub id: &'static str,
    pub title: &'static str,
    /// What the page is for, in one line.
    pub what: &'static str,
    /// False: this data has nothing the template needs.
    pub offered: bool,
    /// Why it is or isn't offered, naming what was found.
    pub reason: String,
    pub widgets: usize,
    /// Ticked when the user hasn't chosen.
    pub default: bool,
}

#[derive(Debug, Clone, Default)]
struct W {
    kind: &'static str,
    title: Option<String>,
    channel: Option<String>,
    channels: Vec<String>,
    span: [usize; 2],
    extra: Vec<(&'static str, String)>,
}

impl W {
    fn one(kind: &'static str, c: &Column, span: [usize; 2]) -> W {
        W {
            kind,
            channel: Some(c.channel()),
            span,
            ..Default::default()
        }
    }
    fn plot(title: &str, cs: &[&Column], span: [usize; 2]) -> W {
        W {
            kind: "plot",
            title: Some(title.into()),
            channels: cs.iter().map(|c| c.channel()).collect(),
            span,
            extra: vec![("values", "true".into()), ("window_s", "120.0".into())],
            ..Default::default()
        }
    }
    fn toml(&self, out: &mut String) {
        out.push_str(&format!("\n  [[page.widget]]\n  kind = {}\n", q(self.kind)));
        if let Some(t) = &self.title {
            out.push_str(&format!("  title = {}\n", q(t)));
        }
        if let Some(c) = &self.channel {
            out.push_str(&format!("  channel = {}\n", q(c)));
        }
        if !self.channels.is_empty() {
            let cs: Vec<String> = self.channels.iter().map(|c| q(c)).collect();
            out.push_str(&format!("  channels = [{}]\n", cs.join(", ")));
        }
        out.push_str(&format!("  span = [{}, {}]\n", self.span[0], self.span[1]));
        for (k, v) in &self.extra {
            out.push_str(&format!("  {k} = {v}\n"));
        }
    }
}

struct Built {
    widgets: Vec<W>,
    reason: String,
}

const IDS: &[(&str, &str, &str)] = &[
    (
        "overview",
        "Overview",
        "The few numbers you look at first, two trend plots and the alarm list.",
    ),
    ("trends", "Trends", "Every numeric channel against time, grouped by unit."),
    ("channels", "All channels", "Every channel in tables: value, unit and limit state."),
    ("fluids", "Fluids", "Pressures, temperatures, flows, levels and valve states."),
    ("flight", "Flight", "Altitude, speed, acceleration, position on a map and attitude."),
    ("power", "Power", "Voltages, currents, power and battery charge."),
    ("alarms", "Alarms", "What is out of limits now and the log of changes."),
];

/// Pages that go in the "Channels" drop-down: the ones an operator opens now and then.
const MENU_IDS: &[&str] = &["channels", "fluids", "power", "alarms"];

fn of<'a>(p: &'a Proposal, roles: &[Role]) -> Vec<&'a Column> {
    p.used().filter(|c| roles.contains(&c.role) && !idle(c)).collect()
}

/// A column of no known kind that never changed in the file: a device id, a firmware number, a
/// config word. It stays in the channel list and off the plots and headline values.
fn idle(c: &Column) -> bool {
    c.role == Role::Other && c.stats.as_ref().is_some_and(|s| s.min == s.max)
}

fn count(n: usize, one: &str, many: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    }
}

fn found(parts: Vec<Option<String>>) -> String {
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("Found {}.", parts.join(", "))
    }
}

/// Range for a gauge or bar, widened to round numbers. None if the file gave no range.
fn range(c: &Column) -> Option<(f64, f64)> {
    let s = c.stats.as_ref()?;
    if s.max <= s.min {
        return None;
    }
    let span = s.max - s.min;
    let step = 10f64.powf((span / 4.0).log10().floor());
    let lo = if s.min >= 0.0 && s.min < span {
        0.0
    } else {
        (s.min / step).floor() * step
    };
    Some((lo, (s.max / step).ceil() * step + step))
}

fn ranged(kind: &'static str, c: &Column, span: [usize; 2]) -> W {
    match range(c) {
        Some((lo, hi)) => {
            let mut w = W::one(kind, c, span);
            w.extra = vec![("min", num(lo)), ("max", num(hi))];
            w
        }
        None => W::one("stat", c, [span[0], 1]),
    }
}

/// Numeric channels grouped by what they measure and their unit, biggest group first.
fn groups(p: &Proposal) -> Vec<(String, Vec<&Column>)> {
    let mut out: Vec<(Role, String, Vec<&Column>)> = Vec::new();
    for c in p.used().filter(|c| c.role != Role::State && !idle(c)) {
        match out.iter_mut().find(|g| g.0 == c.role && g.1 == c.unit) {
            Some(g) => g.2.push(c),
            None => out.push((c.role, c.unit.clone(), vec![c])),
        }
    }
    out.sort_by(|a, b| (a.0 == Role::Other).cmp(&(b.0 == Role::Other)).then(b.2.len().cmp(&a.2.len())));
    out.into_iter()
        .map(|(role, unit, cs)| {
            let name = format!("{role:?}");
            let mut title = String::new();
            for (i, ch) in name.chars().enumerate() {
                if ch.is_uppercase() && i > 0 {
                    title.push(' ');
                    title.push(ch.to_ascii_lowercase());
                } else {
                    title.push(ch);
                }
            }
            let title = if role == Role::Other { "Other".to_string() } else { title };
            (if unit.is_empty() { title } else { format!("{title} [{unit}]") }, cs)
        })
        .collect()
}

fn plots(title: &str, cs: &[&Column], span: [usize; 2], out: &mut Vec<W>) {
    for (i, chunk) in cs.chunks(6).enumerate() {
        let t = if cs.len() > 6 {
            format!("{title} ({})", i + 1)
        } else {
            title.to_string()
        };
        out.push(W::plot(&t, chunk, span));
    }
}

/// The four parts of an attitude quaternion in w, x, y, z order, if all four are there.
fn quaternion(p: &Proposal) -> Option<([&Column; 4], bool)> {
    let qs = of(p, &[Role::Quaternion]);
    let pick = |ends: &[&str]| qs.iter().copied().find(|c| ends.iter().any(|e| c.name.ends_with(e)));
    if let (Some(w), Some(x), Some(y), Some(z)) = (pick(&["w"]), pick(&["x"]), pick(&["y"]), pick(&["z"])) {
        return Some(([w, x, y, z], false));
    }
    if let (Some(w), Some(x), Some(y), Some(z)) = (pick(&["0"]), pick(&["1"]), pick(&["2"]), pick(&["3"])) {
        return Some(([w, x, y, z], true));
    }
    // Numbered from 1, as a Blue Raven's Quat_1 to Quat_4: the first taken as the scalar.
    if let (Some(w), Some(x), Some(y), Some(z)) = (pick(&["1"]), pick(&["2"]), pick(&["3"]), pick(&["4"])) {
        return Some(([w, x, y, z], true));
    }
    None
}

fn build(p: &Proposal, id: &str) -> Built {
    let mut w: Vec<W> = Vec::new();
    let mut reason = String::new();
    if p.used().count() == 0 {
        return Built { widgets: w, reason };
    }
    match id {
        "overview" => {
            let order = [
                Role::State,
                Role::Pressure,
                Role::Temperature,
                Role::Force,
                Role::Altitude,
                Role::Speed,
                Role::Voltage,
                Role::Battery,
                Role::Current,
                Role::Flow,
                Role::Level,
                Role::Rotation,
                Role::Acceleration,
                Role::Other,
            ];
            let mut head: Vec<&Column> = Vec::new();
            for per_role in 1..=2 {
                for role in order {
                    let mut cs = of(p, &[role]);
                    if role == Role::State {
                        // The run's own state before any valve or flag.
                        cs.sort_by_key(|c| !(["state", "mode", "phase"].iter().any(|k| c.name.contains(k)) || c.states.len() > 2));
                    }
                    if let Some(c) = cs.get(per_role - 1) {
                        if head.len() < 6 {
                            head.push(c);
                        }
                    }
                }
            }
            for c in &head {
                w.push(W::one(if c.role == Role::State { "value" } else { "stat" }, c, [2, 1]));
            }
            let g = groups(p);
            for (title, cs) in g.iter().take(2) {
                w.push(W::plot(title, &cs[..cs.len().min(6)], [6, 3]));
            }
            w.push(W {
                kind: "alarms",
                span: [12, 2],
                ..Default::default()
            });
            reason = format!(
                "{} headline values and {} plots from {} channels.",
                head.len(),
                g.len().min(2),
                p.used().count()
            );
        }
        "trends" => {
            for (title, cs) in groups(p) {
                plots(&title, &cs, [6, 3], &mut w);
            }
            reason = format!("{} plots, one per unit.", w.len());
        }
        "channels" => {
            let all: Vec<&Column> = p.used().collect();
            for (i, chunk) in all.chunks(16).enumerate() {
                w.push(W {
                    kind: "table",
                    title: Some(if all.len() > 16 {
                        format!("Channels {}", i + 1)
                    } else {
                        "Channels".into()
                    }),
                    channels: chunk.iter().map(|c| c.channel()).collect(),
                    span: [4, 6],
                    ..Default::default()
                });
            }
            reason = format!("{} channels.", all.len());
        }
        "fluids" => {
            let (pr, te, fl, le) = (
                of(p, &[Role::Pressure]),
                of(p, &[Role::Temperature]),
                of(p, &[Role::Flow]),
                of(p, &[Role::Level]),
            );
            let valves: Vec<&Column> = of(p, &[Role::State])
                .into_iter()
                .filter(|c| ["valve", "relay", "sol", "igniter", "pump"].iter().any(|k| c.name.contains(k)))
                .collect();
            if !(pr.is_empty() && fl.is_empty() && le.is_empty()) {
                for c in valves.iter().take(6) {
                    w.push(W::one("light", c, [2, 1]));
                }
                for c in pr.iter().take(4) {
                    w.push(ranged("gauge", c, [3, 2]));
                }
                for c in le.iter().take(4) {
                    w.push(ranged("bar", c, [3, 1]));
                }
                plots("Pressures", &pr, [6, 3], &mut w);
                plots("Temperatures", &te, [6, 3], &mut w);
                plots("Flows", &fl, [6, 3], &mut w);
            }
            reason = found(vec![
                count(pr.len(), "pressure", "pressures"),
                count(te.len(), "temperature", "temperatures"),
                count(fl.len(), "flow", "flows"),
                count(le.len(), "level", "levels"),
                count(valves.len(), "valve state", "valve states"),
            ]);
        }
        "flight" => {
            let (alt, sp, ac) = (of(p, &[Role::Altitude]), of(p, &[Role::Speed]), of(p, &[Role::Acceleration]));
            let (lat, lon) = (of(p, &[Role::Latitude]), of(p, &[Role::Longitude]));
            let (gy, an) = (of(p, &[Role::AngularRate]), of(p, &[Role::Angle]));
            let quat = quaternion(p);
            let position = !lat.is_empty() && !lon.is_empty();
            if !(alt.is_empty() && sp.is_empty() && ac.is_empty() && !position && quat.is_none()) {
                for c in alt.iter().take(1).chain(sp.iter().take(1)).chain(ac.iter().take(1)) {
                    w.push(W::one("stat", c, [3, 1]));
                }
                for c in of(p, &[Role::State]).iter().take(1) {
                    w.push(W::one("value", c, [3, 1]));
                }
                plots("Altitude", &alt, [6, 3], &mut w);
                plots("Speed", &sp, [6, 3], &mut w);
                plots("Acceleration", &ac, [6, 3], &mut w);
                plots("Angular rate", &gy, [6, 3], &mut w);
                plots("Angles", &an, [6, 3], &mut w);
                if position {
                    let place = vec![("lat", q(&lat[0].channel())), ("lon", q(&lon[0].channel()))];
                    w.push(W {
                        kind: "map",
                        title: Some("Ground track".into()),
                        span: [6, 4],
                        extra: place.clone(),
                        ..Default::default()
                    });
                    if let Some(a) = alt.first() {
                        let mut e = place;
                        e.push(("alt", q(&a.channel())));
                        w.push(W {
                            kind: "trajectory",
                            title: Some("Trajectory".into()),
                            span: [6, 4],
                            extra: e,
                            ..Default::default()
                        });
                    }
                }
                if let Some((parts, _)) = &quat {
                    let names: Vec<String> = parts.iter().map(|c| q(&c.channel())).collect();
                    let estimated = parts[0].name.starts_with("att_q");
                    w.push(W {
                        kind: "attitude",
                        title: Some(
                            if estimated {
                                "Attitude (estimated from accel and gyro)"
                            } else {
                                "Attitude"
                            }
                            .into(),
                        ),
                        span: [6, 4],
                        extra: vec![("quat", format!("[{}]", names.join(", ")))],
                        ..Default::default()
                    });
                }
            }
            let mut r = found(vec![
                count(alt.len(), "altitude", "altitudes"),
                count(sp.len(), "speed", "speeds"),
                count(ac.len(), "acceleration", "accelerations"),
                position.then(|| "latitude and longitude".to_string()),
                quat.as_ref().map(|(parts, _)| {
                    if parts[0].name.starts_with("att_q") {
                        "an attitude estimated from accel and gyro".to_string()
                    } else {
                        "an attitude quaternion".to_string()
                    }
                }),
            ]);
            if matches!(quat, Some((_, true))) {
                r.push_str(" The quaternion's first numbered part is taken as the scalar. Check that.");
            }
            reason = r;
        }
        "power" => {
            let (v, i, pw, b) = (
                of(p, &[Role::Voltage]),
                of(p, &[Role::Current]),
                of(p, &[Role::Power]),
                of(p, &[Role::Battery]),
            );
            if !(v.is_empty() && i.is_empty() && pw.is_empty() && b.is_empty()) {
                for c in b.iter().take(2) {
                    let mut bar = W::one("bar", c, [3, 1]);
                    bar.extra = vec![("min", "0.0".into()), ("max", "100.0".into())];
                    w.push(bar);
                }
                for c in v.iter().take(4).chain(i.iter().take(4)) {
                    w.push(W::one("stat", c, [3, 1]));
                }
                plots("Voltages", &v, [6, 3], &mut w);
                plots("Currents", &i, [6, 3], &mut w);
                plots("Power", &pw, [6, 3], &mut w);
            }
            reason = found(vec![
                count(v.len(), "voltage", "voltages"),
                count(i.len(), "current", "currents"),
                count(pw.len(), "power channel", "power channels"),
                count(b.len(), "battery charge", "battery charges"),
            ]);
        }
        "alarms" => {
            let limited: Vec<&Column> = p.used().filter(|c| c.limit.is_some_and(|l| !l.is_empty())).collect();
            w.push(W {
                kind: "alarms",
                span: [4, 4],
                ..Default::default()
            });
            w.push(W {
                kind: "log",
                title: Some("Run log".into()),
                span: [8, 4],
                ..Default::default()
            });
            if !limited.is_empty() {
                w.push(W {
                    kind: "table",
                    title: Some("Channels with limits".into()),
                    channels: limited.iter().take(32).map(|c| c.channel()).collect(),
                    span: [12, 4],
                    ..Default::default()
                });
            }
            reason = if limited.is_empty() {
                "No limits are set yet, so this page stays empty until you add some to mission.toml.".into()
            } else {
                format!("{} channels have limits.", limited.len())
            };
        }
        _ => {}
    }
    Built { widgets: w, reason }
}

/// Every template, with whether this data has what it needs.
pub fn offers(p: &Proposal) -> Vec<Offer> {
    IDS.iter()
        .map(|(id, title, what)| {
            let b = build(p, id);
            let offered = !b.widgets.is_empty() && p.used().count() > 0;
            let has_limits = p.used().any(|c| c.limit.is_some_and(|l| !l.is_empty()));
            Offer {
                id,
                title,
                what,
                offered,
                reason: if b.reason.is_empty() {
                    "Nothing in this data fits this page.".into()
                } else {
                    b.reason
                },
                widgets: b.widgets.len(),
                default: offered && (*id != "alarms" || has_limits),
            }
        })
        .collect()
}

/// A layout file with one page per chosen template, in the order given. Unknown ids and
/// templates with nothing to show are skipped. Loads with the workstation's layout parser.
pub fn layout_toml(p: &Proposal, ids: &[&str]) -> String {
    let mut out = String::from("# Dashboard pages proposed by `downrange import`. An ordinary layout file: edit it freely,\n# or change it in the workstation's edit mode and save. See docs/12-dashboards.md.\n\ndownrange_layout = 1\ntheme = \"dark\"\n\n# Keep all 12 columns on an ordinary laptop or monitor, as the built-in templates do.\n# Without this a window narrower than about 2000 pixels drops columns and leaves gaps.\n[ui]\nmin_column_width = 84.0\n");
    // Detail pages share one drop-down on the tab row when there are two or more of them, so
    // the tabs stay short: Overview, Trends, Flight, then "Channels" with the rest.
    let shown: Vec<&str> = ids
        .iter()
        .copied()
        .filter(|id| IDS.iter().any(|x| x.0 == *id) && !build(p, id).widgets.is_empty())
        .collect();
    let detail = shown.iter().filter(|id| MENU_IDS.contains(id)).count() >= 2;
    for id in ids {
        let Some((_, title, _)) = IDS.iter().find(|x| x.0 == *id) else {
            continue;
        };
        let b = build(p, id);
        if b.widgets.is_empty() {
            continue;
        }
        out.push_str(&format!("\n[[page]]\nname = {}\n", q(title)));
        if detail && MENU_IDS.contains(id) {
            out.push_str("menu = \"Channels\"\n");
        }
        out.push_str("columns = 12\nrow_height = 96.0\n");
        for w in &b.widgets {
            w.toml(&mut out);
        }
    }
    out
}

/// A page for looking back at a flight from flight computer logs Downrange reads by name: a
/// Featherweight Blue Raven's two files and AltOS exports (a TeleMetrum's or TeleMega's own log
/// and what its ground station heard). Each device's altitude, speed and acceleration share a
/// plot, drawn in one unit; the flight state, the pyro channels, a table of readings and the GPS
/// track go round them. `channels` are (name, unit) from the mission. `x` is the plots' time
/// range from T-0, seconds: the whole flight. None when no packet is one of these.
pub fn flight_review_page(channels: &[(String, String)], x: Option<[f64; 2]>) -> Option<String> {
    let has = |n: &str| channels.iter().any(|c| c.0 == n);
    let packets: Vec<&str> = {
        let mut v: Vec<&str> = Vec::new();
        for (n, _) in channels {
            if let Some((p, _)) = n.split_once('.') {
                if !v.contains(&p) {
                    v.push(p);
                }
            }
        }
        v
    };
    let f = |p: &str, field: &str| format!("{p}.{field}");
    let raven: Vec<&str> = packets
        .iter()
        .copied()
        .filter(|p| has(&f(p, "baro_alt_agl")) && has(&f(p, "apo_v")))
        .collect();
    let imu: Vec<&str> = packets
        .iter()
        .copied()
        .filter(|p| has(&f(p, "quat_1")) && has(&f(p, "accel_x")))
        .collect();
    let altos: Vec<&str> = packets
        .iter()
        .copied()
        .filter(|p| has(&f(p, "state")) && has(&f(p, "height")) && has(&f(p, "drogue_v")))
        .collect();
    if raven.is_empty() && altos.is_empty() {
        return None;
    }
    // Feet when a Blue Raven is in the set, since its numbers are what the team reads; metres otherwise.
    let feet = !raven.is_empty();
    let (len, speed) = if feet { ("ft", "ft/s") } else { ("m", "m/s") };
    let pick = |list: &[&str], field: &str| -> Vec<String> { list.iter().map(|p| f(p, field)).filter(|n| has(n)).collect() };
    // The Blue Raven's inertial altitude stays out of the plot: after apogee it drifts by
    // thousands of feet and would set the scale. It's in the readings.
    let mut altitude = pick(&raven, "baro_alt_agl");
    altitude.extend(pick(&altos, "height"));
    let mut vel = pick(&raven, "vel_up");
    vel.extend(pick(&altos, "speed"));
    let mut accel = pick(&imu, "accel_x");
    accel.extend(pick(&altos, "accel"));
    let mut pyro = pick(&raven, "apo_v");
    pyro.extend(pick(&raven, "main_v"));
    pyro.extend(pick(&altos, "drogue_v"));
    pyro.extend(pick(&altos, "main_v"));
    let mut readings: Vec<String> = Vec::new();
    readings.extend(altitude.iter().cloned());
    readings.extend(pick(&raven, "inertial_alt"));
    for list in [&vel, &accel] {
        readings.extend(list.iter().cloned());
    }
    readings.extend(pick(&altos, "state"));
    for field in ["tilt", "apogee", "apo_fired", "main_fired"] {
        readings.extend(pick(&raven, field));
    }
    let list = |v: &[String]| format!("[{}]", v.iter().map(|s| q(s)).collect::<Vec<_>>().join(", "));
    let range = x
        .map(|[a, b]| format!("  x_range = [{}, {}]\n", crate::emit::num(a), crate::emit::num(b)))
        .unwrap_or_default();
    let mut out = String::from("\n[[page]]\nname = \"Flight review\"\ncolumns = 12\nrow_height = 62.0\n");
    // Placed, not flowed: plots down the left, the readings, the flight state and the track
    // down the right. Ten rows fit a laptop screen.
    let plot = |title: &str, chs: &[String], unit: &str, at: [u8; 2], span: [u8; 2], out: &mut String| {
        if chs.is_empty() {
            return;
        }
        out.push_str(&format!(
            "\n  [[page.widget]]\n  kind = \"plot\"\n  title = {}\n  channels = {}\n  unit = {}\n  at = [{}, {}]\n  span = [{}, {}]\n{range}",
            q(title),
            list(chs),
            q(unit),
            at[0],
            at[1],
            span[0],
            span[1]
        ));
    };
    plot("Altitude", &altitude, len, [0, 0], [8, 4], &mut out);
    if !readings.is_empty() {
        out.push_str(&format!(
            "\n  [[page.widget]]\n  kind = \"table\"\n  title = \"Readings (analyze: point at a plot, click to pin)\"\n  channels = {}\n  unit = {}\n  at = [8, 0]\n  span = [4, 5]\n",
            list(&readings),
            q(&format!("{len}, {speed}, g"))
        ));
    }
    plot("Vertical speed", &vel, speed, [0, 4], [4, 2], &mut out);
    plot("Acceleration", &accel, "g", [4, 4], [4, 2], &mut out);
    if let Some(p) = altos.first() {
        out.push_str(&format!(
            "\n  [[page.widget]]\n  kind = \"timeline\"\n  title = \"Flight state\"\n  channel = {}\n  at = [8, 5]\n  span = [4, 2]\n{range}",
            q(&f(p, "state"))
        ));
    }
    plot("Pyro channels", &pyro, "V", [0, 6], [8, 4], &mut out);
    if !pyro.is_empty() {
        // Six traces: names and readings in a column beside the plot.
        out.push_str("  values = true\n");
    }
    if let Some(p) = altos.iter().find(|p| has(&f(p, "gps_lat"))) {
        out.push_str(&format!(
            "\n  [[page.widget]]\n  kind = \"map\"\n  title = \"GPS track\"\n  lat = {}\n  lon = {}\n  at = [8, 7]\n  span = [4, 3]\n",
            q(&f(p, "gps_lat")),
            q(&f(p, "gps_lon"))
        ));
    }
    Some(out)
}

/// A layout with the flight review page first, when there is one.
pub fn with_flight_review(layout_toml: &str, page: Option<String>) -> String {
    let Some(page) = page else {
        return layout_toml.to_string();
    };
    match layout_toml.find("\n[[page]]") {
        Some(i) => format!("{}{}{}", &layout_toml[..i], page, &layout_toml[i..]),
        None => format!("{layout_toml}{page}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_flight_review_page_needs_a_flight_computer_it_knows_and_plots_in_one_unit() {
        let ch = |n: &str, u: &str| (n.to_string(), u.to_string());
        let none = [ch("tm.pc", "psi"), ch("tm.height", "m")];
        assert!(flight_review_page(&none, None).is_none());
        let both = [
            ch("raven.baro_alt_agl", "ft"),
            ch("raven.apo_v", "V"),
            ch("raven.main_v", "V"),
            ch("raven.vel_up", "ft/s"),
            ch("raven.apogee", ""),
            ch("tm.state", ""),
            ch("tm.height", "m"),
            ch("tm.speed", "m/s"),
            ch("tm.drogue_v", "V"),
            ch("tm.gps_lat", "deg"),
            ch("tm.gps_lon", "deg"),
        ];
        let page = flight_review_page(&both, Some([-2.0, 200.0])).unwrap();
        assert!(
            page.contains("channels = [\"raven.baro_alt_agl\", \"tm.height\"]\n  unit = \"ft\""),
            "{page}"
        );
        assert!(page.contains("kind = \"timeline\"") && page.contains("kind = \"map\""), "{page}");
        assert!(page.contains("x_range = [-2.0, 200.0]"));
        // It is a page that loads.
        let layout = with_flight_review("downrange_layout = 1\n\n[[page]]\nname = \"Overview\"\n", Some(page));
        toml::from_str::<toml::Value>(&layout).unwrap();
        assert!(layout.find("Flight review").unwrap() < layout.find("Overview").unwrap());
    }

    use super::*;
    use crate::csv::parse;
    use crate::infer::propose;

    fn offer<'a>(o: &'a [Offer], id: &str) -> &'a Offer {
        o.iter().find(|x| x.id == id).unwrap()
    }

    #[test]
    fn a_propulsion_log_gets_fluids_and_not_flight() {
        let mut text = String::from("t_s,pt_ox_psi,pt_fuel_psi,tc_chamber_degC,valve_ox,vbat_V\n");
        for i in 0..100 {
            text.push_str(&format!("{},{},{},{},{},{}\n", i as f64 * 0.1, 400 + i, 380 + i, 20 + i, i % 2, 12.0));
        }
        let p = propose(&parse(&text).unwrap(), "fire");
        let o = offers(&p);
        assert!(offer(&o, "fluids").offered);
        assert!(offer(&o, "fluids").reason.contains("2 pressures"), "{}", offer(&o, "fluids").reason);
        assert!(offer(&o, "fluids").reason.contains("1 valve state"));
        assert!(!offer(&o, "flight").offered);
        assert!(offer(&o, "power").offered);
        assert!(offer(&o, "overview").default);
        assert!(!offer(&o, "alarms").default, "no limits are set, so the alarms page is not pre-ticked");
        let layout = layout_toml(&p, &["overview", "fluids", "flight", "nonsense"]);
        assert_eq!(layout.matches("[[page]]").count(), 2);
        // One detail page alone keeps its own tab; two or more share the drop-down.
        assert!(!layout.contains("menu ="));
        let more = layout_toml(&p, &["overview", "channels", "fluids", "power"]);
        assert_eq!(more.matches("menu = \"Channels\"").count(), 3, "{more}");
        let v: toml::Value = toml::from_str(&layout).unwrap();
        // Every channel a widget names exists.
        let names: Vec<String> = p.used().map(|c| c.channel()).collect();
        for page in v["page"].as_array().unwrap() {
            for w in page["widget"].as_array().unwrap() {
                let mut used: Vec<String> = w
                    .get("channels")
                    .and_then(|c| c.as_array())
                    .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
                    .unwrap_or_default();
                if let Some(c) = w.get("channel") {
                    used.push(c.as_str().unwrap().into());
                }
                for u in used {
                    assert!(names.contains(&u), "{u}");
                }
            }
        }
        assert!(layout.contains("kind = \"gauge\"") && layout.contains("min = 400.0"));
    }

    #[test]
    fn a_flight_log_gets_map_trajectory_and_attitude() {
        let p = propose(
            &parse("time,alt_m,lat,lon,q0,q1,q2,q3,accel_z_g\n0.0,1,42.1,-71.2,1,0,0,0,1\n0.1,2,42.1,-71.2,1,0,0,0,1\n").unwrap(),
            "f",
        );
        let o = offers(&p);
        let f = offer(&o, "flight");
        assert!(
            f.offered && f.reason.contains("latitude and longitude") && f.reason.contains("scalar"),
            "{}",
            f.reason
        );
        let layout = layout_toml(&p, &["flight"]);
        assert!(
            layout.contains("kind = \"map\"")
                && layout.contains("kind = \"trajectory\"")
                && layout.contains("quat = [\"tm.q0\", \"tm.q1\", \"tm.q2\", \"tm.q3\"]"),
            "{layout}"
        );
        assert!(!offer(&o, "fluids").offered && !offer(&o, "power").offered);
    }

    #[test]
    fn nothing_usable_offers_nothing() {
        let p = propose(&parse("note\nhello\nworld\nagain\n").unwrap(), "n");
        assert!(offers(&p).iter().all(|o| !o.offered));
        assert_eq!(layout_toml(&p, &["overview", "trends"]).matches("[[page]]").count(), 0);
    }
}

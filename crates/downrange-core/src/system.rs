//! The system definition: what the machine is, apart from how it is drawn or how its telemetry
//! arrives. One file, written once, used by the diagram, the monitors, the requirements
//! evaluation and the reports.
//!
//!   downrange_system = 1
//!   [system]
//!   id = "pump-loop"
//!   name = "Circulation loop"
//!
//!   [[component]]
//!   id = "P1"
//!   type = "pump"
//!     [[component.port]]
//!     id = "out"
//!     medium = "liquid"
//!     [[component.measurement]]
//!     role = "speed"
//!     channel = "pump.speed"
//!     unit = "rpm"
//!
//!   [[connection]]
//!   id = "L1"
//!   kind = "material"
//!   from = "P1.out"
//!   to = "FT1.in"
//!
//! Six things are kept apart, because they change for different reasons:
//!   physical topology        components, ports, material and electrical connections
//!   logical topology         containment (`parent`), signal and logical connections
//!   computational dependency what each check reads, derived from its expressions
//!   telemetry bindings       `measurement` entries: a role on a component, a channel, a unit
//!   graphical layout         not here. Positions live in the layout file, per diagram
//!   requirements             `requirement` entries, evaluated against a recording
//!
//! Physical loops are normal (a circulation loop is one) and are accepted. Only computational
//! dependencies must be free of cycles, and a check here cannot form one: it reads channels and
//! writes none.
//!
//! References are by `id`, never by display name. See docs/14-system-definition.md.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::expr::Expr;
use crate::schema::Mission;
use crate::ChannelId;

/// The system file format this build writes and reads.
pub const SYSTEM_VERSION: u32 = 1;
pub const MAX_COMPONENTS: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComponentType {
    Sensor,
    Valve,
    Pump,
    Tank,
    /// A length of line or a junction: something material passes through unchanged.
    Pipe,
    /// An electrical source: battery, supply.
    Source,
    Motor,
    /// A group of components. Other components name it as `parent`.
    Subsystem,
    Controller,
    /// Anything that turns inputs into outputs and is none of the above.
    Processor,
}

pub const COMPONENT_TYPES: [ComponentType; 10] = [
    ComponentType::Sensor,
    ComponentType::Valve,
    ComponentType::Pump,
    ComponentType::Tank,
    ComponentType::Pipe,
    ComponentType::Source,
    ComponentType::Motor,
    ComponentType::Subsystem,
    ComponentType::Controller,
    ComponentType::Processor,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Medium {
    Liquid,
    Gas,
    Electrical,
    Signal,
    Mechanical,
}

/// What a connection carries. These are different relationships, and none of them is "causes".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionKind {
    /// Fluid or gas moves between two ports of the same medium.
    Material,
    Electrical,
    /// Information: a sensor to a controller, a controller to a valve.
    Signal,
    /// A mechanical link: a motor shaft to a pump.
    Mechanical,
    /// One component depends on another in some way not listed above. Ports are optional.
    Logical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub id: String,
    pub medium: Medium,
}

/// How a value bound to a component came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ValueKind {
    #[default]
    Measured,
    Estimated,
    /// What the component was told to do. Not evidence of what it did.
    Commanded,
}

/// A telemetry binding: this channel is this component's `role`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    /// What the value is to the component: "speed", "outlet_pressure", "position".
    pub role: String,
    pub channel: String,
    /// The unit this role is expected in. Checked against the channel's unit when both are known.
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub kind: ValueKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub id: String,
    #[serde(rename = "type")]
    pub ty: ComponentType,
    #[serde(default)]
    pub name: String,
    /// Containment: the subsystem this component is part of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Where this component's definition came from: a drawing number, a datasheet, a person.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provenance: String,
    /// Numbers a model may use, by name: a pump constant, a tank volume.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, f64>,
    #[serde(default, rename = "port", skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<Port>,
    #[serde(default, rename = "measurement", skip_serializing_if = "Vec::is_empty")]
    pub measurements: Vec<Measurement>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub id: String,
    pub kind: ConnectionKind,
    /// "component.port", or just "component" for a logical connection.
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// observed minus expected, divided by its standard deviation, against a threshold.
    #[default]
    Residual,
    /// The same normalized residual, summed: finds a small persistent shift sooner.
    Cusum,
    /// The observed channel has stopped changing while the system is active.
    Frozen,
    /// The observed channel has stopped arriving.
    Missing,
}

/// A model-based check: what a channel should read, and when a difference matters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub method: Method,
    /// The component whose behaviour the model describes. Its `params` are usable as `param.<name>`.
    pub component: String,
    /// The channel under test.
    pub observed: String,
    /// Residual, cusum: the model, as an expression over channels and `param.<name>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// Only evaluate while this is true: the operating mode the model is valid in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// One standard deviation of the measurement, and of the model, in the observed channel's unit.
    #[serde(default)]
    pub sigma_measurement: f64,
    #[serde(default)]
    pub sigma_model: f64,
    /// Residual: sigmas. Cusum: summed sigmas.
    #[serde(default = "default_threshold")]
    pub threshold: f64,
    /// Cusum: the shift, in sigmas, that is ignored.
    #[serde(default = "default_slack")]
    pub slack: f64,
    /// Samples in a row that must agree before an event opens or closes.
    #[serde(default = "default_persist")]
    pub persist: u32,
    /// How far below the threshold the statistic must fall before the event closes.
    #[serde(default)]
    pub hysteresis: f64,
    /// Inputs older than this are not used, and the check is not evaluated.
    #[serde(default = "default_age")]
    pub max_input_age_s: f64,
    /// Frozen: the channel must move by more than `min_change` within `window_s`.
    /// Missing: the channel must arrive at least every `window_s`.
    #[serde(default = "default_window")]
    pub window_s: f64,
    #[serde(default)]
    pub min_change: f64,
}

fn default_threshold() -> f64 {
    4.0
}
fn default_slack() -> f64 {
    0.5
}
fn default_persist() -> u32 {
    3
}
fn default_age() -> f64 {
    1.0
}
fn default_window() -> f64 {
    2.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementKind {
    /// Every valid sample of `channel` in the window is between `min` and `max`.
    Within,
    /// After `trigger` becomes true, `channel` is within `tolerance` of `target` from
    /// `settle_s` later, for `hold_s`.
    Settles,
    /// `channel` stays within `tolerance` of `reference`.
    Tracks,
    /// `channel` has no gap longer than `max_gap_s` in the window.
    Coverage,
    /// `channel` equals `value` at some time in the window.
    StateObserved,
    /// The check named in `check` raises an event in the window.
    EventOccurs,
    /// The check named in `check` raises no event in the window.
    NoEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub id: String,
    pub text: String,
    pub kind: RequirementKind,
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default)]
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Only samples taken while this expression is true count: the operating mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Settles: the condition that starts the clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_gap_s: Option<f64>,
    /// [start, end] in seconds of vehicle time. Default: the whole recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_s: Option<[f64; 2]>,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Your own revision label for this definition. Recorded with every run.
    #[serde(default)]
    pub revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemDef {
    #[serde(default, alias = "vectra_system")]
    pub downrange_system: Option<u32>,
    pub system: Meta,
    #[serde(default, rename = "component")]
    pub components: Vec<Component>,
    #[serde(default, rename = "connection")]
    pub connections: Vec<Connection>,
    #[serde(default, rename = "check")]
    pub checks: Vec<Check>,
    #[serde(default, rename = "requirement")]
    pub requirements: Vec<Requirement>,
}

/// What kind of thing is wrong. Tests and tools match on this; people read the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The file is not valid TOML, has an unknown key, or a value of the wrong type
    /// (which includes a component type or medium that does not exist).
    Corrupt,
    UnsupportedVersion,
    DuplicateId,
    MissingReference,
    InvalidConnection,
    IncompatibleUnits,
    UnresolvedChannel,
    InvalidDependency,
    InvalidValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SystemError {
    pub kind: ErrorKind,
    pub message: String,
}

impl std::fmt::Display for SystemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn err<T>(kind: ErrorKind, message: String) -> Result<T, SystemError> {
    Err(SystemError { kind, message })
}

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl SystemDef {
    /// Parse and check everything that can be checked without a mission file.
    pub fn from_toml(text: &str) -> Result<SystemDef, SystemError> {
        if text.len() > 8 * 1024 * 1024 {
            return err(ErrorKind::Corrupt, "the system file is larger than 8 MB".into());
        }
        let def: SystemDef = toml::from_str(text).map_err(|e| SystemError {
            kind: ErrorKind::Corrupt,
            message: format!("the system file cannot be read: {e}"),
        })?;
        def.validate()?;
        Ok(def)
    }

    pub fn to_toml(&self) -> String {
        let mut out = self.clone();
        out.downrange_system = Some(SYSTEM_VERSION);
        format!(
            "# Downrange system definition. See docs/14-system-definition.md\n\n{}",
            toml::to_string_pretty(&out).unwrap_or_default()
        )
    }

    pub fn component(&self, id: &str) -> Option<&Component> {
        self.components.iter().find(|c| c.id == id)
    }

    /// "component.port" or "component" to its parts, if the component exists.
    pub fn endpoint<'a>(&'a self, end: &'a str) -> Option<(&'a Component, Option<&'a Port>)> {
        let (comp, port) = match end.split_once('.') {
            Some((c, p)) => (c, Some(p)),
            None => (end, None),
        };
        let c = self.component(comp)?;
        match port {
            None => Some((c, None)),
            Some(p) => Some((c, Some(c.ports.iter().find(|x| x.id == p)?))),
        }
    }

    pub fn validate(&self) -> Result<(), SystemError> {
        match self.downrange_system {
            Some(v) if v == 0 || v > SYSTEM_VERSION => {
                return err(
                    ErrorKind::UnsupportedVersion,
                    format!("downrange_system = {v} is not a format this build reads (it reads 1 to {SYSTEM_VERSION})"),
                )
            }
            _ => {}
        }
        if !id_ok(&self.system.id) {
            return err(ErrorKind::InvalidValue, "[system] id must be 1 to 64 letters, digits, '-' or '_'".into());
        }
        if self.components.len() > MAX_COMPONENTS || self.connections.len() > 4 * MAX_COMPONENTS {
            return err(
                ErrorKind::InvalidValue,
                format!("more than {MAX_COMPONENTS} components, or four times as many connections"),
            );
        }
        // One id space for components, connections, checks and requirements: an id means one thing.
        let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
        let all = self
            .components
            .iter()
            .map(|c| (c.id.as_str(), "component"))
            .chain(self.connections.iter().map(|c| (c.id.as_str(), "connection")))
            .chain(self.checks.iter().map(|c| (c.id.as_str(), "check")))
            .chain(self.requirements.iter().map(|c| (c.id.as_str(), "requirement")));
        for (id, what) in all {
            if !id_ok(id) {
                return err(
                    ErrorKind::InvalidValue,
                    format!("{what} id '{id}' must be 1 to 64 letters, digits, '-' or '_'"),
                );
            }
            if let Some(first) = seen.insert(id, what) {
                return err(ErrorKind::DuplicateId, format!("id '{id}' is used twice: by a {first} and by a {what}"));
            }
        }
        for c in &self.components {
            let mut ports = BTreeSet::new();
            for p in &c.ports {
                if !id_ok(&p.id) || !ports.insert(p.id.as_str()) {
                    return err(
                        ErrorKind::DuplicateId,
                        format!("component '{}': port id '{}' is empty, malformed or used twice", c.id, p.id),
                    );
                }
            }
            let mut roles = BTreeSet::new();
            for m in &c.measurements {
                if m.role.trim().is_empty() || !roles.insert(m.role.as_str()) {
                    return err(
                        ErrorKind::DuplicateId,
                        format!("component '{}': measurement role '{}' is empty or used twice", c.id, m.role),
                    );
                }
            }
            if let Some((k, v)) = c.params.iter().find(|(_, v)| !v.is_finite()) {
                return err(ErrorKind::InvalidValue, format!("component '{}': param {k} = {v} is not a number", c.id));
            }
            if let Some(parent) = &c.parent {
                match self.component(parent) {
                    None => {
                        return err(
                            ErrorKind::MissingReference,
                            format!("component '{}': parent '{parent}' does not exist", c.id),
                        )
                    }
                    Some(p) if p.ty != ComponentType::Subsystem => {
                        return err(
                            ErrorKind::InvalidConnection,
                            format!("component '{}': parent '{parent}' is a {:?}, not a subsystem", c.id, p.ty).to_lowercase(),
                        )
                    }
                    _ => {}
                }
            }
        }
        // Containment must be a tree. Follow each parent chain; a chain longer than the number of
        // components has come back on itself.
        for c in &self.components {
            let (mut at, mut steps) = (c, 0);
            while let Some(p) = at.parent.as_deref().and_then(|p| self.component(p)) {
                steps += 1;
                if steps > self.components.len() {
                    return err(
                        ErrorKind::InvalidConnection,
                        format!("component '{}' is inside itself: the parent chain is a loop", c.id),
                    );
                }
                at = p;
            }
        }
        for k in &self.connections {
            let mut media = Vec::new();
            for end in [&k.from, &k.to] {
                let Some((comp, port)) = self.endpoint(end) else {
                    return err(
                        ErrorKind::MissingReference,
                        format!("connection '{}': '{end}' does not name a component and one of its ports", k.id),
                    );
                };
                match (port, k.kind) {
                    (None, ConnectionKind::Logical) => {}
                    (None, _) => {
                        return err(
                            ErrorKind::InvalidConnection,
                            format!("connection '{}': a {:?} connection joins ports. Write '{}.<port>'", k.id, k.kind, comp.id).to_lowercase(),
                        )
                    }
                    (Some(p), _) => media.push(p.medium),
                }
            }
            if k.from == k.to {
                return err(
                    ErrorKind::InvalidConnection,
                    format!("connection '{}' joins '{}' to itself", k.id, k.from),
                );
            }
            let fits = |m: Medium| match k.kind {
                ConnectionKind::Material => matches!(m, Medium::Liquid | Medium::Gas),
                ConnectionKind::Electrical => m == Medium::Electrical,
                ConnectionKind::Signal => m == Medium::Signal,
                ConnectionKind::Mechanical => m == Medium::Mechanical,
                ConnectionKind::Logical => true,
            };
            if media.iter().any(|m| !fits(*m)) || (k.kind == ConnectionKind::Material && media.windows(2).any(|w| w[0] != w[1])) {
                return err(
                    ErrorKind::InvalidConnection,
                    format!(
                        "connection '{}': a {:?} connection cannot join a {:?} port to a {:?} port",
                        k.id,
                        k.kind,
                        media[0],
                        media[media.len() - 1]
                    )
                    .to_lowercase(),
                );
            }
        }
        for c in &self.checks {
            if self.component(&c.component).is_none() {
                return err(
                    ErrorKind::MissingReference,
                    format!("check '{}': component '{}' does not exist", c.id, c.component),
                );
            }
            let needs_model = matches!(c.method, Method::Residual | Method::Cusum);
            if needs_model != c.expected.is_some() {
                return err(
                    ErrorKind::InvalidValue,
                    format!("check '{}': a residual or cusum check needs `expected`, and only those take one", c.id),
                );
            }
            let sigma = (c.sigma_measurement.powi(2) + c.sigma_model.powi(2)).sqrt();
            let numbers = [
                c.sigma_measurement,
                c.sigma_model,
                c.threshold,
                c.slack,
                c.hysteresis,
                c.max_input_age_s,
                c.window_s,
                c.min_change,
            ];
            if numbers.iter().any(|v| !v.is_finite() || *v < 0.0)
                || c.threshold <= 0.0
                || c.persist == 0
                || c.persist > 100_000
                || c.hysteresis >= c.threshold
                || (needs_model && sigma <= 0.0)
                || (!needs_model && c.window_s <= 0.0)
            {
                return err(
                    ErrorKind::InvalidValue,
                    format!(
                        "check '{}': numbers must be finite and not negative, threshold above hysteresis, persist at least 1, and a residual needs sigma_measurement or sigma_model above zero",
                        c.id
                    ),
                );
            }
        }
        for r in &self.requirements {
            if let Some(c) = &r.component {
                if self.component(c).is_none() {
                    return err(
                        ErrorKind::MissingReference,
                        format!("requirement '{}': component '{c}' does not exist", r.id),
                    );
                }
            }
            let has = |o: &Option<f64>| o.is_some_and(f64::is_finite);
            let ok = match r.kind {
                RequirementKind::Within => r.channel.is_some() && (has(&r.min) || has(&r.max)),
                RequirementKind::Settles => r.channel.is_some() && r.trigger.is_some() && has(&r.target) && has(&r.tolerance) && has(&r.settle_s),
                RequirementKind::Tracks => r.channel.is_some() && r.reference.is_some() && has(&r.tolerance),
                RequirementKind::Coverage => r.channel.is_some() && has(&r.max_gap_s),
                RequirementKind::StateObserved => r.channel.is_some() && has(&r.value),
                RequirementKind::EventOccurs | RequirementKind::NoEvent => r.check.is_some(),
            };
            if !ok {
                return err(
                    ErrorKind::InvalidValue,
                    format!(
                        "requirement '{}': a {:?} requirement is missing a key it needs (docs/14-system-definition.md)",
                        r.id, r.kind
                    ),
                );
            }
            if let Some(c) = &r.check {
                if !self.checks.iter().any(|k| &k.id == c) {
                    return err(ErrorKind::MissingReference, format!("requirement '{}': check '{c}' does not exist", r.id));
                }
            }
            if r.window_s.is_some_and(|w| !(w[0].is_finite() && w[1].is_finite() && w[1] > w[0])) {
                return err(
                    ErrorKind::InvalidValue,
                    format!("requirement '{}': window_s must be [start, end] with end after start", r.id),
                );
            }
        }
        Ok(())
    }
}

/// An expression with the channels it reads resolved against a mission.
#[derive(Debug, Clone)]
pub struct BoundExpr {
    pub expr: Expr,
    /// For each variable of `expr`: a channel, or a constant (a component parameter).
    pub inputs: Vec<Input>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    Channel(ChannelId),
    Constant(f64),
}

impl BoundExpr {
    pub fn channels(&self) -> impl Iterator<Item = ChannelId> + '_ {
        self.inputs.iter().filter_map(|i| match i {
            Input::Channel(c) => Some(*c),
            Input::Constant(_) => None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct BoundCheck {
    pub def: Check,
    pub observed: ChannelId,
    pub expected: Option<BoundExpr>,
    pub when: Option<BoundExpr>,
    /// Components this check says something about: its own, plus whichever own the channels it reads.
    pub components: Vec<String>,
}

/// A system definition resolved against a mission: every channel found, every unit compared.
#[derive(Debug, Clone)]
pub struct Bound {
    pub def: SystemDef,
    /// The text the definition was read from, kept so a recording can carry it.
    pub source: String,
    pub checks: Vec<BoundCheck>,
    /// Things worth telling the operator that are not errors: a unit that could not be checked.
    pub warnings: Vec<String>,
}

/// Compile an expression that may read channels and `param.<name>` of one component.
pub fn bind_expr(text: &str, mission: &Mission, params: &BTreeMap<String, f64>) -> Result<BoundExpr, String> {
    let known = |n: &str| mission.channel_by_name(n).is_some() || n.strip_prefix("param.").is_some_and(|p| params.contains_key(p));
    let expr = Expr::parse(text, known).map_err(|e| e.0)?;
    if expr.stateful() {
        return Err(
            "functions with memory (rate, integral, ema ...) are not allowed here. Put them in a derived channel in the mission file and read that"
                .into(),
        );
    }
    let inputs = expr
        .vars
        .iter()
        .map(|v| match v.strip_prefix("param.").and_then(|p| params.get(p)) {
            Some(c) => Input::Constant(*c),
            None => Input::Channel(mission.channel_by_name(v).expect("checked by `known`")),
        })
        .collect();
    Ok(BoundExpr { expr, inputs })
}

impl Bound {
    /// The components that have `channel` bound as a measurement.
    pub fn owners(def: &SystemDef, channel: &str) -> Vec<String> {
        def.components
            .iter()
            .filter(|c| c.measurements.iter().any(|m| m.channel == channel))
            .map(|c| c.id.clone())
            .collect()
    }

    pub fn new(text: &str, mission: &Mission) -> Result<Bound, SystemError> {
        let def = SystemDef::from_toml(text)?;
        let mut warnings = Vec::new();
        for c in &def.components {
            for m in &c.measurements {
                let Some(ch) = mission.channel_by_name(&m.channel) else {
                    return err(
                        ErrorKind::UnresolvedChannel,
                        format!(
                            "component '{}', measurement '{}': '{}' is not a channel in mission '{}'",
                            c.id, m.role, m.channel, mission.name
                        ),
                    );
                };
                let have = &mission.channels[ch.0 as usize].unit;
                if m.unit.is_empty() {
                    continue;
                }
                match crate::units::compatible(&m.unit, have) {
                    Some(true) => {}
                    Some(false) => {
                        return err(
                            ErrorKind::IncompatibleUnits,
                            format!(
                                "component '{}', measurement '{}': expected {} ({}), but channel '{}' is in {} ({})",
                                c.id,
                                m.role,
                                m.unit,
                                crate::units::dimension(&m.unit).unwrap_or("?"),
                                m.channel,
                                have,
                                crate::units::dimension(have).unwrap_or("?")
                            ),
                        )
                    }
                    None => warnings.push(format!(
                        "component '{}', measurement '{}': units '{}' and '{}' could not be compared. Not checked",
                        c.id, m.role, m.unit, have
                    )),
                }
            }
        }
        let mut checks = Vec::new();
        for c in &def.checks {
            let comp = def.component(&c.component).expect("validated");
            let Some(observed) = mission.channel_by_name(&c.observed) else {
                return err(
                    ErrorKind::UnresolvedChannel,
                    format!(
                        "check '{}': observed = '{}' is not a channel in mission '{}'",
                        c.id, c.observed, mission.name
                    ),
                );
            };
            let compile = |what: &str, text: &Option<String>| -> Result<Option<BoundExpr>, SystemError> {
                text.as_ref()
                    .map(|t| {
                        bind_expr(t, mission, &comp.params).map_err(|e| SystemError {
                            kind: ErrorKind::InvalidDependency,
                            message: format!(
                                "check '{}': {what} = \"{t}\": {e}. It may read channels of the mission and param.<name> of component '{}'",
                                c.id, comp.id
                            ),
                        })
                    })
                    .transpose()
            };
            let expected = compile("expected", &c.expected)?;
            let when = compile("when", &c.when)?;
            // A model that reads the channel it is testing proves nothing.
            if expected.as_ref().is_some_and(|e| e.channels().any(|ch| ch == observed)) {
                return err(
                    ErrorKind::InvalidDependency,
                    format!("check '{}': the model reads '{}', the channel it is meant to test", c.id, c.observed),
                );
            }
            let mut components = vec![comp.id.clone()];
            let names = expected
                .iter()
                .chain(when.iter())
                .flat_map(|e| e.expr.vars.iter())
                .chain(std::iter::once(&c.observed));
            for name in names {
                for owner in Bound::owners(&def, name) {
                    if !components.contains(&owner) {
                        components.push(owner);
                    }
                }
            }
            checks.push(BoundCheck {
                def: c.clone(),
                observed,
                expected,
                when,
                components,
            });
        }
        for r in &def.requirements {
            for name in [&r.channel, &r.reference].into_iter().flatten() {
                if mission.channel_by_name(name).is_none() {
                    return err(
                        ErrorKind::UnresolvedChannel,
                        format!("requirement '{}': '{name}' is not a channel in mission '{}'", r.id, mission.name),
                    );
                }
            }
            for (what, text) in [("when", &r.when), ("trigger", &r.trigger)] {
                if let Some(t) = text {
                    bind_expr(t, mission, &BTreeMap::new()).map_err(|e| SystemError {
                        kind: ErrorKind::InvalidDependency,
                        message: format!("requirement '{}': {what} = \"{t}\": {e}", r.id),
                    })?;
                }
            }
            if let (Some(ch), false) = (&r.channel, r.unit.is_empty()) {
                let have = &mission.channels[mission.channel_by_name(ch).expect("checked").0 as usize].unit;
                if crate::units::compatible(&r.unit, have) == Some(false) {
                    return err(
                        ErrorKind::IncompatibleUnits,
                        format!("requirement '{}': written in {}, but channel '{ch}' is in {have}", r.id, r.unit),
                    );
                }
            }
        }
        Ok(Bound {
            def,
            source: text.to_string(),
            checks,
            warnings,
        })
    }

    /// Every channel a check reads. The daemon hands samples of these to the monitor.
    pub fn watched(&self) -> BTreeSet<ChannelId> {
        let mut out = BTreeSet::new();
        for c in &self.checks {
            out.insert(c.observed);
            for e in c.expected.iter().chain(c.when.iter()) {
                out.extend(e.channels());
            }
        }
        out
    }
}

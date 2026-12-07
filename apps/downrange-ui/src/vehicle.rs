//! A vehicle built from parts for the 3-D attitude view: where each part sits, its outline,
//! and how its channel moves it or lights it. Pure geometry, so it's tested without a window.
//!
//! Three frames. A part's own frame is where its shape is built, around its base or centre.
//! `at` puts it in the vehicle's frame, after its motion, then `roll` turns it about the long
//! axis (z). The vehicle's frame is in the units of the body: the built-in rocket's, a model
//! file's own, or anything with no body. `Fit` scales that to the view, where the vehicle is
//! about 2 across, and the attitude quaternion turns it from there.

use crate::geo::{self, V3};
use crate::layout::{Motion, Part};
use crate::mesh::Mesh;

/// When a part counts as on.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    Cmp(Op, f64),
    /// The channel's state has this name, letter case aside.
    State(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
    Ne,
}

impl Rule {
    /// "> 0.5", ">= 1", "< 0", "<= 2", "== 3", "!= 0", a bare number (equal to it), or a state
    /// name such as "DEPLOYED".
    pub fn parse(s: &str) -> Result<Rule, String> {
        let t = s.trim();
        if t.is_empty() {
            return Err("give a rule such as \"> 0.5\" or a state name".into());
        }
        for (sym, op) in [
            (">=", Op::Ge),
            ("<=", Op::Le),
            ("==", Op::Eq),
            ("!=", Op::Ne),
            (">", Op::Gt),
            ("<", Op::Lt),
            ("=", Op::Eq),
        ] {
            if let Some(rest) = t.strip_prefix(sym) {
                let v: f64 = rest.trim().parse().map_err(|_| format!("'{}' after {sym} isn't a number", rest.trim()))?;
                if !v.is_finite() {
                    return Err(format!("'{}' isn't a number", rest.trim()));
                }
                return Ok(Rule::Cmp(op, v));
            }
        }
        if let Ok(v) = t.parse::<f64>() {
            return Ok(Rule::Cmp(Op::Eq, v));
        }
        Ok(Rule::State(t.to_string()))
    }

    pub fn on(&self, v: f64, state: Option<&str>) -> bool {
        match self {
            Rule::State(name) => state.is_some_and(|s| s.eq_ignore_ascii_case(name)),
            Rule::Cmp(op, x) => {
                let eq = (v - x).abs() <= 1e-9 * x.abs().max(1.0);
                match op {
                    Op::Gt => v > *x,
                    Op::Ge => v >= *x || eq,
                    Op::Lt => v < *x,
                    Op::Le => v <= *x || eq,
                    Op::Eq => eq,
                    Op::Ne => !eq,
                }
            }
        }
    }
}

/// A channel's reading for one copy of a part.
#[derive(Debug, Clone, Default)]
pub struct Reading {
    pub value: f64,
    /// Its state name, when the channel has states.
    pub state: Option<String>,
    pub unit: String,
}

/// One copy of one part, ready to draw.
#[derive(Debug, Clone)]
pub struct Placed {
    pub part: usize,
    pub copy: usize,
    /// Line strips in the vehicle's frame.
    pub strips: Vec<Vec<V3>>,
    pub visible: bool,
    /// Whether its `active` rule holds. None: it has no rule, or no reading yet.
    pub on: Option<bool>,
    /// The channel's reading, when it has a channel and a sample.
    pub reading: Option<Reading>,
    /// Degrees turned or distance slid, as drawn.
    pub amount: Option<f64>,
}

/// The vehicle's frame to the view's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub centre: V3,
    pub half: f64,
}

impl Fit {
    pub const SAME: Fit = Fit { centre: [0.0; 3], half: 1.0 };

    pub fn apply(&self, p: V3) -> V3 {
        geo::scale(geo::sub(p, self.centre), 1.0 / self.half)
    }

    /// The model file's own frame, so parts in the file's units sit where they were drawn.
    pub fn of_mesh(m: &Mesh) -> Fit {
        if m.half > 0.0 && m.half.is_finite() {
            Fit {
                centre: m.centre,
                half: m.half,
            }
        } else {
            Fit::SAME
        }
    }

    /// Around the parts at rest, when they are the whole vehicle. The view doesn't jump as
    /// they move, since it's measured with nothing moved. Parts that only show while active,
    /// a parachute say, are left out: most of the time they aren't there.
    pub fn of_parts<'m>(parts: &[Part], mesh_of: &dyn Fn(&str) -> Option<&'m Mesh>) -> Fit {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for (k, part) in parts.iter().enumerate().filter(|(_, p)| p.motion != Motion::Show) {
            for copy in 0..part.copies.max(1) as usize {
                for p in place(k, part, copy, None, mesh_of, true).strips.iter().flatten() {
                    for c in 0..3 {
                        lo[c] = lo[c].min(p[c]);
                        hi[c] = hi[c].max(p[c]);
                    }
                }
            }
        }
        let half = (0..3).map(|c| (hi[c] - lo[c]) / 2.0).fold(0.0, f64::max);
        if half.is_nan() || half <= 0.0 || !half.is_finite() {
            return Fit::SAME;
        }
        Fit {
            centre: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0],
            half,
        }
    }
}

/// Points round an arc of `arc` degrees centred on +x, radius `r`, at height `z`.
fn arc_points(r: f64, z: f64, arc: f64) -> Vec<V3> {
    let n = ((32.0 * arc / 360.0).ceil() as usize).max(4);
    let a0 = -arc.to_radians() / 2.0;
    (0..=n)
        .map(|k| {
            let a = a0 + arc.to_radians() * k as f64 / n as f64;
            [r * a.cos(), r * a.sin(), z]
        })
        .collect()
}

/// Angles along an arc where its long edges are drawn: 8 round a whole one, the two ends and
/// a few between on part of one.
fn edge_angles(arc: f64) -> Vec<f64> {
    if arc >= 360.0 {
        (0..8).map(|k| k as f64 * 45.0).collect()
    } else {
        let n = ((arc / 45.0).ceil() as usize).max(1);
        (0..=n).map(|k| -arc / 2.0 + arc * k as f64 / n as f64).collect()
    }
}

/// The outline of a built-in shape in its own frame.
pub fn shape_strips(shape: &str, size: [f64; 3], arc: f64) -> Vec<Vec<V3>> {
    let [sx, sy, sz] = size;
    match shape {
        "cylinder" | "cone" => {
            let r = sx / 2.0;
            let mut out = vec![arc_points(r, 0.0, arc)];
            let tip = [0.0, 0.0, sz];
            if shape == "cylinder" {
                out.push(arc_points(r, sz, arc));
            }
            for a in edge_angles(arc) {
                let (c, s) = (a.to_radians().cos(), a.to_radians().sin());
                let base = [r * c, r * s, 0.0];
                out.push(vec![base, if shape == "cylinder" { [r * c, r * s, sz] } else { tip }]);
            }
            out
        }
        "ring" => vec![arc_points(sx / 2.0, 0.0, arc)],
        // Root on the z axis from 0 (aft) to the chord, swept tip a quarter of the way up.
        "fin" => {
            let outline = |y: f64| vec![[0.0, y, 0.0], [0.0, y, sz], [sx, y, 0.4 * sz], [sx, y, 0.0], [0.0, y, 0.0]];
            if sy > 0.0 {
                let (a, b) = (outline(-sy / 2.0), outline(sy / 2.0));
                let mut out = vec![a.clone(), b.clone()];
                out.extend((0..4).map(|k| vec![a[k], b[k]]));
                out
            } else {
                vec![outline(0.0)]
            }
        }
        // Across x at its base, facing out along +x, from z = 0 up.
        "plate" => {
            let rect = |x: f64| {
                vec![
                    [x, -sy / 2.0, 0.0],
                    [x, sy / 2.0, 0.0],
                    [x, sy / 2.0, sz],
                    [x, -sy / 2.0, sz],
                    [x, -sy / 2.0, 0.0],
                ]
            };
            if sx > 0.0 {
                let (a, b) = (rect(0.0), rect(sx));
                let mut out = vec![a.clone(), b.clone()];
                out.extend((0..4).map(|k| vec![a[k], b[k]]));
                out
            } else {
                vec![rect(0.0)]
            }
        }
        // A box, centred.
        _ => {
            let (x, y, z) = (sx / 2.0, sy / 2.0, sz / 2.0);
            let face = |z: f64| vec![[-x, -y, z], [x, -y, z], [x, y, z], [-x, y, z], [-x, -y, z]];
            let mut out = vec![face(-z), face(z)];
            for (a, b) in [(-x, -y), (x, -y), (x, y), (-x, y)] {
                out.push(vec![[a, b, -z], [a, b, z]]);
            }
            out
        }
    }
}

/// Rotate `v` by `deg` about the unit axis `k` (Rodrigues).
fn turn(v: V3, k: V3, deg: f64) -> V3 {
    let (s, c) = deg.to_radians().sin_cos();
    let kxv = [k[1] * v[2] - k[2] * v[1], k[2] * v[0] - k[0] * v[2], k[0] * v[1] - k[1] * v[0]];
    let kv = geo::dot(k, v);
    [
        v[0] * c + kxv[0] * s + k[0] * kv * (1.0 - c),
        v[1] * c + kxv[1] * s + k[1] * kv * (1.0 - c),
        v[2] * c + kxv[2] * s + k[2] * kv * (1.0 - c),
    ]
}

/// How far a reading moves a part: through `input` to `output` if given, to an end of
/// `output` by `active` if there's no `input`, otherwise the value itself (radians become
/// degrees for a turn).
pub fn amount(part: &Part, r: &Reading, on: Option<bool>) -> f64 {
    match (part.input, part.output, on) {
        (Some(i), Some(o), _) => {
            let t = ((r.value - i[0]) / (i[1] - i[0])).clamp(0.0, 1.0);
            o[0] + (o[1] - o[0]) * t
        }
        (None, Some(o), Some(on)) => {
            if on {
                o[1]
            } else {
                o[0]
            }
        }
        _ if part.motion == Motion::Turn && r.unit == "rad" => r.value.to_degrees(),
        _ => r.value,
    }
}

/// Copy `copy` of `part`, as the reading says. `rest` draws it unmoved and shown, for sizing.
pub fn place<'m>(index: usize, part: &Part, copy: usize, reading: Option<Reading>, mesh_of: &dyn Fn(&str) -> Option<&'m Mesh>, rest: bool) -> Placed {
    let rule = part.active.as_deref().and_then(|a| Rule::parse(a).ok());
    let on = match (&rule, &reading) {
        (Some(rule), Some(r)) => Some(rule.on(r.value, r.state.as_deref())),
        _ => None,
    };
    let local: Vec<Vec<V3>> = if part.is_file() {
        // The model's edges back in the file's own units.
        match mesh_of(&part.shape) {
            Some(m) => m
                .edges
                .iter()
                .map(|e| e.iter().map(|p| geo::add(geo::scale(*p, m.half), m.centre)).collect())
                .collect(),
            None => Vec::new(),
        }
    } else {
        shape_strips(&part.shape, part.size, part.arc.unwrap_or(360.0))
    };
    let amount = if rest { None } else { reading.as_ref().map(|r| amount(part, r, on)) };
    let axis = part.axis.unwrap_or([1.0, 0.0, 0.0]);
    let axis = geo::scale(axis, 1.0 / geo::norm(axis).max(1e-12));
    let pivot = part.pivot.unwrap_or(part.at);
    let roll = part.roll + 360.0 * copy as f64 / part.copies.max(1) as f64;
    let strips = local
        .into_iter()
        .map(|s| {
            s.into_iter()
                .map(|g| {
                    let mut p = geo::add(part.at, g);
                    match (part.motion, amount) {
                        (Motion::Turn, Some(deg)) => p = geo::add(pivot, turn(geo::sub(p, pivot), axis, deg)),
                        (Motion::Slide, Some(d)) => p = geo::add(p, geo::scale(axis, d)),
                        _ => {}
                    }
                    turn(p, [0.0, 0.0, 1.0], roll)
                })
                .collect()
        })
        .collect();
    let visible = rest
        || match part.motion {
            Motion::Show => on == Some(true),
            Motion::Hide => on != Some(true),
            _ => true,
        };
    Placed {
        part: index,
        copy,
        strips,
        visible,
        on,
        reading,
        amount: amount.filter(|_| matches!(part.motion, Motion::Turn | Motion::Slide)),
    }
}

/// Every copy of every part. `read` gives a channel's reading, or None when it has no sample.
pub fn place_all<'m>(parts: &[Part], read: &dyn Fn(&str) -> Option<Reading>, mesh_of: &dyn Fn(&str) -> Option<&'m Mesh>) -> Vec<Placed> {
    let mut out = Vec::new();
    for (k, part) in parts.iter().enumerate() {
        for copy in 0..part.copies.max(1) as usize {
            let reading = part.channel_of(copy).and_then(read);
            out.push(place(k, part, copy, reading, mesh_of, false));
        }
    }
    out
}

/// An arrow's length in the view for a vector of size `mag`, with `full` drawn 1.2 long.
/// Longer than `full` is held at 1.6, and says so.
pub fn arrow_length(mag: f64, full: f64) -> (f64, bool) {
    if full.is_nan() || full <= 0.0 || !mag.is_finite() {
        return (0.0, false);
    }
    let l = 1.2 * mag / full;
    if l > 1.6 {
        (1.6, true)
    } else {
        (l, false)
    }
}

/// Ready-made parts for the editor's Add menu, on the built-in rocket (radius 0.14, from
/// z = -0.9 to the nose at 1.0). Each is a starting point: set its channel and numbers after.
pub fn presets() -> Vec<(&'static str, Part)> {
    let mut fins = Part::new("fin");
    fins.name = "Fins".into();
    fins.at = [0.14, 0.0, -0.9];
    fins.size = [0.3, 0.0, 0.32];
    fins.copies = 4;
    fins.motion = Motion::Turn;
    fins.pivot = Some([0.14, 0.0, -0.74]);
    fins.input = Some([1000.0, 2000.0]);
    fins.output = Some([-20.0, 20.0]);

    let mut canards = fins.clone();
    canards.name = "Canards".into();
    canards.at = [0.14, 0.0, 0.3];
    canards.size = [0.14, 0.0, 0.12];
    canards.pivot = Some([0.14, 0.0, 0.36]);
    canards.roll = 45.0;

    let mut brakes = Part::new("plate");
    brakes.name = "Airbrakes".into();
    brakes.at = [0.12, 0.0, -0.35];
    brakes.size = [0.0, 0.1, 0.16];
    brakes.copies = 4;
    brakes.roll = 45.0;
    brakes.motion = Motion::Slide;
    brakes.input = Some([0.0, 100.0]);
    brakes.output = Some([0.0, 0.12]);
    brakes.active = Some("> 5".into());

    let mut fairing = Part::new("cone");
    fairing.name = "Fairing".into();
    fairing.at = [0.0, 0.0, 0.55];
    fairing.size = [0.29, 0.0, 0.45];
    fairing.arc = Some(180.0);
    fairing.copies = 2;
    fairing.motion = Motion::Slide;
    fairing.output = Some([0.0, 0.4]);
    fairing.active = Some("DEPLOYED".into());

    let mut chute = Part::new("cone");
    chute.name = "Parachute".into();
    chute.at = [0.0, 0.0, 1.35];
    chute.size = [1.0, 0.0, 0.3];
    chute.motion = Motion::Show;
    chute.active = Some("> 0".into());

    let mut camera = Part::new("box");
    camera.name = "Camera".into();
    camera.at = [0.17, 0.0, 0.1];
    camera.size = [0.06, 0.05, 0.08];
    camera.active = Some("> 0".into());

    let mut servo = Part::new("plate");
    servo.name = "Servo horn".into();
    servo.at = [0.0, 0.0, 0.0];
    servo.size = [0.0, 0.03, 0.12];
    servo.motion = Motion::Turn;
    servo.pivot = Some([0.0, 0.0, 0.0]);
    servo.input = Some([1000.0, 2000.0]);
    servo.output = Some([-60.0, 60.0]);

    let file = Part::new("parts/part.stl");
    vec![
        ("Movable fins (4)", fins),
        ("Canards (4)", canards),
        ("Airbrakes (4)", brakes),
        ("Fairing halves (2)", fairing),
        ("Parachute", chute),
        ("Camera", camera),
        ("Servo horn", servo),
        ("Box", Part::new("box")),
        ("Your own model file", file),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(v: f64) -> Option<Reading> {
        Some(Reading {
            value: v,
            state: None,
            unit: String::new(),
        })
    }
    fn no_mesh(_: &str) -> Option<&'static Mesh> {
        None
    }
    fn near(a: V3, b: V3) -> bool {
        (0..3).all(|c| (a[c] - b[c]).abs() < 1e-9)
    }

    #[test]
    fn rules_read_as_written() {
        let on = |r: &str, v: f64| Rule::parse(r).unwrap().on(v, None);
        assert!(on("> 0.5", 0.6) && !on("> 0.5", 0.5));
        assert!(on(">= 1", 1.0) && on("<= 1", 1.0) && on("< 0", -1.0));
        assert!(on("== 3", 3.0) && on("3", 3.0) && on("= 3", 3.0) && !on("!= 3", 3.0) && on("!= 0", 0.1));
        let st = Rule::parse("DEPLOYED").unwrap();
        assert!(st.on(2.0, Some("deployed")) && !st.on(2.0, Some("ARMED")) && !st.on(2.0, None));
        assert!(Rule::parse("> fast").is_err() && Rule::parse("  ").is_err());
    }

    #[test]
    fn a_servo_maps_microseconds_to_degrees_and_holds_at_the_ends() {
        let mut p = Part::new("fin");
        p.motion = Motion::Turn;
        p.input = Some([1000.0, 2000.0]);
        p.output = Some([-20.0, 20.0]);
        let r = |v: f64| Reading {
            value: v,
            state: None,
            unit: "us".into(),
        };
        assert_eq!(amount(&p, &r(1500.0), None), 0.0);
        assert_eq!(amount(&p, &r(1750.0), None), 10.0);
        assert_eq!(amount(&p, &r(2600.0), None), 20.0);
        // Without a map, radians become degrees for a turn.
        p.input = None;
        p.output = None;
        let rad = Reading {
            value: std::f64::consts::FRAC_PI_2,
            state: None,
            unit: "rad".into(),
        };
        assert!((amount(&p, &rad, None) - 90.0).abs() < 1e-9);
        // A rule and an output: where it rests and where it goes.
        p.output = Some([0.0, 0.4]);
        assert_eq!((amount(&p, &r(1.0), Some(true)), amount(&p, &r(0.0), Some(false))), (0.4, 0.0));
    }

    #[test]
    fn four_fins_go_round_the_axis_and_each_turns_on_its_own_channel() {
        let mut p = Part::new("fin");
        p.at = [0.14, 0.0, -0.9];
        p.size = [0.3, 0.0, 0.32];
        p.copies = 4;
        p.motion = Motion::Turn;
        p.pivot = Some([0.14, 0.0, -0.74]);
        p.channels = vec!["s1".into(), "s2".into(), "s3".into(), "s4".into()];
        let at_rest = place_all(std::slice::from_ref(&p), &|_| read(0.0), &no_mesh);
        assert_eq!(at_rest.len(), 4);
        // The second fin's root trailing corner is a quarter turn round, on +y.
        assert!(near(at_rest[1].strips[0][0], [0.0, 0.14, -0.9]), "{:?}", at_rest[1].strips[0][0]);
        // Fin 1 turned 90 degrees about its span (x): its root chord now lies along y, and
        // the pivot stays put. The others don't move.
        let turned = place_all(std::slice::from_ref(&p), &|c| read(if c == "s1" { 90.0 } else { 0.0 }), &no_mesh);
        let root = &turned[0].strips[0];
        assert!(near(root[0], [0.14, 0.16, -0.74]) && near(root[1], [0.14, -0.16, -0.74]), "{root:?}");
        assert_eq!(turned[0].amount, Some(90.0));
        assert_eq!(turned[2].strips, at_rest[2].strips);
    }

    #[test]
    fn airbrakes_slide_out_and_light_up_when_open() {
        let mut p = Part::new("plate");
        p.at = [0.12, 0.0, -0.35];
        p.size = [0.0, 0.1, 0.16];
        p.motion = Motion::Slide;
        p.channel = Some("brake".into());
        p.input = Some([0.0, 100.0]);
        p.output = Some([0.0, 0.12]);
        p.active = Some("> 5".into());
        let shut = &place_all(std::slice::from_ref(&p), &|_| read(0.0), &no_mesh)[0];
        let open = &place_all(std::slice::from_ref(&p), &|_| read(50.0), &no_mesh)[0];
        assert_eq!((shut.on, open.on), (Some(false), Some(true)));
        assert!((open.strips[0][0][0] - shut.strips[0][0][0] - 0.06).abs() < 1e-9);
        // No sample yet: drawn at rest, not lit.
        let none = &place_all(std::slice::from_ref(&p), &|_| None, &no_mesh)[0];
        assert_eq!((none.on, none.amount), (None, None));
        assert_eq!(none.strips, shut.strips);
    }

    #[test]
    fn fairing_halves_part_when_the_state_says_so_and_a_chute_shows() {
        let mut f = Part::new("cone");
        f.at = [0.0, 0.0, 0.55];
        f.size = [0.29, 0.0, 0.45];
        f.arc = Some(180.0);
        f.copies = 2;
        f.motion = Motion::Slide;
        f.channel = Some("state".into());
        f.output = Some([0.0, 0.4]);
        f.active = Some("DEPLOYED".into());
        let st = |s: &str| {
            Some(Reading {
                value: 3.0,
                state: Some(s.into()),
                unit: String::new(),
            })
        };
        let flying = place_all(std::slice::from_ref(&f), &|_| st("COAST"), &no_mesh);
        let gone = place_all(std::slice::from_ref(&f), &|_| st("DEPLOYED"), &no_mesh);
        // Half 1 faces +x and moves out along +x; half 2 faces -x and moves along -x.
        let dx = |a: &Placed, b: &Placed| b.strips[0][0][0] - a.strips[0][0][0];
        assert!((dx(&flying[0], &gone[0]) - 0.4).abs() < 1e-9 && (dx(&flying[1], &gone[1]) + 0.4).abs() < 1e-9);
        let mut chute = Part::new("cone");
        chute.motion = Motion::Show;
        chute.channel = Some("main".into());
        chute.active = Some("> 0".into());
        assert!(!place_all(std::slice::from_ref(&chute), &|_| read(0.0), &no_mesh)[0].visible);
        assert!(place_all(std::slice::from_ref(&chute), &|_| read(1.0), &no_mesh)[0].visible);
        assert!(!place_all(std::slice::from_ref(&chute), &|_| None, &no_mesh)[0].visible);
        chute.motion = Motion::Hide;
        assert!(!place_all(std::slice::from_ref(&chute), &|_| read(1.0), &no_mesh)[0].visible);
    }

    #[test]
    fn parts_alone_are_fitted_to_the_view_at_rest() {
        // A 1000 mm body tube and nose, in millimetres.
        let mut tube = Part::new("cylinder");
        tube.size = [100.0, 0.0, 1000.0];
        let mut nose = Part::new("cone");
        nose.at = [0.0, 0.0, 1000.0];
        nose.size = [100.0, 0.0, 300.0];
        let mut chute = Part::new("cone");
        chute.at = [0.0, 0.0, 5000.0];
        chute.motion = Motion::Show;
        let fit = Fit::of_parts(&[tube, nose, chute], &no_mesh);
        assert!((fit.half - 650.0).abs() < 1e-9 && near(fit.centre, [0.0, 0.0, 650.0]), "{fit:?}");
        assert!(near(fit.apply([0.0, 0.0, 1300.0]), [0.0, 0.0, 1.0]));
    }

    #[test]
    fn a_model_file_part_sits_in_the_file_units() {
        // The mesh code centres and scales a model; the part is drawn back in its own units.
        let verts = [[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [0.0, 20.0, 0.0], [0.0, 0.0, 20.0]];
        let faces = [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];
        let m = crate::mesh::build(&verts, &faces, 25.0).unwrap();
        assert!((m.half - 10.0).abs() < 1e-9 && near(m.centre, [10.0, 10.0, 10.0]));
        let mut p = Part::new("brake.stl");
        p.at = [100.0, 0.0, 0.0];
        let placed = place(0, &p, 0, None, &|_| Some(&m), false);
        let xs: Vec<f64> = placed.strips.iter().flatten().map(|v| v[0]).collect();
        let (lo, hi) = (
            xs.iter().cloned().fold(f64::INFINITY, f64::min),
            xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        );
        assert!((lo - 100.0).abs() < 1e-6 && (hi - 120.0).abs() < 1e-6, "{lo} {hi}");
        assert_eq!(
            Fit::of_mesh(&m),
            Fit {
                centre: [10.0, 10.0, 10.0],
                half: 10.0
            }
        );
    }

    #[test]
    fn arrows_scale_to_full_and_are_held_past_it() {
        assert_eq!(arrow_length(150.0, 300.0), (0.6, false));
        assert_eq!(arrow_length(1000.0, 300.0), (1.6, true));
        assert_eq!(arrow_length(1.0, 0.0), (0.0, false));
    }

    #[test]
    fn every_preset_is_a_valid_part() {
        for (name, mut p) in presets() {
            if p.motion != Motion::Fixed || p.active.is_some() {
                p.channel = Some("x".into());
            }
            let mut w = crate::layout::Widget::new(crate::layout::Kind::Attitude);
            w.parts = vec![p];
            crate::layout::check_parts(&w).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}

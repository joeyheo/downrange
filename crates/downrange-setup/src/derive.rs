//! What an import can work out from a log beyond its columns as they stand: a column that
//! carries several values by tag, split into one channel each; GPS rows with no fix; and an
//! attitude estimated from accelerometers and gyros when the log has no attitude of its own.
//! Everything here says what it did in the proposal's notes, and an estimate is marked as one.

use crate::csv::{self, Table};
use crate::infer::{self, Column, Confidence, Proposal, Role};

/// Columns whose cells are a short tag and a number, "G8.4", "A0.0", "S0.0", as a radio log
/// that sends one value per packet in turn writes them. Each tag becomes a column of its own,
/// with a value only on the rows that carried it. Runs before the proposal is made.
pub fn split_tagged(t: &mut Table) -> Vec<String> {
    let mut notes = Vec::new();
    let mut i = 0;
    while i < t.headers.len() {
        let parsed: Vec<Option<(String, String)>> = t.rows.iter().map(|r| tag_of(&r[i])).collect();
        let present = t.rows.iter().filter(|r| !csv::is_missing(&r[i])).count();
        let tagged = parsed.iter().flatten().count();
        let mut tags: Vec<String> = Vec::new();
        for (tag, _) in parsed.iter().flatten() {
            if !tags.contains(tag) {
                tags.push(tag.clone());
            }
        }
        if present < 10 || tagged * 10 < present * 9 || !(2..=8).contains(&tags.len()) {
            i += 1;
            continue;
        }
        let base = t.headers[i].clone();
        let new_headers: Vec<String> = tags.iter().map(|g| format!("{base} {g}")).collect();
        for (row, p) in t.rows.iter_mut().zip(&parsed) {
            let cells: Vec<String> = tags
                .iter()
                .map(|g| match p {
                    Some((tag, v)) if tag == g => v.clone(),
                    _ => String::new(),
                })
                .collect();
            row.splice(i..=i, cells);
        }
        if let Some(u) = t.units_row.as_mut() {
            u.splice(i..=i, std::iter::repeat_n(String::new(), tags.len()));
        }
        t.headers.splice(i..=i, new_headers);
        notes.push(format!(
            "\"{base}\" carries {} values by a tag in front of the number ({}). Each is its own channel, with a value on the rows that carried it. What each tag means isn't in the file: name them in mission.toml.",
            tags.len(),
            tags.join(", ")
        ));
        i += tags.len();
    }
    notes
}

/// "G8.4" as ("G", "8.4"): one to three letters, then a number.
fn tag_of(cell: &str) -> Option<(String, String)> {
    let c = cell.trim();
    let split = c.find(|ch: char| !ch.is_ascii_alphabetic())?;
    let (tag, num) = c.split_at(split);
    if tag.is_empty() || tag.len() > 3 || num.parse::<f64>().is_err() {
        return None;
    }
    Some((tag.to_string(), num.to_string()))
}

/// After the proposal: GPS rows without a fix, and an attitude from accel and gyro.
pub fn after_propose(t: &mut Table, p: &mut Proposal) {
    no_fix(t, p);
    if let Some(note) = attitude(t, p) {
        p.notes.push(note);
    }
}

/// Latitude and longitude both exactly 0 is a receiver with no fix, not a point in the Gulf of
/// Guinea. Those cells are emptied so maps don't draw a line to it.
fn no_fix(t: &mut Table, p: &mut Proposal) {
    let pick = |role: Role| p.used().find(|c| c.role == role).map(|c| c.index);
    let (Some(la), Some(lo)) = (pick(Role::Latitude), pick(Role::Longitude)) else {
        return;
    };
    let zero = |s: &str| csv::number(s, t.decimal_comma) == Some(0.0);
    let mut n = 0;
    for r in t.rows.iter_mut() {
        if zero(&r[la]) && zero(&r[lo]) {
            r[la].clear();
            r[lo].clear();
            n += 1;
        }
    }
    if n > 0 {
        p.notes.push(format!(
            "{n} rows have latitude and longitude both 0, a receiver with no fix. They're left empty, so maps start at the first fix."
        ));
    }
    // A fix far from all the others, as a radio's bit error makes one (-106.91 read as 106.91): more
    // than 100 km from the median position. Left empty, and counted.
    let fixes: Vec<(f64, f64)> = t
        .rows
        .iter()
        .filter_map(|r| Some((csv::number(&r[la], t.decimal_comma)?, csv::number(&r[lo], t.decimal_comma)?)))
        .collect();
    if fixes.len() < 10 {
        return;
    }
    let mid = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (mlat, mlon) = (mid(fixes.iter().map(|f| f.0).collect()), mid(fixes.iter().map(|f| f.1).collect()));
    let far = |lat: f64, lon: f64| {
        let dy = (lat - mlat) * 111.0;
        let dx = (lon - mlon) * 111.0 * mlat.to_radians().cos();
        (dx * dx + dy * dy).sqrt() > 100.0
    };
    let mut stray = 0;
    for r in t.rows.iter_mut() {
        if let (Some(a), Some(b)) = (csv::number(&r[la], t.decimal_comma), csv::number(&r[lo], t.decimal_comma)) {
            if far(a, b) {
                r[la].clear();
                r[lo].clear();
                stray += 1;
            }
        }
    }
    if stray > 0 {
        p.notes.push(format!(
            "{stray} GPS fixes are more than 100 km from the rest (around {mlat:.4}, {mlon:.4}), as a corrupted packet gives. They're left empty."
        ));
    }
}

type V3 = [f64; 3];
/// One IMU row: its row index, time in seconds, acceleration in g and rate in rad/s.
type Sample = (usize, f64, V3, V3);
type Q = [f64; 4];

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn qmul(a: Q, b: Q) -> Q {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

/// Which way is up in the body, for a body-to-world quaternion: R(q) transposed times world z.
fn up_in_body(q: Q) -> V3 {
    let [w, x, y, z] = q;
    [2.0 * (x * z - w * y), 2.0 * (w * x + y * z), w * w - x * x - y * y + z * z]
}

/// The three axes of one kind (accelerometer or gyro): columns of that role whose names end in
/// x, y and z, in that order, all with units this knows.
fn axes(p: &Proposal, role: Role) -> Option<[&Column; 3]> {
    let cs: Vec<&Column> = p.used().filter(|c| c.role == role).collect();
    let end = |c: &&Column, a: char| {
        let n = c.name.as_str();
        n.ends_with(&format!("_{a}")) || (n.len() == 2 && n.ends_with(a)) || n.ends_with(&format!("{a}_axis"))
    };
    let pick = |a: char| cs.iter().find(|c| end(c, a)).copied();
    let [x, y, z] = [pick('x')?, pick('y')?, pick('z')?];
    (x.packet == y.packet && y.packet == z.packet).then_some([x, y, z])
}

/// Mahony's complementary filter gain: how hard the accelerometer pulls the estimate back
/// towards gravity while the vehicle is still, rad/s per unit of error.
const KP: f64 = 2.0;
/// How far from 1 g the measured acceleration may be for it to be taken as gravity.
const STILL_G: f64 = 0.05;
/// Acceleration that means the vehicle has left: from here on the accelerometers read thrust and
/// drag, not gravity, even when the total happens to be near 1 g in coast.
const LIFTOFF_G: f64 = 2.0;
/// Seconds of reading 1 g and turning less than this (rad/s) before the vehicle counts as still
/// again, after landing.
const STILL_S: f64 = 1.0;
const STILL_RATE: f64 = 0.1;

/// An attitude quaternion estimated from three accelerometers and three gyros, when the log has
/// no attitude of its own. Four columns are added, marked as estimated. Returns the note.
fn attitude(t: &mut Table, p: &mut Proposal) -> Option<String> {
    if p.used().any(|c| c.role == Role::Quaternion) {
        return None;
    }
    let acc = axes(p, Role::Acceleration)?;
    let gyr = axes(p, Role::AngularRate)?;
    let ti = p.time.index?;
    let to_g = |u: &str| match u {
        "g" => Some(1.0),
        "m/s^2" => Some(1.0 / 9.80665),
        _ => None,
    };
    let to_rad = |u: &str| match u {
        "deg/s" => Some(std::f64::consts::PI / 180.0),
        "rad/s" => Some(1.0),
        _ => None,
    };
    let ka: Vec<f64> = acc.iter().map(|c| to_g(&c.unit)).collect::<Option<_>>()?;
    let kg: Vec<f64> = gyr.iter().map(|c| to_rad(&c.unit)).collect::<Option<_>>()?;
    let (ai, gi): (Vec<usize>, Vec<usize>) = (acc.iter().map(|c| c.index).collect(), gyr.iter().map(|c| c.index).collect());
    let packet = acc[0].packet.clone();
    // Samples with all six readings and a time.
    let mut samples: Vec<Sample> = Vec::new();
    for (k, r) in t.rows.iter().enumerate() {
        let Some(time) = infer::time_seconds(&r[ti], &p.time, p.decimal_comma) else {
            continue;
        };
        let num = |i: usize| csv::number(&r[i], p.decimal_comma);
        let (Some(a0), Some(a1), Some(a2), Some(g0), Some(g1), Some(g2)) = (num(ai[0]), num(ai[1]), num(ai[2]), num(gi[0]), num(gi[1]), num(gi[2]))
        else {
            continue;
        };
        samples.push((k, time, [a0 * ka[0], a1 * ka[1], a2 * ka[2]], [g0 * kg[0], g1 * kg[1], g2 * kg[2]]));
    }
    if samples.len() < 50 {
        return None;
    }
    // At rest at the start: the gyros' bias, and which axis points up (the rocket's long axis,
    // for a rocket on the pad). The first two seconds that read close to 1 g.
    let t0 = samples[0].1;
    let still: Vec<&Sample> = samples
        .iter()
        .take_while(|s| s.1 - t0 < 2.0)
        .filter(|s| (norm(s.2) - 1.0).abs() < 0.05)
        .collect();
    if still.len() < 5 {
        return Some(
            "The log has three accelerometers and three gyros, but it doesn't start at rest, so no attitude was estimated from them.".into(),
        );
    }
    let mean = |f: &dyn Fn(&Sample) -> V3| {
        let mut m = [0.0; 3];
        for s in &still {
            let v = f(s);
            for k in 0..3 {
                m[k] += v[k] / still.len() as f64;
            }
        }
        m
    };
    let a_rest = mean(&|s| s.2);
    let bias = mean(&|s| s.3);
    // The body frame here: z along the axis that read gravity at rest, pointing up, and x, y
    // the next two axes in turn, so the frame stays right-handed.
    let k = (0..3).max_by(|&a, &b| a_rest[a].abs().total_cmp(&a_rest[b].abs())).unwrap_or(2);
    let sign = a_rest[k].signum();
    let (kx, ky) = ((k + 1) % 3, (k + 2) % 3);
    let frame = |v: V3| [v[kx], sign * v[ky], sign * v[k]];
    let up = frame(a_rest);
    let u = norm(up);
    let up = [up[0] / u, up[1] / u, up[2] / u];
    // Start: the quaternion that turns the measured up onto world up. Heading is unknown; zero.
    let axis = cross(up, [0.0, 0.0, 1.0]);
    let s = norm(axis);
    let mut q: Q = if s < 1e-9 {
        [1.0, 0.0, 0.0, 0.0]
    } else {
        let angle = up[2].clamp(-1.0, 1.0).acos();
        let h = (angle / 2.0).sin() / s;
        [(angle / 2.0).cos(), axis[0] * h, axis[1] * h, axis[2] * h]
    };
    let mut out: Vec<(usize, Q)> = Vec::with_capacity(samples.len());
    let mut last = t0;
    let mut gated = 0usize;
    let (mut flying, mut still_for) = (false, 0.0);
    for (row, time, a, g) in &samples {
        let dt = (time - last).clamp(0.0, 0.1);
        last = *time;
        let a = frame(*a);
        let mut w = frame([g[0] - bias[0], g[1] - bias[1], g[2] - bias[2]]);
        let na = norm(a);
        let calm = (na - 1.0).abs() < STILL_G && norm(w) < STILL_RATE;
        still_for = if calm { still_for + dt } else { 0.0 };
        if na > LIFTOFF_G {
            flying = true;
        } else if flying && still_for > STILL_S {
            flying = false;
        }
        if !flying && (na - 1.0).abs() < STILL_G {
            let v = up_in_body(q);
            let e = cross([a[0] / na, a[1] / na, a[2] / na], v);
            for k in 0..3 {
                w[k] += KP * e[k];
            }
        } else {
            gated += 1;
        }
        let d = qmul(q, [0.0, w[0], w[1], w[2]]);
        for k in 0..4 {
            q[k] += 0.5 * d[k] * dt;
        }
        let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        q = q.map(|x| x / n);
        out.push((*row, q));
    }
    // Four new columns on the table, and the channels for them.
    let start = t.headers.len();
    for part in ["w", "x", "y", "z"] {
        t.headers.push(format!("att_q{part}"));
    }
    if let Some(u) = t.units_row.as_mut() {
        u.extend(std::iter::repeat_n(String::new(), 4));
    }
    for r in t.rows.iter_mut() {
        r.extend(std::iter::repeat_n(String::new(), 4));
    }
    for (row, q) in &out {
        for (k, v) in q.iter().enumerate() {
            t.rows[*row][start + k] = format!("{v:.5}");
        }
    }
    let names = [acc[0], acc[1], acc[2], gyr[0], gyr[1], gyr[2]].map(|c| c.name.clone()).join(", ");
    for (k, part) in ["w", "x", "y", "z"].iter().enumerate() {
        p.columns.push(Column {
            index: start + k,
            header: format!("att_q{part}"),
            packet: packet.clone(),
            name: format!("att_q{part}"),
            unit: String::new(),
            ty: "f32".into(),
            role: Role::Quaternion,
            states: Vec::new(),
            scale: 1.0,
            offset: 0.0,
            used: true,
            reason: format!("estimated here from {names}, not measured"),
            confidence: Confidence::Low,
            stats: None,
            suggested_limit: None,
            limit: None,
        });
    }
    let axis_name = ["x", "y", "z"][k];
    Some(format!(
        "No attitude in the file, so one was estimated from {names} (a Mahony complementary filter, gain {KP}): att_qw, att_qx, att_qy, att_qz. The {axis_name} axis read gravity at rest and is taken as the vehicle's long axis, pointing {}. Heading is relative to the start; the gyros' bias is their average over the first still seconds. The accelerometers correct the estimate only while the vehicle is still (within {STILL_G} g of 1 g, before it first reads over {LIFTOFF_G} g and after it has been still for {STILL_S} s again), {} of {} samples; in flight it's the gyros alone, so it drifts, more in long flights and fast rolls. It's an estimate, not a measurement.",
        if sign > 0.0 { "the way it read +1 g" } else { "opposite to how it read" },
        samples.len() - gated,
        samples.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv::parse;

    #[test]
    fn a_tagged_column_becomes_one_channel_per_tag() {
        let mut text = String::from("t,rssi,message\n");
        for k in 0..30 {
            let tag = ["G", "A", "S"][k % 3];
            text.push_str(&format!("{k},-40,{tag}{}.5\n", k));
        }
        let mut t = parse(&text).unwrap();
        let notes = split_tagged(&mut t);
        assert_eq!(t.headers, ["t", "rssi", "message G", "message A", "message S"]);
        assert_eq!((t.rows[0][2].as_str(), t.rows[0][3].as_str()), ("0.5", ""));
        assert_eq!(t.rows[1][3], "1.5");
        assert!(notes[0].contains("3 values") && notes[0].contains("G, A, S"), "{notes:?}");
        // Ordinary words and numbers are left alone.
        let mut t = parse("t,state\n0,PAD\n1,BOOST\n").unwrap();
        assert!(split_tagged(&mut t).is_empty());
    }

    #[test]
    fn a_fix_hundreds_of_km_from_the_rest_is_dropped() {
        let mut text = String::from("t,lat,lon\n");
        for k in 0..20 {
            let lon = if k == 7 { 106.913 } else { -106.913 };
            text.push_str(&format!("{k},32.94{k:02},{lon}\n"));
        }
        let mut t = parse(&text).unwrap();
        let mut p = infer::propose(&t, "x");
        after_propose(&mut t, &mut p);
        assert_eq!(t.rows[7][2], "");
        assert_eq!(t.rows[8][2], "-106.913");
        assert!(p.notes.iter().any(|n| n.contains("1 GPS fixes are more than 100 km")), "{:?}", p.notes);
    }

    #[test]
    fn gps_zeros_are_no_fix() {
        let mut t = parse("t,gpsLat,gpsLng\n0,0.000000,0.000000\n1,32.9435,-106.9130\n2,32.9436,-106.9131\n").unwrap();
        let mut p = infer::propose(&t, "x");
        after_propose(&mut t, &mut p);
        assert_eq!((t.rows[0][1].as_str(), t.rows[0][2].as_str()), ("", ""));
        assert_eq!(t.rows[1][1], "32.9435");
        assert!(p.notes.iter().any(|n| n.contains("no fix")), "{:?}", p.notes);
    }

    /// A made-up IMU log: two seconds still with z up, then a turn about x at 10 deg/s for 3 s,
    /// with the accelerometers reading gravity as the body tilts. The estimate should end 30
    /// degrees from vertical.
    #[test]
    fn an_attitude_is_estimated_from_accel_and_gyro() {
        let mut text = String::from("time_s,accel_x_g,accel_y_g,accel_z_g,gyro_x_dps,gyro_y_dps,gyro_z_dps\n");
        let rate = 10.0_f64.to_radians();
        for k in 0..=500 {
            let t = k as f64 * 0.01;
            let (theta, w) = if t < 2.0 { (0.0, 0.0) } else { ((t - 2.0) * rate, 10.0) };
            // Gravity's reaction (up) in a body turned by theta about x.
            let (ay, az) = (theta.sin(), theta.cos());
            text.push_str(&format!("{t:.2},0.0,{ay:.6},{az:.6},{w},0.0,0.0\n"));
        }
        let mut t = parse(&text).unwrap();
        let mut p = infer::propose(&t, "imu");
        after_propose(&mut t, &mut p);
        let qcols: Vec<&Column> = p.columns.iter().filter(|c| c.role == Role::Quaternion).collect();
        assert_eq!(
            qcols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["att_qw", "att_qx", "att_qy", "att_qz"]
        );
        assert!(qcols[0].reason.contains("estimated"), "{}", qcols[0].reason);
        let last = t.rows.last().unwrap();
        let q: Vec<f64> = qcols.iter().map(|c| last[c.index].parse().unwrap()).collect();
        // Angle between the body's z (nose) and world up.
        let up = up_in_body([q[0], q[1], q[2], q[3]]);
        let tilt = up[2].clamp(-1.0, 1.0).acos().to_degrees();
        assert!((tilt - 30.0).abs() < 1.0, "tilt {tilt}");
        assert!(
            p.notes.iter().any(|n| n.contains("estimated from") && n.contains("not a measurement")),
            "{:?}",
            p.notes
        );
    }

    /// After liftoff the accelerometers read thrust and drag. In coast, drag can make them read
    /// 1 g pointing down the rocket; taken as gravity, that would turn the estimate upside down.
    #[test]
    fn in_flight_the_accelerometers_are_not_taken_as_gravity() {
        let mut text = String::from("time_s,accel_x_g,accel_y_g,accel_z_g,gyro_x_dps,gyro_y_dps,gyro_z_dps\n");
        for k in 0..=600 {
            let t = k as f64 * 0.01;
            let az = if t < 2.0 {
                1.0
            } else if t < 3.0 {
                6.0
            } else {
                -1.0
            };
            text.push_str(&format!("{t:.2},0.0,0.0,{az},0.0,0.0,0.0\n"));
        }
        let mut t = parse(&text).unwrap();
        let mut p = infer::propose(&t, "boost");
        after_propose(&mut t, &mut p);
        let qcols: Vec<usize> = p.columns.iter().filter(|c| c.role == Role::Quaternion).map(|c| c.index).collect();
        let last = t.rows.last().unwrap();
        let q: Vec<f64> = qcols.iter().map(|&i| last[i].parse().unwrap()).collect();
        let tilt = up_in_body([q[0], q[1], q[2], q[3]])[2].clamp(-1.0, 1.0).acos().to_degrees();
        assert!(tilt < 1.0, "tilt {tilt}");
    }

    #[test]
    fn a_log_with_its_own_quaternion_is_left_alone() {
        let mut text = String::from("t,ax,ay,az,gx,gy,gz,qw,qx,qy,qz\n");
        for k in 0..100 {
            text.push_str(&format!("{}.0,0,0,1,0,0,0,1,0,0,0\n", k));
        }
        let mut t = parse(&text).unwrap();
        let mut p = infer::propose(&t, "x");
        let before = p.columns.len();
        after_propose(&mut t, &mut p);
        assert_eq!(p.columns.len(), before);
    }
}

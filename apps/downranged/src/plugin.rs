//! Analysis plug-ins: your own estimator or detector as a separate program, in any language.
//! No recompiling of Downrange.
//!
//! The mission file names a plug-in. It never names a program:
//!
//!   [analysis]
//!   module = "external"
//!   plugin = "apogee-watch"
//!   inputs = { altitude = "baro.alt" }
//!   params = { drop_m = 5.0 }
//!
//! The operator gives the program when starting the daemon:
//!
//!   downranged run --mission m.toml --plugin apogee-watch="python3 examples/plugins/apogee_watch.py"
//!
//! That split is deliberate. Mission files travel inside recordings, and opening someone else's
//! recording must not run their commands. Without `--plugin`, the mission loads and analysis is off.
//!
//! Protocol: one JSON object per line, UTF-8, over the program's stdin and stdout.
//!
//!   daemon:  {"downrange_plugin":1,"mission":"m","inputs":[{"role":"altitude","channel":"baro.alt","unit":"m"}],"params":{"drop_m":5.0}}
//!   plugin:  {"name":"apogee-watch","version":"0.1","assumptions":["..."],"series":[{"name":"ext.peak","unit":"m","of":"baro.alt"}]}
//!   then, for every sample of an input channel, in order:
//!   daemon:  {"r":"altitude","t":12345678,"v":101.5}        t is vehicle time in microseconds
//!   plugin:  {}                                             nothing to say, or any of:
//!            {"s":[[0,104.2]]}                              series index, value
//!            {"transition":{"from":"ascending","to":"descending","evidence":"5.1 m below the peak"}}
//!            {"event":{"id":0,"claim":"anomaly","summary":"...","statistic":7.2,"threshold":6.0,
//!                      "candidates":[{"hypothesis":"...","check":"..."}]}}
//!            {"prediction":{"quantity":"apogee_altitude","unit":"m","value":480.0,"sigma":3.0,"eta_s":4.1}}
//!
//! The plug-in answers every sample with exactly one line. It runs on the analysis thread, which
//! is already isolated: a slow plug-in costs analysis input (counted), never telemetry or
//! recording. A plug-in that stops answering, exits, or writes something else is stopped and
//! analysis is marked failed. Everything it reports is shown as computed, never as measured.
//!
//! Replay runs the plug-in again on the recording. The results match the live run only if the
//! plug-in gives the same answers for the same samples. That is the plug-in author's job.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::Duration;

use downrange_core::analysis::{AnalysisInfo, Candidate, EventRec, PredictionRec, SeriesInfo, SeriesRole, TransitionRec, Validity};
use downrange_core::schema::{AnalysisSpec, Mission};
use serde_json::{json, Value};

use crate::analysis::{Analyzer, Out, Tap};

pub const MODULE: &str = "external";
pub const PROTOCOL: u64 = 1;
/// A plug-in gets this long to start and describe itself, and this long to answer one sample.
const HANDSHAKE: Duration = Duration::from_secs(10);
const ANSWER: Duration = Duration::from_secs(2);
const MAX_LINE: usize = 64 * 1024;
const MAX_SERIES: usize = 64;
const MAX_TEXT: usize = 300;

static COMMANDS: Mutex<BTreeMap<String, Vec<String>>> = Mutex::new(BTreeMap::new());

/// Allow the plug-in called `name` to be run as `command` (program, then arguments).
pub fn register(name: &str, command: Vec<String>) {
    COMMANDS.lock().unwrap().insert(name.to_string(), command);
}

pub fn command_for(name: &str) -> Option<Vec<String>> {
    COMMANDS.lock().unwrap().get(name).cloned()
}

/// "name=program arg arg", as written after `--plugin`. No shell is involved: the text is split
/// on spaces, so a path with spaces cannot be given this way.
pub fn parse_flag(text: &str) -> Result<(String, Vec<String>), String> {
    let (name, cmd) = text.split_once('=').ok_or("--plugin takes name=command")?;
    let cmd: Vec<String> = cmd.split_whitespace().map(str::to_string).collect();
    if name.trim().is_empty() || cmd.is_empty() {
        return Err("--plugin takes name=command".into());
    }
    Ok((name.trim().to_string(), cmd))
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").chars().take(MAX_TEXT).collect()
}

fn number(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64).filter(|x| x.is_finite())
}

pub struct External {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Result<String, String>>,
    info: AnalysisInfo,
    series: Vec<SeriesInfo>,
    /// Role name for each input channel id.
    roles: BTreeMap<u16, String>,
    channels: Vec<String>,
    label: String,
    /// First detection time of each event id, so a later revision keeps it.
    first_seen: BTreeMap<u64, i64>,
}

impl External {
    pub fn start(spec: &AnalysisSpec, mission: &Mission, command: &[String]) -> Result<External, String> {
        let plugin = spec.plugin.clone().unwrap_or_default();
        let mut child = Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("plug-in '{plugin}': cannot start {}: {e}", command[0]))?;
        let mut stdin = child.stdin.take().ok_or("plug-in: no stdin")?;
        let stdout = child.stdout.take().ok_or("plug-in: no stdout")?;
        let (tx, lines) = channel();
        std::thread::Builder::new()
            .name("downrange-plugin-out".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut buf = Vec::new();
                    // Bounded read: a plug-in that never sends a newline cannot eat memory.
                    let got = Read::take(&mut reader, MAX_LINE as u64 + 1).read_until(b'\n', &mut buf);
                    let msg = match got {
                        Ok(0) => Err("the plug-in closed its output".to_string()),
                        Ok(_) if buf.last() != Some(&b'\n') => Err(format!("a line longer than {MAX_LINE} bytes")),
                        Ok(_) => String::from_utf8(buf).map_err(|_| "output that is not UTF-8".to_string()),
                        Err(e) => Err(e.to_string()),
                    };
                    let stop = msg.is_err();
                    if tx.send(msg).is_err() || stop {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        let inputs: Vec<Value> = spec
            .inputs
            .iter()
            .map(|(role, ch)| {
                let c = &mission.channels[ch.0 as usize];
                json!({ "role": role, "channel": c.name, "unit": c.unit })
            })
            .collect();
        let hello = json!({ "downrange_plugin": PROTOCOL, "mission": mission.name, "inputs": inputs, "params": spec.params });
        let mut x = External {
            child,
            stdin: {
                writeln!(stdin, "{hello}")
                    .and_then(|_| stdin.flush())
                    .map_err(|e| format!("plug-in '{plugin}': {e}"))?;
                stdin
            },
            lines,
            info: AnalysisInfo {
                module: MODULE.into(),
                components: Vec::new(),
                assumptions: Vec::new(),
            },
            series: Vec::new(),
            roles: spec.inputs.iter().map(|(role, ch)| (ch.0, role.clone())).collect(),
            channels: spec.inputs.values().map(|ch| mission.channels[ch.0 as usize].name.clone()).collect(),
            label: String::new(),
            first_seen: BTreeMap::new(),
        };
        let v = x
            .read(HANDSHAKE)
            .map_err(|e| format!("plug-in '{plugin}' did not describe itself: {e}"))?;
        let name = text(&v, "name");
        if name.is_empty() {
            return Err(format!("plug-in '{plugin}': the first line must give a \"name\""));
        }
        x.label = format!(
            "{name}/{}",
            Some(text(&v, "version")).filter(|s| !s.is_empty()).unwrap_or("unversioned".into())
        );
        x.info.components = vec![format!("plug-in {}", x.label)];
        x.info.assumptions = v
            .get("assumptions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .take(16)
                    .map(|s| s.chars().take(MAX_TEXT).collect())
                    .collect()
            })
            .unwrap_or_default();
        x.info
            .assumptions
            .push("Computed by a plug-in outside Downrange. Downrange has not checked its method.".into());
        for (i, s) in v.get("series").and_then(Value::as_array).into_iter().flatten().enumerate() {
            if i >= MAX_SERIES {
                return Err(format!("plug-in '{plugin}': more than {MAX_SERIES} series"));
            }
            let sname = text(s, "name");
            if sname.is_empty() || x.series.iter().any(|k| k.name == sname) {
                return Err(format!("plug-in '{plugin}': every series needs its own \"name\""));
            }
            x.series.push(SeriesInfo {
                id: i as u16,
                name: sname,
                unit: text(s, "unit"),
                role: SeriesRole::Estimate,
                of: Some(text(s, "of")).filter(|o| mission.channels.iter().any(|c| &c.name == o)),
                producer: x.label.clone(),
            });
        }
        Ok(x)
    }

    fn read(&mut self, wait: Duration) -> Result<Value, String> {
        let line = self
            .lines
            .recv_timeout(wait)
            .map_err(|_| format!("no answer within {} s", wait.as_secs()))??;
        let v: Value = serde_json::from_str(line.trim()).map_err(|e| format!("an answer that is not JSON ({e})"))?;
        if v.is_object() {
            Ok(v)
        } else {
            Err("an answer that is not a JSON object".into())
        }
    }

    fn exchange(&mut self, role: &str, s: &Tap) -> Result<Value, String> {
        writeln!(self.stdin, "{}", json!({ "r": role, "t": s.t_us, "v": s.value }))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("it stopped reading ({e})"))?;
        self.read(ANSWER)
    }
}

impl Drop for External {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Analyzer for External {
    fn info(&self) -> AnalysisInfo {
        self.info.clone()
    }

    fn series(&self) -> Vec<SeriesInfo> {
        self.series.clone()
    }

    fn on_sample(&mut self, s: &Tap, out: &mut Out) {
        // JSON has no NaN. A sample that is not a number is not sent.
        if !s.value.is_finite() {
            return;
        }
        let Some(role) = self.roles.get(&s.channel.0).cloned() else { return };
        let v = match self.exchange(&role, s) {
            Ok(v) => v,
            Err(why) => {
                crate::log("error", "plugin_failed", json!({ "plugin": self.label, "detail": why }));
                // The engine catches this, drops the plug-in (which kills the program) and marks analysis failed.
                panic!("plug-in {}: {why}", self.label);
            }
        };
        for pair in v.get("s").and_then(Value::as_array).into_iter().flatten() {
            let id = pair.get(0).and_then(Value::as_u64);
            let val = pair.get(1).and_then(Value::as_f64).filter(|x| x.is_finite());
            if let (Some(id), Some(val)) = (id.filter(|i| (*i as usize) < self.series.len()), val) {
                out.series.push((id as u16, s.t_us, val));
            }
        }
        if let Some(t) = v.get("transition").filter(|t| t.is_object()) {
            out.transitions.push(TransitionRec {
                seq: 0,
                t_us: s.t_us,
                from: text(t, "from"),
                to: text(t, "to"),
                evidence: text(t, "evidence"),
            });
        }
        if let Some(p) = v.get("prediction").filter(|p| p.is_object()) {
            if let (Some(value), Some(sigma)) = (number(p, "value"), number(p, "sigma").filter(|x| *x >= 0.0)) {
                out.predictions.push(PredictionRec {
                    seq: 0,
                    t_made_us: s.t_us,
                    quantity: text(p, "quantity"),
                    unit: text(p, "unit"),
                    value,
                    sigma,
                    eta_s: number(p, "eta_s").unwrap_or(0.0),
                    eta_sigma_s: number(p, "eta_sigma_s").unwrap_or(0.0),
                    validity: match p.get("validity").and_then(Value::as_str) {
                        Some("suspect") => Validity::Suspect,
                        Some("not_applicable") => Validity::NotApplicable,
                        _ => Validity::Valid,
                    },
                    reason: text(p, "reason"),
                    model: self.label.clone(),
                    estimator: self.label.clone(),
                    method: Some(text(p, "method")).filter(|m| !m.is_empty()).unwrap_or("plug-in".into()),
                    stale_after_us: s.t_us + (number(p, "valid_for_s").unwrap_or(5.0).clamp(0.0, 86_400.0) * 1e6) as i64,
                });
            }
        }
        if let Some(e) = v.get("event").filter(|e| e.is_object()) {
            let id = e.get("id").and_then(Value::as_u64).unwrap_or(0);
            let first = *self.first_seen.entry(id).or_insert(s.t_us);
            out.events.push(EventRec {
                id,
                revision: 0,
                detector: self.label.clone(),
                claim: Some(text(e, "claim")).filter(|c| !c.is_empty()).unwrap_or("anomaly".into()),
                summary: text(e, "summary"),
                t_onset_us: e.get("t_onset_us").and_then(Value::as_i64).unwrap_or(first).min(s.t_us),
                t_detect_us: first,
                t_last_us: s.t_us,
                refires: 0,
                statistic: number(e, "statistic").unwrap_or(0.0),
                threshold: number(e, "threshold").unwrap_or(0.0),
                rule: text(e, "rule"),
                mean_residual: number(e, "mean_residual").unwrap_or(0.0),
                residual_unit: text(e, "residual_unit"),
                mean_residual_sigmas: number(e, "mean_residual_sigmas").unwrap_or(0.0),
                samples: e.get("samples").and_then(Value::as_u64).unwrap_or(0).min(u32::MAX as u64) as u32,
                channels: self.channels.clone(),
                estimator: self.label.clone(),
                context: text(e, "context"),
                candidates: e
                    .get("candidates")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .take(8)
                    .map(|c| Candidate {
                        hypothesis: text(c, "hypothesis"),
                        check: text(c, "check"),
                    })
                    .collect(),
            });
        }
    }
}

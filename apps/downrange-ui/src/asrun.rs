//! The as-run record the procedure panel writes: one JSON line per event, appended as it
//! happens, in the workspace's `as-run` folder. In a browser tab, the console keeps the lines in
//! the browser's storage instead (`unsaved`), and the record downloads as the same file.
//! See `downrange_core::asrun` for the format.

use downrange_core::asrun::{self, Event};

pub struct AsRun {
    /// The workspace's `as-run` folder. None: a console started without a workspace, where the
    /// record is kept in memory only, or a browser tab.
    dir: Option<std::path::PathBuf>,
    file: Option<std::path::PathBuf>,
    pub operator: String,
    /// The note being typed.
    pub note: String,
    pub events: Vec<Event>,
    pub mission: String,
    /// The procedure's steps, for the "start" line.
    pub steps: Vec<String>,
    /// The last write that failed, if one did.
    pub error: String,
    /// Browser tab: lines written since the console last kept them in the browser's storage.
    pub unsaved: Vec<String>,
}

fn now_secs() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl AsRun {
    pub fn new(dir: Option<std::path::PathBuf>) -> AsRun {
        AsRun {
            dir,
            file: None,
            operator: String::new(),
            note: String::new(),
            events: Vec::new(),
            mission: String::new(),
            steps: Vec::new(),
            error: String::new(),
            unsaved: Vec::new(),
        }
    }

    /// The record's file name, once it has one: `<UTC date and time>.jsonl`.
    pub fn file_name(&self) -> Option<String> {
        self.file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned())
    }

    /// Where the next snapshot goes: beside the record, named after it and numbered. None
    /// without a workspace folder, or before the record has a file.
    pub fn snapshot_path(&self) -> Option<std::path::PathBuf> {
        let dir = self.dir.as_ref()?;
        let stem = self
            .file
            .as_ref()
            .and_then(|f| f.file_stem())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "run".into());
        let n = self.events.iter().filter(|e| e.kind == "snapshot").count() + 1;
        Some(dir.join(format!("{stem}-snapshot-{n}.png")))
    }

    /// The whole record, as the file holds it.
    pub fn jsonl(&self) -> String {
        self.events.iter().map(|e| serde_json::to_string(e).unwrap_or_default() + "\n").collect()
    }

    /// Record one event. The first one opens the file and writes a "start" line before it.
    pub fn log(&mut self, kind: &str, met: &str, t_vehicle_s: Option<f64>, step: Option<usize>, text: &str, value: &str) {
        let secs = now_secs();
        if self.events.is_empty() {
            self.push(Event {
                utc: asrun::utc(secs),
                kind: "start".into(),
                text: self.mission.clone(),
                by: self.operator.trim().into(),
                value: format!("Downrange {}", downrange_core::version::APP),
                steps: self.steps.clone(),
                ..Default::default()
            });
        }
        self.push(Event {
            utc: asrun::utc(secs),
            kind: kind.into(),
            met: met.into(),
            t_vehicle_s,
            step,
            text: text.into(),
            by: self.operator.trim().into(),
            value: value.into(),
            steps: Vec::new(),
        });
    }

    fn push(&mut self, e: Event) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(dir) = &self.dir {
            use std::io::Write;
            let path = self.file.get_or_insert_with(|| dir.join(asrun::file_name(now_secs()))).clone();
            let line = serde_json::to_string(&e).unwrap_or_default();
            let wrote = std::fs::create_dir_all(dir).and_then(|_| {
                let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
                writeln!(f, "{line}")
            });
            self.error = match wrote {
                Ok(()) => String::new(),
                Err(err) => format!("Could not write {}: {err}. Events are kept in memory until it works.", path.display()),
            };
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.file.get_or_insert_with(|| std::path::PathBuf::from(asrun::file_name(now_secs())));
            self.unsaved.push(serde_json::to_string(&e).unwrap_or_default());
        }
        self.events.push(e);
    }

    /// One line for the panel: where the record goes.
    pub fn where_it_goes(&self) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        if cfg!(target_arch = "wasm32") {
            return match self.file_name() {
                Some(n) => format!("As-run record kept in this browser as {n}. \"download as-run\" saves the file."),
                None => "As-run record kept in this browser from the first tick.".into(),
            };
        }
        match (&self.dir, &self.file) {
            (_, Some(f)) => format!("As-run record: {}", f.display()),
            (Some(d), None) => format!("As-run record goes to {} from the first tick.", d.display()),
            (None, _) => "As-run record kept in this window only: open a workspace to save it.".into(),
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn events_are_appended_to_one_file_with_a_start_line() {
        let dir = std::env::temp_dir().join(format!("downrange-asrun-{}", std::process::id()));
        let mut a = AsRun::new(Some(dir.clone()));
        a.mission = "stand".into();
        a.operator = " Joey ".into();
        a.steps = vec!["Arm".into(), "Fire".into()];
        a.log("tick", "T-00:02:10", Some(1.5), Some(1), "Tanks pressurised", "prop.p: 2310.000 kPa");
        a.log("note", "T-00:01:00", Some(2.0), None, "hold for wind", "");
        let path = a.file.clone().unwrap();
        let back = asrun::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["start", "tick", "note"]);
        assert_eq!((back[0].text.as_str(), back[1].by.as_str()), ("stand", "Joey"));
        assert_eq!(back[0].steps, ["Arm", "Fire"]);
        assert!(a.where_it_goes().contains(".jsonl"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

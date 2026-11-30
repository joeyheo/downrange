//! Camera frames recorded with the telemetry, and put back on replay at the same moment.
//!
//! `downranged run --camera pad=<source>` records each frame on the channel `camera/pad`,
//! stamped like a telemetry frame with this computer's clocks. `--camera-out <dir>` also keeps
//! `<dir>/pad.jpg` as the newest frame, live and on replay, so one layout's `camera` widget shows
//! the picture in both. On replay, a frame is written when the replay reaches its time.
//! Sources are read by `downrange_setup::camera`.

pub use downrange_setup::camera::{looks_like_image, Source};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use web_time::Instant;

/// `name=source`, as `--camera` takes it. Names become file and channel names, so they are kept plain.
pub fn parse_camera_arg(arg: &str) -> Result<(String, Source), String> {
    let (name, src) = arg.split_once('=').ok_or_else(|| format!("--camera {arg}: give <name>=<source>"))?;
    if name.is_empty() || name.len() > 40 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(format!("--camera {arg}: the name may only have letters, digits, - and _"));
    }
    Ok((name.to_string(), Source::parse(src)?))
}

/// One camera frame, stamped.
#[derive(Debug, Clone)]
pub struct Image {
    pub camera: String,
    pub rx_mono_ns: u64,
    pub rx_wall_ns: u64,
    pub data: Vec<u8>,
}

/// Keeps `<dir>/<camera>.jpg` as the newest frame. Written beside and renamed over, so a reader
/// never sees half a picture.
pub struct LatestOut {
    dir: PathBuf,
}

impl LatestOut {
    pub fn new(dir: &Path) -> std::io::Result<LatestOut> {
        std::fs::create_dir_all(dir)?;
        Ok(LatestOut { dir: dir.to_path_buf() })
    }

    pub fn path(&self, camera: &str) -> PathBuf {
        self.dir.join(format!("{camera}.jpg"))
    }

    pub fn write(&self, camera: &str, data: &[u8]) -> std::io::Result<()> {
        let tmp = self.dir.join(format!(".{camera}.jpg.part"));
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, self.path(camera))
    }
}

/// Start reading one camera, for the recording (`tx`) and the newest-frame file (`out`). Frames
/// that don't look like a whole JPEG or PNG are dropped and logged. Returns at once; the reader
/// stops with `stop`, once its current read returns.
pub fn start(
    (name, src): (String, Source),
    fps: f64,
    tx: Option<std::sync::mpsc::SyncSender<Image>>,
    out: Option<std::sync::Arc<LatestOut>>,
    stats: std::sync::Arc<crate::Stats>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    start: Instant,
) -> std::io::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let period = Duration::from_secs_f64(1.0 / fps.clamp(0.2, 60.0));
    std::thread::Builder::new().name(format!("downrange-cam-{name}")).spawn(move || {
        let mut said: Option<String> = None;
        let mut frames = 0u64;
        src.follow(period, &|| !stop.load(Relaxed), &mut |r| {
            // Stamped as it arrives, before anything that takes time: a slow disk must not move a
            // frame later against the telemetry.
            let rx_mono_ns = start.elapsed().as_nanos() as u64;
            let rx_wall_ns = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            let r = r.and_then(|data| {
                if looks_like_image(&data) {
                    Ok(data)
                } else {
                    Err("a frame that isn't a whole JPEG or PNG".into())
                }
            });
            match r {
                Ok(data) => {
                    if said.take().is_some() || frames == 0 {
                        crate::log("info", "camera_frames", serde_json::json!({ "camera": name }));
                    }
                    frames += 1;
                    if let Some(o) = &out {
                        let _ = o.write(&name, &data);
                    }
                    let img = Image {
                        camera: name.clone(),
                        rx_mono_ns,
                        rx_wall_ns,
                        data,
                    };
                    // A full queue means the disk is behind: drop the frame, never block the camera.
                    if let Some(tx) = &tx {
                        if tx.try_send(img).is_err() {
                            stats.cam_dropped.fetch_add(1, Relaxed);
                        }
                    }
                }
                Err(why) => {
                    if said.as_deref() != Some(why.as_str()) {
                        crate::log("warn", "camera_problem", serde_json::json!({ "camera": name, "detail": why }));
                        said = Some(why);
                    }
                }
            }
        });
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_args() {
        let (n, s) = parse_camera_arg("pad-1=/tmp/pad.jpg").unwrap();
        assert_eq!((n.as_str(), s), ("pad-1", Source::File("/tmp/pad.jpg".into())));
        assert!(parse_camera_arg("../x=/tmp/a.jpg").is_err());
        assert!(parse_camera_arg("pad").is_err());
    }

    #[test]
    fn the_newest_frame_is_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("downrange-video-{}", std::process::id()));
        let o = LatestOut::new(&dir).unwrap();
        o.write("pad", b"one").unwrap();
        o.write("pad", b"two").unwrap();
        assert_eq!(std::fs::read(o.path("pad")).unwrap(), b"two");
        assert!(!dir.join(".pad.jpg.part").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

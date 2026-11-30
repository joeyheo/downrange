//! Camera feeds for the `camera` widget.
//!
//! Two kinds of source, both read on a background thread so a slow or dead camera never stalls
//! the interface:
//!
//! - a file path: an image some other program keeps rewriting (for example
//!   `ffmpeg -i rtsp://camera/stream -update 1 -y frame.jpg`). Re-read when it changes.
//! - `http://host:port/path`: an MJPEG stream (multipart/x-mixed-replace), or a still image that
//!   is fetched again for every frame. Plain HTTP only.
//!
//! Only loopback hosts are contacted unless the operator starts the workstation with
//! `--allow-remote-cameras`. A layout file is something people pass around, and opening one must
//! not make this computer connect to an address chosen by whoever wrote it.
//!
//! The widget shows frames and doesn't record them. `downranged run --camera` records a camera with
//! the telemetry, and `--camera-out` gives the widget a file that follows the replay (docs/12-dashboards.md).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use downrange_setup::camera::{Source, MAX_ENCODED};
use web_time::Instant;

use eframe::egui;

/// Largest decoded side. The largest encoded frame is downrange_setup's MAX_ENCODED.
const MAX_SIDE: u32 = 8192;
/// Frames wider than this are scaled down before upload: a 4K camera in a small widget
/// should not cost 33 MB of texture per frame.
const SHOWN_WIDTH: u32 = 1920;

#[derive(Default)]
struct Shared {
    frame: Option<egui::ColorImage>,
    seq: u64,
    /// When the newest frame arrived.
    at: Option<Instant>,
    /// Why there is no picture, if there is none.
    problem: Option<String>,
}

struct Feed {
    shared: Arc<Mutex<Shared>>,
    texture: Option<egui::TextureHandle>,
    shown: u64,
}

pub struct Cameras {
    feeds: HashMap<String, Feed>,
    allow_remote: bool,
}

/// What the widget draws.
pub struct View {
    pub texture: Option<egui::TextureHandle>,
    pub age: Option<Duration>,
    pub problem: Option<String>,
}

fn decode(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    // A damaged file must never take the feed thread down with it.
    let img = std::panic::catch_unwind(|| reader.decode())
        .map_err(|_| "the decoder gave up on this frame".to_string())?
        .map_err(|e| format!("not a readable PNG or JPEG ({e})"))?;
    let img = if img.width() > SHOWN_WIDTH {
        img.thumbnail(SHOWN_WIDTH, MAX_SIDE)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

fn publish(shared: &Mutex<Shared>, result: Result<egui::ColorImage, String>, ctx: &egui::Context) {
    let mut s = shared.lock().unwrap();
    match result {
        Ok(frame) => {
            s.frame = Some(frame);
            s.seq += 1;
            s.at = Some(Instant::now());
            s.problem = None;
        }
        Err(why) => s.problem = Some(why),
    }
    drop(s);
    ctx.request_repaint();
}

/// Read `src` until the widget lets go of `shared`.
fn feed_loop(src: Source, period: Duration, shared: Arc<Mutex<Shared>>, ctx: egui::Context) {
    // The widget holds the other reference. When it is gone, so is this thread.
    let alive = || Arc::strong_count(&shared) > 1;
    // A file may be half written. A frame that doesn't decode is skipped, and the last good one
    // stays up with its age showing.
    src.follow(period, &alive, &mut |r| publish(&shared, r.and_then(|b| decode(&b)), &ctx));
}

impl Cameras {
    pub fn new(allow_remote: bool) -> Self {
        Cameras {
            feeds: HashMap::new(),
            allow_remote,
        }
    }

    /// The newest frame of `source`, starting its reader on first use.
    pub fn view(&mut self, ctx: &egui::Context, source: &str, fps: f32) -> View {
        let allow_remote = self.allow_remote;
        let feed = self.feeds.entry(source.to_string()).or_insert_with(|| {
            let shared = Arc::new(Mutex::new(Shared::default()));
            let period = Duration::from_secs_f32(1.0 / fps.clamp(1.0, 60.0));
            let (s, c) = (shared.clone(), ctx.clone());
            let started = Source::parse(source).and_then(|src| {
                if !allow_remote && !src.is_local() {
                    let Source::Http { host, .. } = &src else {
                        unreachable!("files are local")
                    };
                    return Err(format!("{host} is not this computer. Start with --allow-remote-cameras to connect to it"));
                }
                std::thread::Builder::new()
                    .name("downrange-camera".into())
                    .spawn(move || feed_loop(src, period, s, c))
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
            if let Err(why) = started {
                shared.lock().unwrap().problem = Some(why);
            }
            Feed {
                shared,
                texture: None,
                shown: 0,
            }
        });
        let mut s = feed.shared.lock().unwrap();
        if s.seq != feed.shown {
            feed.shown = s.seq;
            if let Some(frame) = s.frame.take() {
                match &mut feed.texture {
                    Some(t) => t.set(frame, egui::TextureOptions::LINEAR),
                    None => feed.texture = Some(ctx.load_texture(format!("camera:{source}"), frame, egui::TextureOptions::LINEAR)),
                }
            }
        }
        View {
            texture: feed.texture.clone(),
            age: s.at.map(|t| t.elapsed()),
            problem: s.problem.clone(),
        }
    }

    /// Stop feeds no widget asked for this frame. Call with the sources that were drawn.
    pub fn keep_only(&mut self, used: &[String]) {
        self.feeds.retain(|k, _| used.contains(k));
    }
}

/// Load a logo or other still image as a texture. None, with the reason, if it cannot be read.
pub fn load_image(ctx: &egui::Context, path: &str) -> Result<egui::TextureHandle, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    if meta.len() as usize > MAX_ENCODED {
        return Err(format!("{path}: larger than 16 MB"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(ctx.load_texture(
        format!("image:{path}"),
        decode(&bytes).map_err(|e| format!("{path}: {e}"))?,
        egui::TextureOptions::LINEAR,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_setup::camera::parse_url;
    use std::io::{Read, Write};

    #[test]
    fn urls_are_split_or_refused() {
        assert_eq!(
            parse_url("http://127.0.0.1:8080/stream?x=1"),
            Some(("127.0.0.1".into(), 8080, "/stream?x=1".into()))
        );
        assert_eq!(parse_url("http://cam.local"), Some(("cam.local".into(), 80, "/".into())));
        assert_eq!(parse_url("http://[::1]:9000/a"), Some(("::1".into(), 9000, "/a".into())));
        for bad in [
            "https://x/",
            "rtsp://x/",
            "http://",
            "http://user:pw@host/",
            "http://h:99999/",
            "http://h/a b",
            "http://h/a\r\nX: y",
            "/tmp/a.jpg",
        ] {
            assert_eq!(parse_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn frames_decode_and_rubbish_is_refused_without_a_panic() {
        // A 2 x 1 PNG written by the image crate, then read back.
        let mut png = Vec::new();
        image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255])
            .unwrap()
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let img = decode(&png).unwrap();
        assert_eq!(img.size, [2, 1]);
        assert_eq!(img.pixels[0], egui::Color32::from_rgb(255, 0, 0));
        for cut in [0, 1, 8, png.len() / 2] {
            assert!(decode(&png[..cut]).is_err(), "cut at {cut}");
        }
        assert!(decode(b"\xFF\xD8\xFF\xD9").is_err());
        assert!(decode(&vec![0xFFu8; 4096]).is_err());
    }

    fn encoded(format: image::ImageFormat, shade: u8) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbImage::from_pixel(16, 8, image::Rgb([shade, 40, 40]))
            .write_to(&mut std::io::Cursor::new(&mut out), format)
            .unwrap();
        out
    }

    fn wait(cams: &mut Cameras, ctx: &egui::Context, source: &str, done: impl Fn(&View) -> bool) -> View {
        let t = Instant::now();
        loop {
            let v = cams.view(ctx, source, 30.0);
            if done(&v) || t.elapsed() > Duration::from_secs(10) {
                return v;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn an_mjpeg_stream_on_loopback_is_shown_and_its_end_is_reported() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = s.read(&mut req);
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\n\r\n")
                .unwrap();
            for k in 0..3u8 {
                let jpg = encoded(image::ImageFormat::Jpeg, 60 * k);
                // Split each frame across two writes: markers can straddle reads.
                write!(s, "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", jpg.len()).unwrap();
                s.write_all(&jpg[..jpg.len() / 2]).unwrap();
                s.flush().unwrap();
                std::thread::sleep(Duration::from_millis(60));
                s.write_all(&jpg[jpg.len() / 2..]).unwrap();
                s.write_all(b"\r\n").unwrap();
            }
            // Then the camera goes away.
        });
        let ctx = egui::Context::default();
        let mut cams = Cameras::new(false);
        let source = format!("http://127.0.0.1:{port}/stream");
        let v = wait(&mut cams, &ctx, &source, |v| v.texture.is_some());
        assert_eq!(v.texture.expect("a frame arrived").size(), [16, 8]);
        // The stream ends: the last frame stays, and the widget is told why nothing new comes.
        let v = wait(&mut cams, &ctx, &source, |v| v.problem.is_some());
        assert!(v.texture.is_some() && v.problem.is_some(), "{:?}", v.problem);
        cams.keep_only(&[]);
    }

    #[test]
    fn a_layout_cannot_make_this_computer_call_another_one() {
        let ctx = egui::Context::default();
        // 192.0.2.1 is reserved for documentation. Nothing is sent to it either way.
        let v = Cameras::new(false).view(&ctx, "http://192.0.2.1/stream", 15.0);
        assert!(v.problem.unwrap().contains("--allow-remote-cameras"));
        for other in ["rtsp://127.0.0.1/x", "https://127.0.0.1/x", "file:///etc/passwd"] {
            let v = Cameras::new(true).view(&ctx, other, 15.0);
            assert!(v.texture.is_none() && v.problem.is_some(), "{other}");
        }
    }

    #[test]
    fn a_file_is_shown_reread_when_rewritten_and_missed_when_it_goes() {
        let path = std::env::temp_dir().join(format!("downrange-camera-test-{}.png", std::process::id()));
        std::fs::write(&path, encoded(image::ImageFormat::Png, 10)).unwrap();
        let source = path.to_string_lossy().to_string();
        let ctx = egui::Context::default();
        let mut cams = Cameras::new(false);
        let v = wait(&mut cams, &ctx, &source, |v| v.texture.is_some());
        assert!(v.texture.is_some() && v.problem.is_none());
        // Half a file, as a writer caught mid-frame would leave it: reported, last frame kept.
        let whole = encoded(image::ImageFormat::Png, 200);
        std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        let v = wait(&mut cams, &ctx, &source, |v| v.problem.is_some());
        assert!(v.texture.is_some() && v.problem.is_some());
        std::fs::remove_file(&path).unwrap();
        let v = wait(&mut cams, &ctx, &source, |v| {
            v.problem.as_deref().is_some_and(|p| p.contains("downrange-camera-test"))
        });
        assert!(v.problem.is_some());
        assert!(load_image(&ctx, &source).is_err());
    }
}

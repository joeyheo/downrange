//! The browser side of the console in a tab: start-up, the page's address, the browser's
//! storage, files in and out, and the serial port. The console itself, and the daemon it
//! reads, are the same code as on a computer (`downrange_ui::intab`).
//!
//! What is kept in this browser: the workspaces opened here, with any layout and limits saved
//! in them, and the text of an imported CSV of up to 2 MB so it can replay again. Nothing is
//! sent anywhere. Clearing the site's data in the browser removes all of it.

use std::sync::Mutex;

use eframe::wasm_bindgen::{JsCast as _, JsValue};
use eframe::web_sys;
use eframe::{egui, wasm_bindgen};

use downrange_ui::intab::Workspace;

/// A phone-sized window: under 760 CSS pixels wide.
pub fn narrow() -> bool {
    web_sys::window()
        .and_then(|w| w.inner_width().ok())
        .and_then(|v| v.as_f64())
        .is_some_and(|w| w < 760.0)
}

/// Shown inside another page (`?embed` in the address), as the website's templates are: the
/// console fits its frame like a screenshot, and nothing is kept in this browser's storage.
pub fn embedded() -> bool {
    web_sys::window()
        .and_then(|w| w.location().search().ok())
        .is_some_and(|q| q.trim_start_matches('?').split('&').any(|p| p == "embed"))
}

/// `?embed&start=120`: open the data this many seconds in, caught up quickly, so a demo shows
/// the run under way. Only when embedded.
pub fn start_at_s() -> Option<f64> {
    let q = web_sys::window()?.location().search().ok()?;
    q.trim_start_matches('?')
        .split('&')
        .find_map(|p| p.strip_prefix("start="))
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 86_400.0)
}

/// Starts the app in the page's `<canvas id="downrange">`.
pub fn start(app: impl FnOnce(&eframe::CreationContext<'_>) -> Box<dyn eframe::App> + 'static) {
    let options = eframe::WebOptions::default();
    wasm_bindgen_futures::spawn_local(async move {
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("downrange"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("the page has a <canvas id=\"downrange\">");
        let started = eframe::WebRunner::new().start(canvas, options, Box::new(|cc| Ok(app(cc)))).await;
        if let Err(e) = started {
            web_sys::console::error_1(&e);
        }
    });
}

/// The part of the address after `#`: which workspace is open, so a reload or a link opens it.
pub fn hash() -> String {
    web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .map(|h| h.trim_start_matches('#').to_string())
        .unwrap_or_default()
}

pub fn set_hash(h: &str) {
    if let Some(w) = web_sys::window() {
        let _ = w.location().set_hash(h);
    }
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

const PREFIX: &str = "downrange/v1/";
const INDEX: &str = "downrange/v1/index";
/// Largest CSV kept so an import can replay after a reload. Browsers give a site about 5 MB.
pub const MAX_KEPT_CSV: usize = 2 << 20;

fn get(key: &str) -> Option<String> {
    storage()?.get_item(key).ok().flatten()
}

fn set(key: &str, value: &str) -> Result<(), String> {
    let s = storage().ok_or("this browser has no storage for this page (a private window can do this)")?;
    s.set_item(key, value)
        .map_err(|_| "the browser refused to store it: its storage for this page is full or turned off".to_string())
}

fn remove(key: &str) {
    if let Some(s) = storage() {
        let _ = s.remove_item(key);
    }
}

fn index() -> Vec<String> {
    get(INDEX)
        .map(|t| t.lines().map(str::to_string).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

/// Keep a workspace in this browser, newest first in the list.
pub fn save(ws: &Workspace) -> Result<(), String> {
    let text = toml::to_string(ws).map_err(|e| e.to_string())?;
    set(&format!("{PREFIX}ws/{}", ws.key), &text)?;
    let mut keys = index();
    keys.retain(|k| *k != ws.key);
    keys.insert(0, ws.key.clone());
    keys.truncate(24);
    set(INDEX, &keys.join("\n"))
}

pub fn load(key: &str) -> Option<Workspace> {
    toml::from_str(&get(&format!("{PREFIX}ws/{key}"))?).ok()
}

/// Workspaces kept in this browser, newest first.
pub fn saved() -> Vec<Workspace> {
    index().iter().filter_map(|k| load(k)).collect()
}

/// Take a workspace, and its kept data, off this browser.
pub fn forget(key: &str) {
    remove(&format!("{PREFIX}ws/{key}"));
    remove(&format!("{PREFIX}csv/{key}"));
    let mut keys = index();
    keys.retain(|k| k != key);
    let _ = set(INDEX, &keys.join("\n"));
}

/// Keep an imported CSV's text, so the import replays after a reload. Returns false if it is
/// too big to keep.
pub fn keep_csv(key: &str, name: &str, text: &str) -> bool {
    text.len() <= MAX_KEPT_CSV && set(&format!("{PREFIX}csv/{key}"), &format!("{name}\n{text}")).is_ok()
}

/// The CSV kept for a workspace: its file name and text.
pub fn kept_csv(key: &str) -> Option<(String, String)> {
    let t = get(&format!("{PREFIX}csv/{key}"))?;
    let (name, text) = t.split_once('\n')?;
    Some((name.into(), text.into()))
}

const ASRUN_INDEX: &str = "downrange/v1/asrun-index";

/// Add lines to an as-run record kept in this browser. The newest 20 records are kept.
pub fn keep_asrun(name: &str, lines: &[String]) -> Result<(), String> {
    let key = format!("{PREFIX}asrun/{name}");
    let mut text = get(&key).unwrap_or_default();
    for l in lines {
        text.push_str(l);
        text.push('\n');
    }
    set(&key, &text)?;
    let mut names: Vec<String> = get(ASRUN_INDEX).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    if !names.iter().any(|n| n == name) {
        names.insert(0, name.to_string());
        for old in names.drain(20.min(names.len())..) {
            remove(&format!("{PREFIX}asrun/{old}"));
        }
        set(ASRUN_INDEX, &names.join("\n"))?;
    }
    Ok(())
}

/// As-run records kept in this browser, newest first: name and text.
pub fn kept_asruns() -> Vec<(String, String)> {
    get(ASRUN_INDEX)
        .map(|t| {
            t.lines()
                .filter_map(|n| Some((n.to_string(), get(&format!("{PREFIX}asrun/{n}"))?)))
                .collect()
        })
        .unwrap_or_default()
}

pub fn forget_asrun(name: &str) {
    remove(&format!("{PREFIX}asrun/{name}"));
    let names: Vec<String> = get(ASRUN_INDEX)
        .map(|t| t.lines().filter(|n| *n != name).map(str::to_string).collect())
        .unwrap_or_default();
    let _ = set(ASRUN_INDEX, &names.join("\n"));
}

/// Give the person a file: the browser saves it to their downloads.
pub fn download(name: &str, bytes: &[u8], mime: &str) -> Result<(), String> {
    let fail = |_| format!("the browser would not make {name}");
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts).map_err(fail)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(fail)?;
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a").map_err(fail)?.dyn_into().map_err(|_| "no link".to_string())?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    let _ = web_sys::Url::revoke_object_url(&url);
    Ok(())
}

/// A file the person picked or dropped: its name, and its bytes or why they couldn't be read.
pub type Arrived = (String, Result<Vec<u8>, String>);

/// Files picked or dropped, read and waiting to be opened.
static ARRIVED: Mutex<Vec<Arrived>> = Mutex::new(Vec::new());

/// Files picked or dropped since the last call.
pub fn arrived() -> Vec<Arrived> {
    std::mem::take(&mut *ARRIVED.lock().unwrap())
}

/// Read files dropped on the page. They are read in the background and turn up in `arrived`.
pub fn take_dropped(ctx: &egui::Context) {
    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
    for f in dropped {
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let name = f
                .path()
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into());
            let bytes = f.bytes_async().await;
            ARRIVED.lock().unwrap().push((name, bytes));
            ctx.request_repaint();
        });
    }
}

/// Ask for a file with the browser's own file picker. It turns up in `arrived`.
pub fn pick_file(ctx: &egui::Context) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Ok(input) = doc.create_element("input").map(|e| e.unchecked_into::<web_sys::HtmlInputElement>()) else {
        return;
    };
    input.set_type("file");
    input.set_accept(".csv,.tsv,.txt,.mcap,.toml");
    let picked = input.clone();
    let ctx = ctx.clone();
    let on_change = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
        let Some(file) = picked.files().and_then(|l| l.get(0)) else { return };
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let name = file.name();
            let bytes = wasm_bindgen_futures::JsFuture::from(file.array_buffer())
                .await
                .map(|b| js_sys::Uint8Array::new(&b).to_vec())
                .map_err(|_| format!("the browser could not read {name}"));
            ARRIVED.lock().unwrap().push((name, bytes));
            ctx.request_repaint();
        });
    });
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    // The picker can be opened only once; the closure lives as long as the page.
    on_change.forget();
    input.click();
}

/// The serial port, through the Web Serial API. `app.html` holds the small piece of script
/// that opens the port and splits what arrives into lines; this side reads those lines.
/// Chrome, Edge and Opera have Web Serial. Firefox and Safari don't.
pub mod serial {
    use super::*;

    fn shim() -> Option<JsValue> {
        let w = web_sys::window()?;
        js_sys::Reflect::get(&w, &JsValue::from_str("downrangeSerial"))
            .ok()
            .filter(|v| v.is_object())
    }

    pub fn supported() -> bool {
        web_sys::window().is_some_and(|w| js_sys::Reflect::has(&w.navigator(), &JsValue::from_str("serial")).unwrap_or(false)) && shim().is_some()
    }

    fn call(name: &str, args: &[JsValue]) {
        let Some(s) = shim() else { return };
        let Ok(f) = js_sys::Reflect::get(&s, &JsValue::from_str(name)) else {
            return;
        };
        let Ok(f) = f.dyn_into::<js_sys::Function>() else { return };
        let _ = f.apply(&s, &args.iter().collect::<js_sys::Array>());
    }

    /// Ask the browser for a port and open it. The browser shows its own list of ports, and
    /// the person picks one; this page never sees ports it wasn't given. `binary`: read bytes
    /// with [`chunks`], for a device; otherwise text with [`lines`].
    pub fn open(baud: u32, binary: bool) {
        call("open", &[JsValue::from_f64(baud as f64), JsValue::from_bool(binary)]);
    }

    /// Bytes read since the last call, in the chunks they came in. Binary ports only.
    pub fn chunks() -> Vec<Vec<u8>> {
        let Some(s) = shim() else { return Vec::new() };
        let Ok(arr) = js_sys::Reflect::get(&s, &JsValue::from_str("chunks")) else {
            return Vec::new();
        };
        let Ok(arr) = arr.dyn_into::<js_sys::Array>() else { return Vec::new() };
        let out = arr
            .iter()
            .filter_map(|v| v.dyn_into::<js_sys::Uint8Array>().ok())
            .map(|a| a.to_vec())
            .collect();
        arr.set_length(0);
        out
    }

    pub fn close() {
        call("close", &[]);
    }

    /// Lines read since the last call.
    pub fn lines() -> Vec<String> {
        let Some(s) = shim() else { return Vec::new() };
        let Ok(arr) = js_sys::Reflect::get(&s, &JsValue::from_str("lines")) else {
            return Vec::new();
        };
        let Ok(arr) = arr.dyn_into::<js_sys::Array>() else { return Vec::new() };
        let out = arr.iter().filter_map(|v| v.as_string()).collect();
        arr.set_length(0);
        out
    }

    /// What the port is doing, in words: "", "open", "closed", or an error.
    pub fn status() -> String {
        shim()
            .and_then(|s| js_sys::Reflect::get(&s, &JsValue::from_str("status")).ok())
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    }
}

/// A file from the site that serves the page, by its address relative to the page.
enum Fetch {
    Pending,
    Done(Vec<u8>),
    /// Handed over, or failed: asking again gives nothing.
    Gone,
}

thread_local! {
    static FETCHED: std::cell::RefCell<std::collections::HashMap<String, Fetch>> = Default::default();
}

/// The bytes at `url`, fetched once from the page's own site. `None` while the fetch is under
/// way (the window repaints when it ends), `Some(None)` if it failed or was already handed
/// over, `Some(Some(bytes))` once, when it arrives. Used for map tiles, which are too many to
/// build into the program.
pub fn fetched(ctx: &egui::Context, url: &str) -> Option<Option<Vec<u8>>> {
    let state = FETCHED.with(|m| {
        let mut m = m.borrow_mut();
        match m.get_mut(url) {
            Some(Fetch::Pending) => Some(None),
            Some(f @ Fetch::Done(_)) => match std::mem::replace(f, Fetch::Gone) {
                Fetch::Done(b) => Some(Some(Some(b))),
                _ => Some(Some(None)),
            },
            Some(Fetch::Gone) => Some(Some(None)),
            None => {
                m.insert(url.to_string(), Fetch::Pending);
                None
            }
        }
    });
    match state {
        Some(Some(b)) => Some(b),
        Some(None) => None,
        None => {
            let (url, ctx) = (url.to_string(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let got = http_get(&url).await.ok();
                FETCHED.with(|m| m.borrow_mut().insert(url, got.map(Fetch::Done).unwrap_or(Fetch::Gone)));
                ctx.request_repaint();
            });
            None
        }
    }
}

async fn http_get(url: &str) -> Result<Vec<u8>, JsValue> {
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(url)).await?.dyn_into()?;
    if !resp.ok() {
        return Err(JsValue::from_str("not found"));
    }
    let buf = JsFuture::from(resp.array_buffer()?).await?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

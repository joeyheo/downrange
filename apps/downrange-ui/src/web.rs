//! The console in a browser tab. There is no daemon here: the tab plays a recorded stream of
//! one of the templates, so the start screen, plots, sequence, clocks and procedure are the
//! real ones, running on recorded data. Live input in the tab comes later.

use eframe::wasm_bindgen::JsCast as _;
use eframe::web_sys;

use downrange_ui::link::Link;

/// The rocket template's pages, and the daemon stream it produced over 150 s.
pub const LAYOUT: &str = include_str!("../../../templates/rocket/layout.toml");
const STREAM: &[u8] = include_bytes!("../../../site/rocket.drstream");

pub fn link() -> Link {
    Link::replay("recorded flight".into(), STREAM, 1 << 18)
}

/// A phone-sized window: under 760 CSS pixels wide.
pub fn narrow() -> bool {
    web_sys::window()
        .and_then(|w| w.inner_width().ok())
        .and_then(|v| v.as_f64())
        .is_some_and(|w| w < 760.0)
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

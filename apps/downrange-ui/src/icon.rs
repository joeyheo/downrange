//! The window icon: the same mark as the website, drawn by scripts/make-icons.py.

use eframe::egui;
use std::sync::{Arc, OnceLock};

const PNG: &[u8] = include_bytes!("../../../packaging/icon/downrange-256.png");

/// The icon for every window, decoded once. `None` only if the built-in PNG can't be read,
/// which the test below rules out.
pub fn window_icon() -> Option<Arc<egui::IconData>> {
    static ICON: OnceLock<Option<Arc<egui::IconData>>> = OnceLock::new();
    ICON.get_or_init(|| {
        let img = image::load_from_memory(PNG).ok()?.to_rgba8();
        Some(Arc::new(egui::IconData {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        }))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_decodes() {
        let icon = super::window_icon().expect("built-in icon decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}

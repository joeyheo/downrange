//! The app's fonts: Inter for text, IBM Plex Mono for numbers, Funnel Display for the name on
//! the start screen. The same ones the website uses. egui's own fonts stay behind them for
//! anything these don't cover, such as emoji.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const PLEX_MONO: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");
const FUNNEL: &[u8] = include_bytes!("../assets/fonts/FunnelDisplay-Medium.ttf");

/// The family for display type: the name on the start screen.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("inter".into(), FontData::from_static(INTER).into());
    fonts.font_data.insert("plex-mono".into(), FontData::from_static(PLEX_MONO).into());
    fonts.font_data.insert("funnel".into(), FontData::from_static(FUNNEL).into());
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(0, "inter".into());
    }
    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        list.insert(0, "plex-mono".into());
    }
    let mut chain = vec!["funnel".to_string(), "inter".to_string()];
    chain.extend(fallback);
    fonts.families.insert(display(), chain);
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_built_in_fonts_parse() {
        for bytes in [super::INTER, super::PLEX_MONO, super::FUNNEL] {
            assert!(skrifa::FontRef::from_index(bytes, 0).is_ok());
        }
    }
}

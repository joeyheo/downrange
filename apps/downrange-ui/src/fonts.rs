//! The app's fonts: Inter for text, IBM Plex Mono for numbers, Funnel Display for the name on
//! the start screen. The same ones the website uses. Inter stands behind the other two for any
//! character they don't have. egui's own fonts (Ubuntu Light and Hack) aren't built in: Inter
//! covers more than either, and leaving them out takes 670 KB off every build and the browser
//! download. Characters none of these have, such as Hangul, come from the computer's own fonts.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const PLEX_MONO: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");
const FUNNEL: &[u8] = include_bytes!("../assets/fonts/FunnelDisplay-Medium.ttf");

/// The family for display type: the name on the start screen.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

pub fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert("inter".into(), FontData::from_static(INTER).into());
    fonts.font_data.insert("plex-mono".into(), FontData::from_static(PLEX_MONO).into());
    fonts.font_data.insert("funnel".into(), FontData::from_static(FUNNEL).into());
    fonts.families.insert(FontFamily::Proportional, vec!["inter".into()]);
    fonts.families.insert(FontFamily::Monospace, vec!["plex-mono".into(), "inter".into()]);
    fonts.families.insert(display(), vec!["funnel".into(), "inter".into()]);
    fonts
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_built_in_fonts_parse() {
        for bytes in [super::INTER, super::PLEX_MONO, super::FUNNEL] {
            assert!(skrifa::FontRef::from_index(bytes, 0).is_ok());
        }
    }

    /// Every character the app writes itself has a glyph in the fonts it ships, except Hangul,
    /// which the computer's fonts supply. Inter is the fallback for all three families.
    #[test]
    fn the_app_s_own_text_needs_no_other_font() {
        use skrifa::MetadataProvider;
        let inter = skrifa::FontRef::from_index(super::INTER, 0).unwrap();
        let map = inter.charmap();
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            for c in std::fs::read_to_string(&path).unwrap().chars() {
                let hangul = ('\u{AC00}'..='\u{D7A3}').contains(&c) || ('\u{3130}'..='\u{318F}').contains(&c);
                if !c.is_ascii() && !hangul && map.map(c).is_none() && !missing.contains(&c) {
                    missing.push(c);
                }
            }
        }
        assert!(missing.is_empty(), "no glyph in Inter for {missing:?}");
    }
}

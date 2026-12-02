//! The app's fonts. B612 for text and numbers: the family Airbus had designed and tested for
//! cockpit screens, for reading data at a glance in poor conditions. Its digits all have the
//! same width, so figures line up in columns without the wide gaps a monospaced "." or ":"
//! leaves; the "monospace" family is B612 for that reason, and lists line up by measured
//! columns, not by padding with spaces. B612 Bold carries titles and large readouts. Funnel Display sets the name on the start screen.
//! Inter stands behind all of them for any character they don't have. egui's own fonts
//! (Ubuntu Light and Hack) aren't built in. Characters none of these have, such as Hangul,
//! come from the computer's own fonts.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};

const B612: &[u8] = include_bytes!("../assets/fonts/B612-Regular.ttf");
const B612_BOLD: &[u8] = include_bytes!("../assets/fonts/B612-Bold.ttf");
const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const FUNNEL: &[u8] = include_bytes!("../assets/fonts/FunnelDisplay-Medium.ttf");

/// The family for display type: the name on the start screen.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

/// Bold text: widget titles and headings.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Bold figures: large readouts.
pub fn mono_bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    for (name, bytes) in [("b612", B612), ("b612-bold", B612_BOLD), ("inter", INTER), ("funnel", FUNNEL)] {
        fonts.font_data.insert(name.into(), FontData::from_static(bytes).into());
    }
    fonts.families.insert(FontFamily::Proportional, vec!["b612".into(), "inter".into()]);
    fonts.families.insert(FontFamily::Monospace, vec!["b612".into(), "inter".into()]);
    fonts.families.insert(bold(), vec!["b612-bold".into(), "inter".into()]);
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
        for bytes in [super::B612, super::B612_BOLD, super::INTER, super::FUNNEL] {
            assert!(skrifa::FontRef::from_index(bytes, 0).is_ok());
        }
    }

    /// Every character the app writes itself has a glyph in the fonts it ships, except Hangul,
    /// which the computer's fonts supply. Inter is the fallback for every family.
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

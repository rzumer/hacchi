//! The fonts for the characters that those of egui lack, such as Japanese ones.

use egui::epaint::text::{FallbackRequest, FontInsert};
use egui::{Context, FontData};
use egui_system_font_provider::SystemFontProvider;
use std::sync::Arc;

/// Has the interface look for missing characters in the fonts of the system, then in the Japanese one that comes with
/// the program. The files are only read once a character is missing.
pub fn add_fallbacks(ctx: &Context) {
    // Many characters have a different shape in Japanese than in Chinese.
    let system = SystemFontProvider::new().with_locale(Some("ja"));
    ctx.set_font_providers(vec![Arc::new(system), Arc::new(included_font)]);
}

/// Returns the font that comes with the program, whatever the character. It has all characters of the JIS X 0208
/// standard except ‖, −, ¢, £, ¬ and Å.
pub fn included_font(_: &FallbackRequest) -> Option<FontInsert> {
    let data = FontData::from_static(include_bytes!("../fonts/Kosugi-Regular.ttf"));
    Some(FontInsert { name: "Kosugi".to_string(), data, families: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::FontId;

    /// Japanese file names and the Japanese texts of the interface can be displayed without a font of the system.
    #[test]
    fn included_characters() {
        let name = "日本語のファイル名（１）、ﾃｰﾌﾟ・纊.d88";
        let texts = include_str!("texts/japanese.rs");
        let context = Context::default();
        context.add_font_provider(Arc::new(included_font));
        let mut output = context.run_ui(Default::default(), |ui| {
            for character in name.chars().chain(texts.chars()).filter(|c| !c.is_ascii()) {
                let has_glyph =
                    ui.fonts_mut(|fonts| fonts.has_glyph(&FontId::default(), character));
                assert!(has_glyph, "{character}");
            }
        });
        output.textures_delta.clear();
    }
}

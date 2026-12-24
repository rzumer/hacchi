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

    /// Japanese file names can be displayed on a system without Japanese fonts.
    #[test]
    fn included_characters() {
        let name = "日本語のファイル名（１）、ﾃｰﾌﾟ・纊.d88";
        for has_font in [false, true] {
            let context = Context::default();
            if has_font {
                context.add_font_provider(Arc::new(included_font));
            }
            let mut output = context.run_ui(Default::default(), |ui| {
                let has_glyphs = ui.fonts_mut(|fonts| fonts.has_glyphs(&FontId::default(), name));
                assert_eq!(has_font, has_glyphs);
            });
            output.textures_delta.clear();
        }
    }
}

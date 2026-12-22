//! The paper of the printer, which is drawn dot by dot and saved as a PDF document.

mod pdf;

use eframe::egui::{self, pos2, vec2, Color32, Rect, Ui};
use hacchi::printer::{CharacterSet, FormLength, Mark, Model, Pc8023, Script, Strike};
use std::collections::BTreeMap;

/// Returns the character of Unicode that is nearest to that of a code in the given character set.
///
/// The character set of the PC-8023 is that of the PC-8001: JIS X 0201, which is ASCII with a yen sign in place of
/// the backslash and katakana from A1h to DFh, with graphic characters around the katakana. The PC-8023A-C has Greek
/// letters and signs in place of the katakana. The country replaces some of the characters of ASCII.
fn character(character_set: CharacterSet, code: u8) -> Option<char> {
    const BLOCKS: [char; 32] = [
        '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '┼', '┴', '┬',
        '┤', '├', '▔', '─', '│', '▕', '┌', '┐', '└', '┘', '╭', '╮', '╰', '╯',
    ];
    const SIGNS: [char; 24] = [
        '═', '╞', '╪', '╡', '◢', '◣', '◥', '◤', '♠', '♥', '♦', '♣', '●', '○', '╱', '╲', '╳', '円',
        '年', '月', '日', '時', '分', '秒',
    ];
    // The Greek letters and signs of codes A1h to DFh, of which some are raised and have no character of their own.
    // That of DBh is a ring with a tail, where NEC's table has a small circle (PC-8023A-C User's Manual, p. 65).
    const GREEK: &str = "≥·*≤/˙↑½↓←→⁺⁽⁾¼∞³γ⁴⁵⁶ερσψΩΓοδκΣανΔβξηθ¹±υπΛ²⊕⁻τ¢ω≈√⁷⁸⁹ιφ≠χ°⁰ζλμ";
    // The dashed lines of codes F1h to F7h, by the solid ones of the same shapes.
    const DASHES: [char; 7] = ['┄', '┆', '┴', '┬', '┤', '├', '┼'];
    // The hiragana of codes A6h to DDh, in the order of the katakana, with a place for the long vowel mark.
    const CHARACTERS: &str =
        "をぁぃぅぇぉゃゅょっーあいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほ\
                              まみむめもやゆよらりるれろわん";
    if let Some(character) = character_set.country.character(code) {
        return Some(character);
    }
    match (character_set.model, character_set.script, code) {
        (_, _, 0x20..=0x7E) => Some(char::from(code)),
        (_, _, 0x80..=0x9F) => Some(BLOCKS[usize::from(code - 0x80)]),
        (_, Script::Hiragana, _) if Pc8023::HIRAGANA.contains(&code) => {
            CHARACTERS.chars().nth(usize::from(code - Pc8023::HIRAGANA.start()))
        }
        (_, Script::Greek, 0xA1..=0xDF) => GREEK.chars().nth(usize::from(code - 0xA1)),
        // Unicode has the katakana of JIS X 0201 in the same order, as its halfwidth forms.
        (_, _, 0xA1..=0xDF) => char::from_u32(0xFF61 + u32::from(code - 0xA1)),
        (Model::Pc8023A_C, _, 0xF1..=0xF7) => Some(DASHES[usize::from(code - 0xF1)]),
        (_, _, 0xE0..=0xF7) => Some(SIGNS[usize::from(code - 0xE0)]),
        _ => None,
    }
}

/// The width of a sheet in inches. The printer takes paper of up to 10 inches, and prints lines of 8 inches.
const SHEET_WIDTH: f32 = 8.5;
/// The space drawn between two sheets, in inches, to show the perforations between them.
const SHEET_GAP: f32 = 0.25;
/// Where the printer begins to print on the first sheet, in inches from its left and top edges.
const LEFT_MARGIN: f32 = (SHEET_WIDTH - 8.0) / 2.0;
const TOP_MARGIN: f32 = 0.25;
/// The distance between two pins in inches.
const PIN_SPACING: f32 = Strike::PIN_SPACING as f32 / Pc8023::FEED_UNITS_PER_INCH as f32;
/// The diameter of a dot in inches. The ink spreads beyond the pin: dots measure from 1/75 to 1/46 inch in scans of
/// what these printers printed, and those of neighboring pins join in solid shapes.
const DOT_SIZE: f32 = 1.25 * PIN_SPACING;

/// Returns the height of a sheet in inches, which is that of a form with lines of 1/6 inch.
fn sheet_height(form_length: FormLength) -> i32 {
    form_length as i32 / 6
}

/// Returns the position of the center of each dot of a strike, in inches from the left and top edges of the first
/// sheet.
fn dots(strike: &Strike) -> impl Iterator<Item = (f32, f32)> + '_ {
    let x = LEFT_MARGIN + strike.x as f32 / Pc8023::UNITS_PER_INCH as f32 + PIN_SPACING / 2.0;
    let y = TOP_MARGIN + strike.y as f32 / Pc8023::FEED_UNITS_PER_INCH as f32 + PIN_SPACING / 2.0;
    let pins = (0..9).filter(|pin| strike.pins >> pin & 1 != 0);
    pins.map(move |pin| (x, y + pin as f32 * PIN_SPACING))
}

/// A strip of the picture of the paper, which is as wide as the sheet.
struct Band {
    /// The brightness of each pixel.
    pixels: Vec<u8>,
    /// The picture, then copies of it that are each half as large as the previous one, known as mipmaps. The thin lines
    /// of the picture would break up if the graphics card reduced it by more than half at once, and egui does not make
    /// these copies itself when it draws through wgpu.
    textures: Vec<egui::TextureHandle>,
    is_changed: bool,
}

/// What the printer has printed since its paper was last torn off.
pub struct Paper {
    marks: Vec<Mark>,
    /// How far down the marks go from where the printer makes them, in [`Pc8023::FEED_UNITS_PER_INCH`].
    offset: i32,
    /// The picture of the paper in strips, by their number from the top of the first sheet.
    bands: BTreeMap<i32, Band>,
}

impl Paper {
    /// The number of pixels of the picture per inch.
    const RESOLUTION: f32 = 240.0;
    const WIDTH: usize = (SHEET_WIDTH * Self::RESOLUTION) as usize;
    /// The height of a strip in pixels, which is 1 inch.
    const BAND_HEIGHT: usize = Self::RESOLUTION as usize;
    /// How many times the width and the height of a strip can be halved.
    const REDUCTIONS: usize = 3;
    /// How much of the light a dot takes away where the ribbon struck the paper.
    const INK: f32 = 0.9;

    pub fn new() -> Self {
        Self { marks: vec![], offset: 0, bands: BTreeMap::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Tears the paper off, which leaves a blank sheet.
    pub fn clear(&mut self) {
        self.marks.clear();
        self.offset = 0;
        self.bands.clear();
    }

    /// Moves the marks that follow to the first blank sheet after the others, unless the paper is blank. The first of
    /// them, whose position is given, stays where it is on its sheet.
    ///
    /// This is for a printer that takes the place of another one, as its marks would cover the others. All sheets have
    /// the length of the forms of the new printer. If those of the other one had another length, what it has printed
    /// is divided into sheets differently, but none of it is lost.
    pub fn start_sheet(&mut self, y: i32, form_length: FormLength) {
        let sheet = sheet_height(form_length);
        let top = TOP_MARGIN + y as f32 / Pc8023::FEED_UNITS_PER_INCH as f32;
        self.offset = self.bands.keys().next_back().map_or(0, |last_band| {
            let sheets = last_band.div_euclid(sheet) + 1 - (top / sheet as f32).floor() as i32;
            sheets * sheet * Pc8023::FEED_UNITS_PER_INCH as i32
        });
    }

    /// Adds marks that the printer has made.
    pub fn extend(&mut self, marks: impl IntoIterator<Item = Mark>) {
        marks.into_iter().for_each(|mark| self.add(mark));
    }

    fn add(&mut self, mut mark: Mark) {
        mark.y += self.offset;
        for strike in mark.strikes() {
            for (x, y) in dots(&strike) {
                self.draw_dot(x * Self::RESOLUTION, y * Self::RESOLUTION);
            }
        }
        self.marks.push(mark);
    }

    /// Darkens the pixels that a dot covers, whose center is given in pixels.
    fn draw_dot(&mut self, center_x: f32, center_y: f32) {
        let radius = DOT_SIZE * Self::RESOLUTION / 2.0;
        let range =
            |center: f32| (center - radius).floor() as i32..=(center + radius).ceil() as i32;
        for y in range(center_y) {
            let band =
                self.bands.entry(y.div_euclid(Self::BAND_HEIGHT as i32)).or_insert_with(|| Band {
                    pixels: vec![u8::MAX; Self::WIDTH * Self::BAND_HEIGHT],
                    textures: vec![],
                    is_changed: true,
                });
            band.is_changed = true;
            let row = y.rem_euclid(Self::BAND_HEIGHT as i32) as usize * Self::WIDTH;
            for x in range(center_x).filter(|x| (0..Self::WIDTH as i32).contains(x)) {
                // The part of the pixel that the dot covers, from the distance between their centers.
                let distance = (x as f32 + 0.5 - center_x).hypot(y as f32 + 0.5 - center_y);
                let cover = (radius + 0.5 - distance).clamp(0.0, 1.0);
                let pixel = &mut band.pixels[row + x as usize];
                *pixel = (f32::from(*pixel) * (1.0 - Self::INK * cover)) as u8;
            }
        }
    }

    /// Draws the paper in sheets of the given length, from the first one to the end of the last one that has marks, as
    /// large as a sheet fits in the width of the given area and in the given height, and in the middle of the area.
    pub fn show(&mut self, ui: &mut Ui, height: f32, form_length: FormLength) {
        // The number of bands of a sheet, as each one is 1 inch high.
        let sheet = sheet_height(form_length);
        let sheet_size = vec2(Self::WIDTH as f32, sheet as f32 * Self::RESOLUTION);
        let scale = (ui.available_width() / sheet_size.x).min(height / sheet_size.y);
        let band_height = Self::BAND_HEIGHT as f32 * scale;
        let gap = SHEET_GAP * Self::RESOLUTION * scale;
        // The sheets from the first one that has marks, or the one where the printer began, to the last one.
        let first_band = self.bands.keys().next().copied().unwrap_or(0).min(0);
        let last_band = self.bands.keys().next_back().copied().unwrap_or(0);
        let (first, last) = (first_band.div_euclid(sheet), last_band.div_euclid(sheet));
        let sheets = (last - first + 1) as f32;
        // The top of a band, from the top of the paper.
        let band_top = |band: i32| {
            let offset = band - first * sheet;
            offset as f32 * band_height + offset.div_euclid(sheet) as f32 * gap
        };

        let size = vec2(ui.available_width(), sheets * sheet_size.y * scale + (sheets - 1.0) * gap);
        let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let area = Rect::from_center_size(area.center(), vec2(sheet_size.x * scale, area.height()));
        for number in first..=last {
            let top = area.top() + band_top(number * sheet);
            let rect = Rect::from_min_size(pos2(area.left(), top), sheet_size * scale);
            ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
        }

        // The two copies of the picture whose sizes are nearest to that on the screen are blended.
        let height = band_height * ui.pixels_per_point();
        let reduction = (Self::BAND_HEIGHT as f32 / height).log2();
        let reduction = reduction.clamp(0.0, Self::REDUCTIONS as f32);
        for (number, band) in &mut self.bands {
            let top = area.top() + band_top(*number);
            let rect = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), band_height));
            if !ui.is_rect_visible(rect) {
                continue;
            }
            if std::mem::take(&mut band.is_changed) {
                let reductions = (0..=Self::REDUCTIONS).map(|reduction| {
                    // Each pixel is the average of a square of the picture.
                    let side = 1 << reduction;
                    let [width, height] = [Self::WIDTH / side, Self::BAND_HEIGHT / side];
                    let average = |index: usize| {
                        let (x, y) = (index % width * side, index / width * side);
                        let rows = band.pixels.chunks(Self::WIDTH).skip(y).take(side);
                        let square = rows.flat_map(|row| &row[x..x + side]);
                        let sum: usize = square.map(|pixel| usize::from(*pixel)).sum();
                        ((sum + side * side / 2) / (side * side)) as u8
                    };
                    let pixels = (0..width * height).map(average);
                    let image = egui::ColorImage::from_gray_iter([width, height], pixels);
                    ui.ctx().load_texture("paper", image, egui::TextureOptions::LINEAR)
                });
                band.textures = reductions.collect();
            }
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let layers = [(reduction.ceil(), 1.0), (reduction.floor(), 1.0 - reduction.fract())];
            for (reduction, opacity) in layers {
                let texture = band.textures[reduction as usize].id();
                ui.painter().image(texture, rect, uv, Color32::WHITE.gamma_multiply(opacity));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::printer::{Configuration, Shape};

    pub(super) fn mark(shape: Shape, column: u32, y: i32) -> Mark {
        Mark {
            shape,
            character_set: Configuration::default().into(),
            x: column * 816,
            y,
            dot_width: 102,
            is_enlarged: false,
            is_enhanced: false,
            is_underlined: false,
            is_proportional: false,
        }
    }

    /// The marks of another printer begin on the first blank sheet, at the same place on it. A blank paper stays as it
    /// is, even if the printer has fed it past its first sheets.
    #[test]
    fn other_printers() {
        const INCH: i32 = Pc8023::FEED_UNITS_PER_INCH as i32;
        let mut paper = Paper::new();
        let mut print = |y: i32, form_length| {
            paper.start_sheet(y, form_length);
            paper.extend([mark(Shape::Dots(1), 0, y), mark(Shape::Dots(1), 0, y + INCH)]);
            paper.marks[paper.marks.len() - 2].y
        };
        assert_eq!(23 * INCH, print(23 * INCH, FormLength::Lines66));
        for sheet in 3..6 {
            assert_eq!((11 * sheet + 1) * INCH, print(INCH, FormLength::Lines66));
        }
        // The printer of a state is on its third sheet.
        assert_eq!((11 * 6 + 2) * INCH, print((11 * 2 + 2) * INCH, FormLength::Lines66));
        // The last marks are 69 inches from the top, which is on the sixth sheet of 12 inches.
        assert_eq!(12 * 6 * INCH, print(0, FormLength::Lines72));

        paper.clear();
        paper.extend([mark(Shape::Dots(1), 0, INCH)]);
        assert_eq!(INCH, paper.marks[0].y);
    }

    #[test]
    fn characters() {
        let text = |character_set, codes: &[u8]| -> String {
            codes.iter().filter_map(|code| character(character_set, *code)).collect()
        };
        let codes = [b'A', b'\\', 0x87, 0xB1, 0xE8, 0xF1, 0xFF];
        let japanese = CharacterSet::from(Configuration::default());
        let western = CharacterSet::from(Configuration::from(Model::Pc8023A_C));
        assert_eq!("A¥█ｱ♠円", text(japanese, &codes));
        assert_eq!("A\\█³♠┄", text(western, &codes));

        let hiragana = CharacterSet { script: Script::Hiragana, ..japanese };
        assert_eq!("A･をーあんﾞ", text(hiragana, &[b'A', 0xA5, 0xA6, 0xB0, 0xB1, 0xDD, 0xDE]));
        let greek = [0xA1, 0xC0, 0xDA, 0xDB, 0xDC, 0xDF];
        assert_eq!("≥αχ°⁰μ", text(western, &greek));
    }

    /// A dot darkens the paper where the head struck it, a quarter of an inch from the edges of the sheet.
    #[test]
    fn picture() {
        let mut paper = Paper::new();
        assert!(paper.is_empty());
        paper.extend([mark(Shape::Dots(0b1000_0001), 0, 0)]);
        assert_eq!(vec![0], paper.bands.keys().copied().collect::<Vec<_>>());

        let pixel =
            |paper: &Paper, x: usize, y: usize| paper.bands[&0].pixels[y * Paper::WIDTH + x];
        // The dots are a little over 4 pixels wide, and the eighth pin is 7/72 inch below the first.
        assert!(pixel(&paper, 61, 61) < 40);
        assert_eq!(u8::MAX, pixel(&paper, 61, 66));
        assert!(pixel(&paper, 61, 61 + 23) < 40);
        assert_eq!(u8::MAX, pixel(&paper, 66, 61));

        // A line of 12 inches further is on the second sheet.
        paper.extend([mark(Shape::Dots(1), 0, 12 * 144)]);
        assert_eq!(vec![0, 12], paper.bands.keys().copied().collect::<Vec<_>>());
        paper.clear();
        assert!(paper.is_empty() && paper.bands.is_empty());
    }

    /// The reduced copies of the picture have the same ink as the picture.
    #[test]
    fn reductions() {
        let mut paper = Paper::new();
        paper.extend((0..10).map(|column| mark(Shape::Character(b'A'), column, 0)));
        let context = egui::Context::default();
        let mut output = context
            .run_ui(egui::RawInput::default(), |ui| paper.show(ui, 600.0, FormLength::Lines66));
        let textures = paper.bands[&0].textures.iter();
        let copies: Vec<_> = textures
            .map(|texture| {
                let egui::ImageData::Color(image) =
                    &output.textures_delta.set[&texture.id()][0].image;
                let ink = image.pixels().iter().map(|pixel| u32::from(u8::MAX - pixel.r()));
                (image.resolution(), ink.sum::<u32>() as f32 / image.pixels().len() as f32)
            })
            .collect();
        // egui panics if they are dropped, since nothing has drawn them.
        output.textures_delta.clear();
        let sizes: Vec<_> = copies.iter().map(|(size, _)| *size).collect();
        assert_eq!(vec![[2040, 240], [1020, 120], [510, 60], [255, 30]], sizes);
        for (size, ink) in &copies {
            assert!((ink / copies[0].1 - 1.0).abs() < 0.01, "{size:?}");
        }
    }
}

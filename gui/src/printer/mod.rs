//! The paper of the printer, which is drawn dot by dot under the print head and saved as a PDF document, and the sounds
//! of the printer.

mod pdf;
mod sound;

use egui::{pos2, vec2, Color32, Rect, Ui};
use hacchi::printer::{
    CharacterSet, FormLength, Mark, Model, Output, Pc8023, Script, Shape, Strike,
};
pub use sound::Sound;
use std::collections::BTreeMap;

/// Returns the character of Unicode that is nearest to that of a code in the given character set.
///
/// The PC-8023 has the character set of the PC-8001: ASCII with a yen sign in place of the backslash, the katakana of
/// JIS X 0201 from A1h to DFh, and graphic characters around them. The PC-8023A-C has Greek letters and signs in place
/// of the katakana unless it is set for Japan, and dashed lines in place of the kanji. The country replaces some of
/// the characters of ASCII.
fn character(character_set: CharacterSet, code: u8) -> Option<char> {
    const BLOCKS: [char; 32] = [
        '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '┼', '┴', '┬',
        '┤', '├', '▔', '─', '│', '▕', '┌', '┐', '└', '┘', '╭', '╮', '╰', '╯',
    ];
    const SIGNS: [char; 24] = [
        '═', '╞', '╪', '╡', '◢', '◣', '◥', '◤', '♠', '♥', '♦', '♣', '●', '○', '╱', '╲', '╳', '円',
        '年', '月', '日', '時', '分', '秒',
    ];
    // The Greek letters and signs of codes A1h to DFh. The asterisk of A3h and the slash of A5h are raised, but given
    // as the ordinary ones. The sign of DBh is a ring with a tail, where NEC's table has a small circle (PC-8023A-C
    // User's Manual, p. 65).
    const GREEK: &str = "≥·*≤/˙↑½↓←→⁺⁽⁾¼∞³γ⁴⁵⁶ερσψΩΓοδκΣανΔβξηθ¹±υπΛ²⊕⁻τ¢ω≈√⁷⁸⁹ιφ≠χ°⁰ζλμ";
    // The dashed lines of codes F1h to F7h (PC-8023A-C User's Manual, p. 63). Unicode has no dashed junctions, so
    // those of F3h to F7h are given as solid ones.
    const DASHES: [char; 7] = ['┄', '┆', '┴', '┬', '┤', '├', '┼'];
    // The hiragana of codes A6h to DDh, in the order of the katakana, with a place for the long vowel mark.
    const HIRAGANA: &str =
        "をぁぃぅぇぉゃゅょっーあいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほ\
        まみむめもやゆよらりるれろわん";
    if let Some(character) = character_set.country.character(code) {
        return Some(character);
    }
    match (character_set.model, character_set.script, code) {
        (_, _, 0x20..=0x7E) => Some(char::from(code)),
        (_, _, 0x80..=0x9F) => Some(BLOCKS[usize::from(code - 0x80)]),
        (_, Script::Hiragana, _) if Pc8023::HIRAGANA.contains(&code) => {
            HIRAGANA.chars().nth(usize::from(code - Pc8023::HIRAGANA.start()))
        }
        (_, Script::Greek, 0xA1..=0xDF) => GREEK.chars().nth(usize::from(code - 0xA1)),
        // Unicode has the katakana of JIS X 0201 in the same order, as its halfwidth forms.
        (_, _, 0xA1..=0xDF) => char::from_u32(0xFF61 + u32::from(code - 0xA1)),
        (Model::Pc8023A_C, _, 0xF1..=0xF7) => Some(DASHES[usize::from(code - 0xF1)]),
        (_, _, 0xE0..=0xF7) => Some(SIGNS[usize::from(code - 0xE0)]),
        _ => None,
    }
}

/// The width of a sheet in inches, which is that of a letter sheet, as the default form is 11 inches long. The printer
/// takes paper of up to 10 inches, and prints lines of 8 inches (PC-8023A-C User's Manual, pp. 2-3).
const SHEET_WIDTH: f32 = 8.5;
/// The space drawn between two sheets, in inches, to show the perforations between them.
const SHEET_GAP: f32 = 0.25;
/// Where the printer begins to print on the first sheet, in inches from its left and top edges. The user turns the
/// platen to adjust the height (PC-8023A-C User's Manual, p. 13). With this one, the perforations fall between two
/// lines at 6 and at 8 lines per inch.
const LEFT_MARGIN: f32 = (SHEET_WIDTH - 8.0) / 2.0;
const TOP_MARGIN: f32 = 0.375;
/// The distance between two pins in inches.
const PIN_SPACING: f32 = Strike::PIN_SPACING as f32 / Pc8023::FEED_UNITS_PER_INCH as f32;
/// The diameter of a dot in inches. The ink spreads beyond the pin: dots measure from 1/75 to 1/46 inch in scans of
/// what these printers printed, and those of neighboring pins join in solid shapes.
const DOT_SIZE: f32 = 1.25 * PIN_SPACING;
/// How far the paper is visible below the head and below the top of the last band that has marks, in inches.
const VISIBLE_MARGIN: f32 = 1.0;
/// The size of the shape that stands for the head, in inches. The real one hides what it prints.
const HEAD_SIZE: egui::Vec2 = vec2(0.3, 0.3);
const HEAD_COLOR: Color32 = Color32::from_black_alpha(96);

/// Returns the height of a sheet in inches, which is that of a form with lines of 1/6 inch.
fn sheet_height(form_length: FormLength) -> i32 {
    form_length as i32 / 6
}

/// Returns the position of the center of the top pin of the head, in inches from the left and top edges of the first
/// sheet, from the position that the printer gives.
fn top_pin(x: u32, y: i32) -> (f32, f32) {
    let x = LEFT_MARGIN + x as f32 / Pc8023::UNITS_PER_INCH as f32 + PIN_SPACING / 2.0;
    let y = TOP_MARGIN + y as f32 / Pc8023::FEED_UNITS_PER_INCH as f32 + PIN_SPACING / 2.0;
    (x, y)
}

/// Returns the position of the center of each dot of a strike, as [`top_pin`] does.
fn dots(strike: &Strike) -> impl Iterator<Item = (f32, f32)> + '_ {
    let (x, y) = top_pin(strike.x, strike.y);
    let pins = (0..9).filter(|pin| strike.pins >> pin & 1 != 0);
    pins.map(move |pin| (x, y + pin as f32 * PIN_SPACING))
}

/// A strip of the picture of the paper, which is as wide as the sheet.
struct Band {
    /// The brightness of each pixel.
    pixels: Vec<u8>,
    /// The picture, then copies of it that are each half as large as the previous one, known as mipmaps. The thin lines
    /// of the picture would break up if the graphics card reduced it by more than half at once, and egui does not make
    /// these copies itself when it draws through wgpu. They take up 2.6 MB of the memory of the graphics card, so they
    /// only exist while the strip is in view and has not changed.
    textures: Vec<egui::TextureHandle>,
}

/// What the printer has printed since its paper was last torn off.
#[derive(Default)]
pub struct Paper {
    strikes: Vec<Strike>,
    /// The characters, for the text of the document. Columns of images and codes that print a blank are left out.
    marks: Vec<Mark>,
    /// What is added to the vertical positions of the printer to get those on the paper, in
    /// [`Pc8023::FEED_UNITS_PER_INCH`]. It is a whole number of sheets, and negative if the paper was torn off after
    /// the first sheet of the printer.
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

    pub fn is_empty(&self) -> bool {
        self.strikes.is_empty()
    }

    /// Tears the paper off. The printer, whose paper is at the given position, goes on with a blank sheet.
    pub fn tear_off(&mut self, y: i32, form_length: FormLength) {
        *self = Self::default();
        self.start_sheet(y, form_length);
    }

    /// Has a printer, whose paper is at the given position, go on at the same place of the first blank sheet after
    /// those that have marks.
    ///
    /// This is for a printer that takes the place of another one, as its marks would cover the others. All sheets have
    /// the length of the forms of the new printer. If those of the other one had another length, what it has printed
    /// is divided into sheets differently, but none of it is lost.
    pub fn start_sheet(&mut self, y: i32, form_length: FormLength) {
        let sheet = sheet_height(form_length);
        let blank_sheet =
            self.bands.keys().next_back().map_or(0, |band| band.div_euclid(sheet) + 1);
        let sheets = blank_sheet - (top_pin(0, y).1 / sheet as f32).floor() as i32;
        self.offset = sheets * sheet * Pc8023::FEED_UNITS_PER_INCH as i32;
    }

    /// Adds what the printer has made.
    pub fn extend(&mut self, output: Output) {
        for (_, mut strike) in output.strikes {
            strike.y += self.offset;
            for (x, y) in dots(&strike) {
                self.draw_dot(x * Self::RESOLUTION, y * Self::RESOLUTION);
            }
            self.strikes.push(strike);
        }
        for mark in output.marks {
            let Shape::Character(code) = mark.shape else { continue };
            if character(mark.character_set, code).is_some() {
                self.marks.push(Mark { y: mark.y + self.offset, ..mark });
            }
        }
    }

    /// Has the picture uploaded again when it is next drawn.
    pub fn reload_textures(&mut self) {
        self.bands.values_mut().for_each(|band| band.textures.clear());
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
                });
            band.textures.clear();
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

    /// Shows the paper in sheets of the given length, with the head of the printer over it, at the position that the
    /// printer gives. A whole sheet fits in the view.
    ///
    /// The paper ends a little below the head, or below the last marks if it was fed back. The view stays at this end
    /// unless the user scrolls back, so that the head keeps its height and the paper moves up from there.
    pub fn show(&mut self, ui: &mut Ui, form_length: FormLength, head: (u32, i32)) {
        let height = ui.available_height();
        // By default, egui fades the edges of a scroll area into the background, which would hide part of the lines.
        ui.spacing_mut().scroll.fade.strength = 0.0;
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink(false)
            .show(ui, |ui| self.draw(ui, height, form_length, head));
    }

    /// Draws the paper in the view of [`Self::show`], whose height is given.
    fn draw(&mut self, ui: &mut Ui, height: f32, form_length: FormLength, head: (u32, i32)) {
        let sheet = sheet_height(form_length);
        let scale = (ui.available_width() / SHEET_WIDTH).min(height / sheet as f32);
        let (head_x, head_y) = top_pin(head.0, head.1 + self.offset);
        let (first_band, last_band) = (self.bands.keys().next(), self.bands.keys().next_back());
        let first_band = first_band.map_or(0, |band| *band.min(&0));
        let first_sheet = first_band.min(head_y.floor() as i32).div_euclid(sheet);
        // Converts a distance from the top of the first sheet, in inches, into one from the top of what is drawn, in
        // points. The bands are 1 inch high, so that their numbers are such distances too.
        let position = |y: f32| {
            let sheets = (y / sheet as f32).floor() as i32 - first_sheet;
            (y - (first_sheet * sheet) as f32 + sheets as f32 * SHEET_GAP) * scale
        };
        let last = last_band.map_or(head_y, |band| head_y.max(*band as f32));
        let end = position(last) + VISIBLE_MARGIN * scale;

        let size = vec2(ui.available_width(), end.max(height));
        let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let left = area.center().x - SHEET_WIDTH * scale / 2.0;
        let paper =
            Rect::from_min_size(pos2(left, area.bottom() - end), vec2(SHEET_WIDTH * scale, end));
        let part = |y: f32, height: f32| {
            let top = pos2(paper.left(), paper.top() + position(y));
            Rect::from_min_size(top, vec2(paper.width(), height * scale)).intersect(paper)
        };
        let sheets = (first_sheet..).map(|number| part((number * sheet) as f32, sheet as f32));
        for rect in sheets.take_while(|rect| rect.is_positive()) {
            ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
        }

        // The two copies of the picture whose sizes are nearest to that on the screen are blended.
        let reduction = (Self::RESOLUTION / (scale * ui.pixels_per_point())).log2();
        let reduction = reduction.clamp(0.0, Self::REDUCTIONS as f32);
        for (number, band) in &mut self.bands {
            let rect = part(*number as f32, 1.0);
            if !ui.is_rect_visible(rect) {
                band.textures.clear();
                continue;
            }
            if band.textures.is_empty() {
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

        let pins = pos2(
            paper.left() + head_x * scale,
            paper.top() + position(head_y) + 4.0 * PIN_SPACING * scale,
        );
        let rect = Rect::from_center_size(pins, HEAD_SIZE * scale);
        ui.painter().rect_filled(rect, 2.0, HEAD_COLOR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::printer::Configuration;

    /// Returns what a printer makes when it prints the given marks.
    pub(super) fn output<const N: usize>(marks: [Mark; N]) -> Output {
        let strikes = marks.iter().flat_map(Mark::strikes).map(|strike| (0, strike)).collect();
        Output { strikes, marks: marks.into(), ..Default::default() }
    }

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

    /// The marks of another printer begin on the first blank sheet, at the same place on it. So do those that follow
    /// once the paper is torn off, even if the printer is past its first sheet.
    #[test]
    fn other_printers() {
        const INCH: i32 = Pc8023::FEED_UNITS_PER_INCH as i32;
        let mut paper = Paper::default();
        let mut print = |y: i32, form_length| {
            paper.start_sheet(y, form_length);
            paper.extend(output([y, y + INCH].map(|y| mark(Shape::Character(b'A'), 0, y))));
            paper.marks[paper.marks.len() - 2].y
        };
        for sheet in 0..3 {
            assert_eq!((11 * sheet + 1) * INCH, print(INCH, FormLength::Lines66));
        }
        // The printer of a state is on its third sheet.
        assert_eq!((11 * 3 + 2) * INCH, print((11 * 2 + 2) * INCH, FormLength::Lines66));
        // The last marks are 36 inches from the top, which is on the fourth sheet of 12 inches.
        assert_eq!(12 * 4 * INCH, print(0, FormLength::Lines72));

        paper.tear_off(25 * INCH, FormLength::Lines66);
        assert!(paper.is_empty() && paper.bands.is_empty());
        paper.extend(output([mark(Shape::Character(b'A'), 0, 26 * INCH)]));
        assert_eq!((4 * INCH, 4 * INCH), (paper.strikes[0].y, paper.marks[0].y));
    }

    /// The head keeps its height in the view while the paper moves under it, unless the user scrolls back: the paper
    /// then stays where it is, and the head goes down.
    #[test]
    fn view() {
        use egui_kittest::Harness;

        const LINE: i32 = Pc8023::LINE_SPACING as i32;
        const SIZE: egui::Vec2 = vec2(400.0, 500.0);
        /// Has the head move to the given position, then returns the tops of the first sheet and of the head.
        fn tops(harness: &mut Harness<(Paper, (u32, i32))>, position: (u32, i32)) -> (f32, f32) {
            harness.state_mut().1 = position;
            // The view only follows the end of the paper once it knows its new height.
            harness.run_steps(3);
            let top = |color| {
                let mut shapes = harness.output().shapes.iter();
                let top = shapes.find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(shape) if shape.fill == color => Some(shape.rect.top()),
                    _ => None,
                });
                top.unwrap()
            };
            (top(Color32::WHITE), top(HEAD_COLOR))
        }

        let mut harness = Harness::builder().with_size(SIZE).build_ui_state(
            |ui, (paper, position): &mut (Paper, _)| paper.show(ui, FormLength::Lines66, *position),
            (Paper::default(), (0, 0)),
        );
        let is_near = |a: f32, b: f32| (a - b).abs() < 0.5;
        let (paper, head) = tops(&mut harness, (0, 0));
        let line = paper - tops(&mut harness, (0, LINE)).0;
        assert!(line > 5.0);
        // The end of the paper is on the second sheet from 58 lines on.
        for lines in [20, 40, 60] {
            let (new_paper, new_head) = tops(&mut harness, (0, lines * LINE));
            assert!(is_near(head, new_head));
            assert!(is_near(paper - lines as f32 * line, new_paper));
        }

        harness.event(egui::Event::PointerMoved(SIZE.to_pos2() / 2.0));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 40.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        // Scrolling is animated.
        harness.run_steps(30);
        let (paper, new_head) = tops(&mut harness, (0, 60 * LINE));
        assert!(new_head > head + line);
        let (new_paper, last_head) = tops(&mut harness, (0, 61 * LINE));
        assert!(is_near(paper, new_paper));
        assert!(is_near(new_head + line, last_head));
    }

    /// Only the strips that are in view have textures. The others have them again once the user scrolls back.
    #[test]
    fn visible_bands() {
        let mut paper = Paper::default();
        let inches: [i32; 40] = std::array::from_fn(|inch| inch as i32);
        paper.extend(output(inches.map(|inch| mark(Shape::Dots(1), 0, inch * 144))));
        let mut view =
            egui_kittest::Harness::builder().with_size(vec2(400.0, 500.0)).build_ui_state(
                |ui, (paper, head): &mut (Paper, _)| {
                    paper.show(ui, FormLength::Lines66, (0, *head))
                },
                (paper, 0),
            );
        // The view is at the end of the paper, which is as far as its last marks.
        let visible = |view: &egui_kittest::Harness<(Paper, i32)>| -> Vec<_> {
            let bands = view.state().0.bands.iter();
            bands.filter(|(_, band)| !band.textures.is_empty()).map(|(number, _)| *number).collect()
        };
        view.run_steps(3);
        let last = visible(&view);
        assert!(last.contains(&39) && !last.contains(&0) && last.len() < 14, "{last:?}");
        view.event(egui::Event::PointerMoved(egui::pos2(200.0, 250.0)));
        view.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 5000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        view.run_steps(60);
        let first = visible(&view);
        assert!(first.contains(&0) && !first.contains(&39) && first.len() < 14, "{first:?}");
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

    /// No line is printed over a perforation at the standard spacings of 1/6 and 1/8 inch.
    #[test]
    fn perforations() {
        for spacing in [Pc8023::FEED_UNITS_PER_INCH / 6, Pc8023::FEED_UNITS_PER_INCH / 8] {
            for line in 0..300 {
                let strike = Strike { x: 0, y: (line * spacing) as i32, pins: 0b1_0000_0001 };
                let sheets: Vec<_> = dots(&strike).map(|(_, y)| (y / 11.0).floor()).collect();
                assert_eq!(sheets[0], sheets[1], "line {line} of {spacing}/144 inch");
            }
        }
    }

    /// A dot darkens the paper where the head struck it, 0.25 inch from the left edge of the sheet and 0.375 inch from
    /// its top one.
    #[test]
    fn picture() {
        let mut paper = Paper::default();
        assert!(paper.is_empty());
        paper.extend(output([mark(Shape::Dots(0b1000_0001), 0, 0)]));
        assert_eq!(vec![0], paper.bands.keys().copied().collect::<Vec<_>>());

        let pixel =
            |paper: &Paper, x: usize, y: usize| paper.bands[&0].pixels[y * Paper::WIDTH + x];
        // The dots are a little over 4 pixels wide, and the eighth pin is 7/72 inch below the first.
        assert!(pixel(&paper, 61, 91) < 40);
        assert_eq!(u8::MAX, pixel(&paper, 61, 96));
        assert!(pixel(&paper, 61, 91 + 23) < 40);
        assert_eq!(u8::MAX, pixel(&paper, 66, 91));

        // A line 12 inches further down only adds the strip of that inch, and none in between.
        paper.extend(output([mark(Shape::Dots(1), 0, 12 * 144)]));
        assert_eq!(vec![0, 12], paper.bands.keys().copied().collect::<Vec<_>>());
    }

    /// The reduced copies of the picture have the same ink as the picture.
    #[test]
    fn reductions() {
        let mut paper = Paper::default();
        let columns: [u32; 10] = std::array::from_fn(|column| column as u32);
        paper.extend(output(columns.map(|column| mark(Shape::Character(b'A'), column, 0))));
        let context = egui::Context::default();
        let mut output = context
            .run_ui(egui::RawInput::default(), |ui| paper.show(ui, FormLength::Lines66, (0, 0)));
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

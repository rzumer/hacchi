//! The paper of the printer, which is drawn dot by dot and saved as a PDF document.

use eframe::egui::{self, pos2, vec2, Color32, Rect, Ui};
use hacchi::printer::{Mark, Pc8023, Shape, Strike};
use std::collections::BTreeMap;
use std::io::Write;

/// Returns the character of Unicode that is nearest to the given one of the PC-8001.
///
/// The character set is that of JIS X 0201, which is ASCII with a yen sign in place of the backslash and katakana
/// from A1h to DFh, with graphic characters around the katakana.
fn character(code: u8) -> Option<char> {
    const BLOCKS: [char; 32] = [
        '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '┼', '┴', '┬',
        '┤', '├', '▔', '─', '│', '▕', '┌', '┐', '└', '┘', '╭', '╮', '╰', '╯',
    ];
    const SIGNS: [char; 24] = [
        '═', '╞', '╪', '╡', '◢', '◣', '◥', '◤', '♠', '♥', '♦', '♣', '●', '○', '╱', '╲', '╳', '円',
        '年', '月', '日', '時', '分', '秒',
    ];
    match code {
        b'\\' => Some('¥'),
        0x20..=0x7E => Some(char::from(code)),
        0x80..=0x9F => Some(BLOCKS[usize::from(code - 0x80)]),
        // Unicode has the katakana of JIS X 0201 in the same order, as its halfwidth forms.
        0xA1..=0xDF => char::from_u32(0xFF61 + u32::from(code - 0xA1)),
        0xE0..=0xF7 => Some(SIGNS[usize::from(code - 0xE0)]),
        _ => None,
    }
}

/// The width and the height of a sheet in inches. The printer takes paper of up to 10 inches, and prints lines of 8
/// inches. A form of 66 lines of 1/6 inch is 11 inches long.
const SHEET_WIDTH: f32 = 8.5;
const SHEET_HEIGHT: f32 = 11.0;
/// Where the printer begins to print on the first sheet, in inches from its left and top edges.
const LEFT_MARGIN: f32 = (SHEET_WIDTH - 8.0) / 2.0;
const TOP_MARGIN: f32 = 0.25;
/// The distance between two pins in inches. The dots are drawn with this diameter, as those of neighboring pins join
/// in the solid shapes that the printer prints.
const DOT_SIZE: f32 = Strike::PIN_SPACING as f32 / Pc8023::FEED_UNITS_PER_INCH as f32;

/// Returns the position of the center of each dot of a strike, in inches from the left and top edges of the first
/// sheet.
fn dots(strike: &Strike) -> impl Iterator<Item = (f32, f32)> + '_ {
    let x = LEFT_MARGIN + strike.x as f32 / Pc8023::UNITS_PER_INCH as f32 + DOT_SIZE / 2.0;
    let y = TOP_MARGIN + strike.y as f32 / Pc8023::FEED_UNITS_PER_INCH as f32 + DOT_SIZE / 2.0;
    let pins = (0..9).filter(|pin| strike.pins >> pin & 1 != 0);
    pins.map(move |pin| (x, y + pin as f32 * DOT_SIZE))
}

/// A strip of the picture of the paper, which is as wide as the sheet.
struct Band {
    /// The brightness of each pixel.
    pixels: Vec<u8>,
    texture: Option<egui::TextureHandle>,
    is_changed: bool,
}

/// What the printer has printed since its paper was last torn off.
pub struct Paper {
    marks: Vec<Mark>,
    /// The picture of the paper in strips, by their number from the top of the first sheet.
    bands: BTreeMap<i32, Band>,
}

impl Paper {
    /// The number of pixels of the picture per inch.
    const RESOLUTION: f32 = 240.0;
    const WIDTH: usize = (SHEET_WIDTH * Self::RESOLUTION) as usize;
    /// The height of a strip in pixels, which is 1 inch.
    const BAND_HEIGHT: usize = Self::RESOLUTION as usize;
    /// How much of the light a dot takes away where the ribbon struck the paper.
    const INK: f32 = 0.9;

    pub fn new() -> Self {
        Self { marks: vec![], bands: BTreeMap::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Tears the paper off, which leaves a blank sheet.
    pub fn clear(&mut self) {
        self.marks.clear();
        self.bands.clear();
    }

    /// Adds marks that the printer has made.
    pub fn extend(&mut self, marks: impl IntoIterator<Item = Mark>) {
        marks.into_iter().for_each(|mark| self.add(mark));
    }

    fn add(&mut self, mark: Mark) {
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
                    texture: None,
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

    /// Draws the paper as wide as the given area, from its first sheet to the end of the last one that has marks.
    pub fn show(&mut self, ui: &mut Ui) {
        let scale = ui.available_width() / Self::WIDTH as f32;
        let band_height = Self::BAND_HEIGHT as f32 * scale;
        let first = self.bands.keys().next().copied().unwrap_or(0).min(0);
        let last = self.bands.keys().next_back().copied().unwrap_or(0);
        let sheet = SHEET_HEIGHT as i32;
        let end = (last.div_euclid(sheet) + 1) * sheet;

        let size = vec2(ui.available_width(), (end - first) as f32 * band_height);
        let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().rect_filled(area, 0.0, Color32::WHITE);
        // The perforations between the sheets.
        for edge in (first..end).filter(|band| band % sheet == 0 && *band != first) {
            let y = area.top() + (edge - first) as f32 * band_height;
            ui.painter().hline(area.x_range(), y, (1.0, Color32::from_gray(200)));
        }

        for (number, band) in &mut self.bands {
            let top = area.top() + (number - first) as f32 * band_height;
            let rect = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), band_height));
            if !ui.is_rect_visible(rect) {
                continue;
            }
            if std::mem::take(&mut band.is_changed) || band.texture.is_none() {
                let size = [Self::WIDTH, Self::BAND_HEIGHT];
                let image = egui::ColorImage::from_gray(size, &band.pixels);
                // The picture is shown smaller than it is, which mipmaps keep smooth.
                let options = egui::TextureOptions {
                    mipmap_mode: Some(egui::TextureFilter::Linear),
                    ..egui::TextureOptions::LINEAR
                };
                match &mut band.texture {
                    Some(texture) => texture.set(image, options),
                    None => band.texture = Some(ui.ctx().load_texture("paper", image, options)),
                }
            }
            if let Some(texture) = &band.texture {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
            }
        }
    }

    /// Returns the paper as a PDF document, one page per sheet. Its dots are drawn as on the paper, and its
    /// characters are also there as text that cannot be seen, which can be searched and copied.
    pub fn pdf(&self) -> Vec<u8> {
        const POINTS_PER_INCH: f32 = 72.0;
        let sheet = |y: f32| (y / SHEET_HEIGHT).floor() as i32;
        // PDF measures from the bottom of the page.
        let point = |x: f32, y: f32| {
            let y = SHEET_HEIGHT - y.rem_euclid(SHEET_HEIGHT);
            (x * POINTS_PER_INCH, y * POINTS_PER_INCH)
        };

        // The dots of each page: lines without a length, which round ends make into disks.
        let mut pages: BTreeMap<i32, (String, String)> = BTreeMap::new();
        for strike in self.marks.iter().flat_map(|mark| mark.strikes()) {
            for (x, y) in dots(&strike) {
                let (dots, _) = pages.entry(sheet(y)).or_default();
                let (x, y) = point(x, y);
                dots.push_str(&format!("{x:.2} {y:.2} m {x:.2} {y:.2} l\n"));
            }
        }

        // The text of each page, from top to bottom and from left to right. A character is 9 dots high, and as wide
        // as its mark.
        let mut marks: Vec<_> = self.marks.iter().collect();
        marks.sort_by_key(|mark| (mark.y, mark.x));
        for mark in marks {
            let Shape::Character(code) = mark.shape else { continue };
            let height = 9.0 * DOT_SIZE;
            let x = LEFT_MARGIN + mark.x as f32 / Pc8023::UNITS_PER_INCH as f32;
            let y = TOP_MARGIN + mark.y as f32 / Pc8023::FEED_UNITS_PER_INCH as f32 + height;
            let width = mark.width() as f32 / Pc8023::UNITS_PER_INCH as f32;
            let (_, text) = pages.entry(sheet(y)).or_default();
            let (x, y) = point(x, y);
            let stretch = 100.0 * width / height;
            text.push_str(&format!("{stretch:.2} Tz 1 0 0 1 {x:.2} {y:.2} Tm <{code:02X}> Tj\n"));
        }
        if pages.is_empty() {
            pages.insert(0, Default::default());
        }

        let mut document = Document::default();
        // A font whose characters draw nothing, with the codes of the printer. Its only use is to tell which
        // characters of Unicode they stand for.
        let codes: Vec<_> =
            (0..=u8::MAX).filter_map(|code| Some((code, character(code)?))).collect();
        let mut map = String::from(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
             /CMapName /Printer def /CMapType 2 def\n\
             1 begincodespacerange <00> <FF> endcodespacerange\n",
        );
        for codes in codes.chunks(100) {
            map.push_str(&format!("{} beginbfchar\n", codes.len()));
            for (code, character) in codes {
                map.push_str(&format!("<{code:02X}> <{:04X}>\n", u32::from(*character)));
            }
            map.push_str("endbfchar\n");
        }
        map.push_str("endcmap CMapName currentdict /CMap defineresource pop end end\n");
        let map = document.add_stream("", map.as_bytes());
        let glyph = document.add_stream("", b"1000 0 d0");
        let font = document.add(&format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
             /CharProcs << /c {glyph} 0 R >> /Encoding << /Type /Encoding /Differences [0{}] >> \
             /FirstChar 0 /LastChar 255 /Widths [{}] /Resources << >> /ToUnicode {map} 0 R >>",
            " /c".repeat(256),
            "1000 ".repeat(256),
        ));

        let parent = document.reserve();
        let mut kids = String::new();
        for (dots, text) in pages.values() {
            let size = DOT_SIZE * POINTS_PER_INCH;
            let content = format!(
                "1 J {size:.2} w 0.1 G\n{dots}S\nBT 3 Tr /F1 {:.2} Tf\n{text}ET\n",
                9.0 * size
            );
            let content = document.add_stream("", content.as_bytes());
            let page = document.add(&format!(
                "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 {} {}] \
                 /Resources << /Font << /F1 {font} 0 R >> >> /Contents {content} 0 R >>",
                SHEET_WIDTH * POINTS_PER_INCH,
                SHEET_HEIGHT * POINTS_PER_INCH,
            ));
            kids.push_str(&format!("{page} 0 R "));
        }
        document.set(parent, &format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()));
        let catalog = document.add(&format!("<< /Type /Catalog /Pages {parent} 0 R >>"));
        document.finish(catalog)
    }
}

/// The objects of a PDF document, which are numbered from 1.
#[derive(Default)]
struct Document {
    objects: Vec<Vec<u8>>,
}

impl Document {
    /// Adds an object and returns its number.
    fn add(&mut self, object: &str) -> usize {
        self.objects.push(object.as_bytes().to_vec());
        self.objects.len()
    }

    /// Returns the number of an object that is set later.
    fn reserve(&mut self) -> usize {
        self.add("")
    }

    fn set(&mut self, number: usize, object: &str) {
        self.objects[number - 1] = object.as_bytes().to_vec();
    }

    /// Adds a stream with the given entries in its dictionary, whose contents are compressed.
    fn add_stream(&mut self, entries: &str, contents: &[u8]) -> usize {
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        // Writing to memory cannot fail.
        let contents =
            encoder.write_all(contents).and_then(|()| encoder.finish()).unwrap_or_default();
        let mut object =
            format!("<< /Length {} /Filter /FlateDecode {entries}>>\nstream\n", contents.len())
                .into_bytes();
        object.extend(contents);
        object.extend(b"\nendstream");
        self.objects.push(object);
        self.objects.len()
    }

    /// Returns the bytes of the document, whose root is the object of the given number.
    fn finish(self, root: usize) -> Vec<u8> {
        // The second line tells that the file has bytes that are not text.
        let mut bytes = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = vec![];
        for (number, object) in (1..).zip(&self.objects) {
            offsets.push(bytes.len());
            bytes.extend(format!("{number} 0 obj\n").as_bytes());
            bytes.extend(object);
            bytes.extend(b"\nendobj\n");
        }

        let start = bytes.len();
        let count = self.objects.len() + 1;
        bytes.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
        for offset in offsets {
            bytes.extend(format!("{offset:010} 00000 n \n").as_bytes());
        }
        let trailer =
            format!("trailer\n<< /Size {count} /Root {root} 0 R >>\nstartxref\n{start}\n%%EOF\n");
        bytes.extend(trailer.as_bytes());
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn mark(shape: Shape, column: u32, y: i32) -> Mark {
        Mark {
            shape,
            x: column * 816,
            y,
            dot_width: 102,
            is_enlarged: false,
            is_enhanced: false,
            is_underlined: false,
        }
    }

    /// Returns the contents of the streams of a PDF document.
    fn streams(pdf: &[u8]) -> Vec<String> {
        let mut streams = vec![];
        let mut rest = pdf;
        while let Some(start) = rest.windows(7).position(|window| window == b"stream\n") {
            rest = &rest[start + 7..];
            let end = rest.windows(10).position(|window| window == b"\nendstream").unwrap();
            let mut contents = String::new();
            flate2::read::ZlibDecoder::new(&rest[..end]).read_to_string(&mut contents).unwrap();
            streams.push(contents);
            rest = &rest[end + 10..];
        }
        streams
    }

    #[test]
    fn characters() {
        let codes = [b'A', b'\\', 0x87, 0xB1, 0xE8, 0xF1, 0xFF];
        let characters = codes.map(character);
        assert_eq!(
            [Some('A'), Some('¥'), Some('█'), Some('ｱ'), Some('♠'), Some('円'), None],
            characters
        );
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
        // The dots are 1/72 inch wide, which is 3.3 pixels, and the eighth pin is 7/72 inch below the first.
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

    /// The document has a page per sheet, with a line for each dot and the codes of the characters as text.
    #[test]
    fn document() {
        let mut paper = Paper::new();
        paper.extend([
            mark(Shape::Character(b':'), 1, 0),
            mark(Shape::Character(b'!'), 0, 0),
            mark(Shape::Dots(1), 0, 11 * 144),
        ]);

        let pdf = paper.pdf();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Count 2"));
        // The cross-reference table gives the position of each object.
        let table = text[text.rfind("\nxref\n").unwrap()..].lines().nth(4).unwrap();
        let offset: usize = table[..10].parse().unwrap();
        assert!(pdf[offset..].starts_with(b"1 0 obj\n"));

        let streams = streams(&pdf);
        assert!(streams[0].contains("<21> <0021>") && streams[0].contains("<B1> <FF71>"));
        // The first page has the 5 dots of the exclamation mark and the 8 dots of the colon, and their text in the
        // order in which it is read. The colon is 0.25 inch from the top and 0.35 inch from the left, and its first
        // dots are in its fourth column, at the third pin.
        let first = &streams[2];
        assert_eq!(13, first.matches(" l\n").count());
        assert!(first.contains("28.40 771.50 m 28.40 771.50 l\n"), "{first}");
        let (mark, colon) = (first.find("<21> Tj").unwrap(), first.find("<3A> Tj").unwrap());
        assert!(mark < colon);
        assert!(first.contains("80.00 Tz 1 0 0 1 25.20 765.00 Tm <3A> Tj"), "{first}");
        assert_eq!(1, streams[3].matches(" l\n").count());
        assert!(!streams[3].contains("Tj"));
    }
}

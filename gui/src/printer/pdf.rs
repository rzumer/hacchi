//! The paper of the printer as a PDF document.

use super::{
    character, dots, sheet_height, Paper, DOT_SIZE, LEFT_MARGIN, PIN_SPACING, SHEET_WIDTH,
    TOP_MARGIN,
};
use hacchi::printer::{CharacterSet, FormLength, Pc8023, Shape};
use std::collections::BTreeMap;
use std::io::Write;

impl Paper {
    /// Returns the paper as a PDF document, one page per sheet of the given length, with the dots as vector graphics
    /// and the characters in an invisible text layer.
    pub fn pdf(&self, form_length: FormLength) -> Vec<u8> {
        const POINTS_PER_INCH: f32 = 72.0;
        let sheet_height = sheet_height(form_length) as f32;
        let sheet = |y: f32| (y / sheet_height).floor() as i32;
        // PDF measures from the bottom of the page.
        let point = |x: f32, y: f32| {
            let y = sheet_height - y.rem_euclid(sheet_height);
            (x * POINTS_PER_INCH, y * POINTS_PER_INCH)
        };

        // The dots of each page, as lines without a length. PDF paints them as disks with round line caps, and not at
        // all with the others (ISO 32000-1:2008, 8.5.3.2). A closed path of a single point is shorter and equivalent,
        // but Windows.Data.Pdf does not paint it.
        let mut pages: BTreeMap<i32, (String, String)> = BTreeMap::new();
        for strike in &self.strikes {
            for (x, y) in dots(strike) {
                let (dots, _) = pages.entry(sheet(y)).or_default();
                let (x, y) = point(x, y);
                dots.push_str(&format!("{x:.2} {y:.2} m {x:.2} {y:.2} l\n"));
            }
        }

        // The text of each page, from top to bottom and from left to right. A character is 9 dots high, 2 of which are
        // below its baseline, and as wide as its mark.
        let mut character_sets: Vec<CharacterSet> = vec![];
        let mut marks: Vec<_> = self.marks.iter().collect();
        marks.sort_by_key(|mark| (mark.y, mark.x));
        for mark in marks {
            let Shape::Character(code) = mark.shape else { continue };
            let (height, baseline) = (9.0 * PIN_SPACING, 7.0 * PIN_SPACING);
            let size = height * POINTS_PER_INCH;
            let x = LEFT_MARGIN + mark.x as f32 / Pc8023::UNITS_PER_INCH as f32;
            let y = TOP_MARGIN + mark.y as f32 / Pc8023::FEED_UNITS_PER_INCH as f32 + baseline;
            let width = mark.width() as f32 / Pc8023::UNITS_PER_INCH as f32;
            let (_, text) = pages.entry(sheet(y)).or_default();
            let (x, y) = point(x, y);
            let stretch = 100.0 * width / height;
            // Each character set has a font of its own, as they share the same codes.
            let index = character_sets.iter().position(|set| *set == mark.character_set);
            let font = index.unwrap_or_else(|| {
                character_sets.push(mark.character_set);
                character_sets.len() - 1
            });
            text.push_str(&format!(
                "/F{font} {size:.2} Tf {stretch:.2} Tz 1 0 0 1 {x:.2} {y:.2} Tm <{code:02X}> Tj\n"
            ));
        }
        // Every sheet from the first one to the last one that has marks is a page, even a blank one that the paper was
        // fed past.
        let first = pages.keys().next().copied().unwrap_or(0).min(0);
        let last = pages.keys().next_back().copied().unwrap_or(0);
        for number in first..=last {
            pages.entry(number).or_default();
        }

        let mut document = Document::default();
        // Type 3 fonts with empty glyphs, indexed by the codes of the printer. They are only there for their
        // ToUnicode maps.
        let glyph = document.add_stream(b"1000 0 d0");
        let mut fonts = String::new();
        for (index, character_set) in character_sets.into_iter().enumerate() {
            let codes =
                (0..=u8::MAX).filter_map(|code| Some((code, character(character_set, code)?)));
            let codes: Vec<_> = codes.collect();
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
            let map = document.add_stream(map.as_bytes());
            let font = document.add(&format!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
                 /CharProcs << /c {glyph} 0 R >> /Encoding << /Type /Encoding /Differences [0{}] >> \
                 /FirstChar 0 /LastChar 255 /Widths [{}] /Resources << >> /ToUnicode {map} 0 R >>",
                " /c".repeat(256),
                "1000 ".repeat(256),
            ));
            fonts.push_str(&format!("/F{index} {font} 0 R "));
        }

        // The object of the pages lists them, so it is set once they are added.
        let parent = document.add("");
        let mut kids = String::new();
        for (dots, text) in pages.values() {
            let size = DOT_SIZE * POINTS_PER_INCH;
            // Round line caps as wide as a dot, then text in rendering mode 3, which is invisible (ISO 32000-1:2008,
            // tables 54 and 106).
            let content = format!("1 J {size:.2} w 0.1 G\n{dots}S\nBT 3 Tr\n{text}ET\n");
            let content = document.add_stream(content.as_bytes());
            let page = document.add(&format!(
                "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 {} {}] \
                 /Resources << /Font << {fonts}>> >> \
                 /Contents {content} 0 R >>",
                SHEET_WIDTH * POINTS_PER_INCH,
                sheet_height * POINTS_PER_INCH,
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

    /// Replaces an object.
    fn set(&mut self, number: usize, object: &str) {
        self.objects[number - 1] = object.as_bytes().to_vec();
    }

    /// Compresses the given contents, adds them as a stream and returns its number.
    fn add_stream(&mut self, contents: &[u8]) -> usize {
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        let contents = encoder.write_all(contents).and_then(|()| encoder.finish());
        let contents = contents.expect("memory can be written to");
        let mut object =
            format!("<< /Length {} /Filter /FlateDecode >>\nstream\n", contents.len()).into_bytes();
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
    use super::super::tests::{mark, output};
    use super::*;
    use hacchi::printer::{Configuration, Mark, Model, Script};
    use std::io::Read;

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

    /// The document has a page per sheet, with a line for each dot and the codes of the characters as text.
    #[test]
    fn document() {
        let hiragana = Mark {
            character_set: CharacterSet {
                script: Script::Hiragana,
                ..Configuration::default().into()
            },
            ..mark(Shape::Character(0xB1), 3, 0)
        };
        let mut paper = Paper::default();
        paper.extend(output([
            mark(Shape::Character(b':'), 1, 0),
            mark(Shape::Character(b'!'), 0, 0),
            mark(Shape::Dots(1), 0, 11 * 144),
            // Without a character, readers would take the name of its glyph for one.
            mark(Shape::Character(0xFF), 2, 0),
            hiragana,
            Mark {
                character_set: Configuration::from(Model::Pc8023A_C).into(),
                ..mark(Shape::Character(b'\\'), 4, 0)
            },
        ]));

        let pdf = paper.pdf(FormLength::Lines66);
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Count 2"));
        // The fonts of a page are the Type 3 fonts with the ToUnicode maps.
        let fonts = &text[text.find("/Font << /F0 ").unwrap() + 13..];
        let number: usize = fonts[..fonts.find(' ').unwrap()].parse().unwrap();
        let object = &text[text.find(&format!("\n{number} 0 obj\n")).unwrap()..];
        assert!(object[..60].contains("/Subtype /Type3"));
        // The cross-reference table gives the position of each object.
        let table = text[text.rfind("\nxref\n").unwrap()..].lines().nth(4).unwrap();
        let offset: usize = table[..10].parse().unwrap();
        assert!(pdf[offset..].starts_with(b"1 0 obj\n"));

        let streams = streams(&pdf);
        assert!(streams[1].contains("<21> <0021>") && streams[1].contains("<B1> <FF71>"));
        assert!(streams[1].contains("<5C> <00A5>") && streams[3].contains("<5C> <005C>"));
        // The first page has the 5 dots of the exclamation mark and the 8 dots of the colon, and their text in the
        // order in which it is read. The colon is 0.375 inch from the top and 0.35 inch from the left, and its first
        // dots are in its fourth column, at the third pin.
        let first = &streams[4];
        let kana = hiragana.strikes();
        let kana: u32 = kana.iter().map(|strike| strike.pins.count_ones()).sum();
        // The backslash of the PC-8023A-C has 7 dots, in a font of its own.
        assert_eq!(13 + kana as usize + 7, first.matches(" l\n").count());
        assert!(first.contains("/F2 9.00 Tf 80.00 Tz"));
        // The hiragana has the code of its katakana in a font of its own.
        assert!(streams[2].contains("<B1> <3042>") && first.contains("/F1 9.00 Tf 80.00 Tz"));
        assert!(first.contains("28.40 762.50 m 28.40 762.50 l\n"), "{first}");
        let (mark, colon) = (first.find("<21> Tj").unwrap(), first.find("<3A> Tj").unwrap());
        assert!(mark < colon);
        assert!(first.contains("/F0 9.00 Tf 80.00 Tz 1 0 0 1 25.20 758.00 Tm <3A> Tj"), "{first}");
        assert_eq!(1, streams[5].matches(" l\n").count());
        assert!(!first.contains("<FF> Tj") && !streams[5].contains("Tj"));
    }

    /// A line that is 11 inches from the first one is on the second page with forms of 66 lines, but on the first one
    /// with forms of 72 lines.
    #[test]
    fn form_lengths() {
        let mut paper = Paper::default();
        paper.extend(output([mark(Shape::Dots(1), 0, 0), mark(Shape::Dots(1), 0, 11 * 144)]));
        for (form_length, height, pages) in
            [(FormLength::Lines66, 792, 2), (FormLength::Lines72, 864, 1)]
        {
            let pdf = paper.pdf(form_length);
            let text = String::from_utf8_lossy(&pdf);
            assert!(text.contains(&format!("/Count {pages}")));
            assert_eq!(pages, text.matches(&format!("/MediaBox [0 0 612 {height}]")).count());
        }
    }

    /// A sheet that the paper was fed past without a mark is a blank page between the others.
    #[test]
    fn blank_sheets() {
        let mut paper = Paper::default();
        paper.extend(output([mark(Shape::Dots(1), 0, 0), mark(Shape::Dots(1), 0, 22 * 144)]));
        let pdf = paper.pdf(FormLength::Lines66);
        assert!(String::from_utf8_lossy(&pdf).contains("/Count 3"));
        let streams = streams(&pdf);
        let dots = streams[1..].iter().map(|page| page.matches(" l\n").count());
        assert_eq!(vec![1, 0, 1], dots.collect::<Vec<_>>());
    }
}

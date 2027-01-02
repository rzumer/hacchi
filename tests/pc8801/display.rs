//! Tests of the picture, whose dots are compared as text, with one character for each.

use super::*;
use hacchi::monitor::Monitor;
use hacchi::pc8801::{Card, SLOTS};
use test_case::test_case;

/// Bits of port 30.
pub const COLUMNS_80: u8 = 1 << 0;
const MONOCHROME: u8 = 1 << 1;
/// Bits of port 31.
pub const COLOR_GRAPHICS: u8 = 1 << 4;
pub const ROWS_25: u8 = 1 << 5;

/// The position of the text from the left of the picture, and its position from the top with 25 rows, at 15 and at
/// 24 kHz. The text is 4 lines lower with 20 rows at 15 kHz, and 8 lines higher at 24 kHz.
pub const LEFT: usize = 40;
pub const TOP_15_KHZ: usize = 10;
pub const TOP_24_KHZ: usize = 17;

/// A character whose lines are all different from each other, and are not symmetric.
const PATTERN: u8 = b'A';
#[rustfmt::skip]
const PATTERN_LINES: [u8; 8] = [
    0b1000_0000, 0b0100_0001, 0b0010_0010, 0b0001_0011, 0b0000_1100, 0b0000_0101, 0b1111_0110, 0b1010_0111,
];
/// A character whose dots are all lit.
pub const SOLID: u8 = 0xFF;

/// White characters, white semigraphic characters, and white characters with a line below.
pub const WHITE: [u8; 2] = [0, 0xE8];
const WHITE_SEMIGRAPHICS: [u8; 2] = [0, 0xF8];
pub const UNDERLINE: [u8; 2] = [0, 0x20];
pub const REVERSE: [u8; 2] = [0, 0x04];

/// What a machine displays, with 80x25 characters by default, a blue border and a red background.
pub struct Screen<'a> {
    pub scan_rate: ScanRate,
    pub format: [u8; 5],
    /// The values of ports 30, 31, 52 and 53.
    pub settings: u8,
    pub mode: u8,
    pub colors: u8,
    pub layers: u8,
    /// The text of each row.
    pub text: &'a [u8],
    /// The attributes of each row, which are made of the number of characters that precede them, and of a code.
    pub attributes: &'a [[u8; 2]],
    /// Whether a cursor covers the first character of the first row.
    pub has_cursor: bool,
    /// Parts of the graphics RAM that are filled: a plane, an address, a number of bytes and their value.
    pub graphics: &'a [(u8, u16, u16, u8)],
    pub cards: [Option<Card>; SLOTS],
    /// What the CPU runs once everything is set.
    pub program: &'a [u8],
}

impl Screen<'_> {
    pub fn new(scan_rate: ScanRate) -> Self {
        Self {
            scan_rate,
            format: match scan_rate {
                ScanRate::Khz15 => FORMAT_25_ROWS,
                ScanRate::Khz24 => FORMAT_25_ROWS_24_KHZ,
            },
            settings: COLUMNS_80,
            mode: ROWS_25,
            colors: 0x21,
            layers: 0,
            text: &[SOLID; 80],
            attributes: &[WHITE],
            has_cursor: false,
            graphics: &[],
            cards: [None; SLOTS],
            program: &[],
        }
    }

    /// Returns a machine that displays the screen.
    pub fn display(&self) -> Pc8801 {
        let mut row = [0; 120];
        row[..self.text.len()].copy_from_slice(self.text);
        // The last attribute is repeated until the end.
        let attributes = self.attributes.iter().chain(self.attributes.last().into_iter().cycle());
        row[80..]
            .chunks_mut(2)
            .zip(attributes)
            .for_each(|(bytes, code)| bytes.copy_from_slice(code));

        let mut program = vec![];
        for &(plane, address, count, value) in self.graphics {
            let [low, high] = (0xC000 + address).to_le_bytes();
            let [count_low, count_high] = count.to_le_bytes();
            program.extend([0xD3, 0x5C + plane]); // OUT (0x5C + plane), A
            program.extend([0x21, low, high, 0x01, count_low, count_high]); // LD HL, address; LD BC, count
            program.extend([0x36, value, 0x23, 0x0B, 0x78, 0xB1, 0x20, 0xF8]); // LD (HL), value until the end
        }
        program.extend(out(0x5F, 0));
        program.extend(display_program(self.format));
        program.extend(
            [
                out(0x30, self.settings),
                out(0x31, self.mode),
                out(0x40, 0x08), // Synchronize the character clock
                out(0x52, self.colors),
                out(0x53, self.layers),
            ]
            .concat(),
        );
        for (address, value) in (0xF3C8_u16..).zip(row) {
            let [low, high] = address.to_le_bytes();
            program.extend([0x3E, value, 0x32, low, high]); // LD A, value; LD (address), A
        }
        #[rustfmt::skip]
        program.extend([
            0x21, 0xC8, 0xF3,   // LD HL, 0xF3C8
            0x11, 0x40, 0xF4,   // LD DE, 0xF440
            0x01, 0x40, 0x0B,   // LD BC, 24 * 120
            0xED, 0xB0,         // LDIR
        ]);
        if self.has_cursor {
            program.extend([out(0x51, 0x81), out(0x50, 0), out(0x50, 0)].concat());
        }
        // The CRT controller still receives the contents of the main RAM while a plane of the graphics RAM hides them
        // from the CPU.
        program.extend(out(0x5C, 0));
        program.extend(self.program);
        program.push(HALT);

        let mut characters = [0; CHARACTER_ROM_SIZE];
        characters[usize::from(PATTERN) * 8..][..8].copy_from_slice(&PATTERN_LINES);
        characters[usize::from(SOLID) * 8..][..8].copy_from_slice(&[0xFF; 8]);
        let Self { scan_rate, cards, .. } = *self;
        let configuration = Configuration { scan_rate, cards, ..Default::default() };
        let mut machine = machine_with_configuration(&program, &characters, configuration);
        // The display starts at the end of the next frame. The monitor then takes a few frames to lock onto it.
        (0..12).for_each(|_| machine.run_frame());
        machine
    }
}

/// Returns the dots of a line of the picture, where each digit is a color, and black is represented by a dot.
pub fn dots(machine: &Pc8801, left: usize, line: usize, width: usize) -> String {
    machine.monitor().picture()[line * Monitor::WIDTH + left..][..width]
        .iter()
        .map(|color| if *color == 0 { '.' } else { (b'0' + color).into() })
        .collect()
}

/// Returns the color and the width of each run of dots of a line.
pub fn runs(line: &str) -> Vec<(char, usize)> {
    line.as_bytes().chunk_by(|a, b| a == b).map(|dots| (dots[0].into(), dots.len())).collect()
}

/// Returns the white dots of a line of a character on the red background.
fn pattern_dots(pattern: u8, dot_width: usize) -> String {
    (0..8)
        .rev()
        .flat_map(|bit| [if pattern >> bit & 1 != 0 { '7' } else { '2' }].repeat(dot_width))
        .collect()
}

/// The text covers 640 dots, and 200 lines at 15 kHz or 400 lines at 24 kHz. The border surrounds it, from 2 dots after
/// its end. Wide characters begin a dot later than narrow ones, and the last dot of a row lasts until the border while
/// the character clock synchronizes with the CRT controller. Each case is given with the number of lines to look at
/// from the top of the text, as rows of 20 end with blank lines at 15 kHz.
#[test_case(ScanRate::Khz15, FORMAT_25_ROWS, TOP_15_KHZ, 200)]
#[test_case(ScanRate::Khz15, FORMAT_20_ROWS, TOP_15_KHZ + 4, 8)]
#[test_case(ScanRate::Khz24, FORMAT_25_ROWS_24_KHZ, TOP_24_KHZ, 400)]
#[test_case(ScanRate::Khz24, FORMAT_20_ROWS_24_KHZ, TOP_24_KHZ - 8, 400)]
fn position(scan_rate: ScanRate, format: [u8; 5], top: usize, lines: usize) {
    let text = "7".repeat(640);
    for (settings, text) in [(COLUMNS_80, format!("{text}22")), (0, format!("2{text}7"))] {
        let machine = Screen { format, settings, ..Screen::new(scan_rate) }.display();
        let expected = format!("{}{text}{}", "1".repeat(LEFT), "1".repeat(38));
        for line in top..top + lines {
            assert_eq!(expected, dots(&machine, 0, line, Monitor::WIDTH), "line {line}");
        }
        assert_eq!("1".repeat(80), dots(&machine, LEFT + 8, top - 1, 80));
    }
}

/// Each line of a character takes two lines of the picture at 24 kHz. Only even positions are visible with 40 columns,
/// where dots are twice as wide.
#[test_case(ScanRate::Khz15, TOP_15_KHZ, 1)]
#[test_case(ScanRate::Khz24, TOP_24_KHZ, 2)]
fn characters(scan_rate: ScanRate, top: usize, line_height: usize) {
    let text = &[PATTERN, SOLID, PATTERN, 0][..];
    let narrow = Screen { text, ..Screen::new(scan_rate) }.display();
    let wide = Screen { text, settings: 0, ..Screen::new(scan_rate) }.display();
    for line in 0..8 * line_height {
        let pattern = PATTERN_LINES[line / line_height];
        let character = pattern_dots(pattern, 1);
        assert_eq!(
            format!("{character}77777777{character}22222222"),
            dots(&narrow, LEFT, top + line, 32)
        );
        let character = pattern_dots(pattern, 2);
        assert_eq!(format!("2{character}{character}"), dots(&wide, LEFT, top + line, 33));
    }
}

/// With 20 rows, the lines that follow those of the characters are blank, except for attributes. At 24 kHz, bit 5 of
/// port 31 has to be clear for it, as the characters otherwise start again from the top.
#[test_case(ScanRate::Khz15, FORMAT_20_ROWS, TOP_15_KHZ + 4, 0, [(7, 8), (8, 0), (9, 0)])]
#[test_case(ScanRate::Khz24, FORMAT_20_ROWS_24_KHZ, TOP_24_KHZ - 8, 0, [(15, 8), (16, 0), (19, 0)])]
#[test_case(ScanRate::Khz24, FORMAT_20_ROWS_24_KHZ, TOP_24_KHZ - 8, ROWS_25, [(15, 8), (16, 1), (19, 2)])]
fn line_spacing(
    scan_rate: ScanRate,
    format: [u8; 5],
    top: usize,
    mode: u8,
    lines: [(usize, usize); 3],
) {
    let text = &[PATTERN, 0];
    let attributes = &[WHITE, [1, UNDERLINE[1]]];
    let machine = Screen { format, mode, text, attributes, ..Screen::new(scan_rate) }.display();
    let row_height = usize::from(format[2] & 0x1F) + 1;
    for row in [0, 1, 19] {
        for (line, number) in lines {
            // The lines of the character are numbered from 1.
            let pattern = if number == 0 { 0 } else { PATTERN_LINES[number - 1] };
            let underline = if line == row_height - 1 { "77777777" } else { "22222222" };
            assert_eq!(
                pattern_dots(pattern, 1) + underline,
                dots(&machine, LEFT, top + row * row_height + line, 16),
                "row {row}, line {line}"
            );
        }
    }
}

/// The bits of semigraphic characters stand for blocks of 4 dots by 2 lines of a character, from the first column to
/// the second one.
#[test_case(ScanRate::Khz15, TOP_15_KHZ, 2)]
#[test_case(ScanRate::Khz24, TOP_24_KHZ, 4)]
fn semigraphics(scan_rate: ScanRate, top: usize, block_height: usize) {
    let attributes = &[WHITE_SEMIGRAPHICS];
    let machine = Screen { text: &[0b0101_0011], attributes, ..Screen::new(scan_rate) }.display();
    for line in 0..4 * block_height {
        let expected = ["77777777", "77772222", "22227777", "22222222"][line / block_height];
        assert_eq!(expected, dots(&machine, LEFT, top + line, 8), "line {line}");
    }
}

/// With 40 columns, the characters that are displayed are in odd positions if the horizontal retrace lasts for an odd
/// number of characters, and the border follows them. The last one goes on for a character after the end of the line,
/// where the synchronization puts the next ones back in even positions.
#[test]
fn odd_retrace() {
    let [rows, lines, cursor, retrace, attributes] = FORMAT_25_ROWS;
    let format = [rows, lines, cursor, retrace + 1, attributes];
    let machine = Screen { format, settings: 0, ..Screen::new(ScanRate::Khz15) }.display();
    let line = dots(&machine, 0, TOP_15_KHZ, Monitor::WIDTH);
    assert_eq!(format!("2{}72", "7".repeat(640)), line.trim_matches('1'));
}

/// Port 53 hides the text, the cursor and the reverse attribute, but not the lines of the other attributes. These go on
/// for the 2 dots between the text and the border.
#[test_case(&[REVERSE], "22"; "reverse")]
#[test_case(&[UNDERLINE], "77"; "underline")]
fn hidden_text(attributes: &[[u8; 2]], last_line: &str) {
    let text = &[0, SOLID];
    let screen = Screen { text, attributes, has_cursor: true, ..Screen::new(ScanRate::Khz15) };
    let visible = screen.display();
    let hidden = Screen { layers: 1, ..screen }.display();
    assert_ne!("2".repeat(640), dots(&visible, LEFT, TOP_15_KHZ, 640));
    assert_eq!("2".repeat(642) + "1", dots(&hidden, LEFT, TOP_15_KHZ, 643));
    assert_eq!(last_line.repeat(321) + "1", dots(&hidden, LEFT, TOP_15_KHZ + 7, 643));
}

/// The text has the colors of its attributes, or is white in the monochrome mode. The background is black in the mode
/// of color graphics.
#[test_case(0, 0, "22222222111111112222222233333333"; "color")]
#[test_case(MONOCHROME, 0, "22222222777777777777777777777777"; "monochrome")]
#[test_case(0, COLOR_GRAPHICS, "........111111112222222233333333"; "color graphics")]
fn colors(monochrome: u8, mode: u8, expected: &str) {
    let text = &[0, SOLID, SOLID, SOLID];
    let attributes = &[[0, 0x08], [1, 0x28], [2, 0x48], [3, 0x68]];
    let settings = COLUMNS_80 | monochrome;
    let screen = Screen { settings, mode, text, attributes, ..Screen::new(ScanRate::Khz15) };
    assert_eq!(expected, dots(&screen.display(), LEFT, TOP_15_KHZ, 32));
}

/// Colors change within a line, as soon as ports 31 and 52 are written to. The writes are 20 clock cycles apart, but
/// port 31 takes its value at the beginning of the write signal, 2 cycles earlier than port 52.
#[test]
fn port_writes_within_line() {
    let program = [
        &out(0x52, 0x21)[..],
        &out(0x52, 0x31),
        &out(0x31, ROWS_25 | COLOR_GRAPHICS),
        &out(0x31, ROWS_25),
        &[0x18, 0xEE], // JR -18
    ]
    .concat();
    let screen = Screen { text: &[0], program: &program, ..Screen::new(ScanRate::Khz15) };
    // DMA transfers are over by the last line of the row.
    let line = dots(&screen.display(), LEFT, TOP_15_KHZ + 7, 640);
    let runs = runs(&line);
    let start = (1..).find(|index| runs[*index].0 == '2').unwrap();
    for ((color, width), (expected_color, cycles)) in
        runs[start..].iter().zip([('2', 20), ('3', 18), ('.', 20)])
    {
        let expected = ScanRate::Khz15.dot_frequency() * f64::from(cycles) / CPU_FREQUENCY as f64;
        assert_eq!(expected_color, *color);
        assert!((*width as f64 - expected).abs() < 1.5, "unexpected line: {line}");
    }
}

/// The border only begins on the 40th line of the vertical retrace, which is the 9th one of the picture at 24 kHz.
#[test]
fn blank_lines() {
    let machine = Screen::new(ScanRate::Khz24).display();
    for line in 0..TOP_24_KHZ {
        let expected = if line < 8 { "." } else { "1" };
        assert_eq!(expected.repeat(640), dots(&machine, LEFT, line, 640), "line {line}");
    }
}

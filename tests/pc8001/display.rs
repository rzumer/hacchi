//! Tests of the picture, whose dots are compared as text, with one character for each.

use super::*;
use hacchi::monitor::Monitor;
use test_case::test_case;

const SETTINGS: u8 = 0x30;
const CONTROL: u8 = 0x40;

/// The settings of the display.
const COLUMNS_40: u8 = 0;
pub const COLUMNS_80: u8 = 1 << 0;
pub const COLOR: u8 = 0;
pub const MONOCHROME: u8 = 1 << 1;

/// The parameters that N-BASIC uses to display 20 rows of 10 lines.
const FORMAT_20_ROWS: [u8; 5] = [0xCE, 0x93, 0x69, 0xBE, 0x13];
/// The parameter that enables color attributes.
pub const COLOR_ATTRIBUTES: u8 = 0x53;

const TEXT_ADDRESS: u16 = 0xF300;
const CHARACTERS_PER_ROW: usize = 80;

/// The position of the text in the picture with 25 rows. Wide characters start a dot earlier.
pub const LEFT_80_COLUMNS: usize = 40;
const LEFT_40_COLUMNS: usize = 39;
pub const TOP: usize = 10;

/// A character whose lines are all different from each other, and are not symmetric.
pub const PATTERN: u8 = b'A';
#[rustfmt::skip]
const PATTERN_LINES: [u8; 8] = [
    0b1000_0000, 0b0100_0001, 0b0010_0010, 0b0001_0011, 0b0000_1100, 0b0000_0101, 0b1111_0110, 0b1010_0111,
];
/// A character whose dots are all lit.
pub const SOLID: u8 = 0xFF;

/// Returns a machine that displays the same text on each row, with up to 20 attributes. Those are made of the number of
/// characters that precede them, and of a code.
fn display(format: [u8; 5], settings: u8, text: &[u8], attributes: &[[u8; 2]]) -> Pc8001 {
    display_then(Configuration::default(), &[HALT], format, settings, text, attributes)
}

/// Returns a machine with the given configuration that displays the same text on each row, and
/// runs the given instructions at the same time.
pub fn display_then(
    configuration: impl Into<Model>,
    instructions: &[u8],
    format: [u8; 5],
    settings: u8,
    text: &[u8],
    attributes: &[[u8; 2]],
) -> Pc8001 {
    let mut row = [0; CHARACTERS_PER_ROW + 2 * 20];
    let (characters, attribute_bytes) = row.split_at_mut(CHARACTERS_PER_ROW);
    characters[..text.len()].copy_from_slice(text);
    // The last attribute is repeated until the end.
    let last = attributes.last().unwrap_or(&[0, 0]);
    for (bytes, attribute) in
        attribute_bytes.chunks_mut(2).zip(attributes.iter().chain(std::iter::repeat(last)))
    {
        bytes.copy_from_slice(attribute);
    }

    let mut program = display_program(format);
    program.extend(out(SETTINGS, settings));
    // The character clock synchronizes with the CRT controller once the display has started.
    program.extend(out(CONTROL, 0x08));
    for (address, value) in (TEXT_ADDRESS..).zip(row) {
        let [low, high] = address.to_le_bytes();
        program.extend([0x3E, value, 0x32, low, high]); // LD A, value; LD (address), A
    }
    #[rustfmt::skip]
    program.extend([
        0x21, 0x00, 0xF3, // LD HL, 0xF300
        0x11, 0x78, 0xF3, // LD DE, 0xF378
        0x01, 0x40, 0x0B, // LD BC, 24 * 120
        0xED, 0xB0, // LDIR
    ]);
    program.extend(instructions);

    let mut rom = [0; CHARACTER_ROM_SIZE];
    rom[usize::from(PATTERN) * 8..][..8].copy_from_slice(&PATTERN_LINES);
    rom[usize::from(SOLID) * 8..][..8].copy_from_slice(&[0xFF; 8]);

    let mut machine = machine_with_configuration(&program, &rom, configuration);
    // The program ends within a frame, and the display starts at the end of the next one. The monitor then takes up to
    // 440 lines to lock onto it.
    for _ in 0..12 {
        machine.run_frame();
    }
    machine
}

/// Returns the dots of a line of the picture, where each digit is a color, and black is represented by a dot.
pub fn dots(machine: &Pc8001, left: usize, line: usize, width: usize) -> String {
    let start = line * Monitor::WIDTH + left;
    machine.monitor().picture()[start..start + width]
        .iter()
        .map(|color| if *color == 0 { '.' } else { (b'0' + color).into() })
        .collect()
}

/// Returns the expected dots for a line of a character.
fn expected_dots(pattern: u8, color: char, dot_width: usize) -> String {
    (0..8)
        .rev()
        .flat_map(|bit| [if pattern >> bit & 1 != 0 { color } else { '.' }].repeat(dot_width))
        .collect()
}

/// The text covers 640 dots and 200 lines, at a position that depends on the synchronization signals.
#[test_case(FORMAT_25_ROWS, COLUMNS_80, LEFT_80_COLUMNS, TOP; "80x25 characters")]
#[test_case(FORMAT_25_ROWS, COLUMNS_40, LEFT_40_COLUMNS, TOP; "40x25 characters")]
#[test_case(FORMAT_20_ROWS, COLUMNS_80, LEFT_80_COLUMNS, TOP + 4; "80x20 characters")]
#[test_case(FORMAT_20_ROWS, COLUMNS_40, LEFT_40_COLUMNS, TOP + 4; "40x20 characters")]
fn position(format: [u8; 5], columns: u8, left: usize, top: usize) {
    let reverse = [0, 0x04];
    let machine = display(format, columns | MONOCHROME, &[], &[reverse]);
    let picture = machine.monitor().picture();

    let lit: Vec<_> = (0..picture.len()).filter(|index| picture[*index] != 0).collect();
    let columns = lit.iter().map(|index| index % Monitor::WIDTH);
    let rows = lit.iter().map(|index| index / Monitor::WIDTH);
    assert_eq!((Some(left), Some(left + 639)), (columns.clone().min(), columns.max()));
    assert_eq!((Some(top), Some(top + 199)), (rows.clone().min(), rows.max()));
}

/// Characters are displayed from the most significant bit. Only even positions are visible with 40 columns, where dots
/// are twice as wide.
#[test]
fn characters() {
    let text = [PATTERN, SOLID, PATTERN, 0];
    let narrow = display(FORMAT_25_ROWS, COLUMNS_80 | MONOCHROME, &text, &[]);
    let wide = display(FORMAT_25_ROWS, COLUMNS_40 | MONOCHROME, &text, &[]);

    for (line, pattern) in PATTERN_LINES.into_iter().enumerate() {
        let character = expected_dots(pattern, '7', 1);
        assert_eq!(
            format!("{character}77777777{character}........"),
            dots(&narrow, LEFT_80_COLUMNS, TOP + line, 32)
        );
        let character = expected_dots(pattern, '7', 2);
        assert_eq!(format!("{character}{character}"), dots(&wide, LEFT_40_COLUMNS, TOP + line, 32));
    }
}

/// Lines that follow the 8th one are blank, except for attributes.
#[test]
fn line_spacing() {
    let machine =
        display(FORMAT_20_ROWS, COLUMNS_80 | MONOCHROME, &[SOLID, SOLID], &[[0, 0x00], [1, 0x20]]);
    for line in 0..10 {
        let expected = match line {
            0..=7 => "7777777777777777",
            8 => "................",
            _ => "........77777777", // Underline
        };
        assert_eq!(expected, dots(&machine, LEFT_80_COLUMNS, TOP + 4 + line, 16), "line {line}");
    }
}

/// The bits of semigraphic characters stand for blocks of 4x2 dots: the first column, then the second one.
/// They are selected by different attributes depending on the color mode.
#[test_case(0x13, MONOCHROME, 0x80)]
#[test_case(COLOR_ATTRIBUTES, COLOR, 0xF8)]
fn semigraphics(attribute_format: u8, color: u8, attribute: u8) {
    let mut format = FORMAT_25_ROWS;
    format[4] = attribute_format;
    let machine = display(format, COLUMNS_80 | color, &[0b0101_0011], &[[0, attribute]]);

    for (line, expected) in ["77777777", "7777....", "....7777", "........"].iter().enumerate() {
        for line in [2 * line, 2 * line + 1] {
            assert_eq!(*expected, dots(&machine, LEFT_80_COLUMNS, TOP + line, 8), "line {line}");
        }
    }
}

/// The secret attribute only hides the character itself. Reversal applies last.
#[test_case(0x00, "7.......", ".7.....7", "7.7..777"; "none")]
#[test_case(0x04, ".7777777", "7.77777.", ".7.77..."; "reverse")]
#[test_case(0x01, "........", "........", "........"; "secret")]
#[test_case(0x05, "77777777", "77777777", "77777777"; "reverse secret")]
#[test_case(0x10, "77777777", ".7.....7", "7.7..777"; "overline")]
#[test_case(0x20, "7.......", ".7.....7", "77777777"; "underline")]
#[test_case(0x21, "........", "........", "77777777"; "secret underline")]
#[test_case(0x24, ".7777777", "7.77777.", "........"; "reverse underline")]
fn attributes(attribute: u8, first: &str, second: &str, last: &str) {
    let machine = display(FORMAT_25_ROWS, COLUMNS_80 | MONOCHROME, &[PATTERN], &[[0, attribute]]);
    assert_eq!(first, dots(&machine, LEFT_80_COLUMNS, TOP, 8));
    assert_eq!(second, dots(&machine, LEFT_80_COLUMNS, TOP + 1, 8));
    assert_eq!(last, dots(&machine, LEFT_80_COLUMNS, TOP + 7, 8));
}

/// Color attributes are in the same order as the colors of N-BASIC, and change along with the character that they apply
/// to. They are ignored in the monochrome mode.
#[test]
fn colors() {
    let mut format = FORMAT_25_ROWS;
    format[4] = COLOR_ATTRIBUTES;
    let attributes: Vec<_> = (0..8).map(|color| [color, color << 5 | 0x08]).collect();

    let color = display(format, COLUMNS_80 | COLOR, &[SOLID; 8], &attributes);
    let expected: String = ["........".into()]
        .into_iter()
        .chain((1..8).map(|color| color.to_string().repeat(8)))
        .collect();
    assert_eq!(expected, dots(&color, LEFT_80_COLUMNS, TOP, 64));

    let monochrome = display(format, COLUMNS_80 | MONOCHROME, &[SOLID; 8], &attributes);
    assert_eq!("7".repeat(64), dots(&monochrome, LEFT_80_COLUMNS, TOP, 64));
}

/// Displays rows of solid characters in the given colors on a color or a monochrome monitor, and returns the column and
/// the row that the CPU reads while a light pen is held against the picture, or nothing if it detects no light.
fn read_light_pen(colors: &[u8], is_monochrome: bool, position: (usize, usize)) -> Option<[u8; 2]> {
    let mut program = Vec::new();
    // The pen is still there after the first reading, and gives the same position again.
    for _ in 0..2 {
        program.extend([0xDB, CRTC_COMMAND, 0xE6, 0x01, 0x28, 0xFA]); // IN A, (0x51); AND 1; JR Z, -6
        program.extend(out(CRTC_COMMAND, 0x60));
        program.extend([0xDB, CRTC_PARAMETER, 0x47, 0xDB, CRTC_PARAMETER]); // IN A, (0x50); LD B, A; IN A, (0x50)
    }
    program.push(HALT);

    let mut format = FORMAT_25_ROWS;
    format[4] = COLOR_ATTRIBUTES;
    let attributes: Vec<_> =
        (0..).zip(colors).map(|(column, color)| [column, color << 5 | 0x08]).collect();
    let text = vec![SOLID; 80];
    let settings = COLUMNS_80 | COLOR;
    let mut machine =
        display_then(Configuration::default(), &program, format, settings, &text, &attributes);
    machine.set_monochrome_monitor(is_monochrome);
    machine.hold_light_pen(Some(position));
    for _ in 0..3 {
        machine.run_frame();
    }
    let [row, column, _] = super::ports::registers(&machine);
    machine.cpu().pins.halt.get().then_some([column, row])
}

/// Columns are 5 too high, and start again from 80h after 79 (月刊マイコン, January 1981, p. 130, figure 3).
#[test_case(0, 0x05)]
#[test_case(74, 0x4F)]
#[test_case(75, 0x80)]
#[test_case(79, 0x84)]
fn light_pen_position(column: usize, expected: u8) {
    let position = (LEFT_80_COLUMNS + 8 * column + 4, TOP + 8 * 3 + 4);
    assert_eq!(Some([expected, 3]), read_light_pen(&[7], false, position));
}

/// The light pen detects a color once enough of its dots are within the tip. The numbers are those of the colors from
/// black to white, where 7 means that the 6 dots of the tip are not enough. On a color monitor, it detects all colors
/// except black and red, from 2 dots for yellow and 1 for white (月刊マイコン, January 1981, pp. 128-131).
#[test_case(false, [7, 3, 7, 2, 2, 1, 2, 1]; "color monitor")]
#[test_case(true, [7, 7, 7, 7, 5, 3, 2, 1]; "monochrome monitor")]
fn light_pen_sensitivity(is_monochrome: bool, dots: [usize; 8]) {
    for (color, dots) in (0..).zip(dots) {
        // Only the character in column 10 is lit.
        let mut colors = [0; 12];
        colors[10] = color;
        for (dots, is_detected) in [(dots - 1, false), (dots, dots <= 6)] {
            let position = (LEFT_80_COLUMNS + 80 - 3 + dots, TOP + 28);
            let reading = read_light_pen(&colors, is_monochrome, position);
            assert_eq!(is_detected, reading.is_some(), "{dots} dots of color {color}");
        }
    }
}

/// The tip of the light pen covers 6 dots on 3 lines.
#[test]
fn light_pen_tip() {
    // Only the character in column 10 is lit.
    let mut colors = [0; 12];
    colors[10] = 7;
    let (left, line) = (LEFT_80_COLUMNS + 80, TOP + 28);
    for (position, is_detected) in [
        ((left - 3, line), false),
        ((left - 2, line), true),
        ((left + 10, line), true),
        ((left + 11, line), false),
        ((left, TOP - 2), false),
        ((left, TOP - 1), true),
        ((left, TOP + 200), true),
        ((left, TOP + 201), false),
    ] {
        assert_eq!(is_detected, read_light_pen(&colors, false, position).is_some(), "{position:?}");
    }
}

/// The levels of the monochrome output follow the order of the color codes: black, blue, red, magenta, green, cyan,
/// yellow and white. Green accounts for about half of the range, red for a quarter and blue for a sixth, and black is
/// set apart.
#[test]
fn monochrome_levels() {
    let machine =
        machine_with_configuration(&[], &[0; CHARACTER_ROM_SIZE], Configuration::default());
    let expected = [0.0, 0.175, 0.234, 0.298, 0.473, 0.594, 0.773, 1.0];
    for (color, expected) in (0..).zip(expected) {
        let level = machine.monochrome_level(color);
        assert!((level - expected).abs() < 0.001, "color {color}: {level}");
    }
}

/// The character clock restarts from the horizontal retrace while it synchronizes with the CRT controller. The
/// characters at odd positions are therefore the visible ones with 40 columns if that interval lasts for an odd number
/// of characters.
#[test]
fn odd_horizontal_retrace() {
    let mut format = FORMAT_25_ROWS;
    format[3] -= 1;
    let machine = display(format, COLUMNS_40 | MONOCHROME, &[0, PATTERN, 0, SOLID, SOLID, 0], &[]);

    for (line, pattern) in PATTERN_LINES.into_iter().enumerate() {
        let expected = expected_dots(pattern, '7', 2) + &"7".repeat(16) + &".".repeat(16);
        assert!(
            dots(&machine, 0, TOP + line, Monitor::WIDTH).contains(&expected),
            "unexpected line {line}: {}",
            dots(&machine, 0, TOP + line, Monitor::WIDTH)
        );
    }
}

/// Settings take effect in the middle of a line, as soon as they are written. They change every 36 clock cycles here.
#[test]
fn settings_within_line() {
    #[rustfmt::skip]
    let switch_color_mode = [
        0x3E, COLUMNS_80 | COLOR, // LD A, n
        0xD3, SETTINGS, // OUT (n), A
        0xEE, MONOCHROME, // XOR n
        0x18, 0xFA, // JR -6
    ];
    let mut format = FORMAT_25_ROWS;
    format[4] = COLOR_ATTRIBUTES;
    let blue = [0, 0x28];
    let machine = display_then(
        Configuration::default(),
        &switch_color_mode,
        format,
        COLUMNS_80,
        &[SOLID; CHARACTERS_PER_ROW],
        &[blue],
    );

    let expected_width = 36.0 * 14.31818 / 3.9936;
    for row in 0..25 {
        // DMA transfers are over by the last line of the row.
        let line = dots(&machine, LEFT_80_COLUMNS, TOP + 8 * row + 7, 640);
        assert!(
            line.bytes().all(|color| color == b'1' || color == b'7'),
            "unexpected line: {line}"
        );

        let widths: Vec<_> =
            line.as_bytes().chunk_by(|left, right| left == right).map(<[u8]>::len).collect();
        assert!(widths.len() > 4, "unexpected line: {line}");
        for width in &widths[1..widths.len() - 1] {
            assert!((*width as f64 - expected_width).abs() < 2.0, "unexpected widths: {widths:?}");
        }
    }
}

/// The first row of a frame is transferred before the vertical retrace, so a new block that software sets during the
/// retrace begins with the second row of the picture, and ends with the first row of the next frame.
#[test]
fn address_change_during_vertical_retrace() {
    // The new block has 24 empty rows before the first row of text.
    let [low, high] = (TEXT_ADDRESS - 24 * 120).to_le_bytes();
    #[rustfmt::skip]
    let mut program = vec![
        0x06, 0x05, // LD B, 5
        0xDB, CONTROL, 0xE6, 0x20, 0x20, 0xFA, // Wait until the vertical retrace ends: IN A, (0x40); AND 0x20; JR NZ
        0xDB, CONTROL, 0xE6, 0x20, 0x28, 0xFA, // Wait until the next one begins: IN A, (0x40); AND 0x20; JR Z
        0x10, 0xF2, // DJNZ
    ];
    program.extend(out(DMAC_CHANNEL_2_ADDRESS, low));
    program.extend(out(DMAC_CHANNEL_2_ADDRESS, high));
    program.extend(out(DMAC_CHANNEL_2_COUNT, 0xB7)); // 25 rows of 120 bytes, read from memory
    program.extend(out(DMAC_CHANNEL_2_COUNT, 0x8B));
    program.push(HALT);
    let machine = display_then(
        Configuration::default(),
        &program,
        FORMAT_25_ROWS,
        COLUMNS_80 | MONOCHROME,
        &[SOLID],
        &[],
    );

    let rows: Vec<bool> = (0..25)
        .map(|row| dots(&machine, LEFT_80_COLUMNS, TOP + row * 8, 8) != "........")
        .collect();
    let expected: Vec<bool> = (0..25).map(|row| row == 0).collect();
    assert_eq!(rows, expected);
}

/// The PC-8001 has the text at F300 on its screen as well when it is set to start from B300, since the DMA controller
/// always reads the second bank of RAM.
#[test_case(Ram::Kb16; "16 KB")]
#[test_case(Ram::Kb32; "32 KB")]
fn text_in_lower_bank(ram: Ram) {
    let [low, high] = (TEXT_ADDRESS - 0x4000).to_le_bytes();
    let mut program =
        [out(DMAC_CHANNEL_2_ADDRESS, low), out(DMAC_CHANNEL_2_ADDRESS, high)].concat();
    program.push(HALT);
    let machine = display_then(
        Configuration { ram, ..Configuration::default() },
        &program,
        FORMAT_25_ROWS,
        COLUMNS_80 | MONOCHROME,
        &[PATTERN],
        &[],
    );
    for (line, pattern) in PATTERN_LINES.into_iter().enumerate() {
        let expected = expected_dots(pattern, '7', 1);
        assert_eq!(expected, dots(&machine, LEFT_80_COLUMNS, TOP + line, 8), "line {line}");
    }
}

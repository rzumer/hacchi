//! Tests of the display of the PC-8001mkIISR. Each digit of the expected dots is a color, and black is a dot. The
//! priorities and the effect of the attributes come from the N80SR-BASIC Reference Manual, pp. 1-33 and 1-34.

use super::{BLUE_PLANE, DISPLAY, MAIN_RAM, MK2SR, MODE, N80SR, SR_MODE};
use crate::display::{
    display_then, dots, COLOR, COLOR_ATTRIBUTES, COLUMNS_80, LEFT_80_COLUMNS, MONOCHROME, SOLID,
    TOP,
};
use crate::*;
use test_case::test_case;

/// The other ports of the display.
const HIDDEN_LAYERS: u8 = 0x53;
const PALETTE: u8 = 0x54;

/// The bits of port 31.
const HAS_320_DOTS: u8 = 1 << 2;
const EIGHT_COLORS: u8 = 1 << 4;
const YELLOW: u8 = 6 << 5;

/// The bits of port 33.
const SECOND_PAGE_IN_FRONT: u8 = 1 << 2;
const GRAPHICS_IN_FRONT: u8 = 1 << 3;
const HIRAGANA: u8 = 1 << 4;

/// The codes of attributes, and green for a whole row.
const REVERSE: u8 = 0x04;
const BLACK: u8 = 0x08;
const GREEN_TEXT: [u8; 2] = [0, 0x88];

/// Returns a machine that displays the given text with its attributes on each row, along with graphics in N80SR mode,
/// where each number has its own color in the palette. The graphics RAM holds the bytes that are given with their plane
/// and their address. Then, the values that are given with their port are written.
fn display_graphics(
    bytes: &[(u8, u16, u8)],
    ports: &[(u8, u8)],
    text: &[u8],
    attributes: &[[u8; 2]],
) -> Pc8001 {
    let mut program = out(SR_MODE, N80SR).to_vec();
    for (plane, address, value) in bytes {
        let [low, high] = address.to_le_bytes();
        program.extend(out(BLUE_PLANE + plane, 0));
        program.extend([0x3E, *value, 0x32, low, high]); // LD A, value; LD (address), A
    }
    program.extend(out(MAIN_RAM, 0));
    program.extend((0..8).flat_map(|number| out(PALETTE + number, number)));
    program.extend(ports.iter().flat_map(|(port, value)| out(*port, *value)));
    program.push(HALT);

    let mut format = FORMAT_25_ROWS;
    format[4] = COLOR_ATTRIBUTES;
    display_then(MK2SR, &program, format, COLUMNS_80 | COLOR, text, attributes)
}

/// Returns the bytes of the three planes for 8 dots with colors 0 to 7.
fn eight_colors(address: u16) -> [(u8, u16, u8); 3] {
    [(0, address, 0b0101_0101), (1, address, 0b0011_0011), (2, address, 0b0000_1111)]
}

/// Returns the first 16 dots of the display.
fn first_dots(machine: &Pc8001) -> String {
    dots(machine, LEFT_80_COLUMNS, TOP, 16)
}

/// Each plane holds a bit of the number of a color. With 320 dots, lines are half as long, and the second page fills
/// the second half of the planes.
#[test_case(0, 0x8000, 0xBE7F, ".1234567"; "640 dots")]
#[test_case(HAS_320_DOTS, 0x8000, 0x9F3F, "..11223344556677"; "first page with 320 dots")]
#[test_case(HAS_320_DOTS, 0xA000, 0xBF3F, "..11223344556677"; "second page with 320 dots")]
fn color_modes(mode: u8, first: u16, last: u16, expected: &str) {
    let bytes = [eight_colors(first), eight_colors(last)].concat();
    let ports = [(MODE, DISPLAY | EIGHT_COLORS | mode)];
    let machine = display_graphics(&bytes, &ports, &[], &[]);
    let (width, bottom) = (expected.len(), TOP + 199);
    let right = LEFT_80_COLUMNS + 640 - width;
    assert_eq!(expected, dots(&machine, LEFT_80_COLUMNS, TOP, width));
    assert_eq!(expected, dots(&machine, right, bottom, width));
    assert_eq!(".".repeat(width), dots(&machine, right, TOP, width));
    assert_eq!(".".repeat(width), dots(&machine, LEFT_80_COLUMNS, bottom, width));
}

/// Each page is a plane, or half of one with 320 dots, and port 53 can hide any of them. The others are combined, with
/// the color of the text.
#[test_case(0, 1, 3; "640 dots")]
#[test_case(HAS_320_DOTS, 2, 6; "320 dots")]
fn monochrome_modes(mode: u8, dot_width: usize, pages: u8) {
    let bytes: Vec<_> = (0..pages)
        .map(|page| (page % 3, 0x8000 + 0x2000 * u16::from(page / 3), 0b1000_0000 >> page))
        .collect();
    let mode = (MODE, YELLOW | DISPLAY | mode);
    for hidden_page in 0..7 {
        let ports = [mode, (HIDDEN_LAYERS, 0b10 << hidden_page)];
        let machine = display_graphics(&bytes, &ports, &[], &[GREEN_TEXT]);
        let expected: String = (0..8)
            .flat_map(|page| {
                [if page < pages && page != hidden_page { '4' } else { '6' }].repeat(dot_width)
            })
            .collect();
        assert_eq!(expected, dots(&machine, LEFT_80_COLUMNS, TOP, 8 * dot_width), "{hidden_page}");
    }
}

/// Port 53 also hides the pages of the color modes and the text. The bits of the pages that a mode does not have do
/// nothing.
#[test_case(0, 0b1111_1100, "4444444477777777"; "640 dots")]
#[test_case(0, 0b0000_0010, "44444444........"; "640 dots without the page")]
#[test_case(0, 0b0000_0001, "7777777777777777"; "640 dots without the text")]
#[test_case(HAS_320_DOTS, 0b1111_1000, "4444444477777777"; "320 dots")]
#[test_case(HAS_320_DOTS, 0b0000_0010, "4444444422222222"; "320 dots without the first page")]
#[test_case(HAS_320_DOTS, 0b0000_0101, "7777777777777777"; "320 dots without the second page and the text")]
fn hidden_layers(mode: u8, hidden_layers: u8, expected: &str) {
    let first_page = [0, 1, 2].map(|plane| [(plane, 0x8000, 0xFF), (plane, 0x8001, 0xFF)]).concat();
    let bytes = [&first_page[..], &[(1, 0xA000, 0xFF)]].concat();
    let ports = [(MODE, DISPLAY | EIGHT_COLORS | mode), (HIDDEN_LAYERS, hidden_layers)];
    let machine = display_graphics(&bytes, &ports, &[SOLID], &[GREEN_TEXT]);
    assert_eq!(expected, first_dots(&machine));
}

/// Port 33 selects the order of the text and of the two pages. Color 0 is transparent, and that of the page behind the
/// others is the background, which is cyan here. The text is green, the first page blue, and the second one red.
#[test_case(0, "4444444455221111"; "text, first page, second page")]
#[test_case(SECOND_PAGE_IN_FRONT, "4444444455221122"; "text, second page, first page")]
#[test_case(GRAPHICS_IN_FRONT, "4422111155221111"; "first page, second page, text")]
#[test_case(GRAPHICS_IN_FRONT | SECOND_PAGE_IN_FRONT, "4422112255221122"; "second page, first page, text")]
fn priorities(order: u8, expected: &str) {
    let bytes = [(0, 0x8000, 0b0011_0011), (1, 0xA000, 0b0101_0101)];
    let ports =
        [(PALETTE, 5), (MODE, DISPLAY | EIGHT_COLORS | HAS_320_DOTS), (SR_MODE, N80SR | order)];
    let machine = display_graphics(&bytes, &ports, &[SOLID, 0], &[GREEN_TEXT]);
    assert_eq!(expected, first_dots(&machine));
}

/// In the monochrome modes, the graphics take the attributes of the text, reverse included. When the text is hidden,
/// only its color remains. Neither the priorities nor the palette have an effect. Here, the graphics are under the
/// second half of two characters, of which the second one has another attribute than green.
#[test_case(0, REVERSE, 0, "6666444444446666"; "reverse blank")]
#[test_case(SOLID, REVERSE, 0, "4444444466666666"; "reverse solid")]
#[test_case(SOLID, REVERSE, 1, "6666444466664444"; "hidden reverse solid")]
#[test_case(0, BLACK, 0, "666644446666...."; "black blank")]
#[test_case(SOLID, BLACK, 1, "666644446666...."; "hidden black solid")]
fn monochrome_attributes(text: u8, attribute: u8, hidden_layers: u8, expected: &str) {
    let bytes = [(0, 0x8000, 0b0000_1111), (1, 0x8001, 0b0000_1111)];
    let ports = [
        (PALETTE, 5),
        (HIDDEN_LAYERS, hidden_layers),
        (MODE, YELLOW | DISPLAY),
        (SR_MODE, N80SR | GRAPHICS_IN_FRONT | SECOND_PAGE_IN_FRONT),
    ];
    let attributes = [GREEN_TEXT, [1, attribute], [2, 0x00]];
    let machine = display_graphics(&bytes, &ports, &[text; 2], &attributes);
    assert_eq!(expected, first_dots(&machine));
}

/// While the graphics are off, only the monochrome modes still have a background, unless the text is hidden as well.
#[test_case(EIGHT_COLORS, 0, "........44444444"; "color")]
#[test_case(0, 0, "6666666644444444"; "monochrome")]
#[test_case(0, 1, "................"; "monochrome without text")]
fn hidden_graphics(mode: u8, hidden_layers: u8, expected: &str) {
    let bytes = eight_colors(0x8000);
    let ports = [(PALETTE, 5), (MODE, YELLOW | mode), (HIDDEN_LAYERS, hidden_layers)];
    let machine = display_graphics(&bytes, &ports, &[0, SOLID], &[GREEN_TEXT]);
    assert_eq!(expected, first_dots(&machine));
}

/// The palette changes in the middle of a line, as soon as its port is written. It does every 30 clock cycles here, as
/// there are no WAIT states.
#[test]
fn palette_within_line() {
    #[rustfmt::skip]
    let program = [
        &out(SR_MODE, N80SR)[..],
        &out(MODE, DISPLAY | EIGHT_COLORS),
        &[
            0xEE, 0x07,        // XOR 7
            0xD3, PALETTE,     // OUT (n), A
            0x18, 0xFA,        // JR -6
        ],
    ].concat();
    let machine = display_then(MK2SR, &program, FORMAT_25_ROWS, COLUMNS_80 | MONOCHROME, &[], &[]);
    // DMA transfers are over by the last line of the row.
    let line = dots(&machine, LEFT_80_COLUMNS, TOP + 7, 640);
    let widths: Vec<_> = line.as_bytes().chunk_by(|a, b| a == b).map(<[u8]>::len).collect();
    let expected = 30.0 * 14.31818 / 3.9936;
    assert!(widths.len() > 4, "unexpected line: {line}");
    for width in &widths[1..widths.len() - 1] {
        assert!((*width as f64 - expected).abs() < 2.0, "unexpected widths: {widths:?}");
    }
}

/// Bit 4 of port 33 selects the other half of the character generator, in every mode, for the characters that are
/// already on the screen as well.
#[test_case(0, "7777777777777777")]
#[test_case(HIRAGANA, "................"; "hiragana")]
#[test_case(N80SR | HIRAGANA, "................"; "hiragana in N80SR mode")]
fn hiragana(mode: u8, expected: &str) {
    let program = [&out(SR_MODE, mode)[..], &[HALT]].concat();
    let mut machine =
        display_then(MK2SR, &program, FORMAT_25_ROWS, COLUMNS_80 | MONOCHROME, &[SOLID; 2], &[]);
    machine.set_hiragana(&[0; CHARACTER_ROM_SIZE]);
    machine.run_frame();
    machine.run_frame();
    assert_eq!(expected, first_dots(&machine));
}

/// A reset clears the choice of characters and the color of the background. The program only sets them the first time,
/// when no key is pressed.
#[test]
fn reset() {
    #[rustfmt::skip]
    let program = [
        &[
            0xDB, 0x00,  // IN A, (0)
            0x3C,        // INC A
            0x3E, N80SR, // LD A, n
            0x20, 0x06,  // JR NZ, 6
        ],
        &out(MODE, YELLOW | DISPLAY)[..],
        &[
            0x3E, N80SR | HIRAGANA, // LD A, n
            0xD3, SR_MODE,          // OUT (n), A
            HALT,
        ],
    ].concat();
    let text = [SOLID, 0];
    let mut machine =
        display_then(MK2SR, &program, FORMAT_25_ROWS, COLUMNS_80 | MONOCHROME, &text, &[]);
    machine.set_hiragana(&[0; CHARACTER_ROM_SIZE]);
    machine.run_frame();
    machine.run_frame();
    assert_eq!("6666666666666666", first_dots(&machine));

    machine.keyboard().set_key(0, 0, true);
    machine.set_reset_button(true);
    machine.set_reset_button(false);
    for _ in 0..12 {
        machine.run_frame();
    }
    assert_eq!("77777777........", first_dots(&machine));
}

/// Outside of N80SR mode, the graphics are those of the PC-8001mkII. The ports of the priorities, of the layers and of
/// the palette do nothing.
#[test]
fn mk2_graphics() {
    let bytes = [(0, 0x8000, 0b0000_1111), (0, 0x8001, 0b0000_1111), (1, 0x8001, 0xFF)];
    let ports = [
        (PALETTE, 5),
        (HIDDEN_LAYERS, 0xFF),
        (MODE, YELLOW | DISPLAY | 1 << 2),
        (SR_MODE, GRAPHICS_IN_FRONT | SECOND_PAGE_IN_FRONT),
    ];
    let machine = display_graphics(&bytes, &ports, &[SOLID, 0], &[GREEN_TEXT]);
    assert_eq!("44444444....6666", first_dots(&machine));
}

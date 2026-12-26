//! Tests of the graphics of the PC-8001mkII. Each digit of the expected dots is a color, and black is a dot.

use super::sr::MK2SR;
use super::MK2;
use crate::display::{
    display_then, dots, COLOR, COLOR_ATTRIBUTES, COLUMNS_80, LEFT_80_COLUMNS, MONOCHROME, PATTERN,
    SOLID, TOP,
};
use crate::n_basic::{boot_with_configuration, run_frames, type_text};
use crate::*;
use hacchi::cpu::register::RegisterPairType;
use hacchi::pc8001::{Mk2SrBasic, Mk2SrConfiguration};
use std::{env, fs};
use test_case::test_case;

/// The port that controls the graphics, and its bits.
const MODE: u8 = 0x31;
const COLOR_SET: u8 = 1 << 2;
const DISPLAY: u8 = 1 << 3;
const FOUR_COLORS: u8 = 1 << 4;
const YELLOW: u8 = 6 << 5;

/// The ports that select the graphics RAM and the main RAM.
const GRAPHICS_RAM: u8 = 0x5C;
const MAIN_RAM: u8 = 0x5F;

const NOP: u8 = 0x00;
const PUSH_HL: u8 = 0xE5;

/// Returns a machine that displays graphics with the given mode, behind green text that starts with the given
/// characters and has the given attributes on each row. The bytes given with their addresses are in the graphics RAM.
fn display_graphics(mode: u8, text: &[u8], attributes: &[[u8; 2]], bytes: &[(u16, u8)]) -> Pc8001 {
    let mut program = [out(MODE, mode), out(GRAPHICS_RAM, 0)].concat();
    for (address, value) in bytes {
        let [low, high] = address.to_le_bytes();
        program.extend([0x3E, *value, 0x32, low, high]); // LD A, value; LD (address), A
    }
    program.extend(out(MAIN_RAM, 0));
    program.push(HALT);

    let mut format = FORMAT_25_ROWS;
    format[4] = COLOR_ATTRIBUTES;
    let green = [0, 0x88];
    let attributes = [&[green], attributes].concat();
    display_then(MK2, &program, format, COLUMNS_80 | COLOR, text, &attributes)
}

/// Every mode displays the first byte at the top left and the last one at the bottom right, from the most significant
/// bit, with its own colors.
#[test_case(DISPLAY | COLOR_SET, "...66.66", "........"; "640 dots in a color")]
#[test_case(DISPLAY, "66644644", "66666666"; "640 dots in the color of the text")]
#[test_case(DISPLAY | FOUR_COLORS, "..224466", "........"; "320 dots with black, red and green")]
#[test_case(DISPLAY | FOUR_COLORS | COLOR_SET, "11335566", "11111111"; "320 dots with blue, magenta and cyan")]
#[test_case(COLOR_SET, "........", "........"; "hidden")]
fn modes(mode: u8, expected: &str, background: &str) {
    let bytes = [(0x8000, 0b00_01_10_11), (0xBE7F, 0b00_01_10_11)];
    let machine = display_graphics(YELLOW | mode, &[], &[], &bytes);
    let (right, bottom) = (LEFT_80_COLUMNS + 632, TOP + 199);
    assert_eq!(expected, dots(&machine, LEFT_80_COLUMNS, TOP, 8));
    assert_eq!(expected, dots(&machine, right, bottom, 8));
    assert_eq!(background, dots(&machine, right, TOP, 8));
    assert_eq!(background, dots(&machine, LEFT_80_COLUMNS, bottom, 8));

    // There are no graphics around the 640x200 dots.
    assert_eq!(".", dots(&machine, LEFT_80_COLUMNS - 1, TOP, 1));
    assert_eq!(".", dots(&machine, right + 8, TOP, 1));
    assert_eq!(".", dots(&machine, LEFT_80_COLUMNS, TOP - 1, 1));
    assert_eq!(".", dots(&machine, LEFT_80_COLUMNS, bottom + 1, 1));
}

/// The dots of the text hide the graphics, which appear between them.
#[test]
fn text_in_front() {
    let bytes = [(0x8000, 0xFF), (0x8001, 0xFF)];
    let machine = display_graphics(YELLOW | DISPLAY | COLOR_SET, &[SOLID, PATTERN], &[], &bytes);
    assert_eq!("4444444446666666", dots(&machine, LEFT_80_COLUMNS, TOP, 16));
}

/// The graphics in the color of the text are combined with it before the reverse attribute, as on the first PC-8801
/// (PC-8801 N88-BASIC 解析マニュアル, p. 253). This attribute does not apply to those of the other modes. Here, the
/// second character of a row has the given attribute, and there are graphics under its right half. The expected dots
/// are those of its first line and of its last one, which has the underline.
#[test_case(DISPLAY, SOLID, 0x00, "44444444", "44444444"; "solid")]
#[test_case(DISPLAY, SOLID, 0x01, "66664444", "66664444"; "secret solid")]
#[test_case(DISPLAY, SOLID, 0x04, "66666666", "66666666"; "reverse solid")]
#[test_case(DISPLAY, SOLID, 0x05, "44446666", "44446666"; "reverse secret solid")]
#[test_case(DISPLAY, 0, 0x20, "66664444", "44444444"; "underlined blank")]
#[test_case(DISPLAY, 0, 0x24, "44446666", "66666666"; "reverse underlined blank")]
#[test_case(DISPLAY | COLOR_SET, SOLID, 0x04, "....6666", "....6666"; "reverse solid over a color")]
#[test_case(DISPLAY | COLOR_SET, 0, 0x04, "44444444", "44444444"; "reverse blank over a color")]
fn attributes(mode: u8, character: u8, attribute: u8, first: &str, last: &str) {
    let bytes = [(0x8001, 0b0000_1111), (0x8001 + 7 * 80, 0b0000_1111)];
    let machine = display_graphics(YELLOW | mode, &[0, character], &[[1, attribute]], &bytes);
    assert_eq!(first, dots(&machine, LEFT_80_COLUMNS + 8, TOP, 8));
    assert_eq!(last, dots(&machine, LEFT_80_COLUMNS + 8, TOP + 7, 8));
}

/// The levels of the monochrome output are those that the equations of the nodes of its ladder give. They are within
/// 0.02 of evenly spaced ones.
#[test]
fn monochrome_levels() {
    let machine = machine_with_configuration(&[], &[0; CHARACTER_ROM_SIZE], MK2);
    let expected = [0.0, 0.135, 0.275, 0.422, 0.556, 0.697, 0.846, 1.0];
    for (color, expected) in (0..).zip(expected) {
        let level = machine.monochrome_level(color);
        assert!((level - expected).abs() < 0.001, "color {color}: {level}");
    }
}

/// The mode changes in the middle of a line, as soon as port 31 is written. It does every 33 clock cycles here, and the
/// dots of the graphics RAM stay in place.
#[test]
fn mode_within_line() {
    #[rustfmt::skip]
    let program = [
        0xD3, GRAPHICS_RAM,     // OUT (n), A
        0x21, 0x30, 0x82,       // LD HL, 0x8230, the beginning of the 8th line
        0x11, 0x31, 0x82,       // LD DE, 0x8231
        0x01, 0x4F, 0x00,       // LD BC, 79
        0x36, 0x01,             // LD (HL), 1
        0xED, 0xB0,             // LDIR
        0xD3, MAIN_RAM,         // OUT (n), A
        0x3E, YELLOW | DISPLAY, // LD A, n
        0xD3, MODE,             // OUT (n), A
        0xEE, YELLOW,           // XOR n
        0x18, 0xFA,             // JR -6
    ];
    let machine = display_then(MK2, &program, FORMAT_25_ROWS, COLUMNS_80 | MONOCHROME, &[], &[]);
    // DMA transfers are over by the last line of the row.
    let line = dots(&machine, LEFT_80_COLUMNS, TOP + 7, 640);
    let mut colors = line.bytes().enumerate();
    assert!(
        colors.all(|(dot, color)| (color == b'7') == (dot % 8 == 7)),
        "unexpected line: {line}"
    );
    let background = line.replace('7', "");
    let widths: Vec<_> = background.as_bytes().chunk_by(|a, b| a == b).map(<[u8]>::len).collect();
    let expected = 33.0 * 14.31818 / 3.9936 * 7.0 / 8.0;
    assert!(widths.len() > 4, "unexpected line: {line}");
    for width in &widths[1..widths.len() - 1] {
        assert!((*width as f64 - expected).abs() < 2.0, "unexpected widths: {widths:?}");
    }
}

/// Returns the beginning of a program that displays graphics without text, whose DMA would also stop the CPU. The CRT
/// controller is reset and gets its parameters, but its display does not start.
pub fn display_without_text(mode: u8) -> Vec<u8> {
    let mut program = display_program(FORMAT_25_ROWS)[..6 * out(0, 0).len()].to_vec();
    program.extend(out(MODE, mode));
    program
}

/// Returns the number of times that a loop runs in 60 frames after the given setup, given the value of port 31 and the
/// port that selects the RAM.
pub fn count_loops(configuration: impl Into<Model>, setup: &[u8], mode: u8, ram: u8) -> u64 {
    let mut program = display_without_text(mode);
    program.extend(setup);
    program.extend(out(ram, 0));
    program.extend([0x18, 0xFE]); // JR -2
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    let end = machine.elapsed_cycles() + 60 * 256 * 896 * CPU_FREQUENCY / 14_318_180;
    let mut loops = 0;
    while machine.elapsed_cycles() < end {
        machine.step();
        loops += 1;
    }
    loops
}

/// While the graphics RAM is selected and displayed, the CPU only runs during the retraces, except for 9 characters of
/// each horizontal one. The display takes 200 lines of 80 characters out of 256 lines of 112 characters.
#[test]
fn cpu_stop() {
    let expected = count_loops(MK2, &[], DISPLAY, MAIN_RAM);
    assert_eq!(expected, count_loops(MK2, &[], 0, GRAPHICS_RAM));
    let ratio = count_loops(MK2, &[], DISPLAY, GRAPHICS_RAM) as f64 / expected as f64;
    let expected = 1.0 - (200.0 * 89.0) / (256.0 * 112.0);
    assert!((ratio - expected).abs() < 0.02, "{ratio}");
}

/// A loop selects the graphics RAM, runs instructions, and selects the main RAM again. On a real machine, 44 clock
/// cycles of instructions always fit in a horizontal retrace, and 48 never do, WAIT states aside
/// (<https://codeknowledge.livedoor.blog/archives/29047668.html>). The rest then waits for the next line.
#[test_case(&[PUSH_HL, PUSH_HL, PUSH_HL, PUSH_HL], true; "44 clock cycles")]
#[test_case(&[PUSH_HL, PUSH_HL, PUSH_HL, NOP, PUSH_HL], false; "48 clock cycles")]
fn instructions_within_retrace(instructions: &[u8], expected: bool) {
    let mut program = display_without_text(DISPLAY);
    let start = program.len() as u16;
    program.extend([0x31, 0x00, 0xC0]); // LD SP, 0xC000
    program.extend([0xD3, GRAPHICS_RAM]); // OUT (n), A
    program.extend(instructions);
    program.extend([0xD3, MAIN_RAM]); // OUT (n), A
    program.extend([0xC3, start as u8, 0x00]); // JP start
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], MK2);
    run_frames(&mut machine, 2);
    while machine.is_vertical_retrace() {
        machine.step();
    }

    let mut run_loops = |loops| {
        for _ in 0..loops {
            machine.step();
            while machine.cpu().registers[RegisterPairType::PC] != start {
                machine.step();
            }
        }
        machine.elapsed_cycles()
    };
    let start = run_loops(10);
    let lines = (run_loops(100) - start) * 14_318_180 / (896 * CPU_FREQUENCY);
    // Every other loop takes two lines if the instructions do not fit.
    let expected_lines: u64 = if expected { 100 } else { 150 };
    assert!(lines.abs_diff(expected_lines) <= 2, "{lines}");
}

/// The text remains on the screen while the CPU is stopped, as its DMA goes on.
#[test]
fn text_while_cpu_is_stopped() {
    let program =
        [&out(MODE, DISPLAY | COLOR_SET)[..], &out(GRAPHICS_RAM, 0), &[0x18, 0xFE]].concat();
    let machine =
        display_then(MK2, &program, FORMAT_25_ROWS, COLUMNS_80 | MONOCHROME, &[SOLID], &[]);
    for row in 0..25 {
        assert_eq!("77777777", dots(&machine, LEFT_80_COLUMNS, TOP + 8 * row, 8), "row {row}");
    }
}

/// Text at B300 comes from the main RAM, even while the graphics RAM takes its place for the CPU. It does not come from
/// F300 as on the PC-8001.
#[test_case(MK2; "PC-8001mkII")]
#[test_case(MK2SR; "PC-8001mkIISR")]
fn text_behind_graphics_ram(configuration: impl Into<Model>) {
    #[rustfmt::skip]
    let mut program = vec![
        0x21, 0x00, 0xF3,       // LD HL, 0xF300
        0x11, 0x00, 0xB3,       // LD DE, 0xB300
        0x01, 0xB8, 0x0B,       // LD BC, 25 * 120
        0xED, 0xB0,             // LDIR
        0xAF,                   // XOR A
        0x32, 0x00, 0xF3,       // LD (0xF300), A
    ];
    program.extend([out(DMAC_CHANNEL_2_ADDRESS, 0x00), out(DMAC_CHANNEL_2_ADDRESS, 0xB3)].concat());
    program.extend(out(GRAPHICS_RAM, 0));
    program.push(HALT);
    let settings = COLUMNS_80 | MONOCHROME;
    let machine = display_then(configuration, &program, FORMAT_25_ROWS, settings, &[SOLID], &[]);
    assert_eq!("77777777", dots(&machine, LEFT_80_COLUMNS, TOP, 8));
}

/// N80-BASIC draws a circle and fills it, which sets as many dots as 川村清 counted on a real machine (PC-8001mkII
/// 解析マニュアル II, p. 189).
#[test_case(MK2; "PC-8001mkII")]
#[test_case(Mk2SrConfiguration { basic: Mk2SrBasic::N80, ..MK2SR }; "PC-8001mkIISR")]
#[ignore]
fn n80_basic_circle(configuration: impl Into<Model>) {
    let mut machine = boot_with_configuration(&[0; CHARACTER_ROM_SIZE], configuration);
    // The text would hide some of the dots, so the first command removes the labels of the function keys and the last
    // one clears the rest. Keys that are pressed while a command runs are lost.
    for (command, frames) in [
        ("console ,,0", 60),
        ("cmd cls 2", 120),
        ("cmd screen 0,0,3", 60),
        ("cmd circle (100,100),90,1,,,1", 120),
        ("cmd paint (100,100)", 600),
        ("print chr$(12)", 60),
    ] {
        type_text(&mut machine, &format!("{command}\n"));
        run_frames(&mut machine, frames);
    }
    let is_magenta = |color: &&u8| **color == 0b011;
    assert_eq!(25701, machine.monitor().picture().iter().filter(is_magenta).count());
}

/// N80-BASIC draws 愛 in the middle of the screen with NEC's example for the kanji ROM (PC-8001mkII User's Manual,
/// p. 15-1), in cyan on blue. The image of this ROM must be given in the `KANJI_ROM` environment variable.
#[test]
#[ignore]
fn n80_basic_kanji() {
    let path = env::var("KANJI_ROM").expect("KANJI_ROM must be set to the path of a ROM image");
    let contents = fs::read(path).unwrap().try_into().expect("unexpected size");
    let mut machine = boot_with_configuration(&[0; CHARACTER_ROM_SIZE], MK2);
    machine.connect_kanji_rom(&contents);
    for command in
        ["cmd screen 3", "console ,,0,1", "cmd cls 3", "cmd put(152,92),kanji(&h3026),pset,2,0"]
    {
        type_text(&mut machine, &format!("{command}\n"));
        run_frames(&mut machine, 120);
    }
    // The picture is 4 lines lower with the 20 rows that N80-BASIC starts with. The address of the character follows
    // from its code (PC-8001mkII 解析マニュアル II, p. 210).
    for line in 0..16 {
        let word = 2 * (0x6060 + line);
        let bits = u16::from_be_bytes([contents[word], contents[word + 1]]);
        let expected: String =
            (0..16).rev().map(|bit| if bits >> bit & 1 != 0 { "55" } else { "11" }).collect();
        assert_eq!(expected, dots(&machine, LEFT_80_COLUMNS + 2 * 152, TOP + 4 + 92 + line, 32));
    }
}

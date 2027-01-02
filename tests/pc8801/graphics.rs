//! Tests of the graphics, and of the time that they leave to the CPU.

use super::display::*;
use super::*;
use test_case::test_case;

/// Bits of port 31, along with the one of the color mode.
const LINES_200: u8 = 1 << 0;
const DISPLAY: u8 = 1 << 3;
/// The bit of port 40 that turns the graphics off while a plane is selected.
const FLASHING: u8 = 1 << 4;

/// A palette where the numbers from 0 to 7 have the colors from 1 to 7, and then black. The upper bits have no effect.
#[rustfmt::skip]
const PALETTE: [[u8; 2]; 8] = [
    [0x54, 0xF9], [0x55, 2], [0x56, 3], [0x57, 4], [0x58, 5], [0x59, 6], [0x5A, 7], [0x5B, 0xF8],
];
/// The first byte of each plane, which give the numbers from 0 to 7 to the first dots.
const COLOR_BARS: [(u8, u16, u16, u8); 3] =
    [(0, 0, 1, 0b0101_0101), (1, 0, 1, 0b0011_0011), (2, 0, 1, 0b0000_1111)];

/// Returns a program that writes values to ports.
fn writes(ports: &[[u8; 2]]) -> Vec<u8> {
    ports.iter().flat_map(|&[port, value]| out(port, value)).collect()
}

/// Returns a screen that displays the graphics in the given mode, without text.
fn screen(scan_rate: ScanRate, mode: u8) -> Screen<'static> {
    Screen { mode: ROWS_25 | DISPLAY | mode, text: &[0], ..Screen::new(scan_rate) }
}

/// In the color mode, the graphics are 2 dots to the right of the text, which hides them. All dots have the colors of
/// the palette, except for the first 2. Every other line is black at 24 kHz.
#[test]
fn color() {
    let text = &[0, 0, SOLID, 0];
    for (scan_rate, top) in [(ScanRate::Khz15, TOP_15_KHZ), (ScanRate::Khz24, TOP_24_KHZ)] {
        let screen = Screen { text, graphics: &COLOR_BARS, ..screen(scan_rate, COLOR_GRAPHICS) };
        let machine = Screen { program: &writes(&PALETTE), ..screen }.display();
        let lines = [0, 1, 2].map(|line| dots(&machine, LEFT, top + line, 32));
        let blank = "..111111111111117777777711111111";
        let second_line = match scan_rate {
            ScanRate::Khz15 => blank,
            ScanRate::Khz24 => "................77777777........",
        };
        assert_eq!(["..1234567.1111117777777711111111", second_line, blank], lines);
    }
}

/// Without color, the dots of all planes have the color of the text, and are a dot to the right of it. The reverse
/// attribute applies to both. Every other line only has the background at 24 kHz. Port 53 hides each plane, as well as
/// the text and the reverse attribute.
#[test_case(0b0000, "24242422272727227272727742424244")]
#[test_case(0b0010, "22242422222727227772727744424244")]
#[test_case(0b0100, "24222422272227227277727742444244")]
#[test_case(0b1000, "24242222272722227272777742424444")]
#[test_case(0b1110, "22222222222222227777777744444444")]
#[test_case(0b0001, "24242422272727222727272224242422")]
fn monochrome(layers: u8, expected: &str) {
    // Green and white characters, then a white and a green one in reverse video. The green color lasts until the next
    // row, unlike the reverse attribute, which the first code ends.
    let attributes = &[[0, 0], [1, 0xE8], [2, REVERSE[1]], [3, 0x88]];
    let graphics = &[(0, 0, 4, 0b1000_0000), (1, 0, 4, 0b0010_0000), (2, 0, 4, 0b0000_1000)];
    for (scan_rate, top) in [(ScanRate::Khz15, TOP_15_KHZ), (ScanRate::Khz24, TOP_24_KHZ)] {
        let screen = Screen { attributes, graphics, layers, ..screen(scan_rate, LINES_200) };
        let machine = screen.display();
        assert_eq!(expected, dots(&machine, LEFT, top, 32));
        let text = if layers & 1 == 0 { ["7", "4"] } else { ["2", "2"] }.map(|dot| dot.repeat(8));
        assert_eq!("2".repeat(16) + &text.concat(), dots(&machine, LEFT, top + 1, 32));
    }
}

/// Each line of a plane takes 80 bytes. At 24 kHz, the graphics have 400 lines if neither color nor 200 lines are
/// selected, with the lower half in the second plane, whereas the third one is not displayed.
#[test_case(ScanRate::Khz15, LINES_200, [(0, 0, 0), (1, 1, 1), (2, 199, 199)]; "200 lines at 15 kHz")]
#[test_case(ScanRate::Khz15, 0, [(0, 0, 0), (1, 1, 1), (2, 199, 199)]; "400 lines at 15 kHz")]
#[test_case(ScanRate::Khz24, LINES_200, [(0, 0, 0), (1, 1, 2), (2, 199, 398)]; "200 lines at 24 kHz")]
#[test_case(ScanRate::Khz24, 0, [(0, 0, 0), (0, 199, 199), (1, 0, 200)]; "first half of 400 lines")]
#[test_case(ScanRate::Khz24, 0, [(0, 1, 1), (1, 198, 398), (1, 199, 399)]; "second half of 400 lines")]
fn lines(scan_rate: ScanRate, mode: u8, lines: [(u8, u16, usize); 3]) {
    let graphics = lines.map(|(plane, line, _)| (plane, 80 * line, 80, 0xFF));
    let machine = Screen { graphics: &graphics, ..screen(scan_rate, mode) }.display();
    let (top, height) = match scan_rate {
        ScanRate::Khz15 => (TOP_15_KHZ, 200),
        ScanRate::Khz24 => (TOP_24_KHZ, 400),
    };
    for line in 0..height {
        let is_lit = lines.iter().any(|&(_, _, expected)| line == expected);
        let expected =
            if is_lit { format!("2{}21", "7".repeat(640)) } else { "2".repeat(642) + "1" };
        assert_eq!(expected, dots(&machine, LEFT, top + line, 643), "line {line}");
    }
}

/// The third plane is not displayed with 400 lines, and neither are the planes that port 53 hides.
#[test_case(0b000, "7272")]
#[test_case(0b010, "2272")]
#[test_case(0b100, "7222")]
fn hidden_planes(layers: u8, expected: &str) {
    let graphics = &[(0, 0, 80, 0xFF), (1, 0, 80, 0xFF), (2, 80, 80, 0xFF)];
    let machine = Screen { graphics, layers, ..screen(ScanRate::Khz24, 0) }.display();
    let lines = [0, 1, 200, 201];
    assert_eq!(expected, lines.map(|line| dots(&machine, LEFT + 9, TOP_24_KHZ + line, 1)).concat());
}

/// The graphics are off without bit 3 of port 31, or while a plane is selected with bit 4 of port 40. The background is
/// then black in the color mode.
#[test]
fn graphics_off() {
    let graphics = &[(0, 0, 80, 0xFF)];
    for (mode, [on, off]) in [(COLOR_GRAPHICS, ["1", "."]), (0, ["7", "2"])] {
        let screen = Screen { graphics, ..screen(ScanRate::Khz15, mode) };
        for (ports, expected) in [
            ([[0x40, 0], [0x5C, 0]], on),
            ([[0x31, ROWS_25 | mode], [0x5F, 0]], off),
            ([[0x40, FLASHING], [0x5C, 0]], off),
            ([[0x40, FLASHING], [0x5F, 0]], on),
        ] {
            let program = writes(&[&[[0x55, 1]], &ports[..]].concat());
            let machine = Screen { program: &program, ..screen }.display();
            assert_eq!(expected.repeat(8), dots(&machine, LEFT + 8, TOP_15_KHZ, 8));
        }
    }
}

/// The graphics turn on and off at the beginning of a character. When they turn on, one more dot is black, and 9 dots
/// of color 0 precede those of the first byte.
#[test]
fn display_within_line() {
    #[rustfmt::skip]
    let program = [
        &writes(&PALETTE)[..],
        &out(0x5F, 0),
        &out(0x31, ROWS_25 | COLOR_GRAPHICS | DISPLAY),
        &[
            0xEE, DISPLAY,  // XOR DISPLAY
            0xD3, 0x31,     // OUT (0x31), A
            0x18, 0xFA,     // JR -6
        ],
    ]
    .concat();
    let graphics = &[(0, 0, 80 * 64, 0xFF)];
    let screen = screen(ScanRate::Khz15, COLOR_GRAPHICS);
    let machine = Screen { graphics, program: &program, ..screen }.display();
    for row in 0..8 {
        // DMA transfers are over by the last line of the row.
        let line = dots(&machine, LEFT, TOP_15_KHZ + 8 * row + 7, 640);
        let runs = runs(&line);
        assert!(runs.len() > 5, "unexpected line: {line}");
        let mut position = runs[0].1;
        for (color, width) in &runs[1..runs.len() - 1] {
            match color {
                '.' => assert_eq!(0, position % 8, "{line}"),
                '1' => assert_eq!((1, 9), (position % 8, *width), "{line}"),
                _ => {}
            }
            position += width;
        }
    }
}

/// The palette can change within a line. It follows the write signal like the mode of port 31, but a register delays
/// its colors by a dot.
#[test]
fn palette_within_line() {
    let program = [
        &out(0x5F, 0)[..],
        &out(0x31, ROWS_25 | DISPLAY | COLOR_GRAPHICS),
        &out(0x54, 1),
        &out(0x31, ROWS_25 | DISPLAY),
        &out(0x54, 3),
        &[0x18, 0xEE], // JR -18
    ]
    .concat();
    let screen = screen(ScanRate::Khz15, COLOR_GRAPHICS);
    let machine = Screen { program: &program, ..screen }.display();
    let widths: Vec<_> = (0..25)
        .flat_map(|row| {
            let line = dots(&machine, LEFT + 2, TOP_15_KHZ + 8 * row + 7, 638);
            let runs = runs(&line);
            runs[1..runs.len() - 1].to_vec()
        })
        .filter_map(|(color, width)| (color == '1').then_some(width))
        .collect();
    let mean = widths.iter().sum::<usize>() as f64 / widths.len() as f64;
    // LD and OUT last for 20 clock cycles with their WAIT states.
    let expected = 20.0 * ScanRate::Khz15.dot_frequency() / CPU_FREQUENCY as f64 - 1.0;
    assert!((mean - expected).abs() < 0.3, "{mean} instead of {expected}");
}

/// Returns the number of times that a loop runs in 30 frames while the given ports are set, without text.
fn count_loops(scan_rate: ScanRate, format: [u8; 5], setup: &[[u8; 2]]) -> u64 {
    // The CRT controller gets its parameters, but the DMA controller does not start.
    let mut program = display_program(format)[..6 * out(0, 0).len()].to_vec();
    program.extend(writes(setup));
    program.extend([0x18, 0xFE]); // JR -2
    let configuration = Configuration { scan_rate, ..Default::default() };
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    (0..2).for_each(|_| machine.run_frame());
    let mut loops = 0;
    for is_retrace in [true, false].repeat(30) {
        while machine.is_vertical_retrace() == is_retrace {
            machine.step();
            loops += 1;
        }
    }
    loops
}

/// While a plane is selected and the graphics are displayed, the CPU only runs for 22 characters of each horizontal
/// retrace at 15 kHz, 14 characters at 24 kHz, and during the vertical retrace.
#[test_case(ScanRate::Khz15, FORMAT_25_ROWS, 22.0 / 112.0, 200.0 / 256.0)]
#[test_case(ScanRate::Khz24, FORMAT_25_ROWS_24_KHZ, 14.0 / 106.0, 400.0 / 448.0)]
fn cpu_stop(scan_rate: ScanRate, format: [u8; 5], free_time: f64, displayed_lines: f64) {
    let count = |setup: &[[u8; 2]]| count_loops(scan_rate, format, setup) as f64;
    let all = count(&[[0x31, DISPLAY], [0x5F, 0]]);
    for setup in [[[0x31, 0], [0x5C, 0], [0x40, 0]], [[0x31, DISPLAY], [0x5C, 0], [0x40, FLASHING]]]
    {
        assert!((count(&setup) / all - 1.0).abs() < 0.0001);
    }
    for plane in [0x5C, 0x5D, 0x5E] {
        let ratio = count(&[[0x31, DISPLAY], [plane, 0]]) / all;
        let expected = 1.0 - displayed_lines * (1.0 - free_time);
        assert!((ratio - expected).abs() < 0.02, "{ratio} instead of {expected}");
    }
}

/// The CPU stops right after the instruction that selects a plane, before the next one.
#[test]
fn plane_selection() {
    let mut program = display_program(FORMAT_25_ROWS)[..6 * out(0, 0).len()].to_vec();
    program.extend(out(0x31, DISPLAY));
    let start = program.len() as u16;
    program.extend([0xD3, 0x5C, 0, 0, 0xD3, 0x5F]); // OUT (0x5C), A; NOP; NOP; OUT (0x5F), A
    program.extend([0; 60]);
    program.extend([0xC3, start as u8, (start >> 8) as u8]); // JP start
    let mut machine = machine(&program);
    (0..2).for_each(|_| machine.run_frame());
    let mut stops = [0; 3];
    for _ in 0..1000 {
        while machine.cpu().registers[hacchi::cpu::register::RegisterPairType::PC] != start {
            machine.step();
        }
        for (stops, duration) in stops.iter_mut().zip([12, 5, 5]) {
            let start = machine.elapsed_cycles();
            machine.step();
            *stops += u32::from(machine.elapsed_cycles() - start > duration);
        }
    }
    assert_eq!([false, true, false], stops.map(|stops| stops > 0));
}

/// The CPU is not stopped if the horizontal retrace is too short, here with 4 characters. It can only access the
/// graphics RAM during 2 of them, and during the vertical retrace. What it writes is otherwise lost, and it reads FF.
///
/// These 2 characters last for 4.5 clock cycles. INC (HL) takes 3 cycles from the end of its read to the beginning of
/// its write, and 5 from the beginning of its read. It can therefore only increment a byte between two lines because
/// the RAM does not have to be free before the end of a read.
#[test]
fn short_retrace() {
    let [rows, lines, cursor, _, attributes] = FORMAT_25_ROWS;
    let mut program =
        display_program([rows, lines, cursor, 0xC2, attributes])[..6 * out(0, 0).len()].to_vec();
    program.extend(out(0x31, DISPLAY));
    program.extend([0xD3, 0x5C]); // OUT (0x5C), A
    #[rustfmt::skip]
    program.extend([
        // Copy 0x3000 bytes from the graphics RAM, which is empty.
        0x21, 0x00, 0xC0,   // LD HL, 0xC000
        0x11, 0x00, 0x90,   // LD DE, 0x9000
        0x01, 0x00, 0x30,   // LD BC, 0x3000
        0xED, 0xB0,         // LDIR
        // Write FF to the same bytes.
        0x21, 0x00, 0xC0,   // LD HL, 0xC000
        0x01, 0x00, 0x30,   // LD BC, 0x3000
        0x36, 0xFF,         // LD (HL), 0xFF
        0x23,               // INC HL
        0x0B,               // DEC BC
        0x78,               // LD A, B
        0xB1,               // OR C
        0x20, 0xF8,         // JR NZ, -8
        // Increment the next 0x1000 bytes, which are empty.
        0x01, 0x00, 0x10,   // LD BC, 0x1000
        0x34,               // INC (HL)
        0x23,               // INC HL
        0x0B,               // DEC BC
        0x78,               // LD A, B
        0xB1,               // OR C
        0x20, 0xF9,         // JR NZ, -7
        HALT,
    ]);
    let mut machine = machine(&program);
    run(&mut machine);
    // The ratio of the bytes that have the given value.
    let ratio = |start: u16, value| {
        (start..start + 0x3000).filter(|address| machine.peek(*address) == value).count() as f64
            / f64::from(0x3000)
    };
    let expected = (56.0 + 200.0 * 2.0 / 84.0) / 256.0;
    for ratio in [ratio(0x9000, 0), ratio(0xC000, 0xFF)] {
        assert!((ratio - expected).abs() < 0.01, "{ratio} instead of {expected}");
    }

    // Consecutive bytes are incremented during the vertical retrace, but never between two lines.
    let bytes: Vec<u8> = (0xF000..=0xFFFF).map(|address| machine.peek(address)).collect();
    assert!(bytes.windows(3).any(|bytes| bytes == [0, 1, 0]));
}

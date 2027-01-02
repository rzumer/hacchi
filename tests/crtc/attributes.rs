//! Tests of attributes, and of the pins that they affect.

use crate::common::*;
use hacchi::crtc::Outputs;

const MONOCHROME: u8 = 0b000;
const COLOR: u8 = 0b010;
const NON_TRANSPARENT: u8 = 0b101;

// Color attributes in the order of LC3-0: green, red, blue, and the general purpose color, with which the PC-8001
// selects semigraphic characters.
const WHITE: u8 = 0b1110;
const BLUE: u8 = 0b0010;
const BLACK_GRAPHICS: u8 = 0b0001;
const BLUE_GRAPHICS: u8 = 0b0011;
const YELLOW_GRAPHICS: u8 = 0b1101;

/// Returns whether a character is secret. Unlike blinking, it does not depend on the frame.
fn secret(outputs: &Outputs) -> bool {
    outputs.vsp
}

fn reverse(outputs: &Outputs) -> bool {
    outputs.rvv
}

/// The example from 月刊マイコン (February 1981, p. 166): semigraphic characters, which the PC-8001 selects with GPA,
/// from the first to the third character.
#[test]
fn general_purpose_attribute() {
    let mut system = System::with_attributes(MONOCHROME, &[&[0x00, 0x80, 0x03, 0x00]]);
    let rows = system.next_rows();
    assert_eq!(columns(&rows[0], |outputs| outputs.gpa), [0, 1, 2]);
}

/// The example from 月刊マイコン (February 1981, p. 169), where two attributes have the same column: the first two
/// characters are secret, the next three blink, and the remainder is reversed. The fourth attribute is never reached.
#[test]
fn duplicate_columns() {
    let attributes = [0x00, 0x01, 0x02, 0x02, 0x02, 0x04, 0x05, 0x01];
    let mut system = System::with_attributes(MONOCHROME, &[&attributes]);
    system.run_until_frame();

    // Wait for a frame where the blinking characters are hidden.
    let hidden = (0..96)
        .map(|_| system.next_frame())
        .find(|frame| columns(&frame[0], secret).len() != 2)
        .unwrap();
    assert_eq!(columns(&hidden[0], secret), [0, 1, 2, 3, 4]);
    assert_eq!(columns(&hidden[0], reverse), (5..80).collect::<Vec<_>>());
}

/// The experiment from "PC-8801 Programing": columns are sorted, but codes are used in the order of memory.
#[test]
fn unsorted_columns() {
    let attributes = [
        0x00, 0x28, 70, 0x48, 60, 0x68, 50, 0x88, 40, 0xA8, 30, 0xC8, 20, 0xE8, 0x50, 0xE8, 0x50,
        0xE8,
    ];
    let mut system = System::with_attributes(COLOR, &[&attributes]);
    let rows = system.next_rows();

    // The codes of blue, red, magenta, green, cyan, yellow and white characters
    let colors = [0x28, 0x48, 0x68, 0x88, 0xA8, 0xC8, 0xE8];
    for (column, outputs) in rows[0].iter().enumerate() {
        let index = [0, 20, 30, 40, 50, 60, 70].iter().rposition(|&start| column >= start).unwrap();
        assert_eq!(outputs.lc, colors[index] >> 4);
    }
}

/// The example from Koichi Yasuoka, which was used on a PC-8001: both orders of the columns have the same effect,
/// and the first character keeps the color of the previous row.
#[test]
fn equivalent_columns() {
    let mut attributes = [0x50, 0x38].repeat(20);
    attributes[..8].copy_from_slice(&[0x00, 0x00, 0x01, 0x38, 0x27, 0xD8, 0x29, 0x38]);
    let mut shuffled = attributes.clone();
    shuffled[..8].copy_from_slice(&[0x29, 0x00, 0x27, 0x38, 0x01, 0xD8, 0x00, 0x38]);

    for attributes in [attributes, shuffled] {
        let mut system = System::with_attributes(COLOR, &[&[0x00, 0x28], &attributes]);
        let row = system.next_rows().swap_remove(1);

        for (column, outputs) in row.iter().enumerate() {
            let expected = match column {
                0 => BLUE,
                39 | 40 => YELLOW_GRAPHICS,
                _ => BLUE_GRAPHICS,
            };
            assert_eq!(outputs.lc, expected, "column {column}");
        }
    }
}

/// The columns that mark unused attributes: 50h in N-BASIC and 80h in N88-BASIC. Bit 7 is ignored, so the latter is
/// the first column (okuyam2y reports that 85h is column 5 on a PC-8801FH).
#[test]
fn unused_columns() {
    let mut system = System::with_attributes(
        MONOCHROME,
        &[&[0x85, 0x04, 0x50, 0x01], &[0x10, 0x04, 0x80, 0x00]],
    );
    let rows = system.next_rows();
    assert_eq!(columns(&rows[0], reverse), (5..80).collect::<Vec<_>>());
    // The first code applies to the first column, even though it is stored with the column 10h.
    assert_eq!(columns(&rows[1], reverse), (0..16).collect::<Vec<_>>());
}

/// The durations listed by 月刊マイコン (February 1981, p. 165). A vertical line affects one character, an overline
/// or an underline ends with the row, and the other attributes extend to the next rows until they are reset.
#[test]
fn durations() {
    let mut system = System::with_attributes(MONOCHROME, &[&[0x0A, 0xFD], &[], &[0x14, 0x00]]);
    system.run_until_frame();
    let frame = system.next_frame();

    // The attributes in effect on each row, on the first and last lines
    let all: Vec<usize> = (0..80).collect();
    let rows = [(0, (10..80).collect::<Vec<_>>()), (1, all), (2, (0..20).collect()), (3, vec![])];
    for (row, expected) in rows {
        for line in &frame[row * 8..][..8] {
            assert_eq!(columns(line, reverse), expected);
            assert_eq!(columns(line, secret), expected);
            assert_eq!(columns(line, |outputs| outputs.hlgt), expected);
            assert_eq!(columns(line, |outputs| outputs.gpa), expected);
            assert_eq!(
                columns(line, |outputs| outputs.sl0),
                if row == 0 { vec![10] } else { vec![] }
            );
        }

        let expected = if row == 0 { expected } else { vec![] };
        assert_eq!(columns(&frame[row * 8], |outputs| outputs.sl12), expected);
        assert_eq!(columns(&frame[row * 8 + 7], |outputs| outputs.sl12), expected);
    }
}

/// Attributes also extend from one frame to the next, until a RESET command restores white characters
/// (okuyam2y, PC-8801FH).
#[test]
fn frame_start() {
    let mut rows: Vec<&[u8]> = vec![&[]; 25];
    rows[24] = &[0x00, 0x18, 0x01, 0x25];
    let mut system = System::with_attributes(COLOR, &rows);
    // The first frame starts with white characters. The attributes at the end of its last row extend to the next one.
    let first = system.next_frame();
    assert!(first[0].iter().all(|outputs| outputs.lc == WHITE && !outputs.vsp && !outputs.rvv));

    let second = system.next_frame();
    assert!(second[0]
        .iter()
        .all(|outputs| outputs.lc == BLACK_GRAPHICS && outputs.vsp && outputs.rvv));
    assert!(second[7].iter().all(|outputs| !outputs.sl12));

    // Replace the last row to observe the reset.
    let end = system.memory.len() - 40;
    system.memory[end..].copy_from_slice(&[0x50, 0x00].repeat(20));
    system.command(RESET);
    system.command(START_DISPLAY);
    system.address = 0;
    system.run_until_frame();
    let frame = system.next_frame();
    assert!(frame[0].iter().all(|outputs| outputs.lc == WHITE && !outputs.vsp && !outputs.rvv));
}

/// Colors and other attributes do not reset each other ("PC-8801 Programing").
#[test]
fn color_independence() {
    let mut system = System::with_attributes(COLOR, &[&[0x00, 0x04, 0x0A, 0x28, 0x14, 0x00]]);
    let rows = system.next_rows();
    assert_eq!(columns(&rows[0], reverse), (0..20).collect::<Vec<_>>());
    assert_eq!(columns(&rows[0], |outputs| outputs.lc == BLUE), (10..80).collect::<Vec<_>>());
}

/// In color mode, LC0-3 hold color attributes next to each character, and the line counter between two lines. The
/// PC-8001 schematic latches the latter at the end of HSYNC, to be used on the next line.
#[test]
fn color_multiplexing() {
    let mut system = System::with_attributes(COLOR, &[&[0x00, 0x58]]);
    system.run_until_frame();
    system.run_until_frame();

    for line in 0..200 {
        for clock in 0..CLOCKS_PER_LINE {
            let outputs = system.crtc.outputs();
            assert_eq!(outputs.hrtc, clock < 32);
            let has_line = (CHARACTER_DELAY..CHARACTER_DELAY + 32).contains(&clock);
            assert_eq!(outputs.lc, if has_line { line % 8 } else { 0b0101 });
            system.tick();
        }
    }
}

/// The overline appears on the first line of a row and the underline on the last one, regardless of the height of rows.
/// okuyam2y verified it with 8, 10, 16 and 20 lines on a PC-8801FH.
#[test]
fn slit_lines() {
    for lines in [8, 10, 16, 20] {
        let mut format = FORMAT_80X20;
        format[2] = 0x60 | (lines - 1);
        let mut memory = vec![0x20; 80];
        // Overline from column 10, underline from column 20, and both from column 30
        memory.extend(
            [10, 0x10, 20, 0x20, 30, 0x30, 40, 0x00].into_iter().chain([0x50, 0x00].repeat(16)),
        );
        let mut system = System::new(format, memory);
        system.run_until_frame();

        let frame = system.next_frame();
        for (line, outputs) in (0..lines).zip(&frame) {
            let mut expected = Vec::new();
            if line == 0 {
                expected.extend(10..20);
            }
            if line == lines - 1 {
                expected.extend(20..30);
            }
            if line == 0 || line == lines - 1 {
                expected.extend(30..40);
            }
            assert_eq!(columns(outputs, |outputs| outputs.sl12), expected);
        }
    }
}

/// Blinking characters are hidden for a quarter of 32 to 128 frames (Enri, 月刊マイコン, January 1981, p. 178).
#[test]
fn blinking() {
    for rate in 0..4 {
        let mut system = System::with_attributes(
            MONOCHROME,
            &[&[0x00, 0x02, 0x01, 0x06, 0x02, 0x03, 0x03, 0x00]],
        );
        system.program([0xCE, rate << 6 | 24, 0x67, 0xDE, 0x13]);
        system.address = 0;
        system.command(START_DISPLAY);
        system.run_until_frame();

        let period = 32 * (usize::from(rate) + 1);
        let frames: Vec<_> = (0..2 * period)
            .map(|_| {
                system.run_until_frame();
                system.run_until(|outputs| !outputs.hrtc);
                system.run(CHARACTER_DELAY);
                let characters = [0; 4].map(|_| {
                    let outputs = system.crtc.outputs().clone();
                    system.tick();
                    outputs
                });
                assert_eq!(characters.each_ref().map(reverse), [false, true, false, false]);
                characters.map(|outputs| outputs.vsp)
            })
            .collect();

        for frame in &frames {
            // The secret attribute takes precedence over blinking.
            assert_eq!(*frame, [frame[0], frame[0], true, false]);
        }
        assert_eq!(frames.iter().filter(|frame| frame[0]).count(), period / 2);
        assert_eq!(frames[..period], frames[period..]);
        // The hidden frames are consecutive.
        let changes = frames.windows(2).filter(|pair| pair[0][0] != pair[1][0]).count();
        assert!((3..=4).contains(&changes));
    }
}

/// Bit 0 of START DISPLAY reverses the whole screen (Enri). 月刊マイコン (January 1981, p. 129) uses it under N-BASIC.
/// Characters that have the reverse attribute then become normal ("PC-8801 Programing").
#[test]
fn reverse_screen() {
    let mut system = System::with_attributes(MONOCHROME, &[&[0x03, 0x04], &[0x00, 0x00]]);
    system.command(START_DISPLAY | 1);
    assert_eq!(columns(&system.next_rows()[0], reverse), [0, 1, 2]);

    // The display keeps running when the command is sent again.
    system.command(START_DISPLAY);
    assert_eq!(system.status(), VIDEO_ENABLE);
    assert_eq!(columns(&system.next_rows()[0], reverse), (3..80).collect::<Vec<_>>());
}

/// In the non-transparent mode, characters with bit 7 set are attributes (Enri). They are assumed to take effect from
/// the next character, and to be blank, like the visible field attributes of the Intel 8275.
#[test]
fn non_transparent_attributes() {
    let mut format = FORMAT_80X25;
    format[4] = NON_TRANSPARENT << 5;
    let mut memory = vec![b'A'; 25 * 80];
    memory[5] = 0xCC; // Vertical line, highlight and reverse
    memory[10] = 0x80;
    let mut system = System::new(format, memory);
    let rows = system.next_rows();

    assert_eq!(columns(&rows[0], |outputs| outputs.vsp), [5, 10]);
    assert_eq!(columns(&rows[0], reverse), [6, 7, 8, 9, 10]);
    assert_eq!(columns(&rows[0], |outputs| outputs.hlgt), [6, 7, 8, 9, 10]);
    assert_eq!(columns(&rows[0], |outputs| outputs.sl0), [6]);
    assert!(rows[0].iter().all(|outputs| !outputs.gpa));
    assert_eq!(system.address, 80);
}

/// In the mode without attributes, all characters are normal.
#[test]
fn no_attributes() {
    let mut format = FORMAT_80X25;
    format[4] = 0x20;
    let mut system = System::new(format, (0..25 * 80).map(|address| address as u8).collect());
    let rows = system.next_rows();
    for (address, outputs) in rows.iter().flatten().enumerate() {
        assert_eq!(*outputs, Outputs { cc: address as u8, ..Outputs::default() });
    }
}

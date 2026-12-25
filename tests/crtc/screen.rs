//! An end-to-end test, which displays a screen the way N-BASIC does.

use crate::common::*;

/// What a circuit like that of the PC-8001 makes of the outputs for a character.
#[derive(Debug, PartialEq)]
struct Character {
    code: u8,
    /// Color code, in the order of green, red and blue
    color: u8,
    is_graphic: bool,
    is_reversed: bool,
    is_hidden: bool,
}

/// Returns the code of the character at the given position, such that rows and columns all differ.
fn character_code(row: u8, column: u8) -> u8 {
    (row * 10) ^ column
}

/// An attribute that applies from the given column of a row.
struct Change {
    column: u8,
    code: u8,
}

/// Returns the attribute area of a row, which is filled with `50 E8` like in N-BASIC.
/// Monthly Micom (February 1981, pp. 168-169) describes how to set it up.
fn attribute_area(changes: &[Change]) -> Vec<u8> {
    let unused = Change { column: 0x50, code: 0xE8 };
    let mut area: Vec<u8> =
        changes.iter().flat_map(|change| [change.column, change.code]).collect();
    area.resize(40, 0);
    for pair in area.chunks_mut(2).skip(changes.len()) {
        pair.copy_from_slice(&[unused.column, unused.code]);
    }
    area
}

/// Displays a color screen of 80x25 or 80x20 characters, with different characters and attributes on each row,
/// and interprets the outputs on the first line of each of them.
#[test]
fn color_screen() {
    const WHITE: u8 = 0xE8;

    for (mut format, rows, lines) in [(FORMAT_80X25, 25, 8), (FORMAT_80X20, 20, 10)] {
        format[4] = 0x53;

        let mut memory = Vec::new();
        for row in 0..rows {
            memory.extend((0..80).map(|column| character_code(row, column)));
            // The color of the row starts from the column equal to its number, then switches to semigraphics.
            // Some characters are reversed in the middle, and the end of the row is secret.
            memory.extend(attribute_area(&[
                Change { column: 0, code: WHITE },
                Change { column: row + 1, code: (row % 8) << 5 | 0x08 },
                Change { column: 30, code: (row % 8) << 5 | 0x18 },
                Change { column: 40, code: 0x04 },
                Change { column: 50, code: 0x00 },
                Change { column: 70, code: 0x01 },
                Change { column: 79, code: 0x00 },
            ]));
        }
        assert_eq!(memory.len(), usize::from(rows) * 120);

        // N-BASIC starts the display, waits for the vertical retrace, then sends the same commands again. The DMA
        // controller is enabled just before the display is started (Monthly Micom, January 1981, pp. 177-179).
        let mut system = System::new(format, memory);
        system.run_until_retrace();
        system.program(format);
        system.command(SET_INTERRUPT_MASK | 3);
        system.address = 0;
        system.command(START_DISPLAY);
        // Only the last row of the first frame appears, since the first transfer takes place in the meantime.
        system.run_until_frame();

        for _ in 0..3 {
            let frame = system.next_frame();
            assert_eq!(frame.len(), usize::from(rows) * lines);

            for (row, outputs) in (0..rows).zip(frame.iter().step_by(lines)) {
                assert_eq!(outputs.len(), 80);
                for (column, outputs) in (0..80).zip(outputs) {
                    let color = outputs.color();
                    let character = Character {
                        code: outputs.cc,
                        color: u8::from(color.green) << 2
                            | u8::from(color.red) << 1
                            | u8::from(color.blue),
                        is_graphic: color.general_purpose,
                        is_reversed: outputs.rvv,
                        is_hidden: outputs.vsp,
                    };
                    let expected = Character {
                        code: character_code(row, column),
                        color: if column > row { row % 8 } else { WHITE >> 5 },
                        is_graphic: column >= 30,
                        is_reversed: (40..50).contains(&column),
                        is_hidden: (70..79).contains(&column),
                    };
                    assert_eq!(character, expected, "row {row}, column {column}");
                }
            }

            // Every line of a row outputs the same characters and attributes.
            assert!(frame.chunks(lines).all(|row| row.iter().all(|line| *line == row[0])));
        }

        assert!(!system.crtc.int());
        assert_eq!(system.status(), 0x10);
    }
}

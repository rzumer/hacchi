//! Tests of the cursor and the light pen.

use crate::common::*;
use hacchi::crtc::Outputs;

/// Returns the position of the characters and lines where the cursor is active on the next frame.
fn cursor_positions(system: &mut System) -> Vec<(usize, usize)> {
    let frame = system.next_frame();
    frame
        .iter()
        .enumerate()
        .flat_map(|(line, outputs)| {
            columns(outputs, |outputs| outputs.csr).into_iter().map(move |column| (column, line))
        })
        .collect()
}

/// Returns a running system with the given cursor mode (C1 and C0), number of lines and blinking rate,
/// whose cursor is on column 4 of row 2.
fn system_with_cursor(mode: u8, lines: u8, rate: u8) -> System {
    let format = [0xCE, rate << 6 | 24, mode << 5 | (lines - 1), 0xDE, 0x13];
    let mut system = System::new(format, vec![0x50; 3000]);
    system.command(LOAD_CURSOR_POSITION | 1);
    system.parameter(4);
    system.parameter(2);
    system.run_until_frame();
    system
}

/// The block cursor covers all the lines of a character. N-BASIC uses the blinking variant.
#[test]
fn block_cursor() {
    let mut system = system_with_cursor(0b10, 8, 0);
    let expected: Vec<_> = (16..24).map(|line| (4, line)).collect();
    for _ in 0..64 {
        assert_eq!(cursor_positions(&mut system), expected);
    }
}

/// A byte that is transferred while the chip expects the cursor position is mistaken for it (ASCII, February 1986).
#[test]
fn cursor_position_during_dma() {
    let mut system = System::new([0xCE, 0x98, 0x47, 0xDE, 0x13], vec![3; 3000]);
    system.run_until_frame();
    system.command(LOAD_CURSOR_POSITION | 1);
    // The first two bytes of the next row are transferred in the meantime.
    system.run(40);
    system.parameter(40);
    system.parameter(20);

    let expected: Vec<_> = (24..32).map(|line| (3, line)).collect();
    assert_eq!(cursor_positions(&mut system), expected);
}

/// The underline cursor does not appear when there are 13 lines or fewer per row (Enri).
/// It is assumed to be on the last line.
#[test]
fn underline_cursor() {
    for lines in [8, 13] {
        assert_eq!(cursor_positions(&mut system_with_cursor(0b00, lines, 0)), []);
    }
    for lines in [14, 16, 20] {
        let expected = (4, usize::from(lines) * 3 - 1);
        assert_eq!(cursor_positions(&mut system_with_cursor(0b00, lines, 0)), [expected]);
    }
}

/// The cursor is visible half of the time, and its blinking period is 16 to 64 frames (Enri).
#[test]
fn cursor_blinking() {
    for rate in 0..4 {
        let mut system = system_with_cursor(0b11, 8, rate);
        let half_period = 8 * (usize::from(rate) + 1);
        let frames: Vec<_> =
            (0..4 * half_period).map(|_| !cursor_positions(&mut system).is_empty()).collect();

        let first_change = frames.windows(2).position(|pair| pair[0] != pair[1]).unwrap() + 1;
        for (index, half) in frames[first_change..].chunks(half_period).enumerate() {
            assert!(half.iter().all(|&is_visible| is_visible == (frames[0] == (index % 2 != 0))));
        }
    }
}

/// Bit 0 of LOAD CURSOR POSITION disables the cursor (Enri). The position has to be sent in both cases
/// (月刊マイコン, February 1981, p. 164).
#[test]
fn cursor_disable() {
    let mut system = system_with_cursor(0b10, 8, 0);
    assert!(!cursor_positions(&mut system).is_empty());
    system.command(LOAD_CURSOR_POSITION);
    system.parameter(0);
    system.parameter(0);
    assert_eq!(cursor_positions(&mut system), []);
}

/// The position is written during the vertical retrace, when there is no transfer. More than two parameters
/// have no effect.
#[test]
fn cursor_position() {
    let mut system = system_with_cursor(0b10, 8, 0);
    system.run_until_retrace();
    system.command(LOAD_CURSOR_POSITION | 1);
    system.parameter(79);
    system.parameter(24);
    assert_eq!(cursor_positions(&mut system)[0], (79, 192));
    system.parameter(0);
    assert_eq!(cursor_positions(&mut system)[0], (79, 192));
}

/// The cursor only affects CSR, as described by the data sheet.
#[test]
fn cursor_output() {
    let mut system = system_with_cursor(0b10, 8, 0);
    let frame = system.next_frame();
    assert_eq!(frame[16][4], Outputs { csr: true, ..frame[16][5].clone() });
}

/// The light pen registers hold the character and row counters, and bit 7 of the former is set during the horizontal
/// retrace, where the count restarts from 0 (Enri, and 月刊マイコン, January 1981, p. 130). LP is reset by the second
/// read that follows the command (p. 128).
#[test]
fn light_pen_position() {
    // (clocks between the beginning of a row and the signal, recorded column)
    for (clocks, expected) in [(0, 0x80 | 1), (30, 0x80 | 31), (31, 0), (110, 79), (111, 0x80)] {
        let mut system = system_with_cursor(0b10, 8, 0);
        system.run_until_row(3);
        system.run(clocks);
        system.crtc.tick(true);
        // The position is recorded on the next clock.
        assert_eq!(system.status() & 1, 0);
        system.run(1);
        assert_eq!(system.status() & 1, 1);

        system.command(READ_LIGHT_PEN);
        // The parameter does not change until the read is over.
        assert_eq!([system.crtc.start_read(0), system.crtc.start_read(0)], [expected; 2]);
        assert_eq!(system.read(0), expected);
        assert_eq!(system.status() & 1, 1);
        assert_eq!(system.read(0), 3);
        assert_eq!(system.status() & 1, 0);
        // There is nothing more to read.
        assert_eq!(system.read(0), 0);
    }
}

/// A position is recorded for each rising edge of LPEN, and held until both coordinates were read
/// (月刊マイコン, January 1981, p. 128).
#[test]
fn light_pen_hold() {
    let mut system = system_with_cursor(0b10, 8, 0);
    system.run_until_row(3);
    system.run(42);
    for level in [true, true, false] {
        system.crtc.tick(level);
    }
    // The delay of the second signal ends between the command and the reads.
    system.crtc.write(1, READ_LIGHT_PEN);
    for level in [false, true, true] {
        system.crtc.tick(level);
    }
    assert_eq!([system.read(0), system.read(0)], [11, 3]);

    // LPEN has to drop before another position is recorded.
    let hold = |system: &mut System, level| (0..4).for_each(|_| system.crtc.tick(level));
    system.command(READ_LIGHT_PEN);
    hold(&mut system, true);
    assert_eq!([system.read(0), system.read(0)], [19, 3]);
    hold(&mut system, true);
    assert_eq!(system.status() & 1, 0);
    hold(&mut system, false);
    hold(&mut system, true);
    assert_eq!(system.status() & 1, 1);
}

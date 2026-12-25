//! Tests of DMA requests, underruns and special control characters.

use crate::common::*;
use hacchi::crtc::Outputs;

const UNDERRUN: u8 = 0x08;
const VIDEO_ENABLE: u8 = 0x10;

/// Returns the memory of a 25-row screen where each row is filled with its number.
fn numbered_rows() -> Vec<u8> {
    let attributes = [0x00, 0x00].into_iter().chain([0x50, 0x00].repeat(19));
    (0..25).flat_map(|row| [row; 80].into_iter().chain(attributes.clone())).collect()
}

/// Returns a running system that displays rows filled with their number.
fn running_system() -> System {
    let mut system = System::new(FORMAT_80X25, numbered_rows());
    system.run_until_frame();
    system.run_until_frame();
    system
}

/// Returns the number displayed by each row, or `None` for rows that are blank.
fn displayed_rows(frame: &[Vec<Outputs>]) -> Vec<Option<u8>> {
    let row = |lines: &[Vec<Outputs>]| {
        let first = &lines[0][0];
        assert!(lines
            .iter()
            .flatten()
            .all(|outputs| (outputs.cc, outputs.vsp) == (first.cc, first.vsp)));
        (!first.vsp).then_some(first.cc)
    };
    frame.chunks(8).map(row).collect()
}

/// The DMA waveform of the data sheet: DRQ drops when DACK becomes active, then rises again after it becomes inactive,
/// and the byte is written in the meantime.
#[test]
fn character_mode_waveform() {
    let mut system = running_system();
    system.dma_enabled = false;
    while !system.crtc.drq() {
        system.tick();
    }

    for byte in 0..120 {
        assert!(system.crtc.drq());
        system.crtc.set_dack(true);
        assert!(!system.crtc.drq());
        system.crtc.write_dma(byte);
        assert!(!system.crtc.drq());
        system.crtc.set_dack(false);
    }
    // No more than a row is requested.
    assert!(!system.crtc.drq());
}

/// The burst mode transfers all the bytes of a row at once (Enri). DRQ is assumed to be held in the meantime.
#[test]
fn burst_mode_waveform() {
    let mut format = FORMAT_80X25;
    format[0] &= 0x7F;
    let mut system = System::new(format, numbered_rows());
    system.dma_enabled = false;
    while !system.crtc.drq() {
        system.tick();
    }

    for byte in 0..120 {
        assert!(system.crtc.drq());
        system.crtc.set_dack(true);
        assert_eq!(system.crtc.drq(), byte != 119);
        system.crtc.write_dma(byte);
        system.crtc.set_dack(false);
    }
    assert!(!system.crtc.drq());
}

/// Writes are ignored when DACK is not active, and after the whole row was received.
#[test]
fn unexpected_writes() {
    let mut system = running_system();
    system.crtc.write_dma(0xFF);
    system.run(5 * CLOCKS_PER_LINE);
    system.crtc.set_dack(true);
    system.crtc.write_dma(0xFF);
    system.crtc.set_dack(false);
    let expected: Vec<_> = (0..25).map(Some).collect();
    assert_eq!(displayed_rows(&system.next_frame()), expected);
}

/// Each row is transferred while the previous one is displayed, and the first row while the last one is displayed,
/// as okuyam2y observed through the channel address on a PC-8801FH.
#[test]
fn transfer_schedule() {
    let mut system = running_system();

    for row in 0..25 {
        // The transfer does not start immediately with the row.
        assert_eq!(system.address, (row + 1) * 120 % 3000);
        system.run(CLOCKS_PER_LINE / 8);
        assert_eq!(system.address, (row + 1) * 120 % 3000);
        // It takes about half of the row.
        system.run(5 * CLOCKS_PER_LINE - CLOCKS_PER_LINE / 8);
        assert_eq!(system.address, (row + 2) * 120 % 3000);
        system.run(3 * CLOCKS_PER_LINE);
    }

    // Nothing is transferred during the vertical retrace.
    assert!(system.crtc.outputs().vrtc);
    while system.crtc.outputs().vrtc {
        assert!(!system.crtc.drq());
        system.tick();
    }
    assert_eq!(system.address, 120);
}

/// Each row takes H + 2A bytes, or H without attributes (okuyam2y, PC-8801FH).
#[test]
fn row_length() {
    for (parameter, length) in
        [(0x13, 120), (0x00, 82), (0x1F, 144), (0x20, 80), (0x53, 120), (0xA0, 80)]
    {
        let mut format = FORMAT_80X25;
        format[4] = parameter;
        let mut system = System::new(format, vec![0; 10000]);
        system.run_until_frame();
        assert_eq!(system.address, length);
    }
}

/// After START DISPLAY, nothing is transferred until the last row of the frame, whose request is for the first row of
/// the next frame. The status reads 0 in the meantime (okuyam2y, PC-8801FH).
#[test]
fn start_display() {
    for delay in [0, 10_000] {
        let mut system = System::new(FORMAT_80X25, numbered_rows());
        system.command(RESET);
        system.run(delay);
        system.command(START_DISPLAY);

        let mut lines = 0;
        while system.address == 0 {
            assert!(system.crtc.outputs().vsp);
            assert_eq!(system.status(), 0);
            while !system.crtc.outputs().hrtc {
                system.tick();
            }
            while system.crtc.outputs().hrtc {
                system.tick();
            }
            lines += 1;
            assert!(lines < 256);
        }
        assert_eq!(system.status(), VIDEO_ENABLE);

        system.run_until(|outputs| outputs.vrtc);
        assert_eq!(system.address, 120);
        let expected: Vec<_> = (0..25).map(Some).collect();
        assert_eq!(displayed_rows(&system.next_frame()), expected);
    }
}

/// When the display is restarted during the vertical retrace, the last row of the next frame is the only one to appear,
/// and has the contents of the first row (okuyam2y, PC-8801FH, PC88_MiSTer #271).
#[test]
fn restart_display() {
    let mut system = running_system();
    system.run_until_retrace();
    system.command(RESET);
    system.command(START_DISPLAY);

    let expected: Vec<_> = (0..25).map(|row| (row == 24).then_some(0)).collect();
    assert_eq!(displayed_rows(&system.next_frame()), expected);
}

/// STOP DISPLAY, which is the RESET command without parameters, stops DMA requests and suppresses the display (Enri).
/// Requests stop at once on a PC-8801FH (okuyam2y, PC88_MiSTer #272), which is assumed to be true in the middle of a
/// row as well, whereas the display lasts until the end of the row (technical memo, p. 83).
#[test]
fn stop_display() {
    let mut system = running_system();
    while !system.crtc.drq() {
        system.tick();
    }
    system.command(RESET);
    assert_eq!(system.status(), 0);

    let address = system.address;
    assert!(!system.crtc.drq());
    // The command was given during the horizontal retrace of the first line.
    system.run_until(|outputs| !outputs.hrtc);
    system.run_until(|outputs| outputs.hrtc && outputs.lc == 0);
    for _ in 0..2 * 256 * CLOCKS_PER_LINE {
        assert!(system.tick().vsp);
        assert!(!system.crtc.drq());
    }
    assert_eq!(system.address, address);
}

/// An underrun occurs when the DMA controller is disabled for a whole row. The chip requests an interrupt, stops the
/// display and clears VE (Enri). It remains so after the DMA controller is enabled, and only START DISPLAY resets it.
#[test]
fn underrun() {
    let mut system = running_system();
    system.run(100);
    system.dma_enabled = false;
    system.run(8 * CLOCKS_PER_LINE);
    system.dma_enabled = true;
    assert_eq!(system.status(), UNDERRUN);
    assert!(system.crtc.int());

    for _ in 0..2 * 256 * CLOCKS_PER_LINE {
        assert!(system.tick().vsp);
        assert!(!system.crtc.drq());
    }
    // Reading the status does not reset it, and neither do the other commands (Enri).
    for command in [RESET_INTERRUPT, RESET_COUNTERS, RESET] {
        system.command(command);
        assert_eq!(system.status(), UNDERRUN);
        assert!(system.crtc.int());
    }

    system.command(START_DISPLAY);
    assert_eq!(system.status(), 0);
    assert!(!system.crtc.int());
    system.run_until_frame();
    system.run_until_frame();
    assert_eq!(system.status(), VIDEO_ENABLE);
}

/// The conditions of an underrun, as measured by okuyam2y on a PC-8801FH (PC88_MiSTer #274).
#[test]
fn underrun_conditions() {
    /// Number of character clocks in a row
    const ROW: usize = 8 * CLOCKS_PER_LINE;

    // (first row, clocks during which the DMA controller is disabled, underrun)
    let cases = [
        // A quarter of a row never causes an underrun, but a row or more always does.
        (3, ROW / 4, false),
        (3, ROW, true),
        (10, 2 * ROW, true),
        // The vertical retrace has no effect on its own, but matters when it extends into the display.
        (25, 7 * ROW, false),
        (25, 9 * ROW, true),
    ];

    for (row, clocks, is_underrun) in cases {
        for offset in (0..ROW).step_by(100) {
            let mut system = running_system();
            system.run(row * ROW + if row == 25 { 0 } else { offset });
            system.dma_enabled = false;
            system.run(clocks);
            system.dma_enabled = true;
            system.run(2 * ROW);
            assert_eq!(
                system.status() & UNDERRUN != 0,
                is_underrun,
                "row {row}, {clocks} clocks, offset {offset}"
            );
        }
    }
}

/// When rows are too short for their transfer, the display appears for a single frame after each START DISPLAY command,
/// from the point of view of the status register (okuyam2y, PC-8801FH, PC88_MiSTer #276).
#[test]
fn underrun_short_rows() {
    let mut system = System::new(FORMAT_80X25, numbered_rows());
    system.clocks_per_byte = 8;
    for _ in 0..2 {
        system.command(START_DISPLAY);
        system.run_until_retrace();
        assert_eq!(system.status(), VIDEO_ENABLE);
        system.run_until_retrace();
        assert_eq!(system.status(), UNDERRUN);
    }
}

/// The spaced rows mode displays every other row. With 25 rows, rows 1 to 13 of memory appear (Enri).
#[test]
fn spaced_rows() {
    let mut format = FORMAT_80X25;
    format[2] |= 0x80;
    let mut memory = numbered_rows();
    memory.truncate(13 * 120);
    let mut system = System::new(format, memory);
    system.run_until_frame();

    let expected: Vec<_> = (0..25).map(|row| (row % 2 == 0).then_some(row / 2)).collect();
    assert_eq!(displayed_rows(&system.next_frame()), expected);
    assert_eq!(displayed_rows(&system.next_frame()), expected);
}

/// The end of screen interrupt, which is masked by bit 0 of SET INTERRUPT MASK. It is equivalent to the beginning of
/// the vertical retrace, and is reset by the RESET INTERRUPT, STOP DISPLAY and RESET COUNTERS commands (Enri).
#[test]
fn end_of_screen_interrupt() {
    for reset in [RESET_INTERRUPT, RESET, RESET_COUNTERS] {
        let mut system = running_system();
        system.command(SET_INTERRUPT_MASK | 3);
        system.run_until_retrace();
        assert_eq!((system.status(), system.crtc.int()), (VIDEO_ENABLE, false));

        system.command(SET_INTERRUPT_MASK | 2);
        while !system.crtc.outputs().vrtc || system.status() == VIDEO_ENABLE {
            assert!(!system.crtc.int());
            system.tick();
        }
        assert_eq!((system.status(), system.crtc.int()), (VIDEO_ENABLE | 2, true));
        assert!(system.crtc.outputs().vrtc && system.crtc.outputs().hrtc);

        // INT drops between 1 and 2 clocks after a write, plus some delay (data sheet).
        system.crtc.write(1, reset);
        system.tick();
        assert!(system.crtc.int());
        system.tick();
        assert!(!system.crtc.int());
        assert_eq!(system.status() & 2, 0);
    }
}

/// The end of screen interrupt is not requested while the display is stopped.
#[test]
fn end_of_screen_without_display() {
    let mut system = running_system();
    system.command(SET_INTERRUPT_MASK);
    system.command(RESET);
    system.run_until_retrace();
    assert_eq!((system.status(), system.crtc.int()), (0, false));
}

/// RESET INTERRUPT enables DMA requests (Enri), which implies that they are disabled by a pending interrupt. The
/// display continues if the interrupt is reset during the vertical retrace. Otherwise, the next row cannot be
/// transferred.
#[test]
fn interrupt_holds_requests() {
    let mut system = running_system();
    system.command(SET_INTERRUPT_MASK | 2);
    for _ in 0..3 {
        system.run_until_retrace();
        system.command(RESET_INTERRUPT);
    }
    assert_eq!(system.status(), VIDEO_ENABLE);

    system.run_until_retrace();
    let address = system.address;
    for _ in 0..80 * CLOCKS_PER_LINE {
        system.tick();
        assert!(!system.crtc.drq());
    }
    assert_eq!(system.address, address);
    assert_eq!(system.status() & UNDERRUN, UNDERRUN);
}

/// Returns a system where the last attribute of the given row is a special control character.
/// The first call to `next_frame` returns the first frame displayed. Later ones would be shifted if transfers stop,
/// since the DMA controller resumes where it was.
fn special_control(row: usize, column: u8, code: u8) -> System {
    let mut memory = numbered_rows();
    memory[row * 120 + 118] = column;
    memory[row * 120 + 119] = code;
    System::new(FORMAT_80X25, memory)
}

/// With bits 0 and 1, a special control character stops transfers and the display until the end of the frame (Enri).
/// The first row of the next frame is still transferred (okuyam2y, PC-8801FH).
#[test]
fn stop_dma_and_display() {
    for column in [0x60, 0xE0] {
        let mut system = special_control(10, column, 3);
        let expected: Vec<_> = (0..25).map(|row| (row <= 10).then_some(row)).collect();
        assert_eq!(displayed_rows(&system.next_frame()), expected);
        // The following transfer resumes after the special control character.
        assert_eq!(system.address, 12 * 120);
        assert_eq!(system.status(), VIDEO_ENABLE);
    }
}

/// With bit 0 alone, the last two rows are displayed in turn until the end of the frame, as okuyam2y observed
/// on a PC-8801FH (PC88_MiSTer #273).
#[test]
fn stop_dma() {
    let mut system = special_control(10, 0x60, 1);
    let expected: Vec<_> =
        (0..25).map(|row| Some(if row <= 10 { row } else { 9 + (row - 9) % 2 })).collect();
    assert_eq!(displayed_rows(&system.next_frame()), expected);
    assert_eq!(system.address, 12 * 120);
}

/// With bit 1 alone, the display stops but transfers continue (Enri).
#[test]
fn stop_display_only() {
    let mut system = special_control(10, 0x60, 2);
    for _ in 0..2 {
        let expected: Vec<_> = (0..25).map(|row| (row <= 10).then_some(row)).collect();
        assert_eq!(displayed_rows(&system.next_frame()), expected);
        assert_eq!(system.address, 120);
    }
}

/// On the last row, stopping the display has no effect on the next frame.
#[test]
fn stop_display_on_last_row() {
    let mut system = special_control(24, 0x60, 2);
    let expected: Vec<_> = (0..25).map(Some).collect();
    for _ in 0..2 {
        assert_eq!(displayed_rows(&system.next_frame()), expected);
    }
}

/// Bit 2 requests an interrupt, which is masked by bit 1 of SET INTERRUPT MASK (Enri).
#[test]
fn special_control_interrupt() {
    let mut system = special_control(10, 0x60, 5);
    system.command(SET_INTERRUPT_MASK | 3);
    system.next_frame();
    assert_eq!((system.status(), system.crtc.int()), (VIDEO_ENABLE, false));

    let mut system = special_control(10, 0x60, 5);
    system.command(SET_INTERRUPT_MASK | 1);
    while !system.crtc.int() {
        system.tick();
    }
    assert_eq!(system.status(), VIDEO_ENABLE | 4);
    assert_eq!(system.address, 11 * 120);
    system.command(RESET_INTERRUPT);
    assert_eq!((system.status(), system.crtc.int()), (VIDEO_ENABLE, false));
}

/// Special control characters are only recognized in the modes that allow them (Enri).
#[test]
fn special_control_modes() {
    // (mode, whether the display stops)
    for (mode, is_enabled) in
        [(0b000, true), (0b001, false), (0b010, true), (0b100, true), (0b101, false)]
    {
        let mut format = FORMAT_80X25;
        format[4] = mode << 5;
        let mut memory = vec![0x20; 80];
        memory.extend([0x60, 0x02]);
        let mut system = System::new(format, memory);
        system.run_until_frame();
        let frame = system.next_frame();
        assert_eq!(frame[8][1].vsp, is_enabled, "mode {mode:03b}");
    }
}

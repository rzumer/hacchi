//! Tests of the CPU interface which are not specific to a command.

use crate::common::*;

/// Returns a running system with a block cursor that does not blink.
fn system() -> System {
    let mut system = System::new([0xCE, 0x98, 0x47, 0xDE, 0x13], vec![0x50; 3000]);
    system.run_until_frame();
    system
}

/// The parameter port reads 0 unless the light pen was requested (okuyam2y, PC-8801FH).
#[test]
fn parameter_port() {
    let mut system = system();
    assert_eq!(system.crtc.read(0), 0);
    assert_eq!(system.status(), 0x10);
}

/// The command 111 is not documented. It is ignored, along with parameters that do not belong to any command.
#[test]
fn unknown_command() {
    let mut system = system();
    let expected = system.next_frame();
    system.command(0xE0);
    system.parameter(0);
    assert_eq!(system.next_frame(), expected);
}

/// The display is blanked from the row that follows a RESET or STOP DISPLAY command (technical memo),
/// but VE is reset at once.
#[test]
fn stopped_display() {
    let mut system = system();
    system.run(3 * CLOCKS_PER_LINE);
    system.command(RESET);
    assert_eq!(system.status(), 0);

    // The command comes 2 clocks into the fourth line of the row, which has 8 of them.
    let mut is_blank = || {
        let visible = (0..CLOCKS_PER_LINE).filter(|_| !system.tick().vsp).count();
        visible == 0
    };
    let lines: Vec<_> = (0..8).map(|_| is_blank()).collect();
    assert_eq!(lines, [false, false, false, false, false, true, true, true]);
}

/// Writes that are too close to each other are still executed in order.
#[test]
fn consecutive_writes() {
    let mut system = system();
    system.run_until_retrace();
    for (address, value) in [(1, LOAD_CURSOR_POSITION | 1), (0, 12), (0, 1)] {
        system.crtc.write(address, value);
    }
    let frame = system.next_frame();
    assert_eq!(columns(&frame[8], |outputs| outputs.csr), [12]);
}

/// Commands only depend on A0 and not on other address bits, which the chip does not have.
#[test]
fn address_decoding() {
    let mut system = system();
    system.crtc.write(0x51, RESET);
    system.run(2);
    assert_eq!([system.crtc.read(0x51), system.crtc.read(0x50)], [0, 0]);
}

/// No sequence of accesses may cause a panic, whatever the validity of the resulting format.
#[test]
fn arbitrary_accesses() {
    let mut system = System::new(FORMAT_80X25, (0..10007).map(|value| value as u8).collect());

    // A linear congruential generator is sufficient to produce varied values.
    let mut state = 1u32;
    let mut random = || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        state >> 16
    };

    for _ in 0..200_000 {
        let value = random() as u8;
        match random() % 64 {
            0 => system.crtc.write(1, value),
            // Commands to program and to start the display are more frequent, so that all the states are reached.
            1 => system.crtc.write(1, value & 0x20),
            2..=8 => system.crtc.write(0, value),
            9 => _ = system.crtc.read(value),
            10 => system.crtc.set_dack(value & 1 != 0),
            11 => system.crtc.write_dma(value),
            12 => system.crtc.tick(value & 1 != 0),
            13 => system.dma_enabled = value != 0,
            _ => system.run(usize::from(value)),
        }
    }
}

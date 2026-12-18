//! Validates the registers as seen by the CPU, according to Intel's MCS-85 User's Manual, September 1978,
//! p. 5-74 to 5-76.

use hacchi::dma::I8257;
use test_case::test_case;

const MODE_SET: u8 = 8;
const STATUS: u8 = 8;

/// Runs an idle chip with all channels requesting DMA cycles, until it is in control of the system bus.
fn acquire_bus(chip: &mut I8257) {
    // The request is sampled at the end of SI, and is followed by another SI, S0, and S1.
    for _ in 0..3 {
        chip.falling_edge([true; 4], chip.outputs().hrq);
        chip.rising_edge(true);
    }
    assert!(chip.outputs().aen);
}

/// Completes the DMA cycle that follows the acquisition of the system bus, and releases it.
fn release_bus(chip: &mut I8257) {
    // Run through S2, S3, S4, and SI.
    for _ in 0..4 {
        chip.falling_edge([false; 4], true);
        chip.rising_edge(true);
    }
    assert!(!chip.outputs().aen);
}

fn run_cycle(chip: &mut I8257) {
    acquire_bus(chip);
    release_bus(chip);
}

#[test]
fn write_read_channel_registers() {
    let mut chip = I8257::default();

    // Each register is accessed from the lower to the upper byte through the same address.
    for register in 0..8 {
        chip.write(register, 0x10 | register);
        chip.write(register, 0xA0 | register);
    }
    for register in 0..8 {
        assert_eq!(0x10 | register, super::read(&mut chip, register));
        assert_eq!(0xA0 | register, super::read(&mut chip, register));
    }
}

#[test]
fn first_last_flip_flop_is_shared() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);

    // A single access leaves the flip-flop in the wrong state for any other register, and for both reads and writes.
    super::read(&mut chip, 0);
    chip.write(3, 0x33);
    assert_eq!(0x00, super::read(&mut chip, 3));
    assert_eq!(0x33, super::read(&mut chip, 3));
}

/// The flip-flop "toggles at the completion of each channel program or read operation", and the terminal count bits
/// of the status register are assumed to be cleared then as well. The value does not change during the read.
#[test]
fn read_completion() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);
    assert_eq!([0x11, 0x11], [chip.start_read(0), chip.start_read(0)]);
    chip.end_read(0);
    assert_eq!(0x22, chip.start_read(0));
    chip.end_read(0);

    // Channel 1 reaches its terminal count after a single cycle.
    chip.write(3, 0);
    chip.write(3, 0);
    chip.write(MODE_SET, 0b0000_0010);
    run_cycle(&mut chip);
    assert_eq!([0b0000_0010; 2], [chip.start_read(STATUS), chip.start_read(STATUS)]);
    chip.end_read(STATUS);
    assert_eq!(0, chip.start_read(STATUS));
}

#[test]
fn first_last_flip_flop_reset() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);

    // "The F/L flip flop is reset by the RESET input and whenever the Mode Set register is loaded."
    super::read(&mut chip, 0);
    chip.write(MODE_SET, 0);
    assert_eq!(0x11, super::read(&mut chip, 0));
    chip.reset();
    assert_eq!(0x11, super::read(&mut chip, 0));

    // Only channel registers toggle it, and reading the status register is not said to reset it.
    super::read(&mut chip, STATUS);
    assert_eq!(0x22, super::read(&mut chip, 0));
}

#[test]
fn status_read_clears_terminal_counts() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, 0b0000_0010);
    assert_eq!(0b0000_0000, super::read(&mut chip, STATUS));
    run_cycle(&mut chip);
    chip.write(MODE_SET, 0b0000_1000);
    run_cycle(&mut chip);

    // The bits remain set until they are read, regardless of the mode.
    assert_eq!(0b0000_1010, super::read(&mut chip, STATUS));
    assert_eq!(0b0000_0000, super::read(&mut chip, STATUS));
}

#[test]
fn status_read_keeps_update_flag() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, 0b1000_0100);
    run_cycle(&mut chip);

    assert_eq!(0b0001_0100, super::read(&mut chip, STATUS));
    assert_eq!(0b0001_0000, super::read(&mut chip, STATUS));
}

#[test_case(0b1000_0100, 0b0001_0000; "auto load mode")]
#[test_case(0b1000_0000, 0b0001_0000; "auto load mode with the channel disabled")]
#[test_case(0b0000_0100, 0b0000_0000; "non-auto load mode")]
fn update_flag_after_mode_set(mode: u8, expected: u8) {
    let mut chip = I8257::default();
    chip.write(MODE_SET, 0b1000_0100);
    run_cycle(&mut chip);
    super::read(&mut chip, STATUS);

    chip.write(MODE_SET, mode);
    assert_eq!(expected, super::read(&mut chip, STATUS));
}

#[test]
fn auto_load_duplicates_channel_2() {
    let mut chip = I8257::default();
    let write = |chip: &mut I8257, register, value: u16| {
        let [lower, upper] = value.to_le_bytes();
        chip.write(register, lower);
        chip.write(register, upper);
    };
    let read = |chip: &mut I8257, register| {
        let lower = super::read(chip, register);
        u16::from_le_bytes([lower, super::read(chip, register)])
    };

    // Channels are independent by default.
    write(&mut chip, 4, 0x1111);
    assert_eq!(0x0000, read(&mut chip, 6));

    // Writes to channel 2 are duplicated in auto load mode, but not the ones to channel 3 or to other channels.
    chip.write(MODE_SET, 0b1000_0000);
    write(&mut chip, 0, 0x2222);
    write(&mut chip, 1, 0x3333);
    assert_eq!(0x0000, read(&mut chip, 6));
    assert_eq!(0x0000, read(&mut chip, 7));
    write(&mut chip, 4, 0x4444);
    write(&mut chip, 5, 0x5555);
    assert_eq!(0x4444, read(&mut chip, 6));
    assert_eq!(0x5555, read(&mut chip, 7));
    write(&mut chip, 6, 0x6666);
    write(&mut chip, 7, 0x7777);
    assert_eq!(0x4444, read(&mut chip, 4));
    assert_eq!(0x5555, read(&mut chip, 5));
}

#[test]
fn reset() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);
    chip.write(MODE_SET, 0b1000_0100);
    run_cycle(&mut chip);
    acquire_bus(&mut chip);
    chip.reset();

    // The bus is released immediately, and the status and mode set registers are cleared, which disables all channels.
    assert_eq!(I8257::default().outputs(), chip.outputs());
    assert_eq!(0, super::read(&mut chip, STATUS));
    for _ in 0..4 {
        chip.falling_edge([true; 4], false);
        chip.rising_edge(true);
    }
    assert!(!chip.outputs().hrq);

    // Channel registers are not said to be affected.
    assert_eq!(0x11, super::read(&mut chip, 0));
    assert_eq!(0x22, super::read(&mut chip, 0));
}

/// "In the 'master' mode, CS is automatically disabled to prevent the chip from selecting itself while performing the
/// DMA function" (p. 5-72).
#[test]
fn deselected_during_dma_cycles() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);
    chip.write(MODE_SET, 0b0000_0010);
    acquire_bus(&mut chip);

    chip.write(0, 0x33);
    chip.write(MODE_SET, 0);
    assert_eq!(0xFF, super::read(&mut chip, 0));

    // Neither the registers nor the first/last flip-flop have changed, and the channel is still enabled.
    release_bus(&mut chip);
    assert_eq!(0b0000_0010, super::read(&mut chip, STATUS));
    assert_eq!(0x11, super::read(&mut chip, 0));
    assert_eq!(0x22, super::read(&mut chip, 0));
    run_cycle(&mut chip);
}

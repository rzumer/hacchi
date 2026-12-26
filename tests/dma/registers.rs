//! Validates the registers as seen by the CPU, according to Intel's MCS-85 User's Manual, September 1978,
//! pp. 5-74 to 5-76.

use super::{read, read_register, write_register, AUTO_LOAD, MODE_SET, STATUS, UPDATE};
use hacchi::dma::I8257;
use test_case::test_case;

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
        assert_eq!(0x10 | register, read(&mut chip, register));
        assert_eq!(0xA0 | register, read(&mut chip, register));
    }
}

#[test]
fn first_last_flip_flop_is_shared() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);

    // A single access leaves the flip-flop in the wrong state for any other register, and for both reads and writes.
    read(&mut chip, 0);
    chip.write(3, 0x33);
    assert_eq!(0x00, read(&mut chip, 3));
    assert_eq!(0x33, read(&mut chip, 3));
}

/// The flip-flop "toggles at the completion of each channel program or read operation", and the terminal count bits
/// of the status register are assumed to be cleared then as well. The value does not change during the read.
#[test]
fn read_completion() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);
    assert_eq!([Some(0x11); 2], [chip.start_read(0), chip.start_read(0)]);
    chip.end_read(0);
    assert_eq!(Some(0x22), chip.start_read(0));
    chip.end_read(0);

    // Channel 1 reaches its terminal count after a single cycle.
    chip.write(3, 0);
    chip.write(3, 0);
    chip.write(MODE_SET, 0b0010);
    run_cycle(&mut chip);
    assert_eq!([Some(0b0010); 2], [chip.start_read(STATUS), chip.start_read(STATUS)]);
    chip.end_read(STATUS);
    assert_eq!(Some(0), chip.start_read(STATUS));
}

#[test]
fn first_last_flip_flop_reset() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);

    // "The F/L flip flop is reset by the RESET input and whenever the Mode Set register is loaded."
    read(&mut chip, 0);
    chip.write(MODE_SET, 0);
    assert_eq!(0x11, read(&mut chip, 0));
    chip.reset();
    assert_eq!(0x11, read(&mut chip, 0));

    // Only channel registers toggle it, and reading the status register is not said to reset it.
    read(&mut chip, STATUS);
    assert_eq!(0x22, read(&mut chip, 0));
}

#[test]
fn status_read_clears_terminal_counts() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, 0b0010);
    assert_eq!(0b0000, read(&mut chip, STATUS));
    run_cycle(&mut chip);
    chip.write(MODE_SET, 0b1000);
    run_cycle(&mut chip);

    // The bits remain set until they are read, regardless of the mode.
    assert_eq!(0b1010, read(&mut chip, STATUS));
    assert_eq!(0b0000, read(&mut chip, STATUS));
}

#[test]
fn status_read_keeps_update_flag() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, AUTO_LOAD | 0b0100);
    run_cycle(&mut chip);

    assert_eq!(UPDATE | 0b0100, read(&mut chip, STATUS));
    assert_eq!(UPDATE, read(&mut chip, STATUS));
}

#[test_case(AUTO_LOAD | 0b0100, UPDATE; "auto load mode")]
#[test_case(AUTO_LOAD, UPDATE; "auto load mode with the channel disabled")]
#[test_case(0b0100, 0; "non-auto load mode")]
fn update_flag_after_mode_set(mode: u8, expected: u8) {
    let mut chip = I8257::default();
    chip.write(MODE_SET, AUTO_LOAD | 0b0100);
    run_cycle(&mut chip);
    read(&mut chip, STATUS);

    chip.write(MODE_SET, mode);
    assert_eq!(expected, read(&mut chip, STATUS));
}

/// Addresses 9 to F do not select any register. Intel's firmware for the I/O controller of the Intellec Series II
/// relies on it for reads of D, and for writes to A, B and F.
#[test]
fn unused_addresses() {
    let mut chip = I8257::default();
    write_register(&mut chip, 0, 0x2211);
    chip.write(MODE_SET, 0b0010);
    run_cycle(&mut chip);

    // Neither reads nor writes toggle the first/last flip-flop.
    for address in 0x9..=0xF {
        assert_eq!(None, chip.start_read(address));
        chip.end_read(address);
    }
    assert_eq!(0x11, read(&mut chip, 0));
    for address in 0x9..=0xF {
        chip.write(address, 0);
    }
    assert_eq!(0x22, read(&mut chip, 0));

    // The terminal count bit is still set, and the channel is still enabled.
    assert_eq!(0b0010, read(&mut chip, STATUS));
    run_cycle(&mut chip);
}

#[test]
fn auto_load_duplicates_channel_2() {
    let mut chip = I8257::default();

    // Channels are independent by default.
    write_register(&mut chip, 4, 0x1111);
    assert_eq!(0x0000, read_register(&mut chip, 6));

    // Writes to channel 2 are duplicated in auto load mode, but not the ones to channel 3 or to other channels.
    chip.write(MODE_SET, AUTO_LOAD);
    write_register(&mut chip, 0, 0x2222);
    write_register(&mut chip, 1, 0x3333);
    assert_eq!(0x0000, read_register(&mut chip, 6));
    assert_eq!(0x0000, read_register(&mut chip, 7));
    write_register(&mut chip, 4, 0x4444);
    write_register(&mut chip, 5, 0x5555);
    assert_eq!(0x4444, read_register(&mut chip, 6));
    assert_eq!(0x5555, read_register(&mut chip, 7));
    write_register(&mut chip, 6, 0x6666);
    write_register(&mut chip, 7, 0x7777);
    assert_eq!(0x4444, read_register(&mut chip, 4));
    assert_eq!(0x5555, read_register(&mut chip, 5));
}

#[test]
fn reset() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);
    chip.write(MODE_SET, AUTO_LOAD | 0b0100);
    run_cycle(&mut chip);
    acquire_bus(&mut chip);
    chip.reset();

    // The bus is released immediately, and the status and mode set registers are cleared, which disables all channels.
    assert_eq!(I8257::default().outputs(), chip.outputs());
    assert_eq!(0, read(&mut chip, STATUS));
    for _ in 0..4 {
        chip.falling_edge([true; 4], false);
        chip.rising_edge(true);
    }
    assert!(!chip.outputs().hrq);

    // Channel registers are not said to be affected.
    assert_eq!(0x11, read(&mut chip, 0));
    assert_eq!(0x22, read(&mut chip, 0));
}

/// "In the 'master' mode, CS is automatically disabled to prevent the chip from selecting itself while performing the
/// DMA function" (p. 5-72).
#[test]
fn deselected_during_dma_cycles() {
    let mut chip = I8257::default();
    chip.write(0, 0x11);
    chip.write(0, 0x22);
    chip.write(MODE_SET, 0b0010);
    acquire_bus(&mut chip);

    chip.write(0, 0x33);
    chip.write(MODE_SET, 0);
    assert_eq!(None, chip.start_read(0));
    chip.end_read(0);

    // Neither the registers nor the first/last flip-flop have changed, and the channel is still enabled.
    release_bus(&mut chip);
    assert_eq!(0b0010, read(&mut chip, STATUS));
    assert_eq!(0x11, read(&mut chip, 0));
    assert_eq!(0x22, read(&mut chip, 0));
    run_cycle(&mut chip);
}

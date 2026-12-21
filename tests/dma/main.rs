#[path = "../common/mod.rs"]
mod common;
mod cpu;
mod registers;
mod transfers;
mod waveforms;

use hacchi::dma::I8257;

// The addresses of the mode set register, which is only written, and of the status register, which is only read.
const MODE_SET: u8 = 8;
const STATUS: u8 = 8;

// Cycle types, in the upper bits of the terminal count register.
const VERIFY: u16 = 0x0000;
const WRITE: u16 = 0x4000;
const READ: u16 = 0x8000;

/// Programs the address and terminal count registers of a channel.
fn program(chip: &mut I8257, channel: u8, address: u16, terminal_count: u16) {
    for (register, value) in [(2 * channel, address), (2 * channel + 1, terminal_count)] {
        let [lower, upper] = value.to_le_bytes();
        chip.write(register, lower);
        chip.write(register, upper);
    }
}

/// Reads a register from start to end.
fn read(chip: &mut I8257, address: u8) -> u8 {
    let value = chip.start_read(address);
    chip.end_read(address);
    value
}

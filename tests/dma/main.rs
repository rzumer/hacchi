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

// Mode set register bits, in addition to the enable bits for each channel.
const ROTATING_PRIORITY: u8 = 1 << 4;
const EXTENDED_WRITE: u8 = 1 << 5;
const TC_STOP: u8 = 1 << 6;
const AUTO_LOAD: u8 = 1 << 7;

// Status register bits, in addition to the terminal count bits for each channel.
const UPDATE: u8 = 1 << 4;

// Cycle types, in the upper bits of the terminal count register.
const VERIFY: u16 = 0x0000;
const WRITE: u16 = 0x4000;
const READ: u16 = 0x8000;

/// Programs the address and terminal count registers of a channel.
fn program(chip: &mut I8257, channel: u8, address: u16, terminal_count: u16) {
    write_register(chip, 2 * channel, address);
    write_register(chip, 2 * channel + 1, terminal_count);
}

/// Writes both bytes of a channel register.
fn write_register(chip: &mut I8257, address: u8, value: u16) {
    value.to_le_bytes().into_iter().for_each(|byte| chip.write(address, byte));
}

/// Reads both bytes of a channel register.
fn read_register(chip: &mut I8257, address: u8) -> u16 {
    u16::from_le_bytes([(); 2].map(|()| read(chip, address)))
}

/// Reads a register from start to end.
fn read(chip: &mut I8257, address: u8) -> u8 {
    let value = chip.start_read(address).unwrap();
    chip.end_read(address);
    value
}

#[path = "../common/mod.rs"]
mod common;
mod cpu;
mod registers;
mod transfers;
mod waveforms;

use hacchi::dma::I8257;

/// Reads a register from start to end.
fn read(chip: &mut I8257, address: u8) -> u8 {
    let value = chip.start_read(address);
    chip.end_read(address);
    value
}

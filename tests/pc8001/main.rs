//! Tests of the PC-8001 as a whole, through programs that run in place of N-BASIC.

mod display;
mod expansion;
mod ieee488;
mod mk2;
mod n_basic;
mod pcg;
mod plotter;
mod ports;
mod snapshot;
#[cfg(feature = "state")]
mod state;
mod timing;

use hacchi::pc8001::{
    Configuration, Expansion, Keyboard, Model, Pc8001, Ram, CHARACTER_ROM_SIZE, CPU_FREQUENCY,
    N80SR_ROM_SIZE, ROM_SIZE, ROM_SOCKETS,
};

const CRTC_PARAMETER: u8 = 0x50;
const CRTC_COMMAND: u8 = 0x51;
const DMAC_CHANNEL_2_ADDRESS: u8 = 0x64;
const DMAC_CHANNEL_2_COUNT: u8 = 0x65;
const DMAC_MODE: u8 = 0x68;

const HALT: u8 = 0x76;

/// The parameters of the CRT controller that N-BASIC uses to display 80x25 characters with 20 attributes per row.
const FORMAT_25_ROWS: [u8; 5] = [0xCE, 0x98, 0x67, 0xDE, 0x13];

/// Returns a machine that is about to run the given program from address 0.
fn machine(program: &[u8]) -> Pc8001 {
    machine_with_characters(program, &[0; CHARACTER_ROM_SIZE])
}

/// Returns a machine that is about to run the given program from address 0, with the given contents in its character
/// generator.
fn machine_with_characters(program: &[u8], characters: &[u8; CHARACTER_ROM_SIZE]) -> Pc8001 {
    machine_with_configuration(program, characters, Configuration::default())
}

/// Returns a machine with the given configuration that is about to run the given program from address 0, with the given
/// contents in its character generator.
fn machine_with_configuration(
    program: &[u8],
    characters: &[u8; CHARACTER_ROM_SIZE],
    configuration: impl Into<Model>,
) -> Pc8001 {
    let mut rom = [0; ROM_SIZE];
    rom[..program.len()].copy_from_slice(program);
    let roms = [Some(&rom), None, None, None];
    let mut machine = Pc8001::with_configuration(roms, characters, configuration);
    // A PC-8001mkIISR can then select its other ROM while the program runs.
    let mut n80sr_rom = [0; N80SR_ROM_SIZE];
    n80sr_rom[..program.len()].copy_from_slice(program);
    machine.set_n80sr_rom(&n80sr_rom);
    // The power-on reset is followed by a short reset pulse, which the first opcode fetch triggers.
    machine.step();
    machine.step();

    machine
}

/// Returns a machine with the given unit on its expansion bus that is about to run the given program from address 0.
fn machine_with_expansion(program: &[u8], expansion: Expansion) -> Pc8001 {
    let configuration = Configuration { expansion: Some(expansion), ..Configuration::default() };
    machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], configuration)
}

/// Runs a program until it halts the CPU.
fn run_until_halt(machine: &mut Pc8001) {
    while !machine.cpu().pins.halt.get() {
        machine.step();
    }
}

/// Returns instructions that write the given value to a port, through register A.
const fn out(port: u8, value: u8) -> [u8; 4] {
    [0x3E, value, 0xD3, port] // LD A, value; OUT (port), A
}

/// Returns a program that displays text in the given format, with 120 bytes per row from address F300, like N-BASIC.
fn display_program(format: [u8; 5]) -> Vec<u8> {
    let rows = u16::from(format[1] & 0x3F) + 1;
    let [count_low, count_high] = (0x8000 | (120 * rows - 1)).to_le_bytes(); // Read from memory

    [
        (CRTC_COMMAND, 0x00), // Reset, followed by the screen format
        (CRTC_PARAMETER, format[0]),
        (CRTC_PARAMETER, format[1]),
        (CRTC_PARAMETER, format[2]),
        (CRTC_PARAMETER, format[3]),
        (CRTC_PARAMETER, format[4]),
        (CRTC_COMMAND, 0x43), // Disable interrupts
        (DMAC_MODE, 0x80), // Auto load, so that the block is duplicated in channel 3, and repeated
        (DMAC_CHANNEL_2_ADDRESS, 0x00),
        (DMAC_CHANNEL_2_ADDRESS, 0xF3),
        (DMAC_CHANNEL_2_COUNT, count_low),
        (DMAC_CHANNEL_2_COUNT, count_high),
        (DMAC_MODE, 0xC4),    // Channel 2, TC stop, auto load
        (CRTC_COMMAND, 0x20), // Start display
    ]
    .into_iter()
    .flat_map(|(port, value)| out(port, value))
    .collect()
}

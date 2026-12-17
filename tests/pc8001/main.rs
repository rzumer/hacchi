//! Tests of the PC-8001 as a whole, through programs that run in place of N-BASIC.

mod n_basic;
mod ports;
mod timing;

use hacchi::pc8001::{Pc8001, ROM_SIZE, ROM_SOCKETS};

const CRTC_PARAMETER: u8 = 0x50;
const CRTC_COMMAND: u8 = 0x51;
const DMAC_CHANNEL_2_ADDRESS: u8 = 0x64;
const DMAC_CHANNEL_2_COUNT: u8 = 0x65;
const DMAC_MODE: u8 = 0x68;

const HALT: u8 = 0x76;

/// Returns a machine that is about to run the given program from address 0.
fn machine(program: &[u8]) -> Pc8001 {
    let mut rom = [0; ROM_SIZE];
    rom[..program.len()].copy_from_slice(program);
    let mut machine = Pc8001::new([Some(&rom), None, None, None]);
    // The power-on reset is followed by a short reset pulse, which the first opcode fetch triggers.
    machine.step();
    machine.step();

    machine
}

/// Runs a program until it halts the CPU.
fn run_until_halt(machine: &mut Pc8001) {
    while !machine.cpu().pins.halt.get() {
        machine.step();
    }
}

/// Returns instructions that write the given value to a port, through register A.
fn out(port: u8, value: u8) -> [u8; 4] {
    [0x3E, value, 0xD3, port] // LD A, value; OUT (port), A
}

/// Returns a program that displays 80x25 characters with 20 attributes per row from address F300, like N-BASIC.
fn display_program() -> Vec<u8> {
    [
        (CRTC_COMMAND, 0x00), // Reset, followed by the screen format
        (CRTC_PARAMETER, 0xCE),
        (CRTC_PARAMETER, 0x98),
        (CRTC_PARAMETER, 0x67),
        (CRTC_PARAMETER, 0xDE),
        (CRTC_PARAMETER, 0x13),
        (CRTC_COMMAND, 0x43), // Disable interrupts
        (DMAC_MODE, 0x80), // Auto load, so that the block is duplicated in channel 3, and repeated
        (DMAC_CHANNEL_2_ADDRESS, 0x00),
        (DMAC_CHANNEL_2_ADDRESS, 0xF3),
        (DMAC_CHANNEL_2_COUNT, 0xB7), // 3000 bytes, read from memory
        (DMAC_CHANNEL_2_COUNT, 0x8B),
        (DMAC_MODE, 0xC4),    // Channel 2, TC stop, auto load
        (CRTC_COMMAND, 0x20), // Start display
    ]
    .into_iter()
    .flat_map(|(port, value)| out(port, value))
    .collect()
}

//! Tests of the ALU of the PC-8001mkIISR.

use super::{BLUE_PLANE, GREEN_PLANE, MAIN_RAM, MK2SR, SR_MODE};
use crate::*;
use test_case::test_case;

/// The other ports of the ALU, and the bit of port 33 that turns it on.
pub const OPERATIONS: u8 = 0x34;
pub const MODE: u8 = 0x35;
pub const ON: u8 = 1 << 6;

/// The bit of port 35 that selects the graphics RAM.
pub const GRAPHICS_RAM: u8 = 1 << 7;

/// Runs instructions while the ALU is on, given the contents of the three planes at 8000, and returns their contents
/// at the given address afterwards.
fn run(contents: [u8; 3], instructions: &[u8], address: u16) -> [u8; 3] {
    let [low, high] = address.to_le_bytes();
    let mut program = Vec::new();
    for (port, value) in (BLUE_PLANE..=GREEN_PLANE).zip(contents) {
        program.extend(out(port, 0));
        program.extend([0x3E, value, 0x32, 0x00, 0x80]); // LD A, value; LD (0x8000), A
    }
    program.extend(out(MAIN_RAM, 0));
    program.extend(out(SR_MODE, ON));
    program.extend(instructions);
    program.extend(out(SR_MODE, 0));
    program.extend([0x11, 0x00, 0xC0]); // LD DE, 0xC000
    for port in BLUE_PLANE..=GREEN_PLANE {
        program.extend(out(port, 0));
        program.extend([0x3A, low, high, 0x12, 0x13]); // LD A, (address); LD (DE), A; INC DE
    }
    program.push(HALT);
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], MK2SR);
    run_until_halt(&mut machine);
    std::array::from_fn(|i| machine.peek(0xC000 + i as u16))
}

/// Port 34 clears, sets, inverts or keeps the dots of each plane for which the byte that the CPU writes has a 1.
#[test_case(0x00, [0b0100_0100, 0b0100_0100, 0b0100_0100]; "clear")]
#[test_case(0x07, [0b1110_1110, 0b1110_1110, 0b1110_1110]; "set")]
#[test_case(0x70, [0b0110_0110, 0b0110_0110, 0b0110_0110]; "invert")]
#[test_case(0x77, [0b1100_1100, 0b1100_1100, 0b1100_1100]; "keep")]
#[test_case(0x65, [0b1110_1110, 0b0110_0110, 0b1100_1100]; "set, invert and keep")]
fn operations(operations: u8, expected: [u8; 3]) {
    let mut instructions = [out(OPERATIONS, operations), out(MODE, GRAPHICS_RAM)].concat();
    instructions.extend([0x3E, 0b1010_1010, 0x32, 0x00, 0x80]); // LD A, n; LD (0x8000), A
    assert_eq!(expected, run([0b1100_1100; 3], &instructions, 0x8000));
}

/// Writes can copy the bytes of the planes that were read last, whatever the CPU writes. They can also copy one of the
/// first two planes to the other.
#[test_case(0b01, [0x55, 0x33, 0x0F]; "three planes")]
#[test_case(0b10, [0x33, 0x00, 0x00]; "second plane to the first")]
#[test_case(0b11, [0x00, 0x55, 0x00]; "first plane to the second")]
fn copies(mode: u8, expected: [u8; 3]) {
    let mut instructions = out(MODE, GRAPHICS_RAM | mode << 4).to_vec();
    instructions.extend([0x21, 0x00, 0x80, 0x11, 0x34, 0x92]); // LD HL, 0x8000; LD DE, 0x9234
    instructions.extend([0xED, 0xA0]); // LDI
    assert_eq!(expected, run([0x55, 0x33, 0x0F], &instructions, 0x9234));
}

/// Reads give the dots that have the color in port 35. Here, each dot has another one, from 0 on the left to 7 on the
/// right.
#[test]
fn colors() {
    for color in 0..8 {
        let mut instructions = out(MODE, GRAPHICS_RAM | color).to_vec();
        instructions.extend([0x21, 0x00, 0x80, 0x46]); // LD HL, 0x8000; LD B, (HL)
        instructions.extend([out(OPERATIONS, 0x01), out(MODE, GRAPHICS_RAM)].concat());
        instructions.extend([0x21, 0x34, 0x92, 0x70]); // LD HL, 0x9234; LD (HL), B
        assert_eq!([0x80 >> color, 0, 0], run([0x55, 0x33, 0x0F], &instructions, 0x9234));
    }
}

/// While the ALU is on, bit 7 of port 35 gives the CPU the main RAM, even if ports 5C to 5F select a plane.
#[test]
fn main_ram() {
    let mut instructions = [out(MODE, 0), out(GREEN_PLANE, 0)].concat();
    // LD A, 0x5A; LD (0x8000), A; XOR A; LD A, (0x8000); LD (0xD000), A
    instructions.extend([0x3E, 0x5A, 0x32, 0x00, 0x80, 0xAF, 0x3A, 0x00, 0x80, 0x32, 0x00, 0xD0]);
    // The planes keep their contents, and the one that is selected is there again once the ALU is off.
    instructions.extend(out(SR_MODE, 0));
    // LD HL, 0xD000; LD A, (0x8000); ADD A, (HL); LD (0x8000), A
    instructions.extend([0x21, 0x00, 0xD0, 0x3A, 0x00, 0x80, 0x86, 0x32, 0x00, 0x80]);
    assert_eq!([1, 2, 3 + 0x5A], run([1, 2, 3], &instructions, 0x8000));
}

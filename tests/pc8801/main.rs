//! Tests of the PC-8801 as a whole, through programs that run in place of N88-BASIC.

mod basic;
mod cards;
mod display;
mod graphics;
#[path = "../common/images.rs"]
mod images;
mod peripherals;
mod ports;
#[path = "../common/programs.rs"]
mod programs;
mod timing;

use hacchi::cpu::register::{RegisterPairType, SingleRegisterType};
use hacchi::monitor::ScanRate;
use hacchi::pc8801::{
    Configuration, Pc8801, Roms, BASIC_ROM_SIZE, CHARACTER_ROM_SIZE, CPU_FREQUENCY, FOURTH_ROM_SIZE,
};
use programs::{out, HALT};

/// The parameters that N88-BASIC gives to the CRT controller for 25 and 20 rows, at 15 and at 24 kHz. The last one is
/// for color attributes.
const FORMAT_25_ROWS: [u8; 5] = [0xCE, 0x98, 0x67, 0xDE, 0x53];
const FORMAT_20_ROWS: [u8; 5] = [0xCE, 0x93, 0x69, 0xBE, 0x53];
const FORMAT_25_ROWS_24_KHZ: [u8; 5] = [0xCE, 0x98, 0x6F, 0x58, 0x53];
const FORMAT_20_ROWS_24_KHZ: [u8; 5] = [0xCE, 0x93, 0x73, 0x38, 0x53];

/// Returns a machine that is about to run the given program from address 0.
fn machine(program: &[u8]) -> Pc8801 {
    machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], Configuration::default())
}

/// Returns a machine with the given configuration that is about to run the given program from address 0, with the given
/// contents in its character generator. The ROM of N-BASIC is full of 80, and the 4th ROM of 44.
fn machine_with_configuration(
    program: &[u8],
    characters: &[u8; CHARACTER_ROM_SIZE],
    configuration: Configuration,
) -> Pc8801 {
    let mut n88_basic = [0; BASIC_ROM_SIZE];
    n88_basic[..program.len()].copy_from_slice(program);
    let roms = Roms {
        n88_basic: &n88_basic,
        fourth_rom: &[0x44; FOURTH_ROM_SIZE],
        n_basic: &[0x80; BASIC_ROM_SIZE],
        characters,
    };
    let mut machine = Pc8801::new(&roms, configuration);
    // The power-on reset is followed by a short reset pulse, which the first opcode fetch triggers.
    machine.step();
    machine.step();

    machine
}

/// Runs a program until it halts the CPU, then returns the value of the A register.
fn run(machine: &mut Pc8801) -> u8 {
    while !machine.cpu().pins.halt.get() {
        machine.step();
    }
    machine.cpu().registers[SingleRegisterType::A]
}

/// Returns a program that displays text in the given format, with 120 bytes per row from address F3C8, like N88-BASIC.
fn display_program(format: [u8; 5]) -> Vec<u8> {
    let rows = u16::from(format[1] & 0x3F) + 1;
    let [count_low, count_high] = (0x8000 | (120 * rows - 1)).to_le_bytes(); // Read from memory

    [
        (0x51, 0x00), // Reset, followed by the screen format
        (0x50, format[0]),
        (0x50, format[1]),
        (0x50, format[2]),
        (0x50, format[3]),
        (0x50, format[4]),
        (0x51, 0x43), // Disable interrupts
        (0x68, 0x80), // Auto load, so that the block is duplicated in channel 3, and repeated
        (0x64, 0xC8),
        (0x64, 0xF3),
        (0x65, count_low),
        (0x65, count_high),
        (0x68, 0xC4), // Channel 2, TC stop, auto load
        (0x51, 0x20), // Start display
    ]
    .into_iter()
    .flat_map(|(port, value)| out(port, value))
    .collect()
}

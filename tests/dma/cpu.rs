//! Validates the interaction of the chip with a CPU, based on the way that they are connected in the PC-8001.

use crate::common::System;
use hacchi::{
    cpu::{io::PinSet, register::RegisterPairType},
    dma::I8257,
};
use std::cell::RefCell;
use test_case::test_case;

const CHANNEL_2_ADDRESS: u8 = 4;
const CHANNEL_2_TERMINAL_COUNT: u8 = 5;
const MODE_SET: u8 = 8;

/// The DMA circuit of the PC-8001, according to pages 2 and 5 of its schematic, which the part numbers refer to.
///
/// The DMA controller (IC20) shares the clock of the CPU, and is always ready. HRQ and HLDA are connected to BUSRQ and
/// BUSACK through inverters. Only channel 2 is used, to transfer data from memory to the CRT controller (IC56).
struct DmaCircuit {
    dmac: I8257,
    /// The level of BUSACK after the previous clock edge, which is the one that the DMA controller samples.
    busack: bool,
    /// The flip-flop between DRQ of the CRT controller and DRQ2 of the DMA controller (IC46, a 74LS74).
    /// It samples the former on each rising edge of the clock, and is cleared for as long as DACK2 is active.
    drq2: bool,
    /// The latches for A8-A15 (IC23 and IC24), which follow their input while ADSTB is active.
    upper_address: u8,
    /// The addresses transferred to the CRT controller, which requests all bytes at once.
    transferred: Vec<u16>,
    length: usize,
}

impl DmaCircuit {
    fn new(length: usize) -> Self {
        let mut dmac = I8257::default();
        if length > 0 {
            let [lower, upper] = (0x8000 | (length - 1) as u16).to_le_bytes();
            dmac.write(CHANNEL_2_ADDRESS, 0xC8);
            dmac.write(CHANNEL_2_ADDRESS, 0xF3);
            dmac.write(CHANNEL_2_TERMINAL_COUNT, lower);
            dmac.write(CHANNEL_2_TERMINAL_COUNT, upper);
            dmac.write(MODE_SET, 0b0100_0100);
        }
        Self { dmac, busack: false, drq2: false, upper_address: 0, transferred: vec![], length }
    }

    /// Advances the circuit past the clock edge that the CPU just went through.
    fn tick(&mut self, pins: &PinSet) {
        let previous = *self.dmac.outputs();

        if pins.clk.get() {
            self.dmac.rising_edge(true);
            self.drq2 = self.transferred.len() < self.length;
        } else {
            self.dmac.falling_edge([false, false, self.drq2, false], self.busack);
        }

        // The flip-flop is cleared asynchronously.
        let outputs = self.dmac.outputs();
        self.drq2 &= !outputs.dack[2];
        // The upper address byte is only on the data bus for as long as the strobe lasts.
        if outputs.adstb {
            self.upper_address = outputs.data.unwrap();
        }
        // The CRT controller takes the data at the end of the write command.
        if previous.iow && !outputs.iow {
            let address = u16::from_be_bytes([self.upper_address, previous.address.unwrap()]);
            self.transferred.push(address);
        }

        self.busack = pins.busack.get();
        pins.busrq.set(outputs.hrq);
    }
}

/// Runs a repeated sequence of instructions along with the DMA circuit.
/// Returns the addresses that were transferred, and the number of clock cycles elapsed.
fn run(program: &[u8], instructions: usize, dma_length: usize) -> (Vec<u16>, usize) {
    let circuit = RefCell::new(DmaCircuit::new(dma_length));
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::SP] = 0xF000;
    for (address, byte) in (0..0x1000).zip(program.iter().cycle()) {
        cpu.bus.memory.write_byte(address, *byte);
    }

    cpu.bus.device = Box::new(|pins| circuit.borrow_mut().tick(pins));
    for _ in 0..instructions {
        cpu.step();
    }
    let cycles = cpu.bus.elapsed_cycles();
    drop(cpu);

    (circuit.into_inner().transferred, cycles)
}

/// Every byte takes the bus away from the CPU for 6 clock cycles, regardless of what it is doing: the 4 states of the
/// DMA cycle, and 2 more to hand over the bus. DMA cycles never run in a row, since DRQ2 is cleared before S4.
///
/// This relies on BUSACK reaching the chip by the next falling edge of the clock. NEC requires it to be stable 100 ns
/// before that (1981 Microcomputer Catalog, p. 620), out of half a clock cycle of 125 ns at 4 MHz, which a slow CPU
/// may not achieve. It would take 7 clock cycles in that case, but okuyam2y measured that the CPU stops for 6 clock
/// cycles per byte on a PC-8801MA2 at 4 MHz (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/292>), and the Common
/// Source Code Project derived a duration of 5.95 clock cycles from measurements on the same model.
#[test_case(&[0x00]; "NOP")]
#[test_case(&[0x7E, 0x23]; "LD A, (HL) / INC HL")]
#[test_case(&[0xDD, 0x77, 0x01, 0xC5, 0xC1]; "LD (IX + 1), A / PUSH BC / POP BC")]
#[test_case(&[0xE3]; "EX (SP), HL")]
#[test_case(&[0xDD, 0x09, 0x2F]; "ADD IX, BC / CPL")]
#[test_case(&[0xDB, 0x00, 0xD3, 0x00]; "IN A, (0) / OUT (0), A")]
fn transfer_duration(program: &[u8]) {
    const INSTRUCTIONS: usize = 300;
    let (_, idle_cycles) = run(program, INSTRUCTIONS, 0);

    for length in 1..=120 {
        let (transferred, cycles) = run(program, INSTRUCTIONS, length);
        assert!(transferred.into_iter().eq((0xF3C8..).take(length)));
        assert_eq!(6 * length, cycles - idle_cycles);
    }
}

mod common;
mod implementation;
mod operation;
pub mod storage;

use crate::memory::*;
pub use common::*;
use dez80::instruction::*;
use dez80::*;
use operation::{ClockEdges, Operation};
use std::collections::VecDeque;
use storage::*;

pub enum Z80Variant {
    NMOS, // Most Zilog and compatible NMOS-based CPUs
    CMOS, // Most Zilog and compatible CMOS-based CPUs
    NEC,  // NEC µPD780 family NMOS variant, which has an implementation quirk
}

/// Represents a Z80 CPU.
pub struct Z80 {
    pub work_queue: VecDeque<Operation>,
    instruction: Instruction, // The current instruction being executed. Updated on decode.
    pub registers: RegisterSet,
    pub decoder: InstructionDecoder,
    pub wait: bool,         // WAIT input line
    pub busreq: bool,       // Bus request input line
    pub busack: bool,       // Bus acknowledge output line
    pub nmi: bool,          // Non-maskable interrupt input line
    pub int: bool,          // (Maskable) interrupt input line
    pub iff1: bool,         // Interrupt flip-flop IFF1
    pub iff2: bool,         // Interrupt flip-flop IFF2
    pub interrupt_mode: u8, // Affected by the IM instruction, valid at 0..=2
    pub ports: [u8; 0x100], // TODO: move this out and into a more sensible structure
    pub memory: MemoryController<u16>,
    variant: Z80Variant,
}

impl Default for Z80 {
    fn default() -> Self {
        Z80 {
            work_queue: Default::default(),
            instruction: Default::default(),
            registers: Default::default(),
            decoder: InstructionDecoder::new(),
            wait: false,
            busreq: false,
            busack: false,
            nmi: false,
            int: false,
            iff1: false,
            iff2: false,
            interrupt_mode: 0,
            ports: [0u8; 0x100],
            memory: MemoryController::from_chip("RAM", MemoryChip::new(0x10000)),
            variant: Z80Variant::NMOS,
        }
    }
}

impl Z80 {
    fn read_port(&self, address: u8) -> u8 {
        self.ports[address as usize]
    }

    fn write_port(&mut self, address: u8, value: u8) {
        self.ports[address as usize] = value;
    }

    pub fn reset(&mut self) {
        // TODO: the reset process must be timed
        use RegisterPairType::*;

        let registers = &mut self.registers;
        registers[AF] = 0xFFFF;
        registers[BC] = 0xFFFF;
        registers[DE] = 0xFFFF;
        registers[HL] = 0xFFFF;

        registers[IX] = 0xFFFF;
        registers[IY] = 0xFFFF;

        registers[PC] = 0x0000;
        registers[SP] = 0xFFFF;

        registers[IR] = 0x0000;

        registers[AF_] = 0xFFFF;
        registers[BC_] = 0xFFFF;
        registers[DE_] = 0xFFFF;
        registers[HL_] = 0xFFFF;

        self.interrupt_mode = 0;
        self.iff1 = false;
        self.iff2 = false;

        self.work_queue.clear();
    }

    /// Runs the CPU for a single fetch-decode-execute cycle.
    /// Returns the number of elapsed clock cycles.
    pub fn step(&mut self) -> ClockEdges {
        if self.work_queue.is_empty() {
            self.work_queue.extend(operation::M1_CYCLE);
        }

        let mut elapsed_cycles = ClockEdges(0);

        while !self.work_queue.is_empty() {
            elapsed_cycles = ClockEdges(elapsed_cycles.0 + self.run_operation().0);
            self.work_queue.remove(0);
        }

        elapsed_cycles
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_cpu() {
        let mut cpu: Z80 = Z80::default();
        cpu.memory
            .write_byte(cpu.registers[RegisterPairType::PC], 0x00); // NOP

        assert_eq!(ClockEdges::from_cycles(4), cpu.step());
    }

    #[test]
    fn run_instruction() {
        let opcode = [0x04]; // INC B

        let mut cpu: Z80 = Z80::default();
        for i in 0..opcode.len() {
            cpu.memory.write_byte(
                cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
                opcode[i],
            );
        }

        cpu.step();

        assert_eq!(opcode.len(), cpu.registers[RegisterPairType::PC] as usize);
    }

    #[test]
    fn run_infinite_loop() {
        let opcode = [0x18, 0xFE]; // JR -2

        let mut cpu: Z80 = Z80::default();
        cpu.registers[RegisterPairType::PC] = 0;

        for i in 0..opcode.len() {
            cpu.memory.write_byte(
                cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
                opcode[i],
            );
        }

        cpu.step();

        assert_eq!(0, cpu.registers[RegisterPairType::PC]);
    }
}

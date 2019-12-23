mod common;
mod operations;
pub mod storage;

pub use dez80::*;
use instruction::{Instruction, InstructionType, Operand};
use std::collections::VecDeque;
use storage::*;

/// Represents a Z80 CPU in the NEC µPD780 family.
#[derive(Default)]
pub struct CPU {
    registers: RegisterSet,
    work_queue: VecDeque<Instruction>,
    queued_cycles: isize,
}

impl CPU {
    pub fn reset(&mut self) {
        use RegisterPairType::*;

        let registers = &mut self.registers;
        registers[AF].set_full(0xFFFF);
        registers[BC].set_full(0xFFFF);
        registers[DE].set_full(0xFFFF);
        registers[HL].set_full(0xFFFF);

        registers[IX].set_full(0xFFFF);
        registers[IY].set_full(0xFFFF);

        registers[PC].set_full(0x0000);
        registers[SP].set_full(0xFFFF);

        registers[IR].set_full(0xFFFF);

        registers[AF_].set_full(0xFFFF);
        registers[BC_].set_full(0xFFFF);
        registers[DE_].set_full(0xFFFF);
        registers[HL_].set_full(0xFFFF);

        self.work_queue.clear();
        self.queued_cycles = 0;
    }

    /// Runs the CPU through *at most* the target number of cycles.
    /// If an operation requires more cycles to complete, execution
    /// stops any the remaining cycles are queued for the next call.
    pub fn run(&mut self, target_cycles: usize) {
        assert!(target_cycles % 4 == 0); // requested cycles must be an integer number of machine cycles

        // add cycles that were not processed in the last loop
        let actual_target_cycles = target_cycles as isize + self.queued_cycles;

        let mut elapsed_cycles = 0;

        while let Some(instruction) = self.work_queue.pop_front() {
            let (src, dst) = (
                instruction.source.unwrap_or(Operand::OctetImmediate(0)),
                instruction
                    .destination
                    .unwrap_or(Operand::OctetImmediate(0)),
            );
            let prefixed = instruction.opcode.prefix.is_some();

            // Run supported instructions
            let operation_cycles = (match instruction.r#type {
                InstructionType::Nop => self.nop(),
                InstructionType::Add => self.add(src, dst, prefixed),
                InstructionType::Sub => self.sub(src, prefixed),
                _ => unimplemented!(),
            } + 2)
                / 4 * 4; // round up to the closest machine cycle

            elapsed_cycles += operation_cycles;

            if elapsed_cycles as isize >= actual_target_cycles {
                break;
            }
        }

        self.queued_cycles = actual_target_cycles - elapsed_cycles as isize;
    }

    /// Runs the CPU until its work queue is empty, then
    /// clears its cycle queue to reset its work state.
    pub fn flush(&mut self) {
        while !self.work_queue.is_empty() {
            self.run(std::usize::MAX);
        }

        self.queued_cycles = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_cycles() {
        let nop = Instruction::from_bytes(&mut <&[u8]>::from(&[0x00]))[0];

        let mut cpu: CPU = CPU::default();
        cpu.work_queue.push_back(nop);

        cpu.run(4);
        assert_eq!(0, cpu.queued_cycles);

        cpu.run(4);
        assert_eq!(4, cpu.queued_cycles);

        cpu.work_queue.push_back(nop);

        cpu.run(0);
        assert_eq!(0, cpu.queued_cycles);
    }
}

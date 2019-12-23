mod common;
mod operations;
pub mod storage;

pub use dez80::*;
use instruction::{Instruction, InstructionType};
use std::collections::VecDeque;
use storage::*;

/// Represents a Z80 CPU in the NEC µPD780 family.
#[derive(Default)]
pub struct CPU {
    registers: RegisterSet,
    work_queue: VecDeque<Instruction>,
    queued_cycles: usize,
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
    pub fn run(&mut self, mut target_cycles: usize) {
        // add cycles that were not processed in the last loop
        target_cycles += self.queued_cycles;
        self.queued_cycles = 0;

        let mut elapsed_cycles = 0;

        while let Some(instruction) = self.work_queue.get(0) {
            match instruction.r#type {
                InstructionType::Nop => {}
                _ => unimplemented!(),
            };

            // Dummy no-op process
            let operation_cycles = 4;

            if operation_cycles > target_cycles {
                break;
            } else {
                elapsed_cycles += operation_cycles;
            }

            self.work_queue.remove(0);
        }

        self.queued_cycles += target_cycles - elapsed_cycles;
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

        cpu.run(2);
        assert_eq!(2, cpu.queued_cycles);

        cpu.run(4);
        assert_eq!(2, cpu.queued_cycles);

        cpu.work_queue.push_back(nop);

        cpu.run(2);
        assert_eq!(0, cpu.queued_cycles);
    }
}

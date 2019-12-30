mod common;
mod operations;
pub mod storage;

use common::*;
pub use dez80::*;
use instruction::{Instruction, InstructionType, Operand};
use std::collections::VecDeque;
use std::num::Wrapping;
use storage::*;

/// Represents a Z80 CPU in the NEC µPD780 family.
pub struct CPU {
    pub work_queue: VecDeque<Instruction>,
    pub registers: RegisterSet,
    pub iff1: bool,            // Interrupt flip-flop IFF1
    pub iff2: bool,            // Interrupt flip-flop IFF2
    pub interrupt_mode: u8,    // Affected by the IM instruction, valid at 0..=2
    pub ports: [u8; 0x100],    // TODO: move this out and into a more sensible structur
    pub memory: [u8; 0x10000], // TODO: move this out and into a more sensible structur
    queued_cycles: isize,
}

impl Default for CPU {
    fn default() -> Self {
        CPU {
            work_queue: Default::default(),
            registers: Default::default(),
            iff1: false,
            iff2: false,
            interrupt_mode: 0,
            ports: [0u8; 0x100],
            memory: [0u8; 0x10000],
            queued_cycles: 0,
        }
    }
}

impl CPU {
    /// Returns a slice of mapped memory at the given address.
    pub fn memory_at(&self, address: u16) -> &[u8] {
        // TODO: make memory access wrap around the buffer
        &self.memory[address as usize..]
    }

    /// Returns a mutable slice of mapped memory at the given address.
    pub fn memory_at_mut(&mut self, address: u16) -> &mut [u8] {
        // TODO: make memory access wrap around the buffer
        &mut self.memory[address as usize..]
    }

    fn read_port(&self, address: u8) -> u8 {
        self.ports[address as usize]
    }

    fn write_port(&mut self, address: u8, value: u8) {
        self.ports[address as usize] = value;
    }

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
    pub fn run(&mut self, target_cycles: isize) {
        use InstructionType::*;

        // add cycles that were not processed in the last loop
        let actual_target_cycles =
            target_cycles.min(std::isize::MAX - self.queued_cycles) + self.queued_cycles;

        let mut elapsed_cycles = 0;

        while let Some(instruction) = self.work_queue.get(0) {
            // TODO: we should try not to rely on this fallback, as it could
            // have unintended consequences, especially on unofficial instructions.
            let (src, dst) = (
                instruction
                    .source
                    .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
                instruction
                    .destination
                    .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
            );
            let unwrapped_dst = instruction.destination; // for IN (C)

            // Round up the number of cycles (T-states) to the next full machine cycle's worth
            let operation_cycles = (match instruction.length() {
                InstructionRuntime::Static(val) => val,
                InstructionRuntime::Variable {
                    base,
                    condition,
                    extra,
                } => {
                    base + if condition.evaluate(&self.registers) {
                        extra
                    } else {
                        0
                    }
                }
            } + 2)
                / 4
                * 4;

            if operation_cycles as isize > actual_target_cycles {
                break;
            }

            let instruction_bytes = instruction.to_bytes().len();
            let pc = &mut self.registers[RegisterPairType::PC];
            pc.set_full((Wrapping(pc.full()) + Wrapping(instruction_bytes as u16)).0);

            let instruction_refresh_count = 1 + if let Some(prefix) = instruction.opcode.prefix {
                prefix.to_bytes().len() as u8
            } else {
                0
            };

            let r = &mut self.registers[SingleRegisterType::R];
            *r = *r & 0x80 | (*r).wrapping_add(instruction_refresh_count) & 0x7F;

            // Run supported instructions
            match instruction.r#type {
                Nop => self.nop(),
                Ld => self.ld(src, dst),
                Inc => self.inc(dst),
                Dec => self.dec(dst),
                Rl => self.rl(dst),
                Rla => self.rla(),
                Rlc => self.rlc(dst),
                Rlca => self.rlca(),
                Rr => self.rr(dst),
                Rra => self.rra(),
                Rrc => self.rrc(dst),
                Rrca => self.rrca(),
                Sla => self.sla(dst),
                Sll => self.sll(dst),
                Sra => self.sra(dst),
                Srl => self.srl(dst),
                Add => self.add(src, dst),
                Adc => self.adc(src, dst),
                Sub => self.sub(src),
                Sbc => self.sbc(src, dst),
                And => self.and(src),
                Or => self.or(src),
                Xor => self.xor(src),
                Cp => self.cp(src),
                Cpl => self.cpl(),
                Ex => self.ex(src, dst),
                Exx => self.exx(),
                Jp(cond) | Jr(cond) => self.jp(src, cond),
                Daa => self.daa(),
                Djnz => self.djnz(src),
                Scf => self.scf(),
                Ccf => self.ccf(),
                Halt => self.halt(),
                Push => self.push(src),
                Pop => self.pop(dst),
                Rst(addr) => self.rst(addr),
                Call(cond) => self.call(src, cond),
                Ret(cond) => self.ret(cond),
                Reti => self.reti(),
                Retn => self.retn(),
                In => self.r#in(src, unwrapped_dst),
                Out => self.out(src, dst),
                Di => self.di(),
                Ei => self.ei(),
                Im(mode) => self.im(mode),
                Neg => self.neg(),
                Bit => self.bit(dst),
                Set => self.bit(dst),
                Res => self.res(dst),
                Rld => self.rld(),
                Rrd => self.rrd(),
                Ini => self.ini(),
                Outi => self.outi(),
                Ind => self.ind(),
                Outd => self.outd(),
                Inir => self.inir(),
                Otir => self.otir(),
                Indr => self.indr(),
                Otdr => self.otdr(),
                Ldd => self.ldd(),
                Cpd => self.cpd(),
                Ldi => self.ldi(),
                Cpi => self.cpi(),
                Lddr => self.lddr(),
                Cpdr => self.cpdr(),
                Ldir => self.ldir(),
                Cpir => self.cpir(),
                Noni => self.nop(), // TODO: should block interrupts until the next instruction
                Inva => self.nop(), // TODO: should be implemented as NONI followed by NOP
            };

            elapsed_cycles += operation_cycles as isize;

            self.work_queue.remove(0);
        }

        self.queued_cycles = actual_target_cycles - elapsed_cycles;
    }

    /// Runs the CPU until its work queue is empty, then
    /// clears its cycle queue to reset its work state.
    pub fn flush(&mut self) {
        while !self.work_queue.is_empty() {
            self.run(std::isize::MAX);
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

    #[test]
    fn run_instruction() {
        let inc = Instruction::from_bytes(&mut <&[u8]>::from(&[0x04]))[0]; // INC B

        let mut cpu: CPU = CPU::default();
        cpu.reset();
        cpu.work_queue.push_back(inc);

        while !cpu.work_queue.is_empty() {
            cpu.run(4);
        }

        assert_eq!(
            cpu.registers[RegisterPairType::PC].full() as usize,
            inc.to_bytes().len()
        );
    }

    #[test]
    fn run_infinite_loop() {
        let jr = Instruction::from_bytes(&mut <&[u8]>::from(&[0x18, 0xFE]))[0]; // JR -2

        let mut cpu: CPU = CPU::default();
        cpu.work_queue.push_back(jr);

        while !cpu.work_queue.is_empty() {
            cpu.run(4);
        }

        assert_eq!(cpu.registers[RegisterPairType::PC].full(), 0);
    }
}

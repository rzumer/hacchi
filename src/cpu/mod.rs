mod common;
mod operations;
pub mod storage;

use crate::memory::*;
pub use common::*;
use dez80::instruction::*;
use dez80::*;
use std::collections::VecDeque;
use storage::*;

pub enum Z80Variant {
    NMOS, // Most Zilog and compatible NMOS-based CPUs
    CMOS, // Most Zilog and compatible CMOS-based CPUs
    NEC,  // NEC µPD780 family NMOS variant, which has an implementation quirk
}

/// Represents a Z80 CPU.
pub struct Z80 {
    pub work_queue: VecDeque<Instruction>,
    pub registers: RegisterSet,
    pub decoder: InstructionDecoder,
    pub busreq: bool,       // Bus request input line
    pub nmi: bool,          // Non-maskable interrupt input line
    pub int: bool,          // (Maskable) interrupt input line
    pub iff1: bool,         // Interrupt flip-flop IFF1
    pub iff2: bool,         // Interrupt flip-flop IFF2
    pub interrupt_mode: u8, // Affected by the IM instruction, valid at 0..=2
    pub ports: [u8; 0x100], // TODO: move this out and into a more sensible structure
    pub memory: MemoryController<u16>,
    queued_cycles: isize,
    variant: Z80Variant,
}

impl Default for Z80 {
    fn default() -> Self {
        Z80 {
            work_queue: Default::default(),
            registers: Default::default(),
            decoder: InstructionDecoder::new(),
            busreq: false,
            nmi: false,
            int: false,
            iff1: false,
            iff2: false,
            interrupt_mode: 0,
            ports: [0u8; 0x100],
            memory: MemoryController::from_chip("RAM", MemoryChip::new(0x10000)),
            queued_cycles: 0,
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
        self.queued_cycles = 0;
    }

    /// Runs the CPU through *at most* the target number of cycles.
    /// If an operation requires more cycles to complete, execution
    /// stops and any the remaining cycles are queued for the next call.
    /// TODO: this behaves more like an instruction step function.
    /// Reconsider the name and the behavior.
    /// // TODO: reconsider the isize argument type for target_cycles
    pub fn run(&mut self, target_cycles: isize) {
        use InstructionType::*;

        // add cycles that were not processed in the last loop
        let actual_target_cycles =
            target_cycles.min(std::isize::MAX - self.queued_cycles) + self.queued_cycles;

        let mut elapsed_cycles = 0;

        // Perform a preemptive fetch-decode step if no instruction is queued.
        // TODO: count cycles during this step, instead of adding them during
        // execution. Perform refreshes when applicable.
        // Note that operand and displacement decoding can make the cycle
        // counts per decoded byte vary, and not all fetch-decode cycles are M1.
        while self.work_queue.is_empty() {
            let current_pc = self.registers[RegisterPairType::PC];
            let result = self.decoder.decode_byte(self.memory.read_byte(current_pc));
            self.registers[RegisterPairType::PC] = current_pc.wrapping_add(1);

            if let Some(instruction) = result {
                self.work_queue.push_back(instruction);
            }
        }

        while let Some(instruction) = self.work_queue.get(0) {
            // TODO: we should try not to rely on this hack.
            let (src, dst) = (
                instruction
                    .source
                    .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
                instruction
                    .destination
                    .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
            );
            let wrapped_dst = instruction.destination; // for IN (C)

            let operation_cycles = match instruction.length() {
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
            };

            if elapsed_cycles + operation_cycles as isize > actual_target_cycles {
                break;
            }

            // All prefixed instructions, including bitwise indexed ones, have a single extra M1 cycle.
            let instruction_refresh_count = if instruction.opcode.prefix.is_some() {
                2
            } else {
                1
            } + instruction.ignored_prefixes.len();

            // Increment the refresh counter, but only over 7 bits
            let r = &mut self.registers[SingleRegisterType::R];
            *r = *r & 0x80 | (*r).wrapping_add(instruction_refresh_count as u8) & 0x7F;

            let instruction_type = instruction.r#type;

            // Run supported instructions
            match instruction_type {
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
                In => self.r#in(src, wrapped_dst),
                Out => self.out(src, dst),
                Di => self.di(),
                Ei => self.ei(),
                Im(mode) => self.im(mode),
                Neg => self.neg(),
                Bit => self.bit(dst),
                Set => self.set(dst),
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
                Inva => self.nop(),
            };

            elapsed_cycles += operation_cycles as isize;

            // TODO: BUSREQ should be sampled and processed after each
            // machine cycle, not just after instructions
            if self.busreq {
                unimplemented!();
            }

            // BUSREQ has priority over interrupts
            // TODO: queue up interrupts instead of executing them immediately.
            // Their lengths must be counted, and they must include refresh cycles.
            // TODO: if BUSREQ is activated, NMI should be queued after it,
            // i.e. after BUSREQ is deactivated.
            // TODO: if RESET is activated, NMI should be queued after the first
            // "program step" (instruction?) that follows the reset.
            // TODO: handle interrupt device prioritization/daisy-chain,
            // interrupt nesting, ...
            if self.nmi {
                // TODO: fetch the next instruction prior to this (but ignore it).
                self.call(Operand::DoubletImmediate(0x0066), None);

                // Store IFF1 in IFF2 and reset the former.
                // The NMI routine is expected to end with a RETN,
                // which will restore IFF1.
                self.iff2 = self.iff1;
                self.iff1 = false;
            }

            if self.int && self.iff1 && instruction_type != Ei {
                // TODO: generate a proper M1 cycle with 2 automatic
                // wait states and correct timing for interrupt processing
                match self.interrupt_mode {
                    // TODO: the device should place a 1-byte instruction opcode
                    // on the data bus during the M1 cycle. If the opcode is not
                    // a 1-byte instruction, next bytes in memory starting at PC
                    // are read to complete the instruction, but PC should not
                    // move forward.
                    0 => unimplemented!(),
                    1 => self.call(Operand::DoubletImmediate(0x0038), None),
                    // TODO: the device should place a 7-bit index on the
                    // data bus during the M1 cycle, and the CPU should
                    // call the memory location at
                    // ```self.registers[SingleRegisterType::I] as u16 << 8 |
                    // self.data_bus & 0b1111_1110```
                    2 => unimplemented!(),
                    _ => unreachable!(),
                }

                // Reset interrupt masks.
                self.iff1 = false;
                self.iff2 = false;
            }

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
        let nop = Instruction::decode_one(&mut [0x00].as_ref()).unwrap();

        let mut cpu: Z80 = Z80::default();
        cpu.work_queue.push_back(nop.clone());

        cpu.run(2);
        assert_eq!(2, cpu.queued_cycles);

        cpu.run(4);
        assert_eq!(2, cpu.queued_cycles);

        cpu.work_queue.push_back(nop.clone());

        cpu.run(2);
        assert_eq!(0, cpu.queued_cycles);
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

        cpu.run(std::isize::MAX);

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

        cpu.run(std::isize::MAX);

        assert_eq!(0, cpu.registers[RegisterPairType::PC]);
    }
}

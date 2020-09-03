use crate::cpu::Z80;
use crate::cpu::{ConditionExt, InstructionExt, InstructionRuntime};
use dez80::instruction::{InstructionType, Operand};
use dez80::register::{RegisterPairType, SingleRegisterType};
use dez80::Instruction;

/// A unit of time corresponding to one CPU clock edge,
/// or half of a clock cycle.
#[derive(Debug, PartialEq)]
pub struct ClockEdges(pub usize);

impl ClockEdges {
    pub fn from_cycles(cycles: usize) -> Self {
        ClockEdges(cycles * 2)
    }
}

/// Represents an operation performed atomically in a unit of work.
/// An edge-accurate operation is one that lasts no longer than
/// needed for the CPU to react to its environment and vice versa.
pub enum Operation {
    DecodeInstruction,
    ExecuteInstruction(Instruction),
    HandleMaskableInterrupts,
    HandleNonMaskableInterrupts,
    HandleBusreq,
}

impl Z80 {
    pub fn run_operation(&mut self) -> ClockEdges {
        if let Some(operation) = self.work_queue.get(0) {
            use Operation::*;

            match operation {
                DecodeInstruction => {
                    let mut decode_result = None;

                    while decode_result.is_none() {
                        let current_pc = self.registers[RegisterPairType::PC];
                        decode_result = self.decoder.decode_byte(self.memory.read_byte(current_pc));
                        self.registers[RegisterPairType::PC] = current_pc.wrapping_add(1);
                    }

                    let instruction = decode_result.unwrap();

                    // TODO: time refreshes with each decode cycle instead of all at once after decoding.
                    // All prefixed instructions, including bitwise indexed ones, have a single extra M1 cycle.
                    let instruction_refresh_count = if instruction.opcode.prefix.is_some() {
                        2
                    } else {
                        1
                    } + instruction.ignored_prefixes.len();

                    // Increment the refresh counter, but only over 7 bits
                    let r = &mut self.registers[SingleRegisterType::R];
                    *r = *r & 0x80 | (*r).wrapping_add(instruction_refresh_count as u8) & 0x7F;

                    self.work_queue.push_back(ExecuteInstruction(instruction));

                    // TODO: count decoding cycles correctly instead of deferring them until execution.
                    ClockEdges(0)
                }
                ExecuteInstruction(instruction) => {
                    use InstructionType::*;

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

                    self.work_queue.push_back(HandleNonMaskableInterrupts);
                    // An EI instruction blocks maskable interrupt processing
                    // until the following instruction has finished execution.
                    if instruction_type != Ei {
                        self.work_queue.push_back(HandleMaskableInterrupts);
                    }

                    ClockEdges(operation_cycles * 2)
                }
                HandleNonMaskableInterrupts => {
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

                    ClockEdges(0)
                }
                HandleMaskableInterrupts => {
                    if self.int && self.iff1 {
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

                    ClockEdges(0)
                }
                HandleBusreq => {
                    // TODO: BUSREQ should be sampled and processed after each
                    // machine cycle, not just after instructions
                    if self.busreq {
                        unimplemented!();
                    }

                    ClockEdges(0)
                }
            }
        } else {
            ClockEdges(0)
        }
    }
}

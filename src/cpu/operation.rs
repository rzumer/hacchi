use crate::cpu::Z80;
use crate::cpu::{ConditionExt, InstructionExt, InstructionRuntime};
use dez80::instruction::*;
use dez80::register::*;

/// A standard M1 (opcode fetch-decode) machine cycle
/// with no trailing internal operations.
pub(crate) const M1_CYCLE: &[Operation] = &[
    Operation::Fetch,
    Operation::HandleWAIT,
    Operation::DecodeOpcode,
    Operation::RefreshStart,
    Operation::HandleBUSREQ,
    Operation::RefreshEnd,
    Operation::HandleBUSACK,
];

/// A standard operand (or indexed bitwise opcode) fetch-decode
/// machine cycle with no trailing internal operation.
/// On a Z80 it behaves as a normal memory read cycle, but in our
/// case a decoding step is needed to generate an `Instruction`.
pub(crate) const OPERAND_FETCH_CYCLE: &[Operation] = &[
    Operation::Fetch,
    Operation::HandleWAIT,
    Operation::DecodeOperand,
    Operation::HandleBUSREQ,
    Operation::Internal(ClockEdges(2)),
    Operation::HandleBUSACK,
];

/// A unit of time corresponding to one CPU clock edge,
/// or half of a clock cycle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockEdges(pub usize);

impl ClockEdges {
    pub fn from_cycles(cycles: usize) -> Self {
        ClockEdges(cycles * 2)
    }
}

/// Represents an operation performed atomically in a unit of work.
/// An edge-accurate operation is one that lasts no longer than
/// needed for the CPU to react to its environment and vice versa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Fetch,
    HandleWAIT,
    Wait,
    DecodeOpcode,
    DecodeOperand,
    /// The first cycle of a memory refresh, split up to allow
    /// BUSREQ samples to be timed correctly.
    /// Sets RFSH on the rising edge and MREQ on the falling edge.
    RefreshStart,
    /// The second cycle of a memory refresh, split up to allow
    /// BUSREQ samples to be timed correcetly.
    /// Resets MREQ on the falling edge. Increments the R register.
    /// RFSH is reset on the rising edge of the following cycle.
    RefreshEnd,
    ExecuteInstruction,
    HandleINT,
    HandleNMI,
    HandleBUSREQ,
    HandleBUSACK,
    Internal(ClockEdges),
}

impl Operation {
    pub fn duration(&self) -> ClockEdges {
        use Operation::*;

        match self {
            /*Fetch => ClockEdges(3),
            DecodeOpcode | DecodeOperand => ClockEdges(1),
            Refresh => ClockEdges(4),
            Internal(val) => *val,*/
            Wait => ClockEdges(2),
            _ => ClockEdges(0),
        }
    }
}

impl Z80 {
    pub fn run_operation(&mut self) -> ClockEdges {
        if let Some(operation) = self.work_queue.get(0) {
            use Operation::*;
            let duration = operation.duration();

            match operation {
                Fetch => {
                    let current_pc = self.registers[RegisterPairType::PC];
                    self.decoder.push_byte(self.memory.read_byte(current_pc));
                    self.registers[RegisterPairType::PC] = current_pc.wrapping_add(1);
                }
                HandleWAIT => {
                    if self.wait {
                        self.work_queue.push_front(Wait);
                        self.work_queue.push_front(HandleWAIT);
                    }
                }
                Wait => {}
                DecodeOpcode => {
                    use DecodingState::*;
                    let result = self.decoder.try_decode();
                    match result {
                        Ok(instruction) => {
                            // TODO: determine the end point of this machine cycle, depending on
                            // instruction-dependent internal operations, and schedule BUSREQ and
                            // BUSACK handling around them. Queue up any following machine cycles
                            // for the decoded instruction.
                            self.instruction = instruction;

                            // Clear the work queue to remove input line sampling operations
                            // timed to match a machine cycle with no trailing operations.
                            self.work_queue.clear();

                            // TODO: adjust refresh and line sample timing based on
                            // the decoded instruction.
                            self.work_queue.extend(&[
                                RefreshStart,
                                HandleBUSREQ,
                                RefreshEnd,
                                HandleBUSACK,
                            ]);
                            self.work_queue.push_back(ExecuteInstruction);
                            self.work_queue.extend(&[HandleNMI, HandleINT]);
                        }
                        Err(BitwiseOpcode) | Err(ExtendedOpcode) | Err(IndexedOpcode)
                        | Err(RootOpcode) => self.work_queue.extend(M1_CYCLE),
                        _ => self.work_queue.extend(OPERAND_FETCH_CYCLE),
                    }
                }
                DecodeOperand => {
                    if let Ok(instruction) = self.decoder.try_decode() {
                        // TODO: We know this is an operand read cycle.
                        // Based on the instruction we can determine
                        // what operations are left and adjust timing
                        // for BUSREQ and BUSACK handling.
                        self.instruction = instruction;

                        // Clear the work queue to remove input line sampling operations
                        // timed to match a machine cycle with no trailing operations.
                        self.work_queue.clear();

                        // TODO: adjust refresh and line sample timing based on
                        // the decoded instruction.
                        self.work_queue.extend(&[
                            HandleBUSREQ,
                            Internal(ClockEdges(2)),
                            HandleBUSACK,
                        ]);
                        self.work_queue.push_back(ExecuteInstruction);
                        self.work_queue.extend(&[HandleNMI, HandleINT]);
                    } else {
                        // More operand bytes are needed.
                        self.work_queue.extend(OPERAND_FETCH_CYCLE);
                    }
                }
                RefreshStart => {}
                RefreshEnd => {
                    // Increment the refresh counter, but only over 7 bits
                    let r = &mut self.registers[SingleRegisterType::R];
                    *r = *r & 0x80 | (*r).wrapping_add(1) & 0x7F;
                }
                ExecuteInstruction => {
                    use InstructionType::*;

                    let instruction = &self.instruction;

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

                    self.work_queue.push_back(HandleNMI);
                    // An EI instruction blocks maskable interrupt processing
                    // until the following instruction has finished execution.
                    if instruction_type != Ei {
                        self.work_queue.push_back(HandleINT);
                    }

                    return ClockEdges(operation_cycles * 2);
                }
                HandleNMI => {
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
                }
                HandleINT => {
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
                }
                HandleBUSREQ => {
                    // TODO: make busreq sync up with a system-level structure that provides
                    // the signal for the input line, then make HandleBUSACK mirror it onto busack.
                    // Technically BUSACK goes low only one cycle after BUSREQ is sampled,
                    // but currently busack is treated as an internal signal to simplify things.
                    // HandleBUSACK should be scheduled 1 t-cycle after HandleBUSREQ, but since
                    // this operation has no context on machine cycle timing, this scheduling
                    // task must be done elsewhere.
                    self.busack = self.busreq;
                }
                HandleBUSACK => {
                    if self.busack {
                        // BUSREQ samples inform the state BUSACK will take on the next cycle.
                        // Therefore, if BUSREQ is sampled low, but goes high after one cycle,
                        // when BUSACK is brought low for a DMA operation, it should be sampled
                        // as high immediately so BUSACK can be brought back high after a single
                        // "wait" cycle.
                        self.work_queue.push_front(HandleBUSREQ);
                        self.work_queue.push_front(Wait);
                        self.work_queue.push_front(HandleBUSACK);
                    }
                }
                Internal(_clock_edges) => {}
            }

            duration
        } else {
            ClockEdges(0)
        }
    }
}

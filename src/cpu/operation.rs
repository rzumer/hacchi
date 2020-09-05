use crate::cpu::Z80;
use crate::cpu::{ConditionExt, InstructionExt, InstructionRuntime};
use dez80::instruction::*;
use dez80::register::*;

pub(crate) const M1_CYCLE: &[Operation] = &[
    Operation::FetchOpcode,
    Operation::HandleWAIT,
    Operation::DecodeOpcode,
    Operation::Refresh,
];

/// A 3 T-cycle memory read part of instruction decoding.
pub(crate) const OPERAND_READ_CYCLE: &[Operation] = &[
    Operation::FetchOpcode,
    Operation::HandleWAIT,
    Operation::DecodeOpcode,
    Operation::Internal(ClockEdges(2)),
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
    FetchOpcode,
    HandleWAIT,
    Wait,
    DecodeOpcode,
    Refresh,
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
            /*FetchOpcode => ClockEdges(3),
            DecodeOpcode => ClockEdges(1),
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
                FetchOpcode => {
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
                            self.instruction = instruction;
                            self.work_queue.push_back(ExecuteInstruction)
                        }
                        Err(BitwiseOpcode) | Err(ExtendedOpcode) | Err(IndexedOpcode)
                        | Err(RootOpcode) => self.work_queue.extend(M1_CYCLE),
                        _ => self.work_queue.extend(OPERAND_READ_CYCLE),
                    }
                }
                Refresh => {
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
                    // TODO: BUSREQ is sampled on the RISING EDGE of the LAST T-STATE
                    // of EVERY MACHINE CYCLE, then during DMA operations, on the rising
                    // edge of EVERY CYCLE (until released)
                    if self.busreq {
                        // TODO: BUSACK handling should occur 1 t-cycle after BUSREQ sampling,
                        // before all interrupt handling.
                        self.busack = true;
                        self.work_queue.push_back(HandleBUSACK);
                    } else {
                        self.busack = false;
                        self.work_queue.push_back(HandleBUSACK);
                    }
                }
                HandleBUSACK => {
                    if self.busack {
                        // BUSREQ is sampled on rising clock edges and
                        // BUSACK reacts with a 1-cycle delay. Therefore,
                        // sample BUSREQ before consuming a wait cycle.
                        self.work_queue.push_front(HandleBUSREQ);
                        self.work_queue.push_front(Wait);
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

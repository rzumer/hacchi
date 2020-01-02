use super::instruction::*;
use super::register::*;
use super::storage::RegisterSet;

/// Represents the time taken by an instruction in arbitrary units.
pub enum InstructionRuntime {
    /// The instruction, with the same operands, will have the same
    /// run time regardless of the CPU state.
    Static(usize),
    /// The instruction, with the same operands, will vary in run
    /// time depending on the CPU state.
    Variable {
        /// The base (minimum) run time for the given instruction
        base: usize,
        /// A condition under which run time may increase
        condition: Condition,
        /// The extra run time added if `condition` is true at run time
        extra: usize,
    },
}

pub trait InstructionExt {
    fn length(&self) -> InstructionRuntime;
}

impl InstructionExt for Instruction {
    /// Returns the time taken by an instruction in clock cycles.
    fn length(&self) -> InstructionRuntime {
        use InstructionType::*;
        use Operand::*;
        use SingleRegisterType::*;

        // Every instruction lasts at least 4 cycles,
        // or 8 when prefixed.
        let base = if self.opcode.prefix.is_some() { 8 } else { 4 };

        // Add cycles to the base length based on
        // the instruction parameters, and return.
        // TODO: once all instructions are handled, move those with
        // no extra cycles to the `_` branch
        InstructionRuntime::Static(
            base + match self.r#type {
                Ld => match self.destination.unwrap() {
                    RegisterImplied(_) => match self.source.unwrap() {
                        RegisterImplied(_) => match self.opcode.prefix {
                            Some(OpcodePrefix::Extended) => 1,
                            _ => 0,
                        },
                        OctetImmediate(_) => 3,
                        MemoryDirect(_) => 9,
                        MemoryIndirect(_) => 3,
                        MemoryIndexed(_, _) => 15,
                        _ => unreachable!(),
                    },
                    RegisterPairImplied(_) => match self.source.unwrap() {
                        RegisterPairImplied(_) => 2,
                        DoubletImmediate(_) => 6,
                        MemoryDirect(_) => 12,
                        _ => unreachable!(),
                    },
                    MemoryDirect(_) => match self.source.unwrap() {
                        RegisterImplied(_) => 9,
                        RegisterPairImplied(_) => 12,
                        _ => unreachable!(),
                    },
                    MemoryIndirect(_) => match self.source.unwrap() {
                        RegisterImplied(_) => 3,
                        OctetImmediate(_) => 6,
                        _ => unreachable!(),
                    },
                    MemoryIndexed(_, _) => 11,
                    _ => unreachable!(),
                },
                Inc | Dec | Rl | Rla | Rr | Rra | Rlc | Rlca | Rrc | Rrca | Sla | Sll | Sra
                | Srl => match self.destination.unwrap_or(RegisterImplied(A)) {
                    RegisterImplied(_) => 0,
                    RegisterPairImplied(_) => 2,
                    MemoryIndirect(_) => 7,
                    MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => 15,
                    _ => unreachable!(),
                },
                Bit => match self.destination.unwrap() {
                    RegisterImpliedBit(_, _) => 0,
                    MemoryIndirectBit(_, _) => 4,
                    MemoryIndexedBit(_, _, _) => 12,
                    _ => unreachable!(),
                },
                Res | Set => match self.destination.unwrap() {
                    RegisterImpliedBit(_, _) => 0,
                    MemoryIndirectBit(_, _) => 7,
                    MemoryIndexedBit(_, _, _) | MemoryIndexedBitAndRegister(_, _, _, _) => 15,
                    _ => unreachable!(),
                },
                Add | Sub | Adc | Sbc => match self.destination.unwrap_or(RegisterImplied(A)) {
                    RegisterImplied(_) => match self.source.unwrap() {
                        RegisterImplied(_) => 0,
                        OctetImmediate(_) | MemoryIndirect(_) => 3,
                        MemoryIndexed(_, _) => 11,
                        _ => unreachable!(),
                    },
                    RegisterPairImplied(_) => 7,
                    _ => unreachable!(),
                },
                And | Or | Xor | Cp => match self.source.unwrap() {
                    RegisterImplied(_) => 0,
                    OctetImmediate(_) | MemoryIndirect(_) => 3,
                    MemoryIndexed(_, _) => 11,
                    _ => unreachable!(),
                },
                Ex => match self.destination.unwrap() {
                    RegisterPairImplied(_) => 0,
                    MemoryIndirect(_) => 15,
                    _ => unreachable!(),
                },
                Jp(_) => match self.source.unwrap() {
                    DoubletImmediate(_) => 6,
                    RegisterPairImplied(_) => 0,
                    _ => unreachable!(),
                },
                Jr(cond) => match cond {
                    Some(cond) => {
                        return InstructionRuntime::Variable {
                            base: base + 3,
                            condition: cond,
                            extra: 5,
                        }
                    }
                    None => 8,
                },
                Djnz => {
                    // Note: this is not ideal, but we set the extension
                    // condition to be that which must be true immediately
                    // prior to the execution of the instruction, because
                    // our implementation calculates cycles before deciding
                    // whether or not to do it. The actual condition for
                    // DJNZ to be extended is for B not to be non-zero
                    // after being decremented during the course of the
                    // instruction. Dividing instructions into smaller
                    // micro-operations would allow us to model this
                    // condition independently of when the number of
                    // cycles is calculated, so long as it happens after
                    // the first part of DJNZ (decrementing B) is completed,
                    // and before the following instruction is executed.
                    return InstructionRuntime::Variable {
                        base: base + 4,
                        condition: Condition::RegisterNotValue(B, 1),
                        extra: 5,
                    };
                }
                Call(cond) => match cond {
                    None => 13,
                    Some(cond) => {
                        return InstructionRuntime::Variable {
                            base: base + 6,
                            condition: cond,
                            extra: 7,
                        }
                    }
                },
                Ret(cond) => match cond {
                    None => 6,
                    Some(cond) => {
                        return InstructionRuntime::Variable {
                            base: base + 1,
                            condition: cond,
                            extra: 6,
                        }
                    }
                },
                In => match self.source.unwrap() {
                    PortDirect(_) => 7,
                    PortIndirect(_) => 4,
                    _ => unreachable!(),
                },
                Out => match self.destination.unwrap() {
                    PortDirect(_) => 7,
                    PortIndirect(_) => 4,
                    _ => unreachable!(),
                },
                Pop | Retn | Reti => 6,
                Push | Rst(_) => 7,
                Ini | Ind | Outi | Outd | Cpi | Cpd | Ldi | Ldd => 8,
                Inir | Indr | Otir | Otdr | Cpir | Cpdr | Ldir | Lddr => {
                    // Note: based on the ClrHome Z80 instruction table,
                    // interrupts can trigger during the execution of
                    // this instruction. Breaking down instructions into
                    // atomic units of operation would enable us to check
                    // for interrupts between those units without requiring
                    // any hacks to keep track of what should happen during
                    // the execution of an instruction before or after it.
                    return InstructionRuntime::Variable {
                        base: base + 8,
                        condition: Condition::RegisterNotValue(B, 1),
                        extra: 5,
                    };
                }
                Rld | Rrd => 10,
                Inva => 0,
                Nop | Daa | Scf | Ccf | Halt | Di | Ei | Im(_) | Neg | Cpl | Exx => 0,
            },
        )
    }
}

pub trait ConditionExt {
    fn evaluate(self, registers: &RegisterSet) -> bool;
}

impl ConditionExt for Condition {
    fn evaluate(self, registers: &RegisterSet) -> bool {
        match self {
            Condition::FlagSet(f) => registers.flag(f),
            Condition::FlagNotSet(f) => !registers.flag(f),
            Condition::RegisterValue(r, v) => registers[r] == v,
            Condition::RegisterNotValue(r, v) => registers[r] != v,
            Condition::RegisterPairValue(r, v) => registers[r].full() == v,
            Condition::RegisterPairNotValue(r, v) => registers[r].full() != v,
        }
    }
}

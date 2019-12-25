use super::instruction::*;
use super::register::*;
use super::storage::RegisterSet;

pub trait InstructionExt {
    fn length(&self) -> usize;
}

impl InstructionExt for Instruction {
    /// Returns the time taken by an instruction in clock cycles.
    fn length(&self) -> usize {
        use InstructionType::*;
        use Operand::*;
        use SingleRegisterType::*;

        // Every instruction lasts at least 4 cycles,
        // or 8 when prefixed.
        let base = if self.opcode.prefix.is_some() { 8 } else { 4 };

        // Add cycles to the base length based on
        // the instruction parameters, and return.
        base + match self.r#type {
            Nop => 0,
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
                MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => 11,
                _ => unreachable!(),
            },
            Inc | Dec => match self.destination.unwrap() {
                RegisterImplied(_) => 0,
                RegisterPairImplied(_) => 2,
                MemoryIndirect(_) => 7,
                MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => 15,
                _ => unreachable!(),
            },
            Rlca | Rrca => 0,
            Rlc | Rrc => match self.destination.unwrap() {
                RegisterImplied(_) => 4,
                MemoryIndirect(_) => 11,
                MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => 15,
                _ => unreachable!(),
            },
            Add | Sub => match self.destination.unwrap_or(RegisterImplied(A)) {
                RegisterImplied(_) => match self.source.unwrap() {
                    RegisterImplied(_) => 0,
                    OctetImmediate(_) | MemoryIndirect(_) => 3,
                    MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => 11,
                    _ => unreachable!(),
                },
                RegisterPairImplied(_) => 7,
                _ => unreachable!(),
            },
            _ => unimplemented!(),
        }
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

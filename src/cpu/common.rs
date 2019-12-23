use super::instruction::*;
use super::register::*;
use super::storage::RegisterSet;

pub trait InstructionExt {
    fn length(&self) -> usize;
}

impl InstructionExt for Instruction {
    fn length(&self) -> usize {
        use InstructionType::*;
        use Operand::*;
        use RegisterPairType::*;
        use SingleRegisterType::*;

        match self.r#type {
            Add | Sub => match self.destination.unwrap_or(RegisterImplied(A)) {
                RegisterImplied(_) => match self.source.unwrap() {
                    RegisterImplied(_) => {
                        if self.opcode.prefix.is_some() {
                            8
                        } else {
                            4
                        }
                    }
                    OctetImmediate(_) => 7,
                    MemoryIndirect(_) => 7,
                    MemoryIndexed(_, _) => 19,
                    _ => unreachable!(),
                },
                RegisterPairImplied(reg) => match reg {
                    HL => 11,
                    IX | IY => 15,
                    _ => unreachable!(),
                },
                _ => unreachable!(),
            },
            Nop => 4,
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
            Condition::RegisterZero(r) => registers[r] == 0,
            Condition::RegisterPairZero(r) => registers[r].full() == 0,
        }
    }
}

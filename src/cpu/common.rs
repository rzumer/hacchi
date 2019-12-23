use super::instruction::Condition;
use super::storage::RegisterSet;

pub trait OperandExt {
    fn size(self) -> u8;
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

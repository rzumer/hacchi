use super::instruction::Condition;
use super::storage::RegisterSet;

pub trait ConditionExt {
    fn evaluate(self, registers: &RegisterSet) -> bool;
}

impl ConditionExt for Condition {
    fn evaluate(self, registers: &RegisterSet) -> bool {
        match self {
            Condition::FlagSet(f) => registers.read_flag(f),
            Condition::FlagNotSet(f) => !registers.read_flag(f),
            Condition::RegisterZero(r) => registers.read(r) == 0,
            Condition::RegisterPairZero(r) => registers.read_pair(r) == 0,
        }
    }
}

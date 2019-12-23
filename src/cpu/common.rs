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

        let prefixed = self.opcode.prefix.is_some();

        match self.r#type {
            Nop => 4,
            Ld => match self.destination.unwrap() {
                RegisterImplied(_) => match self.source.unwrap() {
                    RegisterImplied(_) => match self.opcode.prefix {
                        Some(OpcodePrefix::Extended) => 9,
                        Some(_) => 8,
                        None => 4,
                    },
                    OctetImmediate(_) => {
                        if prefixed {
                            11
                        } else {
                            7
                        }
                    }
                    DoubletImmediate(_) => 13,
                    MemoryIndirect(_) => 7,
                    MemoryIndexed(_, _) => 19,
                    _ => unreachable!(),
                },
                RegisterPairImplied(_) => match self.source.unwrap() {
                    RegisterPairImplied(_) => {
                        if prefixed {
                            10
                        } else {
                            6
                        }
                    }
                    DoubletImmediate(_) => {
                        if prefixed {
                            14
                        } else {
                            10
                        }
                    }
                    MemoryDirect(_) => {
                        if prefixed {
                            20
                        } else {
                            16
                        }
                    }
                    _ => unreachable!(),
                },
                MemoryDirect(_) => match self.source.unwrap() {
                    RegisterImplied(_) => 13,
                    RegisterPairImplied(_) => {
                        if prefixed {
                            20
                        } else {
                            16
                        }
                    }
                    _ => unreachable!(),
                },
                MemoryIndirect(_) => match self.source.unwrap() {
                    RegisterImplied(_) => 7,
                    OctetImmediate(_) => 10,
                    _ => unreachable!(),
                },
                MemoryIndexed(_, _) => 19,
                _ => unreachable!(),
            },
            Inc | Dec => match self.destination.unwrap() {
                RegisterImplied(_) => {
                    if prefixed {
                        8
                    } else {
                        4
                    }
                }
                RegisterPairImplied(_) => {
                    if prefixed {
                        10
                    } else {
                        6
                    }
                }
                MemoryIndirect(_) => 11,
                MemoryIndexed(_, _) => 23,
                _ => unreachable!(),
            },
            Add | Sub => match self.destination.unwrap_or(RegisterImplied(A)) {
                RegisterImplied(_) => match self.source.unwrap() {
                    RegisterImplied(_) => {
                        if prefixed {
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

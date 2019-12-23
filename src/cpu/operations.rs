//! Implements basic operations of a Z80 CPU.

use std::num::Wrapping;
use super::instruction::Operand;
use super::register::RegisterPairType;
use super::*;

impl CPU {
    fn memory_at(&self, _address: u16) -> &[u8] {
        unimplemented!();
    }

    fn memory_at_mut(&mut self, _address: u16) -> &mut [u8] {
        unimplemented!();
    }

    fn read_port(&self, _address: u8) -> u8 {
        unimplemented!();
    }

    fn write_port(&mut self, _address: u8, _value: u8) {
        unimplemented!();
    }

    fn read_operand(&self, operand: Operand) -> u16 {
        use Operand::*;

        match operand {
            OctetImmediate(val) => val as u16,
            DoubletImmediate(val) => val,
            RegisterImplied(reg) => self.registers[reg] as u16,
            RegisterPairImplied(reg) => self.registers[reg].full(),
            RegisterBitImplied(reg, bit) => ((self.registers[reg] >> bit) & 1) as u16,
            MemoryDirect(val) => {
                let memory = self.memory_at(val);
                u16::from_le_bytes([memory[0], memory[1]])
            }
            MemoryRelative(val) => {
                let memory = self.memory_at(
                    (self.registers[RegisterPairType::SP].full() as i32 + val as i32) as u16,
                );
                u16::from_le_bytes([memory[0], memory[1]])
            }
            MemoryIndirect(reg) => {
                let memory = self.memory_at(self.registers[reg].full());
                u16::from_le_bytes([memory[0], memory[1]])
            }
            MemoryIndexed(reg, idx) | MemoryIndexedAndRegister(reg, idx, _) => {
                let memory =
                    self.memory_at((self.registers[reg].full() as i32 + idx as i32) as u16);
                u16::from_le_bytes([memory[0], memory[1]])
            }
            MemoryIndirectBit(reg, bit) => {
                let memory = self.memory_at(self.registers[reg].full());
                (u16::from_le_bytes([memory[0], memory[1]]) >> bit) & 1
            }
            MemoryIndexedBit(reg, idx, bit) | MemoryIndexedBitAndRegister(reg, idx, bit, _) => {
                let memory =
                    self.memory_at((self.registers[reg].full() as i32 + idx as i32) as u16);
                (u16::from_le_bytes([memory[0], memory[1]]) >> bit) & 1
            }
            PortDirect(val) => self.read_port(val) as u16,
            PortIndirect(reg) => self.read_port(self.registers[reg]) as u16,
        }
    }

    fn write_operand(&mut self, operand: Operand, value: u16) {
        use Operand::*;

        match operand {
            OctetImmediate(_) | DoubletImmediate(_) => {}
            RegisterImplied(reg) => self.registers[reg] = value as u8,
            RegisterPairImplied(reg) => self.registers[reg].set_full(value),
            RegisterBitImplied(reg, bit) => {
                let mask = ((value as u8) & 1) << bit;
                if value & 1 == 1 {
                    self.registers[reg] |= mask
                } else {
                    self.registers[reg] &= !mask
                }
            }
            MemoryDirect(val) => {
                let memory = self.memory_at_mut(val);
                memory[0] = value as u8;
                memory[1] = (value >> 8) as u8;
            }
            MemoryRelative(val) => {
                let memory = self.memory_at_mut(
                    (self.registers[RegisterPairType::SP].full() as i32 + val as i32) as u16,
                );
                memory[0] = value as u8;
                memory[1] = (value >> 8) as u8;
            }
            MemoryIndirect(reg) => {
                let memory = self.memory_at_mut(self.registers[reg].full());
                memory[0] = value as u8;
                memory[1] = (value >> 8) as u8; // TODO likely incorrect for indirect access through HL
            }
            MemoryIndexed(reg, idx) => {
                let memory =
                    self.memory_at_mut((self.registers[reg].full() as i32 + idx as i32) as u16);
                memory[0] = value as u8;
                memory[1] = (value >> 8) as u8;
            }
            MemoryIndexedAndRegister(reg_in, idx, reg_out) => {
                self.write_operand(MemoryIndexed(reg_in, idx), value);
                self.write_operand(RegisterImplied(reg_out), value);
            }
            MemoryIndirectBit(reg, bit) => {
                let mask = ((value as u8) & 1) << bit;
                let memory = self.memory_at_mut(self.registers[reg].full());
                if value & 1 == 1 {
                    memory[0] |= mask
                } else {
                    memory[0] &= !mask
                }
            }
            MemoryIndexedBit(reg, idx, bit) => {
                let mask = ((value as u8) & 1) << bit;
                let memory =
                    self.memory_at_mut((self.registers[reg].full() as i32 + idx as i32) as u16);
                if value & 1 == 1 {
                    memory[0] |= mask
                } else {
                    memory[0] &= !mask
                }
            }
            MemoryIndexedBitAndRegister(reg_in, idx, bit, reg_out) => {
                self.write_operand(MemoryIndexedBit(reg_in, idx, bit), value);
                self.write_operand(RegisterImplied(reg_out), value);
            }
            PortDirect(val) => self.write_port(val, value as u8),
            PortIndirect(reg) => self.write_port(self.registers[reg], value as u8),
        }
    }

    pub fn add(&mut self, source: Operand, destination: Operand, prefixed: bool) -> usize {
        let current_value = self.read_operand(destination);
        self.write_operand(destination, (Wrapping(current_value) + Wrapping(self.read_operand(source))).0);

        match destination {
            Operand::RegisterImplied(_) => match source {
                Operand::RegisterImplied(_) => {
                    if prefixed {
                        8
                    } else {
                        4
                    }
                }
                Operand::OctetImmediate(_) => 7,
                Operand::MemoryIndirect(_) => 7,
                Operand::MemoryIndexed(_, _) => 19,
                _ => unreachable!(),
            },
            Operand::RegisterPairImplied(reg) => match reg {
                RegisterPairType::HL => 11,
                RegisterPairType::IX | RegisterPairType::IY => 15,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        }
    }

    pub fn sub(&mut self, source: Operand, prefixed: bool) -> usize {
        let current_value = self.read_operand(Operand::RegisterImplied(SingleRegisterType::A));
        self.write_operand(
            Operand::RegisterImplied(SingleRegisterType::A),
            (Wrapping(current_value) - Wrapping(self.read_operand(source))).0,
        );

        match source {
            Operand::RegisterImplied(_) => {
                if prefixed {
                    8
                } else {
                    4
                }
            }
            Operand::MemoryIndirect(_) => 7,
            Operand::OctetImmediate(_) => 7,
            Operand::MemoryIndexed(_, _) => 19,
            _ => unreachable!(),
        }
    }

    pub fn nop(&self) -> usize {
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::SingleRegisterType::*;

    #[test]
    fn add_register_to_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        let add = Instruction::from_bytes(&mut <&[u8]>::from(&[0x80]))[0]; // ADD A, B
        cpu.work_queue.push_back(add);
        cpu.run(4);

        assert_eq!(0x11, cpu.registers[A]);
    }

    #[test]
    fn add_register_to_register_wrapping() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0xFE;
        cpu.registers[B] = 0x10;

        let add = Instruction::from_bytes(&mut <&[u8]>::from(&[0x80]))[0]; // ADD A, B
        cpu.work_queue.push_back(add);
        cpu.run(4);

        assert_eq!(0x10 - (0xFF - 0xFE + 1), cpu.registers[A]);
    }

    #[test]
    fn sub_register_from_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x10;
        cpu.registers[B] = 0x01;

        let sub = Instruction::from_bytes(&mut <&[u8]>::from(&[0x90]))[0]; // SUB B
        cpu.work_queue.push_back(sub);
        cpu.run(4);

        assert_eq!(0x0F, cpu.registers[A]);
    }

    #[test]
    fn sub_register_from_register_wrapping() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        let sub = Instruction::from_bytes(&mut <&[u8]>::from(&[0x90]))[0]; // SUB B
        cpu.work_queue.push_back(sub);
        cpu.run(4);

        assert_eq!(0xFF - 0x10 + 0x01 + 1, cpu.registers[A]);
    }
}

//! Implements basic operations of a Z80 CPU.

use super::instruction::Operand;
use super::register::RegisterPairType;
use super::*;
use std::num::Wrapping;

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

    // Operation implementations
    // TODO: flags

    pub fn nop(&self) {}

    pub fn ld(&mut self, source: Operand, destination: Operand) {
        self.write_operand(destination, self.read_operand(source));
    }

    pub fn inc(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination);
        self.write_operand(destination, (Wrapping(current_value) + Wrapping(1)).0);
    }

    pub fn dec(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination);
        self.write_operand(destination, (Wrapping(current_value) - Wrapping(1)).0);
    }

    pub fn rlc(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = (current_value << 1 | current_value >> 7) as u16;
        self.write_operand(destination, new_value);
        self.registers.set_flag(Flag::CARRY, new_value & 1 != 0);
    }

    pub fn rrc(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = (current_value >> 1 | (current_value & 1) << 7) as u16;
        self.write_operand(destination, new_value);
        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
    }

    // TODO

    pub fn add(&mut self, source: Operand, destination: Operand) {
        let current_value = self.read_operand(destination);
        self.write_operand(
            destination,
            (Wrapping(current_value) + Wrapping(self.read_operand(source))).0,
        );
    }

    pub fn sub(&mut self, source: Operand) {
        let current_value = self.read_operand(Operand::RegisterImplied(SingleRegisterType::A));
        self.write_operand(
            Operand::RegisterImplied(SingleRegisterType::A),
            (Wrapping(current_value) - Wrapping(self.read_operand(source))).0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::SingleRegisterType::*;

    #[test]
    fn ld_register_to_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        let ld = Instruction::from_bytes(&mut <&[u8]>::from(&[0x78]))[0]; // LD A, B
        cpu.ld(ld.source.unwrap(), ld.destination.unwrap());

        assert_eq!(0x10, cpu.registers[A]);
    }

    #[test]
    fn inc_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;

        let inc = Instruction::from_bytes(&mut <&[u8]>::from(&[0x3C]))[0]; // INC A
        cpu.inc(inc.destination.unwrap());

        assert_eq!(0x02, cpu.registers[A]);
    }

    #[test]
    fn dec_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;

        let dec = Instruction::from_bytes(&mut <&[u8]>::from(&[0x3D]))[0]; // DEC A
        cpu.dec(dec.destination.unwrap());

        assert_eq!(0x00, cpu.registers[A]);
    }

    #[test]
    fn rlc_register_without_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b01000001;

        let rlc = Instruction::from_bytes(&mut <&[u8]>::from(&[0xCB, 0x07]))[0]; // RLC A
        cpu.rlc(rlc.destination.unwrap());

        assert_eq!(0b10000010, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rlc_register_with_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000001;

        let rlca = Instruction::from_bytes(&mut <&[u8]>::from(&[0xCB, 0x07]))[0]; // RLC A
        cpu.rlc(rlca.destination.unwrap());

        assert_eq!(0b00000011, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrc_register_without_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000010;

        let rrc = Instruction::from_bytes(&mut <&[u8]>::from(&[0xCB, 0x0F]))[0]; // RRC A
        cpu.rrc(rrc.destination.unwrap());

        assert_eq!(0b01000001, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrc_register_with_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000001;

        let rrc = Instruction::from_bytes(&mut <&[u8]>::from(&[0xCB, 0x0F]))[0]; // RRC A
        cpu.rrc(rrc.destination.unwrap());

        assert_eq!(0b11000000, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn add_register_to_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        let add = Instruction::from_bytes(&mut <&[u8]>::from(&[0x80]))[0]; // ADD A, B
        cpu.add(add.source.unwrap(), add.destination.unwrap());

        assert_eq!(0x11, cpu.registers[A]);
    }

    #[test]
    fn add_register_to_register_wrapping() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0xFE;
        cpu.registers[B] = 0x10;

        let add = Instruction::from_bytes(&mut <&[u8]>::from(&[0x80]))[0]; // ADD A, B
        cpu.add(add.source.unwrap(), add.destination.unwrap());

        assert_eq!(0x10 - (0xFF - 0xFE + 1), cpu.registers[A]);
    }

    #[test]
    fn sub_register_from_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x10;
        cpu.registers[B] = 0x01;

        let sub = Instruction::from_bytes(&mut <&[u8]>::from(&[0x90]))[0]; // SUB B
        cpu.sub(sub.source.unwrap());

        assert_eq!(0x0F, cpu.registers[A]);
    }

    #[test]
    fn sub_register_from_register_wrapping() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        let sub = Instruction::from_bytes(&mut <&[u8]>::from(&[0x90]))[0]; // SUB B
        cpu.sub(sub.source.unwrap());

        assert_eq!(0xFF - 0x10 + 0x01 + 1, cpu.registers[A]);
    }
}

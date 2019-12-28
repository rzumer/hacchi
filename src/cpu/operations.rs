//! Implements basic operations of a Z80 CPU.

use super::register::{RegisterPairType::*, SingleRegisterType::*};
use super::*;
use dez80::instruction::{Condition, Operand::*};

impl CPU {
    fn set_sign_flag(&mut self, value: u16) {
        self.registers.set_flag(Flag::SIGN, value >> 7 != 0);
    }

    fn set_zero_flag(&mut self, value: u16) {
        self.registers.set_flag(Flag::ZERO, value == 0);
    }

    fn set_parity_flag(&mut self, value: u16) {
        self.registers.set_flag(Flag::PARITY, value.count_ones() % 2 == 0);
    }

    fn set_bit_flags(&mut self, value: u16) {
        self.registers.set_flag(Flag::BIT5, value >> 5 & 1 != 0);
        self.registers.set_flag(Flag::BIT3, value >> 3 & 1 != 0);
    }

    fn read_operand(&self, operand: Operand) -> u16 {
        match operand {
            OctetImmediate(val) => val as u16,
            DoubletImmediate(val) => val,
            RegisterImplied(reg) => self.registers[reg] as u16,
            RegisterPairImplied(reg) => self.registers[reg].full(),
            RegisterBitImplied(reg, bit) => (self.registers[reg] & (1 << bit)) as u16,
            MemoryDirect(val) => {
                let memory = self.memory_at(val);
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
                u16::from_le_bytes([memory[0], memory[1]]) & (1 << bit)
            }
            MemoryIndexedBit(reg, idx, bit) | MemoryIndexedBitAndRegister(reg, idx, bit, _) => {
                let memory =
                    self.memory_at((self.registers[reg].full() as i32 + idx as i32) as u16);
                u16::from_le_bytes([memory[0], memory[1]]) & (1 << bit)
            }
            ProgramCounterRelative(val) => self.registers[PC].full().wrapping_add(val as u16),
            PortDirect(val) => self.read_port(val) as u16,
            PortIndirect(reg) => self.read_port(self.registers[reg]) as u16,
        }
    }

    fn write_operand(&mut self, operand: Operand, value: u16) {
        match operand {
            OctetImmediate(_) | DoubletImmediate(_) | ProgramCounterRelative(_) => {}
            RegisterImplied(reg) => self.registers[reg] = value as u8,
            RegisterPairImplied(reg) => self.registers[reg].set_full(value),
            RegisterBitImplied(reg, bit) => {
                if value != 0 {
                    self.registers[reg] |= 1 << bit
                } else {
                    self.registers[reg] &= !(1 << bit)
                }
            }
            MemoryDirect(val) => {
                let memory = self.memory_at_mut(val);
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
                let memory = self.memory_at_mut(self.registers[reg].full());
                if value != 0 {
                    memory[0] |= 1 << bit
                } else {
                    memory[0] &= !(1 << bit)
                }
            }
            MemoryIndexedBit(reg, idx, bit) => {
                let memory =
                    self.memory_at_mut((self.registers[reg].full() as i32 + idx as i32) as u16);
                if value != 0 {
                    memory[0] |= 1 << bit
                } else {
                    memory[0] &= !(1 << bit)
                }
            }
            MemoryIndexedBitAndRegister(reg_in, idx, bit, reg_out) => {
                self.write_operand(MemoryIndexedBit(reg_in, idx, bit), value);
                let new_value = self.read_operand(MemoryIndexed(reg_in, idx));
                self.write_operand(RegisterImplied(reg_out), new_value);
            }
            PortDirect(val) => self.write_port(val, value as u8),
            PortIndirect(reg) => self.write_port(self.registers[reg], value as u8),
        }
    }

    // Operation implementations
    // Based largely on MAME
    // TODO: more complete tests, WZ, flags, interrupts, program counter adjustments, etc.
    // TODO: consider merging some functions and using logical names instead of mnemonics
    // TODO: make 16- to 8-bit truncations endian-independent?

    pub fn nop(&self) {}

    pub fn ld(&mut self, source: Operand, destination: Operand) {
        let new_value = self.read_operand(source);
        self.write_operand(destination, new_value);

        // TODO: handle the "LD A, [I|R] quirk" described in MAME for NMOS Z80"
        match source {
            RegisterImplied(I) | RegisterImplied(R) => {
                self.registers.set_flag(Flag::SUBTRACT, false);
                self.registers.set_flag(Flag::HALF_CARRY, false);
                self.registers.set_flag(Flag::PV, self.iff2);
                self.set_zero_flag(new_value);
                self.set_sign_flag(new_value);
            }
            _ => {}
        }
    }

    pub fn inc(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination);
        let mut new_value = current_value.wrapping_add(1);

        match destination {
            RegisterPairImplied(_) => {
                self.write_operand(destination, new_value);
                return;
            }
            RegisterImplied(_) => {
                new_value = (current_value as u8).wrapping_add(1) as u16;
            }
            _ => {}
        }

        self.write_operand(destination, new_value);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers
            .set_flag(Flag::OVERFLOW, current_value >> 7 != new_value >> 7);
        self.registers.set_flag(
            Flag::HALF_CARRY,
            ((current_value & 0x0F) + (new_value & 0x0F)) & (Flag::HALF_CARRY as u16) != 0,
        );
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn dec(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination);
        let mut new_value = current_value.wrapping_sub(1);

        match destination {
            RegisterPairImplied(_) => {
                self.write_operand(destination, new_value);
                return;
            }
            RegisterImplied(_) => {
                new_value = (current_value as u8).wrapping_sub(1) as u16;
            }
            _ => {}
        }

        self.write_operand(destination, new_value);

        self.registers
            .set_flag(Flag::OVERFLOW, current_value >> 7 != new_value >> 7);
        self.registers.set_flag(
            Flag::HALF_CARRY,
            ((current_value & 0x0F) + (new_value & 0x0F)) & (Flag::HALF_CARRY as u16) != 0,
        );
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn rl(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let current_carry = self.registers.flag(Flag::CARRY);
        let new_value = (current_value << 1 | current_carry as u8) as u16;
        self.write_operand(destination, new_value);

        self.registers
            .set_flag(Flag::CARRY, (current_value >> 7) != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        if destination != RegisterImplied(A) {
            self.set_sign_flag(new_value);
            self.set_zero_flag(new_value);
            self.set_parity_flag(new_value);
        }

        self.set_bit_flags(new_value);
    }

    pub fn rlc(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = (current_value << 1 | current_value >> 7) as u16;
        self.write_operand(destination, new_value);

        self.registers.set_flag(Flag::CARRY, new_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        if destination != RegisterImplied(A) {
            self.set_sign_flag(new_value);
            self.set_zero_flag(new_value);
            self.set_parity_flag(new_value);
        }

        self.set_bit_flags(new_value);
    }

    pub fn rr(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let current_carry = self.registers.flag(Flag::CARRY);
        let new_value = (current_value >> 1 | ((current_carry as u8) << 7)) as u16;
        self.write_operand(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        if destination != RegisterImplied(A) {
            self.set_sign_flag(new_value);
            self.set_zero_flag(new_value);
            self.set_parity_flag(new_value);
        }

        self.set_bit_flags(new_value);
    }

    pub fn rrc(&mut self, destination: Operand) {
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = (current_value >> 1 | (current_value & 1) << 7) as u16;
        self.write_operand(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        if destination != RegisterImplied(A) {
            self.set_sign_flag(new_value);
            self.set_zero_flag(new_value);
            self.set_parity_flag(new_value);
        }

        self.set_bit_flags(new_value);
    }

    pub fn sla(&mut self, destination: Operand) {
        // SLA: bit 0 is left at 0 after shifting
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = (current_value << 1) as u16;
        self.write_operand(destination, new_value);

        self.registers
            .set_flag(Flag::CARRY, (current_value >> 7) != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn sll(&mut self, destination: Operand) {
        // SLL: bit 0 is set to 1 after shifting
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = (current_value << 1) as u16 | 1;
        self.write_operand(destination, new_value);

        self.registers
            .set_flag(Flag::CARRY, (current_value >> 7) != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn sra(&mut self, destination: Operand) {
        // SRA: bit 7 is set to its previous value after shifting
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = ((current_value >> 1) | current_value & 0b1000_0000) as u16;
        self.write_operand(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn srl(&mut self, destination: Operand) {
        // SRL: bit 7 is left at 0 after shifting
        let current_value = self.read_operand(destination) as u8; // always 8-bit
        let new_value = (current_value >> 1) as u16;
        self.write_operand(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn ex(&mut self, source: Operand, destination: Operand) {
        let values = (self.read_operand(source), self.read_operand(destination));

        if destination == MemoryIndirect(SP) {
            self.registers[WZ].set_full(values.1)
        }

        self.write_operand(destination, values.0);
        self.write_operand(source, values.1);
    }

    pub fn exx(&mut self) {
        self.ex(RegisterPairImplied(BC_), RegisterPairImplied(BC));
        self.ex(RegisterPairImplied(DE_), RegisterPairImplied(DE));
        self.ex(RegisterPairImplied(HL_), RegisterPairImplied(HL));
    }

    pub fn add(&mut self, source: Operand, destination: Operand) {
        let current_value = self.read_operand(destination);
        let new_value;

        match destination {
            RegisterImplied(_) => {
                new_value =
                    (current_value as u8).wrapping_add(self.read_operand(source) as u8) as u16;
                self.write_operand(destination, new_value);
                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((current_value & 0x0F) + (new_value & 0x0F)) & (Flag::HALF_CARRY as u16) != 0,
                );
                self.registers
                    .set_flag(Flag::OVERFLOW, current_value >> 7 != new_value >> 7);
                self.set_zero_flag(new_value & 0xFF);
                self.set_sign_flag(new_value);
                self.set_bit_flags(new_value);
            }
            _ => {
                new_value = current_value.wrapping_add(self.read_operand(source));
                self.write_operand(destination, new_value);
                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((current_value & 0x0F00) + (new_value & 0x0F00))
                        & ((Flag::HALF_CARRY as u16) << 8)
                        != 0,
                );
                self.set_bit_flags(new_value >> 8);
            }
        }

        self.registers
            .set_flag(Flag::CARRY, new_value < current_value);
        self.registers.set_flag(Flag::SUBTRACT, false);
    }

    pub fn adc(&mut self, source: Operand, destination: Operand) {
        let current_value = self.read_operand(destination);
        let new_value;

        match destination {
            RegisterImplied(_) => {
                new_value = (current_value as u8)
                    .wrapping_add(self.read_operand(source) as u8)
                    .wrapping_add(self.registers.flag(Flag::CARRY) as u8)
                    as u16;
                self.write_operand(destination, new_value);

                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((current_value & 0x0F) + (new_value & 0x0F)) & (Flag::HALF_CARRY as u16) != 0,
                );
                self.registers
                    .set_flag(Flag::OVERFLOW, current_value >> 7 != new_value >> 7);
                self.set_sign_flag(new_value);
                self.set_bit_flags(new_value);
            }
            _ => {
                new_value = current_value
                    .wrapping_add(self.read_operand(source))
                    .wrapping_add(self.registers.flag(Flag::CARRY) as u16);
                self.write_operand(destination, new_value);

                self.registers[WZ].set_full(current_value.wrapping_add(1));

                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((current_value & 0x0F00) + (new_value & 0x0F00))
                        & ((Flag::HALF_CARRY as u16) << 8)
                        != 0,
                );
                self.registers.set_flag(
                    Flag::OVERFLOW,
                    current_value >> (7 + 8) != new_value >> (7 + 8),
                );
                self.set_sign_flag(new_value >> 8);
                self.set_bit_flags(new_value >> 8);
            }
        }

        self.registers
            .set_flag(Flag::CARRY, new_value < current_value);
        self.set_zero_flag(new_value);
        self.registers.set_flag(Flag::SUBTRACT, false);
    }

    pub fn sub(&mut self, source: Operand) {
        // 8 bits only
        let current_value = self.read_operand(RegisterImplied(A));
        let new_value = (current_value as u8).wrapping_sub(self.read_operand(source) as u8) as u16;
        self.write_operand(RegisterImplied(A), new_value);

        self.registers.set_flag(
            Flag::HALF_CARRY,
            ((current_value & 0x0F) + (new_value & 0x0F)) & (Flag::HALF_CARRY as u16) != 0,
        );
        self.registers
            .set_flag(Flag::OVERFLOW, current_value >> 7 != new_value >> 7);
        self.set_zero_flag(new_value);
        self.set_sign_flag(new_value);
        self.registers
            .set_flag(Flag::CARRY, new_value < current_value);
        self.registers.set_flag(Flag::SUBTRACT, true);
        self.set_bit_flags(new_value);
    }

    pub fn sbc(&mut self, source: Operand, destination: Operand) {
        let current_value = self.read_operand(destination);
        let new_value;

        match destination {
            RegisterImplied(_) => {
                new_value = (current_value as u8)
                    .wrapping_sub(self.read_operand(source) as u8)
                    .wrapping_sub(self.registers.flag(Flag::CARRY) as u8)
                    as u16;
                self.write_operand(destination, new_value);
                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((current_value & 0x0F00) + (new_value & 0x0F00))
                        & ((Flag::HALF_CARRY as u16) << 8)
                        != 0,
                );
                self.registers
                    .set_flag(Flag::OVERFLOW, current_value >> 7 != new_value >> 7);
                self.set_zero_flag(new_value & 0xFF);
                self.set_sign_flag(new_value);
                self.set_bit_flags(new_value);
            }
            _ => {
                new_value = current_value
                    .wrapping_sub(self.read_operand(source))
                    .wrapping_sub(self.registers.flag(Flag::CARRY) as u16);
                self.write_operand(destination, new_value);
                self.registers[WZ].set_full(current_value.wrapping_add(1));

                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((current_value & 0x0F) + (new_value & 0x0F)) & (Flag::HALF_CARRY as u16) != 0,
                );
                self.registers.set_flag(
                    Flag::OVERFLOW,
                    current_value >> (7 + 8) != new_value >> (7 + 8),
                );
                self.set_zero_flag(new_value >> 8);
                self.set_sign_flag(new_value >> 8);
                self.set_bit_flags(new_value >> 8);
            }
        };

        self.registers
            .set_flag(Flag::CARRY, new_value < current_value);
        self.registers.set_flag(Flag::SUBTRACT, true);
    }

    pub fn and(&mut self, source: Operand) {
        let values = (
            self.read_operand(source) as u8,
            self.read_operand(RegisterImplied(A)) as u8,
        ); // 8-bit only
        let new_value = (values.0 & values.1) as u16;
        self.write_operand(RegisterImplied(A), new_value);

        self.registers.set_flag(Flag::CARRY, false);
        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn or(&mut self, source: Operand) {
        let values = (
            self.read_operand(source) as u8,
            self.read_operand(RegisterImplied(A)) as u8,
        ); // 8-bit only
        let new_value = (values.0 | values.1) as u16;
        self.write_operand(RegisterImplied(A), new_value);

        self.registers.set_flag(Flag::CARRY, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn xor(&mut self, source: Operand) {
        let values = (
            self.read_operand(source) as u8,
            self.read_operand(RegisterImplied(A)) as u8,
        ); // 8-bit only
        let new_value = (values.0 ^ values.1) as u16;
        self.write_operand(RegisterImplied(A), new_value);

        self.registers.set_flag(Flag::CARRY, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn cp(&mut self, source: Operand) {
        let values = (
            self.read_operand(source) as u8,
            self.read_operand(RegisterImplied(A)) as u8,
        ); // 8-bit only

        let result = values.1.wrapping_sub(values.0);
        self.registers.set_flag(Flag::CARRY, result < values.1);
        self.registers.set_flag(
            Flag::HALF_CARRY,
            values.1 ^ result & (Flag::HALF_CARRY as u8) != 0,
        );
        self.registers
            .set_flag(Flag::OVERFLOW, values.1 >> 7 != result >> 7);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(result as u16);
        self.set_zero_flag(result as u16);
        self.set_bit_flags(values.0 as u16);
    }

    pub fn cpl(&mut self) {
        let current_value = self.read_operand(RegisterImplied(A));
        let new_value = current_value ^ 0xFF;
        self.write_operand(RegisterImplied(A), new_value);

        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.registers.set_flag(Flag::SUBTRACT, true);
        self.set_bit_flags(new_value);
    }

    pub fn jp(&mut self, source: Operand, condition: Option<Condition>) {
        let value = self.read_operand(source);
        self.registers[WZ].set_full(value);

        if let Some(condition) = condition {
            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        self.write_operand(RegisterPairImplied(PC), value);
    }

    pub fn djnz(&mut self, source: Operand) {
        // B is decremented without affecting flags.
        let b_operand = RegisterImplied(B);
        let b_value = self.read_operand(b_operand);
        self.write_operand(b_operand, b_value.wrapping_sub(1));

        if self.registers[B] != 0 {
            self.jp(source, None);
        }
    }

    pub fn daa(&mut self) {
        let a_operand = RegisterImplied(A);
        let current_value = self.read_operand(a_operand);
        let mut new_value = current_value;

        let subtract = self.registers.flag(Flag::SUBTRACT);

        if current_value & 0x0F > 0x09 || self.registers.flag(Flag::HALF_CARRY) {
            new_value = if subtract {
                new_value.wrapping_sub(0x06)
            } else {
                new_value.wrapping_add(0x06)
            };
        }

        if current_value > 0x99 || self.registers.flag(Flag::CARRY) {
            new_value = if subtract {
                new_value.wrapping_sub(0x60)
            } else {
                new_value.wrapping_add(0x60)
            };
            self.registers.set_flag(Flag::CARRY, true);
        }

        self.registers.set_flag(
            Flag::HALF_CARRY,
            current_value ^ new_value & (Flag::HALF_CARRY as u16) != 0,
        );

        if current_value != new_value {
            self.write_operand(a_operand, new_value);
        }

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn scf(&mut self) {
        self.registers.set_flag(Flag::CARRY, true);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        // According to MAME, registers A and F are ORed to compute
        // bit 3 and 5 flags on most Z80 NMOS models, except for the
        // NEC NMOS, for which the exact behavior remains unknown,
        // but is thought to usually correspond to ANDing A and F.

        // TODO: handle the NEC variant somehow
        let bit_flags_mask = self.registers[A] | self.registers[F];
        self.set_bit_flags(bit_flags_mask as u16);
    }

    pub fn ccf(&mut self) {
        self.registers
            .set_flag(Flag::HALF_CARRY, self.registers.flag(Flag::CARRY));
        self.registers.set_flag(Flag::CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        // TODO: handle the NEC variant somehow
        let bit_flags_mask = self.registers[A] | self.registers[F];
        self.set_bit_flags(bit_flags_mask as u16);
    }

    pub fn halt(&mut self) {
        // From MAME: this sends the CPU into an infinite loop.
        // TODO: verify correctness?
        let pc_value = self.registers[PC].full().wrapping_sub(1);
        self.registers[PC].set_full(pc_value);
    }

    pub fn push(&mut self, source: Operand) {
        let current_sp = self.registers[SP].full();
        self.registers[SP].set_full(current_sp.wrapping_sub(2));

        self.write_operand(MemoryIndirect(SP), self.read_operand(source));
    }

    pub fn pop(&mut self, destination: Operand) {
        self.write_operand(destination, self.read_operand(MemoryIndirect(SP)));

        let current_sp = self.registers[SP].full();
        self.registers[SP].set_full(current_sp.wrapping_add(2));
    }

    pub fn rst(&mut self, source: u8) {
        self.push(RegisterPairImplied(PC));

        let current_pc = self.registers[PC].full();
        self.registers[WZ].set_full(current_pc);
        self.write_operand(RegisterPairImplied(PC), source as u16);
    }

    pub fn call(&mut self, source: Operand, condition: Option<Condition>) {
        let new_value = self.read_operand(source);
        self.registers[WZ].set_full(new_value);

        if let Some(condition) = condition {
            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        self.push(RegisterPairImplied(PC));
        self.write_operand(RegisterPairImplied(PC), new_value);
    }

    pub fn ret(&mut self, condition: Option<Condition>) {
        if let Some(condition) = condition {
            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        self.pop(RegisterPairImplied(PC));
        let pc_value = self.registers[PC].full();
        self.registers[WZ].set_full(pc_value);
    }

    pub fn r#in(&mut self, source: Operand, destination: Operand) {
        let port_value = self.read_operand(source);
        self.write_operand(destination, port_value);

        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(port_value);
        self.set_zero_flag(port_value);
        self.set_parity_flag(port_value);
        self.set_bit_flags(port_value);
    }

    pub fn out(&mut self, source: Operand, destination: Operand) {
        self.write_operand(destination, self.read_operand(source));
    }

    pub fn di(&mut self) {
        self.iff1 = false;
        self.iff2 = false;
    }

    pub fn ei(&mut self) {
        self.iff1 = true;
        self.iff2 = true;

        // Note: according to the ClrHome Z80 instruction table,
        // interrupts cannot trigger following this instruction,
        // until after the next instruction has run.
        // TODO: handle this behavior
    }

    pub fn im(&mut self, mode: u8) {
        self.interrupt_mode = mode;
    }

    pub fn neg(&mut self) {
        let a_value = self.registers[A];
        self.registers[A] = 0;
        self.sub(OctetImmediate(a_value));
    }

    pub fn bit(&mut self, destination: Operand) {
        let bit_flags_mask = match destination {
            RegisterBitImplied(reg, _) => self.read_operand(RegisterImplied(reg)),
            MemoryIndirectBit(_, _) => self.registers[WZ].full(),
            MemoryIndexedBit(reg, idx, _) | MemoryIndexedBitAndRegister(reg, idx, _, _) => {
                ((self.registers[reg].full() as i32 + idx as i32) as u16) >> 8
            }
            _ => unreachable!(),
        };

        let bit_value = self.read_operand(destination);

        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.set_zero_flag(bit_value);
        self.set_sign_flag(bit_value);
        self.registers.set_flag(Flag::PV, false);
        self.set_bit_flags(bit_flags_mask);
    }

    pub fn res(&mut self, destination: Operand) {
        self.write_operand(destination, 0);
    }

    pub fn set(&mut self, destination: Operand) {
        self.write_operand(destination, 1);
    }

    pub fn reti(&mut self) {
        self.pop(RegisterPairImplied(PC));
        let pc_value = self.registers[PC].full();
        self.registers[WZ].set_full(pc_value);
        self.iff1 = self.iff2;
        // TODO: a device must be signalled (see MAME)
    }

    pub fn retn(&mut self) {
        self.pop(RegisterPairImplied(PC));
        let pc_value = self.registers[PC].full();
        self.registers[WZ].set_full(pc_value);
        self.iff1 = self.iff2;
    }

    pub fn rld(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL));
        let hl_value = self.registers[HL].full();
        self.registers[WZ].set_full(hl_value.wrapping_add(1));

        // Only the first byte in memory needs to be modified.
        let new_value =
            ((mem_value as u8) << 4 | self.registers[A] & 0x0F) as u16 | mem_value & 0xFF00;
        self.write_operand(MemoryIndirect(HL), new_value);

        self.registers[A] = self.registers[A] & 0xF0 | mem_value as u8 >> 4;

        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.set_zero_flag(self.registers[A] as u16);
        self.set_sign_flag(self.registers[A] as u16);
        self.set_parity_flag(self.registers[A] as u16);
        self.set_bit_flags(self.registers[A] as u16);
    }

    pub fn rrd(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL));
        let hl_value = self.registers[HL].full();
        self.registers[WZ].set_full(hl_value.wrapping_add(1));

        // Only the first byte in memory needs to be modified.
        let new_value =
            ((mem_value as u8) >> 4 | self.registers[A] << 4) as u16 | mem_value & 0xFF00;
        self.write_operand(MemoryIndirect(HL), new_value);

        self.registers[A] = self.registers[A] & 0xF0 | mem_value as u8 & 0x0F;

        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.set_zero_flag(self.registers[A] as u16);
        self.set_sign_flag(self.registers[A] as u16);
        self.set_parity_flag(self.registers[A] as u16);
        self.set_bit_flags(self.registers[A] as u16);
    }

    pub fn outd(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL)) as u8;

        self.registers[B] -= 1;

        let bc_value = self.registers[BC].full();
        self.registers[WZ].set_full(bc_value.wrapping_sub(1));

        self.write_operand(
            OctetImmediate(mem_value),
            self.read_operand(PortIndirect(C)),
        );

        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_sub(1));

        self.set_zero_flag(self.registers[B] as u16);
        self.set_sign_flag(self.registers[B] as u16);
        self.set_bit_flags(self.registers[B] as u16);

        let t = (mem_value as u16) + (self.registers[L] as u16); // from MAME (TODO: document)
        let set_carry_flags = t & 0x100 != 0;
        self.registers
            .set_flag(Flag::SUBTRACT, mem_value & 0x80 != 0);
        self.registers.set_flag(Flag::CARRY, set_carry_flags);
        self.registers.set_flag(Flag::HALF_CARRY, set_carry_flags);
        self.set_parity_flag((t & 7) ^ self.registers[B] as u16);
    }

    pub fn otdr(&mut self) {
        self.outd();

        if self.registers[B] != 0 {
            // TODO: can be interrupted during execution
            self.otdr();
        }
    }

    pub fn ind(&mut self) {
        let port_value = self.read_operand(PortIndirect(C)) as u8;

        let bc_value = self.registers[BC].full();
        self.registers[WZ].set_full(bc_value.wrapping_sub(1));

        self.registers[B] -= 1;

        let mem_value = self.read_operand(MemoryIndirect(HL));
        self.write_operand(MemoryIndirect(HL), mem_value | (port_value as u16));

        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_sub(1));

        self.set_zero_flag(self.registers[B] as u16);
        self.set_sign_flag(self.registers[B] as u16);
        self.set_bit_flags(self.registers[B] as u16);

        let t = (self.registers[C].wrapping_sub(1)) as u16 + port_value as u16; // from MAME (TODO: document)
        let set_carry_flags = t & 0x100 != 0;
        self.registers
            .set_flag(Flag::SUBTRACT, port_value & 0x80 != 0);
        self.registers.set_flag(Flag::CARRY, set_carry_flags);
        self.registers.set_flag(Flag::HALF_CARRY, set_carry_flags);
        self.set_parity_flag((t & 7) ^ self.registers[B] as u16);
    }

    pub fn indr(&mut self) {
        self.ind();

        if self.registers[B] != 0 {
            // TODO: can be interrupted during execution
            self.indr();
        }
    }

    pub fn outi(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL)) as u8;

        self.registers[B] -= 1;

        let bc_value = self.registers[BC].full();
        self.registers[WZ].set_full(bc_value.wrapping_add(1));

        self.write_operand(
            OctetImmediate(mem_value),
            self.read_operand(PortIndirect(C)),
        );

        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_add(1));

        self.set_zero_flag(self.registers[B] as u16);
        self.set_sign_flag(self.registers[B] as u16);
        self.set_bit_flags(self.registers[B] as u16);

        let t = (mem_value as u16) + (self.registers[L] as u16); // from MAME (TODO: document)
        let set_carry_flags = t & 0x100 != 0;
        self.registers
            .set_flag(Flag::SUBTRACT, mem_value & 0x80 != 0);
        self.registers.set_flag(Flag::CARRY, set_carry_flags);
        self.registers.set_flag(Flag::HALF_CARRY, set_carry_flags);
        self.set_parity_flag((t & 7) ^ self.registers[B] as u16);
    }

    pub fn otir(&mut self) {
        self.outi();

        if self.registers[B] != 0 {
            // TODO: can be interrupted during execution
            self.otir();
        }
    }

    pub fn ini(&mut self) {
        let port_value = self.read_operand(PortIndirect(C)) as u8;

        let bc_value = self.registers[BC].full();
        self.registers[WZ].set_full(bc_value.wrapping_add(1));

        self.registers[B] -= 1;

        let mem_value = self.read_operand(MemoryIndirect(HL));
        self.write_operand(MemoryIndirect(HL), mem_value | (port_value as u16));

        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_add(1));

        self.set_zero_flag(self.registers[B] as u16);
        self.set_sign_flag(self.registers[B] as u16);
        self.set_bit_flags(self.registers[B] as u16);

        let t = (self.registers[C].wrapping_sub(1)) as u16 + port_value as u16; // from MAME (TODO: document)
        let set_carry_flags = t & 0x100 != 0;
        self.registers
            .set_flag(Flag::SUBTRACT, port_value & 0x80 != 0);
        self.registers.set_flag(Flag::CARRY, set_carry_flags);
        self.registers.set_flag(Flag::HALF_CARRY, set_carry_flags);
        self.set_parity_flag((t & 7) ^ self.registers[B] as u16);
    }

    pub fn inir(&mut self) {
        self.ini();

        if self.registers[B] != 0 {
            // TODO: can be interrupted during execution
            self.inir();
        }
    }

    pub fn cpd(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL)) as u8;
        let mut new_value = self.registers[A].wrapping_sub(mem_value);

        let wz_value = self.registers[WZ].full();
        self.registers[WZ].set_full(wz_value.wrapping_sub(1));
        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_sub(1));
        let bc_value = self.registers[BC].full();
        self.registers[BC].set_full(bc_value.wrapping_sub(1));

        self.set_sign_flag(new_value as u16);
        self.set_zero_flag(new_value as u16);
        let set_half_carry = (self.registers[A] ^ mem_value ^ new_value) != 0;
        self.registers.set_flag(Flag::HALF_CARRY, set_half_carry);
        self.registers.set_flag(Flag::SUBTRACT, true);

        if set_half_carry {
            new_value -= 1;
        }

        self.set_bit_flags((new_value & 0b0000_1000 | (new_value & 0b0000_0010 << 4)) as u16);
        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC].full() != 0);
    }

    pub fn cpdr(&mut self) {
        self.cpd();

        if self.registers[BC].full() != 0 && !self.registers.flag(Flag::ZERO) {
            // TODO: can be interrupted during execution
            let pc_value = self.registers[PC].full();
            self.registers[WZ].set_full(pc_value.wrapping_sub(1));
            self.cpdr();
        }
    }

    pub fn ldd(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL)) as u8;
        self.registers[E] = mem_value;

        let bit_flags_mask = self.registers[A].wrapping_add(mem_value);
        self.set_bit_flags(
            (bit_flags_mask & 0b0000_1000 | (bit_flags_mask & 0b0000_0010 << 4)) as u16,
        );
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_sub(1));
        let de_value = self.registers[DE].full();
        self.registers[DE].set_full(de_value.wrapping_sub(1));
        let bc_value = self.registers[BC].full();
        self.registers[BC].set_full(bc_value.wrapping_sub(1));

        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC].full() != 0);
    }

    pub fn lddr(&mut self) {
        self.ldd();

        if self.registers[BC].full() != 0 {
            // TODO: can be interrupted during execution
            let pc_value = self.registers[PC].full();
            self.registers[WZ].set_full(pc_value.wrapping_sub(1));
            self.lddr();
        }
    }

    pub fn cpi(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL)) as u8;
        let mut new_value = self.registers[A].wrapping_sub(mem_value);

        let wz_value = self.registers[WZ].full();
        self.registers[WZ].set_full(wz_value.wrapping_add(1));
        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_add(1));
        let bc_value = self.registers[BC].full();
        self.registers[BC].set_full(bc_value.wrapping_sub(1));

        self.set_sign_flag(new_value as u16);
        self.set_zero_flag(new_value as u16);
        let set_half_carry = (self.registers[A] ^ mem_value ^ new_value) != 0;
        self.registers.set_flag(Flag::HALF_CARRY, set_half_carry);
        self.registers.set_flag(Flag::SUBTRACT, true);

        if set_half_carry {
            new_value -= 1;
        }

        self.set_bit_flags((new_value & 0b0000_1000 | (new_value & 0b0000_0010 << 4)) as u16);
        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC].full() != 0);
    }

    pub fn cpir(&mut self) {
        self.cpi();

        if self.registers[BC].full() != 0 && !self.registers.flag(Flag::ZERO) {
            // TODO: can be interrupted during execution
            let pc_value = self.registers[PC].full();
            self.registers[WZ].set_full(pc_value.wrapping_sub(1));
            self.cpir();
        }
    }

    pub fn ldi(&mut self) {
        let mem_value = self.read_operand(MemoryIndirect(HL)) as u8;
        self.registers[E] = mem_value;

        let bit_flags_mask = self.registers[A].wrapping_add(mem_value);
        self.set_bit_flags(
            (bit_flags_mask & 0b0000_1000 | (bit_flags_mask & 0b0000_0010 << 4)) as u16,
        );
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        let hl_value = self.registers[HL].full();
        self.registers[HL].set_full(hl_value.wrapping_add(1));
        let de_value = self.registers[DE].full();
        self.registers[DE].set_full(de_value.wrapping_add(1));
        let bc_value = self.registers[BC].full();
        self.registers[BC].set_full(bc_value.wrapping_sub(1));

        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC].full() != 0);
    }

    pub fn ldir(&mut self) {
        self.ldi();

        if self.registers[BC].full() != 0 {
            // TODO: can be interrupted during execution
            let pc_value = self.registers[PC].full();
            self.registers[WZ].set_full(pc_value.wrapping_sub(1));
            self.ldir();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ld_register_to_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        cpu.ld(RegisterImplied(B), RegisterImplied(A));

        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(0x10, cpu.registers[B]);
    }

    #[test]
    fn ld_single_register_to_pair() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0xF0;
        cpu.registers[BC].set_full(0x0F0F);

        cpu.ld(RegisterImplied(A), RegisterPairImplied(BC));

        assert_eq!(0xF0, cpu.registers[BC].full());
    }

    #[test]
    fn ld_register_pair_to_single() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x11;
        cpu.registers[BC].set_full(0x0FF0);

        cpu.ld(RegisterPairImplied(BC), RegisterImplied(A));

        assert_eq!(0xF0, cpu.registers[A]);
    }

    #[test]
    fn inc_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;

        cpu.inc(RegisterImplied(A));

        assert_eq!(0x02, cpu.registers[A]);
    }

    #[test]
    fn dec_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;

        cpu.dec(RegisterImplied(A));

        assert_eq!(0x00, cpu.registers[A]);
    }

    #[test]
    fn rl_register_with_carry_on_to_off() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b01000001;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.rl(RegisterImplied(A));

        assert_eq!(0b10000011, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rl_register_with_carry_off_to_on() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000001;
        cpu.registers.set_flag(Flag::CARRY, false);

        cpu.rl(RegisterImplied(A));

        assert_eq!(0b00000010, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rlc_register_without_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b01000001;

        cpu.rlc(RegisterImplied(A));

        assert_eq!(0b10000010, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rlc_register_with_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000001;

        cpu.rlc(RegisterImplied(A));

        assert_eq!(0b00000011, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rr_register_with_carry_on_to_off() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000010;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.rr(RegisterImplied(A));

        assert_eq!(0b11000001, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rr_register_with_carry_off_to_on() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000001;
        cpu.registers.set_flag(Flag::CARRY, false);

        cpu.rr(RegisterImplied(A));

        assert_eq!(0b01000000, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrc_register_without_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000010;

        cpu.rrc(RegisterImplied(A));

        assert_eq!(0b01000001, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrc_register_with_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0b10000001;

        cpu.rrc(RegisterImplied(A));

        assert_eq!(0b11000000, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn add_register_to_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        cpu.add(RegisterImplied(B), RegisterImplied(A));

        assert_eq!(0x11, cpu.registers[A]);
    }

    #[test]
    fn add_register_to_register_wrapping() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0xFE;
        cpu.registers[B] = 0x10;

        cpu.add(RegisterImplied(B), RegisterImplied(A));

        assert_eq!(0x10 - (0xFF - 0xFE + 1), cpu.registers[A]);
    }

    #[test]
    fn sub_register_from_register() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x10;
        cpu.registers[B] = 0x01;

        cpu.sub(RegisterImplied(B));

        assert_eq!(0x0F, cpu.registers[A]);
    }

    #[test]
    fn sub_register_from_register_wrapping() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;

        cpu.sub(RegisterImplied(B));

        assert_eq!(0xFF - 0x10 + 0x01 + 1, cpu.registers[A]);
    }

    #[test]
    fn ex_register_pairs() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[AF].set_full(0x0FF0);
        cpu.registers[AF_].set_full(0xF00F);

        cpu.ex(RegisterPairImplied(AF_), RegisterPairImplied(AF));

        assert_eq!(0xF00F, cpu.registers[AF].full());
        assert_eq!(0x0FF0, cpu.registers[AF_].full());
    }

    #[test]
    fn exx() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[BC].set_full(0x8000);
        cpu.registers[BC_].set_full(0xF000);
        cpu.registers[DE].set_full(0x0800);
        cpu.registers[DE_].set_full(0x0F00);
        cpu.registers[HL].set_full(0x0080);
        cpu.registers[HL_].set_full(0x00F0);
        cpu.registers[AF].set_full(0x0008);
        cpu.registers[AF_].set_full(0x000F);

        cpu.exx();

        // Ensure that changes have been made to all
        // targeted register pairs.
        assert_eq!(0xF000, cpu.registers[BC].full());
        assert_eq!(0x8000, cpu.registers[BC_].full());
        assert_eq!(0x0F00, cpu.registers[DE].full());
        assert_eq!(0x0800, cpu.registers[DE_].full());
        assert_eq!(0x00F0, cpu.registers[HL].full());
        assert_eq!(0x0080, cpu.registers[HL_].full());

        // Ensure that register pairs that should not be
        // modified, like AF, do not change in value.
        assert_eq!(0x0008, cpu.registers[AF].full());
        assert_eq!(0x000F, cpu.registers[AF_].full());
    }

    #[test]
    fn jp_unconditional() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[PC].set_full(10);
        cpu.registers[BC].set_full(0xF00F);

        cpu.jp(RegisterPairImplied(BC), None);

        assert_eq!(cpu.registers[PC].full(), 0xF00F);
    }

    #[test]
    fn jp_conditional() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[PC].set_full(10);
        cpu.registers[BC].set_full(0xF00F);

        cpu.jp(
            RegisterPairImplied(BC),
            Some(Condition::FlagNotSet(Flag::CARRY)),
        );

        assert_eq!(cpu.registers[PC].full(), 0xF00F);
    }

    #[test]
    fn jp_no_op() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[PC].set_full(10);
        cpu.registers[BC].set_full(0xF00F);

        cpu.jp(
            RegisterPairImplied(BC),
            Some(Condition::FlagSet(Flag::CARRY)),
        );

        assert_eq!(cpu.registers[PC].full(), 10);
    }

    #[test]
    fn jr_positive_operand() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[PC].set_full(10);

        cpu.jp(ProgramCounterRelative(5), None);

        assert_eq!(cpu.registers[PC].full(), 15);
    }

    #[test]
    fn jr_negative_operand() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[PC].set_full(10);

        cpu.jp(ProgramCounterRelative(-5), None);

        assert_eq!(cpu.registers[PC].full(), 5);
    }

    #[test]
    fn jr_with_overflow() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[PC].set_full(0xFFFE);

        cpu.jp(ProgramCounterRelative(0x10), None);

        assert_eq!(cpu.registers[PC].full(), 0x0E);
    }

    #[test]
    fn jr_with_underflow() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[PC].set_full(1);

        cpu.jp(ProgramCounterRelative(-0x10), None);

        assert_eq!(cpu.registers[PC].full(), 0xFFF1);
    }

    #[test]
    fn daa() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x1A;

        cpu.daa();

        assert_eq!(cpu.registers[A], 0x20);
        assert_eq!(cpu.registers.flag(Flag::CARRY), false);
    }

    #[test]
    fn daa_no_op() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x98;

        cpu.daa();

        assert_eq!(cpu.registers[A], 0x98);
    }

    #[test]
    fn daa_with_overflow() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0xA1;

        cpu.daa();

        assert_eq!(cpu.registers[A], 0x01);
        assert_eq!(cpu.registers.flag(Flag::CARRY), true);
    }

    #[test]
    fn daa_with_underflow() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x12;
        cpu.registers.set_flag(Flag::CARRY, true);
        cpu.registers.set_flag(Flag::SUBTRACT, true);

        cpu.daa();

        assert_eq!(cpu.registers[A], 0xB2);
    }

    #[test]
    fn daa_from_carry() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[A] = 0x23;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.daa();

        assert_eq!(cpu.registers[A], 0x83);
        assert_eq!(cpu.registers.flag(Flag::CARRY), true); // should be unaffected
    }

    #[test]
    fn djnz_positive_operand() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[B] = 2;
        cpu.registers[PC].set_full(10);

        cpu.djnz(ProgramCounterRelative(5));

        assert_eq!(15, cpu.registers[PC].full());
    }

    #[test]
    fn djnz_negative_operand() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[B] = 2;
        cpu.registers[PC].set_full(10);

        cpu.djnz(ProgramCounterRelative(-5));

        assert_eq!(5, cpu.registers[PC].full());
    }

    #[test]
    fn djnz_no_op() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[B] = 1;

        cpu.djnz(ProgramCounterRelative(10));

        assert_eq!(0, cpu.registers[PC].full());
    }

    #[test]
    fn djnz_with_overflow() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[B] = 2;
        cpu.registers[PC].set_full(0xFFFE);

        cpu.djnz(ProgramCounterRelative(5));

        assert_eq!(3, cpu.registers[PC].full());
    }

    #[test]
    fn djnz_with_underflow() {
        let mut cpu: CPU = CPU::default();
        cpu.registers[B] = 2;
        cpu.registers[PC].set_full(1);

        cpu.djnz(ProgramCounterRelative(-5));

        assert_eq!(0xFFFC, cpu.registers[PC].full());
    }
}

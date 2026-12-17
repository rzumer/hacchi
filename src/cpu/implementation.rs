//! Implements basic operations of a Z80 CPU.

use super::*;
use dez80::instruction::{Condition, Operand::*};
use dez80::register::{RegisterPairType::*, SingleRegisterType::*};
use ClockTick::*;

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
            Condition::RegisterPairValue(r, v) => registers[r] == v,
            Condition::RegisterPairNotValue(r, v) => registers[r] != v,
        }
    }
}

impl Z80<'_> {
    fn set_sign_flag(&mut self, value: u8) {
        self.registers
            .set_flag(Flag::SIGN, value & 0b1000_0000 != 0);
        self.flag_state = FlagState::Assigned;
    }

    fn set_zero_flag(&mut self, value: u8) {
        self.registers.set_flag(Flag::ZERO, value == 0);
        self.flag_state = FlagState::Assigned;
    }

    fn set_parity_flag(&mut self, value: u8) {
        self.registers
            .set_flag(Flag::PARITY, value.count_ones() & 1 == 0);
        self.flag_state = FlagState::Assigned;
    }

    fn set_bit_flags(&mut self, value: u8) {
        self.registers
            .set_flag(Flag::BIT5, value & 0b0010_0000 != 0);
        self.registers
            .set_flag(Flag::BIT3, value & 0b0000_1000 != 0);
        self.flag_state = FlagState::Assigned;
    }

    fn read_octet(&mut self, operand: Operand) -> u8 {
        match operand {
            OctetImmediate(val) | OctetImplied(val) => val,
            RegisterImplied(reg) => self.registers[reg],
            RegisterImpliedBit(reg, bit) => self.registers[reg] & (1 << bit),
            MemoryDirect(val) => {
                self.tick(MachineCycle);
                self.pins.mreq.set(true);
                self.pins.rd.set(true);
                self.tick(ClockCycle);
                self.tick(ClockCycle);
                // WAIT cycles are inserted between T2 and T3,
                // so data is now available to be sampled.
                self.pins.mreq.set(false);
                self.pins.rd.set(false);
                self.memory.read_byte(val)
            }
            MemoryIndirect(reg) => {
                let addr = self.registers[reg];
                self.tick(MachineCycle);
                self.pins.mreq.set(true);
                self.pins.rd.set(true);
                self.tick(ClockCycle);
                self.tick(ClockCycle);
                // WAIT cycles are inserted between T2 and T3,
                // so data is now available to be sampled.
                self.pins.mreq.set(false);
                self.pins.rd.set(false);
                self.memory.read_byte(addr)
            }
            MemoryIndexed(reg, idx) | MemoryIndexedAndRegister(reg, idx, _) => {
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                self.tick(MachineCycle);
                self.pins.mreq.set(true);
                self.pins.rd.set(true);
                self.tick(ClockCycle);
                self.tick(ClockCycle);
                // WAIT cycles are inserted between T2 and T3,
                // so data is now available to be sampled.
                self.pins.mreq.set(false);
                self.pins.rd.set(false);
                self.memory.read_byte(addr)
            }
            MemoryIndirectBit(reg, bit) => {
                let byte = self.read_octet(MemoryIndirect(reg));
                // An additional clock cycle is needed, presumably for bit manipulation.
                self.tick(ClockCycle);
                byte & (1 << bit)
            }
            MemoryIndexedBit(reg, idx, bit) | MemoryIndexedBitAndRegister(reg, idx, bit, _) => {
                // Displacement computation for indexed bit operations is done upfront, because
                // it overlaps with the last opcode fetch. To avoid inserting another 5T machine cycle,
                // calculate the absolute address here and use a normal memory read cycle.
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                let byte = self.read_octet(MemoryDirect(addr));
                // An additional clock cycle is needed, presumably for bit manipulation.
                self.tick(ClockCycle);
                byte & (1 << bit)
            }
            PortDirect(val) => {
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.pins.iorq.set(true);
                self.pins.rd.set(true);
                self.tick(ClockCycle);
                // WAIT cycles are inserted between T2 and T3,
                // so data is now available to be sampled.
                self.pins.iorq.set(false);
                self.pins.rd.set(false);
                self.ports[val as usize]
            }
            PortIndirect(reg) => {
                let addr = self.registers[reg];
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.pins.iorq.set(true);
                self.pins.rd.set(true);
                self.tick(ClockCycle);
                // WAIT cycles are inserted between T2 and T3,
                // so data is now available to be sampled.
                self.pins.iorq.set(false);
                self.pins.rd.set(false);
                self.ports[addr as usize]
            }
            _ => self.read_doublet(operand) as u8,
        }
    }

    fn read_doublet(&mut self, operand: Operand) -> u16 {
        match operand {
            DoubletImmediate(val) => val,
            RegisterPairImplied(reg) => self.registers[reg],
            MemoryDirect(val) => u16::from_le_bytes([
                self.read_octet(MemoryDirect(val)),
                self.read_octet(MemoryDirect(val.wrapping_add(1))),
            ]),
            MemoryIndirect(reg) => {
                let addr = self.registers[reg];
                u16::from_le_bytes([
                    self.read_octet(MemoryDirect(addr)),
                    self.read_octet(MemoryDirect(addr.wrapping_add(1))),
                ])
            }
            MemoryIndexed(reg, idx) | MemoryIndexedAndRegister(reg, idx, _) => {
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                u16::from_le_bytes([
                    self.read_octet(MemoryDirect(addr)),
                    self.read_octet(MemoryDirect(addr.wrapping_add(1))),
                ])
            }
            MemoryIndirectBit(reg, bit) => {
                let addr = self.registers[reg];
                u16::from_le_bytes([
                    self.read_octet(MemoryDirect(addr)),
                    self.read_octet(MemoryDirect(addr.wrapping_add(1))),
                ]) & (1 << bit)
            }
            MemoryIndexedBit(reg, idx, bit) | MemoryIndexedBitAndRegister(reg, idx, bit, _) => {
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                u16::from_le_bytes([
                    self.read_octet(MemoryDirect(addr)),
                    self.read_octet(MemoryDirect(addr.wrapping_add(1))),
                ]) & (1 << bit)
            }
            ProgramCounterRelative(val) => self.registers[PC].wrapping_add(val as u16),
            _ => self.read_octet(operand) as u16,
        }
    }

    fn write_octet(&mut self, operand: Operand, value: u8) {
        match operand {
            OctetImmediate(_) | OctetImplied(_) => unimplemented!(),
            RegisterImplied(reg) => self.registers[reg] = value,
            RegisterImpliedBit(reg, bit) => {
                if value != 0 {
                    self.registers[reg] |= 1 << bit
                } else {
                    self.registers[reg] &= !(1 << bit)
                }
            }
            MemoryDirect(val) => {
                self.tick(MachineCycle);
                self.pins.mreq.set(true);
                self.tick(ClockCycle);
                self.pins.wr.set(true);
                self.tick(ClockEdge);
                // WR line set on the falling edge of T2.
                // WAIT states are inserted with the `ClockEdge` tick.
                self.memory.write_byte(val, value);
                self.tick(ClockCycle);
                self.pins.mreq.set(false);
                self.pins.wr.set(false);
            }
            MemoryIndirect(reg) => {
                let addr = self.registers[reg];
                self.tick(MachineCycle);
                self.pins.mreq.set(true);
                self.tick(ClockCycle);
                self.pins.wr.set(true);
                self.tick(ClockEdge);
                // WR line set on the falling edge of T2.
                // WAIT states are inserted with the `ClockEdge` tick.
                self.memory.write_byte(addr, value);
                self.tick(ClockCycle);
                self.pins.mreq.set(false);
                self.pins.wr.set(false);
            }
            MemoryIndexed(reg, idx) => {
                // The memory write can now be performed.
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                self.tick(MachineCycle);
                self.pins.mreq.set(true);
                self.tick(ClockCycle);
                self.pins.wr.set(true);
                self.tick(ClockEdge);
                // WR line set on the falling edge of T2.
                // WAIT states are inserted with the `ClockEdge` tick.
                self.memory.write_byte(addr, value);
                self.tick(ClockCycle);
                self.pins.mreq.set(false);
                self.pins.wr.set(false);
            }
            MemoryIndexedAndRegister(reg_in, idx, reg_out) => {
                self.write_octet(MemoryIndexed(reg_in, idx), value);
                self.write_octet(RegisterImplied(reg_out), value);
            }
            MemoryIndirectBit(reg, bit) => {
                // This is a read-modify-write operation.
                let byte = self.read_octet(MemoryIndirect(reg));
                // An additional clock cycle is needed, presumably for bit manipulation.
                self.tick(ClockCycle);

                if value != 0 {
                    self.write_octet(MemoryIndirect(reg), byte | (1 << bit));
                } else {
                    self.write_octet(MemoryIndirect(reg), byte & !(1 << bit));
                }
            }
            MemoryIndexedBit(reg, idx, bit) => {
                // This is a read-modify-write operation.
                // Displacement computation for indexed bit operations is done upfront, because
                // it overlaps with the last opcode fetch. To avoid inserting another 5T machine cycle,
                // calculate the absolute address here and use a normal memory read cycle.
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                let byte = self.read_octet(MemoryDirect(addr));
                // An additional clock cycle is needed, presumably for bit manipulation.
                self.tick(ClockCycle);

                // As with the read operation, use a direct memory write cycle.
                if value != 0 {
                    self.write_octet(MemoryDirect(addr), byte | (1 << bit));
                } else {
                    self.write_octet(MemoryDirect(addr), byte & !(1 << bit));
                }
            }
            MemoryIndexedBitAndRegister(reg_in, idx, bit, reg_out) => {
                self.write_octet(MemoryIndexedBit(reg_in, idx, bit), value);
                let new_value = self
                    .memory
                    .read_byte((self.registers[reg_in] as i32 + idx as i32) as u16);
                self.write_octet(RegisterImplied(reg_out), new_value);
            }
            PortDirect(val) => {
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.pins.iorq.set(true);
                self.pins.wr.set(true);
                self.tick(ClockCycle);
                // WAIT cycles are inserted between T2 and T3,
                // so data has now been written.
                self.ports[val as usize] = value;
                self.pins.iorq.set(false);
                self.pins.wr.set(false);
            }
            PortIndirect(reg) => {
                let addr = self.registers[reg];
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.pins.iorq.set(true);
                self.pins.wr.set(true);
                self.tick(ClockCycle);
                // WAIT cycles are inserted between T2 and T3,
                // so data has now been written.
                self.ports[addr as usize] = value;
                self.pins.iorq.set(false);
                self.pins.wr.set(false);
            }
            _ => self.write_doublet(operand, value as u16),
        }
    }

    fn write_doublet(&mut self, operand: Operand, value: u16) {
        match operand {
            DoubletImmediate(_) => unimplemented!(),
            RegisterPairImplied(reg) => self.registers[reg] = value,
            MemoryDirect(val) => {
                self.write_octet(MemoryDirect(val), value as u8);
                self.write_octet(MemoryDirect(val.wrapping_add(1)), (value >> 8) as u8);
            }
            MemoryIndirect(reg) if reg != HL => {
                let addr = self.registers[reg];
                self.write_octet(MemoryDirect(addr), value as u8);
                self.write_octet(MemoryDirect(addr.wrapping_add(1)), (value >> 8) as u8);
            }
            ProgramCounterRelative(_) => unimplemented!(),
            _ => self.write_octet(operand, value as u8),
        }
    }

    pub fn fetch_opcode(&mut self) -> u8 {
        let pc = self.registers[PC]; // TODO: the address bus should be set to this so that PC can be incremented
        self.pins.m1.set(true);

        if !(self.pins.halt.get() || self.int_ack || self.nmi_ack) {
            self.registers[PC] = pc.wrapping_add(1);
        }
        if !self.int_ack {
            self.pins.mreq.set(true);
            self.pins.rd.set(true);
        }

        self.tick(ClockCycle); // M1T2
        self.tick(ClockCycle); // M1T3
        let opcode = if self.pins.halt.get() {
            // If the CPU is halted, it effectively decodes NOPs indefinitely.
            0x00
        } else if self.int_ack {
            // During an interrupt response, data is requested from the interrupting device.
            // This is done by asserting the IORQ line with the falling edge of the automatic WAIT cycle after T2.
            // Since WAIT states are not counted by the clock, they are inserted by the `tick` function along with
            // the IORQ signal, so the data bus is now ready to be sampled.
            match self.interrupt_mode {
                0 | 2 => self.pins.data.get(),
                1 => 0xFF, // RST 0x38
                _ => unimplemented!("invalid interrupt mode {}", self.interrupt_mode),
            }
        } else {
            // During an NMI response, the actual opcode is allegedly read (but ignored).
            self.memory.read_byte(pc)
        };

        self.pins.m1.set(false);
        self.pins.mreq.set(false);
        self.pins.iorq.set(false);
        self.pins.rd.set(false);
        self.pins.rfsh.set(true);
        // Set the refresh counter to reset the signal once the cycle is complete.
        self.refresh_counter = ClockEdges::from_cycles(2);

        // The MREQ line was released at the rising edge of T3, but it is then
        // reasserted on the falling edge for the refresh cycle until T4.
        // We don't sync in between, so this is a no-op.
        self.pins.mreq.set(true);

        // Increment the refresh counter, but only over 7 bits.
        // This occurs with the falling edge of M1T3.
        let r = &mut self.registers[R];
        *r = *r & 0x80 | (*r).wrapping_add(1) & 0x7F;

        self.tick(ClockCycle); // M1T4

        self.pins.mreq.set(false);

        opcode
    }

    pub fn fetch_with_overlapped_displacement(&mut self) -> u8 {
        // This is an internal 5T cycle for displacement computation
        // with a parallel opcode or operand fetch.
        // It occurs in the final opcode fetch of indexed bitwise instructions,
        // and in the final operand fetch of the LD (IX/IY+d),n instructions.
        let byte = self.fetch_operand();

        // Two extra clock cycles are needed for displacement computation.
        self.tick(ClockCycle); // M1T4
        self.tick(ClockCycle); // M1T5

        byte
    }

    pub fn fetch_operand(&mut self) -> u8 {
        let current_pc = self.registers[PC];
        let value = self.memory.read_byte(current_pc);
        if self.int_ack {
            // In interrupt mode 0, operands are fetched with regular memory read cycles, but PC is not incremented,
            // and the interrupting device is expected to drive the data bus in place of memory.
            self.pins.data.set(value);
        } else {
            self.registers[PC] = current_pc.wrapping_add(1);
        }
        self.pins.mreq.set(true);
        self.pins.rd.set(true);

        self.tick(ClockCycle); // T2
        self.tick(ClockCycle); // T3
        self.pins.mreq.set(false);
        self.pins.rd.set(false);

        if self.int_ack {
            self.pins.data.get()
        } else {
            value
        }
    }

    // Operation implementations
    // Based largely on MAME
    // Timings based on Zilog Z80 CPU User Manual (UM008011-0816),
    // Mostek Z80 Processor Technical Manual (MK3880),
    // and work by Goran Devic and Andre Weissflog.

    pub fn nop(&self) {}

    pub fn ld(&mut self, source: Operand, destination: Operand) {
        match (source, destination) {
            (RegisterImplied(I), RegisterImplied(A)) | (RegisterImplied(R), RegisterImplied(A)) => {
                // Extend the machine cycle by 1 clock cycle.
                // In this case, the write occurs overlapped with the following M1 cycle, so
                // this is too early even if we tick before the operation, but since we are
                // between refresh cycles, the values are stable and exact timing is not important.
                self.tick(ClockCycle);
                let value = self.read_octet(source);
                self.write_octet(destination, value);
                self.registers.set_flag(Flag::SUBTRACT, false);
                self.registers.set_flag(Flag::HALF_CARRY, false);
                self.set_zero_flag(value);
                self.set_sign_flag(value);
                self.set_bit_flags(value);
                // Normally, IFF2 (temporary storage for the interrupts enabled flip-flop) is copied
                // to the P/V flag with the LD A,I and LD A,R instructions, but on NMOS and some ST models,
                // it is reset regardless of IFF2 if an interrupt is accepted.
                // Although we set flags before accepting interrupts, internal interrupt flip-flops are
                // set by the time that we reach this operation, so we can rely on them to determine
                // whether or not one will be accepted at the end of this cycle.
                self.registers.set_flag(
                    Flag::PV,
                    match self.variant {
                        Z80Variant::CMOS => self.iff2,
                        Z80Variant::NMOS | Z80Variant::NEC | Z80Variant::ST => {
                            self.iff2 && !(self.int || self.pins.nmi.triggered())
                        }
                    },
                );
            }
            (RegisterImplied(A), RegisterImplied(I)) | (RegisterImplied(A), RegisterImplied(R)) => {
                let value = self.read_octet(source);
                self.write_octet(destination, value);
                // Extend the machine cycle by 1 clock cycle.
                // In this case, the write occurs prior to the cycle extension.
                self.tick(ClockCycle);
            }
            (RegisterImplied(_), MemoryIndirect(reg)) if reg != HL => {
                let reg_value = self.registers[reg];
                let value = self.read_octet(source);
                self.write_octet(destination, value);
                self.registers[W] = self.registers[A];
                self.registers[Z] = reg_value.wrapping_add(1) as u8;
            }
            (_, MemoryIndirect(_)) => {
                // Only the first byte in memory needs to be modified.
                let value = self.read_octet(source);
                self.write_octet(destination, value);
            }
            (RegisterImplied(_), MemoryDirect(addr)) => {
                // Only the first byte in memory needs to be modified.
                let value = self.read_octet(source);
                self.write_octet(destination, value);
                self.registers[W] = self.registers[A];
                self.registers[Z] = addr.wrapping_add(1) as u8;
            }
            (RegisterPairImplied(_), MemoryDirect(addr)) => {
                let new_value = self.read_doublet(source);
                self.write_doublet(destination, new_value);
                self.registers[WZ] = addr.wrapping_add(1);
            }
            (MemoryDirect(addr), RegisterImplied(_)) => {
                let value = self.read_octet(source);
                self.write_octet(destination, value);
                self.registers[WZ] = addr.wrapping_add(1);
            }
            (MemoryIndirect(reg), RegisterImplied(_)) if reg != HL => {
                let reg_value = self.registers[reg];
                let value = self.read_octet(source);
                self.write_octet(destination, value);
                self.registers[WZ] = reg_value.wrapping_add(1);
            }
            (_, RegisterImplied(_)) => {
                let value = self.read_octet(source);
                self.write_octet(destination, value);
            }
            (MemoryDirect(addr), RegisterPairImplied(_)) => {
                let new_value = self.read_doublet(source);
                self.write_doublet(destination, new_value);
                self.registers[WZ] = addr.wrapping_add(1);
            }
            (RegisterPairImplied(_), RegisterPairImplied(_)) => {
                // Extend the machine cycle by 2 clock cycles.
                // The write occurs with the falling edge of the first extension cycle.
                self.tick(ClockCycle);
                let new_value = self.read_doublet(source);
                self.write_doublet(destination, new_value);
                self.tick(ClockCycle);
            }
            (_, RegisterPairImplied(_)) => {
                let new_value = self.read_doublet(source);
                self.write_doublet(destination, new_value);
            }
            (OctetImmediate(_), MemoryIndexed(reg, idx)) => {
                // This is a special case because it is the only indexed instruction that
                // has an operand byte following the displacement. As a result, it behaves
                // like indexed bitwise instructions in that the displacement computation
                // overlaps with the last fetch cycle.
                let value = self.read_octet(source);
                // Use a `MemoryDirect` write cycle to avoid inserting a duplicate
                // displacement computation machine cycle.
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                self.write_octet(MemoryDirect(addr), value);
            }
            (RegisterImplied(_), MemoryIndexed(_, _)) => {
                let value = self.read_octet(source);
                self.write_octet(destination, value);
            }
            _ => unimplemented!(),
        }
    }

    pub fn inc(&mut self, destination: Operand) {
        let current_value;
        let new_value;

        match destination {
            RegisterImplied(_) => {
                let input = self.read_octet(destination);
                let output = input.wrapping_add(1);
                current_value = input as u16;
                new_value = output as u16;
                self.write_octet(destination, output);
            }
            RegisterPairImplied(_) => {
                // Extend the machine cycle by 2 clock cycles.
                self.tick(ClockCycle);
                current_value = self.read_doublet(destination);
                new_value = current_value.wrapping_add(1);
                self.write_doublet(destination, new_value);
                self.tick(ClockCycle);
                return;
            }
            MemoryIndirect(_) => {
                let input = self.read_octet(destination);
                let output = input.wrapping_add(1);
                current_value = input as u16;
                new_value = output as u16;
                // Extend the memory read machine cycle by 1 clock cycle.
                self.tick(ClockCycle);
                self.write_octet(destination, output);
            }
            MemoryIndexed(reg, idx) => {
                let input = self.read_octet(destination);
                let output = input.wrapping_add(1);
                current_value = input as u16;
                new_value = output as u16;
                // Extend the memory read machine cycle by 1 clock cycle.
                self.tick(ClockCycle);
                // Use a `MemoryDirect` write cycle to avoid inserting a duplicate
                // displacement computation machine cycle.
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                self.write_octet(MemoryDirect(addr), output);
            }
            _ => unimplemented!(),
        }

        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(
            Flag::HALF_CARRY,
            (current_value ^ new_value) & (Flag::HALF_CARRY as u16) != 0,
        );
        self.registers.set_flag(Flag::OVERFLOW, new_value == 0x80);
        self.set_sign_flag(new_value as u8);
        self.set_zero_flag(new_value as u8);
        self.set_bit_flags(new_value as u8);
    }

    pub fn dec(&mut self, destination: Operand) {
        let current_value;
        let new_value;

        match destination {
            RegisterImplied(_) => {
                let input = self.read_octet(destination);
                let output = input.wrapping_sub(1);
                current_value = input as u16;
                new_value = output as u16;
                self.write_octet(destination, output);
            }
            RegisterPairImplied(_) => {
                // Extend the machine cycle by 2 clock cycles.
                self.tick(ClockCycle);
                current_value = self.read_doublet(destination);
                new_value = current_value.wrapping_sub(1);
                self.write_doublet(destination, new_value);
                self.tick(ClockCycle);
                return;
            }
            MemoryIndirect(_) => {
                let input = self.read_octet(destination);
                let output = input.wrapping_sub(1);
                current_value = input as u16;
                new_value = output as u16;
                // Extend the memory read machine cycle by 1 clock cycle.
                self.tick(ClockCycle);
                self.write_octet(destination, output);
            }
            MemoryIndexed(reg, idx) => {
                let input = self.read_octet(destination);
                let output = input.wrapping_sub(1);
                current_value = input as u16;
                new_value = output as u16;
                // Extend the memory read machine cycle by 1 clock cycle.
                self.tick(ClockCycle);
                // Use a `MemoryDirect` write cycle to avoid inserting a duplicate
                // displacement computation machine cycle.
                let addr = (self.registers[reg] as i32 + idx as i32) as u16;
                self.write_octet(MemoryDirect(addr), output);
            }
            _ => unimplemented!(),
        }

        self.registers.set_flag(Flag::SUBTRACT, true);
        self.registers.set_flag(
            Flag::HALF_CARRY,
            (current_value ^ new_value) & (Flag::HALF_CARRY as u16) != 0,
        );
        self.registers.set_flag(Flag::OVERFLOW, new_value == 0x7F);
        self.set_sign_flag(new_value as u8);
        self.set_zero_flag(new_value as u8);
        self.set_bit_flags(new_value as u8);
    }

    pub fn rla(&mut self) {
        let current_value = self.registers[A];
        let current_carry = self.registers.flag(Flag::CARRY);
        let new_value = current_value << 1 | current_carry as u8;
        self.registers[A] = new_value;

        self.registers
            .set_flag(Flag::CARRY, (current_value >> 7) != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub fn rl(&mut self, destination: Operand) {
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = current_value << 1 | self.registers.flag(Flag::CARRY) as u8;
        self.write_octet(destination, new_value);

        self.registers
            .set_flag(Flag::CARRY, (current_value >> 7) != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);

        self.set_bit_flags(new_value);
    }

    pub fn rlca(&mut self) {
        let current_value = self.registers[A];
        let new_value = current_value.rotate_left(1);
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, new_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub fn rlc(&mut self, destination: Operand) {
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = current_value.rotate_left(1);
        self.write_octet(destination, new_value);

        self.registers.set_flag(Flag::CARRY, new_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);

        self.set_bit_flags(new_value);
    }

    pub fn rra(&mut self) {
        let current_value = self.registers[A];
        let current_carry = self.registers.flag(Flag::CARRY);
        let new_value = current_value >> 1 | ((current_carry as u8) << 7);
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub fn rr(&mut self, destination: Operand) {
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = current_value >> 1 | (self.registers.flag(Flag::CARRY) as u8) << 7;
        self.write_octet(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn rrca(&mut self) {
        let current_value = self.registers[A];
        let new_value = current_value.rotate_right(1);
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub fn rrc(&mut self, destination: Operand) {
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = current_value.rotate_right(1);
        self.write_octet(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn sla(&mut self, destination: Operand) {
        // SLA: bit 0 is left unset after shifting
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = current_value << 1;
        self.write_octet(destination, new_value);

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
        // SLL: bit 0 is set after shifting
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = (current_value << 1) | 1;
        self.write_octet(destination, new_value);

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
        // SRA: bit 7 is restored to its previous value after shifting
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = (current_value >> 1) | (current_value & 0b1000_0000);
        self.write_octet(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn srl(&mut self, destination: Operand) {
        // SRL: bit 7 is left unset after shifting
        let current_value = self.read_octet(destination);
        // If there is a memory read, extend the machine cycle by 1 clock cycle.
        match destination {
            RegisterImplied(_) => {}
            MemoryIndirect(HL) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.tick(ClockCycle)
            }
            _ => unimplemented!(),
        };
        let new_value = current_value >> 1;
        self.write_octet(destination, new_value);

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn ex(&mut self, source: Operand, destination: Operand) {
        let values = (self.read_doublet(source), self.read_doublet(destination));

        if destination == MemoryIndirect(SP) {
            // Technically, Z is set with the low byte read cycle,
            // and W is set here, but it is not externally-visible,
            // and the read timing is handled properly by `read_doublet()`.
            self.registers[WZ] = values.1;
            // Extend the machine cycle by 1 clock cycle,
            // during which SP is incremented to write the low byte.
            self.tick(ClockCycle);
            self.registers[SP] = self.registers[SP].wrapping_add(1);
            self.write_octet(destination, (values.0 >> 8) as u8);
            // SP is decremented back to its original value
            // to write the high byte, technically with the falling edge of T2.
            self.registers[SP] = self.registers[SP].wrapping_sub(1);
            self.write_octet(destination, values.0 as u8);
            // Extend the final machine cycle by 2 clock cycles,
            // during which the source operand is set to the value read from memory.
            self.tick(ClockCycle);
            self.write_doublet(source, values.1);
            self.tick(ClockCycle);
        } else {
            self.write_doublet(destination, values.0);
            self.write_doublet(source, values.1);
        }
    }

    pub fn exx(&mut self) {
        self.ex(RegisterPairImplied(BC_), RegisterPairImplied(BC));
        self.ex(RegisterPairImplied(DE_), RegisterPairImplied(DE));
        self.ex(RegisterPairImplied(HL_), RegisterPairImplied(HL));
    }

    pub fn add(&mut self, source: Operand, destination: Operand) {
        match destination {
            RegisterImplied(_) => {
                let values = (self.read_octet(source), self.read_octet(destination));
                let (new_value, overflow) = values.1.overflowing_add(values.0);
                self.write_octet(destination, new_value);

                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    (values.0 ^ values.1 ^ new_value) & (Flag::HALF_CARRY as u8) != 0,
                );
                self.registers.set_flag(
                    Flag::OVERFLOW,
                    ((values.0 ^ values.1 ^ 0x80) & (values.0 ^ new_value) & 0x80) != 0,
                );
                self.set_zero_flag(new_value);
                self.set_sign_flag(new_value);
                self.registers.set_flag(Flag::CARRY, overflow);
                self.set_bit_flags(new_value);
            }
            RegisterPairImplied(pair) => {
                let values = (self.read_doublet(source), self.read_doublet(destination));
                let (new_value, overflow) = values.1.overflowing_add(values.0);
                let registers = pair.to_single_register_types();

                // Split the octet operations across two internal machine cycles
                // of 4 and 3 clock cycles, respectively.
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.registers[WZ] = values.1.wrapping_add(1); // timing based on SBC/ADC netlist simulation
                self.tick(ClockCycle);
                self.write_octet(RegisterImplied(registers.1), new_value as u8);
                self.tick(ClockCycle);

                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.tick(ClockCycle);
                self.write_octet(RegisterImplied(registers.0), (new_value >> 8) as u8);

                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((values.0 ^ values.1 ^ new_value) >> 8) & (Flag::HALF_CARRY as u16) != 0,
                );
                self.registers.set_flag(Flag::CARRY, overflow);
                self.set_bit_flags((new_value >> 8) as u8);
            }
            _ => unimplemented!(),
        }

        self.registers.set_flag(Flag::SUBTRACT, false);
    }

    pub fn adc(&mut self, source: Operand, destination: Operand) {
        match destination {
            RegisterImplied(_) => {
                let values = (self.read_octet(source), self.read_octet(destination));
                let (new_value, mut overflow) = values.1.overflowing_add(
                    values
                        .0
                        .wrapping_add(self.registers.flag(Flag::CARRY) as u8),
                );
                if new_value == values.1 && self.registers.flag(Flag::C) {
                    overflow = true;
                }

                self.write_doublet(destination, new_value as u16);

                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    (values.0 ^ values.1 ^ new_value) & (Flag::HALF_CARRY as u8) != 0,
                );
                self.registers.set_flag(
                    Flag::OVERFLOW,
                    ((values.0 ^ values.1 ^ 0x80) & (values.0 ^ new_value) & 0x80) != 0,
                );
                self.registers.set_flag(Flag::CARRY, overflow);
                self.set_zero_flag(new_value);
                self.set_sign_flag(new_value);
                self.set_bit_flags(new_value);
            }
            RegisterPairImplied(_) => {
                // The arithmetic operation spans two internal machine cycles of 4 and 3 clock cycles, respectively.
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                let values = (self.read_doublet(source), self.read_doublet(destination));
                self.registers[WZ] = values.1.wrapping_add(1);
                self.tick(ClockCycle);
                // The low byte is set to the destination here, but since this is between registers,
                // the operation is not timing-sensitive and we can defer the whole operation to the
                // next machine cycle.
                self.tick(ClockCycle);
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.tick(ClockCycle);
                let (new_value, mut overflow) = values.1.overflowing_add(
                    values
                        .0
                        .wrapping_add(self.registers.flag(Flag::CARRY) as u16),
                );
                if new_value == values.1 && self.registers.flag(Flag::C) {
                    overflow = true;
                }
                self.write_doublet(destination, new_value);

                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((values.0 ^ values.1 ^ new_value) >> 8) & (Flag::HALF_CARRY as u16) != 0,
                );
                self.registers.set_flag(
                    Flag::OVERFLOW,
                    (values.0 ^ values.1 ^ 0x8000) & (values.0 ^ new_value) & 0x8000 != 0,
                );
                self.set_zero_flag((new_value | new_value >> 8) as u8);
                self.set_sign_flag((new_value >> 8) as u8);
                self.set_bit_flags((new_value >> 8) as u8);
                self.registers.set_flag(Flag::CARRY, overflow);
            }
            _ => unimplemented!(),
        }

        self.registers.set_flag(Flag::SUBTRACT, false);
    }

    pub fn sub(&mut self, source: Operand) {
        // Unlike SBC, the destination is always implied to be the A register.
        let values = (self.read_octet(source), self.registers[A]);
        let new_value = values.1.wrapping_sub(values.0);
        self.registers[A] = new_value;

        self.registers.set_flag(
            Flag::HALF_CARRY,
            (values.0 ^ values.1 ^ new_value) & (Flag::HALF_CARRY as u8) != 0,
        );
        self.registers.set_flag(
            Flag::OVERFLOW,
            (values.0 ^ values.1) & (values.1 ^ new_value) & 0x80 != 0,
        );
        self.set_zero_flag(new_value);
        self.set_sign_flag(new_value);
        self.registers
            .set_flag(Flag::CARRY, (values.1 as i32 - values.0 as i32) < 0);
        self.registers.set_flag(Flag::SUBTRACT, true);
        self.set_bit_flags(new_value);
    }

    pub fn sbc(&mut self, source: Operand, destination: Operand) {
        match destination {
            RegisterImplied(_) => {
                let values = (self.read_octet(source), self.read_octet(destination));
                let new_value = (values.1)
                    .wrapping_sub(values.0)
                    .wrapping_sub(self.registers.flag(Flag::CARRY) as u8);
                self.write_octet(destination, new_value);

                self.registers.set_flag(
                    Flag::CARRY,
                    (values.1 as i32
                        - values.0 as i32
                        - if self.registers.flag(Flag::C) { 1 } else { 0 })
                        < 0,
                );
                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    (values.0 ^ values.1 ^ new_value) & (Flag::HALF_CARRY as u8) != 0,
                );
                self.registers.set_flag(
                    Flag::OVERFLOW,
                    (values.0 ^ values.1) & (values.1 ^ new_value) & 0x80 != 0,
                );
                self.set_zero_flag(new_value);
                self.set_sign_flag(new_value);
                self.set_bit_flags(new_value);
            }
            RegisterPairImplied(_) => {
                // The arithmetic operation spans two internal machine cycles of 4 and 3 clock cycles, respectively.
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                let values = (self.read_doublet(source), self.read_doublet(destination));
                self.registers[WZ] = values.1.wrapping_add(1);
                self.tick(ClockCycle);
                // The low byte is set to the destination here, but since this is between registers,
                // the operation is not timing-sensitive and we can defer the whole operation to the
                // next machine cycle.
                self.tick(ClockCycle);
                self.tick(MachineCycle);
                self.tick(ClockCycle);
                self.tick(ClockCycle);
                let new_value = values
                    .1
                    .wrapping_sub(values.0)
                    .wrapping_sub(self.registers.flag(Flag::CARRY) as u16);
                self.write_doublet(destination, new_value);

                self.registers.set_flag(
                    Flag::CARRY,
                    (values.1 as i32
                        - values.0 as i32
                        - if self.registers.flag(Flag::C) { 1 } else { 0 })
                        < 0,
                );
                self.registers.set_flag(
                    Flag::HALF_CARRY,
                    ((values.0 ^ values.1 ^ new_value) >> 8) & (Flag::HALF_CARRY as u16) != 0,
                );
                self.registers.set_flag(
                    Flag::OVERFLOW,
                    (values.0 ^ values.1) & (values.1 ^ new_value) & 0x8000 != 0,
                );
                self.set_zero_flag((new_value | new_value >> 8) as u8);
                self.set_sign_flag((new_value >> 8) as u8);
                self.set_bit_flags((new_value >> 8) as u8);
            }
            _ => unimplemented!(),
        };

        self.registers.set_flag(Flag::SUBTRACT, true);
    }

    pub fn and(&mut self, source: Operand) {
        let values = (self.read_octet(source), self.registers[A]);
        let new_value = values.0 & values.1;
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, false);
        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn or(&mut self, source: Operand) {
        let values = (self.read_octet(source), self.registers[A]);
        let new_value = values.0 | values.1;
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn xor(&mut self, source: Operand) {
        let values = (self.read_octet(source), self.registers[A]);
        let new_value = values.0 ^ values.1;
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn cp(&mut self, source: Operand) {
        let values = (self.read_octet(source), self.registers[A]);
        let result = values.1.wrapping_sub(values.0);

        self.registers
            .set_flag(Flag::CARRY, (values.1 as i32 - values.0 as i32) < 0);
        self.registers.set_flag(
            Flag::HALF_CARRY,
            (values.0 ^ values.1 ^ result) & (Flag::HALF_CARRY as u8) != 0,
        );
        self.registers.set_flag(
            Flag::OVERFLOW,
            (values.0 ^ values.1) & (values.1 ^ result) & 0x80 != 0,
        );
        self.registers.set_flag(Flag::SUBTRACT, true);
        self.set_sign_flag(result);
        self.set_zero_flag(result);
        self.set_bit_flags(values.0);
    }

    pub fn cpl(&mut self) {
        let current_value = self.registers[A];
        let new_value = current_value ^ 0xFF;
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.registers.set_flag(Flag::SUBTRACT, true);
        self.set_bit_flags(new_value);
    }

    pub fn jp(&mut self, source: Operand, condition: Option<Condition>) {
        let value = self.read_doublet(source);

        if let Some(condition) = condition {
            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        if let ProgramCounterRelative(_) = source {
            // 5T internal machine cycle for displacement computation.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
        }

        self.registers[WZ] = value;
        self.registers[PC] = value;
    }

    pub fn djnz(&mut self, source: Operand) {
        // B is decremented without affecting flags.
        // Technically, the decrement operation is part of the
        // operand read machine cycle, but it is not timing-sensitive.
        self.registers[B] = self.registers[B].wrapping_sub(1);

        if self.registers[B] != 0 {
            self.jp(source, None);
        }
    }

    pub fn daa(&mut self) {
        let current_value = self.registers[A];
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
        }

        // set the carry flag if needed, but do not clear it otherwise
        if current_value > 0x99 {
            self.registers.set_flag(Flag::CARRY, true);
        }

        self.registers.set_flag(
            Flag::HALF_CARRY,
            (current_value ^ new_value) & (Flag::HALF_CARRY as u8) != 0,
        );

        self.registers[A] = new_value;

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub fn scf(&mut self) {
        self.registers.set_flag(Flag::CARRY, true);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        // Variant behavior per Patrik Rak and David Banks c. 2018-2024.
        let bit_flags_mask = match self.variant {
            Z80Variant::NMOS | Z80Variant::CMOS if self.flag_state == FlagState::Stable => {
                self.registers[A] | self.registers[F]
            }
            Z80Variant::ST if self.flag_state == FlagState::Stable => {
                // Bit 5 is unchanged. On real hardware, bit 3 is unstable and may also remain set.
                (self.registers[A] & 0b0000_1000) | (self.registers[F] & 0b0010_0000)
            }
            _ => self.registers[A],
        };

        self.set_bit_flags(bit_flags_mask);
    }

    pub fn ccf(&mut self) {
        let current_carry = self.registers.flag(Flag::CARRY);
        self.registers.set_flag(Flag::HALF_CARRY, current_carry);
        self.registers.set_flag(Flag::CARRY, !current_carry);
        self.registers.set_flag(Flag::SUBTRACT, false);

        // Variant behavior per Patrik Rak and David Banks c. 2018-2024.
        let bit_flags_mask = match self.variant {
            Z80Variant::NMOS | Z80Variant::CMOS if self.flag_state == FlagState::Stable => {
                self.registers[A] | self.registers[F]
            }
            Z80Variant::ST if self.flag_state == FlagState::Stable => {
                // Bit 5 is unchanged. On real hardware, bit 3 is unstable and may also remain set.
                (self.registers[A] & 0b0000_1000) | (self.registers[F] & 0b0010_0000)
            }
            _ => self.registers[A],
        };

        self.set_bit_flags(bit_flags_mask);
    }

    pub fn halt(&mut self) {
        // This sends the CPU into an infinite loop by signaling to the decoder via
        // the HALT line that NOPs should be decoded instead of the memory at PC.
        self.pins.halt.set(true);
    }

    pub fn push(&mut self, source: Operand) {
        // Extend the machine cycle by 1 clock cycle, during which SP is decremented.
        self.tick(ClockCycle);
        self.registers[SP] = self.registers[SP].wrapping_sub(1);
        let value = self.read_doublet(source);

        // Unlike most memory write operations, the high byte is written
        // first, as SP is decremented with each byte.
        self.write_octet(MemoryIndirect(SP), (value >> 8) as u8);
        // Technically, the second decrement operation is performed
        // with the falling edge of T2 of the write cycle.
        // Since `write_octet()` generates a full machine cycle and the
        // timing is not outwardly visible, we can just do it at the end.
        self.registers[SP] = self.registers[SP].wrapping_sub(1);
        self.write_octet(MemoryIndirect(SP), value as u8);
    }

    pub fn pop(&mut self, destination: Operand) {
        // Use octet operations to synchronize the stack pointer.
        let low = self.read_octet(MemoryIndirect(SP));
        self.registers[SP] = self.registers[SP].wrapping_add(1);
        let high = self.read_octet(MemoryIndirect(SP));
        self.registers[SP] = self.registers[SP].wrapping_add(1);
        self.write_doublet(destination, (high as u16) << 8 | low as u16);
    }

    pub fn rst(&mut self, source: u8) {
        let new_value = source as u16;
        self.registers[WZ] = new_value;
        self.push(RegisterPairImplied(PC));
        self.write_doublet(RegisterPairImplied(PC), new_value);
    }

    pub fn call(&mut self, source: Operand, condition: Option<Condition>) {
        let new_value = self.read_doublet(source);
        self.registers[WZ] = new_value;

        if let Some(condition) = condition {
            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        self.push(RegisterPairImplied(PC));
        self.write_doublet(RegisterPairImplied(PC), new_value);
    }

    pub fn ret(&mut self, condition: Option<Condition>) {
        if let Some(condition) = condition {
            // Extend the machine cycle by 1 clock cycle,
            // during which the condition is evaluated.
            self.tick(ClockCycle);

            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        self.pop(RegisterPairImplied(PC));
        self.registers[WZ] = self.registers[PC];
    }

    pub fn r#in(&mut self, source: Operand, destination: Option<Operand>) {
        self.registers[WZ] = match (source, destination) {
            (PortDirect(port), Some(RegisterImplied(reg))) => {
                // Per Manuel Sainz de Baranda y Goñi, the increment was confirmed to carry over to the high byte.
                ((self.registers[reg] as u16) << 8 | port as u16).wrapping_add(1)
            }
            (PortIndirect(reg), _) => self.registers[reg.to_register_pair_type().0].wrapping_add(1),
            _ => unimplemented!(),
        };

        let port_value = self.read_octet(source);

        if let Some(dst) = destination {
            self.write_octet(dst, port_value);
        }

        if let PortDirect(_) = source {
            // Per The Undocumented Z80 Documented,
            // flags are untouched for the IN A,(n) variant.
            return;
        }

        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_sign_flag(port_value);
        self.set_zero_flag(port_value);
        self.set_parity_flag(port_value);
        self.set_bit_flags(port_value);
    }

    pub fn out(&mut self, source: Operand, destination: Operand) {
        self.registers[WZ] = match (source, destination) {
            (RegisterImplied(reg), PortDirect(port)) => {
                (self.registers[reg] as u16) << 8 | port.wrapping_add(1) as u16
            }
            (_, PortIndirect(reg)) => self.registers[reg.to_register_pair_type().0].wrapping_add(1),
            _ => unimplemented!(),
        };

        if source == OctetImplied(0) {
            // According to MAME documentation:
            // "OUT (C),0 outputs 0 on NMOS Z80, $FF on CMOS Z80".
            match self.variant {
                Z80Variant::CMOS | Z80Variant::ST => self.write_octet(destination, 0xFF),
                Z80Variant::NMOS | Z80Variant::NEC => self.write_octet(destination, 0x00),
            }
        } else {
            let value = self.read_octet(source);
            self.write_octet(destination, value);
        }
    }

    pub fn di(&mut self) {
        // Technically, this takes effect on M1T3,
        // so clear the INT flip-flop which holds the sampled
        // value of the input line for this machine cycle too.
        self.int = false;
        self.iff1 = false;
        self.iff2 = false;
    }

    pub fn ei(&mut self) {
        // Technically, this takes effect on the following
        // opcode fetch cycle with the falling edge of M1T2,
        // and prior to that interrupts are forcibly disabled with
        // the same timing as DI, such that no maskable interrupts
        // are processed immediately after this instruction.
        // Since maskable interrupts are only sampled on the final
        // rising edge of an instruction cycle, just before this
        // operation, we can clear the INT flip-flop now to
        // emulate this behavior.
        self.int = false;
        self.iff1 = true;
        self.iff2 = true;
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
            RegisterImpliedBit(reg, _) => self.read_octet(RegisterImplied(reg)),
            MemoryIndirectBit(_, _)
            | MemoryIndexedBit(_, _, _)
            | MemoryIndexedBitAndRegister(_, _, _, _) => {
                // TODO: MAME uses another variable to handle the indexed case.
                // Is it needed for accuracy?
                self.registers[W]
            }
            _ => unimplemented!(),
        };

        let bit_value = self.read_octet(destination);

        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.set_zero_flag(bit_value);
        self.set_sign_flag(bit_value);
        self.set_parity_flag(bit_value);
        self.set_bit_flags(bit_flags_mask);
    }

    pub fn res(&mut self, destination: Operand) {
        self.write_octet(destination, 0);
    }

    pub fn set(&mut self, destination: Operand) {
        self.write_octet(destination, 1);
    }

    pub fn reti(&mut self) {
        self.pop(RegisterPairImplied(PC));
        self.registers[WZ] = self.registers[PC];
        self.iff1 = self.iff2;
        // TODO: a device must be signalled (see MAME)
    }

    pub fn retn(&mut self) {
        self.pop(RegisterPairImplied(PC));
        self.registers[WZ] = self.registers[PC];
        self.iff1 = self.iff2;
    }

    pub fn rld(&mut self) {
        let mem_value = self.read_octet(MemoryIndirect(HL));
        self.registers[WZ] = self.registers[HL].wrapping_add(1);

        // Computations are performed in a 4T internal machine cycle.
        self.tick(MachineCycle);
        self.tick(ClockCycle);
        self.tick(ClockCycle);
        self.tick(ClockCycle);
        self.write_octet(
            MemoryIndirect(HL),
            mem_value << 4 | self.registers[A] & 0x0F,
        );

        self.registers[A] = self.registers[A] & 0xF0 | mem_value >> 4;

        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.set_zero_flag(self.registers[A]);
        self.set_sign_flag(self.registers[A]);
        self.set_parity_flag(self.registers[A]);
        self.set_bit_flags(self.registers[A]);
    }

    pub fn rrd(&mut self) {
        let mem_value = self.read_octet(MemoryIndirect(HL));
        self.registers[WZ] = self.registers[HL].wrapping_add(1);

        // Computations are performed in a 4T internal machine cycle.
        self.tick(MachineCycle);
        self.tick(ClockCycle);
        self.tick(ClockCycle);
        self.tick(ClockCycle);
        self.write_octet(MemoryIndirect(HL), mem_value >> 4 | self.registers[A] << 4);

        self.registers[A] = self.registers[A] & 0xF0 | mem_value & 0x0F;

        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.set_zero_flag(self.registers[A]);
        self.set_sign_flag(self.registers[A]);
        self.set_parity_flag(self.registers[A]);
        self.set_bit_flags(self.registers[A]);
    }

    pub fn outd(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.tick(ClockCycle);

        self.registers[B] = self.registers[B].wrapping_sub(1);
        self.registers[WZ] = self.registers[BC].wrapping_sub(1);

        let mem_value = self.read_octet(MemoryIndirect(HL));
        self.write_octet(PortIndirect(C), mem_value);

        self.registers[HL] = self.registers[HL].wrapping_sub(1);

        self.set_zero_flag(self.registers[B]);
        self.set_sign_flag(self.registers[B]);
        self.set_bit_flags(self.registers[B]);

        // A temporary value often named "t" or "tmp", which affects carry and parity flags.
        let (tmp, overflow) = mem_value.overflowing_add(self.registers[L]);
        self.registers
            .set_flag(Flag::SUBTRACT, mem_value & 0b1000_0000 != 0);
        self.registers.set_flag(Flag::CARRY, overflow);
        self.registers.set_flag(Flag::HALF_CARRY, overflow);
        self.set_parity_flag((tmp & 0b0000_0111) ^ self.registers[B]);
    }

    pub fn otdr(&mut self) {
        self.outd();

        if self.registers[B] != 0 {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.registers[PC] = self.registers[PC].wrapping_sub(2);
            self.registers[WZ] = self.registers[PC].wrapping_add(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process,
            // and the half-carry and parity flags are set according to the B register and flags out of OUTD.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
            let (parity, half_carry) = {
                let b_low_nibble = self.registers[B] & 0b0000_1111;
                let parity_mask = !self.registers.flag(Flag::PARITY) as u8;
                if self.registers.flag(Flag::CARRY) {
                    if self.registers.flag(Flag::SUBTRACT) {
                        (
                            parity_mask ^ b_low_nibble.wrapping_sub(1) & 0b0111,
                            b_low_nibble == 0,
                        )
                    } else {
                        (
                            parity_mask ^ b_low_nibble.wrapping_add(1) & 0b0111,
                            b_low_nibble == 0b1111,
                        )
                    }
                } else {
                    (
                        parity_mask ^ b_low_nibble & 0b0111,
                        self.registers.flag(Flag::HALF_CARRY),
                    )
                }
            };
            self.set_parity_flag(parity);
            self.registers.set_flag(Flag::HALF_CARRY, half_carry);
        }
    }

    pub fn ind(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.tick(ClockCycle);

        self.registers[WZ] = self.registers[BC].wrapping_sub(1);
        self.registers[B] = self.registers[B].wrapping_sub(1);

        let port_value = self.read_octet(PortIndirect(C));
        self.write_octet(MemoryIndirect(HL), port_value);

        self.registers[HL] = self.registers[HL].wrapping_sub(1);

        self.set_zero_flag(self.registers[B]);
        self.set_sign_flag(self.registers[B]);
        self.set_bit_flags(self.registers[B]);

        // A temporary value often named "t" or "tmp", which affects carry and parity flags.
        let (tmp, overflow) = self.registers[C]
            .wrapping_sub(1)
            .overflowing_add(port_value);
        self.registers
            .set_flag(Flag::SUBTRACT, port_value & 0b1000_0000 != 0);
        self.registers.set_flag(Flag::CARRY, overflow);
        self.registers.set_flag(Flag::HALF_CARRY, overflow);
        self.set_parity_flag((tmp & 0b0000_0111) ^ self.registers[B]);
    }

    pub fn indr(&mut self) {
        self.ind();

        if self.registers[B] != 0 {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.registers[PC] = self.registers[PC].wrapping_sub(2);
            self.registers[WZ] = self.registers[PC].wrapping_add(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process,
            // and the half-carry and parity flags are set according to the B register and flags out of IND.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
            let (parity, half_carry) = {
                let b_low_nibble = self.registers[B] & 0b0000_1111;
                let parity_mask = !self.registers.flag(Flag::PARITY) as u8;
                if self.registers.flag(Flag::CARRY) {
                    if self.registers.flag(Flag::SUBTRACT) {
                        (
                            parity_mask ^ b_low_nibble.wrapping_sub(1) & 0b0111,
                            b_low_nibble == 0,
                        )
                    } else {
                        (
                            parity_mask ^ b_low_nibble.wrapping_add(1) & 0b0111,
                            b_low_nibble == 0b1111,
                        )
                    }
                } else {
                    (
                        parity_mask ^ b_low_nibble & 0b0111,
                        self.registers.flag(Flag::HALF_CARRY),
                    )
                }
            };
            self.set_parity_flag(parity);
            self.registers.set_flag(Flag::HALF_CARRY, half_carry);
        }
    }

    pub fn outi(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.tick(ClockCycle);

        self.registers[B] = self.registers[B].wrapping_sub(1);
        self.registers[WZ] = self.registers[BC].wrapping_add(1);

        let mem_value = self.read_octet(MemoryIndirect(HL));
        self.write_octet(PortIndirect(C), mem_value);

        self.registers[HL] = self.registers[HL].wrapping_add(1);

        self.set_zero_flag(self.registers[B]);
        self.set_sign_flag(self.registers[B]);
        self.set_bit_flags(self.registers[B]);

        // A temporary value often named "t" or "tmp", which affects carry and parity flags.
        let (tmp, overflow) = mem_value.overflowing_add(self.registers[L]);
        self.registers
            .set_flag(Flag::SUBTRACT, mem_value & 0b1000_0000 != 0);
        self.registers.set_flag(Flag::CARRY, overflow);
        self.registers.set_flag(Flag::HALF_CARRY, overflow);
        self.set_parity_flag((tmp & 0b0000_0111) ^ self.registers[B]);
    }

    pub fn otir(&mut self) {
        self.outi();

        if self.registers[B] != 0 {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.registers[PC] = self.registers[PC].wrapping_sub(2);
            self.registers[WZ] = self.registers[PC].wrapping_add(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process,
            // and the half-carry and parity flags are set according to the B register and flags out of OUTI.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
            let (parity, half_carry) = {
                let b_low_nibble = self.registers[B] & 0b0000_1111;
                let parity_mask = !self.registers.flag(Flag::PARITY) as u8;
                if self.registers.flag(Flag::CARRY) {
                    if self.registers.flag(Flag::SUBTRACT) {
                        (
                            parity_mask ^ b_low_nibble.wrapping_sub(1) & 0b0111,
                            b_low_nibble == 0,
                        )
                    } else {
                        (
                            parity_mask ^ b_low_nibble.wrapping_add(1) & 0b0111,
                            b_low_nibble == 0b1111,
                        )
                    }
                } else {
                    (
                        parity_mask ^ b_low_nibble & 0b0111,
                        self.registers.flag(Flag::HALF_CARRY),
                    )
                }
            };
            self.set_parity_flag(parity);
            self.registers.set_flag(Flag::HALF_CARRY, half_carry);
        }
    }

    pub fn ini(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.tick(ClockCycle);

        self.registers[WZ] = self.registers[BC].wrapping_add(1);
        self.registers[B] = self.registers[B].wrapping_sub(1);

        let port_value = self.read_octet(PortIndirect(C));
        self.write_octet(MemoryIndirect(HL), port_value);

        self.registers[HL] = self.registers[HL].wrapping_add(1);

        self.set_zero_flag(self.registers[B]);
        self.set_sign_flag(self.registers[B]);
        self.set_bit_flags(self.registers[B]);

        // A temporary value often named "t" or "tmp", which affects carry and parity flags.
        let (tmp, overflow) = self.registers[C]
            .wrapping_add(1)
            .overflowing_add(port_value);
        self.registers
            .set_flag(Flag::SUBTRACT, port_value & 0b1000_0000 != 0);
        self.registers.set_flag(Flag::CARRY, overflow);
        self.registers.set_flag(Flag::HALF_CARRY, overflow);
        self.set_parity_flag((tmp & 0b0000_0111) ^ self.registers[B]);
    }

    pub fn inir(&mut self) {
        self.ini();

        if self.registers[B] != 0 {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.registers[PC] = self.registers[PC].wrapping_sub(2);
            self.registers[WZ] = self.registers[PC].wrapping_add(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process,
            // and the half-carry and parity flags are set according to the B register and flags out of INI.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
            let (parity, half_carry) = {
                let b_low_nibble = self.registers[B] & 0b0000_1111;
                let parity_mask = !self.registers.flag(Flag::PARITY) as u8;
                if self.registers.flag(Flag::CARRY) {
                    if self.registers.flag(Flag::SUBTRACT) {
                        (
                            parity_mask ^ b_low_nibble.wrapping_sub(1) & 0b0111,
                            b_low_nibble == 0,
                        )
                    } else {
                        (
                            parity_mask ^ b_low_nibble.wrapping_add(1) & 0b0111,
                            b_low_nibble == 0b1111,
                        )
                    }
                } else {
                    (
                        parity_mask ^ b_low_nibble & 0b0111,
                        self.registers.flag(Flag::HALF_CARRY),
                    )
                }
            };
            self.set_parity_flag(parity);
            self.registers.set_flag(Flag::HALF_CARRY, half_carry);
        }
    }

    pub fn cpd(&mut self) {
        let mem_value = self.read_octet(MemoryIndirect(HL));
        let mut new_value = self.registers[A].wrapping_sub(mem_value);

        self.registers[WZ] = self.registers[WZ].wrapping_sub(1);
        self.registers[HL] = self.registers[HL].wrapping_sub(1);

        self.tick(MachineCycle);
        self.tick(ClockCycle);
        self.tick(ClockCycle);
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.tick(ClockCycle);
        self.tick(ClockCycle);

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        let set_half_carry =
            (self.registers[A] ^ mem_value ^ new_value) & (Flag::HALF_CARRY as u8) != 0;
        self.registers.set_flag(Flag::HALF_CARRY, set_half_carry);
        self.registers.set_flag(Flag::SUBTRACT, true);

        if set_half_carry {
            new_value = new_value.wrapping_sub(1);
        }

        self.registers.set_flag(Flag::BIT5, new_value & 0x02 != 0);
        self.registers.set_flag(Flag::BIT3, new_value & 0x08 != 0);
        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub fn cpdr(&mut self) {
        self.cpd();

        if self.registers.flag(Flag::OVERFLOW) && !self.registers.flag(Flag::ZERO) {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            let pc_value = self.registers[PC];
            self.registers[PC] = pc_value.wrapping_sub(2);
            self.registers[WZ] = pc_value.wrapping_sub(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
        }
    }

    pub fn ldd(&mut self) {
        let mem_value = self.read_octet(MemoryIndirect(HL));
        self.write_octet(MemoryIndirect(DE), mem_value);

        let sum = mem_value.wrapping_add(self.registers[A]);
        let bit_flags_mask = (sum << 4) & 0b0010_0000 | sum & 0b0000_1000;
        self.set_bit_flags(bit_flags_mask);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.registers[HL] = self.registers[HL].wrapping_sub(1);
        self.registers[DE] = self.registers[DE].wrapping_sub(1);
        self.tick(ClockCycle);
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.tick(ClockCycle);

        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub fn lddr(&mut self) {
        self.ldd();

        if self.registers.flag(Flag::OVERFLOW) {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.registers[PC] = self.registers[PC].wrapping_sub(2);
            self.registers[WZ] = self.registers[PC].wrapping_add(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
        }
    }

    pub fn cpi(&mut self) {
        let mem_value = self.read_octet(MemoryIndirect(HL));
        let mut new_value = self.registers[A].wrapping_sub(mem_value);

        self.registers[WZ] = self.registers[WZ].wrapping_add(1);
        self.registers[HL] = self.registers[HL].wrapping_add(1);

        self.tick(MachineCycle);
        self.tick(ClockCycle);
        self.tick(ClockCycle);
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.tick(ClockCycle);
        self.tick(ClockCycle);

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        let set_half_carry =
            (self.registers[A] ^ mem_value ^ new_value) & (Flag::HALF_CARRY as u8) != 0;
        self.registers.set_flag(Flag::HALF_CARRY, set_half_carry);
        self.registers.set_flag(Flag::SUBTRACT, true);

        if set_half_carry {
            new_value = new_value.wrapping_sub(1);
        }

        self.registers.set_flag(Flag::BIT5, new_value & 0x02 != 0);
        self.registers.set_flag(Flag::BIT3, new_value & 0x08 != 0);
        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub fn cpir(&mut self) {
        self.cpi();

        if self.registers.flag(Flag::OVERFLOW) && !self.registers.flag(Flag::ZERO) {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            let pc_value = self.registers[PC];
            self.registers[PC] = pc_value.wrapping_sub(2);
            self.registers[WZ] = pc_value.wrapping_sub(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
        }
    }

    pub fn ldi(&mut self) {
        let mem_value = self.read_octet(MemoryIndirect(HL));
        self.write_octet(MemoryIndirect(DE), mem_value);

        let sum = mem_value.wrapping_add(self.registers[A]);
        let bit_flags_mask = (sum << 4) & 0b0010_0000 | sum & 0b0000_1000;
        self.set_bit_flags(bit_flags_mask);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.registers[HL] = self.registers[HL].wrapping_add(1);
        self.registers[DE] = self.registers[DE].wrapping_add(1);
        self.tick(ClockCycle);
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.tick(ClockCycle);

        self.registers
            .set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub fn ldir(&mut self) {
        self.ldi();

        if self.registers.flag(Flag::OVERFLOW) {
            // The instruction is repeated by reverting PC to the start of the instruction
            // in a 5T internal machine cycle.
            self.tick(MachineCycle);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            self.registers[PC] = self.registers[PC].wrapping_sub(2);
            self.registers[WZ] = self.registers[PC].wrapping_add(1);
            self.tick(ClockCycle);
            self.tick(ClockCycle);
            // Per David Banks, bit flags are copied from the high byte of PC during this process.
            self.set_bit_flags((self.registers[PC] >> 8) as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A mask used to exclude undocumented flags from comparisons
    const DOCUMENTED_FLAGS: u8 = !(Flag::F3 as u8 | Flag::F5 as u8);

    #[test]
    fn ld_register_to_register() {
        let mut cpu = Z80::default();
        cpu.registers[B] = 0x10;

        cpu.ld(RegisterImplied(B), RegisterImplied(A));

        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(0x10, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_register_pair_to_pair() {
        let mut cpu = Z80::default();
        cpu.registers[BC] = 0x0FF0;

        cpu.ld(RegisterPairImplied(BC), RegisterPairImplied(DE));

        assert_eq!(0x0FF0, cpu.registers[BC]);
        assert_eq!(0x0FF0, cpu.registers[DE]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_register_to_memory_indirect() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x10;
        cpu.registers[HL] = 0x1111;
        cpu.memory.write_byte(0x1111, 0x0F);
        cpu.memory.write_byte(0x1112, 0xF0);

        cpu.ld(RegisterImplied(A), MemoryIndirect(HL));

        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(0x10, cpu.memory.read_byte(0x1111));
        assert_eq!(0xF0, cpu.memory.read_byte(0x1112));
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_memory_indirect_to_register() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0xFF, 0x10);
        cpu.registers[HL] = 0xFF;

        cpu.ld(MemoryIndirect(HL), RegisterImplied(A));

        assert_eq!(0x10, cpu.memory.read_byte(cpu.registers[HL]));
        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_octet_immediate_to_memory_indexed() {
        let mut cpu = Z80::default();
        cpu.registers[IX] = 0x1010;

        cpu.ld(OctetImmediate(0x10), MemoryIndexed(IX, -5));

        assert_eq!(0x10, cpu.memory.read_byte(0x1010 - 5));
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_memory_direct_to_register_pair() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0xFF, 0x0F);
        cpu.memory.write_byte(0xFF + 1, 0xF0);

        cpu.ld(MemoryDirect(0xFF), RegisterPairImplied(HL));

        assert_eq!(0xF00F, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_octet_immediate_to_register() {
        let mut cpu = Z80::default();

        cpu.ld(OctetImmediate(0xF0), RegisterImplied(A));

        assert_eq!(0xF0, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_doublet_immediate_to_register_pair() {
        let mut cpu = Z80::default();

        cpu.ld(DoubletImmediate(0xF00F), RegisterPairImplied(BC));

        assert_eq!(0xF00F, cpu.registers[BC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_memory_indexed_to_register() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0xFF, 0x0F);
        cpu.registers[IX] = 0xFF - 5;

        cpu.ld(MemoryIndexed(IX, 5), RegisterImplied(B));

        assert_eq!(0x0F, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_register_to_memory_indexed() {
        let mut cpu = Z80::default();
        cpu.registers[B] = 0x0F;
        cpu.registers[IX] = 0xFF - 5;

        cpu.ld(RegisterImplied(B), MemoryIndexed(IX, 5));

        assert_eq!(0x0F, cpu.memory.read_byte(0xFF));
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_ir_register_to_accumulator() {
        let mut cpu = Z80::default();
        cpu.registers[R] = 0x34;
        cpu.registers[I] = 0x01;
        cpu.iff2 = true;

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        cpu.ld(RegisterImplied(I), RegisterImplied(A));

        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(
            Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        // Set the Z and N flags to ensure that they are cleared.
        cpu.registers[F] = Flag::Z as u8 | Flag::N as u8;
        cpu.registers[A] = 0x00;

        cpu.ld(RegisterImplied(R), RegisterImplied(A));

        assert_eq!(0x34, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ld_accumulator_to_ir_register() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x45;

        cpu.ld(RegisterImplied(A), RegisterImplied(I));
        assert_eq!(0x45, cpu.registers[I]);
        assert_eq!(0, cpu.registers[F]);

        cpu.ld(RegisterImplied(A), RegisterImplied(R));
        assert_eq!(0x45, cpu.registers[R]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn push_register_pairs() {
        let mut cpu = Z80::default();
        cpu.registers[HL] = 0x0FF0;
        cpu.registers[AF] = 0xF00F;

        cpu.push(RegisterPairImplied(AF));
        cpu.push(RegisterPairImplied(HL));

        // The stack pointer, 0 by default, wraps back around,
        // decreasing by 2 per pushed register pair.
        assert_eq!(0xFFFC, cpu.registers[SP]);
        assert_eq!(0x0FF0, cpu.registers[HL]);
        assert_eq!(0xF00F, cpu.registers[AF]);
        assert_eq!(
            0xF00F,
            (cpu.memory.read_byte(0xFFFF) as u16) << 8 | (cpu.memory.read_byte(0xFFFE) as u16)
        );
        assert_eq!(
            0x0FF0,
            (cpu.memory.read_byte(0xFFFD) as u16) << 8 | (cpu.memory.read_byte(0xFFFC) as u16)
        );
    }

    #[test]
    fn pop_register_pairs() {
        let mut cpu = Z80::default();
        cpu.registers[SP] = 0xFFFC;
        cpu.memory.write_byte(0xFFFC, 0xF0);
        cpu.memory.write_byte(0xFFFD, 0x0F);
        cpu.memory.write_byte(0xFFFE, 0x0F);
        cpu.memory.write_byte(0xFFFF, 0xF0);

        cpu.pop(RegisterPairImplied(AF));
        cpu.pop(RegisterPairImplied(HL));

        // The stack pointer increases by 2 per popped
        // register pair and wraps back around to 0.
        assert_eq!(0x0000, cpu.registers[SP]);
        assert_eq!(0xF00F, cpu.registers[HL]);
        assert_eq!(0x0FF0, cpu.registers[AF]);
    }

    #[test]
    fn inc_register() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x0F;
        cpu.registers[C] = 0x7F;

        cpu.inc(RegisterImplied(A));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.inc(RegisterImplied(B));
        assert_eq!(0x10, cpu.registers[B]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.inc(RegisterImplied(C));
        assert_eq!(0x80, cpu.registers[C]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn inc_register_pair() {
        let mut cpu = Z80::default();
        cpu.registers[HL] = 0x1111;
        cpu.registers[IX] = 0x0FFF;

        cpu.inc(RegisterPairImplied(HL));
        assert_eq!(0x1112, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F]);

        cpu.inc(RegisterPairImplied(IX));
        assert_eq!(0x1000, cpu.registers[IX]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn inc_register_with_overflow() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0xFF;

        cpu.inc(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::H as u8, cpu.registers[F]);
    }

    #[test]
    fn inc_register_with_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x00;

        // Set the carry flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.inc(RegisterImplied(A));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F]);
    }

    #[test]
    fn inc_memory() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x00FF, 0x7F);
        cpu.memory.write_byte(0x0100, 0xF7);
        cpu.memory.write_byte(0xFF00, 0x3E);
        cpu.memory.write_byte(0xFF01, 0xE3);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        cpu.inc(MemoryIndirect(HL));
        assert_eq!(0x3F, cpu.memory.read_byte(0xFF00));
        assert_eq!(0xE3, cpu.memory.read_byte(0xFF01));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.inc(MemoryIndexed(IX, 0));
        assert_eq!(0x80, cpu.memory.read_byte(0x00FF));
        assert_eq!(0xF7, cpu.memory.read_byte(0x0100));
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_register() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;
        cpu.registers[C] = 0x80;

        cpu.dec(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.dec(RegisterImplied(B));
        assert_eq!(0x0F, cpu.registers[B]);
        assert_eq!(
            Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.dec(RegisterImplied(C));
        assert_eq!(0x7F, cpu.registers[C]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_register_pair() {
        let mut cpu = Z80::default();
        cpu.registers[HL] = 0x1112;
        cpu.registers[IX] = 0x1000;

        cpu.dec(RegisterPairImplied(HL));
        assert_eq!(0x1111, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F]);

        cpu.dec(RegisterPairImplied(IX));
        assert_eq!(0x0FFF, cpu.registers[IX]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn dec_register_with_overflow() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x00;

        cpu.dec(RegisterImplied(A));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_register_with_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;

        // Set the carry flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.dec(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::C as u8 | Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_memory() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x00FF, 0x80);
        cpu.memory.write_byte(0x0100, 0x08);
        cpu.memory.write_byte(0xFF00, 0x3F);
        cpu.memory.write_byte(0xFF01, 0xF3);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        cpu.dec(MemoryIndirect(HL));
        assert_eq!(0x3E, cpu.memory.read_byte(0xFF00));
        assert_eq!(0xF3, cpu.memory.read_byte(0xFF01));
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.dec(MemoryIndexed(IX, 0));
        assert_eq!(0x7F, cpu.memory.read_byte(0x00FF));
        assert_eq!(0x08, cpu.memory.read_byte(0x0100));
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn rotate_register_without_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0xFF;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x11;
        cpu.registers[H] = 0x3F;
        cpu.registers[L] = 0x70;

        cpu.rr(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rl(RegisterImplied(A));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rr(RegisterImplied(B));
        assert_eq!(0x7F, cpu.registers[B]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rl(RegisterImplied(B));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rl(RegisterImplied(C));
        assert_eq!(0x06, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rr(RegisterImplied(C));
        assert_eq!(0x03, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rl(RegisterImplied(D));
        assert_eq!(0xFC, cpu.registers[D]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rr(RegisterImplied(D));
        assert_eq!(0xFE, cpu.registers[D]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rr(RegisterImplied(E));
        assert_eq!(0x08, cpu.registers[E]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rl(RegisterImplied(E));
        assert_eq!(0x11, cpu.registers[E]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rl(RegisterImplied(H));
        assert_eq!(0x7E, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rr(RegisterImplied(H));
        assert_eq!(0x3F, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rl(RegisterImplied(L));
        assert_eq!(0xE0, cpu.registers[L]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rr(RegisterImplied(L));
        assert_eq!(0x70, cpu.registers[L]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn rotate_register_with_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0xFF;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x11;
        cpu.registers[H] = 0x3F;
        cpu.registers[L] = 0x70;

        cpu.rrc(RegisterImplied(A));
        assert_eq!(0x80, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rlc(RegisterImplied(A));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rrc(RegisterImplied(B));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rlc(RegisterImplied(B));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rlc(RegisterImplied(C));
        assert_eq!(0x06, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rrc(RegisterImplied(C));
        assert_eq!(0x03, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rlc(RegisterImplied(D));
        assert_eq!(0xFD, cpu.registers[D]);
        assert_eq!(
            Flag::S as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rrc(RegisterImplied(D));
        assert_eq!(0xFE, cpu.registers[D]);
        assert_eq!(
            Flag::S as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rrc(RegisterImplied(E));
        assert_eq!(0x88, cpu.registers[E]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rlc(RegisterImplied(E));
        assert_eq!(0x11, cpu.registers[E]);
        assert_eq!(
            Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rlc(RegisterImplied(H));
        assert_eq!(0x7E, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rrc(RegisterImplied(H));
        assert_eq!(0x3F, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rlc(RegisterImplied(L));
        assert_eq!(0xE0, cpu.registers[L]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rrc(RegisterImplied(L));
        assert_eq!(0x70, cpu.registers[L]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn rotate_accumulator_without_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;

        cpu.rra();
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rla();
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn rotate_accumulator_with_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;

        // Set the N and H flags to ensure that they are cleared.
        cpu.registers.set_flag(Flag::N, true);
        cpu.registers.set_flag(Flag::H, true);

        cpu.rrca();
        assert_eq!(0x80, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rlca();
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn rla_with_carry_on_to_off() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b01000001;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.rla();

        assert_eq!(0b10000011, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rla_with_carry_off_to_on() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b10000001;
        cpu.registers.set_flag(Flag::CARRY, false);

        cpu.rla();

        assert_eq!(0b00000010, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rlca_without_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b01000001;

        cpu.rlca();

        assert_eq!(0b10000010, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rlca_with_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b10000001;

        cpu.rlca();

        assert_eq!(0b00000011, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rra_with_carry_on_to_off() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b10000010;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.rra();

        assert_eq!(0b11000001, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rra_with_carry_off_to_on() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b10000001;
        cpu.registers.set_flag(Flag::CARRY, false);

        cpu.rra();

        assert_eq!(0b01000000, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrca_without_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b10000010;

        cpu.rrca();

        assert_eq!(0b01000001, cpu.registers[A]);
        assert_eq!(false, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrca_with_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0b10000001;

        cpu.rrca();

        assert_eq!(0b11000000, cpu.registers[A]);
        assert_eq!(true, cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn add_to_register() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x0F;
        cpu.registers[B] = 0xE0;
        cpu.registers[C] = 0x80;
        cpu.registers[D] = 0xFF;
        cpu.registers[E] = 0x40;
        cpu.memory.write_byte(0x00FF, 0x33);
        cpu.memory.write_byte(0xFF00, 0x80);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        cpu.add(RegisterImplied(A), RegisterImplied(A));
        assert_eq!(0x1E, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.add(RegisterImplied(B), RegisterImplied(A));
        assert_eq!(0xFE, cpu.registers[A]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0x81;
        cpu.add(RegisterImplied(C), RegisterImplied(A));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(
            Flag::C as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.add(RegisterImplied(D), RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::C as u8 | Flag::H as u8 | Flag::Z as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.add(RegisterImplied(E), RegisterImplied(A));
        assert_eq!(0x40, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.add(MemoryIndirect(HL), RegisterImplied(A));
        assert_eq!(0xC0, cpu.registers[A]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.add(MemoryIndexed(IX, 0), RegisterImplied(A));
        assert_eq!(0xF3, cpu.registers[A]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.add(OctetImmediate(0x44), RegisterImplied(A));
        assert_eq!(0x37, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn add_to_register_pair() {
        let mut cpu = Z80::default();
        cpu.registers[HL] = 0x00FC;
        cpu.registers[BC] = 0x0008;
        cpu.registers[DE] = 0xFFFF;

        cpu.add(RegisterPairImplied(BC), RegisterPairImplied(HL));
        assert_eq!(0x0104, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.add(RegisterPairImplied(DE), RegisterPairImplied(HL));
        assert_eq!(0x0103, cpu.registers[HL]);
        assert_eq!(
            Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn adc_to_register_pair() {
        let mut cpu = Z80::default();
        cpu.registers[HL] = 0x0103;
        cpu.registers[BC] = 0x0008;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.adc(RegisterPairImplied(BC), RegisterPairImplied(HL));
        assert_eq!(0x010C, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn adc_to_register() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x41;
        cpu.registers[C] = 0x61;
        cpu.registers[D] = 0x81;
        cpu.registers[E] = 0x41;
        cpu.memory.write_byte(0x00FF, 0x81);
        cpu.memory.write_byte(0xFF00, 0x61);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        cpu.adc(RegisterImplied(A), RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.adc(RegisterImplied(B), RegisterImplied(A));
        assert_eq!(0x41, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.adc(RegisterImplied(C), RegisterImplied(A));
        assert_eq!(0xA2, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.adc(RegisterImplied(D), RegisterImplied(A));
        assert_eq!(0x23, cpu.registers[A]);
        assert_eq!(
            Flag::C as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.adc(RegisterImplied(E), RegisterImplied(A));
        assert_eq!(0x65, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.adc(MemoryIndirect(HL), RegisterImplied(A));
        assert_eq!(0xC6, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.adc(MemoryIndexed(IX, 0), RegisterImplied(A));
        assert_eq!(0x47, cpu.registers[A]);
        assert_eq!(
            Flag::C as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.adc(OctetImmediate(0x01), RegisterImplied(A));
        assert_eq!(0x49, cpu.registers[A]);
        assert_eq!(0 as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn sub_from_register() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x04;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0xF8;
        cpu.registers[D] = 0x0F;
        cpu.registers[E] = 0x79;
        cpu.memory.write_byte(0x00FF, 0xBF);
        cpu.memory.write_byte(0xFF00, 0xC0);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        cpu.sub(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(RegisterImplied(B));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(RegisterImplied(C));
        assert_eq!(0x07, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sub(RegisterImplied(D));
        assert_eq!(0xF8, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(RegisterImplied(E));
        assert_eq!(0x7F, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(MemoryIndirect(HL));
        assert_eq!(0xBF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(MemoryIndexed(IX, 0));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(OctetImmediate(0x01));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(OctetImmediate(0xFE));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn sbc_from_register() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x04;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0xF8;
        cpu.registers[D] = 0x0F;
        cpu.registers[E] = 0x79;
        cpu.memory.write_byte(0x00FF, 0xBF);
        cpu.memory.write_byte(0xFF00, 0xC0);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        cpu.sbc(RegisterImplied(A), RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sbc(RegisterImplied(B), RegisterImplied(A));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sbc(RegisterImplied(C), RegisterImplied(A));
        assert_eq!(0x06, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sbc(RegisterImplied(D), RegisterImplied(A));
        assert_eq!(0xF7, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sbc(RegisterImplied(E), RegisterImplied(A));
        assert_eq!(0x7D, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sbc(MemoryIndirect(HL), RegisterImplied(A));
        assert_eq!(0xBD, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sbc(MemoryIndexed(IX, 0), RegisterImplied(A));
        assert_eq!(0xFD, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sbc(OctetImmediate(0x01), RegisterImplied(A));
        assert_eq!(0xFB, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sbc(OctetImmediate(0xFE), RegisterImplied(A));
        assert_eq!(0xFD, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn sbc_from_register_pair() {
        let mut cpu = Z80::default();
        cpu.registers[HL] = 0x0217;
        cpu.registers[BC] = 0x0008;
        cpu.registers.set_flag(Flag::HALF_CARRY, true);
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.sbc(RegisterPairImplied(BC), RegisterPairImplied(HL));
        assert_eq!(0x020E, cpu.registers[HL]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn cp() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x04;
        cpu.registers[B] = 0x05;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0xFF;
        cpu.registers[E] = 0xAA;
        cpu.memory.write_byte(0x00FF, 0x7F);
        cpu.memory.write_byte(0xFF00, 0x80);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        cpu.cp(RegisterImplied(A));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cp(RegisterImplied(B));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cp(RegisterImplied(C));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.cp(RegisterImplied(D));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cp(RegisterImplied(E));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cp(MemoryIndirect(HL));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cp(MemoryIndexed(IX, 0));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cp(OctetImmediate(0x04));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn and() {
        let mut cpu = Z80::default();
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0x04;
        cpu.registers[E] = 0x08;
        cpu.memory.write_byte(0x00FF, 0x20);
        cpu.memory.write_byte(0xFF00, 0x10);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        // Set the N flag to ensure that it is cleared.
        cpu.registers.set_flag(Flag::SUBTRACT, true);

        cpu.registers[A] = 0xFF;
        cpu.and(RegisterImplied(A));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0xFF;
        cpu.and(RegisterImplied(B));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        cpu.and(RegisterImplied(C));
        assert_eq!(0x03, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0xFF;
        cpu.and(RegisterImplied(D));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        cpu.and(RegisterImplied(E));
        assert_eq!(0x08, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        cpu.and(MemoryIndirect(HL));
        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        cpu.and(MemoryIndexed(IX, 0));
        assert_eq!(0x20, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        cpu.and(OctetImmediate(0xAA));
        assert_eq!(0xAA, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn or() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0x02;
        cpu.registers[D] = 0x04;
        cpu.registers[E] = 0x08;
        cpu.memory.write_byte(0x00FF, 0x20);
        cpu.memory.write_byte(0xFF00, 0x10);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        // Set the N flag to ensure that it is cleared.
        cpu.registers.set_flag(Flag::SUBTRACT, true);

        cpu.or(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.or(RegisterImplied(B));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.or(RegisterImplied(C));
        assert_eq!(0x03, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.or(RegisterImplied(D));
        assert_eq!(0x07, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.or(RegisterImplied(E));
        assert_eq!(0x0F, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.or(MemoryIndirect(HL));
        assert_eq!(0x1F, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.or(MemoryIndexed(IX, 0));
        assert_eq!(0x3F, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.or(OctetImmediate(0x40));
        assert_eq!(0x7F, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.or(OctetImmediate(0x80));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn xor() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0x07;
        cpu.registers[E] = 0x0F;
        cpu.memory.write_byte(0x00FF, 0x3F);
        cpu.memory.write_byte(0xFF00, 0x1F);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        // Set the N flag to ensure that it is cleared.
        cpu.registers.set_flag(Flag::SUBTRACT, true);

        cpu.xor(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.xor(RegisterImplied(B));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.xor(RegisterImplied(C));
        assert_eq!(0x02, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.xor(RegisterImplied(D));
        assert_eq!(0x05, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.xor(RegisterImplied(E));
        assert_eq!(0x0A, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.xor(MemoryIndirect(HL));
        assert_eq!(0x15, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.xor(MemoryIndexed(IX, 0));
        assert_eq!(0x2A, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.xor(OctetImmediate(0x7F));
        assert_eq!(0x55, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.xor(OctetImmediate(0xFF));
        assert_eq!(0xAA, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn ex_register_pairs() {
        let mut cpu = Z80::default();
        cpu.registers[AF] = 0x0FF0;
        cpu.registers[AF_] = 0xF00F;

        cpu.ex(RegisterPairImplied(AF_), RegisterPairImplied(AF));

        assert_eq!(0xF00F, cpu.registers[AF]);
        assert_eq!(0x0FF0, cpu.registers[AF_]);
    }

    #[test]
    fn ex_memory_indirect_with_overflow() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x0000, 0x0F);
        cpu.memory.write_byte(0xFFFF, 0xF0);
        cpu.registers[SP] = 0xFFFF;
        cpu.registers[HL] = 0xF00F;

        cpu.ex(RegisterPairImplied(HL), MemoryIndirect(SP));

        assert_eq!(0xF0, cpu.memory.read_byte(0x0000));
        assert_eq!(0x0F, cpu.memory.read_byte(0xFFFF));
        assert_eq!(0x0FF0, cpu.registers[HL]);
    }

    #[test]
    fn exx() {
        let mut cpu = Z80::default();
        cpu.registers[BC] = 0x8000;
        cpu.registers[BC_] = 0xF000;
        cpu.registers[DE] = 0x0800;
        cpu.registers[DE_] = 0x0F00;
        cpu.registers[HL] = 0x0080;
        cpu.registers[HL_] = 0x00F0;
        cpu.registers[AF] = 0x0008;
        cpu.registers[AF_] = 0x000F;

        cpu.exx();

        // Ensure that changes have been made to all
        // targeted register pairs.
        assert_eq!(0xF000, cpu.registers[BC]);
        assert_eq!(0x8000, cpu.registers[BC_]);
        assert_eq!(0x0F00, cpu.registers[DE]);
        assert_eq!(0x0800, cpu.registers[DE_]);
        assert_eq!(0x00F0, cpu.registers[HL]);
        assert_eq!(0x0080, cpu.registers[HL_]);

        // Ensure that register pairs that should not be
        // modified, like AF, do not change in value.
        assert_eq!(0x0008, cpu.registers[AF]);
        assert_eq!(0x000F, cpu.registers[AF_]);
    }

    #[test]
    fn jp_unconditional() {
        let mut cpu = Z80::default();
        cpu.registers[PC] = 10;
        cpu.registers[BC] = 0xF00F;

        cpu.jp(RegisterPairImplied(BC), None);

        assert_eq!(0xF00F, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jp_conditional() {
        let mut cpu = Z80::default();
        cpu.registers[PC] = 10;
        cpu.registers[BC] = 0xF00F;

        cpu.jp(
            RegisterPairImplied(BC),
            Some(Condition::FlagNotSet(Flag::CARRY)),
        );

        assert_eq!(0xF00F, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jp_no_op() {
        let mut cpu = Z80::default();
        cpu.registers[PC] = 10;
        cpu.registers[BC] = 0xF00F;

        cpu.jp(
            RegisterPairImplied(BC),
            Some(Condition::FlagSet(Flag::CARRY)),
        );

        assert_eq!(10, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jr() {
        let mut cpu = Z80::default();
        cpu.registers.set_flag(Flag::Z, true);

        cpu.jp(
            ProgramCounterRelative(5),
            Some(Condition::FlagNotSet(Flag::Z)),
        );
        assert_eq!(0, cpu.registers[PC]);
        cpu.jp(ProgramCounterRelative(5), Some(Condition::FlagSet(Flag::Z)));
        assert_eq!(5, cpu.registers[PC]);

        cpu.registers.set_flag(Flag::Z, false);

        cpu.jp(
            ProgramCounterRelative(10),
            Some(Condition::FlagSet(Flag::Z)),
        );
        assert_eq!(5, cpu.registers[PC]);
        cpu.jp(
            ProgramCounterRelative(10),
            Some(Condition::FlagNotSet(Flag::Z)),
        );
        assert_eq!(15, cpu.registers[PC]);

        cpu.registers.set_flag(Flag::C, true);

        cpu.jp(
            ProgramCounterRelative(15),
            Some(Condition::FlagNotSet(Flag::C)),
        );
        assert_eq!(15, cpu.registers[PC]);
        cpu.jp(
            ProgramCounterRelative(15),
            Some(Condition::FlagSet(Flag::C)),
        );
        assert_eq!(30, cpu.registers[PC]);

        cpu.registers.set_flag(Flag::C, false);

        cpu.jp(ProgramCounterRelative(-30), None);
        assert_eq!(0, cpu.registers[PC]);

        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jr_with_overflow() {
        let mut cpu = Z80::default();
        cpu.registers[PC] = 0xFFFE;

        cpu.jp(ProgramCounterRelative(0x10), None);

        assert_eq!(0x000E, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jr_with_underflow() {
        let mut cpu = Z80::default();
        cpu.registers[PC] = 0x0001;

        cpu.jp(ProgramCounterRelative(-0x10), None);

        assert_eq!(0xFFF1, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn daa() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x95;
        cpu.registers[B] = 0x27;

        cpu.add(RegisterImplied(B), RegisterImplied(A));
        cpu.daa();

        assert_eq!(0x22, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sub(RegisterImplied(B));
        cpu.daa();

        assert_eq!(0x95, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::N as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn daa_already_bcd() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x90;

        cpu.daa();

        // Since flags are cleared before the DAA call, and A is
        // already a valid BCD value, only flags are affected.
        assert_eq!(0x90, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F]);
    }

    #[test]
    fn daa_with_overflow() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x90;
        cpu.registers[B] = 0x15;

        cpu.add(RegisterImplied(B), RegisterImplied(A));
        cpu.daa();

        assert_eq!(0x05, cpu.registers[A]);
        assert_eq!(Flag::PV as u8 | Flag::C as u8, cpu.registers[F]);

        cpu.sub(RegisterImplied(B));
        cpu.daa();

        assert_eq!(0x90, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F]
        );
    }

    #[test]
    fn daa_with_carry() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x23;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.daa();

        assert_eq!(0x83, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F]);
    }

    #[test]
    fn djnz() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0;
        cpu.registers[B] = 3;

        while cpu.registers[B] > 1 {
            cpu.djnz(ProgramCounterRelative(1));
            cpu.registers[A] += 1;

            assert_eq!(3 - cpu.registers[B] as u16, cpu.registers[PC]);
            assert_eq!(3 - cpu.registers[B], cpu.registers[A]);
            assert_eq!(0, cpu.registers[F]);
        }

        cpu.djnz(ProgramCounterRelative(1));
        assert_eq!(2, cpu.registers[PC]);
        assert_eq!(2, cpu.registers[A]);
        assert_eq!(0, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn djnz_with_overflow() {
        let mut cpu = Z80::default();
        cpu.registers[B] = 2;
        cpu.registers[PC] = 0xFFFE;

        cpu.djnz(ProgramCounterRelative(5));

        assert_eq!(3, cpu.registers[PC]);
    }

    #[test]
    fn djnz_with_underflow() {
        let mut cpu = Z80::default();
        cpu.registers[B] = 2;
        cpu.registers[PC] = 1;

        cpu.djnz(ProgramCounterRelative(-5));

        assert_eq!(0xFFFC, cpu.registers[PC]);
    }

    #[test]
    fn cpl() {
        let mut cpu = Z80::default();

        // Set Z and N flags to ensure that they are not cleared.
        cpu.registers.set_flag(Flag::Z, true);
        cpu.registers.set_flag(Flag::N, true);

        cpu.cpl();
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpl();
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] += 0xAA;

        // Set the S flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::Z, false);
        cpu.registers.set_flag(Flag::S, true);

        cpu.cpl();
        assert_eq!(0x55, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpl();
        assert_eq!(0xAA, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn scf() {
        let mut cpu = Z80::default();
        cpu.registers.set_flag(Flag::N, true);

        // Set the Z flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::Z, true);

        cpu.scf();
        assert_eq!(Flag::Z as u8 | Flag::C as u8, cpu.registers[F]);

        cpu.registers.set_flag(Flag::Z, false);
        cpu.registers.set_flag(Flag::H, true);

        cpu.scf();
        assert_eq!(Flag::C as u8, cpu.registers[F]);
    }

    #[test]
    fn ccf() {
        let mut cpu = Z80::default();
        cpu.registers.set_flag(Flag::Z, true);
        cpu.registers.set_flag(Flag::C, true);

        cpu.ccf();
        assert_eq!(Flag::Z as u8 | Flag::H as u8, cpu.registers[F]);

        cpu.registers.set_flag(Flag::Z, false);
        cpu.registers.set_flag(Flag::N, true);

        cpu.ccf();
        assert_eq!(Flag::C as u8, cpu.registers[F]);
    }

    #[test]
    fn scf_ccf_bit_flags() {
        // Runs XOR A; CP 0x28, which sets both bit flags while A is 0,
        // followed by the given instructions, and returns the resulting bit flags.
        let run = |variant: Z80Variant, opcodes: &[u8], steps: usize| {
            let mut cpu = Z80::default();
            cpu.variant = variant;
            for (i, byte) in [0xAF, 0xFE, 0x28].iter().chain(opcodes).enumerate() {
                cpu.memory.write_byte(i as u16, *byte);
            }
            for _ in 0..2 + steps {
                cpu.step();
            }
            cpu.registers[F] & (Flag::BIT5 as u8 | Flag::BIT3 as u8)
        };

        for (variant, stable_flags) in [
            (Z80Variant::NMOS, 0x28),
            (Z80Variant::CMOS, 0x28),
            (Z80Variant::NEC, 0x00),
            (Z80Variant::ST, 0x20),
        ] {
            for opcode in [0x37, 0x3F] {
                // The previous instruction modified the flags, so they are copied from A.
                assert_eq!(0x00, run(variant, &[opcode], 1));
                // The previous instruction (NOP) did not modify the flags.
                assert_eq!(stable_flags, run(variant, &[0x00, opcode], 2));
                // A DD or FD prefix acts as a previous instruction that did not modify the flags,
                // per Tony Brewer c. 2026.
                assert_eq!(stable_flags, run(variant, &[0xDD, opcode], 1));
                assert_eq!(stable_flags, run(variant, &[0xFD, opcode], 1));
            }
        }
    }

    #[test]
    fn call_unconditional() {
        let mut cpu = Z80::default();
        cpu.registers[PC] = 0x1234;

        cpu.call(DoubletImmediate(0x020A), None);
        assert_eq!(0x020A, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);

        cpu.call(DoubletImmediate(0x0002), None);
        assert_eq!(0x0002, cpu.registers[PC]);
        assert_eq!(0xFFFC, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn call_conditional() {
        let mut cpu = Z80::default();
        cpu.registers[PC] = 0x1234;
        cpu.registers.set_flag(Flag::SIGN, false);

        // Branch taken.
        cpu.call(
            DoubletImmediate(0x020A),
            Some(Condition::FlagNotSet(Flag::SIGN)),
        );
        assert_eq!(0x020A, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);

        // Branch not taken.
        cpu.call(
            DoubletImmediate(0x0002),
            Some(Condition::FlagSet(Flag::SIGN)),
        );
        assert_eq!(0x020A, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ret_unconditional() {
        let mut cpu = Z80::default();
        cpu.registers[SP] = 0xFFFC;
        cpu.memory.write_byte(0xFFFC, 0x01);
        cpu.memory.write_byte(0xFFFD, 0x02);
        cpu.memory.write_byte(0xFFFE, 0x0F);
        cpu.memory.write_byte(0xFFFF, 0xF0);

        cpu.ret(None);
        assert_eq!(0x0201, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);

        cpu.ret(None);
        assert_eq!(0xF00F, cpu.registers[PC]);
        assert_eq!(0x0000, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ldi() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1000;
        cpu.registers[DE] = 0x2000;
        cpu.registers[BC] = 0x0003;

        cpu.ldi();
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x2001, cpu.registers[DE]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(0x01, cpu.memory.read_byte(0x2000));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.ldi();
        assert_eq!(0x1002, cpu.registers[HL]);
        assert_eq!(0x2002, cpu.registers[DE]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x02, cpu.memory.read_byte(0x2001));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.ldi();
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x2003, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x03, cpu.memory.read_byte(0x2002));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ldir() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1000;
        cpu.registers[DE] = 0x2000;
        cpu.registers[BC] = 0x0003;

        cpu.ldir();
        cpu.ldir();
        cpu.ldir();
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x2003, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x01, cpu.memory.read_byte(0x2000));
        assert_eq!(0x02, cpu.memory.read_byte(0x2001));
        assert_eq!(0x03, cpu.memory.read_byte(0x2002));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ldd() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1002;
        cpu.registers[DE] = 0x2002;
        cpu.registers[BC] = 0x0003;

        cpu.ldd();
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x2001, cpu.registers[DE]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(0x03, cpu.memory.read_byte(0x2002));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.ldd();
        assert_eq!(0x1000, cpu.registers[HL]);
        assert_eq!(0x2000, cpu.registers[DE]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x02, cpu.memory.read_byte(0x2001));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.ldd();
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x1FFF, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x01, cpu.memory.read_byte(0x2000));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn lddr() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1002;
        cpu.registers[DE] = 0x2002;
        cpu.registers[BC] = 0x0003;

        cpu.lddr();
        cpu.lddr();
        cpu.lddr();
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x1FFF, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x01, cpu.memory.read_byte(0x2000));
        assert_eq!(0x02, cpu.memory.read_byte(0x2001));
        assert_eq!(0x03, cpu.memory.read_byte(0x2002));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn cpi() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);
        cpu.memory.write_byte(0x1003, 0x04);

        cpu.registers[HL] = 0x1000;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x03;

        cpu.cpi();
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x0003, cpu.registers[BC]);
        assert_eq!(
            Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        cpu.cpi();
        assert_eq!(0x1002, cpu.registers[HL]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(
            Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpi();
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpi();
        assert_eq!(0x1004, cpu.registers[HL]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn cpir() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);
        cpu.memory.write_byte(0x1003, 0x04);

        cpu.registers[PC] = 0x1000;
        cpu.registers[HL] = 0x1000;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x03;

        cpu.cpir();
        cpu.cpir();
        cpu.cpir();
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x0FFC, cpu.registers[PC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpir();
        assert_eq!(0x1004, cpu.registers[HL]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x0FFC, cpu.registers[PC]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn cpd() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);
        cpu.memory.write_byte(0x1003, 0x04);

        cpu.registers[HL] = 0x1003;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x02;

        cpu.cpd();
        assert_eq!(0x1002, cpu.registers[HL]);
        assert_eq!(0x0003, cpu.registers[BC]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        cpu.cpd();
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpd();
        assert_eq!(0x1000, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpd();
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(
            Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn cpdr() {
        let mut cpu = Z80::default();
        cpu.memory.write_byte(0x1000, 0x01);
        cpu.memory.write_byte(0x1001, 0x02);
        cpu.memory.write_byte(0x1002, 0x03);
        cpu.memory.write_byte(0x1003, 0x04);

        cpu.registers[PC] = 0x1000;
        cpu.registers[HL] = 0x1003;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x02;

        cpu.cpdr();
        cpu.cpdr();
        cpu.cpdr();
        assert_eq!(0x1000, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x0FFC, cpu.registers[PC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.cpdr();
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x0FFC, cpu.registers[PC]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn neg() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;

        cpu.neg();
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0x00;

        cpu.neg();
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0x80;

        cpu.neg();
        assert_eq!(0x80, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0xC0;

        cpu.neg();
        assert_eq!(0x40, cpu.registers[A]);
        assert_eq!(
            Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn sla() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x80;
        cpu.registers[C] = 0xAA;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x7F;
        cpu.registers[HL] = 0x1001;
        cpu.registers[IX] = 0x0FF0;
        cpu.memory.write_byte(0x1001, 0x11);
        cpu.memory.write_byte(0x0FF0, 0x00);

        cpu.sla(RegisterImplied(A));
        assert_eq!(0x02, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sla(RegisterImplied(B));
        assert_eq!(0x00, cpu.registers[B]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sla(RegisterImplied(C));
        assert_eq!(0x54, cpu.registers[C]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sla(RegisterImplied(D));
        assert_eq!(0xFC, cpu.registers[D]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sla(RegisterImplied(E));
        assert_eq!(0xFE, cpu.registers[E]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sla(MemoryIndirect(HL));
        assert_eq!(0x22, cpu.memory.read_byte(cpu.registers[HL]));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sla(MemoryIndexed(IX, 0));
        assert_eq!(0x00, cpu.memory.read_byte(cpu.registers[IX]));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn sra() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x80;
        cpu.registers[C] = 0xAA;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x7F;
        cpu.registers[HL] = 0x1001;
        cpu.registers[IX] = 0x0FF0;
        cpu.memory.write_byte(0x1001, 0x11);
        cpu.memory.write_byte(0x0FF0, 0x00);

        cpu.sra(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sra(RegisterImplied(B));
        assert_eq!(0xC0, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sra(RegisterImplied(C));
        assert_eq!(0xD5, cpu.registers[C]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sra(RegisterImplied(D));
        assert_eq!(0xFF, cpu.registers[D]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sra(RegisterImplied(E));
        assert_eq!(0x3F, cpu.registers[E]);
        assert_eq!(
            Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.sra(MemoryIndirect(HL));
        assert_eq!(0x08, cpu.memory.read_byte(cpu.registers[HL]));
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.sra(MemoryIndexed(IX, 0));
        assert_eq!(0x00, cpu.memory.read_byte(cpu.registers[IX]));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn srl() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x80;
        cpu.registers[C] = 0xAA;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x7F;
        cpu.registers[HL] = 0x1001;
        cpu.registers[IX] = 0x0FF0;
        cpu.memory.write_byte(0x1001, 0x11);
        cpu.memory.write_byte(0x0FF0, 0x00);

        cpu.srl(RegisterImplied(A));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.srl(RegisterImplied(B));
        assert_eq!(0x40, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.srl(RegisterImplied(C));
        assert_eq!(0x55, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.srl(RegisterImplied(D));
        assert_eq!(0x7F, cpu.registers[D]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.srl(RegisterImplied(E));
        assert_eq!(0x3F, cpu.registers[E]);
        assert_eq!(
            Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.srl(MemoryIndirect(HL));
        assert_eq!(0x08, cpu.memory.read_byte(cpu.registers[HL]));
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.srl(MemoryIndexed(IX, 0));
        assert_eq!(0x00, cpu.memory.read_byte(cpu.registers[IX]));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn rld() {
        let mut cpu = Z80::default();
        cpu.registers[A] = 0x14;
        cpu.registers[HL] = 0x1000;
        cpu.memory.write_byte(0x1000, 0x23);

        cpu.rld();
        assert_eq!(0x12, cpu.registers[A]);
        assert_eq!(0x34, cpu.memory.read_byte(0x1000));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFE;
        cpu.memory.write_byte(0x1000, 0x00);

        cpu.rld();
        assert_eq!(0xF0, cpu.registers[A]);
        assert_eq!(0x0E, cpu.memory.read_byte(0x1000));
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0x01;
        cpu.memory.write_byte(0x1000, 0x00);

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        cpu.rld();
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(0x01, cpu.memory.read_byte(0x1000));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn rrd() {
        let mut cpu = Z80::default();
        cpu.registers[HL] = 0x1000;
        cpu.registers[A] = 0x12;
        cpu.memory.write_byte(0x1000, 0x34);

        cpu.rrd();
        assert_eq!(0x14, cpu.registers[A]);
        assert_eq!(0x23, cpu.memory.read_byte(0x1000));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xF0;
        cpu.memory.write_byte(0x1000, 0x0E);

        cpu.rrd();
        assert_eq!(0xFE, cpu.registers[A]);
        assert_eq!(0x00, cpu.memory.read_byte(0x1000));
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0x00;
        cpu.memory.write_byte(0x1000, 0x01);

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        cpu.rrd();
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0x00, cpu.memory.read_byte(0x1000));
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn outi() {
        let mut cpu = Z80::default();
        cpu.registers[C] = 0x23;
        cpu.registers[B] = 0x12;
        cpu.registers[HL] = 0x1000;
        cpu.ports[0x23] = 0x11;
        cpu.memory.write_byte(0x1000, 0x34);

        cpu.outi();
        assert_eq!(0x11, cpu.registers[B]);
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x34, cpu.ports[0x23]);
        assert_eq!(0x34, cpu.memory.read_byte(0x1000));
        // Per Sean Young, official documentation regarding flags for this instruction is incorrect.
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    // TODO: Test the other instructions that use the I/O ports.

    #[test]
    fn rotate_indexed_memory_and_register() {
        let mut cpu = Z80::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.memory.write_byte(0x0FEF, 0x7F);

        cpu.rl(MemoryIndexedAndRegister(IX, -1, B));
        assert_eq!(0xFE, cpu.registers[B]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rr(MemoryIndexedAndRegister(IX, -1, B));
        assert_eq!(0x7F, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.rrc(MemoryIndexedAndRegister(IX, -1, B));
        assert_eq!(0xBF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rr(MemoryIndexedAndRegister(IX, -1, B));
        assert_eq!(0xDF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.rlc(MemoryIndexedAndRegister(IX, -1, B));
        assert_eq!(0xBF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn bit_memory() {
        let mut cpu = Z80::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.registers[HL] = 0xF00F;
        cpu.memory.write_byte(0x0FEF, 0x7F);
        cpu.memory.write_byte(0x0FF0, 0xF7);
        cpu.memory.write_byte(0xF00F, 0x80);
        cpu.memory.write_byte(0xF010, 0x08);

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        cpu.bit(MemoryIndexedBit(IX, -1, 0));
        assert_eq!(
            Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.bit(MemoryIndexedBit(IX, -1, 7));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.bit(MemoryIndirectBit(HL, 0));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.bit(MemoryIndirectBit(HL, 7));
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn set_memory_bit() {
        let mut cpu = Z80::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.registers[HL] = 0xF00F;
        cpu.memory.write_byte(0x0FEF, 0x7F);
        cpu.memory.write_byte(0x0FF0, 0xF7);
        cpu.memory.write_byte(0xF00F, 0x80);
        cpu.memory.write_byte(0xF010, 0x08);

        cpu.set(MemoryIndexedBit(IX, -1, 0));
        assert_eq!(0x7F, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.set(MemoryIndexedBit(IX, -1, 7));
        assert_eq!(0xFF, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.set(MemoryIndirectBit(HL, 0));
        assert_eq!(0x81, cpu.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.set(MemoryIndirectBit(HL, 7));
        assert_eq!(0x81, cpu.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn set_memory_bit_and_register() {
        let mut cpu = Z80::default();
        cpu.registers[B] = 0b1010_1010;
        cpu.registers[IX] = 0x0FF0;
        cpu.memory.write_byte(0x0FEF, 0x7F);
        cpu.memory.write_byte(0x0FF0, 0xF7);

        cpu.set(MemoryIndexedBitAndRegister(IX, -1, 0, B));
        assert_eq!(0x7F, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0x7F, cpu.registers[B]);
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.set(MemoryIndexedBitAndRegister(IX, -1, 7, B));
        assert_eq!(0xFF, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.memory.write_byte(0x0FEF, 0x80);
        cpu.memory.write_byte(0x0FF0, 0x08);

        cpu.set(MemoryIndexedBitAndRegister(IX, -1, 0, B));
        assert_eq!(0x81, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0x81, cpu.registers[B]);
        assert_eq!(0x08, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.set(MemoryIndexedBitAndRegister(IX, -1, 7, B));
        assert_eq!(0x81, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0x81, cpu.registers[B]);
        assert_eq!(0x08, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn res_memory_bit() {
        let mut cpu = Z80::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.registers[HL] = 0xF00F;
        cpu.memory.write_byte(0x0FEF, 0x7F);
        cpu.memory.write_byte(0x0FF0, 0xF7);
        cpu.memory.write_byte(0xF00F, 0x80);
        cpu.memory.write_byte(0xF010, 0x08);

        cpu.res(MemoryIndexedBit(IX, -1, 0));
        assert_eq!(0x7E, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.res(MemoryIndexedBit(IX, -1, 7));
        assert_eq!(0x7E, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.res(MemoryIndirectBit(HL, 0));
        assert_eq!(0x80, cpu.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.res(MemoryIndirectBit(HL, 7));
        assert_eq!(0x00, cpu.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn res_memory_bit_and_register() {
        let mut cpu = Z80::default();
        cpu.registers[B] = 0b1010_1010;
        cpu.registers[IX] = 0x0FF0;
        cpu.memory.write_byte(0x0FEF, 0x7F);
        cpu.memory.write_byte(0x0FF0, 0xF7);

        cpu.res(MemoryIndexedBitAndRegister(IX, -1, 0, B));
        assert_eq!(0x7E, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0x7E, cpu.registers[B]);
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.res(MemoryIndexedBitAndRegister(IX, -1, 7, B));
        assert_eq!(0x7E, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0x7E, cpu.registers[B]);
        assert_eq!(0xF7, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.memory.write_byte(0x0FEF, 0x80);
        cpu.memory.write_byte(0x0FF0, 0x08);

        cpu.res(MemoryIndexedBitAndRegister(IX, -1, 0, B));
        assert_eq!(0x80, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0x80, cpu.registers[B]);
        assert_eq!(0x08, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.res(MemoryIndexedBitAndRegister(IX, -1, 7, B));
        assert_eq!(0x00, cpu.memory.read_byte(0x0FEF));
        assert_eq!(0x00, cpu.registers[B]);
        assert_eq!(0x08, cpu.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }
}

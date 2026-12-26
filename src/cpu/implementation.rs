//! Implements the instructions of a Z80 CPU.

use super::*;
use dez80::instruction::{Condition, Operand::*};
use dez80::register::{RegisterPairType::*, SingleRegisterType::*};

trait ConditionExt {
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

impl Core {
    // Flags

    fn set_sign_flag(&mut self, value: u8) {
        self.registers.set_flag(Flag::SIGN, value & 0b1000_0000 != 0);
        self.flag_state = FlagState::Assigned;
    }

    fn set_zero_flag(&mut self, value: u8) {
        self.registers.set_flag(Flag::ZERO, value == 0);
        self.flag_state = FlagState::Assigned;
    }

    fn set_parity_flag(&mut self, value: u8) {
        self.registers.set_flag(Flag::PARITY, value.count_ones() & 1 == 0);
        self.flag_state = FlagState::Assigned;
    }

    fn set_bit_flags(&mut self, value: u8) {
        self.registers.set_flag(Flag::BIT5, value & 0b0010_0000 != 0);
        self.registers.set_flag(Flag::BIT3, value & 0b0000_1000 != 0);
        self.flag_state = FlagState::Assigned;
    }

    /// Sets the undocumented flags to the bits of the A register. On some models, SCF and CCF combine them with the
    /// flags if the previous instruction did not set any.
    fn set_bit_flags_from_accumulator(&mut self) {
        // Found by Patrik Rak for Zilog's NMOS models, and by David Banks for the others:
        // https://github.com/hoglet67/Z80Decoder/wiki/Unstable-CCF-SCF-Behaviour
        let bit_flags_mask = match self.variant {
            Z80Variant::NMOS | Z80Variant::CMOS if self.flag_state == FlagState::Stable => {
                self.registers[A] | self.registers[F]
            }
            Z80Variant::ST if self.flag_state == FlagState::Stable => {
                // Bit 5 is unchanged. On real hardware, bit 3 is unstable and may also remain set.
                (self.registers[A] & 0b0000_1000) | (self.registers[F] & 0b0010_0000)
            }
            // This is a simplification for the NEC variant if the previous instruction did not set any flags. On real
            // hardware, the bits that are set in A but not in the flags are unstable. On one chip, they are almost
            // always copied at 2 MHz, at random at 3.5 MHz, and rarely at 6 MHz. At about 3.6 MHz, some others copy A,
            // or combine it with the flags by AND or, more rarely, by OR:
            // https://github.com/openMSX/openMSX/issues/595
            // https://github.com/redcode/Z80_XCF_Flavor/issues/2
            _ => self.registers[A],
        };

        self.set_bit_flags(bit_flags_mask);
    }

    /// Sets the flags to those of an addition of two octets.
    fn set_addition_flags(&mut self, a: u8, b: u8, sum: u8, carry: bool) {
        self.set_sign_flag(sum);
        self.set_zero_flag(sum);
        self.set_bit_flags(sum);
        self.registers.set_flag(Flag::HALF_CARRY, (a ^ b ^ sum) & 0x10 != 0);
        self.registers.set_flag(Flag::OVERFLOW, !(a ^ b) & (b ^ sum) & 0x80 != 0);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.registers.set_flag(Flag::CARRY, carry);
    }

    /// Sets the flags to those of a subtraction of an octet, `b`, from another one.
    fn set_subtraction_flags(&mut self, a: u8, b: u8, difference: u8, borrow: bool) {
        self.set_sign_flag(difference);
        self.set_zero_flag(difference);
        self.set_bit_flags(difference);
        self.registers.set_flag(Flag::HALF_CARRY, (a ^ b ^ difference) & 0x10 != 0);
        self.registers.set_flag(Flag::OVERFLOW, (a ^ b) & (a ^ difference) & 0x80 != 0);
        self.registers.set_flag(Flag::SUBTRACT, true);
        self.registers.set_flag(Flag::CARRY, borrow);
    }

    /// Sets the flags to those of a logical operation or of a rotation, except for the carry flag.
    fn set_logic_flags(&mut self, value: u8) {
        self.set_sign_flag(value);
        self.set_zero_flag(value);
        self.set_parity_flag(value);
        self.set_bit_flags(value);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
    }

    /// Sets the flags to those of a block I/O instruction. The carry, half-carry and parity flags depend on the sum of
    /// the value that it transferred and of `addend`, which is the updated L register for outputs, C + 1 for INI, and
    /// C - 1 for IND (The Undocumented Z80 Documented, section 4.3).
    fn set_block_io_flags(&mut self, value: u8, addend: u8) {
        self.set_zero_flag(self.registers[B]);
        self.set_sign_flag(self.registers[B]);
        self.set_bit_flags(self.registers[B]);

        let (sum, overflow) = value.overflowing_add(addend);
        self.registers.set_flag(Flag::SUBTRACT, value & 0b1000_0000 != 0);
        self.registers.set_flag(Flag::CARRY, overflow);
        self.registers.set_flag(Flag::HALF_CARRY, overflow);
        self.set_parity_flag((sum & 0b0000_0111) ^ self.registers[B]);
    }

    // Operands

    /// Returns the address of an operand in memory.
    fn memory_address(&self, operand: Operand) -> u16 {
        match operand {
            MemoryDirect(address) => address,
            MemoryIndirect(reg) | MemoryIndirectBit(reg, _) => self.registers[reg],
            MemoryIndexed(reg, idx)
            | MemoryIndexedAndRegister(reg, idx, _)
            | MemoryIndexedBit(reg, idx, _)
            | MemoryIndexedBitAndRegister(reg, idx, _, _) => {
                self.registers[reg].wrapping_add_signed(idx.into())
            }
            _ => unimplemented!(),
        }
    }

    /// Returns the address of an I/O port. Although only the lower half is documented to hold the port number,
    /// the CPU outputs the A register in the upper half if the port is an immediate value, or B if it is in C.
    fn port_address(&self, operand: Operand) -> u16 {
        match operand {
            PortDirect(port) => u16::from_be_bytes([self.registers[A], port]),
            PortIndirect(reg) => self.registers[reg.to_register_pair_type().0],
            _ => unimplemented!(),
        }
    }

    async fn read_octet(&mut self, operand: Operand) -> u8 {
        match operand {
            OctetImmediate(val) | OctetImplied(val) => val,
            DoubletImmediate(val) => val as u8,
            RegisterImplied(reg) => self.registers[reg],
            RegisterImpliedBit(reg, bit) => self.registers[reg] & (1 << bit),
            RegisterPairImplied(reg) => self.registers[reg] as u8,
            MemoryIndirect(_) | MemoryIndexed(_, _) | MemoryIndexedAndRegister(_, _, _) => {
                self.memory_read_cycle(self.memory_address(operand)).await
            }
            MemoryIndirectBit(_, bit)
            | MemoryIndexedBit(_, _, bit)
            | MemoryIndexedBitAndRegister(_, _, bit, _) => {
                let byte = self.memory_read_cycle(self.memory_address(operand)).await;
                // The read cycle takes 4 clock cycles (UM008011-0816, p. 245).
                self.extend_machine_cycle(1).await;
                byte & (1 << bit)
            }
            MemoryDirect(_) | PortDirect(_) | PortIndirect(_) | ProgramCounterRelative(_) => {
                unimplemented!()
            }
        }
    }

    /// Reads the octet that a read-modify-write instruction acts on. If it is in memory, the read cycle takes 4 clock
    /// cycles.
    async fn read_octet_to_modify(&mut self, operand: Operand) -> u8 {
        let value = self.read_octet(operand).await;
        if !matches!(operand, RegisterImplied(_)) {
            self.extend_machine_cycle(1).await;
        }
        value
    }

    fn read_doublet(&self, operand: Operand) -> u16 {
        match operand {
            DoubletImmediate(val) => val,
            RegisterPairImplied(reg) => self.registers[reg],
            ProgramCounterRelative(val) => self.registers[PC].wrapping_add(val as u16),
            _ => unimplemented!(),
        }
    }

    async fn write_octet(&mut self, operand: Operand, value: u8) {
        match operand {
            RegisterImplied(reg) => self.registers[reg] = value,
            RegisterImpliedBit(reg, bit) => {
                if value != 0 {
                    self.registers[reg] |= 1 << bit
                } else {
                    self.registers[reg] &= !(1 << bit)
                }
            }
            RegisterPairImplied(reg) => self.registers[reg] = value.into(),
            MemoryIndirect(_) | MemoryIndexed(_, _) => {
                self.memory_write_cycle(self.memory_address(operand), value).await;
            }
            MemoryIndexedAndRegister(_, _, reg) => {
                self.memory_write_cycle(self.memory_address(operand), value).await;
                self.registers[reg] = value;
            }
            MemoryIndirectBit(_, bit)
            | MemoryIndexedBit(_, _, bit)
            | MemoryIndexedBitAndRegister(_, _, bit, _) => {
                // This is a read-modify-write operation, whose read cycle takes 4 clock cycles (UM008011-0816, p. 253).
                let address = self.memory_address(operand);
                let byte = self.memory_read_cycle(address).await;
                self.extend_machine_cycle(1).await;
                let new_value = if value != 0 { byte | (1 << bit) } else { byte & !(1 << bit) };
                self.memory_write_cycle(address, new_value).await;

                if let MemoryIndexedBitAndRegister(_, _, _, reg) = operand {
                    self.registers[reg] = new_value;
                }
            }
            MemoryDirect(_)
            | PortDirect(_)
            | PortIndirect(_)
            | OctetImmediate(_)
            | OctetImplied(_)
            | DoubletImmediate(_)
            | ProgramCounterRelative(_) => {
                unimplemented!()
            }
        }
    }

    // Instruction fetches

    /// Fetches an opcode from memory, or from the interrupting device during an interrupt response.
    pub(super) async fn fetch_opcode(&mut self) -> u8 {
        if self.int_ack {
            let opcode = self.m1_cycle().await;

            return match self.interrupt_mode {
                // This is the low byte of the interrupt vector rather than an opcode in mode 2.
                0 | 2 => opcode,
                1 => 0xFF, // RST 0x38
                _ => unimplemented!("invalid interrupt mode {}", self.interrupt_mode),
            };
        }

        // A reset that begins during the fetch turns HALT off before it aborts the instruction.
        let is_halted = self.pins.halt.get();
        let opcode = self.m1_cycle().await;

        if is_halted || self.nmi_ack {
            // While the CPU is halted, and during an NMI response, opcodes are fetched but ignored.
            0x00
        } else {
            self.registers[PC] = self.registers[PC].wrapping_add(1);
            opcode
        }
    }

    /// Fetches an operand with a memory read cycle, during which WZ is set to the effective address, if there is one.
    /// In interrupt mode 0, PC is not incremented, and the interrupting device is expected to use the data bus in place
    /// of memory.
    pub(super) async fn fetch_operand(&mut self, effective_address: Option<u16>) -> u8 {
        let pc = self.registers[PC];
        let operand = match effective_address {
            Some(address) => self.load_effective_address(address, Some(pc)).await,
            None => self.memory_read_cycle(pc).await,
        };

        if !self.int_ack {
            self.registers[PC] = pc.wrapping_add(1);
        }
        operand
    }

    // Repetition of block instructions

    /// Repeats a block instruction by reverting PC to its start, in a 5T internal machine cycle.
    async fn repeat_block_instruction(&mut self) {
        self.internal_cycle(2).await;
        self.registers[PC] = self.registers[PC].wrapping_sub(2);
        self.registers[WZ] = self.registers[PC].wrapping_add(1);
        self.extend_machine_cycle(3).await;
        // Per David Banks, bit flags are copied from the high byte of PC during this process.
        self.set_bit_flags((self.registers[PC] >> 8) as u8);
    }

    /// Repeats a block I/O instruction, which also changes its half-carry and parity flags.
    async fn repeat_block_io_instruction(&mut self) {
        self.repeat_block_instruction().await;

        // Per David Banks, these flags are set according to the B register and to the flags out of the instruction.
        let b = self.registers[B];
        let (parity, half_carry) = if !self.registers.flag(Flag::CARRY) {
            (b, self.registers.flag(Flag::HALF_CARRY))
        } else if self.registers.flag(Flag::SUBTRACT) {
            (b.wrapping_sub(1), b & 0b0000_1111 == 0b0000)
        } else {
            (b.wrapping_add(1), b & 0b0000_1111 == 0b1111)
        };
        let parity_mask = !self.registers.flag(Flag::PARITY) as u8;
        self.set_parity_flag(parity_mask ^ parity & 0b0111);
        self.registers.set_flag(Flag::HALF_CARRY, half_carry);
    }

    // Operation implementations
    // Based largely on MAME
    // Timings based on the Z80 CPU User Manual of Zilog (UM008011-0816), the Z80 Processor Technical Manual of Mostek
    // (MK3880), the traces of a real Z80 by Goran Devic (https://baltazarstudios.com/arduino-zilog-z80/), and those of
    // a simulated one by Andre Weissflog (https://floooh.github.io/2021/12/06/z80-instruction-timing.html).

    pub(super) fn nop(&self) {}

    pub(super) async fn ld(&mut self, source: Operand, destination: Operand) {
        // The address of a direct memory operand is loaded into WZ. As with an address in BC or DE, it is then replaced
        // with the next one.
        if let (MemoryDirect(address), _) | (_, MemoryDirect(address)) = (source, destination) {
            self.registers[WZ] = address;
        }

        match (source, destination) {
            (RegisterImplied(I | R), RegisterImplied(A)) => {
                // Extend the machine cycle by 1 clock cycle.
                // In this case, the write occurs overlapped with the following M1 cycle, so
                // this is too early, but since we are between refresh cycles, the values are
                // stable and exact timing is not important.
                self.extend_machine_cycle(1).await;
                let value = self.read_octet(source).await;
                self.write_octet(destination, value).await;
                self.set_logic_flags(value);
                // Normally, IFF2 (temporary storage for the interrupts enabled flip-flop) is copied
                // to the P/V flag with the LD A,I and LD A,R instructions, but on NMOS and some ST models,
                // the flag is reset if a maskable interrupt is accepted, since IFF2 is cleared at the same time.
                // Non-maskable interrupts have priority over maskable ones, and do not affect IFF2.
                // Although we set flags before accepting interrupts, their requests have already been
                // sampled by the time that we reach this operation, so we can rely on them to determine
                // whether or not one will be accepted at the end of this cycle.
                let parity = match self.variant {
                    // Zilog fixed the flag on its later CMOS models by not accepting maskable interrupts after
                    // these instructions, in the same way as after EI and DI. Andrey Titov found that a block
                    // of them is never interrupted on the Z84C0006PEC, Z84C0010PEC and Z84C0020PEC, and others
                    // reproduced it with the same speed test, where the whole INT pulse goes by unnoticed:
                    // https://github.com/dr-Titus/z80-silicon-rtl/issues/3
                    // https://spectrumcomputing.co.uk/forums/viewtopic.php?t=15645
                    // That the delay lasts for a single instruction, and does not apply to non-maskable
                    // interrupts, is assumed from EI. Other CMOS models differ: according to the same tests,
                    // those of Toshiba accept the interrupt and reset the flag, and David Banks observed that the
                    // NEC µPD70008AC accepts it with the flag set (https://github.com/redcode/Z80/wiki/Z80-INT-Skip).
                    Z80Variant::CMOS => {
                        self.int = false;
                        self.iff2
                    }
                    Z80Variant::NMOS | Z80Variant::NEC | Z80Variant::ST => {
                        self.iff2 && !(self.int && !self.nmi)
                    }
                };
                self.registers.set_flag(Flag::PV, parity);
            }
            (RegisterImplied(A), RegisterImplied(I | R)) => {
                let value = self.read_octet(source).await;
                self.write_octet(destination, value).await;
                // Extend the machine cycle by 1 clock cycle.
                // In this case, the write occurs prior to the cycle extension.
                self.extend_machine_cycle(1).await;
            }
            (DoubletImmediate(value), RegisterPairImplied(pair)) => self.registers[pair] = value,
            (RegisterPairImplied(source), RegisterPairImplied(destination)) => {
                // Extend the machine cycle by 2 clock cycles.
                // The write occurs with the falling edge of the first extension cycle.
                self.extend_machine_cycle(1).await;
                self.registers[destination] = self.registers[source];
                self.extend_machine_cycle(1).await;
            }
            (_, RegisterPairImplied(pair)) => {
                let (high, low) = pair.to_single_register_types();
                let address = self.memory_address(source);
                self.begin_memory_read_cycle(address).await;
                self.registers[WZ] = address.wrapping_add(1);
                self.registers[low] = self.finish_memory_cycle().await;
                self.registers[high] = self.memory_read_cycle(address.wrapping_add(1)).await;
            }
            (RegisterPairImplied(pair), _) => {
                let [low, high] = self.registers[pair].to_le_bytes();
                let address = self.memory_address(destination);
                self.begin_memory_write_cycle(address, low).await;
                self.registers[WZ] = address.wrapping_add(1);
                self.finish_memory_cycle().await;
                self.memory_write_cycle(address.wrapping_add(1), high).await;
            }
            (MemoryDirect(_) | MemoryIndirect(BC | DE), RegisterImplied(A)) => {
                let address = self.memory_address(source);
                self.begin_memory_read_cycle(address).await;
                self.registers[WZ] = address.wrapping_add(1);
                self.registers[A] = self.finish_memory_cycle().await;
            }
            (RegisterImplied(A), MemoryDirect(_) | MemoryIndirect(BC | DE)) => {
                let address = self.memory_address(destination);
                self.begin_memory_write_cycle(address, self.registers[A]).await;
                self.registers[WZ] = address.wrapping_add(1);
                self.finish_memory_cycle().await;
                // The A register replaces the high octet of the address.
                self.registers[W] = self.registers[A];
            }
            _ => {
                let value = self.read_octet(source).await;
                self.write_octet(destination, value).await;
            }
        }
    }

    pub(super) async fn inc(&mut self, destination: Operand) {
        if let RegisterPairImplied(pair) = destination {
            // Extend the machine cycle by 2 clock cycles.
            // The write occurs with the falling edge of the first extension cycle.
            self.extend_machine_cycle(1).await;
            self.registers[pair] = self.registers[pair].wrapping_add(1);
            self.extend_machine_cycle(1).await;
            return;
        }

        let value = self.read_octet_to_modify(destination).await;
        let sum = value.wrapping_add(1);
        self.write_octet(destination, sum).await;
        // The carry flag is not affected.
        self.set_addition_flags(value, 1, sum, self.registers.flag(Flag::CARRY));
    }

    pub(super) async fn dec(&mut self, destination: Operand) {
        if let RegisterPairImplied(pair) = destination {
            // Extend the machine cycle by 2 clock cycles, as in INC.
            self.extend_machine_cycle(1).await;
            self.registers[pair] = self.registers[pair].wrapping_sub(1);
            self.extend_machine_cycle(1).await;
            return;
        }

        let value = self.read_octet_to_modify(destination).await;
        let difference = value.wrapping_sub(1);
        self.write_octet(destination, difference).await;
        // The carry flag is not affected.
        self.set_subtraction_flags(value, 1, difference, self.registers.flag(Flag::CARRY));
    }

    pub(super) fn rla(&mut self) {
        let current_value = self.registers[A];
        let current_carry = self.registers.flag(Flag::CARRY);
        let new_value = current_value << 1 | current_carry as u8;
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, (current_value >> 7) != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub(super) async fn rl(&mut self, destination: Operand) {
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = current_value << 1 | self.registers.flag(Flag::CARRY) as u8;
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, (current_value >> 7) != 0);
    }

    pub(super) fn rlca(&mut self) {
        let current_value = self.registers[A];
        let new_value = current_value.rotate_left(1);
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, new_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub(super) async fn rlc(&mut self, destination: Operand) {
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = current_value.rotate_left(1);
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, new_value & 1 != 0);
    }

    pub(super) fn rra(&mut self) {
        let current_value = self.registers[A];
        let current_carry = self.registers.flag(Flag::CARRY);
        let new_value = current_value >> 1 | ((current_carry as u8) << 7);
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub(super) async fn rr(&mut self, destination: Operand) {
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = current_value >> 1 | (self.registers.flag(Flag::CARRY) as u8) << 7;
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
    }

    pub(super) fn rrca(&mut self) {
        let current_value = self.registers[A];
        let new_value = current_value.rotate_right(1);
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);
        self.set_bit_flags(new_value);
    }

    pub(super) async fn rrc(&mut self, destination: Operand) {
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = current_value.rotate_right(1);
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
    }

    pub(super) async fn sla(&mut self, destination: Operand) {
        // SLA: bit 0 is left unset after shifting
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = current_value << 1;
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, (current_value >> 7) != 0);
    }

    pub(super) async fn sll(&mut self, destination: Operand) {
        // SLL: bit 0 is set after shifting
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = (current_value << 1) | 1;
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, (current_value >> 7) != 0);
    }

    pub(super) async fn sra(&mut self, destination: Operand) {
        // SRA: bit 7 is restored to its previous value after shifting
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = (current_value >> 1) | (current_value & 0b1000_0000);
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
    }

    pub(super) async fn srl(&mut self, destination: Operand) {
        // SRL: bit 7 is left unset after shifting
        let current_value = self.read_octet_to_modify(destination).await;
        let new_value = current_value >> 1;
        self.write_octet(destination, new_value).await;

        self.set_logic_flags(new_value);
        self.registers.set_flag(Flag::CARRY, current_value & 1 != 0);
    }

    pub(super) async fn ex(&mut self, source: Operand, destination: Operand) {
        let RegisterPairImplied(pair) = source else { unimplemented!() };

        match destination {
            MemoryIndirect(SP) => {
                let address = self.registers[SP];
                let next_address = address.wrapping_add(1);
                let [low, high] = self.registers[pair].to_le_bytes();

                // The value read from memory goes through WZ.
                self.begin_memory_read_cycle(address).await;
                self.registers[WZ] = next_address;
                self.registers[Z] = self.finish_memory_cycle().await;
                self.registers[W] = self.memory_read_cycle(next_address).await;
                // Extend the machine cycle by 1 clock cycle, during which SP is incremented to write the high byte.
                self.extend_machine_cycle(1).await;
                self.registers[SP] = next_address;
                // SP is decremented back to its original value to write the low byte.
                self.begin_memory_write_cycle(next_address, high).await;
                self.registers[SP] = address;
                self.finish_memory_cycle().await;
                self.memory_write_cycle(address, low).await;
                // Extend the final machine cycle by 2 clock cycles, during which the register pair is written.
                self.extend_machine_cycle(1).await;
                self.registers[pair] = self.registers[WZ];
                self.extend_machine_cycle(1).await;
            }
            RegisterPairImplied(other) => {
                let value = self.registers[pair];
                self.registers[pair] = self.registers[other];
                self.registers[other] = value;
            }
            _ => unimplemented!(),
        }
    }

    pub(super) async fn exx(&mut self) {
        self.ex(RegisterPairImplied(BC_), RegisterPairImplied(BC)).await;
        self.ex(RegisterPairImplied(DE_), RegisterPairImplied(DE)).await;
        self.ex(RegisterPairImplied(HL_), RegisterPairImplied(HL)).await;
    }

    pub(super) async fn add(&mut self, source: Operand, destination: Operand) {
        if let RegisterPairImplied(pair) = destination {
            let (a, b) = (self.registers[pair], self.read_doublet(source));
            let (sum, carry) = a.overflowing_add(b);
            let (high, low) = pair.to_single_register_types();

            // Split the octet operations across two internal machine cycles
            // of 4 and 3 clock cycles, respectively.
            self.internal_cycle(2).await;
            self.registers[WZ] = a.wrapping_add(1); // timing based on SBC/ADC netlist simulation
            self.extend_machine_cycle(1).await;
            self.registers[low] = sum as u8;
            self.extend_machine_cycle(1).await;

            self.internal_cycle(3).await;
            self.registers[high] = (sum >> 8) as u8;

            // Unlike ADC, this does not affect the sign, zero and overflow flags.
            self.registers.set_flag(Flag::HALF_CARRY, (a ^ b ^ sum) & 0x1000 != 0);
            self.registers.set_flag(Flag::SUBTRACT, false);
            self.registers.set_flag(Flag::CARRY, carry);
            self.set_bit_flags((sum >> 8) as u8);
        } else {
            let (a, b) = (self.read_octet(destination).await, self.read_octet(source).await);
            let (sum, carry) = a.overflowing_add(b);
            self.write_octet(destination, sum).await;
            self.set_addition_flags(a, b, sum, carry);
        }
    }

    pub(super) async fn adc(&mut self, source: Operand, destination: Operand) {
        let carry = self.registers.flag(Flag::CARRY);
        if let RegisterPairImplied(pair) = destination {
            let (a, b) = (self.registers[pair], self.read_doublet(source));
            let (sum, carry) = a.carrying_add(b, carry);
            let (high, low) = pair.to_single_register_types();

            // Split the octet operations as in ADD.
            self.internal_cycle(2).await;
            self.registers[WZ] = a.wrapping_add(1);
            self.extend_machine_cycle(1).await;
            self.registers[low] = sum as u8;
            self.extend_machine_cycle(1).await;

            self.internal_cycle(3).await;
            self.registers[high] = (sum >> 8) as u8;

            // The flags are those of the high octets, except for the zero flag.
            let [a, b, high] = [a, b, sum].map(|value| (value >> 8) as u8);
            self.set_addition_flags(a, b, high, carry);
            self.registers.set_flag(Flag::ZERO, sum == 0);
        } else {
            let (a, b) = (self.read_octet(destination).await, self.read_octet(source).await);
            let (sum, carry) = a.carrying_add(b, carry);
            self.write_octet(destination, sum).await;
            self.set_addition_flags(a, b, sum, carry);
        }
    }

    pub(super) async fn sub(&mut self, source: Operand) {
        // Unlike SBC, the destination is always implied to be the A register.
        let (a, b) = (self.registers[A], self.read_octet(source).await);
        let (difference, borrow) = a.overflowing_sub(b);
        self.registers[A] = difference;
        self.set_subtraction_flags(a, b, difference, borrow);
    }

    pub(super) async fn sbc(&mut self, source: Operand, destination: Operand) {
        let borrow = self.registers.flag(Flag::CARRY);
        if let RegisterPairImplied(pair) = destination {
            let (a, b) = (self.registers[pair], self.read_doublet(source));
            let (difference, borrow) = a.borrowing_sub(b, borrow);
            let (high, low) = pair.to_single_register_types();

            // Split the octet operations as in ADD.
            self.internal_cycle(2).await;
            self.registers[WZ] = a.wrapping_add(1);
            self.extend_machine_cycle(1).await;
            self.registers[low] = difference as u8;
            self.extend_machine_cycle(1).await;

            self.internal_cycle(3).await;
            self.registers[high] = (difference >> 8) as u8;

            // The flags are those of the high octets, except for the zero flag.
            let [a, b, high] = [a, b, difference].map(|value| (value >> 8) as u8);
            self.set_subtraction_flags(a, b, high, borrow);
            self.registers.set_flag(Flag::ZERO, difference == 0);
        } else {
            let (a, b) = (self.read_octet(destination).await, self.read_octet(source).await);
            let (difference, borrow) = a.borrowing_sub(b, borrow);
            self.write_octet(destination, difference).await;
            self.set_subtraction_flags(a, b, difference, borrow);
        }
    }

    pub(super) async fn and(&mut self, source: Operand) {
        let value = self.read_octet(source).await;
        self.registers[A] &= value;
        self.set_logic_flags(self.registers[A]);
        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.registers.set_flag(Flag::CARRY, false);
    }

    pub(super) async fn or(&mut self, source: Operand) {
        let value = self.read_octet(source).await;
        self.registers[A] |= value;
        self.set_logic_flags(self.registers[A]);
        self.registers.set_flag(Flag::CARRY, false);
    }

    pub(super) async fn xor(&mut self, source: Operand) {
        let value = self.read_octet(source).await;
        self.registers[A] ^= value;
        self.set_logic_flags(self.registers[A]);
        self.registers.set_flag(Flag::CARRY, false);
    }

    pub(super) async fn cp(&mut self, source: Operand) {
        let (a, b) = (self.registers[A], self.read_octet(source).await);
        let (difference, borrow) = a.overflowing_sub(b);
        self.set_subtraction_flags(a, b, difference, borrow);
        // The undocumented flags are those of the operand rather than of the result.
        self.set_bit_flags(b);
    }

    pub(super) fn cpl(&mut self) {
        let current_value = self.registers[A];
        let new_value = current_value ^ 0xFF;
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::HALF_CARRY, true);
        self.registers.set_flag(Flag::SUBTRACT, true);
        self.set_bit_flags(new_value);
    }

    pub(super) async fn jp(&mut self, source: Operand, condition: Option<Condition>) {
        let value = self.read_doublet(source);

        // Per Stanislav Lomakin and Vladimir Kladov c. 2006, the target address of an absolute jump is set
        // in WZ whether or not the condition is met, and WZ is unaffected if the address is in a register.
        if let DoubletImmediate(_) = source {
            self.registers[WZ] = value;
        }

        if let Some(condition) = condition {
            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        if let ProgramCounterRelative(_) = source {
            self.load_effective_address(value, None).await;
        }

        self.registers[PC] = value;
    }

    pub(super) async fn djnz(&mut self, source: Operand) {
        // B was decremented before the operand was fetched.
        if self.registers[B] != 0 {
            self.jp(source, None).await;
        }
    }

    pub(super) fn daa(&mut self) {
        let current_value = self.registers[A];
        let carry = current_value > 0x99 || self.registers.flag(Flag::CARRY);

        let mut correction = 0x00;
        if current_value & 0x0F > 0x09 || self.registers.flag(Flag::HALF_CARRY) {
            correction |= 0x06;
        }
        if carry {
            correction |= 0x60;
        }
        let new_value = if self.registers.flag(Flag::SUBTRACT) {
            current_value.wrapping_sub(correction)
        } else {
            current_value.wrapping_add(correction)
        };
        self.registers[A] = new_value;

        self.registers.set_flag(Flag::CARRY, carry);
        self.registers.set_flag(
            Flag::HALF_CARRY,
            (current_value ^ new_value) & (Flag::HALF_CARRY as u8) != 0,
        );
        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        self.set_parity_flag(new_value);
        self.set_bit_flags(new_value);
    }

    pub(super) fn scf(&mut self) {
        self.registers.set_flag(Flag::CARRY, true);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.set_bit_flags_from_accumulator();
    }

    pub(super) fn ccf(&mut self) {
        let current_carry = self.registers.flag(Flag::CARRY);
        self.registers.set_flag(Flag::HALF_CARRY, current_carry);
        self.registers.set_flag(Flag::CARRY, !current_carry);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.set_bit_flags_from_accumulator();
    }

    pub(super) fn halt(&mut self) {
        // This sends the CPU into an infinite loop by signaling to the decoder via
        // the HALT line that NOPs should be decoded instead of the memory at PC.
        self.pins.halt.set(true);
    }

    pub(super) async fn push(&mut self, source: Operand) {
        // Extend the machine cycle by 1 clock cycle, during which SP is decremented.
        self.extend_machine_cycle(1).await;
        self.registers[SP] = self.registers[SP].wrapping_sub(1);
        let [low, high] = self.read_doublet(source).to_le_bytes();

        // Unlike most memory write operations, the high byte is written
        // first, as SP is decremented with each byte.
        self.begin_memory_write_cycle(self.registers[SP], high).await;
        self.registers[SP] = self.registers[SP].wrapping_sub(1);
        self.finish_memory_cycle().await;
        self.memory_write_cycle(self.registers[SP], low).await;
    }

    pub(super) async fn pop(&mut self, destination: Operand) {
        let RegisterPairImplied(pair) = destination else { unimplemented!() };
        let (high, low) = pair.to_single_register_types();

        for register in [low, high] {
            self.begin_memory_read_cycle(self.registers[SP]).await;
            self.registers[SP] = self.registers[SP].wrapping_add(1);
            self.registers[register] = self.finish_memory_cycle().await;
        }
    }

    pub(super) async fn rst(&mut self, address: u8) {
        self.call(DoubletImmediate(address.into()), None).await;
    }

    pub(super) async fn call(&mut self, source: Operand, condition: Option<Condition>) {
        let new_value = self.read_doublet(source);
        self.registers[WZ] = new_value;

        if let Some(condition) = condition {
            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        self.push(RegisterPairImplied(PC)).await;
        self.registers[PC] = new_value;
    }

    pub(super) async fn ret(&mut self, condition: Option<Condition>) {
        if let Some(condition) = condition {
            // Extend the machine cycle by 1 clock cycle,
            // during which the condition is evaluated.
            self.extend_machine_cycle(1).await;

            if !condition.evaluate(&self.registers) {
                return;
            }
        }

        self.pop(RegisterPairImplied(WZ)).await;
        self.registers[PC] = self.registers[WZ];
    }

    pub(super) async fn r#in(&mut self, source: Operand, destination: Option<Operand>) {
        let address = self.port_address(source);
        if let PortDirect(_) = source {
            self.registers[WZ] = address;
        }

        // Per Manuel Sainz de Baranda y Goñi, the increment was confirmed to carry over to the high byte.
        self.begin_io_read_cycle(address).await;
        self.registers[WZ] = address.wrapping_add(1);
        let port_value = self.finish_io_cycle().await;
        if let Some(destination) = destination {
            self.write_octet(destination, port_value).await;
        }

        // Per The Undocumented Z80 Documented,
        // flags are untouched for the IN A,(n) variant.
        if let PortIndirect(_) = source {
            self.set_logic_flags(port_value);
        }
    }

    pub(super) async fn out(&mut self, source: Operand, destination: Operand) {
        let address = self.port_address(destination);
        let value = match (source, self.variant) {
            // According to MAME documentation:
            // "OUT (C),0 outputs 0 on NMOS Z80, $FF on CMOS Z80".
            // Several NEC µPD780C-1 were measured to do the former: https://github.com/openMSX/openMSX/issues/595
            (OctetImplied(0), Z80Variant::CMOS | Z80Variant::ST) => 0xFF,
            _ => self.read_octet(source).await,
        };

        if let PortDirect(port) = destination {
            self.registers[WZ] = address;
            self.begin_io_write_cycle(address, value).await;
            // Unlike in IN A,(n), the increment does not carry over to the high byte.
            self.registers[Z] = port.wrapping_add(1);
        } else {
            self.begin_io_write_cycle(address, value).await;
            self.registers[WZ] = address.wrapping_add(1);
        }
        self.finish_io_cycle().await;
    }

    pub(super) fn di(&mut self) {
        // Maskable interrupts are not accepted at the end of DI and EI (The Undocumented Z80 Documented, section 5.5),
        // so discard the request that was sampled during this machine cycle. Technically, both instructions load IFF1
        // and IFF2 during T1 of the following M1 cycle, according to the Visual 6502 project's netlist:
        // https://github.com/hoglet67/Z80Decoder/wiki/NMI-during-EI-Anomaly
        self.int = false;
        self.iff1 = false;
        self.iff2 = false;
    }

    pub(super) fn ei(&mut self) {
        // Maskable interrupts are only accepted from the end of the following instruction on, which allows a service
        // routine to return first (UM008011-0816, p. 18).
        self.int = false;
        self.iff1 = true;
        self.iff2 = true;
    }

    pub(super) fn im(&mut self, mode: u8) {
        self.interrupt_mode = mode;
    }

    pub(super) async fn neg(&mut self) {
        let a_value = self.registers[A];
        self.registers[A] = 0;
        self.sub(OctetImmediate(a_value)).await;
    }

    pub(super) async fn bit(&mut self, destination: Operand) {
        let bit_value = self.read_octet(destination).await;
        self.set_logic_flags(bit_value);
        self.registers.set_flag(Flag::HALF_CARRY, true);

        // The undocumented flags do not come from the tested bit, but from the whole register, or from the high byte of
        // WZ for operands in memory. If they are indexed, this is their effective address, as described in
        // The Undocumented Z80 Documented.
        self.set_bit_flags(match destination {
            RegisterImpliedBit(reg, _) => self.registers[reg],
            _ => self.registers[W],
        });
    }

    pub(super) async fn res(&mut self, destination: Operand) {
        self.write_octet(destination, 0).await;
    }

    pub(super) async fn set(&mut self, destination: Operand) {
        self.write_octet(destination, 1).await;
    }

    pub(super) async fn reti(&mut self) {
        // The devices that keep track of the interrupts in service, such as Zilog's peripherals, recognize this
        // instruction by themselves when it is fetched (UM008011-0816, p. 60). The CPU does the same as for RETN.
        self.retn().await;
    }

    pub(super) async fn retn(&mut self) {
        self.pop(RegisterPairImplied(WZ)).await;
        self.registers[PC] = self.registers[WZ];
        // If this enables maskable interrupts, they are only accepted from the end of the following instruction on, as
        // the INT line was already sampled: https://github.com/redcode/Z80/wiki/Interrupts
        self.iff1 = self.iff2;
    }

    pub(super) async fn rld(&mut self) {
        let address = self.registers[HL];
        let mem_value = self.memory_read_cycle(address).await;

        // Computations are performed in a 4T internal machine cycle.
        self.internal_cycle(4).await;
        self.begin_memory_write_cycle(address, mem_value << 4 | self.registers[A] & 0x0F).await;
        self.registers[WZ] = address.wrapping_add(1);
        self.finish_memory_cycle().await;

        self.registers[A] = self.registers[A] & 0xF0 | mem_value >> 4;

        self.set_logic_flags(self.registers[A]);
    }

    pub(super) async fn rrd(&mut self) {
        let address = self.registers[HL];
        let mem_value = self.memory_read_cycle(address).await;

        // Computations are performed in a 4T internal machine cycle.
        self.internal_cycle(4).await;
        self.begin_memory_write_cycle(address, mem_value >> 4 | self.registers[A] << 4).await;
        self.registers[WZ] = address.wrapping_add(1);
        self.finish_memory_cycle().await;

        self.registers[A] = self.registers[A] & 0xF0 | mem_value & 0x0F;

        self.set_logic_flags(self.registers[A]);
    }

    pub(super) async fn outd(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.extend_machine_cycle(1).await;

        self.registers[B] = self.registers[B].wrapping_sub(1);

        self.begin_memory_read_cycle(self.registers[HL]).await;
        self.registers[HL] = self.registers[HL].wrapping_sub(1);
        let mem_value = self.finish_memory_cycle().await;

        self.begin_io_write_cycle(self.registers[BC], mem_value).await;
        self.registers[WZ] = self.registers[BC].wrapping_sub(1);
        self.finish_io_cycle().await;

        self.set_block_io_flags(mem_value, self.registers[L]);
    }

    pub(super) async fn otdr(&mut self) {
        self.outd().await;

        if self.registers[B] != 0 {
            self.repeat_block_io_instruction().await;
        }
    }

    pub(super) async fn ind(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.extend_machine_cycle(1).await;

        // The port address uses B before it is decremented, unlike in OUTD (UM008011-0816, pp. 302 and 313). The
        // Undocumented Z80 Documented states the opposite (section 4.4).
        let port_address = self.registers[BC];
        self.registers[B] = self.registers[B].wrapping_sub(1);

        self.begin_io_read_cycle(port_address).await;
        self.registers[WZ] = port_address.wrapping_sub(1);
        let port_value = self.finish_io_cycle().await;

        self.begin_memory_write_cycle(self.registers[HL], port_value).await;
        self.registers[HL] = self.registers[HL].wrapping_sub(1);
        self.finish_memory_cycle().await;

        self.set_block_io_flags(port_value, self.registers[C].wrapping_sub(1));
    }

    pub(super) async fn indr(&mut self) {
        self.ind().await;

        if self.registers[B] != 0 {
            self.repeat_block_io_instruction().await;
        }
    }

    pub(super) async fn outi(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.extend_machine_cycle(1).await;

        self.registers[B] = self.registers[B].wrapping_sub(1);

        self.begin_memory_read_cycle(self.registers[HL]).await;
        self.registers[HL] = self.registers[HL].wrapping_add(1);
        let mem_value = self.finish_memory_cycle().await;

        self.begin_io_write_cycle(self.registers[BC], mem_value).await;
        self.registers[WZ] = self.registers[BC].wrapping_add(1);
        self.finish_io_cycle().await;

        self.set_block_io_flags(mem_value, self.registers[L]);
    }

    pub(super) async fn otir(&mut self) {
        self.outi().await;

        if self.registers[B] != 0 {
            self.repeat_block_io_instruction().await;
        }
    }

    pub(super) async fn ini(&mut self) {
        // Extend the final opcode fetch cycle by 1 clock cycle.
        self.extend_machine_cycle(1).await;

        // The port address uses B before it is decremented, unlike in OUTI (UM008011-0816, pp. 298 and 309).
        let port_address = self.registers[BC];
        self.registers[B] = self.registers[B].wrapping_sub(1);

        self.begin_io_read_cycle(port_address).await;
        self.registers[WZ] = port_address.wrapping_add(1);
        let port_value = self.finish_io_cycle().await;

        self.begin_memory_write_cycle(self.registers[HL], port_value).await;
        self.registers[HL] = self.registers[HL].wrapping_add(1);
        self.finish_memory_cycle().await;

        self.set_block_io_flags(port_value, self.registers[C].wrapping_add(1));
    }

    pub(super) async fn inir(&mut self) {
        self.ini().await;

        if self.registers[B] != 0 {
            self.repeat_block_io_instruction().await;
        }
    }

    pub(super) async fn cpd(&mut self) {
        self.begin_memory_read_cycle(self.registers[HL]).await;
        self.registers[HL] = self.registers[HL].wrapping_sub(1);
        let mem_value = self.finish_memory_cycle().await;
        let mut new_value = self.registers[A].wrapping_sub(mem_value);

        self.internal_cycle(2).await;
        self.registers[WZ] = self.registers[WZ].wrapping_sub(1);
        self.extend_machine_cycle(2).await;
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.extend_machine_cycle(1).await;

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        let set_half_carry =
            (self.registers[A] ^ mem_value ^ new_value) & (Flag::HALF_CARRY as u8) != 0;
        self.registers.set_flag(Flag::HALF_CARRY, set_half_carry);
        self.registers.set_flag(Flag::SUBTRACT, true);

        // The undocumented flags are bits 1 and 3 of the result minus the half-carry flag (The Undocumented Z80
        // Documented, section 4.2).
        if set_half_carry {
            new_value = new_value.wrapping_sub(1);
        }

        self.registers.set_flag(Flag::BIT5, new_value & 0x02 != 0);
        self.registers.set_flag(Flag::BIT3, new_value & 0x08 != 0);
        self.registers.set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub(super) async fn cpdr(&mut self) {
        self.cpd().await;

        if self.registers.flag(Flag::OVERFLOW) && !self.registers.flag(Flag::ZERO) {
            self.repeat_block_instruction().await;
        }
    }

    pub(super) async fn ldd(&mut self) {
        self.begin_memory_read_cycle(self.registers[HL]).await;
        self.registers[HL] = self.registers[HL].wrapping_sub(1);
        let mem_value = self.finish_memory_cycle().await;

        self.begin_memory_write_cycle(self.registers[DE], mem_value).await;
        self.registers[DE] = self.registers[DE].wrapping_sub(1);
        self.finish_memory_cycle().await;

        // The undocumented flags are bits 1 and 3 of the sum of the value and of A (The Undocumented Z80 Documented,
        // section 4.2).
        let sum = mem_value.wrapping_add(self.registers[A]);
        let bit_flags_mask = (sum << 4) & 0b0010_0000 | sum & 0b0000_1000;
        self.set_bit_flags(bit_flags_mask);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.extend_machine_cycle(1).await;
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.extend_machine_cycle(1).await;

        self.registers.set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub(super) async fn lddr(&mut self) {
        self.ldd().await;

        if self.registers.flag(Flag::OVERFLOW) {
            self.repeat_block_instruction().await;
        }
    }

    pub(super) async fn cpi(&mut self) {
        self.begin_memory_read_cycle(self.registers[HL]).await;
        self.registers[HL] = self.registers[HL].wrapping_add(1);
        let mem_value = self.finish_memory_cycle().await;
        let mut new_value = self.registers[A].wrapping_sub(mem_value);

        self.internal_cycle(2).await;
        self.registers[WZ] = self.registers[WZ].wrapping_add(1);
        self.extend_machine_cycle(2).await;
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.extend_machine_cycle(1).await;

        self.set_sign_flag(new_value);
        self.set_zero_flag(new_value);
        let set_half_carry =
            (self.registers[A] ^ mem_value ^ new_value) & (Flag::HALF_CARRY as u8) != 0;
        self.registers.set_flag(Flag::HALF_CARRY, set_half_carry);
        self.registers.set_flag(Flag::SUBTRACT, true);

        // The undocumented flags are bits 1 and 3 of the result minus the half-carry flag, as in CPD.
        if set_half_carry {
            new_value = new_value.wrapping_sub(1);
        }

        self.registers.set_flag(Flag::BIT5, new_value & 0x02 != 0);
        self.registers.set_flag(Flag::BIT3, new_value & 0x08 != 0);
        self.registers.set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub(super) async fn cpir(&mut self) {
        self.cpi().await;

        if self.registers.flag(Flag::OVERFLOW) && !self.registers.flag(Flag::ZERO) {
            self.repeat_block_instruction().await;
        }
    }

    pub(super) async fn ldi(&mut self) {
        self.begin_memory_read_cycle(self.registers[HL]).await;
        self.registers[HL] = self.registers[HL].wrapping_add(1);
        let mem_value = self.finish_memory_cycle().await;

        self.begin_memory_write_cycle(self.registers[DE], mem_value).await;
        self.registers[DE] = self.registers[DE].wrapping_add(1);
        self.finish_memory_cycle().await;

        // The undocumented flags are bits 1 and 3 of the sum of the value and of A, as in LDD.
        let sum = mem_value.wrapping_add(self.registers[A]);
        let bit_flags_mask = (sum << 4) & 0b0010_0000 | sum & 0b0000_1000;
        self.set_bit_flags(bit_flags_mask);
        self.registers.set_flag(Flag::HALF_CARRY, false);
        self.registers.set_flag(Flag::SUBTRACT, false);

        self.extend_machine_cycle(1).await;
        self.registers[BC] = self.registers[BC].wrapping_sub(1);
        self.extend_machine_cycle(1).await;

        self.registers.set_flag(Flag::OVERFLOW, self.registers[BC] != 0);
    }

    pub(super) async fn ldir(&mut self) {
        self.ldi().await;

        if self.registers.flag(Flag::OVERFLOW) {
            self.repeat_block_instruction().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{common::System, cpu::run};

    // A mask used to exclude undocumented flags from comparisons
    const DOCUMENTED_FLAGS: u8 = !(Flag::F3 as u8 | Flag::F5 as u8);

    #[test]
    fn ld_register_to_register() {
        let mut cpu = System::default();
        cpu.registers[B] = 0x10;

        run!(cpu.ld(RegisterImplied(B), RegisterImplied(A)));

        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(0x10, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_register_pair_to_pair() {
        let mut cpu = System::default();
        cpu.registers[BC] = 0x0FF0;

        run!(cpu.ld(RegisterPairImplied(BC), RegisterPairImplied(DE)));

        assert_eq!(0x0FF0, cpu.registers[BC]);
        assert_eq!(0x0FF0, cpu.registers[DE]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_register_to_memory_indirect() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x10;
        cpu.registers[HL] = 0x1111;
        cpu.bus.memory.write_byte(0x1111, 0x0F);
        cpu.bus.memory.write_byte(0x1112, 0xF0);

        run!(cpu.ld(RegisterImplied(A), MemoryIndirect(HL)));

        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(0x10, cpu.bus.memory.read_byte(0x1111));
        assert_eq!(0xF0, cpu.bus.memory.read_byte(0x1112));
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_memory_indirect_to_register() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0xFF, 0x10);
        cpu.registers[HL] = 0xFF;

        run!(cpu.ld(MemoryIndirect(HL), RegisterImplied(A)));

        assert_eq!(0x10, cpu.bus.memory.read_byte(cpu.registers[HL]));
        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_octet_immediate_to_memory_indexed() {
        let mut cpu = System::default();
        cpu.registers[IX] = 0x1010;

        run!(cpu.ld(OctetImmediate(0x10), MemoryIndexed(IX, -5)));

        assert_eq!(0x10, cpu.bus.memory.read_byte(0x1010 - 5));
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_memory_direct_to_register_pair() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0xFF, 0x0F);
        cpu.bus.memory.write_byte(0xFF + 1, 0xF0);

        run!(cpu.ld(MemoryDirect(0xFF), RegisterPairImplied(HL)));

        assert_eq!(0xF00F, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_octet_immediate_to_register() {
        let mut cpu = System::default();

        run!(cpu.ld(OctetImmediate(0xF0), RegisterImplied(A)));

        assert_eq!(0xF0, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_doublet_immediate_to_register_pair() {
        let mut cpu = System::default();

        run!(cpu.ld(DoubletImmediate(0xF00F), RegisterPairImplied(BC)));

        assert_eq!(0xF00F, cpu.registers[BC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_memory_indexed_to_register() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0xFF, 0x0F);
        cpu.registers[IX] = 0xFF - 5;

        run!(cpu.ld(MemoryIndexed(IX, 5), RegisterImplied(B)));

        assert_eq!(0x0F, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_register_to_memory_indexed() {
        let mut cpu = System::default();
        cpu.registers[B] = 0x0F;
        cpu.registers[IX] = 0xFF - 5;

        run!(cpu.ld(RegisterImplied(B), MemoryIndexed(IX, 5)));

        assert_eq!(0x0F, cpu.bus.memory.read_byte(0xFF));
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ld_ir_register_to_accumulator() {
        let mut cpu = System::default();
        cpu.registers[R] = 0x34;
        cpu.registers[I] = 0x01;
        cpu.iff2 = true;

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        run!(cpu.ld(RegisterImplied(I), RegisterImplied(A)));

        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::PV as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        // Set the Z and N flags to ensure that they are cleared.
        cpu.registers[F] = Flag::Z as u8 | Flag::N as u8;
        cpu.registers[A] = 0x00;

        run!(cpu.ld(RegisterImplied(R), RegisterImplied(A)));

        assert_eq!(0x34, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ld_accumulator_to_ir_register() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x45;

        run!(cpu.ld(RegisterImplied(A), RegisterImplied(I)));
        assert_eq!(0x45, cpu.registers[I]);
        assert_eq!(0, cpu.registers[F]);

        run!(cpu.ld(RegisterImplied(A), RegisterImplied(R)));
        assert_eq!(0x45, cpu.registers[R]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn push_register_pairs() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x0FF0;
        cpu.registers[AF] = 0xF00F;

        run!(cpu.push(RegisterPairImplied(AF)));
        run!(cpu.push(RegisterPairImplied(HL)));

        // The stack pointer, 0 by default, wraps back around,
        // decreasing by 2 per pushed register pair.
        assert_eq!(0xFFFC, cpu.registers[SP]);
        assert_eq!(0x0FF0, cpu.registers[HL]);
        assert_eq!(0xF00F, cpu.registers[AF]);
        assert_eq!(
            0xF00F,
            (cpu.bus.memory.read_byte(0xFFFF) as u16) << 8
                | (cpu.bus.memory.read_byte(0xFFFE) as u16)
        );
        assert_eq!(
            0x0FF0,
            (cpu.bus.memory.read_byte(0xFFFD) as u16) << 8
                | (cpu.bus.memory.read_byte(0xFFFC) as u16)
        );
    }

    #[test]
    fn pop_register_pairs() {
        let mut cpu = System::default();
        cpu.registers[SP] = 0xFFFC;
        cpu.bus.memory.write_byte(0xFFFC, 0xF0);
        cpu.bus.memory.write_byte(0xFFFD, 0x0F);
        cpu.bus.memory.write_byte(0xFFFE, 0x0F);
        cpu.bus.memory.write_byte(0xFFFF, 0xF0);

        run!(cpu.pop(RegisterPairImplied(AF)));
        run!(cpu.pop(RegisterPairImplied(HL)));

        // The stack pointer increases by 2 per popped
        // register pair and wraps back around to 0.
        assert_eq!(0x0000, cpu.registers[SP]);
        assert_eq!(0xF00F, cpu.registers[HL]);
        assert_eq!(0x0FF0, cpu.registers[AF]);
    }

    #[test]
    fn inc_register() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x0F;
        cpu.registers[C] = 0x7F;

        run!(cpu.inc(RegisterImplied(A)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.inc(RegisterImplied(B)));
        assert_eq!(0x10, cpu.registers[B]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.inc(RegisterImplied(C)));
        assert_eq!(0x80, cpu.registers[C]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn inc_register_pair() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x1111;
        cpu.registers[IX] = 0x0FFF;

        run!(cpu.inc(RegisterPairImplied(HL)));
        assert_eq!(0x1112, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F]);

        run!(cpu.inc(RegisterPairImplied(IX)));
        assert_eq!(0x1000, cpu.registers[IX]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn inc_register_with_overflow() {
        let mut cpu = System::default();
        cpu.registers[A] = 0xFF;

        run!(cpu.inc(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::H as u8, cpu.registers[F]);
    }

    #[test]
    fn inc_register_with_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x00;

        // Set the carry flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::CARRY, true);

        run!(cpu.inc(RegisterImplied(A)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F]);
    }

    #[test]
    fn inc_memory() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x00FF, 0x7F);
        cpu.bus.memory.write_byte(0x0100, 0xF7);
        cpu.bus.memory.write_byte(0xFF00, 0x3E);
        cpu.bus.memory.write_byte(0xFF01, 0xE3);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        run!(cpu.inc(MemoryIndirect(HL)));
        assert_eq!(0x3F, cpu.bus.memory.read_byte(0xFF00));
        assert_eq!(0xE3, cpu.bus.memory.read_byte(0xFF01));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.inc(MemoryIndexed(IX, 0)));
        assert_eq!(0x80, cpu.bus.memory.read_byte(0x00FF));
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0100));
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_register() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x10;
        cpu.registers[C] = 0x80;

        run!(cpu.dec(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.dec(RegisterImplied(B)));
        assert_eq!(0x0F, cpu.registers[B]);
        assert_eq!(Flag::H as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.dec(RegisterImplied(C)));
        assert_eq!(0x7F, cpu.registers[C]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_register_pair() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x1112;
        cpu.registers[IX] = 0x1000;

        run!(cpu.dec(RegisterPairImplied(HL)));
        assert_eq!(0x1111, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F]);

        run!(cpu.dec(RegisterPairImplied(IX)));
        assert_eq!(0x0FFF, cpu.registers[IX]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn dec_register_with_overflow() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x00;

        run!(cpu.dec(RegisterImplied(A)));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_register_with_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;

        // Set the carry flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::CARRY, true);

        run!(cpu.dec(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::C as u8 | Flag::Z as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn dec_memory() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x00FF, 0x80);
        cpu.bus.memory.write_byte(0x0100, 0x08);
        cpu.bus.memory.write_byte(0xFF00, 0x3F);
        cpu.bus.memory.write_byte(0xFF01, 0xF3);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        run!(cpu.dec(MemoryIndirect(HL)));
        assert_eq!(0x3E, cpu.bus.memory.read_byte(0xFF00));
        assert_eq!(0xF3, cpu.bus.memory.read_byte(0xFF01));
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.dec(MemoryIndexed(IX, 0)));
        assert_eq!(0x7F, cpu.bus.memory.read_byte(0x00FF));
        assert_eq!(0x08, cpu.bus.memory.read_byte(0x0100));
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn rotate_register_without_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0xFF;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x11;
        cpu.registers[H] = 0x3F;
        cpu.registers[L] = 0x70;

        run!(cpu.rr(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.rl(RegisterImplied(A)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rr(RegisterImplied(B)));
        assert_eq!(0x7F, cpu.registers[B]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rl(RegisterImplied(B)));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rl(RegisterImplied(C)));
        assert_eq!(0x06, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rr(RegisterImplied(C)));
        assert_eq!(0x03, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rl(RegisterImplied(D)));
        assert_eq!(0xFC, cpu.registers[D]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.rr(RegisterImplied(D)));
        assert_eq!(0xFE, cpu.registers[D]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rr(RegisterImplied(E)));
        assert_eq!(0x08, cpu.registers[E]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rl(RegisterImplied(E)));
        assert_eq!(0x11, cpu.registers[E]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rl(RegisterImplied(H)));
        assert_eq!(0x7E, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rr(RegisterImplied(H)));
        assert_eq!(0x3F, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rl(RegisterImplied(L)));
        assert_eq!(0xE0, cpu.registers[L]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rr(RegisterImplied(L)));
        assert_eq!(0x70, cpu.registers[L]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn rotate_register_with_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0xFF;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x11;
        cpu.registers[H] = 0x3F;
        cpu.registers[L] = 0x70;

        run!(cpu.rrc(RegisterImplied(A)));
        assert_eq!(0x80, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rlc(RegisterImplied(A)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rrc(RegisterImplied(B)));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.rlc(RegisterImplied(B)));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.rlc(RegisterImplied(C)));
        assert_eq!(0x06, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rrc(RegisterImplied(C)));
        assert_eq!(0x03, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rlc(RegisterImplied(D)));
        assert_eq!(0xFD, cpu.registers[D]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rrc(RegisterImplied(D)));
        assert_eq!(0xFE, cpu.registers[D]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rrc(RegisterImplied(E)));
        assert_eq!(0x88, cpu.registers[E]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.rlc(RegisterImplied(E)));
        assert_eq!(0x11, cpu.registers[E]);
        assert_eq!(Flag::PV as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rlc(RegisterImplied(H)));
        assert_eq!(0x7E, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rrc(RegisterImplied(H)));
        assert_eq!(0x3F, cpu.registers[H]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rlc(RegisterImplied(L)));
        assert_eq!(0xE0, cpu.registers[L]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rrc(RegisterImplied(L)));
        assert_eq!(0x70, cpu.registers[L]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn rotate_accumulator_without_carry() {
        let mut cpu = System::default();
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
        let mut cpu = System::default();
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
        let mut cpu = System::default();
        cpu.registers[A] = 0b01000001;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.rla();

        assert_eq!(0b10000011, cpu.registers[A]);
        assert!(!cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rla_with_carry_off_to_on() {
        let mut cpu = System::default();
        cpu.registers[A] = 0b10000001;
        cpu.registers.set_flag(Flag::CARRY, false);

        cpu.rla();

        assert_eq!(0b00000010, cpu.registers[A]);
        assert!(cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rlca_without_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0b01000001;

        cpu.rlca();

        assert_eq!(0b10000010, cpu.registers[A]);
        assert!(!cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rlca_with_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0b10000001;

        cpu.rlca();

        assert_eq!(0b00000011, cpu.registers[A]);
        assert!(cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rra_with_carry_on_to_off() {
        let mut cpu = System::default();
        cpu.registers[A] = 0b10000010;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.rra();

        assert_eq!(0b11000001, cpu.registers[A]);
        assert!(!cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rra_with_carry_off_to_on() {
        let mut cpu = System::default();
        cpu.registers[A] = 0b10000001;
        cpu.registers.set_flag(Flag::CARRY, false);

        cpu.rra();

        assert_eq!(0b01000000, cpu.registers[A]);
        assert!(cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrca_without_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0b10000010;

        cpu.rrca();

        assert_eq!(0b01000001, cpu.registers[A]);
        assert!(!cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn rrca_with_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0b10000001;

        cpu.rrca();

        assert_eq!(0b11000000, cpu.registers[A]);
        assert!(cpu.registers.flag(Flag::CARRY));
    }

    #[test]
    fn add_to_register() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x0F;
        cpu.registers[B] = 0xE0;
        cpu.registers[C] = 0x80;
        cpu.registers[D] = 0xFF;
        cpu.registers[E] = 0x40;
        cpu.bus.memory.write_byte(0x00FF, 0x33);
        cpu.bus.memory.write_byte(0xFF00, 0x80);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        run!(cpu.add(RegisterImplied(A), RegisterImplied(A)));
        assert_eq!(0x1E, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.add(RegisterImplied(B), RegisterImplied(A)));
        assert_eq!(0xFE, cpu.registers[A]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0x81;
        run!(cpu.add(RegisterImplied(C), RegisterImplied(A)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::C as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.add(RegisterImplied(D), RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::C as u8 | Flag::H as u8 | Flag::Z as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.add(RegisterImplied(E), RegisterImplied(A)));
        assert_eq!(0x40, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.add(MemoryIndirect(HL), RegisterImplied(A)));
        assert_eq!(0xC0, cpu.registers[A]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.add(MemoryIndexed(IX, 0), RegisterImplied(A)));
        assert_eq!(0xF3, cpu.registers[A]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.add(OctetImmediate(0x44), RegisterImplied(A)));
        assert_eq!(0x37, cpu.registers[A]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn add_to_register_pair() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x00FC;
        cpu.registers[BC] = 0x0008;
        cpu.registers[DE] = 0xFFFF;

        run!(cpu.add(RegisterPairImplied(BC), RegisterPairImplied(HL)));
        assert_eq!(0x0104, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.add(RegisterPairImplied(DE), RegisterPairImplied(HL)));
        assert_eq!(0x0103, cpu.registers[HL]);
        assert_eq!(Flag::H as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn adc_to_register_pair() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x0103;
        cpu.registers[BC] = 0x0008;
        cpu.registers.set_flag(Flag::CARRY, true);

        run!(cpu.adc(RegisterPairImplied(BC), RegisterPairImplied(HL)));
        assert_eq!(0x010C, cpu.registers[HL]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn adc_to_register() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x41;
        cpu.registers[C] = 0x61;
        cpu.registers[D] = 0x81;
        cpu.registers[E] = 0x41;
        cpu.bus.memory.write_byte(0x00FF, 0x81);
        cpu.bus.memory.write_byte(0xFF00, 0x61);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        run!(cpu.adc(RegisterImplied(A), RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.adc(RegisterImplied(B), RegisterImplied(A)));
        assert_eq!(0x41, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.adc(RegisterImplied(C), RegisterImplied(A)));
        assert_eq!(0xA2, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.adc(RegisterImplied(D), RegisterImplied(A)));
        assert_eq!(0x23, cpu.registers[A]);
        assert_eq!(Flag::C as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.adc(RegisterImplied(E), RegisterImplied(A)));
        assert_eq!(0x65, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.adc(MemoryIndirect(HL), RegisterImplied(A)));
        assert_eq!(0xC6, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.adc(MemoryIndexed(IX, 0), RegisterImplied(A)));
        assert_eq!(0x47, cpu.registers[A]);
        assert_eq!(Flag::C as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.adc(OctetImmediate(0x01), RegisterImplied(A)));
        assert_eq!(0x49, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn sub_from_register() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x04;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0xF8;
        cpu.registers[D] = 0x0F;
        cpu.registers[E] = 0x79;
        cpu.bus.memory.write_byte(0x00FF, 0xBF);
        cpu.bus.memory.write_byte(0xFF00, 0xC0);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        run!(cpu.sub(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sub(RegisterImplied(B)));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sub(RegisterImplied(C)));
        assert_eq!(0x07, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sub(RegisterImplied(D)));
        assert_eq!(0xF8, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sub(RegisterImplied(E)));
        assert_eq!(0x7F, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sub(MemoryIndirect(HL)));
        assert_eq!(0xBF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sub(MemoryIndexed(IX, 0)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sub(OctetImmediate(0x01)));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sub(OctetImmediate(0xFE)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn sbc_from_register() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x04;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0xF8;
        cpu.registers[D] = 0x0F;
        cpu.registers[E] = 0x79;
        cpu.bus.memory.write_byte(0x00FF, 0xBF);
        cpu.bus.memory.write_byte(0xFF00, 0xC0);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        run!(cpu.sbc(RegisterImplied(A), RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sbc(RegisterImplied(B), RegisterImplied(A)));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sbc(RegisterImplied(C), RegisterImplied(A)));
        assert_eq!(0x06, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sbc(RegisterImplied(D), RegisterImplied(A)));
        assert_eq!(0xF7, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sbc(RegisterImplied(E), RegisterImplied(A)));
        assert_eq!(0x7D, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sbc(MemoryIndirect(HL), RegisterImplied(A)));
        assert_eq!(0xBD, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sbc(MemoryIndexed(IX, 0), RegisterImplied(A)));
        assert_eq!(0xFD, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sbc(OctetImmediate(0x01), RegisterImplied(A)));
        assert_eq!(0xFB, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sbc(OctetImmediate(0xFE), RegisterImplied(A)));
        assert_eq!(0xFD, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn sbc_from_register_pair() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x0217;
        cpu.registers[BC] = 0x0008;
        cpu.registers.set_flag(Flag::HALF_CARRY, true);
        cpu.registers.set_flag(Flag::CARRY, true);

        run!(cpu.sbc(RegisterPairImplied(BC), RegisterPairImplied(HL)));
        assert_eq!(0x020E, cpu.registers[HL]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn cp() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x04;
        cpu.registers[B] = 0x05;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0xFF;
        cpu.registers[E] = 0xAA;
        cpu.bus.memory.write_byte(0x00FF, 0x7F);
        cpu.bus.memory.write_byte(0xFF00, 0x80);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        run!(cpu.cp(RegisterImplied(A)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.cp(RegisterImplied(B)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cp(RegisterImplied(C)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.cp(RegisterImplied(D)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cp(RegisterImplied(E)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cp(MemoryIndirect(HL)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cp(MemoryIndexed(IX, 0)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cp(OctetImmediate(0x04)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn and() {
        let mut cpu = System::default();
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0x04;
        cpu.registers[E] = 0x08;
        cpu.bus.memory.write_byte(0x00FF, 0x20);
        cpu.bus.memory.write_byte(0xFF00, 0x10);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        // Set the N flag to ensure that it is cleared.
        cpu.registers.set_flag(Flag::SUBTRACT, true);

        cpu.registers[A] = 0xFF;
        run!(cpu.and(RegisterImplied(A)));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0xFF;
        run!(cpu.and(RegisterImplied(B)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        run!(cpu.and(RegisterImplied(C)));
        assert_eq!(0x03, cpu.registers[A]);
        assert_eq!(Flag::H as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        run!(cpu.and(RegisterImplied(D)));
        assert_eq!(0x04, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        run!(cpu.and(RegisterImplied(E)));
        assert_eq!(0x08, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        run!(cpu.and(MemoryIndirect(HL)));
        assert_eq!(0x10, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        run!(cpu.and(MemoryIndexed(IX, 0)));
        assert_eq!(0x20, cpu.registers[A]);
        assert_eq!(Flag::H as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFF;
        run!(cpu.and(OctetImmediate(0xAA)));
        assert_eq!(0xAA, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn or() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0x02;
        cpu.registers[D] = 0x04;
        cpu.registers[E] = 0x08;
        cpu.bus.memory.write_byte(0x00FF, 0x20);
        cpu.bus.memory.write_byte(0xFF00, 0x10);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        // Set the N flag to ensure that it is cleared.
        cpu.registers.set_flag(Flag::SUBTRACT, true);

        run!(cpu.or(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(RegisterImplied(B)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(RegisterImplied(C)));
        assert_eq!(0x03, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(RegisterImplied(D)));
        assert_eq!(0x07, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(RegisterImplied(E)));
        assert_eq!(0x0F, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(MemoryIndirect(HL)));
        assert_eq!(0x1F, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(MemoryIndexed(IX, 0)));
        assert_eq!(0x3F, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(OctetImmediate(0x40)));
        assert_eq!(0x7F, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.or(OctetImmediate(0x80)));
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn xor() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x00;
        cpu.registers[B] = 0x01;
        cpu.registers[C] = 0x03;
        cpu.registers[D] = 0x07;
        cpu.registers[E] = 0x0F;
        cpu.bus.memory.write_byte(0x00FF, 0x3F);
        cpu.bus.memory.write_byte(0xFF00, 0x1F);
        cpu.registers[IX] = 0x00FF;
        cpu.registers[HL] = 0xFF00;

        // Set the N flag to ensure that it is cleared.
        cpu.registers.set_flag(Flag::SUBTRACT, true);

        run!(cpu.xor(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(RegisterImplied(B)));
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(RegisterImplied(C)));
        assert_eq!(0x02, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(RegisterImplied(D)));
        assert_eq!(0x05, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(RegisterImplied(E)));
        assert_eq!(0x0A, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(MemoryIndirect(HL)));
        assert_eq!(0x15, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(MemoryIndexed(IX, 0)));
        assert_eq!(0x2A, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(OctetImmediate(0x7F)));
        assert_eq!(0x55, cpu.registers[A]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.xor(OctetImmediate(0xFF)));
        assert_eq!(0xAA, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ex_register_pairs() {
        let mut cpu = System::default();
        cpu.registers[AF] = 0x0FF0;
        cpu.registers[AF_] = 0xF00F;

        run!(cpu.ex(RegisterPairImplied(AF_), RegisterPairImplied(AF)));

        assert_eq!(0xF00F, cpu.registers[AF]);
        assert_eq!(0x0FF0, cpu.registers[AF_]);
    }

    #[test]
    fn ex_memory_indirect_with_overflow() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x0000, 0x0F);
        cpu.bus.memory.write_byte(0xFFFF, 0xF0);
        cpu.registers[SP] = 0xFFFF;
        cpu.registers[HL] = 0xF00F;

        run!(cpu.ex(RegisterPairImplied(HL), MemoryIndirect(SP)));

        assert_eq!(0xF0, cpu.bus.memory.read_byte(0x0000));
        assert_eq!(0x0F, cpu.bus.memory.read_byte(0xFFFF));
        assert_eq!(0x0FF0, cpu.registers[HL]);
    }

    #[test]
    fn exx() {
        let mut cpu = System::default();
        cpu.registers[BC] = 0x8000;
        cpu.registers[BC_] = 0xF000;
        cpu.registers[DE] = 0x0800;
        cpu.registers[DE_] = 0x0F00;
        cpu.registers[HL] = 0x0080;
        cpu.registers[HL_] = 0x00F0;
        cpu.registers[AF] = 0x0008;
        cpu.registers[AF_] = 0x000F;

        run!(cpu.exx());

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
        let mut cpu = System::default();
        cpu.registers[PC] = 10;
        cpu.registers[BC] = 0xF00F;

        run!(cpu.jp(RegisterPairImplied(BC), None));

        assert_eq!(0xF00F, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jp_conditional() {
        let mut cpu = System::default();
        cpu.registers[PC] = 10;
        cpu.registers[BC] = 0xF00F;

        run!(cpu.jp(RegisterPairImplied(BC), Some(Condition::FlagNotSet(Flag::CARRY))));

        assert_eq!(0xF00F, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jp_no_op() {
        let mut cpu = System::default();
        cpu.registers[PC] = 10;
        cpu.registers[BC] = 0xF00F;

        run!(cpu.jp(RegisterPairImplied(BC), Some(Condition::FlagSet(Flag::CARRY))));

        assert_eq!(10, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jp_wz() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x5678;

        // The target address is set whether or not the jump is taken.
        for carry in [false, true] {
            cpu.registers[WZ] = 0x0000;
            cpu.registers.set_flag(Flag::C, carry);
            run!(cpu.jp(DoubletImmediate(0x1234), Some(Condition::FlagSet(Flag::C))));
            assert_eq!(0x1234, cpu.registers[WZ]);
        }

        // Jumping to an address held in a register leaves WZ untouched.
        run!(cpu.jp(RegisterPairImplied(HL), None));
        assert_eq!(0x5678, cpu.registers[PC]);
        assert_eq!(0x1234, cpu.registers[WZ]);
    }

    #[test]
    fn jr() {
        let mut cpu = System::default();
        cpu.registers.set_flag(Flag::Z, true);

        run!(cpu.jp(ProgramCounterRelative(5), Some(Condition::FlagNotSet(Flag::Z))));
        assert_eq!(0, cpu.registers[PC]);
        run!(cpu.jp(ProgramCounterRelative(5), Some(Condition::FlagSet(Flag::Z))));
        assert_eq!(5, cpu.registers[PC]);

        cpu.registers.set_flag(Flag::Z, false);

        run!(cpu.jp(ProgramCounterRelative(10), Some(Condition::FlagSet(Flag::Z))));
        assert_eq!(5, cpu.registers[PC]);
        run!(cpu.jp(ProgramCounterRelative(10), Some(Condition::FlagNotSet(Flag::Z))));
        assert_eq!(15, cpu.registers[PC]);

        cpu.registers.set_flag(Flag::C, true);

        run!(cpu.jp(ProgramCounterRelative(15), Some(Condition::FlagNotSet(Flag::C))));
        assert_eq!(15, cpu.registers[PC]);
        run!(cpu.jp(ProgramCounterRelative(15), Some(Condition::FlagSet(Flag::C))));
        assert_eq!(30, cpu.registers[PC]);

        cpu.registers.set_flag(Flag::C, false);

        run!(cpu.jp(ProgramCounterRelative(-30), None));
        assert_eq!(0, cpu.registers[PC]);

        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jr_with_overflow() {
        let mut cpu = System::default();
        cpu.registers[PC] = 0xFFFE;

        run!(cpu.jp(ProgramCounterRelative(0x10), None));

        assert_eq!(0x000E, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn jr_with_underflow() {
        let mut cpu = System::default();
        cpu.registers[PC] = 0x0001;

        run!(cpu.jp(ProgramCounterRelative(-0x10), None));

        assert_eq!(0xFFF1, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn daa() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x95;
        cpu.registers[B] = 0x27;

        run!(cpu.add(RegisterImplied(B), RegisterImplied(A)));
        cpu.daa();

        assert_eq!(0x22, cpu.registers[A]);
        assert_eq!(
            Flag::H as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sub(RegisterImplied(B)));
        cpu.daa();

        assert_eq!(0x95, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::N as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn daa_already_bcd() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x90;

        cpu.daa();

        // Since flags are cleared before the DAA call, and A is
        // already a valid BCD value, only flags are affected.
        assert_eq!(0x90, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F]);
    }

    #[test]
    fn daa_with_overflow() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x90;
        cpu.registers[B] = 0x15;

        run!(cpu.add(RegisterImplied(B), RegisterImplied(A)));
        cpu.daa();

        assert_eq!(0x05, cpu.registers[A]);
        assert_eq!(Flag::PV as u8 | Flag::C as u8, cpu.registers[F]);

        run!(cpu.sub(RegisterImplied(B)));
        cpu.daa();

        assert_eq!(0x90, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F]
        );
    }

    #[test]
    fn daa_with_carry() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x23;
        cpu.registers.set_flag(Flag::CARRY, true);

        cpu.daa();

        assert_eq!(0x83, cpu.registers[A]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F]);
    }

    #[test]
    fn djnz() {
        let mut cpu = System::default();
        cpu.bus.memory[..5].copy_from_slice(&[0x10, 0x01, 0x00, 0x10, 0x01]); // DJNZ 3; NOP; DJNZ 6
        cpu.registers[B] = 2;

        cpu.step();
        assert_eq!(1, cpu.registers[B]);
        assert_eq!(3, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);

        cpu.step();
        assert_eq!(0, cpu.registers[B]);
        assert_eq!(5, cpu.registers[PC]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn djnz_with_overflow() {
        let mut cpu = System::default();
        cpu.registers[PC] = 0xFFFC;
        cpu.bus.memory[0xFFFC..0xFFFE].copy_from_slice(&[0x10, 0x05]);

        cpu.step();

        assert_eq!(3, cpu.registers[PC]);
    }

    #[test]
    fn djnz_with_underflow() {
        let mut cpu = System::default();
        cpu.bus.memory[..2].copy_from_slice(&[0x10, 0xFA]);

        cpu.step();

        assert_eq!(0xFFFC, cpu.registers[PC]);
    }

    #[test]
    fn cpl() {
        let mut cpu = System::default();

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
        let mut cpu = System::default();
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
        let mut cpu = System::default();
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
    fn indexed_effective_address() {
        // Runs LD A,(IX+d) and returns the resulting value of WZ, which is set to the effective address.
        let run = |displacement: i8| {
            let mut cpu = System::default();
            cpu.registers[IX] = 0x1000;
            for (i, byte) in [0xDD, 0x7E, displacement as u8].into_iter().enumerate() {
                cpu.bus.memory.write_byte(i as u16, byte);
            }
            cpu.step();
            cpu.registers[WZ]
        };

        assert_eq!(0x107F, run(127));
        assert_eq!(0x0FFF, run(-1));
        assert_eq!(0x0F80, run(-128));
    }

    #[test]
    fn indexed_effective_address_timing() {
        // Runs an instruction up to a clock edge, with WAIT states in the machine cycle that follows the displacement,
        // and returns WZ.
        let run = |code: &[u8], wait_states: usize, edges: usize| {
            let mut system = System::default();
            system.bus.memory[..code.len()].copy_from_slice(code);
            system.registers[IX] = 0x20FD;
            system.registers[WZ] = 0x5555;

            let System { cpu, bus } = &mut system;
            let (interface, pins) = (cpu.bus.clone(), cpu.pins.clone());
            let mut context = Context::from_waker(Waker::noop());
            {
                let mut instruction = pin!(cpu.run_instruction());
                let _ = instruction.as_mut().poll(&mut context);
                for edge in 1..=edges {
                    if interface.clock_edge(&pins) {
                        let _ = instruction.as_mut().poll(&mut context);
                    }
                    bus.update(&pins);
                    // WAIT is sampled on the falling edge of T2.
                    pins.wait.set((25..25 + 2 * wait_states).contains(&edge));
                }
            }
            cpu.registers[WZ]
        };

        // The displacement is read by the end of the 11th clock cycle, which is the 22nd edge. The expected values come
        // from a simulation of the Visual 6502 project's netlist.
        let ld_a = [0xDD, 0x7E, 0x05]; // LD A,(IX+5)
        let ld_n = [0xDD, 0x36, 0x05, 0x12]; // LD (IX+5),0x12
        let bit = [0xDD, 0xCB, 0x05, 0x46]; // BIT 0,(IX+5)
        for (code, wait_states) in [(&ld_a[..], 0), (&ld_n, 0), (&ld_n, 3), (&bit, 0), (&bit, 3)] {
            let last_edge = 32 + 2 * wait_states;
            assert_eq!(0x5555, run(code, wait_states, 25));
            assert_eq!(0x5502, run(code, wait_states, 26));
            assert_eq!(0x5502, run(code, wait_states, last_edge - 1));
            assert_eq!(0x2102, run(code, wait_states, last_edge));
        }
    }

    #[test]
    fn scf_ccf_bit_flags() {
        // Runs XOR A; CP 0x28, which sets both bit flags while A is 0,
        // followed by the given instructions, and returns the resulting bit flags.
        let run = |variant: Z80Variant, opcodes: &[u8], steps: usize| {
            let mut cpu = System::default();
            cpu.variant = variant;
            for (i, byte) in [0xAF, 0xFE, 0x28].iter().chain(opcodes).enumerate() {
                cpu.bus.memory.write_byte(i as u16, *byte);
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
        let mut cpu = System::default();
        cpu.registers[PC] = 0x1234;

        run!(cpu.call(DoubletImmediate(0x020A), None));
        assert_eq!(0x020A, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);

        run!(cpu.call(DoubletImmediate(0x0002), None));
        assert_eq!(0x0002, cpu.registers[PC]);
        assert_eq!(0xFFFC, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn call_conditional() {
        let mut cpu = System::default();
        cpu.registers[PC] = 0x1234;
        cpu.registers.set_flag(Flag::SIGN, false);

        // Branch taken.
        run!(cpu.call(DoubletImmediate(0x020A), Some(Condition::FlagNotSet(Flag::SIGN))));
        assert_eq!(0x020A, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);

        // Branch not taken.
        run!(cpu.call(DoubletImmediate(0x0002), Some(Condition::FlagSet(Flag::SIGN))));
        assert_eq!(0x020A, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ret_unconditional() {
        let mut cpu = System::default();
        cpu.registers[SP] = 0xFFFC;
        cpu.bus.memory.write_byte(0xFFFC, 0x01);
        cpu.bus.memory.write_byte(0xFFFD, 0x02);
        cpu.bus.memory.write_byte(0xFFFE, 0x0F);
        cpu.bus.memory.write_byte(0xFFFF, 0xF0);

        run!(cpu.ret(None));
        assert_eq!(0x0201, cpu.registers[PC]);
        assert_eq!(0xFFFE, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);

        run!(cpu.ret(None));
        assert_eq!(0xF00F, cpu.registers[PC]);
        assert_eq!(0x0000, cpu.registers[SP]);
        assert_eq!(0, cpu.registers[F]);
    }

    #[test]
    fn ldi() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1000;
        cpu.registers[DE] = 0x2000;
        cpu.registers[BC] = 0x0003;

        run!(cpu.ldi());
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x2001, cpu.registers[DE]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(0x01, cpu.bus.memory.read_byte(0x2000));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.ldi());
        assert_eq!(0x1002, cpu.registers[HL]);
        assert_eq!(0x2002, cpu.registers[DE]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x02, cpu.bus.memory.read_byte(0x2001));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.ldi());
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x2003, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x03, cpu.bus.memory.read_byte(0x2002));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ldir() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1000;
        cpu.registers[DE] = 0x2000;
        cpu.registers[BC] = 0x0003;

        run!(cpu.ldir());
        run!(cpu.ldir());
        run!(cpu.ldir());
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x2003, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x01, cpu.bus.memory.read_byte(0x2000));
        assert_eq!(0x02, cpu.bus.memory.read_byte(0x2001));
        assert_eq!(0x03, cpu.bus.memory.read_byte(0x2002));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ldd() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1002;
        cpu.registers[DE] = 0x2002;
        cpu.registers[BC] = 0x0003;

        run!(cpu.ldd());
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x2001, cpu.registers[DE]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(0x03, cpu.bus.memory.read_byte(0x2002));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.ldd());
        assert_eq!(0x1000, cpu.registers[HL]);
        assert_eq!(0x2000, cpu.registers[DE]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x02, cpu.bus.memory.read_byte(0x2001));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.ldd());
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x1FFF, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x01, cpu.bus.memory.read_byte(0x2000));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn lddr() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);

        cpu.registers[HL] = 0x1002;
        cpu.registers[DE] = 0x2002;
        cpu.registers[BC] = 0x0003;

        run!(cpu.lddr());
        run!(cpu.lddr());
        run!(cpu.lddr());
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x1FFF, cpu.registers[DE]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x01, cpu.bus.memory.read_byte(0x2000));
        assert_eq!(0x02, cpu.bus.memory.read_byte(0x2001));
        assert_eq!(0x03, cpu.bus.memory.read_byte(0x2002));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn cpi() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);
        cpu.bus.memory.write_byte(0x1003, 0x04);

        cpu.registers[HL] = 0x1000;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x03;

        run!(cpu.cpi());
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x0003, cpu.registers[BC]);
        assert_eq!(Flag::PV as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        run!(cpu.cpi());
        assert_eq!(0x1002, cpu.registers[HL]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(
            Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cpi());
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cpi());
        assert_eq!(0x1004, cpu.registers[HL]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn cpir() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);
        cpu.bus.memory.write_byte(0x1003, 0x04);

        cpu.registers[PC] = 0x1000;
        cpu.registers[HL] = 0x1000;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x03;

        run!(cpu.cpir());
        run!(cpu.cpir());
        run!(cpu.cpir());
        assert_eq!(0x1003, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x0FFC, cpu.registers[PC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cpir());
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
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);
        cpu.bus.memory.write_byte(0x1003, 0x04);

        cpu.registers[HL] = 0x1003;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x02;

        run!(cpu.cpd());
        assert_eq!(0x1002, cpu.registers[HL]);
        assert_eq!(0x0003, cpu.registers[BC]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        run!(cpu.cpd());
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x0002, cpu.registers[BC]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cpd());
        assert_eq!(0x1000, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cpd());
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(Flag::N as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn cpdr() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(0x1000, 0x01);
        cpu.bus.memory.write_byte(0x1001, 0x02);
        cpu.bus.memory.write_byte(0x1002, 0x03);
        cpu.bus.memory.write_byte(0x1003, 0x04);

        cpu.registers[PC] = 0x1000;
        cpu.registers[HL] = 0x1003;
        cpu.registers[BC] = 0x0004;
        cpu.registers[A] = 0x02;

        run!(cpu.cpdr());
        run!(cpu.cpdr());
        run!(cpu.cpdr());
        assert_eq!(0x1000, cpu.registers[HL]);
        assert_eq!(0x0001, cpu.registers[BC]);
        assert_eq!(0x0FFC, cpu.registers[PC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::N as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.cpdr());
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x0000, cpu.registers[BC]);
        assert_eq!(0x0FFC, cpu.registers[PC]);
        assert_eq!(Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn neg() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;

        run!(cpu.neg());
        assert_eq!(0xFF, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0x00;

        run!(cpu.neg());
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(Flag::Z as u8 | Flag::N as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0x80;

        run!(cpu.neg());
        assert_eq!(0x80, cpu.registers[A]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        cpu.registers[A] = 0xC0;

        run!(cpu.neg());
        assert_eq!(0x40, cpu.registers[A]);
        assert_eq!(Flag::N as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn sla() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x80;
        cpu.registers[C] = 0xAA;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x7F;
        cpu.registers[HL] = 0x1001;
        cpu.registers[IX] = 0x0FF0;
        cpu.bus.memory.write_byte(0x1001, 0x11);
        cpu.bus.memory.write_byte(0x0FF0, 0x00);

        run!(cpu.sla(RegisterImplied(A)));
        assert_eq!(0x02, cpu.registers[A]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sla(RegisterImplied(B)));
        assert_eq!(0x00, cpu.registers[B]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sla(RegisterImplied(C)));
        assert_eq!(0x54, cpu.registers[C]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sla(RegisterImplied(D)));
        assert_eq!(0xFC, cpu.registers[D]);
        assert_eq!(
            Flag::S as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sla(RegisterImplied(E)));
        assert_eq!(0xFE, cpu.registers[E]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sla(MemoryIndirect(HL)));
        assert_eq!(0x22, cpu.bus.memory.read_byte(cpu.registers[HL]));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sla(MemoryIndexed(IX, 0)));
        assert_eq!(0x00, cpu.bus.memory.read_byte(cpu.registers[IX]));
        assert_eq!(Flag::Z as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn sra() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x80;
        cpu.registers[C] = 0xAA;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x7F;
        cpu.registers[HL] = 0x1001;
        cpu.registers[IX] = 0x0FF0;
        cpu.bus.memory.write_byte(0x1001, 0x11);
        cpu.bus.memory.write_byte(0x0FF0, 0x00);

        run!(cpu.sra(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.sra(RegisterImplied(B)));
        assert_eq!(0xC0, cpu.registers[B]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sra(RegisterImplied(C)));
        assert_eq!(0xD5, cpu.registers[C]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sra(RegisterImplied(D)));
        assert_eq!(0xFF, cpu.registers[D]);
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sra(RegisterImplied(E)));
        assert_eq!(0x3F, cpu.registers[E]);
        assert_eq!(Flag::PV as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sra(MemoryIndirect(HL)));
        assert_eq!(0x08, cpu.bus.memory.read_byte(cpu.registers[HL]));
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.sra(MemoryIndexed(IX, 0)));
        assert_eq!(0x00, cpu.bus.memory.read_byte(cpu.registers[IX]));
        assert_eq!(Flag::Z as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn srl() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x01;
        cpu.registers[B] = 0x80;
        cpu.registers[C] = 0xAA;
        cpu.registers[D] = 0xFE;
        cpu.registers[E] = 0x7F;
        cpu.registers[HL] = 0x1001;
        cpu.registers[IX] = 0x0FF0;
        cpu.bus.memory.write_byte(0x1001, 0x11);
        cpu.bus.memory.write_byte(0x0FF0, 0x00);

        run!(cpu.srl(RegisterImplied(A)));
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.srl(RegisterImplied(B)));
        assert_eq!(0x40, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.srl(RegisterImplied(C)));
        assert_eq!(0x55, cpu.registers[C]);
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.srl(RegisterImplied(D)));
        assert_eq!(0x7F, cpu.registers[D]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.srl(RegisterImplied(E)));
        assert_eq!(0x3F, cpu.registers[E]);
        assert_eq!(Flag::PV as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.srl(MemoryIndirect(HL)));
        assert_eq!(0x08, cpu.bus.memory.read_byte(cpu.registers[HL]));
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.srl(MemoryIndexed(IX, 0)));
        assert_eq!(0x00, cpu.bus.memory.read_byte(cpu.registers[IX]));
        assert_eq!(Flag::Z as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn rld() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x14;
        cpu.registers[HL] = 0x1000;
        cpu.bus.memory.write_byte(0x1000, 0x23);

        run!(cpu.rld());
        assert_eq!(0x12, cpu.registers[A]);
        assert_eq!(0x34, cpu.bus.memory.read_byte(0x1000));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xFE;
        cpu.bus.memory.write_byte(0x1000, 0x00);

        run!(cpu.rld());
        assert_eq!(0xF0, cpu.registers[A]);
        assert_eq!(0x0E, cpu.bus.memory.read_byte(0x1000));
        assert_eq!(Flag::S as u8 | Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0x01;
        cpu.bus.memory.write_byte(0x1000, 0x00);

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        run!(cpu.rld());
        assert_eq!(0x00, cpu.registers[A]);
        assert_eq!(0x01, cpu.bus.memory.read_byte(0x1000));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn rrd() {
        let mut cpu = System::default();
        cpu.registers[HL] = 0x1000;
        cpu.registers[A] = 0x12;
        cpu.bus.memory.write_byte(0x1000, 0x34);

        run!(cpu.rrd());
        assert_eq!(0x14, cpu.registers[A]);
        assert_eq!(0x23, cpu.bus.memory.read_byte(0x1000));
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0xF0;
        cpu.bus.memory.write_byte(0x1000, 0x0E);

        run!(cpu.rrd());
        assert_eq!(0xFE, cpu.registers[A]);
        assert_eq!(0x00, cpu.bus.memory.read_byte(0x1000));
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.registers[A] = 0x00;
        cpu.bus.memory.write_byte(0x1000, 0x01);

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        run!(cpu.rrd());
        assert_eq!(0x01, cpu.registers[A]);
        assert_eq!(0x00, cpu.bus.memory.read_byte(0x1000));
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn outi() {
        let mut cpu = System::default();
        cpu.registers[C] = 0x23;
        cpu.registers[B] = 0x12;
        cpu.registers[HL] = 0x1000;
        cpu.bus.ports[0x23] = 0x11;
        cpu.bus.memory.write_byte(0x1000, 0x34);

        run!(cpu.outi());
        assert_eq!(0x11, cpu.registers[B]);
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x34, cpu.bus.ports[0x23]);
        assert_eq!(0x34, cpu.bus.memory.read_byte(0x1000));
        // Per Sean Young, official documentation regarding flags for this instruction is incorrect.
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn outd() {
        let mut cpu = System::default();
        cpu.registers[BC] = 0x8123;
        cpu.registers[HL] = 0x1000;
        cpu.bus.memory.write_byte(0x1000, 0x90);

        run!(cpu.outd());
        assert_eq!(0x8023, cpu.registers[BC]);
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x8022, cpu.registers[WZ]);
        assert_eq!(0x90, cpu.bus.ports[0x23]);
        // The sum of the value and of L is 0x18F.
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::PV as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn ini() {
        let mut cpu = System::default();
        cpu.registers[BC] = 0x1223;
        cpu.registers[HL] = 0x1000;
        cpu.bus.ports[0x23] = 0x34;

        run!(cpu.ini());
        assert_eq!(0x1123, cpu.registers[BC]);
        assert_eq!(0x1001, cpu.registers[HL]);
        assert_eq!(0x1224, cpu.registers[WZ]);
        assert_eq!(0x34, cpu.bus.memory.read_byte(0x1000));
        // The sum of the value and of C + 1 is 0x58.
        assert_eq!(Flag::PV as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn ind() {
        let mut cpu = System::default();
        cpu.registers[BC] = 0x0123;
        cpu.registers[HL] = 0x1000;
        cpu.bus.ports[0x23] = 0xF0;

        run!(cpu.ind());
        assert_eq!(0x0023, cpu.registers[BC]);
        assert_eq!(0x0FFF, cpu.registers[HL]);
        assert_eq!(0x0122, cpu.registers[WZ]);
        assert_eq!(0xF0, cpu.bus.memory.read_byte(0x1000));
        // The sum of the value and of C - 1 is 0x112.
        assert_eq!(
            Flag::Z as u8 | Flag::H as u8 | Flag::N as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    /// Checks that a block I/O instruction is repeated until B is zero, with the given flags while it is.
    macro_rules! assert_repeats {
        ($operation:ident, $bc:expr, $hl:expr, $value:expr, $flags:expr) => {{
            let mut cpu = System::default();
            cpu.registers[BC] = $bc;
            cpu.registers[HL] = $hl;
            cpu.bus.ports[0x23] = $value;
            cpu.bus.memory.write_byte($hl, $value);

            cpu.registers[PC] = 0x2002;
            run!(cpu.$operation());
            assert_eq!(0x2000, cpu.registers[PC]);
            assert_eq!(0x2001, cpu.registers[WZ]);
            assert_eq!($bc - 0x0100, cpu.registers[BC]);
            assert_eq!($flags, cpu.registers[F] & DOCUMENTED_FLAGS);

            cpu.registers[B] = 1;
            cpu.registers[PC] = 0x2002;
            run!(cpu.$operation());
            assert_eq!(0x2002, cpu.registers[PC]);
            assert_eq!(0, cpu.registers[B]);
            assert!(cpu.registers.flag(Flag::Z));
        }};
    }

    #[test]
    fn repeated_io() {
        const N: u8 = Flag::N as u8;
        const PV: u8 = Flag::PV as u8;
        const H: u8 = Flag::H as u8;
        const C: u8 = Flag::C as u8;

        // The half-carry and parity flags depend on B and on the carry and subtract flags of each iteration.
        assert_repeats!(inir, 0x0223, 0x1000, 0x34, PV);
        assert_repeats!(indr, 0x1223, 0x1000, 0xF0, N | C);
        assert_repeats!(otir, 0x1023, 0x10FE, 0x34, H | PV | C);
        assert_repeats!(otdr, 0x1123, 0x1000, 0x90, H | N | C);
    }

    #[test]
    fn in_port() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x12;
        cpu.registers[BC] = 0x1023;
        cpu.bus.ports[0x23] = 0x80;

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        // The variant with an immediate port number does not affect the flags.
        run!(cpu.r#in(PortDirect(0x23), Some(RegisterImplied(A))));
        assert_eq!(0x80, cpu.registers[A]);
        assert_eq!(0x1224, cpu.registers[WZ]);
        assert_eq!(Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.r#in(PortIndirect(C), Some(RegisterImplied(D))));
        assert_eq!(0x80, cpu.registers[D]);
        assert_eq!(0x1024, cpu.registers[WZ]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        // The undocumented IN (C) only affects the flags.
        cpu.bus.ports[0x23] = 0x00;
        run!(cpu.r#in(PortIndirect(C), None));
        assert_eq!(0x1023, cpu.registers[BC]);
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn out_port() {
        let mut cpu = System::default();
        cpu.registers[A] = 0x12;
        cpu.registers[BC] = 0x10FF;
        cpu.registers[D] = 0x34;

        // The increment does not carry over to W in the variant with an immediate port number.
        run!(cpu.out(RegisterImplied(A), PortDirect(0xFF)));
        assert_eq!(0x12, cpu.bus.ports[0xFF]);
        assert_eq!(0x1200, cpu.registers[WZ]);

        run!(cpu.out(RegisterImplied(D), PortIndirect(C)));
        assert_eq!(0x34, cpu.bus.ports[0xFF]);
        assert_eq!(0x1100, cpu.registers[WZ]);

        // The value of the undocumented OUT (C),0 depends on the model.
        for (variant, value) in [
            (Z80Variant::NMOS, 0x00),
            (Z80Variant::NEC, 0x00),
            (Z80Variant::CMOS, 0xFF),
            (Z80Variant::ST, 0xFF),
        ] {
            cpu.variant = variant;
            run!(cpu.out(OctetImplied(0), PortIndirect(C)));
            assert_eq!(value, cpu.bus.ports[0xFF]);
        }
    }

    #[test]
    fn rotate_indexed_memory_and_register() {
        let mut cpu = System::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.bus.memory.write_byte(0x0FEF, 0x7F);

        run!(cpu.rl(MemoryIndexedAndRegister(IX, -1, B)));
        assert_eq!(0xFE, cpu.registers[B]);
        assert_eq!(Flag::S as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rr(MemoryIndexedAndRegister(IX, -1, B)));
        assert_eq!(0x7F, cpu.registers[B]);
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rrc(MemoryIndexedAndRegister(IX, -1, B)));
        assert_eq!(0xBF, cpu.registers[B]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rr(MemoryIndexedAndRegister(IX, -1, B)));
        assert_eq!(0xDF, cpu.registers[B]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.rlc(MemoryIndexedAndRegister(IX, -1, B)));
        assert_eq!(0xBF, cpu.registers[B]);
        assert_eq!(Flag::S as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn bit_memory() {
        let mut cpu = System::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.registers[HL] = 0xF00F;
        cpu.bus.memory.write_byte(0x0FEF, 0x7F);
        cpu.bus.memory.write_byte(0x0FF0, 0xF7);
        cpu.bus.memory.write_byte(0xF00F, 0x80);
        cpu.bus.memory.write_byte(0xF010, 0x08);

        // Set the C flag to ensure that it is not cleared.
        cpu.registers.set_flag(Flag::C, true);

        run!(cpu.bit(MemoryIndexedBit(IX, -1, 0)));
        assert_eq!(Flag::H as u8 | Flag::C as u8, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.bit(MemoryIndexedBit(IX, -1, 7)));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.bit(MemoryIndirectBit(HL, 0)));
        assert_eq!(
            Flag::Z as u8 | Flag::PV as u8 | Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );

        run!(cpu.bit(MemoryIndirectBit(HL, 7)));
        assert_eq!(
            Flag::S as u8 | Flag::H as u8 | Flag::C as u8,
            cpu.registers[F] & DOCUMENTED_FLAGS
        );
    }

    #[test]
    fn set_memory_bit() {
        let mut cpu = System::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.registers[HL] = 0xF00F;
        cpu.bus.memory.write_byte(0x0FEF, 0x7F);
        cpu.bus.memory.write_byte(0x0FF0, 0xF7);
        cpu.bus.memory.write_byte(0xF00F, 0x80);
        cpu.bus.memory.write_byte(0xF010, 0x08);

        run!(cpu.set(MemoryIndexedBit(IX, -1, 0)));
        assert_eq!(0x7F, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.set(MemoryIndexedBit(IX, -1, 7)));
        assert_eq!(0xFF, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.set(MemoryIndirectBit(HL, 0)));
        assert_eq!(0x81, cpu.bus.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.bus.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.set(MemoryIndirectBit(HL, 7)));
        assert_eq!(0x81, cpu.bus.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.bus.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn set_memory_bit_and_register() {
        let mut cpu = System::default();
        cpu.registers[B] = 0b1010_1010;
        cpu.registers[IX] = 0x0FF0;
        cpu.bus.memory.write_byte(0x0FEF, 0x7F);
        cpu.bus.memory.write_byte(0x0FF0, 0xF7);

        run!(cpu.set(MemoryIndexedBitAndRegister(IX, -1, 0, B)));
        assert_eq!(0x7F, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0x7F, cpu.registers[B]);
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.set(MemoryIndexedBitAndRegister(IX, -1, 7, B)));
        assert_eq!(0xFF, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0xFF, cpu.registers[B]);
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.bus.memory.write_byte(0x0FEF, 0x80);
        cpu.bus.memory.write_byte(0x0FF0, 0x08);

        run!(cpu.set(MemoryIndexedBitAndRegister(IX, -1, 0, B)));
        assert_eq!(0x81, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0x81, cpu.registers[B]);
        assert_eq!(0x08, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.set(MemoryIndexedBitAndRegister(IX, -1, 7, B)));
        assert_eq!(0x81, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0x81, cpu.registers[B]);
        assert_eq!(0x08, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn res_memory_bit() {
        let mut cpu = System::default();
        cpu.registers[IX] = 0x0FF0;
        cpu.registers[HL] = 0xF00F;
        cpu.bus.memory.write_byte(0x0FEF, 0x7F);
        cpu.bus.memory.write_byte(0x0FF0, 0xF7);
        cpu.bus.memory.write_byte(0xF00F, 0x80);
        cpu.bus.memory.write_byte(0xF010, 0x08);

        run!(cpu.res(MemoryIndexedBit(IX, -1, 0)));
        assert_eq!(0x7E, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.res(MemoryIndexedBit(IX, -1, 7)));
        assert_eq!(0x7E, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.res(MemoryIndirectBit(HL, 0)));
        assert_eq!(0x80, cpu.bus.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.bus.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.res(MemoryIndirectBit(HL, 7)));
        assert_eq!(0x00, cpu.bus.memory.read_byte(0xF00F));
        assert_eq!(0x08, cpu.bus.memory.read_byte(0xF010));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }

    #[test]
    fn res_memory_bit_and_register() {
        let mut cpu = System::default();
        cpu.registers[B] = 0b1010_1010;
        cpu.registers[IX] = 0x0FF0;
        cpu.bus.memory.write_byte(0x0FEF, 0x7F);
        cpu.bus.memory.write_byte(0x0FF0, 0xF7);

        run!(cpu.res(MemoryIndexedBitAndRegister(IX, -1, 0, B)));
        assert_eq!(0x7E, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0x7E, cpu.registers[B]);
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.res(MemoryIndexedBitAndRegister(IX, -1, 7, B)));
        assert_eq!(0x7E, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0x7E, cpu.registers[B]);
        assert_eq!(0xF7, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        cpu.bus.memory.write_byte(0x0FEF, 0x80);
        cpu.bus.memory.write_byte(0x0FF0, 0x08);

        run!(cpu.res(MemoryIndexedBitAndRegister(IX, -1, 0, B)));
        assert_eq!(0x80, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0x80, cpu.registers[B]);
        assert_eq!(0x08, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);

        run!(cpu.res(MemoryIndexedBitAndRegister(IX, -1, 7, B)));
        assert_eq!(0x00, cpu.bus.memory.read_byte(0x0FEF));
        assert_eq!(0x00, cpu.registers[B]);
        assert_eq!(0x08, cpu.bus.memory.read_byte(0x0FF0));
        assert_eq!(0, cpu.registers[F] & DOCUMENTED_FLAGS);
    }
}

mod clock;
mod common;
mod implementation;
pub mod storage;

use crate::memory::*;
use clock::*;
pub use common::*;
use dez80::instruction::*;
use dez80::*;
use storage::*;

pub enum Z80Variant {
    NMOS, // Most Zilog and compatible NMOS-based CPUs
    CMOS, // Most Zilog and compatible CMOS-based CPUs
    NEC,  // NEC µPD780 family NMOS variant, which has an implementation quirk
}

/// Represents a Z80 CPU.
pub struct Z80 {
    clock: Clock,
    pub registers: RegisterSet,
    decoder: InstructionDecoder,
    instruction: Instruction, // Last decoded instruction
    pub wait: bool,           // WAIT input line
    pub busreq: bool,         // Bus request input line
    pub busack: bool,         // Bus acknowledge output line
    pub mreq: bool,           // Memory request output line
    pub iorq: bool,           // I/O request output line
    pub nmi: bool,            // Non-maskable interrupt input line
    pub int: bool,            // (Maskable) interrupt input line
    pub iff1: bool,           // Interrupt flip-flop IFF1
    pub iff2: bool,           // Interrupt flip-flop IFF2
    pub interrupt_mode: u8,   // Affected by the IM instruction, valid at 0..=2
    pub ports: [u8; 0x100],   // TODO: move this out and into a more sensible structure
    pub memory: MemoryController<u16>,
    variant: Z80Variant,
    elapsed_edges: ClockEdges, // The number of clock edges elapsed in the current instruction, hacky workaround, TODO: remove
}

impl Default for Z80 {
    fn default() -> Self {
        Z80 {
            clock: Default::default(),
            registers: Default::default(),
            decoder: InstructionDecoder::new(),
            instruction: Default::default(),
            wait: false,
            busreq: false,
            busack: false,
            mreq: false,
            iorq: false,
            nmi: false,
            int: false,
            iff1: false,
            iff2: false,
            interrupt_mode: 0,
            ports: [0u8; 0x100],
            memory: MemoryController::from_chip("RAM", MemoryChip::new(0x10000)),
            variant: Z80Variant::NMOS,
            elapsed_edges: ClockEdges(0),
        }
    }
}

impl Z80 {
    pub fn reset(&mut self) {
        // TODO: the reset process must be timed
        use RegisterPairType::*;

        let registers = &mut self.registers;
        registers[AF] = 0xFFFF;
        registers[BC] = 0xFFFF;
        registers[DE] = 0xFFFF;
        registers[HL] = 0xFFFF;

        registers[IX] = 0xFFFF;
        registers[IY] = 0xFFFF;

        registers[PC] = 0x0000;
        registers[SP] = 0xFFFF;

        registers[IR] = 0x0000;

        registers[AF_] = 0xFFFF;
        registers[BC_] = 0xFFFF;
        registers[DE_] = 0xFFFF;
        registers[HL_] = 0xFFFF;

        self.interrupt_mode = 0;
        self.iff1 = false;
        self.iff2 = false;
    }

    /// Handles clock synchronization given a step in execution represented by a `ClockTick`,
    /// inserting idle states as necessary.
    fn tick(&mut self, tick: ClockTick) {
        // TODO: fix this hack.
        // We want observability during syncs for tests,
        // and callback member functions don't support closures,
        // but tracking elapsed edges in the CPU is inappropriate.
        let mut sync = |edges: ClockEdges| {
            self.elapsed_edges = ClockEdges(self.elapsed_edges.0 + edges.0);
        };

        // Advance the clock, then synchronize the system.
        let edges = self.clock.tick(tick);
        sync(edges);

        // Sample BUSREQ and INT input lines on the rising edge of the clock.
        // The correct time to sample these lines is on the rising edge of the last clock of every machine cycle.
        // Since machine cycles can vary in length, and the length is not calculated in advance,
        // determining the exact time to sample the input lines is difficult.
        // Instead, sample the input lines with each rising edge of the clock. When execution of the machine
        // cycle completes and the generator is exhausted, the final sampled value will be correct.
        if self.clock.clock_edge == ClockEdge::Rising {
            // TODO: sample(busreq);
            // TODO: sample(int);
        }

        // Insert WAIT states on the falling edge of T2 of any machine cycle that accesses memory or I/O.
        if self.clock.clock_edge == ClockEdge::Falling
            && self.clock.clock_cycle == 2
            && (self.iorq || self.mreq)
        {
            // I/O operations always have one automatic WAIT state.
            if self.iorq {
                sync(ClockEdges(2));
            }
            // Sample the input line and insert WAIT states until it is deactivated.
            while self.wait {
                sync(ClockEdges(2));
            }
        }

        // Release the system bus at the end of a machine cycle if it was requested,
        // and wait for it to become available again.
        if tick == ClockTick::MachineCycle {
            while self.busreq {
                // TODO: sample(busreq);
                // address bus, data bus, mreq, rd, wr, iorq, rfsh [tristate control signals] in high impedance
                self.busack = true;
                // Synchronize without ticking the clock, as those states are not part of an actual machine cycle.
                // Keeping the clock in sync with canonical instruction timing without added delays makes testing
                // and WAIT state insertion easier.
                sync(ClockEdges(2));
            }
            // This occurs on the falling edge of the final clock period.
            self.busack = false;
        }
    }

    /// Runs the CPU for a single fetch-decode-execute cycle.
    /// Returns the number of clock edges elapsed in the cycle.
    pub fn step(&mut self) -> ClockEdges {
        use InstructionType::*;

        // Reset the clock to mark the beginning of an instruction cycle.
        self.clock.reset();
        self.elapsed_edges = ClockEdges(0);

        // TODO: handle NMI and INT input lines
        /*
            // BUSREQ has priority over interrupts. Unknown if it delays or cancels interrupt responses.
            // TODO: queue up interrupts instead of executing them immediately.
            // Their lengths must be counted, and they must include refresh cycles.
            // TODO: if BUSREQ is activated, NMI should be queued after it,
            // i.e. after BUSREQ is deactivated.
            // TODO: if RESET is activated, NMI should be queued after the first
            // "program step" (instruction?) that follows the reset.
            // TODO: handle interrupt device prioritization/daisy-chain,
            // interrupt nesting, ...
            if self.nmi {
                // TODO: fetch the next instruction prior to this (but ignore it).
                self.call(Operand::DoubletImmediate(0x0066), None);

                // Store IFF1 in IFF2 and reset the former.
                // The NMI routine is expected to end with a RETN,
                // which will restore IFF1.
                self.iff2 = self.iff1;
                self.iff1 = false;
            }

            if self.int && self.iff1 && instruction_type != Ei {
                // TODO: generate a proper M1 cycle with 2 automatic
                // wait states and correct timing for interrupt processing
                match self.interrupt_mode {
                    // TODO: the device should place a 1-byte instruction opcode
                    // on the data bus during the M1 cycle. If the opcode is not
                    // a 1-byte instruction, next bytes in memory starting at PC
                    // are read to complete the instruction, but PC should not
                    // move forward.
                    0 => unimplemented!(),
                    1 => self.call(Operand::DoubletImmediate(0x0038), None),
                    // TODO: the device should place a 7-bit index on the
                    // data bus during the M1 cycle, and the CPU should
                    // call the memory location at
                    // ```self.registers[SingleRegisterType::I] as u16 << 8 |
                    // self.data_bus & 0b1111_1110```
                    2 => unimplemented!(),
                    _ => unreachable!(),
                }

                // Reset interrupt masks.
                self.iff1 = false;
                self.iff2 = false;
            }
        */

        self.decoder.reset();

        // Loop through opcode and operand fetch cycles until the instruction is decodable.
        loop {
            use ClockTick::*;
            use DecodingState::*;

            // Attempt to decode the next instruction and progress according to the decoding state.
            let result = self.decoder.try_decode();
            let Err(state) = result else {
                self.instruction = result.unwrap();
                break;
            };

            match state {
                RootOpcode | ExtendedOpcode | IndexedOpcode | BitwiseOpcode => {
                    // All opcode fetch cycles, including multi-byte opcodes, are considered to be M1.
                    // Thus, reset the machine cycle counter if we need to fetch an opcode.
                    // Indexed bitwise instruction opcodes are excluded, as they are technically
                    // memory read cycles, and do not set the M1 output line or refresh memory.
                    self.clock.machine_cycle = 1;
                    self.fetch_opcode();
                }
                IndexedBitwiseOpcode => {
                    // This is an internal 5T cycle for displacement computation with a parallel opcode fetch.
                    let current_pc = self.registers[RegisterPairType::PC];
                    self.registers[RegisterPairType::PC] = current_pc.wrapping_add(1);
                    self.mreq = true;

                    self.tick(ClockCycle); // M1T2(0)
                                           // We need to tick to the falling edge of M1T2 in order for the tick
                                           // function to handle wait states.
                                           // TODO: find a more elegant/less error-prone way to do this.
                                           // For example by using an edge count argument and automatically
                                           // inserting a sync step before WAIT line sampling in the tick function.
                    self.tick(ClockEdge); // M1T2(1)
                    self.decoder.push_byte(self.memory.read_byte(current_pc));
                    self.tick(ClockCycle); // M1T3
                    self.mreq = false;

                    // Two extra clock cycles are needed for displacement computation.
                    self.tick(ClockCycle); // M1T4
                    self.tick(ClockCycle); // M1T5

                    self.tick(MachineCycle);
                }
                RootOperand | ExtendedOperand | IndexedOperand | IndexedBitwiseOperand => {
                    self.fetch_operand();
                }
            }
        }

        // An instruction has been decoded, now execute it.

        // TODO: we should try not to rely on this hack.
        let (src, dst) = (
            self.instruction
                .source
                .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
            self.instruction
                .destination
                .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
        );
        let wrapped_dst = self.instruction.destination; // for IN (C)

        match self.instruction.r#type {
            // Run supported instructions
            Nop => self.nop(),
            Ld => self.ld(src, dst),
            Inc => self.inc(dst),
            Dec => self.dec(dst),
            Rl => self.rl(dst),
            Rla => self.rla(),
            Rlc => self.rlc(dst),
            Rlca => self.rlca(),
            Rr => self.rr(dst),
            Rra => self.rra(),
            Rrc => self.rrc(dst),
            Rrca => self.rrca(),
            Sla => self.sla(dst),
            Sll => self.sll(dst),
            Sra => self.sra(dst),
            Srl => self.srl(dst),
            Add => self.add(src, dst),
            Adc => self.adc(src, dst),
            Sub => self.sub(src),
            Sbc => self.sbc(src, dst),
            And => self.and(src),
            Or => self.or(src),
            Xor => self.xor(src),
            Cp => self.cp(src),
            Cpl => self.cpl(),
            Ex => self.ex(src, dst),
            Exx => self.exx(),
            Jp(cond) | Jr(cond) => self.jp(src, cond),
            Daa => self.daa(),
            Djnz => self.djnz(src),
            Scf => self.scf(),
            Ccf => self.ccf(),
            Halt => self.halt(),
            Push => self.push(src),
            Pop => self.pop(dst),
            Rst(addr) => self.rst(addr),
            Call(cond) => self.call(src, cond),
            Ret(cond) => self.ret(cond),
            Reti => self.reti(),
            Retn => self.retn(),
            In => self.r#in(src, wrapped_dst),
            Out => self.out(src, dst),
            Di => self.di(),
            Ei => self.ei(),
            Im(mode) => self.im(mode),
            Neg => self.neg(),
            Bit => self.bit(dst),
            Set => self.set(dst),
            Res => self.res(dst),
            Rld => self.rld(),
            Rrd => self.rrd(),
            Ini => self.ini(),
            Outi => self.outi(),
            Ind => self.ind(),
            Outd => self.outd(),
            Inir => self.inir(),
            Otir => self.otir(),
            Indr => self.indr(),
            Otdr => self.otdr(),
            Ldd => self.ldd(),
            Cpd => self.cpd(),
            Ldi => self.ldi(),
            Cpi => self.cpi(),
            Lddr => self.lddr(),
            Cpdr => self.cpdr(),
            Ldir => self.ldir(),
            Cpir => self.cpir(),
            Inva => self.nop(),
        };

        self.elapsed_edges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_cpu() {
        let mut cpu: Z80 = Z80::default();
        cpu.memory
            .write_byte(cpu.registers[RegisterPairType::PC], 0x00); // NOP

        assert_eq!(ClockEdges::from_cycles(4), cpu.step());
    }

    #[test]
    fn run_instruction() {
        let opcode = [0x04]; // INC B

        let mut cpu: Z80 = Z80::default();
        for i in 0..opcode.len() {
            cpu.memory.write_byte(
                cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
                opcode[i],
            );
        }

        cpu.step();

        assert_eq!(opcode.len(), cpu.registers[RegisterPairType::PC] as usize);
    }

    #[test]
    fn run_infinite_loop() {
        let opcode = [0x18, 0xFE]; // JR -2

        let mut cpu: Z80 = Z80::default();
        cpu.registers[RegisterPairType::PC] = 0;

        for i in 0..opcode.len() {
            cpu.memory.write_byte(
                cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
                opcode[i],
            );
        }

        cpu.step();

        assert_eq!(0, cpu.registers[RegisterPairType::PC]);
    }
}

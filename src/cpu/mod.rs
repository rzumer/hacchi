mod clock;
mod implementation;
pub mod storage;

use crate::io::*;
use crate::memory::*;
use clock::*;
pub use clock::{ClockEdges, ClockTick};
pub use dez80::*;
use dez80::{instruction::*, register::*};
use storage::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Z80Variant {
    NMOS, // Most Zilog and compatible NMOS-based CPUs
    CMOS, // Most Zilog and compatible CMOS-based CPUs
    NEC,  // NEC µPD780 family NMOS variant, which has an implementation quirk
}

/// Represents the state of the flags register.
/// During execution, flag assignment follows instruction execution and spills into the
/// following opcode fetch cycle. When this overlaps with an SCF or CCF instruction, it
/// affects the bit flags set by those instructions. Since we do not delay flag-setting
/// due to the design complexity this would entail, we track the state of the flags register
/// to determine whether to ignore flags when executing an SCF or CCF instructions.
#[derive(Clone, Copy, PartialEq)]
enum FlagState {
    /// Flags are assigned as part of an instruction, but have not yet been processed.
    Assigned,
    /// Flags were assigned a value in the previous instruction cycle and are being processed.
    Processing,
    /// Flags were untouched in the last instruction cycle.
    Stable,
}

/// Represents a Z80 CPU.
pub struct Z80<'a> {
    clock: Clock,
    decoder: InstructionDecoder,
    flag_state: FlagState,
    refresh_counter: ClockEdges,
    pub registers: RegisterSet,
    pub pins: PinSet,
    pub instruction: Instruction, // Last decoded instruction
    pub busreq: bool,             // Bus request input line
    pub nmi: bool,                // Non-maskable interrupt input line
    pub int: bool,                // (Maskable) interrupt input line
    pub iff1: bool,               // Interrupt flip-flop IFF1
    pub iff2: bool,               // Interrupt flip-flop IFF2
    pub interrupt_mode: u8,       // Affected by the IM instruction, valid at 0..=2
    pub ports: [u8; 0x100],       // TODO: move this out and into a more sensible structure
    pub memory: MemoryController<u16>,
    pub variant: Z80Variant,
    pub sync: Box<dyn FnMut(ClockEdges) + 'a>,
}

impl<'a> Default for Z80<'a> {
    fn default() -> Self {
        Z80 {
            clock: Default::default(),
            decoder: Default::default(),
            flag_state: FlagState::Stable,
            refresh_counter: Default::default(),
            registers: Default::default(),
            pins: Default::default(),
            instruction: Default::default(),
            busreq: false,
            nmi: false,
            int: false,
            iff1: false,
            iff2: false,
            interrupt_mode: 0,
            ports: [0u8; 0x100],
            memory: MemoryController::from_chip("RAM", MemoryChip::new(0x10000)),
            variant: Z80Variant::NMOS,
            sync: Box::new(|_| {}),
        }
    }
}

impl<'a> Z80<'a> {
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

    /// Runs the instruction stored in the CPU's internal state.
    pub fn execute_instruction(&mut self) {
        let (src, dst) = (
            self.instruction
                .source
                .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
            self.instruction
                .destination
                .unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
        );

        use InstructionType::*;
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
            In => self.r#in(src, self.instruction.destination),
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
    }

    /// Handles clock synchronization given a step in execution represented by a `ClockTick`,
    /// inserting idle states as necessary.
    pub fn tick(&mut self, tick: ClockTick) {
        // If we are about to tick past the falling edge of T2 when the WAIT line should be sampled,
        // insert an edge tick and synchronize ahead of it, then process the requested tick.
        let wait_cycle =
            self.clock.clock_cycle == 2 && (self.pins.iorq.get() || self.pins.mreq.get());
        if wait_cycle && self.clock.clock_edge == ClockEdge::Rising && tick != ClockTick::ClockEdge
        {
            self.tick(ClockTick::ClockEdge);
        }

        // Advance the clock, then synchronize the system.
        let edges = self.clock.tick(tick);
        self.pins
            .clk
            .set(self.clock.clock_edge == ClockEdge::Falling);
        (self.sync)(edges);

        // Sample BUSREQ and INT input lines on the rising edge of the clock.
        // The correct time to sample these lines is on the rising edge of the last clock of every machine cycle.
        // Since machine cycles can vary in length, and the length is not calculated in advance,
        // determining the exact time to sample the input lines is difficult.
        // Instead, sample the input lines with each rising edge of the clock. When execution of the machine
        // cycle completes and the generator is exhausted, the final sampled value will be correct.
        if self.clock.clock_edge == ClockEdge::Rising {
            self.busreq = self.pins.busrq.get();
            self.int = self.pins.int.get();
        }
        // Update the memory refresh edge counter and signal.
        // Since it always lasts 2 clock cycles regardless of machine cycle duration,
        // it is easier to count down its duration here than externally.
        if self.pins.rfsh.get() {
            self.refresh_counter -= ClockEdges(1);
            self.pins.rfsh.set(self.refresh_counter > ClockEdges(0));
        }

        // Insert WAIT states on the falling edge of T2 of any machine cycle that accesses memory or I/O.
        if wait_cycle && self.clock.clock_edge == ClockEdge::Falling {
            // I/O operations always have one automatic WAIT state.
            if self.pins.iorq.get() {
                (self.sync)(ClockEdges(2));
            }
            // Sample the input line and insert WAIT states until it is deactivated.
            while self.pins.wait.get() {
                (self.sync)(ClockEdges(2));
            }
        }

        // Release the system bus at the end of a machine cycle if it was requested,
        // and wait for it to become available again.
        if tick == ClockTick::MachineCycle || tick == ClockTick::InstructionCycle {
            while self.busreq {
                self.busreq = self.pins.busrq.get();
                // address bus, data bus, mreq, rd, wr, iorq, rfsh [tristate control signals] in high impedance
                self.pins.busack.set(true);
                // Synchronize without ticking the clock, as those states are not part of an actual machine cycle.
                // Keeping the clock in sync with canonical instruction timing without added delays makes testing
                // and WAIT state insertion easier.
                (self.sync)(ClockEdges(2));
            }
            // This occurs on the falling edge of the final clock period.
            self.pins.busack.set(false);
        }
    }

    /// Runs the CPU for a single fetch-decode-execute cycle.
    pub fn step(&mut self) {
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
        // TODO: unhackify this.
        let mut displaced = false;
        let mut displacement = None;
        loop {
            use ClockTick::*;
            use DecodingState::*;

            // Attempt to decode the next instruction and progress according to the decoding state.
            let result = self.decoder.try_decode();
            let Err(state) = result else {
                // An instruction was decoded successfully.
                self.instruction = result.unwrap();
                // If the instruction has a displacement operand, there is 5T machine cycle following
                // the displacement fetch cycle that is used to compute the effective address.
                if displaced {
                    // Add a 5T machine cycle to compute the displacement for indexed instructions.
                    self.tick(MachineCycle);
                    self.tick(ClockCycle);
                    self.tick(ClockCycle);
                    self.tick(ClockCycle);
                    self.tick(ClockCycle);
                }
                break;
            };

            self.flag_state = match self.flag_state {
                FlagState::Assigned => FlagState::Processing,
                _ => FlagState::Stable,
            };

            let byte = match state {
                RootOpcode => {
                    // This is the first opcode read cycle, so do not tick.
                    let opcode = self.fetch_opcode();
                    // Unfortunate hack: DJNZ has an extended M1 cycle prior to
                    // an operand read, so we need to extend it mid-decode.
                    // This is the only place where we definitely know that this
                    // is a root opcode, and can match the fetched byte, so it needs
                    // to be done here to avoid extending prefixed instructions.
                    if opcode == 0x10 {
                        self.tick(ClockCycle);
                    }
                    opcode
                }
                ExtendedOpcode | IndexedOpcode | BitwiseOpcode => {
                    // We need to tick the clock here to advance to the next machine cycle,
                    // but prefixed opcode fetch cycles are categorized as M1 cycles, so we
                    // do not want to increment the machine cycle count.
                    // By setting it to 0, we can let the clock increment it back to 1.
                    // Indexed bitwise instruction opcodes are excluded, as they are technically
                    // memory read cycles, and do not set the M1 output line or refresh memory.
                    self.clock.machine_cycle = 0;
                    self.tick(MachineCycle);
                    self.fetch_opcode()
                }
                IndexedOperand | IndexedBitwiseOpcode if displaced => {
                    // This is an internal 5T cycle for displacement computation with a parallel memory read.
                    displaced = false;
                    self.tick(MachineCycle);
                    self.fetch_with_overlapped_displacement()
                }
                IndexedDisplacement | IndexedBitwiseDisplacement => {
                    // A displacement fetch is a regular operand read, but we track it to ensure
                    // that the displacement computation machine cycle is inserted at the right time.
                    // We exclude `RootDisplacement` here, because displaced instructions in that
                    // table are conditional, so the displacement operand may be ignored entirely.
                    displaced = true;
                    self.tick(MachineCycle);
                    displacement = Some(self.fetch_operand());
                    displacement.unwrap()
                }
                _ => {
                    // Regular operand fetch.
                    self.tick(MachineCycle);
                    self.fetch_operand()
                }
            };
            self.decoder.push_byte(byte);
        }

        // Set the WZ register pair to the effective address for indexed instructions.
        // The final result is set on the final clock of the displacement computation
        // machine cycle, which always occurs last in the decoding loop.
        // TODO: this does not handle the staggered timing of W/Z writes, and it would be
        // cleaner to set this in fetch cycles, or within the decoding loop, but this is
        // non-trivial due to the lack of contextual information before decoding is complete.
        if let Some(idx) = displacement {
            match self.instruction.opcode.prefix {
                Some(OpcodePrefix::Indexed(reg)) | Some(OpcodePrefix::IndexedBitwise(reg)) => {
                    self.registers[RegisterPairType::WZ] =
                        (self.registers[reg] as i32 + idx as i32) as u16;
                }
                _ => unreachable!(),
            }
        }

        // An instruction has been decoded, now execute it. At this time we are still in M1.
        self.execute_instruction();

        // Finalize the instruction. This is done at the very end of execution to
        // avoid relying on instruction implementations to close out the M1 cycle,
        // while allowing them to extend it past the opcode/operand fetch-decode step.
        // This tick resets the clock instead of incrementing the machine cycle count.
        self.tick(ClockTick::InstructionCycle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_cpu() {
        let mut cpu: Z80 = Z80::default();
        let mut total_edges = ClockEdges(0);
        cpu.sync = Box::new(|edges| {
            total_edges += edges;
        });
        cpu.memory
            .write_byte(cpu.registers[RegisterPairType::PC], 0x00); // NOP
        cpu.step();
        drop(cpu);
        assert_eq!(ClockEdges::from_cycles(4), total_edges);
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

    #[test]
    fn run_halted() {
        let opcode = [0x76]; // HALT

        let mut cpu: Z80 = Z80::default();
        cpu.registers[RegisterPairType::PC] = 0;

        for i in 0..opcode.len() {
            cpu.memory.write_byte(
                cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
                opcode[i],
            );
        }

        // The program counter moves forward to decode the HALT
        // instruction before it actually takes effect.
        cpu.step();
        assert_eq!(1, cpu.registers[RegisterPairType::PC]);
        assert_eq!(1, cpu.registers[SingleRegisterType::R]);
        assert_eq!(true, cpu.pins.halt.get());

        // While the CPU remains halted, the program counter does not
        // get incremented, but memory refresh still occurs.
        cpu.step();
        assert_eq!(1, cpu.registers[RegisterPairType::PC]);
        assert_eq!(2, cpu.registers[SingleRegisterType::R]);
        assert_eq!(true, cpu.pins.halt.get());
    }
}

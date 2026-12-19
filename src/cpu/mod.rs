//! A clock-edge-precise Z80 CPU emulator.
//!
//! The CPU only interacts with the rest of the system through its pins. It is implemented with asynchronous functions
//! that are suspended until the next clock edge, such that [`Z80::execute`] can be driven one edge at a time along
//! with other devices. [`Z80::step`] is a simpler alternative to run an instruction to completion.

mod bus;
mod implementation;
pub mod io;
pub mod storage;

use bus::BusInterface;
pub use dez80::*;
use dez80::{instruction::*, register::*};
use io::*;
use std::{
    future::{poll_fn, Future},
    mem,
    pin::{pin, Pin},
    rc::Rc,
    task::{Context, Poll, Waker},
};
use storage::*;

#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Z80Variant {
    /// Most Zilog and compatible NMOS-based CPUs
    NMOS,
    /// Later Zilog CMOS-based CPUs, such as the Z84C0006PEC. SCF and CCF set the undocumented flags as on NMOS
    /// models, and consistently so on chips made from 1990 to 2019 according to David Banks:
    /// <https://github.com/hoglet67/Z80Decoder/wiki/Unstable-CCF-SCF-Behaviour>
    ///
    /// Maskable interrupts are not accepted after LD A,I and LD A,R. CMOS models of other manufacturers differ
    /// on both points, and only [`Z80Variant::ST`] is emulated among them.
    CMOS,
    /// NEC µPD780 family NMOS variant
    NEC,
    /// STMicroelectronics CMOS variant, modeled after the Z84C00HB6
    ST,
}

/// Represents the state of the flags register.
/// During execution, flag assignment follows instruction execution and spills into the
/// following opcode fetch cycle. When this overlaps with an SCF or CCF instruction, it
/// affects the bit flags set by those instructions. Since we do not delay flag-setting
/// due to the design complexity this would entail, we track the state of the flags register
/// to determine whether to ignore flags when executing an SCF or CCF instructions.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum FlagState {
    /// Flags are assigned as part of an instruction, but have not yet been processed.
    Assigned,
    /// Flags were assigned a value in the previous instruction cycle and are being processed.
    Processing,
    /// Flags were untouched in the last instruction cycle.
    Stable,
}

/// Represents a Z80 CPU.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Z80 {
    flag_state: FlagState,
    bus: Rc<BusInterface>,
    int: bool, // Last sampled state of the maskable interrupt line, if enabled
    nmi: bool, // Last sampled state of the non-maskable interrupt edge detection
    pub registers: RegisterSet,
    pub pins: Rc<PinSet>, // Shared with other components of the system
    // It is decoded again whenever it is needed, so it is not part of a saved state.
    #[cfg_attr(feature = "state", serde(skip))]
    pub instruction: Instruction, // Last decoded instruction
    pub nmi_ack: bool,      // Non-maskable interrupt request acknowledged flag
    pub int_ack: bool,      // Maskable interrupt request acknowledged flag
    pub iff1: bool,         // Maskable interrupts enabled flip-flop IFF1
    pub iff2: bool,         // Maskable interrupts enabled flip-flop IFF2
    pub interrupt_mode: u8, // Affected by the IM instruction, valid at 0..=2
    pub variant: Z80Variant,
}

impl Default for Z80 {
    fn default() -> Self {
        Z80 {
            flag_state: FlagState::Stable,
            bus: Default::default(),
            int: false,
            nmi: false,
            registers: Default::default(),
            pins: Default::default(),
            instruction: Default::default(),
            nmi_ack: false,
            int_ack: false,
            iff1: false,
            iff2: false,
            interrupt_mode: 0,
            variant: Z80Variant::NMOS,
        }
    }
}

impl Z80 {
    /// Sets the registers to their state after the CPU is powered on.
    ///
    /// According to tests described in The Undocumented Z80 Documented, AF and SP are set to 0xFFFF, and the other
    /// registers are undefined. As it suggests, set all of them to 0xFFFF.
    pub fn power_on(&mut self) {
        use RegisterPairType::*;

        for pair in [AF, BC, DE, HL, AF_, BC_, DE_, HL_, IX, IY, SP, WZ] {
            self.registers[pair] = 0xFFFF;
        }
        self.reset();
    }

    /// Resets the CPU immediately. To reset it in the same way as the hardware, use the RESET pin instead.
    ///
    /// As documented by Zilog, this disables maskable interrupts, selects interrupt mode 0, clears the PC, I and R
    /// registers, and deactivates all outputs. Other registers are not affected: The Undocumented Z80 Documented states
    /// that AF and SP are also set to 0xFFFF, but they are preserved in a simulation of the Visual 6502 project's netlist.
    pub fn reset(&mut self) {
        self.registers[RegisterPairType::PC] = 0x0000;
        self.registers[RegisterPairType::IR] = 0x0000;
        self.interrupt_mode = 0;
        self.iff1 = false;
        self.iff2 = false;

        // Discard any outstanding requests.
        self.bus.reset();
        self.int = false;
        self.nmi = false;
        self.int_ack = false;
        self.nmi_ack = false;
        self.pins.nmi.reset();

        for output in [
            &self.pins.m1,
            &self.pins.mreq,
            &self.pins.iorq,
            &self.pins.rd,
            &self.pins.wr,
            &self.pins.rfsh,
            &self.pins.halt,
            &self.pins.busack,
        ] {
            output.set(false);
        }
    }

    async fn fetch_decode_instruction(&mut self) {
        use DecodingState::*;

        self.instruction = Instruction::default();

        // The bytes of the instruction fetched so far. The longest ones have an ED prefix and a 16-bit operand, along with
        // a DD or FD prefix that has no effect.
        let mut bytes = [0; 5];
        let mut length = 0;
        // What the next byte stands for
        let mut state = RootOpcode;

        // Loop through opcode and operand fetch cycles until the instruction is decodable.
        // TODO: unhackify this.
        let mut displaced = false;
        let mut displacement = None;
        loop {
            self.flag_state = match self.flag_state {
                FlagState::Assigned => FlagState::Processing,
                _ => FlagState::Stable,
            };

            let byte = match state {
                RootOpcode => {
                    let opcode = self.fetch_opcode().await;

                    if self.nmi_ack {
                        // The NMI acknowledge cycle ignores whatever opcode was fetched and calls the NMI service routine.
                        self.call(Operand::DoubletImmediate(0x0066), None).await;
                        // Any NMI requested during the response is discarded. Devices can only request another one from
                        // the beginning of the next instruction, which is always executed before servicing it.
                        self.nmi = false;
                        self.nmi_ack = false;
                        self.bus.nmi_serviced.set(true);
                        break;
                    } else if self.int_ack {
                        match self.interrupt_mode {
                            0 | 1 => {
                                // In interrupt modes 0 and 1, opcodes are provided by the interrupting device or overridden internally.
                                // In mode 0, the acknowledge flag remains set until the instruction is fully decoded, as every opcode
                                // byte is fetched with an acknowledge cycle, and PC is not incremented by operand fetches.
                            }
                            2 => {
                                self.push(Operand::RegisterPairImplied(RegisterPairType::PC)).await;
                                // Zilog documentation states that the least significant bit of the vector must be zero,
                                // but the CPU does not enforce it, and uses the value on the data bus as it is.
                                let vector = (self.registers[SingleRegisterType::I] as u16) << 8
                                    | opcode as u16;
                                self.ld(
                                    Operand::MemoryDirect(vector),
                                    Operand::RegisterPairImplied(RegisterPairType::PC),
                                )
                                .await;
                                // As with other calls, WZ holds the address of the service routine.
                                self.registers[RegisterPairType::WZ] =
                                    self.registers[RegisterPairType::PC];
                                break;
                            }
                            _ => unimplemented!("invalid interrupt mode {}", self.interrupt_mode),
                        }
                    }

                    // Unfortunate hack: DJNZ has an extended M1 cycle prior to
                    // an operand read, so we need to extend it mid-decode.
                    // This is the only place where we definitely know that this
                    // is a root opcode, and can match the fetched byte, so it needs
                    // to be done here to avoid extending other prefixed instructions.
                    if opcode == 0x10 {
                        self.extend_machine_cycle(1).await;
                    }
                    opcode
                }
                ExtendedOpcode | IndexedOpcode | BitwiseOpcode => {
                    // Prefixed opcodes are fetched with M1 cycles as well. Indexed bitwise instruction
                    // opcodes are excluded, as they are technically fetched with memory read cycles,
                    // which do not set the M1 output line or refresh memory.
                    let opcode = self.fetch_opcode().await;

                    // Only the last of several consecutive DD and FD prefixes has an effect. Discard the others
                    // since any number of them can precede an instruction, and the decoder is recursive.
                    if matches!(opcode, 0xDD | 0xFD) && state == IndexedOpcode {
                        length = 0;
                    }

                    // DD and FD prefixes have no effect on DJNZ, so its M1 cycle is extended as usual.
                    if opcode == 0x10 && state == IndexedOpcode {
                        self.extend_machine_cycle(1).await;
                    }
                    opcode
                }
                IndexedOperand | IndexedBitwiseOpcode if displaced => {
                    // This is an internal 5T cycle for displacement computation with a parallel memory read.
                    displaced = false;
                    self.fetch_with_overlapped_displacement().await
                }
                IndexedDisplacement | IndexedBitwiseDisplacement => {
                    // A displacement fetch is a regular operand read, but we track it to ensure
                    // that the displacement computation machine cycle is inserted at the right time.
                    // We exclude `RootDisplacement` here, because displaced instructions in that
                    // table are conditional, so the displacement operand may be ignored entirely.
                    displaced = true;
                    let operand = self.fetch_operand().await;
                    displacement = Some(operand);
                    operand
                }
                _ => {
                    // Regular operand fetch.
                    self.fetch_operand().await
                }
            };
            bytes[length] = byte;
            length += 1;

            // Attempt to decode the instruction, and progress according to the decoding state.
            match Instruction::decode_one(&mut &bytes[..length]) {
                Ok(instruction) => {
                    self.instruction = instruction;
                    // If the instruction has a displacement operand, there is 5T machine cycle following
                    // the displacement fetch cycle that is used to compute the effective address.
                    if displaced {
                        // Add a 5T machine cycle to compute the displacement for indexed instructions.
                        self.internal_cycle(5).await;
                    }
                    break;
                }
                Err(next_state) => state = next_state,
            }
        }

        // The interrupt response is complete once its instruction has been fetched.
        self.int_ack = false;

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
                        self.registers[reg].wrapping_add_signed(idx as i8 as i16);
                }
                _ => unreachable!(),
            }
        }
    }

    /// Runs the instruction stored in the CPU's internal state.
    async fn execute_instruction(&mut self) {
        let (src, dst) = (
            self.instruction.source.unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
            self.instruction.destination.unwrap_or(Operand::RegisterImplied(SingleRegisterType::A)),
        );

        use InstructionType::*;
        match self.instruction.r#type {
            // Run supported instructions
            Nop => self.nop(),
            Ld => self.ld(src, dst).await,
            Inc => self.inc(dst).await,
            Dec => self.dec(dst).await,
            Rl => self.rl(dst).await,
            Rla => self.rla(),
            Rlc => self.rlc(dst).await,
            Rlca => self.rlca(),
            Rr => self.rr(dst).await,
            Rra => self.rra(),
            Rrc => self.rrc(dst).await,
            Rrca => self.rrca(),
            Sla => self.sla(dst).await,
            Sll => self.sll(dst).await,
            Sra => self.sra(dst).await,
            Srl => self.srl(dst).await,
            Add => self.add(src, dst).await,
            Adc => self.adc(src, dst).await,
            Sub => self.sub(src).await,
            Sbc => self.sbc(src, dst).await,
            And => self.and(src).await,
            Or => self.or(src).await,
            Xor => self.xor(src).await,
            Cp => self.cp(src).await,
            Cpl => self.cpl(),
            Ex => self.ex(src, dst).await,
            Exx => self.exx().await,
            Jp(cond) | Jr(cond) => self.jp(src, cond).await,
            Daa => self.daa(),
            Djnz => self.djnz(src).await,
            Scf => self.scf(),
            Ccf => self.ccf(),
            Halt => self.halt(),
            Push => self.push(src).await,
            Pop => self.pop(dst).await,
            Rst(addr) => self.rst(addr).await,
            Call(cond) => self.call(src, cond).await,
            Ret(cond) => self.ret(cond).await,
            Reti => self.reti().await,
            Retn => self.retn().await,
            In => self.r#in(src, self.instruction.destination).await,
            Out => self.out(src, dst).await,
            Di => self.di(),
            Ei => self.ei(),
            Im(mode) => self.im(mode),
            Neg => self.neg().await,
            Bit => self.bit(dst).await,
            Set => self.set(dst).await,
            Res => self.res(dst).await,
            Rld => self.rld().await,
            Rrd => self.rrd().await,
            Ini => self.ini().await,
            Outi => self.outi().await,
            Ind => self.ind().await,
            Outd => self.outd().await,
            Inir => self.inir().await,
            Otir => self.otir().await,
            Indr => self.indr().await,
            Otdr => self.otdr().await,
            Ldd => self.ldd().await,
            Cpd => self.cpd().await,
            Ldi => self.ldi().await,
            Cpi => self.cpi().await,
            Lddr => self.lddr().await,
            Cpdr => self.cpdr().await,
            Ldir => self.ldir().await,
            Cpir => self.cpir().await,
            Inva => self.nop(),
        };
    }

    /// Runs a single instruction or interrupt response, or a reset if the RESET line is activated.
    ///
    /// The function is suspended until the next clock edge whenever the CPU is done with the current one. The first time
    /// it is polled, it waits for the rising edge that marks the beginning of the instruction, and it completes upon
    /// being polled for the falling edge of its last clock cycle.
    ///
    /// The RESET line is sampled on every rising edge. Zilog requires it to be active for at least 3 clock cycles.
    /// Shorter pulses can have other effects, such as the [special reset], which are not emulated.
    /// If an instruction is aborted, the registers that it modifies may not be in the same state as on real hardware.
    ///
    /// [special reset]: https://github.com/redcode/Z80/wiki/Z80-Special-Reset
    pub async fn execute(&mut self) {
        let (bus, pins) = (self.bus.clone(), self.pins.clone());
        let mut operation = pin!(self.run_operation());
        let mut has_started = false;

        poll_fn(|context| {
            if !mem::replace(&mut has_started, true) || bus.clock_edge(&pins) {
                operation.as_mut().poll(context)
            } else {
                Poll::Pending
            }
        })
        .await
    }

    /// Runs a single instruction or interrupt response, or a reset if the RESET line is activated.
    /// This function has to be resumed by the [`BusInterface`].
    async fn run_operation(&mut self) {
        let bus = self.bus.clone();
        if !Self::run_until_reset(&bus, pin!(self.run_instruction())).await {
            self.reset();
            self.leave_reset().await;
        }
    }

    /// Runs a single instruction or interrupt response.
    async fn run_instruction(&mut self) {
        // Fetch and decode the next instruction.
        self.fetch_decode_instruction().await;

        // An instruction has been decoded, now execute it.
        self.execute_instruction().await;

        // Interrupt requests are sampled on the rising edge of the last clock cycle of the instruction,
        // then IFF1 and HALT are cleared on its falling edge. Therefore, a pulse occurring on the NMI line
        // on or after the falling edge is only accepted after the following instruction.
        if self.nmi || self.int {
            // Non-maskable interrupts have priority over maskable ones.
            // The NMI edge detection is only reset once the response is complete.
            self.nmi_ack = self.nmi;
            self.int_ack = !self.nmi_ack;

            // Clear IFF1 and the HALT line. IFF2 is only cleared by maskable interrupts.
            // Some documentation states that IFF1 is copied to IFF2 when an NMI is accepted. If that were
            // the case, a nested NMI would clear IFF2, since IFF1 was already cleared by the first NMI.
            // However, tests described in The Undocumented Z80 Documented show that IFF2 remains set.
            if self.int_ack {
                self.iff2 = false;
            }
            self.iff1 = false;
            self.pins.halt.set(false);
        }
    }

    /// Runs a single instruction or interrupt response to completion.
    ///
    /// The given function is called after every clock edge, so that other devices can react to the outputs of the CPU and
    /// drive its inputs, which are sampled on the following edges. At a minimum, it should respond to memory accesses.
    pub fn step(&mut self, on_clock_edge: impl FnMut(&PinSet)) {
        let (bus, pins) = (self.bus.clone(), self.pins.clone());
        drive(&bus, &pins, pin!(self.run_operation()), on_clock_edge);
    }
}

/// Drives an operation of the CPU to completion, while toggling the CLK line and calling the given
/// function on every clock edge.
fn drive<T>(
    bus: &BusInterface,
    pins: &PinSet,
    mut operation: Pin<&mut impl Future<Output = T>>,
    mut on_clock_edge: impl FnMut(&PinSet),
) -> T {
    // The operation is resumed as needed, so it does not have to be woken up.
    let mut context = Context::from_waker(Waker::noop());

    // Operations begin by requesting a machine cycle, unless they do not take any time.
    let mut state = operation.as_mut().poll(&mut context);
    loop {
        if let Poll::Ready(output) = state {
            return output;
        }

        pins.clk.set(!pins.clk.get());
        if bus.clock_edge(pins) {
            state = operation.as_mut().poll(&mut context);
        }
        on_clock_edge(pins);
    }
}

/// Runs an operation of the CPU in a test system to completion, for instance `run!(cpu.ld(source, destination))`.
#[cfg(test)]
macro_rules! run {
    ($system:ident.$operation:ident($($argument:expr),* $(,)?)) => {{
        let System { cpu, bus } = &mut $system;
        let (bus_interface, pins) = (cpu.bus.clone(), cpu.pins.clone());
        let operation = std::pin::pin!(cpu.$operation($($argument),*));
        $crate::cpu::drive(&bus_interface, &pins, operation, |pins| bus.update(pins))
    }};
}
#[cfg(test)]
use run;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::System;

    #[test]
    fn step_cpu() {
        let mut cpu = System::default();
        cpu.bus.memory.write_byte(cpu.registers[RegisterPairType::PC], 0x00); // NOP
        cpu.step();
        assert_eq!(4, cpu.bus.elapsed_cycles());
    }

    /// A scheduler can poll `execute` on every clock edge instead of using `step`.
    #[test]
    fn execute_edge_by_edge() {
        let mut cpu = Z80::default();
        let pins = cpu.pins.clone();
        pins.data.set(0x04); // INC B

        {
            let mut context = Context::from_waker(Waker::noop());
            let mut instruction = pin!(cpu.execute());
            let mut is_complete = || instruction.as_mut().poll(&mut context).is_ready();

            // The first call precedes the first clock edge.
            assert!(!is_complete());
            for edge in 1..8 {
                assert!(!is_complete());
                assert_eq!(edge <= 4, pins.m1.get());
            }
            assert!(is_complete());
        }
        assert_eq!(1, cpu.registers[SingleRegisterType::B]);
    }

    #[test]
    fn run_instruction() {
        let opcode = [0x04]; // INC B

        let mut cpu = System::default();
        for i in 0..opcode.len() {
            cpu.bus
                .memory
                .write_byte(cpu.registers[RegisterPairType::PC].wrapping_add(i as u16), opcode[i]);
        }

        cpu.step();

        assert_eq!(opcode.len(), cpu.registers[RegisterPairType::PC] as usize);
    }

    #[test]
    fn run_infinite_loop() {
        let opcode = [0x18, 0xFE]; // JR -2

        let mut cpu = System::default();
        cpu.registers[RegisterPairType::PC] = 0;

        for i in 0..opcode.len() {
            cpu.bus
                .memory
                .write_byte(cpu.registers[RegisterPairType::PC].wrapping_add(i as u16), opcode[i]);
        }

        cpu.step();

        assert_eq!(0, cpu.registers[RegisterPairType::PC]);
    }

    #[test]
    fn run_prefix_chain() {
        let mut cpu = System::default();
        cpu.bus.memory[..0x8000].fill(0xDD);
        cpu.bus.memory[0x7FFF..0x8003].copy_from_slice(&[0xFD, 0x21, 0x34, 0x12]); // LD IY, 0x1234

        cpu.step();

        // Every prefix is fetched with a 4-cycle M1 cycle, but only the last one has an effect.
        assert_eq!(0x8003, cpu.registers[RegisterPairType::PC]);
        assert_eq!(0x1234, cpu.registers[RegisterPairType::IY]);
        assert_eq!(0x0000, cpu.registers[RegisterPairType::IX]);
        assert_eq!(0x8000 * 4 + 10, cpu.bus.elapsed_cycles());
    }

    #[test]
    fn run_longest_instruction() {
        let mut cpu = System::default();
        cpu.bus.memory[..5].copy_from_slice(&[0xDD, 0xED, 0x4B, 0x34, 0x12]); // LD BC, (0x1234)
        cpu.bus.memory[0x1234..0x1236].copy_from_slice(&[0x78, 0x56]);

        cpu.step();

        assert_eq!(0x0005, cpu.registers[RegisterPairType::PC]);
        assert_eq!(0x5678, cpu.registers[RegisterPairType::BC]);
        assert_eq!(24, cpu.bus.elapsed_cycles());
    }

    #[test]
    fn run_halted() {
        let opcode = [0x76]; // HALT

        let mut cpu = System::default();
        cpu.registers[RegisterPairType::PC] = 0;

        for i in 0..opcode.len() {
            cpu.bus
                .memory
                .write_byte(cpu.registers[RegisterPairType::PC].wrapping_add(i as u16), opcode[i]);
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

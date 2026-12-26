//! Implements the bus cycles of a Z80 CPU.
//!
//! The waveforms are based on the Zilog Z80 CPU User Manual (UM008011-0816) and the NEC µPD780 datasheet,
//! which agree with each other. In the comments below, `T1 ↑` and `T1 ↓` refer to the rising and falling
//! edges of the first clock cycle (T state) of a machine cycle.
//!
//! # Timing model
//!
//! Instructions are asynchronous functions that request machine cycles, and are suspended until these are complete.
//! In the meantime, the [`BusInterface`] goes through the machine cycle one clock edge at a time. This separation
//! matters for performance, as resuming a function is much slower than advancing the bus interface.
//!
//! On every edge, the bus interface first samples the inputs of the CPU, then updates its outputs. Therefore, it only
//! reacts to the state in which other devices left the bus before the edge, which models the propagation delay of
//! real signals.
//!
//! Instructions are resumed on the falling edge of the last clock cycle of a machine cycle, which allows them to
//! extend the current machine cycle as needed.

use super::*;
use std::{
    cell::Cell,
    future::{poll_fn, Future},
    mem,
    pin::Pin,
    task::Poll,
};

/// Suspends a function until it is polled again.
pub(super) fn suspend() -> impl Future<Output = ()> {
    let mut is_resumed = false;
    poll_fn(
        move |_| {
            if mem::replace(&mut is_resumed, true) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        },
    )
}

/// The types of machine cycles.
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum MachineCycle {
    /// Does not use the bus.
    #[default]
    Internal,
    /// Extends the previous machine cycle, instead of beginning a new one.
    Extension,
    OpcodeFetch,
    InterruptAcknowledge,
    MemoryRead,
    MemoryWrite,
    IoRead,
    IoWrite,
}

/// The progress of a reset.
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum ResetState {
    #[default]
    Inactive,
    /// The RESET line was activated, and takes effect after the given number of clock edges.
    Pending(u8),
    /// The CPU is being reset, until it notices that the RESET line was released.
    Active { is_released: bool },
    /// The CPU has noticed that the RESET line was released, and goes through one last clock cycle.
    Ending,
    /// The RESET line was active again at the beginning of the last clock cycle, which is still part of the reset.
    Restarting,
}

/// What an instruction receives at the end of a machine cycle.
#[cfg(feature = "state")]
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct Received {
    data: u8,
    int: bool,
    nmi: bool,
}

/// The value of [`BusInterface::edge`] between the rising and falling edges of a clock cycle during which the bus is
/// released.
const BUS_RELEASED: u8 = u8::MAX;

/// Runs machine cycles on behalf of instructions.
///
/// It is shared between the current operation of the CPU, which requests machine cycles, and the function that drives
/// the CPU, which advances them and resumes the operation when [`BusInterface::clock_edge`] tells it to.
#[derive(Clone, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct BusInterface {
    cycle: Cell<MachineCycle>,
    /// Whether the machine cycle is in progress.
    is_busy: Cell<bool>,
    /// The next clock edge of the machine cycle, starting from 0 for T1 ↑. Automatic WAIT states are counted, but not
    /// those that devices request.
    edge: Cell<u8>,
    /// The clock edge that completes the machine cycle, which is the falling edge of its last clock cycle.
    last_edge: Cell<u8>,
    /// Whether the next clock cycle is a WAIT state that a device requested.
    is_waiting: Cell<bool>,
    address: Cell<u16>,
    /// The address output during the second half of an M1 cycle to refresh memory.
    refresh_address: Cell<u16>,
    /// The value to write, or the last one read.
    data: Cell<u8>,

    /// The state of the BUSRQ and INT lines and of the NMI edge detection on the rising edge of the last clock cycle.
    busrq: Cell<bool>,
    int: Cell<bool>,
    nmi: Cell<bool>,
    /// Set when a non-maskable interrupt response is complete, until the next machine cycle.
    pub nmi_serviced: Cell<bool>,

    reset_state: Cell<ResetState>,
}

impl BusInterface {
    /// Discards the current machine cycle and any outstanding requests.
    pub fn reset(&self) {
        self.is_waiting.set(false);
        self.is_busy.set(false);
        self.busrq.set(false);
        self.int.set(false);
        self.nmi.set(false);
        self.nmi_serviced.set(false);
    }

    /// Ends a reset that is in progress.
    pub fn cancel_reset(&self) {
        self.reset_state.set(ResetState::Inactive);
    }

    /// Returns whether the CPU is being reset.
    pub fn is_resetting(&self) -> bool {
        !matches!(self.reset_state.get(), ResetState::Inactive | ResetState::Pending(_))
    }

    /// Requests a machine cycle of the given type and duration in clock cycles, excluding the WAIT states that devices
    /// request. It begins on the next clock edge, which must be a rising edge.
    fn begin(&self, cycle: MachineCycle, clock_cycles: u8) {
        self.cycle.set(cycle);
        self.is_busy.set(true);
        self.edge.set(0);
        self.last_edge.set(clock_cycles * 2 - 1);
    }

    /// Requests the rest of a machine cycle of the given duration, of which only the first clock cycles were requested.
    fn proceed(&self, clock_cycles: u8) {
        self.is_busy.set(true);
        self.last_edge.set(clock_cycles * 2 - 1);
    }

    /// Advances the CPU past the next clock edge. Returns whether the current operation must be resumed, which is when
    /// its machine cycle is complete, or when it has to be aborted.
    #[inline]
    pub fn clock_edge(&self, pins: &PinSet) -> bool {
        let is_rising_edge = self.edge.get() % 2 == 0;
        let is_resetting =
            self.reset_state.get() != ResetState::Inactive || is_rising_edge && pins.reset.get();
        if is_resetting && self.advance_reset(pins, is_rising_edge) {
            return true;
        }

        self.advance_machine_cycle(pins);
        !self.is_busy.get()
    }

    /// Advances a reset past the next clock edge, and returns whether the current operation is aborted.
    ///
    /// The RESET line is sampled on every rising edge, and the operation is aborted on the falling edge of the
    /// following clock cycle. If the line is first found to be active during T2 of an M1 cycle, this happens a clock
    /// cycle later (US patent 4,486,827, fig. 11), which leaves enough time to refresh memory.
    ///
    /// The rest is not documented. It comes from simulations of the Visual 6502 project's netlist and of the model of
    /// Nuked-MD-FPGA, which were both made from photographs of the die, and agree with each other. However, they are
    /// not fully independent, as the second one credits the simulator of the first. They imply that a memory write
    /// cycle only takes place if it has reached T2 when the line is sampled, and that the CPU can be reset while in a
    /// WAIT state.
    #[cold]
    fn advance_reset(&self, pins: &PinSet, is_rising_edge: bool) -> bool {
        use MachineCycle::*;

        // The NMI edge detection is held in reset until the rising edge of the last clock cycle of the reset, as in
        // simulations of the Visual 6502 project's netlist. Zilog also states that an NMI activated during a reset is
        // not detected (Z80 Family Data Book, January 1989, p. 412). Its older texts say that it is serviced after the
        // first instruction (The Z80 Family Program Interrupt Structure, May 1978, p. 4, and p. 304 of the same book).
        if is_rising_edge && self.is_resetting() {
            pins.nmi.reset();
        }

        let (cycle, edge) = (self.cycle.get(), self.edge.get());
        let next_state = match self.reset_state.get() {
            // The RESET line has just been activated.
            ResetState::Inactive => {
                let is_m1_cycle = matches!(cycle, OpcodeFetch | InterruptAcknowledge);
                let is_postponed = is_m1_cycle && edge == 2 && !self.is_waiting.get();
                ResetState::Pending(if is_postponed { 5 } else { 3 })
            }
            ResetState::Pending(1) => {
                for output in [&pins.mreq, &pins.iorq, &pins.rd, &pins.wr, &pins.halt, &pins.busack]
                {
                    output.set(false);
                }
                // The outputs that the machine cycle activates on this edge remain active for a clock cycle. In T1,
                // these are always those of a memory read, as the type of the machine cycle was lost before it began.
                match (cycle, edge) {
                    (Extension, _) => {}
                    (_, 1) => {
                        pins.mreq.set(true);
                        pins.rd.set(true);
                    }
                    (OpcodeFetch, 5) | (InterruptAcknowledge, 9) => pins.mreq.set(true),
                    _ => {}
                }
                self.reset_state.set(ResetState::Active { is_released: false });
                return true;
            }
            ResetState::Pending(edges) => {
                pins.halt.set(false);
                // The type of the machine cycle is lost on the falling edge after the line is sampled. If this is that
                // of T1, an internal cycle activates MREQ like a memory access, and an I/O cycle does not go any
                // further.
                if edges == 3 && edge == 1 {
                    match cycle {
                        Internal => pins.mreq.set(true),
                        IoRead | IoWrite => self.cycle.set(Internal),
                        _ => {}
                    }
                }
                ResetState::Pending(edges - 1)
            }
            ResetState::Active { .. } if is_rising_edge => {
                pins.m1.set(false);
                pins.rfsh.set(false);
                ResetState::Active { is_released: !pins.reset.get() }
            }
            ResetState::Ending if is_rising_edge && pins.reset.get() => ResetState::Restarting,
            state => {
                pins.mreq.set(false);
                pins.rd.set(false);
                state
            }
        };
        self.reset_state.set(next_state);

        false
    }

    /// Advances the machine cycle past the next clock edge.
    #[inline]
    fn advance_machine_cycle(&self, pins: &PinSet) {
        use MachineCycle::*;

        let edge = self.edge.get();
        if edge == BUS_RELEASED {
            pins.busack.set(self.busrq.get());
            self.edge.set(0);
            return;
        }
        if edge == 0 && !self.begin_clock_cycle(pins) {
            return;
        }

        let mut next_edge = edge + 1;
        match (self.cycle.get(), edge) {
            (Internal | Extension, _) => {}

            // T1 ↑
            (OpcodeFetch | InterruptAcknowledge, 0) => {
                pins.address.set(self.address.get());
                pins.m1.set(true);
            }
            (MemoryRead | MemoryWrite | IoRead | IoWrite, 0) => {
                pins.address.set(self.address.get());
            }
            // T1 ↓
            (OpcodeFetch | MemoryRead, 1) => {
                pins.mreq.set(true);
                pins.rd.set(true);
            }
            (MemoryWrite, 1) => {
                pins.mreq.set(true);
                pins.data.set(self.data.get());
            }
            (IoWrite, 1) => pins.data.set(self.data.get()),
            // T2 ↑
            (IoRead, 2) => {
                pins.iorq.set(true);
                pins.rd.set(true);
            }
            (IoWrite, 2) => {
                pins.iorq.set(true);
                pins.wr.set(true);
            }
            // T2 ↓
            (OpcodeFetch | MemoryRead, 3) => next_edge = self.after_wait(pins, edge),
            (MemoryWrite, 3) => {
                pins.wr.set(true);
                next_edge = self.after_wait(pins, edge);
            }

            // A WAIT state is automatically inserted in I/O cycles, at the end of which the WAIT line is first sampled.
            // Tw ↓
            (IoRead | IoWrite, 5) => next_edge = self.after_wait(pins, edge),

            // Two WAIT states are automatically inserted in interrupt acknowledge cycles to leave enough time for
            // devices to resolve their priority. IORQ signals that the interrupting device can use the data bus.
            // Tw1 ↓
            (InterruptAcknowledge, 5) => pins.iorq.set(true),
            // Tw2 ↓
            (InterruptAcknowledge, 7) => next_edge = self.after_wait(pins, edge),

            // T3 ↑ of M1 cycles, during the rest of which memory is refreshed
            (OpcodeFetch, 4) | (InterruptAcknowledge, 8) => {
                self.data.set(pins.data.get());
                pins.mreq.set(false);
                pins.iorq.set(false);
                pins.rd.set(false);
                pins.m1.set(false);
                pins.address.set(self.refresh_address.get());
                pins.rfsh.set(true); // Released on the rising edge that follows T4
            }
            // T3 ↓
            (OpcodeFetch, 5) | (InterruptAcknowledge, 9) => pins.mreq.set(true),
            // T4 ↓
            (OpcodeFetch, 7) | (InterruptAcknowledge, 11) => pins.mreq.set(false),

            // T3 ↓ of other cycles
            (MemoryRead, 5) | (IoRead, 7) => {
                self.data.set(pins.data.get());
                pins.mreq.set(false);
                pins.iorq.set(false);
                pins.rd.set(false);
            }
            (MemoryWrite, 5) | (IoWrite, 7) => {
                pins.mreq.set(false);
                pins.iorq.set(false);
                pins.wr.set(false);
            }
            _ => {}
        }

        // The BUSRQ line is sampled on the rising edge of the last clock cycle of every machine cycle, and interrupt
        // requests on that of every instruction. Since instructions can extend machine cycles, the last clock cycle
        // is not known in advance. Instead, sample the lines at the end of every request: the last sampled values
        // are the relevant ones.
        if next_edge == self.last_edge.get() {
            self.busrq.set(pins.busrq.get());
            self.int.set(pins.int.get());
            self.nmi.set(pins.nmi.triggered());
        }

        self.edge.set(next_edge);
        self.is_busy.set(next_edge <= self.last_edge.get());
    }

    /// Handles the rising edge at the beginning of a machine cycle or extension.
    /// Returns whether it can proceed, as opposed to the bus being released.
    ///
    /// The BUSRQ line is sampled on every rising edge while the bus is released. When it is found to be inactive, the
    /// BUSACK line is released on the following falling edge, and the machine cycle begins on the rising edge after
    /// that.
    ///
    /// Interrupts sampled at the end of an instruction are serviced once the bus is available again, even if they are
    /// withdrawn, while those requested in the meantime wait until the end of the next instruction. Zilog documents
    /// that the CPU stores a request in a flip-flop at the end of an instruction, services the bus request first, then
    /// checks the flip-flop (The Z80 Family Program Interrupt Structure, May 1978, p. 2 and fig. 1).
    fn begin_clock_cycle(&self, pins: &PinSet) -> bool {
        // Memory refresh does not last any longer if an M1 cycle is extended. This is not documented, but apparent in
        // traces of a Zilog Z80, such as that of INC HL: https://baltazarstudios.com/webshare/xx.html
        pins.rfsh.set(false);

        if self.cycle.get() == MachineCycle::Extension {
            return true;
        }

        // The NMI edge detection is held in reset throughout the response, up to this edge.
        // Any further requests made in the meantime are lost, even if the line is still active.
        if self.nmi_serviced.take() {
            pins.nmi.reset();
        }

        let is_released = self.busrq.get();
        if is_released {
            pins.busack.set(true);
            self.busrq.set(pins.busrq.get());
            self.edge.set(BUS_RELEASED);
        }
        !is_released
    }

    /// Returns the edge that follows the falling edge on which the WAIT line is sampled.
    /// WAIT states repeat the clock cycle that precedes them, during which outputs do not change any further.
    fn after_wait(&self, pins: &PinSet, edge: u8) -> u8 {
        self.is_waiting.set(pins.wait.get());
        if self.is_waiting.get() {
            if edge == self.last_edge.get() {
                // Only the clock cycles before the WAIT state were requested, so the operation is resumed first.
                self.last_edge.set(edge - 2);
            }
            edge - 1
        } else {
            edge + 1
        }
    }
}

#[cfg(feature = "state")]
impl BusInterface {
    /// Returns what the current instruction receives from the machine cycle that is over.
    pub fn received(&self) -> Received {
        Received { data: self.data.get(), int: self.int.get(), nmi: self.nmi.get() }
    }

    /// Completes the current machine cycle at once, with the given outcome.
    pub fn receive(&self, received: Received) {
        self.data.set(received.data);
        self.int.set(received.int);
        self.nmi.set(received.nmi);
        self.is_busy.set(false);
    }

    /// Takes the state of another bus interface.
    pub fn copy_from(&self, other: &Self) {
        let Self {
            cycle,
            is_busy,
            edge,
            last_edge,
            is_waiting,
            address,
            refresh_address,
            data,
            busrq,
            int,
            nmi,
            nmi_serviced,
            reset_state,
        } = other;
        self.cycle.set(cycle.get());
        self.is_busy.set(is_busy.get());
        self.edge.set(edge.get());
        self.last_edge.set(last_edge.get());
        self.is_waiting.set(is_waiting.get());
        self.address.set(address.get());
        self.refresh_address.set(refresh_address.get());
        self.data.set(data.get());
        self.busrq.set(busrq.get());
        self.int.set(int.get());
        self.nmi.set(nmi.get());
        self.nmi_serviced.set(nmi_serviced.get());
        self.reset_state.set(reset_state.get());
    }
}

impl Core {
    /// Runs an instruction until it completes, or is aborted by a reset. Returns whether it was completed.
    pub(super) async fn run_until_reset(
        bus: &BusInterface,
        mut instruction: Pin<&mut impl Future<Output = ()>>,
    ) -> bool {
        poll_fn(|context| match bus.reset_state.get() {
            // The registers that the instruction would write on this clock edge are left unchanged.
            ResetState::Active { .. } => Poll::Ready(false),
            _ if bus.is_busy.get() => Poll::Pending,
            _ => instruction.as_mut().poll(context).map(|()| true),
        })
        .await
    }

    /// Goes through a clock cycle of a reset.
    ///
    /// The first instruction is fetched two clock cycles after the RESET line is found to be inactive, as documented in
    /// the Z80 CPU Product Specification, and [measured on a Zilog
    /// Z80](https://baltazarstudios.com/arduino-zilog-z80/). Requests on other lines are ignored up to the rising edge
    /// of the second one.
    pub(super) async fn run_reset_cycle(&mut self) {
        self.extend_machine_cycle(1).await;

        let next_state = match self.bus.reset_state.get() {
            ResetState::Active { is_released: true } => ResetState::Ending,
            ResetState::Ending => ResetState::Inactive,
            // The line was sampled on the previous edge, so two of the three edges are left.
            ResetState::Restarting => ResetState::Pending(2),
            state => state,
        };
        self.bus.reset_state.set(next_state);
        self.bus.reset();
    }

    /// Requests a machine cycle, and waits until it is complete. Returns the last value read from the data bus.
    async fn run_machine_cycle(&mut self, cycle: MachineCycle, clock_cycles: u8) -> u8 {
        self.bus.begin(cycle, clock_cycles);
        suspend().await;
        self.receive_inputs()
    }

    /// Takes the interrupt requests that were sampled at the end of the machine cycle, and returns the last value read
    /// from the data bus.
    fn receive_inputs(&mut self) -> u8 {
        self.int = self.iff1 && self.bus.int.get();
        self.nmi = self.bus.nmi.get();

        self.bus.data.get()
    }

    /// Extends the current machine cycle by the given number of clock cycles.
    pub(super) async fn extend_machine_cycle(&mut self, clock_cycles: u8) {
        self.run_machine_cycle(MachineCycle::Extension, clock_cycles).await;
    }

    /// Runs an internal machine cycle with the given number of clock cycles, during which the bus is not used.
    pub(super) async fn internal_cycle(&mut self, clock_cycles: u8) {
        self.run_machine_cycle(MachineCycle::Internal, clock_cycles).await;
    }

    /// Loads the effective address of an indexed instruction, or the target address of a relative jump, into WZ, in a
    /// machine cycle of 5 clock cycles. The cycle also reads the byte at `read_address`, if there is one, and returns
    /// it.
    pub(super) async fn load_effective_address(
        &mut self,
        effective_address: u16,
        read_address: Option<u16>,
    ) -> u8 {
        let cycle = match read_address {
            Some(address) => {
                self.bus.address.set(address);
                MachineCycle::MemoryRead
            }
            None => MachineCycle::Internal,
        };
        let [w, z] = effective_address.to_be_bytes();

        // In a simulation of the Visual 6502 project's netlist, Z is written at the end of the second clock cycle,
        // before any WAIT state, and W at the end of the last one.
        self.run_machine_cycle(cycle, 2).await;
        self.registers[SingleRegisterType::Z] = z;
        self.bus.proceed(5);
        suspend().await;
        let byte = self.receive_inputs();
        self.registers[SingleRegisterType::W] = w;

        byte
    }

    /// Runs an M1 cycle, which reads an opcode from memory, or a byte from the interrupting device during an interrupt
    /// response. It also refreshes memory while the opcode is being decoded.
    pub(super) async fn m1_cycle(&mut self) -> u8 {
        let (cycle, clock_cycles) = if self.int_ack {
            (MachineCycle::InterruptAcknowledge, 6)
        } else {
            (MachineCycle::OpcodeFetch, 4)
        };
        self.bus.address.set(self.registers[RegisterPairType::PC]);
        self.bus.refresh_address.set(self.registers[RegisterPairType::IR]);
        let opcode = self.run_machine_cycle(cycle, clock_cycles).await;

        // Only the lower 7 bits are incremented.
        let r = &mut self.registers[SingleRegisterType::R];
        *r = *r & 0x80 | r.wrapping_add(1) & 0x7F;

        opcode
    }

    /// Runs a memory read cycle.
    pub(super) async fn memory_read_cycle(&mut self, address: u16) -> u8 {
        self.bus.address.set(address);
        self.run_machine_cycle(MachineCycle::MemoryRead, 3).await
    }

    /// Runs a memory write cycle.
    pub(super) async fn memory_write_cycle(&mut self, address: u16, value: u8) {
        self.bus.address.set(address);
        self.bus.data.set(value);
        self.run_machine_cycle(MachineCycle::MemoryWrite, 3).await;
    }

    // While the CPU outputs an address, it computes the next or the previous one. In a simulation of the Visual 6502
    // project's netlist, it writes the result to a register pair at the end of the second clock cycle, before any WAIT
    // state. The functions below run a machine cycle in two parts, so that instructions can do the same in between.

    /// Runs the first two clock cycles of a memory read cycle.
    pub(super) async fn begin_memory_read_cycle(&mut self, address: u16) {
        self.bus.address.set(address);
        self.run_machine_cycle(MachineCycle::MemoryRead, 2).await;
    }

    /// Runs the first two clock cycles of a memory write cycle.
    pub(super) async fn begin_memory_write_cycle(&mut self, address: u16, value: u8) {
        self.bus.address.set(address);
        self.bus.data.set(value);
        self.run_machine_cycle(MachineCycle::MemoryWrite, 2).await;
    }

    /// Runs the rest of a memory read or write cycle. Returns the last value read from the data bus.
    pub(super) async fn finish_memory_cycle(&mut self) -> u8 {
        self.bus.proceed(3);
        suspend().await;
        self.receive_inputs()
    }

    /// Runs the first two clock cycles of an I/O read cycle.
    pub(super) async fn begin_io_read_cycle(&mut self, address: u16) {
        self.bus.address.set(address);
        self.run_machine_cycle(MachineCycle::IoRead, 2).await;
    }

    /// Runs the first two clock cycles of an I/O write cycle.
    pub(super) async fn begin_io_write_cycle(&mut self, address: u16, value: u8) {
        self.bus.address.set(address);
        self.bus.data.set(value);
        self.run_machine_cycle(MachineCycle::IoWrite, 2).await;
    }

    /// Runs the rest of an I/O read or write cycle, which includes an automatic WAIT state. Returns the last value read
    /// from the data bus.
    pub(super) async fn finish_io_cycle(&mut self) -> u8 {
        self.bus.proceed(4);
        suspend().await;
        self.receive_inputs()
    }
}

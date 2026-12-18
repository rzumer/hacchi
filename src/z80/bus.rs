//! Implements the bus cycles of a Z80 CPU.
//!
//! The waveforms are based on the Zilog Z80 CPU User Manual (UM008011-0816) and the NEC µPD780 datasheet,
//! which agree with each other. In the comments below, `T1 ↑` and `T1 ↓` refer to the rising and falling
//! edges of the first clock cycle (T state) of a machine cycle.
//!
//! # Timing model
//!
//! On every edge, the CPU first samples its inputs, then updates its outputs. Therefore, it only reacts to the state
//! in which other devices left the bus before the edge, which models the propagation delay of real signals.
//!
//! In between machine cycles, the CPU is suspended on the falling edge of the last clock cycle, which allows
//! instructions to extend the current machine cycle as needed.

use super::*;
use std::{
    future::{poll_fn, Future},
    mem,
    task::Poll,
};

/// Suspends the CPU until the next clock edge.
fn next_edge() -> impl Future<Output = ()> {
    let mut reached = false;
    poll_fn(move |_| if mem::replace(&mut reached, true) { Poll::Ready(()) } else { Poll::Pending })
}

/// Runs an operation of the CPU, starting before a rising edge, until it completes or is aborted by a reset.
/// Returns whether the operation was completed.
///
/// The RESET line is sampled on every rising edge, and the operation is aborted on the falling edge of the following
/// clock cycle. This is based on a simulation of the Visual 6502 project's Z80 netlist, as it is not documented. It implies
/// that a memory write cycle only takes place if it has reached T2 when the line is sampled, and that the CPU can
/// be reset while in a WAIT state.
pub(super) async fn run_until_reset(pins: &PinSet, operation: impl Future<Output = ()>) -> bool {
    let mut operation = pin!(operation);
    let mut edge = 0; // The operation is first polled ahead of the first edge
    let mut reset_edge = None;

    poll_fn(|context| {
        let is_rising_edge = edge % 2 == 1;
        if is_rising_edge && pins.reset.get() {
            reset_edge.get_or_insert(edge);
        }

        let completed = operation.as_mut().poll(context).is_ready();
        let aborted = reset_edge.is_some_and(|reset_edge| edge == reset_edge + 3);
        edge += 1;

        if completed || aborted {
            Poll::Ready(completed && !aborted)
        } else {
            Poll::Pending
        }
    })
    .await
}

impl Z80 {
    /// Waits for the rising edge of the next clock cycle within a machine cycle.
    ///
    /// The BUSRQ line is sampled on the rising edge of the last clock cycle of every machine cycle, and interrupt
    /// requests on that of every instruction. Since instructions can extend machine cycles, the last clock cycle is
    /// not known in advance. Instead, sample the lines every time: the last sampled values are the relevant ones.
    async fn rising_edge(&mut self) {
        next_edge().await;
        self.busrq = self.pins.busrq.get();
        self.int = self.iff1 && self.pins.int.get();
        self.nmi = self.pins.nmi.triggered();
    }

    /// Waits for the falling edge of the current clock cycle.
    async fn falling_edge(&mut self) {
        next_edge().await;
    }

    /// Begins a new machine cycle, after releasing the bus if it was requested.
    async fn begin_machine_cycle(&mut self) {
        let is_bus_requested = self.busrq;
        self.rising_edge().await; // T1 ↑
        self.pins.rfsh.set(false);

        // The NMI edge detection is held in reset throughout the response, up to this edge.
        // Any further requests made in the meantime are lost, even if the line is still active.
        if mem::take(&mut self.nmi_serviced) {
            self.pins.nmi.reset();
        }

        if is_bus_requested {
            self.release_bus().await;
        }
    }

    /// Releases the bus for as long as the BUSRQ line is active, starting on a rising edge.
    ///
    /// The line is sampled on every rising edge. When it is found to be inactive, the BUSACK line is released on the
    /// following falling edge, and the next machine cycle begins on the rising edge after that.
    ///
    /// Interrupts sampled at the end of an instruction are serviced once the bus is available again, while those
    /// requested in the meantime wait until the end of the next instruction. Zilog documents that maskable interrupts
    /// are not accepted while BUSRQ is active, which is ambiguous as to whether they are merely delayed, or ignored
    /// until the end of the next instruction. The former is the case in a simulation of the Visual 6502 project's
    /// netlist, as in MAME and T80, although these sample the INT line again once the bus is returned.
    async fn release_bus(&mut self) {
        self.pins.busack.set(true);

        while self.busrq {
            self.falling_edge().await; // Tx ↓
            self.rising_edge().await; // Tx ↑
        }
        self.falling_edge().await; // Tx ↓
        self.pins.busack.set(false);
        self.rising_edge().await; // T1 ↑
    }

    /// Waits for the RESET line to be released, starting on a falling edge.
    ///
    /// The first instruction is fetched two clock cycles after the line is found to be inactive, as documented in
    /// the Z80 CPU Product Specification. Requests on other lines are ignored in the meantime.
    pub(super) async fn leave_reset(&mut self) {
        loop {
            next_edge().await; // Tx ↑
            let reset = self.pins.reset.get();
            next_edge().await; // Tx ↓

            if !reset {
                break;
            }
        }

        next_edge().await; // Tx ↑
        next_edge().await; // Tx ↓
        self.pins.nmi.reset();
    }

    /// Inserts WAIT states for as long as the WAIT line is active, starting on a falling edge.
    async fn insert_wait_states(&mut self) {
        while self.pins.wait.get() {
            self.rising_edge().await; // Tw ↑
            self.falling_edge().await; // Tw ↓
        }
    }

    /// Extends the current machine cycle by the given number of clock cycles.
    pub(crate) async fn extend_machine_cycle(&mut self, clock_cycles: usize) {
        for _ in 0..clock_cycles {
            self.rising_edge().await;
            self.pins.rfsh.set(false); // Memory refresh is not extended, see `refresh_memory`
            self.falling_edge().await;
        }
    }

    /// Runs an internal machine cycle with the given number of clock cycles, during which the bus is not used.
    pub(crate) async fn internal_cycle(&mut self, clock_cycles: usize) {
        self.begin_machine_cycle().await; // T1 ↑
        self.falling_edge().await; // T1 ↓
        self.extend_machine_cycle(clock_cycles - 1).await;
    }

    /// Runs an opcode fetch (M1) cycle at the given address.
    pub(crate) async fn opcode_fetch_cycle(&mut self, address: u16) -> u8 {
        self.begin_machine_cycle().await; // T1 ↑
        self.pins.address.set(address);
        self.pins.m1.set(true);
        self.falling_edge().await; // T1 ↓
        self.pins.mreq.set(true);
        self.pins.rd.set(true);
        self.rising_edge().await; // T2 ↑
        self.falling_edge().await; // T2 ↓
        self.insert_wait_states().await;
        self.rising_edge().await; // T3 ↑
        let opcode = self.pins.data.get();
        self.pins.mreq.set(false);
        self.pins.rd.set(false);
        self.refresh_memory().await;

        opcode
    }

    /// Runs an interrupt acknowledge cycle, which is an M1 cycle that reads a byte from the interrupting device.
    pub(crate) async fn interrupt_acknowledge_cycle(&mut self) -> u8 {
        self.begin_machine_cycle().await; // T1 ↑
        self.pins.address.set(self.registers[RegisterPairType::PC]);
        self.pins.m1.set(true);
        self.falling_edge().await; // T1 ↓
        self.rising_edge().await; // T2 ↑
        self.falling_edge().await; // T2 ↓

        // Two WAIT states are automatically inserted to leave enough time for devices to resolve
        // their priority. IORQ signals that the interrupting device can use the data bus.
        self.rising_edge().await; // Tw1 ↑
        self.falling_edge().await; // Tw1 ↓
        self.pins.iorq.set(true);
        self.rising_edge().await; // Tw2 ↑
        self.falling_edge().await; // Tw2 ↓
        self.insert_wait_states().await;
        self.rising_edge().await; // T3 ↑
        let value = self.pins.data.get();
        self.pins.iorq.set(false);
        self.refresh_memory().await;

        value
    }

    /// Completes an M1 cycle by refreshing memory while the opcode is being decoded, starting on T3 ↑.
    async fn refresh_memory(&mut self) {
        self.pins.m1.set(false);
        self.pins.address.set(self.registers[RegisterPairType::IR]);
        self.pins.rfsh.set(true); // Released on the rising edge that follows T4

        // Only the lower 7 bits are incremented.
        let r = &mut self.registers[SingleRegisterType::R];
        *r = *r & 0x80 | r.wrapping_add(1) & 0x7F;

        self.falling_edge().await; // T3 ↓
        self.pins.mreq.set(true);
        self.rising_edge().await; // T4 ↑
        self.falling_edge().await; // T4 ↓
        self.pins.mreq.set(false);
    }

    /// Runs a memory read cycle.
    pub(crate) async fn memory_read_cycle(&mut self, address: u16) -> u8 {
        self.begin_machine_cycle().await; // T1 ↑
        self.pins.address.set(address);
        self.falling_edge().await; // T1 ↓
        self.pins.mreq.set(true);
        self.pins.rd.set(true);
        self.rising_edge().await; // T2 ↑
        self.falling_edge().await; // T2 ↓
        self.insert_wait_states().await;
        self.rising_edge().await; // T3 ↑
        self.falling_edge().await; // T3 ↓
        let value = self.pins.data.get();
        self.pins.mreq.set(false);
        self.pins.rd.set(false);

        value
    }

    /// Runs a memory write cycle.
    pub(crate) async fn memory_write_cycle(&mut self, address: u16, value: u8) {
        self.begin_machine_cycle().await; // T1 ↑
        self.pins.address.set(address);
        self.falling_edge().await; // T1 ↓
        self.pins.mreq.set(true);
        self.pins.data.set(value);
        self.rising_edge().await; // T2 ↑
        self.falling_edge().await; // T2 ↓
        self.pins.wr.set(true);
        self.insert_wait_states().await;
        self.rising_edge().await; // T3 ↑
        self.falling_edge().await; // T3 ↓
        self.pins.mreq.set(false);
        self.pins.wr.set(false);
    }

    /// Runs an I/O read cycle, which includes an automatic WAIT state.
    pub(crate) async fn io_read_cycle(&mut self, address: u16) -> u8 {
        self.begin_machine_cycle().await; // T1 ↑
        self.pins.address.set(address);
        self.falling_edge().await; // T1 ↓
        self.rising_edge().await; // T2 ↑
        self.pins.iorq.set(true);
        self.pins.rd.set(true);
        self.falling_edge().await; // T2 ↓
        self.rising_edge().await; // Tw ↑
        self.falling_edge().await; // Tw ↓
        self.insert_wait_states().await;
        self.rising_edge().await; // T3 ↑
        self.falling_edge().await; // T3 ↓
        let value = self.pins.data.get();
        self.pins.iorq.set(false);
        self.pins.rd.set(false);

        value
    }

    /// Runs an I/O write cycle, which includes an automatic WAIT state.
    pub(crate) async fn io_write_cycle(&mut self, address: u16, value: u8) {
        self.begin_machine_cycle().await; // T1 ↑
        self.pins.address.set(address);
        self.falling_edge().await; // T1 ↓
        self.pins.data.set(value);
        self.rising_edge().await; // T2 ↑
        self.pins.iorq.set(true);
        self.pins.wr.set(true);
        self.falling_edge().await; // T2 ↓
        self.rising_edge().await; // Tw ↑
        self.falling_edge().await; // Tw ↓
        self.insert_wait_states().await;
        self.rising_edge().await; // T3 ↑
        self.falling_edge().await; // T3 ↓
        self.pins.iorq.set(false);
        self.pins.wr.set(false);
    }
}

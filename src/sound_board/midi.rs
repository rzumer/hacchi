//! The MIDI interface of a PC-8801-10, with its USART, an 8251A at ports C2 and C3, and its timer, an 8253 at ports C4
//! to C7.
//!
//! No document describes it further than the use of `OUTM` and `PLAY #1` in the N80SR-BASIC Reference Manual (1985, pp.
//! 2-136 and 2-143). The rest comes from the programs that use it, none of which uses an interrupt of the USART:
//! - N80SR-BASIC (ROM 63D2) only sends. It sets the USART for 8 data bits, no parity, 1 stop bit and a clock factor of
//!   16.
//! - A recorder for the PC-8801mkII (高見敦, I/O, September 1988, p. 111) sends and receives with the same settings, and
//!   does not use the timer. The USART must therefore have another clock. It is taken to come from the resonator of the
//!   board, next to IC7 (<http://vuj.sakura.ne.jp/pc88/88_10.html>), and to give the 31,250 baud of MIDI exactly.
//! - A sequencer for the PC-8801 (1987) counts the time between two interrupts with counter 0 of the timer, in mode 0.
//!   It assumes a clock of 2 MHz, which is taken to be half the clock of the CPU, like that of the sound chips.
//!
//! This sequencer takes the interrupt at level 3, which is INT4 of the slots of the PC-8801. A jumper of the board
//! exchanges INT3 and INT4 for the PC-8001mkII (<http://vuj.sakura.ne.jp/pc88/88_10.html>), whose pins are the other
//! way around, so the level is taken to be the same there. On the PC-8001mkIISR, the interrupts must be disconnected
//! (Reference Manual, p. 2-137). A flip-flop is taken to hold the request until the CPU takes it, like that of the
//! YM2203, as the handler of the sequencer ends the interrupt before it writes a new count. One owner of the board has
//! the timer on INT3 instead, and the USART on INT4 (<http://mydocuments.g2.xrea.com/html/p8/soundinfo.html>), but
//! notes that this is not certain.
//!
//! The following is not known, and not emulated:
//! - Ports C8, C9 and CC, to which BASIC and the sequencer write when they set up the interface. The recorder does not.
//! - The interrupt of the USART, and the other two counters.
//! - The RHYTHM BOX connector, which synchronizes a rhythm machine. Pins 1 to 3 are wired, like those of the DIN sync
//!   connectors of Roland (start, ground and clock), but no program that uses them was found.
//! - The CTS and DSR inputs of the USART. The first one must be active for it to send, and the second one is taken to
//!   be inactive.

use crate::circuits::clock::CPU_EDGE;
use crate::clock::{period, Clock, Duration};
use crate::cpu::io::Outputs;
use crate::pit::I8253;
use crate::serial::{Connector, SerialInputs, SerialOutputs};
use crate::usart::{CharacterFormat, Variant, I8251};
use std::collections::VecDeque;

/// The time between two edges of the clock of the USART, which has 16 cycles per bit.
const USART_EDGE: Duration = period(2 * 16 * 31_250, 1);

/// The number of edges of the CPU clock between two edges of that of the timer.
const TIMER_EDGES: u64 = 2;

/// The format of the bytes on a MIDI cable, for the clock of the USART.
const FORMAT: CharacterFormat =
    CharacterFormat { data_bits: 8, parity: None, stop_clocks: 16, clock_factor: 16 };

/// A byte on a MIDI cable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct TimedByte {
    /// The number of cycles of the CPU clock between power-on and the byte.
    pub time: u64,
    pub data: u8,
}

/// The MIDI interface.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Midi {
    /// The number of edges of the CPU clock since power-on.
    edges: u64,
    usart: I8251,
    /// The clock of the USART, and its level.
    usart_clock: Clock<USART_EDGE>,
    is_usart_clock_high: bool,
    connector: Connector,
    /// What the interface has sent, and what it has yet to receive.
    sent: Vec<TimedByte>,
    pending: VecDeque<TimedByte>,
    timer: I8253,
    /// The number of edges of its clock that the timer has run, and the edge of the CPU clock on which its output
    /// changes next.
    timer_edges: u64,
    next_timer_change: u64,
    /// The value that a chip drives during the read cycle under way.
    data: Option<u8>,
}

impl Midi {
    pub(super) fn new() -> Self {
        let mut usart = I8251::new(Variant::I8251A);
        usart.set_cts(true);
        let mut timer = I8253::default();
        timer.set_gate(0, true);
        // The input of the USART is a mark while no cable is connected, as its optocoupler gets no current.
        let lines = SerialInputs { rxd: false, ..SerialInputs::default() };
        Self {
            edges: 0,
            usart,
            usart_clock: Clock::default(),
            is_usart_clock_high: false,
            connector: Connector { lines, link: None },
            sent: Vec::new(),
            pending: VecDeque::new(),
            timer,
            timer_edges: 0,
            next_timer_change: 0,
            data: None,
        }
    }

    /// Advances past an edge of the clock of the CPU.
    #[inline]
    pub(super) fn elapse(&mut self) {
        self.edges += 1;
        if self.usart_clock.advance(CPU_EDGE) != 0 {
            self.clock_usart();
        }
        if self.edges >= self.next_timer_change {
            self.run_timer();
        }
    }

    /// Follows the CPU after an edge of its clock, given its outputs, those after the previous edge, and whether the
    /// machine resets the board. Returns the byte that the interface drives on the data bus, if any.
    pub(super) fn follow_bus(
        &mut self,
        cpu: &Outputs,
        previous: &Outputs,
        is_reset: bool,
    ) -> Option<u8> {
        if is_reset {
            self.usart.reset();
        }

        if let Some((port, data)) = cpu.ended_io_write(previous) {
            match port {
                0xC2..=0xC3 => self.usart.write(port, data),
                0xC4..=0xC7 => {
                    self.run_timer();
                    self.timer.write(port, data);
                    self.run_timer();
                }
                _ => {}
            }
        }
        if !cpu.is_io_read() {
            return None;
        }
        if !previous.is_io_read() {
            self.data = match cpu.port() {
                port @ 0xC2..=0xC3 => Some(self.usart.read(port)),
                port @ 0xC4..=0xC7 => {
                    self.run_timer();
                    self.timer.read(port)
                }
                _ => None,
            };
        }
        self.data
    }

    /// Runs the USART and the cables for an edge of their clock.
    #[inline(never)]
    fn clock_usart(&mut self) {
        self.is_usart_clock_high = !self.is_usart_clock_high;
        if self.is_usart_clock_high {
            self.usart.txc_rising_edge();
            self.usart.rxc_rising_edge(!self.connector.inputs().rxd);
        } else {
            self.usart.txc_falling_edge();
            self.usart.rxc_falling_edge(false);
        }
        // A MIDI cable has no control lines, so the device at the other end never waits.
        let outputs = SerialOutputs { txd: !self.usart.txd(), rts: true, dtr: true };
        self.connector.clock_edge(self.is_usart_clock_high, outputs, Some(FORMAT));
        if let Some(link) = &mut self.connector.link {
            let time = self.edges / 2;
            self.sent.extend(link.take_received().into_iter().map(|data| TimedByte { time, data }));
            while self.pending.front().is_some_and(|byte| byte.time <= time) {
                link.send(&[self.pending.pop_front().unwrap().data]);
            }
        }
    }

    /// Returns the output of the first counter of the timer, which requests an interrupt when it rises.
    pub(super) fn timer_output(&self) -> bool {
        self.timer.output(0)
    }

    /// Brings the first counter of the timer up to date, and finds out when its output changes next.
    #[inline(never)]
    fn run_timer(&mut self) {
        /// The highest number of edges to look ahead, which is more than the longest count takes.
        const LIMIT: u64 = 1 << 18;
        let end = self.edges / TIMER_EDGES;
        while self.timer_edges < end {
            self.timer_edges += self.timer.run(0, end - self.timer_edges);
        }
        self.next_timer_change = (end + self.timer.clone().run(0, LIMIT)) * TIMER_EDGES;
    }

    /// Connects MIDI cables to the interface, or disconnects them.
    pub fn set_connected(&mut self, is_connected: bool) {
        if is_connected != self.connector.link.is_some() {
            self.connector.link = is_connected.then(Default::default);
            self.pending.clear();
        }
    }

    /// Removes and returns the bytes that were sent through the output since the last call, while a cable was
    /// connected.
    pub fn take_sent(&mut self) -> Vec<TimedByte> {
        std::mem::take(&mut self.sent)
    }

    /// Sends bytes to the input, one after the other, if a cable is connected. The first one starts once the CPU has
    /// gone through the given number of clock cycles since power-on, or at once if it already has.
    pub fn send(&mut self, time: u64, bytes: &[u8]) {
        if self.connector.link.is_some() {
            self.pending.extend(bytes.iter().map(|&data| TimedByte { time, data }));
        }
    }
}

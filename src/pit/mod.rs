//! An emulator of the Intel 8253 programmable interval timer.
//!
//! It follows the data sheet of Intel (8253/8253-5, Peripheral Design Handbook, 1981, pp. 1-307 to 1-316), whose timing
//! diagrams show the edge of the clock on which each output changes (p. 1-312). The chip has 3 independent counters of
//! 16 bits, each with a clock input, a gate input and an output. The level of the gate is taken on a rising edge of the
//! clock, and the count changes on a falling edge.
//!
//! The data sheet leaves out some cases, and contradicts itself on one. They are settled as follows, from the data
//! sheets of NEC (µPD8253-5, 1981 Microcomputer Catalog, pp. 601 to 608) and Oki (MSM82C53-2, a CMOS version, 1990
//! Microprocessor Data Book, pp. 304 to 314), and from Daniel Balsom's tests of a real chip
//! (<https://github.com/dbalsom/arduino_8253>):
//! - The mode, the count and the output of a counter are undefined until software sets its mode. The counter is taken
//!   to ignore the counts that software writes until then, and its output to be low.
//! - A low gate suspends the count of mode 4, which goes on from the same value once the gate rises. This follows the
//!   table of the gate (p. 1-311) and Balsom's tests. The diagram of Intel (p. 1-312) has the counter loaded again, and
//!   so does the text of NEC (p. 607) and Oki (p. 312), unlike their diagrams.
//! - A new count that is written during a half period of a square wave applies from the next one (NEC, p. 607).
//! - A count of 1 makes a square wave of 10001h cycles, as Oki says (p. 311): the first cycle of a half period takes 1
//!   or 3 from it, as from any odd count, and the counter goes past 0. The older versions are assumed to do the same,
//!   although MAME has 10000h cycles after an experiment on a chip that it does not name. Oki also says that the rate
//!   generator cannot count 1. Its output stays high here, whereas MAME counts 2 according to the same experiment.
//! - The first of the two bytes of a count has no effect until the second one is written, except in the modes that
//!   software triggers. It stops the counter in mode 0 (p. 1-310), and in mode 4 according to NEC, which says that
//!   counting is inhibited while new data is loaded (p. 607). It has no effect in mode 4 of the later 8254 (p. 1-327).
//! - In modes 1 and 5, the counter stays at 0 until the gate rises. On Balsom's chip, it counts down from a small
//!   undefined value once a count is written, which can end in a strobe in mode 5.
//! - The digits of a decimal count that are above 9 count down like the others, as in Balsom's tests, so FFFF lasts for
//!   16,665 cycles.
//! - Reading a counter while it runs, without latching its count first, gives its current value. The data sheet warns
//!   that this is not reliable.
//! - Software must read both bytes of a count (p. 1-314). Until it has, another latch command has no effect, as in the
//!   8254 (p. 1-323), and writing a count makes the next read start again from the low byte, as in Balsom's tests.
//!
//! The delays of the outputs and the recovery time between two accesses, which is 1 µs, are not emulated.

/// The modes of a counter (M0 to M2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Mode {
    /// Mode 0: the output is low until the count is over.
    #[default]
    InterruptOnTerminalCount,
    /// Mode 1: the output is low for the duration of the count from each rising edge of the gate.
    OneShot,
    /// Mode 2: the output is low for the last cycle of every period.
    RateGenerator,
    /// Mode 3: the output is high for a half of every period, and low for the other one.
    SquareWave,
    /// Mode 4: the output is low for one cycle once the count is over.
    SoftwareTriggeredStrobe,
    /// Mode 5: the output is low for one cycle once the count is over, from each rising edge of the gate.
    HardwareTriggeredStrobe,
}

impl From<u8> for Mode {
    fn from(control: u8) -> Self {
        match control >> 1 & 0b111 {
            0 => Mode::InterruptOnTerminalCount,
            1 => Mode::OneShot,
            2 | 6 => Mode::RateGenerator,
            3 | 7 => Mode::SquareWave,
            4 => Mode::SoftwareTriggeredStrobe,
            _ => Mode::HardwareTriggeredStrobe,
        }
    }
}

/// The bytes of a count that software reads and writes (RL0 and RL1).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Access {
    Low,
    High,
    /// The low byte, then the high byte.
    Both,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Counter {
    mode: Mode,
    /// Whether the count has 4 decimal digits, rather than 16 bits.
    is_decimal: bool,
    /// `None` until software sets the mode.
    access: Option<Access>,

    /// The low byte of a count whose high byte has yet to be written.
    low_byte: Option<u8>,
    /// Whether the low byte of the count was read, and the high byte comes next.
    is_high_byte_next: bool,
    /// The count held for software to read.
    latched_count: Option<u16>,

    /// The count register, if software has written it since it set the mode. 0 stands for the highest count.
    initial_count: Option<u16>,
    /// The current count, in the format of the counter.
    count: u16,
    /// Whether the counter was loaded since the mode was set.
    is_loaded: bool,
    /// Whether the count is over in a mode where this only happens once. The counter goes on from the highest count.
    is_over: bool,

    /// The level of the clock and of the gate, and the level that the gate had on the last rising edge of the clock.
    clock: bool,
    gate: bool,
    sampled_gate: bool,
    /// Whether the counter is to be loaded, as software has written a count or the gate has risen. The next rising edge
    /// of the clock takes this request, and the falling edge that follows it loads the counter.
    is_load_requested: bool,
    is_loading: bool,

    output: bool,
}

impl Counter {
    /// Returns the number of times that the counter must be decremented to reach 0.
    fn remaining(&self) -> u32 {
        let count = u32::from(self.count);
        match (self.is_decimal, count) {
            (false, 0) => 0x1_0000,
            (false, _) => count,
            (true, 0) => 10_000,
            (true, _) => {
                let digits = [12, 8, 4, 0].map(|shift| count >> shift & 0xF);
                digits.into_iter().fold(0, |number, digit| number * 10 + digit)
            }
        }
    }

    /// Decrements the counter the given number of times.
    fn decrement(&mut self, times: u32) {
        if !self.is_decimal {
            self.count = self.count.wrapping_sub(times as u16);
            return;
        }
        for _ in 0..times {
            // The digits at 0 go to 9, and borrow from the next one.
            self.count = match self.count {
                0 => 0x9999,
                count if count & 0xFFF == 0 => count - 0x667,
                count if count & 0xFF == 0 => count - 0x67,
                count if count & 0xF == 0 => count - 0x7,
                count => count - 1,
            };
        }
    }

    /// Returns how much the next clock cycle takes from the count.
    fn step(&self) -> u32 {
        // An odd count is only found at the beginning of a half period, whose first cycle takes 1 from it if the output
        // is high, and 3 if it is low (p. 1-311).
        match (self.mode, self.count % 2 != 0, self.output) {
            (Mode::SquareWave, true, false) => 3,
            (Mode::SquareWave, false, _) => 2,
            _ => 1,
        }
    }

    fn is_triggered_by_gate(&self) -> bool {
        !matches!(self.mode, Mode::InterruptOnTerminalCount | Mode::SoftwareTriggeredStrobe)
    }

    /// Returns whether the counter counts, given the last level of the gate that the clock has taken.
    fn is_counting(&self) -> bool {
        let is_gated = !matches!(self.mode, Mode::OneShot | Mode::HardwareTriggeredStrobe);
        // A new count stops the counter in the modes that software triggers, from its first byte until it is loaded.
        let is_stopped =
            !self.is_triggered_by_gate() && (self.low_byte.is_some() || self.is_load_requested);
        self.is_loaded && (self.sampled_gate || !is_gated) && !is_stopped
    }

    /// Sets the mode. This clears the count, as in Balsom's tests and according to Oki (p. 310), and is assumed to
    /// clear the count register, a latched count and a half-written count as well.
    fn set_mode(&mut self, control: u8) {
        *self = Self {
            mode: control.into(),
            is_decimal: control & 1 != 0,
            access: Some(match control >> 4 & 0b11 {
                1 => Access::Low,
                2 => Access::High,
                _ => Access::Both,
            }),
            clock: self.clock,
            gate: self.gate,
            sampled_gate: self.sampled_gate,
            ..Self::default()
        };
        self.output = self.mode != Mode::InterruptOnTerminalCount;
    }

    /// Holds the current count until software has read it.
    fn latch(&mut self) {
        self.latched_count.get_or_insert(self.count);
    }

    fn write(&mut self, data: u8) {
        self.is_high_byte_next = false;
        let bytes = match self.access {
            None => return,
            Some(Access::Low) => [data, 0],
            Some(Access::High) => [0, data],
            Some(Access::Both) => match self.low_byte.take() {
                Some(low_byte) => [low_byte, data],
                None => {
                    self.low_byte = Some(data);
                    return;
                }
            },
        };
        self.initial_count = Some(u16::from_le_bytes(bytes));

        match self.mode {
            Mode::InterruptOnTerminalCount => {
                self.output = false;
                self.is_load_requested = true;
            }
            Mode::SoftwareTriggeredStrobe => self.is_load_requested = true,
            Mode::RateGenerator | Mode::SquareWave => self.is_load_requested |= !self.is_loaded,
            Mode::OneShot | Mode::HardwareTriggeredStrobe => {}
        }
    }

    fn read(&mut self) -> u8 {
        let [low_byte, high_byte] = self.latched_count.unwrap_or(self.count).to_le_bytes();
        let is_high_byte = self.access == Some(Access::High) || self.is_high_byte_next;
        self.is_high_byte_next = self.access == Some(Access::Both) && !is_high_byte;
        if !self.is_high_byte_next {
            self.latched_count = None;
        }
        if is_high_byte {
            high_byte
        } else {
            low_byte
        }
    }

    fn set_gate(&mut self, level: bool) {
        let is_rising = level && !self.gate;
        self.gate = level;
        if is_rising && self.is_triggered_by_gate() && self.initial_count.is_some() {
            self.is_load_requested = true;
        }
        // A low gate sets the output of a periodic mode without waiting for the clock.
        self.output |= !level && matches!(self.mode, Mode::RateGenerator | Mode::SquareWave);
    }

    /// Changes the level of the clock.
    fn clock_edge(&mut self) {
        self.clock = !self.clock;
        if self.clock {
            self.sampled_gate = self.gate;
            self.is_loading = std::mem::take(&mut self.is_load_requested);
            return;
        }

        // The pulse of a strobe is over, whether or not the counter goes on.
        self.output |= self.is_over
            && matches!(self.mode, Mode::SoftwareTriggeredStrobe | Mode::HardwareTriggeredStrobe);
        if std::mem::take(&mut self.is_loading) {
            self.count = self.initial_count.unwrap_or_default();
            self.is_loaded = true;
            self.is_over = false;
            self.output &= self.mode != Mode::OneShot;
        } else if self.is_counting() {
            let step = self.step();
            self.decrement(step);
            self.update_output(step);
        }
    }

    /// Updates the output once a clock cycle has taken the given number from the count.
    fn update_output(&mut self, step: u32) {
        match self.mode {
            // A low gate holds the output of a periodic mode high, even if it fell too late to stop this count.
            Mode::RateGenerator => {
                self.output = self.count != 1 || !self.gate;
                if self.count == 0 {
                    self.count = self.initial_count.unwrap_or_default();
                }
            }
            // The first cycle of a count of 1 can take it to 0, but does not end the half period.
            Mode::SquareWave if self.count == 0 && step != 1 => {
                self.output = !self.output || !self.gate;
                self.count = self.initial_count.unwrap_or_default();
            }
            Mode::SquareWave => {}
            _ if self.count == 0 && !self.is_over => {
                self.is_over = true;
                self.output = !self.output;
            }
            _ => {}
        }
    }

    /// Returns the number of clock cycles, from the next rising edge, that change nothing but the count.
    fn quiet_cycles(&self) -> u64 {
        // A strobe that has just begun ends with the next cycle.
        let is_settled = !self.clock
            && self.gate == self.sampled_gate
            && !self.is_load_requested
            && (self.output || !self.is_over);
        // The first cycle of the half period of an odd count is not like the others.
        if !is_settled || self.mode == Mode::SquareWave && self.count % 2 != 0 {
            return 0;
        }
        if !self.is_counting() {
            return u64::MAX;
        }
        // The output of the rate generator changes when the count reaches 1.
        let last = if self.mode == Mode::RateGenerator { 1 } else { 0 };
        u64::from((self.remaining() - last).div_ceil(self.step()).saturating_sub(1))
    }

    /// Runs the counter for the given number of edges of its clock, or until its output changes. Returns the number of
    /// edges that it ran for.
    fn run(&mut self, edges: u64) -> u64 {
        let output = self.output;
        let mut elapsed = 0;
        while elapsed < edges && self.output == output {
            let cycles = self.quiet_cycles().min((edges - elapsed) / 2);
            if cycles == 0 {
                self.clock_edge();
                elapsed += 1;
                continue;
            }
            if self.is_counting() {
                self.decrement(cycles as u32 * self.step());
            }
            elapsed += 2 * cycles;
        }
        elapsed
    }
}

/// An 8253, whose gates are low until [`Self::set_gate`] changes them.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct I8253 {
    counters: [Counter; 3],
}

impl I8253 {
    /// Writes a register, as selected by A0 and A1: the count register of a counter, or the control word.
    pub fn write(&mut self, address: u8, data: u8) {
        if let Some(counter) = self.counters.get_mut(usize::from(address & 0b11)) {
            counter.write(data);
        } else if let Some(counter) = self.counters.get_mut(usize::from(data >> 6)) {
            match data >> 4 & 0b11 {
                0 => counter.latch(),
                _ => counter.set_mode(data),
            }
        }
    }

    /// Reads a counter, as selected by A0 and A1. The control word cannot be read, and leaves the data bus floating.
    pub fn read(&mut self, address: u8) -> Option<u8> {
        self.counters.get_mut(usize::from(address & 0b11)).map(Counter::read)
    }

    /// Sets the level of the gate of a counter.
    pub fn set_gate(&mut self, counter: usize, level: bool) {
        self.counters[counter].set_gate(level);
    }

    /// Sets the level of the clock of a counter, which is low until then.
    pub fn set_clock(&mut self, counter: usize, level: bool) {
        if self.counters[counter].clock != level {
            self.counters[counter].clock_edge();
        }
    }

    /// Returns the level of the output of a counter.
    pub fn output(&self, counter: usize) -> bool {
        self.counters[counter].output
    }

    /// Runs a counter for the given number of edges of its clock, or until its output changes. Returns the number of
    /// edges that it ran for. The first edge is a rising one if the clock is low, as it is at first.
    pub fn run(&mut self, counter: usize, edges: u64) -> u64 {
        self.counters[counter].run(edges)
    }
}

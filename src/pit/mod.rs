//! An emulator of the Intel 8253 programmable interval timer.
//!
//! It follows the data sheet of Intel (8253/8253-5, Peripheral Design Handbook, 1981, pp. 1-307 to 1-316), whose timing
//! diagrams show the edge of the clock on which each output changes (p. 1-312). The chip has 3 independent counters of
//! 16 bits, each with a clock input, a gate input and an output. The level of the gate is taken on a rising edge of the
//! clock, and the count changes on a falling edge.
//!
//! The data sheet leaves out some cases, which are settled as follows:
//! - The mode, the count and the output of a counter are undefined until software sets its mode. The counter is taken
//!   to be in mode 0 and to expect both bytes of a count. Its output is low, and it is stopped until software writes a
//!   count.
//! - A new count that is written during a half period of a square wave applies from the next one. The data sheet says
//!   that this mode is similar to the rate generator, where it applies from the next period.
//! - A count of 1 makes a square wave of 10001h cycles, as Oki says of its CMOS version (MSM82C53-2, 1990 Microprocessor
//!   Data Book, p. 311): the first cycle of a half period takes 1 or 3 from it, as from any odd count, and the counter
//!   goes past 0. The older versions are assumed to do the same. Oki also says that the rate generator cannot count 1,
//!   and its output stays high here.
//! - The first of the two bytes of a count has no effect until the second one is written, except in the modes that
//!   software triggers. It stops the counter in mode 0 (p. 1-310), and in mode 4 according to NEC, which says that
//!   counting is inhibited while new data is loaded (1981 Microcomputer Catalog, p. 607).
//! - The digits of a decimal count that are above 9 count down like the others, so FFFF lasts for 16,665 cycles. This
//!   is what Daniel Balsom's tests of a real chip show (<https://github.com/dbalsom/arduino_8253>).
//! - Reading a counter while it runs, without latching its count first, gives its current value. The data sheet warns
//!   that this is not reliable.
//! - Software must read both bytes of a count (p. 1-314). Until it has, another latch command has no effect, as Intel
//!   says of the later 8254 (p. 1-323), and writing a count makes the next read start again from the low byte, as in
//!   Balsom's tests.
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
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Access {
    Low,
    High,
    /// The low byte, then the high byte.
    #[default]
    Both,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Counter {
    mode: Mode,
    /// Whether the count has 4 decimal digits, rather than 16 bits.
    is_decimal: bool,
    access: Access,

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
        // An odd count is only found at the beginning of a half period. The high half takes an additional cycle, and
        // the low one does without it.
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

    fn set_mode(&mut self, control: u8) {
        *self = Self {
            mode: control.into(),
            is_decimal: control & 1 != 0,
            access: match control >> 4 & 0b11 {
                1 => Access::Low,
                2 => Access::High,
                _ => Access::Both,
            },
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
            Access::Low => [data, 0],
            Access::High => [0, data],
            Access::Both => match self.low_byte.take() {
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
        let is_high_byte = self.access == Access::High || self.is_high_byte_next;
        self.is_high_byte_next = self.access == Access::Both && !is_high_byte;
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
        if let Some(count) = self.initial_count.filter(|_| self.is_loading) {
            self.count = count;
            self.is_loading = false;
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

    /// Returns the number of clock cycles, from the next rising edge, that change nothing else than the count.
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
    /// edges that it ran for. The first edge is a rising one.
    pub fn run(&mut self, counter: usize, edges: u64) -> u64 {
        self.counters[counter].run(edges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTROL: u8 = 3;

    /// Returns a timer whose first counter has the given mode, a high gate and the given count.
    fn timer(mode: u8, count: u16) -> I8253 {
        let mut timer = I8253::default();
        timer.set_gate(0, true);
        timer.write(CONTROL, 0x30 | mode << 1);
        write_count(&mut timer, count);
        timer
    }

    fn write_count(timer: &mut I8253, count: u16) {
        for byte in count.to_le_bytes() {
            timer.write(0, byte);
        }
    }

    /// Runs the first counter one edge at a time, and returns its output after each of the given number of cycles, as
    /// `H` or `L`.
    fn outputs(timer: &mut I8253, cycles: usize) -> String {
        let mut outputs = String::new();
        for _ in 0..cycles {
            timer.run(0, 1);
            timer.run(0, 1);
            outputs.push(if timer.output(0) { 'H' } else { 'L' });
        }
        outputs
    }

    fn read_count(timer: &mut I8253) -> u16 {
        u16::from_le_bytes([(); 2].map(|()| timer.read(0).unwrap()))
    }

    /// The first cycle loads the count, and the output rises after as many cycles as the count (p. 1-312). The gate
    /// suspends the counter.
    #[test]
    fn interrupt_on_terminal_count() {
        let mut timer = timer(0, 4);
        assert_eq!("LLLLHHH", outputs(&mut timer, 7));

        write_count(&mut timer, 5);
        assert!(!timer.output(0));
        assert_eq!("LL", outputs(&mut timer, 2));
        timer.set_gate(0, false);
        assert_eq!("LL", outputs(&mut timer, 2));
        timer.set_gate(0, true);
        assert_eq!("LLLH", outputs(&mut timer, 4));
    }

    /// The gate triggers a pulse as long as the count, and extends it if it rises again (p. 1-312).
    #[test]
    fn one_shot() {
        let mut timer = timer(1, 4);
        assert_eq!("HHHHHH", outputs(&mut timer, 6));
        timer.set_gate(0, false);
        timer.set_gate(0, true);
        assert_eq!("LL", outputs(&mut timer, 2));
        timer.set_gate(0, false);
        assert_eq!("L", outputs(&mut timer, 1));
        timer.set_gate(0, true);
        assert_eq!("LLLLHH", outputs(&mut timer, 6));
    }

    /// The output is low for the last cycle of each period, and a new count applies from the next one (p. 1-312).
    #[test]
    fn rate_generator() {
        assert_eq!("HHHHH", outputs(&mut timer(2, 1), 5));

        let mut timer = timer(2, 4);
        assert_eq!("HHHLHHHLH", outputs(&mut timer, 9));
        write_count(&mut timer, 3);
        assert_eq!("HHLHHLHHL", outputs(&mut timer, 9));

        // A low gate sets the output, and the period starts again once it rises.
        timer.set_gate(0, false);
        assert!(timer.output(0));
        assert_eq!("HHHH", outputs(&mut timer, 4));
        timer.set_gate(0, true);
        assert_eq!("HHLHHL", outputs(&mut timer, 6));
    }

    /// The high half of an odd count is a cycle longer than the low one (p. 1-311).
    #[test]
    fn square_wave() {
        assert_eq!("HHLLHHLLH", outputs(&mut timer(3, 4), 9));
        assert_eq!("HHHLLHHHLLH", outputs(&mut timer(3, 5), 11));

        // A new count applies from the next half period.
        let mut timer = timer(3, 4);
        assert_eq!("H", outputs(&mut timer, 1));
        write_count(&mut timer, 6);
        assert_eq!("HLLLHHHL", outputs(&mut timer, 8));
        timer.set_gate(0, false);
        assert!(timer.output(0));
        assert_eq!("HHHH", outputs(&mut timer, 4));
        timer.set_gate(0, true);
        assert_eq!("HHHLLLH", outputs(&mut timer, 7));
    }

    /// The counter goes past 0 in both halves of the wave with a count of 1.
    #[test]
    fn square_wave_of_1() {
        let mut timer = timer(3, 1);
        outputs(&mut timer, 1);
        for (cycles, next_count) in [(0x8001, 0), (0x8000, 0xFFFE), (0x8001, 0)] {
            assert_eq!(1, read_count(&mut timer));
            assert_eq!(2, timer.run(0, 2));
            assert_eq!(next_count, read_count(&mut timer));
            assert_eq!(2 * (cycles - 1), timer.run(0, u64::MAX));
        }
    }

    /// A low gate holds the output of a periodic mode high, whatever the count and the level of the clock when it falls.
    /// Once it rises, the period starts again with its high part (NEC, 1981 Microcomputer Catalog, pp. 606-607).
    #[test]
    fn low_gate() {
        for (mode, high_cycles) in [(2, 3), (3, 2)] {
            for edges in 0..20 {
                let mut timer = timer(mode, 4);
                for _ in 0..edges {
                    timer.run(0, 1);
                }
                timer.set_gate(0, false);
                assert!(timer.output(0));
                assert_eq!(8, timer.run(0, 8), "mode {mode}, {edges} edges");

                timer.set_gate(0, true);
                // The next rising edge takes the gate, and the falling edge that follows it loads the count.
                let load = if edges % 2 == 0 { 2 } else { 3 };
                assert_eq!(load + 2 * high_cycles, timer.run(0, u64::MAX));
            }
        }
    }

    /// The output is low for a cycle once the count is over, and only goes low again with another count (p. 1-312).
    #[test]
    fn software_triggered_strobe() {
        let mut timer = timer(4, 4);
        assert_eq!("HHHHLHHHHH", outputs(&mut timer, 10));
        write_count(&mut timer, 4);
        assert_eq!("H", outputs(&mut timer, 1));
        timer.set_gate(0, false);
        assert_eq!("HHH", outputs(&mut timer, 3));
        timer.set_gate(0, true);
        assert_eq!("HHHLH", outputs(&mut timer, 5));
    }

    /// In the modes that software triggers, the first byte of a count stops the counter, and the second one starts it
    /// again (p. 1-310). The previous count does not change the output anymore, even if it was about to end.
    #[test]
    fn rewritten_count() {
        for mode in [0, 4] {
            for edges in 0..20 {
                let mut timer = timer(mode, 4);
                for _ in 0..edges {
                    timer.run(0, 1);
                }
                timer.write(0, 3);
                // A strobe that has already begun still ends.
                outputs(&mut timer, 4);
                let is_over = edges >= 2 * (1 + 4);
                assert_eq!(mode == 4 || is_over, timer.output(0), "mode {mode}, {edges} edges");

                timer.write(0, 0);
                assert_eq!(mode == 4, timer.output(0));
                let load = if edges % 2 == 0 { 2 } else { 3 };
                assert_eq!(load + 2 * 3, timer.run(0, u64::MAX), "mode {mode}, {edges} edges");
                assert_eq!(mode == 0, timer.output(0));
            }
        }
    }

    /// The gate triggers the count, and starts it again if it rises before the end (p. 1-312).
    #[test]
    fn hardware_triggered_strobe() {
        let mut timer = timer(5, 4);
        assert_eq!("HHHHHH", outputs(&mut timer, 6));
        timer.set_gate(0, false);
        timer.set_gate(0, true);
        assert_eq!("HH", outputs(&mut timer, 2));
        timer.set_gate(0, false);
        timer.set_gate(0, true);
        assert_eq!("HHHHLH", outputs(&mut timer, 6));
    }

    /// The count is loaded by a falling edge that follows a rising one, and the gate is taken on rising edges.
    #[test]
    fn edges() {
        let mut timer = I8253::default();
        timer.set_gate(0, true);
        timer.write(CONTROL, 0x30);
        assert_eq!(1, timer.run(0, 1));
        // The clock is high.
        write_count(&mut timer, 1);
        assert_eq!(2, timer.run(0, 2));
        assert_eq!(0, read_count(&mut timer));
        assert_eq!(1, timer.run(0, 1));
        assert_eq!(1, read_count(&mut timer));
        assert_eq!(1, timer.run(0, 1));
        timer.set_gate(0, false);
        assert_eq!(1, timer.run(0, 1));
        assert!(timer.output(0));
    }

    /// Software reads the count while the counter runs, or holds it first. A single byte can be read and written.
    #[test]
    fn reading() {
        let mut timer = timer(2, 0x1234);
        outputs(&mut timer, 1 + 0x35);
        assert_eq!(0x11FF, read_count(&mut timer));

        timer.write(CONTROL, 0);
        outputs(&mut timer, 0x100);
        // The count is held until it has been read.
        timer.write(CONTROL, 0);
        assert_eq!(0x11FF, read_count(&mut timer));
        assert_eq!(0x10FF, read_count(&mut timer));

        // Writing a count starts an unfinished read again.
        assert_eq!(Some(0xFF), timer.read(0));
        write_count(&mut timer, 0x1234);
        assert_eq!(0x10FF, read_count(&mut timer));

        for (control, count) in [(0x14, 0x12), (0x24, 0x1200)] {
            timer.write(CONTROL, control);
            timer.write(0, 0x12);
            outputs(&mut timer, 3);
            let byte = |timer: &mut I8253| timer.read(0).unwrap();
            let expected = if control == 0x14 { count - 2 } else { (count - 2) >> 8 } as u8;
            assert_eq!([expected; 2], [byte(&mut timer), byte(&mut timer)]);
        }
        assert_eq!(None, timer.read(CONTROL));
    }

    /// A decimal counter goes from 0 to 9999, and 0 is its highest count.
    #[test]
    fn decimal() {
        let mut timer = I8253::default();
        timer.set_gate(0, true);
        timer.write(CONTROL, 0x35);
        write_count(&mut timer, 0x1000);
        outputs(&mut timer, 2);
        assert_eq!(0x0999, read_count(&mut timer));

        timer.write(CONTROL, 0x35);
        write_count(&mut timer, 0);
        outputs(&mut timer, 2);
        assert_eq!(0x9999, read_count(&mut timer));
        assert_eq!(2 * 9998, timer.run(0, u64::MAX));

        // The digits above 9 also go down one at a time.
        timer.write(CONTROL, 0x31);
        write_count(&mut timer, 0x100F);
        outputs(&mut timer, 1 + 16);
        assert_eq!(0x0999, read_count(&mut timer));
        write_count(&mut timer, 0xFFFF);
        outputs(&mut timer, 1 + 9);
        assert_eq!(0xFFF6, read_count(&mut timer));
        assert_eq!(2 * (16_665 - 9), timer.run(0, u64::MAX));
    }

    /// The counters are independent, and each one has its own control word.
    #[test]
    fn independence() {
        let mut timer = I8253::default();
        for counter in 0..3 {
            timer.set_gate(counter.into(), true);
            timer.write(CONTROL, counter << 6 | 0x16);
            timer.write(counter, 10 * (counter + 1));
        }
        for counter in 0..3 {
            // The first cycle loads the count.
            assert_eq!(2 + 10 * (counter as u64 + 1), timer.run(counter, u64::MAX));
        }
    }

    /// Running for many edges at once gives the same result as running for one edge at a time.
    #[test]
    fn skipped_cycles() {
        for control in (0x30..0x3C).chain([0x16, 0x24]) {
            for count in [0, 1, 2, 3, 7, 10, 0x99, 0xAF, 0x150] {
                let (mut slow, mut fast) = (I8253::default(), I8253::default());
                let mut random = 1u32;
                for _ in 0..200 {
                    random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    for timer in [&mut slow, &mut fast] {
                        match random >> 16 & 0xF {
                            0 => timer.write(CONTROL, control),
                            1 | 2 => write_count(timer, count),
                            3 => timer.write(0, count as u8),
                            4..=6 => timer.set_gate(0, false),
                            7..=10 => timer.set_gate(0, true),
                            _ => {}
                        }
                    }
                    let edges = u64::from(random >> 20 & 0x3FF);
                    for _ in 0..edges {
                        slow.counters[0].clock_edge();
                    }
                    let mut elapsed = 0;
                    while elapsed < edges {
                        elapsed += fast.run(0, edges - elapsed);
                    }
                    assert_eq!(slow, fast, "control word {control:02X}, count {count:X}");
                }
            }
        }
    }
}

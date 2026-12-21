/// A clock that is derived from the edges of the CPU clock.
///
/// The machine has three independent oscillators (X1 to X3). Only the edges of the CPU clock are simulated, so an edge
/// of another clock takes place on the edge of the CPU clock that follows it. The delay does not carry over to
/// the next periods, so it does not accumulate any error over time. The CPU cannot tell
/// the difference: the signals that depend on them either go through a flip-flop that the CPU clock drives (IC46, for
/// DMA requests), or are read at a time that has no relation with them anyway.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Clock {
    /// The number of whole periods in an edge of the CPU clock.
    periods: u8,
    /// The rest of the periods in an edge of the CPU clock, as a fraction of the frequency of these edges.
    remainder: u64,
    /// The position within the current period, as the same fraction.
    phase: u64,
}

/// The frequency of the CPU clock in Hz, which is a quarter of that of a crystal of 15.9744 MHz (X1). A counter
/// divides it (IC47).
pub const CPU_FREQUENCY: u64 = 3_993_600;

impl Clock {
    /// The number of edges of the CPU clock in a second, which occur twice per clock cycle.
    pub const CPU_EDGES_PER_SECOND: u64 = CPU_FREQUENCY * 2;

    /// The unit of frequencies is such that all of them are integers, since that of X2 has a factor of 1 / 11.
    const UNITS_PER_HERTZ: u64 = 11;

    /// The frequency of the CPU clock edges.
    const CPU_EDGES: u64 = Self::CPU_EDGES_PER_SECOND * Self::UNITS_PER_HERTZ;

    /// Returns the clock of the video circuits, which has its own crystal (X2) at 14.31818 MHz. This is 4 times the
    /// frequency of the color subcarrier in the NTSC standard (315 / 88 MHz).
    pub fn video() -> Self {
        Self::new(4 * 315_000_000 * Self::UNITS_PER_HERTZ / 88)
    }

    /// Returns the clock of the calendar, which has its own crystal (X3) at 32.768 kHz.
    pub fn calendar() -> Self {
        Self::new(32_768 * Self::UNITS_PER_HERTZ)
    }

    /// Returns a clock with the given frequency, in the same unit as that of the CPU clock edges.
    fn new(frequency: u64) -> Self {
        Self {
            periods: (frequency / Self::CPU_EDGES) as u8,
            remainder: frequency % Self::CPU_EDGES,
            phase: 0,
        }
    }

    /// Advances to the next edge of the CPU clock, and returns the number of periods that have elapsed.
    pub fn tick(&mut self) -> u8 {
        self.phase += self.remainder;
        let is_over = self.phase >= Self::CPU_EDGES;
        if is_over {
            self.phase -= Self::CPU_EDGES;
        }

        self.periods + u8::from(is_over)
    }
}

/// The counters that divide the clock of the CPU for the serial interface, for the cassette interface and for
/// the speaker (schematic, pp. 2 and 7).
///
/// Unlike the clocks above, these are derived from the same crystal as the CPU clock, so their edges coincide with
/// its own. The counter that makes the CPU clock has another output at half its frequency, φS (IC47, 1.9968 MHz), which
/// changes on the falling edges of the CPU clock. A second counter divides it by 13 (IC54), and a third one divides
/// the result by every power of 2 up to 256 (IC87). NEC documents the first output of the latter as a clock of 76.8 kHz
/// with a duty cycle of 50% (PC-8011B Expansion Unit Reference Manual, SCLOCK).
///
/// These counters are never reset, so their outputs only depend on the time elapsed since the machine was powered on.
/// Their state is unknown at that point, and is taken to be 0 here.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Divider;

impl Divider {
    /// The number of CPU clock cycles after which the value of IC87 changes.
    pub const PERIOD: u64 = 26;

    /// Returns the value of IC87 after the given number of CPU clock cycles, without the limit of its 8 bits. It changes
    /// at the end of a period.
    pub fn value(cpu_cycles: u64) -> u64 {
        // IC54 counts the rising edges of φS, which take place every other cycle from the first one, and IC87 counts
        // its periods of 13.
        cpu_cycles.div_ceil(2) / 13
    }

    /// Returns the output of IC87 at 2400 Hz, which is the tone of the speaker, after the given number of CPU clock
    /// cycles.
    pub fn tone(cpu_cycles: u64) -> bool {
        Self::value(cpu_cycles) & 1 << 5 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_frequency() {
        let cycles = Clock::CPU_EDGES_PER_SECOND / 2;
        let periods =
            (0..cycles).filter(|cycle| Divider::tone(cycle + 1) && !Divider::tone(*cycle)).count();
        assert_eq!(2400, periods);
        // The duty cycle is 50%.
        assert_eq!(cycles / 2, (0..cycles).filter(|cycle| Divider::tone(*cycle)).count() as u64);
    }

    #[test]
    fn frequencies() {
        let periods_in = |mut clock: Clock, seconds: u64| {
            let edges = Clock::CPU_EDGES / Clock::UNITS_PER_HERTZ * seconds;
            (0..edges).map(|_| u64::from(clock.tick())).sum::<u64>()
        };

        assert_eq!(32_768, periods_in(Clock::calendar(), 1));
        // 14.31818 MHz is 14318181 + 9 / 11 Hz.
        assert_eq!(14_318_181, periods_in(Clock::video(), 1));
        assert_eq!(14_318_181 * 11 + 9, periods_in(Clock::video(), 11));
    }
}

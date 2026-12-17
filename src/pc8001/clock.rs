/// A clock that is derived from the edges of the CPU clock.
///
/// The machine has three independent oscillators (X1 to X3). Only the edges of the CPU clock are simulated, so an edge
/// of another clock takes place on the edge of the CPU clock that follows it. The delay does not carry over to
/// the next periods, so it does not accumulate any error over time. The CPU cannot tell
/// the difference: the signals that depend on them either go through a flip-flop that the CPU clock drives (IC46, for
/// DMA requests), or are read at a time that has no relation with them anyway.
pub(super) struct Clock {
    /// The frequency of this clock, in the same unit as that of the CPU clock edges.
    frequency: u64,
    /// The position within the current period, as a fraction of the frequency of the CPU clock edges.
    phase: u64,
}

impl Clock {
    /// The frequency of the crystal that the CPU clock is derived from (X1) in Hz. A counter divides it by 4 (IC47).
    const CPU_CRYSTAL: u64 = 15_974_400;

    /// The number of edges of the CPU clock in a second, which occur twice per clock cycle.
    pub const CPU_EDGES_PER_SECOND: u64 = Self::CPU_CRYSTAL / 4 * 2;

    /// The unit of frequencies is such that all of them are integers, since that of X2 has a factor of 1 / 11.
    const UNITS_PER_HERTZ: u64 = 11;

    /// The frequency of the CPU clock edges.
    const CPU_EDGES: u64 = Self::CPU_EDGES_PER_SECOND * Self::UNITS_PER_HERTZ;

    /// Returns the clock of the video circuits, which has its own crystal (X2) at 14.31818 MHz. This is 4 times the
    /// frequency of the color subcarrier in the NTSC standard (315 / 88 MHz).
    pub fn video() -> Self {
        Self { frequency: 4 * 315_000_000 * Self::UNITS_PER_HERTZ / 88, phase: 0 }
    }

    /// Returns the clock of the calendar, which has its own crystal (X3) at 32.768 kHz.
    pub fn calendar() -> Self {
        Self { frequency: 32_768 * Self::UNITS_PER_HERTZ, phase: 0 }
    }

    /// Advances to the next edge of the CPU clock, and returns the number of periods that have elapsed.
    pub fn tick(&mut self) -> u8 {
        self.phase += self.frequency;
        let mut periods = 0;
        while self.phase >= Self::CPU_EDGES {
            self.phase -= Self::CPU_EDGES;
            periods += 1;
        }

        periods
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

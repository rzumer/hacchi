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

    /// Returns the character clock of the CRT controller. The crystal (X2) sets the frequency of dots at 14.31818 MHz,
    /// which is 4 times that of the color subcarrier in the NTSC standard (315 / 88 MHz). It is divided by 8 (IC65).
    pub fn character() -> Self {
        Self { frequency: 4 * 315_000_000 * Self::UNITS_PER_HERTZ / 88 / 8, phase: 0 }
    }

    /// Returns the clock of the calendar, which has its own crystal (X3) at 32.768 kHz.
    pub fn calendar() -> Self {
        Self { frequency: 32_768 * Self::UNITS_PER_HERTZ, phase: 0 }
    }

    /// Advances to the next edge of the CPU clock, and returns whether a period has elapsed.
    pub fn tick(&mut self) -> bool {
        self.phase += self.frequency;
        let has_elapsed = self.phase >= Self::CPU_EDGES;
        if has_elapsed {
            self.phase -= Self::CPU_EDGES;
        }

        has_elapsed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequencies() {
        let periods_in = |mut clock: Clock, seconds: u64| {
            let edges = Clock::CPU_EDGES / Clock::UNITS_PER_HERTZ * seconds;
            (0..edges).filter(|_| clock.tick()).count()
        };

        assert_eq!(32_768, periods_in(Clock::calendar(), 1));
        // 14.31818 MHz / 8 is 1789772 + 8 / 11 Hz.
        assert_eq!(1_789_772, periods_in(Clock::character(), 1));
        assert_eq!(1_789_772 * 11 + 8, periods_in(Clock::character(), 11));
    }
}

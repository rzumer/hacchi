//! The global clock of a machine.
//!
//! A machine and its devices have several independent oscillators, at frequencies whose ratios are not simple. The
//! frequency of the global clock is a multiple of all of theirs, so every period is a whole number of its ticks, and
//! edges stay in their exact order however long the machine runs.

/// A duration in ticks of the global clock.
pub type Duration = u64;

/// A second, in ticks of the global clock. This is the least common multiple of the frequencies of the edges of the
/// CPU clock of the PC-8001 (7,987,200 Hz) and of that of its disk units (8 MHz), of the dots of its picture
/// (157.5 / 11 MHz) and of the oscillator of its calendar (32,768 Hz).
pub const SECOND: Duration = 2_096_640_000_000;
pub const MILLISECOND: Duration = SECOND / 1000;
pub const MICROSECOND: Duration = SECOND / 1_000_000;

/// Returns the period of a frequency in Hz, given as a fraction.
///
/// # Panics
///
/// Panics if the period is not a whole number of ticks.
pub const fn period(numerator: u64, denominator: u64) -> Duration {
    let ticks = SECOND * denominator;
    assert!(ticks % numerator == 0, "the period is not a whole number of ticks");
    ticks / numerator
}

/// A clock with the given period.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Clock<const PERIOD: Duration> {
    /// The time since the last period began.
    phase: Duration,
}

impl<const PERIOD: Duration> Clock<PERIOD> {
    /// Lets time pass, and returns the number of periods that have ended, including one that ends right then.
    #[inline]
    pub fn advance(&mut self, duration: Duration) -> u64 {
        // The compiler works out both divisions in advance for a constant duration, which matters on every edge.
        self.phase += duration % PERIOD;
        let is_over = self.phase >= PERIOD;
        if is_over {
            self.phase -= PERIOD;
        }

        duration / PERIOD + u64::from(is_over)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOT: Duration = period(157_500_000, 11);

    /// The number of periods does not depend on how time is divided, and never drifts.
    #[test]
    fn periods() {
        let mut clock = Clock::<DOT>::default();
        let edge = period(7_987_200, 1);
        let count: u64 = (0..7_987_200 * 11).map(|_| clock.advance(edge)).sum();
        assert_eq!(157_500_000, count);
        assert_eq!(157_500_000, Clock::<DOT>::default().advance(11 * SECOND));
        assert_eq!(0, clock.phase);

        // A period that ends right then counts.
        assert_eq!(0, clock.advance(DOT - 1));
        assert_eq!(1, clock.advance(1));
        assert_eq!(3, clock.advance(4 * DOT - 1));
        assert_eq!(1, clock.advance(1));
    }

    #[test]
    #[should_panic]
    fn inexact_period() {
        period(44_100, 1);
    }
}

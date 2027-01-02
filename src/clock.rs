//! The global clock of a machine, and the scheduler of its clock domains.
//!
//! A machine and its devices have several independent oscillators, at frequencies whose ratios are not simple. The
//! frequency of the global clock is a multiple of all of theirs, so every period is a whole number of its ticks, and
//! edges stay in their exact order however long the machine runs. The oscillators have their nominal frequencies here,
//! and begin a period when the machine or the device is powered on, although the phases of real ones are random.
//!
//! The circuits on one oscillator form a clock domain. They only affect those of another domain through a few signals,
//! so a [`Domain`] does not run on every edge, but only when one of these signals matters, up to the present time. A
//! sound generator is scheduled like this too, even if it runs on the clock of the CPU.

/// A duration in ticks of the global clock.
pub type Duration = u64;

/// A second, in ticks of the global clock. This is the least common multiple of the frequencies of the edges of the
/// CPU clock of the PC-8001 (7,987,200 Hz) and of that of its disk units (8 MHz), of the dots of its picture
/// (157.5 / 11 MHz) and of that of the PC-8801 at 24 kHz (400 / 19 MHz), and of the oscillator of their calendar
/// (32,768 Hz).
pub const SECOND: Duration = 10_483_200_000_000;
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

/// A part of a machine that a [`Domain`] schedules.
pub trait Clocked {
    /// The period of its clock, or the time between two of its edges for a part that uses both.
    const PERIOD: Duration;

    /// Runs the part for the given number of periods, with constant inputs.
    fn run(&mut self, periods: u64);
}

/// The scheduler of a part of a machine, such as the circuits on one oscillator.
///
/// The part is left behind as long as nothing changes its inputs or depends on its outputs, then catches up at once,
/// which is much faster than taking turns with the rest of the machine on every edge. Its owner must access it through
/// [`Self::sync`] whenever either could happen.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Domain<T> {
    part: T,
    /// How far behind the part is. Less than a period remains once it is up to date.
    delay: Duration,
}

impl<T: Clocked> Domain<T> {
    /// The maximum delay, so that there is never too much to catch up with at once.
    const MAX_DELAY: Duration = MILLISECOND / 2;

    pub fn new(part: T) -> Self {
        Self { part, delay: 0 }
    }

    /// Lets time pass, without running the part right away.
    #[inline]
    pub fn elapse(&mut self, duration: Duration) {
        self.delay += duration;
        if self.delay >= Self::MAX_DELAY {
            self.sync();
        }
    }

    /// Brings the part up to date and returns it.
    #[inline]
    pub fn sync(&mut self) -> &mut T {
        if self.delay >= T::PERIOD {
            self.catch_up();
        }
        &mut self.part
    }

    /// Runs the part for the time that has passed.
    ///
    /// It is not inlined, as the callers run on every clock edge but rarely need it. The code of the part would slow
    /// them down.
    #[inline(never)]
    fn catch_up(&mut self) {
        self.part.run(self.delay / T::PERIOD);
        self.delay %= T::PERIOD;
    }

    /// Brings the part up to date and returns it without its scheduler.
    pub fn into_part(mut self) -> T {
        self.sync();
        self.part
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part that counts the periods of its clock.
    #[derive(Default)]
    struct Counter(u64);

    impl Clocked for Counter {
        const PERIOD: Duration = 1000;

        fn run(&mut self, periods: u64) {
            self.0 += periods;
        }
    }

    /// A part is up to date whenever it is accessed, and is never left behind for longer than the maximum delay.
    #[test]
    fn domains() {
        const PERIOD: Duration = Counter::PERIOD;
        let mut domain = Domain::new(Counter::default());
        let mut time = 0;
        for duration in (1..2500).step_by(7) {
            domain.elapse(duration);
            time += duration;
            if duration % 3 == 0 {
                assert_eq!(time / PERIOD, domain.sync().0);
            }
        }
        domain.elapse(5 * PERIOD);
        assert_eq!(time / PERIOD, domain.part.0);
        domain.elapse(SECOND);
        time += 5 * PERIOD + SECOND;
        assert_eq!(time / PERIOD, domain.part.0);
        assert_eq!(time / PERIOD, domain.into_part().0);
    }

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

//! The clocks of the PC-8001, which come from three independent oscillators.
//!
//! The circuits of X1 are those of the CPU. The others only affect them through signals sampled by a flip-flop on the
//! edges of the CPU clock (IC46, for the DMA requests of the CRT controller), or read by the CPU from a port. An edge
//! of X2 or X3 is therefore processed along with the next edge of the CPU clock, once the circuits of the CPU have
//! sampled the signals that precede both.
//!
//! These signals are thus seen as if they took 125 ns to change, which is in line with the delays of real ones. NEC
//! gives those of most outputs of the CRT controller as 400 ns at most after its clock, or 300 ns for its faster
//! version and for INT, and it gives neither typical values nor the delay of DRQ (µPD3301-1 and µPD3301-2 data sheet,
//! December 1980, p. 470).

use crate::clock::{self, Clock, Duration};

/// The frequency of the CPU clock in Hz, which is a quarter of that of a crystal of 15.9744 MHz (X1). A counter
/// divides it (IC47).
pub const CPU_FREQUENCY: u64 = 3_993_600;
/// The time between two edges of the CPU clock.
pub const CPU_EDGE: Duration = clock::period(CPU_FREQUENCY * 2, 1);

/// The clock of the video circuits, which has its own crystal (X2) at 14.31818 MHz. This is 4 times the frequency of
/// the color subcarrier in the NTSC standard (315 / 88 MHz).
pub type VideoClock = Clock<{ clock::period(4 * 315_000_000, 88) }>;
/// The clock of the calendar, which has its own crystal (X3) at 32.768 kHz.
pub type CalendarClock = Clock<{ clock::period(32_768, 1) }>;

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
pub struct Divider;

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
        let cycles = CPU_FREQUENCY;
        let periods =
            (0..cycles).filter(|cycle| Divider::tone(cycle + 1) && !Divider::tone(*cycle)).count();
        assert_eq!(2400, periods);
        // The duty cycle is 50%.
        assert_eq!(cycles / 2, (0..cycles).filter(|cycle| Divider::tone(*cycle)).count() as u64);
    }
}

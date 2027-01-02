//! The clocks of the PC-8001, which come from three independent oscillators. The PC-8801 has the same ones, and another
//! one for its video circuits at 24 kHz.
//!
//! The circuits of X1 are those of the CPU. The others only affect them through signals sampled on the edges of the CPU
//! clock, such as the DMA requests of the CRT controller (by a flip-flop, IC46, on the PC-8001, and by the DMA
//! controller itself on the PC-8801), or read by the CPU from a port. An edge of X2 or X3 is therefore processed along
//! with the next edge of the CPU clock, once the circuits of the CPU have sampled the signals that precede both.
//!
//! These signals are thus seen as if they took 125 ns to change, which is in line with the delays of real ones. NEC
//! gives those of most outputs of the CRT controller as 400 ns at most after its clock, or 300 ns for its faster
//! version and for INT. It gives no typical values, and the delay of DRQ only after DACK, as 250 ns at most (µPD3301-1
//! and µPD3301-2 data sheet, December 1980, p. 470).

use crate::clock::{self, Clock, Duration};

/// The frequency of the CPU clock in Hz, which is a quarter of that of a crystal of 15.9744 MHz (X1). A counter
/// divides it (IC47).
pub const CPU_FREQUENCY: u64 = 3_993_600;
/// The time between two edges of the CPU clock.
pub const CPU_EDGE: Duration = clock::period(CPU_FREQUENCY * 2, 1);

/// The clock of the video circuits, which has its own crystal (X2) at 14.31818 MHz. This is 4 times the frequency of
/// the color subcarrier in the NTSC standard (315 / 88 MHz).
pub type VideoClock = Clock<{ clock::period(4 * 315_000_000, 88) }>;

/// The counters that divide the clock of the CPU for the serial interface, for the cassette interface and for
/// the speaker (schematic, pp. 2 and 7).
///
/// Unlike the clocks above, these are derived from the same crystal as the CPU clock, so their edges coincide with
/// its own. The counter that makes the CPU clock has another output at half its frequency, φS (IC47, 1.9968 MHz), which
/// changes on the falling edges of the CPU clock. A second counter divides it by 13 (IC54), and a third one divides
/// the result by every power of 2 up to 256 (IC87). NEC documents the first output of IC87 as a clock of 76.8 kHz with
/// a duty cycle of 50% (PC-8011B Expansion Unit Reference Manual, p. 6-5, SCLOCK).
///
/// The PC-8001mkII also has a clock of 153.6 kHz, for a rate of 9600 baud (PC-8001mkII User's Manual, p. 13-9). A gate
/// array makes it, so its duty cycle is assumed to be that of the last output of IC54, which is high for 5 counts out
/// of 13. The PC-8801 uses this same output for 9600 baud (PC-8801 N88-BASIC 解析マニュアル, p. 248).
///
/// These counters are never reset. Their state is unknown when the machine is powered on, and is taken to be 0 here.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Divider {
    /// The outputs, without a limit to their number. Bit 0 is the clock of 153.6 kHz, and the next ones are those of
    /// IC87.
    value: u64,
    /// The number of CPU clock cycles until the value changes.
    remaining_cycles: u8,
    /// Whether the changes of bit 0 matter, which is not the case on the PC-8001. They are skipped there.
    has_bit_0: bool,
}

impl Divider {
    pub fn new(has_bit_0: bool) -> Self {
        // IC54 counts every other cycle from the first one, so the first period is a cycle shorter.
        Self { value: 0, remaining_cycles: if has_bit_0 { 15 } else { 25 }, has_bit_0 }
    }

    /// Goes through a falling edge of the CPU clock, and returns the value if it changes.
    pub fn falling_edge(&mut self) -> Option<u64> {
        self.remaining_cycles -= 1;
        if self.remaining_cycles > 0 {
            return None;
        }
        // Bit 0 is low for 8 counts of IC54, then high for 5.
        (self.value, self.remaining_cycles) = match (self.has_bit_0, self.value & 1) {
            (true, 0) => (self.value + 1, 10),
            (true, _) => (self.value + 1, 16),
            (false, _) => (self.value + 2, 26),
        };
        Some(self.value)
    }

    /// Returns the output at 76.8 kHz.
    pub fn sclock(&self) -> bool {
        self.value & 1 << 1 != 0
    }

    /// Returns the output at 2400 Hz, which is the tone of the speaker.
    pub fn tone(&self) -> bool {
        self.value & 1 << 6 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_case::test_case;

    /// IC54 counts the rising edges of φS, which come every other cycle from the first one, and IC87 the falling edges
    /// of its last output, which is bit 3 of a count from 0 to 12.
    #[test_case(true)]
    #[test_case(false)]
    fn values(has_bit_0: bool) {
        let mut divider = Divider::new(has_bit_0);
        let mut tone_periods = 0;
        for cycle in 1..=CPU_FREQUENCY {
            let (previous, had_tone) = (divider.value, divider.tone());
            let change = divider.falling_edge();
            let count = cycle.div_ceil(2);
            let bit_0 = if has_bit_0 { (count % 13) >> 3 } else { 0 };
            assert_eq!((count / 13) << 1 | bit_0, divider.value);
            assert_eq!((divider.value != previous).then_some(divider.value), change);
            tone_periods += u32::from(!had_tone && divider.tone());
        }
        assert_eq!(2400, tone_periods);
    }
}

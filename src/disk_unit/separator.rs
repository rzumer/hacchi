//! The data separator, which tells the disk controller in which cell each pulse from the drive falls.
//!
//! On the PC-8031-2W, it is a counter of 4 bits that each pulse sets to the value of port F7, and the next cell begins
//! when it overflows (山内, p. 267). With a value of N, a pulse can therefore come up to N - 1 counts early or 16 - N
//! counts late. The counter runs at 8 MHz in MFM. In FM, where cells last twice as long, a gate only lets this clock
//! pass while a signal of 2 MHz is low, so that it counts twice within 125 ns and then pauses for 375 ns. When this
//! signal changes is arbitrary here. The other models are taken to have the same circuit, since their firmware sets the
//! same values. In the PC-8801mkII, it is inside a gate array.
//!
//! The firmware starts every drive at 8, and retries a sector that it failed to read with other values on both sides
//! of it: 6, 0A, 4, 0C, 7, 9, 5 and 0B (table at 07F0). It sets the value of the drive before each read or write
//! (035B), so that only a program that replaces it in the unit can read with any other.
//!
//! The schematic connects the 4 bits in the reverse order, which must be an error, as 8 would become 1 and leave no
//! margin for early pulses. NEC's own circuit has the same counter, which pulses set to the middle of its count
//! (Application Note 8, 1979, p. 22 and 23, fig. 17), and 8 is the only value with which it accepts all the intervals
//! that the standard for these disks allows (ECMA-70, 2nd edition, 1986, p. 15).
//!
//! The copy protection of a disk of the PC-8801 confirms the circuit. Some of its pulses come 0.37 µs early and late in
//! turn. Its program reads them with the next values too, and expects that one of these gives other data.

use crate::disk::Density;
use std::mem;

/// The data separator.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Separator {
    /// The value to which a pulse sets the counter, of 4 bits.
    window: u8,
    counter: u8,
    /// Whether a pulse came in the current cell.
    has_pulse: bool,
    /// Whether the counter pauses in FM, which it does in every other period of the clock of the disk controller.
    is_paused: bool,
    /// Whether a pulse came during the pause, after which it sets the counter.
    is_waiting: bool,
}

impl Separator {
    /// Sets the value to which a pulse sets the counter, whose lower 4 bits count.
    pub fn set_window(&mut self, value: u8) {
        self.window = value & 0x0F;
    }

    /// Advances by a period of the clock of the disk controller, of 4 MHz, with whether a pulse comes in each half of
    /// it. If a cell of the given density ends, returns whether it had a pulse.
    pub fn follow(&mut self, density: Density, mut pulses: [bool; 2]) -> Option<bool> {
        self.is_paused ^= true;
        if density == Density::Fm && self.is_paused {
            self.is_waiting |= pulses != [false; 2];
            return None;
        }
        pulses[0] |= mem::take(&mut self.is_waiting);
        pulses.into_iter().filter_map(|has_pulse| self.count(has_pulse)).last()
    }

    /// Advances by a period of the clock of the counter. A pulse has priority over the count, so that a cell does not
    /// end in the same period.
    fn count(&mut self, has_pulse: bool) -> Option<bool> {
        if has_pulse {
            self.counter = self.window;
            self.has_pulse = true;
            return None;
        }
        self.counter = (self.counter + 1) % 16;
        (self.counter == 0).then(|| mem::take(&mut self.has_pulse))
    }
}

//! Parts of the circuits that turn the outputs of the CRT controller into video signals, which both series have. The
//! rest of these circuits is in the `video` module of each machine.

use crate::crtc;
use std::ops::Range;

/// The size of the character generator ROM (IC72), which holds 256 characters of 8 lines of 8 dots.
pub const CHARACTER_ROM_SIZE: usize = 0x800;

/// The first bit of each byte.
pub const FIRST_BITS: u64 = 0x0101_0101_0101_0101;

/// Returns 8 times the same byte.
pub fn repeat(byte: u8) -> u64 {
    u64::from(byte) * FIRST_BITS
}

/// Returns 8 bytes that are each 1 if the corresponding one, which must be at most 80h, is not 0.
pub fn nonzero_bytes(bytes: u64) -> u64 {
    // Adding 7F carries to bit 7 unless the byte is 0.
    (bytes + repeat(0x7F)) >> 7 & FIRST_BITS
}

/// Returns 8 bytes, the first of which is the lowest, that are each 1 if the corresponding bit from the left is set.
pub fn spread_bits(bits: u8) -> u64 {
    // Each byte keeps a different bit.
    nonzero_bytes(repeat(bits) & 0x0102_0408_1020_4080)
}

/// Returns every bit twice in a row.
pub fn double_bits(bits: u8) -> u16 {
    let bits = u16::from(bits);
    let bits = (bits | bits << 4) & 0x0F0F;
    let bits = (bits | bits << 2) & 0x3333;
    let bits = (bits | bits << 1) & 0x5555;
    bits * 3
}

/// Returns the 8 dots of a line of a semigraphic character. Each half of its code is a column of 4 blocks from top to
/// bottom, starting from the left (IC73).
pub fn semigraphic(code: u8, line: u8) -> u8 {
    let block = |column: u8| code >> (4 * column + line / 2) & 1;
    (0xF0 * block(0)) | (0x0F * block(1))
}

/// The shift register that outputs the dots of the characters (IC89).
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Shifter {
    /// Its contents, with its output in bit 8. Its first shift comes immediately after it is loaded, so that the first
    /// dot appears on the same edge.
    bits: u16,
}

impl Shifter {
    /// Loads the 8 dots of a character, with the leftmost one in the upper bit.
    pub fn load(&mut self, dots: u8) {
        self.bits = dots.into();
    }

    /// Returns the dots that it outputs between two positions from the last edge of the character clock, with one in
    /// each byte from the lowest. The bytes that follow those of the dots are meaningless.
    pub fn output(&mut self, positions: Range<u8>, has_80_columns: bool) -> u64 {
        let Range { start, end } = positions;
        let (dots, shifts) = if has_80_columns {
            (self.bits, end - start)
        } else {
            // Wide dots only shift the register on odd positions, so they last for two of them.
            let dots = double_bits((self.bits >> 1) as u8) << (1 + (start & 1));
            (dots >> 8, end / 2 - start / 2)
        };
        self.bits <<= shifts;
        spread_bits(dots as u8)
    }
}

/// The counters that time the synchronization signals within the retraces.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Retrace {
    /// The number of character clocks since the beginning of the horizontal retrace (IC66).
    pub characters: u8,
    /// The number of lines since the beginning of the vertical retrace (IC60).
    pub lines: u8,
    /// The horizontal synchronization signal, which lasts for 8 characters from the 10th one of the retrace (IC59).
    pub hsync: bool,
}

impl Retrace {
    /// Counts a character of the horizontal retrace, and returns whether HSYNC ends there.
    pub fn count_character(&mut self) -> bool {
        self.set_characters(self.characters.wrapping_add(1));
        let is_ending = self.hsync && self.characters & 0b0001_0010 == 0b0001_0010;
        self.hsync &= !is_ending;
        is_ending
    }

    /// Updates the counters when the latches are about to take new outputs of the CRT controller.
    pub fn load(&mut self, latches: &Latches, crtc: &crtc::Outputs) {
        if !crtc.vrtc {
            self.lines = 0;
        } else if latches.vrtc && latches.hrtc && !crtc.hrtc {
            self.lines = self.lines.wrapping_add(1);
        }
        if !crtc.hrtc {
            self.set_characters(0);
        }
    }

    /// Updates the counter of characters, which starts HSYNC at the 10th one.
    ///
    /// The signal is a flip-flop, whose clock is the end of a condition on the outputs of the counter. Therefore, it
    /// also starts if the counter is cleared at the 8th or 9th character.
    fn set_characters(&mut self, count: u8) {
        let is_preceding_hsync = |count: u8| count & 0b0001_1010 == 0b0000_1000;
        self.hsync |= is_preceding_hsync(self.characters) && !is_preceding_hsync(count);
        self.characters = count;
    }
}

/// The outputs of the CRT controller that are held for the duration of a character (IC48 and IC55).
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Latches {
    /// The color attributes, in the order that [`Monitor`] expects.
    pub color: u8,
    pub vsp: bool,
    pub sl12: bool,
    pub rvv: bool,
    pub csr: bool,
    pub hrtc: bool,
    pub vrtc: bool,
}

impl From<&crtc::Outputs> for Latches {
    fn from(crtc: &crtc::Outputs) -> Self {
        Self {
            color: crtc.lc >> 1,
            vsp: crtc.vsp,
            sl12: crtc.sl12,
            rvv: crtc.rvv,
            csr: crtc.csr,
            hrtc: crtc.hrtc,
            vrtc: crtc.vrtc,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shift register outputs the same dots in one go as one at a time, from any position to any other. It shifts
    /// before each narrow dot, and before those in odd positions with wide ones.
    #[test_case::test_case(true; "80 columns")]
    #[test_case::test_case(false; "40 columns")]
    fn shifter_output(has_80_columns: bool) {
        for shifter in 0..0x200u16 {
            for (start, end) in (0..8).flat_map(|start| (start..=8).map(move |end| (start, end))) {
                let mut expected_shifter = shifter;
                let expected: Vec<u8> = (start..end)
                    .map(|position| {
                        expected_shifter <<= u8::from(has_80_columns) | position & 1;
                        (expected_shifter >> 8 & 1) as u8
                    })
                    .collect();

                let mut actual = Shifter { bits: shifter };
                let dots = actual.output(start..end, has_80_columns).to_le_bytes();
                assert_eq!(expected, dots[..expected.len()], "{shifter:03X}, {start} to {end}");
                assert_eq!(expected_shifter, actual.bits, "{shifter:03X}, {start} to {end}");
            }
        }
    }
}

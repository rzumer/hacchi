//! The circuits that turn the outputs of the CRT controller into video signals (schematic, pp. 5-6).
//!
//! The schematic is accurate, but four of its labels do not match the pins next to them, which prevail. The output of
//! IC60 at pin 6 is QD rather than QB, that of IC71 at pin 14 is the complement of 4Q, pin 1 of IC65 is its clock
//! instead of a second clear input, and pin 9 of IC89 is its clear input instead of a clock.
//!
//! The signals have the timing that NEC gives for the PC-8001mkII (PC-8001mkII User's Manual, p. 13-4). HSYNC lasts for
//! 4.47 µs (64 dots), VSYNC for 0.5 ms (8 lines), a line for 62.6 µs (896 dots), and its text for 44.7 µs (640 dots).
//! NEC gives 16.2 ms for a frame, which lies between the frames of N-BASIC with 25 rows (256 lines, 16.0 ms) and with
//! 20 rows (260 lines, 16.3 ms).
//!
//! The monochrome video output carries the same picture as the color outputs, with a shade of gray for each color that
//! depends on the machine.

use crate::crtc;
use crate::monitor::Monitor;
use crate::pcg::Pcg8100;
use std::ops::Range;

/// The size of the character generator ROM (IC72), which holds 256 characters of 8 lines of 8 dots.
pub const CHARACTER_ROM_SIZE: usize = 0x800;

/// Returns a character generator without contents, which stands for the real one while a state is being restored.
#[cfg(feature = "state")]
fn blank_characters() -> [[u8; CHARACTER_ROM_SIZE]; 2] {
    [[0; CHARACTER_ROM_SIZE]; 2]
}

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
    characters: u8,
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

/// The next dots of the text, with a byte for each one from the lowest.
pub struct Text {
    /// The dots, which are 1 if they belong to the text once its attributes are applied.
    pub dots: u64,
    pub color: u8,
    /// The reverse attribute.
    pub is_reversed: bool,
}

impl Text {
    /// Returns the colors of the dots on a black background.
    pub fn colors(&self) -> u64 {
        self.dots * u64::from(self.color)
    }
}

/// The circuits that mix the text with graphics.
pub trait Mixer {
    /// Loads the graphics of the next 8 dots, on an edge of the character clock of the CRT controller.
    fn load(&mut self, crtc: &crtc::Outputs);

    /// Returns the colors of the next dots, with a byte for each one from the lowest, given how many of the 8 dots of
    /// the graphics were already displayed.
    fn mix(&self, text: &Text, displayed_dots: u8) -> u64;
}

/// The state of the output ports that control the circuits.
#[derive(Clone, Copy, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Settings {
    /// 80/40, which selects the width of characters.
    pub has_80_columns: bool,
    /// /COLOR, which selects the source of the color and general purpose attributes.
    pub has_color: bool,
    /// /CLDS, which lets the character clock synchronize with the CRT controller while it is high.
    pub is_synchronizing: bool,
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

/// The video circuits, including the clock of the CRT controller.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Video {
    /// The contents of the character generator, which are not part of a saved state. Only the PC-8001mkIISR has the
    /// second set of characters, with hiragana.
    #[cfg_attr(feature = "state", serde(skip, default = "blank_characters"))]
    pub characters: [[u8; CHARACTER_ROM_SIZE]; 2],
    /// Whether the second set of characters is used.
    pub has_hiragana: bool,
    settings: Settings,

    /// The number of dots that have elapsed since the last edge of the character clock, which is bits 0-2 of the
    /// counter that generates it (IC65).
    elapsed_dots: u8,
    /// The number of dots that were sent to the monitor since then. Nothing else depends on them, so this is only done
    /// once the character is over, or before their colors change.
    displayed_dots: u8,
    /// Whether this is the second half of a wide character (bit 3 of IC65).
    is_second_half: bool,
    /// Whether a horizontal retrace was in progress on the last edge of the character clock, if the counter
    /// synchronizes with it (IC64).
    is_synchronized: bool,
    /// The number of dots that the counter has yet to miss while it is held in reset by the synchronization.
    missed_dots: u8,

    /// The line displayed within the row (IC71).
    line: u8,
    shifter: Shifter,
    latches: Latches,

    retrace: Retrace,
    /// Whether the latches already held HRTC on the last edge of the character clock, which lets the counter of
    /// characters run.
    is_retrace_counted: bool,
}

impl Video {
    /// Returns the circuits with the given characters in both sets.
    pub fn new(characters: &[u8; CHARACTER_ROM_SIZE]) -> Self {
        Self {
            characters: [*characters; 2],
            has_hiragana: false,
            settings: Settings::default(),
            elapsed_dots: 0,
            displayed_dots: 0,
            is_second_half: false,
            is_synchronized: false,
            missed_dots: 0,
            line: 0,
            shifter: Shifter::default(),
            latches: Latches::default(),
            retrace: Retrace::default(),
            is_retrace_counted: false,
        }
    }

    /// Returns whether the vertical retrace has reached the latches. This happens once the last character that precedes
    /// the retrace has been displayed.
    pub fn is_vertical_retrace(&self) -> bool {
        self.latches.vrtc
    }

    /// Changes the settings, which takes effect from the current dot.
    pub fn set_settings(
        &mut self,
        settings: Settings,
        graphics: Option<&impl Mixer>,
        monitor: &mut Monitor,
    ) {
        self.display_elapsed_dots(graphics, monitor);
        self.settings = settings;
        self.is_synchronized &= settings.is_synchronizing;
    }

    /// Displays the dots that have elapsed, which must be done before their colors change.
    pub fn display_elapsed_dots(&mut self, graphics: Option<&impl Mixer>, monitor: &mut Monitor) {
        self.display_dots(self.elapsed_dots, graphics, monitor);
    }

    /// Advances by a number of dots, along with the CRT controller at the end of each character.
    ///
    /// The oscillator is the dot clock of the mode with 80 columns. Dots last twice as long with 40 columns, but always
    /// count as narrow ones here. A PCG-8100 or PCG-8200, if there is one, takes the place of the character generator.
    pub fn advance(
        &mut self,
        dots: u8,
        crtc: &mut crtc::Upd3301,
        pcg: Option<&Pcg8100>,
        graphics: Option<&mut impl Mixer>,
        monitor: &mut Monitor,
    ) {
        // The monitor still receives the dots that the counter misses, which are part of the horizontal retrace.
        let missed_dots = self.missed_dots.min(dots);
        self.missed_dots -= missed_dots;
        for _ in 0..missed_dots {
            let color = if self.is_text(false) { self.text_color() } else { 0 };
            monitor.display(&[color], self.retrace.hsync, self.vsync());
        }

        self.elapsed_dots += dots - missed_dots;
        if self.elapsed_dots >= 8 {
            // Narrow characters are loaded on the edge of the character clock itself, but wide ones are loaded one dot
            // early.
            if !self.settings.has_80_columns && self.is_second_half {
                self.display_dots(7, graphics.as_deref(), monitor);
                self.load(crtc.outputs(), pcg);
            }
            self.display_dots(8, graphics.as_deref(), monitor);
            self.elapsed_dots -= 8;
            self.displayed_dots = 0;
            if let Some(graphics) = graphics {
                graphics.load(crtc.outputs());
            }
            self.end_character(crtc, pcg, monitor.light_pen.clock());
        }
    }

    /// Displays dots from the shift register up to the given position from the last edge of the character clock, in
    /// front of the graphics.
    fn display_dots(&mut self, end: u8, graphics: Option<&impl Mixer>, monitor: &mut Monitor) {
        let dots = self.shifter.output(self.displayed_dots..end, self.settings.has_80_columns);
        let (off, on) = (u64::from(self.is_text(false)), u64::from(self.is_text(true)));
        let text = Text {
            dots: (off * FIRST_BITS) ^ (dots * (off ^ on)),
            color: self.text_color(),
            is_reversed: self.latches.rvv,
        };
        let colors = match graphics {
            Some(graphics) => graphics.mix(&text, self.displayed_dots),
            None => text.colors(),
        };
        let count = usize::from(end - self.displayed_dots);
        monitor.display(&colors.to_le_bytes()[..count], self.retrace.hsync, self.vsync());
        self.displayed_dots = end;
    }

    /// Proceeds to the next character that the CRT controller outputs, on an edge of the character clock.
    fn end_character(&mut self, crtc: &mut crtc::Upd3301, pcg: Option<&Pcg8100>, light_pen: bool) {
        // The counter comes first because the latches reach it after its clock when they change on the same edge.
        self.count_retrace_character(crtc.outputs());
        if self.settings.has_80_columns {
            self.load(crtc.outputs(), pcg);
        }
        self.is_retrace_counted = self.latches.hrtc;

        self.is_second_half = !self.is_second_half;
        self.synchronize(crtc.outputs());
        crtc.tick(light_pen);
    }

    /// Returns whether an output of the shift register becomes a dot of the text, once its attributes are applied.
    fn is_text(&self, dot: bool) -> bool {
        let Latches { vsp, sl12, rvv, csr, .. } = self.latches;
        (dot && !vsp || sl12 || csr) != rvv
    }

    /// Returns the color of the text.
    fn text_color(&self) -> u8 {
        if self.settings.has_color {
            self.latches.color
        } else {
            0b111
        }
    }

    /// Returns the vertical synchronization signal, which lasts for 8 lines from the end of the 16th horizontal retrace
    /// of the vertical one (IC60).
    fn vsync(&self) -> bool {
        self.retrace.lines & 0b0011_1000 == 0b0001_0000
    }

    /// Begins to display the character that the CRT controller outputs, with its attributes.
    fn load(&mut self, crtc: &crtc::Outputs, pcg: Option<&Pcg8100>) {
        // LC0 takes the place of GPA in the color mode (IC63).
        let is_semigraphic = if self.settings.has_color { crtc.lc & 1 != 0 } else { crtc.gpa };
        self.shifter.load(if self.line >= 8 {
            // The shift register is held in reset past the 8th line.
            0
        } else if is_semigraphic {
            semigraphic(crtc.cc, self.line)
        } else {
            let address = usize::from(crtc.cc) << 3 | usize::from(self.line);
            let characters = &self.characters[usize::from(self.has_hiragana)];
            match pcg {
                Some(pcg) => pcg.read_character(address, characters),
                None => characters[address],
            }
        });

        self.retrace.load(&self.latches, crtc);
        self.latches = crtc.into();
    }

    /// Counts the characters of the horizontal retrace, on an edge of the character clock.
    ///
    /// The counter is held in reset until the latches hold HRTC. With 80 columns, they change on an edge of the
    /// character clock, and release the counter about 30 ns after its clock given the typical delays of the chips in
    /// between, so that edge does not count. With 40 columns, they change a dot earlier, but through a clock that two
    /// inverters delay, which releases the counter about 15 ns before the next edge. A 74LS393 is only guaranteed to
    /// count from 25 ns, and the chips in between slow down as they warm up, so other machines may go either way.
    ///
    /// The edge does not count here either, which puts the picture 1 dot to the left of the one with 80 columns. If it
    /// did, HSYNC would start a character earlier, and the picture would be 7 dots to the right. A video of a real
    /// PC-8001 that goes from 40 to 80 columns (<https://www.youtube.com/watch?v=ZG2A62JtmwA>, 1:48 to 3:42) shows the
    /// first column at the same place within about a dot, which rules this out for that machine.
    fn count_retrace_character(&mut self, crtc: &crtc::Outputs) {
        // The line counter is latched at the end of HSYNC, since it shares the pins of color attributes, which take its
        // place outside of the horizontal retrace.
        if self.latches.hrtc && self.is_retrace_counted && self.retrace.count_character() {
            self.line = crtc.lc;
        }
    }

    /// Resets the counter of dots at the second character of the horizontal retrace.
    ///
    /// A flip-flop notices the retrace on an edge of the character clock, and another one turns it into a short pulse
    /// (IC64). Given the typical delays of these chips, the pulse reaches the counter about a dot after that edge, when
    /// its value is still 0, and holds it there for 45 ns or so. The counter therefore misses a dot, which makes the
    /// line a dot longer for as long as the synchronization is on. Slower chips could make it miss a second one.
    /// N-BASIC only turns it on twice for about 28 ms when it starts.
    ///
    /// The pulse also clears the upper bit of the counter, which determines the characters that are displayed with 40
    /// columns: those in even positions, as long as the horizontal retrace lasts for an even number of characters.
    fn synchronize(&mut self, crtc: &crtc::Outputs) {
        let is_retrace = self.settings.is_synchronizing && crtc.vsp && crtc.hrtc;
        if is_retrace && !self.is_synchronized {
            self.is_second_half = false;
            self.missed_dots = 1;
        }
        self.is_synchronized = is_retrace;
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

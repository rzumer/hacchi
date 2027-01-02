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

use crate::circuits::video::{
    semigraphic, Latches, Retrace, Shifter, CHARACTER_ROM_SIZE, FIRST_BITS,
};
use crate::crtc;
use crate::monitor::Monitor;
use crate::pcg::Pcg8100;

/// Returns a character generator without contents, which stands for the real one while a state is being restored.
#[cfg(feature = "state")]
fn blank_characters() -> [[u8; CHARACTER_ROM_SIZE]; 2] {
    [[0; CHARACTER_ROM_SIZE]; 2]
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

    /// Returns whether the picture of the frame is complete. This is taken to be at the end of the first horizontal
    /// retrace of the vertical one, since VRTC begins before the last characters are displayed.
    pub fn is_picture_complete(&self) -> bool {
        self.retrace.lines > 0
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
        // place next to the characters.
        if self.latches.hrtc && self.is_retrace_counted && self.retrace.count_character() {
            self.line = crtc.lc;
        }
    }

    /// Resets the counter of dots at the end of each line, once both HRTC and VSP are active.
    ///
    /// A flip-flop notices them on an edge of the character clock, and another one turns them into a short pulse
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

//! The circuits that turn the outputs of the CRT controller into video signals (K88 pp. 252-254 and 260-262).
//!
//! They work like those of the PC-8001 (see `pc8001::video`), with these differences:
//! - A jumper selects signals of 15 or 24 kHz. At 24 kHz, the dot clock is faster, each line of a character takes two
//!   lines of the picture, rows of 20 lines end with 4 blank ones, and VSYNC begins 8 lines earlier.
//! - The characters are loaded at the beginning of their first dot with 80 columns, but a dot later with 40 columns.
//! - The text area is surrounded by a border. The background and the border have a color (port 52).
//! - Black takes the place of all colors from VSYNC to the 40th line of the vertical retrace.
//! - Port 53 hides the text.
//! - The graphics are combined with the text, or are behind it (see [`super::graphics`]).

use super::graphics::{self, Graphics};
use super::memory::Memory;
use crate::circuits::clock::{VideoClock, CPU_EDGE};
use crate::circuits::video::{
    repeat, semigraphic, Latches, Retrace, Shifter, CHARACTER_ROM_SIZE, FIRST_BITS,
};
use crate::clock::{self, Clock};
use crate::crtc::{self, Upd3301};
use crate::monitor::{Monitor, ScanRate};
use crate::pcg::Pcg8100;

/// The clock of the video circuits at 24 kHz. Its crystal is of 21.0526 MHz according to the schematic of the
/// PC-8801mkII (TK2 p. 319), which is 1 / 47.5 ns rounded down. Characters of 8 dots then last for 380 ns, the shortest
/// that NEC allows for its fastest CRT controller (µPD3301-2 data sheet, December 1980, p. 470). See
/// [`ScanRate::dot_frequency`](crate::monitor::ScanRate::dot_frequency) for the first PC-8801.
type HighResolutionVideoClock = Clock<{ clock::period(400_000_000, 19) }>;

/// The clock of the dots, whose crystal depends on the scan rate.
enum DotClock {
    Khz15(VideoClock),
    Khz24(HighResolutionVideoClock),
}

/// The state of the output ports that control the circuits.
#[derive(Clone, Copy, Default)]
pub struct Settings {
    /// Bit 0 of port 30, which selects the width of characters.
    pub has_80_columns: bool,
    /// Bit 1 of port 30 (active low), which selects the source of the color and general purpose attributes.
    pub has_color: bool,
    /// Bit 5 of port 31, which is set for 25 rows at 24 kHz. It removes the blank lines at the end of rows of 20 lines.
    pub has_25_rows: bool,
    /// Bit 3 of port 40, which lets the character clock synchronize with the CRT controller.
    pub is_synchronizing: bool,
    /// Bits 0 to 2 of port 52.
    pub border_color: u8,
    /// Bits 4 to 6 of port 52.
    pub background_color: u8,
    /// Bit 0 of port 53.
    pub is_text_hidden: bool,
    /// The state of the ports that control the graphics.
    pub graphics: graphics::Settings,
}

/// The retrace signals of the CRT controller.
#[derive(Clone, Copy, Default)]
struct Retraces {
    /// The horizontal retrace.
    hrtc: bool,
    /// The vertical retrace.
    vrtc: bool,
}

/// The video circuits, including the clock of the CRT controller.
pub struct Video {
    /// The contents of the character generator ROM.
    pub characters: Box<[u8; CHARACTER_ROM_SIZE]>,
    settings: Settings,
    clock: DotClock,

    /// The number of dots that have elapsed since the last edge of the character clock.
    elapsed_dots: u8,
    /// The number of dots that were sent to the monitor since then. Nothing else depends on them, so this is only done
    /// once the character is over, or before their colors change.
    displayed_dots: u8,
    /// Whether this is the second half of a wide character.
    is_second_half: bool,
    /// Whether a horizontal retrace was in progress on the last edge of the character clock, if the counter
    /// synchronizes with it.
    is_synchronized: bool,
    /// The number of dots that the counter has yet to miss while it is held in reset by the synchronization.
    missed_dots: u8,
    /// The outputs of the CRT controller that are about to be loaded, for a wide character.
    next_character: Option<crtc::Outputs>,

    /// The line counter of the CRT controller (IC44).
    line: u8,
    /// The number of blocks of 4 lines since the beginning of the row, for rows of 20 lines at 24 kHz (IC58).
    row_blocks: u8,
    /// Whether this counter is held in reset, which lasts from the vertical retrace to the end of the horizontal
    /// retrace that precedes the first line (IC66).
    is_row_reset: bool,
    shifter: Shifter,
    latches: Latches,
    retrace: Retrace,
    /// HRTC and VRTC on the last two edges of the character clock, from the last one (IC69). This makes up for the two
    /// characters by which the CRT controller outputs them early.
    delayed: [Retraces; 2],
    /// The circuits that display the graphics RAM.
    pub graphics: Graphics,
    /// The number of dots that remain before the border, which ends at once but begins 2 dots late (IC193 and IC190).
    /// It has no meaning until then.
    dots_before_border: u8,
    /// Whether the outputs are black, from VSYNC to the 40th line of the vertical retrace.
    is_blank: bool,
}

impl Video {
    pub fn new(characters: &[u8; CHARACTER_ROM_SIZE], scan_rate: ScanRate) -> Self {
        Self {
            characters: Box::new(*characters),
            settings: Settings::default(),
            clock: match scan_rate {
                ScanRate::Khz15 => DotClock::Khz15(Default::default()),
                ScanRate::Khz24 => DotClock::Khz24(Default::default()),
            },
            elapsed_dots: 0,
            displayed_dots: 0,
            is_second_half: false,
            is_synchronized: false,
            missed_dots: 0,
            next_character: None,
            line: 0,
            row_blocks: 0,
            is_row_reset: false,
            shifter: Shifter::default(),
            latches: Latches::default(),
            retrace: Retrace::default(),
            delayed: Default::default(),
            graphics: Graphics::new(scan_rate),
            dots_before_border: 0,
            is_blank: false,
        }
    }

    /// Returns whether the picture of the frame is complete (see the same method of the PC-8001).
    pub fn is_picture_complete(&self) -> bool {
        self.retrace.lines > 0
    }

    /// Returns whether the vertical retrace has reached the latches. The rest of the machine only gets this signal from
    /// there (IC42).
    pub fn is_vertical_retrace(&self) -> bool {
        self.latches.vrtc
    }

    /// Changes the settings, which takes effect from the current dot.
    pub fn set_settings(&mut self, settings: Settings, monitor: &mut Monitor) {
        self.display_characters(self.elapsed_dots, monitor);
        self.settings = settings;
        self.graphics.set_settings(settings.graphics);
        self.is_synchronized &= settings.is_synchronizing;
        if self.is_blank_line() {
            self.shifter.load(0);
        }
    }

    /// Changes a color of the palette. A register follows it, so this takes effect from the next dot.
    pub fn set_color(&mut self, number: u8, color: u8, monitor: &mut Monitor) {
        self.display_characters(self.elapsed_dots + 1, monitor);
        self.graphics.palette[usize::from(number)] = color;
    }

    /// Advances by the time between two edges of the CPU clock, along with the CRT controller at the end of each
    /// character.
    ///
    /// Dots last twice as long with 40 columns, but always count as narrow ones here.
    pub fn advance(
        &mut self,
        crtc: &mut Upd3301,
        memory: &Memory,
        pcg: Option<&Pcg8100>,
        monitor: &mut Monitor,
    ) {
        let dots = match &mut self.clock {
            DotClock::Khz15(clock) => clock.advance(CPU_EDGE),
            DotClock::Khz24(clock) => clock.advance(CPU_EDGE),
        } as u8;

        self.elapsed_dots += dots;
        if self.elapsed_dots >= 8 {
            self.display_characters(8, monitor);
            self.elapsed_dots -= 8;
            self.displayed_dots = 0;
            self.end_character(crtc, memory, pcg, monitor.light_pen.clock());
        }
        // The shift register stops along with the counter, which makes the last dot of a wide character last longer.
        let missed_dots = self.missed_dots.min(self.elapsed_dots);
        if missed_dots > 0 {
            self.missed_dots -= missed_dots;
            self.elapsed_dots -= missed_dots;
            let dot = self.shifter.output(0..1, false) as u8;
            self.display(repeat(dot), missed_dots, monitor);
        }
        if self.elapsed_dots > 0 {
            if let Some(character) = self.next_character.take() {
                self.display_characters(1, monitor);
                self.load(&character, pcg);
            }
        }
    }

    /// Displays dots from the shift register up to the given position from the last edge of the character clock.
    fn display_characters(&mut self, end: u8, monitor: &mut Monitor) {
        let dots = self.shifter.output(self.displayed_dots..end, self.settings.has_80_columns);
        self.display(dots, end - self.displayed_dots, monitor);
        self.displayed_dots = end;
    }

    /// Displays a number of dots, given those of the characters, with a byte for each one from the lowest.
    fn display(&mut self, dots: u64, count: u8, monitor: &mut Monitor) {
        let colors = if self.is_blank {
            0
        } else {
            let Latches { vsp, sl12, rvv, csr, .. } = self.latches;
            // Hiding the text leaves the lines of SL12 (p. 253, IC74).
            let is_shown = !self.settings.is_text_hidden;
            let [off, on] =
                [false, true].map(|dot| u64::from((dot && !vsp || csr) && is_shown || sl12));
            let text = (off * FIRST_BITS) ^ (dots * (off ^ on)) | self.graphics.text_dots();
            let text = text ^ (u64::from(rvv && is_shown) * FIRST_BITS);
            let text_color = if self.settings.has_color { self.latches.color } else { 0b111 };
            let background =
                self.graphics.colors().unwrap_or(repeat(self.settings.background_color));
            let colors = (text * u64::from(text_color)) | (background & !(text * 0xFF));

            let border = match self.dots_before_border {
                0..8 => u64::MAX << (8 * self.dots_before_border),
                _ => 0,
            };
            colors & !border | repeat(self.settings.border_color) & border
        };
        monitor.display(&colors.to_le_bytes()[..count.into()], self.retrace.hsync, self.vsync());
        self.dots_before_border = self.dots_before_border.saturating_sub(count);
        self.graphics.skip(count);
    }

    /// Proceeds to the next character that the CRT controller outputs, on an edge of the character clock.
    fn end_character(
        &mut self,
        crtc: &mut Upd3301,
        memory: &Memory,
        pcg: Option<&Pcg8100>,
        light_pen: bool,
    ) {
        let outputs = crtc.outputs();
        let latched = Retraces { hrtc: self.latches.hrtc, vrtc: self.latches.vrtc };
        let is_cpu_allowed = (latched.hrtc || latched.vrtc) && self.dots_before_border == 0;
        // The counter comes first because the latches reach it after its clock. With 40 columns, they only change a dot
        // later, so HSYNC keeps its position.
        if self.latches.hrtc && self.retrace.count_character() {
            self.load_line(outputs.lc);
        }
        if self.settings.has_80_columns {
            self.load(outputs, pcg);
        } else if self.is_second_half {
            self.next_character = Some(outputs.clone());
        }

        let [first, second] = self.delayed;
        self.delayed = [latched, first];
        if !first.hrtc && !first.vrtc {
            self.dots_before_border = u8::MAX;
        } else if !second.hrtc && !second.vrtc {
            self.dots_before_border = 2;
        }
        // The character of the horizontal retrace that sets HRESET (p. 261, IC61 and IC79).
        let reserving_character = match self.clock {
            DotClock::Khz15(_) => 24,
            DotClock::Khz24(_) => 16,
        };
        let timing = graphics::Timing {
            is_line_displayed: !first.hrtc,
            is_line_starting: !first.hrtc && second.hrtc,
            is_line_ending: first.hrtc && !second.hrtc,
            is_vertical_retrace: first.vrtc,
            is_cpu_allowed,
            is_reserving: !self.latches.vrtc && self.retrace.characters == reserving_character,
            is_odd_line: self.line & 1 != 0,
        };
        self.graphics.end_character(&timing, memory);

        self.is_second_half = !self.is_second_half;
        self.synchronize(outputs);
        crtc.tick(light_pen);
    }

    /// Returns the vertical synchronization signal, which lasts for 8 lines from the end of the 16th horizontal retrace
    /// of the vertical one at 15 kHz, and of the 8th one at 24 kHz (p. 261).
    fn vsync(&self) -> bool {
        let first_line = match self.clock {
            DotClock::Khz15(_) => 16,
            DotClock::Khz24(_) => 8,
        };
        self.retrace.lines & 0b0011_1000 == first_line
    }

    /// Latches the line counter at the end of HSYNC, since its pins carry color attributes next to the characters.
    ///
    /// The CRT controller has 4 pins for its line counter, which go back to 0 on the 17th line of a row. Another
    /// counter finds the last 4 lines of a row of 20. It counts the falling edges of LC1, of which there are 5 in such
    /// a row.
    fn load_line(&mut self, line: u8) {
        if self.is_row_reset {
            self.row_blocks = 0;
        } else if self.line & !line & 0b10 != 0 {
            self.row_blocks = (self.row_blocks + 1) % 5;
        }
        self.line = line;
    }

    /// Returns whether the line is one of those after the characters of the row, where the shift register is held in
    /// reset.
    fn is_blank_line(&self) -> bool {
        match self.clock {
            DotClock::Khz15(_) => self.line >= 8,
            DotClock::Khz24(_) => self.row_blocks == 4 && !self.settings.has_25_rows,
        }
    }

    /// Begins to display a character that the CRT controller outputs, with its attributes.
    ///
    /// While both HRTC and VSP are active, which begins after the last character, the shift register is no longer
    /// loaded, and only outputs blank dots. Its color, VSP and SL12 attributes stay those of the last character (p.
    /// 253, IC67, IC43 and IC82), so the lines of SL12 go on until the border.
    fn load(&mut self, crtc: &crtc::Outputs, pcg: Option<&Pcg8100>) {
        // LC0 takes the place of GPA in the color mode.
        let is_semigraphic = if self.settings.has_color { crtc.lc & 1 != 0 } else { crtc.gpa };
        let line = match self.clock {
            DotClock::Khz15(_) => self.line & 0b111,
            DotClock::Khz24(_) => self.line >> 1,
        };
        let is_loading = !(crtc.hrtc && crtc.vsp);
        self.shifter.load(if self.is_blank_line() || !is_loading {
            0
        } else if is_semigraphic {
            semigraphic(crtc.cc, line)
        } else {
            let address = usize::from(crtc.cc) << 3 | usize::from(line);
            match pcg {
                Some(pcg) => pcg.read_character(address, &self.characters),
                None => self.characters[address],
            }
        });

        if crtc.vrtc {
            self.is_row_reset = true;
        } else if self.latches.hrtc && !crtc.hrtc {
            self.is_row_reset = false;
        }
        self.retrace.load(&self.latches, crtc);
        let Latches { color, vsp, sl12, .. } = self.latches;
        self.latches = crtc.into();
        if !is_loading {
            self.latches = Latches { color, vsp, sl12, ..self.latches };
        }
        // Only the 40th line ends the blanking (p. 261, IC41), so the picture stays black if the retrace is shorter.
        self.is_blank |= self.vsync();
        self.is_blank &= self.retrace.lines & 0b0010_1000 != 0b0010_1000;
    }

    /// Resets the counter of dots at the end of each line, like the same circuit of the PC-8001. The pulse lasts for a
    /// dot at 15 kHz, and is taken to last for two at 24 kHz, as the dots are shorter.
    fn synchronize(&mut self, crtc: &crtc::Outputs) {
        let is_retrace = self.settings.is_synchronizing && crtc.vsp && crtc.hrtc;
        if is_retrace && !self.is_synchronized {
            self.is_second_half = false;
            self.missed_dots = match self.clock {
                DotClock::Khz15(_) => 1,
                DotClock::Khz24(_) => 2,
            };
        }
        self.is_synchronized = is_retrace;
    }
}

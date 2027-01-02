//! The circuits that display the graphics RAM (K88 pp. 253-259, 262 and 263).
//!
//! Each of its three planes holds 200 lines of 80 bytes one after the other, with the leftmost dot in the upper bit.
//! Two bits of port 31 select the mode (TK2 pp. 100-102):
//!
//! | Bit 4 | Bit 0 | Dots    | Pages | Colors             |
//! |-------|-------|---------|-------|--------------------|
//! | 1     |       | 640×200 | 1     | 8 from a palette   |
//! | 0     | 1     | 640×200 | 3     | That of the text   |
//! | 0     | 0     | 640×400 | 1     | That of the text   |
//!
//! - **Color:** each plane holds a bit of the number of a color, and the text is in front of the graphics. These are 2
//!   dots to the right of the text, since a flip-flop follows the shift registers, and a register follows the palette
//!   (pp. 256, 258 and 260, IC191, IC192 and IC189).
//! - **200 lines without color:** each plane is a page, and port 53 can hide any of them. Their dots are combined with
//!   those of the text before the reverse attribute, and have its color (pp. 253 and 263). Only the flip-flop delays
//!   them, by a dot.
//! - **400 lines:** the second plane follows the first one. At 15 kHz, this mode is the same as the previous one.
//!
//! At 24 kHz, 200 lines only take every other line of the picture, and the others are blank (pp. 254 and 255). The same
//! was observed on a PC-8801FH, where these lines are black in the color mode, and have the color of the background
//! without color (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/135>,
//! <https://github.com/MiSTer-devel/PC88_MiSTer/pull/149>).
//!
//! # Access from the CPU
//!
//! The display and the CPU cannot use the graphics RAM at the same time. While it is displayed, the CPU is stopped with
//! BUSRQ for as long as it has selected a plane, whatever it accesses (p. 254). It still runs during the vertical
//! retrace, and for 22 characters between two lines at 15 kHz, or 14 characters at 24 kHz. These durations are the same
//! on a PC-8801MA2, where they were measured as 933 and 404 cycles of a clock of 75.89 MHz
//! (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/292>).
//!
//! Bit 4 of port 40 selects the flashing mode, which turns the graphics off while a plane is selected, instead of
//! stopping the CPU.
//!
//! Three details of the schematic are interpreted:
//! - Pin 9 of IC67 is connected to the clock of the flip-flops (p. 254). The CPU would then stop during a part of each
//!   character even if no plane is selected, which is not the case (TK2 p. 104). It must be on the line below, GMODE,
//!   which is active while a plane is selected.
//! - The gate that makes GMRS is drawn as an OR gate (p. 253, IC120), but has the pin numbers of an LS02, whose gates
//!   are NOR. Its input from IC188 is not labeled, and is taken to be the inverted output, since RAS would not precede
//!   CAS otherwise. The clock of the flip-flops of p. 254 then rises along with that of the characters.
//! - Two signals are called LVSP. The one that is active outside of the text area (p. 262, IC52) is taken to lead to
//!   p. 254. The other one (p. 252, IC43) would never let the CPU use the graphics RAM between two lines.

use super::memory::{Memory, PLANE_SIZE};
use crate::circuits::video::{repeat, spread_bits};
use crate::monitor::ScanRate;

/// The state of the output ports that control the graphics.
#[derive(Clone, Copy, Default)]
pub struct Settings {
    /// Bit 3 of port 31, which displays the graphics.
    pub is_on: bool,
    /// Bit 4 of port 31, which selects the color mode.
    pub has_color: bool,
    /// Bit 0 of port 31, which selects 200 lines without color.
    pub has_200_lines: bool,
    /// Bits 1 to 3 of port 53, which hide the planes without color.
    pub hidden_planes: u8,
    /// Bit 4 of port 40, which turns the graphics off while a plane is selected instead of stopping the CPU.
    pub is_flashing: bool,
}

/// The signals that time the graphics, on an edge of the character clock.
pub struct Timing {
    /// Whether the line is displayed.
    pub is_line_displayed: bool,
    /// Whether its first dots are about to be displayed.
    pub is_line_starting: bool,
    /// Whether the line just ended.
    pub is_line_ending: bool,
    /// Whether the vertical retrace is under way.
    pub is_vertical_retrace: bool,
    /// Whether the CPU can access the RAM from now on, if it has selected a plane.
    pub is_cpu_allowed: bool,
    /// Whether the display has to reserve the RAM for the next line from now on (HRESET).
    pub is_reserving: bool,
    /// Whether the line has an odd number in its row.
    pub is_odd_line: bool,
}

/// The circuits that display the graphics RAM.
pub struct Graphics {
    /// The state of the output ports.
    settings: Settings,
    /// The scan rate of the monitor, which a switch selects.
    scan_rate: ScanRate,
    /// The colors of the palette, in the order that [`Monitor`](crate::monitor::Monitor) expects (IC1 and IC2).
    pub palette: [u8; 8],

    /// The address of the next byte of each plane (IC26).
    address: u16,
    /// Whether 16000 bytes were displayed since the vertical retrace, after which the second plane takes the place of
    /// the first one with 400 lines (IC56).
    is_second_half: bool,
    /// The last two bytes that were loaded from each plane (IC5, IC10 and IC17).
    dots: [u16; 3],
    /// The number of dots that were displayed since then.
    position: u8,
    /// Whether the graphics are on (IC66).
    is_displayed: bool,
    /// Whether the line has an odd number in its row.
    is_odd_line: bool,
    /// The planes that are displayed, apart from those that port 53 hides.
    displayed_planes: u8,
    /// The number of dots for which the register that follows the palette stays cleared (IC189).
    cleared_dots: u8,

    /// Whether the display reserves the RAM, before and after each of two flip-flops (IC71, IC71 and IC56).
    is_reserved: [bool; 3],
    /// Whether the CPU can access the RAM if it has selected a plane (IC70).
    is_cpu_allowed: bool,
}

impl Graphics {
    pub fn new(scan_rate: ScanRate) -> Self {
        Self {
            settings: Settings::default(),
            scan_rate,
            palette: [0; 8],
            address: 0,
            is_second_half: false,
            dots: [0; 3],
            position: 0,
            is_displayed: false,
            is_odd_line: false,
            displayed_planes: 0,
            cleared_dots: 0,
            is_reserved: [false; 3],
            is_cpu_allowed: false,
        }
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
        self.update_planes();
    }

    /// Returns whether the CPU has to stop while it has selected a plane.
    pub fn is_requesting_bus(&self) -> bool {
        self.is_reserved[2] && self.is_on(true)
    }

    /// Returns whether the display is connected to the RAM, which the CPU then cannot access through the plane that it
    /// has selected.
    pub fn is_using_ram(&self) -> bool {
        self.is_displayed && !self.is_cpu_allowed
    }

    /// Returns whether the ports turn the graphics on.
    fn is_on(&self, is_plane_selected: bool) -> bool {
        self.settings.is_on && !(is_plane_selected && self.settings.is_flashing)
    }

    /// Returns whether the graphics have 400 lines.
    fn has_400_lines(&self) -> bool {
        self.scan_rate == ScanRate::Khz24
            && !self.settings.has_color
            && !self.settings.has_200_lines
    }

    /// Returns whether the line is one of those between two lines of the graphics.
    fn is_skipped_line(&self) -> bool {
        self.scan_rate == ScanRate::Khz24 && !self.has_400_lines() && self.is_odd_line
    }

    /// Updates the planes that are displayed, and clears the next dots of the others.
    fn update_planes(&mut self) {
        self.displayed_planes = if !self.is_displayed || self.is_skipped_line() {
            0
        } else if self.has_400_lines() {
            1 << u8::from(self.is_second_half)
        } else {
            0b111
        };
        if self.displayed_planes != 0b111 {
            for (plane, dots) in self.dots.iter_mut().enumerate() {
                if self.displayed_planes >> plane & 1 == 0 {
                    *dots &= !(0xFF >> self.position);
                }
            }
        }
    }

    /// Proceeds to the next 8 dots, on an edge of the character clock. Each flip-flop takes the state that its inputs
    /// had before it, except for the first one of the reservation, which a signal sets directly (IC71).
    pub fn end_character(&mut self, timing: &Timing, memory: &Memory) {
        self.dots = self.dots.map(|dots| dots << 8);
        if timing.is_line_displayed && self.is_displayed {
            let address = usize::from(self.address) % PLANE_SIZE;
            for (dots, plane) in self.dots.iter_mut().zip(&memory.planes) {
                *dots |= u16::from(plane[address]);
            }
        }
        self.position = 0;
        if timing.is_line_starting {
            self.cleared_dots = 2;
        }

        if timing.is_vertical_retrace {
            self.address = 0;
            self.is_second_half = false;
        } else if timing.is_line_displayed {
            self.address = self.address.wrapping_add((!self.is_skipped_line()).into());
        } else if self.address & 0b11_1111_1000_0000 == 16000 {
            // The circuit only compares the upper bits of the address (p. 255, IC48).
            self.address = 0;
            self.is_second_half = true;
        }

        self.is_displayed = self.is_on(memory.plane.is_some());
        self.is_cpu_allowed = timing.is_cpu_allowed;
        let [first, second, _] = self.is_reserved;
        self.is_reserved = [first && !timing.is_line_ending || timing.is_reserving, first, second];
        self.is_odd_line = timing.is_odd_line;
        self.update_planes();
    }

    /// Returns the next 8 of the dots that were loaded, with a byte for each one from the lowest, given how many dots
    /// they are late by. Blank ones follow the last byte.
    fn next_dots(&self, dots: u16, delay: u8) -> u64 {
        spread_bits((u32::from(dots) << self.position >> delay) as u8)
    }

    /// Returns which of the next 8 dots belong to the text, with a byte for each one from the lowest.
    pub fn text_dots(&self) -> u64 {
        if self.settings.has_color || self.dots == [0; 3] {
            return 0;
        }
        let pages = (0..3).filter(|plane| self.settings.hidden_planes >> plane & 1 == 0);
        self.next_dots(pages.fold(0, |dots, page| dots | self.dots[page]), 1)
    }

    /// Returns the colors of the next 8 dots in the color mode, with a byte for each one from the lowest.
    pub fn colors(&self) -> Option<u64> {
        if !self.settings.has_color {
            return None;
        }
        if self.displayed_planes == 0 {
            return Some(0);
        }
        let colors = if self.dots == [0; 3] {
            repeat(self.palette[0])
        } else {
            let [blue, red, green] = self.dots.map(|dots| self.next_dots(dots, 2));
            let numbers = (blue | red << 1 | green << 2).to_le_bytes();
            u64::from_le_bytes(numbers.map(|number| self.palette[usize::from(number)]))
        };
        Some(colors & u64::MAX << (8 * self.cleared_dots))
    }

    /// Moves past the given number of dots, once they were displayed.
    pub fn skip(&mut self, count: u8) {
        self.position += count;
        // The register only takes a color again on the clock edge that follows the end of its clear signal.
        self.cleared_dots =
            if self.displayed_planes == 0 { 1 } else { self.cleared_dots.saturating_sub(count) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuits::clock::CPU_EDGE;
    use crate::circuits::video::CHARACTER_ROM_SIZE;
    use crate::clock::SECOND;
    use crate::crtc::Upd3301;
    use crate::monitor::Monitor;
    use crate::pc8801::memory::{BASIC_ROM_SIZE, FOURTH_ROM_SIZE};
    use crate::pc8801::video::{self, Video};
    use crate::pc8801::Roms;
    use test_case::test_case;

    /// Returns an empty memory.
    fn memory() -> Memory {
        Memory::new(&Roms {
            n88_basic: &[0; BASIC_ROM_SIZE],
            fourth_rom: &[0; FOURTH_ROM_SIZE],
            n_basic: &[0; BASIC_ROM_SIZE],
            characters: &[0; CHARACTER_ROM_SIZE],
        })
    }

    /// The CPU can run for 22 characters between two lines at 15 kHz, and for 14 at 24 kHz, as on a PC-8801MA2. It is
    /// not stopped during the vertical retrace, from 4 characters after the latches get VRTC, and not at all if the
    /// horizontal one is too short. Each case has the byte of the screen format that sets the duration of both.
    #[test_case(ScanRate::Khz15, 0xDE, Some(22.0))]
    #[test_case(ScanRate::Khz15, 0xD8, Some(22.0))]
    #[test_case(ScanRate::Khz15, 0xD0, None)]
    #[test_case(ScanRate::Khz24, 0x58, Some(14.0))]
    #[test_case(ScanRate::Khz24, 0x48, None)]
    fn free_time(scan_rate: ScanRate, retraces: u8, expected: Option<f64>) {
        let memory = memory();
        let mut monitor = Monitor::new(scan_rate);
        let mut crtc = Upd3301::default();
        crtc.write(1, 0);
        [0xCE, 0x98, 0x67, retraces, 0x53].into_iter().for_each(|value| crtc.write(0, value));
        let mut video = Video::new(&[0; CHARACTER_ROM_SIZE], scan_rate);
        let graphics = Settings { is_on: true, ..Default::default() };
        video.set_settings(video::Settings { graphics, ..Default::default() }, &mut monitor);

        let to_characters =
            |edges| (edges * CPU_EDGE) as f64 / SECOND as f64 * scan_rate.dot_frequency() / 8.0;
        // Each period of a frame during which the CPU can run, in characters.
        let mut periods = vec![];
        let mut start = 0;
        let mut retrace_start = 0;
        let mut frames = 0;
        let mut is_requesting = false;
        for edge in 0.. {
            let was_vertical_retrace = video.is_vertical_retrace();
            video.advance(&mut crtc, &memory, None, &mut monitor);
            if video.is_vertical_retrace() && !was_vertical_retrace {
                frames += 1;
                retrace_start = edge;
            }
            let was_requesting = is_requesting;
            is_requesting = video.graphics.is_requesting_bus();
            match frames {
                0..2 => continue,
                2 => {}
                _ => break,
            }
            if was_requesting && !is_requesting {
                start = edge;
                if video.is_vertical_retrace() {
                    let characters = to_characters(edge - retrace_start);
                    assert!((characters - 4.0).abs() < 0.4, "{characters} characters");
                }
            } else if is_requesting && !was_requesting {
                periods.push(to_characters(edge - start));
            }
        }
        match expected {
            Some(expected) => {
                // The first line comes after the vertical retrace.
                assert_eq!(200, periods.len());
                for characters in &periods[1..] {
                    assert!((characters - expected).abs() < 0.4, "{characters} characters");
                }
            }
            None => assert!(periods.is_empty()),
        }
    }

    /// A new mode clears the dots that come after the current one, which the flip-flop still holds.
    #[test]
    fn mode_change() {
        let mut graphics = Graphics::new(ScanRate::Khz24);
        let settings = Settings { is_on: true, ..Default::default() };
        graphics.set_settings(settings);
        (graphics.is_displayed, graphics.is_odd_line, graphics.dots[0]) = (true, true, 0xFF);
        graphics.skip(3);
        graphics.set_settings(Settings { has_200_lines: true, ..settings });
        assert_eq!(1, graphics.text_dots());
    }

    /// The address goes back to 0 if a line ends between 16000 and the next multiple of 128.
    #[test_case(15999, false)]
    #[test_case(16000, true)]
    #[test_case(16127, true)]
    #[test_case(16128, false)]
    fn end_address(address: u16, is_over: bool) {
        let mut graphics = Graphics { address, ..Graphics::new(ScanRate::Khz24) };
        let timing = Timing {
            is_line_displayed: false,
            is_line_starting: false,
            is_line_ending: true,
            is_vertical_retrace: false,
            is_cpu_allowed: false,
            is_reserving: false,
            is_odd_line: false,
        };
        graphics.end_character(&timing, &memory());
        assert_eq!(is_over, graphics.is_second_half);
        assert_eq!(if is_over { 0 } else { address }, graphics.address);
    }
}

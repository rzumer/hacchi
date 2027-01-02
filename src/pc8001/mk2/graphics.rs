//! The bitmap graphics of the PC-8001mkII, which appear behind the text. The PC-8001mkIISR has other modes (see
//! [`super::sr`]).
//!
//! The sources are those of the [parent module](super). The graphics RAM holds 200 lines of 80 bytes one after the
//! other, with the leftmost dots in the upper bits (UM pp. 12-7 and 12-8). Port 31 selects one of four modes and
//! a color (UM p. 6-11, K2 pp. 180-181):
//!
//! | Bit 4 | Bit 2 | Dots    | Color of 0 | 1             | 2     | 3        |
//! |-------|-------|---------|------------|---------------|-------|----------|
//! | 0     | 1     | 640×200 | black      | selected      |       |          |
//! | 0     | 0     | 640×200 | selected   | color of text |       |          |
//! | 1     | 0     | 320×200 | black      | red           | green | selected |
//! | 1     | 1     | 320×200 | blue       | magenta       | cyan  | selected |
//!
//! The table in the appendix of the manual (UM p. 付-33) swaps red with green and magenta with cyan, by mistake.
//!
//! The graphics RAM has its own data bus on the board, so reading it takes no time from the DMA of the text. Its chips
//! (µPD416C-3) need 320 ns for each access (1981 NEC Microcomputer Catalog, p. 30), and a byte lasts for 559 ns on the
//! screen, which leaves no time for the CPU between two of them. The CPU therefore stops while graphics are being
//! displayed, as long as the graphics RAM is selected, and only runs during the retraces, as on the PC-8801mkII (TK2
//! p. 104). The gate array that displays the graphics stops it with BUSRQ (PS, IC46). The DMA of the text goes on,
//! since HLDA does not depend on which circuit requested the bus (PS, IC37).
//!
//! The CPU stops again before the end of each horizontal retrace. 内藤時浩 measured on a real machine how many clock
//! cycles fit in it: 44 always do, 45 are doubtful, and 48 never do
//! (<https://codeknowledge.livedoor.blog/archives/29047668.html>). These are taken to be those of the instructions
//! between the OUT that selects the graphics RAM and the one that selects the main RAM, without their WAIT states. The
//! page leaves open whether the latter count, but another one says that four PUSH just fit
//! (<https://codeknowledge.livedoor.blog/archives/26824010.html>), which take 44 clock cycles, or 48 with their WAIT
//! states. This is what happens here if the CPU has 23 of the 32 character clocks of the retrace. On a PC-8801MA2, it
//! has 22 (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/292>).
//!
//! The CPU stops whatever it accesses. POPCOM (June 1983, p. 142) writes that switching to the graphics RAM about
//! halves the speed of the machine. 内藤's sound routine only counts clock cycles in registers, but becomes noisy when
//! it interrupts a program that has the graphics RAM selected
//! (<https://codeknowledge.livedoor.blog/archives/27556477.html>). On the PC-8801MA2, all accesses were measured to
//! slow down.
//!
//! The first dot is aligned with that of the text with 80 columns. A picture made by hacchi with the commands of NEC's
//! example (UM p. 6-2) matches the photograph in the manual to within a dot horizontally and a tenth of a line
//! vertically.
//!
//! The following is assumed:
//! - The 23 character clocks for the CPU begin with the third one after the graphics. On the first PC-8801, the end of
//!   the picture, which three latches delay from HRTC, clears the flip-flop that stops the CPU. The 24th character
//!   clock of HRTC sets it again outside of the vertical retrace, and two other flip-flops delay both by a character
//!   clock each (K88 pp. 252-254, 261 and 262). This leaves 22 to the CPU, as on the PC-8801MA2. The 23rd is taken to
//!   be the last one here, since the first one only depends on the end of the picture. A retrace that ends before the
//!   flip-flop is set again does not stop the CPU, as was seen on the PC-8801MA2.
//! - The graphics in the color of the text are combined with it before the reverse attribute, like the cursor.
//!   A reversed cell then has the selected color where either has a dot, and that of the text elsewhere. The first
//!   PC-8801 (K88 p. 253), a PC-8801FH (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/267>) and the PC-8001mkIISR
//!   in N80SR mode (see [`super::sr`]) work this way, but no source shows it on the PC-8001mkII.
//! - The attributes have no effect on the graphics of the other modes, and a dot of black text hides those of any mode,
//!   as on the first PC-8801 (K88 p. 262).
//! - The graphics fill the part of the screen where the CRT controller displays text, and each of its characters takes
//!   the next byte. A program that sets another format than the 80 characters and 200 lines of N80-BASIC therefore
//!   shifts the lines, or displays the last 384 bytes of the RAM and then the first ones again. The first PC-8801 has
//!   such a counter as well, but starts it again once a line ends at byte 16000 or later (K88 p. 255), so it does not
//!   display the last bytes.
//! - With 40 columns, the text is a dot to the left of the graphics, because its characters are loaded a dot earlier
//!   than with 80, as on the PC-8001. The first PC-8801 loads them a dot later instead (K88 p. 253).
//! - A new value of port 31 takes effect from the current dot. On the first PC-8801, the bit that displays the graphics
//!   goes through a flip-flop with one clock per character (K88 p. 254).

use super::sr::{Display, PLANES};
use crate::circuits::video::spread_bits;
use crate::crtc;
use crate::pc8001::video::{Mixer, Text};
use std::ops::Range;

/// The size of a plane of the graphics RAM. The PC-8001mkII has one, and the PC-8001mkIISR has three.
pub const PLANE_SIZE: usize = 0x4000;
/// The character clocks after the last byte of a line, from 1, for which the CPU can use the graphics RAM.
const CPU_CHARACTERS: Range<u8> = 3..26;

/// The bits of port 31 that control the graphics. Bits 5 to 7 are the selected color, in the order that
/// [`Monitor`](crate::monitor::Monitor) expects.
mod mode {
    /// CLSL, which selects the colors.
    pub const COLOR_SET: u8 = 1 << 2;
    /// GRPH, which displays the graphics.
    pub const DISPLAY: u8 = 1 << 3;
    /// CGMODE, which selects 320 dots with 4 colors.
    pub const FOUR_COLORS: u8 = 1 << 4;
    pub const COLOR_SHIFT: u32 = 5;
}

const BLUE: u8 = 0b001;
const RED: u8 = 0b010;
const MAGENTA: u8 = 0b011;
const GREEN: u8 = 0b100;
const CYAN: u8 = 0b101;

/// The graphics RAM and the circuit that displays it.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Graphics {
    pub planes: Vec<Vec<u8>>,
    /// The value of port 31, whose two lower bits belong to the memory map (see the parent module).
    pub mode: u8,
    /// The address of the next byte to display.
    address: u16,
    /// The byte on the screen, or `None` during the retraces.
    byte: Option<u8>,
    /// HRTC and VRTC on the last two edges of the character clock, from the first one. The CRT controller changes them
    /// two characters early.
    retraces: [(bool, bool); 2],
    /// The number of character clocks that have elapsed since the last byte of the line.
    retrace_characters: u8,
    /// Whether the RAM is reserved for the display, from before the first byte of a line until after its last one.
    is_reserved: bool,
    /// The circuit for the graphics of N80SR mode, which only a PC-8001mkIISR has.
    pub sr: Option<Display>,
}

impl Graphics {
    pub fn new(sr: Option<Display>) -> Self {
        let planes = vec![vec![0; PLANE_SIZE]; if sr.is_some() { PLANES } else { 1 }];
        Self {
            planes,
            mode: 0,
            address: 0,
            byte: None,
            retraces: [(false, false); 2],
            retrace_characters: 0,
            is_reserved: false,
            sr,
        }
    }

    /// Returns whether the graphics are displayed, outside of the retraces.
    pub fn is_on(&self) -> bool {
        self.mode & mode::DISPLAY != 0
    }

    /// Returns whether graphics are displayed or about to be, which stops the CPU while the graphics RAM is selected.
    pub fn is_using_ram(&self) -> bool {
        self.is_on() && self.is_reserved
    }

    /// Returns which of the current 8 dots have the color of the text, and are combined with it. The first dot from the
    /// left is the upper bit.
    fn text_dots(&self) -> u8 {
        let has_text_color = self.mode & (mode::FOUR_COLORS | mode::COLOR_SET) == 0;
        self.byte.filter(|_| self.is_on() && has_text_color).unwrap_or(0)
    }

    /// Returns the colors of the current 8 dots from the left where there is no text, or `None` if no graphics are
    /// displayed. Those of N80SR mode come from [`Display::mix`] instead.
    fn colors(&self) -> Option<[u8; 8]> {
        let byte = self.byte.filter(|_| self.is_on())?;
        let selected = self.mode >> mode::COLOR_SHIFT;
        let has_color_set = self.mode & mode::COLOR_SET != 0;
        Some(if self.mode & mode::FOUR_COLORS != 0 {
            let colors = if has_color_set {
                [BLUE, MAGENTA, CYAN, selected]
            } else {
                [0, RED, GREEN, selected]
            };
            std::array::from_fn(|dot| colors[usize::from(byte >> (6 - dot / 2 * 2) & 0b11)])
        } else {
            // The dots that have the color of the text belong to it (see [`Self::text_dots`]).
            let colors = if has_color_set { [0, selected] } else { [selected; 2] };
            std::array::from_fn(|dot| colors[usize::from(byte >> (7 - dot) & 1)])
        })
    }
}

impl Mixer for Graphics {
    fn load(&mut self, crtc: &crtc::Outputs) {
        let (hrtc, vrtc) = self.retraces[0];
        self.retraces = [self.retraces[1], (crtc.hrtc, crtc.vrtc)];

        let mut address = None;
        if vrtc {
            self.address = 0;
        } else if !hrtc {
            address = Some(usize::from(self.address) % PLANE_SIZE);
            self.address = self.address.wrapping_add(1);
        }
        self.byte = address.map(|address| self.planes[0][address]);
        if let Some(sr) = &mut self.sr {
            sr.load(self.mode, &self.planes, address);
        }

        self.retrace_characters = if hrtc { self.retrace_characters.saturating_add(1) } else { 0 };
        if self.retrace_characters == CPU_CHARACTERS.start {
            self.is_reserved = false;
        } else if self.retrace_characters == CPU_CHARACTERS.end && !vrtc {
            self.is_reserved = true;
        }
    }

    fn mix(&self, text: &Text, displayed_dots: u8) -> u64 {
        if let Some(display) = self.sr.as_ref().filter(|display| display.is_n80sr_mode()) {
            return display.mix(self.mode, text, displayed_dots);
        }
        let Some(behind) = self.colors() else { return text.colors() };
        let shift = 8 * displayed_dots;
        // The graphics in the color of the text are combined with it before the reverse attribute.
        let lit = spread_bits(self.text_dots()) >> shift;
        let dots = if text.is_reversed { text.dots & !lit } else { text.dots | lit };
        let behind = u64::from_le_bytes(behind) >> shift;
        (dots * u64::from(text.color)) | (behind & !(dots * 0xFF))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goes through a line, and returns the character clocks of its horizontal retrace for which the CPU can use the
    /// RAM.
    fn cpu_characters(graphics: &mut Graphics, retrace: u8, vrtc: bool) -> Vec<u8> {
        // The outputs of the CRT controller are two characters ahead of the graphics.
        let mut is_free = |hrtc| {
            graphics.load(&crtc::Outputs { hrtc, vrtc, ..Default::default() });
            !graphics.is_using_ram()
        };
        let characters = (1..=retrace).filter(|character| is_free(*character <= retrace - 2));
        let characters = characters.collect();
        for character in 1..=80 {
            is_free(character > 78);
        }
        characters
    }

    /// The CPU can use the RAM from the third character of a retrace, and until the 26th one of the last horizontal
    /// retrace before the next line that is displayed. It never stops if the horizontal retrace is shorter.
    #[test]
    fn time_for_cpu() {
        let mut graphics = Graphics::new(None);
        graphics.mode = mode::DISPLAY;
        cpu_characters(&mut graphics, 32, false);
        assert_eq!(Vec::from_iter(3..26), cpu_characters(&mut graphics, 32, false));
        assert_eq!(Vec::from_iter(3..=32), cpu_characters(&mut graphics, 32, true));
        assert_eq!(Vec::from_iter(1..=32), cpu_characters(&mut graphics, 32, true));
        assert_eq!(Vec::from_iter(1..26), cpu_characters(&mut graphics, 32, false));
        assert_eq!(Vec::from_iter(3..=25), cpu_characters(&mut graphics, 25, false));
        assert_eq!(Vec::from_iter(1..=25), cpu_characters(&mut graphics, 25, false));
    }
}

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
//! The CPU is taken to stop whatever it accesses. 内藤's sound routine only counts clock cycles in registers, but
//! becomes noisy when it interrupts a program that has the graphics RAM selected
//! (<https://codeknowledge.livedoor.blog/archives/27556477.html>). On the PC-8801MA2, all accesses were measured to
//! slow down.
//!
//! The first dot is aligned with that of the text. A picture made by hacchi with the commands of NEC's example
//! (UM p. 6-2) matches the photograph in the manual to within a dot horizontally and a tenth of a line vertically.
//!
//! The following is assumed:
//! - The 23 character clocks for the CPU are the first ones of the retrace.
//! - The attributes of the text other than its color have no effect on the graphics, and a dot of black text hides them
//!   like any other.
//! - The graphics fill the part of the screen where the CRT controller displays text, and each of its characters takes
//!   the next byte. A program that sets another format than the 80 characters and 200 lines of N80-BASIC therefore
//!   shifts the lines, or displays the last 384 bytes of the RAM and then the first ones again.

use super::sr::{Display, PLANES};
use crate::crtc;

/// The size of a plane of the graphics RAM. The PC-8001mkII has one, and the PC-8001mkIISR has three.
pub const PLANE_SIZE: usize = 0x4000;
/// The number of character clocks for which the CPU can use the graphics RAM in each horizontal retrace.
const CPU_CHARACTERS: u8 = 23;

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
    /// The number of character clocks that have elapsed in the horizontal retrace.
    retrace_characters: u8,
    /// The circuit for the graphics of N80SR mode, which only a PC-8001mkIISR has.
    pub sr: Option<Display>,
}

impl Graphics {
    pub fn new(sr: Option<Display>) -> Self {
        let planes = vec![vec![0; PLANE_SIZE]; if sr.is_some() { PLANES } else { 1 }];
        Self { planes, mode: 0, address: 0, byte: None, retrace_characters: 0, sr }
    }

    /// Returns whether the graphics are displayed, outside of the retraces.
    pub fn is_on(&self) -> bool {
        self.mode & mode::DISPLAY != 0
    }

    /// Returns whether graphics are displayed or about to be, which stops the CPU while the graphics RAM is selected.
    pub fn is_using_ram(&self) -> bool {
        self.is_on() && (self.byte.is_some() || self.retrace_characters > CPU_CHARACTERS)
    }

    /// Proceeds to the next 8 dots, on an edge of the character clock of the CRT controller.
    pub fn load(&mut self, crtc: &crtc::Outputs) {
        let mut address = None;
        if crtc.vrtc {
            self.address = 0;
            self.retrace_characters = 0;
        } else if crtc.hrtc {
            self.retrace_characters = self.retrace_characters.saturating_add(1);
        } else {
            self.retrace_characters = 0;
            address = Some(usize::from(self.address) % PLANE_SIZE);
            self.address = self.address.wrapping_add(1);
        }
        self.byte = address.map(|address| self.planes[0][address]);
        if let Some(sr) = &mut self.sr {
            sr.load(self.mode, &self.planes, address);
        }
    }

    /// Returns the colors of the current 8 dots from the left, given that of the text, or `None` if no graphics are
    /// displayed. Those of N80SR mode come from [`Display::color`] instead.
    pub fn colors(&self, text_color: u8) -> Option<[u8; 8]> {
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
            let colors = if has_color_set { [0, selected] } else { [selected, text_color] };
            std::array::from_fn(|dot| colors[usize::from(byte >> (7 - dot) & 1)])
        })
    }
}

//! What the PC-8001mkIISR adds to the display: the graphics of N80SR mode, with a palette and with layers that take
//! precedence over each other, and characters with hiragana.
//!
//! The sources are those of the [parent module](super), and NEC's N80SR-BASIC Reference Manual (1985), RM below.
//!
//! In N80SR mode, bits 2 and 4 of port 31 select one of these modes (ROM 604E, RM p. 2-187):
//!
//! | Mode | Bit 4 | Bit 2 | Dots    | Pages | Colors              |
//! |------|-------|-------|---------|-------|---------------------|
//! | 0    | 1     | 0     | 640×200 | 1     | 8 from the palette  |
//! | 1    | 0     | 0     | 640×200 | 3     | that of the text    |
//! | 2    | 1     | 1     | 320×200 | 2     | 8 from the palette  |
//! | 3    | 0     | 1     | 320×200 | 6     | that of the text    |
//!
//! With 640 dots, a line takes 80 bytes, and a page fills the planes that it uses. With 320 dots, it takes 40 bytes,
//! and the second half of the pages is at A000 (ROM 7A5C). Bit 3 displays the graphics, as on the PC-8001mkII.
//!
//! **Modes 0 and 2**: a page takes the three planes, which hold bits 0, 1 and 2 of the number of a color. Ports 54-5B
//! give the color of each number, for the graphics only (RM p. 2-31). Bit 3 of port 33 puts the graphics in front of
//! the text, and bit 2 the second page in front of the first (ROM 60D1, RM pp. 1-33 and 2-188). Color 0 is transparent,
//! and the palette gives the color of the dots for which every page has it.
//!
//! **Modes 1 and 3**: each page is a plane, or half of one. All pages and the text are combined into a single picture,
//! which takes the color and the reverse attribute of the text at each position (RM p. 1-34). Bits 5 to 7 of port 31
//! give the color of the background (RM p. 2-29). The priorities have no effect (RM p. 2-187), and neither does the
//! palette, as in the monochrome mode of a PC-8801FH (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/233>). In this
//! mode, the reverse attribute gives the dots of the graphics the color of the background, black text also makes them
//! black, and the background is still displayed while the graphics are off
//! (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/267>).
//!
//! Bit 0 of port 53 hides the text, and the next ones each hide a page, from the first (ROM 6152). In mode 0, BASIC
//! leaves bits 2 to 7 set, so those of the pages that a mode does not have do nothing.
//!
//! Bit 4 of port 33 selects the second set of characters (ROM 1966, RM p. 2-34). It has hiragana instead of katakana at
//! 55 codes, and slightly different drawings of 11 symbols. The characters that are already on the screen change (KK).
//!
//! The following is assumed:
//! - While port 53 hides the text, the cursor and the reverse attribute have no effect in modes 1 and 3, but the
//!   characters still give their color to the graphics. If the graphics are off as well, there is no background. The
//!   other attributes only apply to the text. This is what the MiSTer core of the PC-8801 does since pull request 267,
//!   whose test pictures match a PC-8801FH. The j80 emulator, whose author has a PC-8001mkIISR, also ignores the cursor
//!   and the reverse attribute (<http://upd780c1.g1.xrea.com/pc-8001/note.html>, release 6b2).
//! - In modes 0 and 2, nothing but the text is displayed while bit 3 of port 31 is 0, and a dot of black text hides
//!   what is behind it, like on the PC-8001mkII.
//! - The graphics fill the part of the screen where the CRT controller displays text, like on the PC-8001mkII.
//! - The ports only have these effects in N80SR mode, except for the choice of characters. The other versions of BASIC
//!   have the modes of the PC-8001mkII, with the first plane.
//! - Bit 5 of port 33 has no effect. `CONSOLE` also sets it, but the manual does not mention these values. The ROM with
//!   the characters has 8 KB (µPD2364, IC27, <https://posfie.com/@mucom88/p/eSimK9I?page=9>), so the bit may select its
//!   second half. This one repeats the first, as the documentation of the j80 emulator says (release 6b4).
//! - A reset does not change port 53 nor the palette, which BASIC sets as it starts.

use super::super::graphics::PLANE_SIZE;
use super::{mode, PLANES};
use crate::circuits::video::{double_bits, nonzero_bytes, repeat, spread_bits, FIRST_BITS};
use crate::pc8001::video::Text;

/// The ports of the circuits.
mod port {
    pub const MODE: u8 = 0x33;
    pub const HIDDEN_LAYERS: u8 = 0x53;
    /// The first color of the palette, which the others follow.
    pub const PALETTE: u8 = 0x54;
    pub const LAST_PALETTE: u8 = 0x5B;
}

/// The signals controlled by port 31.
mod graphics_mode {
    pub const HAS_320_DOTS: u8 = 1 << 2;
    pub const DISPLAY: u8 = 1 << 3;
    pub const COLOR: u8 = 1 << 4;
    /// The color of the background, in the order that [`Monitor`](crate::monitor::Monitor) expects.
    pub const BACKGROUND_SHIFT: u32 = 5;
}

/// The circuit that displays the graphics of N80SR mode.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Display {
    /// The last values written to ports 33 and 53.
    pub mode: u8,
    hidden_layers: u8,
    /// The colors of the palette, in the order that [`Monitor`](crate::monitor::Monitor) expects.
    palette: [u8; 8],
    /// What the graphics RAM holds for each of the current 8 dots, with a byte for each one from the lowest, or `None`
    /// during the retraces. Bits 0 to 2 of a byte come from the first half of each plane, and bits 3 to 5 from the
    /// second half, which only has pages with 320 dots.
    dots: Option<u64>,
}

impl Display {
    /// Writes to an I/O port.
    pub fn write_port(&mut self, address: u8, data: u8) {
        match address {
            port::MODE => self.mode = data,
            port::HIDDEN_LAYERS => self.hidden_layers = data,
            port::PALETTE..=port::LAST_PALETTE => {
                self.palette[usize::from(address - port::PALETTE)] = data & 0b111;
            }
            _ => {}
        }
    }

    pub fn is_n80sr_mode(&self) -> bool {
        self.mode & mode::N80SR != 0
    }

    /// Proceeds to the next 8 dots, given the value of port 31, the planes of the graphics RAM, and the number of
    /// characters that precede these dots on the screen, or `None` during the retraces.
    pub fn load(&mut self, graphics_mode: u8, planes: &[Vec<u8>], position: Option<usize>) {
        let has_320_dots = graphics_mode & graphics_mode::HAS_320_DOTS != 0;
        self.dots = position.map(|position| {
            let mut dots = 0;
            for (number, plane) in planes.iter().enumerate() {
                if has_320_dots {
                    for (half, bytes) in plane.chunks(PLANE_SIZE / 2).enumerate() {
                        let bits = double_bits(bytes[position / 2]).to_be_bytes()[position % 2];
                        dots |= spread_bits(bits) << (number + PLANES * half);
                    }
                } else {
                    dots |= spread_bits(plane[position]) << number;
                }
            }
            dots
        });
    }

    /// Returns the colors of the next dots in N80SR mode, with a byte for each one from the lowest, given the value of
    /// port 31, the text, and how many of the 8 dots of the graphics were already displayed.
    pub fn mix(&self, graphics_mode: u8, text: &Text, displayed_dots: u8) -> u64 {
        let has_text = self.hidden_layers & 1 == 0;
        let text_dots = if has_text { text.dots } else { 0 };
        let is_on = graphics_mode & graphics_mode::DISPLAY != 0;
        let has_color = graphics_mode & graphics_mode::COLOR != 0;
        let has_background = is_on || !has_color && has_text;
        let Some(dots) = self.dots.filter(|_| has_background) else {
            return text_dots * u64::from(text.color);
        };
        let dots = if is_on { dots >> (8 * displayed_dots) } else { 0 };
        let hidden_pages = self.hidden_layers >> 1;

        if !has_color {
            let lit = nonzero_bytes(dots & repeat(!hidden_pages));
            let is_reversed = text.is_reversed && has_text;
            let lit = if is_reversed { text_dots & !lit } else { text_dots | lit };
            let background = graphics_mode >> graphics_mode::BACKGROUND_SHIFT;
            return (lit * u64::from(text.color)) | ((lit ^ FIRST_BITS) * u64::from(background));
        }
        let page = |number: u32| {
            let is_hidden = hidden_pages >> number & 1 != 0;
            if is_hidden {
                0
            } else {
                dots >> (PLANES as u32 * number) & repeat(0b111)
            }
        };
        let (front, back) = if self.mode & mode::SECOND_PAGE_IN_FRONT == 0 {
            (page(0), page(1))
        } else {
            (page(1), page(0))
        };
        let numbers = front | back & !(nonzero_bytes(front) * 0xFF);
        let has_graphics_in_front = self.mode & mode::GRAPHICS_IN_FRONT != 0;
        let text_dots =
            if has_graphics_in_front { text_dots & !nonzero_bytes(numbers) } else { text_dots };
        let colors = numbers.to_le_bytes().map(|number| self.palette[usize::from(number & 0b111)]);
        (text_dots * u64::from(text.color)) | (u64::from_le_bytes(colors) & !(text_dots * 0xFF))
    }
}

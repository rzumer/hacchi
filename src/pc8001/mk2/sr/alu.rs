//! The circuit that lets the CPU use the three planes of the graphics RAM at the same address at once, which magazines
//! call the ALU.
//!
//! The PC-8801mkIISR has the same one (KK, see the [parent module](super)), but another port turns it on. Its
//! operations come from PC-8801mkIISR テクニカルメモ (pp. 90-93 and 157). The ROM of the PC-8001mkIISR uses all of them at
//! the addresses below, except for the copies from one plane to another. Those at 6000-7FFF are in the graphics
//! routines.
//!
//! Bit 6 of port 33 turns the circuit on (ROM 607C). Bit 7 of port 35 then gives the CPU access to the graphics RAM
//! through it, or to the main RAM if it is 0, instead of ports 5C to 5F. It works in every mode (KK).
//!
//! Reads give a 1 for each dot whose color is the number in bits 0 to 2 of port 35, whatever the palette (ROM 7E4F).
//! The circuit also keeps the bytes of the three planes. What writes do depends on bits 4 and 5 of this port:
//!
//! | Bit 5 | Bit 4 | Effect of writes                                                         |
//! |-------|-------|--------------------------------------------------------------------------|
//! | 0     | 0     | port 34 changes the dots for which the byte from the CPU has a 1         |
//! | 0     | 1     | the bytes of the last read replace those of the three planes (ROM 60A0)  |
//! | 1     | 0     | the byte of the second plane in the last read replaces that of the first |
//! | 1     | 1     | the byte of the first plane in the last read replaces that of the second |
//!
//! Port 34 has two bits for each plane, *n* and *n* + 4 (ROM 69AF):
//!
//! | Bit *n* + 4 | Bit *n* | Effect on the dots |
//! |-------------|---------|--------------------|
//! | 0           | 0       | cleared            |
//! | 0           | 1       | set                |
//! | 1           | 0       | inverted           |
//! | 1           | 1       | none               |
//!
//! The following is assumed:
//! - Ports 5C to 5F still work while the circuit is on, and the plane that they select is there again once it is off.
//!   On a PC-8801FH, they have no effect, and the main RAM is selected afterwards
//!   (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/232>). The author of the j80 emulator, who has a PC-8001mkIISR,
//!   went back on using the logic of the PC-8801 for it (<http://upd780c1.g1.xrea.com/pc-8001/note.html>, release 6b2).
//! - While the circuit is on, the display never stops the CPU. Accesses to the graphics RAM have the WAIT states of the
//!   high speed instead, even with DIP switch 5 on. This is what was measured on a PC-8801FH at its standard speed
//!   (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/91> and 93).
//! - A reset turns the circuit off, but keeps ports 34 and 35.

use super::super::graphics::PLANE_SIZE;
use super::super::LOWER_RAM_SIZE;
use super::PLANES;
use crate::cpu::io::Outputs;

/// The ports of the circuit, besides port 33.
mod port {
    pub const OPERATIONS: u8 = 0x34;
    pub const MODE: u8 = 0x35;
}

/// The bits of port 35. Bits 0 to 2 are the color that reads look for.
mod mode {
    pub const WRITE_SHIFT: u32 = 4;
    pub const GRAPHICS_RAM: u8 = 1 << 7;
}

#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Alu {
    /// The last values written to ports 34 and 35.
    operations: u8,
    mode: u8,
    /// The byte of each plane at the last address that the CPU has read.
    latches: [u8; PLANES],
    /// Whether the current write cycle has already changed the planes.
    has_written: bool,
}

impl Alu {
    /// Writes to an I/O port.
    pub fn write_port(&mut self, address: u8, data: u8) {
        match address {
            port::OPERATIONS => self.operations = data,
            port::MODE => self.mode = data,
            _ => {}
        }
    }

    /// Returns whether the CPU uses the graphics RAM instead of the main RAM, while the circuit is on.
    pub fn is_graphics_ram_selected(&self) -> bool {
        self.mode & mode::GRAPHICS_RAM != 0
    }

    /// Returns the byte that the CPU reads from the given offset in the planes, or `None` if it uses the main RAM.
    pub fn read(&self, planes: &[Vec<u8>], offset: usize) -> Option<u8> {
        self.is_graphics_ram_selected().then(|| {
            planes.iter().enumerate().fold(0xFF, |dots, (number, plane)| {
                let is_set = self.mode >> number & 1 != 0;
                dots & if is_set { plane[offset] } else { !plane[offset] }
            })
        })
    }

    /// Updates the circuit on a rising edge of the CPU clock while it is on, given the outputs that the CPU had before
    /// it.
    pub fn rising_edge(&mut self, cpu: &Outputs, planes: &[Vec<u8>]) {
        // Between two accesses, MREQ is inactive on at least one of these edges.
        self.has_written &= cpu.mreq;
        let offset = usize::from(cpu.address).wrapping_sub(LOWER_RAM_SIZE);
        let is_reading = cpu.mreq && cpu.rd && offset < PLANE_SIZE;
        if is_reading && self.is_graphics_ram_selected() {
            self.latches = std::array::from_fn(|number| planes[number][offset]);
        }
    }

    /// Writes to the planes at the given offset, given the byte from the CPU, unless it uses the main RAM. Returns
    /// whether it uses the planes. This only has an effect once in each write cycle, as it can invert the dots.
    pub fn write(&mut self, planes: &mut [Vec<u8>], offset: usize, dots: u8) -> bool {
        if !self.is_graphics_ram_selected() {
            return false;
        }
        if std::mem::replace(&mut self.has_written, true) {
            return true;
        }
        let [first, second, _] = self.latches;
        match self.mode >> mode::WRITE_SHIFT & 0b11 {
            0b00 => {
                for (number, plane) in planes.iter_mut().enumerate() {
                    let byte = &mut plane[offset];
                    match self.operations >> number & 0b1_0001 {
                        0b0_0000 => *byte &= !dots,
                        0b0_0001 => *byte |= dots,
                        0b1_0000 => *byte ^= dots,
                        _ => {}
                    }
                }
            }
            0b01 => {
                for (plane, latch) in planes.iter_mut().zip(self.latches) {
                    plane[offset] = latch;
                }
            }
            0b10 => planes[0][offset] = second,
            _ => planes[1][offset] = first,
        }
        true
    }
}

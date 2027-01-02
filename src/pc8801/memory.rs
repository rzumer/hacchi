//! The memory map (K88 pp. 236-241).
//!
//! | Addresses | Reads | Writes |
//! |-----------|-------|--------|
//! | 0000-7FFF | The ROM of N88-BASIC or of N-BASIC, or the main RAM | The main RAM |
//! | 6000-7FFF | The 4th ROM, if it is selected in place of the end of the ROM of N88-BASIC | The main RAM |
//! | 8000-83FF | A window on the main RAM while the ROM of N88-BASIC is selected, or the main RAM | Same as reads |
//! | 8400-BFFF | The main RAM | The main RAM |
//! | C000-FFFF | The main RAM, or a plane of the graphics RAM | Same as reads |

use super::{Basic, Roms};
use crate::circuits::bus::FLOATING_BUS;

/// The size of the ROM of each BASIC.
pub const BASIC_ROM_SIZE: usize = 0x8000;
/// The size of the 4th ROM.
pub const FOURTH_ROM_SIZE: usize = 0x2000;

/// The bits of an address that are set within the 4th ROM, among those below 8000.
const FOURTH_ROM: u16 = 0x6000;
/// The addresses of the window.
const WINDOW: std::ops::Range<u16> = 0x8000..0x8400;
/// The address of the graphics RAM.
const GRAPHICS_RAM: u16 = 0xC000;
/// The size of a plane of the graphics RAM.
pub const PLANE_SIZE: usize = 0x4000;

/// The memory, with the signals that select it.
pub struct Memory {
    n88_basic: Box<[u8; BASIC_ROM_SIZE]>,
    fourth_rom: Box<[u8; FOURTH_ROM_SIZE]>,
    n_basic: Box<[u8; BASIC_ROM_SIZE]>,
    /// The main RAM of 64 KB.
    ram: Vec<u8>,
    /// The planes of the graphics RAM: blue, red and green.
    pub planes: [Box<[u8; PLANE_SIZE]>; 3],

    /// The ROM that is selected (RMODE, bit 2 of port 31).
    pub basic: Basic,
    /// Whether the main RAM takes the place of the ROMs for reads (MMODE, bit 1 of port 31).
    pub is_ram_selected: bool,
    /// Whether the 4th ROM is selected (bit 0 of port 71, active low).
    pub is_fourth_rom_selected: bool,
    /// The page of 256 bytes where the window begins (IC117 and IC131, at port 70).
    pub window_page: u8,
    /// The plane of the graphics RAM that takes the place of the main RAM for the CPU, if any (IC35).
    pub plane: Option<usize>,
}

impl Memory {
    pub fn new(roms: &Roms) -> Self {
        Self {
            n88_basic: Box::new(*roms.n88_basic),
            fourth_rom: Box::new(*roms.fourth_rom),
            n_basic: Box::new(*roms.n_basic),
            ram: vec![0; 0x1_0000],
            planes: [(); 3].map(|()| Box::new([0; PLANE_SIZE])),
            basic: Basic::N88,
            is_ram_selected: false,
            is_fourth_rom_selected: false,
            window_page: 0,
            plane: None,
        }
    }

    /// Selects the ROM of N88-BASIC, the main RAM and the first page of the window, as a reset does.
    pub fn reset(&mut self) {
        self.basic = Basic::N88;
        self.is_ram_selected = false;
        self.is_fourth_rom_selected = false;
        self.window_page = 0;
        self.plane = None;
    }

    /// Returns whether an address selects the 4th ROM. Its select signal ignores A15, as well as the signals that tell
    /// a memory cycle from an I/O cycle and the RAM from the ROMs, which only keep the ROM from driving the data bus
    /// (pp. 238-239).
    pub fn is_fourth_rom_addressed(&self, address: u16) -> bool {
        self.is_fourth_rom_selected
            && self.basic == Basic::N88
            && address & FOURTH_ROM == FOURTH_ROM
    }

    /// Returns the plane of the graphics RAM that the CPU accesses at an address, if any.
    pub fn plane_at(&self, address: u16) -> Option<usize> {
        self.plane.filter(|_| address >= GRAPHICS_RAM)
    }

    /// Returns the value that the CPU reads at an address.
    pub fn read(&self, address: u16) -> u8 {
        if usize::from(address) < BASIC_ROM_SIZE && !self.is_ram_selected {
            return if self.is_fourth_rom_addressed(address) {
                self.fourth_rom[usize::from(address) % FOURTH_ROM_SIZE]
            } else {
                match self.basic {
                    Basic::N88 => self.n88_basic[usize::from(address)],
                    Basic::N => self.n_basic[usize::from(address)],
                }
            };
        }
        match self.plane_at(address) {
            Some(plane) => self.planes[plane][usize::from(address - GRAPHICS_RAM)],
            None => self.ram[self.ram_address(address)],
        }
    }

    /// Writes a value from the CPU at an address. The RAM takes the writes below 8000 even while a ROM is selected, and
    /// the selected plane takes those from C000 on.
    pub fn write(&mut self, address: u16, value: u8) {
        match self.plane_at(address) {
            Some(plane) => self.planes[plane][usize::from(address - GRAPHICS_RAM)] = value,
            None => {
                let address = self.ram_address(address);
                self.ram[address] = value;
            }
        }
    }

    /// Returns the value that the DMA controller reads at an address.
    ///
    /// The AEN output of the controller disables the graphics RAM (p. 239). The window and the ROMs of BASIC need the
    /// MREQ signal of the CPU, which has released the bus (pp. 237-238), unlike the 4th ROM and the main RAM.
    pub fn read_dma(&self, address: u16) -> u8 {
        let is_rom = usize::from(address) < BASIC_ROM_SIZE && !self.is_ram_selected;
        if !is_rom {
            self.ram[usize::from(address)]
        } else if self.is_fourth_rom_addressed(address) {
            self.fourth_rom[usize::from(address) % FOURTH_ROM_SIZE]
        } else {
            FLOATING_BUS
        }
    }

    /// Returns the address in the main RAM of an address of the CPU, which the window changes. An adder takes the upper
    /// byte of the address without its first bit, and the page of the window (IC147 and IC159).
    fn ram_address(&self, address: u16) -> usize {
        let has_window = self.basic == Basic::N88 && !self.is_ram_selected;
        if has_window && WINDOW.contains(&address) {
            let offset = address - WINDOW.start;
            usize::from((u16::from(self.window_page) << 8).wrapping_add(offset))
        } else {
            usize::from(address)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuits::video::CHARACTER_ROM_SIZE;

    fn memory() -> Memory {
        Memory::new(&Roms {
            n88_basic: &[0x88; BASIC_ROM_SIZE],
            fourth_rom: &[0x44; FOURTH_ROM_SIZE],
            n_basic: &[0x80; BASIC_ROM_SIZE],
            characters: &[0; CHARACTER_ROM_SIZE],
        })
    }

    /// The ROMs and the RAM that the CPU reads, and that the DMA controller reads, in each mode.
    #[test]
    fn roms() {
        let mut memory = memory();
        memory.ram[..0x8000].fill(0x11);
        let values = |memory: &Memory| {
            [0x0000, 0x5FFF, 0x6000, 0x7FFF]
                .map(|address| (memory.read(address), memory.read_dma(address)))
        };
        let n88 = (0x88, FLOATING_BUS);
        assert_eq!([n88; 4], values(&memory));
        memory.is_fourth_rom_selected = true;
        assert_eq!([n88, n88, (0x44, 0x44), (0x44, 0x44)], values(&memory));
        memory.is_ram_selected = true;
        assert_eq!([(0x11, 0x11); 4], values(&memory));
        memory.is_ram_selected = false;
        memory.basic = Basic::N;
        assert_eq!([(0x80, FLOATING_BUS); 4], values(&memory));
    }

    /// The CPU writes to the RAM under the ROMs.
    #[test]
    fn writes_below_roms() {
        let mut memory = memory();
        memory.write(0x0000, 0x12);
        memory.write(0x7FFF, 0x34);
        assert_eq!((0x88, 0x88), (memory.read(0x0000), memory.read(0x7FFF)));
        memory.is_ram_selected = true;
        assert_eq!((0x12, 0x34), (memory.read(0x0000), memory.read(0x7FFF)));
    }

    /// The window shows 1 KB from any page of the main RAM, including past its end. It only exists in the mode of
    /// N88-BASIC.
    #[test]
    fn window() {
        let mut memory = memory();
        for page in 0..0x100 {
            memory.ram[page << 8] = page as u8;
        }
        memory.window_page = 0xFE;
        let values = |memory: &Memory| {
            [0x8000, 0x8100, 0x8200, 0x8300, 0x8400].map(|address| memory.read(address))
        };
        assert_eq!([0xFE, 0xFF, 0x00, 0x01, 0x84], values(&memory));
        assert_eq!(0x80, memory.read_dma(0x8000));
        memory.write(0x8201, 0x55);
        assert_eq!(0x55, memory.ram[0x0001]);

        let main_ram = [0x80, 0x81, 0x82, 0x83, 0x84];
        memory.is_ram_selected = true;
        assert_eq!(main_ram, values(&memory));
        memory.is_ram_selected = false;
        memory.basic = Basic::N;
        assert_eq!(main_ram, values(&memory));
    }

    /// A plane takes the place of the main RAM for the CPU, but not for the DMA controller.
    #[test]
    fn planes() {
        let mut memory = memory();
        for (plane, value) in [(None, 1), (Some(0), 2), (Some(1), 3), (Some(2), 4)] {
            memory.plane = plane;
            memory.write(0xC000, value);
            memory.write(0xBFFF, value);
        }
        for (plane, value) in [(None, 1), (Some(0), 2), (Some(1), 3), (Some(2), 4)] {
            memory.plane = plane;
            assert_eq!((value, 4), (memory.read(0xC000), memory.read(0xBFFF)));
            assert_eq!(1, memory.read_dma(0xC000));
        }
    }

    /// The select signal of the 4th ROM repeats in the upper half of the addresses.
    #[test]
    fn fourth_rom_select() {
        let mut memory = memory();
        assert!(!memory.is_fourth_rom_addressed(0x6000));
        memory.is_fourth_rom_selected = true;
        for address in [0x6000, 0x7FFF, 0xE000, 0xFFFF] {
            assert!(memory.is_fourth_rom_addressed(address));
        }
        for address in [0x0000, 0x5FFF, 0x8000, 0xDFFF] {
            assert!(!memory.is_fourth_rom_addressed(address));
        }
        memory.basic = Basic::N;
        assert!(!memory.is_fourth_rom_addressed(0x6000));
    }
}

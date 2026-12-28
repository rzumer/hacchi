//! The memory of the board (schematic, p. 3).

use super::{Ram, ROM_SIZE, ROM_SOCKETS};

/// The ROM sockets (IC10 to IC13), which take up the lower half of the memory map, and the banks of RAM (RAM1-8 and
/// RAM9-16), which take up the upper half. The sockets of the first bank are empty unless the machine has 32 KB.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Memory {
    /// The contents of the ROMs, which are not part of a saved state.
    #[cfg_attr(feature = "state", serde(skip))]
    pub roms: [Option<Box<[u8; ROM_SIZE]>>; ROM_SOCKETS],
    /// The contents of the RAM, whose last byte is at FFFF.
    ram: Vec<u8>,
}

impl Memory {
    /// Returns a memory with the given contents in its ROM sockets, and with RAM that is filled with zeros.
    ///
    /// On a real machine, RAM holds a pattern of 00 and FF at power-on, which some programs saved on tape still have in
    /// the parts that they do not use. Both values alternate there by byte or in blocks of 64 bytes, but not in the
    /// same way on every tape. The main RAM of a PC-8801FH repeats 00 00 FF FF FF FF 00 00
    /// (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/128>). No dump of a machine of the PC-8001 series was found.
    pub fn new(roms: [Option<&[u8; ROM_SIZE]>; ROM_SOCKETS], ram: Ram) -> Self {
        let size = match ram {
            Ram::Kb16 => 0x4000,
            Ram::Kb32 => 0x8000,
        };
        Self { roms: roms.map(|rom| rom.map(|rom| Box::new(*rom))), ram: vec![0; size] }
    }

    /// Returns the byte at the given address, or nothing if its socket is empty.
    pub fn read(&self, address: u16) -> Option<u8> {
        let address = usize::from(address);
        match self.roms.get(address / ROM_SIZE) {
            Some(rom) => rom.as_ref().map(|rom| rom[address % ROM_SIZE]),
            None => self.ram.get((address + self.ram.len()).wrapping_sub(0x1_0000)).copied(),
        }
    }

    /// Writes a byte at the given address, which has no effect on ROMs and on empty sockets.
    pub fn write(&mut self, address: u16, value: u8) {
        let offset = (usize::from(address) + self.ram.len()).wrapping_sub(0x1_0000);
        if let Some(byte) = self.ram.get_mut(offset) {
            *byte = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each socket and bank answers at its own addresses.
    #[test]
    fn map() {
        let roms = [1, 2, 3, 4].map(|value| [value; ROM_SIZE]);
        let mut memory = Memory::new(roms.each_ref().map(Some), Ram::Kb32);
        for (address, value) in [(0x8000, 5), (0xBFFF, 6), (0xC000, 7), (0xFFFF, 8)] {
            memory.write(address, value);
        }
        #[rustfmt::skip]
        let expected = [
            (0x0000, 1), (0x1FFF, 1), (0x2000, 2), (0x3FFF, 2), (0x4000, 3), (0x5FFF, 3), (0x6000, 4), (0x7FFF, 4),
            (0x8000, 5), (0x8001, 0), (0xBFFF, 6), (0xC000, 7), (0xFFFF, 8),
        ];
        for (address, value) in expected {
            assert_eq!(Some(value), memory.read(address), "{address:04X}");
        }
    }

    /// Writing to a ROM has no effect, nor does writing to the bank of RAM that the base model does not have.
    #[test]
    fn write_protection() {
        let mut memory = Memory::new([Some(&[1; ROM_SIZE]), None, None, None], Ram::Kb16);
        for address in [0x0000, 0x2000, 0x8000, 0xBFFF] {
            memory.write(address, 0xAA);
        }
        assert_eq!(Some(1), memory.read(0x0000));
        for address in [0x2000, 0x7FFF, 0x8000, 0xBFFF] {
            assert_eq!(None, memory.read(address), "{address:04X}");
        }
        assert_eq!(Some(0), memory.read(0xC000));
    }
}

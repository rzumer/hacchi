//! The memory of the board (schematic, p. 3).

use super::{Ram, ROM_SIZE, ROM_SOCKETS};

/// The size of a bank of RAM in bytes, which has 8 chips of 16 kbit.
const RAM_SIZE: usize = 0x4000;
const RAM_BANKS: usize = 2;

/// The ROM sockets (IC10 to IC13), which take up the lower half of the memory map, and the banks of RAM (RAM1-8 and
/// RAM9-16), which take up the upper half. The sockets of the first bank are empty unless the machine has 32 KB.
#[derive(Default)]
pub struct Memory {
    pub roms: [Option<Box<[u8; ROM_SIZE]>>; ROM_SOCKETS],
    ram: [Option<Box<[u8; RAM_SIZE]>>; RAM_BANKS],
}

impl Memory {
    /// Returns a memory with the given contents in its ROM sockets, and with RAM that is filled with zeros.
    pub fn new(roms: [Option<&[u8; ROM_SIZE]>; ROM_SOCKETS], ram: Ram) -> Self {
        let bank = || Some(Box::new([0; RAM_SIZE]));
        Self {
            roms: roms.map(|rom| rom.map(|rom| Box::new(*rom))),
            ram: match ram {
                Ram::Kb16 => [None, bank()],
                Ram::Kb32 => [bank(), bank()],
            },
        }
    }

    /// Returns the byte at the given address, or nothing if its socket is empty.
    pub fn read(&self, address: u16) -> Option<u8> {
        let address = usize::from(address);
        if address < ROM_SOCKETS * ROM_SIZE {
            let rom = self.roms[address / ROM_SIZE].as_ref();
            rom.map(|rom| rom[address % ROM_SIZE])
        } else {
            let bank = self.ram[address / RAM_SIZE % RAM_BANKS].as_ref();
            bank.map(|bank| bank[address % RAM_SIZE])
        }
    }

    /// Writes a byte at the given address, which has no effect on ROMs and on empty sockets.
    pub fn write(&mut self, address: u16, value: u8) {
        let address = usize::from(address);
        if address >= ROM_SOCKETS * ROM_SIZE {
            if let Some(bank) = &mut self.ram[address / RAM_SIZE % RAM_BANKS] {
                bank[address % RAM_SIZE] = value;
            }
        }
    }
}

#[cfg(feature = "state")]
impl Memory {
    /// Returns the contents of the RAM, one bank after the other in the order of their addresses.
    pub fn ram_contents(&self) -> Vec<u8> {
        self.ram.iter().flatten().flat_map(|bank| bank.to_vec()).collect()
    }

    /// Sets the contents of the RAM, in the order of [`Self::ram_contents`]. What is missing is filled with zeros.
    pub fn set_ram_contents(&mut self, contents: &[u8]) {
        let mut banks = contents.as_chunks::<RAM_SIZE>().0.iter();
        for bank in self.ram.iter_mut().flatten() {
            bank.copy_from_slice(banks.next().unwrap_or(&[0; RAM_SIZE]));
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

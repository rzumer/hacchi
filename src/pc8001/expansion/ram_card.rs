//! The PC-8012-02, NEC's card of 32 KB of RAM for the slots of the PC-8012 and the PC-8013, which the PC-8001mkII and
//! the PC-8801 also take.
//!
//! NEC describes it for the PC-8001mkII (User's Manual, p. 12-4, figures 12.5 and 12.6):
//! - Its RAM takes the place of the ROM at 0000-7FFF, in banks of 32 KB.
//! - Writing port E2 selects the banks: bit n lets bank n be read, and bit n + 4 lets it be written. 00 gives the
//!   ROM, 11 bank 0 and 22 bank 1, both readable and writable.
//! - Jumper SW1 chooses the bank of the card for reads, and SW2 for writes.
//!
//! Each card therefore keeps whether it can be read and whether it can be written. Enri's page on the PC-8012 adds what
//! NEC does not give:
//! - Two flip-flops of a 74LS74 keep them. A reset leaves reads off and writes on, so that writes to 0000-7FFF land in
//!   every bank at once, and reads come from ROM.
//! - Reading port E2 gives the inverted output of the flip-flop for reads on the bit of each bank, 0 for the one that
//!   is read. Each card is taken to drive the other bits high, as they read when no card answers.
//!
//! NEC has the larger PC-8801-02 forbid reads of port E2 with a jumper in a PC-8001mkII, whose own register of bank 0
//! answers them (p. 12-5). It does not ask the same of the PC-8012-02, which may mean that this card does not answer
//! them, against Enri. No other source settles it.
//!
//! While a card can be read, it drives ROMKILL, which turns the four ROM sockets of the PC-8001 off through ROMDS0-3,
//! and answers the reads of 0000-7FFF itself. No source shows how the backplane turns that signal of its slots into
//! those of the bus, which is the only way that the ROM can stay silent (MK2UM p. 13-15 gives ROMKILL as a slot
//! signal).

use super::BusOutputs;

/// The size of the RAM of a card.
const RAM_SIZE: usize = 0x8000;
/// The port that selects the banks.
const BANK_PORT: u8 = 0xE2;
/// The number of banks that port E2 selects.
pub const BANKS: u8 = 4;

/// The jumpers of a PC-8012-02, which choose its bank for reads and for writes, from 0 to 3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct RamCard {
    pub read_bank: u8,
    pub write_bank: u8,
}

impl RamCard {
    /// Returns a card whose jumpers both select the given bank.
    pub fn bank(bank: u8) -> Self {
        Self { read_bank: bank, write_bank: bank }
    }
}

/// A PC-8012-02 in a slot.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct RamCardSlot {
    pub jumpers: RamCard,
    ram: Vec<u8>,
    is_readable: bool,
    is_writable: bool,
}

/// Returns the jumpers of the cards in a number of slots, of which the cards fill the first ones.
#[cfg(feature = "state")]
pub(super) fn jumpers<const SLOTS: usize>(cards: &[RamCardSlot]) -> [Option<RamCard>; SLOTS] {
    std::array::from_fn(|slot| cards.get(slot).map(|card| card.jumpers))
}

impl RamCardSlot {
    pub fn new(jumpers: RamCard) -> Self {
        assert!(jumpers.read_bank < BANKS && jumpers.write_bank < BANKS, "a card has 4 banks");
        Self { jumpers, ram: vec![0; RAM_SIZE], is_readable: false, is_writable: true }
    }

    /// Returns whether the card drives ROMKILL.
    pub fn is_rom_killed(&self) -> bool {
        self.is_readable
    }

    /// Updates the card after an edge of the clock, given the state of the bus and the one after the previous edge.
    /// Returns the value that it drives on the data bus, if any.
    pub fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        if bus.is_io_read() && bus.port() == BANK_PORT {
            return Some(!(u8::from(self.is_readable) << self.jumpers.read_bank));
        }
        if bus.reset {
            (self.is_readable, self.is_writable) = (false, true);
        }
        if let Some((BANK_PORT, data)) = bus.ended_io_write(previous) {
            self.is_readable = data & 1 << self.jumpers.read_bank != 0;
            self.is_writable = data & 1 << (self.jumpers.write_bank + 4) != 0;
        }

        let address = usize::from(bus.address);
        if !bus.mreq || address >= RAM_SIZE {
            return None;
        }
        if bus.wr && self.is_writable {
            self.ram[address] = bus.data;
        }
        (bus.rd && self.is_readable).then(|| self.ram[address])
    }
}

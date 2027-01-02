//! NEC's RAM cards for the slots of the PC-8012, of the PC-8013 and of the PC-8001mkII: the PC-8012-02 of 32 KB and the
//! PC-8801-02 of 128 KB. The PC-8801 also takes them.
//!
//! Their RAM takes the place of the ROM at 0000-7FFF, in banks of 32 KB. They are described in these books:
//! - UM: PC-8001mkII User's Manual (NEC, 1983), pp. 12-3 to 12-6.
//! - TK2: PC-Techknow 8801mkII (System Soft, 1985), pp. 27 to 29. It has the PC-8801-02N, whose ports are the same.
//!
//! Port E2 selects the bank of a **PC-8012-02**: bit n lets bank n be read, and bit n + 4 lets it be written. 00 gives
//! the ROM, 11 bank 0 and 22 bank 1, both readable and writable. Jumper SW1 chooses the bank of the card for reads, and
//! SW2 for writes.
//!
//! A **PC-8801-02** has 4 banks. Bits 0 and 1 of port E3 select one, and bits 2 and 3 select the card, whose jumper
//! JSW1 gives it a number. Bits 0 and 4 of port E2 let this bank be read and written, so a PC-8012-02 next to such
//! a card must be in one of the banks 1 to 3.
//!
//! Reading port E2 gives the bits of the banks inverted, and 1 on the others. A PC-8012-02 only tells whether its bank
//! can be read (TK2 p. 28), and a PC-8801-02 also whether it can be written (p. 29). In a PC-8001mkII, jumper JSW2 has
//! the PC-8801-02 ignore these reads, as the machine has its own register for bank 0 (UM p. 12-5). It holds the same
//! bits, so the value does not depend on this jumper, which is not emulated.
//!
//! Each card therefore keeps whether it can be read and whether it can be written. According to Enri's page on the
//! PC-8012, two flip-flops of a 74LS74 keep them on the PC-8012-02. A reset leaves reads off and writes on, so that
//! writes to 0000-7FFF land in every bank at once, and reads come from ROM.
//!
//! While a card can be read, it drives ROMKILL and answers the reads of 0000-7FFF itself. ROMKILL is a signal of the
//! slots (UM pp. 13-15 and 13-16), which the expansion bus of the PC-8001 does not have. In a PC-8012, it disables all
//! the ROM and gives 0000-7FFF to the slots (堀口, pp. 134-135, see [`super::pc8012`]), so this unit and the PC-8013 are
//! taken to drive ROMDS0-3 while it is active.
//!
//! The following is assumed of the PC-8801-02:
//! - It only answers reads while port E3 selects it, as port E2 gives the state of the selected bank (TK2 p. 29). The
//!   PC-8801MA, which has such RAM built in, gives FF on both ports when port E3 selects a bank that is not there
//!   (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/173>), and those of the PC-8801MH cannot be read then either
//!   (<http://www.ceres.dti.ne.jp/tsutsui/PC8801-EXTRAM.html>).
//! - Port E3, which can be read (TK2 p. 28), has 1 on its upper bits, as on the PC-8801MA. A photograph of the card (UM
//!   p. 12-5) shows a 74LS175, whose 4 flip-flops can only keep the lower ones.
//! - A reset leaves it in the state of a PC-8012-02 in bank 0, which its first bank can be used like (TK2 p. 29). The
//!   74LS175 has a clear input, and the card has a 74LS74 like the PC-8012-02.

use crate::circuits::bus::BusOutputs;

/// The size of a bank.
const BANK_SIZE: usize = 0x8000;
/// The port that lets the banks be read and written, and the one that selects the bank of a PC-8801-02.
const ACCESS_PORT: u8 = 0xE2;
const SELECTION_PORT: u8 = 0xE3;
/// The number of banks that port E2 selects. A PC-8801-02 has as many banks, and port E3 selects among as many cards.
pub const BANKS: u8 = 4;

/// A RAM card, with its jumpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum RamCard {
    /// A PC-8012-02 of 32 KB.
    Pc8012_02(RamCardJumpers),
    /// A PC-8801-02 of 128 KB, with its number, from 0 to 3.
    Pc8801_02 { number: u8 },
}

/// The jumpers of a PC-8012-02, which choose its bank for reads and for writes, from 0 to 3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct RamCardJumpers {
    pub read_bank: u8,
    pub write_bank: u8,
}

impl RamCardJumpers {
    /// Returns jumpers that both select the given bank.
    pub fn bank(bank: u8) -> Self {
        Self { read_bank: bank, write_bank: bank }
    }
}

/// A RAM card in a slot, with its state.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Slot {
    card: RamCard,
    ram: Vec<u8>,
    is_readable: bool,
    is_writable: bool,
    /// The bank of the card that port E3 selects, or `None` if it selects another card.
    bank: Option<u8>,
}

impl Slot {
    fn new(card: RamCard) -> Self {
        let (banks, is_valid) = match card {
            RamCard::Pc8012_02(jumpers) => {
                (1, jumpers.read_bank < BANKS && jumpers.write_bank < BANKS)
            }
            RamCard::Pc8801_02 { number } => (usize::from(BANKS), number < BANKS),
        };
        assert!(is_valid, "the jumpers have 4 positions");
        let ram = vec![0; banks * BANK_SIZE];
        let mut slot = Self { card, ram, is_readable: false, is_writable: true, bank: Some(0) };
        slot.select_bank(0);
        slot
    }

    /// Selects a bank, given the value of port E3, which a PC-8012-02 ignores.
    fn select_bank(&mut self, selection: u8) {
        if let RamCard::Pc8801_02 { number } = self.card {
            self.bank = (selection >> 2 & 0b11 == number).then_some(selection & 0b11);
        }
    }

    /// Updates the card after an edge of the clock, given the state of the bus and the one after the previous edge.
    /// Returns the value that it drives on the data bus, if any.
    #[inline(never)]
    fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        if bus.cpu.is_io_read() {
            let bank = self.bank?;
            return match (self.card, bus.cpu.port()) {
                (RamCard::Pc8012_02(jumpers), ACCESS_PORT) => {
                    Some(!(u8::from(self.is_readable) << jumpers.read_bank))
                }
                (RamCard::Pc8801_02 { .. }, ACCESS_PORT) => {
                    Some(!(u8::from(self.is_readable) | u8::from(self.is_writable) << 4))
                }
                (RamCard::Pc8801_02 { number }, SELECTION_PORT) => Some(0xF0 | number << 2 | bank),
                _ => None,
            };
        }
        if bus.reset {
            (self.is_readable, self.is_writable) = (false, true);
            self.select_bank(0);
        }
        match bus.cpu.ended_io_write(&previous.cpu) {
            Some((ACCESS_PORT, data)) => {
                let jumpers = match self.card {
                    RamCard::Pc8012_02(jumpers) => jumpers,
                    RamCard::Pc8801_02 { .. } => RamCardJumpers::bank(0),
                };
                self.is_readable = data & 1 << jumpers.read_bank != 0;
                self.is_writable = data & 1 << (jumpers.write_bank + 4) != 0;
            }
            Some((SELECTION_PORT, data)) => self.select_bank(data),
            _ => {}
        }

        let address = usize::from(bus.cpu.address);
        if !bus.cpu.mreq || address >= BANK_SIZE {
            return None;
        }
        let address = usize::from(self.bank?) * BANK_SIZE + address;
        if bus.cpu.wr && self.is_writable {
            self.ram[address] = bus.cpu.data;
        }
        (bus.cpu.rd && self.is_readable).then(|| self.ram[address])
    }
}

/// The RAM cards in the slots of a machine or of an expansion unit.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(in crate::pc8001) struct RamCards(Vec<Slot>);

impl RamCards {
    pub fn new(cards: impl IntoIterator<Item = RamCard>) -> Self {
        Self(cards.into_iter().map(Slot::new).collect())
    }

    /// Updates the cards after an edge of the clock, given the state of the bus and the one after the previous edge.
    /// Returns the value that they drive on the data bus, if any. A low output wins if there are several.
    #[inline]
    pub fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        let mut data = None;
        for slot in &mut self.0 {
            if let Some(value) = slot.clock_edge(bus, previous) {
                data = Some(data.unwrap_or(0xFF) & value);
            }
        }
        data
    }

    /// Returns whether a card drives ROMKILL.
    pub fn is_rom_killed(&self) -> bool {
        self.0.iter().any(|slot| slot.is_readable && slot.bank.is_some())
    }
}

//! The slots of the PC-8001mkII and of the PC-8801, which take the same cards.
//!
//! They have the signals of the CPU, with some others: ROMKILL, which hides the ROM and the RAM of the machine at
//! 0000-7FFF, and requests for interrupts of levels 3 to 7 (PC-8001mkII User's Manual, pp. 13-15 and 13-16; 川村清,
//! PC-8801 N88-BASIC 解析マニュアル, p. 265; PC-Techknow 8801mkII, p. 325).
//!
//! The machine has a flip-flop for each of these levels. The falling edge of the signal of the slots, which is active
//! low, sets it. The interrupt acknowledge cycle of its level clears it, and so does a reset (川村清, pp. 244-245).

use super::bus::BusOutputs;
use super::ram_card::{RamCard, RamCards};
use crate::sound_board::{self, SoundBoard};

/// The level of the interrupt of the timer of a PC-8801-10.
const TIMER_LEVEL: u8 = 3;

/// A card for a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Card {
    /// In a PC-8001mkII, a PC-8012-02 must not be in bank 0, which the machine has.
    Ram(RamCard),
    /// Two sound boards must not have the same ports.
    SoundBoard(sound_board::Model),
    /// HAL Laboratory's PCG-8200, which is also connected to the socket of the character generator. The PCG-8800 for
    /// the PC-8801 is the same board with another cable (see [`crate::pcg`]).
    Pcg8200,
}

/// The cards in the slots. A PCG-8200 is emulated along with the video circuits instead.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Slots {
    ram_cards: RamCards,
    pub sound_boards: Vec<SoundBoard>,
    /// The requests of the cards for interrupts after the previous edge, bit n for level n.
    requests: u8,
    /// The flip-flops that hold these requests until they are acknowledged.
    pub interrupts: u8,
}

impl Slots {
    pub fn new(cards: impl IntoIterator<Item = Card>) -> Self {
        let (mut ram_cards, mut sound_boards) = (Vec::new(), Vec::new());
        for card in cards {
            match card {
                Card::Ram(card) => ram_cards.push(card),
                Card::SoundBoard(model) => sound_boards.push(SoundBoard::new(model)),
                Card::Pcg8200 => {}
            }
        }
        Self { ram_cards: RamCards::new(ram_cards), sound_boards, requests: 0, interrupts: 0 }
    }

    /// Updates the cards after an edge of the clock, given the state of the bus and the one after the previous edge.
    /// Returns the value that they drive on the data bus, if any.
    #[inline]
    pub fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        if bus.reset {
            self.interrupts = 0;
        }
        let data = self.ram_cards.clock_edge(bus, previous);
        if self.sound_boards.is_empty() {
            return data;
        }
        data.or(self.update_sound_boards(bus, previous))
    }

    /// Updates the sound boards in the same way.
    ///
    /// It is not inlined, as inlining it slows down the machines without a board by 4 to 5%.
    #[inline(never)]
    fn update_sound_boards(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        let (mut data, mut requests) = (None, 0);
        for board in &mut self.sound_boards {
            data = data.or(board.clock_edge(&bus.cpu, &previous.cpu, bus.reset));
            requests |= u8::from(board.timer_output()) << TIMER_LEVEL;
        }
        self.interrupts |= requests & !self.requests;
        self.requests = requests;
        data
    }

    /// Clears the request for the interrupt that has the given vector, which the CPU acknowledges.
    pub fn acknowledge(&mut self, vector: u8) {
        self.interrupts &= !(1 << (vector >> 1));
    }

    /// Returns whether a card drives ROMKILL.
    pub fn is_rom_killed(&self) -> bool {
        self.ram_cards.is_rom_killed()
    }
}

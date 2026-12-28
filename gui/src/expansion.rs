//! The choice of the unit on the expansion bus and of what each unit contains, and the options of the PC-8001mkII.

use crate::roms::{Kind, Roms};
use crate::settings::Model;
use hacchi::pc8001::{
    Basic, Expansion, Mk2Card, Mk2Configuration, Pc8011ResetMode, RamCard, RamCardJumpers,
    MK2_SLOTS, RAM_CARD_BANKS,
};
use hacchi::sound_board::{Model as SoundBoard, Ports};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The units that can be connected to the expansion bus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum ExpansionUnit {
    #[default]
    None,
    Pc8033,
    Pc8011,
    Pc8012,
    Pc8013,
}

impl ExpansionUnit {
    pub const ALL: [Self; 5] = [Self::None, Self::Pc8033, Self::Pc8011, Self::Pc8012, Self::Pc8013];

    /// Returns what the unit is, in the words of NEC.
    pub fn description(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Pc8033 => "FDC I/O port",
            Self::Pc8011 => "Expansion unit",
            Self::Pc8012 | Self::Pc8013 => "I/O unit",
        }
    }
}

impl fmt::Display for ExpansionUnit {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Pc8033 => "PC-8033",
            Self::Pc8011 => "PC-8011",
            Self::Pc8012 => "PC-8012",
            Self::Pc8013 => "PC-8013",
        })
    }
}

/// What can be chosen of a PC-8011.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Pc8011Choice {
    /// The number of PC-8006 memory packs of 16 KB.
    pub memory_packs: usize,
    /// The memory that the PC-8001 has at power-on and after a reset.
    pub reset_mode: Pc8011ResetMode,
}

/// The numbers of RAM cards in the slots of an expansion unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct RamCardChoice {
    /// The number of PC-8012-02 cards of 32 KB, with the one that comes with a PC-8013.
    pub pc8012_02: usize,
    /// The number of PC-8801-02 cards of 128 KB.
    pub pc8801_02: usize,
}

impl RamCardChoice {
    /// Returns the bank of the first PC-8012-02 of an expansion unit, as PC-8801-02 cards take the place of bank 0.
    fn first_bank(self) -> u8 {
        u8::from(self.pc8801_02 > 0)
    }

    /// Returns the highest number of PC-8012-02 cards in an expansion unit, which each have their own bank.
    pub fn max_pc8012_02(self) -> usize {
        usize::from(RAM_CARD_BANKS - self.first_bank())
    }

    /// Returns the cards in the slots, with the bank of the first PC-8012-02. The given number of these cards are left
    /// out, from the first one.
    fn cards<const SLOTS: usize>(self, first_bank: u8, skipped: usize) -> [Option<RamCard>; SLOTS] {
        let banks = (first_bank..RAM_CARD_BANKS).take(self.pc8012_02).skip(skipped);
        let small_cards = banks.map(|bank| RamCard::Pc8012_02(RamCardJumpers::bank(bank)));
        let numbers = (0..RAM_CARD_BANKS).take(self.pc8801_02);
        let mut cards = small_cards.chain(numbers.map(|number| RamCard::Pc8801_02 { number }));
        std::array::from_fn(|_| cards.next())
    }
}

/// What a slot of a PC-8001mkII can have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Mk2Slot {
    #[default]
    Empty,
    Pc8012_02,
    Pc8801_02,
    Pcg8200,
    Gsx8800,
    Pc8801_10,
}

/// What can be chosen of a PC-8001mkII.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Mk2Choice {
    /// The BASIC that the machine starts with.
    pub basic: Basic,
    pub has_memory_wait: bool,
    pub slots: [Mk2Slot; MK2_SLOTS],
}

impl Mk2Choice {
    /// Returns the configuration of the machine. It has bank 0 of a PC-8012-02 itself, so the cards have the next ones.
    pub fn configuration(self) -> Mk2Configuration {
        let (mut banks, mut numbers) = (1.., 0..);
        // A GSX-8800 leaves the first ports to another sound board.
        let has_pc8801_10 = self.slots.contains(&Mk2Slot::Pc8801_10);
        let mut ports = [Ports::A0, Ports::A4].into_iter().skip(has_pc8801_10.into());
        let cards = self.slots.map(|slot| {
            let card = match slot {
                Mk2Slot::Empty => return None,
                Mk2Slot::Pc8012_02 => RamCard::Pc8012_02(RamCardJumpers::bank(banks.next()?)),
                Mk2Slot::Pc8801_02 => RamCard::Pc8801_02 { number: numbers.next()? },
                Mk2Slot::Pcg8200 => return Some(Mk2Card::Pcg8200),
                Mk2Slot::Gsx8800 => {
                    return Some(Mk2Card::SoundBoard(SoundBoard::Gsx8800(ports.next()?)))
                }
                Mk2Slot::Pc8801_10 => return Some(Mk2Card::SoundBoard(SoundBoard::Pc8801_10)),
            };
            Some(Mk2Card::Ram(card))
        });
        let (basic, has_memory_wait) = (self.basic, self.has_memory_wait);
        Mk2Configuration { basic, has_memory_wait, cards }
    }
}

/// The unit on the expansion bus, with what can be chosen of each unit.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ExpansionChoice {
    pub unit: ExpansionUnit,
    pub pc8011: Pc8011Choice,
    pub pc8012: RamCardChoice,
    pub pc8013: RamCardChoice,
}

impl Default for ExpansionChoice {
    /// Returns no unit. A PC-8013 comes with a card.
    fn default() -> Self {
        Self {
            unit: ExpansionUnit::None,
            pc8011: Default::default(),
            pc8012: RamCardChoice::default(),
            pc8013: RamCardChoice { pc8012_02: 1, pc8801_02: 0 },
        }
    }
}

impl ExpansionChoice {
    /// Returns the expansion of the machine. A reset only enables the PROMs of a unit if they have an image, as
    /// nothing would answer in their place otherwise.
    pub fn expansion(self, roms: &Roms) -> Option<Expansion> {
        match self.unit {
            ExpansionUnit::None => None,
            ExpansionUnit::Pc8033 => Some(Expansion::Pc8033),
            ExpansionUnit::Pc8011 => Some(Expansion::Pc8011 {
                reset_mode: if roms.image(Model::Pc8001, Kind::Pc8011Proms).is_none() {
                    Pc8011ResetMode::Mode0
                } else {
                    self.pc8011.reset_mode
                },
                memory_packs: self.pc8011.memory_packs,
            }),
            ExpansionUnit::Pc8012 => Some(Expansion::Pc8012 {
                ram_cards: self.pc8012.cards(self.pc8012.first_bank(), 0),
            }),
            ExpansionUnit::Pc8013 => Some(Expansion::Pc8013 {
                ram_card: RamCardJumpers::bank(self.pc8013.first_bank()),
                ram_cards: self.pc8013.cards(self.pc8013.first_bank(), 1),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roms::tests::{add, image};
    use hacchi::pc8001::PC8013_SLOTS;

    /// A PC-8013 has the card that comes with it in bank 0, and the others in the next banks. All of them are in the
    /// next bank with a PC-8801-02.
    #[test]
    fn ram_cards() {
        let expansion = |pc8013| {
            let unit = ExpansionUnit::Pc8013;
            ExpansionChoice { unit, pc8013, ..Default::default() }.expansion(&Roms::default())
        };
        let small_card = |bank| Some(RamCard::Pc8012_02(RamCardJumpers::bank(bank)));
        let mut ram_cards = [None; PC8013_SLOTS];
        ram_cards[0] = small_card(1);
        let expected = Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards };
        let choice = RamCardChoice { pc8012_02: 2, pc8801_02: 0 };
        assert_eq!((Some(expected), 4), (expansion(choice), choice.max_pc8012_02()));

        // The largest numbers of cards fill all slots.
        let ram_cards = std::array::from_fn(|slot| match slot {
            0 | 1 => small_card(2 + slot as u8),
            _ => Some(RamCard::Pc8801_02 { number: slot as u8 - 2 }),
        });
        let expected = Expansion::Pc8013 { ram_card: RamCardJumpers::bank(1), ram_cards };
        let choice = RamCardChoice { pc8012_02: 3, pc8801_02: 4 };
        assert_eq!((Some(expected), 3), (expansion(choice), choice.max_pc8012_02()));
    }

    /// A PC-8001mkII has bank 0 itself. Each card has another bank, another number or other ports than the other.
    #[test]
    fn mk2_slots() {
        use Mk2Slot::*;
        let small_card = |bank| Some(Mk2Card::Ram(RamCard::Pc8012_02(RamCardJumpers::bank(bank))));
        let large_card = |number| Some(Mk2Card::Ram(RamCard::Pc8801_02 { number }));
        let gsx8800 = |ports| Some(Mk2Card::SoundBoard(SoundBoard::Gsx8800(ports)));
        let pc8801_10 = Some(Mk2Card::SoundBoard(SoundBoard::Pc8801_10));
        for (slots, expected) in [
            ([Pc8012_02, Pc8012_02], [small_card(1), small_card(2)]),
            ([Pc8801_02, Pc8801_02], [large_card(0), large_card(1)]),
            ([Pcg8200, Pc8012_02], [Some(Mk2Card::Pcg8200), small_card(1)]),
            ([Empty, Pc8801_02], [None, large_card(0)]),
            ([Empty, Gsx8800], [None, gsx8800(Ports::A0)]),
            ([Gsx8800, Gsx8800], [gsx8800(Ports::A0), gsx8800(Ports::A4)]),
            ([Gsx8800, Pc8801_10], [gsx8800(Ports::A4), pc8801_10]),
        ] {
            let choice = Mk2Choice { slots, ..Mk2Choice::default() };
            assert_eq!(expected, choice.configuration().cards);
        }
    }

    /// A PC-8011 has up to two PC-8006, and only starts with its PROMs if they have an image.
    #[test]
    fn pc8011() {
        let pc8011 = Pc8011Choice { memory_packs: 2, reset_mode: Pc8011ResetMode::Mode1 };
        let choice =
            ExpansionChoice { unit: ExpansionUnit::Pc8011, pc8011, ..ExpansionChoice::default() };
        let expected = |reset_mode| Some(Expansion::Pc8011 { reset_mode, memory_packs: 2 });
        let mut roms = Roms::default();
        assert_eq!(expected(Pc8011ResetMode::Mode0), choice.expansion(&roms));

        let proms = image(Kind::Pc8011Proms, &[]);
        add(&mut roms, Model::Pc8001, Kind::Pc8011Proms, proms);
        assert_eq!(expected(Pc8011ResetMode::Mode1), choice.expansion(&roms));
    }
}

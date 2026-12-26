//! The choice of the unit on the expansion bus and of what each unit contains, and the options of the PC-8001mkII.

use crate::roms::{Kind, Roms};
use hacchi::pc8001::{
    Basic, Expansion, Mk2Card, Mk2Configuration, Pc8011ResetMode, RamCard, RamCardJumpers,
    MK2_SLOTS, RAM_CARD_BANKS,
};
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

/// The numbers of RAM cards in the slots of an expansion unit or of a PC-8001mkII.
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

/// What can be chosen of a PC-8001mkII.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Mk2Choice {
    /// The BASIC that the machine starts with.
    pub basic: Basic,
    pub has_memory_wait: bool,
    /// The cards in the slots.
    pub ram_cards: RamCardChoice,
    pub has_pcg: bool,
}

impl Mk2Choice {
    /// Returns the configuration of the machine, which has bank 0 of a PC-8012-02 itself.
    pub fn configuration(self) -> Mk2Configuration {
        let ram_cards: [_; MK2_SLOTS] = self.ram_cards.cards(1, 0);
        let ram_cards = ram_cards.into_iter().flatten().map(Mk2Card::Ram);
        let mut cards = self.has_pcg.then_some(Mk2Card::Pcg8200).into_iter().chain(ram_cards);
        Mk2Configuration {
            basic: self.basic,
            has_memory_wait: self.has_memory_wait,
            cards: std::array::from_fn(|_| cards.next()),
        }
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
    /// Returns the expansion of the machine. A reset only enables the PROMs of a unit if they are among the images that
    /// are open, as nothing would answer in their place otherwise.
    pub fn expansion(self, roms: &Roms) -> Option<Expansion> {
        match self.unit {
            ExpansionUnit::None => None,
            ExpansionUnit::Pc8033 => Some(Expansion::Pc8033),
            ExpansionUnit::Pc8011 => Some(Expansion::Pc8011 {
                reset_mode: if roms.image(Kind::Pc8011Proms).is_empty() {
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
    use hacchi::pc8001::{PC8013_SLOTS, PROM_SIZE};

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

    /// A PC-8001mkII has bank 0 itself. A PCG-8200 takes one of its slots.
    #[test]
    fn mk2_cards() {
        let small_card = |bank| Some(Mk2Card::Ram(RamCard::Pc8012_02(RamCardJumpers::bank(bank))));
        let cards = |pc8012_02, has_pcg| {
            let ram_cards = RamCardChoice { pc8012_02, pc8801_02: 0 };
            Mk2Choice { ram_cards, has_pcg, ..Mk2Choice::default() }.configuration().cards
        };
        assert_eq!([small_card(1), small_card(2)], cards(2, false));
        assert_eq!([Some(Mk2Card::Pcg8200), small_card(1)], cards(1, true));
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

        let mut proms = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut proms, &[0; PROM_SIZE]).unwrap();
        roms.open(proms.path(), Some(Kind::Pc8011Proms)).unwrap();
        assert_eq!(expected(Pc8011ResetMode::Mode1), choice.expansion(&roms));
    }
}

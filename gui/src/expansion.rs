//! The choice of the unit on the expansion bus, and of what each unit contains.

use crate::roms::{Kind, Roms};
use hacchi::pc8001::{Expansion, Pc8011ResetMode, RamCardJumpers, RAM_CARD_BANKS};
use serde::{Deserialize, Serialize};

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

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Pc8033 => "PC-8033",
            Self::Pc8011 => "PC-8011",
            Self::Pc8012 => "PC-8012",
            Self::Pc8013 => "PC-8013",
        }
    }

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

/// What can be chosen of a PC-8011.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Pc8011Choice {
    /// The number of PC-8006 memory packs of 16 KB.
    pub memory_packs: usize,
    /// The memory that the PC-8001 has after a power-up or a reset.
    pub reset_mode: Pc8011ResetMode,
}

/// What can be chosen of a PC-8012 or a PC-8013.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct IoUnitChoice {
    /// The number of PC-8012-02 cards, with the one that comes with a PC-8013.
    pub ram_cards: usize,
}

impl IoUnitChoice {
    /// Returns the cards in the slots of the unit, each one in its own bank from the given one.
    fn ram_cards<const SLOTS: usize>(self, first_bank: u8) -> [Option<RamCardJumpers>; SLOTS] {
        let cards = (0..RAM_CARD_BANKS).map(RamCardJumpers::bank).take(self.ram_cards);
        let mut cards = cards.skip(first_bank.into());
        std::array::from_fn(|_| cards.next())
    }
}

/// The unit on the expansion bus, with what can be chosen of each unit.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ExpansionChoice {
    pub unit: ExpansionUnit,
    pub pc8011: Pc8011Choice,
    pub pc8012: IoUnitChoice,
    pub pc8013: IoUnitChoice,
}

impl Default for ExpansionChoice {
    /// Returns no unit. A PC-8013 comes with a card.
    fn default() -> Self {
        Self {
            unit: ExpansionUnit::None,
            pc8011: Default::default(),
            pc8012: IoUnitChoice { ram_cards: 0 },
            pc8013: IoUnitChoice { ram_cards: 1 },
        }
    }
}

impl ExpansionChoice {
    /// Returns the expansion of the machine. A reset only enables the PROMs of a unit if they are among the given
    /// images, as nothing would answer in their place otherwise.
    pub fn expansion(self, roms: &Roms) -> Option<Expansion> {
        match self.unit {
            ExpansionUnit::None => None,
            ExpansionUnit::Pc8033 => Some(Expansion::Pc8033),
            ExpansionUnit::Pc8011 => Some(Expansion::Pc8011 {
                reset_mode: match roms.path(Kind::Pc8011Proms) {
                    Some(_) => self.pc8011.reset_mode,
                    None => Pc8011ResetMode::Mode0,
                },
                memory_packs: self.pc8011.memory_packs,
            }),
            ExpansionUnit::Pc8012 => {
                Some(Expansion::Pc8012 { ram_cards: self.pc8012.ram_cards(0) })
            }
            ExpansionUnit::Pc8013 => Some(Expansion::Pc8013 {
                ram_card: RamCardJumpers::bank(0),
                ram_cards: self.pc8013.ram_cards(1),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::pc8001::{PC8013_SLOTS, PROM_SIZE};

    /// A PC-8013 has the card that comes with it in bank 0, and the others in the next banks.
    #[test]
    fn pc8013() {
        let pc8013 = IoUnitChoice { ram_cards: 2 };
        let choice =
            ExpansionChoice { unit: ExpansionUnit::Pc8013, pc8013, ..ExpansionChoice::default() };
        let mut ram_cards = [None; PC8013_SLOTS];
        ram_cards[0] = Some(RamCardJumpers::bank(1));
        let expected = Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards };
        assert_eq!(Some(expected), choice.expansion(&Roms::default()));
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

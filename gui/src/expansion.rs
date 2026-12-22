//! The choice of the unit on the expansion bus, and of what each unit contains.

use hacchi::pc8001::{
    Expansion, Pc8011ResetMode, RamCard, SerialRate, RAM_CARD_BANKS, SERIAL_CHANNELS,
};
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
    /// The rates of the serial channels that switch SW2 chooses, which nothing in the interface connects to yet.
    serial_rates: [SerialRate; SERIAL_CHANNELS],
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
    fn ram_cards<const SLOTS: usize>(self, first_bank: u8) -> [Option<RamCard>; SLOTS] {
        let cards = (0..RAM_CARD_BANKS).map(RamCard::bank).take(self.ram_cards);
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
    /// Returns the expansion of the machine.
    pub fn expansion(self) -> Option<Expansion> {
        match self.unit {
            ExpansionUnit::None => None,
            ExpansionUnit::Pc8033 => Some(Expansion::Pc8033),
            ExpansionUnit::Pc8011 => Some(Expansion::Pc8011 {
                reset_mode: Pc8011ResetMode::default(),
                memory_packs: self.pc8011.memory_packs,
                serial_rates: self.pc8011.serial_rates,
            }),
            ExpansionUnit::Pc8012 => {
                Some(Expansion::Pc8012 { ram_cards: self.pc8012.ram_cards(0) })
            }
            ExpansionUnit::Pc8013 => Some(Expansion::Pc8013 {
                ram_card: RamCard::bank(0),
                ram_cards: self.pc8013.ram_cards(1),
            }),
        }
    }

    /// Returns the choice that gives an expansion of the machine.
    pub fn of(expansion: Option<Expansion>) -> Self {
        let count = |cards: &[Option<RamCard>]| cards.iter().flatten().count();
        let unit = |unit| Self { unit, ..Self::default() };
        match expansion {
            None => Self::default(),
            Some(Expansion::Pc8033) => unit(ExpansionUnit::Pc8033),
            Some(Expansion::Pc8011 { memory_packs, serial_rates, .. }) => Self {
                pc8011: Pc8011Choice { memory_packs, serial_rates },
                ..unit(ExpansionUnit::Pc8011)
            },
            Some(Expansion::Pc8012 { ram_cards }) => Self {
                pc8012: IoUnitChoice { ram_cards: count(&ram_cards) },
                ..unit(ExpansionUnit::Pc8012)
            },
            Some(Expansion::Pc8013 { ram_cards, .. }) => Self {
                pc8013: IoUnitChoice { ram_cards: 1 + count(&ram_cards) },
                ..unit(ExpansionUnit::Pc8013)
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::pc8001::PC8013_SLOTS;

    /// A PC-8013 has the card that comes with it in bank 0, and the others in the next banks.
    #[test]
    fn pc8013() {
        let pc8013 = IoUnitChoice { ram_cards: 2 };
        let choice =
            ExpansionChoice { unit: ExpansionUnit::Pc8013, pc8013, ..ExpansionChoice::default() };
        let mut ram_cards = [None; PC8013_SLOTS];
        ram_cards[0] = Some(RamCard::bank(1));
        let expected = Expansion::Pc8013 { ram_card: RamCard::bank(0), ram_cards };
        assert_eq!(Some(expected), choice.expansion());
        assert_eq!(choice, ExpansionChoice::of(Some(expected)));
    }

    /// A PC-8011 has up to two PC-8006, and starts in mode 0.
    #[test]
    fn pc8011() {
        let pc8011 = Pc8011Choice { memory_packs: 2, ..Pc8011Choice::default() };
        let choice =
            ExpansionChoice { unit: ExpansionUnit::Pc8011, pc8011, ..ExpansionChoice::default() };
        let expected = Expansion::Pc8011 {
            reset_mode: Pc8011ResetMode::default(),
            memory_packs: 2,
            serial_rates: Default::default(),
        };
        assert_eq!(Some(expected), choice.expansion());
        assert_eq!(choice, ExpansionChoice::of(Some(expected)));
    }
}

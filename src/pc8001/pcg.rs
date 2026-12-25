//! The connection of a PCG-8100 or of a PCG-8200 to the machine.

use super::mk2::Card;
use super::{Model, Pc8001};
use crate::pcg::{self, Pcg8100};

impl Model {
    /// Returns the programmable character generator that is connected, if any.
    pub fn pcg(self) -> Option<pcg::Model> {
        match self {
            Self::Pc8001(configuration) => configuration.pcg.map(pcg::Model::Pcg8100),
            Self::Pc8001Mk2(configuration) => {
                configuration.cards.contains(&Some(Card::Pcg8200)).then_some(pcg::Model::Pcg8200)
            }
            Self::Pc8001Mk2Sr(_) => None,
        }
    }
}

impl Pc8001 {
    /// Returns the PCG-8100 or the PCG-8200, if the machine has one, for example to take its sound.
    pub fn pcg(&mut self) -> Option<&mut Pcg8100> {
        self.board.pcg.as_deref_mut()
    }
}

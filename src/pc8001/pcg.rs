//! The connection of a PCG-8100 to the machine.

use super::Pc8001;
use crate::pcg::Pcg8100;

impl Pc8001 {
    /// Returns the PCG-8100, if the machine has one, for example to flip its switch or to take its sound.
    pub fn pcg(&mut self) -> Option<&mut Pcg8100> {
        self.board.pcg.as_deref_mut()
    }
}

//! The connection of a multimeter to the IEEE-488 interface of a PC-8011.

use super::{ExpansionUnit, Pc8001};
use crate::multimeter::Hp3438a;

impl Pc8001 {
    /// Connects a multimeter to the IEEE-488 interface, in place of the one that it has, if any. It is not connected if
    /// the machine does not have a PC-8011.
    pub fn connect_multimeter(&mut self, multimeter: Hp3438a) {
        if let Some(ExpansionUnit::Pc8011(unit)) = &mut self.board.expansion {
            unit.ieee488.multimeter = Some(Box::new(multimeter));
        }
    }

    /// Disconnects the multimeter, if any, and returns it. It stays turned on, as the machine does not power it, and can
    /// be connected to another machine.
    pub fn disconnect_multimeter(&mut self) -> Option<Hp3438a> {
        match &mut self.board.expansion {
            Some(ExpansionUnit::Pc8011(unit)) => unit.ieee488.multimeter.take().map(|unit| *unit),
            _ => None,
        }
    }

    /// Returns the multimeter, if one is connected.
    pub fn multimeter(&mut self) -> Option<&mut Hp3438a> {
        match &mut self.board.expansion {
            Some(ExpansionUnit::Pc8011(unit)) => unit.ieee488.multimeter.as_deref_mut(),
            _ => None,
        }
    }
}

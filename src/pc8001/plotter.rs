//! The connection of a plotter to the machine, which takes the printer port or the parallel port of a PC-8011.

use super::{ExpansionUnit, Pc8001};
use crate::plotter::Wx4671;

/// The ports that a plotter can be connected to.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum PlotterPort {
    /// The printer port, in place of the printer.
    Printer,
    /// The parallel port of a PC-8011.
    ///
    /// The data lines are connected to DO0 to DO6, STROBE to /OUT0 and BUSY to DI0, as a terminal program expects of a
    /// plotter that it does not name (大坪, 大阪大学大型計算機センターニュース 63, 1986, p. 112, and its code on pp.
    /// 119-123). The other inputs are assumed to read high, as without a cable. The program supports it, since it waits
    /// for one of DI0 to DI7 to be high before it ends the strobe, which is when this plotter activates BUSY.
    Pc8011,
}

impl Pc8001 {
    /// Connects a plotter to a port, in place of the plotter that the machine has, if any. If the machine does not have
    /// this port, both are dropped, along with what they have yet to draw.
    pub fn connect_plotter(&mut self, port: PlotterPort, plotter: Wx4671) {
        self.disconnect_plotter();
        match (port, &mut self.board.expansion) {
            (PlotterPort::Printer, _) => self.board.printer_port.connect_plotter(plotter),
            (PlotterPort::Pc8011, Some(ExpansionUnit::Pc8011(unit))) => {
                unit.plotter = Some(Box::new(plotter));
            }
            _ => {}
        }
    }

    /// Disconnects the plotter, if any, and returns it with what it has yet to draw. It can be connected to another
    /// machine, like the printer, since it is powered from the mains (m&p COMPUTER 6, September 1980, p. 43).
    pub fn disconnect_plotter(&mut self) -> Option<Wx4671> {
        self.board.printer_port.disconnect_plotter().or_else(|| match &mut self.board.expansion {
            Some(ExpansionUnit::Pc8011(unit)) => {
                unit.plotter.take().map(|plotter| plotter.unplugged())
            }
            _ => None,
        })
    }

    /// Returns the port that the plotter is connected to, if any.
    pub fn plotter_port(&mut self) -> Option<PlotterPort> {
        if self.board.printer_port.plotter().is_some() {
            return Some(PlotterPort::Printer);
        }
        self.plotter().map(|_| PlotterPort::Pc8011)
    }

    /// Returns the plotter, if one is connected, in order to take what it has drawn.
    pub fn plotter(&mut self) -> Option<&mut Wx4671> {
        self.board.printer_port.plotter().or(match &mut self.board.expansion {
            Some(ExpansionUnit::Pc8011(unit)) => unit.plotter.as_deref_mut(),
            _ => None,
        })
    }
}

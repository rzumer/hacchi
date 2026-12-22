//! The connection of a plotter to the machine, which takes the printer port or the parallel port of a PC-8011.

use super::{ExpansionUnit, ParallelInputs, Pc8001};
use crate::clock::Duration;
use crate::plotter::Wx4671;
use crate::printer::Pc8023;

/// The ports that a plotter can be connected to.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum PlotterPort {
    /// The printer port, in place of the printer.
    Printer,
    /// The parallel port of a PC-8011.
    ///
    /// The data lines are connected to DO0 to DO6, STROBE to /OUT0 and BUSY to DI0, as a terminal program expects of a
    /// plotter that it does not name (大坪, 大阪大学大型計算機センターニュース 63, 1986, pp. 105-123). The other
    /// inputs are assumed to read high, as [`ParallelInputs`] has them. The program supports it, since it waits for one
    /// of DI0 to DI7 to be high before it ends the strobe, which is when this plotter activates BUSY.
    Pc8011,
}

/// A device on the printer port.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum PrinterPortDevice {
    Printer(Box<Pc8023>),
    Plotter(Wx4671),
}

impl PrinterPortDevice {
    /// Lets time pass, then samples the data lines and the level of the strobe line, which is low during a strobe.
    pub fn advance(&mut self, duration: Duration, data: u8, strobe: bool) {
        match self {
            Self::Printer(printer) => printer.advance(duration, data, !strobe),
            Self::Plotter(plotter) => plotter.advance(duration, data, strobe),
        }
    }

    pub fn is_busy(&self) -> bool {
        match self {
            Self::Printer(printer) => printer.is_busy(),
            Self::Plotter(plotter) => plotter.is_busy(),
        }
    }

    pub fn is_acknowledging(&self) -> bool {
        match self {
            Self::Printer(printer) => printer.is_acknowledging(),
            Self::Plotter(plotter) => plotter.is_acknowledging(),
        }
    }
}

impl Pc8001 {
    /// Connects a plotter to a port, in place of the plotter that the machine has, if any. It is not connected if the
    /// machine does not have this port.
    pub fn connect_plotter(&mut self, port: PlotterPort, plotter: Wx4671) {
        self.disconnect_plotter();
        match (port, &mut self.board.expansion) {
            (PlotterPort::Printer, _) => {
                self.board.printer_port = Some(PrinterPortDevice::Plotter(plotter));
            }
            (PlotterPort::Pc8011, Some(ExpansionUnit::Pc8011(unit))) => {
                unit.plotter = Some(Box::new(plotter));
            }
            _ => {}
        }
    }

    /// Disconnects the plotter, if any, and returns it with what it has yet to draw. It can be connected to another
    /// machine, like the printer, since it is powered from the mains (m&p COMPUTER 6, September 1980, p. 43).
    pub fn disconnect_plotter(&mut self) -> Option<Wx4671> {
        let port = self.plotter_port()?;
        let plotter = std::mem::take(self.plotter()?);
        match (port, &mut self.board.expansion) {
            (PlotterPort::Pc8011, Some(ExpansionUnit::Pc8011(unit))) => {
                unit.plotter = None;
                unit.set_parallel_inputs(ParallelInputs::default());
            }
            _ => self.board.printer_port = None,
        }
        Some(plotter.unplugged())
    }

    /// Returns the port that the plotter is connected to, if any.
    pub fn plotter_port(&self) -> Option<PlotterPort> {
        match (&self.board.printer_port, &self.board.expansion) {
            (Some(PrinterPortDevice::Plotter(_)), _) => Some(PlotterPort::Printer),
            (_, Some(ExpansionUnit::Pc8011(unit))) if unit.plotter.is_some() => {
                Some(PlotterPort::Pc8011)
            }
            _ => None,
        }
    }

    /// Returns the plotter, if one is connected, in order to take what it has drawn.
    pub fn plotter(&mut self) -> Option<&mut Wx4671> {
        match (&mut self.board.printer_port, &mut self.board.expansion) {
            (Some(PrinterPortDevice::Plotter(plotter)), _) => Some(plotter),
            (_, Some(ExpansionUnit::Pc8011(unit))) => unit.plotter.as_deref_mut(),
            _ => None,
        }
    }
}

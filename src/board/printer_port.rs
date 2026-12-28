//! The devices that the printer port can have.

use crate::clock::Duration;
use crate::plotter::Wx4671;
use crate::printer::Pc8023;

/// A device on the printer port.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum PrinterPortDevice {
    Printer(Box<Pc8023>),
    Plotter(Wx4671),
}

impl PrinterPortDevice {
    /// Lets time pass, then samples the data lines and the strobe line.
    pub fn advance(&mut self, duration: Duration, data: u8, is_strobe_active: bool) {
        match self {
            Self::Printer(printer) => printer.advance(duration, data, is_strobe_active),
            Self::Plotter(plotter) => plotter.advance(duration, data, is_strobe_active),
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

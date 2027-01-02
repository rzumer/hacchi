//! The printer port of a board: eight data lines and a strobe signal for the device on its cable, and the BUSY and ACK
//! signals of this device.

use super::clock::CPU_EDGE;
use crate::plotter::Wx4671;
use crate::printer::Pc8023;

/// The devices that the port can have.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Device {
    Printer(Box<Pc8023>),
    Plotter(Wx4671),
}

/// The printer port, with the device on its cable, if any.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct PrinterPort {
    device: Option<Device>,
}

impl PrinterPort {
    /// Connects a printer, in place of the device that is connected, if any.
    pub fn connect_printer(&mut self, printer: Pc8023) {
        self.device = Some(Device::Printer(Box::new(printer)));
    }

    /// Connects a plotter, in place of the device that is connected, if any.
    pub fn connect_plotter(&mut self, plotter: Wx4671) {
        self.device = Some(Device::Plotter(plotter));
    }

    pub fn disconnect_printer(&mut self) -> Option<Pc8023> {
        match self.device.take_if(|device| matches!(device, Device::Printer(_)))? {
            Device::Printer(printer) => Some(printer.unplugged()),
            Device::Plotter(_) => None,
        }
    }

    pub fn disconnect_plotter(&mut self) -> Option<Wx4671> {
        match self.device.take_if(|device| matches!(device, Device::Plotter(_)))? {
            Device::Plotter(plotter) => Some(plotter.unplugged()),
            Device::Printer(_) => None,
        }
    }

    pub fn printer(&mut self) -> Option<&mut Pc8023> {
        match &mut self.device {
            Some(Device::Printer(printer)) => Some(printer),
            _ => None,
        }
    }

    pub fn plotter(&mut self) -> Option<&mut Wx4671> {
        match &mut self.device {
            Some(Device::Plotter(plotter)) => Some(plotter),
            _ => None,
        }
    }

    /// Lets the device go through an edge of the CPU clock, then samples the data lines and the strobe signal. Returns
    /// whether its ACK signal begins.
    #[inline]
    pub fn clock_edge(&mut self, data: u8, is_strobe_active: bool) -> bool {
        let was_acknowledging = self.is_acknowledging();
        match &mut self.device {
            None => {}
            Some(Device::Printer(printer)) => printer.advance(CPU_EDGE, data, is_strobe_active),
            Some(Device::Plotter(plotter)) => plotter.advance(CPU_EDGE, data, is_strobe_active),
        }
        self.is_acknowledging() && !was_acknowledging
    }

    fn is_acknowledging(&self) -> bool {
        match &self.device {
            None => false,
            Some(Device::Printer(printer)) => printer.is_acknowledging(),
            Some(Device::Plotter(plotter)) => plotter.is_acknowledging(),
        }
    }

    /// Returns the BUSY signal. Without a device, the input of the buffer that receives it is left floating, which makes
    /// it high.
    pub fn is_busy(&self) -> bool {
        match &self.device {
            None => true,
            Some(Device::Printer(printer)) => printer.is_busy(),
            Some(Device::Plotter(plotter)) => plotter.is_busy(),
        }
    }
}

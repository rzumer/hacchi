/// Signals driven by a peripheral on the PC-8001mkII's nine-pin connector. The default is unplugged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct GeneralPurposeInputs {
    /// Pin 2, read as bit 6 of port 30.
    pub uip1: bool,
    /// Pin 1, read as bit 7 of port 30.
    pub uip2: bool,
    /// Pin 8, low to request an interrupt with vector 0A.
    pub uint2: bool,
}

impl GeneralPurposeInputs {
    /// Pins 2 and 1 supply the high bits of the DIP switch port.
    pub(super) fn read(self, switches: u8) -> u8 {
        switches & 0x3F | u8::from(self.uip1) << 6 | u8::from(self.uip2) << 7
    }
}

impl Default for GeneralPurposeInputs {
    fn default() -> Self {
        Self { uip1: true, uip2: true, uint2: true }
    }
}

/// Levels driven by the PC-8001mkII on its nine-pin connector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GeneralPurposeOutputs {
    /// Pin 3, bit 6 of port 40.
    pub uop1: bool,
    /// Pin 4, bit 7 of port 40.
    pub uop2: bool,
    /// Pin 6, also the high bit of the printer data.
    pub uop3: bool,
}

impl GeneralPurposeOutputs {
    pub(in crate::pc8001) fn from_latches(control: u8, printer_data: u8) -> Self {
        Self {
            uop1: control & 0x40 != 0,
            uop2: control & 0x80 != 0,
            uop3: printer_data & 0x80 != 0,
        }
    }
}

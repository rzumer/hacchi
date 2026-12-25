use std::cell::Cell;
use std::fmt;

pub type ControlPin = Cell<bool>;

/// An edge-triggered control pin that detects and records a transition in value from `false` to `true`.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct EdgeTriggeredControlPin {
    pin: Cell<bool>,
    triggered: Cell<bool>,
}
impl EdgeTriggeredControlPin {
    pub fn get(&self) -> bool {
        self.pin.get()
    }

    /// Set the pin value and record the transition if it goes from `false` to `true`.
    pub fn set(&self, value: bool) {
        self.triggered.set(self.triggered.get() | !self.pin.get() & value);
        self.pin.set(value);
    }

    pub fn triggered(&self) -> bool {
        self.triggered.get()
    }

    /// Trigger the edge detection by a pulse of the pin without changing its state.
    pub fn pulse(&self) {
        self.triggered.set(true);
    }

    /// Reset the edge detection on the pin without changing its state.
    pub fn reset(&self) {
        self.triggered.set(false);
    }
}

/// The set of functional pins used to interface with the Z80 CPU.
///
/// Control signals are `true` when they are active, which is a low level on the chip, and CLK is `true` when it is
/// high. WAIT, INT, NMI, RESET and BUSRQ are inputs, whereas CLK is toggled by the CPU itself.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct PinSet {
    pub address: Cell<u16>,
    pub data: Cell<u8>,

    pub m1: ControlPin,
    pub mreq: ControlPin,
    pub iorq: ControlPin,
    pub rd: ControlPin,
    pub wr: ControlPin,
    pub rfsh: ControlPin,
    pub halt: ControlPin,
    pub wait: ControlPin,
    pub int: ControlPin,
    pub nmi: EdgeTriggeredControlPin,
    pub reset: ControlPin,
    pub busrq: ControlPin,
    pub busack: ControlPin,
    pub clk: ControlPin,
}

/// The outputs of the CPU at an edge of its clock, except for HALT. Active signals are `true`, as in [`PinSet`].
/// Circuits that react to the changes of these outputs compare them with those of the previous edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Outputs {
    pub address: u16,
    pub data: u8,
    pub m1: bool,
    pub mreq: bool,
    pub iorq: bool,
    pub rd: bool,
    pub wr: bool,
    pub rfsh: bool,
    pub busack: bool,
}

impl Outputs {
    /// Returns whether the CPU reads an I/O port.
    pub fn is_io_read(&self) -> bool {
        self.iorq && self.rd
    }

    /// Returns whether the CPU writes an I/O port.
    pub fn is_io_write(&self) -> bool {
        self.iorq && self.wr
    }

    /// Returns the address of the I/O port that the CPU reads or writes, which is on A0-A7.
    pub fn port(&self) -> u8 {
        self.address as u8
    }

    /// Returns the I/O port that was written and its data, if the write cycle has just ended, given the outputs at the
    /// previous edge. This is when registers take their data.
    pub fn ended_io_write(&self, previous: &Self) -> Option<(u8, u8)> {
        (previous.is_io_write() && !self.is_io_write()).then_some((previous.port(), previous.data))
    }
}

impl From<&PinSet> for Outputs {
    fn from(pins: &PinSet) -> Self {
        Self {
            address: pins.address.get(),
            data: pins.data.get(),
            m1: pins.m1.get(),
            mreq: pins.mreq.get(),
            iorq: pins.iorq.get(),
            rd: pins.rd.get(),
            wr: pins.wr.get(),
            rfsh: pins.rfsh.get(),
            busack: pins.busack.get(),
        }
    }
}

impl fmt::Display for PinSet {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        writeln!(f, "Address: {:016b}", self.address.get())?;
        writeln!(f, "Data: {:08b}", self.data.get())?;
        writeln!(f, "{: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6}",
            "M1", "MREQ", "IORQ", "RD", "WR", "RFSH", "HALT", "WAIT", "INT", "NMI", "RESET", "BUSRQ", "BUSACK", "CLK")?;
        writeln!(f, "{: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6} | {: >6}",
            self.m1.get(),
            self.mreq.get(),
            self.iorq.get(),
            self.rd.get(),
            self.wr.get(),
            self.rfsh.get(),
            self.halt.get(),
            self.wait.get(),
            self.int.get(),
            self.nmi.get(),
            self.reset.get(),
            self.busrq.get(),
            self.busack.get(),
            self.clk.get(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_edge_triggered_control_pin_get_set() {
        let pin = EdgeTriggeredControlPin::default();
        pin.set(true);
        assert!(pin.get());
        assert!(pin.triggered());
        pin.set(false);
        assert!(!pin.get());
        assert!(pin.triggered());
    }

    #[test]
    fn test_edge_triggered_control_pin_pulse_reset() {
        let pin = EdgeTriggeredControlPin::default();
        pin.pulse();
        assert!(!pin.get());
        assert!(pin.triggered());
        pin.reset();
        assert!(!pin.get());
        assert!(!pin.triggered());
    }
}

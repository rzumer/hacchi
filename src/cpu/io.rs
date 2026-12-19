use std::cell::Cell;
use std::fmt;

pub type AddressPins<T> = Cell<T>;
pub type DataPins<T> = Cell<T>;
pub type ControlPin = Cell<bool>;

/// An edge-triggered control pin that detects and records a transition in value from `false` to `true`.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct EdgeTriggeredControlPin {
    pin: Cell<bool>,
    triggered: Cell<bool>,
}
impl EdgeTriggeredControlPin {
    pub fn new(value: bool) -> Self {
        Self { pin: Cell::new(value), triggered: Cell::new(false) }
    }

    pub fn get(&self) -> bool {
        self.pin.get()
    }

    /// Set the pin value and record the edge transition if goes from `false` to `true`.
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
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct PinSet {
    pub address: AddressPins<u16>,
    pub data: DataPins<u8>,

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
    fn test_control_pin_get_set() {
        let pin = ControlPin::new(false);
        assert_eq!(pin.get(), false);
        pin.set(true);
        assert_eq!(pin.get(), true);
    }

    #[test]
    fn test_edge_triggered_control_pin_get_set() {
        let pin = EdgeTriggeredControlPin::new(false);
        pin.set(true);
        assert_eq!(pin.get(), true);
        assert_eq!(pin.triggered(), true);
        pin.set(false);
        assert_eq!(pin.get(), false);
        assert_eq!(pin.triggered(), true);
    }

    #[test]
    fn test_edge_triggered_control_pin_pulse_reset() {
        let pin = EdgeTriggeredControlPin::new(false);
        pin.pulse();
        assert_eq!(pin.get(), false);
        assert_eq!(pin.triggered(), true);
        pin.reset();
        assert_eq!(pin.get(), false);
        assert_eq!(pin.triggered(), false);
    }
}

use std::cell::Cell;
use std::fmt;

pub type AddressPins<T> = Cell<T>;
pub type DataPins<T> = Cell<T>;
pub type ControlPin = Cell<bool>;

/// The set of functional pins used to interface with the Z80 CPU.
#[derive(Clone, Debug, Default)]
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
    pub nmi: ControlPin,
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
    fn test_control_pin() {
        let pin = ControlPin::new(false);
        assert_eq!(pin.get(), false);
        pin.set(true);
        assert_eq!(pin.get(), true);
    }
}

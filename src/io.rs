use std::cell::Cell;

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

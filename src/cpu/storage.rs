use super::register::*;
use std::ops::{Index, IndexMut};

/// Represents a single-byte register.
/// This type is not inherently bound to a `SingleRegisterType`,
/// so that implementations may lay out their internal storage as desired.
pub type Register = u8;

/// Represents a pair of single-byte registers.
/// This type is not inherently bound to a `RegisterPairType`,
/// so that implementations may lay out their internal storage as desired.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RegisterPair {
    pub high: Register,
    pub low: Register,
}

impl RegisterPair {
    pub fn from_u16(value: u16) -> Self {
        let mut output = RegisterPair::default();
        output.set_full(value);

        output
    }

    pub fn full(self) -> u16 {
        u16::from_be_bytes([self.high, self.low])
    }

    pub fn set_full(&mut self, value: u16) {
        let bytes = value.to_be_bytes();
        self.high = bytes[0];
        self.low = bytes[1];
    }
}

/// Represents the standard set of registers in a Z80 CPU.
///
/// Provides interfaces to read and write any register or
/// register pair available.
#[derive(Default)]
pub struct RegisterSet {
    /// All Z80 register pairs, indexed by their order in `dez80::register::RegisterPairType`.
    registers: [RegisterPair; 14],
}

impl RegisterSet {
    pub fn flag(&self, flag: Flag) -> bool {
        self[RegisterPairType::AF].low & (flag as u8) > 0
    }

    pub fn set_flag(&mut self, flag: Flag, on: bool) {
        self[RegisterPairType::AF].low = if on {
            self[RegisterPairType::AF].low | flag as u8
        } else {
            self[RegisterPairType::AF].low & !(flag as u8)
        }
    }
}

impl Index<SingleRegisterType> for RegisterSet {
    type Output = Register;

    fn index(&self, register: SingleRegisterType) -> &Self::Output {
        match register.to_register_pair_type() {
            (reg, RegisterOrder::High) => &self[reg].high,
            (reg, RegisterOrder::Low) => &self[reg].low,
        }
    }
}

impl IndexMut<SingleRegisterType> for RegisterSet {
    fn index_mut(&mut self, register: SingleRegisterType) -> &mut Self::Output {
        match register.to_register_pair_type() {
            (reg, RegisterOrder::High) => &mut self[reg].high,
            (reg, RegisterOrder::Low) => &mut self[reg].low,
        }
    }
}

impl Index<RegisterPairType> for RegisterSet {
    type Output = RegisterPair;

    fn index(&self, register_pair: RegisterPairType) -> &Self::Output {
        &self.registers[register_pair as usize]
    }
}

impl IndexMut<RegisterPairType> for RegisterSet {
    fn index_mut(&mut self, register_pair: RegisterPairType) -> &mut Self::Output {
        &mut self.registers[register_pair as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RegisterPairType::*;
    use SingleRegisterType::*;

    #[test]
    fn set_high_register_pair() {
        let mut rp = RegisterPair::from_u16(0);
        rp.high = 0x0F;
        assert_eq!(0x0F00, rp.full());
    }

    #[test]
    fn set_low_register_pair() {
        let mut rp = RegisterPair::from_u16(0);
        rp.low = 0xF0;
        assert_eq!(0x00F0, rp.full());
    }

    #[test]
    fn set_full_register_pair() {
        let mut rp = RegisterPair::from_u16(0);
        rp.set_full(0xF00F);
        assert_eq!(0xF0, rp.high);
        assert_eq!(0x0F, rp.low);
    }

    #[test]
    fn set_register_set_pair() {
        let mut rs = RegisterSet::default();
        // Write to one register pair in the set.
        rs[AF].set_full(0x0FF0);

        // Ensure that the BC register pair neighbours AF as expected.
        assert_eq!((AF as usize) + 1, BC as usize);
        // Ensure that the written pair's neighbour is untouched.
        assert_eq!(RegisterPair::default(), rs[BC]);

        // Ensure that the written pair's high and low registers were changed.
        assert_eq!(0x0F, rs[AF].high);
        assert_eq!(0xF0, rs[AF].low);
    }

    #[test]
    fn set_disjoint_flags() {
        let mut rs = RegisterSet::default();
        rs[F] = 0b10101010;

        assert_eq!(true, rs.flag(Flag::S));
        assert_eq!(false, rs.flag(Flag::Z));
        assert_eq!(true, rs.flag(Flag::F5));
        assert_eq!(false, rs.flag(Flag::H));
        assert_eq!(true, rs.flag(Flag::F3));
        assert_eq!(false, rs.flag(Flag::PV));
        assert_eq!(true, rs.flag(Flag::N));
        assert_eq!(false, rs.flag(Flag::C));
    }

    #[test]
    fn set_overlapping_flag() {
        let mut rs = RegisterSet::default();
        rs.set_flag(Flag::PARITY, true);
        assert_eq!(Flag::OVERFLOW as u8, rs[F]);
    }

    #[test]
    fn set_register_set_flags() {
        let mut rs = RegisterSet::default();
        rs[F] = 0xF0;

        rs.set_flag(Flag::CARRY, true);
        assert_eq!(0xF0 | Flag::CARRY as u8, rs[AF].low);
    }
}

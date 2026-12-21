use super::register::*;
use std::fmt;
use std::ops::{Index, IndexMut};

/// Represents the standard set of registers in a Z80 CPU.
///
/// Provides interfaces to read and write any register or
/// register pair available.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct RegisterSet {
    /// All registers stored as pairs and indexed by `RegisterPairType`.
    registers: [u16; 14],
}

impl RegisterSet {
    pub fn flag(&self, flag: Flag) -> bool {
        self[SingleRegisterType::F] & (flag as u8) > 0
    }

    pub fn set_flag(&mut self, flag: Flag, on: bool) {
        self[SingleRegisterType::F] = if on {
            self[SingleRegisterType::F] | flag as u8
        } else {
            self[SingleRegisterType::F] & !(flag as u8)
        }
    }
}

impl Index<SingleRegisterType> for RegisterSet {
    type Output = u8;

    fn index(&self, register: SingleRegisterType) -> &Self::Output {
        let (register_pair, register_order) = register.to_register_pair_type();
        let ptr = &self.registers[register_pair as usize] as *const u16 as *const u8;

        unsafe {
            let order = register_order as usize;
            if cfg!(target_endian = "little") {
                &*ptr.add(!order & 1)
            } else {
                &*ptr.add(order & 1)
            }
        }
    }
}

impl IndexMut<SingleRegisterType> for RegisterSet {
    fn index_mut(&mut self, register: SingleRegisterType) -> &mut Self::Output {
        let (register_pair, register_order) = register.to_register_pair_type();
        let ptr = &mut self.registers[register_pair as usize] as *mut u16 as *mut u8;

        unsafe {
            let order = register_order as usize;
            if cfg!(target_endian = "little") {
                &mut *ptr.add(!order & 1)
            } else {
                &mut *ptr.add(order & 1)
            }
        }
    }
}

impl Index<RegisterPairType> for RegisterSet {
    type Output = u16;

    fn index(&self, register_pair: RegisterPairType) -> &Self::Output {
        &self.registers[register_pair as usize]
    }
}

impl IndexMut<RegisterPairType> for RegisterSet {
    fn index_mut(&mut self, register_pair: RegisterPairType) -> &mut Self::Output {
        &mut self.registers[register_pair as usize]
    }
}

impl fmt::Display for RegisterSet {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        use RegisterPairType::*;
        let register_types = [AF, BC, DE, HL, IX, IY, PC, SP, IR, WZ, AF_, BC_, DE_, HL_];
        let cell_width = 4;
        let border_width = register_types.len() * (cell_width + 3) - 1; // count padding and internal borders

        writeln!(f, "+{:-<border_width$}+", "",)?;
        for r#type in register_types {
            write!(f, "| {: >cell_width$} ", format!("{:?}", r#type))?;
        }
        writeln!(f, "|")?;
        for r#type in register_types {
            write!(f, "| {: >cell_width$} ", format!("{:04X}", self[r#type]))?;
        }
        writeln!(f, "|")?;
        writeln!(f, "+{:-<border_width$}+", "",)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RegisterPairType::*;
    use SingleRegisterType::*;

    #[test]
    fn index_single_registers() {
        let mut rs = RegisterSet::default();

        rs[AF] = 0x0102;
        assert_eq!(0x01, rs[A]);
        assert_eq!(0x02, rs[F]);
    }

    #[test]
    fn set_register_set_pair() {
        let mut rs = RegisterSet::default();
        // Write to one register pair in the set.
        rs[AF] = 0x0FF0;

        // Ensure that the BC register pair neighbours AF as expected.
        assert_eq!((AF as usize) + 1, BC as usize);
        // Ensure that the written pair's neighbour is untouched.
        assert_eq!(0, rs[BC]);

        // Ensure that the written pair's high and low registers were changed.
        assert_eq!(0x0F, rs[A]);
        assert_eq!(0xF0, rs[F]);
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
        assert_eq!(0, rs[F]);

        rs[F] = 0xF0;
        rs.set_flag(Flag::CARRY, true);
        assert_eq!(0xF0 | Flag::CARRY as u8, rs[F]);
    }

    #[test]
    fn format_register_set() {
        let rs = RegisterSet {
            registers: [
                0x0102, 0x0304, 0x0506, 0x0708, 0x090A, 0x0B0C, 0x0D0E, 0x0F10, 0x1112, 0x1314,
                0x1516, 0x1718, 0x191A, 0x1B1C,
            ],
        };

        let formatted = rs.to_string();
        println!("{}", formatted);

        for reg in rs.registers.iter() {
            assert!(
                formatted.contains(&format!("{reg:04X}")),
                "expected register value {reg:04X} not found"
            );
        }
    }
}

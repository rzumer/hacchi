use super::register::*;
use std::ops::{Index, IndexMut};

/// Represents a single-byte register.
/// This type is not inherently bound to a `SingleRegisterType`,
/// so that implementations may lay out their internal storage as desired.
pub type Register = u8;

/// Represents a pair of single-byte registers.
/// This type is not inherently bound to a `RegisterPairType`,
/// so that implementations may lay out their internal storage as desired.
#[derive(Clone, Copy, Default)]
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
    registers: [RegisterPair; 14]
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

    fn index(&self, r#type: SingleRegisterType) -> &Self::Output {
        use self::RegisterPairType::*;
        use self::SingleRegisterType::*;

        match r#type {
            A => &self[AF].high,
            F => &self[AF].low,
            B => &self[BC].high,
            C => &self[BC].low,
            D => &self[DE].high,
            E => &self[DE].low,
            H => &self[HL].high,
            L => &self[HL].low,
            IXH => &self[IX].high,
            IXL => &self[IX].low,
            IYH => &self[IY].high,
            IYL => &self[IY].low,
            PCH => &self[PC].high,
            PCL => &self[PC].low,
            SPH => &self[SP].high,
            SPL => &self[SP].low,
            I => &self[IR].high,
            R => &self[IR].low,
            W => &self[WZ].high,
            Z => &self[WZ].low,
            A_ => &self[AF_].high,
            F_ => &self[AF_].low,
            B_ => &self[BC_].high,
            C_ => &self[BC_].low,
            D_ => &self[DE_].high,
            E_ => &self[DE_].low,
            H_ => &self[HL_].high,
            L_ => &self[HL_].low,
        }
    }
}

impl IndexMut<SingleRegisterType> for RegisterSet {
    fn index_mut(&mut self, r#type: SingleRegisterType) -> &mut Self::Output {
        use self::RegisterPairType::*;
        use self::SingleRegisterType::*;

        match r#type {
            A => &mut self[AF].high,
            F => &mut self[AF].low,
            B => &mut self[BC].high,
            C => &mut self[BC].low,
            D => &mut self[DE].high,
            E => &mut self[DE].low,
            H => &mut self[HL].high,
            L => &mut self[HL].low,
            IXH => &mut self[IX].high,
            IXL => &mut self[IX].low,
            IYH => &mut self[IY].high,
            IYL => &mut self[IY].low,
            PCH => &mut self[PC].high,
            PCL => &mut self[PC].low,
            SPH => &mut self[SP].high,
            SPL => &mut self[SP].low,
            I => &mut self[IR].high,
            R => &mut self[IR].low,
            W => &mut self[WZ].high,
            Z => &mut self[WZ].low,
            A_ => &mut self[AF_].high,
            F_ => &mut self[AF_].low,
            B_ => &mut self[BC_].high,
            C_ => &mut self[BC_].low,
            D_ => &mut self[DE_].high,
            E_ => &mut self[DE_].low,
            H_ => &mut self[HL_].high,
            L_ => &mut self[HL_].low,
        }
    }
}

impl Index<RegisterPairType> for RegisterSet {
    type Output = RegisterPair;

    fn index(&self, r#type: RegisterPairType) -> &Self::Output {
        &self.registers[r#type as usize]
    }
}

impl IndexMut<RegisterPairType> for RegisterSet {
    fn index_mut(&mut self, r#type: RegisterPairType) -> &mut Self::Output {
        &mut self.registers[r#type as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RegisterPairType::*;
    use SingleRegisterType::*;

    fn read_register_pair(register_pair: RegisterPairType) {
        let mut registers = RegisterSet::default();
        registers[register_pair].set_full(0xF00F);

        let (high, low) = register_pair.to_single_register_types();
        assert_eq!(0xF0, registers[high]);
        assert_eq!(0x0F, registers[low]);
        assert_eq!(0xF00F, registers[register_pair].full());
    }

    fn write_register_pair(register_pair: RegisterPairType) {
        let mut registers = RegisterSet::default();
        let (high, low) = register_pair.to_single_register_types();

        registers[high] = 0xF0;
        registers[low] = 0x0F;
        assert_eq!(0xF00F, registers[register_pair].full());

        registers[register_pair].set_full(0x0FF0);
        assert_eq!(0x0FF0, registers[register_pair].full());
    }

    #[test]
    fn set_full_register_pair() {
        let mut r = RegisterPair::from_u16(0);
        r.set_full(0xF00F);
        assert_eq!(0xF0, r.high);
        assert_eq!(0x0F, r.low);
    }

    #[test]
    fn set_high_register_pair() {
        let mut r = RegisterPair::from_u16(0);
        r.high = 0x0F;
        assert_eq!(0x0F00, r.full());
    }

    #[test]
    fn set_low_register_pair() {
        let mut r = RegisterPair::from_u16(0);
        r.low = 0xF0;
        assert_eq!(0x00F0, r.full());
    }

    #[test]
    fn set_disjoint_flags() {
        let mut r = RegisterSet::default();
        r[F] = 0b10101010;
        assert_eq!(true, r.flag(Flag::S));
        assert_eq!(false, r.flag(Flag::Z));
        assert_eq!(true, r.flag(Flag::F5));
        assert_eq!(false, r.flag(Flag::H));
        assert_eq!(true, r.flag(Flag::F3));
        assert_eq!(false, r.flag(Flag::PV));
        assert_eq!(true, r.flag(Flag::N));
        assert_eq!(false, r.flag(Flag::C));
    }

    #[test]
    fn set_overlapping_flag() {
        let mut r = RegisterSet::default();
        r.set_flag(Flag::PARITY, true);
        assert_eq!(Flag::OVERFLOW as u8, r[F]);
    }

    #[test]
    fn set_register_set_flags() {
        let mut registers = RegisterSet::default();
        registers[F] = 0xF0;

        registers.set_flag(Flag::CARRY, true);
        assert_eq!(0xF0 | Flag::CARRY as u8, registers[RegisterPairType::AF].low);
    }

    #[test]
    fn read_af() {
        read_register_pair(AF)
    }

    #[test]
    fn read_bc() {
        read_register_pair(BC)
    }

    #[test]
    fn read_de() {
        read_register_pair(DE)
    }

    #[test]
    fn read_hl() {
        read_register_pair(HL)
    }

    #[test]
    fn read_ix() {
        read_register_pair(IX)
    }

    #[test]
    fn read_iy() {
        read_register_pair(IY)
    }

    #[test]
    fn read_pc() {
        read_register_pair(PC)
    }

    #[test]
    fn read_sp() {
        read_register_pair(SP)
    }

    #[test]
    fn read_ir() {
        read_register_pair(IR)
    }

    #[test]
    fn read_wz() {
        read_register_pair(WZ)
    }

    #[test]
    fn read_af_() {
        read_register_pair(AF_)
    }

    #[test]
    fn read_bc_() {
        read_register_pair(BC_)
    }

    #[test]
    fn read_de_() {
        read_register_pair(DE_)
    }

    #[test]
    fn read_hl_() {
        read_register_pair(HL_)
    }

    #[test]
    fn write_af() {
        write_register_pair(AF)
    }

    #[test]
    fn write_bc() {
        write_register_pair(BC)
    }

    #[test]
    fn write_de() {
        write_register_pair(DE)
    }

    #[test]
    fn write_hl() {
        write_register_pair(HL)
    }

    #[test]
    fn write_ix() {
        write_register_pair(IX)
    }

    #[test]
    fn write_iy() {
        write_register_pair(IY)
    }

    #[test]
    fn write_pc() {
        write_register_pair(PC)
    }

    #[test]
    fn write_sp() {
        write_register_pair(SP)
    }

    #[test]
    fn write_ir() {
        write_register_pair(IR)
    }

    #[test]
    fn write_wz() {
        write_register_pair(WZ)
    }

    #[test]
    fn write_af_() {
        write_register_pair(AF_)
    }

    #[test]
    fn write_bc_() {
        write_register_pair(BC_)
    }

    #[test]
    fn write_de_() {
        write_register_pair(DE_)
    }

    #[test]
    fn write_hl_() {
        write_register_pair(HL_)
    }
}

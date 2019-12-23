use std::ops::{Index, IndexMut};
use super::register::*;

/// Represents a single-byte register.
/// This type is not inherently bound to a `SingleSingleRegisterType`,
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

/// Represents a set of Z80 status flags as stored in a register.
/// The backing data is a `Register` stored as a reference.
pub struct FlagSet<'a> {
    pub full: &'a Register,
}

impl<'a> FlagSet<'a> {
    pub fn flag(&self, flag: Flag) -> bool {
        *self.full & (flag as u8) > 0
    }
}

impl<'a> From<&'a u8> for FlagSet<'a> {
    fn from(value: &'a u8) -> Self {
        FlagSet { full: value }
    }
}

/// A mutable variant of `FlagSet`.
pub struct FlagSetMut<'a> {
    pub full: &'a mut Register,
}

impl<'a> FlagSetMut<'a> {
    pub fn flag(&self, flag: Flag) -> bool {
        *self.full & (flag as u8) > 0
    }

    pub fn set_flag(&mut self, flag: Flag, on: bool) {
        *self.full = if on {
            *self.full | flag as u8
        } else {
            *self.full & !(flag as u8)
        }
    }
}

impl<'a> From<&'a mut u8> for FlagSetMut<'a> {
    fn from(value: &'a mut u8) -> Self {
        FlagSetMut { full: value }
    }
}

/// Represents the standard set of registers in a Z80 CPU.
///
/// Provides interfaces to read and write any register or
/// register pair available.
#[derive(Default)]
pub struct RegisterSet {
    af: RegisterPair,
    bc: RegisterPair,
    de: RegisterPair,
    hl: RegisterPair,
    ix: RegisterPair,
    iy: RegisterPair,
    pc: RegisterPair,
    sp: RegisterPair,
    ir: RegisterPair,
    wz: RegisterPair,
    af_: RegisterPair,
    bc_: RegisterPair,
    de_: RegisterPair,
    hl_: RegisterPair,
}

impl RegisterSet {
    pub fn flags(&self) -> FlagSet {
        (&self.af.low).into()
    }

    pub fn flags_mut(&mut self) -> FlagSetMut {
        (&mut self.af.low).into()
    }

    pub fn read(&self, register: SingleRegisterType) -> u8 {
        self[register]
    }

    pub fn read_pair(&self, register_pair: RegisterPairType) -> u16 {
        self[register_pair].full()
    }

    pub fn set(&mut self, register: SingleRegisterType, value: u8) {
        self[register] = value
    }

    pub fn set_pair(&mut self, register_pair: RegisterPairType, value: u16) {
        self[register_pair].set_full(value)
    }
}

impl Index<SingleRegisterType> for RegisterSet {
    type Output = Register;

    fn index(&self, r#type: SingleRegisterType) -> &Self::Output {
        use self::SingleRegisterType::*;

        match r#type {
            A => &self.af.high,
            F => &self.af.low,
            B => &self.bc.high,
            C => &self.bc.low,
            D => &self.de.high,
            E => &self.de.low,
            H => &self.hl.high,
            L => &self.hl.low,
            IXH => &self.ix.high,
            IXL => &self.ix.low,
            IYH => &self.iy.high,
            IYL => &self.iy.low,
            PCH => &self.pc.high,
            PCL => &self.pc.low,
            SPH => &self.sp.high,
            SPL => &self.sp.low,
            I => &self.ir.high,
            R => &self.ir.low,
            W => &self.wz.high,
            Z => &self.wz.low,
            A_ => &self.af_.high,
            F_ => &self.af_.low,
            B_ => &self.bc_.high,
            C_ => &self.bc_.low,
            D_ => &self.de_.high,
            E_ => &self.de_.low,
            H_ => &self.hl_.high,
            L_ => &self.hl_.low,
        }
    }
}

impl IndexMut<SingleRegisterType> for RegisterSet {
    fn index_mut(&mut self, r#type: SingleRegisterType) -> &mut Self::Output {
        use self::SingleRegisterType::*;

        match r#type {
            A => &mut self.af.high,
            F => &mut self.af.low,
            B => &mut self.bc.high,
            C => &mut self.bc.low,
            D => &mut self.de.high,
            E => &mut self.de.low,
            H => &mut self.hl.high,
            L => &mut self.hl.low,
            IXH => &mut self.ix.high,
            IXL => &mut self.ix.low,
            IYH => &mut self.iy.high,
            IYL => &mut self.iy.low,
            PCH => &mut self.pc.high,
            PCL => &mut self.pc.low,
            SPH => &mut self.sp.high,
            SPL => &mut self.sp.low,
            I => &mut self.ir.high,
            R => &mut self.ir.low,
            W => &mut self.wz.high,
            Z => &mut self.wz.low,
            A_ => &mut self.af_.high,
            F_ => &mut self.af_.low,
            B_ => &mut self.bc_.high,
            C_ => &mut self.bc_.low,
            D_ => &mut self.de_.high,
            E_ => &mut self.de_.low,
            H_ => &mut self.hl_.high,
            L_ => &mut self.hl_.low,
        }
    }
}

impl Index<RegisterPairType> for RegisterSet {
    type Output = RegisterPair;

    fn index(&self, r#type: RegisterPairType) -> &Self::Output {
        use self::RegisterPairType::*;

        match r#type {
            AF => &self.af,
            BC => &self.bc,
            DE => &self.de,
            HL => &self.hl,
            IX => &self.ix,
            IY => &self.iy,
            PC => &self.pc,
            SP => &self.sp,
            IR => &self.ir,
            WZ => &self.wz,
            AF_ => &self.af_,
            BC_ => &self.bc_,
            DE_ => &self.de_,
            HL_ => &self.hl_,
        }
    }
}

impl IndexMut<RegisterPairType> for RegisterSet {
    fn index_mut(&mut self, r#type: RegisterPairType) -> &mut Self::Output {
        use self::RegisterPairType::*;

        match r#type {
            AF => &mut self.af,
            BC => &mut self.bc,
            DE => &mut self.de,
            HL => &mut self.hl,
            IX => &mut self.ix,
            IY => &mut self.iy,
            PC => &mut self.pc,
            SP => &mut self.sp,
            IR => &mut self.ir,
            WZ => &mut self.wz,
            AF_ => &mut self.af_,
            BC_ => &mut self.bc_,
            DE_ => &mut self.de_,
            HL_ => &mut self.hl_,
        }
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
        assert_eq!(0xF0, registers.read(high));
        assert_eq!(0x0F, registers.read(low));
        assert_eq!(0xF00F, registers.read_pair(register_pair));
    }

    fn write_register_pair(register_pair: RegisterPairType) {
        let mut registers = RegisterSet::default();
        let (high, low) = register_pair.to_single_register_types();

        registers.set(high, 0xF0);
        registers.set(low, 0x0F);
        assert_eq!(0xF00F, registers.read_pair(register_pair));

        registers.set_pair(register_pair, 0x0FF0);
        assert_eq!(0x0FF0, registers.read_pair(register_pair));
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
        let mut flag_data = 0_u8;
        let flags: FlagSetMut = (&mut flag_data).into();
        *flags.full = 0b10101010;
        assert_eq!(true, flags.flag(Flag::S));
        assert_eq!(false, flags.flag(Flag::Z));
        assert_eq!(true, flags.flag(Flag::F5));
        assert_eq!(false, flags.flag(Flag::H));
        assert_eq!(true, flags.flag(Flag::F3));
        assert_eq!(false, flags.flag(Flag::PV));
        assert_eq!(true, flags.flag(Flag::N));
        assert_eq!(false, flags.flag(Flag::C));
    }

    #[test]
    fn set_overlapping_flag() {
        let mut flag_data = 0_u8;
        let mut flags: FlagSetMut = (&mut flag_data).into();
        flags.set_flag(Flag::PARITY, true);
        assert_eq!(Flag::OVERFLOW as u8, *flags.full);
    }

    #[test]
    fn set_register_set_flags() {
        let mut registers = RegisterSet::default();
        registers.set(F, 0xF0);

        let mut flags = registers.flags_mut();
        flags.set_flag(Flag::CARRY, true);
        assert_eq!(0xF0 | Flag::CARRY as u8, registers.af.low);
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

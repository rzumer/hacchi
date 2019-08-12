use crate::register::*;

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
        use self::SingleRegisterType::*;

        match register {
            A => self.af.high,
            F => self.af.low,
            B => self.bc.high,
            C => self.bc.low,
            D => self.de.high,
            E => self.de.low,
            H => self.hl.high,
            L => self.hl.low,
            IXH => self.ix.high,
            IXL => self.ix.low,
            IYH => self.iy.high,
            IYL => self.iy.low,
            PCH => self.pc.high,
            PCL => self.pc.low,
            SPH => self.sp.high,
            SPL => self.sp.low,
            I => self.ir.high,
            R => self.ir.low,
            W => self.wz.high,
            Z => self.wz.low,
            A_ => self.af_.high,
            F_ => self.af_.low,
            B_ => self.bc_.high,
            C_ => self.bc_.low,
            D_ => self.de_.high,
            E_ => self.de_.low,
            H_ => self.hl_.high,
            L_ => self.hl_.low,
        }
    }

    pub fn read_pair(&self, register_pair: RegisterPairType) -> u16 {
        use self::RegisterPairType::*;

        match register_pair {
            AF => self.af.full(),
            BC => self.bc.full(),
            DE => self.de.full(),
            HL => self.hl.full(),
            IX => self.ix.full(),
            IY => self.iy.full(),
            PC => self.pc.full(),
            SP => self.sp.full(),
            IR => self.ir.full(),
            WZ => self.wz.full(),
            AF_ => self.af_.full(),
            BC_ => self.bc_.full(),
            DE_ => self.de_.full(),
            HL_ => self.hl_.full(),
        }
    }

    pub fn write(&mut self, register: SingleRegisterType, value: u8) {
        use self::SingleRegisterType::*;

        match register {
            A => self.af.high = value,
            F => self.af.low = value,
            B => self.bc.high = value,
            C => self.bc.low = value,
            D => self.de.high = value,
            E => self.de.low = value,
            H => self.hl.high = value,
            L => self.hl.low = value,
            IXH => self.ix.high = value,
            IXL => self.ix.low = value,
            IYH => self.iy.high = value,
            IYL => self.iy.low = value,
            PCH => self.pc.high = value,
            PCL => self.pc.low = value,
            SPH => self.sp.high = value,
            SPL => self.sp.low = value,
            I => self.ir.high = value,
            R => self.ir.low = value,
            W => self.wz.high = value,
            Z => self.wz.low = value,
            A_ => self.af_.high = value,
            F_ => self.af_.low = value,
            B_ => self.bc_.high = value,
            C_ => self.bc_.low = value,
            D_ => self.de_.high = value,
            E_ => self.de_.low = value,
            H_ => self.hl_.high = value,
            L_ => self.hl_.low = value,
        }
    }

    pub fn write_pair(&mut self, register_pair: RegisterPairType, value: u16) {
        use self::RegisterPairType::*;

        match register_pair {
            AF => self.af.set_full(value),
            BC => self.bc.set_full(value),
            DE => self.de.set_full(value),
            HL => self.hl.set_full(value),
            IX => self.ix.set_full(value),
            IY => self.iy.set_full(value),
            PC => self.pc.set_full(value),
            SP => self.sp.set_full(value),
            IR => self.ir.set_full(value),
            WZ => self.wz.set_full(value),
            AF_ => self.af_.set_full(value),
            BC_ => self.bc_.set_full(value),
            DE_ => self.de_.set_full(value),
            HL_ => self.hl_.set_full(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        registers.write(SingleRegisterType::F, 0xF0);

        let mut flags = registers.flags_mut();
        flags.set_flag(Flag::CARRY, true);
        assert_eq!(0xF0 | Flag::CARRY as u8, registers.af.low);
    }

    #[test]
    fn read_af() {
        let mut registers = RegisterSet::default();
        registers.af.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::A));
        assert_eq!(0x0F, registers.read(SingleRegisterType::F));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::AF));
    }

    #[test]
    fn read_bc() {
        let mut registers = RegisterSet::default();
        registers.bc.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::B));
        assert_eq!(0x0F, registers.read(SingleRegisterType::C));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::BC));
    }

    #[test]
    fn read_de() {
        let mut registers = RegisterSet::default();
        registers.de.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::D));
        assert_eq!(0x0F, registers.read(SingleRegisterType::E));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::DE));
    }

    #[test]
    fn read_hl() {
        let mut registers = RegisterSet::default();
        registers.hl.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::H));
        assert_eq!(0x0F, registers.read(SingleRegisterType::L));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::HL));
    }

    #[test]
    fn read_ix() {
        let mut registers = RegisterSet::default();
        registers.ix.set_full(0xF00F);

        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::IX));
    }

    #[test]
    fn read_iy() {
        let mut registers = RegisterSet::default();
        registers.iy.set_full(0xF00F);

        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::IY));
    }

    #[test]
    fn read_pc() {
        let mut registers = RegisterSet::default();
        registers.pc.set_full(0xF00F);

        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::PC));
    }

    #[test]
    fn read_sp() {
        let mut registers = RegisterSet::default();
        registers.sp.set_full(0xF00F);

        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::SP));
    }

    #[test]
    fn read_ir() {
        let mut registers = RegisterSet::default();
        registers.ir.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::I));
        assert_eq!(0x0F, registers.read(SingleRegisterType::R));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::IR));
    }

    #[test]
    fn read_af_() {
        let mut registers = RegisterSet::default();
        registers.af_.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::A_));
        assert_eq!(0x0F, registers.read(SingleRegisterType::F_));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::AF_));
    }

    #[test]
    fn read_bc_() {
        let mut registers = RegisterSet::default();
        registers.bc_.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::B_));
        assert_eq!(0x0F, registers.read(SingleRegisterType::C_));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::BC_));
    }

    #[test]
    fn read_de_() {
        let mut registers = RegisterSet::default();
        registers.de_.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::D_));
        assert_eq!(0x0F, registers.read(SingleRegisterType::E_));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::DE_));
    }

    #[test]
    fn read_hl_() {
        let mut registers = RegisterSet::default();
        registers.hl_.set_full(0xF00F);

        assert_eq!(0xF0, registers.read(SingleRegisterType::H_));
        assert_eq!(0x0F, registers.read(SingleRegisterType::L_));
        assert_eq!(0xF00F, registers.read_pair(RegisterPairType::HL_));
    }

    #[test]
    fn write_af() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::A, 0xF0);
        registers.write(SingleRegisterType::F, 0x0F);
        assert_eq!(0xF00F, registers.af.full());

        registers.write_pair(RegisterPairType::AF, 0x0FF0);
        assert_eq!(0x0FF0, registers.af.full());
    }

    #[test]
    fn write_bc() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::B, 0xF0);
        registers.write(SingleRegisterType::C, 0x0F);
        assert_eq!(0xF00F, registers.bc.full());

        registers.write_pair(RegisterPairType::BC, 0x0FF0);
        assert_eq!(0x0FF0, registers.bc.full());
    }

    #[test]
    fn write_de() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::D, 0xF0);
        registers.write(SingleRegisterType::E, 0x0F);
        assert_eq!(0xF00F, registers.de.full());

        registers.write_pair(RegisterPairType::DE, 0x0FF0);
        assert_eq!(0x0FF0, registers.de.full());
    }

    #[test]
    fn write_hl() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::H, 0xF0);
        registers.write(SingleRegisterType::L, 0x0F);
        assert_eq!(0xF00F, registers.hl.full());

        registers.write_pair(RegisterPairType::HL, 0x0FF0);
        assert_eq!(0x0FF0, registers.hl.full());
    }

    #[test]
    fn write_ix() {
        let mut registers = RegisterSet::default();

        registers.write_pair(RegisterPairType::IX, 0xF00F);
        assert_eq!(0xF00F, registers.ix.full());
    }

    #[test]
    fn write_iy() {
        let mut registers = RegisterSet::default();

        registers.write_pair(RegisterPairType::IY, 0xF00F);
        assert_eq!(0xF00F, registers.iy.full());
    }

    #[test]
    fn write_pc() {
        let mut registers = RegisterSet::default();

        registers.write_pair(RegisterPairType::PC, 0xF00F);
        assert_eq!(0xF00F, registers.pc.full());
    }

    #[test]
    fn write_sp() {
        let mut registers = RegisterSet::default();

        registers.write_pair(RegisterPairType::SP, 0xF00F);
        assert_eq!(0xF00F, registers.sp.full());
    }

    #[test]
    fn write_ir() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::I, 0xF0);
        registers.write(SingleRegisterType::R, 0x0F);
        assert_eq!(0xF00F, registers.ir.full());

        registers.write_pair(RegisterPairType::IR, 0x0FF0);
        assert_eq!(0x0FF0, registers.ir.full());
    }

    #[test]
    fn write_af_() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::A_, 0xF0);
        registers.write(SingleRegisterType::F_, 0x0F);
        assert_eq!(0xF00F, registers.af_.full());

        registers.write_pair(RegisterPairType::AF_, 0x0FF0);
        assert_eq!(0x0FF0, registers.af_.full());
    }

    #[test]
    fn write_bc_() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::B_, 0xF0);
        registers.write(SingleRegisterType::C_, 0x0F);
        assert_eq!(0xF00F, registers.bc_.full());

        registers.write_pair(RegisterPairType::BC_, 0x0FF0);
        assert_eq!(0x0FF0, registers.bc_.full());
    }

    #[test]
    fn write_de_() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::D_, 0xF0);
        registers.write(SingleRegisterType::E_, 0x0F);
        assert_eq!(0xF00F, registers.de_.full());

        registers.write_pair(RegisterPairType::DE_, 0x0FF0);
        assert_eq!(0x0FF0, registers.de_.full());
    }

    #[test]
    fn write_hl_() {
        let mut registers = RegisterSet::default();

        registers.write(SingleRegisterType::H_, 0xF0);
        registers.write(SingleRegisterType::L_, 0x0F);
        assert_eq!(0xF00F, registers.hl_.full());

        registers.write_pair(RegisterPairType::HL_, 0x0FF0);
        assert_eq!(0x0FF0, registers.hl_.full());
    }
}

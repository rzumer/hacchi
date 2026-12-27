//! The circuits that the PC-8001mkIISR has in addition to those of the PC-8001mkII: the ROM of N80SR-BASIC, two more
//! planes of graphics RAM with other graphics modes (see [`display`]) and a circuit that writes to several planes at
//! once (see [`alu`]), a high speed mode, where the CPU can use this RAM while it is displayed, and a YM2203 (see
//! [`sound`]).
//!
//! No schematic of the whole machine was found. Its behavior comes from these sources:
//! - ROM: the ROMs of the machine. The addresses are those of N80SR-BASIC 1.0 unless noted.
//! - QR: NEC's reference card, which a photograph shows (<https://hachibitto.com/jvcc/makers/view_model.php?id=78>).
//! - TM: PC-8801mkIISR テクニカルマップ 2 (今野博晴 and 平間勝, 秀和システムトレーディング, 1985), whose appendix has the
//!   schematic of the PC-8001mkIISR. Only a photograph of its sheet with the CPU was available.
//! - MM: 月刊マイコン, March 1985, pp. 231 to 237.
//! - PiO: PiO, April 1985, pp. 36 and 37.
//! - KK: a comparison of the two SR machines by 懐古庵
//!   (<http://web.archive.org/web/20040706052010/http://cdlmaster.ld.infoseek.co.jp:80/data88/diffsr.htm>).
//! - ZK: a USB keyboard adapter on the PORT connector (<https://pasopia700.blogspot.com/2024/07/pc-8801mk2usb.html>).
//!
//! The machine starts with the ROM of N80-BASIC and N-BASIC, which starts N80SR-BASIC instead if DIP switch 1 is on
//! (N80-BASIC 1.2, 0046). Holding SHIFT cancels this switch (7D7F), and holding CTRL inverts switch 2 (4423).
//!
//! The memory map has these additions (MM p. 233):
//! - Bit 7 of port 33 replaces the ROM at 0000-7FFF with that of N80SR-BASIC, which selects **N80SR mode**.
//! - Bit 0 of port 71 then chooses between two ROMs at 6000-7FFF: 1 for the rest of BASIC, and 0 for its graphics
//!   routines. The expansion ROM only appears in the other modes.
//! - Writing any value to ports 5C, 5D and 5E selects the first, the second and the third plane of the graphics RAM at
//!   8000-BFFF. Reading port 5C gives the bit of the plane that is selected (KK), and 1 on the upper 5 bits, as
//!   measured on the PC-8801 (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/232>).
//!
//! Software reads ports 33 and 71 back, and changes some of their bits (ROM 607C and 24A0). A reset must clear port 33,
//! since the machine starts with the other ROM, and set bit 0 of port 71, since N80SR-BASIC starts from 7D7F in the
//! first of its two ROMs without writing to this port.
//!
//! Addresses of ports without a function read as FF, since resistors pull up the data bus of the CPU (TM, MR24).
//!
//! ## Speed
//! The CPU has no WAIT states, not even in opcode fetches. The durations of two programs on a real machine confirm this
//! (<http://web.archive.org/web/20040705001521/http://cdlmaster.ld.infoseek.co.jp:80/data88/bench88.htm>). One in
//! machine code, which runs from the RAM, takes 47.24 s with the text displayed and 33.95 s without (1-b), as here,
//! where the exact durations are 47.246 s and 33.953 s. The page divides the time that BASIC gives for many runs, which
//! lacks fractions of a second. One in N-BASIC, which runs from the ROM, takes 1585 s with the text displayed (1-a),
//! against 1584 s here. A logic analyzer shows N80SR-BASIC reading rows 2 and 1 of the keyboard 54.585 µs apart while A
//! is held (ZK), or 218 clock periods, as here. DIP switch 3 adds a WAIT state to each access to 0000-7FFF, for the
//! sake of slow RAM cards (QR).
//!
//! The CPU and the display take turns to use the graphics RAM (KK, MM p. 233), so the CPU does not stop for it like on
//! the PC-8001mkII. DIP switch 5 selects the speed of that machine instead (QR), by connecting another source of BUSRQ
//! besides the DMA controller (TM). It only matters while the graphics RAM is selected and displayed, and has no effect
//! in N80SR mode, which always has the high speed (PiO p. 36, <http://www.kiwi-us.com/~ohta/pc88/dipsw.htm>).
//!
//! The switch is taken not to bring back the WAIT state that opcode fetches have on the PC-8001mkII, since it is only
//! connected to BUSRQ. Programs that only use the text are then as fast as with the high speed, although NEC writes
//! that the speed is that of the PC-8001mkII. The measurements of PiO (p. 36) agree with this: a game with text only
//! ran 1.004 times as fast in N-BASIC with the high speed, and another one 1.08 times in N80-BASIC, while this WAIT
//! state makes a difference of about 1.13.
//!
//! The DMA controller still stops the CPU to read the text from the main RAM, in every mode (KK). This RAM is a single
//! bank of 64 KB, like on the PC-8001mkII (RAM1 to RAM8 on a photograph of the board,
//! <https://posfie.com/@mucom88/p/eSimK9I?page=9>).
//!
//! ## Other differences
//! - The cassette interface only has the rate of 600 baud (see [`crate::pc8001::serial`]).
//! - There is a single slot.
//! - The PORT connector takes the place of the general-purpose one. It has the columns of the keyboard and the address
//!   lines A0 to A3, which select one of 16 rows, for a joystick that presses keys (leaflet on the same page as QR;
//!   I/O, September 1986, pp. 164 and 165) or the keyboard of the PC-8801mkII (マイコンBASICマガジン, March 1985,
//!   p. 32). It may be the general-purpose interface in the tables of MM (p. 237) and PiO (p. 36), as two owners call
//!   it a general-purpose input interface (ZK, <http://www5f.biglobe.ne.jp/~apaslothy/cgi_bin/adiary/adiary.cgi/073>).
//!
//! The following is not emulated:
//! - The keyboard of the PC-8801mkII on the PORT connector. N80SR-BASIC reads its TAB, HELP and other keys at port 0A
//!   (ROM 0891).
//! - The second level of the kanji ROM.
//! - DIP switch 4, which chooses between the signals of the two slots of the PC-8001mkII for the only one here (QR).
//!
//! The following is assumed:
//! - Everything that these sources do not mention works like on the PC-8001mkII, such as the levels of the monochrome
//!   video output, and the effect of a reset on ports 10, 30 and 40.
//! - In high speed, each access of the CPU to the graphics RAM has two WAIT states while graphics are displayed,
//!   including during the horizontal retraces, and none otherwise. No measurement was found on this machine. This is
//!   what was measured on a PC-8801FH at 4 MHz, which also has such a mode
//!   (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/190>, 225, 258, 261 and 266). A third one comes there for the
//!   accesses that begin in a certain 8% of the 8 dots of the display, or about 1 out of 12, probably because the
//!   display then reads the same RAM. It is left out, as neither the length nor the position of this window is known on
//!   this machine.
//! - With the speed of the PC-8001mkII, the CPU stops at the same times as on that machine, and accesses to the
//!   graphics RAM have no WAIT states, except while the ALU is on (see [`alu`]).
//! - The WAIT state of DIP switch 3 is for reads and writes, whatever is at these addresses.
//! - Ports 30, 40, 50 and 51 are not repeated at other addresses. The ROM writes to ports 32 and 34, where the
//!   PC-8001mkII repeats port 30, and the YM2203 has some of the addresses of port 40.
//! - Bit 0 of port 31 has no effect in N80SR mode, and the bits of port 71 without a function read as 1.
//! - The columns of the PORT connector are the same lines as those of the keyboard, so a joystick and keys together can
//!   make other keys appear as pressed. According to an owner, NEC's User's Guide says that both share an interface
//!   (<https://pasopia700.blogspot.com/2013/11/80srusb.html>). An adapter that is wired straight to these lines
//!   disables CTRL, SHIFT, GRAPH and カナ on the keyboard of the machine (ZK), which it could not do if the lines were
//!   separate. These keys have a diode, so they do not pull their column down as far as the others, and the adapter
//!   probably drives it high.
//! - A column that is low has no effect on the joystick, as with the diodes of an adapter for the keyboard connector of
//!   the PC-8801 series, which has the same lines (マイコンBASICマガジン, November 1985, p. 35). The joystick of I/O
//!   has no diodes, so its contacts can make others appear as closed, like the keys of the keyboard.

mod alu;
mod display;
mod sound;

use super::super::board::FLOATING_BUS;
use super::super::expansion::RamCard;
use super::super::ROM_SIZE;
use crate::cpu::io::Outputs;
use alu::Alu;
pub use display::Display;
use sound::Sound;

/// The size of the ROM of N80SR-BASIC: 32 KB at 0000-7FFF, then the 8 KB of its graphics routines.
pub const N80SR_ROM_SIZE: usize = 5 * ROM_SIZE;
/// The address of the ROM with the graphics routines.
const GRAPHICS_ROM: u16 = 0x6000;
/// The number of planes of the graphics RAM.
pub const PLANES: usize = 3;
/// The number of WAIT states of an access to the graphics RAM while it is displayed.
const GRAPHICS_WAIT_STATES: u8 = 2;

/// The ports of the circuits.
mod port {
    pub const MODE: u8 = 0x33;
    /// The selected plane, for reads.
    pub const GRAPHICS_RAM: u8 = 0x5C;
    pub const ROM: u8 = 0x71;
}

/// The signals controlled by port 33.
mod mode {
    pub const SOUND_MASK: u8 = 1 << 1;
    pub const SECOND_PAGE_IN_FRONT: u8 = 1 << 2;
    pub const GRAPHICS_IN_FRONT: u8 = 1 << 3;
    pub const HIRAGANA: u8 = 1 << 4;
    pub const ALU: u8 = 1 << 6;
    pub const N80SR: u8 = 1 << 7;
}

/// The version of BASIC that the machine starts with, which DIP switches 1 and 2 select (QR).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Basic {
    /// N80SR-BASIC, with switch 1 on. Switch 2 is off, so holding SHIFT starts N80-BASIC.
    #[default]
    N80Sr,
    /// N80-BASIC, with both switches off.
    N80,
    /// N-BASIC, with switch 2 on.
    N,
}

impl Basic {
    /// Returns the value that port 30 has with these switches. Bit 1 is switch 1 (N80-BASIC 1.2, 0046), and bit 0 is
    /// switch 2 (4423), which are 0 when they are on. The ROMs do not use the other bits, which are taken to be 1.
    pub fn switches(self) -> u8 {
        match self {
            Self::N80Sr => 0b1111_1101,
            Self::N80 => 0b1111_1111,
            Self::N => 0b1111_1110,
        }
    }
}

/// The hardware of a PC-8001mkIISR that stays the same while it runs. The DIP switches are in their factory settings by
/// default (QR).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Configuration {
    pub basic: Basic,
    /// Whether accesses to 0000-7FFF have a WAIT state, for slow RAM cards. This is DIP switch 3.
    pub has_memory_wait: bool,
    /// Whether the graphics slow down the CPU as on the PC-8001mkII, except in N80SR mode and while the ALU is on. This
    /// is the standard mode of DIP switch 5 (QR).
    pub has_standard_speed: bool,
    /// The RAM card in the slot, if any. A PC-8012-02 must not be in bank 0, which the machine has.
    pub ram_card: Option<RamCard>,
}

/// The circuits that only the PC-8001mkIISR has.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Sr {
    has_memory_wait: bool,
    has_standard_speed: bool,
    /// The contents of the ROM of N80SR-BASIC, which are empty without one.
    #[cfg_attr(feature = "state", serde(skip))]
    pub rom: Vec<u8>,
    /// The last value written to port 33.
    mode: u8,
    /// Whether bit 0 of port 71 selects the ROM with the graphics routines, for which it is 0.
    is_graphics_rom_selected: bool,
    pub alu: Alu,
    pub sound: Sound,
    /// The columns of the keyboard that a joystick on the PORT connector pulls down in each row.
    pub joystick: [u8; 16],
    /// The number of WAIT states that the CPU was asked for since the access to memory began.
    wait_states: u8,
}

impl Sr {
    pub fn new(configuration: Configuration) -> Self {
        Self {
            has_memory_wait: configuration.has_memory_wait,
            has_standard_speed: configuration.has_standard_speed,
            rom: Vec::new(),
            mode: 0,
            is_graphics_rom_selected: false,
            alu: Alu::default(),
            sound: Sound::default(),
            joystick: [0; 16],
            wait_states: 0,
        }
    }

    pub fn reset(&mut self) {
        self.mode = 0;
        self.is_graphics_rom_selected = false;
    }

    /// Writes to an I/O port.
    pub fn write_port(&mut self, address: u8, data: u8) {
        match address {
            port::MODE => self.mode = data,
            port::ROM => self.is_graphics_rom_selected = data & 1 == 0,
            _ => {}
        }
        self.alu.write_port(address, data);
    }

    /// Returns the value of an I/O port if it is one of these circuits, given the selected plane of the graphics RAM.
    pub fn read_port(&self, address: u8, plane: Option<usize>) -> Option<u8> {
        match address {
            port::MODE => Some(self.mode),
            port::GRAPHICS_RAM => Some(0b1111_1000 | plane.map_or(0, |plane| 1 << plane)),
            port::ROM => Some(0b1111_1110 | u8::from(!self.is_graphics_rom_selected)),
            // The chip only gives a value while the CPU reads it.
            _ => self.sound.chip.read(),
        }
    }

    /// Returns the value of a byte of the ROM of N80SR-BASIC, given its address below 8000, if the ROM is there.
    pub fn read_rom(&self, address: u16) -> Option<u8> {
        if self.mode & mode::N80SR == 0 {
            return None;
        }
        let is_graphics_rom = address >= GRAPHICS_ROM && self.is_graphics_rom_selected;
        let offset = usize::from(address) + if is_graphics_rom { ROM_SIZE } else { 0 };
        Some(self.rom.get(offset).copied().unwrap_or(FLOATING_BUS))
    }

    /// Returns whether the CPU can use the graphics RAM while it is displayed, instead of stopping.
    pub fn has_high_speed(&self) -> bool {
        !self.has_standard_speed || self.mode & (mode::N80SR | mode::ALU) != 0
    }

    pub fn is_alu_on(&self) -> bool {
        self.mode & mode::ALU != 0
    }

    pub fn has_hiragana(&self) -> bool {
        self.mode & mode::HIRAGANA != 0
    }

    pub fn is_sound_masked(&self) -> bool {
        self.mode & mode::SOUND_MASK != 0
    }

    /// Updates the circuit that requests WAIT states, on a rising edge of the CPU clock, given the outputs that the CPU
    /// had before it, and whether the graphics RAM is selected and displayed. Returns whether the WAIT line is active.
    ///
    /// The line is taken to change on the rising edges that follow the beginning of an access to memory, from that of
    /// T2, like on the PC-8001. The refresh cycles of the memory also activate MREQ, but the CPU does not wait then.
    pub fn update_wait(&mut self, cpu: &Outputs, is_sharing_graphics_ram: bool) -> bool {
        if !cpu.mreq || cpu.rfsh {
            self.wait_states = 0;
            return false;
        }
        let wait_states = match cpu.address {
            0x0000..=0x7FFF => self.has_memory_wait.into(),
            0x8000..=0xBFFF if is_sharing_graphics_ram && self.has_high_speed() => {
                GRAPHICS_WAIT_STATES
            }
            _ => 0,
        };
        let is_waiting = self.wait_states < wait_states;
        self.wait_states += u8::from(is_waiting);
        is_waiting
    }
}

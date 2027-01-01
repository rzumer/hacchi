//! An emulator of the programmable character generators of HAL研究所 (HAL Laboratory), which let software define
//! characters and make sound: the PCG-8100 for the PC-8001, released in 1980, and the PCG-8200 for the PC-8001mkII,
//! released in 1983.
//!
//! # PCG-8100
//!
//! The unit takes the place of two chips of the machine. The CPU moves to a small board, which goes in its socket, and
//! the character generator ROM moves to the unit, which a cable connects to the socket of the ROM. The unit has 1 KB of
//! RAM that can replace the second half of the ROM, characters 80 to FF, when the switch on its front is on. An Intel
//! 8253 also makes sound, through an amplifier with a volume control. The machine supplies its power, so it is turned
//! on and off along with it.
//!
//! It decodes the following ports. The keyboard shares their addresses, but the machine only reads it:
//! - 00: the data of a character, a line of 8 dots.
//! - 01: bits 0 to 7 of the address of this line in the RAM.
//! - 02: bits 8 and 9 of this address (bits 0 and 1), the switch of the first voice (bit 3), the write pulse (bit 4),
//!   the source of the data, which is the ROM if it is set (bit 5), and the switches of the second and third voices
//!   (bits 6 and 7).
//! - 0C to 0F: the 8253.
//!
//! No schematic of the unit was found. The following documents describe it, and comments refer to them by the name of
//! their author:
//! - 高橋敏行 and 光本雅宏, "PSAの製作", I/O, June 1981, reprinted in PC活用研究 (工学社), pp. 309-314. This is a compatible
//!   board, with its schematic and its truth table, that the authors designed from the manual of the unit. They
//!   published a corrected schematic in "PSA掲載後記", I/O, October 1981, pp. 143-145.
//! - 芸夢狂人, "PCGギャラクシアン", I/O, January 1981, pp. 127-130. It has a program from the manual of the unit,
//!   which writes characters and copies those of the ROM, and another one that makes sound.
//! - Enri, <http://cmpslv3.stars.ne.jp/Pc80/Pc80pcg.htm>. It gives the ports, and the differences between the versions
//!   of the unit.
//! - 紺野裕幸, "PSAを三重和音に", I/O, February 1985, p. 255. This changes the board of 高橋 to have 3 voices, for the
//!   software of the later units.
//! - 高木浩光, <http://takagi-hiromitsu.jp/diary/20071231.html>, for photographs of a unit and of its connection.
//!
//! The behavior of the unit itself is known for what programs use. The rest is that of the circuit of 高橋, and the unit
//! may differ:
//! - The picture is disturbed during a write pulse, as every character is then displayed with the byte that is being
//!   written. The screen of the real unit flashes for each byte that a BASIC program writes (月刊マイコン, October 1980,
//!   p. 133), but what it displays then is not documented. Programs only write during the vertical retrace to avoid
//!   it (内藤時浩, <https://codeknowledge.livedoor.blog/archives/15456428.html>).
//! - The ROM is displayed for as long as bit 5 of port 02 is set, even if the switch is on.
//! - Software can read the 8253, and the unit then keeps the read cycle from the machine.
//!
//! An owner of the unit notes that its sound does not stop on a reset
//! (<http://upd780c1.g1.xrea.com/n80/list3/hal/index.html>). Port 02 therefore keeps its value, although the reset
//! clears it in the circuit of 高橋. The photographs of 高木 show 74LS75 latches on the CPU board, which have no clear
//! input.
//!
//! The RAM is written at the end of the write pulse, according to Enri. The PasocomMini PC-8001, a replica of the
//! machine and of its PCG-8100 by HAL研究所, does the same (a reader's comment on
//! <https://codeknowledge.livedoor.blog/archives/17896072.html>). The circuit of 高橋, the PCG-6500 of HAL研究所 for the
//! PET (schematic by InsaneDruid, <https://github.com/InsaneDruid/PCG-6500>) and the board described below write
//! shortly after the beginning, although Enri gives the same rule for this board. The difference only matters if
//! software changes the address or the data during the pulse.
//!
//! The contents of the RAM are random when the unit is powered on, and are zeros here. The 8253 also starts in an
//! unknown state, which makes a sound on rare occasions (Enri), but not here. The units with 3 voices only play a voice
//! once software has set its mode through port 0F, which some programs for the first units do not do (PiO, October
//! 1984, p. 67). HAL研究所 explained to this magazine that the first units are set up differently (January 1985, p. 181).
//! Their counter 0 therefore starts as if software had written 36 to port 0F, as the magazine advises for the others.
//!
//! The 8253 counts the CPU clock, which is faster than the 2.6 MHz that Intel specifies, although NEC's version runs at
//! up to 4 MHz (µPD8253-5, 1981 Microcomputer Catalog, p. 601). On some units, the notes are wrong and drift (芸夢狂人,
//! p. 129), or a count is not always set correctly unless software waits for 4 cycles between its two bytes (内藤,
//! <https://codeknowledge.livedoor.blog/archives/12640499.html>). Here the 8253 always works.
//!
//! The later units also have a switch that software controls (Enri; advertisement of HAL研究所, I/O, August 1983,
//! p. 393). No document gives its port, so it is not emulated.
//!
//! The circuit that mixes the voices of later units is not known. Each one is as loud here as that of the first units,
//! since the voices of the PCG-8200 are also equally loud, as described below.
//!
//! # PCG-8200
//!
//! This is a card for one of the slots of the PC-8001mkII, with a cable to the socket of the character generator, whose
//! ROM moves to the card. HAL's advertisements list 256 characters, 3 voices, a switch controlled by software and
//! a "noiseless mode", but not the copy of characters from the ROM (I/O, August 1983, p. 393).
//!
//! Its ports are those of the PCG-8100, with these differences:
//! - There are 2 KB of RAM, in two banks of 128 characters.
//! - Port 03 selects the bank that is written (bit 4), and what is displayed for characters 80 to FF (bits 3 and 2) and
//!   00 to 7F (bits 1 and 0). The upper bit of each pair selects the RAM instead of the ROM, and the lower one a bank.
//!   08 and 1C make the card work like a PCG-8100 whose switch is on (I/O, November 1982, p. 277).
//! - The front switch and the copy of the ROM are missing, and software cannot read the 8253.
//!
//! No schematic or manual of the card was found. The ports come from Enri's page, and the values that programs write to
//! port 03 agree with it (I/O, November 1982, p. 277; 内藤,
//! <https://codeknowledge.livedoor.blog/archives/17896072.html>). The rest was traced on photographs of a board marked
//! "PCG-8800 (8200)", with chips of 1983 (<https://www.fromjapan.co.jp/japan/en/auction/yahoo/input/c1100547795>). An
//! owner of a PCG-8200 and of a PCG-8800, for the PC-8801, writes that they have this marking and only differ by their
//! cable (<http://www5f.biglobe.ne.jp/~apaslothy/cgi_bin/adiary/adiary.cgi/042>).
//! - A byte is stored when bit 4 of port 02 goes from 0 to 1, by a short pulse that a capacitor and a resistor make.
//!   Nothing is stored when the bit returns to 0.
//! - A gate only lets this bit through if another bit of the data is 0. The end of its trace is hidden, and it is taken
//!   to be bit 5, the only one without another use. A program that copies the ROM on a PCG-8100 then writes nothing.
//! - Enri has bit 2 of port 02 as bit 10 of the address in the RAM, but it does not go to the latch of this port.
//! - Each bank has its own selectors for its address, so a write only disturbs the characters that are displayed from
//!   the same bank. The noiseless mode, which removes the noise of definitions (I/O, November 1982, p. 277), is
//!   therefore the definition of one bank while the other one is displayed. An unmarked chip controls the selectors,
//!   which are taken to have the address of ports 01 and 02 for as long as bit 4 is set, as in the circuit of 高橋.
//! - Another unmarked chip decodes the ports. As it also selects the 8253 with an active-low signal, its other outputs
//!   are taken to be active-low, so that the latches take the data at the end of the write signal.
//! - The RD input of the 8253 is connected to the power supply.
//! - A reset clears ports 02 and 03.
//! - Each output of the 8253 has a resistor before the amplifier. The three are the same on an older PCG-8800
//!   of this owner, so the voices are equally loud.
//!
//! When the card is powered on, it displays the ROM, and the contents of its RAM are random
//! (<http://www5f.biglobe.ne.jp/~apaslothy/cgi_bin/adiary/adiary.cgi/062>). They are zeros here.

use crate::circuits::{clock::CPU_EDGE, video::CHARACTER_ROM_SIZE};
use crate::clock::{Clocked, Domain, Duration};
use crate::cpu::io::{Outputs, PinSet};
use crate::pc8001::SAMPLE_RATE;
use crate::pit::I8253;
use crate::speaker::Speaker;
use std::ops::RangeInclusive;

/// The size of a bank of the RAM, which holds half of the characters.
const BANK_SIZE: usize = CHARACTER_ROM_SIZE / 2;

mod port {
    pub const DATA: u8 = 0x00;
    pub const ADDRESS: u8 = 0x01;
    pub const CONTROL: u8 = 0x02;
    pub const SELECTION: u8 = 0x03;
}
/// The ports of the 8253.
const TIMER_PORTS: RangeInclusive<u8> = 0x0C..=0x0F;

/// The signals controlled by port 02.
mod control {
    pub const UPPER_ADDRESS: u8 = 0b11;
    pub const WRITE: u8 = 1 << 4;
    pub const ROM: u8 = 1 << 5;
    /// The gates of the counters of the 8253.
    pub const GATES: [u8; 3] = [1 << 3, 1 << 6, 1 << 7];
}

/// The signals controlled by port 03 of the PCG-8200.
mod selection {
    /// These are for characters 00 to 7F, and the next two bits do the same for characters 80 to FF.
    pub const DISPLAYED_BANK: u8 = 1 << 0;
    pub const RAM: u8 = 1 << 1;
    pub const WRITTEN_BANK: u8 = 1 << 4;
}

/// The models of the unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Model {
    Pcg8100(Voices),
    Pcg8200,
}

/// The number of voices of a PCG-8100.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Voices {
    /// The first units only connect counter 0 of the 8253 to the amplifier. The clock of counter 2 is the output of
    /// counter 1, according to the manual (高橋, p. 309). This makes the timer of up to 17 minutes that HAL研究所
    /// advertised (I/O, December 1980, p. 34). The gates of both are taken to be always high, as in the circuit of 高橋
    /// (p. 311).
    One = 1,
    /// Later units connect all three counters to the amplifier, each one with a switch (Enri; 紺野). They also play the
    /// sound of software for the first units, if it sets the mode of counter 0.
    #[default]
    Three = 3,
}

/// The 8253, and the speaker that its sound goes to, which has a channel for each voice.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct SoundGenerator {
    timer: I8253,
    voices: Voices,
    speaker: Speaker,
}

impl SoundGenerator {
    fn new(voices: Voices) -> Self {
        let speaker = Speaker::new(SAMPLE_RATE, voices as usize);
        let mut generator = Self { timer: I8253::default(), voices, speaker };
        if voices == Voices::One {
            // Counter 0 makes a square wave, and takes both bytes of a count.
            generator.write_timer(*TIMER_PORTS.end(), 0x36);
        }
        generator.set_control(0);
        generator
    }

    /// Updates the gates of the counters with the value of port 02.
    fn set_control(&mut self, control: u8) {
        for (counter, gate) in control::GATES.into_iter().enumerate() {
            let is_always_high = self.voices == Voices::One && counter > 0;
            self.timer.set_gate(counter, is_always_high || control & gate != 0);
        }
    }

    fn write_timer(&mut self, port: u8, data: u8) {
        self.timer.write(port, data);
        self.update_chained_counter();
    }

    /// Updates the clock of counter 2 if it is the output of counter 1.
    fn update_chained_counter(&mut self) {
        if self.voices == Voices::One {
            self.timer.set_clock(2, self.timer.output(1));
        }
    }
}

impl Clocked for SoundGenerator {
    /// The time between two edges of the CPU clock, which is that of the 8253.
    const PERIOD: Duration = CPU_EDGE;

    fn run(&mut self, edges: u64) {
        let clocked_counters = match self.voices {
            Voices::One => 2,
            Voices::Three => 3,
        };
        for counter in 0..clocked_counters {
            let mut remaining = edges;
            while remaining > 0 {
                let is_on = self.timer.output(counter);
                let elapsed = self.timer.run(counter, remaining);
                if counter < self.voices as usize {
                    self.speaker.drive(counter, is_on, elapsed * CPU_EDGE);
                }
                self.update_chained_counter();
                remaining -= elapsed;
            }
        }
    }
}

/// A PCG-8100 or a PCG-8200.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pcg8100 {
    model: Model,
    /// The banks of the RAM, of which the PCG-8100 only has the first.
    #[cfg_attr(feature = "state", serde(with = "crate::state::array"))]
    ram: [u8; 2 * BANK_SIZE],
    is_switch_on: bool,
    /// The last values written to ports 00 to 03.
    data: u8,
    address: u8,
    control: u8,
    selection: u8,
    sound: Domain<SoundGenerator>,
    /// The outputs of the CPU after the last clock edge.
    cpu: Outputs,
}

impl Pcg8100 {
    /// Returns a unit that was just powered on, with its switch off.
    pub(crate) fn new(model: Model) -> Self {
        let voices = match model {
            Model::Pcg8100(voices) => voices,
            Model::Pcg8200 => Voices::Three,
        };
        Self {
            model,
            ram: [0; 2 * BANK_SIZE],
            is_switch_on: false,
            data: 0,
            address: 0,
            control: 0,
            selection: 0,
            sound: Domain::new(SoundGenerator::new(voices)),
            cpu: Outputs::default(),
        }
    }

    /// Follows the CPU after an edge of its clock, given the contents of the character generator ROM. Returns whether
    /// the unit keeps the RD signal of the CPU from the machine, as a PCG-8100 does while software reads its 8253.
    pub(crate) fn clock_edge(&mut self, pins: &PinSet, rom: &[u8; CHARACTER_ROM_SIZE]) -> bool {
        self.sound.elapse(CPU_EDGE);
        let previous = std::mem::replace(&mut self.cpu, pins.into());
        if self.model == Model::Pcg8200 && pins.reset.get() && self.control | self.selection != 0 {
            self.set_control(0, rom);
            self.selection = 0;
        }

        // The ports of a PCG-8200 and the 8253 take the data at the end of the write signal. In the circuit of 高橋,
        // port 02 takes it at the beginning, and the latches of ports 00 and 01 let it through during the signal, while
        // the CPU does not change it. The 74LS75 latches of the first units also let the data through (photographs of
        // 高木), but which ports they serve is not known.
        let ended_write = self.cpu.ended_io_write(&previous);
        let is_write_starting = self.cpu.is_io_write() && !previous.is_io_write();
        let write = match self.model {
            Model::Pcg8100(_) => is_write_starting.then(|| (self.cpu.port(), self.cpu.data)),
            Model::Pcg8200 => ended_write,
        };
        match write {
            Some((port::DATA, data)) => self.data = data,
            Some((port::ADDRESS, data)) => self.address = data,
            Some((port::CONTROL, data)) => self.set_control(data, rom),
            Some((port::SELECTION, data)) if self.model == Model::Pcg8200 => self.selection = data,
            _ => {}
        }
        if let Some((port, data)) = ended_write.filter(|(port, _)| TIMER_PORTS.contains(port)) {
            self.sound.sync().write_timer(port, data);
        }

        let is_timer_read = self.model != Model::Pcg8200
            && self.cpu.is_io_read()
            && TIMER_PORTS.contains(&self.cpu.port());
        if is_timer_read && !previous.is_io_read() {
            // Nothing drives the data bus when software reads the control word.
            pins.data.set(self.sound.sync().timer.read(self.cpu.port()).unwrap_or(0xFF));
        }
        is_timer_read
    }

    /// Changes the value of port 02. A PCG-8100 stores a byte in the RAM at the end of a write pulse, and a PCG-8200 at
    /// its beginning.
    fn set_control(&mut self, control: u8, rom: &[u8; CHARACTER_ROM_SIZE]) {
        let was_writing = self.is_writing();
        if self.model != Model::Pcg8200 && was_writing && control & control::WRITE == 0 {
            self.ram[self.ram_address()] = self.written_byte(rom);
        }
        self.control = control;
        if self.model == Model::Pcg8200 && !was_writing && self.is_writing() {
            self.ram[self.ram_address()] = self.data;
        }
        self.sound.sync().set_control(control);
    }

    /// Returns whether a write pulse is in progress, which bit 5 of port 02 prevents on a PCG-8200.
    fn is_writing(&self) -> bool {
        let is_prevented = self.model == Model::Pcg8200 && self.control & control::ROM != 0;
        self.control & control::WRITE != 0 && !is_prevented
    }

    /// Returns the bank of the RAM that software writes, which is the first one on a PCG-8100.
    fn written_bank(&self) -> usize {
        usize::from(self.selection & selection::WRITTEN_BANK != 0)
    }

    /// Returns the address in the RAM that software has selected. The manual of the PCG-8100 counts bit 2 of port 02 as
    /// the last bit of the address (高橋, p. 309), but its program leaves this bit clear to copy characters 80 to FF
    /// (芸夢狂人, p. 130), and Enri writes that it is not used. The unit is therefore taken to only copy the second half
    /// of the ROM. HAL's PCG-700 for the MZ-700 also only copies the second half of a character set, and selects one of
    /// the two sets of this machine with this bit (<https://www.idealine.info/sharpmz/mz-700/pcg700_05.htm>). The
    /// corrected circuit of 高橋 selects the half with it.
    fn ram_address(&self) -> usize {
        let address = u16::from_be_bytes([self.control & control::UPPER_ADDRESS, self.address]);
        self.written_bank() * BANK_SIZE + usize::from(address)
    }

    /// Returns the byte that the write pulse in progress stores in the RAM.
    fn written_byte(&self, rom: &[u8; CHARACTER_ROM_SIZE]) -> u8 {
        if self.control & control::ROM == 0 {
            self.data
        } else {
            rom[BANK_SIZE + self.ram_address()]
        }
    }

    /// Returns the byte that the machine reads at an address of its character generator, given the contents of the ROM.
    pub(crate) fn read_character(&self, address: usize, rom: &[u8; CHARACTER_ROM_SIZE]) -> u8 {
        let half = address / BANK_SIZE;
        match self.model {
            Model::Pcg8100(_) if self.is_writing() => self.written_byte(rom),
            Model::Pcg8100(_) => {
                let is_ram_enabled = self.is_switch_on && self.control & control::ROM == 0;
                if half == 1 && is_ram_enabled {
                    self.ram[address - BANK_SIZE]
                } else {
                    rom[address]
                }
            }
            Model::Pcg8200 => {
                let selection = self.selection >> (2 * half);
                let bank = usize::from(selection & selection::DISPLAYED_BANK);
                if selection & selection::RAM == 0 {
                    rom[address]
                } else if self.is_writing() && bank == self.written_bank() {
                    self.ram[self.ram_address()]
                } else {
                    self.ram[bank * BANK_SIZE + address % BANK_SIZE]
                }
            }
        }
    }

    /// Returns whether the switch on the front of a PCG-8100 is on, which replaces characters 80 to FF with those of
    /// the RAM. A PCG-8200 has no switch, and ignores it.
    pub fn is_switch_on(&self) -> bool {
        self.is_switch_on
    }

    pub fn set_switch(&mut self, is_on: bool) {
        self.is_switch_on = is_on;
    }

    /// Returns the speaker, whose audio samples have the same times as those of the speaker of the machine.
    pub fn speaker(&mut self) -> &mut Speaker {
        &mut self.sound.sync().speaker
    }
}

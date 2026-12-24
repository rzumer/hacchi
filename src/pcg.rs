//! An emulator of the PCG-8100, a programmable character generator for the PC-8001 that HAL研究所 (HAL Laboratory)
//! released in 1980.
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
//!   written. The same happens with the real unit in a way that is not documented, and programs only write during the
//!   vertical retrace to avoid it (内藤時浩, <https://codeknowledge.livedoor.blog/archives/15456428.html>).
//! - The ROM is displayed for as long as bit 5 of port 02 is set, even if the switch is on.
//! - Software can read the 8253, and the unit then keeps the read cycle from the machine.
//! - A reset clears port 02.
//!
//! The RAM is written at the end of the write pulse, according to Enri. 内藤 also found that characters do not change
//! until software ends the pulse (<https://codeknowledge.livedoor.blog/archives/17896072.html>). The circuit of 高橋
//! writes at the beginning, which only matters if software changes the address or the data during the pulse.
//!
//! The contents of the RAM are random when the unit is powered on, and are zeros here. The 8253 also starts in an
//! unknown state, which sometimes makes a sound according to Enri. This is not emulated, so a voice only plays once
//! software has set its mode through port 0F. Programs already did this on the first units (芸夢狂人, p. 130), but
//! Head-On Part II and Space Mouse, by the same author, do not, and lack some of their sound here.
//!
//! The 8253 runs at the frequency of the CPU clock, beyond the 2.6 MHz that Intel specifies.
//!
//! The circuit that mixes the voices of later units is not known. Each one is as loud here as that of the first units.

use crate::clock::{Clocked, Domain, Duration};
use crate::cpu::io::{Outputs, PinSet};
use crate::pc8001::{CHARACTER_ROM_SIZE, CPU_EDGE, SAMPLE_RATE};
use crate::pit::I8253;
use crate::speaker::Speaker;
use std::ops::RangeInclusive;

/// The size of the RAM, which holds the second half of the characters.
const RAM_SIZE: usize = 0x400;
/// The address of the first character of the RAM in the character generator.
const RAM_START: usize = CHARACTER_ROM_SIZE - RAM_SIZE;

mod port {
    pub const DATA: u8 = 0x00;
    pub const ADDRESS: u8 = 0x01;
    pub const CONTROL: u8 = 0x02;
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

/// The number of voices of a unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Voices {
    /// The first units only connect counter 0 of the 8253 to the amplifier. The clock of counter 2 is the output of
    /// counter 1, and the gates of both are always high (高橋, pp. 309 and 311).
    One = 1,
    /// Later units connect all three counters to the amplifier, each one with a switch (Enri; 紺野). They also play the
    /// sound of software for the first units.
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

/// A PCG-8100.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pcg8100 {
    #[cfg_attr(feature = "state", serde(with = "crate::state::array"))]
    ram: [u8; RAM_SIZE],
    is_switch_on: bool,
    /// The last values written to ports 00 to 02.
    data: u8,
    address: u8,
    control: u8,
    sound: Domain<SoundGenerator>,
    /// The outputs of the CPU after the last clock edge.
    cpu: Outputs,
}

impl Pcg8100 {
    /// Returns a unit that was just powered on, with its switch off.
    pub fn new(voices: Voices) -> Self {
        Self {
            ram: [0; RAM_SIZE],
            is_switch_on: false,
            data: 0,
            address: 0,
            control: 0,
            sound: Domain::new(SoundGenerator::new(voices)),
            cpu: Outputs::default(),
        }
    }

    /// Follows the CPU after an edge of its clock, given the contents of the character generator ROM. Returns whether
    /// the unit keeps the RD signal of the CPU from the machine.
    pub(crate) fn clock_edge(&mut self, pins: &PinSet, rom: &[u8; CHARACTER_ROM_SIZE]) -> bool {
        self.sound.elapse(CPU_EDGE);
        let previous = std::mem::replace(&mut self.cpu, pins.into());
        if pins.reset.get() && self.control != 0 {
            self.set_control(0, rom);
        }

        // Port 02 takes the data at the beginning of the write signal, and the latches of the other two follow it, but
        // it does not change until the end. The 8253 takes it at the end.
        let data = self.cpu.data;
        if self.cpu.is_io_write() && !previous.is_io_write() {
            match self.cpu.port() {
                port::DATA => self.data = data,
                port::ADDRESS => self.address = data,
                port::CONTROL => self.set_control(data, rom),
                _ => {}
            }
        }
        if let Some((port, data)) = self.cpu.ended_io_write(&previous) {
            if TIMER_PORTS.contains(&port) {
                self.sound.sync().write_timer(port, data);
            }
        }

        let is_timer_read = self.cpu.is_io_read() && TIMER_PORTS.contains(&self.cpu.port());
        if is_timer_read && !previous.is_io_read() {
            // Nothing drives the data bus when software reads the control word.
            pins.data.set(self.sound.sync().timer.read(self.cpu.port()).unwrap_or(0xFF));
        }
        is_timer_read
    }

    /// Changes the value of port 02. The end of a write pulse stores a byte in the RAM.
    fn set_control(&mut self, control: u8, rom: &[u8; CHARACTER_ROM_SIZE]) {
        if let Some(byte) = self.written_byte(rom).filter(|_| control & control::WRITE == 0) {
            self.ram[self.ram_address()] = byte;
        }
        self.control = control;
        self.sound.sync().set_control(control);
    }

    /// Returns the address in the RAM that software has selected. Bit 2 of port 02 is not used (Enri), and the unit
    /// only copies the second half of the ROM. The corrected circuit of 高橋 selects the half with this bit, but the
    /// program of the manual leaves it clear to copy characters 80 to FF (芸夢狂人, p. 130), and so does Pio Pio.
    fn ram_address(&self) -> usize {
        u16::from_be_bytes([self.control & control::UPPER_ADDRESS, self.address]).into()
    }

    /// Returns the byte that is being written to the RAM, if a write pulse is in progress.
    fn written_byte(&self, rom: &[u8; CHARACTER_ROM_SIZE]) -> Option<u8> {
        if self.control & control::WRITE == 0 {
            None
        } else if self.control & control::ROM == 0 {
            Some(self.data)
        } else {
            Some(rom[RAM_START + self.ram_address()])
        }
    }

    /// Returns the byte that the machine reads at an address of its character generator, given the contents of the ROM.
    pub(crate) fn read_character(&self, address: usize, rom: &[u8; CHARACTER_ROM_SIZE]) -> u8 {
        let is_ram_enabled = self.is_switch_on && self.control & control::ROM == 0;
        self.written_byte(rom).unwrap_or_else(|| match address.checked_sub(RAM_START) {
            Some(address) if is_ram_enabled => self.ram[address],
            _ => rom[address],
        })
    }

    /// Returns whether the switch on the front is on, which replaces characters 80 to FF with those of the RAM.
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

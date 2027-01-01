//! The circuits that the PC-8001mkII has in addition to those of the PC-8001: 32 KB of RAM at 0000-7FFF, bitmap
//! graphics (see [`graphics`]), an interrupt controller, the port for a mini disk unit, two slots for cards and
//! a connector for a kanji ROM (see [`kanji_rom`]).
//!
//! The rest of the board works mostly like that of the PC-8001. Its differences, such as the WAIT states and the serial
//! interface, are described where they are emulated (see [`super::board`] and [`super::serial`]). A photograph of a
//! real one (<https://commons.wikimedia.org/wiki/File:Pc8001mk2_マザーボード.jpg>) shows the same crystals, 15.9744 MHz
//! for the CPU and 14.31818 MHz for the display, and the same chips: a µPD780C-1, a µPD8257C-5, a µPD8251C,
//! a µPD1990AC and a µPD3301AC-2, which is a later version of the CRT controller. Four gate arrays take the place of
//! many logic chips. Their contents are not documented, so the behavior of the machine comes from these sources:
//! - UM: PC-8001mkII User's Manual (NEC, 1983).
//! - K2: PC-8001mkII 解析マニュアル II (川村清, 1984), which describes each port.
//! - PS: an incomplete schematic, traced from a real board by pedroskw
//!   (<https://github.com/pedroskw/NEC-PC8001mkII-Schematic>), with some of the connections of the gate arrays.
//! - TK2: PC-Techknow 8801mkII (System Soft, 1985), on the PC-8801mkII, which has the same interrupts.
//! - K88: PC-8801 N88-BASIC 解析マニュアル (川村清, 1982), with the schematic of the first PC-8801, which uses ordinary
//!   logic chips for the memory map, the interrupts and the reset.
//!
//! The memory map has these additions (UM pp. 12-1 to 12-7):
//! - The ROM fills 0000-7FFF. Its last 8 KB, which hold the extensions of N80-BASIC, share their addresses with the
//!   expansion ROM, which is optional (IC3). Bit 0 of port 31 selects the ROM of the machine (K2 pp. 180-181). A reset
//!   clears this port (PS, IC42), and the ROM sets it as it starts.
//! - Bits 0 and 4 of port E2 let the RAM at 0000-7FFF be read and written. Bit 1 of port 31 allows both, whatever
//!   port E2 says (K2 pp. 198-199). The CPU reads the ROM after a reset (K2 p. 199).
//! - This RAM is bank 0 of a PC-8012-02. The slots take others, and PC-8801-02 cards, which replace it while port E3
//!   selects them (UM pp. 12-3 to 12-6).
//! - Writing any value to port 5C selects the graphics RAM at 8000-BFFF, and port 5F the main RAM (K2 pp. 187 and 190).
//!
//! The interrupt controller has 8 levels: the serial interface (0), the vertical retrace (1), the real-time interrupt
//! (2) and the slots (3 to 7). The vector is twice the level (UM p. 14-3). Bits 2, 1 and 0 of port E6 enable the first
//! three (K2 p. 203). The real-time interrupt comes from the last output of the divider of the serial clocks, whose
//! first one is SCLOCK (PS, IC48 and IC23).
//!
//! The ports of the PC-8001 are repeated at the same other addresses, except that the CRT controller is only at 50-57,
//! and port 30 only at the even addresses of 30-3F for writes (PS, IC19 and IC25 to IC27). Reads from any of 30-3F give
//! the state of the DIP switches.
//!
//! A slot can also take a sound board (see [`crate::sound_board`]) or a PCG-8200 (see [`crate::pcg`]). Not emulated:
//! the other cards.
//!
//! The general-purpose connector (UM pp. 13-12 and 13-14, K2 pp. 165, 175 and 183) shares the latches of the
//! printer and control ports (PS, IC15 and IC16). Pin 8 is pulled up by R21. IC37B combines it with the active-low
//! INT2 of the slots, at level 5 (UM table 14.1). The SR replaces this connector with PORT.
//!
//! The sources leave out the following, which is assumed:
//! - The reset signal has the timing of that of the PC-8001 (see [`super::reset`]), although a gate array makes it from
//!   the button (PS, IC23). The first PC-8801 makes the pulse of its button with the same circuit (K88 p. 237), and the
//!   gate array of the PC-8801mkII also receives M1 (TK2 p. 310). At power-on, the signal may last longer than here.
//!   The photograph shows a comparator (µPC311) next to a capacitor of 10 µF, like the circuit that makes it last for
//!   about 0.35 s on the first PC-8801 (K88 p. 237). Its resistors look different, and its connections are unknown.
//! - A reset selects the main RAM, where the ROM puts its stack without writing to port 5F first. It also disables the
//!   interrupts of port E6. The RAM at 0000-7FFF can be written after it, as NEC describes this RAM as bank 0 of
//!   a PC-8012-02 (UM p. 12-3), which has that state (see [`super::expansion`]).
//! - Reading port E2 gives the bits inverted, as with the PC-8801-02N (TK2 p. 29), and as measured on a PC-8801MA
//!   (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/173>). K2 gives them as they are written (p. 198), but its text
//!   repeats that of the output port (p. 199) with the same mistake. It has no program that reads them, and the ROM
//!   never does.
//! - While a RAM card can be read, its ROMKILL signal blocks reads and writes of the ROM and of the RAM of the machine
//!   at 0000-7FFF, whatever port 31 says. A card that can only be written does not drive this signal, so the RAM of the
//!   machine also receives the writes that port E2 or port 31 allows. The first PC-8801 (K88 pp. 239 and 241) and the
//!   PC-8801mkII (TK2 pp. 27-28) work this way.
//! - The DMA controller reads the text from the main RAM even while port 5C selects the graphics RAM for the CPU. The
//!   first PC-8801 works this way, as the AEN output of the controller prevents this selection (K88 p. 239). The gate
//!   array that selects the memory (IC32) has the same pins as that of the PC-8801mkII (TK2 p. 311, GF-2), as far as
//!   PS shows them, and AEN is one of them. Below 8000, the DMA controller is taken to read what the CPU would, as on
//!   the first PC-8801.
//! - The interrupt controller works like the µPB8214 and the µPB8212 of the PC-8012 and of the first PC-8801
//!   (K88 pp. 244-246), which TK2 also describes for the PC-8801mkII (pp. 270-271 and 340), although the board has no
//!   such chips. The interrupt routine of K2 writes to port E4 before it ends (p. 202), as the µPB8214 requires, and
//!   内藤時浩 found that another interrupt seems to need this
//!   (<https://codeknowledge.livedoor.blog/archives/16960509.html>).
//! - The interrupt of the vertical retrace comes at its start, as on the first PC-8801, where the rising edge of VRTC
//!   sets a flip-flop (K88 p. 245, IC112), and on the PC-8801mkII, where it comes each time that the display of a
//!   screen ends (TK2 p. 274). K2 disagrees, as it has the interrupt at the falling edge of VRTC (p. 203). The gate
//!   array of the interrupts receives the same signal as port 40 (PS, IC17 and IC23), which is high during the retrace,
//!   so this would be its end.
//! - This interrupt is only requested if port E6 enables it when the retrace begins. Disabling it later clears the
//!   flip-flop of the request, but the CPU still takes one that the µPB8212 of the controller has already latched, as
//!   on the first PC-8801 (K88 pp. 244-246). A PC-8801FH, which is newer, drops it instead
//!   (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/148>). The serial interface requests its own as long as RxRDY
//!   is active.
//! - The real-time interrupt is requested when its clock rises, as on the first PC-8801 (K88 pp. 245 and 248).
//! - Ports 31, 5C and 5F are not repeated, and writes to 5D and 5E have no effect. These select other graphics RAMs on
//!   the PC-8801mkII (TK2 p. 103).
//!
//! The PC-8001mkIISR has these circuits as well, along with those of [`sr`].

mod general_purpose;
mod graphics;
mod kanji_rom;
pub mod sr;

use super::board::FLOATING_BUS;
use super::expansion::{BusInputs, BusOutputs, DiskPort, InterruptController, RamCard, RamCards};
use crate::cpu::io::Outputs;
use crate::sound_board::{self, SoundBoard};
use crate::speaker::Speaker;
pub use general_purpose::{GeneralPurposeInputs, GeneralPurposeOutputs};
pub use graphics::Graphics;
use graphics::PLANE_SIZE;
use kanji_rom::KanjiRom;
pub use kanji_rom::SIZE as KANJI_ROM_SIZE;
use sr::Sr;

/// The number of slots.
pub const SLOTS: usize = 2;

/// The size of the RAM at 0000-7FFF.
const LOWER_RAM_SIZE: usize = 0x8000;
/// The address of the expansion ROM.
const EXPANSION_ROM: u16 = 0x6000;

/// The ports of the circuits.
mod port {
    /// The DIP switches, for reads, up to 3F. Writes go to the settings of the display and of the cassette interface.
    pub const SWITCHES: u8 = 0x30;
    pub const MODE: u8 = 0x31;
    /// The first plane of the graphics RAM, followed by the others.
    pub const GRAPHICS_RAM: u8 = 0x5C;
    pub const MAIN_RAM: u8 = 0x5F;
    pub const LOWER_RAM: u8 = 0xE2;
    pub const INTERRUPT_MASK: u8 = 0xE6;
}

/// The signals controlled by port 31. The others belong to [`Graphics`].
mod mode {
    pub const N80_BASIC_ROM: u8 = 1 << 0;
    pub const LOWER_RAM: u8 = 1 << 1;
}

/// The signals controlled by port E2.
mod lower_ram {
    pub const READ: u8 = 1 << 0;
    pub const WRITE: u8 = 1 << 4;
}

/// The bits of port E6. Bit 0 belongs to the interrupt controller.
mod interrupt_mask {
    pub const VERTICAL_RETRACE: u8 = 1 << 1;
    pub const SERIAL: u8 = 1 << 2;
}

/// The levels of the interrupts, 0 for the highest.
mod level {
    pub const SERIAL: u8 = 0;
    pub const VERTICAL_RETRACE: u8 = 1;
    /// That of the timer of a PC-8801-10.
    pub const TIMER: u8 = 3;
    /// That of the YM2203 of a PC-8001mkIISR.
    pub const SOUND: u8 = 4;
    pub const GENERAL_PURPOSE: u8 = 5;
}

/// The version of BASIC that the machine starts with, which DIP switch 8 selects (UM appendix 3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Basic {
    /// N80-BASIC, with the switch off.
    #[default]
    N80,
    /// N-BASIC, with the switch on.
    N,
}

/// A card for a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Card {
    /// A PC-8012-02 must not be in bank 0, which the machine has.
    Ram(RamCard),
    /// Two sound boards must not have the same ports.
    SoundBoard(sound_board::Model),
    /// HAL Laboratory's PCG-8200, which is also connected to the socket of the character generator.
    Pcg8200,
}

/// The hardware of a PC-8001mkII that stays the same while it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Configuration {
    pub basic: Basic,
    /// Whether all reads from memory have a WAIT state, for slow ROMs, instead of opcode fetches only. This is DIP
    /// switch 2.
    pub has_memory_wait: bool,
    /// The card in each slot, if any.
    pub cards: [Option<Card>; SLOTS],
}

/// Returns the voltage that the monochrome video output follows for a color of the picture.
///
/// The PC-8001mkII has an R-2R ladder in place of the divider of the PC-8001
/// ([`video::monochrome_voltage`](super::video::monochrome_voltage)), so the levels of its colors are nearly evenly
/// spaced. An open-collector inverter (IC79) drives the node of each color through 1 kΩ, and has a pull-up of 220 Ω to
/// 5 V. The nodes of blue, red and green follow each other through 510 Ω. The first one also has 1 kΩ to ground,
/// and the last one, which is the output, 910 Ω to 5 V and 510 Ω to ground.
///
/// PS only shows the connections at both ends of the ladder. The others are those of the PC-8801mkII (TK2 p. 319),
/// whose resistors have the same values as R55 to R65 on the photograph, next to IC79. The first PC-8801 has the same
/// ladder, with pull-ups of 200 Ω (K88 p. 263).
pub fn monochrome_voltage(color: u8) -> f32 {
    const SUPPLY: f32 = 5.0;

    // Each source is a voltage and the resistance through which it drives a node.
    let inverter = |bit: u8| if color >> bit & 1 != 0 { (SUPPLY, 1220.0) } else { (0.0, 1000.0) };
    let join = |(v1, r1): (f32, f32), (v2, r2): (f32, f32)| {
        ((v1 * r2 + v2 * r1) / (r1 + r2), r1 * r2 / (r1 + r2))
    };
    let step = |(voltage, resistance): (f32, f32)| (voltage, resistance + 510.0);

    let blue = join((0.0, 1000.0), inverter(0));
    let red = join(step(blue), inverter(1));
    let green = join(step(red), inverter(2));
    join(green, join((SUPPLY, 910.0), (0.0, 510.0))).0
}

/// The circuits that the PC-8001mkII adds to those of the PC-8001.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Mk2 {
    /// The value of port 30, which gives the state of the DIP switches.
    switches: u8,
    pub general_purpose: GeneralPurposeInputs,
    // Stored separately so that unplugged machines keep the same state format.
    #[cfg_attr(feature = "state", serde(skip))]
    pub laserdisc: Option<Box<crate::laserdisc::Player>>,
    /// Whether DIP switch 2 is on. The PC-8001mkIISR has another circuit instead.
    pub has_memory_wait: bool,
    /// The contents of the expansion ROM, which are empty without one.
    #[cfg_attr(feature = "state", serde(skip))]
    pub expansion_rom: Vec<u8>,
    lower_ram: Vec<u8>,
    pub graphics: Graphics,
    /// The last values written to ports E2 and E6.
    lower_ram_access: u8,
    interrupt_mask: u8,
    /// The plane of the graphics RAM that takes the place of the main RAM at 8000-BFFF for the CPU, if any. The ALU of
    /// a PC-8001mkIISR decides this instead while it is on.
    plane: Option<usize>,
    /// Whether the display stops the CPU while it uses the graphics RAM.
    can_stop_cpu: bool,
    interrupts: InterruptController,
    was_vertical_retrace: bool,
    /// The flip-flops that hold the interrupts of the vertical retrace, of the YM2203 of a PC-8001mkIISR and of the
    /// timer of a PC-8801-10 until they are acknowledged.
    is_retrace_requesting: bool,
    is_sound_requesting: bool,
    is_timer_requesting: bool,
    /// The output of this timer after the previous edge.
    last_timer_output: bool,
    pub disk_port: DiskPort,
    ram_cards: RamCards,
    pub sound_boards: Vec<SoundBoard>,
    pub kanji_rom: KanjiRom,
    /// The circuits that only a PC-8001mkIISR has.
    pub sr: Option<Sr>,
}

impl Mk2 {
    pub fn new(configuration: Configuration) -> Self {
        let (mut ram_cards, mut sound_boards) = (Vec::new(), Vec::new());
        for card in configuration.cards.into_iter().flatten() {
            match card {
                Card::Ram(card) => ram_cards.push(card),
                Card::SoundBoard(model) => sound_boards.push(SoundBoard::new(model)),
                Card::Pcg8200 => {}
            }
        }
        Self {
            // Bits 0 to 5 are those of DIP switches 8 to 3, which are 0 when they are on. Only switch 8 has a use. The
            // last two bits are inputs of the general-purpose connector, and read as 1 when nothing is connected
            // (K2 pp. 175-177).
            switches: !u8::from(configuration.basic == Basic::N),
            general_purpose: GeneralPurposeInputs::default(),
            laserdisc: None,
            has_memory_wait: configuration.has_memory_wait,
            expansion_rom: Vec::new(),
            lower_ram: vec![0; LOWER_RAM_SIZE],
            graphics: Graphics::new(None),
            lower_ram_access: lower_ram::WRITE,
            interrupt_mask: 0,
            plane: None,
            can_stop_cpu: false,
            interrupts: InterruptController::new(1, 2),
            was_vertical_retrace: false,
            is_retrace_requesting: false,
            is_sound_requesting: false,
            is_timer_requesting: false,
            last_timer_output: false,
            disk_port: DiskPort::default(),
            ram_cards: RamCards::new(ram_cards),
            sound_boards,
            kanji_rom: KanjiRom::default(),
            sr: None,
        }
    }

    /// Returns the circuits of a PC-8001mkIISR.
    pub fn with_sr(configuration: sr::Configuration) -> Self {
        Self {
            switches: configuration.basic.switches(),
            graphics: Graphics::new(Some(sr::Display::default())),
            sr: Some(Sr::new(configuration)),
            ..Self::new(Configuration { cards: [configuration.card, None], ..Default::default() })
        }
    }

    /// Writes to an I/O port.
    pub fn write_port(&mut self, address: u8, data: u8) {
        match address {
            port::MODE => self.graphics.mode = data,
            port::GRAPHICS_RAM..port::MAIN_RAM => {
                let plane = usize::from(address - port::GRAPHICS_RAM);
                if plane < self.graphics.planes.len() {
                    self.plane = Some(plane);
                }
            }
            port::MAIN_RAM => self.plane = None,
            port::LOWER_RAM => self.lower_ram_access = data,
            port::INTERRUPT_MASK => self.interrupt_mask = data,
            _ => self.kanji_rom.write_port(address, data),
        }
        if let Some(sr) = &mut self.sr {
            sr.write_port(address, data);
            self.is_sound_requesting |= sr.sound.update_interrupt(sr.is_sound_masked());
        }
        if let Some(display) = &mut self.graphics.sr {
            display.write_port(address, data);
        }
        let has_high_speed = self.sr.as_ref().is_some_and(|sr| sr.has_high_speed());
        self.can_stop_cpu = self.is_graphics_ram_selected() && !has_high_speed;
    }

    /// Returns whether the graphics RAM takes the place of the main RAM at 8000-BFFF for the CPU.
    fn is_graphics_ram_selected(&self) -> bool {
        match &self.sr {
            Some(sr) if sr.is_alu_on() => sr.alu.is_graphics_ram_selected(),
            _ => self.plane.is_some(),
        }
    }

    /// Updates the circuits of a PC-8001mkIISR on a rising edge of the CPU clock, given the outputs that the CPU had
    /// before it. Returns whether they request a WAIT state.
    pub fn rising_edge(&mut self, cpu: &Outputs, is_vertical_retrace: bool) -> bool {
        let is_displaying = self.graphics.is_on() && !is_vertical_retrace;
        let is_sharing_graphics_ram = self.is_graphics_ram_selected() && is_displaying;
        let Some(sr) = &mut self.sr else {
            return false;
        };
        if sr.is_alu_on() {
            sr.alu.rising_edge(cpu, &self.graphics.planes);
        }
        sr.update_wait(cpu, is_sharing_graphics_ram)
    }

    /// Returns the value of a byte if these circuits hold the memory at its address, or `None` if the rest of the board
    /// does.
    ///
    /// Like [`Self::write`], it is not inlined, as inlining it slows down the PC-8001 by 1 to 2%.
    #[inline(never)]
    pub fn read(&self, address: u16) -> Option<u8> {
        let offset = usize::from(address);
        if offset < LOWER_RAM_SIZE {
            if self.ram_cards.is_rom_killed() {
                return Some(FLOATING_BUS);
            }
            let mode = self.graphics.mode;
            if self.lower_ram_access & lower_ram::READ != 0 || mode & mode::LOWER_RAM != 0 {
                return Some(self.lower_ram[offset]);
            }
            if let Some(byte) = self.sr.as_ref().and_then(|sr| sr.read_rom(address)) {
                return Some(byte);
            }
            if address >= EXPANSION_ROM && mode & mode::N80_BASIC_ROM == 0 {
                let offset = usize::from(address - EXPANSION_ROM);
                return Some(self.expansion_rom.get(offset).copied().unwrap_or(FLOATING_BUS));
            }
            return None;
        }
        let offset = offset - LOWER_RAM_SIZE;
        if offset >= PLANE_SIZE {
            return None;
        }
        let planes = &self.graphics.planes;
        match &self.sr {
            Some(sr) if sr.is_alu_on() => sr.alu.read(planes, offset),
            _ => self.plane.map(|plane| planes[plane][offset]),
        }
    }

    /// Writes a byte if these circuits hold the memory at its address, and returns whether they do.
    #[inline(never)]
    pub fn write(&mut self, address: u16, value: u8) -> bool {
        let offset = usize::from(address);
        if offset < LOWER_RAM_SIZE {
            let is_writable = self.lower_ram_access & lower_ram::WRITE != 0
                || self.graphics.mode & mode::LOWER_RAM != 0;
            if is_writable && !self.ram_cards.is_rom_killed() {
                self.lower_ram[offset] = value;
            }
            return true;
        }
        let offset = offset - LOWER_RAM_SIZE;
        if offset >= PLANE_SIZE {
            return false;
        }
        let planes = &mut self.graphics.planes;
        match &mut self.sr {
            Some(sr) if sr.is_alu_on() => sr.alu.write(planes, offset, value),
            _ => {
                if let Some(plane) = self.plane {
                    planes[plane][offset] = value;
                }
                self.plane.is_some()
            }
        }
    }

    /// Updates the YM2203 of a PC-8001mkIISR after an edge of the CPU clock, given the number of clock cycles that have
    /// elapsed, and the state of the bus after this edge and after the previous one. Its sound goes to the speaker.
    pub fn update_sound(
        &mut self,
        time: u64,
        bus: &BusOutputs,
        previous: &BusOutputs,
        speaker: &mut Speaker,
    ) {
        if let Some(sr) = &mut self.sr {
            let is_masked = sr.is_sound_masked();
            if sr.sound.clock_edge(time, bus, previous, is_masked, speaker) {
                self.is_sound_requesting = true;
            }
        }
    }

    /// Updates the sound boards after an edge of the CPU clock, given the state of the bus after it and after the
    /// previous one. Returns the byte that they drive on the data bus, if any.
    ///
    /// It is not inlined, as inlining it slows down the machines without a board by 4 to 5%.
    #[inline(never)]
    fn update_sound_boards(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        let mut data = None;
        for board in &mut self.sound_boards {
            data = data.or(board.clock_edge(&bus.cpu, &previous.cpu, bus.reset));
        }
        // The interrupts of the board must be disconnected on a PC-8001mkIISR (see [`crate::sound_board::Midi`]).
        let output = self.sr.is_none() && self.sound_boards.iter().any(SoundBoard::timer_output);
        self.is_timer_requesting |= output && !self.last_timer_output;
        self.last_timer_output = output;
        data
    }

    /// Updates the other circuits after an edge of the CPU clock, given the state of the bus after it and after the
    /// previous one, and the outputs of the CRT controller and of the USART that request interrupts. Returns the
    /// signals that they drive.
    pub fn clock_edge(
        &mut self,
        bus: &BusOutputs,
        previous: &BusOutputs,
        is_vertical_retrace: bool,
        rxrdy: bool,
        time: u64,
    ) -> BusInputs {
        if bus.reset {
            self.graphics.mode = 0;
            self.lower_ram_access = lower_ram::WRITE;
            self.interrupt_mask = 0;
            self.plane = None;
            self.can_stop_cpu = false;
            self.is_sound_requesting = false;
            self.is_timer_requesting = false;
            if let Some(sr) = &mut self.sr {
                sr.reset();
            }
            if let Some(display) = &mut self.graphics.sr {
                display.mode = 0;
            }
        }

        let data = match (bus.cpu.port(), &self.sr) {
            _ if !bus.cpu.is_io_read() => None,
            (port::SWITCHES, Some(_)) => Some(self.switches),
            (address, None) if address & 0xF0 == port::SWITCHES => {
                let mut inputs = self.general_purpose;
                if let Some(player) = &self.laserdisc {
                    inputs.uip2 = player.ready(time);
                }
                Some(inputs.read(self.switches))
            }
            (port::LOWER_RAM, _) => {
                Some(!(self.lower_ram_access & (lower_ram::READ | lower_ram::WRITE)))
            }
            (address, sr) => {
                let data = sr.as_ref().and_then(|sr| sr.read_port(address, self.plane));
                data.or_else(|| self.kanji_rom.read_port(address))
            }
        };
        let card_data = self.ram_cards.clock_edge(bus, previous);
        // The machine and the cards both answer reads of port E2, where a low output wins.
        let data = data.map(|data| data & card_data.unwrap_or(FLOATING_BUS)).or(card_data);
        let mut data = data.or(self.disk_port.clock_edge(bus, previous));
        if !self.sound_boards.is_empty() {
            data = data.or(self.update_sound_boards(bus, previous));
        }

        let is_serial_enabled = self.interrupt_mask & interrupt_mask::SERIAL != 0;
        let is_retrace_enabled = self.interrupt_mask & interrupt_mask::VERTICAL_RETRACE != 0;
        self.is_retrace_requesting |= is_vertical_retrace && !self.was_vertical_retrace;
        self.is_retrace_requesting &= is_retrace_enabled;
        self.was_vertical_retrace = is_vertical_retrace;
        let levels = u8::from(is_serial_enabled && rxrdy) << level::SERIAL
            | u8::from(self.is_retrace_requesting) << level::VERTICAL_RETRACE
            | u8::from(self.is_timer_requesting) << level::TIMER
            | u8::from(self.is_sound_requesting) << level::SOUND
            | u8::from(!self.general_purpose.uint2) << level::GENERAL_PURPOSE;
        let (vector, int) = self.interrupts.clock_edge(bus, previous, levels);
        if vector == Some(level::VERTICAL_RETRACE << 1) {
            self.is_retrace_requesting = false;
        }
        if vector == Some(level::TIMER << 1) {
            self.is_timer_requesting = false;
        }
        if vector == Some(level::SOUND << 1) {
            self.is_sound_requesting = false;
        }

        BusInputs {
            data: vector.or(data),
            int,
            busrq: self.can_stop_cpu && self.graphics.is_using_ram(),
            exton: self.disk_port.disk_unit.is_some(),
            ..BusInputs::default()
        }
    }
}

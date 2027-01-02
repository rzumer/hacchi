//! An emulator of the first NEC PC-8801.
//!
//! It is based on its schematic in 川村清, PC-8801 N88-BASIC 解析マニュアル (秀和システムトレーディング, 1982, pp. 236-266), which
//! comments refer to as K88. The book warns that NEC does not vouch for it (p. 235). Where a label of the schematic
//! disagrees with the circuit, the circuit prevails. The other sources are:
//! - TK1: PC-Techknow 8801 Vol. 1 (System Soft, 1982).
//! - TK2: PC-Techknow 8801mkII (System Soft, 1985), on the PC-8801mkII.
//! - The ROM of N88-BASIC version 1.0.
//!
//! The machine has the same main chips as the PC-8001, the interrupt controller of its expansion units, and circuits
//! that are close to those of the PC-8001mkII. Those that both series share are in `circuits`.

mod board;
mod graphics;
mod keyboard;
mod memory;
mod video;

use crate::calendar::Upd1990;
pub use crate::circuits::{
    clock::CPU_FREQUENCY,
    kanji_rom::SIZE as KANJI_ROM_SIZE,
    ram_card::{RamCard, RamCardJumpers, BANKS as RAM_CARD_BANKS},
    serial::SerialRate,
    slots::Card,
    video::CHARACTER_ROM_SIZE,
};
use crate::cpu::{Z80Variant, Z80};
use crate::disk_unit::Pc8031;
use crate::monitor::{Monitor, ScanRate};
use crate::pcg::Pcg8100;
use crate::plotter::Wx4671;
use crate::printer::Pc8023;
use crate::serial::{Link, SerialInputs, SerialOutputs};
use crate::sound_board::SoundBoard;
use crate::speaker::Speaker;
use crate::tape::Recorder;
use crate::usart::Parity;
use board::Board;
pub use keyboard::Keyboard;
pub use memory::{BASIC_ROM_SIZE, FOURTH_ROM_SIZE};

/// The number of slots, which is taken from the interfaces of the disk units that use the DMA controller, as they go in
/// slots 3 and 4 (山内, PC-8801ディスクN88-BASIC解析マニュアル, 1983, p. 114).
pub const SLOTS: usize = 4;

/// The contents of the ROMs.
#[derive(Clone, Copy)]
pub struct Roms<'a> {
    pub n88_basic: &'a [u8; BASIC_ROM_SIZE],
    /// The 4th ROM, which holds more routines of N88-BASIC.
    pub fourth_rom: &'a [u8; FOURTH_ROM_SIZE],
    pub n_basic: &'a [u8; BASIC_ROM_SIZE],
    /// The character generator, with 8 bytes per character from top to bottom.
    pub characters: &'a [u8; CHARACTER_ROM_SIZE],
}

/// A version of BASIC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Basic {
    #[default]
    N88,
    N,
}

/// The DIP switches, which BASIC reads when it starts (TK1 pp. 291 and 293).
///
/// TK1 has the two settings of the stop bits the other way around. N88-BASIC takes a 0 as 1 stop bit, as K88 says
/// (p. 181).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Switches {
    pub basic: Basic,
    /// Whether the machine starts as a terminal.
    pub is_terminal: bool,
    pub has_40_columns: bool,
    pub has_20_rows: bool,
    /// The S parameter of the serial interface, for shift codes.
    pub has_shift_codes: bool,
    /// Whether the terminal mode handles the DEL code instead of ignoring it.
    pub handles_del: bool,
    pub parity: Option<Parity>,
    pub has_7_data_bits: bool,
    pub has_2_stop_bits: bool,
    /// The X parameter of the serial interface, for flow control with XON and XOFF.
    pub has_xon_xoff: bool,
    pub is_half_duplex: bool,
}

impl Switches {
    /// Returns the values of ports 30 and 31, where a switch that is on reads as 0. The last two bits are inputs of the
    /// cassette connector, and read as 1 when nothing drives them.
    fn ports(self) -> [u8; 2] {
        let first = [
            self.basic == Basic::N,
            self.is_terminal,
            !self.has_40_columns,
            !self.has_20_rows,
            self.has_shift_codes,
            self.handles_del,
        ];
        let second = [
            self.parity.is_some(),
            self.parity == Some(Parity::Even),
            !self.has_7_data_bits,
            !self.has_2_stop_bits,
            self.has_xon_xoff,
            self.is_half_duplex,
        ];
        [first, second].map(|switches| {
            switches
                .iter()
                .enumerate()
                .fold(0xFF, |value, (bit, is_on)| value & !(u8::from(*is_on) << bit))
        })
    }
}

/// The hardware of a PC-8801 that stays the same while it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Configuration {
    /// The signals for the monitor, which a jumper selects (K88 p. 263, J3).
    pub scan_rate: ScanRate,
    pub switches: Switches,
    /// The card in each slot, if any.
    pub cards: [Option<Card>; SLOTS],
}

/// A NEC PC-8801.
pub struct Pc8801 {
    cpu: Z80,
    board: Board,
}

impl Pc8801 {
    /// Returns a machine that was just powered on. The CPU remains in reset for about 0.35 s, then for a short while
    /// again as soon as it fetches its first opcode, like when the reset button is released.
    pub fn new(roms: &Roms, configuration: Configuration) -> Self {
        let mut cpu = Z80::default();
        cpu.variant = Z80Variant::NEC;
        cpu.power_on();

        Self { cpu, board: Board::new(roms, configuration) }
    }

    /// Runs the machine for the duration of a CPU instruction or interrupt response, or of a reset from start to end.
    pub fn step(&mut self) {
        let board = &mut self.board;
        self.cpu.step(|pins| board.clock_edge(pins));
    }

    /// Runs the machine until the picture of the next frame is complete, give or take an instruction, or for a quarter
    /// of a second if the vertical retrace does not come.
    pub fn run_frame(&mut self) {
        let end = self.elapsed_cycles() + CPU_FREQUENCY / 4;
        for is_complete in [true, false] {
            while self.board.video.is_picture_complete() == is_complete
                && self.elapsed_cycles() < end
            {
                self.step();
            }
        }
    }

    /// Returns whether the video circuits are in a vertical retrace.
    pub fn is_vertical_retrace(&self) -> bool {
        self.board.video.is_vertical_retrace()
    }

    /// Returns the number of CPU clock cycles elapsed since the machine was powered on.
    pub fn elapsed_cycles(&self) -> u64 {
        self.board.elapsed_edges / 2
    }

    /// Returns the CPU, whose state is only meaningful in between instructions.
    pub fn cpu(&self) -> &Z80 {
        &self.cpu
    }

    /// Returns the value that the CPU would read at the given address.
    pub fn peek(&self, address: u16) -> u8 {
        self.board.memory.read(address)
    }

    /// Connects a kanji ROM board with the given contents.
    pub fn connect_kanji_rom(&mut self, contents: &[u8; KANJI_ROM_SIZE]) {
        self.board.kanji_rom.contents = contents.to_vec();
    }

    /// Returns the sound boards in the slots, for example to take their sound.
    pub fn sound_boards(&mut self) -> &mut [SoundBoard] {
        &mut self.board.slots.sound_boards
    }

    /// Returns the PCG-8800, if the machine has one, for example to take its sound.
    pub fn pcg(&mut self) -> Option<&mut Pcg8100> {
        self.board.pcg.as_deref_mut()
    }

    /// Connects a disk unit, in place of the one that is connected, if any. N88-BASIC looks for it when it starts.
    pub fn connect_disk_unit(&mut self, unit: Pc8031) {
        self.board.disk_port.connect(unit);
    }

    /// Disconnects the disk unit, if any, and returns it with the disks in its drives.
    pub fn disconnect_disk_unit(&mut self) -> Option<Pc8031> {
        self.board.disk_port.disconnect()
    }

    /// Returns the disk unit, if one is connected, for example to insert disks in its drives.
    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.board.disk_port.disk_unit()
    }

    /// Connects a printer to the printer port, in place of the printer or the plotter that is connected to it, if any.
    /// The BUSY signal reads as active while nothing is connected.
    pub fn connect_printer(&mut self, printer: Pc8023) {
        self.board.printer_port.connect_printer(printer);
    }

    /// Disconnects the printer, if any, and returns it with what it has yet to print.
    pub fn disconnect_printer(&mut self) -> Option<Pc8023> {
        self.board.printer_port.disconnect_printer()
    }

    /// Returns the printer, if one is connected, in order to take what it has received.
    pub fn printer(&mut self) -> Option<&mut Pc8023> {
        self.board.printer_port.printer()
    }

    /// Connects a plotter to the printer port, in place of the printer or the plotter that is connected to it, if any.
    pub fn connect_plotter(&mut self, plotter: Wx4671) {
        self.board.printer_port.connect_plotter(plotter);
    }

    /// Disconnects the plotter, if any, and returns it with what it has yet to draw.
    pub fn disconnect_plotter(&mut self) -> Option<Wx4671> {
        self.board.printer_port.disconnect_plotter()
    }

    /// Returns the plotter, if one is connected, in order to take what it has drawn.
    pub fn plotter(&mut self) -> Option<&mut Wx4671> {
        self.board.printer_port.plotter()
    }

    /// Sets the lines of the serial connector that the machine reads. Until then, they are as when nothing is
    /// connected: all high, except for RxD. A link drives them instead while it is connected.
    pub fn set_serial_inputs(&mut self, inputs: SerialInputs) {
        self.board.serial.set_connector(inputs);
    }

    /// Connects a link to the serial connector, which exchanges bytes with the host at the rate of the connector.
    pub fn connect_serial_link(&mut self) {
        self.board.serial.set_link(Some(Box::default()));
    }

    /// Disconnects the link, along with the bytes that it has yet to send or that the host has yet to take. The lines
    /// of the connector go back to those set with [`Self::set_serial_inputs`].
    pub fn disconnect_serial_link(&mut self) {
        self.board.serial.set_link(None);
    }

    /// Returns the link on the serial connector, if one is connected, in order to exchange bytes with the machine.
    pub fn serial_link(&mut self) -> Option<&mut Link> {
        self.board.serial.link()
    }

    /// Returns the lines of the serial connector that the machine drives.
    pub fn serial_outputs(&self) -> SerialOutputs {
        self.board.serial.connector_outputs()
    }

    /// Returns the rate of the serial connector.
    pub fn serial_rate(&self) -> SerialRate {
        self.board.serial.connector_rate
    }

    /// Sets the jumper that selects the rate of the serial connector.
    pub fn set_serial_rate(&mut self, rate: SerialRate) {
        self.board.serial.connector_rate = rate;
    }

    /// Connects a cassette recorder to the cassette interface. It plays or records its tape along with the machine, on
    /// the same clock, whenever the machine lets its motor run.
    pub fn connect_recorder(&mut self, recorder: Recorder) {
        self.board.serial.connect_recorder(recorder, self.elapsed_cycles());
    }

    /// Disconnects the cassette recorder, if any, and returns it. This is also how its buttons and its tape are reached
    /// between two frames, as connecting it again goes on from there without any effect on the machine.
    pub fn disconnect_recorder(&mut self) -> Option<Recorder> {
        self.board.serial.disconnect_recorder(self.elapsed_cycles())
    }

    /// Returns the speaker of the cassette recorder, which plays the sound of the tape, including while it is recorded.
    /// Its audio samples have the same times as those of the speaker of the machine, and are silent while no recorder
    /// is connected.
    pub fn recorder_speaker(&mut self) -> &mut Speaker {
        self.board.serial.recorder_speaker(self.elapsed_cycles())
    }

    /// Returns whether the machine lets the motor of the cassette recorder run, through its remote control plug.
    pub fn is_tape_motor_on(&self) -> bool {
        self.board.serial.is_motor_on()
    }

    /// Returns the monitor, whose picture is complete when [`Self::run_frame`] returns.
    pub fn monitor(&self) -> &Monitor {
        &self.board.monitor
    }

    /// Returns the speaker, in order to take the audio samples that it produces.
    ///
    /// It plays a tone of 2400 Hz for as long as bit 5 of port 40 is set, whose samples go from 0 to 1.
    pub fn speaker(&mut self) -> &mut Speaker {
        self.board.speaker()
    }

    /// Returns the calendar clock, in order to set its time. It has a battery, which keeps it running while the machine
    /// is powered off.
    pub fn calendar(&mut self) -> &mut Upd1990 {
        self.board.calendar.sync()
    }

    /// Returns the keyboard, in order to press and release keys.
    pub fn keyboard(&mut self) -> &mut Keyboard {
        &mut self.board.keyboard
    }

    /// Presses or releases the reset button, which resets the machine when it is released.
    pub fn set_reset_button(&mut self, is_pressed: bool) {
        self.board.reset.set_button(is_pressed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches() {
        assert_eq!([0b1111_0011, 0b1111_0011], Switches::default().ports());
        let switches = Switches {
            basic: Basic::N,
            is_terminal: true,
            has_40_columns: true,
            has_20_rows: true,
            has_shift_codes: true,
            handles_del: true,
            parity: Some(Parity::Even),
            has_7_data_bits: true,
            has_2_stop_bits: true,
            has_xon_xoff: true,
            is_half_duplex: true,
        };
        assert_eq!([0b1100_1100; 2], switches.ports());
    }
}

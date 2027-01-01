//! An emulator of the NEC PC-8001, of the PC-8001mkII and of the PC-8001mkIISR.
//!
//! It is based on the schematic of the PC-8001, which comments refer to through the numbers of its parts, such as IC22
//! for the CPU, and on the parts list that comes with it. Both were published in the December 1980 issue of I/O, then
//! in PC-8001活用研究 (工学社, 1982, pp. 333-340), with a warning that NEC does not vouch for them. Another schematic
//! appeared in ASCII the same month, which Akira Kawamata found to be based on an older design and to contain mistakes
//! (あなたの知らないN-BASICの真実, appendix N). The parts list gives the models of the chips: a µPD780C-1 CPU,
//! a µPD8257C-5 DMA controller, a µPD3301D CRT controller, a µPD8251C USART and a µPD1990C calendar. The documentation
//! of Enri (<http://www43.tok2.com/home/cmpslv/>) describes the I/O ports from the point of view of software.
//!
//! The PC-8001mkII and the PC-8001mkIISR have most of the same circuits. The `mk2` module holds those that they add,
//! and lists their sources.
//!
//! The CPU drives the rest of the machine: the board that surrounds it goes through every edge of its clock as well,
//! and so does the device on its expansion bus, if any.
//!
//! The delays of the chips and the timing of dynamic memory are not emulated: signals change on the edges of the CPU
//! clock.

mod board;
mod clock;
mod expansion;
mod keyboard;
mod memory;
mod mk2;
mod pcg;
mod plotter;
mod reset;
mod serial;
mod snapshot;
#[cfg(feature = "state")]
mod state;
mod video;

use crate::calendar::Upd1990;
use crate::cpu::{Z80Variant, Z80};
use crate::disk_unit::Pc8031;
use crate::monitor::Monitor;
use crate::pcg::Voices;
use crate::printer::Pc8023;
use crate::serial::{Link, SerialInputs, SerialOutputs};
use crate::sound_board::SoundBoard;
use crate::speaker::Speaker;
use crate::tape::Recorder;
use board::Board;
pub(crate) use clock::CPU_EDGE;
pub use clock::CPU_FREQUENCY;
use expansion::DiskPort;
pub use expansion::{
    Expansion, Ieee488Switches, ParallelInputs, ParallelOutputs, Pc8011, Pc8011ResetMode, Pc8012,
    Pc8033, RamCard, RamCardJumpers, Unit as ExpansionUnit, PC8011_MAX_MEMORY_PACKS,
    PC8011_PROM_AREA_SIZE, PC8012_SLOTS, PC8013_SLOTS, PROM_SIZE, RAM_CARD_BANKS, SERIAL_CHANNELS,
};
pub use keyboard::Keyboard;
pub use mk2::sr::{Basic as Mk2SrBasic, Configuration as Mk2SrConfiguration, N80SR_ROM_SIZE};
pub use mk2::{
    Basic, Card as Mk2Card, Configuration as Mk2Configuration, GeneralPurposeInputs,
    GeneralPurposeOutputs, KANJI_ROM_SIZE, SLOTS as MK2_SLOTS,
};
pub use plotter::PlotterPort;
use plotter::PrinterPortDevice;
pub use serial::SerialRate;
pub(crate) use serial::RESET_DURATION;
pub use snapshot::SnapshotError;
#[cfg(feature = "state")]
pub use state::StateError;
pub use video::CHARACTER_ROM_SIZE;

/// The number of ROM sockets. The first three hold N-BASIC, and the last one is free for an additional ROM.
pub const ROM_SOCKETS: usize = 4;
/// The size of the ROM that a socket holds.
pub const ROM_SIZE: usize = 0x2000;

/// The rate of the audio samples in Hz, until [`Speaker::set_sample_rate`] changes it.
pub const SAMPLE_RATE: u64 = 48_000;

/// The amount of RAM of a PC-8001.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Ram {
    /// 16 KB from address C000, which is what the base model has.
    #[default]
    Kb16,
    /// 32 KB from address 8000, once a second bank of 8 chips is added to the board.
    Kb32,
}

/// The hardware of a PC-8001 that stays the same while it runs.
///
/// Peripherals on its external connectors, such as a printer or a cassette recorder, are not part of it, as they can
/// be connected and disconnected while the machine runs, with [`Pc8001::connect_printer`] for example.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Configuration {
    pub ram: Ram,
    /// The unit on the expansion bus, if any.
    pub expansion: Option<Expansion>,
    /// The number of voices of the PCG-8100 that takes the place of the CPU and of the character generator, if any.
    pub pcg: Option<Voices>,
}

/// The model of a machine, with its configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Model {
    Pc8001(Configuration),
    /// A PC-8001mkII, whose ROM of 32 KB fills all sockets.
    Pc8001Mk2(Mk2Configuration),
    /// A PC-8001mkIISR, whose ROM of N80-BASIC and N-BASIC fills all sockets. [`Pc8001::set_n80sr_rom`] adds the other.
    Pc8001Mk2Sr(Mk2SrConfiguration),
}

impl Model {
    /// Returns the cards in the slots of a PC-8001mkII or of a PC-8001mkIISR. The PC-8001 has none.
    pub fn cards(self) -> [Option<Mk2Card>; MK2_SLOTS] {
        match self {
            Self::Pc8001(_) => [None; MK2_SLOTS],
            Self::Pc8001Mk2(configuration) => configuration.cards,
            Self::Pc8001Mk2Sr(configuration) => [configuration.card, None],
        }
    }
}

impl From<Configuration> for Model {
    fn from(configuration: Configuration) -> Self {
        Model::Pc8001(configuration)
    }
}

impl From<Mk2Configuration> for Model {
    fn from(configuration: Mk2Configuration) -> Self {
        Model::Pc8001Mk2(configuration)
    }
}

impl From<Mk2SrConfiguration> for Model {
    fn from(configuration: Mk2SrConfiguration) -> Self {
        Model::Pc8001Mk2Sr(configuration)
    }
}

/// A NEC PC-8001, PC-8001mkII or PC-8001mkIISR.
pub struct Pc8001 {
    cpu: Z80,
    board: Board,
    model: Model,
}

impl Pc8001 {
    /// Returns a machine that was just powered on. The CPU remains in reset for about 70 ms, then for a short while
    /// again as soon as it fetches its first opcode, like when the reset button is released.
    ///
    /// `roms` holds the contents of each ROM socket in the order of their addresses, which start from 0. A socket
    /// without contents is empty. The character generator has its own ROM, with 8 bytes per character, from top to
    /// bottom.
    ///
    /// This is the base model, with 16 KB of RAM. See [`Self::with_configuration`] for other ones.
    pub fn new(
        roms: [Option<&[u8; ROM_SIZE]>; ROM_SOCKETS],
        characters: &[u8; CHARACTER_ROM_SIZE],
    ) -> Self {
        Self::with_configuration(roms, characters, Configuration::default())
    }

    /// Returns a machine with the given configuration that was just powered on, like [`Self::new`].
    pub fn with_configuration(
        roms: [Option<&[u8; ROM_SIZE]>; ROM_SOCKETS],
        characters: &[u8; CHARACTER_ROM_SIZE],
        configuration: impl Into<Model>,
    ) -> Self {
        let model = configuration.into();
        let mut cpu = Z80::default();
        cpu.variant = Z80Variant::NEC;
        cpu.power_on();

        Self { cpu, board: Board::new(roms, characters, model), model }
    }

    pub fn model(&self) -> Model {
        self.model
    }

    /// Runs the machine for the duration of a CPU instruction or interrupt response, or of a reset from start to end.
    pub fn step(&mut self) {
        let board = &mut self.board;
        self.cpu.step(|pins| board.clock_edge(pins));
    }

    /// Runs the machine until the picture of the next frame is complete, give or take an instruction.
    ///
    /// This is when the vertical retrace reaches the video circuits, which follow the CRT controller by the duration of
    /// a character, so that the last one of the picture has been displayed.
    ///
    /// The retrace never comes if a program keeps resetting the counters of the CRT controller. The machine then only
    /// runs for a quarter of a second, which is longer than a frame in any screen format.
    pub fn run_frame(&mut self) {
        let end = self.elapsed_cycles() + CPU_FREQUENCY / 4;
        for is_complete in [true, false] {
            while self.board.video.is_vertical_retrace() == is_complete
                && self.elapsed_cycles() < end
            {
                self.step();
            }
        }
    }

    /// Returns whether the CRT controller is in a vertical retrace.
    pub fn is_vertical_retrace(&self) -> bool {
        self.board.is_vertical_retrace()
    }

    /// Returns the number of CPU clock cycles elapsed since the machine was powered on.
    pub fn elapsed_cycles(&self) -> u64 {
        self.board.elapsed_edges / 2
    }

    /// Returns the CPU, whose state is only meaningful in between instructions.
    pub fn cpu(&self) -> &Z80 {
        &self.cpu
    }

    /// Returns the value held in the memory of the board at the given address. Where an expansion unit disables the
    /// ROM, the value is FF, whereas the CPU reads the memory of the unit.
    pub fn peek(&self, address: u16) -> u8 {
        self.board.read_memory(address)
    }

    /// Returns the monitor, whose picture is complete when [`Self::run_frame`] returns.
    pub fn monitor(&self) -> &Monitor {
        &self.board.monitor
    }

    /// Returns the level of the monochrome video output for a color of the picture, from 0 for black to 1 for white.
    pub fn monochrome_level(&self, color: u8) -> f32 {
        let voltage = match self.model {
            Model::Pc8001(_) => video::monochrome_voltage,
            Model::Pc8001Mk2(_) | Model::Pc8001Mk2Sr(_) => mk2::monochrome_voltage,
        };
        (voltage(color) - voltage(0)) / (voltage(0b111) - voltage(0))
    }

    /// Returns the speaker, in order to take the audio samples that it produces.
    ///
    /// It plays a tone of 2400 Hz for as long as bit 5 of port 40 is set. Programs make other sounds by changing that
    /// bit faster. The samples of this tone go from 0 to 1. A PC-8001mkIISR adds the sound of its YM2203 to them, which
    /// can go from -1.6 to 2.7.
    pub fn speaker(&mut self) -> &mut Speaker {
        self.board.speaker()
    }

    /// Returns the sound boards in the slots, for example to take their sound.
    pub fn sound_boards(&mut self) -> &mut [SoundBoard] {
        self.board.mk2.as_mut().map_or(&mut [], |mk2| &mut mk2.sound_boards)
    }

    /// Returns the unit on the expansion bus, if any, for example to reach the serial and parallel ports of a PC-8011.
    pub fn expansion(&mut self) -> Option<&mut ExpansionUnit> {
        self.board.expansion.as_mut()
    }

    /// Puts PROMs in the sockets of the expansion unit, with the given contents from the first socket. The sockets that
    /// they do not fill are left empty. A PC-8011 takes up to [`PC8011_PROM_AREA_SIZE`] bytes, and a PC-8012 or a
    /// PC-8013 up to [`PROM_SIZE`]. Nothing changes with a unit that has no such sockets.
    ///
    /// A PC-8001mkII or a PC-8001mkIISR has a socket for a ROM of up to [`ROM_SIZE`] bytes on its board, at the
    /// addresses of the last 8 KB of its own ROM.
    ///
    /// # Panics
    ///
    /// Panics if the contents are larger than the sockets.
    pub fn set_expansion_proms(&mut self, contents: &[u8]) {
        if let Some(expansion) = &mut self.board.expansion {
            expansion.set_proms(contents);
        } else if let Some(mk2) = &mut self.board.mk2 {
            assert!(contents.len() <= ROM_SIZE, "the contents of the ROM are too large");
            mk2.expansion_rom = contents.to_vec();
        }
    }

    /// Connects a kanji ROM board to a PC-8001mkII or a PC-8001mkIISR, with the upper byte of each word first in the
    /// contents of the ROM. Nothing changes on a PC-8001, which has no connector for it.
    pub fn connect_kanji_rom(&mut self, contents: &[u8; KANJI_ROM_SIZE]) {
        if let Some(mk2) = &mut self.board.mk2 {
            mk2.kanji_rom.contents = contents.to_vec();
        }
    }

    /// Gives a PC-8001mkIISR the ROM of N80SR-BASIC: the 32 KB at 0000-7FFF, then the 8 KB of the graphics routines.
    /// Without it, these addresses read as FF while software selects this ROM. Nothing changes on another machine.
    pub fn set_n80sr_rom(&mut self, contents: &[u8; N80SR_ROM_SIZE]) {
        if let Some(sr) = self.board.mk2.as_mut().and_then(|mk2| mk2.sr.as_mut()) {
            sr.rom = contents.to_vec();
        }
    }

    /// Gives a PC-8001mkIISR the second set of characters of its generator, which has hiragana. These are the second
    /// 2 KB of its ROM of 8 KB, whose second half repeats the first. Without them, both sets are the same. Nothing
    /// changes on another machine, which never displays them.
    pub fn set_hiragana(&mut self, characters: &[u8; CHARACTER_ROM_SIZE]) {
        self.board.video.characters[1] = *characters;
    }

    /// Connects a disk unit to the port of a PC-8001mkII or a PC-8001mkIISR, or to that of an expansion unit such as
    /// a PC-8033. The disk unit is given back if there is no port for it.
    pub fn connect_disk_unit(&mut self, unit: Pc8031) -> Result<(), Box<Pc8031>> {
        match self.board.disk_port() {
            Some(port) => {
                port.connect(unit);
                Ok(())
            }
            None => Err(Box::new(unit)),
        }
    }

    /// Disconnects the disk unit, if any, and returns it with the disks in its drives.
    pub fn disconnect_disk_unit(&mut self) -> Option<Pc8031> {
        self.board.disk_port().and_then(DiskPort::disconnect)
    }

    /// Returns the disk unit, if one is connected, for example to insert disks in its drives.
    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.board.disk_unit()
    }

    /// Connects a printer to the printer port, in place of the printer or the plotter that is connected to it, if any.
    /// The BUSY signal reads as active while nothing is connected, and N-BASIC then waits forever when it has something
    /// to print.
    pub fn connect_printer(&mut self, printer: Pc8023) {
        self.board.printer_port = Some(PrinterPortDevice::Printer(Box::new(printer)));
    }

    /// Disconnects the printer, if any, and returns it with what it has yet to print. It can be connected to another
    /// machine, as when this one is turned off, since a printer has a power supply of its own.
    pub fn disconnect_printer(&mut self) -> Option<Pc8023> {
        self.printer()?;
        match self.board.printer_port.take() {
            Some(PrinterPortDevice::Printer(printer)) => Some(printer.unplugged()),
            _ => None,
        }
    }

    /// Returns the printer, if one is connected, in order to take what it has received.
    pub fn printer(&mut self) -> Option<&mut Pc8023> {
        match &mut self.board.printer_port {
            Some(PrinterPortDevice::Printer(printer)) => Some(printer),
            _ => None,
        }
    }

    /// Sets the lines of the serial connector that the machine reads. Until then, they are as when nothing is
    /// connected: all high, except for RxD on the PC-8001mkII. A link drives them instead while it is connected.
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
    ///
    /// # Panics
    ///
    /// Panics if the machine does not have this rate. See [`SerialRate::PC8001`] and [`SerialRate::PC8001_MK2`].
    pub fn set_serial_rate(&mut self, rate: SerialRate) {
        let is_mk2 = self.board.mk2.is_some();
        let rates = if is_mk2 { SerialRate::PC8001_MK2 } else { SerialRate::PC8001 };
        assert!(rates.contains(&rate), "the machine does not have this rate");
        self.board.serial.connector_rate = rate;
    }

    /// Connects a cassette recorder to the cassette interface. It plays or records its tape along with the machine, on
    /// the same clock, whenever the machine lets its motor run.
    ///
    /// The machine always sends it a signal, whether or not data is being saved: a tone of 2400 Hz for a 1, and of
    /// 1200 Hz for a 0.
    pub fn connect_recorder(&mut self, recorder: Recorder) {
        self.board.connect_recorder(recorder);
    }

    /// Disconnects the cassette recorder, if any, and returns it. This is also how its buttons and its tape are reached
    /// between two frames, as connecting it again goes on from there without any effect on the machine.
    pub fn disconnect_recorder(&mut self) -> Option<Recorder> {
        self.board.disconnect_recorder()
    }

    /// Returns the speaker of the cassette recorder, which plays the sound of the tape, including while it is recorded.
    /// Its audio samples have the same times as those of the speaker of the machine, and are silent while no recorder
    /// is connected.
    pub fn recorder_speaker(&mut self) -> &mut Speaker {
        self.board.recorder_speaker()
    }

    /// Returns whether the machine lets the motor of the cassette recorder run, through its remote control plug.
    pub fn is_tape_motor_on(&self) -> bool {
        self.board.serial.is_motor_on()
    }

    /// Returns whether the lamp N80SR-BASIC of a PC-8001mkIISR is lit. It is taken to show bit 7 of port 33, which
    /// selects N80SR mode, since it is off once SHIFT has started N80-BASIC, although DIP switch 1 is on (安立隆一 and
    /// 安立雅子, PC-8001mkIISRプログラミング入門, ナツメ社, 1985, frame 55 of
    /// <https://dl.ndl.go.jp/pid/12631347>).
    pub fn is_n80sr_lamp_lit(&self) -> bool {
        let display = self.board.mk2.as_ref().and_then(|mk2| mk2.graphics.sr.as_ref());
        display.is_some_and(|display| display.is_n80sr_mode())
    }

    /// Returns the calendar clock, in order to set its time. That of the PC-8001mkII and of the PC-8001mkIISR has
    /// a battery, which keeps it running while the machine is powered off (PC-8001mkII User's Manual, p. 3-6).
    pub fn calendar(&mut self) -> &mut Upd1990 {
        self.board.calendar.sync()
    }

    /// Returns the keyboard, in order to press or release keys.
    pub fn keyboard(&mut self) -> &mut Keyboard {
        &mut self.board.keyboard
    }

    /// Disconnects the device on the PORT connector of a PC-8001mkIISR.
    pub fn disconnect_port(&mut self) {
        if let Some(sr) = self.board.mk2.as_mut().and_then(|mk2| mk2.sr.as_mut()) {
            sr.port = keyboard::PortInput::None;
        }
    }

    /// Closes the contacts of a joystick on the PORT connector of a PC-8001mkIISR that press the keys at the given
    /// positions, replacing any external keyboard. There, [`Keyboard::TAB`] is the TAB key of the PC-8801, which only
    /// N80SR-BASIC reads. Nothing changes on another machine, which does not have this connector.
    ///
    /// # Panics
    ///
    /// Panics if a position is outside of the 16 rows and the 8 columns of the connector.
    pub fn set_joystick(&mut self, contacts: &[(usize, usize)]) {
        if let Some(sr) = self.board.mk2.as_mut().and_then(|mk2| mk2.sr.as_mut()) {
            let mut rows = [0; 16];
            for &(row, column) in contacts {
                assert!(row < 16 && column < 8, "invalid keyboard position ({row}, {column})");
                rows[row] |= 1 << column;
            }
            sr.port = keyboard::PortInput::Joystick(rows);
        }
    }

    /// Presses the given keys on a PC-8801 keyboard on the PORT connector of a PC-8001mkIISR,
    /// replacing any joystick interface. The built-in keyboard keeps its state.
    /// Rows 0–9 match the built-in keyboard. Row 10 from bit 0 is TAB, ↓, ←, HELP, COPY, keypad minus,
    /// keypad divide and CAPS. Row 11 has ROLL UP and ROLL DOWN.
    /// Nothing changes on machines without PORT.
    ///
    /// # Panics
    ///
    /// Panics on the PC-8001mkIISR for a position outside rows 0 to 10, columns 0 to 7, or row 11, columns 0 and 1.
    pub fn set_external_keys(&mut self, keys: &[(usize, usize)]) {
        if let Some(sr) = self.board.mk2.as_mut().and_then(|mk2| mk2.sr.as_mut()) {
            let mut rows = [0; 12];
            for &(row, column) in keys {
                assert!(
                    row < 11 && column < 8 || row == 11 && column < 2,
                    "invalid external keyboard position ({row}, {column})"
                );
                rows[row] |= 1 << column;
            }
            sr.port = keyboard::PortInput::Keyboard(rows);
        }
    }

    /// Drives LPEN at the CRT controller (PC-8001mkII User's Manual, pp. 13-3 and 13-4).
    /// A rising edge sampled on the character clock records a position after the controller's own delay.
    /// The caller supplies the signal, including any delay of the pen and the display.
    pub fn set_light_pen(&mut self, high: bool) {
        self.board.monitor.pen.input = high;
    }

    /// Presses a PC-8045 against a dot of the monitor picture, or lifts it with `None`.
    /// The monochrome CRT socket must be wired for LPEN. A monochrome monitor can plug
    /// into the pen's interface box (鈴木雅晴, 月刊マイコン, January 1981, p. 129).
    /// Detection assumes a one-dot aperture and the same delay on both displays.
    pub fn aim_light_pen(&mut self, position: Option<(usize, usize)>, monochrome: bool) {
        let board = &mut self.board;
        if board.monitor.pen.position == position && board.monitor.is_monochrome == monochrome {
            return;
        }
        // Dots already scanned belong to the previous aim, even partway through a character.
        let graphics = board.mk2.as_ref().map(|mk2| &mk2.graphics);
        board.video.display_elapsed_dots(graphics, &mut board.monitor);
        board.monitor.pen.position = position;
        board.monitor.is_monochrome = monochrome;
    }

    /// Connects the experimental LD-7000 to PORT with a side loaded, or ejects it.
    pub fn set_laserdisc(&mut self, side: Option<crate::laserdisc::Side>) {
        let Some(outputs) = self.general_purpose_outputs() else { return };
        let now = self.elapsed_cycles();
        if let Some(mk2) = &mut self.board.mk2 {
            mk2.general_purpose = GeneralPurposeInputs::default();
            mk2.laserdisc = side.map(|side| {
                let mut player = Box::new(crate::laserdisc::Player::new(side));
                player.control(now, outputs.uop1);
                player
            });
        }
    }

    pub fn laserdisc(&self) -> Option<&crate::laserdisc::Player> {
        self.board.mk2.as_ref()?.laserdisc.as_deref()
    }

    /// Sets the input levels of the general-purpose connector. Only the PC-8001mkII has it.
    pub fn set_general_purpose_inputs(&mut self, inputs: GeneralPurposeInputs) {
        if let Some(mk2) = self.board.mk2.as_mut().filter(|mk2| mk2.sr.is_none()) {
            mk2.laserdisc = None;
            mk2.general_purpose = inputs;
        }
    }

    /// Returns the output levels of the general-purpose connector, if the machine has one.
    pub fn general_purpose_outputs(&self) -> Option<GeneralPurposeOutputs> {
        matches!(self.model, Model::Pc8001Mk2(_)).then(|| self.board.general_purpose_outputs())
    }

    /// Presses or releases the reset button.
    pub fn set_reset_button(&mut self, is_pressed: bool) {
        self.board.reset.set_button(is_pressed);
    }
}

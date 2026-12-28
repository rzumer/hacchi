//! The machine with its peripherals, as the interface uses it: how it keeps up with real time, and how its printers,
//! its plotter, its disk unit and its serial ports are connected and configured.

use crate::roms::{Kind, Roms};
use crate::serial::SerialPort;
use crate::settings;
use hacchi::calendar::Time;
use hacchi::disk_unit::{Model, Pc8031, ROM_SIZE as DISK_UNIT_ROM_SIZE};
use hacchi::pc8001::{
    self, ExpansionUnit, Ieee488Switches, Pc8001, PlotterPort, SerialRate, CPU_FREQUENCY,
    ROM_SOCKETS,
};
use hacchi::plotter::{Mode, Wx4671};
use hacchi::printer::{self, Output, Pc8023};
use hacchi::serial::Link;
use hacchi::sound_board::{Midi, SoundBoard};
use jiff::civil::DateTime;
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// The printer ports that a printer can be connected to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum PrinterPort {
    Machine,
    DiskUnit,
}

impl PrinterPort {
    pub const ALL: [Self; 2] = [Self::Machine, Self::DiskUnit];
}

/// The switches on the control panel of the printer.
#[derive(Clone, Copy)]
pub enum PrinterSwitch {
    Select,
    LineFeed,
    TopOfForm,
}

/// Returns a time of the host in the format of the calendar clock.
fn calendar_time(time: DateTime) -> Time {
    let digits = |value: i8| (16 * (value / 10) + value % 10) as u8;
    Time {
        second: digits(time.second()),
        minute: digits(time.minute()),
        hour: digits(time.hour()),
        date: digits(time.day()),
        day_of_week: time.weekday().to_sunday_zero_offset() as u8,
        month: time.month() as u8,
    }
}

/// A machine that keeps up with real time, or that runs as fast as the host allows in turbo mode.
pub struct Machine {
    pub pc8001: Pc8001,
    /// When the machine was last updated, unless it has been paused since.
    last_update: Option<Instant>,
    /// The duration by which the machine is late. It can be negative, since the machine runs for whole frames.
    delay: f64,
    /// The speed of the machine, as a factor of its original speed. It follows the clock that the host plays the sound
    /// with.
    pub speed: f64,
    /// Whether each printer is another one than when its output was last taken, in the order of [`PrinterPort::ALL`].
    are_printers_new: [bool; 2],
}

/// The relation between the time of the host and the clock cycles of the machine.
#[derive(Clone, Copy)]
pub struct Timeline {
    /// When the machine reaches the last clock cycle that it has run, and the number of this cycle.
    time: Instant,
    cycles: u64,
    /// The number of clock cycles in a second of the host.
    frequency: f64,
}

impl Timeline {
    /// Returns the time of a clock cycle that the machine has already run.
    pub fn time_of(self, cycles: u64) -> Instant {
        self.time - Duration::from_secs_f64((self.cycles - cycles) as f64 / self.frequency)
    }

    /// Returns the clock cycle of the given time, or the last one that the machine has run if it comes later.
    pub fn cycles_at(self, time: Instant) -> u64 {
        let duration = time.saturating_duration_since(self.time);
        self.cycles + (duration.as_secs_f64() * self.frequency) as u64
    }
}

impl Machine {
    /// The longest delay that the machine catches up with, in seconds.
    /// It slows down instead if the host is not fast enough, or was suspended.
    const MAX_DELAY: f64 = 0.1;
    /// How long the machine runs between two updates of the interface in turbo mode. This is about the duration of a
    /// frame on a 60 Hz display.
    const TURBO_SLICE: Duration = Duration::from_millis(15);

    /// Returns a machine of the given model that was just powered on, unless some of its ROM images are missing.
    ///
    /// The clocks of the PC-8001mkII and of the PC-8001mkIISR have a battery, so they show the time of the host.
    /// N80SR-BASIC would not start with a clock that was never set, since it reads it again until the month is not 0,
    /// or until the STOP key is pressed (ROM 1385).
    pub fn new(roms: &Roms, configuration: pc8001::Model, now: Instant) -> Option<Self> {
        let model = settings::Model::from(configuration);
        if !roms.missing(model, None).is_empty() {
            return None;
        }
        let rom = |kind| roms.contents(model, kind);
        let basic = rom(match model {
            settings::Model::Pc8001 => Kind::NBasic,
            settings::Model::Pc8001Mk2 => Kind::N80Basic,
            settings::Model::Pc8001Mk2Sr => Kind::Mk2SrN80Basic,
        });
        let mut sockets = [None; ROM_SOCKETS];
        for (socket, rom) in sockets.iter_mut().zip(basic.as_chunks().0) {
            *socket = Some(rom);
        }
        // N-BASIC leaves the last socket of the PC-8001 free. On the other machines, the expansion ROM has its own.
        let expansion_rom = rom(Kind::ExpansionRom);
        let proms = if let pc8001::Model::Pc8001(configuration) = configuration {
            sockets[ROM_SOCKETS - 1] = expansion_rom.try_into().ok();
            roms.expansion_proms(configuration.expansion)
        } else {
            expansion_rom
        };

        let characters = roms.characters(model)?;
        let mut pc8001 = Pc8001::with_configuration(sockets, characters, configuration);
        pc8001.set_expansion_proms(proms);
        if model == settings::Model::Pc8001Mk2Sr {
            pc8001.set_n80sr_rom(rom(Kind::N80SrBasic).try_into().ok()?);
            pc8001.set_hiragana(rom(Kind::Mk2SrCharacters).last_chunk()?);
        }
        if model != settings::Model::Pc8001 {
            pc8001.calendar().set_time(calendar_time(ZonedDateTime::now().datetime()));
            if let Ok(kanji_rom) = rom(Kind::KanjiRom).try_into() {
                pc8001.connect_kanji_rom(kanji_rom);
            }
        }
        Some(Self::from_pc8001(pc8001, now))
    }

    fn from_pc8001(pc8001: Pc8001, now: Instant) -> Self {
        Self {
            pc8001,
            last_update: Some(now),
            delay: 0.0,
            speed: 1.0,
            are_printers_new: [false; 2],
        }
    }

    /// Runs the machine up to the given time, and returns whether it has displayed a new frame.
    pub fn run_until(&mut self, now: Instant) -> bool {
        let last_update = self.last_update.replace(now).unwrap_or(now);
        self.delay += now.saturating_duration_since(last_update).as_secs_f64() * self.speed;
        self.delay = self.delay.min(Self::MAX_DELAY);

        let is_late = self.delay > 0.0;
        while self.delay > 0.0 {
            self.delay -= self.run_frame();
        }

        is_late
    }

    /// Returns when the next frame of the machine begins.
    pub fn next_frame(&self) -> Instant {
        let last_update = self.last_update.unwrap_or_else(Instant::now);
        last_update + Duration::from_secs_f64((-self.delay).max(0.0) / self.speed)
    }

    /// Returns the times of the clock cycles of the machine, at its current speed.
    pub fn timeline(&self) -> Timeline {
        Timeline {
            time: self.next_frame(),
            cycles: self.pc8001.elapsed_cycles(),
            frequency: CPU_FREQUENCY as f64 * self.speed,
        }
    }

    /// Runs the machine without limiting its speed, until [`Self::TURBO_SLICE`] has passed on the host. It runs for at
    /// least one frame.
    pub fn run_turbo(&mut self) {
        let start = Instant::now();
        loop {
            self.run_frame();
            if start.elapsed() >= Self::TURBO_SLICE {
                break;
            }
        }
        // There is no delay to make up for when the machine goes back to its normal speed.
        self.last_update = Some(Instant::now());
        self.delay = 0.0;
    }

    /// Runs the machine for one frame. Returns the emulated duration of the frame, in seconds.
    fn run_frame(&mut self) -> f64 {
        let start = self.pc8001.elapsed_cycles();
        self.pc8001.run_frame();
        (self.pc8001.elapsed_cycles() - start) as f64 / CPU_FREQUENCY as f64
    }

    /// Pauses the machine until the next update, which does not catch up with the time in between.
    pub fn pause(&mut self) {
        self.last_update = None;
    }

    /// Sets the number of samples per second of the sound.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.pc8001.speaker().set_sample_rate(sample_rate.into());
        if let Some(pcg) = self.pc8001.pcg() {
            pcg.speaker().set_sample_rate(sample_rate.into());
        }
        for board in self.pc8001.sound_boards() {
            board.speaker().set_sample_rate(sample_rate.into());
        }
        self.pc8001.recorder_speaker().set_sample_rate(sample_rate.into());
    }

    /// Restores a state that was saved with the same ROMs and the same configuration. Its peripherals take the place of
    /// those that are connected.
    pub fn load_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.pc8001.load_state(state).map_err(|error| error.to_string())?;
        self.are_printers_new = [true; 2];
        Ok(())
    }

    /// Loads a snapshot of the RAM. The machine runs as fast as the host allows until N-BASIC has started.
    pub fn load_snapshot(&mut self, snapshot: &[u8]) -> Result<(), String> {
        self.pc8001.load_snapshot(snapshot).map_err(|error| error.to_string())?;
        self.pause();
        Ok(())
    }

    /// Connects a printer of the given configuration to the machine, or disconnects it if there is none. A printer of
    /// another configuration is replaced, along with what it has yet to print.
    pub fn set_printer(&mut self, configuration: Option<printer::Configuration>) {
        if self.printer_configuration(PrinterPort::Machine) == configuration {
            return;
        }
        self.pc8001.disconnect_printer();
        if let Some(configuration) = configuration {
            self.pc8001.connect_printer(Pc8023::new(configuration));
            self.are_printers_new[PrinterPort::Machine as usize] = true;
        }
    }

    /// Returns the configuration of the printer on a port, if one is connected.
    pub fn printer_configuration(&mut self, port: PrinterPort) -> Option<printer::Configuration> {
        self.printer(port).map(|printer| printer.configuration())
    }

    /// Returns the printer on a port, if one is connected.
    pub fn printer(&mut self, port: PrinterPort) -> Option<&mut Pc8023> {
        match port {
            PrinterPort::Machine => self.pc8001.printer(),
            PrinterPort::DiskUnit => self.pc8001.disk_unit().and_then(Pc8031::printer),
        }
    }

    /// Returns whether the printer on a port is selected, if one is connected.
    pub fn is_printer_selected(&mut self, port: PrinterPort) -> Option<bool> {
        self.printer(port).map(|printer| printer.is_selected())
    }

    /// Presses a switch of the printer on a port, if one is connected.
    pub fn press_printer_switch(&mut self, port: PrinterPort, switch: PrinterSwitch) {
        if let Some(printer) = self.printer(port) {
            match switch {
                PrinterSwitch::Select => printer.press_select(),
                PrinterSwitch::LineFeed => printer.press_line_feed(),
                PrinterSwitch::TopOfForm => printer.press_top_of_form(),
            }
        }
    }

    /// Takes the disk unit, the printers and the plotter of the machine that this one replaces. They have separate
    /// power supplies, so they stay turned on in the meantime. The disk unit and the plotter are only kept if this
    /// machine has a port for them.
    pub fn take_peripherals(&mut self, mut other: Self) {
        if let Some(unit) = other.pc8001.disconnect_disk_unit() {
            // The unit is dropped if there is no port for it.
            let _ = self.pc8001.connect_disk_unit(unit);
        }
        if let Some(printer) = other.pc8001.disconnect_printer() {
            self.pc8001.connect_printer(printer);
        }
        let port = other.pc8001.plotter_port();
        if let (Some(port), Some(plotter)) = (port, other.pc8001.disconnect_plotter()) {
            self.pc8001.connect_plotter(port, plotter);
        }
        self.are_printers_new = other.are_printers_new;
    }

    /// Connects a disk unit of the given model with the given firmware, or disconnects it if there is none. A unit
    /// with other firmware, of another model or with other drives is replaced by a new one, which takes its printer,
    /// and its disks where it has the same drives. Nothing is connected if the machine has no port for a disk unit.
    pub fn set_disk_unit(
        &mut self,
        firmware: Option<&[u8; DISK_UNIT_ROM_SIZE]>,
        model: Model,
        has_expansion: bool,
    ) {
        let Some(firmware) = firmware else {
            self.pc8001.disconnect_disk_unit();
            return;
        };
        let is_same = |unit: &mut Pc8031| {
            unit.rom() == firmware.as_slice()
                && unit.model() == model
                && unit.has_expansion() == has_expansion
        };
        if self.pc8001.disk_unit().is_some_and(is_same) {
            return;
        }
        let mut unit = Pc8031::new(firmware, model, has_expansion);
        if let Some(mut old) = self.pc8001.disconnect_disk_unit() {
            if let Some(printer) = old.disconnect_printer() {
                unit.connect_printer(printer);
            }
            for drive in 0..unit.drive_count() {
                if let (Some(disk), Some(new)) =
                    (old.drive(drive).and_then(|old| old.eject()), unit.drive(drive))
                {
                    new.insert(disk);
                }
            }
        }
        let _ = self.pc8001.connect_disk_unit(unit);
    }

    /// Connects a printer of the given configuration to the disk unit, or disconnects it if there is none, as
    /// [`Self::set_printer`] does. Without a disk unit, this does nothing.
    pub fn set_disk_unit_printer(&mut self, configuration: Option<printer::Configuration>) {
        if self.printer_configuration(PrinterPort::DiskUnit) == configuration {
            return;
        }
        let Some(unit) = self.pc8001.disk_unit() else { return };
        unit.disconnect_printer();
        if let Some(configuration) = configuration {
            unit.connect_printer(Pc8023::new(configuration));
            self.are_printers_new[PrinterPort::DiskUnit as usize] = true;
        }
    }

    /// Returns the position of the head and of the paper of the printer on a port, if one is connected (see
    /// [`Pc8023::position`]).
    pub fn printer_position(&mut self, port: PrinterPort) -> Option<(u32, i32)> {
        self.printer(port).map(|printer| printer.position())
    }

    /// Removes and returns what the printer on a port has printed since the last call, if one is connected, and whether
    /// it is another printer than before.
    pub fn take_printed(&mut self, port: PrinterPort) -> Option<(Output, bool)> {
        let output = self.printer(port)?.take_output();
        Some((output, std::mem::take(&mut self.are_printers_new[port as usize])))
    }

    /// Connects the plotter to a port, or disconnects it if there is none. It stays turned on when it goes from one
    /// port to the other, but is turned off and on to change its mode.
    pub fn set_plotter(&mut self, port: Option<PlotterPort>, mode: Mode) {
        let is_same_mode = self.pc8001.plotter().is_none_or(|plotter| plotter.mode() == mode);
        if self.pc8001.plotter_port() == port && is_same_mode {
            return;
        }
        let plotter = self.pc8001.disconnect_plotter().filter(|_| is_same_mode);
        if let Some(port) = port {
            let plotter = plotter.unwrap_or_else(|| Wx4671::new(mode));
            self.pc8001.connect_plotter(port, plotter);
        }
    }

    /// Returns the address and the mode of the IEEE-488 interface, if the machine has a PC-8011.
    pub fn ieee488_switches(&mut self) -> Option<Ieee488Switches> {
        match self.pc8001.expansion() {
            Some(ExpansionUnit::Pc8011(unit)) => Some(unit.ieee488_switches()),
            _ => None,
        }
    }

    /// Sets the address and the mode of the IEEE-488 interface. This does nothing without a PC-8011.
    pub fn set_ieee488_switches(&mut self, switches: Ieee488Switches) {
        if let Some(ExpansionUnit::Pc8011(unit)) = self.pc8001.expansion() {
            unit.set_ieee488_switches(switches);
        }
    }

    /// Returns whether the machine has a serial port.
    pub fn has_serial_port(&mut self, port: SerialPort) -> bool {
        match port {
            SerialPort::Machine => true,
            SerialPort::Pc8011(_) => {
                matches!(self.pc8001.expansion(), Some(ExpansionUnit::Pc8011(_)))
            }
        }
    }

    /// Returns the rate of a serial port, if the machine has it.
    pub fn serial_rate(&mut self, port: SerialPort) -> Option<SerialRate> {
        match (port, self.pc8001.expansion()) {
            (SerialPort::Machine, _) => Some(self.pc8001.serial_rate()),
            (SerialPort::Pc8011(channel), Some(ExpansionUnit::Pc8011(unit))) => {
                Some(unit.serial_rate(channel))
            }
            _ => None,
        }
    }

    /// Sets the rate of a serial port. This does nothing if the machine does not have the port, or if the port does not
    /// have the rate, as when it was chosen for another machine.
    pub fn set_serial_rate(&mut self, port: SerialPort, rate: SerialRate) {
        let is_mk2 = !matches!(self.pc8001.model(), pc8001::Model::Pc8001(_));
        if !port.rates(is_mk2).contains(&rate) {
            return;
        }
        match (port, self.pc8001.expansion()) {
            (SerialPort::Machine, _) => self.pc8001.set_serial_rate(rate),
            (SerialPort::Pc8011(channel), Some(ExpansionUnit::Pc8011(unit))) => {
                unit.set_serial_rate(channel, rate);
            }
            _ => {}
        }
    }

    /// Returns the MIDI interface of the PC-8801-10, if there is one.
    pub fn midi(&mut self) -> Option<&mut Midi> {
        self.pc8001.sound_boards().iter_mut().find_map(SoundBoard::midi)
    }

    /// Returns the link on a serial port, if one is connected.
    pub fn serial_link(&mut self, port: SerialPort) -> Option<&mut Link> {
        match port {
            SerialPort::Machine => self.pc8001.serial_link(),
            SerialPort::Pc8011(channel) => match self.pc8001.expansion() {
                Some(ExpansionUnit::Pc8011(unit)) => unit.serial_link(channel),
                _ => None,
            },
        }
    }

    /// Connects a link to a serial port, or disconnects it. A port that the machine does not have stays as it is.
    pub fn set_serial_link(&mut self, port: SerialPort, is_connected: bool) {
        if is_connected == self.serial_link(port).is_some() {
            return;
        }
        match (port, is_connected) {
            (SerialPort::Machine, true) => self.pc8001.connect_serial_link(),
            (SerialPort::Machine, false) => self.pc8001.disconnect_serial_link(),
            (SerialPort::Pc8011(channel), is_connected) => {
                if let Some(ExpansionUnit::Pc8011(unit)) = self.pc8001.expansion() {
                    if is_connected {
                        unit.connect_serial_link(channel);
                    } else {
                        unit.disconnect_serial_link(channel);
                    }
                }
            }
        }
    }

    /// Presses the reset button, then releases it.
    pub fn reset(&mut self) {
        for is_pressed in [true, false] {
            self.pc8001.set_reset_button(is_pressed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roms::tests::{add, image, remove};

    /// Returns a machine that has gone through its power-on reset, and that is at the beginning of a frame.
    fn machine(now: Instant) -> Machine {
        let mut pc8001 = Pc8001::new([None; ROM_SOCKETS], &[0; hacchi::pc8001::CHARACTER_ROM_SIZE]);
        pc8001.run_frame();
        Machine::from_pc8001(pc8001, now)
    }

    /// The time of a clock cycle follows the speed of the machine. What comes after the last one is late by as much.
    #[test]
    fn timeline() {
        let start = Instant::now();
        let mut machine = machine(start);
        for speed in [1.0, 2.0] {
            machine.speed = speed;
            let timeline = machine.timeline();
            let cycles = machine.pc8001.elapsed_cycles();
            let time = timeline.time_of(cycles);
            assert_eq!(machine.next_frame(), time);
            let duration = Duration::from_millis(100);
            let past = timeline.time_of(cycles - CPU_FREQUENCY / 100);
            assert!((time - past).abs_diff(duration.div_f64(10.0 * speed)).as_micros() < 2);
            assert_eq!(cycles, timeline.cycles_at(past));
            let elapsed = timeline.cycles_at(time + duration) - cycles;
            assert!(elapsed.abs_diff((CPU_FREQUENCY as f64 * speed / 10.0) as u64) < 10);
        }
    }

    /// Returns the duration that the machine has gone through since it was returned by `machine`, in seconds.
    fn elapsed_time(machine: &Machine) -> f64 {
        let start = self::machine(Instant::now()).pc8001.elapsed_cycles();
        (machine.pc8001.elapsed_cycles() - start) as f64 / CPU_FREQUENCY as f64
    }

    /// The expansion ROM is in the last socket of the PC-8001, after N-BASIC. That of the PC-8001mkII shares its
    /// addresses with N80-BASIC, which bit 0 of port 31 selects. The CPU reads the kanji ROM through ports.
    #[test]
    fn optional_roms() {
        use hacchi::pc8001::{Configuration, Mk2Configuration};
        use settings::Model::{Pc8001, Pc8001Mk2};

        // LD A, 1; OUT (0x31), A; OUT (0xEA), A; IN A, (0xE8); LD (0xC000), A; HALT
        let program = [0x3E, 0x01, 0xD3, 0x31, 0xD3, 0xEA, 0xDB, 0xE8, 0x32, 0x00, 0xC0, 0x76];
        let mut roms = Roms::default();
        for (model, kind, byte) in [
            (Pc8001, Kind::NBasic, 1),
            (Pc8001, Kind::Characters, 0),
            (Pc8001, Kind::ExpansionRom, 2),
            (Pc8001Mk2, Kind::N80Basic, 3),
            (Pc8001Mk2, Kind::Characters, 0),
            (Pc8001Mk2, Kind::ExpansionRom, 2),
            (Pc8001Mk2, Kind::KanjiRom, 4),
        ] {
            let program = if kind == Kind::N80Basic { &program[..] } else { &[] };
            let mut image = image(kind, program);
            let blank = image.contents[program.len()..].iter_mut().filter(|other| **other == 0);
            blank.for_each(|other| *other = byte);
            add(&mut roms, model, kind, image);
        }

        let new = |roms: &Roms, model| Machine::new(roms, model, Instant::now()).unwrap();
        let bytes = |machine: &Machine| {
            [0x5FFF, 0x6000, 0x7FFF].map(|address| machine.pc8001.peek(address))
        };
        let pc8001 = pc8001::Model::Pc8001(Configuration::default());
        let mk2 = pc8001::Model::Pc8001Mk2(Mk2Configuration::default());
        assert_eq!([1, 2, 2], bytes(&new(&roms, pc8001)));
        let mut machine = new(&roms, mk2);
        assert_eq!([3, 2, 2], bytes(&machine));
        machine.run_turbo();
        machine.run_frame();
        assert_eq!([3, 3, 3], bytes(&machine));
        assert_eq!(4, machine.pc8001.peek(0xC000));

        remove(&mut roms, Kind::ExpansionRom);
        assert_eq!([1, 0xFF, 0xFF], bytes(&new(&roms, pc8001)));
        assert_eq!([3, 0xFF, 0xFF], bytes(&new(&roms, mk2)));
    }

    /// The PC-8001mkIISR needs its three ROM images. Port 33 selects the ROM of N80SR-BASIC and the characters with
    /// hiragana. The clock shows the time of the host.
    #[test]
    fn mk2sr() {
        use hacchi::pc8001::{Mk2SrConfiguration, CHARACTER_ROM_SIZE, N80SR_ROM_SIZE};

        // The program displays the text at F300 in the format of N-BASIC, then selects both.
        #[rustfmt::skip]
        let ports = [
            (0x51, 0x00), (0x50, 0xCE), (0x50, 0x98), (0x50, 0x67), (0x50, 0xDE), (0x50, 0x13), (0x51, 0x43),
            (0x68, 0x80), (0x64, 0x00), (0x64, 0xF3), (0x65, 0xB7), (0x65, 0x8B), (0x68, 0xC4), (0x51, 0x20),
            (0x33, 0x90),
        ];
        // LD A, value; OUT (port), A
        let instructions = ports.into_iter().flat_map(|(port, value)| [0x3E, value, 0xD3, port]);
        let program: Vec<_> = instructions.collect();
        let mut characters = image(Kind::Mk2SrCharacters, &[]);
        characters.contents[CHARACTER_ROM_SIZE..].fill(0xFF);

        let mut roms = Roms::default();
        let new =
            |roms: &Roms| Machine::new(roms, Mk2SrConfiguration::default().into(), Instant::now());
        for (kind, image) in [
            (Kind::Mk2SrN80Basic, image(Kind::Mk2SrN80Basic, &program)),
            (Kind::N80SrBasic, image(Kind::N80SrBasic, &[0x76; N80SR_ROM_SIZE])), // HALT
            (Kind::Mk2SrCharacters, characters),
        ] {
            assert!(new(&roms).is_none());
            add(&mut roms, settings::Model::Pc8001Mk2Sr, kind, image);
        }
        let mut machine = new(&roms).unwrap();
        assert_ne!(0, machine.pc8001.calendar().time().month);
        for _ in 0..10 {
            machine.run_frame();
        }
        assert_eq!(0x76, machine.pc8001.peek(0));
        assert!(machine.pc8001.monitor().picture().iter().any(|color| *color != 0));
    }

    #[test]
    fn calendar() {
        let expected =
            Time { second: 0x05, minute: 0x47, hour: 0x23, date: 0x09, day_of_week: 5, month: 10 };
        assert_eq!(expected, calendar_time(jiff::civil::date(2026, 10, 9).at(23, 47, 5, 0)));
    }

    /// The speed of the machine does not depend on the refresh rate of the host.
    #[test]
    fn speed() {
        for refresh_rate in [30, 60, 144] {
            let start = Instant::now();
            let mut machine = machine(start);
            let frames = (1..=refresh_rate / 2)
                .filter(|index| {
                    machine.run_until(start + Duration::from_secs(1) * *index / refresh_rate)
                })
                .count();

            let advance = elapsed_time(&machine) - 0.5;
            assert!((0.0..0.02).contains(&advance), "{refresh_rate} Hz: {advance} s");
            // It is made up for by the next updates, so that it does not accumulate.
            assert!((advance + machine.delay).abs() < 1e-9, "{refresh_rate} Hz: {advance} s");
            assert_eq!(frames, (refresh_rate as usize / 2).min(32), "{refresh_rate} Hz");
        }
    }

    /// The machine runs in turbo mode for as long as it should, then goes back to its normal speed without a jump.
    #[test]
    fn turbo() {
        let mut machine = machine(Instant::now());
        machine.delay = Machine::MAX_DELAY;
        let start = Instant::now();
        machine.run_turbo();
        assert!(start.elapsed() >= Machine::TURBO_SLICE);
        let time = elapsed_time(&machine);
        assert!(time > 0.0);

        machine.run_until(machine.last_update.unwrap());
        assert_eq!(time, elapsed_time(&machine));
    }

    /// The machine does not catch up with long interruptions.
    #[test]
    fn interruptions() {
        let start = Instant::now();
        let mut machine = machine(start);
        machine.run_until(start + Duration::from_secs(10));
        assert!((0.1..0.12).contains(&elapsed_time(&machine)));

        let time = elapsed_time(&machine);
        machine.pause();
        machine.run_until(start + Duration::from_secs(20));
        assert_eq!(time, elapsed_time(&machine));
    }
}

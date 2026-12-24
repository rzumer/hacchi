//! The synchronization of the machine with real time.

use crate::roms::Roms;
use crate::serial::SerialPort;
use hacchi::clock;
use hacchi::disk_unit::{Model, Pc8031, ROM_SIZE as DISK_UNIT_ROM_SIZE};
use hacchi::multimeter::Hp3438a;
use hacchi::pc8001::{
    Configuration, ExpansionUnit, Ieee488Switches, Pc8001, PlotterPort, SerialRate, CPU_FREQUENCY,
    ROM_SOCKETS, SAMPLE_RATE,
};
use hacchi::plotter::{Mode, Wx4671};
use hacchi::printer::{self, Output, Pc8023};
use hacchi::serial::Link;
use hacchi::speaker::Speaker;
use hacchi::tape::{self, Recorder};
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

/// A machine that runs at its original speed.
pub struct Machine {
    pub pc8001: Pc8001,
    /// When the machine was last updated, unless it has been paused since.
    last_update: Option<Instant>,
    /// The duration by which the machine is late. It can be negative, since the machine runs for whole frames.
    delay: f64,
    /// Whether each printer is another one than when its output was last taken, in the order of [`PrinterPort::ALL`].
    are_printers_new: [bool; 2],
    /// The speaker of the cassette recorder. It also runs while there is no recorder, so that its samples always have
    /// the same times as those of the machine.
    recorder_speaker: Speaker,
    /// Averages whether the tape is played over the duration of each sample of the recorder, as a speaker does with its
    /// input.
    tape_motion: Speaker,
}

impl Machine {
    /// The longest delay that the machine catches up with, in seconds.
    /// It slows down instead if the host is not fast enough, or was suspended.
    const MAX_DELAY: f64 = 0.1;
    /// How long the machine runs between two updates of the interface in turbo mode. This is about the duration of a
    /// frame on a 60 Hz display.
    const TURBO_SLICE: Duration = Duration::from_millis(15);

    /// Returns a machine with the given configuration that was just powered on, unless some of its ROM images are
    /// missing.
    pub fn new(roms: &Roms, configuration: Configuration, now: Instant) -> Option<Self> {
        let (program, characters) = roms.contents()?;
        // N-BASIC fills the first sockets, and the expansion ROM goes to the last one.
        let mut sockets = [None; ROM_SOCKETS];
        for (socket, rom) in sockets.iter_mut().zip(program.as_chunks().0) {
            *socket = Some(rom);
        }
        sockets[ROM_SOCKETS - 1] = roms.expansion_rom();

        let mut pc8001 = Pc8001::with_configuration(sockets, characters, configuration);
        pc8001.set_expansion_proms(roms.expansion_proms(configuration.expansion));
        Some(Self::from_pc8001(pc8001, now))
    }

    fn from_pc8001(pc8001: Pc8001, now: Instant) -> Self {
        Self {
            pc8001,
            last_update: Some(now),
            delay: 0.0,
            are_printers_new: [false; 2],
            recorder_speaker: Speaker::new(SAMPLE_RATE, 1),
            tape_motion: Speaker::new(SAMPLE_RATE, 1),
        }
    }

    /// Runs the machine up to the given time, and returns whether it has displayed a new frame. The cassette recorder
    /// that is connected to it, if any, runs along with it.
    pub fn run_until(&mut self, now: Instant, mut recorder: Option<&mut Recorder>) -> bool {
        let last_update = self.last_update.replace(now).unwrap_or(now);
        self.delay += now.saturating_duration_since(last_update).as_secs_f64();
        self.delay = self.delay.min(Self::MAX_DELAY);

        let is_late = self.delay > 0.0;
        while self.delay > 0.0 {
            self.delay -= self.run_frame(&mut recorder);
        }

        is_late
    }

    /// Returns when the next frame of the machine begins.
    pub fn next_frame(&self) -> Instant {
        let last_update = self.last_update.unwrap_or_else(Instant::now);
        last_update + Duration::from_secs_f64((-self.delay).max(0.0))
    }

    /// Runs the machine without limiting its speed, until [`Self::TURBO_SLICE`] has passed on the host. It runs for at
    /// least one frame.
    pub fn run_turbo(&mut self, mut recorder: Option<&mut Recorder>) {
        let start = Instant::now();
        loop {
            self.run_frame(&mut recorder);
            if start.elapsed() >= Self::TURBO_SLICE {
                break;
            }
        }
        // There is no delay to make up for when the machine goes back to its normal speed.
        self.last_update = Some(Instant::now());
        self.delay = 0.0;
    }

    /// Runs the machine and its cassette recorder, if any, for one frame. Returns the emulated duration of the frame, in
    /// seconds.
    fn run_frame(&mut self, recorder: &mut Option<&mut Recorder>) -> f64 {
        const CYCLE: clock::Duration = clock::period(CPU_FREQUENCY, 1);

        let start = self.pc8001.elapsed_cycles();
        match recorder {
            Some(recorder) => {
                // The recorder follows every step of the machine, as their signals depend on each other.
                let mut last = start;
                self.pc8001.run_frame_with(|pc8001| {
                    let cycles = pc8001.elapsed_cycles();
                    let (motor, output) = (pc8001.is_tape_motor_on(), pc8001.tape_output());
                    let input = recorder.advance(cycles - last, motor, output);
                    pc8001.set_tape_input(input);
                    self.recorder_speaker.drive(0, input, (cycles - last) * CYCLE);
                    let is_moving = motor && recorder.mode() == tape::Mode::Play;
                    self.tape_motion.drive(0, is_moving, (cycles - last) * CYCLE);
                    last = cycles;
                });
            }
            None => {
                self.pc8001.run_frame();
                let cycles = self.pc8001.elapsed_cycles() - start;
                self.recorder_speaker.drive(0, false, cycles * CYCLE);
                self.tape_motion.drive(0, false, cycles * CYCLE);
            }
        }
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
        self.recorder_speaker.set_sample_rate(sample_rate.into());
        self.tape_motion.set_sample_rate(sample_rate.into());
    }

    /// Removes and returns the samples of the speaker of the cassette recorder since the last call, which have the same
    /// times as those of the machine. The recorder is silent unless it plays a tape.
    pub fn take_recorder_samples(&mut self) -> Vec<f32> {
        self.recorder_speaker.take_samples()
    }

    /// Removes and returns the part of the duration of each of these samples during which the tape was played, from 0 to
    /// 1.
    pub fn take_tape_motion(&mut self) -> Vec<f32> {
        self.tape_motion.take_samples()
    }

    /// Restores a state that was saved with the same ROMs. Its printers take the place of those that are connected.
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

    /// Takes the peripherals that have a power supply of their own from the machine that this one takes the place of.
    /// They stay turned on in the meantime. The disk unit is only kept if this machine has an expansion unit.
    pub fn take_peripherals(&mut self, mut other: Self) {
        if let Some(unit) = other.pc8001.disconnect_disk_unit() {
            self.connect_disk_unit(unit);
        }
        if let Some(printer) = other.pc8001.disconnect_printer() {
            self.pc8001.connect_printer(printer);
        }
        let port = other.pc8001.plotter_port();
        if let (Some(port), Some(plotter)) = (port, other.pc8001.disconnect_plotter()) {
            self.pc8001.connect_plotter(port, plotter);
        }
        if let Some(multimeter) = other.pc8001.disconnect_multimeter() {
            self.pc8001.connect_multimeter(multimeter);
        }
        self.are_printers_new = other.are_printers_new;
    }

    /// Connects a disk unit, which only works if the machine has an expansion unit. Returns whether it did.
    fn connect_disk_unit(&mut self, unit: Pc8031) -> bool {
        self.pc8001.connect_disk_unit(unit).is_ok()
    }

    /// Connects a disk unit of the given model with the given firmware, or disconnects it if there is none. A unit
    /// with other firmware, of another model or with other drives is replaced by a new one, which takes its printer,
    /// and its disks where it has the same drives.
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
        self.connect_disk_unit(unit);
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

    /// Connects a multimeter with the given address, which only works if the machine has a PC-8011, or disconnects it if
    /// there is none. A change of address replaces it with a new one.
    pub fn set_multimeter(&mut self, address: Option<u8>) {
        if self.pc8001.multimeter().map(|multimeter| multimeter.address()) == address {
            return;
        }
        self.pc8001.disconnect_multimeter();
        if let Some(address) = address {
            self.pc8001.connect_multimeter(Hp3438a::new(address));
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

    /// Sets the rate of a serial port. This does nothing if the machine does not have it.
    pub fn set_serial_rate(&mut self, port: SerialPort, rate: SerialRate) {
        match (port, self.pc8001.expansion()) {
            (SerialPort::Machine, _) => self.pc8001.set_serial_rate(rate),
            (SerialPort::Pc8011(channel), Some(ExpansionUnit::Pc8011(unit))) => {
                unit.set_serial_rate(channel, rate);
            }
            _ => {}
        }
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

    /// Returns a machine that has gone through its power-on reset, and that is at the beginning of a frame.
    fn machine(now: Instant) -> Machine {
        let mut pc8001 = Pc8001::new([None; ROM_SOCKETS], &[0; hacchi::pc8001::CHARACTER_ROM_SIZE]);
        pc8001.run_frame();
        Machine::from_pc8001(pc8001, now)
    }

    /// Returns the duration that the machine has gone through since it was returned by `machine`, in seconds.
    fn elapsed_time(machine: &Machine) -> f64 {
        let start = self::machine(Instant::now()).pc8001.elapsed_cycles();
        (machine.pc8001.elapsed_cycles() - start) as f64 / CPU_FREQUENCY as f64
    }

    /// The expansion ROM is in the last socket, after N-BASIC.
    #[test]
    fn expansion_rom() {
        use crate::roms::{Kind, N_BASIC_SIZE};
        use hacchi::pc8001::{CHARACTER_ROM_SIZE, ROM_SIZE};

        let directory = tempfile::tempdir().unwrap();
        let mut roms = Roms::default();
        let mut open = |name: &str, contents: Vec<u8>, kind| {
            let path = directory.path().join(name);
            std::fs::write(&path, contents).unwrap();
            roms.open(&path, Some(kind)).unwrap();
        };
        open("program", vec![1; N_BASIC_SIZE], Kind::Program);
        open("font", vec![0; CHARACTER_ROM_SIZE], Kind::Characters);
        open("expansion", vec![2; ROM_SIZE], Kind::ExpansionRom);

        let bytes = |roms: &Roms| {
            let machine = Machine::new(roms, Configuration::default(), Instant::now()).unwrap();
            [0x5FFF, 0x6000, 0x7FFF].map(|address| machine.pc8001.peek(address))
        };
        assert_eq!([1, 2, 2], bytes(&roms));
        roms.close(Kind::ExpansionRom);
        assert_eq!([1, 0xFF, 0xFF], bytes(&roms));
    }

    /// The speed of the machine does not depend on the refresh rate of the host.
    #[test]
    fn speed() {
        for refresh_rate in [30, 60, 144] {
            let start = Instant::now();
            let mut machine = machine(start);
            let frames = (1..=refresh_rate / 2)
                .filter(|index| {
                    machine.run_until(start + Duration::from_secs(1) * *index / refresh_rate, None)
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
        machine.run_turbo(None);
        assert!(start.elapsed() >= Machine::TURBO_SLICE);
        let time = elapsed_time(&machine);
        assert!(time > 0.0);

        machine.run_until(machine.last_update.unwrap(), None);
        assert_eq!(time, elapsed_time(&machine));
    }

    /// The machine does not catch up with long interruptions.
    #[test]
    fn interruptions() {
        let start = Instant::now();
        let mut machine = machine(start);
        machine.run_until(start + Duration::from_secs(10), None);
        assert!((0.1..0.12).contains(&elapsed_time(&machine)));

        let time = elapsed_time(&machine);
        machine.pause();
        machine.run_until(start + Duration::from_secs(20), None);
        assert_eq!(time, elapsed_time(&machine));
    }

    /// A cassette recorder that is connected to the machine plays its tape while the machine lets its motor run. The
    /// tape is heard at the same time.
    #[test]
    fn recorder() {
        use hacchi::tape::{Mode, Tape};

        for (motor, expected_position) in [(0x08, true), (0x00, false)] {
            // LD A, motor; OUT (0x30), A; JR -2
            let mut rom = [0; hacchi::pc8001::ROM_SIZE];
            rom[..6].copy_from_slice(&[0x3E, motor, 0xD3, 0x30, 0x18, 0xFE]);
            let mut sockets = [None; ROM_SOCKETS];
            sockets[0] = Some(&rom);
            let pc8001 = Pc8001::new(sockets, &[0; hacchi::pc8001::CHARACTER_ROM_SIZE]);
            let start = Instant::now();
            let mut machine = Machine::from_pc8001(pc8001, start);
            machine.set_sample_rate(44_100);

            // A tone of 1200 Hz for ten seconds.
            let half_period = u64::from(Tape::RATE) / 2400;
            let mut recorder = Recorder::new(Tape::from_intervals(vec![half_period; 24_000]));
            recorder.set_mode(Mode::Play);
            // The power-on reset of the machine takes most of the first tenth of a second.
            machine.run_until(start + Duration::from_millis(100), Some(&mut recorder));
            machine.pc8001.speaker().take_samples();
            machine.take_recorder_samples();
            machine.take_tape_motion();
            let position = recorder.position();
            let (mut periods, mut motion) = (0, 0.0);
            for time in (120..=200).step_by(20) {
                machine.run_until(start + Duration::from_millis(time), Some(&mut recorder));
                let samples = machine.take_recorder_samples();
                assert_eq!(machine.pc8001.speaker().take_samples().len(), samples.len());
                let moved = machine.take_tape_motion();
                assert_eq!(moved.len(), samples.len());
                motion += moved.iter().sum::<f32>();
                periods +=
                    samples.windows(2).filter(|pair| pair[0] < 0.5 && pair[1] >= 0.5).count();
            }
            let distance = recorder.position() - position;
            assert!(
                (distance as f32 / Tape::RATE as f32 - motion / 44_100.0).abs() < 2.0 / 44_100.0
            );
            let expected_periods = distance / (2 * half_period);
            assert!(expected_periods.abs_diff(periods as u64) <= 5, "{periods}");
            assert_eq!(expected_position, periods > 100);
            assert_eq!(expected_position, machine.pc8001.is_tape_motor_on());

            // The samples keep the same times without a recorder, which is then silent.
            machine.run_until(start + Duration::from_millis(300), None);
            let samples = machine.take_recorder_samples();
            assert_eq!(machine.pc8001.speaker().take_samples().len(), samples.len());
            assert!(samples[1..].iter().all(|sample| *sample == 0.0));
        }
    }
}

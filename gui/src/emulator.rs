//! The emulator without its interface: the machine, the peripherals connected to it, and the files that the user opens
//! and saves.

use crate::audio::Audio;
use crate::cassette::Cassette;
use crate::disks;
use crate::drive_sounds::DriveSounds;
use crate::expansion::{ExpansionChoice, Mk2Choice};
use crate::files;
use crate::machine::{Machine, PrinterPort};
use crate::printer::Sound;
use crate::roms::{Kind, Roms};
use crate::serial::{Connection, SerialPort};
use crate::settings::{Model, Peripherals, SavedDisk, Settings, SettingsDraft};
use hacchi::disk_unit::{self, Pc8031, MAX_DRIVES};
use hacchi::pc8001::{self, Configuration, Keyboard, Mk2SrConfiguration, CHARACTER_ROM_SIZE};
use hacchi::plotter::Wx4671;
use hacchi::printer;
use hacchi::serial::Link;
use hacchi::tape::{InputCircuit, OUTPUT_TIME_CONSTANT};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The extension of the files that hold a state of the machine.
pub const STATE_EXTENSION: &str = "state";
/// The extension of the files that hold a snapshot of the RAM.
pub const SNAPSHOT_EXTENSION: &str = "n80";
/// The number of bytes that a link holds for the machine at most. The others wait in its connection, which holds back
/// the other program once it is full.
const LINK_QUEUE: usize = 64;

/// The tape in the cassette recorder, or the disk in the drive of the disk unit with the given index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Medium {
    Tape,
    Disk(usize),
}

impl fmt::Display for Medium {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Tape => f.write_str("The tape"),
            Self::Disk(drive) => write!(f, "Disk {}", drive + 1),
        }
    }
}

/// The machine with its ROMs, its peripherals, and how it runs.
pub struct Emulator {
    roms: Roms,
    /// The machine, once its ROM images are open.
    pub machine: Option<Machine>,
    /// The model that the user has chosen.
    pub model: Model,
    /// The options of the PC-8001mkII and those of the PC-8001mkIISR.
    pc8001mk2: Mk2Choice,
    pc8001mk2sr: Mk2SrConfiguration,
    /// The hardware of the PC-8001 that stays the same while it runs.
    pc8001_configuration: Configuration,
    /// The unit on the expansion bus that the user has chosen, and what each of the other ones contains if it is
    /// chosen again.
    expansion: ExpansionChoice,
    pub peripherals: Peripherals,
    pub is_paused: bool,
    /// Whether the machine is in turbo mode, which runs it as fast as the host allows.
    pub is_turbo: bool,
    /// When the machine is powered on again, while a hard reset has it powered off.
    power_on_time: Option<Instant>,
    /// The output device for the sound, if the host has one.
    pub audio: Option<Audio>,
    pub is_muted: bool,
    /// The volume of the sounds of the printers in percent, and those of the printer on each port, in the order of
    /// [`PrinterPort::ALL`], if there is an output device.
    pub printer_volume: u8,
    printer_sounds: Option<[Sound; 2]>,
    /// The volume of the sounds of the disk drives in percent, and these sounds, if there are an output device and the
    /// recordings that they are played from.
    pub drive_volume: u8,
    pub drive_sounds: Option<DriveSounds>,
    /// The volume of the sound of the tapes in percent, and its last sample, for the filter that rounds it.
    pub tape_volume: u8,
    last_tape_sample: f32,
    /// The volume of the PCG-8100 or of the PCG-8200 in percent.
    pub pcg_volume: u8,
    pub cassette: Cassette,
    /// Whether the switch on the front of the PCG-8100 is on. It keeps its position while the unit is not connected.
    pub is_pcg_switch_on: bool,
    /// The image of the disk in each drive of the disk unit.
    pub disk_images: [disks::Image; MAX_DRIVES],
    /// The disks that wait for the disk unit since launch, when a ROM image that it needs was not available.
    waiting_disks: Vec<Option<SavedDisk>>,
    /// How much light the lamp of each drive gave during the last frame, from 0 to 1.
    pub lamp_levels: [f32; MAX_DRIVES],
    /// When the disks and the tape were last checked for changes to save.
    last_autosave_check: Instant,
    /// The connection of each serial port to another program, in the order of [`SerialPort::ALL`].
    pub serial_connections: [Connection; 3],
    /// The errors that the interface shows until the user closes them.
    pub errors: Vec<String>,
}

impl Emulator {
    /// Returns an emulator with the hardware and the ROM images of the given settings. The machine starts once files
    /// are opened, even if there are none.
    pub fn new(settings: &Settings, audio: Option<Audio>) -> Self {
        let (roms, errors) = Roms::restore(&settings.rom_images);
        let pc8001_configuration = Configuration {
            ram: settings.ram,
            expansion: settings.expansion.expansion(&roms),
            pcg: settings.pcg,
        };
        let mut emulator = Self {
            roms,
            machine: None,
            model: settings.model,
            pc8001mk2: settings.pc8001mk2,
            pc8001mk2sr: settings.pc8001mk2sr,
            pc8001_configuration,
            expansion: settings.expansion,
            peripherals: settings.peripherals,
            is_paused: false,
            is_turbo: false,
            power_on_time: None,
            audio,
            is_muted: settings.is_muted,
            printer_volume: settings.printer_volume,
            printer_sounds: None,
            drive_volume: settings.drive_volume,
            drive_sounds: None,
            tape_volume: settings.tape_volume,
            last_tape_sample: 0.0,
            pcg_volume: settings.pcg_volume,
            cassette: Cassette::default(),
            is_pcg_switch_on: settings.is_pcg_switch_on,
            disk_images: Default::default(),
            waiting_disks: Vec::new(),
            lamp_levels: [0.0; MAX_DRIVES],
            last_autosave_check: Instant::now(),
            serial_connections: settings.serial_connections.clone().map(Connection::new),
            errors,
        };
        emulator.prepare_sounds();
        emulator
    }

    /// Prepares the sounds of the printers and of the disk drives for the sample rate of the output device, if there is
    /// one.
    fn prepare_sounds(&mut self) {
        let Some(sample_rate) = self.audio.as_ref().map(Audio::sample_rate) else { return };
        self.printer_sounds = Some([(); 2].map(|()| Sound::new(sample_rate)));
        self.drive_sounds = DriveSounds::folder().and_then(|folder| {
            let sounds = DriveSounds::open(&folder, sample_rate);
            sounds.map_err(|error| self.errors.push(error)).ok()
        });
    }

    /// Returns the settings to save, where those of the interface have their default values.
    pub fn settings(&mut self) -> Settings {
        Settings {
            rom_images: self.roms.paths(),
            is_muted: self.is_muted,
            printer_volume: self.printer_volume,
            drive_volume: self.drive_volume,
            tape_volume: self.tape_volume,
            pcg_volume: self.pcg_volume,
            peripherals: self.peripherals,
            pcg: self.pc8001_configuration.pcg,
            is_pcg_switch_on: self.is_pcg_switch_on,
            model: self.model,
            pc8001mk2: self.pc8001mk2,
            pc8001mk2sr: self.pc8001mk2sr,
            ram: self.pc8001_configuration.ram,
            expansion: self.expansion,
            disks: self.saved_disks(),
            serial_connections: self
                .serial_connections
                .each_ref()
                .map(|connection| connection.settings.clone()),
            ..Settings::default()
        }
    }

    /// Returns the current settings, for the user to change.
    pub fn settings_draft(&self) -> SettingsDraft {
        let path = |kind| self.roms.path(kind).map(|path| path.display().to_string());
        SettingsDraft {
            rom_paths: Kind::ALL.map(|kind| path(kind).unwrap_or_default()),
            model: self.model,
            pc8001mk2: self.pc8001mk2,
            pc8001mk2sr: self.pc8001mk2sr,
            ram: self.pc8001_configuration.ram,
            expansion: self.expansion,
            pcg: self.pc8001_configuration.pcg,
            peripherals: self.peripherals,
        }
    }

    /// Returns the configuration of the model that the user has chosen.
    pub fn configuration(&self) -> pc8001::Model {
        match self.model {
            Model::Pc8001 => self.pc8001_configuration.into(),
            Model::Pc8001Mk2 => self.pc8001mk2.configuration().into(),
            Model::Pc8001Mk2Sr => self.pc8001mk2sr.into(),
        }
    }

    /// Returns the number of drives that the disk unit has once the given settings are applied. It is 0 if the unit is
    /// not connected, or if the machine cannot start.
    pub fn drive_count(&self, draft: &SettingsDraft) -> usize {
        let has_rom = |kind: Kind| {
            let path = draft.rom_paths[kind as usize].trim();
            // An open image stays open if the new one is not valid.
            let is_open = !self.roms.image(kind).is_empty();
            let can_open = || Roms::default().open(path.as_ref(), Some(kind)).is_ok();
            !path.is_empty() && (is_open || can_open())
        };
        let required = Kind::REQUIRED.into_iter().filter(|kind| kind.is_for(draft.model));
        let has_roms = required.chain([Kind::DiskUnit]).all(has_rom);
        let peripherals = &draft.peripherals;
        if has_roms && peripherals.has_disk_unit && draft.missing_for_disk_unit().is_none() {
            peripherals.disk_unit_model.drives(peripherals.has_disk_unit_expansion)
        } else {
            0
        }
    }

    /// Applies the settings that the user has accepted. The machine starts again if its model or the configuration of
    /// this model, a ROM image or the disk unit has changed. The other peripherals and the ports can change while it
    /// runs. Returns whether all settings could be applied.
    pub fn apply_settings(&mut self, draft: &SettingsDraft) -> bool {
        let mut has_failed = false;
        let mut is_changed = false;
        for (kind, path) in Kind::ALL.into_iter().zip(&draft.rom_paths) {
            let path = Path::new(path.trim());
            let is_open = !self.roms.image(kind).is_empty();
            // An image that was not available at launch is tried again if the machine can use it.
            let can_skip = is_open || !kind.is_for(draft.model);
            if can_skip && self.roms.path(kind) == Some(path) {
                continue;
            }
            // An empty field removes the image.
            if path.as_os_str().is_empty() {
                is_changed |= is_open;
                self.roms.close(kind);
                continue;
            }
            match self.roms.open(path, Some(kind)) {
                Ok(_) => is_changed = true,
                Err(error) => {
                    has_failed = true;
                    self.errors.push(error);
                }
            }
        }
        let configuration = self.configuration();
        self.model = draft.model;
        self.pc8001mk2 = draft.pc8001mk2;
        self.pc8001mk2sr = draft.pc8001mk2sr;
        self.pc8001_configuration = Configuration {
            ram: draft.ram,
            expansion: draft.expansion.expansion(&self.roms),
            pcg: draft.pcg,
        };
        is_changed |= configuration != self.configuration();
        self.expansion = draft.expansion;
        // N-BASIC and DISK BASIC only set up the disk unit when they start, so the machine must restart if it changes.
        let (old, new) = (self.peripherals, draft.peripherals);
        is_changed |= new.has_disk_unit != old.has_disk_unit
            || new.has_disk_unit
                && (new.disk_unit_model != old.disk_unit_model
                    || new.has_disk_unit_expansion != old.has_disk_unit_expansion);
        self.peripherals = new;
        if is_changed {
            self.power_on();
        } else {
            self.connect_peripherals();
        }
        !has_failed
    }

    /// Opens files according to their type. The image of a BASIC selects the model that it belongs to. ROM images
    /// start the machine again if its model uses one of them, or if it has not started yet.
    ///
    /// Tape images go to the cassette recorder, and disk images to the drives of the disk unit, from the first one. A
    /// state or a snapshot is loaded once the machine has started. Returns whether a tape and a disk were inserted.
    pub fn open_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> (bool, bool) {
        let (mut has_tape, mut has_disk) = (false, false);
        let mut is_changed = false;
        let mut state = None;
        let mut disks = Vec::new();
        for path in paths {
            if Cassette::is_image(&path) {
                has_tape |= self.open_tape(&path);
                continue;
            }
            if disks::is_image(&path) {
                disks.push(path);
                continue;
            }
            if files::has_extension(&path, STATE_EXTENSION)
                || files::has_extension(&path, SNAPSHOT_EXTENSION)
            {
                state = Some(path);
                continue;
            }
            match self.roms.open(&path, None) {
                Ok(kind) => {
                    match kind {
                        Kind::NBasic => self.model = Model::Pc8001,
                        Kind::N80Basic => self.model = Model::Pc8001Mk2,
                        Kind::N80SrBasic | Kind::Mk2SrN80Basic => self.model = Model::Pc8001Mk2Sr,
                        _ => {}
                    }
                    is_changed |= kind.is_for(self.model);
                }
                Err(error) => self.errors.push(error),
            }
        }

        if is_changed || self.machine.is_none() {
            self.power_on();
        }
        for (drive, path) in disks.iter().enumerate() {
            has_disk |= self.open_disk(drive, path);
        }
        if let Some(state) = state {
            if files::has_extension(&state, SNAPSHOT_EXTENSION) {
                self.load_snapshot(&state);
            } else {
                self.load_state(&state);
            }
        }
        (has_tape, has_disk)
    }

    /// Puts the tape of an image in the cassette recorder, which is connected if it was not. Returns whether it could.
    pub fn open_tape(&mut self, path: &Path) -> bool {
        if let Err(error) = self.cassette.open(path) {
            self.errors.push(error);
            return false;
        }
        self.peripherals.has_cassette = true;
        true
    }

    /// Replaces the tape with a blank one.
    pub fn eject_tape(&mut self) {
        self.cassette.eject();
    }

    /// Returns the disk unit, if one is connected.
    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit())
    }

    /// Inserts the disk of an image in a drive of the disk unit. Returns whether it could.
    pub fn open_disk(&mut self, drive: usize, path: &Path) -> bool {
        if !self.is_image_free(drive, path) {
            return false;
        }
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        let Some(unit) = unit else {
            self.errors.push("A disk can only be inserted once the disk unit is connected.".into());
            return false;
        };
        let Some(drive_state) = unit.drive(drive) else {
            self.errors.push(format!("The disk unit has no drive {}.", drive + 1));
            return false;
        };
        if let Err(error) = self.disk_images[drive].open(path, drive_state) {
            self.errors.push(files::unusable(path, error));
            return false;
        }
        true
    }

    /// Returns whether no other drive than the given one has an image, and tells the user otherwise. Each drive would
    /// save its own changes over those of the other one.
    fn is_image_free(&mut self, drive: usize, path: &Path) -> bool {
        let other = self.disk_images.iter().position(|image| image.is_at(path));
        let Some(other) = other.filter(|other| *other != drive) else { return true };
        self.errors.push(format!("{} is in drive {}.", path.display(), other + 1));
        false
    }

    /// Saves the disk in a drive of the disk unit as an image.
    pub fn save_disk(&mut self, drive: usize, path: &Path) {
        if !self.is_image_free(drive, path) {
            return;
        }
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        let Some(unit) = unit else { return };
        let Some(drive_state) = unit.drive(drive) else { return };
        self.errors.extend(self.disk_images[drive].save(path, drive_state).err());
    }

    /// Ejects the disk in a drive of the disk unit.
    pub fn eject_disk(&mut self, drive: usize) {
        if let Some(drive_state) = self.disk_unit().and_then(|unit| unit.drive(drive)) {
            drive_state.eject();
        }
        self.disk_images[drive] = Default::default();
    }

    /// Restores the disks that were in the drives of the disk unit when the program exited, except in the drives that
    /// already have one from the files that were given at launch. A drive stays empty if its image cannot be read
    /// anymore, and the user is told. If the disk unit is missing along with a ROM image, the disks wait for it.
    pub fn restore_disks(&mut self, saved: Vec<Option<SavedDisk>>) {
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        let Some(unit) = unit else {
            self.waiting_disks = if self.peripherals.has_disk_unit { saved } else { Vec::new() };
            return;
        };
        for (index, saved) in saved.into_iter().enumerate() {
            let (Some(saved), Some(drive)) = (saved, unit.drive(index)) else { continue };
            // An image that was given at launch can be in another drive than before.
            let is_open = self.disk_images.iter().any(|image| image.is_at(&saved.path));
            if is_open || drive.disk().is_some() {
                continue;
            }
            match self.disk_images[index].open(&saved.path, drive) {
                Ok(()) => drive.set_write_protected(saved.is_write_protected),
                Err(error) => self.errors.push(format!(
                    "Disk {} could not be loaded from {}: {error}.",
                    index + 1,
                    saved.path.display()
                )),
            }
        }
    }

    /// Returns the disk in each drive of the disk unit, if it came from an image, to be restored at launch.
    fn saved_disks(&mut self) -> Vec<Option<SavedDisk>> {
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        let Some(unit) = unit else { return self.waiting_disks.clone() };
        (0..unit.drive_count())
            .map(|drive| {
                let path = self.disk_images[drive].path()?.into();
                let is_write_protected = unit.drive(drive)?.is_write_protected();
                Some(SavedDisk { path, is_write_protected })
            })
            .collect()
    }

    /// Saves the changes to the disks and the tape to their images once writing has paused, or at once if `is_urgent`.
    /// Nothing else saves them, so this has to be called before any of them is removed.
    pub fn save_changes(&mut self, is_urgent: bool) {
        self.last_autosave_check = Instant::now();
        self.errors.extend(self.cassette.save_changes(is_urgent).err());
        if let Some(unit) = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit()) {
            for (index, image) in self.disk_images.iter_mut().enumerate() {
                let Some(drive) = unit.drive(index) else { break };
                self.errors.extend(image.save_changes(drive, is_urgent).err());
            }
        }
    }

    /// Returns the tape and the disks that have changes that are not saved.
    pub fn unsaved_media(&mut self) -> Vec<Medium> {
        let mut media = Vec::new();
        if self.cassette.has_changes() {
            media.push(Medium::Tape);
        }
        if let Some(unit) = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit()) {
            for (index, image) in self.disk_images.iter().enumerate() {
                if unit.drive(index).is_some_and(|drive| image.has_changes(drive)) {
                    media.push(Medium::Disk(index));
                }
            }
        }
        media
    }

    /// Saves the changes to the disks and the tape if writing has paused since the last check. The interface calls this
    /// regularly.
    pub fn autosave(&mut self) {
        /// How long writing to a disk or a tape has to pause for its changes to be saved.
        const PAUSE: Duration = Duration::from_secs(1);
        // The machine writes nothing while it is paused, so there is no need to wait.
        if self.is_paused || self.last_autosave_check.elapsed() >= PAUSE {
            self.save_changes(false);
        }
    }

    /// Restores the state of the machine from a file. The printers and the plotter that the state has are connected,
    /// and the serial ports have its rates. A disk unit must be connected already if the state has one, as its firmware
    /// is not in the state.
    pub fn load_state(&mut self, path: &Path) {
        let Some(machine) = &mut self.machine else {
            self.errors.push("A state can only be loaded once the ROM images are open.".into());
            return;
        };
        if let Err(error) = files::read(path, |state| machine.load_state(state)) {
            self.errors.push(error);
            return;
        }

        let peripherals = &mut self.peripherals;
        let configuration = machine.printer_configuration(PrinterPort::Machine);
        peripherals.has_printer = configuration.is_some();
        peripherals.printer = configuration.unwrap_or(peripherals.printer);
        peripherals.plotter = machine.pc8001.plotter_port();
        if let Some(plotter) = machine.pc8001.plotter() {
            peripherals.plotter_mode = plotter.mode();
        }
        let switches = machine.ieee488_switches();
        peripherals.ieee488_switches = switches.unwrap_or(peripherals.ieee488_switches);
        self.is_pcg_switch_on =
            machine.pc8001.pcg().map_or(self.is_pcg_switch_on, |pcg| pcg.is_switch_on());
        peripherals.has_disk_unit = machine.pc8001.disk_unit().is_some();
        if let Some(unit) = machine.pc8001.disk_unit() {
            peripherals.disk_unit_model = unit.model();
            peripherals.has_disk_unit_expansion = unit.has_expansion();
        }
        let configuration = machine.printer_configuration(PrinterPort::DiskUnit);
        peripherals.has_disk_unit_printer = configuration.is_some();
        peripherals.disk_unit_printer = configuration.unwrap_or(peripherals.disk_unit_printer);
        for port in SerialPort::ALL {
            let rate = &mut peripherals.serial_rates[port.index()];
            *rate = machine.serial_rate(port).unwrap_or(*rate);
        }
        // The disks of the state come without the names of their images.
        self.disk_images = Default::default();
        self.waiting_disks.clear();
        // The state has the sample rate of the host that saved it.
        self.set_sample_rate();
        self.is_paused = false;
    }

    /// Starts the machine again with a snapshot of its RAM from a file. The peripherals stay connected.
    fn load_snapshot(&mut self, path: &Path) {
        let Some(mut machine) = Machine::new(&self.roms, self.configuration(), Instant::now())
        else {
            self.errors.push("A snapshot can only be loaded once the ROM images are open.".into());
            return;
        };
        match files::read(path, |snapshot| machine.load_snapshot(snapshot)) {
            Ok(()) => self.replace_machine(Some(machine)),
            Err(error) => self.errors.push(error),
        }
    }

    /// Powers the machine off for a short while, as when its switch is flipped off and on.
    pub fn power_off(&mut self) {
        /// How long the machine stays off.
        const DURATION: Duration = Duration::from_millis(300);

        self.power_on_time = Some(Instant::now() + DURATION);
        self.is_paused = false;
    }

    /// Returns whether the machine is powered on, which it is except during a hard reset.
    pub fn is_powered(&self) -> bool {
        self.power_on_time.is_none()
    }

    /// Starts the machine from its initial state.
    fn power_on(&mut self) {
        let machine = Machine::new(&self.roms, self.configuration(), Instant::now());
        self.replace_machine(machine);
    }

    /// Replaces the machine. The disk unit, the printers and the plotter have separate power supplies, so they stay
    /// turned on, with their disks and their paper. The disk unit is lost if its ROM, a ROM of the new machine or the
    /// port for it is missing.
    fn replace_machine(&mut self, machine: Option<Machine>) {
        let old = std::mem::replace(&mut self.machine, machine);
        if let (Some(machine), Some(old)) = (&mut self.machine, old) {
            machine.take_peripherals(old);
        }
        self.set_sample_rate();
        self.connect_peripherals();
    }

    /// Makes the machine produce sound at the sample rate of the output device, if there is one.
    fn set_sample_rate(&mut self) {
        if let (Some(machine), Some(audio)) = (&mut self.machine, &self.audio) {
            machine.set_sample_rate(audio.sample_rate());
        }
    }

    /// Connects the peripherals that the user has chosen to the machine, disconnects the others, and configures the
    /// ports.
    fn connect_peripherals(&mut self) {
        let peripherals = self.peripherals;
        let is_pc8001 = self.model == Model::Pc8001;
        let circuit = if is_pc8001 { InputCircuit::PC8001 } else { InputCircuit::PC8001_MK2 };
        self.errors.extend(self.cassette.set_circuit(circuit).err());
        // All expansion units have a port for a disk unit, as do the PC-8001mkII and the PC-8001mkIISR.
        let has_disk_port = !is_pc8001 || self.pc8001_configuration.expansion.is_some();
        let has_disk_unit = peripherals.has_disk_unit && has_disk_port;
        let firmware = self.roms.image(Kind::DiskUnit).try_into().ok();
        let firmware = firmware.filter(|_| has_disk_unit);
        let Some(machine) = &mut self.machine else {
            self.disk_images = Default::default();
            return;
        };
        // The plotter changes ports first, as the printer would take its place on the printer port.
        machine.set_plotter(peripherals.plotter, peripherals.plotter_mode);
        machine.set_printer(peripherals.has_printer.then_some(peripherals.printer));
        machine.set_ieee488_switches(peripherals.ieee488_switches);
        machine.set_disk_unit(
            firmware,
            peripherals.disk_unit_model,
            peripherals.has_disk_unit_expansion,
        );
        // The PC-80S31 has no printer port.
        let has_disk_unit_printer = peripherals.has_disk_unit_printer
            && peripherals.disk_unit_model != disk_unit::Model::Pc80S31;
        machine
            .set_disk_unit_printer(has_disk_unit_printer.then_some(peripherals.disk_unit_printer));
        let drives = machine.pc8001.disk_unit().map_or(0, |unit| unit.drive_count());
        self.disk_images[drives..].fill_with(Default::default);
        for port in SerialPort::ALL {
            machine.set_serial_rate(port, peripherals.serial_rates[port.index()]);
        }
        self.is_paused = false;
        let disks = std::mem::take(&mut self.waiting_disks);
        self.restore_disks(disks);
    }

    /// Returns whether a printer is connected to a port.
    pub fn has_printer(&mut self, port: PrinterPort) -> bool {
        match port {
            PrinterPort::Machine => self.peripherals.has_printer,
            PrinterPort::DiskUnit => {
                self.machine.as_mut().is_some_and(|machine| machine.printer(port).is_some())
            }
        }
    }

    /// Returns the configuration of the printer on a port, or the one that it has once it is connected.
    pub fn printer_configuration(&self, port: PrinterPort) -> printer::Configuration {
        match port {
            PrinterPort::Machine => self.peripherals.printer,
            PrinterPort::DiskUnit => self.peripherals.disk_unit_printer,
        }
    }

    /// Returns the plotter, if it is connected.
    pub fn plotter(&mut self) -> Option<&mut Wx4671> {
        self.machine.as_mut().and_then(|machine| machine.pc8001.plotter())
    }

    /// Returns the contents of the character generator, if the machine has its ROM images.
    pub fn characters(&self) -> Option<&[u8; CHARACTER_ROM_SIZE]> {
        self.roms.contents(self.configuration()).map(|(_, characters)| characters)
    }

    /// Runs the machine and its peripherals up to the present, with the given state of the keys. Returns whether it has
    /// displayed a new frame, or `None` if there is no machine or if it is paused. What the printers have made has to
    /// be taken before the next call, as its sound would be played again.
    pub fn run(&mut self, keyboard: Keyboard) -> Option<bool> {
        if let Some(time) = self.power_on_time {
            let now = Instant::now();
            if now < time {
                // Time goes by without the machine while it is off.
                self.machine.iter_mut().for_each(Machine::pause);
                return Some(false);
            }
            self.power_on_time = None;
            self.power_on();
        }
        if self.audio.as_mut().is_some_and(Audio::reopen) {
            self.prepare_sounds();
            self.set_sample_rate();
        }

        let machine = self.machine.as_mut()?;
        *machine.pc8001.keyboard() = keyboard;
        if let Some(pcg) = machine.pc8001.pcg() {
            pcg.set_switch(self.is_pcg_switch_on);
        }
        if self.is_paused {
            machine.pause();
            return None;
        }
        // The recorder is only connected while the machine runs, so that the user can reach it otherwise.
        if self.peripherals.has_cassette {
            machine.pc8001.connect_recorder(std::mem::take(&mut self.cassette.recorder));
        }
        let is_updated = if self.is_turbo {
            machine.run_turbo();
            true
        } else {
            machine.run_until(Instant::now())
        };
        if let Some(recorder) = machine.pc8001.disconnect_recorder() {
            self.cassette.recorder = recorder;
        }
        if is_updated {
            self.lamp_levels =
                machine.pc8001.disk_unit().map(Pc8031::take_lamp_levels).unwrap_or_default();
        }
        self.play_sound();
        self.update_serial_ports();
        Some(is_updated)
    }

    /// Plays the sound that the machine and its peripherals have made since the last call. The speed of the machine
    /// then follows the clock of the output device.
    fn play_sound(&mut self) {
        let Some(machine) = &mut self.machine else { return };
        // The speakers keep what they have played, and the disk unit its step pulses. All of them have to be taken,
        // whether they are heard or not.
        let mut samples = machine.pc8001.speaker().take_samples();
        if self.model == Model::Pc8001Mk2Sr {
            samples.iter_mut().for_each(|sample| *sample *= Audio::MK2SR_LEVEL);
        }
        let pcg_samples =
            machine.pc8001.pcg().map(|pcg| pcg.speaker().take_samples()).unwrap_or_default();
        let tape_samples = machine.pc8001.recorder_speaker().take_samples();
        let pulses = machine.pc8001.disk_unit().map(Pc8031::take_step_pulses).unwrap_or_default();

        let level = |percent: u8| f32::from(percent) / 100.0;
        if let (Some(sounds), Some(unit)) = (&mut self.drive_sounds, machine.pc8001.disk_unit()) {
            if self.is_muted || self.drive_volume == 0 {
                sounds.skip(unit);
            } else {
                sounds.add(unit, &pulses, level(self.drive_volume), &mut samples);
            }
        }
        machine.speed = 1.0;
        let Some(audio) = self.audio.as_mut().filter(|_| !self.is_muted) else { return };
        for (sample, pcg_sample) in samples.iter_mut().zip(pcg_samples) {
            *sample += level(self.pcg_volume) * pcg_sample;
        }
        if self.printer_volume > 0 {
            for (port, sound) in
                PrinterPort::ALL.into_iter().zip(self.printer_sounds.iter_mut().flatten())
            {
                if let Some(printer) = machine.printer(port) {
                    sound.add(printer, level(self.printer_volume), &mut samples);
                }
            }
        }
        if self.tape_volume > 0 {
            // An ordinary recorder is silent while its earphone output is connected to the machine, but the data
            // recorders of NEC play the tape at the same time (PC-8001mkII User's Manual, p. 2-5). Its signal is
            // rounded by the output circuit of the machine when it is recorded.
            let period = 1.0 / f64::from(audio.sample_rate());
            let share = 1.0 - (-period / OUTPUT_TIME_CONSTANT).exp() as f32;
            for (sample, tape_sample) in samples.iter_mut().zip(tape_samples) {
                self.last_tape_sample += share * (tape_sample - self.last_tape_sample);
                *sample += level(self.tape_volume) * self.last_tape_sample;
            }
        }
        machine.speed = audio.play(&samples, self.is_turbo);
    }

    /// Returns when the machine has to run again, or `None` if there is none or if it is paused.
    pub fn next_run(&self) -> Option<Instant> {
        if self.power_on_time.is_some() {
            return self.power_on_time;
        }
        let machine = self.machine.as_ref().filter(|_| !self.is_paused)?;
        Some(if self.is_turbo { Instant::now() } else { machine.next_frame() })
    }

    /// Makes the connection of a serial port to another program, or closes it if it is open.
    pub fn toggle_serial_connection(&mut self, port: SerialPort) {
        let connection = &mut self.serial_connections[port.index()];
        if connection.is_open() {
            connection.close();
            self.machine.iter_mut().for_each(|machine| machine.set_serial_link(port, false));
        } else {
            self.errors.extend(connection.open().err());
        }
    }

    /// Connects a link to each serial port while it has a connection, and passes the bytes of each one to the other. A
    /// link stays for as long as the machine has yet to receive the last bytes of a connection that is over. The
    /// connections of the ports that the machine does not have are closed.
    fn update_serial_ports(&mut self) {
        let Some(machine) = &mut self.machine else { return };
        for port in SerialPort::ALL {
            let connection = &mut self.serial_connections[port.index()];
            if !machine.has_serial_port(port) {
                connection.close();
                continue;
            }
            let link = machine.serial_link(port);
            let room =
                LINK_QUEUE.saturating_sub(link.as_ref().map_or(0, |link| link.pending_len()));
            let sent = link.map(Link::take_received).unwrap_or_default();
            let received = connection.update(&sent, room).unwrap_or_else(|error| {
                self.errors.push(error);
                Vec::new()
            });
            let has_pending = machine.serial_link(port).is_some_and(|link| link.pending_len() > 0);
            machine.set_serial_link(port, connection.is_connected() || has_pending);
            if let Some(link) = machine.serial_link(port) {
                link.send(&received);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expansion::{ExpansionUnit, RamCardChoice};
    use crate::machine::PrinterSwitch;
    use crate::roms::{N80_BASIC_SIZE, N_BASIC_SIZE};
    use hacchi::disk::{d88, Density, Disk, Drive, Id, Sector, Track};
    use hacchi::disk_unit::ROM_SIZE as DISK_UNIT_ROM_SIZE;
    use hacchi::pc8001::{
        Basic, Ieee488Switches, Mk2Card, Mk2Configuration, Mk2SrBasic, PlotterPort, Ram, RamCard,
        SerialRate, N80SR_ROM_SIZE,
    };
    use hacchi::pcg::{Model::Pcg8100, Model::Pcg8200, Voices};
    use hacchi::plotter::Mode;
    use hacchi::printer::Country;
    use tempfile::{tempdir, TempDir};

    /// Writes a file, and returns its location.
    fn file(directory: &TempDir, name: &str, contents: &[u8]) -> PathBuf {
        let path = directory.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    /// Returns an emulator whose machine has blank ROMs, which are written in the given directory.
    fn emulator(directory: &TempDir) -> Emulator {
        let mut emulator = Emulator::new(&Settings::default(), None);
        assert!(emulator.machine.is_none());
        emulator.open_files([
            file(directory, "n-basic.rom", &[0; N_BASIC_SIZE]),
            file(directory, "font.rom", &[0; CHARACTER_ROM_SIZE]),
        ]);
        assert!(emulator.machine.is_some() && emulator.errors.is_empty());
        emulator
    }

    /// Returns an emulator that also has a PC-8033 and a disk unit.
    fn emulator_with_disk_unit(directory: &TempDir) -> Emulator {
        let firmware = file(directory, "disk-unit.rom", &[0; DISK_UNIT_ROM_SIZE]);
        let mut emulator = emulator(directory);
        let mut draft = emulator.settings_draft();
        draft.rom_paths[Kind::DiskUnit as usize] = firmware.display().to_string();
        draft.expansion.unit = ExpansionUnit::Pc8033;
        draft.peripherals.has_disk_unit = true;
        assert!(emulator.apply_settings(&draft));
        emulator
    }

    fn drive(emulator: &mut Emulator, index: usize) -> &mut Drive {
        emulator.disk_unit().unwrap().drive(index).unwrap()
    }

    /// Returns a track that has a sector full of the same byte.
    fn track(value: u8) -> Track {
        let sector = Sector {
            id: Id { c: 0, h: 0, r: 1, n: 1 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![value; 256], false)),
        };
        Track::new(Density::Mfm, &[sector])
    }

    /// Writes the whole first track of the disk in drive 1 again.
    fn write(emulator: &mut Emulator, track: &Track) {
        let drive = drive(emulator, 0);
        drive.set_motor(true);
        for _ in 0..drive.revolution() {
            let position = drive.position(0).unwrap();
            if position.is_multiple_of(Density::Mfm.byte_cells()) {
                drive.write(0, Density::Mfm, track.read(Density::Mfm, position));
            }
            drive.tick();
        }
    }

    /// Each file that cannot be used has its own error, as has a disk without a drive.
    #[test]
    fn errors() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        let disk = d88::write(&Disk::unformatted(84));
        let disks = ["1.d88", "2.d88", "3.d88"].map(|name| file(&directory, name, &disk));
        assert_eq!((false, false), emulator.open_files([disks[0].clone()]));
        let expected = "A disk can only be inserted once the disk unit is connected.";
        assert_eq!([expected], *emulator.errors);

        let mut emulator = emulator_with_disk_unit(&directory);
        assert_eq!((false, true), emulator.open_files(disks));
        assert_eq!(["The disk unit has no drive 3."], *emulator.errors);

        emulator.errors.clear();
        let files = ["tape.wav", "program.rom", "first.d88", "second.d88"];
        emulator.open_files(files.map(|name| file(&directory, name, b"RIFF")));
        assert_eq!(files.len(), emulator.errors.len());
        for (name, error) in files.iter().zip(&emulator.errors) {
            assert!(error.contains(name), "{error}");
        }
    }

    /// The settings that are saved give the same hardware and the same files when they are restored.
    #[test]
    fn settings() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let mut draft = emulator.settings_draft();
        draft.ram = Ram::Kb32;
        draft.expansion.unit = ExpansionUnit::Pc8013;
        draft.expansion.pc8013 = RamCardChoice { pc8012_02: 2, pc8801_02: 1 };
        draft.expansion.pc8011.memory_packs = 2;
        draft.pcg = Some(Voices::Three);
        draft.peripherals = Peripherals {
            has_printer: true,
            printer: printer::Model::Pc8023A_C.into(),
            plotter: Some(PlotterPort::Pc8011),
            plotter_mode: Mode::Printer,
            ieee488_switches: Ieee488Switches { address: 12, is_slave: true },
            has_cassette: true,
            has_disk_unit: true,
            disk_unit_model: disk_unit::Model::Pc8031_1V,
            has_disk_unit_expansion: true,
            has_disk_unit_printer: true,
            disk_unit_printer: printer::Configuration {
                country: Country::Germany,
                ..Default::default()
            },
            serial_rates: [SerialRate::Baud1200, SerialRate::Baud300, SerialRate::Baud4800],
        };
        assert!(emulator.apply_settings(&draft));
        emulator.drive_volume = 50;
        emulator.tape_volume = 25;
        emulator.pcg_volume = 100;
        emulator.is_pcg_switch_on = true;

        let settings = emulator.settings();
        let mut other = Emulator::new(&settings, None);
        other.open_files([]);
        assert!(other.machine.is_some() && other.errors.is_empty());
        assert_eq!(draft, other.settings_draft());
        assert_eq!((50, 25, 100), (other.drive_volume, other.tape_volume, other.pcg_volume));
        assert!(other.is_pcg_switch_on);
    }

    /// The image of a BASIC selects its machine. The PC-8001mkII has a port for a disk unit and more serial rates,
    /// while each has the PCG that was made for it. The settings that are saved give the same machine, even if the
    /// images of both are open.
    #[test]
    fn models() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let mut draft = emulator.settings_draft();
        draft.pcg = Some(Voices::One);
        draft.expansion.unit = ExpansionUnit::None;
        assert!(emulator.apply_settings(&draft));
        assert!(emulator.disk_unit().is_none());
        assert_eq!(Some(Pcg8100(Voices::One)), emulator.configuration().pcg());

        let mut n80_basic = [0; N80_BASIC_SIZE];
        n80_basic[0x184E..0x1851].copy_from_slice(b"1.3");
        emulator.open_files([file(&directory, "n80-basic.rom", &n80_basic)]);
        let model = |emulator: &Emulator| emulator.machine.as_ref().unwrap().pc8001.model();
        let mk2 = Mk2Configuration::default();
        assert_eq!(pc8001::Model::Pc8001Mk2(mk2), model(&emulator));
        assert!(emulator.disk_unit().is_some() && emulator.configuration().pcg().is_none());

        let mut draft = emulator.settings_draft();
        let ram_cards = RamCardChoice { pc8012_02: 0, pc8801_02: 1 };
        draft.pc8001mk2 =
            Mk2Choice { basic: Basic::N, has_memory_wait: true, ram_cards, has_pcg: true };
        draft.peripherals.serial_rates[SerialPort::Machine.index()] = SerialRate::Baud9600;
        assert!(emulator.apply_settings(&draft));
        let settings = emulator.settings();
        let mut other = Emulator::new(&settings, None);
        other.open_files([]);
        assert!(other.errors.is_empty());
        assert_eq!(draft, other.settings_draft());
        let cards = [Mk2Card::Pcg8200, Mk2Card::Ram(RamCard::Pc8801_02 { number: 0 })].map(Some);
        let mk2 = Mk2Configuration { basic: Basic::N, has_memory_wait: true, cards };
        assert_eq!(pc8001::Model::Pc8001Mk2(mk2), model(&other));
        assert_eq!(Some(Pcg8200), other.configuration().pcg());
        let serial_rate = |emulator: &mut Emulator| {
            emulator.machine.as_mut().unwrap().serial_rate(SerialPort::Machine)
        };
        assert_eq!(Some(SerialRate::Baud9600), serial_rate(&mut other));

        other.open_files([directory.path().join("n-basic.rom")]);
        assert!(matches!(model(&other), pc8001::Model::Pc8001(_)));
        assert_eq!(Some(Pcg8100(Voices::One)), other.configuration().pcg());
        assert_eq!(Some(SerialRate::Baud300), serial_rate(&mut other));
    }

    /// The PC-8001mkIISR is selected by the image of either of its BASICs, and starts once it has all three images. It
    /// has the port for a disk unit and the serial rates of the PC-8001mkII. Its options are restored with the
    /// settings, and its state from a file.
    #[test]
    fn mk2sr() {
        let directory = tempdir().unwrap();
        let mut n80_basic = [0; N80_BASIC_SIZE];
        n80_basic[0x184E..0x1851].copy_from_slice(b"1.6");
        let images = [
            file(&directory, "n80-basic.rom", &n80_basic),
            file(&directory, "n80sr-basic.rom", &[0; N80SR_ROM_SIZE]),
            file(&directory, "font-sr.rom", &[0; 2 * CHARACTER_ROM_SIZE]),
        ];
        for image in &images[..2] {
            let mut emulator = emulator_with_disk_unit(&directory);
            emulator.open_files([image.clone()]);
            assert_eq!(Model::Pc8001Mk2Sr, emulator.model);
            assert!(emulator.machine.is_none());
        }

        let mut emulator = emulator_with_disk_unit(&directory);
        emulator.open_files(images);
        assert!(emulator.errors.is_empty());
        let mut draft = emulator.settings_draft();
        draft.expansion.unit = ExpansionUnit::None;
        draft.pc8001mk2sr = Mk2SrConfiguration {
            basic: Mk2SrBasic::N80,
            has_memory_wait: true,
            has_standard_speed: true,
            ram_card: Some(RamCard::Pc8801_02 { number: 0 }),
        };
        draft.peripherals.serial_rates[SerialPort::Machine.index()] = SerialRate::Baud9600;
        assert_eq!(2, emulator.drive_count(&draft));
        assert!(emulator.apply_settings(&draft));
        assert_eq!(2, emulator.disk_unit().unwrap().drive_count());

        let mut other = Emulator::new(&emulator.settings(), None);
        other.open_files([]);
        assert_eq!(draft, other.settings_draft());
        let machine = other.machine.as_mut().unwrap();
        assert_eq!(pc8001::Model::from(draft.pc8001mk2sr), machine.pc8001.model());
        assert_eq!(Some(SerialRate::Baud9600), machine.serial_rate(SerialPort::Machine));

        emulator.is_turbo = true;
        assert_eq!(Some(true), emulator.run(Keyboard::default()));
        let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
        // An image that only the other models use does not start the machine again.
        let characters = file(&directory, "font.rom", &[0; CHARACTER_ROM_SIZE]);
        for path in [file(&directory, "machine.state", &state), characters] {
            other.open_files([path]);
            assert!(other.errors.is_empty());
            assert!(state == other.machine.as_mut().unwrap().pc8001.save_state());
        }
    }

    /// A state restores the machine in another emulator, with its printer, the configuration of the printer, and the
    /// rate of its serial connector.
    #[test]
    fn states() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        let mut draft = emulator.settings_draft();
        draft.peripherals.has_printer = true;
        draft.peripherals.printer = printer::Model::Pc8023A_C.into();
        draft.peripherals.serial_rates[SerialPort::Machine.index()] = SerialRate::Baud600;
        emulator.apply_settings(&draft);
        emulator.is_turbo = true;
        assert_eq!(Some(true), emulator.run(Keyboard::default()));
        let path = directory.path().join("machine.state");
        let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
        std::fs::write(&path, &state).unwrap();

        let mut other = self::emulator(&directory);
        other.is_paused = true;
        other.open_files([path.clone()]);
        assert!(other.errors.is_empty() && !other.is_paused);
        assert_eq!(draft, other.settings_draft());
        assert!(state == other.machine.as_mut().unwrap().pc8001.save_state());

        // A state that was saved with other ROMs is refused.
        let mut other = self::emulator(&directory);
        other.open_files([file(&directory, "n-basic.rom", &[1; N_BASIC_SIZE])]);
        assert!(other.errors.is_empty());
        other.open_files([path]);
        assert!(!other.errors.is_empty());
    }

    /// A snapshot starts the machine again with the same peripherals. The machine stays as it is if the snapshot cannot
    /// be loaded.
    #[test]
    fn snapshots() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        // The ROM enables interrupts in mode 2, like N-BASIC once it has started: IM 2; EI; JR $
        let mut rom = [0; N_BASIC_SIZE];
        rom[..5].copy_from_slice(&[0xED, 0x5E, 0xFB, 0x18, 0xFE]);
        let disk = file(&directory, "system.d88", &d88::write(&Disk::unformatted(84)));
        emulator.open_files([file(&directory, "program.rom", &rom), disk]);
        let mut draft = emulator.settings_draft();
        draft.peripherals.has_printer = true;
        assert!(emulator.apply_settings(&draft));

        // The snapshot turns on the motor of the cassette recorder: LD A, 8; OUT (0x30), A; HALT
        let mut snapshot = [0; 0x7F40];
        snapshot[..5].copy_from_slice(&[0x3E, 0x08, 0xD3, 0x30, 0x76]);
        snapshot[0x6000..0x6002].copy_from_slice(&[0x00, 0x80]); // Address of the program, on the stack
        snapshot[0x7F3D..].copy_from_slice(&[0xC9, 0x00, 0xE0]); // RET, and the stack pointer
        let path = file(&directory, "program.n80", &snapshot);
        let short_path = file(&directory, "short.n80", &snapshot[1..]);

        let refuse = |emulator: &mut Emulator, path: &Path, expected: &str| {
            let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
            emulator.open_files([path.into()]);
            let error = emulator.errors.pop().unwrap();
            assert!(error.ends_with(expected), "unexpected error: {error}");
            assert!(state == emulator.machine.as_mut().unwrap().pc8001.save_state());
        };
        refuse(&mut emulator, &path, "it requires 32 KB of RAM.");
        draft.ram = Ram::Kb32;
        assert!(emulator.apply_settings(&draft));
        refuse(&mut emulator, &short_path, "a snapshot has between 32576 and 32768 bytes.");

        emulator.open_files([path]);
        assert!(emulator.errors.is_empty());
        emulator.is_turbo = true;
        assert_eq!(Some(true), emulator.run(Keyboard::default()));
        let machine = emulator.machine.as_mut().unwrap();
        assert!(machine.pc8001.is_tape_motor_on());
        assert!(machine.printer(PrinterPort::Machine).is_some());
        assert!(drive(&mut emulator, 0).disk().is_some());
        assert_eq!(draft, emulator.settings_draft());
    }

    /// Each serial port has its own rate, which changes without starting the machine again.
    #[test]
    fn serial_rates() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        let mut draft = emulator.settings_draft();
        draft.expansion.unit = ExpansionUnit::Pc8011;
        draft.peripherals.serial_rates =
            [SerialRate::Baud1200, SerialRate::Baud600, SerialRate::Baud4800];
        let apply = |emulator: &mut Emulator, draft: &SettingsDraft| {
            assert!(emulator.apply_settings(draft));
            let machine = emulator.machine.as_mut().unwrap();
            let rates = SerialPort::ALL.map(|port| machine.serial_rate(port).unwrap());
            assert_eq!(draft.peripherals.serial_rates, rates);
        };
        apply(&mut emulator, &draft);

        emulator.is_turbo = true;
        assert_eq!(Some(true), emulator.run(Keyboard::default()));
        let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
        let mut other = draft.clone();
        other.peripherals.serial_rates[1] = SerialRate::Baud2400;
        apply(&mut emulator, &other);
        apply(&mut emulator, &draft);
        assert!(state == emulator.machine.as_mut().unwrap().pc8001.save_state());
    }

    /// The printers stay turned on when the machine is turned off, and when another disk unit takes the place of the
    /// one that a printer is connected to. A printer that was just turned on is selected, unlike these.
    #[test]
    fn printers_with_their_own_power() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let mut draft = emulator.settings_draft();
        draft.peripherals.has_printer = true;
        draft.peripherals.has_disk_unit_printer = true;
        assert!(emulator.apply_settings(&draft));
        let machine = emulator.machine.as_mut().unwrap();
        for port in PrinterPort::ALL {
            machine.press_printer_switch(port, PrinterSwitch::Select);
        }

        let are_selected = |emulator: &mut Emulator| {
            let machine = emulator.machine.as_mut().unwrap();
            PrinterPort::ALL.map(|port| machine.is_printer_selected(port))
        };
        emulator.power_on();
        assert_eq!([Some(false), Some(false)], are_selected(&mut emulator));
        draft.ram = Ram::Kb32;
        assert!(emulator.apply_settings(&draft));
        assert_eq!([Some(false), Some(false)], are_selected(&mut emulator));
        draft.peripherals.disk_unit_model = disk_unit::Model::Pc8031;
        assert!(emulator.apply_settings(&draft));
        assert_eq!([Some(false), Some(false)], are_selected(&mut emulator));

        draft.peripherals.printer.has_slashed_zero = false;
        assert!(emulator.apply_settings(&draft));
        assert_eq!([Some(true), Some(false)], are_selected(&mut emulator));

        // The PC-80S31 has no printer port.
        draft.peripherals.disk_unit_model = disk_unit::Model::Pc80S31;
        assert!(emulator.apply_settings(&draft));
        assert_eq!([Some(true), None], are_selected(&mut emulator));
    }

    /// The plotter takes the printer port, or the parallel port of a PC-8011. It stays turned on, here with its ALARM
    /// lamp lit, when it changes ports and when the machine is turned off. It is turned off to change its mode.
    #[test]
    fn plotter() {
        use hacchi::clock::MILLISECOND;

        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        // Returns whether the plotter that is connected was turned on already.
        let mut connect = |ram, unit, port| {
            let mut draft = emulator.settings_draft();
            draft.ram = ram;
            draft.expansion.unit = unit;
            draft.peripherals.has_printer = port != Some(PlotterPort::Printer);
            draft.peripherals.plotter = port;
            assert!(emulator.apply_settings(&draft));
            assert_eq!(draft, emulator.settings_draft());
            let machine = emulator.machine.as_mut().unwrap();
            let printer = machine.printer_configuration(PrinterPort::Machine);
            assert_eq!(draft.peripherals.has_printer, printer.is_some());
            let plotter = machine.pc8001.plotter()?;
            let was_on = plotter.is_alarm_lit();
            for code in *b"?\n" {
                plotter.advance(MILLISECOND, code, true);
                plotter.advance(MILLISECOND, code, false);
            }
            plotter.advance(MILLISECOND, 0, false);
            assert!(plotter.is_alarm_lit());
            Some(was_on)
        };
        let (kb16, kb32) = (Ram::Kb16, Ram::Kb32);
        let (none, pc8011) = (ExpansionUnit::None, ExpansionUnit::Pc8011);
        let (printer_port, parallel_port) = (Some(PlotterPort::Printer), Some(PlotterPort::Pc8011));
        assert_eq!(None, connect(kb16, none, None));
        assert_eq!(Some(false), connect(kb16, none, printer_port));
        assert_eq!(Some(true), connect(kb32, none, printer_port));
        assert_eq!(None, connect(kb16, none, parallel_port));
        assert_eq!(Some(false), connect(kb16, pc8011, parallel_port));
        assert_eq!(Some(true), connect(kb32, pc8011, parallel_port));
        assert_eq!(Some(true), connect(kb32, pc8011, printer_port));
        assert_eq!(Some(true), connect(kb32, pc8011, parallel_port));

        // A state has the plotter with its port.
        let path = directory.path().join("machine.state");
        std::fs::write(&path, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();
        let mut draft = emulator.settings_draft();
        draft.peripherals.plotter = None;
        emulator.apply_settings(&draft);
        assert!(emulator.plotter().is_none());
        emulator.load_state(&path);
        assert!(emulator.plotter().unwrap().is_alarm_lit());
        assert_eq!(parallel_port, emulator.settings().peripherals.plotter);

        // The state also has its mode.
        draft.peripherals.plotter = parallel_port;
        draft.peripherals.plotter_mode = Mode::Printer;
        emulator.apply_settings(&draft);
        let plotter = emulator.plotter().unwrap();
        assert!(!plotter.is_alarm_lit() && plotter.mode() == Mode::Printer);
        emulator.load_state(&path);
        assert!(emulator.plotter().unwrap().is_alarm_lit());
        assert_eq!(Mode::Plotter, emulator.settings().peripherals.plotter_mode);
    }

    /// The address and the mode of the IEEE-488 interface are part of the state of the machine.
    #[test]
    fn ieee488_switches() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        let mut draft = emulator.settings_draft();
        draft.expansion.unit = ExpansionUnit::Pc8011;
        draft.peripherals.ieee488_switches = Ieee488Switches { address: 21, is_slave: true };
        assert!(emulator.apply_settings(&draft));
        emulator.power_on();
        let path = directory.path().join("machine.state");
        std::fs::write(&path, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();

        let mut other = draft.clone();
        other.peripherals.ieee488_switches = Default::default();
        assert!(emulator.apply_settings(&other));
        emulator.load_state(&path);
        assert_eq!(draft, emulator.settings_draft());
    }

    /// The machine starts again when a PCG-8100 is connected. Its switch stays as it is when the machine is powered on
    /// again, and is part of the state.
    #[test]
    fn pcg() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        emulator.is_turbo = true;
        let mut draft = emulator.settings_draft();
        draft.pcg = Some(Voices::One);
        assert!(emulator.apply_settings(&draft));

        emulator.is_pcg_switch_on = true;
        for _ in 0..2 {
            assert_eq!(Some(true), emulator.run(Keyboard::default()));
            assert!(emulator.machine.as_mut().unwrap().pc8001.pcg().unwrap().is_switch_on());
            emulator.power_on();
        }
        emulator.run(Keyboard::default());
        let path = directory.path().join("machine.state");
        std::fs::write(&path, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();
        emulator.is_pcg_switch_on = false;
        emulator.load_state(&path);
        assert!(emulator.errors.is_empty() && emulator.is_pcg_switch_on);
    }

    /// A disk unit is connected to the expansion unit once its firmware is chosen, and stays as it is when the machine
    /// is powered on again.
    #[test]
    fn disk_unit() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let disk = file(&directory, "system.d88", &d88::write(&Disk::unformatted(84)));
        assert_eq!((false, true), emulator.open_files([disk]));
        emulator.power_on();
        assert!(drive(&mut emulator, 0).disk().is_some());

        let draft = emulator.settings_draft();
        let mut without_firmware = draft.clone();
        without_firmware.rom_paths[Kind::DiskUnit as usize].clear();
        assert!(emulator.apply_settings(&without_firmware));
        assert!(emulator.disk_unit().is_none());
        assert_eq!(without_firmware, emulator.settings_draft());

        assert!(emulator.apply_settings(&draft));
        assert!(emulator.disk_unit().is_some());

        let mut without_expansion = draft;
        without_expansion.expansion.unit = ExpansionUnit::None;
        assert!(emulator.apply_settings(&without_expansion));
        assert!(emulator.disk_unit().is_none());
        assert_eq!(without_expansion, emulator.settings_draft());
    }

    /// The machine starts again when the drives of the disk unit change, but not when a printer is connected. The disks
    /// stay in the drives that remain, and the other ones can be inserted there.
    #[test]
    fn restart() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        // The program turns on the motor of the cassette recorder: LD A, 8; OUT (0x30), A; HALT
        let mut rom = [0; N_BASIC_SIZE];
        rom[..5].copy_from_slice(&[0x3E, 0x08, 0xD3, 0x30, 0x76]);
        let disk = file(&directory, "system.d88", &d88::write(&Disk::unformatted(84)));
        emulator.open_files([file(&directory, "program.rom", &rom), disk]);
        let is_motor_on =
            |emulator: &Emulator| emulator.machine.as_ref().unwrap().pc8001.is_tape_motor_on();
        emulator.is_turbo = true;
        while !is_motor_on(&emulator) {
            emulator.run(Keyboard::default());
        }

        let mut draft = emulator.settings_draft();
        draft.peripherals.has_printer ^= true;
        assert!(emulator.apply_settings(&draft));
        assert!(is_motor_on(&emulator));
        draft.peripherals.has_disk_unit_expansion = true;
        assert!(emulator.apply_settings(&draft));
        assert!(!is_motor_on(&emulator));
        assert_eq!(4, emulator.disk_unit().unwrap().drive_count());
        assert!(drive(&mut emulator, 0).disk().is_some());

        let other = file(&directory, "other.d88", &d88::write(&Disk::unformatted(84)));
        assert!(emulator.open_disk(3, &other));
        draft.peripherals.has_disk_unit_expansion = false;
        assert!(emulator.apply_settings(&draft));
        assert!(drive(&mut emulator, 0).disk().is_some());
        assert!(emulator.open_disk(1, &other));
    }

    /// A recording goes through the input circuit of the machine. It is read again when the user chooses another model,
    /// unless something was recorded over it.
    #[test]
    fn cassette_input() {
        use hacchi::tape::{Mode, Tape, NORMAL_LOAD_LEVEL};

        let directory = tempdir().unwrap();
        let mut emulator = emulator(&directory);
        let recording = Tape::from_cmt(&[0x3A]).unwrap().to_wav(44_100);
        let path = file(&directory, "tape.wav", &recording);
        let read = |circuit| Tape::from_wav(&recording, circuit, NORMAL_LOAD_LEVEL).unwrap();

        emulator.open_tape(&path);
        assert_eq!(read(InputCircuit::PC8001), emulator.cassette.recorder.tape());
        emulator.model = Model::Pc8001Mk2;
        emulator.power_on();
        assert_eq!(read(InputCircuit::PC8001_MK2), emulator.cassette.recorder.tape());
        // The PC-8001mkIISR has the same circuit.
        emulator.eject_tape();
        emulator.model = Model::Pc8001Mk2Sr;
        emulator.power_on();
        emulator.open_tape(&path);
        assert_eq!(read(InputCircuit::PC8001_MK2), emulator.cassette.recorder.tape());

        let recorder = &mut emulator.cassette.recorder;
        recorder.set_mode(Mode::Record);
        recorder.advance(1000, true, false);
        let tape = recorder.tape();
        emulator.model = Model::Pc8001;
        emulator.power_on();
        assert_eq!(tape, emulator.cassette.recorder.tape());
    }

    /// The tape moves along with the machine while the recorder is connected, and stays where it is otherwise.
    #[test]
    fn cassette_recorder() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator(&directory);
        // The program turns on the motor of the recorder: LD A, 8; OUT (0x30), A; HALT
        let mut rom = [0; N_BASIC_SIZE];
        rom[..5].copy_from_slice(&[0x3E, 0x08, 0xD3, 0x30, 0x76]);
        let tape = file(&directory, "tape.cmt", &[0x3A]);
        emulator.open_files([file(&directory, "program.rom", &rom), tape]);
        emulator.cassette.recorder.set_mode(hacchi::tape::Mode::Play);
        emulator.is_turbo = true;
        while emulator.cassette.recorder.position() == 0 {
            emulator.run(Keyboard::default());
        }

        let position = emulator.cassette.recorder.position();
        for (is_connected, is_moving) in [(false, false), (true, true)] {
            emulator.peripherals.has_cassette = is_connected;
            emulator.run(Keyboard::default());
            assert_eq!(is_moving, emulator.cassette.recorder.position() > position);
        }
    }

    /// The disks in the drives are restored at launch, with their protection from writes, unless their images
    /// are gone.
    #[test]
    fn saved_disks() {
        let directory = tempdir().unwrap();
        let path = file(&directory, "system.d88", &d88::write(&Disk::unformatted(84)));
        let mut emulator = emulator_with_disk_unit(&directory);
        emulator.open_disk(1, &path);
        drive(&mut emulator, 1).set_write_protected(true);
        let saved = emulator.saved_disks();
        assert!(saved[0].is_none());
        let disk = saved[1].as_ref().unwrap();
        assert_eq!((path.as_path(), true), (disk.path.as_path(), disk.is_write_protected));

        let mut emulator = emulator_with_disk_unit(&directory);
        emulator.restore_disks(saved);
        assert!(emulator.errors.is_empty());
        assert_eq!(Some(path.as_path()), emulator.disk_images[1].path());
        assert!(drive(&mut emulator, 1).is_write_protected());

        // An image that is gone leaves its drive empty.
        let saved = emulator.saved_disks();
        std::fs::remove_file(&path).unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        emulator.restore_disks(saved);
        assert!(emulator.errors[0].starts_with("Disk 2 could not be loaded from "));
        assert_eq!(None, emulator.disk_images[1].path());
        assert!(drive(&mut emulator, 1).disk().is_none());
    }

    /// An image is only in one drive, even if it has several paths, and the disk of another drive is not saved over it.
    #[test]
    fn shared_images() {
        let directory = tempdir().unwrap();
        let image = d88::write(&Disk::unformatted(84));
        let first = file(&directory, "first.d88", &image);
        let second = file(&directory, "second.d88", &d88::write(&Disk::unformatted(70)));
        std::fs::create_dir(directory.path().join("folder")).unwrap();
        let mut paths = vec![first.clone(), directory.path().join("folder/../first.d88")];
        #[cfg(windows)]
        paths.push(directory.path().join("FIRST.D88"));
        #[cfg(unix)]
        {
            paths.push(directory.path().join("link.d88"));
            std::os::unix::fs::symlink(&first, &paths[2]).unwrap();
        }

        let mut emulator = emulator_with_disk_unit(&directory);
        assert!(emulator.open_disk(0, &first));
        let is_refused = |emulator: &mut Emulator| {
            emulator.errors.pop().is_some_and(|error| error.ends_with("is in drive 1."))
        };
        for path in &paths {
            assert!(!emulator.open_disk(1, path) && is_refused(&mut emulator));
            let saved = SavedDisk { path: path.clone(), is_write_protected: false };
            emulator.restore_disks(vec![None, Some(saved)]);
            assert!(drive(&mut emulator, 1).disk().is_none());
        }
        assert!(emulator.open_disk(1, &second));
        for path in &paths {
            emulator.save_disk(1, path);
            assert!(is_refused(&mut emulator));
        }
        assert_eq!(Some(second.as_path()), emulator.disk_images[1].path());
        assert_eq!(image, std::fs::read(&first).unwrap());
        // A disk can still be saved to its own image, and read from it again.
        emulator.save_disk(0, &first);
        assert!(emulator.open_disk(0, &paths[1]) && emulator.errors.is_empty());
    }

    /// The files that are given at launch replace the saved ones, and the saved disks go to the drives that remain.
    #[test]
    fn given_files() {
        let directory = tempdir().unwrap();
        let disk = d88::write(&Disk::unformatted(84));
        let [first, second, given] =
            ["first.d88", "second.d88", "given.d88"].map(|name| file(&directory, name, &disk));
        let mut emulator = emulator_with_disk_unit(&directory);
        emulator.open_disk(0, &first);
        emulator.open_disk(1, &second);
        let state = directory.path().join("machine.state");
        std::fs::write(&state, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();
        let mut launch = |given: &Path| {
            let settings = emulator.settings();
            let mut emulator = Emulator::new(&settings, None);
            emulator.open_files([given.into()]);
            emulator.restore_disks(settings.disks);
            emulator
        };
        let paths = |emulator: &Emulator| {
            [0, 1].map(|drive| emulator.disk_images[drive].path().map(Path::to_path_buf))
        };

        let emulator = launch(&given);
        assert_eq!([Some(given), Some(second.clone())], paths(&emulator));
        assert!(emulator.errors.is_empty());

        // A disk is in one drive at a time.
        let mut emulator = launch(&second);
        assert_eq!([Some(second.clone()), None], paths(&emulator));
        assert!(drive(&mut emulator, 1).disk().is_none());

        // The disk that was in the drive is restored if the given one cannot be used.
        let emulator = launch(&file(&directory, "invalid.d88", &[]));
        assert_eq!([Some(first.clone()), Some(second.clone())], paths(&emulator));
        assert!(emulator.errors[0].contains("invalid.d88 cannot be used: "));

        // A state comes with its own disks.
        let mut emulator = launch(&state);
        assert_eq!([None, None], paths(&emulator));
        assert!(drive(&mut emulator, 0).disk().is_some());
        assert!(emulator.errors.is_empty());

        let program = file(&directory, "other.rom", &[1; N_BASIC_SIZE]);
        let emulator = launch(&program);
        assert_eq!(Some(program.as_path()), emulator.roms.path(Kind::NBasic));
        assert_eq!([Some(first.clone()), Some(second.clone())], paths(&emulator));

        let emulator = launch(&file(&directory, "tape.cmt", &[0x3A]));
        assert_eq!("tape.cmt", emulator.cassette.name());
        assert_eq!([Some(first), Some(second)], paths(&emulator));
    }

    /// The ROM images that are not available at launch stay in the settings, as do the disks if this includes the ROM
    /// of the disk unit. The machine starts with all of them once they are, when the user accepts the settings again.
    /// An image that the machine does not use may stay missing.
    #[test]
    fn unavailable_images() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let disk = file(&directory, "disk.d88", &d88::write(&Disk::unformatted(84)));
        emulator.open_disk(1, &disk);
        let mut settings = emulator.settings();
        settings.rom_images.insert(Kind::KanjiRom, directory.path().join("kanji.rom"));

        let disconnected = directory.path().with_extension("disconnected");
        std::fs::rename(directory.path(), &disconnected).unwrap();
        let mut emulator = Emulator::new(&settings, None);
        emulator.open_files([]);
        emulator.restore_disks(settings.disks);
        assert!(emulator.machine.is_none());
        assert_eq!(4, emulator.errors.len());
        let draft = emulator.settings_draft();
        assert!(!emulator.apply_settings(&draft));
        let saved = emulator.settings();
        assert_eq!(settings.rom_images, saved.rom_images);
        assert_eq!(Some(&disk), saved.disks[1].as_ref().map(|disk| &disk.path));

        std::fs::rename(&disconnected, directory.path()).unwrap();
        emulator.errors.clear();
        assert!(emulator.apply_settings(&draft) && emulator.errors.is_empty());
        assert!(emulator.machine.is_some());
        assert_eq!(Some(disk.as_path()), emulator.disk_images[1].path());
        assert!(drive(&mut emulator, 1).disk().is_some());
        assert_eq!(settings.rom_images, emulator.settings().rom_images);
    }

    /// Changes made to a disk are saved to its image, unless it cannot be written.
    #[test]
    fn saved_changes() {
        let mut disk = Disk::unformatted(84);
        disk.tracks[0] = Some(track(0x5A));
        let directory = tempdir().unwrap();
        let path = file(&directory, "system.d88", &d88::write(&disk));

        let mut emulator = emulator_with_disk_unit(&directory);
        emulator.open_disk(0, &path);
        assert_eq!(Some(track(0x5A)), drive(&mut emulator, 0).disk().unwrap().tracks[0]);

        write(&mut emulator, &track(0xA5));
        assert_eq!(d88::write(&disk), std::fs::read(&path).unwrap());
        assert!(drive(&mut emulator, 0).is_modified());
        assert_eq!([Medium::Disk(0)], *emulator.unsaved_media());
        emulator.save_changes(true);
        assert!(emulator.unsaved_media().is_empty());
        emulator.eject_disk(0);
        assert!(drive(&mut emulator, 0).disk().is_none());

        emulator.open_disk(0, &path);
        assert!(emulator.errors.is_empty());
        // A disk is in one drive at a time.
        emulator.open_disk(1, &path);
        assert!(emulator.errors.pop().unwrap().ends_with("is in drive 1."));
        let sectors = drive(&mut emulator, 0).disk().unwrap().tracks[0].as_ref().unwrap().sectors();
        assert_eq!(Some((vec![0xA5; 256], false)), sectors[0].data);
        assert!(!drive(&mut emulator, 0).is_modified());
        assert!(!drive(&mut emulator, 0).is_write_protected());

        // The machine is removed along with one of its ROM images. The drives are empty when it comes back.
        let draft = emulator.settings_draft();
        let mut without_program = draft.clone();
        without_program.rom_paths[Kind::NBasic as usize].clear();
        assert!(emulator.apply_settings(&without_program));
        assert!(emulator.machine.is_none());
        assert!(emulator.apply_settings(&draft));
        emulator.open_disk(1, &path);
        assert!(emulator.errors.is_empty());

        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        emulator.open_disk(1, &path);
        assert!(drive(&mut emulator, 1).is_write_protected());
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
    }

    /// Changes are saved without waiting while the machine is paused, and the user is told once if they cannot be.
    #[test]
    fn paused_changes() {
        let directory = tempdir().unwrap();
        let mut disk = Disk::unformatted(84);
        disk.tracks[0] = Some(track(0x5A));
        let path = file(&directory, "disk.d88", &d88::write(&disk));
        let mut emulator = emulator_with_disk_unit(&directory);
        emulator.open_disk(0, &path);
        emulator.is_paused = true;
        write(&mut emulator, &track(0xA5));
        // The first check finds the changes, and the second one that there are no others.
        for _ in 0..2 {
            emulator.autosave();
        }
        disk.tracks[0] = Some(track(0xA5));
        assert_eq!(d88::write(&disk), std::fs::read(&path).unwrap());
        assert!(emulator.errors.is_empty());

        // A file cannot take the place of a directory.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        write(&mut emulator, &track(0x3C));
        for _ in 0..5 {
            emulator.autosave();
        }
        assert_eq!(1, emulator.errors.len());
    }
}

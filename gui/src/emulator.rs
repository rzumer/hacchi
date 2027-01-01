//! The emulator without its interface: the machine, the peripherals connected to it, and the files that the user opens
//! and saves.

use crate::audio::{Audio, Samples};
use crate::cassette::Cassette;
use crate::disks;
use crate::drive_sounds::DriveSounds;
use crate::expansion::{ExpansionChoice, Mk2Choice};
use crate::files;
use crate::library::{disk_label, Item, Kind as ItemKind, Library};
use crate::machine::{Machine, PrinterPort};
use crate::midi::Midi;
use crate::printer::Sound;
use crate::roms::{checksum, Image, Kind, Owner, Roms};
use crate::serial::{Connection, SerialPort};
use crate::settings::{BoardOutput, Model, Peripherals, PortDevice, Settings, SettingsDraft};
use hacchi::disk::Disk;
use hacchi::disk_unit::{self, Pc8031, MAX_DRIVES};
use hacchi::pc8001::{self, Configuration, Mk2SrConfiguration, CHARACTER_ROM_SIZE};
use hacchi::plotter::Wx4671;
use hacchi::printer;
use hacchi::serial::Link;
use hacchi::tape::{InputCircuit, Tape, OUTPUT_TIME_CONSTANT};
use std::fmt;
use std::path::Path;
use std::time::{Duration, Instant};

/// The extension of the files that hold a state of the machine.
pub const STATE_EXTENSION: &str = "state";
/// The extension of the files that hold a snapshot of the RAM.
pub const SNAPSHOT_EXTENSION: &str = "n80";
/// What the user is told about a disk that cannot be inserted yet.
pub const DISK_UNIT_MISSING: &str =
    "The disk unit is not connected. Disks are inserted once it is.";
/// The number of bytes that a link holds for the machine at most. The others wait in its connection, which holds back
/// the other program once it is full.
const LINK_QUEUE: usize = 64;

/// The tape in the cassette recorder, or the disk in the drive of the disk unit with the given index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Medium {
    Tape,
    Disk(usize),
}

impl Medium {
    pub fn kind(self) -> ItemKind {
        match self {
            Self::Tape => ItemKind::Tape,
            Self::Disk(_) => ItemKind::Disk,
        }
    }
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
    pub roms: Roms,
    pub library: Library,
    /// The machine, once it has its ROM images.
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
    #[cfg(feature = "laserdisc")]
    pub laserdisc: Option<crate::laserdisc::Disc>,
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
    /// The volume of the sound boards in percent.
    pub sound_board_volume: u8,
    pc8801_10_output: BoardOutput,
    pub cassette: Cassette,
    /// Whether the switch on the front of the PCG-8100 is on. It keeps its position while the unit is not connected.
    pub is_pcg_switch_on: bool,
    /// The image of the disk in each drive of the disk unit.
    pub disk_images: [disks::Image; MAX_DRIVES],
    /// The labels of the disks that wait for the disk unit to be connected, for each of its drives. From the launch
    /// until then, these are the ones that it had when the program exited.
    waiting_disks: Vec<Option<String>>,
    /// How much light the lamp of each drive gave during the last frame, from 0 to 1.
    pub lamp_levels: [f32; MAX_DRIVES],
    /// When the disks and the tape were last checked for changes to save.
    last_autosave_check: Instant,
    /// The connection of each serial port to another program, in the order of [`SerialPort::ALL`].
    pub serial_connections: [Connection; 3],
    pub midi: Midi,
    /// The errors that the interface shows until the user closes them.
    pub errors: Vec<String>,
}

impl Emulator {
    /// Returns an emulator with the hardware of the given settings and the ROM images of the library. The machine
    /// starts once files are opened, even if there are none.
    pub fn new(settings: &Settings, library: Library, audio: Option<Audio>) -> Self {
        let (mut roms, errors) = library.read_roms();
        roms.choices.clone_from(&settings.roms);
        let pc8001_configuration = Configuration {
            ram: settings.ram,
            expansion: settings.expansion.expansion(&roms),
            pcg: settings.pcg,
        };
        let mut emulator = Self {
            roms,
            library,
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
            #[cfg(feature = "laserdisc")]
            laserdisc: None,
            is_muted: settings.is_muted,
            printer_volume: settings.printer_volume,
            printer_sounds: None,
            drive_volume: settings.drive_volume,
            drive_sounds: None,
            tape_volume: settings.tape_volume,
            last_tape_sample: 0.0,
            pcg_volume: settings.pcg_volume,
            sound_board_volume: settings.sound_board_volume,
            pc8801_10_output: settings.pc8801_10_output,
            cassette: Cassette::default(),
            is_pcg_switch_on: settings.is_pcg_switch_on,
            disk_images: Default::default(),
            waiting_disks: settings.disks.clone(),
            lamp_levels: [0.0; MAX_DRIVES],
            last_autosave_check: Instant::now(),
            serial_connections: settings.serial_connections.clone().map(Connection::new),
            midi: Midi::new(settings.midi.clone()),
            errors,
        };
        emulator.prepare_sounds();
        if let Some(label) = settings.tape.clone() {
            emulator.insert_tape(&Item { kind: ItemKind::Tape, label });
        }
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
        let tape = self.cassette.saved_label().filter(|_| self.peripherals.has_cassette);
        Settings {
            is_muted: self.is_muted,
            printer_volume: self.printer_volume,
            drive_volume: self.drive_volume,
            tape_volume: self.tape_volume,
            pcg_volume: self.pcg_volume,
            sound_board_volume: self.sound_board_volume,
            pc8801_10_output: self.pc8801_10_output,
            peripherals: self.peripherals,
            midi: self.midi.settings().clone(),
            pcg: self.pc8001_configuration.pcg,
            is_pcg_switch_on: self.is_pcg_switch_on,
            model: self.model,
            roms: self.roms.choices.clone(),
            pc8001mk2: self.pc8001mk2,
            pc8001mk2sr: self.pc8001mk2sr,
            ram: self.pc8001_configuration.ram,
            expansion: self.expansion,
            disks: self.saved_disks(),
            tape,
            serial_connections: self
                .serial_connections
                .each_ref()
                .map(|connection| connection.settings.clone()),
            ..Settings::default()
        }
    }

    /// Returns the current settings, for the user to change.
    pub fn settings_draft(&self) -> SettingsDraft {
        SettingsDraft {
            roms: self.roms.clone(),
            model: self.model,
            pc8001mk2: self.pc8001mk2,
            pc8001mk2sr: self.pc8001mk2sr,
            ram: self.pc8001_configuration.ram,
            expansion: self.expansion,
            pcg: self.pc8001_configuration.pcg,
            peripherals: self.peripherals,
            pc8801_10_output: self.pc8801_10_output,
            midi: self.midi.settings().clone(),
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

    /// Keep the user's choice while a model with a different connector is running.
    pub fn port_device(&self) -> PortDevice {
        self.peripherals.port.for_model(self.model)
    }

    pub fn has_external_keyboard(&self) -> bool {
        self.port_device() == PortDevice::ExternalKeyboard
    }

    /// Returns the number of drives that the disk unit has once the given settings are applied. It is 0 if the unit is
    /// not connected, or if the machine cannot start.
    pub fn drive_count(draft: &SettingsDraft) -> usize {
        let unit = draft.disk_unit();
        let unit = unit.filter(|_| draft.roms.missing(draft.model, unit).is_empty());
        unit.map_or(0, |unit| unit.drives(draft.peripherals.has_disk_unit_expansion))
    }

    /// Applies the settings that the user has accepted, and saves the ROM images that have changed in the library. The
    /// machine starts again if its model or the configuration of this model, a ROM image or the disk unit has changed.
    /// The other peripherals and the ports can change while it runs.
    pub fn apply_settings(&mut self, draft: &SettingsDraft) {
        let is_same =
            |(owner, kind)| draft.roms.contents(owner, kind) == self.roms.contents(owner, kind);
        let has_same_roms = draft.rom_sockets().into_iter().all(is_same);
        let mut is_changed = self.machine.is_none() || !has_same_roms;
        let previous = std::mem::replace(&mut self.roms, draft.roms.clone());
        self.errors.extend(self.library.write_roms(&self.roms, &previous));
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
        self.pc8801_10_output = draft.pc8801_10_output;
        self.midi.set_settings(draft.midi.clone());
        if is_changed {
            self.power_on();
        } else {
            self.connect_peripherals();
        }
    }

    /// Adds ROM images whose contents have told their kinds. The machine starts again if it uses one of them that is
    /// not the same as before, or if it has not started yet.
    pub fn import_roms(&mut self, images: &[(Kind, Image)]) {
        let mut draft = self.settings_draft();
        self.errors.extend(draft.import_roms(images));
        self.apply_settings(&draft);
    }

    /// Loads a state or a snapshot, according to the extension of its file.
    pub fn load(&mut self, path: &Path) {
        if files::has_extension(path, SNAPSHOT_EXTENSION) {
            self.load_snapshot(path);
        } else {
            self.load_state(path);
        }
    }

    /// Returns the circuit through which the machine reads tapes.
    pub fn input_circuit(&self) -> InputCircuit {
        if self.model == Model::Pc8001 {
            InputCircuit::PC8001
        } else {
            InputCircuit::PC8001_MK2
        }
    }

    /// Puts a tape of the library in the cassette recorder, which is connected if it was not. Returns whether it could.
    pub fn insert_tape(&mut self, item: &Item) -> bool {
        let circuit = self.input_circuit();
        if let Err(error) = self.cassette.insert(item, &self.library, circuit) {
            self.errors.push(error);
            return false;
        }
        self.peripherals.has_cassette = true;
        true
    }

    /// Returns the drive that has a disk of the library, or the cassette recorder if it has the tape.
    pub fn find_medium(&self, item: &Item) -> Option<Medium> {
        if self.cassette.item.as_ref() == Some(item) {
            return Some(Medium::Tape);
        }
        let drive = self.disk_images.iter().position(|image| image.item.as_ref() == Some(item));
        drive.map(Medium::Disk)
    }

    /// Changes the label of an item, which can be in a drive or in the cassette recorder.
    pub fn rename_item(&mut self, item: &Item, label: &str) -> Option<Item> {
        // A thread can be writing its image.
        self.save_changes(true);
        let medium = self.find_medium(item);
        let result = self.library.rename(item, label);
        let renamed = result.map_err(|error| self.errors.push(error)).ok()?;
        match medium {
            Some(Medium::Tape) => self.cassette.item = Some(renamed.clone()),
            Some(Medium::Disk(drive)) => self.disk_images[drive].item = Some(renamed.clone()),
            None => {
                let labels = self.absent_labels(item.kind).into_iter().flatten();
                let labels = labels.filter(|label| **label == item.label);
                labels.for_each(|label| label.clone_from(&renamed.label));
            }
        }
        Some(renamed)
    }

    /// Deletes an item, which is taken out of its drive or of the cassette recorder first.
    pub fn delete_item(&mut self, item: &Item) {
        match self.find_medium(item) {
            Some(Medium::Tape) => self.cassette.eject(),
            Some(Medium::Disk(drive)) => self.eject_disk(drive),
            None => self.forget_absent_item(item),
        }
        self.errors.extend(self.library.delete(item).err());
    }

    /// Returns the labels of the disks that wait for the disk unit, or those of the disks or of the tape whose place a
    /// saved state has taken until the next launch.
    fn absent_labels(&mut self, kind: ItemKind) -> Vec<&mut Option<String>> {
        if kind == ItemKind::Tape {
            return vec![&mut self.cassette.last_label];
        }
        let last_labels = self.disk_images.iter_mut().map(|image| &mut image.last_label);
        self.waiting_disks.iter_mut().chain(last_labels).collect()
    }

    fn forget_absent_item(&mut self, item: &Item) {
        for absent in self.absent_labels(item.kind) {
            absent.take_if(|absent| *absent == item.label);
        }
    }

    /// Returns the disk unit, if one is connected.
    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit())
    }

    /// Returns the first drive of the disk unit that has no disk, if any.
    pub fn empty_drive(&mut self) -> Option<usize> {
        let unit = self.disk_unit()?;
        let mut drives = 0..unit.drive_count();
        drives.find(|index| unit.drive(*index).is_some_and(|drive| drive.disk().is_none()))
    }

    /// Inserts a disk of the library in a drive of the disk unit. If it is in another drive, it is taken out of there.
    /// Without a disk unit, it waits for one. Returns whether it could be inserted.
    pub fn insert_disk(&mut self, drive: usize, item: &Item) -> bool {
        let last_place = self.find_medium(item);
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        let Some(unit) = unit else {
            self.forget_absent_item(item);
            self.waiting_disks.resize(MAX_DRIVES, None);
            self.waiting_disks[drive] = Some(item.label.clone());
            self.errors.push(DISK_UNIT_MISSING.into());
            return false;
        };
        let Some(drive_state) = unit.drive(drive) else {
            self.errors.push(format!("The disk unit has no drive {}.", drive + 1));
            return false;
        };
        if let Err(error) = self.disk_images[drive].insert(item, &self.library, drive_state) {
            self.errors.push(error);
            return false;
        }
        self.forget_absent_item(item);
        if let Some(Medium::Disk(other)) = last_place.filter(|last| *last != Medium::Disk(drive)) {
            self.eject_disk(other);
        }
        true
    }

    /// Returns whether the tape or a disk comes from a saved state, and is not in the library.
    pub fn is_from_state(&mut self, medium: Medium) -> bool {
        let Medium::Disk(drive) = medium else { return self.cassette.is_from_state() };
        let drive_state = self.disk_unit().and_then(|unit| unit.drive(drive));
        let has_disk = drive_state.is_some_and(|drive| drive.disk().is_some());
        has_disk && self.disk_images[drive].item.is_none()
    }

    /// Saves the tape or a disk from a saved state in the library, in place of the item that has the given label, if
    /// any. Returns whether it could be saved.
    pub fn save_to_library(&mut self, medium: Medium, label: &str) -> bool {
        // A thread can be saving the item that is replaced.
        self.save_changes(true);
        self.library.refresh();
        let result = self.library.named_item(medium.kind(), label).and_then(|item| {
            let last_place = self.find_medium(&item);
            match medium {
                Medium::Tape => self.cassette.save_as(item.clone(), &self.library)?,
                Medium::Disk(drive) => {
                    let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
                    let Some(drive_state) = unit.and_then(|unit| unit.drive(drive)) else {
                        return Ok(());
                    };
                    let image = &mut self.disk_images[drive];
                    image.save_as(item.clone(), &self.library, drive_state)?;
                }
            }
            if let Some(Medium::Disk(other)) = last_place {
                self.eject_disk(other);
            }
            self.forget_absent_item(&item);
            self.library.refresh();
            Ok(())
        });
        result.map_err(|error| self.errors.push(error)).is_ok()
    }

    /// Protects the disk in a drive from writes, or removes the protection.
    pub fn set_write_protected(&mut self, drive: usize, is_protected: bool) {
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        if let Some(drive_state) = unit.and_then(|unit| unit.drive(drive)) {
            self.disk_images[drive].set_write_protected(drive_state, is_protected);
        }
    }

    /// Ejects the disk in a drive of the disk unit.
    pub fn eject_disk(&mut self, drive: usize) {
        if let Some(drive_state) = self.disk_unit().and_then(|unit| unit.drive(drive)) {
            drive_state.eject();
        }
        self.disk_images[drive] = Default::default();
    }

    /// Inserts the disks that wait for the disk unit if it is connected. A drive stays empty if its disk is no longer
    /// in the library, and the user is told.
    fn insert_waiting_disks(&mut self) {
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        let Some(unit) = unit else { return };
        for (index, label) in std::mem::take(&mut self.waiting_disks).into_iter().enumerate() {
            let (Some(label), Some(drive)) = (label, unit.drive(index)) else { continue };
            let item = self.library.item(ItemKind::Disk, &label);
            let item = item.unwrap_or(Item { kind: ItemKind::Disk, label });
            self.errors.extend(self.disk_images[index].insert(&item, &self.library, drive).err());
        }
    }

    /// Returns the label of the disk that each drive of the disk unit has at the next launch, if any.
    fn saved_disks(&mut self) -> Vec<Option<String>> {
        let Some(drives) = self.disk_unit().map(|unit| unit.drive_count()) else {
            return self.waiting_disks.clone();
        };
        self.disk_images[..drives].iter().map(disks::Image::saved_label).collect()
    }

    /// Saves the changes to the disks and the tape in the library in a thread once writing has paused, or at once if
    /// `is_urgent`. Nothing else saves them, so this has to be called before any of them is removed.
    pub fn save_changes(&mut self, is_urgent: bool) {
        self.last_autosave_check = Instant::now();
        self.errors.extend(self.cassette.save_changes(&self.library, is_urgent).err());
        if let Some(unit) = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit()) {
            for (index, image) in self.disk_images.iter_mut().enumerate() {
                let Some(drive) = unit.drive(index) else { break };
                self.errors.extend(image.save_changes(&self.library, drive, is_urgent).err());
            }
        }
    }

    /// Saves the changes at once, before the image of an item is used. Returns whether the image has all of them. The
    /// user is told otherwise.
    pub fn save_item(&mut self, item: &Item) -> bool {
        self.save_changes(true);
        self.find_medium(item).is_none_or(|medium| !self.unsaved_media().contains(&medium))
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

    /// Returns the state of the machine, along with the tape and the disks that it has.
    pub fn save_state(&mut self) -> Option<(Vec<u8>, Media)> {
        let state = self.run_with_recorder(|machine| machine.pc8001.save_state())?;
        let tape = self.peripherals.has_cassette.then(|| self.cassette.recorder.tape());
        let media = Media { tape, disks: disks(self.machine.as_mut()?) };
        Some((state, media))
    }

    /// Takes note that the user has saved a state. It has the changes to the tape and the disks that are not in the
    /// library.
    pub fn set_saved_in_state(&mut self, media: &Media) {
        self.cassette.set_saved_in_state(media.tape.as_ref());
        let unit = self.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
        let Some(unit) = unit else { return };
        for (index, (image, disk)) in self.disk_images.iter().zip(&media.disks).enumerate() {
            if let Some(drive) = unit.drive(index) {
                image.set_saved_in_state(drive, disk.as_ref());
            }
        }
    }

    /// Restores the state of the machine from a file. The printers and the plotter that the state has are connected, as
    /// is the cassette recorder if the state has a tape, and the serial ports have its rates. A disk unit must be
    /// connected already if the state has one, as its firmware is not in the state.
    fn load_state(&mut self, path: &Path) {
        let Some(machine) = &mut self.machine else {
            self.errors.push("A state can only be loaded once the ROM images are imported.".into());
            return;
        };
        let last_disks = disks(machine);
        if let Err(error) = files::read(path, |state| machine.load_state(state)) {
            self.errors.push(error);
            return;
        }
        self.midi.reset();
        #[cfg(feature = "laserdisc")]
        if machine.pc8001.laserdisc().is_none() && self.peripherals.port == PortDevice::LaserDisc {
            self.laserdisc = None;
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
            // The state can have another unit with the same firmware.
            let kind = Kind::firmware(unit.model());
            self.roms.choose(unit.model().into(), kind, Some(checksum(unit.rom())));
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
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let recorder = machine.pc8001.disconnect_recorder();
        peripherals.has_cassette |= recorder.is_some();
        self.cassette.restore(recorder, format!("{name} (tape)"));
        // The disks of the state that were in the drives before are those of the library. It can have newer versions of
        // the others, so these only change in the drives until the user saves them to it.
        for (drive, (disk, last_disk)) in disks(machine).iter().zip(&last_disks).enumerate() {
            let image = &mut self.disk_images[drive];
            if disk.is_none() {
                *image = Default::default();
            } else if disk != last_disk {
                *image = disks::Image::from_state(disk_label(&name, drive + 1), image);
            }
        }
        // A state can come from right after a write.
        if let Some(unit) = machine.pc8001.disk_unit() {
            for drive in 0..unit.drive_count() {
                unit.drive(drive).expect("the unit has this drive").clear_modified();
            }
        }
        self.waiting_disks.clear();
        // The state has the sample rate of the host that saved it.
        self.set_sample_rate();
        self.is_paused = false;
    }

    /// Starts the machine again with a snapshot of its RAM from a file. The peripherals stay connected.
    fn load_snapshot(&mut self, path: &Path) {
        let Some(mut machine) = self.new_machine() else {
            self.errors
                .push("A snapshot can only be loaded once the ROM images are imported.".into());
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

    /// Returns the ROM images that the machine and its disk unit do not start without and that are missing.
    pub fn missing_roms(&self) -> Vec<(Owner, Kind)> {
        self.roms.missing(self.model, self.peripherals.disk_unit(self.model, self.expansion.unit))
    }

    /// Returns a machine in its initial state, unless a ROM image is missing.
    fn new_machine(&self) -> Option<Machine> {
        if !self.missing_roms().is_empty() {
            return None;
        }
        Machine::new(&self.roms, self.configuration(), Instant::now())
    }

    /// Starts the machine from its initial state.
    fn power_on(&mut self) {
        self.cassette.set_circuit(&self.library, self.input_circuit());
        self.replace_machine(self.new_machine());
    }

    /// Replaces the machine. The disk unit, the printers and the plotter have separate power supplies, so they stay
    /// turned on, with their disks and their paper. The disk unit is lost if a ROM or the port for it is missing.
    fn replace_machine(&mut self, machine: Option<Machine>) {
        let old = std::mem::replace(&mut self.machine, machine);
        self.midi.reset();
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
        let unit = peripherals.disk_unit(self.model, self.expansion.unit);
        let firmware = unit.map(|unit| self.roms.contents(unit, Kind::firmware(unit)));
        let firmware = firmware.and_then(|firmware| firmware.try_into().ok());
        // The disks wait if the disk unit is lost along with a ROM image or with its port, unless the user removes it.
        let is_lost = self.machine.is_none() || firmware.is_none();
        let labels: Vec<_> = self.disk_images.iter().map(disks::Image::saved_label).collect();
        if peripherals.has_disk_unit && is_lost && labels.iter().any(Option::is_some) {
            self.waiting_disks = labels;
        }
        let Some(machine) = &mut self.machine else {
            self.disk_images = Default::default();
            return;
        };
        #[cfg(feature = "laserdisc")]
        if peripherals.port.for_model(self.model) == PortDevice::LaserDisc {
            if machine.pc8001.laserdisc().is_none() {
                machine.pc8001.set_laserdisc(self.laserdisc.as_ref().map(|disc| disc.side));
            }
        } else if machine.pc8001.laserdisc().is_some() {
            machine.pc8001.set_laserdisc(None);
        }
        self.errors.extend(self.midi.connect(machine.midi()));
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
        self.insert_waiting_disks();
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
        self.roms.characters(self.model)
    }

    /// Calls a function with the machine, if any. Its cassette recorder is only connected in the meantime, so that the
    /// user can reach it otherwise. An empty one makes no difference to the machine.
    fn run_with_recorder<T>(&mut self, run: impl FnOnce(&mut Machine) -> T) -> Option<T> {
        let machine = self.machine.as_mut()?;
        if self.peripherals.has_cassette && self.cassette.has_tape() {
            machine.pc8001.connect_recorder(std::mem::take(&mut self.cassette.recorder));
        }
        let result = run(machine);
        if let Some(recorder) = machine.pc8001.disconnect_recorder() {
            self.cassette.recorder = recorder;
        }
        Some(result)
    }

    /// Complete a pending hard reset before applying input to the new machine.
    pub fn update_power(&mut self) {
        if let Some(time) = self.power_on_time {
            let now = Instant::now();
            if now < time {
                // Time goes by without the machine while it is off.
                self.pause();
                return;
            }
            self.power_on_time = None;
            self.power_on();
        }
    }

    /// Runs the machine and its peripherals up to the present. Returns whether it has
    /// displayed a new frame, or `None` if there is no machine or if it is paused. What the printers have made has to
    /// be taken before the next call, as its sound would be played again.
    pub fn run(&mut self) -> Option<bool> {
        if self.audio.as_mut().is_some_and(Audio::reopen) {
            self.prepare_sounds();
            self.set_sample_rate();
        }

        let machine = self.machine.as_mut()?;
        if let Some(pcg) = machine.pc8001.pcg() {
            pcg.set_switch(self.is_pcg_switch_on);
        }
        if self.is_paused {
            self.pause();
            return None;
        }
        let timeline = machine.timeline();
        if let Some(midi) = machine.midi() {
            self.errors.extend(self.midi.receive(midi, timeline));
        }
        let is_turbo = self.is_turbo;
        let is_updated = self.run_with_recorder(|machine| {
            if is_turbo {
                machine.run_turbo();
                return true;
            }
            machine.run_until(Instant::now())
        })?;
        if is_updated {
            self.lamp_levels = self.disk_unit().map(Pc8031::take_lamp_levels).unwrap_or_default();
        }
        self.play_sound();
        self.update_serial_ports();
        let machine = self.machine.as_mut()?;
        let timeline = machine.timeline();
        if let Some(midi) = machine.midi() {
            self.midi.send(midi, timeline);
        }
        Some(is_updated)
    }

    /// Stops the machine until the next call of [`Self::run`].
    pub fn pause(&mut self) {
        self.machine.iter_mut().for_each(Machine::pause);
        self.midi.stop();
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
        let mut unit_samples = Vec::new();
        if let Some(pcg) = machine.pc8001.pcg() {
            unit_samples.push((self.pcg_volume, pcg.speaker().take_samples()));
        }
        let mut stereo = None;
        for board in machine.pc8001.sound_boards() {
            if self.pc8801_10_output == BoardOutput::Stereo {
                if let Some(pairs) = board.take_stereo_samples() {
                    // The PC-8801-10 always uses ports A0-A3, so only one board can have this output.
                    stereo = Some(pairs);
                    continue;
                }
            }
            unit_samples.push((self.sound_board_volume, board.speaker().take_samples()));
        }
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
        for (volume, unit_samples) in unit_samples {
            for (sample, unit_sample) in samples.iter_mut().zip(unit_samples) {
                *sample += level(volume) * unit_sample;
            }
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
        let output = match stereo {
            Some(mut pairs) => {
                mix_line_out(&samples, &mut pairs, level(self.sound_board_volume));
                Samples::Stereo(pairs)
            }
            None => Samples::Mono(samples),
        };
        #[cfg(feature = "laserdisc")]
        let output = {
            let mut output = output;
            if let (Some(disc), Some(player)) = (&mut self.laserdisc, machine.pc8001.laserdisc()) {
                if let Err(error) = player.playback().try_for_each(|run| {
                    disc.mix(run, machine.pc8001.elapsed_cycles(), audio.sample_rate(), &mut output)
                }) {
                    self.errors.push(format!("LD-7000 audio: {error}"));
                    self.laserdisc = None;
                    machine.pc8001.set_laserdisc(None);
                }
            }
            output
        };
        machine.speed = audio.play(output, self.is_turbo);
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

/// The tape in the cassette recorder, if one is connected, and the disk in each drive, if any.
pub struct Media {
    tape: Option<Tape>,
    disks: [Option<Disk>; MAX_DRIVES],
}

/// Returns the disk in each drive of a machine, if any.
fn disks(machine: &mut Machine) -> [Option<Disk>; MAX_DRIVES] {
    let mut unit = machine.pc8001.disk_unit();
    std::array::from_fn(|drive| unit.as_mut()?.drive(drive)?.disk().cloned())
}

/// Add the centered speaker mix to the two outputs of the PC-8801-10.
fn mix_line_out(mono: &[f32], pairs: &mut [[f32; 2]], board_level: f32) {
    assert_eq!(pairs.len(), mono.len(), "sound board and machine are out of sync");
    for (pair, &center) in pairs.iter_mut().zip(mono) {
        *pair = pair.map(|sample| center + board_level * sample);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expansion::{ExpansionUnit, Mk2Slot, RamCardChoice};
    use crate::machine::PrinterSwitch;
    use crate::roms::tests::{image, remove};
    use hacchi::disk::{Density, Disk, Drive, Id, Sector, Track, TrackByte};
    use hacchi::disk_unit::Model::{Pc8031_2W, Pc80S31};
    use hacchi::pc8001::{
        Basic, Ieee488Switches, Mk2Card, Mk2Configuration, Mk2SrBasic, PlotterPort, Ram, RamCard,
        SerialRate,
    };
    use hacchi::pcg::{Model::Pcg8100, Model::Pcg8200, Voices};
    use hacchi::plotter::Mode;
    use hacchi::printer::Country;
    use hacchi::tape::{self, Tape};
    use std::path::PathBuf;
    use tempfile::{tempdir, TempDir};

    /// Writes a file, and returns its location.
    fn file(directory: &TempDir, name: &str, contents: &[u8]) -> PathBuf {
        let path = directory.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    /// Returns the library in the given directory.
    fn library(directory: &TempDir) -> Library {
        Library::new(directory.path().join("library"))
    }

    /// Adds a blank disk to the library of an emulator.
    fn blank_disk(emulator: &mut Emulator, name: &str) -> Item {
        emulator.library.add_disk(name, &Disk::unformatted(80)).unwrap()
    }

    /// Returns the labels of the disks in the first two drives.
    fn disk_labels(emulator: &Emulator) -> [Option<&str>; 2] {
        [0, 1].map(|drive| Some(emulator.disk_images[drive].item.as_ref()?.label.as_str()))
    }

    /// Returns an emulator whose machine has blank ROMs, which are written in the given directory.
    fn emulator(directory: &TempDir) -> Emulator {
        let mut emulator = Emulator::new(&Settings::default(), library(directory), None);
        assert!(emulator.machine.is_none());
        import_roms(&mut emulator, &[Kind::NBasic, Kind::Characters]);
        assert!(emulator.machine.is_some() && emulator.errors.is_empty());
        emulator
    }

    /// Imports blank ROM images of the given kinds.
    fn import_roms(emulator: &mut Emulator, kinds: &[Kind]) {
        let images: Vec<_> = kinds.iter().map(|kind| (*kind, image(*kind, &[]))).collect();
        emulator.import_roms(&images);
    }

    /// Imports a ROM image that runs a program in the place of N-BASIC.
    fn import_program(emulator: &mut Emulator, program: &[u8]) {
        emulator.import_roms(&[(Kind::NBasic, image(Kind::NBasic, program))]);
    }

    /// Returns an emulator with the settings and the library of the last one, as at the next launch.
    fn relaunch(settings: &Settings, directory: &TempDir) -> Emulator {
        let mut emulator = Emulator::new(settings, library(directory), None);
        emulator.import_roms(&[]);
        emulator
    }

    /// Connects a PC-8033 and a disk unit.
    fn connect_disk_unit(emulator: &mut Emulator) {
        import_roms(emulator, &[Kind::Pc8031]);
        let mut draft = emulator.settings_draft();
        draft.expansion.unit = ExpansionUnit::Pc8033;
        draft.peripherals.has_disk_unit = true;
        emulator.apply_settings(&draft);
    }

    /// Returns an emulator that also has a disk unit.
    fn emulator_with_disk_unit(directory: &TempDir) -> Emulator {
        let mut emulator = emulator(directory);
        connect_disk_unit(&mut emulator);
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
        for byte in track.cells().chunks(16) {
            // The second bit of each two is that of the data.
            let value = byte.chunks(2).fold(0, |value, bits| value << 1 | u8::from(bits[1]));
            // The other fields do not have the bytes with missing clock bits.
            let is_mark = matches!(value, 0xA1 | 0xC2);
            drive.write(0, Density::Mfm, TrackByte { value, is_mark });
            (0..drive.revolution() / 6250).for_each(|_| drive.tick());
        }
    }

    #[test]
    #[should_panic(expected = "sound board and machine are out of sync")]
    fn missing_board_samples() {
        mix_line_out(&[0.0], &mut [], 1.0);
    }

    #[test]
    fn stereo_mix() {
        let mono = [0.25, -0.5];
        let mut pairs = [[1.0, 0.0], [0.0, 0.5]];
        mix_line_out(&mono, &mut pairs, 0.5);
        assert_eq!([[0.75, 0.25], [-0.5, -0.25]], pairs);
        mix_line_out(&mono, &mut pairs, 0.0);
        assert_eq!([[0.25; 2], [-0.5; 2]], pairs);
    }

    /// Each file that cannot be used has its own error, as has a disk without a drive.
    #[test]
    fn errors() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        let disk = blank_disk(&mut emulator, "disk");
        assert!(!emulator.insert_disk(0, &disk));
        let expected = DISK_UNIT_MISSING;
        assert_eq!([expected], *emulator.errors);

        let mut emulator = emulator_with_disk_unit(&directory);
        assert!(!emulator.insert_disk(2, &disk));
        assert_eq!(["The disk unit has no drive 3."], *emulator.errors);

        emulator.errors.clear();
        for name in ["machine.state", "program.n80"] {
            emulator.load(&file(&directory, name, b"RIFF"));
            assert!(emulator.errors.pop().unwrap().contains(name));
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
            port: PortDevice::ExternalKeyboard,
            has_joy801mk: true,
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
        draft.pc8801_10_output = BoardOutput::Stereo;
        emulator.apply_settings(&draft);
        emulator.drive_volume = 50;
        emulator.tape_volume = 25;
        emulator.pcg_volume = 100;
        emulator.sound_board_volume = 25;
        emulator.is_pcg_switch_on = true;

        let settings = emulator.settings();
        let other = relaunch(&settings, &directory);
        assert!(other.machine.is_some() && other.errors.is_empty());
        assert_eq!(draft, other.settings_draft());
        assert_eq!((50, 25, 100), (other.drive_volume, other.tape_volume, other.pcg_volume));
        assert_eq!(25, other.sound_board_volume);
        assert_eq!(BoardOutput::Stereo, other.pc8801_10_output);
        assert!(other.is_pcg_switch_on);
    }

    /// The image of a BASIC selects its machine. The PC-8001mkII has a port for a disk unit and more serial rates,
    /// while each has the PCG that was made for it. The settings that are saved give the same machine, even if the
    /// library has the images of both.
    #[test]
    fn models() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let mut draft = emulator.settings_draft();
        draft.pcg = Some(Voices::One);
        draft.expansion.unit = ExpansionUnit::None;
        emulator.apply_settings(&draft);
        assert!(emulator.disk_unit().is_none());
        assert_eq!(Some(Pcg8100(Voices::One)), emulator.configuration().pcg());

        import_roms(&mut emulator, &[Kind::N80Basic]);
        let model = |emulator: &Emulator| emulator.machine.as_ref().unwrap().pc8001.model();
        let mk2 = Mk2Configuration::default();
        assert_eq!(pc8001::Model::Pc8001Mk2(mk2), model(&emulator));
        assert!(emulator.disk_unit().is_some() && emulator.configuration().pcg().is_none());

        let mut draft = emulator.settings_draft();
        draft.pc8001mk2 = Mk2Choice {
            basic: Basic::N,
            has_memory_wait: true,
            slots: [Mk2Slot::Pcg8200, Mk2Slot::Pc8801_02],
        };
        draft.peripherals.serial_rates[SerialPort::Machine.index()] = SerialRate::Baud9600;
        emulator.apply_settings(&draft);
        let settings = emulator.settings();
        let mut other = relaunch(&settings, &directory);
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

        import_roms(&mut other, &[Kind::NBasic]);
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
        let mut emulator = emulator_with_disk_unit(&directory);
        import_roms(&mut emulator, &[Kind::Mk2SrCharacters, Kind::Mk2SrN80Basic, Kind::N80SrBasic]);
        assert!(emulator.errors.is_empty());
        let mut draft = emulator.settings_draft();
        draft.expansion.unit = ExpansionUnit::None;
        draft.pc8001mk2sr = Mk2SrConfiguration {
            basic: Mk2SrBasic::N80,
            has_memory_wait: true,
            has_standard_speed: true,
            card: Some(Mk2Card::Ram(RamCard::Pc8801_02 { number: 0 })),
        };
        draft.peripherals.serial_rates[SerialPort::Machine.index()] = SerialRate::Baud9600;
        assert_eq!(2, Emulator::drive_count(&draft));
        emulator.apply_settings(&draft);
        assert_eq!(2, emulator.disk_unit().unwrap().drive_count());

        let mut other = relaunch(&emulator.settings(), &directory);
        assert_eq!(draft, other.settings_draft());
        let machine = other.machine.as_mut().unwrap();
        assert_eq!(pc8001::Model::from(draft.pc8001mk2sr), machine.pc8001.model());
        assert_eq!(Some(SerialRate::Baud9600), machine.serial_rate(SerialPort::Machine));

        emulator.is_turbo = true;
        assert_eq!(Some(true), emulator.run());
        let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
        other.load(&file(&directory, "machine.state", &state));
        assert!(other.errors.is_empty());
        assert!(state == other.machine.as_mut().unwrap().pc8001.save_state());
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
        assert_eq!(Some(true), emulator.run());
        let path = directory.path().join("machine.state");
        let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
        std::fs::write(&path, &state).unwrap();

        let other_directory = tempdir().unwrap();
        let mut other = self::emulator(&other_directory);
        other.is_paused = true;
        other.load(&path);
        assert!(other.errors.is_empty() && !other.is_paused);
        assert_eq!(draft, other.settings_draft());
        assert!(state == other.machine.as_mut().unwrap().pc8001.save_state());

        // A state that was saved with other ROMs is refused.
        let mut other = self::emulator(&directory);
        import_program(&mut other, &[1]);
        assert!(other.errors.is_empty());
        other.load(&path);
        assert!(!other.errors.is_empty());
    }

    /// A snapshot starts the machine again with the same peripherals. The machine stays as it is if the snapshot cannot
    /// be loaded.
    #[test]
    fn snapshots() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        // The ROM enables interrupts in mode 2, like N-BASIC once it has started: IM 2; EI; JR $
        import_program(&mut emulator, &[0xED, 0x5E, 0xFB, 0x18, 0xFE]);
        let disk = blank_disk(&mut emulator, "system");
        assert!(emulator.insert_disk(0, &disk));
        let mut draft = emulator.settings_draft();
        draft.peripherals.has_printer = true;
        emulator.apply_settings(&draft);

        // The snapshot turns on the motor of the cassette recorder: LD A, 8; OUT (0x30), A; HALT
        let mut snapshot = [0; 0x7F40];
        snapshot[..5].copy_from_slice(&[0x3E, 0x08, 0xD3, 0x30, 0x76]);
        snapshot[0x6000..0x6002].copy_from_slice(&[0x00, 0x80]); // Address of the program, on the stack
        snapshot[0x7F3D..].copy_from_slice(&[0xC9, 0x00, 0xE0]); // RET, and the stack pointer
        let path = file(&directory, "program.n80", &snapshot);
        let short_path = file(&directory, "short.n80", &snapshot[1..]);

        let refuse = |emulator: &mut Emulator, path: &Path, expected: &str| {
            let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
            emulator.load(path);
            let error = emulator.errors.pop().unwrap();
            assert!(error.ends_with(expected), "unexpected error: {error}");
            assert!(state == emulator.machine.as_mut().unwrap().pc8001.save_state());
        };
        refuse(&mut emulator, &path, "it requires 32 KB of RAM.");
        draft.ram = Ram::Kb32;
        emulator.apply_settings(&draft);
        refuse(&mut emulator, &short_path, "a snapshot has between 32576 and 32768 bytes.");

        emulator.load(&path);
        assert!(emulator.errors.is_empty());
        emulator.is_turbo = true;
        assert_eq!(Some(true), emulator.run());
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
            emulator.apply_settings(draft);
            let machine = emulator.machine.as_mut().unwrap();
            let rates = SerialPort::ALL.map(|port| machine.serial_rate(port).unwrap());
            assert_eq!(draft.peripherals.serial_rates, rates);
        };
        apply(&mut emulator, &draft);

        emulator.is_turbo = true;
        assert_eq!(Some(true), emulator.run());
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
        import_roms(&mut emulator, &[Kind::Pc80S31]);
        let mut draft = emulator.settings_draft();
        draft.peripherals.has_printer = true;
        draft.peripherals.has_disk_unit_printer = true;
        emulator.apply_settings(&draft);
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
        emulator.apply_settings(&draft);
        assert_eq!([Some(false), Some(false)], are_selected(&mut emulator));
        draft.peripherals.disk_unit_model = disk_unit::Model::Pc8031;
        emulator.apply_settings(&draft);
        assert_eq!([Some(false), Some(false)], are_selected(&mut emulator));

        draft.peripherals.printer.has_slashed_zero = false;
        emulator.apply_settings(&draft);
        assert_eq!([Some(true), Some(false)], are_selected(&mut emulator));

        // The PC-80S31 has no printer port.
        draft.peripherals.disk_unit_model = disk_unit::Model::Pc80S31;
        emulator.apply_settings(&draft);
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
            emulator.apply_settings(&draft);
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
        emulator.apply_settings(&draft);
        emulator.power_on();
        let path = directory.path().join("machine.state");
        std::fs::write(&path, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();

        let mut other = draft.clone();
        other.peripherals.ieee488_switches = Default::default();
        emulator.apply_settings(&other);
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
        emulator.apply_settings(&draft);

        emulator.is_pcg_switch_on = true;
        for _ in 0..2 {
            assert_eq!(Some(true), emulator.run());
            assert!(emulator.machine.as_mut().unwrap().pc8001.pcg().unwrap().is_switch_on());
            emulator.power_on();
        }
        emulator.run();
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
        let disk = blank_disk(&mut emulator, "system");
        assert!(emulator.insert_disk(0, &disk));
        emulator.power_on();
        assert!(drive(&mut emulator, 0).disk().is_some());

        let draft = emulator.settings_draft();
        let mut without_firmware = draft.clone();
        remove(&mut without_firmware.roms, Kind::Pc8031);
        emulator.apply_settings(&without_firmware);
        assert!(emulator.machine.is_none() && emulator.disk_unit().is_none());
        assert_eq!(without_firmware, emulator.settings_draft());

        emulator.apply_settings(&draft);
        assert!(emulator.disk_unit().is_some());

        let mut without_expansion = draft;
        without_expansion.expansion.unit = ExpansionUnit::None;
        emulator.apply_settings(&without_expansion);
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
        import_program(&mut emulator, &[0x3E, 0x08, 0xD3, 0x30, 0x76]);
        let disk = blank_disk(&mut emulator, "system");
        assert!(emulator.insert_disk(0, &disk));
        let is_motor_on =
            |emulator: &Emulator| emulator.machine.as_ref().unwrap().pc8001.is_tape_motor_on();
        emulator.is_turbo = true;
        while !is_motor_on(&emulator) {
            emulator.run();
        }

        let mut draft = emulator.settings_draft();
        draft.peripherals.has_printer ^= true;
        emulator.apply_settings(&draft);
        assert!(is_motor_on(&emulator));
        draft.peripherals.has_disk_unit_expansion = true;
        emulator.apply_settings(&draft);
        assert!(!is_motor_on(&emulator));
        assert_eq!(4, emulator.disk_unit().unwrap().drive_count());
        assert!(drive(&mut emulator, 0).disk().is_some());

        let other = blank_disk(&mut emulator, "other");
        assert!(emulator.insert_disk(3, &other));
        draft.peripherals.has_disk_unit_expansion = false;
        emulator.apply_settings(&draft);
        assert!(drive(&mut emulator, 0).disk().is_some());
        assert!(emulator.insert_disk(1, &other));
    }

    /// The tape moves along with the machine while the recorder is connected, and stays where it is otherwise.
    #[test]
    fn cassette_recorder() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator(&directory);
        // The program turns on the motor of the recorder: LD A, 8; OUT (0x30), A; HALT
        import_program(&mut emulator, &[0x3E, 0x08, 0xD3, 0x30, 0x76]);
        let tape = Tape::from_cmt(&[0x3A]).unwrap();
        let tape = emulator.library.add_tape("tape", &tape).unwrap();
        assert!(emulator.insert_tape(&tape));
        emulator.cassette.recorder.set_mode(tape::Mode::Play);
        emulator.is_turbo = true;
        while emulator.cassette.recorder.position() == 0 {
            emulator.run();
        }

        let position = emulator.cassette.recorder.position();
        for (is_connected, is_moving) in [(false, false), (true, true)] {
            emulator.peripherals.has_cassette = is_connected;
            emulator.run();
            assert_eq!(is_moving, emulator.cassette.recorder.position() > position);
        }
    }

    /// The disks and the tape are back in their places at the next launch, unless they are no longer in the library,
    /// which the user is told.
    #[test]
    fn saved_media() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let disk = blank_disk(&mut emulator, "system");
        emulator.insert_disk(1, &disk);
        let tape = emulator.library.add_tape("tape", &Tape::default()).unwrap();
        emulator.insert_tape(&tape);
        let settings = emulator.settings();
        let restore = || relaunch(&settings, &directory);
        let mut emulator = restore();
        assert!(emulator.errors.is_empty());
        assert_eq!([None, Some("system")], disk_labels(&emulator));
        assert_eq!(Some(tape.clone()), emulator.cassette.item);
        // A recorder that is not connected does not come back with its tape.
        emulator.peripherals.has_cassette = false;
        assert_eq!(None, emulator.settings().tape);

        emulator.library.delete(&disk).unwrap();
        emulator.library.delete(&tape).unwrap();
        let mut emulator = restore();
        for (error, name) in emulator.errors.iter().zip(["tape.csw", "system.scp.gz"]) {
            assert!(error.contains(&format!("{name} cannot be used: ")), "{error}");
        }
        assert_eq!([None, None], disk_labels(&emulator));
        assert!(drive(&mut emulator, 1).disk().is_none() && emulator.cassette.item.is_none());
    }

    /// Disks wait for the disk unit in their drives until it is connected, unless they are deleted.
    #[test]
    fn disks_without_unit() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        let [first, second] = ["a", "b"].map(|label| blank_disk(&mut emulator, label));
        for (drive, disk) in [(0, &first), (1, &second), (2, &first)] {
            assert!(!emulator.insert_disk(drive, disk));
            assert_eq!(Some(DISK_UNIT_MISSING.to_string()), emulator.errors.pop());
        }
        let labels = [None, Some("b"), Some("a"), None].map(|label| label.map(String::from));
        assert_eq!(labels, *emulator.settings().disks);
        emulator.rename_item(&second, "c").unwrap();
        emulator.delete_item(&first);
        let settings = emulator.settings();
        connect_disk_unit(&mut emulator);
        assert_eq!([None, Some("c")], disk_labels(&emulator));
        assert_eq!(settings.disks[..2], emulator.settings().disks);
        assert!(emulator.errors.is_empty());
    }

    /// A disk is only in one drive, and keeps its place when its label changes.
    #[test]
    fn moved_disk() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let disk = blank_disk(&mut emulator, "system");
        for (index, labels) in [[Some("system"), None], [None, Some("system")]].iter().enumerate() {
            assert!(emulator.insert_disk(index, &disk));
            assert_eq!(*labels, disk_labels(&emulator));
            assert!(drive(&mut emulator, 1 - index).disk().is_none());
        }
        let renamed = emulator.rename_item(&disk, "other").unwrap();
        assert_eq!([None, Some("other")], disk_labels(&emulator));
        assert_eq!(Some(Medium::Disk(1)), emulator.find_medium(&renamed));
        assert_eq!(None, emulator.find_medium(&disk));
        // A disk that cannot be read stays out, and does not take the place of another one.
        assert!(!emulator.insert_disk(1, &disk));
        assert_eq!([None, Some("other")], disk_labels(&emulator));
    }

    /// The disks of a state are those of the library if nothing was written to them since. The others do not take the
    /// place of those of the library until the user saves them to it.
    #[test]
    fn disks_of_state() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let disk = blank_disk(&mut emulator, "system");
        emulator.insert_disk(0, &disk);
        let state = emulator.machine.as_mut().unwrap().pc8001.save_state();
        let state = file(&directory, "machine.state", &state);
        let settings = emulator.settings();

        let mut emulator = relaunch(&settings, &directory);
        emulator.load(&state);
        assert!(emulator.errors.is_empty());
        assert_eq!([Some("system"), None], disk_labels(&emulator));
        write(&mut emulator, &track(0x5A));
        // What was written before a state was saved is not written to its disk again.
        let modified = emulator.machine.as_mut().unwrap().pc8001.save_state();
        let modified = file(&directory, "modified.state", &modified);
        emulator.save_changes(true);
        emulator.load(&state);
        emulator.load(&modified);
        emulator.save_changes(true);
        assert_eq!(["system"], *emulator.library.labels(ItemKind::Disk));
        emulator.load(&state);
        assert_eq!([None, None], disk_labels(&emulator));
        assert!(drive(&mut emulator, 0).disk().is_some());
        emulator.set_write_protected(0, true);
        emulator.set_write_protected(0, false);
        emulator.save_changes(true);
        assert_eq!(["system"], *emulator.library.labels(ItemKind::Disk));
        // Until then, the next launch has the disk of the library, unless this one goes elsewhere.
        assert_eq!(settings.disks, emulator.settings().disks);
        let disk = emulator.rename_item(&disk, "renamed").unwrap();
        assert_eq!(Some("renamed".to_string()), emulator.settings().disks[0]);
        assert!(emulator.insert_disk(1, &disk));
        assert_eq!([None, Some("renamed".to_string())], *emulator.settings().disks);

        write(&mut emulator, &track(0xA5));
        emulator.save_changes(true);
        assert_eq!([Medium::Disk(0)], *emulator.unsaved_media());
        assert_eq!(["renamed"], *emulator.library.labels(ItemKind::Disk));
        // Another state has the changes that came before it.
        let (_, media) = emulator.save_state().unwrap();
        emulator.set_saved_in_state(&media);
        assert!(emulator.unsaved_media().is_empty());
        write(&mut emulator, &track(0x3C));
        emulator.set_saved_in_state(&media);
        assert_eq!([Medium::Disk(0)], *emulator.unsaved_media());

        let are_from_state = [0, 1].map(|drive| emulator.is_from_state(Medium::Disk(drive)));
        assert_eq!([true, false], are_from_state);
        let medium = Medium::Disk(0);
        assert!(!emulator.save_to_library(medium, "a/b") && emulator.errors.pop().is_some());
        assert!(emulator.save_to_library(medium, " new "));
        assert!(!emulator.is_from_state(medium) && emulator.unsaved_media().is_empty());
        assert_eq!([Some("new"), Some("renamed")], disk_labels(&emulator));
        assert_eq!(["new", "renamed"], *emulator.library.labels(ItemKind::Disk));
        let first_track = |emulator: &Emulator, disk| {
            let track = emulator.library.read_disk(disk).unwrap().tracks[0].take();
            track.map(|track| track.sectors()[0].data.clone().unwrap().0[0])
        };
        let new = emulator.disk_images[0].item.clone().unwrap();
        assert_eq!(
            [Some(0x3C), Some(0x5A)],
            [&new, &disk].map(|disk| first_track(&emulator, disk))
        );

        // It can take the place of another disk, which leaves its drive.
        emulator.load(&state);
        assert!(emulator.insert_disk(1, &disk) && emulator.save_to_library(medium, "RENAMED"));
        assert_eq!([Some("renamed"), None], disk_labels(&emulator));
        assert_eq!([Some(0x3C), None], [&new, &disk].map(|disk| first_track(&emulator, disk)));
    }

    /// The tape of a state is that of the library if it is the one in the recorder, at the position that it had.
    /// Another one does not take the place of that of the library until the user saves it.
    #[test]
    fn tape_of_state() {
        let directory = tempdir().unwrap();
        let mut emulator = self::emulator(&directory);
        let save_state = |emulator: &mut Emulator, name: &str| {
            let state = emulator.save_state().unwrap().0;
            file(&directory, name, &state)
        };
        let empty = save_state(&mut emulator, "empty.state");
        let tape = Tape::from_intervals(vec![1000; 100]);
        let [first, second] =
            ["first", "second"].map(|label| emulator.library.add_tape(label, &tape).unwrap());
        assert!(emulator.insert_tape(&first));
        emulator.cassette.recorder.set_mode(tape::Mode::Play);
        emulator.cassette.recorder.advance(1500, true, false);
        let state = save_state(&mut emulator, "machine.state");
        emulator.cassette.recorder.advance(1500, true, false);
        emulator.load(&state);
        let recorder = &emulator.cassette.recorder;
        assert_eq!((tape::Mode::Play, 1500), (recorder.mode(), recorder.position()));
        assert_eq!(Some(&first), emulator.cassette.item.as_ref());

        let record = |emulator: &mut Emulator| {
            emulator.cassette.recorder.set_mode(tape::Mode::Record);
            emulator.cassette.recorder.advance(2000, true, true);
            emulator.save_changes(true);
        };
        record(&mut emulator);
        emulator.load(&state);
        assert_eq!("machine (tape)", emulator.cassette.name());
        assert!(emulator.is_from_state(Medium::Tape) && emulator.peripherals.has_cassette);
        // Until it is saved, the next launch has the tape of the library.
        emulator.rename_item(&first, "renamed").unwrap();
        assert_eq!(Some("renamed".to_string()), emulator.settings().tape);
        record(&mut emulator);
        assert_eq!([Medium::Tape], *emulator.unsaved_media());
        assert_eq!(["renamed", "second"], *emulator.library.labels(ItemKind::Tape));
        let (_, media) = emulator.save_state().unwrap();
        emulator.set_saved_in_state(&media);
        assert!(emulator.unsaved_media().is_empty());

        let recorded = emulator.cassette.recorder.tape();
        emulator.library.set_write_protected(&second, true).unwrap();
        assert!(
            !emulator.save_to_library(Medium::Tape, "second") && emulator.errors.pop().is_some()
        );
        emulator.library.set_write_protected(&second, false).unwrap();
        assert!(emulator.save_to_library(Medium::Tape, "second"));
        assert!(!emulator.is_from_state(Medium::Tape));
        assert_eq!(Some(&second), emulator.cassette.item.as_ref());
        assert_eq!(Ok(recorded), emulator.library.read_tape(&second, 1));

        // A state without a tape empties the recorder.
        emulator.load(&empty);
        assert!(!emulator.cassette.has_tape());
        assert_eq!(None, emulator.settings().tape);
    }

    /// The disks stay in the settings while a ROM image is missing that the machine or the disk unit needs. They are
    /// back in the drives once the user has imported it again.
    #[test]
    fn missing_images() {
        let directory = tempdir().unwrap();
        for kind in [Kind::NBasic, Kind::Pc8031] {
            let mut emulator = emulator_with_disk_unit(&directory);
            let disk = blank_disk(&mut emulator, "disk");
            emulator.insert_disk(1, &disk);
            let settings = emulator.settings();
            let mut roms = emulator.roms.clone();
            remove(&mut roms, kind);
            assert!(emulator.library.write_roms(&roms, &emulator.roms).is_empty());

            let mut emulator = relaunch(&settings, &directory);
            assert!(emulator.errors.is_empty() && emulator.disk_unit().is_none());
            assert!(emulator.machine.is_none());
            assert_eq!(settings.disks, emulator.settings().disks);
            import_roms(&mut emulator, &[kind]);
            assert_eq!(settings.disks, emulator.settings().disks);
            assert!(drive(&mut emulator, 1).disk().is_some());
            emulator.library.delete(&disk).unwrap();
        }
    }

    /// Changes to a disk are saved in the library, as is its protection from writes.
    #[test]
    fn saved_changes() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let disk = blank_disk(&mut emulator, "system");
        emulator.insert_disk(0, &disk);
        let saved_track =
            |emulator: &Emulator| emulator.library.read_disk(&disk).unwrap().tracks[0].clone();
        write(&mut emulator, &track(0xA5));
        assert_eq!(None, saved_track(&emulator));
        assert_eq!([Medium::Disk(0)], *emulator.unsaved_media());
        emulator.save_changes(true);
        assert!(emulator.unsaved_media().is_empty());
        assert_eq!(Some(track(0xA5)), saved_track(&emulator));

        for is_protected in [true, false] {
            emulator.set_write_protected(0, is_protected);
            emulator.save_changes(true);
            assert_eq!(is_protected, emulator.library.read_disk(&disk).unwrap().is_write_protected);
        }
        emulator.eject_disk(0);
        assert!(drive(&mut emulator, 0).disk().is_none());

        // The machine is removed along with one of its ROM images. The disk is in its drive again when it comes back.
        emulator.insert_disk(0, &disk);
        let draft = emulator.settings_draft();
        let mut without_program = draft.clone();
        remove(&mut without_program.roms, Kind::NBasic);
        emulator.apply_settings(&without_program);
        assert!(emulator.machine.is_none());
        emulator.apply_settings(&draft);
        assert_eq!([Some("system"), None], disk_labels(&emulator));
        assert!(drive(&mut emulator, 0).disk().is_some() && emulator.errors.is_empty());
    }

    /// The disks return to their drives if the disk unit is lost along with its firmware or its port, and comes back
    /// later.
    #[test]
    fn waiting_disks() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let item = blank_disk(&mut emulator, "system");
        assert!(emulator.insert_disk(1, &item));
        let draft = emulator.settings_draft();
        let mut without_firmware = draft.clone();
        without_firmware.peripherals.disk_unit_model = disk_unit::Model::Pc80S31;
        let mut without_port = draft.clone();
        without_port.expansion.unit = ExpansionUnit::None;
        let mut label = "system".to_string();
        for (index, other) in [without_firmware, without_port].into_iter().enumerate() {
            emulator.apply_settings(&other);
            assert!(emulator.disk_unit().is_none());
            assert_eq!(Some(Some(label.clone())), emulator.saved_disks().get(1).cloned());
            let item = Item { kind: ItemKind::Disk, label };
            label = emulator.rename_item(&item, &format!("disk {index}")).unwrap().label;
            emulator.apply_settings(&draft);
            assert!(drive(&mut emulator, 1).disk().is_some() && emulator.errors.is_empty());
            assert_eq!([None, Some(label.as_str())], disk_labels(&emulator));
        }

        // They keep what was written to them if the machine starts again with the unit.
        let item = blank_disk(&mut emulator, "data");
        assert!(emulator.insert_disk(0, &item));
        write(&mut emulator, &track(0xA5));
        emulator.power_on();
        assert_eq!(Some(track(0xA5)), drive(&mut emulator, 0).disk().unwrap().tracks[0]);
        assert_eq!([Medium::Disk(0)], *emulator.unsaved_media());

        // They do not wait for a unit that the user removes.
        let mut without_unit = draft;
        without_unit.peripherals.has_disk_unit = false;
        emulator.apply_settings(&without_unit);
        assert!(emulator.saved_disks().iter().all(Option::is_none));
    }

    /// The models use the disk unit with the same firmware. That of another unit selects this one if the chosen one has
    /// none.
    #[test]
    fn firmware() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        import_roms(&mut emulator, &[Kind::N80Basic, Kind::Pc80S31]);
        assert_eq!(Model::Pc8001Mk2, emulator.model);
        assert_eq!(Pc8031_2W, emulator.disk_unit().unwrap().model());
        let mut draft = emulator.settings_draft();
        remove(&mut draft.roms, Kind::Pc8031);
        emulator.apply_settings(&draft);
        assert_eq!([(Pc8031_2W.into(), Kind::Pc8031)], *emulator.missing_roms());
        // The unit that the user has connected stays.
        import_roms(&mut emulator, &[Kind::Pc80S31]);
        assert!(emulator.machine.is_none());
        draft.peripherals.has_disk_unit = false;
        emulator.apply_settings(&draft);
        assert!(emulator.machine.is_some());
        import_roms(&mut emulator, &[Kind::Pc80S31]);
        assert_eq!(Pc80S31, emulator.peripherals.disk_unit_model);

        // The order of several images does not matter.
        for kinds in [[Kind::Pc8031, Kind::Pc80S31], [Kind::Pc80S31, Kind::Pc8031]] {
            let mut draft = SettingsDraft { roms: Roms::default(), ..emulator.settings_draft() };
            draft.peripherals.disk_unit_model = Pc8031_2W;
            draft.import_roms(&kinds.map(|kind| (kind, image(kind, &[]))));
            assert_eq!(Pc8031_2W, draft.peripherals.disk_unit_model);
        }
    }

    /// The last BASIC whose model has all of its ROM images selects this model. The machine goes on if it misses some,
    /// or if it has the images already.
    #[test]
    fn imported_roms() {
        let directory = tempdir().unwrap();
        let mut emulator = Emulator::new(&Settings::default(), library(&directory), None);
        import_roms(&mut emulator, &[Kind::N80SrBasic]);
        assert_eq!((Model::Pc8001Mk2Sr, true), (emulator.model, emulator.machine.is_none()));
        assert!(emulator.errors.is_empty());
        import_roms(&mut emulator, &[Kind::Characters, Kind::NBasic, Kind::Mk2SrN80Basic]);
        assert_eq!((Model::Pc8001, true), (emulator.model, emulator.machine.is_some()));
        let expected = "The PC-8001mkIISR also needs the character generator ROM.";
        assert_eq!(Some(expected.to_string()), emulator.errors.pop());

        // The PC-8001 keeps its characters if others come with the BASIC of another model.
        emulator.is_paused = true;
        let other = Image { contents: vec![0; CHARACTER_ROM_SIZE - 1], label: "other".into() };
        let characters = Image { contents: [&other.contents[..], &[1]].concat(), ..other };
        let n80_basic = (Kind::N80Basic, image(Kind::N80Basic, &[]));
        emulator.import_roms(&[(Kind::Characters, characters.clone()), n80_basic]);
        assert_eq!((Model::Pc8001Mk2, false), (emulator.model, emulator.is_paused));
        let name = |emulator: &Emulator, model| {
            emulator.roms.image(model, Kind::Characters).unwrap().1.label.clone()
        };
        assert_eq!("Characters.rom", name(&emulator, Model::Pc8001));
        assert_eq!("other", name(&emulator, Model::Pc8001Mk2));

        // Without a BASIC, they go to the chosen model.
        import_roms(&mut emulator, &[Kind::NBasic]);
        emulator.import_roms(&[(Kind::Characters, characters)]);
        assert_eq!("other", name(&emulator, Model::Pc8001));
        assert_eq!((Model::Pc8001, 0), (emulator.model, emulator.errors.len()));

        // The machine does not start again if it does not use an image.
        emulator.is_turbo = true;
        emulator.run();
        let cycles = |emulator: &Emulator| {
            emulator.machine.as_ref().map_or(0, |machine| machine.pc8001.elapsed_cycles())
        };
        let start = cycles(&emulator);
        import_roms(&mut emulator, &[Kind::Pc8031, Kind::Pc8011Proms, Kind::Pc8012Prom]);
        assert!(start > 0 && cycles(&emulator) == start);
    }

    /// Changes are saved without waiting while the machine is paused, and the user is told once if they cannot be.
    #[test]
    fn paused_changes() {
        let directory = tempdir().unwrap();
        let mut emulator = emulator_with_disk_unit(&directory);
        let disk = blank_disk(&mut emulator, "disk");
        emulator.insert_disk(0, &disk);
        emulator.is_paused = true;
        write(&mut emulator, &track(0xA5));
        while !emulator.unsaved_media().is_empty() {
            emulator.autosave();
        }
        assert_eq!(Some(track(0xA5)), emulator.library.read_disk(&disk).unwrap().tracks[0]);
        assert!(emulator.errors.is_empty());

        // A file cannot take the place of a directory.
        let path = directory.path().join("library/Disks/disk.scp.gz");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        write(&mut emulator, &track(0x3C));
        while emulator.errors.is_empty() {
            emulator.autosave();
        }
        for _ in 0..5 {
            emulator.autosave();
        }
        assert_eq!((1, 1), (emulator.errors.len(), emulator.unsaved_media().len()));
    }
}

//! The window, which displays the picture of the machine under a menu.

use crate::audio::Audio;
use crate::autosave::Autosave;
use crate::cassette::{self, Cassette};
use crate::disks;
use crate::files;
use crate::keyboard::HostKeyboard;
use crate::keycaps::Keycaps;
use crate::machine::{Machine, PrinterSwitch};
use crate::printer::Paper;
use crate::roms::{Kind, Roms};
use crate::serial::{self, Connection, SerialPort};
use eframe::egui::{
    self, vec2, Color32, ColorImage, Context, Key, Rect, TextureHandle, TextureOptions, Ui, Vec2,
    ViewportCommand,
};
use hacchi::disk_unit::{Model, MAX_DRIVES};
use hacchi::monitor::Monitor;
use hacchi::pc8001::{
    monochrome_level, Configuration, Expansion, ModeSwitch, Ram, RamCard, SerialRate,
    RAM_CARD_BANKS, SERIAL_CHANNELS,
};
use hacchi::printer::{self, Country};
use hacchi::serial::Link;
use hacchi::tape::Mode;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

/// The initial size of the window, which holds the picture at twice its size, and leaves enough space for the menu.
/// The interface measures everything in fractional points, which are pixels unless the screen of the host is scaled.
pub const DEFAULT_SIZE: Vec2 =
    vec2(2.0 * PICTURE_SIZE.x, 2.0 * PICTURE_SIZE.y * STRETCH + MENU_SPACE);
/// The smallest size that the window opens with, which holds the picture at its size, and the menu.
pub const MIN_SIZE: Vec2 = vec2(PICTURE_SIZE.x, PICTURE_SIZE.y * STRETCH + MENU_SPACE);
/// The space left for the menu above the picture.
const MENU_SPACE: f32 = 32.0;

/// The size of the picture when each dot is made of 1x2 pixels.
const PICTURE_SIZE: Vec2 = vec2(Monitor::WIDTH as f32, 2.0 * Monitor::HEIGHT as f32);
/// The pixel aspect ratio of the picture on a monitor, the width of a dot for a height of 1.
///
/// The PC-8001 outputs dots at 4 times the frequency of the color subcarrier of NTSC, 14.318 MHz. A monitor that shows
/// an NTSC picture with its standard size has square dots at 12 3/11 MHz: BT.601 samples it at 13.5 MHz, with a ratio
/// of 10/11 between the width and the height of a sample (SMPTE RP 187, annex A.4). Dots of the PC-8001 are therefore
/// 6/7 as wide as the lines of an interlaced picture are high, and its lines are twice as high, as it does not
/// interlace them. They are 7/3 as high as they are wide, which makes 640x200 dots slightly wider than 4:3. The size of
/// a picture also depends on the adjustments of each monitor, which this leaves at the standard.
const PIXEL_ASPECT_RATIO: f32 = 3.0 / 7.0;
/// The ratio by which the picture is stretched vertically to correct its pixel aspect ratio, from that of
/// [`PICTURE_SIZE`], which keeps the dots sharp but makes the picture flatter.
const STRETCH: f32 = (PICTURE_SIZE.x / Monitor::WIDTH as f32)
    / (PICTURE_SIZE.y / Monitor::HEIGHT as f32)
    / PIXEL_ASPECT_RATIO;

const FULL_SCREEN_KEY: Key = Key::F11;
/// How long the printer has to stop printing for what it prints next to open its window again.
const PRINT_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);
/// The extension of the files that hold a state of the machine.
const STATE_EXTENSION: &str = "state";
/// The number of bytes that a link holds for the machine at most. The others wait in its connection, which holds back
/// the other program once it is full.
const LINK_QUEUE: usize = 64;

/// The state that is saved when the program exits.
#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Settings {
    /// The location of the ROM images.
    roms: Vec<PathBuf>,
    /// Whether the pixel aspect ratio of the picture is corrected to that of a monitor, rather than 1:2.
    is_aspect_corrected: bool,
    /// The monitor that is emulated, if any, rather than the output of the machine displayed as it is.
    monitor: Option<crate::crt::Model>,
    /// Whether the sound of the machine is left out.
    is_muted: bool,
    /// Whether a printer is connected to the machine, and its configuration.
    has_printer: bool,
    printer: printer::Configuration,
    /// Whether a cassette recorder is connected to the machine.
    has_cassette: bool,
    /// Whether the machine has 32 KB of RAM, rather than 16 KB.
    has_32_kb: bool,
    /// The unit on the expansion bus.
    expansion: ExpansionChoice,
    /// Whether a disk unit is connected to the expansion unit, and the location of its firmware.
    has_disk_unit: bool,
    disk_unit_rom: Option<PathBuf>,
    /// The location of the ROM in the free socket of the PC-8001.
    expansion_rom: Option<PathBuf>,
    /// The location of the contents of the PROMs of a PC-8011.
    pc8011_proms: Option<PathBuf>,
    /// The location of the contents of the PROM of a PC-8012 or a PC-8013.
    pc8012_prom: Option<PathBuf>,
    /// The model of the disk unit, and whether it has the drives of its expansion.
    disk_unit_model: Model,
    has_disk_unit_expansion: bool,
    /// Whether a printer is connected to the printer port of the disk unit, and its configuration.
    has_disk_unit_printer: bool,
    disk_unit_printer: printer::Configuration,
    /// The disk in each drive of the disk unit, if it came from an image.
    disks: Vec<Option<SavedDisk>>,
    /// The connection of each serial port, in the order of [`SerialPort::ALL`].
    serial_connections: [serial::Settings; 3],
    /// Whether the keyboard of the machine is shown under the picture.
    has_keycaps: bool,
    /// The keys of the host that the user has bound to another key of the machine than the default one, or to none.
    key_bindings: Vec<(winit::keyboard::KeyCode, Option<crate::keyboard::Binding>)>,
    /// The size that each secondary window had when it was last open, by its title.
    window_sizes: Vec<(String, [f32; 2])>,
}

/// A disk that was in a drive when the program exited.
#[derive(Deserialize, Serialize)]
struct SavedDisk {
    /// The image that the disk was read from or last saved to.
    path: PathBuf,
    /// Whether the disk was protected from writes, which the user may have changed since it was read.
    is_write_protected: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            roms: Vec::new(),
            is_aspect_corrected: true,
            monitor: None,
            is_muted: false,
            has_printer: false,
            printer: Default::default(),
            has_cassette: false,
            has_32_kb: false,
            expansion: Default::default(),
            has_disk_unit: false,
            disk_unit_rom: None,
            expansion_rom: None,
            pc8011_proms: None,
            pc8012_prom: None,
            disk_unit_model: Default::default(),
            has_disk_unit_expansion: false,
            has_disk_unit_printer: false,
            disk_unit_printer: Default::default(),
            disks: Vec::new(),
            serial_connections: Default::default(),
            has_keycaps: false,
            key_bindings: Vec::new(),
            window_sizes: Vec::new(),
        }
    }
}

/// The settings that the user is changing in the Settings window, which only apply once they are accepted.
struct SettingsDraft {
    /// The location of each ROM image, in the order of [`Kind::ALL`].
    rom_paths: [String; 6],
    ram: Ram,
    expansion: ExpansionChoice,
    has_printer: bool,
    printer: printer::Configuration,
    has_cassette: bool,
    has_disk_unit: bool,
    disk_unit_model: Model,
    has_disk_unit_expansion: bool,
    has_disk_unit_printer: bool,
    disk_unit_printer: printer::Configuration,
}

/// The units that can be connected to the expansion bus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
enum ExpansionUnit {
    #[default]
    None,
    Pc8033,
    Pc8011,
    Pc8012,
    Pc8013,
}

impl ExpansionUnit {
    const ALL: [Self; 5] = [Self::None, Self::Pc8033, Self::Pc8011, Self::Pc8012, Self::Pc8013];

    fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Pc8033 => "PC-8033",
            Self::Pc8011 => "PC-8011",
            Self::Pc8012 => "PC-8012",
            Self::Pc8013 => "PC-8013",
        }
    }

    /// Returns what the unit is, in the words of NEC.
    fn description(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Pc8033 => "FDC I/O port",
            Self::Pc8011 => "Expansion unit",
            Self::Pc8012 | Self::Pc8013 => "I/O unit",
        }
    }
}

/// What can be chosen of a PC-8011.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct Pc8011Choice {
    /// The number of PC-8006 memory packs of 16 KB.
    memory_packs: usize,
    /// The rates of the serial channels that switch SW2 chooses, which nothing in the interface connects to yet.
    serial_rates: [SerialRate; SERIAL_CHANNELS],
}

impl Pc8011Choice {
    fn show(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("RAM");
            for (packs, size) in ["None", "16 KB", "32 KB"].into_iter().enumerate() {
                ui.radio_value(&mut self.memory_packs, packs, size);
            }
        });
    }
}

/// What can be chosen of a PC-8012 or a PC-8013.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
struct IoUnitChoice {
    /// The number of PC-8012-02 cards, with the one that comes with a PC-8013.
    ram_cards: usize,
}

impl IoUnitChoice {
    /// Returns the cards in the slots of the unit, each one in its own bank from the given one.
    fn ram_cards<const SLOTS: usize>(self, first_bank: u8) -> [Option<RamCard>; SLOTS] {
        let cards = (0..RAM_CARD_BANKS).map(RamCard::bank).take(self.ram_cards);
        let mut cards = cards.skip(first_bank.into());
        std::array::from_fn(|_| cards.next())
    }

    /// Shows the number of cards, which is at least the given one. A card holds 32 KB in one of 4 banks, so that 4
    /// cards are the most that is of use, for 128 KB (パソコンPCシリーズ 8001・6001 ハンドブック, p. 76).
    fn show(&mut self, ui: &mut Ui, min: usize) {
        ui.horizontal(|ui| {
            ui.label("PC-8012-02 RAM cards");
            let cards = min..=usize::from(RAM_CARD_BANKS);
            ui.add(egui::DragValue::new(&mut self.ram_cards).range(cards));
            ui.weak(format!("{} KB of RAM", 32 * self.ram_cards));
        });
    }
}

/// The unit on the expansion bus, with what can be chosen of each unit.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct ExpansionChoice {
    unit: ExpansionUnit,
    pc8011: Pc8011Choice,
    pc8012: IoUnitChoice,
    pc8013: IoUnitChoice,
}

impl Default for ExpansionChoice {
    /// Returns no unit. A PC-8013 comes with a card.
    fn default() -> Self {
        Self {
            unit: ExpansionUnit::None,
            pc8011: Default::default(),
            pc8012: IoUnitChoice { ram_cards: 0 },
            pc8013: IoUnitChoice { ram_cards: 1 },
        }
    }
}

impl ExpansionChoice {
    /// Returns the expansion of the machine.
    fn expansion(self) -> Option<Expansion> {
        match self.unit {
            ExpansionUnit::None => None,
            ExpansionUnit::Pc8033 => Some(Expansion::Pc8033),
            ExpansionUnit::Pc8011 => Some(Expansion::Pc8011 {
                mode_switch: ModeSwitch::default(),
                memory_packs: self.pc8011.memory_packs,
                serial_rates: self.pc8011.serial_rates,
            }),
            ExpansionUnit::Pc8012 => {
                Some(Expansion::Pc8012 { ram_cards: self.pc8012.ram_cards(0) })
            }
            ExpansionUnit::Pc8013 => Some(Expansion::Pc8013 {
                ram_card: RamCard::bank(0),
                ram_cards: self.pc8013.ram_cards(1),
            }),
        }
    }

    /// Returns the choice that gives an expansion of the machine.
    fn of(expansion: Option<Expansion>) -> Self {
        let count = |cards: &[Option<RamCard>]| cards.iter().flatten().count();
        let unit = |unit| Self { unit, ..Self::default() };
        match expansion {
            None => Self::default(),
            Some(Expansion::Pc8033) => unit(ExpansionUnit::Pc8033),
            Some(Expansion::Pc8011 { memory_packs, serial_rates, .. }) => Self {
                pc8011: Pc8011Choice { memory_packs, serial_rates },
                ..unit(ExpansionUnit::Pc8011)
            },
            Some(Expansion::Pc8012 { ram_cards }) => Self {
                pc8012: IoUnitChoice { ram_cards: count(&ram_cards) },
                ..unit(ExpansionUnit::Pc8012)
            },
            Some(Expansion::Pc8013 { ram_cards, .. }) => Self {
                pc8013: IoUnitChoice { ram_cards: 1 + count(&ram_cards) },
                ..unit(ExpansionUnit::Pc8013)
            },
        }
    }

    /// Shows the choice of the unit, with what can be chosen of it below.
    fn show(&mut self, ui: &mut Ui) {
        for unit in ExpansionUnit::ALL {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.unit, unit, unit.name());
                ui.weak(unit.description());
            });
            if self.unit == unit {
                ui.indent("expansion unit", |ui| match unit {
                    ExpansionUnit::None | ExpansionUnit::Pc8033 => {}
                    ExpansionUnit::Pc8011 => self.pc8011.show(ui),
                    ExpansionUnit::Pc8012 => self.pc8012.show(ui, 0),
                    ExpansionUnit::Pc8013 => self.pc8013.show(ui, 1),
                });
            }
        }
    }
}

/// The printer ports that a printer can be connected to.
#[derive(Clone, Copy)]
pub enum PrinterPort {
    Machine,
    DiskUnit,
}

impl PrinterPort {
    const ALL: [Self; 2] = [Self::Machine, Self::DiskUnit];

    /// Returns the title of the window of the printer.
    fn title(self) -> &'static str {
        match self {
            Self::Machine => "Printer",
            Self::DiskUnit => "Disk unit printer",
        }
    }

    /// Returns the label of the menu item that shows that window.
    fn show_label(self) -> &'static str {
        match self {
            Self::Machine => "Show the printer…",
            Self::DiskUnit => "Show the disk unit printer…",
        }
    }
}

/// What a printer has printed since its paper was last torn off, and its window.
struct Printout {
    paper: Paper,
    is_window_open: bool,
    /// When the printer last printed something, which opens its window when it begins again after a pause.
    last_print: Option<Instant>,
}

impl Default for Printout {
    fn default() -> Self {
        Self { paper: Paper::new(), is_window_open: false, last_print: None }
    }
}

/// The state of the window.
pub struct App {
    roms: Roms,
    machine: Option<Machine>,
    is_paused: bool,
    /// Whether the machine is in turbo mode, which runs it as fast as the host allows.
    is_turbo: bool,
    /// When the machine is powered on again, while a hard reset has it powered off.
    power_on_time: Option<Instant>,
    keyboard: Rc<RefCell<HostKeyboard>>,
    /// The output device for the sound, if the host has one.
    audio: Option<Audio>,
    is_muted: bool,
    has_printer: bool,
    printer: printer::Configuration,
    has_cassette: bool,
    cassette: Cassette,
    /// The hardware of the machine that stays the same while it runs.
    configuration: Configuration,
    is_cassette_window_open: bool,
    has_disk_unit: bool,
    has_disk_unit_printer: bool,
    disk_unit_printer: printer::Configuration,
    /// What the printer of the machine and that of the disk unit have printed, in the order of [`PrinterPort::ALL`].
    printouts: [Printout; 2],
    /// The image that the disk in each drive was read from or last saved to, if any.
    disk_paths: [Option<PathBuf>; MAX_DRIVES],
    disk_autosaves: [Autosave; MAX_DRIVES],
    /// When the disks and the tape were last checked for changes to save.
    last_autosave_check: Instant,
    disk_unit_model: Model,
    has_disk_unit_expansion: bool,
    is_disk_window_open: bool,
    /// The connection of each serial port to another program, in the order of [`SerialPort::ALL`].
    serial_connections: [Connection; 3],
    is_serial_window_open: bool,

    texture: TextureHandle,
    is_aspect_corrected: bool,
    crt: crate::crt::Crt,
    /// The number of pixels of the host that a dot of the picture was last displayed with, horizontally.
    picture_scale: f32,
    settings_draft: Option<SettingsDraft>,
    /// Where each secondary window was opened, by its title, and for how many frames it has been open.
    window_positions: std::collections::HashMap<&'static str, (egui::Pos2, u8, Vec2)>,
    /// The size that each secondary window had when it was last open, by its title, which it opens with again.
    window_sizes: std::collections::HashMap<String, Vec2>,
    has_keycaps: bool,
    keycaps: Keycaps,
    /// The keyboard of the window in which the user changes the keys of the host that stand for those of the
    /// machine, and whether that window is open.
    layout_keycaps: Keycaps,
    is_layout_window_open: bool,
    /// A change of the proportions of the picture and of the presence of the keyboard that waits for the window to
    /// take its new size, so that the picture does not move in between. It comes with the size of the window when it
    /// was asked for, and the number of frames since.
    pending_layout: Option<(bool, bool, Option<Vec2>, u8)>,
    /// The height of the menu during the last update.
    menu_height: f32,
    error: Option<String>,
}

impl App {
    /// Restores the previous state, and starts the machine if its ROM images are available.
    /// Those that are given replace the ones that were last open.
    pub fn new(
        context: &eframe::CreationContext,
        keyboard: Rc<RefCell<HostKeyboard>>,
        audio: Option<Audio>,
        roms: Vec<PathBuf>,
    ) -> Self {
        let settings: Settings = context
            .storage
            .and_then(|storage| eframe::get_value(storage, eframe::APP_KEY))
            .unwrap_or_default();
        let black = ColorImage::filled([Monitor::WIDTH, Monitor::HEIGHT], Color32::BLACK);

        crate::keycaps::load_badge_fonts(&context.egui_ctx);
        let mut app = Self {
            roms: Roms::default(),
            machine: None,
            is_paused: false,
            is_turbo: false,
            power_on_time: None,
            keyboard,
            audio,
            is_muted: settings.is_muted,
            has_printer: settings.has_printer,
            printer: settings.printer,
            has_cassette: settings.has_cassette,
            configuration: Configuration {
                ram: if settings.has_32_kb { Ram::Kb32 } else { Ram::Kb16 },
                expansion: settings.expansion.expansion(),
            },
            cassette: Cassette::default(),
            is_cassette_window_open: false,
            has_disk_unit: settings.has_disk_unit,
            has_disk_unit_printer: settings.has_disk_unit_printer,
            disk_unit_printer: settings.disk_unit_printer,
            printouts: Default::default(),
            disk_unit_model: settings.disk_unit_model,
            has_disk_unit_expansion: settings.has_disk_unit_expansion,
            disk_paths: Default::default(),
            disk_autosaves: Default::default(),
            last_autosave_check: Instant::now(),
            is_disk_window_open: false,
            serial_connections: settings.serial_connections.map(Connection::new),
            is_serial_window_open: false,
            texture: context.egui_ctx.load_texture("picture", black, TextureOptions::NEAREST),
            is_aspect_corrected: settings.is_aspect_corrected,
            crt: crate::crt::Crt::new(context.gl.as_ref(), settings.monitor),
            picture_scale: 1.0,
            settings_draft: None,
            window_positions: Default::default(),
            window_sizes: settings
                .window_sizes
                .iter()
                .map(|(title, [width, height])| (title.clone(), vec2(*width, *height)))
                .collect(),
            has_keycaps: settings.has_keycaps,
            keycaps: Keycaps::new(),
            layout_keycaps: Keycaps::new(),
            is_layout_window_open: false,
            pending_layout: None,
            menu_height: 0.0,
            error: None,
        };
        app.keyboard.borrow_mut().set_bindings(settings.key_bindings);
        // The size of these images does not tell which kind they are of.
        let images = [
            (Kind::DiskUnit, settings.disk_unit_rom),
            (Kind::ExpansionRom, settings.expansion_rom),
            (Kind::Pc8011Proms, settings.pc8011_proms),
            (Kind::Pc8012Prom, settings.pc8012_prom),
        ];
        let errors: Vec<_> = images
            .into_iter()
            .filter_map(|(kind, path)| app.roms.open(&path?, Some(kind)).err())
            .collect();
        app.error = (!errors.is_empty()).then(|| errors.join("\n"));
        app.open_roms(settings.roms.into_iter().chain(roms));
        app.restore_disks(settings.disks);
        app
    }

    /// Restores the disks that were in the drives of the disk unit when the program exited. A disk whose image cannot
    /// be read anymore is ejected, and the user is told.
    fn restore_disks(&mut self, saved: Vec<Option<SavedDisk>>) {
        let Some(unit) = self.machine.as_mut().and_then(Machine::disk_unit) else { return };
        let mut errors: Vec<_> = self.error.take().into_iter().collect();
        for (drive, saved) in saved.into_iter().enumerate() {
            let (Some(saved), Some(drive_state)) = (saved, unit.drive(drive)) else { continue };
            match disks::read(&saved.path) {
                Ok(disk) => {
                    drive_state.insert(disk);
                    drive_state.set_write_protected(saved.is_write_protected);
                    self.disk_paths[drive] = Some(saved.path);
                }
                Err(error) => errors.push(format!(
                    "Disk {} could not be loaded from {}: {error}.",
                    drive + 1,
                    saved.path.display()
                )),
            }
        }
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
    }

    /// Returns the disk in each drive of the disk unit, if it came from an image, to be restored at launch.
    fn saved_disks(&mut self) -> Vec<Option<SavedDisk>> {
        let Some(unit) = self.machine.as_mut().and_then(Machine::disk_unit) else {
            return Vec::new();
        };
        (0..unit.drive_count())
            .map(|drive| {
                let path = self.disk_paths[drive].clone()?;
                let is_write_protected = unit.drive(drive)?.is_write_protected();
                Some(SavedDisk { path, is_write_protected })
            })
            .collect()
    }

    /// Saves the changes to the disks and the tape to their images once writing has paused, or at once if `is_urgent`.
    fn save_changes(&mut self, is_urgent: bool) {
        self.last_autosave_check = Instant::now();
        let mut errors: Vec<_> = self.cassette.save_changes(is_urgent).err().into_iter().collect();
        if let Some(unit) = self.machine.as_mut().and_then(Machine::disk_unit) {
            for (index, path) in self.disk_paths.iter().enumerate() {
                let Some(path) = path.as_ref().filter(|path| disks::can_save(path)) else {
                    continue;
                };
                let Some(drive) = unit.drive(index) else { continue };
                let autosave = &mut self.disk_autosaves[index];
                let is_due = autosave.is_due(drive.is_modified(), is_urgent);
                drive.clear_modified();
                if let Some(disk) = drive.disk().filter(|_| is_due) {
                    let result = disks::write(path, disk);
                    autosave.set_saved(result.is_ok());
                    errors.extend(result.err());
                }
            }
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
    }

    /// Inserts the disk of an image in a drive of the disk unit.
    fn open_disk(&mut self, drive: usize, path: &std::path::Path) {
        self.save_changes(true);
        let Some(unit) = self.machine.as_mut().and_then(Machine::disk_unit) else {
            self.error =
                Some("A disk can only be inserted once the disk unit is connected.".to_string());
            return;
        };
        let Some(drive_state) = unit.drive(drive) else {
            self.error = Some(format!("The disk unit has no drive {}.", drive + 1));
            return;
        };
        // Each drive would save its own changes over those of the other one.
        let other = self.disk_paths.iter().position(|other| other.as_deref() == Some(path));
        if let Some(other) = other.filter(|other| *other != drive) {
            self.error = Some(format!("{} is in drive {}.", path.display(), other + 1));
            return;
        }
        match disks::read(path) {
            Ok(disk) => {
                drive_state.insert(disk);
                self.disk_paths[drive] = Some(path.into());
                self.disk_autosaves[drive] = Autosave::default();
                self.is_disk_window_open = true;
            }
            Err(error) => self.error = Some(files::unusable(path, error)),
        }
    }

    /// Puts the tape of an image in the cassette recorder, which is connected if it was not.
    fn open_tape(&mut self, path: &std::path::Path) {
        self.save_changes(true);
        match self.cassette.open(path) {
            Ok(()) => {
                self.has_cassette = true;
                self.is_cassette_window_open = true;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Saves the state of the machine in a file that the user selects.
    fn save_state(&mut self, frame: &eframe::Frame) {
        let dialog = rfd::FileDialog::new().set_title("Save the state of the machine");
        let dialog = dialog.add_filter("State", &[STATE_EXTENSION]).set_parent(frame);
        let Some(path) = dialog.set_file_name("machine.state").save_file() else { return };
        let Some(machine) = &mut self.machine else { return };
        if let Err(error) = files::write(&path, &machine.save_state()) {
            self.error = Some(error);
        }
    }

    /// Restores the state of the machine from a file. The peripherals that the state has are connected.
    fn load_state(&mut self, path: &std::path::Path) {
        self.save_changes(true);
        let Some(machine) = &mut self.machine else {
            self.error =
                Some("A state can only be loaded once the ROM images are open.".to_string());
            return;
        };
        match files::read(path, |state| machine.load_state(state)) {
            Ok(()) => {
                let configuration = machine.printer_configuration(PrinterPort::Machine);
                self.has_printer = configuration.is_some();
                self.printer = configuration.unwrap_or(self.printer);
                // The disks of the state come without the names of their images.
                self.has_disk_unit = machine.disk_unit().is_some();
                if let Some(unit) = machine.disk_unit() {
                    (self.disk_unit_model, self.has_disk_unit_expansion) =
                        (unit.model(), unit.has_expansion());
                }
                let configuration = machine.printer_configuration(PrinterPort::DiskUnit);
                self.has_disk_unit_printer = configuration.is_some();
                self.disk_unit_printer = configuration.unwrap_or(self.disk_unit_printer);
                self.disk_paths = Default::default();
                self.disk_autosaves = Default::default();
                // The state has the sample rate of the host that saved it.
                if let Some(audio) = &self.audio {
                    machine.set_sample_rate(audio.sample_rate());
                }
                self.is_paused = false;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Opens ROM images, then starts the machine again with them. It is not affected if none of them are valid.
    /// Tape images among them go to the cassette recorder instead, disk images to the drives of the disk unit, from
    /// the first one, and a state is restored once the machine has started.
    fn open_roms(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let mut errors = Vec::new();
        let mut is_changed = false;
        let mut state = None;
        let mut disks = Vec::new();
        for path in paths {
            if Cassette::is_image(&path) {
                self.open_tape(&path);
                continue;
            }
            if disks::is_image(&path) {
                disks.push(path);
                continue;
            }
            if files::has_extension(&path, STATE_EXTENSION) {
                state = Some(path);
                continue;
            }
            match self.roms.open(&path, None) {
                Ok(()) => is_changed = true,
                Err(error) => errors.push(error),
            }
        }

        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
        if is_changed {
            self.power_on();
        }
        let drives =
            self.machine.as_mut().and_then(Machine::disk_unit).map_or(0, |unit| unit.drive_count());
        for (drive, path) in disks.iter().take(drives).enumerate() {
            self.open_disk(drive, path);
        }
        if let Some(state) = state {
            self.load_state(&state);
        }
    }

    /// Opens the Settings window with the current settings, or brings it to the front.
    fn open_settings(&mut self, ctx: &Context) {
        if self.settings_draft.is_some() {
            focus_window(ctx, "Settings");
            return;
        }
        let path = |kind| self.roms.path(kind).map(|path| path.display().to_string());
        self.settings_draft = Some(SettingsDraft {
            rom_paths: Kind::ALL.map(|kind| path(kind).unwrap_or_default()),
            ram: self.configuration.ram,
            expansion: ExpansionChoice::of(self.configuration.expansion),
            has_printer: self.has_printer,
            printer: self.printer,
            has_cassette: self.has_cassette,
            has_disk_unit: self.has_disk_unit,
            disk_unit_model: self.disk_unit_model,
            has_disk_unit_expansion: self.has_disk_unit_expansion,
            has_disk_unit_printer: self.has_disk_unit_printer,
            disk_unit_printer: self.disk_unit_printer,
        });
    }

    /// Applies the settings that the user has accepted. The machine starts again if a ROM image or its memory has
    /// changed. Returns whether all of them could be applied.
    fn apply_settings(&mut self, draft: &SettingsDraft) -> bool {
        let mut errors = Vec::new();
        let mut is_changed = false;
        for (kind, path) in Kind::ALL.into_iter().zip(&draft.rom_paths) {
            let path = std::path::Path::new(path.trim());
            if self.roms.path(kind) == Some(path) {
                continue;
            }
            // An empty field removes the image.
            if path.as_os_str().is_empty() {
                is_changed |= self.roms.path(kind).is_some();
                self.roms.close(kind);
                continue;
            }
            match self.roms.open(path, Some(kind)) {
                Ok(()) => is_changed = true,
                Err(error) => errors.push(error),
            }
        }
        let expansion = draft.expansion.expansion();
        is_changed |=
            draft.ram != self.configuration.ram || expansion != self.configuration.expansion;
        self.configuration.ram = draft.ram;
        self.configuration.expansion = expansion;
        if is_changed {
            self.power_on();
        }

        (self.has_printer, self.has_cassette) = (draft.has_printer, draft.has_cassette);
        (self.has_disk_unit, self.has_disk_unit_printer) =
            (draft.has_disk_unit, draft.has_disk_unit_printer);
        (self.disk_unit_model, self.has_disk_unit_expansion) =
            (draft.disk_unit_model, draft.has_disk_unit_expansion);
        (self.printer, self.disk_unit_printer) = (draft.printer, draft.disk_unit_printer);
        self.connect_peripherals();

        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
        errors.is_empty()
    }

    /// Shows the button that opens the window of a printer, if it is connected.
    fn show_printer_button(&mut self, ui: &mut Ui, port: PrinterPort) {
        ui.add_enabled_ui(self.is_printer_connected(port), |ui| {
            if ui.button(port.show_label()).clicked() {
                focus_window(ui.ctx(), port.title());
                self.printouts[port as usize].is_window_open = true;
            }
        });
    }

    /// Returns whether the expansion unit has a port for a disk unit, which they all do.
    fn has_disk_port(&self) -> bool {
        self.configuration.expansion.is_some()
    }

    /// Powers the machine off for a short while, as when its switch is flipped off and on. The picture goes away and
    /// the power lamp goes out in the meantime.
    fn power_off(&mut self) {
        /// How long the machine stays off.
        const DURATION: std::time::Duration = std::time::Duration::from_millis(300);

        self.power_on_time = Some(Instant::now() + DURATION);
        self.is_paused = false;
        let black = ColorImage::filled([Monitor::WIDTH, Monitor::HEIGHT], Color32::BLACK);
        self.texture.set(black, TextureOptions::NEAREST);
    }

    /// Starts the machine from its initial state. The disk unit has a power supply of its own, so that it stays as it
    /// is, with its disks.
    fn power_on(&mut self) {
        let disk_unit = self.machine.as_mut().and_then(Machine::take_disk_unit);
        self.machine = Machine::new(&self.roms, self.configuration, Instant::now());
        if let (Some(machine), Some(unit)) = (&mut self.machine, disk_unit) {
            machine.connect_disk_unit(unit);
        }
        if let Some((_, characters)) = self.roms.contents() {
            self.keycaps.set_characters(characters);
            self.layout_keycaps.set_characters(characters);
        }
        if let (Some(machine), Some(audio)) = (&mut self.machine, &self.audio) {
            machine.set_sample_rate(audio.sample_rate());
        }
        self.connect_peripherals();
    }

    /// Connects the peripherals that the user has chosen to the machine, and disconnects the others.
    fn connect_peripherals(&mut self) {
        self.save_changes(true);
        let firmware = self.roms.disk_unit().filter(|_| self.has_disk_unit && self.has_disk_port());
        let Some(machine) = &mut self.machine else { return };
        machine.set_printer(self.has_printer.then_some(self.printer));
        machine.set_disk_unit(firmware, self.disk_unit_model, self.has_disk_unit_expansion);
        machine.set_disk_unit_printer(self.has_disk_unit_printer.then_some(self.disk_unit_printer));
        if machine.disk_unit().is_none() {
            self.disk_paths = Default::default();
            self.disk_autosaves = Default::default();
        }
        self.is_paused = false;
    }

    /// Displays the picture of the machine.
    fn update_texture(&mut self) {
        let Some(machine) = &self.machine else { return };
        // The colors of the monitor for each color of the picture, whose bits are green, red and blue from the highest.
        // The monochrome output has a level of gray for each of them, which is shown as is, since the voltage of a video
        // signal and the values of the pixels of the host follow about the same curve.
        let colors: [Color32; 8] = std::array::from_fn(|color| {
            let color = color as u8;
            if self.crt.monitor.is_some_and(crate::crt::Model::is_monochrome) {
                Color32::from_gray((monochrome_level(color) * 255.0).round() as u8)
            } else {
                let level = |bit: u8| if color >> bit & 1 != 0 { 0xFF } else { 0x00 };
                Color32::from_rgb(level(1), level(2), level(0))
            }
        });
        let pixels = machine.picture().iter().map(|color| colors[usize::from(color & 0b111)]);
        let image = ColorImage::new([Monitor::WIDTH, Monitor::HEIGHT], pixels.collect());
        // Dots cannot all have the same size unless they take up a whole number of pixels, so they are blended with
        // each other otherwise.
        let is_sharp = !self.is_aspect_corrected && self.picture_scale.fract() == 0.0;
        let options = if is_sharp { TextureOptions::NEAREST } else { TextureOptions::LINEAR };
        self.texture.set(image, options);
    }

    fn show_menu(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("Machine", |ui| {
                if ui.button("Settings…").clicked() {
                    self.open_settings(ui.ctx());
                }
                ui.separator();
                ui.add_enabled_ui(self.machine.is_some(), |ui| {
                    ui.checkbox(&mut self.is_paused, "Pause");
                    ui.checkbox(&mut self.is_turbo, "Turbo");
                    if ui.button("Reset").clicked() {
                        self.machine.iter_mut().for_each(Machine::reset);
                    }
                    if ui.button("Hard reset").clicked() {
                        self.power_off();
                    }
                    ui.separator();
                    if ui.button("Save state…").clicked() {
                        self.save_state(frame);
                    }
                    if ui.button("Load state…").clicked() {
                        let dialog =
                            rfd::FileDialog::new().set_title("Load a state of the machine");
                        let dialog =
                            dialog.add_filter("State", &[STATE_EXTENSION]).set_parent(frame);
                        if let Some(path) = dialog.pick_file() {
                            self.load_state(&path);
                        }
                    }
                });
                ui.add_enabled_ui(self.audio.is_some(), |ui| {
                    let mut has_sound = self.audio.is_some() && !self.is_muted;
                    if ui.checkbox(&mut has_sound, "Sound").changed() {
                        self.is_muted = !has_sound;
                    }
                });
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            });

            ui.menu_button("View", |ui| {
                for scale in 1..=3 {
                    if ui.button(format!("Size {scale}×")).clicked() {
                        self.resize_window(ui.ctx(), scale as f32);
                    }
                }
                ui.separator();
                let (mut is_aspect_corrected, has_keycaps) = self.next_layout();
                if ui.checkbox(&mut is_aspect_corrected, "Aspect ratio correction").changed() {
                    self.set_layout(ui.ctx(), is_aspect_corrected, has_keycaps);
                }
                ui.menu_button("Monitor", |ui| {
                    let monitor = self.crt.monitor;
                    ui.radio_value(&mut self.crt.monitor, None, "Direct output");
                    for model in crate::crt::Model::ALL {
                        ui.radio_value(&mut self.crt.monitor, Some(model), model.to_string());
                    }
                    if self.crt.monitor != monitor {
                        self.update_texture();
                    }
                });
                let shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::NONE,
                    FULL_SCREEN_KEY,
                ));
                if ui.add(egui::Button::new("Full screen").shortcut_text(shortcut)).clicked() {
                    toggle_full_screen(ui.ctx());
                }
            });

            ui.menu_button("Peripherals", |ui| {
                // The windows are listed in the order of the peripherals in the settings.
                self.show_printer_button(ui, PrinterPort::Machine);
                ui.add_enabled_ui(self.has_cassette, |ui| {
                    if ui.button("Show the cassette recorder…").clicked() {
                        focus_window(ui.ctx(), "Cassette recorder");
                        self.is_cassette_window_open = true;
                    }
                });
                let has_disk_unit = self.machine.as_mut().and_then(Machine::disk_unit).is_some();
                ui.add_enabled_ui(has_disk_unit, |ui| {
                    if ui.button("Show the disk unit…").clicked() {
                        focus_window(ui.ctx(), "Disk unit");
                        self.is_disk_window_open = true;
                    }
                });
                self.show_printer_button(ui, PrinterPort::DiskUnit);
                ui.add_enabled_ui(self.machine.is_some(), |ui| {
                    if ui.button("Show the serial ports…").clicked() {
                        focus_window(ui.ctx(), "Serial ports");
                        self.is_serial_window_open = true;
                    }
                });
            });

            ui.menu_button("Keyboard", |ui| {
                ui.checkbox(&mut self.keyboard.borrow_mut().is_kana_locked, "KANA");
                let (is_aspect_corrected, mut has_keycaps) = self.next_layout();
                if ui.checkbox(&mut has_keycaps, "Show the keyboard").changed() {
                    self.set_layout(ui.ctx(), is_aspect_corrected, has_keycaps);
                }
                ui.add_enabled_ui(self.machine.is_some(), |ui| {
                    if ui.button("Layout…").clicked() {
                        focus_window(ui.ctx(), "Keyboard layout");
                        self.is_layout_window_open = true;
                    }
                });
            });
        });
    }

    /// Resizes the window to fit the picture, whose size is multiplied by the given factor.
    fn resize_window(&self, ctx: &Context, scale: f32) {
        let (is_aspect_corrected, has_keycaps) = self.next_layout();
        let width = PICTURE_SIZE.x * scale / ctx.pixels_per_point();
        let height =
            width * content_proportions(is_aspect_corrected, has_keycaps) + self.menu_height;
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(width, height)));
    }

    /// Returns whether the picture is stretched and whether the keyboard is shown, once the change that is under way
    /// is done.
    fn next_layout(&self) -> (bool, bool) {
        let current = (self.is_aspect_corrected, self.has_keycaps);
        self.pending_layout.map_or(current, |(is_aspect_corrected, has_keycaps, ..)| {
            (is_aspect_corrected, has_keycaps)
        })
    }

    /// Changes the proportions of the picture and the presence of the keyboard, and resizes the window so that the
    /// picture keeps its width. The change waits for the window to have its new size.
    fn set_layout(&mut self, ctx: &Context, is_aspect_corrected: bool, has_keycaps: bool) {
        self.pending_layout = Some((is_aspect_corrected, has_keycaps, window_size(ctx), 0));
        self.resize_window(ctx, self.picture_scale);
    }

    /// Carries out a change of layout once the window has been resized for it. A window that cannot be resized, such
    /// as a maximized one, only makes it wait for a few frames.
    fn update_layout(&mut self, ctx: &Context) {
        const MAX_FRAMES: u8 = 5;

        let Some((is_aspect_corrected, has_keycaps, size, frames)) = &mut self.pending_layout
        else {
            return;
        };
        *frames += 1;
        if size.is_none() || window_size(ctx) != *size || *frames > MAX_FRAMES {
            (self.is_aspect_corrected, self.has_keycaps) = (*is_aspect_corrected, *has_keycaps);
            self.pending_layout = None;
            self.update_texture();
        }
    }

    /// Shows the picture at the center of the window, as large as it can be.
    fn show_picture(&mut self, ui: &mut Ui) {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let area = ui.available_rect_before_wrap();
        let size = fit_picture(area.size() * pixels_per_point, self.is_aspect_corrected);
        self.picture_scale = size.x / PICTURE_SIZE.x;
        // Pixels are blurry if the picture is not aligned with those of the host.
        let corner = ((area.center() * pixels_per_point).to_vec2() - size / 2.0).round();
        let picture = Rect::from_min_size(corner.to_pos2(), size) / pixels_per_point;

        if !self.crt.paint(ui.painter(), picture, self.texture.id()) {
            let texture_area = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(self.texture.id(), picture, texture_area, Color32::WHITE);
        }
    }

    /// Asks for the ROM images that are missing.
    fn show_missing_roms(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 3.0);
            ui.heading("The ROM images of the PC-8001 are not set");
            ui.add_space(12.0);
            if ui.button("Settings…").clicked() {
                self.open_settings(ui.ctx());
            }
        });
    }

    /// Shows the settings of the machine, which are its ROM images and its peripherals. They apply once the user
    /// accepts them.
    fn show_settings_window(&mut self, ctx: &Context) {
        let Some(mut draft) = self.settings_draft.take() else { return };
        let (mut is_accepted, mut is_cancelled) = (false, false);
        let (size, min_size) = (vec2(560.0, 560.0), vec2(400.0, 160.0));
        let mut is_open = self.show_window(ctx, "Settings", size, min_size, true, |_, ui| {
            // The buttons stay in the bottom right corner, in the margins of the window, and the settings scroll
            // above them when the window is too small for all of them.
            let buttons =
                egui::Panel::bottom("buttons").frame(egui::Frame::NONE).show_separator_line(false);
            buttons.show(ui, |ui| {
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    is_cancelled = ui.button("Cancel").clicked();
                    is_accepted = ui.button("OK").clicked();
                });
            });
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.heading("ROM images");
                for (kind, path) in Kind::ALL.into_iter().zip(&mut draft.rom_paths) {
                    ui.add_space(12.0);
                    ui.label(kind.description());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let width = ui.available_width() - 90.0;
                        ui.add(egui::TextEdit::singleline(path).desired_width(width));
                        if ui.button("Browse…").clicked() {
                            let title = format!("Choose the {}", kind.description());
                            // The dialog is not attached to the main window, which would come in front of this one.
                            let mut dialog = rfd::FileDialog::new().set_title(title);
                            // The dialog starts where the current image is.
                            let directory = std::path::Path::new(path.trim()).parent();
                            if let Some(directory) =
                                directory.filter(|directory| directory.is_dir())
                            {
                                dialog = dialog.set_directory(directory);
                            }
                            if let Some(file) = dialog.pick_file() {
                                *path = file.display().to_string();
                            }
                            focus_window(ui.ctx(), "Settings");
                        }
                    });
                }

                ui.add_space(24.0);
                ui.heading("Memory");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut draft.ram, Ram::Kb16, "16 KB");
                    ui.radio_value(&mut draft.ram, Ram::Kb32, "32 KB");
                });

                ui.add_space(24.0);
                ui.heading("Expansion unit");
                ui.add_space(8.0);
                draft.expansion.show(ui);

                ui.add_space(24.0);
                ui.heading("Peripherals");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut draft.has_printer, "Printer");
                    ui.add_enabled_ui(draft.has_printer, |ui| {
                        configure_printer(ui, "printer", &mut draft.printer);
                    });
                });
                ui.checkbox(&mut draft.has_cassette, "Cassette recorder");
                // The disk unit needs an expansion unit and its firmware. It is shown unchecked without them, but keeps
                // its setting for when they are there.
                let missing = if draft.expansion.unit == ExpansionUnit::None {
                    Some("Needs an expansion unit")
                } else if draft.rom_paths[Kind::DiskUnit as usize].trim().is_empty() {
                    Some("Needs the disk unit ROM")
                } else {
                    None
                };
                ui.horizontal(|ui| match missing {
                    None => {
                        ui.checkbox(&mut draft.has_disk_unit, "Disk unit");
                    }
                    Some(reason) => {
                        ui.add_enabled(false, egui::Checkbox::new(&mut false, "Disk unit"));
                        ui.weak(reason);
                    }
                });
                ui.add_enabled_ui(missing.is_none() && draft.has_disk_unit, |ui| {
                    ui.indent("disk unit", |ui| {
                        let model = draft.disk_unit_model;
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("disk unit model")
                                .selected_text(model.name())
                                .show_ui(ui, |ui| {
                                    for model in Model::ALL {
                                        ui.selectable_value(
                                            &mut draft.disk_unit_model,
                                            model,
                                            model.name(),
                                        );
                                    }
                                });
                            ui.weak(disk_unit_drives(model));
                        });
                        ui.horizontal(|ui| {
                            let expansion = model.expansion_name();
                            ui.checkbox(&mut draft.has_disk_unit_expansion, expansion);
                            let added = model.drives(true) - model.drives(false);
                            ui.weak(if added == 1 {
                                "Adds a drive".into()
                            } else {
                                format!("Adds {added} drives")
                            });
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut draft.has_disk_unit_printer, "Printer");
                            ui.add_enabled_ui(draft.has_disk_unit_printer, |ui| {
                                let printer = &mut draft.disk_unit_printer;
                                configure_printer(ui, "disk unit printer", printer);
                            });
                            ui.weak("On the disk unit's port");
                        });
                    });
                });
            });
        });

        // The window stays open if a ROM image could not be used, so that the user can correct it.
        if is_cancelled || is_accepted && self.apply_settings(&draft) {
            is_open = false;
        }
        if is_open {
            self.settings_draft = Some(draft);
        } else {
            self.window_positions.remove("Settings");
        }
    }

    /// Returns the position and the size of a secondary window. It opens in the middle of the main window, at
    /// the size that it had when it was last open or at the given one, and only becomes visible a few frames later,
    /// once the host has placed it. The size stays the same while it is open, so that the host does not have to
    /// resize it again as the user does. It cannot be smaller than the given minimum, which its contents need.
    fn window_placement(
        &mut self,
        ctx: &Context,
        title: &'static str,
        size: Vec2,
        min_size: Vec2,
    ) -> Placement {
        let size = self.window_sizes.get(title).copied().unwrap_or(size).max(min_size);
        let Some(main_window) = ctx.input(|input| input.viewport().outer_rect) else {
            return Placement { position: None, is_visible: true, size, min_size };
        };
        let center = main_window.center() - size / 2.0;
        let (position, frames, size) =
            self.window_positions.entry(title).or_insert((center, 0, size));
        *frames = frames.saturating_add(1);
        Placement { position: Some(*position), is_visible: *frames > 2, size: *size, min_size }
    }

    /// Shows a secondary window, such as that of the settings, if `is_open`. Returns whether it is still open, as the
    /// user can close it.
    ///
    /// It has the given size when it first opens, and the size that the user last gave it afterwards. It cannot be
    /// smaller than `min_size`.
    fn show_window(
        &mut self,
        ctx: &Context,
        title: &'static str,
        size: Vec2,
        min_size: Vec2,
        mut is_open: bool,
        add_contents: impl FnOnce(&mut Self, &mut Ui),
    ) -> bool {
        if is_open {
            let placement = self.window_placement(ctx, title, size, min_size);
            let size = show_viewport(ctx, title, &placement, &mut is_open, |ui| {
                add_contents(self, ui);
            });
            if let Some(size) = size {
                self.window_sizes.insert(title.to_string(), size);
            }
        }
        if !is_open {
            self.window_positions.remove(title);
        }
        is_open
    }

    /// Shows the window in which the user changes the keys of the host that stand for those of the machine: a
    /// keyboard to choose a key from, the keys of the host that stand for it, and a button to undo all changes.
    fn show_layout_window(&mut self, ctx: &Context) {
        const SIZE: Vec2 = vec2(900.0, 420.0);

        let is_open = self.is_layout_window_open;
        let min_size = vec2(600.0, 300.0);
        let is_open =
            self.show_window(ctx, "Keyboard layout", SIZE, min_size, is_open, |app, ui| {
                let mut keyboard = app.keyboard.borrow_mut();
                egui::Panel::bottom("bindings").exact_size(96.0).show(ui, |ui| {
                    ui.add_space(8.0);
                    app.layout_keycaps.show_bindings(ui, &mut keyboard);
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
                        ui.add_space(8.0);
                        if ui.button("Reset to defaults").clicked() {
                            keyboard.set_bindings([]);
                        }
                    });
                });
                app.layout_keycaps.show(ui, &mut keyboard, true);
            });
        if !is_open {
            self.keyboard.borrow_mut().set_capturing(false);
        }
        self.is_layout_window_open = is_open;
    }

    /// Returns whether a printer is connected to a port.
    fn is_printer_connected(&mut self, port: PrinterPort) -> bool {
        match port {
            PrinterPort::Machine => self.has_printer,
            PrinterPort::DiskUnit => {
                self.machine.as_mut().is_some_and(Machine::has_disk_unit_printer)
            }
        }
    }

    /// Shows what a printer has printed, which can be saved or torn off.
    fn show_printer_window(&mut self, ctx: &Context, frame: &eframe::Frame, port: PrinterPort) {
        let title = port.title();
        let is_open =
            self.printouts[port as usize].is_window_open && self.is_printer_connected(port);
        // The window has about the proportions of a sheet of 8.5 by 11 inches under the buttons.
        const SIZE: Vec2 = vec2(440.0, 600.0);
        let min_size = vec2(300.0, 300.0);
        let is_open = self.show_window(ctx, title, SIZE, min_size, is_open, |app, ui| {
            ui.horizontal(|ui| {
                // The control panel: the SEL lamp, which is green while the printer is selected, and the switches.
                if let Some(machine) = &mut app.machine {
                    if let Some(is_selected) = machine.is_printer_selected(port) {
                        let (lamp, _) =
                            ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                        let color = if is_selected {
                            Color32::from_rgb(60, 220, 80)
                        } else {
                            Color32::from_rgb(20, 60, 25)
                        };
                        ui.painter().circle_filled(lamp.center(), 4.0, color);
                        let switches = [
                            ("SEL", PrinterSwitch::Select),
                            ("LF", PrinterSwitch::LineFeed),
                            ("TOF", PrinterSwitch::TopOfForm),
                        ];
                        for (label, switch) in switches {
                            if ui.button(label).clicked() {
                                machine.press_printer_switch(port, switch);
                            }
                        }
                        ui.separator();
                    }
                }
                ui.add_enabled_ui(!app.printouts[port as usize].paper.is_empty(), |ui| {
                    if ui.button("Save…").clicked() {
                        app.save_paper(frame, port);
                    }
                    if ui.button("Tear off").clicked() {
                        app.printouts[port as usize].paper.clear();
                    }
                });
            });
            ui.separator();
            // A whole sheet fits in the window, and the last one stays in view.
            let height = ui.available_height();
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
                app.printouts[port as usize].paper.show(ui, height);
            });
        });
        self.printouts[port as usize].is_window_open = is_open;
    }

    /// Shows the cassette recorder: its tape, its buttons and its counter.
    fn show_cassette_window(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let is_open = self.is_cassette_window_open && self.has_cassette;
        const SIZE: Vec2 = vec2(360.0, 110.0);
        let is_open = self.show_window(ctx, "Cassette recorder", SIZE, SIZE, is_open, |app, ui| {
            ui.horizontal(|ui| {
                let modified = if app.cassette.has_changes() { " *" } else { "" };
                ui.strong(format!("{}{modified}", app.cassette.name()));
                if ui.button("Open…").clicked() {
                    let dialog = rfd::FileDialog::new().set_title("Open a tape");
                    let dialog =
                        dialog.add_filter("Tape images and recordings", &cassette::EXTENSIONS);
                    if let Some(path) = dialog.set_parent(frame).pick_file() {
                        app.open_tape(&path);
                    }
                }
                if ui.button("Save as…").clicked() {
                    let dialog = rfd::FileDialog::new().set_title("Save the tape");
                    let dialog =
                        dialog.add_filter("T88 image", &["t88"]).add_filter("CMT image", &["cmt"]);
                    let dialog = dialog.add_filter("WAV recording", &["wav"]);
                    if let Some(path) =
                        dialog.set_file_name("tape.t88").set_parent(frame).save_file()
                    {
                        app.error = app.cassette.save(&path).err();
                    }
                }
                if ui.button("New tape").clicked() {
                    app.save_changes(true);
                    app.cassette.eject();
                }
            });
            ui.separator();

            ui.horizontal(|ui| {
                let recorder = &mut app.cassette.recorder;
                if ui.button("Rewind").clicked() {
                    recorder.rewind();
                }
                for (mode, label) in
                    [(Mode::Play, "Play"), (Mode::Record, "Record"), (Mode::Stop, "Stop")]
                {
                    if ui.selectable_label(recorder.mode() == mode, label).clicked() {
                        recorder.set_mode(mode);
                    }
                }
            });
            let (position, duration) = app.cassette.times();
            let time = |seconds: f64| format!("{}:{:02}", seconds as u64 / 60, seconds as u64 % 60);
            // The tape only moves while the machine lets the motor run, which N-BASIC does from the start until its
            // first cassette command ends, and then during each command.
            let is_motor_on = app.machine.as_ref().is_some_and(Machine::is_tape_motor_on);
            ui.horizontal(|ui| {
                ui.monospace(format!("{} / {}", time(position), time(duration)));
                ui.weak(if is_motor_on { "Motor on" } else { "Motor off" });
            });
        });
        self.is_cassette_window_open = is_open;
    }

    /// Shows the serial ports of the machine, each with its connection to another program and the buttons to make it
    /// and to close it.
    fn show_serial_window(&mut self, ctx: &Context) {
        const SIZE: Vec2 = vec2(640.0, 130.0);
        let is_open = self.is_serial_window_open;
        let min_size = vec2(480.0, 100.0);
        let is_open = self.show_window(ctx, "Serial ports", SIZE, min_size, is_open, |app, ui| {
            egui::Grid::new("serial ports").num_columns(5).spacing([8.0, 8.0]).show(ui, |ui| {
                for port in SerialPort::ALL {
                    if !app.machine.as_mut().is_some_and(|machine| machine.has_serial_port(port)) {
                        continue;
                    }
                    let connection = &mut app.serial_connections[port.index()];
                    let is_open = connection.is_open();
                    let settings = &mut connection.settings;
                    ui.label(port.to_string());
                    ui.add_enabled_ui(!is_open, |ui| {
                        let modes = [
                            (serial::Mode::Connect, "Connect to"),
                            (serial::Mode::Listen, "Listen on"),
                        ];
                        let selected = modes.iter().find(|(mode, _)| *mode == settings.mode);
                        egui::ComboBox::from_id_salt(("serial mode", port.index()))
                            .selected_text(selected.map_or("", |(_, label)| label))
                            .show_ui(ui, |ui| {
                                for (mode, label) in modes {
                                    ui.selectable_value(&mut settings.mode, mode, label);
                                }
                            });
                        let hint = match settings.mode {
                            serial::Mode::Connect => "host:port",
                            serial::Mode::Listen => "port",
                        };
                        let address = egui::TextEdit::singleline(&mut settings.address);
                        ui.add(address.hint_text(hint).desired_width(160.0));
                    });
                    let label = match (is_open, settings.mode) {
                        (true, _) => "Disconnect",
                        (false, serial::Mode::Connect) => "Connect",
                        (false, serial::Mode::Listen) => "Listen",
                    };
                    if ui.button(label).clicked() {
                        if is_open {
                            connection.close();
                            app.machine.iter_mut().for_each(|m| m.set_serial_link(port, false));
                        } else if let Err(error) = connection.open() {
                            app.error = Some(error);
                        }
                    }
                    ui.weak(connection.status());
                    ui.end_row();
                }
            });
        });
        self.is_serial_window_open = is_open;
    }

    /// Connects a link to each serial port while it has a connection, and passes the bytes of each one to the other. A
    /// link stays for as long as the machine has yet to receive the last bytes of a connection that is over. The
    /// connections of the ports that the machine does not have are closed.
    fn update_serial_ports(&mut self) {
        let Some(machine) = &mut self.machine else { return };
        let mut errors = Vec::new();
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
                errors.push(error);
                Vec::new()
            });
            let has_pending = machine.serial_link(port).is_some_and(|link| link.pending_len() > 0);
            machine.set_serial_link(port, connection.is_connected() || has_pending);
            if let Some(link) = machine.serial_link(port) {
                link.send(&received);
            }
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
    }

    /// Shows the drives of the disk unit: the disk in each one, with the buttons to open, save and eject it.
    fn show_disk_window(&mut self, ctx: &Context) {
        let drives =
            self.machine.as_mut().and_then(Machine::disk_unit).map_or(0, |unit| unit.drive_count());
        // The window is at least as high as its drives need.
        let min_size = vec2(420.0, 75.0 * drives.max(1) as f32);

        let is_open = self.is_disk_window_open;
        let is_open = self.show_window(ctx, "Disk unit", min_size, min_size, is_open, |app, ui| {
            for drive in 0..drives {
                if drive > 0 {
                    ui.separator();
                }
                let Some(unit) = app.machine.as_mut().and_then(Machine::disk_unit) else { return };
                let Some(drive_state) = unit.drive(drive) else { return };
                let name = match (&app.disk_paths[drive], drive_state.disk()) {
                    (_, None) => "No disk".to_string(),
                    (Some(path), Some(_)) => {
                        path.file_name().unwrap_or_default().to_string_lossy().into_owned()
                    }
                    (None, Some(_)) => "Disk".to_string(),
                };
                let has_changes =
                    drive_state.is_modified() || app.disk_autosaves[drive].has_changes();
                let modified = if has_changes { " *" } else { "" };
                let has_disk = drive_state.disk().is_some();
                let mut is_protected = drive_state.is_write_protected();
                let is_motor_on = drive_state.is_motor_on();

                let mut action = None;
                ui.horizontal(|ui| {
                    ui.label(format!("Drive {}", drive + 1));
                    ui.strong(format!("{name}{modified}"));
                    ui.weak(if is_motor_on { "Motor on" } else { "Motor off" });
                });
                ui.horizontal(|ui| {
                    if ui.button("Open…").clicked() {
                        action = Some(DiskAction::Open);
                    }
                    ui.add_enabled_ui(has_disk, |ui| {
                        if ui.button("Save as…").clicked() {
                            action = Some(DiskAction::Save);
                        }
                        if ui.button("Eject").clicked() {
                            action = Some(DiskAction::Eject);
                        }
                        if ui.checkbox(&mut is_protected, "Write-protected").changed() {
                            action = Some(DiskAction::Protect(is_protected));
                        }
                    });
                });
                if let Some(action) = action {
                    app.apply_disk_action(ui.ctx(), drive, action);
                }
            }
        });
        self.is_disk_window_open = is_open;
    }

    /// Carries out what the user asked of a drive. The dialogs are not attached to the main window, which would come
    /// in front of the window of the disk unit, and that window is brought back to the front after them.
    fn apply_disk_action(&mut self, ctx: &Context, drive: usize, action: DiskAction) {
        match action {
            DiskAction::Open => {
                let dialog = rfd::FileDialog::new().set_title("Open a disk image");
                let path = dialog.add_filter("Disk images", &disks::EXTENSIONS).pick_file();
                focus_window(ctx, "Disk unit");
                if let Some(path) = path {
                    self.open_disk(drive, &path);
                }
            }
            DiskAction::Save => {
                let name = disks::saved_name(self.disk_paths[drive].as_deref());
                let dialog = rfd::FileDialog::new().set_title("Save the disk as an image");
                let dialog = dialog.add_filter("D88 image", &[disks::SAVED_EXTENSION]);
                let path = dialog.set_file_name(name.to_string_lossy()).save_file();
                focus_window(ctx, "Disk unit");
                let Some(path) = path else { return };
                let Some(unit) = self.machine.as_mut().and_then(Machine::disk_unit) else { return };
                let Some(drive_state) = unit.drive(drive) else { return };
                let Some(disk) = drive_state.disk() else { return };
                match disks::write(&path, disk) {
                    Ok(()) => {
                        drive_state.clear_modified();
                        self.disk_paths[drive] = Some(path);
                        self.disk_autosaves[drive] = Autosave::default();
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            DiskAction::Eject => {
                self.save_changes(true);
                if let Some(drive) = self
                    .machine
                    .as_mut()
                    .and_then(Machine::disk_unit)
                    .and_then(|unit| unit.drive(drive))
                {
                    drive.eject();
                }
                self.disk_paths[drive] = None;
                self.disk_autosaves[drive] = Autosave::default();
            }
            DiskAction::Protect(is_protected) => {
                if let Some(drive) = self
                    .machine
                    .as_mut()
                    .and_then(Machine::disk_unit)
                    .and_then(|unit| unit.drive(drive))
                {
                    drive.set_write_protected(is_protected);
                }
            }
        }
    }

    /// Saves what a printer has printed as a PDF document that the user selects.
    fn save_paper(&mut self, frame: &eframe::Frame, port: PrinterPort) {
        let dialog = rfd::FileDialog::new().set_title("Save what was printed").set_parent(frame);
        let dialog = dialog.add_filter("PDF document", &["pdf"]).set_file_name("printer.pdf");
        let Some(path) = dialog.save_file() else { return };
        if let Err(error) = files::write(&path, &self.printouts[port as usize].paper.pdf()) {
            self.error = Some(error);
        }
    }

    fn show_error(&mut self, ctx: &Context) {
        let Some(error) = &self.error else { return };
        let is_closed = egui::Modal::new(egui::Id::unique("error")).show(ctx, |ui| {
            ui.label(error);
            ui.add_space(8.0);
            ui.vertical_centered(|ui| ui.button("Close").clicked()).inner
        });
        if is_closed.inner || is_closed.should_close() {
            self.error = None;
        }
    }
}

impl eframe::App for App {
    /// Runs the machine. This is also called while the window is hidden.
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        /// How long writing to a disk or a tape has to pause for its changes to be saved.
        const AUTOSAVE_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);
        if self.last_autosave_check.elapsed() >= AUTOSAVE_PAUSE {
            self.save_changes(self.is_paused);
        }

        if let Some(time) = self.power_on_time {
            if Instant::now() < time {
                // The machine is off: time goes by without it.
                self.machine.iter_mut().for_each(|machine| machine.pause_until(Instant::now()));
                ctx.request_repaint();
                return;
            }
            self.power_on_time = None;
            self.power_on();
        }

        // The Settings window has text to type in, so the keyboard is its own while it is open.
        let is_interface_active =
            self.error.is_some() || ctx.any_popup_open() || self.settings_draft.is_some();
        let mut keyboard = self.keyboard.borrow_mut();
        keyboard.set_connected(self.machine.is_some() && !is_interface_active);

        let Some(machine) = &mut self.machine else { return };
        machine.set_keyboard(keyboard.state(self.keycaps.pressed()));
        drop(keyboard);

        let now = Instant::now();
        if self.is_paused {
            machine.pause_until(now);
            return;
        }
        let recorder = self.has_cassette.then_some(&mut self.cassette.recorder);
        let is_updated = if self.is_turbo {
            machine.run_turbo(recorder);
            true
        } else {
            machine.run_until(now, recorder)
        };
        // The speaker keeps what it has played, which has to be taken from it whether it is heard or not.
        for port in PrinterPort::ALL {
            let printout = &mut self.printouts[port as usize];
            let marks = machine.take_printed(port);
            if !marks.is_empty() {
                // The window of a printer opens when it begins to print, but stays closed if the user closes it while
                // it prints.
                let is_beginning = printout.last_print.is_none_or(|time| now - time > PRINT_PAUSE);
                printout.is_window_open |= is_beginning;
                printout.last_print = Some(now);
            }
            printout.paper.extend(marks);
        }
        let samples = machine.take_samples();
        if let Some(audio) = self.audio.as_mut().filter(|_| !self.is_muted) {
            audio.play(&samples, self.is_turbo);
        }
        if is_updated {
            self.update_texture();
        }
        self.update_serial_ports();
        ctx.request_repaint();
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let dropped_files = ui.input(|input| input.raw.dropped_files.clone());
        if !dropped_files.is_empty() {
            self.open_roms(dropped_files.into_iter().map(|file| file.path().into()));
        }
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, FULL_SCREEN_KEY)) {
            toggle_full_screen(ui.ctx());
        }

        self.update_layout(ui.ctx());
        if !is_full_screen(ui.ctx()) {
            let menu = egui::Panel::top("menu").show(ui, |ui| self.show_menu(ui, frame));
            self.menu_height = menu.response.rect.height();
        }
        if self.has_keycaps && self.machine.is_some() && !is_full_screen(ui.ctx()) {
            // The keyboard is as wide as the picture, and both are as large as the window lets them be.
            let available = ui.available_size();
            let proportions = content_proportions(self.is_aspect_corrected, true);
            let width = available.x.min(available.y / proportions);
            let height = width * Keycaps::PROPORTIONS;
            let frame = egui::Frame::new();
            egui::Panel::bottom("keyboard").exact_size(height).frame(frame).show(ui, |ui| {
                let mut keyboard = self.keyboard.borrow_mut();
                self.keycaps.is_powered = self.power_on_time.is_none();
                self.keycaps.show(ui, &mut keyboard, false);
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(
            ui,
            |ui| {
                if self.machine.is_some() {
                    self.show_picture(ui);
                } else {
                    self.show_missing_roms(ui);
                }
            },
        );
        self.show_settings_window(ui.ctx());
        self.show_layout_window(ui.ctx());
        for port in PrinterPort::ALL {
            self.show_printer_window(ui.ctx(), frame, port);
        }
        self.show_cassette_window(ui.ctx(), frame);
        self.show_disk_window(ui.ctx());
        self.show_serial_window(ui.ctx());
        self.show_error(ui.ctx());
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let settings = Settings {
            roms: self.roms.paths().map(Into::into).collect(),
            is_aspect_corrected: self.is_aspect_corrected,
            monitor: self.crt.monitor,
            is_muted: self.is_muted,
            has_printer: self.has_printer,
            printer: self.printer,
            has_cassette: self.has_cassette,
            has_32_kb: self.configuration.ram == Ram::Kb32,
            expansion: ExpansionChoice::of(self.configuration.expansion),
            has_disk_unit: self.has_disk_unit,
            has_disk_unit_printer: self.has_disk_unit_printer,
            disk_unit_printer: self.disk_unit_printer,
            disk_unit_rom: self.roms.path(Kind::DiskUnit).map(Into::into),
            expansion_rom: self.roms.path(Kind::ExpansionRom).map(Into::into),
            pc8011_proms: self.roms.path(Kind::Pc8011Proms).map(Into::into),
            pc8012_prom: self.roms.path(Kind::Pc8012Prom).map(Into::into),
            disk_unit_model: self.disk_unit_model,
            has_disk_unit_expansion: self.has_disk_unit_expansion,
            disks: self.saved_disks(),
            serial_connections: self
                .serial_connections
                .each_ref()
                .map(|connection| connection.settings.clone()),
            has_keycaps: self.has_keycaps,
            key_bindings: self.keyboard.borrow().bindings(),
            window_sizes: self
                .window_sizes
                .iter()
                .map(|(title, size)| (title.clone(), [size.x, size.y]))
                .collect(),
        };
        eframe::set_value(storage, eframe::APP_KEY, &settings);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.save_changes(true);
        if let Some(gl) = gl {
            self.crt.destroy(gl);
        }
    }
}

/// The position and the size of a secondary window.
struct Placement {
    position: Option<egui::Pos2>,
    /// Whether it is shown yet.
    is_visible: bool,
    size: Vec2,
    min_size: Vec2,
}

/// What the user asks of a drive of the disk unit.
#[derive(Clone, Copy)]
enum DiskAction {
    Open,
    Save,
    Eject,
    Protect(bool),
}

/// Shows a choice of the model of a printer and of its country. Another model comes with the country that NEC sets it
/// for.
fn configure_printer(ui: &mut Ui, id: &str, configuration: &mut printer::Configuration) {
    let model = configuration.model;
    egui::ComboBox::from_id_salt((id, "model")).selected_text(model.to_string()).show_ui(
        ui,
        |ui| {
            for choice in printer::Model::ALL {
                if ui.selectable_label(choice == model, choice.to_string()).clicked()
                    && choice != model
                {
                    *configuration = choice.into();
                }
            }
        },
    );
    ui.label("Country");
    egui::ComboBox::from_id_salt((id, "country"))
        .selected_text(configuration.country.to_string())
        .width(0.0)
        .show_ui(ui, |ui| {
            for choice in Country::ALL {
                ui.selectable_value(&mut configuration.country, choice, choice.to_string());
            }
        });
}

/// Returns the drives of a model of disk unit (see [`Model`]).
fn disk_unit_drives(model: Model) -> &'static str {
    match model {
        Model::Pc8031 | Model::Pc8031_1W => "2 drives, 1 side, 35 tracks",
        Model::Pc8031_1V => "1 drive, 1 side, 35 tracks",
        Model::Pc8031_2W => "2 drives, 2 sides, 40 tracks",
    }
}

/// Shows a window of its own beside the main one, until the user closes it. Where the host cannot open one, it is
/// shown inside the main window instead. Returns the size that the window has, if the host tells it.
fn show_viewport(
    ctx: &Context,
    title: &str,
    placement: &Placement,
    is_open: &mut bool,
    add_contents: impl FnOnce(&mut Ui),
) -> Option<Vec2> {
    let id = egui::ViewportId::from_hash_of(title);
    let builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(placement.size)
        .with_min_inner_size(placement.min_size);
    let mut builder = builder.with_visible(placement.is_visible);
    if let Some(position) = placement.position {
        builder = builder.with_position(position);
    }
    let mut add_contents = Some(add_contents);
    ctx.show_viewport_immediate(id, builder, |ui, _| {
        *is_open &= !ui.input(|input| input.viewport().close_requested());
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(add_contents) = add_contents.take() {
                add_contents(ui);
            }
        });
        ui.input(|input| input.viewport().inner_rect).map(|rect| rect.size())
    })
}

/// Brings a secondary window to the front, if it is open.
fn focus_window(ctx: &Context, title: &str) {
    ctx.send_viewport_cmd_to(egui::ViewportId::from_hash_of(title), ViewportCommand::Focus);
}

fn is_full_screen(ctx: &Context) -> bool {
    ctx.input(|input| input.viewport().fullscreen.unwrap_or_default())
}

fn toggle_full_screen(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!is_full_screen(ctx)));
}

/// Returns the size of the window, if the host tells it.
fn window_size(ctx: &Context) -> Option<Vec2> {
    ctx.input(|input| input.viewport().inner_rect.map(|rect| rect.size()))
}

/// Returns the height of the picture, and of the keyboard if it is shown, for a width of 1.
fn content_proportions(is_aspect_corrected: bool, has_keycaps: bool) -> f32 {
    let stretch = if is_aspect_corrected { STRETCH } else { 1.0 };
    let keycaps = if has_keycaps { Keycaps::PROPORTIONS } else { 0.0 };
    PICTURE_SIZE.y / PICTURE_SIZE.x * stretch + keycaps
}

/// Returns the largest size of the picture that fits in the given one with its proportions, in pixels.
fn fit_picture(available: Vec2, is_aspect_corrected: bool) -> Vec2 {
    let size = PICTURE_SIZE * vec2(1.0, if is_aspect_corrected { STRETCH } else { 1.0 });
    size * (available / size).min_elem()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roms::N_BASIC_SIZE;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use hacchi::disk::Drive;
    use hacchi::pc8001::CHARACTER_ROM_SIZE;
    use std::io::Write;
    use tempfile::NamedTempFile;

    /// Returns a temporary ROM image of the given size, whose contents are blank.
    fn rom_image(size: usize) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(&vec![0; size]).unwrap();
        file
    }

    /// Returns a window that opens ROM images of the given sizes.
    fn window(rom_sizes: &[usize]) -> Harness<'static, App> {
        let roms: Vec<_> = rom_sizes.iter().map(|size| rom_image(*size)).collect();
        let paths = roms.iter().map(|rom| rom.path().into()).collect();
        Harness::builder()
            .with_size(DEFAULT_SIZE)
            .build_eframe(|context| App::new(context, Rc::default(), None, paths))
    }

    /// Opens a ROM image of the given size in an existing window.
    fn open_rom(window: &mut Harness<App>, size: usize) {
        window.state_mut().open_roms([rom_image(size).path().into()]);
        window.run_steps(5);
    }

    /// Clicks on a widget, then waits for the window to change.
    fn click(window: &mut Harness<App>, label: &str) {
        window.get_by_label(label).click();
        window.run_steps(5);
    }

    #[test]
    fn picture_size() {
        assert_eq!(vec2(1440.0, 896.0), fit_picture(vec2(1440.0, 1300.0), false));
        assert_eq!(vec2(1080.0, 672.0), fit_picture(vec2(3000.0, 672.0), false));
        assert_eq!(vec2(360.0, 224.0), fit_picture(vec2(360.0, 1000.0), false));
        // Dots are 7/3 as high as they are wide.
        let stretched = fit_picture(vec2(1080.0, 2000.0), true);
        assert_eq!(1080.0, stretched.x);
        assert!((stretched.y - 1080.0 * 224.0 / 720.0 * 7.0 / 3.0).abs() < 0.01);
    }

    /// A window opens with the size that it had when it was last open, or with its own otherwise, but never smaller
    /// than its minimum.
    #[test]
    fn window_sizes() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        let ctx = egui::Context::default();
        let placement =
            window.state_mut().window_placement(&ctx, "Printer", vec2(440.0, 600.0), Vec2::ZERO);
        assert_eq!(vec2(440.0, 600.0), placement.size);
        window.state_mut().window_sizes.insert("Printer".to_string(), vec2(300.0, 400.0));
        let placement =
            window.state_mut().window_placement(&ctx, "Printer", vec2(440.0, 600.0), Vec2::ZERO);
        assert_eq!(vec2(300.0, 400.0), placement.size);
        // A size smaller than what its contents need, such as one kept before they grew, is not used.
        window.state_mut().window_positions.clear();
        let placement = window.state_mut().window_placement(
            &ctx,
            "Printer",
            vec2(440.0, 600.0),
            vec2(350.0, 350.0),
        );
        assert_eq!(vec2(350.0, 400.0), placement.size);
    }

    /// The picture is displayed at twice its size unless the menu is too high.
    #[test]
    fn default_size() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.run_steps(5);
        assert!(window.state().menu_height <= DEFAULT_SIZE.y - 2.0 * PICTURE_SIZE.y * STRETCH);
        assert_eq!(2.0, window.state().picture_scale);
    }

    /// The machine starts once both images are open. Opening an invalid one does not restart it.
    #[test]
    fn open_roms() {
        let mut window = window(&[N_BASIC_SIZE]);
        assert!(window.state().machine.is_none());
        window.get_by_label("The ROM images of the PC-8001 are not set");

        open_rom(&mut window, CHARACTER_ROM_SIZE);
        assert!(window.state().machine.is_some());
        assert!(window.query_by_label("The ROM images of the PC-8001 are not set").is_none());

        window.state_mut().is_paused = true;
        open_rom(&mut window, 100);
        assert!(window.state().is_paused);
        window.get_by_label_contains("has 100 bytes, expected");
        click(&mut window, "Close");
        assert!(window.query_by_label_contains("has 100 bytes, expected").is_none());
    }

    /// A state that is saved by a window restores the machine in another one, with its printer and the configuration of
    /// the printer.
    #[test]
    fn states() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().has_printer = true;
        window.state_mut().printer = printer::Model::Pc8023A_C.into();
        window.state_mut().connect_peripherals();
        window.run_steps(5);
        let state = window.state_mut().machine.as_mut().unwrap().save_state();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("machine.state");
        std::fs::write(&path, &state).unwrap();

        let mut other = self::window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        assert!(!other.state().has_printer);
        other.state_mut().is_paused = true;
        other.state_mut().open_roms([path.clone()]);
        assert!(other.state().has_printer);
        assert_eq!(window.state().printer, other.state().printer);
        assert!(other.state().error.is_none());
        assert!(state == other.state_mut().machine.as_mut().unwrap().save_state());

        // A state that was saved with other ROMs is refused.
        let mut other = self::window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        let program = directory.path().join("n-basic.rom");
        std::fs::write(&program, [1; N_BASIC_SIZE]).unwrap();
        other.state_mut().open_roms([program]);
        assert!(other.state().error.is_none());
        other.state_mut().open_roms([path]);
        assert!(other.state().error.is_some());
    }

    /// The model and the country of the printer are chosen in the settings, and a printer of another configuration
    /// takes the place of the one that was connected.
    #[test]
    fn printer_configurations() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        let configuration = |window: &mut Harness<App>| {
            window.state_mut().machine.as_mut().unwrap().printer_configuration(PrinterPort::Machine)
        };
        window.state_mut().open_settings(&egui::Context::default());
        window.state_mut().settings_draft.as_mut().unwrap().has_printer = true;
        window.run_steps(5);
        click(&mut window, "OK");
        assert_eq!(Some(printer::Configuration::default()), configuration(&mut window));

        // Another model comes with its own country. The printer of the disk unit has choices of its own.
        window.state_mut().open_settings(&egui::Context::default());
        window.run_steps(5);
        let choose = |window: &mut Harness<App>, from: &str, to: &str| {
            window.query_all_by_value(from).next().unwrap().scroll_to_me();
            window.run_steps(20);
            window.query_all_by_value(from).next().unwrap().click();
            window.run_steps(5);
            click(window, to);
        };
        choose(&mut window, "PC-8023", "PC-8023A-C");
        assert_eq!(1, window.query_all_by_value("US").count());
        assert_eq!(1, window.query_all_by_value("PC-8023").count());
        choose(&mut window, "US", "SW");
        click(&mut window, "OK");
        let expected =
            printer::Configuration { model: printer::Model::Pc8023A_C, country: Country::Sweden };
        assert_eq!(Some(expected), configuration(&mut window));
        assert_eq!(expected, window.state().printer);
        assert_eq!(printer::Configuration::default(), window.state().disk_unit_printer);
    }

    /// The Settings window only changes the machine once its settings are accepted, and stays open if a ROM image
    /// cannot be used.
    #[test]
    fn settings() {
        let mut window = window(&[]);
        let (program, font) = (rom_image(N_BASIC_SIZE), rom_image(CHARACTER_ROM_SIZE));
        let path = |file: &NamedTempFile| file.path().display().to_string();

        window.state_mut().open_settings(&egui::Context::default());
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        (draft.rom_paths[0], draft.rom_paths[1]) = (path(&program), path(&font));
        draft.has_printer = true;
        window.run_steps(5);
        click(&mut window, "Cancel");
        assert!(window.state().machine.is_none() && !window.state().has_printer);

        window.state_mut().open_settings(&egui::Context::default());
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        (draft.rom_paths[0], draft.rom_paths[1]) = (path(&font), path(&font));
        draft.has_printer = true;
        window.run_steps(5);
        click(&mut window, "OK");
        // The font is not a program, which is reported. The font itself is accepted, as is the printer.
        assert!(window.state().error.is_some() && window.state().settings_draft.is_some());
        assert!(window.state().machine.is_none() && window.state().has_printer);
        window.state_mut().error = None;

        window.state_mut().settings_draft.as_mut().unwrap().rom_paths[0] = path(&program);
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state().settings_draft.is_none() && window.state().error.is_none());
        assert!(window.state().machine.is_some());

        // A change of the memory starts the machine again, which takes it out of a pause.
        window.state_mut().is_paused = true;
        window.state_mut().open_settings(&egui::Context::default());
        window.state_mut().settings_draft.as_mut().unwrap().ram = Ram::Kb32;
        window.run_steps(5);
        click(&mut window, "OK");
        assert_eq!(Ram::Kb32, window.state().configuration.ram);
        assert!(!window.state().is_paused);
    }

    #[test]
    fn menus() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);

        click(&mut window, "Machine");
        click(&mut window, "Pause");
        assert!(window.state().is_paused);
        if window.query_by_label("Hard reset").is_none() {
            click(&mut window, "Machine");
        }
        click(&mut window, "Hard reset");
        assert!(!window.state().is_paused);
        // The machine comes back on after a short while.
        std::thread::sleep(std::time::Duration::from_millis(350));
        window.run_steps(2);
        assert!(window.state().power_on_time.is_none() && window.state().machine.is_some());

        if window.query_by_label("Turbo").is_none() {
            click(&mut window, "Machine");
        }
        click(&mut window, "Turbo");
        assert!(window.state().is_turbo && window.state().error.is_none());
        window.state_mut().is_turbo = false;

        // The window of the ROM images tells where each one is, and lets the user choose another.
        assert!(window.query_by_label("Browse…").is_none());
        if window.query_by_label("Settings…").is_none() {
            click(&mut window, "Machine");
        }
        click(&mut window, "Settings…");
        assert_eq!(Kind::ALL.len(), window.query_all_by_label("Browse…").count());
        click(&mut window, "Cancel");
        assert!(window.state().settings_draft.is_none());

        click(&mut window, "View");
        assert!(window.state().is_aspect_corrected);
        click(&mut window, "Aspect ratio correction");
        assert!(!window.state().is_aspect_corrected);

        // The monitor decides which output of the machine is displayed, even without the tube, which needs OpenGL,
        // which the window of the tests does not have.
        if window.query_by_label("Monitor").is_none() {
            click(&mut window, "View");
        }
        click(&mut window, "Monitor");
        click(&mut window, "PC-8041 (monochrome)");
        assert_eq!(Some(crate::crt::Model::Pc8041), window.state().crt.monitor);

        // The peripherals are connected in the settings, and their windows are shown from the menu.
        window.state_mut().open_settings(&egui::Context::default());
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        (draft.has_printer, draft.has_cassette) = (true, true);
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state().has_printer && window.state().has_cassette);

        // The printer shows its paper.
        assert!(window.query_by_label("Tear off").is_none());
        click(&mut window, "Peripherals");
        click(&mut window, "Show the printer…");
        window.get_by_label("Tear off");
        // The SEL switch deselects the printer, which is selected once connected, and LF then feeds the paper.
        click(&mut window, "SEL");
        assert_eq!(
            Some(false),
            window.state_mut().machine.as_mut().unwrap().is_printer_selected(PrinterPort::Machine)
        );
        click(&mut window, "LF");
        click(&mut window, "TOF");
        // What it has printed is drawn on the paper, until the paper is torn off.
        let mark = hacchi::printer::Mark {
            shape: hacchi::printer::Shape::Dots(0xFF),
            character_set: hacchi::printer::Configuration::default().into(),
            x: 0,
            y: 0,
            dot_width: 102,
            is_enlarged: false,
            is_enhanced: false,
            is_underlined: false,
            is_proportional: false,
        };
        window.state_mut().printouts[PrinterPort::Machine as usize].paper.extend([mark]);
        window.run_steps(5);
        click(&mut window, "Tear off");
        assert!(window.state().printouts[PrinterPort::Machine as usize].paper.is_empty());
        window.state_mut().printouts[PrinterPort::Machine as usize].is_window_open = false;
        window.run_steps(5);

        // The cassette recorder has its buttons.
        if window.query_by_label("Show the cassette recorder…").is_none() {
            click(&mut window, "Peripherals");
        }
        click(&mut window, "Show the cassette recorder…");
        window.get_by_label("Blank tape");
        click(&mut window, "Record");
        assert_eq!(Mode::Record, window.state().cassette.recorder.mode());
        click(&mut window, "Rewind");
        assert_eq!(Mode::Stop, window.state().cassette.recorder.mode());

        click(&mut window, "Keyboard");
        click(&mut window, "KANA");
        assert!(window.state().keyboard.borrow().is_kana_locked);
        if window.query_by_label("Show the keyboard").is_none() {
            click(&mut window, "Keyboard");
        }
        click(&mut window, "Show the keyboard");
        assert!(window.state().has_keycaps);
        if window.query_by_label("Layout…").is_none() {
            click(&mut window, "Keyboard");
        }
        click(&mut window, "Layout…");
        assert!(window.state().is_layout_window_open);
        window.get_by_label_contains("Click a key to view and edit");
        click(&mut window, "Reset to defaults");
    }

    /// The disks in the drives are restored at launch, with their protection from writes, unless their images
    /// are gone.
    #[test]
    fn saved_disks() {
        use hacchi::disk::{d88, Disk};

        let firmware = rom_image(hacchi::disk_unit::ROM_SIZE);
        let disk_unit_window = || {
            let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
            window.state_mut().open_settings(&egui::Context::default());
            let draft = window.state_mut().settings_draft.as_mut().unwrap();
            draft.rom_paths[Kind::DiskUnit as usize] = firmware.path().display().to_string();
            (draft.expansion.unit, draft.has_disk_unit) = (ExpansionUnit::Pc8033, true);
            window.run_steps(5);
            click(&mut window, "OK");
            window
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("system.d88");
        std::fs::write(&path, d88::write(&Disk::unformatted(84))).unwrap();
        let mut window = disk_unit_window();
        window.state_mut().open_disk(1, &path);
        let unit = window.state_mut().machine.as_mut().unwrap().disk_unit().unwrap();
        unit.drive(1).unwrap().set_write_protected(true);
        let saved = window.state_mut().saved_disks();
        assert!(saved[0].is_none());
        let disk = saved[1].as_ref().unwrap();
        assert_eq!((path.as_path(), true), (disk.path.as_path(), disk.is_write_protected));

        let mut window = disk_unit_window();
        window.state_mut().restore_disks(saved);
        assert!(window.state().error.is_none());
        assert_eq!(Some(&path), window.state().disk_paths[1].as_ref());
        let unit = window.state_mut().machine.as_mut().unwrap().disk_unit().unwrap();
        assert!(unit.drive(1).unwrap().is_write_protected());

        // An image that is gone leaves its drive empty.
        let saved = window.state_mut().saved_disks();
        std::fs::remove_file(&path).unwrap();
        let mut window = disk_unit_window();
        window.state_mut().restore_disks(saved);
        assert!(window
            .state()
            .error
            .as_ref()
            .unwrap()
            .starts_with("Disk 2 could not be loaded from "));
        assert_eq!(None, window.state().disk_paths[1]);
        let unit = window.state_mut().machine.as_mut().unwrap().disk_unit().unwrap();
        assert!(unit.drive(1).unwrap().disk().is_none());
    }

    /// A PC-8013 has the card that comes with it in bank 0, and the others in the next banks.
    #[test]
    fn expansion_units() {
        // The units are below the part of the settings that is in view.
        let choose = |window: &mut Harness<App>, unit| {
            window.state_mut().is_paused = true;
            window.get_by_label(unit).scroll_to_me();
            window.run_steps(30);
            click(window, unit);
        };
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().open_settings(&egui::Context::default());
        window.run_steps(5);
        choose(&mut window, "PC-8013");
        window.state_mut().settings_draft.as_mut().unwrap().expansion.pc8013.ram_cards = 2;
        window.run_steps(5);
        window.get_by_label("PC-8012-02 RAM cards");
        click(&mut window, "OK");
        let mut ram_cards = [None; hacchi::pc8001::PC8013_SLOTS];
        ram_cards[0] = Some(RamCard::bank(1));
        let expected = Expansion::Pc8013 { ram_card: RamCard::bank(0), ram_cards };
        assert_eq!(Some(expected), window.state().configuration.expansion);
        let choice = ExpansionChoice::of(Some(expected));
        assert_eq!((ExpansionUnit::Pc8013, 2), (choice.unit, choice.pc8013.ram_cards));

        // A PC-8011 has up to two PC-8006, and starts in mode 0.
        window.state_mut().open_settings(&egui::Context::default());
        window.run_steps(5);
        choose(&mut window, "PC-8011");
        window.state_mut().settings_draft.as_mut().unwrap().expansion.pc8011.memory_packs = 2;
        click(&mut window, "OK");
        let expected = Expansion::Pc8011 {
            mode_switch: ModeSwitch::default(),
            memory_packs: 2,
            serial_rates: Default::default(),
        };
        assert_eq!(Some(expected), window.state().configuration.expansion);
    }

    /// Changes made to a disk are saved to its image, and not to one that cannot be written.
    #[test]
    fn saved_changes() {
        use hacchi::disk::{d88, Density, Disk, Id, Sector, Track};

        // A disk with a sector full of the same byte.
        let track = |value| {
            let sector = Sector {
                id: Id { c: 0, h: 0, r: 1, n: 1 },
                density: Density::Mfm,
                is_deleted: false,
                has_id_error: false,
                data: Some((vec![value; 256], false)),
            };
            Track::new(Density::Mfm, &[sector])
        };
        let mut disk = Disk::unformatted(84);
        disk.tracks[0] = Some(track(0x5A));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("system.d88");
        std::fs::write(&path, d88::write(&disk)).unwrap();

        let firmware = rom_image(hacchi::disk_unit::ROM_SIZE);
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().open_settings(&egui::Context::default());
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.rom_paths[Kind::DiskUnit as usize] = firmware.path().display().to_string();
        (draft.expansion.unit, draft.has_disk_unit) = (ExpansionUnit::Pc8033, true);
        window.run_steps(5);
        click(&mut window, "OK");
        window.state_mut().is_paused = true;

        fn drive<'a>(window: &'a mut Harness<App>) -> &'a mut Drive {
            window.state_mut().machine.as_mut().unwrap().disk_unit().unwrap().drive(0).unwrap()
        }
        window.state_mut().open_disk(0, &path);
        window.run_steps(5);
        window.get_by_label("system.d88");
        assert_eq!(Some(track(0x5A)), drive(&mut window).disk().unwrap().tracks[0]);

        // The machine writes the whole track again. The changes are not saved until the disk is ejected.
        window.state_mut().last_autosave_check =
            Instant::now() + std::time::Duration::from_secs(3600);
        let written = track(0xA5);
        let drive_state = drive(&mut window);
        drive_state.set_motor(true);
        for _ in 0..drive_state.revolution() {
            let position = drive_state.position(Density::Mfm).unwrap();
            drive_state.write(0, Density::Mfm, written.bytes[position]);
            drive_state.tick();
        }
        drive_state.set_motor(false);
        window.run_steps(5);
        window.get_by_label("system.d88 *");

        window.query_all_by_label("Eject").next().unwrap().click();
        window.run_steps(5);
        assert!(drive(&mut window).disk().is_none());
        window.state_mut().open_disk(0, &path);
        window.run_steps(5);
        window.get_by_label("system.d88");
        // A disk is in one drive at a time.
        window.state_mut().open_disk(1, &path);
        assert!(window.state_mut().error.take().unwrap().ends_with("is in drive 1."));
        let sectors = drive(&mut window).disk().unwrap().tracks[0].as_ref().unwrap().sectors();
        assert_eq!(Some((vec![0xA5; 256], false)), sectors[0].data);
        assert!(!drive(&mut window).is_write_protected());
        assert!(window.state().error.is_none());

        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        window.state_mut().open_disk(0, &path);
        assert!(drive(&mut window).is_write_protected());
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
    }

    /// A disk unit is connected to the expansion unit once its firmware is chosen, takes disk images in its drives, and
    /// stays as it is when the machine is powered on again.
    #[test]
    fn disk_unit() {
        use hacchi::disk::{d88, Disk};

        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        let firmware = rom_image(hacchi::disk_unit::ROM_SIZE);
        window.state_mut().open_settings(&egui::Context::default());
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.rom_paths[Kind::DiskUnit as usize] = firmware.path().display().to_string();
        draft.expansion.unit = ExpansionUnit::Pc8033;
        draft.has_disk_unit = true;
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state().error.is_none());
        assert_eq!(Some(Expansion::Pc8033), window.state().configuration.expansion);
        assert!(window.state_mut().machine.as_mut().unwrap().disk_unit().is_some());

        // A disk image goes to the first drive.
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("system.d88");
        std::fs::write(&path, d88::write(&Disk::unformatted(84))).unwrap();
        window.state_mut().open_roms([path.clone()]);
        window.run_steps(5);
        assert!(window.state().is_disk_window_open);
        window.get_by_label("system.d88");
        window.get_by_label("No disk");

        window.state_mut().power_on();
        let unit = window.state_mut().machine.as_mut().unwrap().disk_unit().unwrap();
        assert!(unit.drive(0).unwrap().disk().is_some());

        // Each drive has its buttons.
        window.query_all_by_label("Eject").next().unwrap().click();
        window.run_steps(5);
        let unit = window.state_mut().machine.as_mut().unwrap().disk_unit().unwrap();
        assert!(unit.drive(0).unwrap().disk().is_none());
        assert_eq!(2, window.query_all_by_label("No disk").count());

        // A PC-8032-2W adds two drives, which the window shows, and a printer can be connected to the unit.
        window.state_mut().open_settings(&egui::Context::default());
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.has_disk_unit_expansion = true;
        draft.has_disk_unit_printer = true;
        window.run_steps(5);
        click(&mut window, "OK");
        window.run_steps(5);
        assert_eq!(4, window.query_all_by_label("No disk").count());
        assert!(window.state_mut().machine.as_mut().unwrap().has_disk_unit_printer());

        // Without its firmware, there is no disk unit.
        window.state_mut().open_settings(&egui::Context::default());
        window.state_mut().settings_draft.as_mut().unwrap().rom_paths[Kind::DiskUnit as usize]
            .clear();
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state().error.is_none());
        assert_eq!(None, window.state().roms.path(Kind::DiskUnit));
        assert!(window.state_mut().machine.as_mut().unwrap().disk_unit().is_none());

        // Nor without an expansion unit.
        window.state_mut().open_settings(&egui::Context::default());
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.rom_paths[Kind::DiskUnit as usize] = firmware.path().display().to_string();
        draft.expansion.unit = ExpansionUnit::None;
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state().roms.disk_unit().is_some());
        assert!(window.state_mut().machine.as_mut().unwrap().disk_unit().is_none());
    }

    /// A serial port that listens takes a connection from another program, which then exchanges bytes with the machine,
    /// until the user closes it.
    #[test]
    fn serial_ports() {
        use std::io::Read;
        use std::net::TcpStream;
        use std::time::Duration;

        // The program sends back what the serial connector receives, in 7 bits with even parity. It leaves out the null
        // characters that the USART receives while nothing is connected, since the line is spacing. A link that is
        // connected while the machine sends one would take the rest of it for the beginning of another character.
        #[rustfmt::skip]
        let program = [
            0x3E, 0x20, 0xD3, 0x30,             // LD A, 0x20; OUT (0x30), A: select the serial connector
            0x3E, 0x7A, 0xD3, 0x21,             // LD A, 0x7A; OUT (0x21), A
            0x3E, 0x37, 0xD3, 0x21,             // LD A, 0x37; OUT (0x21), A
            0xDB, 0x21, 0xE6, 0x02, 0x28, 0xFA, // IN A, (0x21); AND 2; JR Z, -6
            0xDB, 0x20, 0xB7, 0x28, 0xF5,       // IN A, (0x20); OR A; JR Z, -11
            0xD3, 0x20, 0x18, 0xF1,             // OUT (0x20), A; JR -15
        ];
        let mut rom = vec![0; N_BASIC_SIZE];
        rom[..program.len()].copy_from_slice(&program);
        let mut n_basic = NamedTempFile::new().unwrap();
        n_basic.write_all(&rom).unwrap();
        let font = rom_image(CHARACTER_ROM_SIZE);
        let paths = vec![n_basic.path().into(), font.path().into()];
        let mut window = Harness::builder()
            .with_size(DEFAULT_SIZE)
            .build_eframe(|context| App::new(context, Rc::default(), None, paths));

        click(&mut window, "Peripherals");
        click(&mut window, "Show the serial ports…");
        window.get_by_label("PC-8001");
        assert!(window.query_by_label("PC-8011 channel 1").is_none());
        let settings = serial::Settings { mode: serial::Mode::Listen, address: "0".to_string() };
        window.state_mut().serial_connections[0].settings = settings;
        window.run_steps(2);
        click(&mut window, "Listen");
        window.get_by_label("Listening on 127.0.0.1:0");
        let port = window.state().serial_connections[0].listening_port().unwrap();

        let mut other = TcpStream::connect(("127.0.0.1", port)).unwrap();
        other.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
        other.write_all(&[b'O', b'K', 0x80 | b'A']).unwrap();
        window.state_mut().is_turbo = true;
        let start = Instant::now();
        let mut received = Vec::new();
        // The character that the USART was receiving when the connection was made can come first.
        while !received.ends_with(b"OKA") {
            assert!(start.elapsed() < Duration::from_secs(30), "{received:02X?}");
            window.run_steps(1);
            let mut buffer = [0; 8];
            if let Ok(length) = other.read(&mut buffer) {
                received.extend(&buffer[..length]);
            }
        }
        window.get_by_label_contains("Connected to 127.0.0.1:");

        // The machine still receives the last bytes once the other program has closed the connection.
        let link = |window: &mut Harness<App>| {
            let machine = window.state_mut().machine.as_mut().unwrap();
            machine.serial_link(SerialPort::Machine).map(|link| link.pending_len())
        };
        window.state_mut().is_turbo = false;
        other.write_all(b"The connection is over.").unwrap();
        drop(other);
        while window.state().serial_connections[0].is_connected() {
            assert!(start.elapsed() < Duration::from_secs(30));
            window.run_steps(1);
        }
        assert!(link(&mut window).is_some_and(|pending| pending > 1), "{:?}", link(&mut window));
        window.state_mut().is_turbo = true;
        while link(&mut window).is_some() {
            assert!(start.elapsed() < Duration::from_secs(30));
            window.run_steps(1);
        }

        click(&mut window, "Disconnect");
        window.get_by_label("Not connected");
        assert!(link(&mut window).is_none());
    }
}

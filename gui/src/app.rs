//! The contents of the windows: the picture of the machine under a menu, the settings, and the peripherals.

use crate::audio::Audio;
use crate::controllers::{Controllers, Joystick};
use crate::emulator::{Emulator, Medium, DISK_UNIT_MISSING, SNAPSHOT_EXTENSION, STATE_EXTENSION};
use crate::expansion::{ExpansionUnit, Mk2Slot, RamCardChoice};
use crate::files;
use crate::graphics;
use crate::keyboard::{Input, InputHandler, Keyboard, Model as KeyboardModel};
use crate::keycaps::{Bindings, Keycaps};
use crate::library::{self, Conversion, Item, Kind as ItemKind, Library};
use crate::library_window::{self, Action, LibraryWindow};
use crate::machine::{Machine, PrinterPort};
use crate::midi;
use crate::pcg;
use crate::plotter::{self, PlotterWindow};
use crate::printer::Paper;
use crate::roms::{self, Kind, Owner};
use crate::serial::{self, SerialPort};
use crate::settings::{self, BoardOutput, PortDevice, Settings, SettingsDraft};
use egui::collapsing_header::CollapsingState;
use egui::epaint::{ImageDelta, TextureAtlas};
use egui::{
    vec2, Color32, ColorImage, Context, Event, Key, Pos2, Rect, TextureHandle, TextureId,
    TextureOptions, Ui, Vec2, ViewportCommand, ViewportId,
};
use egui_wgpu::RenderState;
use gilrs::Button;
use hacchi::disk::Disk;
use hacchi::disk_unit::{Model, MAX_DRIVES};
use hacchi::monitor::{Monitor, ScanRate};
use hacchi::pc8001::{
    Basic, Mk2Card, Mk2SrBasic, Pc8011ResetMode, PlotterPort, Ram, RamCard, RamCardJumpers,
    SerialRate, PC8012_SLOTS, PC8013_SLOTS, RAM_CARD_BANKS,
};
use hacchi::printer::{self, Country, FormLength};
use hacchi::sound_board::{Model as SoundBoard, Ports};
use hacchi::tape::{Check, Mode, Tape, MAX_LOAD_LEVEL};
use rfd::AsyncFileDialog;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use winit::window::Window;

/// The height of the menu in points, which is the one that its contents need.
const MENU_HEIGHT: f32 = 25.0;

/// The height of a dot on a monitor of 15 kHz, for a width of 1.
///
/// The PC-8001 outputs dots at 4 times the frequency of the color subcarrier of NTSC, 14.318 MHz. A monitor that shows
/// an NTSC picture with its standard size has square dots at 12 3/11 MHz. BT.601 samples it at 13.5 MHz, and the usual
/// ratio between the width and the height of such a sample is 10/11, which SMPTE RP 187 also uses to resample pictures
/// (annex A.4). Dots of the PC-8001 are therefore 6/7 as wide as the lines of an interlaced picture are high, and its
/// lines are twice as high, as it does not interlace them. Its dots are thus 7/3 as high as they are wide, which makes
/// 640x200 dots slightly wider than 4:3. The exact ratio that RP 187 gives, 160/177 (table 2), would make the picture
/// 0.6% higher. The size of a picture also depends on the adjustments of each monitor, which this leaves at the
/// standard.
const DOT_HEIGHT: f32 = 7.0 / 3.0;

const FULL_SCREEN_KEY: Key = Key::F11;
/// The number of tracks of a blank disk, which is that of 40 cylinders.
const DISK_TRACKS: usize = 80;
/// The time between the checks of whether a file is converted.
const IMPORT_CHECK_INTERVAL: Duration = Duration::from_millis(5);
/// How long the printer has to stop printing for what it prints next to open its window again.
const PRINT_PAUSE: Duration = Duration::from_secs(1);

/// A window that opens beside the main one.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum SecondaryWindow {
    Settings,
    Library,
    KeyboardLayout,
    ExternalKeyboard,
    Printer,
    Plotter,
    CassetteRecorder,
    DiskUnit,
    SerialPorts,
}

impl SecondaryWindow {
    pub fn title(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::Library => "Library",
            Self::KeyboardLayout => "Keyboard layout",
            Self::ExternalKeyboard => "PC-8801mkII keyboard",
            Self::Printer => "Printer",
            Self::Plotter => "Plotter",
            Self::CassetteRecorder => "Cassette recorder",
            Self::DiskUnit => "Disk unit",
            Self::SerialPorts => "Serial ports",
        }
    }

    /// Returns what egui identifies the window by.
    pub fn id(self) -> ViewportId {
        ViewportId::from_hash_of(self.title())
    }

    /// Returns whether what the window shows is connected.
    fn is_available(self, emulator: &mut Emulator) -> bool {
        match self {
            Self::Settings | Self::Library | Self::KeyboardLayout => true,
            Self::ExternalKeyboard => emulator.has_external_keyboard(),
            Self::Printer => emulator.printer().is_some(),
            Self::Plotter => emulator.plotter().is_some(),
            Self::CassetteRecorder => emulator.peripherals.has_cassette,
            Self::DiskUnit => emulator.disk_unit().is_some(),
            Self::SerialPorts => emulator.machine.is_some(),
        }
    }
}

/// What the main window shows of the machine, which decides its proportions.
#[derive(Clone, Copy)]
pub struct Layout {
    /// The signals that the machine outputs, which determine the height of the picture.
    pub scan_rate: ScanRate,
    /// Whether the picture is stretched to the pixel aspect ratio of a monitor.
    pub is_aspect_corrected: bool,
    /// Whether the keyboard is shown under the picture.
    pub has_keycaps: bool,
}

impl Layout {
    /// Returns the height of a dot for a width of 1. Without the correction, the dots of a monitor of 15 kHz are twice
    /// as high as they are wide, which keeps them sharp but makes the picture flatter. Those of a monitor of 24 kHz are
    /// square, as the PC-8853 displays 640x400 dots on 240x150 mm
    /// (<https://support.nec-lavie.jp/support/product/data/spec/dsp/d051-1.html>).
    fn dot_height(self) -> f32 {
        match self.scan_rate {
            ScanRate::Khz15 if self.is_aspect_corrected => DOT_HEIGHT,
            ScanRate::Khz15 => 2.0,
            ScanRate::Khz24 => 1.0,
        }
    }

    /// Returns the size of the picture when dots are as wide as pixels.
    fn picture_size(self) -> Vec2 {
        vec2(Monitor::WIDTH as f32, self.scan_rate.height() as f32 * self.dot_height())
    }
}

/// What to do with the files that the user chooses in a dialog.
type FileAction = Box<dyn FnOnce(&mut App, Vec<PathBuf>)>;

/// What to do once the user accepts that changes are discarded.
type PendingAction = Box<dyn FnOnce(&mut App)>;

/// A dialog that a window has to open.
pub enum FileRequest {
    /// For the user to choose a file to open.
    Open(AsyncFileDialog),
    /// For the user to choose files to import into the library.
    Import(AsyncFileDialog),
    /// For the user to choose where to save a file.
    Save(AsyncFileDialog),
}

impl FileRequest {
    /// Opens the dialog in front of a window. Returns the files once the dialog is closed, or none if the user has
    /// cancelled.
    pub fn open(self, parent: &Window) -> Pin<Box<dyn Future<Output = Vec<PathBuf>> + Send>> {
        fn paths(files: impl IntoIterator<Item = rfd::FileHandle>) -> Vec<PathBuf> {
            files.into_iter().map(PathBuf::from).collect()
        }
        match self {
            Self::Open(dialog) => {
                let file = dialog.set_parent(parent).pick_file();
                Box::pin(async { paths(file.await) })
            }
            Self::Import(dialog) => {
                let files = dialog.set_parent(parent).pick_files();
                Box::pin(async { paths(files.await.into_iter().flatten()) })
            }
            Self::Save(dialog) => {
                let file = dialog.set_parent(parent).save_file();
                Box::pin(async { paths(file.await) })
            }
        }
    }
}

/// A dialog in which the user is choosing a file. The machine keeps running in the meantime.
struct FileDialog {
    /// The request for the dialog, until a window takes it.
    request: Option<FileRequest>,
    /// The secondary window that has asked for it, if it was not the main one.
    window: Option<SecondaryWindow>,
    action: FileAction,
}

impl FileDialog {
    /// Returns a dialog for a single file.
    fn new(request: FileRequest, action: impl FnOnce(&mut App, PathBuf) + 'static) -> Self {
        let action = move |app: &mut App, files: Vec<PathBuf>| {
            if let Some(file) = files.into_iter().next() {
                action(app, file);
            }
        };
        Self { request: Some(request), window: None, action: Box::new(action) }
    }
}

/// Where an import inserts the disks once all files are done.
#[derive(Clone, Copy)]
enum Destination {
    /// The drives from the first one on. A disk that is in one of them stays there.
    Drives,
    /// The same from the first empty drive on, if there is one.
    EmptyDrives,
}

/// Files that are being imported into the library. A thread converts one after the other, so that the windows can be
/// used in the meantime.
#[derive(Default)]
struct Import {
    /// The files that are left after the current one, and the number of all files.
    files: VecDeque<PathBuf>,
    count: usize,
    /// The conversion of the current file.
    current: Option<JoinHandle<Result<Vec<Conversion>, String>>>,
    /// The disks and the tapes of the files so far. If the library has another item with the same label, this is the
    /// one of the library, along with that of the file, until the user has chosen which one to use.
    items: Vec<(Item, Option<Conversion>)>,
    /// The secondary window that the files were given to, if it was not the main one.
    window: Option<SecondaryWindow>,
    /// What the user is told once all files are done: what could not be imported, and what is not exactly as in its
    /// file.
    errors: Vec<String>,
    warnings: Vec<String>,
    /// Where the disks are inserted, while the first tape goes in the cassette recorder. If there is none, everything
    /// stays in the library.
    destination: Option<Destination>,
}

impl Import {
    /// Returns whether all files are converted, but the user has yet to choose which items to use.
    fn has_question(&self) -> bool {
        self.files.is_empty()
            && self.current.is_none()
            && self.items.iter().any(|(_, conversion)| conversion.is_some())
    }

    /// Adds a converted disk or tape to the library. Returns its item, if it could be added.
    fn add(&mut self, conversion: &Conversion, library: &mut Library) -> Option<Item> {
        let result = library.import(conversion);
        let item = result.map_err(|error| self.errors.push(error)).ok()?;
        self.warnings.extend(conversion.warnings(&item.label, self.count > 1));
        Some(item)
    }
}

/// What the printer has printed since its paper was last torn off.
#[derive(Default)]
struct Printout {
    paper: Paper,
    /// When the printer last printed something, which opens its window when it begins again after a pause.
    last_print: Option<Instant>,
}

/// The emulator, and the state of its interface.
pub struct App {
    pub emulator: Emulator,
    input: InputHandler,
    keyboard: Keyboard,
    /// The external keyboard keeps its bindings and lock positions even while disconnected.
    external_keyboard: Keyboard,
    controllers: Controllers,
    printout: Printout,
    plotter_window: PlotterWindow,
    pub open_windows: BTreeSet<SecondaryWindow>,
    /// The window that the user has opened last. It takes the keyboard, unlike those that open by themselves.
    pub requested_window: Option<SecondaryWindow>,
    /// The size that each secondary window had when it was last open, which it opens with again.
    pub window_sizes: BTreeMap<SecondaryWindow, Vec2>,

    texture: TextureHandle,
    layout: Layout,
    crt: crate::crt::Crt,
    renderer: graphics::Choice,
    /// The number of pixels of the host that a dot of the picture was last displayed with, horizontally.
    picture_scale: f32,
    settings_draft: Option<SettingsDraft>,
    /// The file dialog that is open, if any. The windows cannot be used until it is closed.
    file_dialog: Option<FileDialog>,
    /// The secondary window where the user did what the last errors come from, if they do not come from the main
    /// window.
    error_window: Option<SecondaryWindow>,
    library_window: LibraryWindow,
    /// The files that are being imported, followed by those that were given in the meantime.
    imports: VecDeque<Import>,
    /// What to do if the user accepts to discard the changes that the errors name, if anything. The windows cannot be
    /// used until the user has answered.
    pending_action: Option<PendingAction>,
    /// Whether the program has to end.
    pub has_quit: bool,
    /// The MIDI devices of the host, as of when the Settings window was opened.
    midi_devices: midi::Devices,
    keycaps: Keycaps,
    /// The keyboard of [`SecondaryWindow::KeyboardLayout`].
    layout_keycaps: Keycaps,
    /// Whether the Controller tab of [`SecondaryWindow::KeyboardLayout`] is selected. It shows the bindings of the
    /// controllers instead of those of the keyboard, and is only available with a joystick.
    is_controller_tab_selected: bool,
    /// The keyboard of [`SecondaryWindow::ExternalKeyboard`].
    external_keycaps: Keycaps,
    /// A layout that waits for the window to take its new size, so that the picture does not move in between. It comes
    /// with the size of the window when it was asked for, and the number of frames since.
    pending_layout: Option<(Layout, Option<Vec2>, u8)>,
}

impl App {
    /// Restores the previous state, starts the machine if its ROM images are available, and opens the given files.
    pub fn new(
        ctx: &Context,
        state: Option<&RenderState>,
        settings: Settings,
        library: Library,
        audio: Option<Audio>,
        files: Vec<PathBuf>,
    ) -> Self {
        let scan_rate = ScanRate::default();
        let black = ColorImage::filled([Monitor::WIDTH, scan_rate.height()], Color32::BLACK);
        crate::keycaps::load_badge_fonts(ctx);
        let mut app = Self {
            emulator: Emulator::new(&settings, library, audio),
            input: InputHandler::default(),
            keyboard: Keyboard::default(),
            external_keyboard: Keyboard::new(KeyboardModel::Pc8801Mk2),
            controllers: Controllers::default(),
            printout: Default::default(),
            plotter_window: Default::default(),
            open_windows: BTreeSet::new(),
            requested_window: None,
            window_sizes: settings.window_sizes,
            texture: ctx.load_texture("picture", black, TextureOptions::NEAREST),
            layout: Layout {
                scan_rate,
                is_aspect_corrected: settings.is_aspect_corrected,
                has_keycaps: settings.has_keycaps,
            },
            crt: crate::crt::Crt::new(state, settings.monitor),
            renderer: state
                .map(|state| graphics::Choice::new(settings.renderer, state))
                .unwrap_or_default(),
            picture_scale: 1.0,
            settings_draft: None,
            file_dialog: None,
            error_window: None,
            library_window: Default::default(),
            imports: VecDeque::new(),
            pending_action: None,
            has_quit: false,
            midi_devices: Default::default(),
            keycaps: Keycaps::new(),
            layout_keycaps: Keycaps::new(),
            is_controller_tab_selected: false,
            external_keycaps: Keycaps::new(),
            pending_layout: None,
        };
        app.keyboard.set_bindings(settings.key_bindings);
        app.external_keyboard.set_bindings(settings.external_key_bindings);
        app.external_keycaps.set_model(KeyboardModel::Pc8801Mk2);
        app.controllers.bindings = settings.button_bindings.into_iter().collect();
        app.controllers.is_eight_way = settings.is_eight_way;
        app.open_files(files, None);
        app
    }

    /// Releases the graphics device that draws the interface, until [`Self::set_graphics`] gives another one.
    pub fn release_graphics(&mut self) {
        self.crt = crate::crt::Crt::new(None, self.crt.monitor);
    }

    /// Has another graphics device draw the interface. The shaders and the textures were lost with the last one.
    pub fn set_graphics(&mut self, ctx: &Context, state: &RenderState) {
        self.crt = crate::crt::Crt::new(Some(state), self.crt.monitor);
        self.renderer = graphics::Choice::new(self.renderer.api, state);
        let font = ctx.fonts(|fonts| fonts.image());
        let font = ImageDelta::full(font, TextureAtlas::texture_options());
        ctx.tex_manager().write().set(TextureId::default(), font);
        self.update_texture();
        self.update_keycaps();
        self.printout.paper.reload_textures();
    }

    /// Does something that removes the tape or some of the disks, once their changes are saved. The user is asked first
    /// if some of these changes cannot be saved.
    fn remove_media(
        &mut self,
        is_removed: impl Fn(Medium) -> bool,
        action: impl FnOnce(&mut Self) + 'static,
    ) {
        self.emulator.save_changes(true);
        let mut media = self.emulator.unsaved_media();
        media.retain(|medium| is_removed(*medium));
        if media.is_empty() {
            return action(self);
        }
        let changes = media.iter().map(|medium| format!("{medium} has unsaved changes."));
        self.emulator.errors.extend(changes);
        self.pending_action = Some(Box::new(action));
    }

    /// Ends the program, or asks the user first if some changes cannot be saved. Returns whether it ends.
    pub fn quit(&mut self) -> bool {
        self.run_in(None, |app| app.remove_media(|_| true, |app| app.has_quit = true));
        self.has_quit
    }

    /// Opens files that were dropped on the given window, or on the main one if it is `None`. Disks and tapes,
    /// including those in folders, are imported into the library, and then inserted unless they were dropped on its
    /// window. The first disk goes in drive 1, or in the first empty drive from the window of the disk unit.
    fn open_files(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        window: Option<SecondaryWindow>,
    ) {
        let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| path.is_dir());
        let (mut media, others): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|path| ItemKind::of(path).is_some());
        for folder in folders {
            let files = library::files_in(&folder);
            if files.is_empty() {
                let error = files::unusable(&folder, "it has no images of disks or tapes");
                self.emulator.errors.push(error);
            }
            media.extend(files);
        }
        let (states, others): (Vec<_>, Vec<_>) = others.into_iter().partition(|path| {
            [STATE_EXTENSION, SNAPSHOT_EXTENSION]
                .iter()
                .any(|other| files::has_extension(path, other))
        });
        let (files, errors) = roms::open(others);
        self.emulator.errors.extend(errors);
        let mut images = Vec::new();
        for (path, image) in files {
            match image.kind() {
                Ok(kind) => images.push((kind, image)),
                Err(error) => self.emulator.errors.push(files::unusable(&path, error)),
            }
        }
        // The Settings window keeps the other changes of the user. The ROM images that are dropped on it are only
        // applied with them.
        if let Some(draft) = &mut self.settings_draft {
            let message = draft.import_roms(&images);
            if window == Some(SecondaryWindow::Settings) {
                self.emulator.errors.extend(message);
                images.clear();
            }
        }
        // A state comes with its own disks, and another model can be without the disk unit.
        let has_state = states.iter().any(|path| files::has_extension(path, STATE_EXTENSION));
        let mut removed: Vec<_> = has_state.then_some(Medium::Tape).into_iter().collect();
        if has_state || !images.is_empty() {
            removed.extend((0..MAX_DRIVES).map(Medium::Disk));
        }
        // The user is not asked about those of the last state, which go away along with the rest of it.
        removed.retain(|medium| !images.is_empty() || !self.emulator.is_from_state(*medium));
        self.remove_media(
            |medium| removed.contains(&medium),
            move |app| {
                if !images.is_empty() || app.emulator.machine.is_none() {
                    app.emulator.import_roms(&images);
                }
                if let Some(state) = states.last() {
                    let settings = app.emulator.settings_draft();
                    app.emulator.load(state);
                    // The Settings window would otherwise undo what the state has changed.
                    if app.settings_draft.is_some() && app.emulator.settings_draft() != settings {
                        app.settings_draft = Some(app.emulator.settings_draft());
                    }
                }
                app.update_keycaps();
            },
        );
        if !media.is_empty() {
            // The user can have changed the folder of the library.
            self.emulator.library.refresh();
            let destination = match window {
                Some(SecondaryWindow::Library) => None,
                Some(SecondaryWindow::DiskUnit) => Some(Destination::EmptyDrives),
                _ => Some(Destination::Drives),
            };
            let (count, files) = (media.len(), media.into());
            let import = Import { files, count, destination, window, ..Import::default() };
            // The machine waits for what is inserted, so this comes before what only goes in the library.
            let is_next = |other: &Import| destination.is_some() && other.destination.is_none();
            let index = self.imports.iter().position(is_next).unwrap_or(self.imports.len());
            self.imports.insert(index, import);
        }
    }

    /// Goes on with the import of files. The items that they give are inserted after the last one, if they have to be.
    /// This waits while the user is asked about unsaved changes, as it could remove the same disks or tape.
    fn import_next(&mut self) {
        if self.pending_action.is_some() {
            return;
        }
        let circuit = self.emulator.input_circuit();
        let Some(import) = self.imports.front_mut() else { return };
        if import.current.is_none() {
            if let Some(path) = import.files.pop_front() {
                import.current = Some(thread::spawn(move || library::convert(&path, circuit)));
            }
        }
        if let Some(current) = import.current.take_if(|current| current.is_finished()) {
            let library = &mut self.emulator.library;
            let result = current.join().expect("files can be converted without a panic");
            let conversions = result.unwrap_or_else(|error| {
                import.errors.push(error);
                Vec::new()
            });
            for conversion in conversions {
                let item = if let Some((known, is_same)) = library.find(&conversion) {
                    Some((known, (!is_same).then_some(conversion)))
                } else {
                    import.add(&conversion, library).map(|item| (item, None))
                };
                import.items.extend(item);
            }
        }
        if import.current.is_some() || !import.files.is_empty() || import.has_question() {
            return;
        }

        if let Some(import) = self.imports.pop_front() {
            self.run_in(import.window, |app| app.finish_import(import));
        }
    }

    /// Inserts what was imported, if it has to be, and tells the user what could not be imported, or not exactly.
    fn finish_import(&mut self, import: Import) {
        self.emulator.errors.extend(import.errors.into_iter().chain(import.warnings));
        // Several files can have the same disk.
        let mut items = Vec::new();
        for (item, _) in import.items {
            if !items.contains(&item) {
                items.push(item);
            }
        }
        let Some(destination) = import.destination else {
            let window = &mut self.library_window;
            // A library that was opened for a drive or for the recorder only lists what goes there.
            let is_listed = |item: &&Item| window.target.is_none() || item.kind == window.kind;
            if let Some(item) = items.iter().rfind(is_listed).filter(|_| !window.is_editing()) {
                window.select(item);
            }
            return;
        };
        let first_drive = match destination {
            Destination::Drives => 0,
            Destination::EmptyDrives => self.emulator.empty_drive().unwrap_or(0),
        };
        let places: Vec<_> = items.iter().map(|item| self.emulator.find_medium(item)).collect();
        let drives = self.emulator.disk_unit().map_or(MAX_DRIVES, |unit| unit.drive_count());
        let drives = (first_drive..drives).map(Medium::Disk);
        let mut free_drives = drives.filter(|drive| !places.contains(&Some(*drive)));
        let mut recorder = Some(Medium::Tape);
        let items = items.into_iter().zip(&places).filter_map(|(item, place)| {
            let medium = match item.kind {
                ItemKind::Disk => place.or_else(|| free_drives.next()),
                ItemKind::Tape => recorder.take(),
            };
            Some((item, medium?))
        });
        self.insert_items(items.collect());
    }

    /// Leaves out what is not imported yet of the current files. The user is still told what could not be.
    fn stop_import(&mut self) {
        if let Some(import) = self.imports.pop_front() {
            let messages = [import.errors, import.warnings].concat();
            self.run_in(import.window, |app| app.emulator.errors.extend(messages));
        }
    }

    /// Inserts items in drives or in the cassette recorder. This removes what was there, and takes the items out of the
    /// drives that they were in. The library closes if it was opened for one of these places.
    fn insert_items(&mut self, items: Vec<(Item, Medium)>) {
        let last_places = items.iter().filter_map(|(item, _)| self.emulator.find_medium(item));
        let media: Vec<_> = items.iter().map(|(_, medium)| *medium).chain(last_places).collect();
        self.remove_media(
            |medium| media.contains(&medium),
            |app| {
                let is_target =
                    |(_, medium): &(Item, Medium)| app.library_window.target == Some(*medium);
                let is_library_done = items.iter().any(is_target);
                for (item, medium) in items {
                    // The list of the library shows where its disks are, while a tape needs the buttons of the
                    // recorder.
                    let window = match medium {
                        Medium::Tape if app.emulator.insert_tape(&item) => {
                            // The Settings window would otherwise disconnect the recorder again.
                            if let Some(draft) = &mut app.settings_draft {
                                draft.peripherals.has_cassette = true;
                            }
                            Some(SecondaryWindow::CassetteRecorder)
                        }
                        Medium::Disk(drive) if app.emulator.insert_disk(drive, &item) => {
                            let has_list = app.open_windows.contains(&SecondaryWindow::Library);
                            (!has_list).then_some(SecondaryWindow::DiskUnit)
                        }
                        _ => None,
                    };
                    app.open_windows.extend(window);
                }
                if is_library_done {
                    app.close_window(SecondaryWindow::Library);
                }
            },
        );
    }

    fn release_inputs(&mut self) {
        self.controllers.pressed.clear();
        self.keyboard.release();
        self.external_keyboard.release();
        self.keycaps.release();
        self.external_keycaps.release();
    }

    /// Gives the model of the machine and its characters to the pictures of its keyboard.
    fn update_keycaps(&mut self) {
        let model = KeyboardModel::from(self.emulator.model);
        if self.keyboard.model != model {
            self.release_inputs();
            self.keyboard.model = model;
            self.keycaps.set_model(model);
            self.update_keyboard_layout();
        }
        if let Some(characters) = self.emulator.characters() {
            self.keycaps.set_characters(characters);
            self.layout_keycaps.set_characters(characters);
            self.external_keycaps.set_characters(characters);
        }
    }

    /// Opens a secondary window, or brings it to the front if it is already open.
    fn open_window(&mut self, ctx: &Context, window: SecondaryWindow) {
        if !self.open_windows.insert(window) {
            ctx.send_viewport_cmd_to(window.id(), ViewportCommand::Focus);
        } else {
            self.requested_window = Some(window);
            if window == SecondaryWindow::KeyboardLayout {
                self.update_keyboard_layout();
            }
            if window == SecondaryWindow::Settings {
                self.settings_draft = Some(self.emulator.settings_draft());
                self.midi_devices = midi::Devices::list();
            }
        }
        if window == SecondaryWindow::Library {
            // The user can have changed the folder of the library.
            self.emulator.library.refresh();
        }
    }

    /// Closes a secondary window, and abandons what the user was doing in it.
    pub fn close_window(&mut self, window: SecondaryWindow) {
        self.open_windows.remove(&window);
        match window {
            SecondaryWindow::Settings => self.settings_draft = None,
            SecondaryWindow::ExternalKeyboard => self.external_keycaps.release(),
            SecondaryWindow::KeyboardLayout => {
                self.input.set_capturing(false);
                self.layout_keycaps.deselect();
            }
            SecondaryWindow::Library => self.library_window = Default::default(),
            _ => {}
        }
    }

    /// Returns the size that a secondary window opens with, which is the one that it had when it was last open, and the
    /// smallest one that its contents fit in.
    pub fn window_size(&mut self, window: SecondaryWindow) -> (Vec2, Vec2) {
        let (size, min_size) = match window {
            SecondaryWindow::Settings => (vec2(560.0, 560.0), vec2(400.0, 160.0)),
            SecondaryWindow::ExternalKeyboard => (vec2(900.0, 357.0), vec2(450.0, 184.0)),
            SecondaryWindow::KeyboardLayout => (vec2(900.0, 420.0), vec2(600.0, 320.0)),
            // The window has about the proportions of a sheet of 8.5 by 11 inches under the buttons.
            SecondaryWindow::Printer => (vec2(440.0, 600.0), vec2(300.0, 300.0)),
            // The window has about the proportions of a sheet of A3 under the buttons.
            SecondaryWindow::Plotter => (vec2(660.0, 510.0), vec2(300.0, 250.0)),
            SecondaryWindow::CassetteRecorder => (vec2(420.0, 135.0), vec2(420.0, 135.0)),
            SecondaryWindow::DiskUnit => {
                let drives = self.emulator.disk_unit().map_or(1, |unit| unit.drive_count());
                let size = vec2(420.0, 75.0 * drives as f32);
                (size, size)
            }
            SecondaryWindow::SerialPorts => (vec2(760.0, 130.0), vec2(600.0, 100.0)),
            SecondaryWindow::Library => (library_window::SIZE, library_window::MIN_SIZE),
        };
        (self.window_sizes.get(&window).copied().unwrap_or(size).max(min_size), min_size)
    }

    /// Runs the machine until the present. Returns when to call this again, or `None` if the machine does not run.
    pub fn update(&mut self) -> Option<Instant> {
        self.run_in(None, |app| app.emulator.autosave());
        self.import_next();
        self.run_in(None, Self::run_machine);
        // The window of what is not connected anymore closes.
        self.open_windows.retain(|window| window.is_available(&mut self.emulator));
        let next_run = self.emulator.next_run().filter(|_| !self.is_machine_waiting());
        let next_import = self.is_importing().then(|| Instant::now() + IMPORT_CHECK_INTERVAL);
        next_run.into_iter().chain(next_import).min()
    }

    /// Returns whether the machine waits. This is while the user is asked about unsaved changes, as it could make
    /// others in the meantime, and until the files that were opened are inserted, as it only looks for a disk when it
    /// starts.
    fn is_machine_waiting(&self) -> bool {
        self.pending_action.is_some()
            || self.imports.iter().any(|import| import.destination.is_some())
    }

    pub fn keyboard_event(&mut self, event: &winit::event::WindowEvent) -> bool {
        let keyboard = if self.emulator.has_external_keyboard() {
            &mut self.external_keyboard
        } else {
            &mut self.keyboard
        };
        self.input.process_event(event, keyboard)
    }

    /// Presses or releases a button of the controllers. The interface keeps the next one that is pressed while the user
    /// chooses what to bind to a key.
    pub fn set_button(&mut self, button: Button, is_pressed: bool) {
        if self.emulator.joystick().is_none() {
            return;
        }
        if is_pressed && self.input.is_capturing {
            self.input.capture(Input::Button(button), true);
        } else if is_pressed {
            self.controllers.pressed.insert(button);
        } else {
            self.controllers.pressed.remove(&button);
        }
    }

    /// Runs the machine until the present, and updates the picture and the paper of the printer and of the plotter.
    fn run_machine(&mut self) {
        if self.is_machine_waiting() {
            self.emulator.pause();
            return;
        }
        self.emulator.update_power();
        if !self.emulator.is_powered() {
            // The keys that are held by now are all pressed once the machine is powered on.
            self.keyboard.end_frame(self.keycaps.pressed());
            self.external_keyboard.end_frame(self.external_keycaps.pressed());
            return;
        }
        // The controllers are connected to the machine along with the keyboard. Without the focus, Windows reports some
        // of them as pushed to the top left.
        if !self.input.is_connected {
            self.controllers.pressed.clear();
        }
        let (port, joystick) = (self.emulator.port_device(), self.emulator.joystick());
        let Some(machine) = &mut self.emulator.machine else { return };
        let mut keys = self.keyboard.next_positions(self.keycaps.pressed());
        if joystick == Some(Joystick::Joy801) {
            keys.extend(self.controllers.positions(Joystick::Joy801));
        }
        machine.pc8001.keyboard().set_keys(&keys);
        match port {
            PortDevice::None => machine.pc8001.disconnect_port(),
            PortDevice::Joystick => {
                machine.pc8001.set_joystick(&self.controllers.positions(Joystick::Port));
            }
            PortDevice::ExternalKeyboard => {
                let drawn = self.external_keycaps.pressed();
                let keys = self.external_keyboard.next_positions(drawn);
                machine.pc8001.set_external_keys(&keys);
            }
        }

        let is_updated = self.emulator.run();
        if is_updated.is_some() {
            self.update_printout();
            if let Some(plotter) = self.emulator.plotter() {
                if self.plotter_window.update(plotter) {
                    self.open_windows.insert(SecondaryWindow::Plotter);
                }
            }
        }
        if is_updated == Some(true) {
            self.keyboard.end_frame(self.keycaps.pressed());
            self.external_keyboard.end_frame(self.external_keycaps.pressed());
            self.update_texture();
        }
    }

    /// Adds what the printer has printed since the last call to its paper, on a new sheet for another printer than
    /// before. Its window opens when it begins to print, but stays closed if the user closes it while it prints.
    fn update_printout(&mut self) {
        let now = Instant::now();
        let Some(machine) = &mut self.emulator.machine else { return };
        let Some((_, y)) = machine.printer().map(|printer| printer.position()) else { return };
        let Some((output, is_new_printer)) = machine.take_printed() else { return };
        let printout = &mut self.printout;
        if is_new_printer {
            // The printer may have fed the paper since its first strike.
            let y = output.strikes.first().map_or(y, |(_, strike)| strike.y);
            printout.paper.start_sheet(y, self.emulator.peripherals.printer.form_length);
        }
        if !output.strikes.is_empty() {
            if printout.last_print.is_none_or(|time| now - time > PRINT_PAUSE) {
                self.open_windows.insert(SecondaryWindow::Printer);
            }
            printout.last_print = Some(now);
        }
        printout.paper.extend(output);
    }

    /// Displays the picture of the machine.
    fn update_texture(&mut self) {
        let Some(machine) = &self.emulator.machine else { return };
        // The colors of the monitor for each color of the picture, whose bits are green, red and blue from the highest.
        // The monochrome output has a level of gray for each of them, which is shown as is, since the voltage of a
        // video signal and the values of the pixels of the host follow about the same curve.
        let colors: [Color32; 8] = std::array::from_fn(|color| {
            let color = color as u8;
            if self.crt.monitor.is_some_and(crate::crt::Model::is_monochrome) {
                let level = machine.pc8001.monochrome_level(color);
                Color32::from_gray((level * 255.0).round() as u8)
            } else {
                let level = |bit: u8| if color >> bit & 1 != 0 { 0xFF } else { 0x00 };
                Color32::from_rgb(level(1), level(2), level(0))
            }
        });
        let monitor = machine.pc8001.monitor();
        let pixels = monitor.picture().iter().map(|color| colors[usize::from(color & 0b111)]);
        let size = [Monitor::WIDTH, monitor.scan_rate().height()];
        let image = Arc::new(ColorImage::new(size, pixels.collect()));
        // Dots cannot all have the same size unless they take up a whole number of pixels, so they are blended with
        // each other otherwise.
        let dot = [self.picture_scale, self.picture_scale * self.layout.dot_height()];
        let is_sharp = dot.iter().all(|side| side.fract() == 0.0);
        let options = if is_sharp { TextureOptions::NEAREST } else { TextureOptions::LINEAR };
        self.crt.set_picture(image.clone());
        self.texture.set(image, options);
    }

    fn show_menu(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            if self.has_dialog() {
                ui.disable();
            }
            ui.menu_button("Machine", |ui| {
                if ui.button("Settings…").clicked() {
                    self.open_window(ui.ctx(), SecondaryWindow::Settings);
                }
                if ui.button("Library…").clicked() {
                    self.library_window.target = None;
                    self.open_window(ui.ctx(), SecondaryWindow::Library);
                }
                ui.separator();
                ui.add_enabled_ui(self.emulator.machine.is_some(), |ui| {
                    ui.checkbox(&mut self.emulator.is_paused, "Pause");
                    ui.checkbox(&mut self.emulator.is_turbo, "Turbo");
                    if ui.button("Reset").clicked() {
                        self.emulator.machine.iter_mut().for_each(Machine::reset);
                    }
                    if ui.button("Hard reset").clicked() {
                        self.emulator.power_off();
                        // The picture goes away until the machine is powered on again.
                        let size = [Monitor::WIDTH, self.layout.scan_rate.height()];
                        let black = Arc::new(ColorImage::filled(size, Color32::BLACK));
                        self.crt.set_picture(black.clone());
                        self.texture.set(black, TextureOptions::NEAREST);
                    }
                    ui.separator();
                    if ui.button("Save state…").clicked() {
                        let dialog =
                            AsyncFileDialog::new().set_title("Save the state of the machine");
                        let dialog = dialog.add_filter("State", &[STATE_EXTENSION]);
                        let request = FileRequest::Save(dialog.set_file_name("machine.state"));
                        // The machine keeps running while the user chooses the file, so its state is taken now.
                        if let Some((state, media)) = self.emulator.save_state() {
                            self.file_dialog =
                                Some(FileDialog::new(
                                    request,
                                    move |app, path| match files::write(&path, &state) {
                                        Ok(()) => app.emulator.set_saved_in_state(&media),
                                        Err(error) => app.emulator.errors.push(error),
                                    },
                                ));
                        }
                    }
                    if ui.button("Load state…").clicked() {
                        let dialog =
                            AsyncFileDialog::new().set_title("Load a state of the machine");
                        let extensions = [STATE_EXTENSION, SNAPSHOT_EXTENSION];
                        let request = FileRequest::Open(dialog.add_filter("State", &extensions));
                        self.file_dialog = Some(FileDialog::new(request, |app, path| {
                            app.open_files([path], None);
                        }));
                    }
                });
                ui.add_enabled_ui(self.emulator.audio.is_some(), |ui| {
                    let mut has_sound = self.emulator.audio.is_some() && !self.emulator.is_muted;
                    if ui.checkbox(&mut has_sound, "Sound").changed() {
                        self.emulator.is_muted = !has_sound;
                    }
                });
                let has_sound = self.emulator.audio.is_some() && !self.emulator.is_muted;
                let has_printer = self.emulator.printer().is_some();
                let has_drives =
                    self.emulator.disk_unit().is_some() && self.emulator.drive_sounds.is_some();
                let has_recorder = self.emulator.peripherals.has_cassette;
                let configuration = self.emulator.configuration();
                let has_pcg = configuration.pcg().is_some();
                let is_sound_board = |card: &Mk2Card| matches!(card, Mk2Card::SoundBoard(_));
                let has_board = configuration.cards().iter().flatten().any(is_sound_board);
                let sounds = [
                    ("Printer sound", true, has_printer, &mut self.emulator.printer_volume),
                    ("Drive sound", true, has_drives, &mut self.emulator.drive_volume),
                    ("Tape sound", true, has_recorder, &mut self.emulator.tape_volume),
                    ("PCG sound", false, has_pcg, &mut self.emulator.pcg_volume),
                    ("Sound board", false, has_board, &mut self.emulator.sound_board_volume),
                ];
                // Less common devices are only listed once they are connected.
                for (name, is_common, is_connected, volume) in sounds {
                    if !is_common && !is_connected {
                        continue;
                    }
                    ui.add_enabled_ui(has_sound && is_connected, |ui| {
                        ui.menu_button(name, |ui| {
                            for (percentage, label) in
                                [(0, "Off"), (25, "25%"), (50, "50%"), (100, "100%")]
                            {
                                ui.radio_value(volume, percentage, label);
                            }
                        });
                    });
                }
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
                let mut layout = self.next_layout();
                let is_aspect_corrected = &mut layout.is_aspect_corrected;
                if ui.checkbox(is_aspect_corrected, "Aspect ratio correction").changed() {
                    self.set_layout(ui.ctx(), layout);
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
                ui.menu_button("Renderer", |ui| self.renderer.show(ui));
                let shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::NONE,
                    FULL_SCREEN_KEY,
                ));
                if ui.add(egui::Button::new("Full screen").shortcut_text(shortcut)).clicked() {
                    toggle_full_screen(ui.ctx());
                }
            });

            ui.menu_button("Peripherals", |ui| {
                self.show_window_button(ui, "Show the printer…", SecondaryWindow::Printer);
                let recorder = SecondaryWindow::CassetteRecorder;
                self.show_window_button(ui, "Show the cassette recorder…", recorder);
                self.show_window_button(ui, "Show the disk unit…", SecondaryWindow::DiskUnit);
                self.show_window_button(ui, "Show the serial ports…", SecondaryWindow::SerialPorts);
                // Less common devices are only listed once they are connected. They come last, so that the others do
                // not move.
                if self.emulator.plotter().is_some() {
                    self.show_window_button(ui, "Show the plotter…", SecondaryWindow::Plotter);
                }
                let pcg = self.emulator.configuration().pcg();
                if matches!(pcg, Some(hacchi::pcg::Model::Pcg8100(_))) {
                    ui.checkbox(&mut self.emulator.is_pcg_switch_on, "PCG-8100 switch");
                }
            });

            ui.menu_button("Keyboard", |ui| {
                let external = self.emulator.has_external_keyboard();
                let keyboard =
                    if external { &mut self.external_keyboard } else { &mut self.keyboard };
                ui.checkbox(&mut keyboard.is_kana_locked, "KANA");
                ui.add_enabled_ui(self.emulator.machine.is_some(), |ui| {
                    let mut layout = self.next_layout();
                    if ui.checkbox(&mut layout.has_keycaps, "Show the keyboard").changed() {
                        self.set_layout(ui.ctx(), layout);
                    }
                    if external {
                        self.show_window_button(
                            ui,
                            "Show PC-8801mkII keyboard…",
                            SecondaryWindow::ExternalKeyboard,
                        );
                    }
                    if ui.button("Layout…").clicked() {
                        self.open_window(ui.ctx(), SecondaryWindow::KeyboardLayout);
                    }
                });
            });

            // The lamps of the drives are at the other end of the menu, in their order from the left.
            let drives = self.emulator.disk_unit().map_or(0, |unit| unit.drive_count());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for drive in (0..drives).rev() {
                    show_drive_lamp(ui, drive, self.emulator.lamp_levels[drive]);
                    ui.weak((drive + 1).to_string());
                }
            });
        });
    }

    /// Shows an entry of the menu that opens the window of something that is connected.
    fn show_window_button(&mut self, ui: &mut Ui, label: &str, window: SecondaryWindow) {
        let is_available = window.is_available(&mut self.emulator);
        if ui.add_enabled(is_available, egui::Button::new(label)).clicked() {
            self.open_window(ui.ctx(), window);
        }
    }

    /// Resizes the window to fit the picture, whose size is multiplied by the given factor.
    fn resize_window(&self, ctx: &Context, scale: f32) {
        let scale = scale / ctx.pixels_per_point();
        let size = main_window_size(scale, self.next_layout());
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
    }

    /// Returns the layout once the change that is under way is done, if any.
    fn next_layout(&self) -> Layout {
        self.pending_layout.map_or(self.layout, |(layout, ..)| layout)
    }

    /// Changes the layout, and resizes the window so that the picture keeps its width. The change waits for the window
    /// to have its new size.
    fn set_layout(&mut self, ctx: &Context, layout: Layout) {
        self.pending_layout = Some((layout, window_size(ctx), 0));
        self.resize_window(ctx, self.picture_scale);
    }

    /// Carries out a change of layout once the window has been resized for it. A window that cannot be resized, such
    /// as a maximized one, only makes it wait for a few frames.
    fn update_layout(&mut self, ctx: &Context) {
        const MAX_FRAMES: u8 = 5;

        let Some((layout, size, frames)) = &mut self.pending_layout else { return };
        *frames += 1;
        if size.is_none() || window_size(ctx) != *size || *frames > MAX_FRAMES {
            self.layout = *layout;
            self.pending_layout = None;
            self.update_texture();
        }
    }

    /// Shows the picture at the center of the window, as large as it can be.
    fn show_picture(&mut self, ui: &mut Ui) {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let area = ui.available_rect_before_wrap();
        let size = fit_picture(area.size() * pixels_per_point, self.layout);
        let scale = size.x / Monitor::WIDTH as f32;
        if scale != self.picture_scale {
            self.picture_scale = scale;
            // The filter depends on the scale, and a paused machine has no other picture to apply it to.
            self.update_texture();
        }
        // Pixels are blurry if the picture is not aligned with those of the host.
        let corner = ((area.center() * pixels_per_point).to_vec2() - size / 2.0).round();
        let picture = Rect::from_min_size(corner.to_pos2(), size) / pixels_per_point;
        if let Some(machine) = &mut self.emulator.machine {
            let mut pointer = None;
            if self.emulator.peripherals.has_light_pen {
                let response = ui.allocate_rect(picture, egui::Sense::drag());
                pointer = response.interact_pointer_pos().filter(|point| picture.contains(*point));
                response.on_hover_cursor(egui::CursorIcon::Crosshair);
            }
            let is_monochrome = self.crt.monitor.is_some_and(crate::crt::Model::is_monochrome);
            machine.pc8001.set_monochrome_monitor(is_monochrome);
            machine.pc8001.hold_light_pen(pointer.map(|point| {
                let size = vec2(Monitor::WIDTH as f32, self.layout.scan_rate.height() as f32);
                let dot = (point - picture.min) / picture.size() * size;
                (dot.x as usize, dot.y as usize)
            }));
        }

        if !self.crt.paint(ui.painter(), picture) {
            let texture_area = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(self.texture.id(), picture, texture_area, Color32::WHITE);
        }
    }

    /// Asks for the ROM images that are missing, without which the machine does not start.
    fn show_missing_roms(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 3.0);
            ui.heading("Missing ROM images");
            ui.add_space(12.0);
            for (owner, kind) in self.emulator.missing_roms() {
                ui.label(format!("{} ({})", kind.label_for(owner), kind.sizes()));
            }
            ui.add_space(12.0);
            if ui.button("Import…").clicked() {
                let dialog = AsyncFileDialog::new().set_title("Import ROM images");
                self.file_dialog = Some(FileDialog {
                    request: Some(FileRequest::Import(dialog)),
                    window: None,
                    action: Box::new(|app, paths| app.open_files(paths, None)),
                });
            }
            if ui.button("Settings…").clicked() {
                self.open_window(ui.ctx(), SecondaryWindow::Settings);
            }
        });
    }

    /// Returns whether files are being imported.
    pub fn is_importing(&self) -> bool {
        self.imports.front().is_some_and(|import| !import.has_question())
    }

    /// Returns whether a dialog has to be closed before the windows can be used.
    fn has_dialog(&self) -> bool {
        self.file_dialog.is_some()
            || self.pending_action.is_some()
            || self.imports.front().is_some_and(Import::has_question)
    }

    /// Opens the files that were dropped on a window, unless a dialog has to be closed first. They are opened in the
    /// order of their names, as the host begins with the one that the user has dragged.
    fn open_dropped_files(&mut self, ui: &Ui, window: Option<SecondaryWindow>) {
        let mut files: Vec<PathBuf> = ui
            .input(|input| input.raw.dropped_files.iter().map(|file| file.path().into()).collect());
        if !files.is_empty() && !self.has_dialog() {
            files.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
            self.open_files(files, window);
        }
    }

    /// Does something for a window, or for the main one if it is `None`, which then shows the errors that this gives.
    pub fn run_in(&mut self, window: Option<SecondaryWindow>, action: impl FnOnce(&mut Self)) {
        let count = self.emulator.errors.len();
        action(self);
        if self.emulator.errors.len() > count {
            self.error_window = window;
        }
    }

    /// Returns whether a window, or the main one if it is `None`, shows the errors and the questions of the given one.
    /// The main window shows those of a window that is closed.
    fn shows_dialogs_of(
        &self,
        other: Option<SecondaryWindow>,
        window: Option<SecondaryWindow>,
    ) -> bool {
        other.filter(|other| self.open_windows.contains(other)) == window
    }

    /// Shows the contents of a secondary window.
    pub fn show_window(&mut self, ui: &mut Ui, window: SecondaryWindow) {
        self.run_in(Some(window), |app| app.show_contents(ui, window));
        if ui.ctx().viewport_id() == window.id() {
            self.update_keyboard_focus(ui, Some(window));
        }
        if let Some(dialog) = self.file_dialog.as_mut().filter(|dialog| dialog.request.is_some()) {
            dialog.window = Some(window);
        }
    }

    fn show_contents(&mut self, ui: &mut Ui, window: SecondaryWindow) {
        self.open_dropped_files(ui, Some(window));
        if self.has_dialog() {
            ui.disable();
        }
        match window {
            SecondaryWindow::Settings => self.show_settings(ui),
            SecondaryWindow::Library => self.show_library(ui),
            SecondaryWindow::KeyboardLayout => self.show_layout(ui),
            SecondaryWindow::ExternalKeyboard => {
                let bindings = Bindings::Keyboard(&mut self.external_keyboard);
                self.external_keycaps.show(ui, bindings, false)
            }
            SecondaryWindow::Printer => self.show_printer(ui),
            SecondaryWindow::Plotter => self.show_plotter(ui),
            SecondaryWindow::CassetteRecorder => self.show_cassette_recorder(ui),
            SecondaryWindow::DiskUnit => self.show_disk_unit(ui),
            SecondaryWindow::SerialPorts => self.show_serial_ports(ui),
        }
    }

    /// Shows the settings of the machine: its model, its RAM, its ROM images, its expansion unit and its peripherals.
    /// They apply once the user accepts them.
    fn show_settings(&mut self, ui: &mut Ui) {
        let Some(mut draft) = self.settings_draft.take() else { return };
        let (mut is_accepted, mut is_cancelled) = (false, false);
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
            ui.heading("Machine");
            ui.add_space(8.0);
            let mono = self.emulator.audio.as_ref().is_some_and(|audio| !audio.has_stereo());
            configure_machine(ui, &mut draft, &self.midi_devices, mono);
            let is_pc8001 = draft.model == settings::Model::Pc8001;

            ui.add_space(24.0);
            ui.heading("ROM images");
            ui.add_space(8.0);
            self.configure_roms(ui, &mut draft);

            if is_pc8001 {
                ui.add_space(24.0);
                ui.heading("Expansion unit");
                ui.add_space(8.0);
                configure_expansion(ui, &mut draft);
            }

            ui.add_space(24.0);
            ui.heading("Peripherals");
            ui.add_space(8.0);
            let has_disk_port = settings::has_disk_port(draft.model, draft.expansion.unit);
            configure_printer_and_plotter(ui, &mut draft);
            if is_pc8001 {
                pcg::show_setting(ui, &mut draft);
            }
            let peripherals = &mut draft.peripherals;
            if draft.model == settings::Model::Pc8001Mk2Sr {
                ui.horizontal(|ui| {
                    let label = ui.label("PORT connector");
                    let devices = [
                        (PortDevice::None, "None"),
                        (PortDevice::Joystick, "Joystick interface"),
                        (PortDevice::ExternalKeyboard, "PC-8801mkII keyboard"),
                    ];
                    show_choice(ui, "PORT connector", &mut peripherals.port, &devices)
                        .labelled_by(label.id);
                });
            } else {
                ui.checkbox(
                    &mut peripherals.has_joy_801,
                    if is_pc8001 { "JOY-801 joystick" } else { "JOY-801MK joystick" },
                );
            }
            ui.checkbox(&mut peripherals.has_light_pen, "PC-8045 light pen");
            ui.checkbox(&mut peripherals.has_cassette, "Cassette recorder");
            ui.horizontal(|ui| {
                if has_disk_port {
                    ui.checkbox(&mut peripherals.has_disk_unit, "Disk unit");
                } else {
                    // The disk unit is shown unchecked, but keeps its setting for when it can be connected.
                    ui.add_enabled(false, egui::Checkbox::new(&mut false, "Disk unit"));
                    ui.weak("Needs an expansion unit");
                }
            });
            ui.indent("disk unit", |ui| {
                if !has_disk_port || !peripherals.has_disk_unit {
                    ui.disable();
                }
                let model = peripherals.disk_unit_model;
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("disk unit model")
                        .selected_text(model.to_string())
                        .show_ui(ui, |ui| {
                            for model in Model::ALL {
                                ui.selectable_value(
                                    &mut peripherals.disk_unit_model,
                                    model,
                                    model.to_string(),
                                );
                            }
                        });
                    ui.weak(disk_unit_drives(model));
                });
                ui.horizontal(|ui| {
                    let expansion = model.expansion_name();
                    ui.checkbox(&mut peripherals.has_disk_unit_expansion, expansion);
                    let added = model.drives(true) - model.drives(false);
                    ui.weak(if added == 1 {
                        "Adds a drive".into()
                    } else {
                        format!("Adds {added} drives")
                    });
                });
            });
        });

        let drives = is_accepted.then(|| Emulator::drive_count(&draft));
        self.settings_draft = Some(draft);
        if let Some(drives) = drives {
            let ctx = ui.ctx().clone();
            self.remove_media(
                |medium| matches!(medium, Medium::Disk(drive) if drive >= drives),
                move |app| app.apply_settings(&ctx),
            );
        }
        if is_cancelled {
            self.close_window(SecondaryWindow::Settings);
        }
    }

    /// Shows the ROM images of the machine and of its units, which can be chosen among those of the library, with the
    /// buttons to import others and to delete them.
    fn configure_roms(&mut self, ui: &mut Ui, draft: &mut SettingsDraft) {
        // The lists leave room for the names and for the buttons in a narrow window.
        let width = (ui.available_width() - 305.0).clamp(60.0, 210.0);
        let grid = egui::Grid::new("ROM images").num_columns(3).show(ui, |ui| {
            for (owner, kind) in draft.rom_sockets() {
                let name = ui.label(match kind {
                    // Both units have the same one.
                    Kind::Pc8012Prom => format!("{} PROM", draft.expansion.unit),
                    _ => kind.label_for(owner),
                });
                let previous = draft.roms.image(owner, kind);
                let none = if kind.is_optional() { "None" } else { "Missing" };
                let label = previous.map_or(none, |(_, image)| &image.label).to_string();
                let previous = previous.map(|(checksum, _)| checksum);
                let mut choice = previous;
                let images = draft.roms.choices_for(owner, kind);
                ui.add_enabled_ui(!images.is_empty(), |ui| {
                    ui.set_max_width(width);
                    let list = egui::ComboBox::from_id_salt(kind.label()).width(width).truncate();
                    let list = list.selected_text(label).show_ui(ui, |ui| {
                        if kind.is_optional() {
                            ui.selectable_value(&mut choice, None, none);
                        }
                        for (checksum, image) in images {
                            ui.selectable_value(&mut choice, Some(checksum), &image.label);
                        }
                    });
                    list.response.labelled_by(name.id);
                });
                if choice != previous {
                    draft.roms.choose(owner, kind, choice);
                }
                ui.horizontal(|ui| {
                    if ui.button("Import…").clicked() {
                        let dialog = AsyncFileDialog::new().set_title(format!("Import the {kind}"));
                        self.file_dialog = Some(FileDialog {
                            request: Some(FileRequest::Import(dialog)),
                            window: None,
                            action: Box::new(move |app, paths| app.import_rom(owner, kind, paths)),
                        });
                    }
                    let button = ui.add_enabled(choice.is_some(), egui::Button::new("Delete"));
                    if let Some(checksum) = choice.filter(|_| button.clicked()) {
                        draft.roms.images.remove(&(kind, checksum));
                    }
                });
                ui.end_row();
            }
        });
        // The rows depend on the units that are connected.
        ui.ctx().allow_widget_id_changes_in(grid.response.rect);
    }

    /// Adds images of the given kind to those of the Settings window, and chooses the last one.
    fn import_rom(&mut self, owner: Owner, kind: Kind, paths: Vec<PathBuf>) {
        let Some(draft) = &mut self.settings_draft else { return };
        let (images, errors) = roms::open(paths);
        self.emulator.errors.extend(errors);
        for (path, image) in &images {
            let result = draft.roms.import(kind, image.clone(), &[owner]);
            // The first half of the characters of the PC-8001mkIISR comes with the whole ROM, as it is also that of the
            // PC-8001.
            let is_part = images.iter().any(|(_, other)| image.is_part_of(other));
            if let Some(error) = result.err().filter(|_| !is_part) {
                self.emulator.errors.push(files::unusable(path, error));
            }
        }
    }

    /// Applies the settings that the user has accepted.
    fn apply_settings(&mut self, ctx: &Context) {
        let Some(draft) = &self.settings_draft else { return };
        let inputs = |emulator: &Emulator| (emulator.port_device(), emulator.joystick());
        let previous = inputs(&self.emulator);
        self.emulator.apply_settings(draft);
        if self.keyboard.model == KeyboardModel::from(self.emulator.model)
            && previous != inputs(&self.emulator)
        {
            self.release_inputs();
            self.update_keyboard_layout();
        }
        self.close_window(SecondaryWindow::Settings);
        self.update_keycaps();
        // The disk unit may have more drives than before.
        let window = SecondaryWindow::DiskUnit;
        let (_, min_size) = self.window_size(window);
        ctx.send_viewport_cmd_to(window.id(), ViewportCommand::MinInnerSize(min_size));
    }

    fn update_keyboard_layout(&mut self) {
        self.input.set_capturing(false);
        let model = if self.emulator.has_external_keyboard() {
            self.external_keyboard.model
        } else {
            self.keyboard.model
        };
        self.layout_keycaps.set_model(model);
    }

    /// Shows a keyboard to choose a key from, the keys of the host or the buttons of the controllers that stand for it,
    /// the option for the diagonals of a joystick, and a button to undo all changes.
    fn show_layout(&mut self, ui: &mut Ui) {
        let joystick = self.emulator.joystick();
        self.is_controller_tab_selected &= joystick.is_some();
        if joystick.is_some() || self.emulator.has_external_keyboard() {
            egui::Panel::top("keyboard choice").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let current = (self.layout_keycaps.model(), self.is_controller_tab_selected);
                    let mut choice = current;
                    let (built_in, external) = (self.keyboard.model, self.external_keyboard.model);
                    if joystick.is_some() {
                        ui.selectable_value(&mut choice, (built_in, false), "Keyboard");
                        ui.selectable_value(&mut choice, (built_in, true), "Controller");
                    } else {
                        ui.selectable_value(&mut choice, (built_in, false), "Built-in");
                        ui.selectable_value(&mut choice, (external, false), "PC-8801mkII");
                    }
                    if choice != current {
                        self.input.set_capturing(false);
                        self.layout_keycaps.set_model(choice.0);
                        self.is_controller_tab_selected = choice.1;
                    }
                });
            });
        }
        let joystick = joystick.filter(|_| self.is_controller_tab_selected);
        let mut bindings = if let Some(joystick) = joystick {
            Bindings::Controllers(&mut self.controllers, joystick)
        } else if self.layout_keycaps.model() == KeyboardModel::Pc8801Mk2 {
            Bindings::Keyboard(&mut self.external_keyboard)
        } else {
            Bindings::Keyboard(&mut self.keyboard)
        };
        egui::Panel::bottom("bindings").exact_size(116.0).show(ui, |ui| {
            ui.add_space(8.0);
            self.layout_keycaps.show_bindings(ui, &mut self.input, &mut bindings);
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let is_reset = ui.button("Reset to defaults").clicked();
                    match &mut bindings {
                        Bindings::Keyboard(keyboard) if is_reset => keyboard.set_bindings([]),
                        Bindings::Controllers(controllers, joystick) => {
                            if is_reset {
                                controllers.bindings.clear();
                            }
                            if *joystick == Joystick::Port {
                                controllers.is_eight_way &= !is_reset;
                                ui.checkbox(&mut controllers.is_eight_way, "8-way joystick");
                            }
                        }
                        Bindings::Keyboard(_) => {}
                    }
                });
            });
        });
        self.layout_keycaps.show(ui, bindings, true);
    }

    /// Shows what the printer has printed, which can be saved or torn off.
    fn show_printer(&mut self, ui: &mut Ui) {
        let form_length = self.emulator.peripherals.printer.form_length;
        let Some(position) = self.emulator.printer().map(|printer| printer.position()) else {
            return;
        };
        ui.horizontal(|ui| {
            let Some(printer) = self.emulator.printer() else { return };
            // The control panel has a SEL lamp, which is green while the printer is selected, and three switches
            // (PC-8023A-C User's Manual, pp. 7-8).
            let (lamp, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
            let color = if printer.is_selected() {
                Color32::from_rgb(60, 220, 80)
            } else {
                Color32::from_rgb(20, 60, 25)
            };
            ui.painter().circle_filled(lamp.center(), 4.0, color);
            if ui.button("SEL").clicked() {
                printer.press_select();
            }
            if ui.button("LF").clicked() {
                printer.press_line_feed();
            }
            if ui.button("TOF").clicked() {
                printer.press_top_of_form();
            }
            ui.separator();
            ui.add_enabled_ui(!self.printout.paper.is_empty(), |ui| {
                if ui.button("Save…").clicked() {
                    self.save_paper();
                }
                if ui.button("Tear off").clicked() {
                    self.printout.paper.tear_off(position.1, form_length);
                }
            });
        });
        ui.separator();
        self.printout.paper.show(ui, form_length, position);
    }

    /// Shows the plotter, and saves its drawing in a file that the user selects.
    fn show_plotter(&mut self, ui: &mut Ui) {
        let Some(plotter) = self.emulator.plotter() else { return };
        let Some(document) = self.plotter_window.show(ui, plotter) else { return };
        let dialog = AsyncFileDialog::new().set_title("Save what was drawn");
        let dialog = dialog.add_filter("SVG image", &["svg"]).set_file_name("plotter.svg");
        self.file_dialog = Some(FileDialog::new(FileRequest::Save(dialog), move |app, path| {
            app.emulator.errors.extend(files::write(&path, document.as_bytes()).err());
        }));
    }

    /// Shows the cassette recorder: its tape, its buttons and its counter.
    fn show_cassette_recorder(&mut self, ui: &mut Ui) {
        let cassette = &self.emulator.cassette;
        let label = cassette.name().to_string();
        let modified = if cassette.has_changes() { " *" } else { "" };
        let name = egui::RichText::new(format!("{label}{modified}")).strong();
        let is_from_state = cassette.is_from_state();
        let has_tape = cassette.has_tape();
        // The tape is only played or recorded while the machine lets the motor run. The N-BASIC of the PC-8001 does so
        // from the start until its first cassette command ends, and then during each command. The BASICs of the
        // PC-8001mkII leave the motor off when they start.
        let machine = self.emulator.machine.as_ref();
        let is_motor_on = machine.is_some_and(|machine| machine.pc8001.is_tape_motor_on());
        let show_motor = |ui: &mut Ui| ui.weak(if is_motor_on { "Motor on" } else { "Motor off" });
        let sides = egui::Sides::new().shrink_left().truncate();
        sides.show(ui, |ui| ui.label(name), show_motor);
        let show_buttons = |ui: &mut Ui| {
            if ui.button("Insert…").clicked() {
                self.open_library(ui.ctx(), Medium::Tape);
            }
            if ui.add_enabled(has_tape, egui::Button::new("Eject")).clicked() {
                self.remove_media(
                    |medium| medium == Medium::Tape,
                    |app| app.emulator.cassette.eject(),
                );
            }
            let cassette = &mut self.emulator.cassette;
            ui.add_enabled_ui(cassette.is_protection_adjustable(), |ui| {
                let mut is_protected = cassette.is_write_protected;
                if ui.checkbox(&mut is_protected, "Write-protected").changed() {
                    let result = cassette.set_write_protected(&self.emulator.library, is_protected);
                    self.emulator.errors.extend(result.err());
                }
            });
        };
        let show_saving = |ui: &mut Ui| is_from_state && ui.button("Save to library…").clicked();
        if egui::Sides::new().show(ui, show_buttons, show_saving).1 {
            self.open_library_for_saving(ui.ctx(), Medium::Tape, label);
        }
        ui.separator();

        let emulator = &mut self.emulator;
        let (position, duration) = emulator.cassette.times();
        let time = |seconds: f64| format!("{}:{:02}", seconds as u64 / 60, seconds as u64 % 60);
        let show_counter =
            |ui: &mut Ui| ui.monospace(format!("{} / {}", time(position), time(duration)));
        let show_keys = |ui: &mut Ui| {
            let is_protected = emulator.cassette.is_write_protected;
            let recorder = &mut emulator.cassette.recorder;
            let (mode, is_paused) = (recorder.mode(), recorder.is_paused);
            // The order is that of the keys of NEC's PC-6081, PC-6082 and PC-DR311. Play is also pressed to record.
            for (key, name, is_pressed) in [
                (Some(Mode::Record), "Record", mode == Mode::Record),
                (Some(Mode::Play), "Play", matches!(mode, Mode::Play | Mode::Record)),
                (Some(Mode::Rewind), "Rewind", mode == Mode::Rewind),
                (Some(Mode::FastForward), "Fast-forward", mode == Mode::FastForward),
                (Some(Mode::Stop), "Stop", mode == Mode::Stop),
                (None, "Pause", is_paused),
            ] {
                // A lever blocks the record key if it finds no tab of a cassette (CCR-81 Owner's Manual, p. 9). The
                // other keys can be pressed even without a cassette, as in a video of a PC-6081
                // (<https://www.youtube.com/watch?v=URpPRwqOGps>).
                let is_blocked = key == Some(Mode::Record) && (is_protected || !has_tape);
                let symbol = egui::Atom::paint(vec2(14.0, 10.0), move |ui, args| {
                    let (center, color) = (args.rect.center(), args.fallback_text_color);
                    paint_recorder_symbol(ui.painter(), center, color, key);
                });
                let button = egui::Button::new(symbol).selected(is_pressed);
                let button = ui.add_enabled(!is_blocked || is_pressed, button);
                if button.accessible_name(name).clicked() {
                    match key {
                        Some(mode) if !is_pressed => recorder.set_mode(mode),
                        Some(_) => {}
                        None => recorder.is_paused = !is_paused,
                    }
                }
            }
        };
        egui::Sides::new().show(ui, show_keys, show_counter);

        let is_adjustable = emulator.cassette.is_load_level_adjustable(&emulator.library);
        let check = emulator.cassette.check();
        let show_level = |ui: &mut Ui| {
            let label = ui.label("Load level");
            let level = &mut emulator.cassette.load_level;
            let slider = egui::Slider::new(level, 1..=MAX_LOAD_LEVEL).show_value(false);
            let slider = ui.add(slider).labelled_by(label.id);
            ui.monospace(level.to_string());
            // A long recording takes a while to read, so this waits until the slider is released.
            if slider.drag_stopped() || slider.changed() && !slider.dragged() {
                let result = emulator.cassette.apply_load_level(&emulator.library);
                emulator.errors.extend(result.err());
            }
        };
        let show_level = |ui: &mut Ui| ui.add_enabled_ui(is_adjustable, show_level);
        let show_check = |ui: &mut Ui| {
            check.map(|check| {
                ui.weak(match check {
                    Check { bytes: 0, .. } => "No data found".to_string(),
                    Check { errors: 0, .. } => "No errors found".to_string(),
                    Check { errors: 1, .. } => "1 error found".to_string(),
                    Check { errors, .. } => format!("{errors} errors found"),
                })
            })
        };
        egui::Sides::new().show(ui, show_level, show_check);
    }

    /// Shows the serial ports of the machine, each with its connection to another program and the buttons to make it
    /// and to close it.
    fn show_serial_ports(&mut self, ui: &mut Ui) {
        egui::Grid::new("serial ports").num_columns(5).spacing([8.0, 8.0]).show(ui, |ui| {
            for port in SerialPort::ALL {
                let emulator = &mut self.emulator;
                let machine = emulator.machine.as_mut();
                if !machine.is_some_and(|machine| machine.has_serial_port(port)) {
                    continue;
                }
                let connection = &mut emulator.serial_connections[port.index()];
                let is_open = connection.is_open();
                let settings = &mut connection.settings;
                ui.label(port.to_string());
                ui.add_enabled_ui(!is_open, |ui| {
                    let modes = [
                        (serial::Mode::Connect, "Connect to"),
                        (serial::Mode::Listen, "Listen on"),
                    ];
                    show_choice(ui, ("serial mode", port.index()), &mut settings.mode, &modes);
                });
                let hint = match settings.mode {
                    serial::Mode::Connect => "host:port",
                    serial::Mode::Listen => "port",
                };
                let address = egui::TextEdit::singleline(&mut settings.address).hint_text(hint);
                ui.add_enabled_ui(!is_open, |ui| ui.add_sized([200.0, 20.0], address));
                let label = match (is_open, settings.mode) {
                    (true, _) => "Disconnect",
                    (false, serial::Mode::Connect) => "Connect",
                    (false, serial::Mode::Listen) => "Listen",
                };
                if ui.button(label).clicked() {
                    emulator.toggle_serial_connection(port);
                }
                ui.weak(emulator.serial_connections[port.index()].status());
                ui.end_row();
            }
        });
    }

    /// Shows the drives of the disk unit: the disk in each one, with the buttons to insert and eject it.
    fn show_disk_unit(&mut self, ui: &mut Ui) {
        let drives = self.emulator.disk_unit().map_or(0, |unit| unit.drive_count());
        for drive in 0..drives {
            if drive > 0 {
                ui.separator();
            }
            let emulator = &mut self.emulator;
            let unit = emulator.machine.as_mut().and_then(|machine| machine.pc8001.disk_unit());
            let Some(drive_state) = unit.and_then(|unit| unit.drive(drive)) else { return };
            let image = &emulator.disk_images[drive];
            let modified = if image.has_changes(drive_state) { " *" } else { "" };
            let label = image.name(drive_state).to_string();
            let name = format!("{label}{modified}");
            let has_disk = drive_state.disk().is_some();
            let mut is_protected = drive_state.is_write_protected();
            let is_motor_on = drive_state.is_motor_on();

            let show_disk = |ui: &mut Ui| {
                show_drive_lamp(ui, drive, self.emulator.lamp_levels[drive]);
                ui.label(format!("Drive {}", drive + 1));
                ui.strong(name);
            };
            let show_motor =
                |ui: &mut Ui| ui.weak(if is_motor_on { "Motor on" } else { "Motor off" });
            egui::Sides::new().shrink_left().truncate().show(ui, show_disk, show_motor);
            let is_from_state = self.emulator.is_from_state(Medium::Disk(drive));
            let show_saving =
                |ui: &mut Ui| is_from_state && ui.button("Save to library…").clicked();
            let show_buttons = |ui: &mut Ui| {
                if ui.button("Insert…").clicked() {
                    self.open_library(ui.ctx(), Medium::Disk(drive));
                }
                ui.add_enabled_ui(has_disk, |ui| {
                    if ui.button("Eject").clicked() {
                        let eject = move |app: &mut Self| app.emulator.eject_disk(drive);
                        self.remove_media(|medium| medium == Medium::Disk(drive), eject);
                    }
                    if ui.checkbox(&mut is_protected, "Write-protected").changed() {
                        self.emulator.set_write_protected(drive, is_protected);
                    }
                });
            };
            if egui::Sides::new().show(ui, show_buttons, show_saving).1 {
                self.open_library_for_saving(ui.ctx(), Medium::Disk(drive), label);
            }
        }
    }

    /// Opens the library for the user to choose what to insert in a drive or in the cassette recorder.
    fn open_library(&mut self, ctx: &Context, target: Medium) {
        let inserted = match target {
            Medium::Disk(drive) => self.emulator.disk_images[drive].item.as_ref(),
            Medium::Tape => self.emulator.cassette.item.as_ref(),
        };
        self.library_window = LibraryWindow::for_medium(target, inserted);
        self.open_window(ctx, SecondaryWindow::Library);
    }

    /// Opens the library for the user to choose the label with which the tape or a disk is saved.
    fn open_library_for_saving(&mut self, ctx: &Context, medium: Medium, label: String) {
        self.library_window = LibraryWindow::for_saving(medium, label);
        self.open_window(ctx, SecondaryWindow::Library);
    }

    /// Shows the library, and does what the user asks for in its window.
    fn show_library(&mut self, ui: &mut Ui) {
        let drives = self.emulator.disk_unit().map_or(0, |unit| unit.drive_count());
        let import = self.imports.front().filter(|import| !import.has_question());
        let progress = import.map(|import| (import.count - import.files.len(), import.count));
        // What is saved can have been taken out in the meantime.
        let saved_medium = self.library_window.saved_medium();
        if saved_medium.is_some_and(|medium| !self.emulator.is_from_state(medium)) {
            self.library_window = LibraryWindow::default();
        }
        let (window, emulator) = (&mut self.library_window, &self.emulator);
        let kind = window.kind;
        let place = |label: &str| emulator.find_medium(&Item { kind, label: label.into() });
        let labels = emulator.library.labels(kind);
        let Some(action) = window.show(ui, labels, place, drives, progress) else { return };
        match action {
            Action::Import => {
                let dialog = AsyncFileDialog::new().set_title("Import files into the library");
                let extensions = ItemKind::ALL.map(ItemKind::extensions).concat();
                let dialog = dialog.add_filter("Disk and tape images", &extensions);
                self.file_dialog = Some(FileDialog {
                    request: Some(FileRequest::Import(dialog)),
                    window: None,
                    action: Box::new(|app, paths| {
                        app.open_files(paths, Some(SecondaryWindow::Library));
                    }),
                });
            }
            Action::StopImport => self.stop_import(),
            Action::NewDisk | Action::NewTape(_) => {
                let library = &mut self.emulator.library;
                let result = if let Action::NewTape(minutes) = action {
                    library.add_tape("Tape", &Tape::blank(minutes))
                } else {
                    library.add_disk("Disk", &Disk::unformatted(DISK_TRACKS))
                };
                if self.select_item(result) {
                    self.library_window.edit_label();
                }
            }
            Action::Insert(item, medium) => {
                self.insert_items(vec![(item, medium)]);
                if medium == Medium::Tape {
                    self.open_window(ui.ctx(), SecondaryWindow::CassetteRecorder);
                }
            }
            Action::Rename(item, label) => {
                if let Some(item) = self.emulator.rename_item(&item, &label) {
                    self.library_window.select(&item);
                }
            }
            Action::Duplicate(item) if self.emulator.save_item(&item) => {
                let result = self.emulator.library.duplicate(&item);
                self.select_item(result);
            }
            Action::Duplicate(_) => {}
            Action::Export(item) => self.export_item(item),
            Action::Delete(item) => self.emulator.delete_item(&item),
            Action::Save(medium, label, can_replace) => {
                let library = &self.emulator.library;
                let known = library.item(medium.kind(), label.trim()).filter(|_| !can_replace);
                if let Some(item) = known {
                    self.library_window.confirm_replacement(&item);
                } else if self.emulator.save_to_library(medium, &label) {
                    self.close_window(SecondaryWindow::Library);
                }
            }
        }
    }

    /// Selects an item in the library if it could be added, and tells the user otherwise. Returns whether it could.
    fn select_item(&mut self, result: Result<Item, String>) -> bool {
        result
            .map(|item| self.library_window.select(&item))
            .map_err(|error| self.emulator.errors.push(error))
            .is_ok()
    }

    /// Exports an item of the library to a file that the user chooses.
    fn export_item(&mut self, item: Item) {
        let extension = item.kind.export_extension();
        let dialog = AsyncFileDialog::new().set_title("Export for other programs");
        let dialog = dialog.add_filter(format!("{} image", extension.to_uppercase()), &[extension]);
        let request =
            FileRequest::Save(dialog.set_file_name(format!("{}.{extension}", item.label)));
        self.file_dialog = Some(FileDialog::new(request, move |app, path| {
            let emulator = &mut app.emulator;
            if !emulator.save_item(&item) {
                return;
            }
            let is_inserted = emulator.cassette.item.as_ref() == Some(&item);
            let load_level = is_inserted.then_some(emulator.cassette.load_level);
            let circuit = emulator.input_circuit();
            let result = emulator.library.export(&item, &path, circuit, load_level);
            emulator.errors.extend(result.err());
        }));
    }

    /// Saves what the printer has printed as a PDF document that the user selects.
    fn save_paper(&mut self) {
        let dialog = AsyncFileDialog::new().set_title("Save what was printed");
        let dialog = dialog.add_filter("PDF document", &["pdf"]).set_file_name("printer.pdf");
        self.file_dialog = Some(FileDialog::new(FileRequest::Save(dialog), move |app, path| {
            let document = app.printout.paper.pdf(app.emulator.peripherals.printer.form_length);
            app.emulator.errors.extend(files::write(&path, &document).err());
        }));
    }

    /// Removes and returns the request for a file dialog that the last contents of a window have made, if any.
    pub fn take_file_request(&mut self) -> Option<FileRequest> {
        self.file_dialog.as_mut().and_then(|dialog| dialog.request.take())
    }

    /// Carries out the action of the file dialog, which the user has closed, unless no file was chosen.
    pub fn close_file_dialog(&mut self, ctx: &Context, files: Vec<PathBuf>) {
        if let Some(dialog) = self.file_dialog.take().filter(|_| !files.is_empty()) {
            self.run_in(dialog.window, |app| (dialog.action)(app, files));
        }
        // The windows can be used again.
        ctx.request_repaint();
    }

    /// Shows the errors and the questions that come from a window, or from the main one if it is `None`, in front of
    /// its contents.
    pub fn show_dialogs(&mut self, ctx: &Context, window: Option<SecondaryWindow>) {
        let import_window = self.imports.front().and_then(|import| import.window);
        if self.shows_dialogs_of(import_window, window) {
            self.show_import_question(ctx);
        }
        if self.shows_dialogs_of(self.error_window, window) {
            self.show_errors(ctx);
        }
    }

    /// Asks the user which items to use if the library has other ones with the labels of those that were imported.
    fn show_import_question(&mut self, ctx: &Context) {
        let Some(import) = self.imports.front().filter(|import| import.has_question()) else {
            return;
        };
        self.input.set_capturing(false);
        let known = import.items.iter().filter(|(_, conversion)| conversion.is_some());
        let labels: Vec<_> = known.map(|(item, _)| item.label.as_str()).collect();
        let text = format!("The library has other items with these names:\n{}", labels.join("\n"));
        let is_inserting = import.destination.is_some();
        let buttons = |ui: &mut Ui| {
            if is_inserting && ui.button("Cancel").clicked() {
                ui.close();
            }
            let is_new = ui.button("Import as new").clicked().then_some(true);
            let label = if is_inserting { "Use from library" } else { "Skip" };
            let known = ui.button(label);
            // The machine runs on if nothing is inserted, and the user can be typing then.
            if is_inserting && ui.memory(|memory| memory.focused().is_none()) {
                known.request_focus();
            }
            is_new.or(known.clicked().then_some(false))
        };
        let (answer, is_closed) = show_dialog(ctx, "import", &text, buttons);
        let Some(is_new) = answer else {
            if is_closed {
                self.stop_import();
            }
            return;
        };
        let Some(import) = self.imports.front_mut() else { return };
        for (item, conversion) in std::mem::take(&mut import.items) {
            let item = match conversion.filter(|_| is_new) {
                Some(conversion) => import.add(&conversion, &mut self.emulator.library),
                None => Some(item),
            };
            import.items.extend(item.map(|item| (item, None)));
        }
    }

    /// Shows the errors in front of the contents of a window, with the choice to discard the changes that are not saved
    /// if something waits for it.
    fn show_errors(&mut self, ctx: &Context) {
        let errors = &mut self.emulator.errors;
        if errors.is_empty() {
            return;
        }
        // The dialog receives the keys, such as CTRL+C to copy its text, even if the user was choosing one to bind.
        self.input.set_capturing(false);
        // The same error can occur again while it is shown, such as when a disk cannot be saved.
        let mut seen = BTreeSet::new();
        errors.retain(|error| seen.insert(error.clone()));
        let can_discard = self.pending_action.is_some();
        let needs_disk_unit = errors.iter().any(|error| error == DISK_UNIT_MISSING);
        let buttons = |ui: &mut Ui| {
            if ui.button(if can_discard { "Cancel" } else { "Close" }).clicked() {
                ui.close();
            }
            let has_settings = needs_disk_unit && ui.button("Settings…").clicked();
            (can_discard && ui.button("Discard").clicked(), has_settings)
        };
        let ((is_discarded, has_settings), is_closed) =
            show_dialog(ctx, "errors", &errors.join("\n"), buttons);
        if !(is_discarded || has_settings || is_closed) {
            return;
        }
        let action = self.pending_action.take().filter(|_| is_discarded);
        self.emulator.errors.clear();
        if let Some(action) = action {
            self.run_in(self.error_window, action);
        }
        if has_settings {
            self.open_window(ctx, SecondaryWindow::Settings);
        }
    }

    /// Shows the contents of the main window.
    pub fn show(&mut self, ui: &mut Ui) {
        self.run_in(None, |app| app.show_main_contents(ui));
    }

    fn show_main_contents(&mut self, ui: &mut Ui) {
        self.open_dropped_files(ui, None);
        let is_full_screen_key = |event: &Event| {
            matches!(event, Event::Key { key: FULL_SCREEN_KEY, pressed: true, repeat: false, .. })
        };
        if ui.input(|input| input.events.iter().any(is_full_screen_key)) {
            toggle_full_screen(ui.ctx());
        }

        self.update_layout(ui.ctx());
        if !is_full_screen(ui.ctx()) {
            egui::Panel::top("menu").exact_size(MENU_HEIGHT).show(ui, |ui| self.show_menu(ui));
        }
        if self.layout.has_keycaps && self.emulator.machine.is_some() && !is_full_screen(ui.ctx()) {
            // The keyboard is as wide as the picture, and both are as large as the window lets them be.
            let available = ui.available_size();
            let proportions = content_proportions(self.layout);
            let width = available.x.min(available.y / proportions);
            let height = width * Keycaps::PROPORTIONS;
            let frame = egui::Frame::new();
            egui::Panel::bottom("keyboard").exact_size(height).frame(frame).show(ui, |ui| {
                self.keycaps.is_powered = self.emulator.is_powered();
                let machine = self.emulator.machine.as_ref();
                self.keycaps.is_n80sr_lamp_lit = self.keycaps.is_powered
                    && machine.is_some_and(|machine| machine.pc8001.is_n80sr_lamp_lit());
                self.keycaps.show(ui, Bindings::Keyboard(&mut self.keyboard), false);
            });
        } else {
            self.keycaps.release();
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(
            ui,
            |ui| {
                if self.emulator.machine.is_some() {
                    self.show_picture(ui);
                } else {
                    self.show_missing_roms(ui);
                }
            },
        );

        self.update_keyboard_focus(ui, None);
    }

    fn update_keyboard_focus(&mut self, ui: &Ui, window: Option<SecondaryWindow>) {
        // Focus loss releases the keys in InputHandler. A redraw of an inactive window must not
        // disconnect the keyboard of the focused one.
        if !ui.input(|input| input.focused) {
            return;
        }
        let has_errors =
            !self.emulator.errors.is_empty() && self.shows_dialogs_of(self.error_window, window);
        self.input.is_connected = matches!(window, None | Some(SecondaryWindow::ExternalKeyboard))
            && self.emulator.machine.is_some()
            && !self.has_dialog()
            && !has_errors
            && !ui.ctx().any_popup_open();
    }

    /// Returns the settings to be saved, except those of the main window.
    pub fn settings(&mut self) -> Settings {
        Settings {
            window_sizes: self.window_sizes.clone(),
            renderer: self.renderer.api,
            is_aspect_corrected: self.layout.is_aspect_corrected,
            monitor: self.crt.monitor,
            has_keycaps: self.layout.has_keycaps,
            key_bindings: self.keyboard.bindings(),
            external_key_bindings: self.external_keyboard.bindings(),
            button_bindings: self.controllers.changed_bindings(),
            is_eight_way: self.controllers.is_eight_way,
            ..self.emulator.settings()
        }
    }
}

/// Shows a text in front of the contents of a window, with buttons under it that are given from right to left. If the
/// window is too small for the text, it scrolls above them. Returns the result of the buttons, and whether the user has
/// closed the dialog.
fn show_dialog<T>(
    ctx: &Context,
    name: &str,
    text: &str,
    buttons: impl FnOnce(&mut Ui) -> T,
) -> (T, bool) {
    /// The space around the text for the margins and the buttons.
    const MARGINS: Vec2 = vec2(20.0, 50.0);

    let text_size = ctx.content_rect().size() - MARGINS;
    // Each window has its own clock, which starts when it is opened. If the dialog had the same ID in all of them, egui
    // would compare these times to animate its scroll bars, which would then appear without need, over the last line of
    // the text.
    let id = egui::Id::unique((name, ctx.viewport_id()));
    let response = egui::Modal::new(id).show(ctx, |ui| {
        // The dialog would otherwise keep the width that it had in a larger window.
        ui.set_max_width(text_size.x.min(ui.spacing().default_area_size.x));
        let area = egui::ScrollArea::vertical().max_height(text_size.y).min_scrolled_height(0.0);
        area.show(ui, |ui| ui.label(text));
        ui.add_space(8.0);
        egui::Sides::new().show(ui, |_| (), buttons).1
    });
    let is_closed = response.should_close();
    (response.inner, is_closed)
}

/// Shows the choice of the machine, with what can be chosen of its board.
fn configure_machine(
    ui: &mut Ui,
    draft: &mut SettingsDraft,
    midi_devices: &midi::Devices,
    mono: bool,
) {
    egui::Grid::new("machine").num_columns(2).show(ui, |ui| {
        ui.label("Model");
        ui.horizontal(|ui| {
            for model in settings::Model::ALL {
                ui.radio_value(&mut draft.model, model, model.to_string());
            }
        });
        ui.end_row();

        match draft.model {
            settings::Model::Pc8001 => {
                ui.label("RAM");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut draft.ram, Ram::Kb16, "16 KB");
                    ui.radio_value(&mut draft.ram, Ram::Kb32, "32 KB");
                });
            }
            settings::Model::Pc8001Mk2 => {
                ui.label("Starts with");
                ui.horizontal(|ui| {
                    let basic = &mut draft.pc8001mk2.basic;
                    ui.radio_value(basic, Basic::N80, "N80-BASIC");
                    ui.radio_value(basic, Basic::N, "N-BASIC");
                });
                let slots = &mut draft.pc8001mk2.slots;
                for index in [0, 1] {
                    ui.end_row();
                    let name = format!("Slot {}", index + 1);
                    let label = ui.label(&name);
                    let mut cards = vec![
                        (Mk2Slot::Empty, "None"),
                        (Mk2Slot::Pc8012_02, "PC-8012-02 (32 KB)"),
                        (Mk2Slot::Pc8801_02, "PC-8801-02 (128 KB)"),
                        (Mk2Slot::Pcg8200, "PCG-8200"),
                        (Mk2Slot::Gsx8800, "GSX-8800 (sound)"),
                        (Mk2Slot::Pc8801_10, "PC-8801-10 (sound)"),
                    ];
                    // Two cards of these models would have the same ports.
                    let other = slots[1 - index];
                    if [Mk2Slot::Pcg8200, Mk2Slot::Pc8801_10].contains(&other) {
                        cards.retain(|(card, _)| *card != other);
                    }
                    show_choice(ui, &name, &mut slots[index], &cards).labelled_by(label.id);
                }
            }
            settings::Model::Pc8001Mk2Sr => {
                ui.label("Starts with");
                ui.horizontal(|ui| {
                    let basic = &mut draft.pc8001mk2sr.basic;
                    ui.radio_value(basic, Mk2SrBasic::N80Sr, "N80SR-BASIC");
                    ui.radio_value(basic, Mk2SrBasic::N80, "N80-BASIC");
                    ui.radio_value(basic, Mk2SrBasic::N, "N-BASIC");
                });
                ui.end_row();
                // This has no effect in N80SR-BASIC, but still matters to a machine that starts with it, as holding
                // SHIFT starts N80-BASIC instead.
                ui.label("Speed mode");
                ui.horizontal(|ui| {
                    let has_standard_speed = &mut draft.pc8001mk2sr.has_standard_speed;
                    ui.radio_value(has_standard_speed, false, "High speed");
                    ui.radio_value(has_standard_speed, true, "Standard");
                });
                ui.end_row();
                let label = ui.label("Slot");
                // The machine has bank 0 of a PC-8012-02 itself.
                let small_card = RamCard::Pc8012_02(RamCardJumpers::bank(1));
                let large_card = RamCard::Pc8801_02 { number: 0 };
                let cards = [
                    (None, "None"),
                    (Some(Mk2Card::Ram(small_card)), "PC-8012-02 (32 KB)"),
                    (Some(Mk2Card::Ram(large_card)), "PC-8801-02 (128 KB)"),
                    (Some(Mk2Card::SoundBoard(SoundBoard::Gsx8800(Ports::A0))), "GSX-8800 (sound)"),
                    (Some(Mk2Card::SoundBoard(SoundBoard::Pc8801_10)), "PC-8801-10 (sound)"),
                ];
                let card = &mut draft.pc8001mk2sr.card;
                show_choice(ui, "Slot", card, &cards).labelled_by(label.id);
            }
        }
        ui.end_row();

        if draft.has_pc8801_10() {
            ui.label("PC-8801-10 output");
            ui.horizontal(|ui| {
                let output = &mut draft.pc8801_10_output;
                ui.radio_value(output, BoardOutput::Speaker, "Speaker (mono)");
                ui.radio_value(output, BoardOutput::Stereo, "Line out (stereo)");
                if mono {
                    ui.label("This device plays the mono mix.");
                }
            });
            ui.end_row();

            let devices = [
                ("MIDI output", &mut draft.midi.output, &midi_devices.outputs),
                ("MIDI input", &mut draft.midi.input, &midi_devices.inputs),
            ];
            for (name, device, devices) in devices {
                let label = ui.label(name);
                show_midi_choice(ui, name, device, devices).labelled_by(label.id);
                ui.end_row();
            }
        }

        let is_mk2 = draft.model != settings::Model::Pc8001;
        let rates = &mut draft.peripherals.serial_rates;
        configure_serial_rate(ui, "Serial port", SerialPort::Machine, is_mk2, rates);
    });
    match draft.model {
        settings::Model::Pc8001 => {}
        settings::Model::Pc8001Mk2 => {
            ui.checkbox(&mut draft.pc8001mk2.has_memory_wait, "Memory wait");
        }
        settings::Model::Pc8001Mk2Sr => {
            ui.checkbox(&mut draft.pc8001mk2sr.has_memory_wait, "Memory wait");
        }
    }
}

/// Shows the choice of the expansion unit, with what can be chosen of it below.
fn configure_expansion(ui: &mut Ui, draft: &mut SettingsDraft) {
    for unit in ExpansionUnit::ALL {
        // Its button stays the same one, with the focus, when the contents of another unit disappear.
        ui.push_id(unit.to_string(), |ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut draft.expansion.unit, unit, unit.to_string());
                ui.weak(unit.description());
            });
            let has_settings = !matches!(unit, ExpansionUnit::None | ExpansionUnit::Pc8033);
            if draft.expansion.unit == unit && has_settings {
                ui.indent("expansion unit", |ui| match unit {
                    ExpansionUnit::None | ExpansionUnit::Pc8033 => {}
                    ExpansionUnit::Pc8011 => configure_pc8011(ui, draft),
                    ExpansionUnit::Pc8012 => {
                        configure_ram_cards(ui, &mut draft.expansion.pc8012, 0, PC8012_SLOTS);
                    }
                    ExpansionUnit::Pc8013 => {
                        configure_ram_cards(ui, &mut draft.expansion.pc8013, 1, 1 + PC8013_SLOTS);
                    }
                });
            }
        });
    }
}

/// Shows the rate of a serial port with the given label, in a row of a grid.
fn configure_serial_rate(
    ui: &mut Ui,
    label: &str,
    port: SerialPort,
    is_mk2: bool,
    rates: &mut [SerialRate; 3],
) {
    let label = ui.label(label);
    let rate = &mut rates[port.index()];
    let mut choices = serial::RATES.to_vec();
    choices.retain(|(choice, _)| port.rates(is_mk2).contains(choice));
    // The other model may not have the rate that was chosen.
    if !choices.iter().any(|(choice, _)| choice == rate) {
        *rate = SerialRate::default();
    }
    show_choice(ui, ("serial rate", port.index()), rate, &choices).labelled_by(label.id);
    ui.end_row();
}

fn configure_pc8011(ui: &mut Ui, draft: &mut SettingsDraft) {
    let has_proms = draft.roms.image(draft.model, Kind::Pc8011Proms).is_some();
    let choice = &mut draft.expansion.pc8011;
    egui::Grid::new("PC-8011").num_columns(2).show(ui, |ui| {
        ui.label("RAM");
        ui.horizontal(|ui| {
            for (packs, size) in ["None", "16 KB", "32 KB"].into_iter().enumerate() {
                ui.radio_value(&mut choice.memory_packs, packs, size);
            }
        });
        ui.end_row();

        let label = ui.label("Memory at reset");
        ui.horizontal(|ui| {
            // Without PROMs, the memory of the PC-8001 is shown, but the setting is kept for when they have an image.
            let mut without_proms = Pc8011ResetMode::Mode0;
            let mode = if has_proms { &mut choice.reset_mode } else { &mut without_proms };
            ui.add_enabled_ui(has_proms, |ui| {
                let modes = [
                    (Pc8011ResetMode::Mode0, "PC-8001 ROM"),
                    (Pc8011ResetMode::Mode1, "PROMs at 0000-1FFF"),
                    (Pc8011ResetMode::Mode3, "PROMs at 6000-7FFF"),
                ];
                show_choice(ui, "PC-8011 reset mode", mode, &modes).labelled_by(label.id);
            });
            if !has_proms {
                ui.weak("Needs the PC-8011 PROMs");
            }
        });
        ui.end_row();

        let rates = &mut draft.peripherals.serial_rates;
        configure_serial_rate(ui, "Serial channel 1", SerialPort::Pc8011(0), false, rates);
        configure_serial_rate(ui, "Serial channel 2", SerialPort::Pc8011(1), false, rates);

        let switches = &mut draft.peripherals.ieee488_switches;
        let label = ui.label("IEEE-488 address");
        ui.add(egui::DragValue::new(&mut switches.address).range(0..=30)).labelled_by(label.id);
        ui.end_row();

        ui.label("IEEE-488 mode");
        ui.horizontal(|ui| {
            ui.radio_value(&mut switches.is_slave, false, "Master");
            ui.radio_value(&mut switches.is_slave, true, "Slave");
        });
        ui.end_row();
    });
}

/// Shows the numbers of RAM cards in the given number of slots, with the lowest number of PC-8012-02 cards.
fn configure_ram_cards(ui: &mut Ui, choice: &mut RamCardChoice, min: usize, slots: usize) {
    let max_pc8012_02 = choice.max_pc8012_02().min(slots.saturating_sub(choice.pc8801_02));
    let max_pc8801_02 = usize::from(RAM_CARD_BANKS).min(slots.saturating_sub(choice.pc8012_02));
    egui::Grid::new("RAM cards").num_columns(3).show(ui, |ui| {
        for (label, size, count, range) in [
            ("PC-8012-02 RAM cards", 32, &mut choice.pc8012_02, min..=max_pc8012_02),
            ("PC-8801-02 RAM cards", 128, &mut choice.pc8801_02, 0..=max_pc8801_02),
        ] {
            let label = ui.label(label);
            ui.add(egui::DragValue::new(count).range(range)).labelled_by(label.id);
            ui.weak(format!("{} KB", size * *count));
            ui.end_row();
        }
    });
}

/// Shows the choice of the ports of the printer and of the plotter, each with the options of the device. Both can be
/// connected to the printer port of the machine, which the last one that is chosen takes.
fn configure_printer_and_plotter(ui: &mut Ui, draft: &mut SettingsDraft) {
    let mut printer_ports = vec![(None, "None"), (Some(PrinterPort::Machine), "Printer port")];
    // The PC-80S31 has no printer port.
    if draft.disk_unit().is_some_and(|unit| unit != Model::Pc80S31) {
        printer_ports.push((Some(PrinterPort::DiskUnit), "Disk unit printer port"));
    }
    let mut plotter_ports = vec![(None, "None"), (Some(PlotterPort::Printer), "Printer port")];
    if draft.model == settings::Model::Pc8001 && draft.expansion.unit == ExpansionUnit::Pc8011 {
        plotter_ports.push((Some(PlotterPort::Pc8011), "PC-8011 parallel port"));
    }
    let peripherals = &mut draft.peripherals;
    let shared_port = (Some(PrinterPort::Machine), Some(PlotterPort::Printer));

    let mut is_connected = false;
    ui.horizontal(|ui| {
        is_connected = show_port(ui, "Printer", &mut peripherals.printer_port, &printer_ports);
        if is_connected {
            configure_printer(ui, &mut peripherals.printer);
        }
    });
    if is_connected {
        configure_printer_options(ui, &mut peripherals.printer);
    }
    if (peripherals.printer_port, peripherals.plotter_port) == shared_port {
        peripherals.plotter_port = None;
    }
    ui.horizontal(|ui| {
        if show_port(ui, "Plotter", &mut peripherals.plotter_port, &plotter_ports) {
            plotter::show_mode(ui, &mut peripherals.plotter_mode);
        }
    });
    if (peripherals.printer_port, peripherals.plotter_port) == shared_port {
        peripherals.printer_port = None;
    }
}

/// Shows the choice of the port of a device among those that the machine has, and returns whether the device is
/// connected. Another port is shown as none, but stays chosen for when the machine has it again.
fn show_port<T: Copy + PartialEq>(
    ui: &mut Ui,
    device: &str,
    port: &mut Option<T>,
    ports: &[(Option<T>, &str)],
) -> bool {
    let current = port.filter(|port| ports.iter().any(|(choice, _)| *choice == Some(*port)));
    let mut choice = current;
    let label = ui.label(device);
    show_choice(ui, device, &mut choice, ports).labelled_by(label.id);
    if choice != current {
        *port = choice;
    }
    choice.is_some()
}

/// Shows a choice of the model of the printer and of its country, and the button that unfolds its options. Another
/// model comes with the country that NEC sets it for.
fn configure_printer(ui: &mut Ui, configuration: &mut printer::Configuration) {
    let model = configuration.model;
    egui::ComboBox::from_id_salt("printer model").selected_text(model.to_string()).show_ui(
        ui,
        |ui| {
            for choice in printer::Model::ALL {
                if ui.selectable_label(choice == model, choice.to_string()).clicked()
                    && choice != model
                {
                    let country = printer::Configuration::from(choice).country;
                    *configuration =
                        printer::Configuration { model: choice, country, ..*configuration };
                }
            }
        },
    );
    ui.label("Country");
    egui::ComboBox::from_id_salt("printer country")
        .selected_text(configuration.country.to_string())
        .width(0.0)
        .show_ui(ui, |ui| {
            for choice in Country::ALL {
                ui.selectable_value(&mut configuration.country, choice, choice.to_string());
            }
        });
    let mut options = printer_options(ui);
    if ui.add(egui::Button::new("Options").selected(options.is_open())).clicked() {
        options.toggle(ui);
        options.store(ui.ctx());
    }
}

/// Returns whether the options of the printer are unfolded, which they are not at first.
fn printer_options(ui: &Ui) -> CollapsingState {
    let id = egui::Id::unique("printer options");
    CollapsingState::load_with_default_open(ui.ctx(), id, false)
}

/// Shows the options of the printer under its model, if they are unfolded. They are those of its DIP switches, in their
/// order and with the terms of its manual (PC-8023A-C User's Manual, pp. 34-37).
fn configure_printer_options(ui: &mut Ui, configuration: &mut printer::Configuration) {
    printer_options(ui).show_body_unindented(ui, |ui| {
        ui.indent("printer options", |ui| {
            egui::Grid::new("printer options").num_columns(2).show(ui, |ui| {
                let lengths =
                    [(FormLength::Lines66, "66 lines"), (FormLength::Lines72, "72 lines")];
                show_option(ui, "Page length", &mut configuration.form_length, lengths);
                let choices = [(true, "Valid"), (false, "Invalid")];
                show_option(ui, "DC1 and DC3", &mut configuration.has_selection_codes, choices);
                let choices = [(true, "With LF"), (false, "Without LF")];
                show_option(ui, "Full line", &mut configuration.has_full_line_feed, choices);
                let choices = [(false, "CR only"), (true, "CR, LF, VT and FF")];
                show_option(
                    ui,
                    "Print command",
                    &mut configuration.are_feeds_print_commands,
                    choices,
                );
                let choices = [(false, "CR"), (true, "CR+LF")];
                show_option(ui, "CR function", &mut configuration.has_return_feed, choices);
                let choices = [(true, "Slashed"), (false, "Plain")];
                show_option(ui, "Zero", &mut configuration.has_slashed_zero, choices);
                let numbers = [
                    (None, "None"),
                    (Some(0), "0"),
                    (Some(1), "1"),
                    (Some(2), "2"),
                    (Some(3), "3"),
                ];
                show_option(ui, "Device number", &mut configuration.device_number, numbers);
                let choices = [(false, "Pica"), (true, "Proportional")];
                let is_proportional = &mut configuration.is_initially_proportional;
                show_option(ui, "Power-on print mode", is_proportional, choices);
                let choices = [(false, "8 bits"), (true, "7 bits")];
                show_option(ui, "Data", &mut configuration.has_7_bit_codes, choices);
                let choices = [(true, "Select"), (false, "Deselect")];
                let is_selected = &mut configuration.is_initially_selected;
                show_option(ui, "Power-on mode", is_selected, choices);
            });
        });
    });
}

/// Shows a row of a grid with the values that an option can have.
fn show_option<T: PartialEq, const N: usize>(
    ui: &mut Ui,
    label: &str,
    value: &mut T,
    choices: [(T, &str); N],
) {
    ui.label(label);
    ui.horizontal(|ui| {
        for (choice, name) in choices {
            ui.radio_value(value, choice, name);
        }
    });
    ui.end_row();
}

/// Shows the access lamp of a drive of the disk unit with the given level of light, from 0 to 1. It is red (NEC,
/// PC-8031B/32B Mini Disk Unit Reference Manual, inserted sheet).
fn show_drive_lamp(ui: &mut Ui, drive: usize, level: f32) {
    const OFF: Color32 = Color32::from_rgb(24, 8, 8);
    const ON: Color32 = Color32::from_rgb(255, 60, 44);

    let radius = ui.text_style_height(&egui::TextStyle::Body) * 0.3;
    let (area, response) = ui.allocate_exact_size(Vec2::splat(2.0 * radius), egui::Sense::hover());
    // The level is that of the light, to which the values of an sRGB color are not proportional.
    let color = egui::lerp(egui::Rgba::from(OFF)..=egui::Rgba::from(ON), level);
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter().circle(area.center(), radius, color, border);
    response.widget_info(|| {
        let name = format!("Lamp of drive {}", drive + 1);
        egui::WidgetInfo::labeled(egui::Role::Image, true, name)
    });
}

/// Draws the symbol of a key of the cassette recorder, which is Pause if it has no mode. The fonts lack these symbols,
/// or have them in different sizes.
fn paint_recorder_symbol(painter: &egui::Painter, center: Pos2, color: Color32, key: Option<Mode>) {
    let triangle = |base: f32, tip: f32| {
        let points = [vec2(base, -5.0), vec2(tip, 0.0), vec2(base, 5.0)];
        let points = points.map(|point| center + point).to_vec();
        painter.add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
    };
    let bar = |left: f32, right: f32| {
        let area = Rect::from_min_max(center + vec2(left, -5.0), center + vec2(right, 5.0));
        painter.rect_filled(area, 0.0, color);
    };
    match key {
        Some(Mode::Record) => {
            painter.circle_filled(center, 5.0, color);
        }
        Some(Mode::Play) => triangle(-4.0, 5.0),
        Some(Mode::Rewind) => {
            triangle(0.0, -7.0);
            triangle(7.0, 0.0);
        }
        Some(Mode::FastForward) => {
            triangle(-7.0, 0.0);
            triangle(0.0, 7.0);
        }
        Some(Mode::Stop) => bar(-5.0, 5.0),
        None => {
            bar(-5.0, -2.0);
            bar(2.0, 5.0);
        }
    }
}

/// Shows a list to choose a value from, by the name of each one.
fn show_choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    value: &mut T,
    choices: &[(T, &str)],
) -> egui::Response {
    let selected = choices.iter().find(|(choice, _)| choice == value);
    let selected = selected.map_or("", |(_, name)| name);
    let list = egui::ComboBox::from_id_salt(id).selected_text(selected).show_ui(ui, |ui| {
        for (choice, name) in choices {
            ui.selectable_value(value, *choice, *name);
        }
    });
    list.response
}

/// Shows a list to choose a MIDI device from. The chosen one is there even if it is not connected.
fn show_midi_choice(
    ui: &mut Ui,
    id: &str,
    device: &mut Option<String>,
    devices: &[String],
) -> egui::Response {
    let selected = match device {
        None => "None".into(),
        Some(name) if devices.contains(name) => name.clone(),
        Some(name) => format!("{name} (not connected)"),
    };
    let list = egui::ComboBox::from_id_salt(id).selected_text(selected).show_ui(ui, |ui| {
        ui.selectable_value(device, None, "None");
        for name in devices {
            ui.selectable_value(device, Some(name.clone()), name);
        }
    });
    list.response
}

/// Returns the drives of a model of disk unit (see [`Model`]).
fn disk_unit_drives(model: Model) -> &'static str {
    match model {
        Model::Pc8031 | Model::Pc8031_1W => "2 drives, 1 side, 35 tracks",
        Model::Pc8031_1V => "1 drive, 1 side, 35 tracks",
        Model::Pc8031_2W | Model::Pc80S31 => "2 drives, 2 sides, 40 tracks",
    }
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

/// Returns the size that the main window needs to show the picture at the given scale, below the menu and above the
/// keyboard if it is shown. It is in points, which are pixels unless the screen of the host is scaled.
pub fn main_window_size(scale: f32, layout: Layout) -> Vec2 {
    let width = Monitor::WIDTH as f32 * scale;
    vec2(width, width * content_proportions(layout) + MENU_HEIGHT)
}

/// Returns the height of the picture, and of the keyboard if it is shown, for a width of 1.
fn content_proportions(layout: Layout) -> f32 {
    let keycaps = if layout.has_keycaps { Keycaps::PROPORTIONS } else { 0.0 };
    let picture = layout.picture_size();
    picture.y / picture.x + keycaps
}

/// Returns the largest size of the picture that fits in the given one with its proportions, in pixels.
fn fit_picture(available: Vec2, layout: Layout) -> Vec2 {
    let size = layout.picture_size();
    size * (available / size).min_elem()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expansion::Pc8011Choice;
    use crate::keyboard::Position;
    use crate::roms::tests::{add, image, remove};
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::{NodeT, Queryable};
    use egui_kittest::Harness;
    use hacchi::pc8001::Mk2SrConfiguration;
    use hacchi::pcg::Voices;
    use std::io::Write;
    use tempfile::NamedTempFile;
    use winit::keyboard::KeyCode;

    /// The margin that the test harness adds around the window, in points.
    const WINDOW_MARGIN: f32 = 8.0;

    /// Returns a temporary file with a ROM image that begins with the given bytes, and is blank after them.
    fn rom_image(kind: Kind, start: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(&image(kind, start).contents).unwrap();
        file
    }

    /// Returns a test harness that runs the application with the given files open. It only has one window, so the
    /// secondary windows are shown inside the main one.
    fn harness(files: Vec<PathBuf>) -> Harness<'static, App> {
        // The folder of the library is there for as long as the harness.
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().to_path_buf();
        let show = move |ui: &mut Ui, app: &mut App| {
            assert!(directory.path().exists());
            app.update();
            app.show(ui);
            // Each window takes the request that its contents have made.
            app.take_file_request();
            for window in app.open_windows.clone() {
                let (size, min_size) = app.window_size(window);
                // They leave the menu uncovered.
                egui::Window::new(window.title())
                    .default_pos(egui::pos2(0.0, 2.0 * MENU_HEIGHT))
                    .default_size(size)
                    .min_size(min_size)
                    .show(ui.ctx(), |ui| app.show_window(ui, window));
                app.take_file_request();
                app.show_dialogs(ui.ctx(), Some(window));
            }
            app.show_dialogs(ui.ctx(), None);
        };
        let library = Library::new(folder);
        let app = App::new(&Context::default(), None, Settings::default(), library, None, files);
        // The harness has a context of its own, which needs the same fonts, and adds a margin.
        let builder = Harness::builder().with_context_setup(crate::keycaps::load_badge_fonts);
        let size = main_window_size(2.0, app.layout);
        builder.with_size(size + Vec2::splat(2.0 * WINDOW_MARGIN)).build_ui_state(show, app)
    }

    /// Returns a window that opens ROM images of the given kinds.
    fn window(kinds: &[Kind]) -> Harness<'static, App> {
        let roms: Vec<_> = kinds.iter().map(|kind| rom_image(*kind, &[])).collect();
        harness(roms.iter().map(|rom| rom.path().into()).collect())
    }

    /// Clicks on a widget, then waits for the window to change.
    fn click(window: &mut Harness<App>, label: &str) {
        window.get_by_label(label).click();
        window.run_steps(5);
    }

    /// Opens files that were dropped on a window, and waits until all are imported, or until the user has to choose
    /// which items to use.
    fn open_files(
        window: &mut Harness<App>,
        files: impl IntoIterator<Item = PathBuf>,
        target: Option<SecondaryWindow>,
    ) {
        window.state_mut().open_files(files, target);
        while window.state().is_importing() {
            window.run_steps(1);
        }
        window.run_steps(5);
    }

    /// Connects a disk unit to a PC-8001.
    fn connect_disk_unit(window: &mut Harness<App>) {
        let firmware = (Kind::Pc8031, image(Kind::Pc8031, &[]));
        let mut draft = window.state().emulator.settings_draft();
        draft.import_roms(&[firmware]);
        draft.expansion.unit = ExpansionUnit::Pc8033;
        draft.peripherals.has_disk_unit = true;
        window.state_mut().emulator.apply_settings(&draft);
        window.run_steps(5);
    }

    #[test]
    fn picture_size() {
        let mut layout =
            Layout { scan_rate: ScanRate::Khz15, is_aspect_corrected: false, has_keycaps: false };
        assert_eq!(vec2(1440.0, 896.0), fit_picture(vec2(1440.0, 1300.0), layout));
        assert_eq!(vec2(1080.0, 672.0), fit_picture(vec2(3000.0, 672.0), layout));
        assert_eq!(vec2(360.0, 224.0), fit_picture(vec2(360.0, 1000.0), layout));
        // Dots are 7/3 as high as they are wide.
        layout.is_aspect_corrected = true;
        let stretched = fit_picture(vec2(1080.0, 2000.0), layout);
        assert_eq!(1080.0, stretched.x);
        assert!((stretched.y - 1080.0 * 224.0 / 720.0 * 7.0 / 3.0).abs() < 0.01);
        // Those of 24 kHz are square.
        layout.scan_rate = ScanRate::Khz24;
        assert_eq!(vec2(1440.0, 848.0), fit_picture(vec2(1440.0, 1300.0), layout));
    }

    /// A window opens with the size that it had when it was last open, or with its own otherwise, but never smaller
    /// than its minimum.
    #[test]
    fn window_sizes() {
        let mut window = window(&[]);
        let app = window.state_mut();
        let printer = SecondaryWindow::Printer;
        assert_eq!((vec2(440.0, 600.0), vec2(300.0, 300.0)), app.window_size(printer));
        app.window_sizes.insert(printer, vec2(200.0, 400.0));
        assert_eq!((vec2(300.0, 400.0), vec2(300.0, 300.0)), app.window_size(printer));
        assert_eq!(app.settings().window_sizes, app.window_sizes);
    }

    /// The window opens with the size that the menu gives it for a picture at twice its size.
    #[test]
    fn default_size() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.run_steps(5);
        assert_eq!(2.0, window.state().picture_scale);
        // The menu is as high as its entries, with their margins and the line below them.
        let entry = window.get_by_label("View").rect();
        let top = entry.top() - WINDOW_MARGIN;
        assert_eq!(MENU_HEIGHT, entry.height() + 2.0 * top + 1.0);
        click(&mut window, "View");
        window.get_by_label("Size 2×").click();
        window.step();
        let size = main_window_size(2.0, window.state().layout);
        let commands = &window.output().viewport_output[&ViewportId::ROOT].commands;
        assert!(commands.contains(&ViewportCommand::InnerSize(size)), "{commands:?}");
    }

    /// Dots are blended unless they take up a whole number of pixels, even if the window takes its size while the
    /// machine is paused. With the corrected aspect ratio, they are 3x7 pixels at a scale of 3.
    #[test]
    fn paused_picture() {
        let context = Context::default();
        let roms = [rom_image(Kind::NBasic, &[]), rom_image(Kind::Characters, &[])];
        let files = roms.iter().map(|rom| rom.path().into()).collect();
        let folder = tempfile::tempdir().unwrap();
        let library = Library::new(folder.path().into());
        let mut app = App::new(&context, None, Settings::default(), library, None, files);
        app.emulator.is_paused = true;
        for (is_aspect_corrected, scale, filter) in [
            (false, 2.0, TextureOptions::NEAREST),
            (false, 1.5, TextureOptions::LINEAR),
            (true, 3.0, TextureOptions::NEAREST),
            (true, 2.0, TextureOptions::LINEAR),
        ] {
            app.layout.is_aspect_corrected = is_aspect_corrected;
            let show = |app: &mut App| {
                let size = main_window_size(scale, app.layout);
                let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, size));
                let input = egui::RawInput { screen_rect, ..Default::default() };
                context.run_ui(input, |ui| app.show(ui)).textures_delta
            };
            let mut textures = show(&mut app);
            assert_eq!(scale, app.picture_scale);
            let picture = textures.set[&app.texture.id()].last().unwrap();
            assert_eq!(filter, picture.options);
            // egui panics if they are dropped, since nothing has drawn them.
            textures.clear();
        }
    }

    /// The window names the images that are missing, and the machine starts once it has them. An invalid one does not
    /// restart it.
    #[test]
    fn open_roms() {
        let mut window = window(&[Kind::NBasic]);
        assert!(window.state().emulator.machine.is_none());
        window.get_by_label("Missing ROM images");
        assert!(window.query_by_label("N-BASIC ROM (24 KB)").is_none());
        window.get_by_label("Character generator ROM (2 KB)");
        // The keyboard is only drawn with a machine.
        click(&mut window, "Keyboard");
        click(&mut window, "Show the keyboard");
        assert!(!window.state().layout.has_keycaps);
        window.key_press(Key::Escape);

        let characters = rom_image(Kind::Characters, &[]);
        open_files(&mut window, [characters.path().into()], None);
        assert!(window.state().emulator.machine.is_some());
        assert!(window.query_by_label("Missing ROM images").is_none());

        window.state_mut().emulator.is_paused = true;
        characters.as_file().set_len(100).unwrap();
        open_files(&mut window, [characters.path().into()], None);
        assert!(window.state().emulator.is_paused);
        window.get_by_label_contains("cannot be used: its format is not known.");
        click(&mut window, "Close");
        assert!(window.query_by_label_contains("cannot be used").is_none());
    }

    /// Errors can be closed even once their window is as small as possible, where a long text scrolls above the button.
    /// An error that has occurred several times is only shown once.
    #[test]
    fn errors() {
        for kind in [SecondaryWindow::CassetteRecorder, SecondaryWindow::DiskUnit] {
            let mut app = App::new(
                &Context::default(),
                None,
                Settings::default(),
                Library::new("".into()),
                None,
                vec![],
            );
            let errors: Vec<_> = (1..=10).map(|disk| format!("Disk {disk} is missing.")).collect();
            app.open_windows.insert(kind);
            app.run_in(Some(kind), |app| app.emulator.errors = [errors.clone(), errors].concat());
            let (_, size) = app.window_size(kind);
            let show = move |ui: &mut Ui, app: &mut App| {
                app.show_window(ui, kind);
                app.show_dialogs(ui.ctx(), Some(kind));
            };
            let mut window = Harness::builder().with_size(2.0 * size).build_ui_state(show, app);
            window.run_steps(5);
            assert_eq!(10, window.state().emulator.errors.len());
            window.set_size(size);
            window.run_steps(5);
            let button = window.get_by_label("Close").rect();
            assert!(Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(button), "{button}");
            click(&mut window, "Close");
            assert!(window.state().emulator.errors.is_empty());
        }
    }

    /// Errors are only shown in the window that they come from, or in the main one once it is closed.
    #[test]
    fn error_windows() {
        const SETTINGS: Option<SecondaryWindow> = Some(SecondaryWindow::Settings);
        let mut window = window(&[]);
        let file = NamedTempFile::new().unwrap();
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        // The main window has the first button.
        for (index, expected) in [(1, SETTINGS), (0, None), (1, SETTINGS)] {
            window.query_all_by_label("Import…").nth(index).unwrap().click();
            window.run_steps(5);
            let app = window.state_mut();
            app.close_file_dialog(&Context::default(), vec![file.path().into()]);
            let shows = |other| app.shows_dialogs_of(app.error_window, other);
            assert_eq!((1, true), (app.emulator.errors.len(), shows(expected)));
            assert_ne!(shows(SETTINGS), shows(None));
            window.run_steps(5);
            click(&mut window, "Close");
            assert!(window.state().emulator.errors.is_empty());
        }
        let app = window.state_mut();
        app.run_in(SETTINGS, |app| app.emulator.errors.push("error".into()));
        app.close_window(SecondaryWindow::Settings);
        assert!(app.shows_dialogs_of(app.error_window, None));
    }

    /// The text of an error can be selected and copied while there are two windows. If the user was choosing a key to
    /// bind, CTRL+C is not taken for it.
    #[test]
    fn copied_errors() {
        use egui::{Event, Modifiers, OutputCommand, PointerButton, RawInput, Shape};

        let context = Context::default();
        context.set_embed_viewports(false);
        crate::keycaps::load_badge_fonts(&context);
        let mut app =
            App::new(&context, None, Settings::default(), Library::new("".into()), None, vec![]);
        let layout = SecondaryWindow::KeyboardLayout;
        let (size, _) = app.window_size(layout);
        let mut time = 0.0;
        // Draws both windows for each event, which the second one receives, and returns its last output.
        let mut draw = |app: &mut App, events: &[Event]| {
            let mut output = egui::FullOutput::default();
            for event in events {
                time += 0.1;
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(time + 10.0),
                    ..Default::default()
                };
                let mut main = context.run_ui(input.clone(), |ui| {
                    ui.ctx().show_viewport_deferred(layout.id(), Default::default(), |_, _| ());
                    app.show_dialogs(ui.ctx(), None);
                });
                input.viewport_id = layout.id();
                input.viewports = [(layout.id(), Default::default())].into_iter().collect();
                input.time = Some(time);
                input.events.push(event.clone());
                output = context.run_ui(input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.show_window(ui, layout));
                    app.show_dialogs(ui.ctx(), Some(layout));
                });
                // egui expects the changes to the textures to be used.
                main.textures_delta.clear();
                output.textures_delta.clear();
            }
            output
        };
        let drag = |from, to| {
            let button = |pos, pressed| {
                let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
                Event::PointerButton { pos, button, pressed, modifiers }
            };
            let move_to = Event::PointerMoved;
            [move_to(from), button(from, true), move_to(to), button(to, false), Event::Copy]
        };

        let key = (0.45 * size).to_pos2();
        draw(&mut app, &drag(key, key));
        assert!(app.input.is_capturing);

        let error = "Disk 1 is missing.";
        app.open_windows.insert(layout);
        app.run_in(Some(layout), |app| app.emulator.errors.push(error.to_string()));
        let output = draw(&mut app, &[Event::Copy, Event::Copy, Event::Copy]);
        assert!(!app.input.is_capturing);
        let text = output.shapes.iter().find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.text() == error => Some(text.visual_bounding_rect()),
            _ => None,
        });
        let text = text.unwrap();
        let output = draw(&mut app, &drag(text.left_center(), text.right_center()));
        let copied = OutputCommand::CopyText(error.to_string());
        assert!(output.platform_output.commands.contains(&copied));
    }

    /// Chooses a value in the first list that has the given one.
    fn choose(window: &mut Harness<App>, from: &str, to: &str) {
        window.query_all_by_value(from).next().unwrap().scroll_to_me();
        window.run_steps(20);
        window.query_all_by_value(from).next().unwrap().click();
        window.run_steps(5);
        click(window, to);
    }

    /// Chooses a value in the list with the given label.
    fn choose_in(window: &mut Harness<App>, label: &str, value: &str) {
        window.get_by_role_and_label(Role::ComboBox, label).click();
        window.run_steps(5);
        window.get_by_role_and_label(Role::Button, value).click();
        window.run_steps(5);
    }

    /// The model and the country of the printer are chosen in the settings, and a printer of another configuration
    /// takes the place of the one that was connected.
    #[test]
    fn printer_configurations() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        let configuration = |window: &mut Harness<App>| {
            window.state_mut().emulator.printer().map(|printer| printer.configuration())
        };
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let peripherals = &mut window.state_mut().settings_draft.as_mut().unwrap().peripherals;
        peripherals.printer_port = Some(PrinterPort::Machine);
        window.run_steps(5);
        click(&mut window, "OK");
        assert_eq!(Some(printer::Configuration::default()), configuration(&mut window));

        // Another model comes with its own country.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        choose(&mut window, "PC-8023", "PC-8023A-C");
        choose(&mut window, "US", "SW");
        click(&mut window, "OK");
        let expected =
            printer::Configuration { country: Country::Sweden, ..printer::Model::Pc8023A_C.into() };
        assert_eq!(Some(expected), configuration(&mut window));
        let peripherals = window.state().emulator.settings_draft().peripherals;
        assert_eq!(expected, peripherals.printer);
    }

    /// The options of the printer unfold below its model, and another model keeps them. Even in the smallest window,
    /// they scroll above the buttons.
    #[test]
    fn printer_options() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().window_sizes.insert(SecondaryWindow::Settings, Vec2::ZERO);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.printer_port =
            Some(PrinterPort::Machine);
        window.run_steps(5);
        assert!(window.query_by_label("Page length").is_none());

        window.get_by_label("Options").scroll_to_me();
        window.run_steps(20);
        window.get_by_label("Options").click();
        window.run_steps(20);
        for label in [
            "72 lines",
            "Invalid",
            "Without LF",
            "CR, LF, VT and FF",
            "CR+LF",
            "Plain",
            "2",
            "Proportional",
            "7 bits",
            "Deselect",
        ] {
            window.get_by_label(label).scroll_to_me();
            window.run_steps(20);
            let bottom = window.get_by_label(label).rect().bottom();
            assert!(bottom <= window.get_by_label("OK").rect().top());
            click(&mut window, label);
        }
        let expected = printer::Configuration {
            model: printer::Model::Pc8023,
            country: Country::Japan,
            form_length: FormLength::Lines72,
            has_selection_codes: false,
            has_full_line_feed: false,
            are_feeds_print_commands: true,
            has_return_feed: true,
            has_slashed_zero: false,
            device_number: Some(2),
            is_initially_proportional: true,
            has_7_bit_codes: true,
            is_initially_selected: false,
        };
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        assert_eq!(expected, draft.peripherals.printer);

        // They disappear along with the printer.
        draft.peripherals.printer_port = None;
        window.run_steps(5);
        assert!(window.query_by_label("Page length").is_none());
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.printer_port =
            Some(PrinterPort::Machine);
        window.run_steps(5);
        window.get_by_label("Page length");

        choose(&mut window, "PC-8023", "PC-8023A-C");
        click(&mut window, "OK");
        let peripherals = window.state().emulator.settings_draft().peripherals;
        let expected = printer::Configuration {
            model: printer::Model::Pc8023A_C,
            country: Country::UnitedStates,
            ..expected
        };
        assert_eq!(expected, peripherals.printer);
    }

    /// Another printer begins on a new sheet, whether it has other options, is connected again, or comes from a state.
    /// The same one goes on where it was, even if the machine is reset or turned off.
    #[test]
    fn printed_sheets() {
        // The program sends a line to the printer each time that the machine starts.
        let mut program = vec![0x3E, 0x01, 0xD3, 0x40]; // LD A, 0x01; OUT (0x40), A
        for byte in *b"A\r\n" {
            #[rustfmt::skip]
            program.extend([
                0x3E, byte, 0xD3, 0x10, // LD A, byte; OUT (0x10), A
                0x3E, 0x00, 0xD3, 0x40, // LD A, 0x00; OUT (0x40), A
                0x3E, 0x01, 0xD3, 0x40, // LD A, 0x01; OUT (0x40), A
                // Wait for about 4 ms, until the printer has acknowledged the byte.
                0x21, 0x00, 0x02, 0x2B, 0x7C, 0xB5, 0x20, 0xFB, // LD HL, 0x0200; DEC HL; LD A, H; OR L; JR NZ, -5
            ]);
        }
        program.extend([0x18, 0xFE]); // JR -2
        let mut window = window(&[]);
        window.state_mut().emulator.import_roms(&[
            (Kind::NBasic, image(Kind::NBasic, &program)),
            (Kind::Characters, image(Kind::Characters, &[])),
        ]);
        window.state_mut().emulator.is_turbo = true;

        let set = |window: &mut Harness<App>, change: &dyn Fn(&mut SettingsDraft)| {
            let emulator = &mut window.state_mut().emulator;
            let mut draft = emulator.settings_draft();
            change(&mut draft);
            emulator.apply_settings(&draft);
        };
        // Has the program print a line, then returns the number of sheets.
        let print = |window: &mut Harness<App>| {
            window.state_mut().printout.last_print = None;
            window.state_mut().emulator.machine.as_mut().unwrap().reset();
            for _ in 0..1000 {
                window.step();
                if window.state().printout.last_print.is_some() {
                    break;
                }
            }
            let pdf = window.state().printout.paper.pdf(FormLength::Lines66);
            String::from_utf8_lossy(&pdf).matches("/Type /Page /Parent").count()
        };
        let port = Some(PrinterPort::Machine);
        set(&mut window, &|draft| draft.peripherals.printer_port = port);
        assert_eq!(1, print(&mut window));
        assert_eq!(1, print(&mut window));
        set(&mut window, &|draft| draft.ram = Ram::Kb32);
        assert_eq!(1, print(&mut window));

        for sheets in 2..5 {
            set(&mut window, &|draft| draft.peripherals.printer.has_slashed_zero ^= true);
            assert_eq!(sheets, print(&mut window));
        }
        set(&mut window, &|draft| draft.peripherals.printer_port = None);
        set(&mut window, &|draft| draft.peripherals.printer_port = port);
        assert_eq!(5, print(&mut window));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("printer.state");
        let emulator = &mut window.state_mut().emulator;
        std::fs::write(&path, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();
        emulator.load(&path);
        assert_eq!(6, print(&mut window));
    }

    /// The printer and the plotter take the printer port of the machine from each other. The printer can also be
    /// connected to a disk unit, except for the PC-80S31, and the plotter to a PC-8011, which only the PC-8001 has.
    #[test]
    fn printer_and_plotter_ports() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        let set = |window: &mut Harness<App>, change: fn(&mut SettingsDraft)| {
            change(window.state_mut().settings_draft.as_mut().unwrap());
            window.run_steps(5);
        };
        // Chooses a port in the list of a device, which offers the given number of them.
        let choose = |window: &mut Harness<App>, device: &str, port: &str, count: usize| {
            window.get_by_role_and_label(Role::ComboBox, device).scroll_to_me();
            window.run_steps(30);
            window.get_by_role_and_label(Role::ComboBox, device).click();
            window.run_steps(5);
            let is_port = |label: &str| label == "None" || label.ends_with(" port");
            let ports = window.query_all_by_role(Role::Button);
            let ports = ports.filter(|button| {
                button.accesskit_node().label().is_some_and(|label| is_port(&label))
            });
            assert_eq!(1 + count, ports.count());
            window.get_by_role_and_label(Role::Button, port).click();
            window.run_steps(5);
            let peripherals = &window.state().settings_draft.as_ref().unwrap().peripherals;
            (peripherals.printer_port, peripherals.plotter_port)
        };
        let (machine, disk_unit) = (Some(PrinterPort::Machine), Some(PrinterPort::DiskUnit));
        let (printer, pc8011) = (Some(PlotterPort::Printer), Some(PlotterPort::Pc8011));
        assert_eq!((machine, None), choose(&mut window, "Printer", "Printer port", 1));
        assert_eq!((None, printer), choose(&mut window, "Plotter", "Printer port", 1));
        assert!(window.query_by_label("Options").is_none());
        click(&mut window, "Printer mode");
        assert_eq!((machine, None), choose(&mut window, "Printer", "Printer port", 1));
        assert!(window.query_by_label("Printer mode").is_none());

        set(&mut window, |draft| {
            draft.expansion.unit = ExpansionUnit::Pc8011;
            draft.peripherals.has_disk_unit = true;
        });
        let parallel_port = "PC-8011 parallel port";
        assert_eq!((machine, pc8011), choose(&mut window, "Plotter", parallel_port, 2));
        let disk_unit_port = "Disk unit printer port";
        assert_eq!((disk_unit, pc8011), choose(&mut window, "Printer", disk_unit_port, 2));
        assert_eq!((disk_unit, printer), choose(&mut window, "Plotter", "Printer port", 2));
        assert_eq!((disk_unit, pc8011), choose(&mut window, "Plotter", parallel_port, 2));

        // They come back along with their ports.
        window.get_by_label("Options");
        window.get_by_label("Printer mode");
        set(&mut window, |draft| {
            draft.model = settings::Model::Pc8001Mk2;
            draft.peripherals.disk_unit_model = Model::Pc80S31;
        });
        assert!(window.query_by_label("Options").is_none());
        assert!(window.query_by_label("Printer mode").is_none());
        set(&mut window, |draft| {
            draft.model = settings::Model::Pc8001;
            draft.peripherals.disk_unit_model = Model::Pc8031_2W;
        });
        window.get_by_label("Options");
        window.get_by_label("Printer mode");
        let draft = window.state().settings_draft.as_ref().unwrap();
        assert_eq!(hacchi::plotter::Mode::Printer, draft.peripherals.plotter_mode);
        assert_eq!((None, pc8011), choose(&mut window, "Printer", "None", 2));
    }

    /// The window of the plotter opens when it begins to draw.
    #[test]
    fn plotter() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.plotter_port =
            Some(PlotterPort::Printer);
        click(&mut window, "OK");
        assert!(window.query_by_label("ALARM").is_none());

        let plotter = window.state_mut().emulator.plotter().unwrap();
        for code in *b"D100,0\n" {
            plotter.advance(hacchi::clock::MILLISECOND, code, true);
            plotter.advance(hacchi::clock::MILLISECOND, code, false);
        }
        plotter.advance(hacchi::clock::SECOND, 0, false);
        window.run_steps(5);
        window.get_by_label("ALARM");
    }

    /// The switch of the PCG-8100 can be used from the menu once the unit is connected.
    #[test]
    fn pcg() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        window.get_by_label("PCG-8100").scroll_to_me();
        window.run_steps(30);
        click(&mut window, "PCG-8100");
        click(&mut window, "1 voice");
        click(&mut window, "OK");
        assert_eq!(Some(Voices::One), window.state().emulator.settings_draft().pcg);
        assert!(!window.state().emulator.is_pcg_switch_on);
        click(&mut window, "Peripherals");
        click(&mut window, "PCG-8100 switch");
        assert!(window.state().emulator.is_pcg_switch_on);
    }

    /// Less common devices are only in the menus once they are connected, below the others.
    #[test]
    fn less_common_devices() {
        /// Returns the devices of both menus, from top to bottom.
        fn listed_devices(window: &mut Harness<App>) -> Vec<&'static str> {
            let mut devices = Vec::new();
            for (menu, labels) in [
                ("Machine", ["Tape sound", "PCG sound", "Sound board"].as_slice()),
                (
                    "Peripherals",
                    &["Show the plotter…", "PCG-8100 switch", "Show the serial ports…"],
                ),
            ] {
                click(window, menu);
                let top = |label: &&str| Some(window.query_by_label(label)?.rect().top());
                let mut listed: Vec<_> =
                    labels.iter().filter_map(|label| Some((top(label)?, *label))).collect();
                listed.sort_by(|a, b| a.0.total_cmp(&b.0));
                devices.extend(listed.into_iter().map(|(_, label)| label));
                click(window, menu);
            }
            devices
        }

        let mut window = window(&[Kind::NBasic, Kind::N80Basic, Kind::Characters]);
        let mut draft = window.state().emulator.settings_draft();
        draft.model = settings::Model::Pc8001;
        window.state_mut().emulator.apply_settings(&draft);
        window.run_steps(5);
        assert_eq!(vec!["Tape sound", "Show the serial ports…"], listed_devices(&mut window));

        draft.pcg = Some(Voices::One);
        draft.peripherals.plotter_port = Some(PlotterPort::Printer);
        window.state_mut().emulator.apply_settings(&draft);
        window.run_steps(5);
        assert_eq!(
            vec![
                "Tape sound",
                "PCG sound",
                "Show the serial ports…",
                "Show the plotter…",
                "PCG-8100 switch"
            ],
            listed_devices(&mut window)
        );

        // The PCG-8100 does not fit the PC-8001mkII, which has slots for sound boards.
        draft.model = settings::Model::Pc8001Mk2;
        draft.pc8001mk2.slots[0] = Mk2Slot::Pc8801_10;
        window.state_mut().emulator.apply_settings(&draft);
        window.run_steps(5);
        assert_eq!(
            vec!["Tape sound", "Sound board", "Show the serial ports…", "Show the plotter…"],
            listed_devices(&mut window)
        );
    }

    /// The Settings window only changes the machine once its settings are accepted.
    #[test]
    fn settings() {
        let mut window = window(&[]);
        for button in ["Cancel", "OK"] {
            window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
            window.run_steps(5);
            assert_eq!(2, window.query_all_by_value("Missing").count());
            let draft = window.state_mut().settings_draft.as_mut().unwrap();
            for kind in [Kind::NBasic, Kind::Characters] {
                add(&mut draft.roms, draft.model, kind, image(kind, &[]));
            }
            draft.peripherals.printer_port = Some(PrinterPort::Machine);
            window.run_steps(5);
            window.get_by_value("NBasic.rom");
            window.get_by_value("Characters.rom");
            click(&mut window, button);
            let is_accepted = button == "OK";
            assert!(window.state().settings_draft.is_none());
            assert_eq!(is_accepted, window.state().emulator.machine.is_some());
            assert_eq!(is_accepted, window.state_mut().emulator.printer().is_some());
        }
        assert!(window.state().emulator.errors.is_empty());

        // The machine is taken out of a pause when settings are accepted.
        window.state_mut().emulator.is_paused = true;
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.state_mut().settings_draft.as_mut().unwrap().ram = Ram::Kb32;
        window.run_steps(5);
        click(&mut window, "OK");
        assert_eq!(Ram::Kb32, window.state().emulator.settings_draft().ram);
        assert!(!window.state().emulator.is_paused);
    }

    /// ROM images that are opened while the settings are shown appear there as well, and leave the other changes of the
    /// user. Those that are dropped on the settings only apply with them.
    #[test]
    fn files_with_settings() {
        use hacchi::tape::Tape;

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.state_mut().settings_draft.as_mut().unwrap().ram = Ram::Kb32;
        let directory = tempfile::tempdir().unwrap();
        let tape = directory.path().join("tape.csw");
        std::fs::write(&tape, Tape::from_intervals(vec![1000; 8]).to_csw()).unwrap();
        open_files(&mut window, [tape], None);
        let first_byte =
            |roms: &roms::Roms| roms.contents(settings::Model::Pc8001, Kind::NBasic)[0];
        for (byte, target, applied) in [(1, None, 1), (2, Some(SecondaryWindow::Settings), 1)] {
            let rom = rom_image(Kind::NBasic, &[byte]);
            open_files(&mut window, [rom.path().into()], target);
            let app = window.state();
            let draft = app.settings_draft.as_ref().unwrap();
            assert_eq!((Ram::Kb32, byte), (draft.ram, first_byte(&draft.roms)));
            assert_eq!(applied, first_byte(&app.emulator.roms));
        }
        click(&mut window, "OK");
        assert_eq!(2, first_byte(&window.state().emulator.roms));
        assert_eq!(Ram::Kb32, window.state().emulator.settings_draft().ram);
        assert!(window.state().emulator.peripherals.has_cassette);
    }

    /// The settings only show what the chosen model can have. A serial rate that the other one lacks goes back to that
    /// of a new machine.
    #[test]
    fn models() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        let labels = ["N-BASIC ROM", "32 KB", "PC-8033", "PCG-8100"];
        assert!(labels.iter().all(|label| window.query_by_label(label).is_some()));
        assert!(window.query_by_label("PCG-8200").is_none());
        assert_eq!(window.state().keyboard.model, KeyboardModel::Pc8001);

        click(&mut window, "PC-8001mkII");
        assert!(labels.iter().all(|label| window.query_by_label(label).is_none()));
        window.get_by_label("N80-BASIC ROM");
        window.get_by_label("Memory wait");
        let draft = |window: &Harness<App>| window.state().settings_draft.clone().unwrap();
        // Only one of the two slots can have a PCG-8200, or a PC-8801-10.
        for card in ["PC-8801-10 (sound)", "PCG-8200"] {
            choose_in(&mut window, "Slot 1", card);
            window.get_by_role_and_label(Role::ComboBox, "Slot 2").click();
            window.run_steps(5);
            assert!(window.query_by_label(card).is_none());
            click(&mut window, "PC-8801-02 (128 KB)");
        }
        assert_eq!([Mk2Slot::Pcg8200, Mk2Slot::Pc8801_02], draft(&window).pc8001mk2.slots);
        click(&mut window, "N-BASIC");
        window.get_by_value("300 baud").click();
        window.run_steps(5);
        click(&mut window, "9600 baud");
        assert_eq!(SerialRate::Baud9600, draft(&window).peripherals.serial_rates[0]);

        click(&mut window, "PC-8001");
        assert_eq!(settings::Model::Pc8001, draft(&window).model);
        assert_eq!(SerialRate::Baud300, draft(&window).peripherals.serial_rates[0]);

        // The PC-8001mkII still has its options, and does not start without its own ROM image.
        click(&mut window, "PC-8001mkII");
        assert_eq!(Basic::N, draft(&window).pc8001mk2.basic);
        click(&mut window, "OK");
        assert!(window.state().emulator.machine.is_none());
        window.get_by_label("Missing ROM images");

        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        click(&mut window, "PC-8001mkIISR");
        let absent = [&labels[..], &["PC-8801-02 RAM cards", "Slot 1"]].concat();
        assert!(absent.iter().all(|label| window.query_by_label(label).is_none()));
        for label in ["N80SR-BASIC ROM", "N80-BASIC ROM", "Character generator ROM", "Kanji ROM"] {
            window.get_by_label(label);
        }
        choose(&mut window, "None", "PC-8801-02 (128 KB)");
        for label in ["Standard", "Memory wait", "N80-BASIC"] {
            click(&mut window, label);
        }
        let expected = Mk2SrConfiguration {
            basic: Mk2SrBasic::N80,
            has_memory_wait: true,
            has_standard_speed: true,
            card: Some(Mk2Card::Ram(RamCard::Pc8801_02 { number: 0 })),
        };
        assert_eq!(expected, draft(&window).pc8001mk2sr);
        click(&mut window, "OK");
        assert_eq!(window.state().keyboard.model, KeyboardModel::Pc8001Mk2Sr);
        window.get_by_label("Missing ROM images");
    }

    /// The MIDI devices can only be chosen for a PC-8801-10. The one that was chosen stays if it is not connected.
    #[test]
    fn midi_devices() {
        let mut window = window(&[Kind::N80Basic, Kind::Characters]);
        let settings = midi::Settings { output: None, input: Some("Keyboard".into()) };
        window.state_mut().emulator.midi.set_settings(settings);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let outputs = ["Synthesizer", "Tone generator"].map(String::from).to_vec();
        window.state_mut().midi_devices = midi::Devices { outputs, inputs: Vec::new() };
        window.run_steps(5);
        assert!(window.query_by_label("MIDI output").is_none());
        assert!(window.query_by_label("PC-8801-10 output").is_none());
        choose_in(&mut window, "Slot 2", "PC-8801-10 (sound)");
        click(&mut window, "Line out (stereo)");
        assert_eq!(window.state().emulator.settings_draft().pc8801_10_output, BoardOutput::Speaker);
        choose_in(&mut window, "MIDI output", "Tone generator");
        window.get_by_value("Keyboard (not connected)");
        let draft = window.state().settings_draft.as_ref().unwrap();
        let expected = midi::Settings {
            output: Some("Tone generator".into()),
            input: Some("Keyboard".into()),
        };
        assert_eq!(draft.pc8801_10_output, BoardOutput::Stereo);
        assert_eq!(expected, draft.midi);
        window.get_by_role_and_label(Role::ComboBox, "MIDI input").click();
        window.run_steps(5);
        window.get_by_role_and_label(Role::Button, "None").click();
        window.run_steps(5);
        assert_eq!(None, window.state().settings_draft.as_ref().unwrap().midi.input);
        choose_in(&mut window, "Slot 2", "GSX-8800 (sound)");
        assert!(window.query_by_label("MIDI output").is_none());
        assert!(window.query_by_label("PC-8801-10 output").is_none());
    }

    /// The machine keeps running while a file dialog is open, but the windows cannot be used. The file is then given to
    /// the action of the dialog.
    #[test]
    fn file_dialog() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let action = |app: &mut App, path: PathBuf| {
            assert_eq!(path, PathBuf::from("chosen.rom"));
            app.settings_draft.as_mut().unwrap().ram = Ram::Kb32;
        };
        let dialog = FileDialog::new(FileRequest::Open(AsyncFileDialog::new()), action);
        window.state_mut().file_dialog = Some(dialog);
        window.state_mut().emulator.is_turbo = true;
        let state = |window: &mut Harness<App>| {
            window.state_mut().emulator.machine.as_mut().unwrap().pc8001.save_state()
        };
        let start = state(&mut window);
        window.run_steps(5);
        assert!(start != state(&mut window));
        click(&mut window, "Cancel");
        assert!(window.state().settings_draft.is_some());

        window.state_mut().close_file_dialog(&Context::default(), vec!["chosen.rom".into()]);
        window.run_steps(5);
        let draft = window.state().settings_draft.as_ref().unwrap();
        assert_eq!(Ram::Kb32, draft.ram);
        click(&mut window, "Cancel");
        assert!(window.state().settings_draft.is_none());
    }

    /// egui panics once the graphics device is lost, and another device draws the interface with the same textures.
    #[test]
    fn lost_graphics_device() {
        use crate::gpu::tests::create_state;
        use egui::epaint::Primitive;
        use egui_wgpu::ScreenDescriptor;
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let context = Context::default();
        let roms = [rom_image(Kind::NBasic, &[]), rom_image(Kind::Characters, &[])];
        let files = roms.iter().map(|rom| rom.path().into()).collect();
        let settings = Settings { has_keycaps: true, ..Settings::default() };
        let state = create_state();
        let folder = tempfile::tempdir().unwrap();
        let library = Library::new(folder.path().into());
        let mut app = App::new(&context, Some(&state), settings, library, None, files);
        let strike = hacchi::printer::Strike { x: 0, y: 0, pins: 0xFF };
        let output = hacchi::printer::Output { strikes: vec![(0, strike)], ..Default::default() };
        app.printout.paper.extend(output);

        // Draws the main window and the paper, whose textures all have to be there.
        let draw = |app: &mut App, RenderState { device, queue, renderer, .. }: &RenderState| {
            let output = context.run_ui(Default::default(), |ui| {
                app.show(ui);
                app.show_window(ui, SecondaryWindow::Printer);
            });
            let mut renderer = renderer.write();
            let mut textures = output.textures_delta;
            for (id, deltas) in textures.set.drain() {
                for delta in deltas {
                    renderer.update_texture(device, queue, id, &delta);
                }
            }
            textures.free.drain().for_each(|id| renderer.free_texture(&id));
            let primitives = context.tessellate(output.shapes, 1.0);
            let mut encoder = device.create_command_encoder(&Default::default());
            let screen = ScreenDescriptor { size_in_pixels: [800, 600], pixels_per_point: 1.0 };
            renderer.update_buffers(device, queue, &mut encoder, &primitives, &screen);
            for primitive in primitives {
                if let Primitive::Mesh(mesh) = primitive.primitive {
                    assert!(renderer.texture(&mesh.texture_id).is_some(), "{:?}", mesh.texture_id);
                }
            }
        };
        draw(&mut app, &state);
        state.device.destroy();
        assert!(catch_unwind(AssertUnwindSafe(|| draw(&mut app, &state))).is_err());
        app.release_graphics();
        let state = create_state();
        app.set_graphics(&context, &state);
        draw(&mut app, &state);
    }

    /// Holding F11 only changes to full screen once.
    #[test]
    fn full_screen_key() {
        let mut window = window(&[]);
        for is_changed in [true, false, false] {
            window.key_down(FULL_SCREEN_KEY);
            window.step();
            let output = &window.output().viewport_output[&ViewportId::ROOT];
            let command = ViewportCommand::Fullscreen(true);
            assert_eq!(is_changed, output.commands.contains(&command));
        }
    }

    /// The machine has the keyboard, except while a menu is open.
    #[test]
    fn keyboard_focus() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.run_steps(5);
        assert!(window.state().input.is_connected);
        click(&mut window, "Machine");
        assert!(!window.state().input.is_connected);
        window.key_press(Key::Escape);
        window.run_steps(5);
        assert!(window.state().input.is_connected);
    }

    #[test]
    fn external_keyboard_focus() {
        let mut window = mk2sr_window(&[0x76]);
        connect_port(&mut window, "PC-8801mkII keyboard");
        let app = window.state_mut();
        let context = Context::default();
        for (kind, focused, connected) in [
            (Some(SecondaryWindow::Settings), true, false),
            (Some(SecondaryWindow::ExternalKeyboard), true, true),
            (None, false, true),
            (Some(SecondaryWindow::KeyboardLayout), true, false),
            (Some(SecondaryWindow::ExternalKeyboard), false, false),
            (None, true, true),
        ] {
            let input = egui::RawInput { focused, ..Default::default() };
            context.run_ui(input, |ui| app.update_keyboard_focus(ui, kind)).textures_delta.clear();
            assert_eq!(app.input.is_connected, connected);
        }
    }

    /// A modifier that was left down on the drawn keyboard is released once this keyboard is hidden.
    #[test]
    fn hidden_keycaps() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().layout.has_keycaps = true;
        window.run_steps(2);
        window.query_all_by_label("SHIFT").next().unwrap().click();
        window.run_steps(2);
        assert_eq!(1, window.state().keycaps.pressed().count());
        window.state_mut().layout.has_keycaps = false;
        window.run_steps(2);
        assert_eq!(0, window.state().keycaps.pressed().count());
    }

    /// Returns a window with a PC-8001mkIISR that runs the given program in the place of N80-BASIC. The ROM of
    /// N80SR-BASIC only has HALT.
    fn mk2sr_window(program: &[u8]) -> Harness<'static, App> {
        let roms = [
            rom_image(Kind::Mk2SrN80Basic, program),
            rom_image(Kind::N80SrBasic, &[0x76]),
            rom_image(Kind::Mk2SrCharacters, &[]),
        ];
        harness(roms.iter().map(|rom| rom.path().into()).collect())
    }

    /// The light pen is at the position of the mouse while its button is held, and only if it is connected.
    #[test]
    fn light_pen() {
        // The display starts with 25 rows of blue characters in reverse, whose only attribute is their color. The
        // program then stores the number of positions that were read at C000, and the last one at C001 and C002.
        #[rustfmt::skip]
        let registers = [
            (0x51, 0x00), (0x50, 0xCE), (0x50, 0x98), (0x50, 0x67), (0x50, 0xDE), (0x50, 0x40), // CRT controller
            (0x68, 0x80), (0x64, 0x00), (0x64, 0xF3), (0x65, 0x01), (0x65, 0x88), (0x68, 0xC4), // DMA controller
            (0x30, 0x01), (0x51, 0x21),
        ];
        let mut program = Vec::new();
        for (port, value) in registers {
            program.extend([0x3E, value, 0xD3, port]); // LD A, value; OUT (port), A
        }
        #[rustfmt::skip]
        program.extend([
            0x21, 0x50, 0xF3, 0x11, 0x51, 0x00, 0x06, 0x19, // LD HL, 0xF350; LD DE, 81; LD B, 25
            0x36, 0x00, 0x23, 0x36, 0x28, 0x19, 0x10, 0xF8, // LD (HL), 0; INC HL; LD (HL), 0x28; ADD HL, DE; DJNZ -8
            0x21, 0x00, 0xC0, 0x36, 0x00, // LD HL, 0xC000; LD (HL), 0
            0xDB, 0x51, 0x0F, 0x30, 0xFB, // IN A, (0x51); RRCA; JR NC, -5
            0x3E, 0x60, 0xD3, 0x51,       // LD A, 0x60; OUT (0x51), A
            0xDB, 0x50, 0x32, 0x01, 0xC0, // IN A, (0x50); LD (0xC001), A
            0xDB, 0x50, 0x32, 0x02, 0xC0, // IN A, (0x50); LD (0xC002), A
            0x34, 0x18, 0xEA,             // INC (HL); JR -22
        ]);
        let mut window = harness(
            [rom_image(Kind::NBasic, &program), rom_image(Kind::Characters, &[])]
                .iter()
                .map(|rom| rom.path().into())
                .collect(),
        );
        window.state_mut().emulator.is_turbo = true;
        window.run_steps(20);
        let read = |window: &Harness<App>| {
            let machine = &window.state().emulator.machine.as_ref().unwrap().pc8001;
            [0xC000, 0xC001, 0xC002].map(|address| machine.peek(address))
        };

        let center = window.ctx.content_rect().center();
        window.hover_at(center);
        window.drag_at(center);
        window.run_steps(5);
        assert_eq!(0, read(&window)[0]);
        window.drop_at(center);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        window.get_by_label("PC-8045 light pen").scroll_to_me();
        window.run_steps(20);
        click(&mut window, "PC-8045 light pen");
        click(&mut window, "OK");
        window.hover_at(center);
        window.run_steps(5);
        assert_eq!(0, read(&window)[0]);

        window.drag_at(center);
        window.run_steps(5);
        let [count, column, row] = read(&window);
        assert!(count > 0);
        // The tip also covers the end of column 39, and columns are 5 too high.
        assert_eq!(44, column);
        // 80 dots to the right and 16 lines lower
        let scale = window.state().picture_scale;
        window.hover_at(center + vec2(80.0, 16.0 * DOT_HEIGHT) * scale);
        window.run_steps(5);
        assert_eq!([column + 10, row + 2], read(&window)[1..]);

        // The pen does not detect blue on a monochrome monitor.
        for (monitor, is_detected) in [
            (Some(crate::crt::Model::Pc8041), false),
            (Some(crate::crt::Model::Pc8043), true),
            (None, true),
        ] {
            window.state_mut().crt.monitor = monitor;
            window.run_steps(5);
            let [count, ..] = read(&window);
            window.run_steps(5);
            assert_eq!(is_detected, read(&window)[0] != count, "{monitor:?}");
        }
    }

    /// A key that is held while the menu opens stays pressed during a reset. BASIC reads SHIFT and CTRL then, to choose
    /// its version.
    #[test]
    fn held_key_during_reset() {
        let mut window = mk2sr_window(&[
            0xDB, 0x08, 0x32, 0x00, 0xC0, // IN A, (8); LD (0xC000), A
            0x76, // HALT
        ]);
        window.state_mut().emulator.is_turbo = true;
        let row = |window: &Harness<App>| {
            window.state().emulator.machine.as_ref().unwrap().pc8001.peek(0xC000)
        };
        window.run_steps(5);
        assert_eq!(0xFF, row(&window));
        for (is_pressed, expected) in [(true, 0xBF), (false, 0xFF)] {
            window.state_mut().keyboard.set_key(KeyCode::ShiftLeft, is_pressed);
            click(&mut window, "Machine");
            assert!(!window.state().input.is_connected);
            click(&mut window, "Reset");
            window.run_steps(5);
            assert_eq!(expected, row(&window));
        }
    }

    fn connect_port(window: &mut Harness<App>, device: &str) {
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        choose_in(window, "PORT connector", device);
        click(window, "OK");
    }

    /// A program never misses SHIFT when the down arrow or Insert presses or releases it along with another key, whether
    /// it reads SHIFT before that key, like BASIC, or after it.
    #[test]
    fn shift_around_key() {
        for (device, key, bit) in [
            (PortDevice::None, KeyCode::ArrowDown, 1),
            (PortDevice::ExternalKeyboard, KeyCode::Insert, 3),
        ] {
            #[rustfmt::skip]
            let mut window = mk2sr_window(&[
                0xDB, 8, 0x4F,     // IN A,(8); LD C,A, which has SHIFT
                0x06, 0, 0x10, 0xFE, // LD B,0; DJNZ -2
                0xDB, 8,           // IN A,(8), which has the other key
                0xCB, 0x47 | bit << 3, 0x20, 0xF3, // BIT bit,A; JR NZ,-13
                0x79, 0x32, 0, 0xC0, // LD A,C; LD (C000),A
                0x10, 0xFE,        // DJNZ -2
                0xDB, 8, 0xB1,     // IN A,(8); OR C, which has SHIFT before and after the other key
                0xE6, 0x40, 0x28, 0xE6, // AND 40h; JR Z,-26
                0x32, 1, 0xC0, 0x18, 0xE1, // LD (C001),A; JR -31
            ]);
            window.state_mut().emulator.peripherals.port = device;
            window.run_steps(5);
            let cycles = |window: &Harness<App>| {
                window.state().emulator.machine.as_ref().unwrap().pc8001.elapsed_cycles()
            };
            for is_pressed in [true, false].repeat(5) {
                // The updates of a paused machine are not frames.
                let app = window.state_mut();
                app.emulator.is_paused = true;
                let keyboard = match device {
                    PortDevice::ExternalKeyboard => &mut app.external_keyboard,
                    _ => &mut app.keyboard,
                };
                keyboard.set_key(key, is_pressed);
                window.run_steps(3);
                window.state_mut().emulator.is_paused = false;
                for _ in 0..2 {
                    let start = cycles(&window);
                    while cycles(&window) == start {
                        window.run_steps(1);
                    }
                }
            }
            let machine = window.state().emulator.machine.as_ref().unwrap();
            let expected = [0xBF & !(1 << bit), 0];
            assert_eq!(expected, [0xC000, 0xC001].map(|address| machine.pc8001.peek(address)));
        }
    }

    /// The first IN after power-on must see the whole chord, even if BASIC would scan its keys separately.
    #[test]
    fn shifted_binding_at_power_on() {
        let mut window = mk2sr_window(&[0xDB, 8, 0x32, 0, 0xC0, 0x76]);
        window.run_steps(5);
        window.state_mut().keyboard.set_key(KeyCode::ArrowDown, true);
        window.state_mut().emulator.power_off();
        window.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(310));
        window.run_steps(2);
        let machine = window.state().emulator.machine.as_ref().unwrap();
        assert_eq!(0xBD, machine.pc8001.peek(0xC000)); // SHIFT and the up arrow
    }

    #[test]
    fn external_shift_at_power_on() {
        let mut window = mk2sr_window(&[0xDB, 8, 0x32, 0, 0xC0, 0x76]);
        window.state_mut().emulator.is_turbo = true;
        window.run_steps(5);
        connect_port(&mut window, "PC-8801mkII keyboard");
        window.state_mut().external_keyboard.set_key(KeyCode::ShiftLeft, true);
        window.state_mut().emulator.power_off();
        std::thread::sleep(std::time::Duration::from_millis(310));
        window.run_steps(2);
        let machine = window.state().emulator.machine.as_ref().unwrap();
        assert_eq!(0xBF, machine.pc8001.peek(0xC000));
    }

    #[test]
    fn switching_keyboards_releases_held_keys() {
        let mut window = mk2sr_window(&[0x76]);
        window.run_steps(5);
        let app = window.state_mut();
        assert_eq!(app.emulator.port_device(), PortDevice::None);
        app.keyboard.set_key(KeyCode::ArrowLeft, true);
        app.keyboard.set_key(KeyCode::CapsLock, true);
        connect_port(&mut window, "PC-8801mkII keyboard");
        assert_eq!(window.state().emulator.port_device(), PortDevice::ExternalKeyboard);
        assert_eq!(window.state().keyboard.positions(), [hacchi::pc8001::Keyboard::KANA]);
        assert!(window.state().external_keyboard.positions().is_empty());
    }

    #[test]
    fn kana_menu_follows_the_host_keyboard() {
        let mut window = mk2sr_window(&[0x76]);
        window.run_steps(5);
        for external in [false, true] {
            if external {
                connect_port(&mut window, "PC-8801mkII keyboard");
            }
            click(&mut window, "Keyboard");
            click(&mut window, "KANA");
            window.key_press(Key::Escape);
            window.run_steps(5);
            assert!(window.state().keyboard.is_kana_locked);
            assert_eq!(window.state().external_keyboard.is_kana_locked, external);
        }
    }

    #[test]
    fn external_keyboard_windows() {
        let mut window = mk2sr_window(&[0x76]);
        let layout = SecondaryWindow::KeyboardLayout;
        window.state_mut().open_window(&Context::default(), layout);
        window.run_steps(5);
        assert!(window.query_by_label("HELP").is_none());
        assert!(window.query_by_label("PC-8801mkII").is_none());
        connect_port(&mut window, "PC-8801mkII keyboard");
        click(&mut window, "HELP");
        window.state_mut().input.capture(Input::Key(KeyCode::F13), true);
        window.run_steps(3);
        assert_eq!(window.state().external_keyboard.position(KeyCode::F13), Some(((10, 3), false)));
        click(&mut window, "Built-in");
        assert_eq!(window.state().keyboard.position(KeyCode::F13), None);
        assert!(!window.state().input.is_capturing);
        window.state_mut().close_window(layout);
        click(&mut window, "Keyboard");
        click(&mut window, "Show PC-8801mkII keyboard…");
        click(&mut window, "CAPS");
        assert!(window.state().external_keyboard.is_caps_locked);
        assert!(window.state().keyboard.positions().is_empty());
        connect_port(&mut window, "None");
        assert!(!window.state().open_windows.contains(&SecondaryWindow::ExternalKeyboard));
        assert!(!window.state_mut().settings().external_key_bindings.is_empty());
        connect_port(&mut window, "PC-8801mkII keyboard");
        assert!(window.state().external_keyboard.is_caps_locked);
        assert_eq!(window.state().external_keyboard.position(KeyCode::F13), Some(((10, 3), false)));
    }

    #[test]
    fn external_keyboard() {
        #[rustfmt::skip]
        let mut window = mk2sr_window(&[
            0xDB, 0x0A, 0x32, 0x00, 0xC0, // IN A, (0A); LD (0xC000), A
            0xDB, 0x0B, 0x32, 0x01, 0xC0, // IN A, (0B); LD (0xC001), A
            0x18, 0xF4,                   // JR -12
        ]);
        window.state_mut().emulator.is_turbo = true;
        window.run_steps(5);
        connect_port(&mut window, "PC-8801mkII keyboard");
        let settings = window.state_mut().settings();
        assert_eq!(settings.peripherals.port, PortDevice::ExternalKeyboard);
        let app = App::new(
            &Context::default(),
            None,
            settings,
            Library::new("".into()),
            None,
            Vec::new(),
        );
        assert_eq!(app.emulator.port_device(), PortDevice::ExternalKeyboard);
        let read = |window: &mut Harness<App>, down| {
            for key in [KeyCode::Tab, KeyCode::ArrowLeft, KeyCode::PageUp] {
                window.state_mut().external_keyboard.set_key(key, down);
            }
            window.run_steps(2);
            let machine = window.state().emulator.machine.as_ref().unwrap();
            [0xC000, 0xC001].map(|address| machine.pc8001.peek(address))
        };
        // TAB, left and ROLL UP also make the ROLL UP row see column 2.
        assert_eq!([0xFA, 0xFA], read(&mut window, true));
        assert_eq!([0xFF; 2], read(&mut window, false));
        window.state_mut().external_keyboard.is_caps_locked = true;
        assert_eq!([0x7F, 0xFF], read(&mut window, false));
        connect_port(&mut window, "None");
        assert_eq!([0xFF; 2], read(&mut window, false));
    }

    /// The buttons of the controllers press keys while the machine has the keyboard.
    #[test]
    fn controllers() {
        #[rustfmt::skip]
        let mut window = mk2sr_window(&[
            0xDB, 0x00, 0x32, 0x00, 0xC0, // IN A, (0); LD (0xC000), A
            0xDB, 0x09, 0x32, 0x09, 0xC0, // IN A, (9); LD (0xC009), A
            0x18, 0xF4,                   // JR -12
        ]);
        window.state_mut().emulator.is_turbo = true;
        let press = |window: &mut Harness<App>, button, is_pressed| {
            window.state_mut().set_button(button, is_pressed);
            window.run_steps(2);
            let machine = window.state().emulator.machine.as_ref().unwrap();
            [0xC000, 0xC009].map(|address| machine.pc8001.peek(address))
        };
        window.run_steps(5);
        assert_eq!([0xFF; 2], press(&mut window, Button::DPadRight, true));
        connect_port(&mut window, "Joystick interface");
        assert_eq!([0xBF, 0xFF], press(&mut window, Button::DPadRight, true));
        assert_eq!([0xBF, 0xBF], press(&mut window, Button::South, true));
        assert_eq!([0xFF, 0xBF], press(&mut window, Button::DPadRight, false));

        // The buttons are released once a menu opens. Those that are pressed then have no effect, even afterwards.
        click(&mut window, "Machine");
        assert_eq!([0xFF; 2], press(&mut window, Button::DPadRight, true));
        window.key_press(Key::Escape);
        window.run_steps(5);
        assert!(window.state().input.is_connected);
        assert_eq!([0xFF; 2], press(&mut window, Button::DPadRight, false));

        // A button can be released while the user chooses what to bind to a key.
        assert_eq!([0xFF, 0xBF], press(&mut window, Button::South, true));
        window.state_mut().input.set_capturing(true);
        assert_eq!([0xFF; 2], press(&mut window, Button::South, false));
        window.state_mut().input.set_capturing(false);
        connect_port(&mut window, "PC-8801mkII keyboard");
        assert_eq!([0xFF; 2], press(&mut window, Button::South, true));
    }

    /// The JOY-801 of the PC-8001 and the JOY-801MK of the PC-8001mkII press six keys along with the keyboard. Buttons
    /// that are bound to other keys do nothing, and diagonals press the keys of both directions.
    #[test]
    fn joy_801() {
        #[rustfmt::skip]
        const PROGRAM: [u8; 22] = [
            0xDB, 0x00, 0x32, 0x00, 0xC0, // IN A, (0); LD (0xC000), A
            0xDB, 0x01, 0x32, 0x01, 0xC0, // IN A, (1); LD (0xC001), A
            0xDB, 0x05, 0x32, 0x05, 0xC0, // IN A, (5); LD (0xC005), A
            0xDB, 0x09, 0x32, 0x09, 0xC0, // IN A, (9); LD (0xC009), A
            0x18, 0xEA,                   // JR -22
        ];
        for (rom, joystick) in
            [(Kind::NBasic, "JOY-801 joystick"), (Kind::N80Basic, "JOY-801MK joystick")]
        {
            let roms = [rom_image(rom, &PROGRAM), rom_image(Kind::Characters, &[])];
            let mut window = harness(roms.iter().map(|rom| rom.path().into()).collect());
            window.state_mut().emulator.is_turbo = true;
            window.state_mut().controllers.is_eight_way = true;
            let press = |window: &mut Harness<App>, button| {
                window.state_mut().set_button(button, true);
                window.run_steps(2);
                let machine = window.state().emulator.machine.as_ref().unwrap();
                [0xC000, 0xC001, 0xC005, 0xC009].map(|address| machine.pc8001.peek(address))
            };
            window.run_steps(5);
            assert_eq!([0xFF; 4], press(&mut window, Button::DPadRight));
            window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
            window.run_steps(5);
            window.get_by_label(joystick).scroll_to_me();
            window.run_steps(20);
            click(&mut window, joystick);
            click(&mut window, "OK");
            for (button, expected) in [
                (Button::DPadRight, [0xBF, 0xFF, 0xFF, 0xFF]),
                (Button::DPadUp, [0xBF, 0xFE, 0xFF, 0xFF]),
                (Button::South, [0xBF, 0xFE, 0xFF, 0xBF]),
                (Button::East, [0xBF, 0x7E, 0xFF, 0xBF]),
                (Button::West, [0xBF, 0x7E, 0xFF, 0xBF]), // X
            ] {
                assert_eq!(expected, press(&mut window, button));
            }

            window.state_mut().open_window(&Context::default(), SecondaryWindow::KeyboardLayout);
            window.run_steps(5);
            click(&mut window, "Controller");
            assert!(window.query_by_label("8-way joystick").is_none());
            for (key, is_available) in [("4", true), ("RETURN", true), ("7", false), ("X", false)] {
                let key = window.get_by_label(key).accesskit_node();
                let is_highlighted = key.toggled() == Some(Toggled::True);
                assert_eq!([is_available; 2], [!key.is_disabled(), is_highlighted]);
            }

            // The 8-way option is that of another joystick.
            window.state_mut().controllers.bindings.insert(Button::North, None);
            click(&mut window, "Reset to defaults");
            let settings = window.state_mut().settings();
            assert!(settings.button_bindings.is_empty() && settings.is_eight_way);
        }
    }

    /// The lamp N80SR-BASIC is lit while the machine is powered on in N80SR mode.
    #[test]
    fn n80sr_lamp() {
        let mut window = mk2sr_window(&[0x3E, 0x80, 0xD3, 0x33]); // LD A, 0x80; OUT (0x33), A
        window.state_mut().layout.has_keycaps = true;
        window.run_steps(5);
        assert!(window.state().keycaps.is_n80sr_lamp_lit);
        window.state_mut().emulator.power_off();
        window.run_steps(1);
        assert!(!window.state().keycaps.is_n80sr_lamp_lit);
    }

    #[test]
    fn menus() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);

        click(&mut window, "Machine");
        click(&mut window, "Pause");
        assert!(window.state().emulator.is_paused);
        if window.query_by_label("Hard reset").is_none() {
            click(&mut window, "Machine");
        }
        click(&mut window, "Hard reset");
        assert!(!window.state().emulator.is_paused);
        // The machine comes back on after a short while.
        std::thread::sleep(std::time::Duration::from_millis(350));
        window.run_steps(2);
        assert!(window.state().emulator.is_powered() && window.state().emulator.machine.is_some());

        if window.query_by_label("Turbo").is_none() {
            click(&mut window, "Machine");
        }
        click(&mut window, "Turbo");
        assert!(window.state().emulator.is_turbo && window.state().emulator.errors.is_empty());
        window.state_mut().emulator.is_turbo = false;

        // The settings tell which ROM images there are, and let the user import others.
        assert!(window.query_by_label("Import…").is_none());
        if window.query_by_label("Settings…").is_none() {
            click(&mut window, "Machine");
        }
        click(&mut window, "Settings…");
        let sockets = window.state().settings_draft.as_ref().unwrap().rom_sockets();
        assert_eq!(sockets.len(), window.query_all_by_label("Import…").count());
        click(&mut window, "Cancel");
        assert!(window.state().settings_draft.is_none());

        click(&mut window, "View");
        assert!(window.state().layout.is_aspect_corrected);
        click(&mut window, "Aspect ratio correction");
        assert!(!window.state().layout.is_aspect_corrected);

        // The monitor decides which output of the machine is displayed, even without the tube, which the window of
        // the tests has no graphics card to draw.
        if window.query_by_label("Monitor").is_none() {
            click(&mut window, "View");
        }
        click(&mut window, "Monitor");
        click(&mut window, "PC-8041 (monochrome)");
        assert_eq!(Some(crate::crt::Model::Pc8041), window.state().crt.monitor);

        // The peripherals are connected in the settings, and their windows are shown from the menu.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.peripherals.printer_port = Some(PrinterPort::Machine);
        draft.peripherals.has_cassette = true;
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state_mut().emulator.printer().is_some());
        assert!(window.state().emulator.peripherals.has_cassette);

        // The printer shows its paper.
        assert!(window.query_by_label("Tear off").is_none());
        click(&mut window, "Peripherals");
        click(&mut window, "Show the printer…");
        window.get_by_label("Tear off");
        // The SEL switch deselects the printer, which is selected once connected, and LF then feeds the paper.
        click(&mut window, "SEL");
        assert!(!window.state_mut().emulator.printer().unwrap().is_selected());
        click(&mut window, "LF");
        click(&mut window, "TOF");
        // What it has printed is drawn on the paper, until the paper is torn off.
        let strike = hacchi::printer::Strike { x: 0, y: 0, pins: 0xFF };
        let output = hacchi::printer::Output { strikes: vec![(0, strike)], ..Default::default() };
        window.state_mut().printout.paper.extend(output);
        window.run_steps(5);
        click(&mut window, "Tear off");
        assert!(window.state().printout.paper.is_empty());
        window.state_mut().close_window(SecondaryWindow::Printer);
        window.run_steps(5);

        // The cassette recorder has its buttons. New tapes are made in the library.
        if window.query_by_label("Show the cassette recorder…").is_none() {
            click(&mut window, "Peripherals");
        }
        click(&mut window, "Show the cassette recorder…");
        window.get_by_label("No tape");
        click(&mut window, "Record");
        assert_eq!(Mode::Stop, window.state().emulator.cassette.recorder.mode());
        click(&mut window, "Insert…");
        click(&mut window, "New tape");
        click(&mut window, "C-30");
        // The first one keeps the label, and the second one inserts the tape.
        for _ in 0..2 {
            window.key_press(Key::Enter);
            window.run_steps(5);
        }
        window.get_by_label("Tape");
        click(&mut window, "Record");
        assert_eq!(Mode::Record, window.state().emulator.cassette.recorder.mode());
        click(&mut window, "Stop");
        assert_eq!(Mode::Stop, window.state().emulator.cassette.recorder.mode());
        click(&mut window, "Eject");
        window.get_by_label("No tape");

        click(&mut window, "Keyboard");
        click(&mut window, "KANA");
        assert!(window.state().keyboard.is_kana_locked);
        if window.query_by_label("Show the keyboard").is_none() {
            click(&mut window, "Keyboard");
        }
        click(&mut window, "Show the keyboard");
        assert!(window.state().layout.has_keycaps);
        if window.query_by_label("Layout…").is_none() {
            click(&mut window, "Keyboard");
        }
        click(&mut window, "Layout…");
        assert!(window.state().open_windows.contains(&SecondaryWindow::KeyboardLayout));
        window.get_by_label_contains("Click a key to view and edit");
        click(&mut window, "Reset to defaults");
    }

    /// The layout window opens without a selected key, even if there was one when it was closed.
    #[test]
    fn keyboard_layout() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        for _ in 0..2 {
            window.state_mut().open_window(&Context::default(), SecondaryWindow::KeyboardLayout);
            window.run_steps(5);
            window.get_by_label_contains("Click a key to view and edit");
            click(&mut window, "STOP");
            window.get_by_label("Press a key to bind it.");
            window.state_mut().close_window(SecondaryWindow::KeyboardLayout);
            window.run_steps(1);
        }
    }

    /// The buttons of the controllers can be bound to the keys of the PC-8001mkIISR. The other machines ignore them.
    #[test]
    fn button_bindings() {
        const SPACE: Position = (9, 6);
        let press = |window: &mut Harness<App>, button| {
            window.state_mut().set_button(button, true);
            window.run_steps(5);
        };
        let mut windows = [window(&[Kind::NBasic, Kind::Characters]), mk2sr_window(&[0x76])]; // HALT
        connect_port(&mut windows[1], "Joystick interface");
        for window in &mut windows {
            window.state_mut().open_window(&Context::default(), SecondaryWindow::KeyboardLayout);
            window.run_steps(5);
            click(window, "Space");
            press(window, Button::Start);
        }
        let [mut pc8001, mut window] = windows;
        assert!(pc8001.query_by_label_contains("button").is_none());
        assert!(pc8001.state_mut().settings().button_bindings.is_empty());

        // The bindings of the buttons are apart from those of the keys.
        window.get_by_label("Press a key to bind it.");
        assert!(window.query_by_label_contains("button").is_none());
        click(&mut window, "Controller");
        click(&mut window, "Space");
        window.get_by_label("Press a controller button to bind it.");
        for button in [Button::Start, Button::East] {
            press(&mut window, button);
        }
        window.get_by_label("Right face button is bound to RETURN. Rebind it to Space?");
        click(&mut window, "Yes");
        click(&mut window, "Bottom face button  \u{d7}");
        assert!(window.query_by_label_contains("Bottom face button").is_none());
        for name in ["Right face button", "Start button"] {
            window.get_by_label(&format!("{name}  \u{d7}"));
        }
        let expected =
            [(Button::South, None), (Button::East, Some(SPACE)), (Button::Start, Some(SPACE))];
        assert_eq!(expected.to_vec(), window.state_mut().settings().button_bindings);
        click(&mut window, "Reset to defaults");
        assert!(window.state_mut().settings().button_bindings.is_empty());
    }

    /// The joystick of the PC-8001mkIISR has the option for eight directions, with which a diagonal presses a key. It is
    /// saved, and reset along with the bindings.
    #[test]
    fn eight_way_joystick() {
        let mut window = mk2sr_window(&[0x76]); // HALT
        connect_port(&mut window, "Joystick interface");
        window.state_mut().open_window(&Context::default(), SecondaryWindow::KeyboardLayout);
        window.run_steps(5);
        assert!(window.query_by_label("8-way joystick").is_none());
        click(&mut window, "Controller");
        // The keys that are highlighted have a button or a diagonal.
        let highlighted = |window: &Harness<App>| {
            ["4", "7", "9"].map(|key| {
                let key = window.get_by_role_and_label(Role::Button, key);
                key.accesskit_node().toggled() == Some(Toggled::True)
            })
        };
        assert_eq!([true, false, false], highlighted(&window));
        click(&mut window, "7");
        assert!(window.query_by_label("Joystick up left").is_none());
        click(&mut window, "8-way joystick");
        window.get_by_label("Joystick up left");
        assert_eq!([true; 3], highlighted(&window));
        let settings = window.state_mut().settings();
        assert!(settings.is_eight_way);
        let mut app = App::new(
            &Context::default(),
            None,
            settings,
            Library::new("".into()),
            None,
            Vec::new(),
        );
        assert!(app.settings().is_eight_way);
        click(&mut window, "Reset to defaults");
        assert!(!window.state_mut().settings().is_eight_way);

        for model in [settings::Model::Pc8001, settings::Model::Pc8001Mk2] {
            window.state_mut().emulator.model = model;
            window.state_mut().update_keycaps();
            window.run_steps(1);
            assert!(window.query_by_label("8-way joystick").is_none());
        }
    }

    /// The expansion unit is chosen in the settings, along with what it contains.
    #[test]
    fn expansion_units() {
        // The units are below the part of the settings that is in view.
        let choose = |window: &mut Harness<App>, unit| {
            window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
            window.state_mut().emulator.is_paused = true;
            window.run_steps(5);
            window.get_by_label(unit).scroll_to_me();
            window.run_steps(30);
            click(window, unit);
        };
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        // Only the ROMs of the unit that is connected are shown.
        for (unit, rom) in
            [("PC-8033", None), ("PC-8011", Some(0)), ("PC-8012", Some(1)), ("PC-8013", Some(2))]
        {
            choose(&mut window, unit);
            let roms = ["PC-8011 PROMs", "PC-8012 PROM", "PC-8013 PROM"];
            let shown = roms.iter().position(|label| window.query_by_label(label).is_some());
            assert_eq!(rom, shown);
        }
        window.get_by_label("PC-8012-02 RAM cards");
        window.state_mut().settings_draft.as_mut().unwrap().expansion.pc8013.pc8012_02 = 2;
        click(&mut window, "OK");
        let choice = window.state().emulator.settings_draft().expansion;
        assert_eq!((ExpansionUnit::Pc8013, 2), (choice.unit, choice.pc8013.pc8012_02));

        // The PC-8011 can only start with its PROMs once they have an image.
        choose(&mut window, "PC-8011");
        window.get_by_label("Needs the PC-8011 PROMs");
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        let proms = image(Kind::Pc8011Proms, &[]);
        add(&mut draft.roms, draft.model, Kind::Pc8011Proms, proms);
        draft.expansion.pc8011.memory_packs = 2;
        window.run_steps(5);
        assert!(window.query_by_label("Needs the PC-8011 PROMs").is_none());
        window.get_by_value("PC-8001 ROM").click();
        window.run_steps(5);
        click(&mut window, "PROMs at 6000-7FFF");
        click(&mut window, "OK");
        let choice = window.state().emulator.settings_draft().expansion;
        assert_eq!(ExpansionUnit::Pc8011, choice.unit);
        let expected = Pc8011Choice { memory_packs: 2, reset_mode: Pc8011ResetMode::Mode3 };
        assert_eq!(expected, choice.pc8011);
    }

    /// The settings have a list of the versions of each ROM image, which are only deleted once the user accepts it.
    #[test]
    fn rom_versions() {
        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let versions = [1, 2].map(|byte| rom_image(Kind::NBasic, &[byte]));
        let labels = versions
            .each_ref()
            .map(|file| file.path().file_name().unwrap().to_string_lossy().into_owned());
        let paths = versions.iter().map(|file| file.path().into()).collect();
        window.state_mut().import_rom(settings::Model::Pc8001.into(), Kind::NBasic, paths);
        window.run_steps(5);
        window.get_by_value(&labels[1]).click();
        window.run_steps(5);
        click(&mut window, &labels[0]);
        click(&mut window, "OK");
        let first_byte = |window: &Harness<App>| {
            window.state().emulator.roms.contents(settings::Model::Pc8001, Kind::NBasic)[0]
        };
        assert_eq!(1, first_byte(&window));

        let count = |window: &Harness<App>| {
            window.state().emulator.library.read_roms().0.images(Kind::NBasic).len()
        };
        for button in ["Cancel", "OK"] {
            window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
            window.run_steps(5);
            window.query_all_by_label("Delete").next().unwrap().click();
            window.run_steps(5);
            assert!(window.query_by_value(&labels[0]).is_none());
            assert_eq!(3, count(&window));
            click(&mut window, button);
            assert_eq!(button == "Cancel", first_byte(&window) == 1);
        }
        assert_eq!((2, 0), (count(&window), window.state().emulator.errors.len()));
    }

    /// The window of the disk unit shows the disk of each drive, and opens when a disk image is dropped.
    #[test]
    fn disk_unit() {
        use hacchi::disk::{d88, Density, Disk, TrackByte};

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        // The unit needs a port, and the machine does not start without the ROM of the one that is connected.
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.import_roms(&[(Kind::Pc80S31, image(Kind::Pc80S31, &[]))]);
        assert_eq!(Model::Pc80S31, draft.peripherals.disk_unit_model);
        window.run_steps(5);
        assert!(window.query_by_label("PC-80S31 ROM").is_none());
        window.get_by_label("Needs an expansion unit");
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.peripherals.disk_unit_model = Model::Pc8031_2W;
        draft.expansion.unit = ExpansionUnit::Pc8033;
        window.run_steps(5);
        assert_eq!(0, window.query_all_by_value("Missing").count());
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.has_disk_unit = true;
        window.run_steps(5);
        assert_eq!(1, window.query_all_by_value("Missing").count());
        click(&mut window, "OK");
        window.get_by_label("Missing ROM images");
        window.get_by_label("PC-8031-2W ROM (2 KB)");
        let firmware = rom_image(Kind::Pc8031, &[]);
        open_files(&mut window, [firmware.path().into()], None);
        assert!(window.state().emulator.errors.is_empty());
        assert!(window.state_mut().emulator.disk_unit().is_some());

        // In standby, the lamps of the drives are dim, except that of drive 4, which this unit lacks.
        window.state_mut().emulator.is_turbo = true;
        window.run_steps(1);
        let levels = window.state().emulator.lamp_levels;
        assert!(levels[0] > 0.0 && levels[..3].iter().all(|level| *level < 0.1), "{levels:?}");
        assert!(levels[3] > 0.9, "{levels:?}");
        window.get_by_label("Lamp of drive 2");
        assert!(window.query_by_label("Lamp of drive 3").is_none());
        window.state_mut().emulator.is_paused = true;

        // A disk image goes to the first drive.
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("system.d88");
        std::fs::write(&path, d88::write(&Disk::unformatted(84))).unwrap();
        open_files(&mut window, [path], None);
        assert!(window.state().open_windows.contains(&SecondaryWindow::DiskUnit));
        window.get_by_label("system");
        window.get_by_label("No disk");

        // Its name tells whether it has changes that are not saved.
        let drive = window.state_mut().emulator.disk_unit().unwrap().drive(0).unwrap();
        drive.write(0, Density::Mfm, TrackByte::default());
        window.run_steps(1);
        window.get_by_label("system *");

        // Each drive has its buttons.
        window.query_all_by_label("Eject").next().unwrap().click();
        window.run_steps(5);
        let unit = window.state_mut().emulator.disk_unit().unwrap();
        assert!(unit.drive(0).unwrap().disk().is_none());
        assert_eq!(2, window.query_all_by_label("No disk").count());

        // A PC-8032-2W adds two drives, which the window shows.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.peripherals.has_disk_unit_expansion = true;
        window.run_steps(5);
        click(&mut window, "OK");
        window.run_steps(5);
        assert_eq!(4, window.query_all_by_label("No disk").count());
        // The lamp of each drive is in the menu bar and beside its disk.
        assert_eq!(2, window.query_all_by_label("Lamp of drive 4").count());
    }

    /// Files are imported into the library, and inserted if they are dropped on the main window. If the library has
    /// other items with their names, the user chooses which ones to use.
    #[test]
    fn imports() {
        use hacchi::disk::{d88, Disk};
        use hacchi::tape::Tape;

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        let directory = tempfile::tempdir().unwrap();
        let file = |name: &str, contents: &[u8]| {
            let path = directory.path().join(name);
            std::fs::write(&path, contents).unwrap();
            path
        };
        let tape = file("tape.csw", &Tape::from_cmt(b"tape").unwrap().to_csw());
        let other_tape = file("tape.cmt", b"other");
        let disk = file("system.d88", &d88::write(&Disk::unformatted(80)));
        let invalid = file("invalid.d88", b"");
        let labels = |window: &Harness<App>, kind| -> Vec<String> {
            window.state().emulator.library.labels(kind).to_vec()
        };
        let tape_name = |window: &Harness<App>| window.state().emulator.cassette.name().to_string();

        // An invalid file does not keep the others from the library.
        let files = [invalid.clone(), disk, tape.clone()];
        open_files(&mut window, files, Some(SecondaryWindow::Library));
        window.get_by_label_contains("invalid.d88 cannot be used: ");
        click(&mut window, "Close");
        assert_eq!(["system"], *labels(&window, ItemKind::Disk));
        assert_eq!("No tape", tape_name(&window));
        // The same file does not give another tape.
        open_files(&mut window, [tape.clone()], None);
        assert_eq!("tape", tape_name(&window));
        assert!(window.state().open_windows.contains(&SecondaryWindow::CassetteRecorder));

        window.state_mut().emulator.cassette.eject();
        window.state_mut().emulator.is_turbo = true;
        for (answer, name) in
            [("Cancel", "No tape"), ("Use from library", "tape"), ("Import as new", "tape (2)")]
        {
            open_files(&mut window, [invalid.clone(), other_tape.clone()], None);
            window.get_by_label("The library has other items with these names:\ntape");
            // The machine waits for the answer, and the interface has the keyboard.
            let cycles = |window: &Harness<App>| {
                window.state().emulator.machine.as_ref().unwrap().pc8001.elapsed_cycles()
            };
            let start = cycles(&window);
            window.run_steps(5);
            assert!(start == cycles(&window) && !window.state().input.is_connected);
            click(&mut window, answer);
            window.get_by_label_contains("invalid.d88 cannot be used: ");
            click(&mut window, "Close");
            assert!(start < cycles(&window) && window.state().input.is_connected);
            assert_eq!(name, tape_name(&window));
        }
        assert_eq!(["tape", "tape (2)"], *labels(&window, ItemKind::Tape));
        // Both are found from then on.
        open_files(&mut window, [tape, other_tape], None);
        assert_eq!("tape", tape_name(&window));
        assert_eq!(["tape", "tape (2)"], *labels(&window, ItemKind::Tape));

        // The disks and the tapes of a folder are imported too.
        std::fs::create_dir(directory.path().join("folder")).unwrap();
        let folder = [directory.path().join("folder")];
        open_files(&mut window, folder.clone(), Some(SecondaryWindow::Library));
        window.get_by_label_contains("folder cannot be used: it has no images of disks or tapes.");
        click(&mut window, "Close");
        file("folder/b.cmt", b"b");
        open_files(&mut window, folder.clone(), Some(SecondaryWindow::Library));
        assert_eq!(["b", "tape", "tape (2)"], *labels(&window, ItemKind::Tape));

        // Files that are given while others are imported follow them, unless the user stops the import.
        let files = ["1.cmt", "2.cmt", "3.cmt"].map(|name| file(name, name.as_bytes()));
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Library);
        window.run_steps(5);
        window.state_mut().open_files(files[..2].to_vec(), Some(SecondaryWindow::Library));
        window.state_mut().open_files(files[2..].to_vec(), Some(SecondaryWindow::Library));
        window.run_steps(1);
        window.get_by_label("Importing 1 of 2…");
        window.state_mut().imports[0].files.clear();
        open_files(&mut window, [], Some(SecondaryWindow::Library));
        assert_eq!(["1", "3", "b", "tape", "tape (2)"], *labels(&window, ItemKind::Tape));

        // What is inserted comes first, as the machine waits for it.
        window.state_mut().open_files(files.clone(), Some(SecondaryWindow::Library));
        window.state_mut().open_files([files[0].clone()], None);
        assert!(window.state().imports[0].destination.is_some());
        open_files(&mut window, [], None);
        assert_eq!("1", tape_name(&window));
        assert_eq!(6, labels(&window, ItemKind::Tape).len());
    }

    /// The keys of the cassette recorder stay down until another one is pressed or the tape ends, except for Pause,
    /// which is independent.
    #[test]
    fn recorder_keys() {
        use hacchi::tape::Tape;

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        // It has 10 minutes, on a side of 10.5 minutes.
        let tape = Tape::from_intervals(vec![u64::from(Tape::RATE) / 50; 10 * 60 * 50]);
        let tape = window.state_mut().emulator.library.add_tape("tape", &tape).unwrap();
        window.state_mut().insert_items(vec![(tape, Medium::Tape)]);
        window.run_steps(5);
        // Whether each key can be pressed.
        let enabled = |window: &Harness<App>| {
            ["Record", "Play", "Rewind", "Fast-forward", "Stop", "Pause"]
                .map(|name| !window.get_by_label(name).accesskit_node().is_disabled())
        };
        assert_eq!([true; 6], enabled(&window));

        let press = |window: &mut Harness<App>, name| {
            click(window, name);
            let recorder = &window.state().emulator.cassette.recorder;
            (recorder.mode(), recorder.is_paused)
        };
        assert_eq!((Mode::Stop, true), press(&mut window, "Pause"));
        assert_eq!((Mode::Record, true), press(&mut window, "Record"));
        // Play is down along with Record.
        assert_eq!((Mode::Record, true), press(&mut window, "Play"));
        assert_eq!((Mode::FastForward, true), press(&mut window, "Fast-forward"));
        assert_eq!((Mode::FastForward, false), press(&mut window, "Pause"));

        let recorder = &mut window.state_mut().emulator.cassette.recorder;
        recorder.advance(60 * u64::from(Tape::RATE), false, false);
        window.run_steps(5);
        assert_eq!(Mode::Stop, window.state().emulator.cassette.recorder.mode());
        assert_eq!((Mode::Rewind, false), press(&mut window, "Rewind"));
        assert_eq!((Mode::Stop, false), press(&mut window, "Stop"));

        // The record key is blocked if the tape has no tab.
        window.state_mut().emulator.cassette.is_write_protected = true;
        window.run_steps(5);
        assert_eq!([false, true, true, true, true, true], enabled(&window));
    }

    /// The library window lists the disks or the tapes, where they are inserted, renamed, copied and deleted.
    #[test]
    fn library() {
        use hacchi::tape::Tape;

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        for name in ["other", "tape", "third tape"] {
            let tape = Tape::from_cmt(name.as_bytes()).unwrap();
            window.state_mut().emulator.library.add_tape(name, &tape).unwrap();
        }
        let labels = |window: &Harness<App>, kind| -> Vec<String> {
            window.state().emulator.library.labels(kind).to_vec()
        };
        let tape_name = |window: &Harness<App>| window.state().emulator.cassette.name().to_string();
        let type_text = |window: &mut Harness<App>, text: &str| {
            window.event(Event::Text(text.into()));
            window.run_steps(2);
        };
        click(&mut window, "Machine");
        click(&mut window, "Library…");
        click(&mut window, "Tapes");
        click(&mut window, "tape");
        click(&mut window, "Insert");
        assert_eq!("tape", tape_name(&window));
        assert!(window.state().open_windows.contains(&SecondaryWindow::CassetteRecorder));
        window.state_mut().close_window(SecondaryWindow::CassetteRecorder);
        window.run_steps(5);
        window.get_by_label("In the recorder");
        assert!(window.query_by_label("Insert").is_none());
        // The keys select another item and insert it.
        window.key_press(Key::ArrowDown);
        window.run_steps(5);
        window.key_press(Key::Enter);
        window.run_steps(5);
        assert_eq!("third tape", tape_name(&window));
        window.state_mut().close_window(SecondaryWindow::CassetteRecorder);

        // A name that is refused stays in the field until the user corrects it or leaves it.
        click(&mut window, "tape");
        for (text, key) in [("other", Key::Enter), ("tape 1", Key::Enter), ("2", Key::Escape)] {
            if text != "tape 1" {
                click(&mut window, "Rename");
            }
            type_text(&mut window, text);
            window.key_press(key);
            window.run_steps(5);
            if text == "other" {
                window.get_by_label("other is already in the library.");
                click(&mut window, "Close");
            }
        }
        assert_eq!(["other", "tape 1", "third tape"], *labels(&window, ItemKind::Tape));
        // A message does not confirm a name that is being typed.
        click(&mut window, "Rename");
        type_text(&mut window, "tap");
        window.state_mut().emulator.errors.push("message".into());
        window.run_steps(5);
        click(&mut window, "Close");
        assert_eq!(["other", "tape 1", "third tape"], *labels(&window, ItemKind::Tape));
        window.key_press(Key::Escape);
        window.run_steps(5);
        click(&mut window, "Duplicate");
        assert_eq!(4, labels(&window, ItemKind::Tape).len());
        for answer in ["Cancel", "Delete"] {
            click(&mut window, "Delete…");
            window.get_by_label("Delete tape 1 (2)?");
            click(&mut window, answer);
            assert_eq!(answer == "Cancel", labels(&window, ItemKind::Tape).len() == 4);
        }
        // An item is taken out of the recorder before it is deleted.
        click(&mut window, "third tape");
        click(&mut window, "Delete…");
        click(&mut window, "Delete");
        assert_eq!("No tape", tape_name(&window));
        assert_eq!(["other", "tape 1"], *labels(&window, ItemKind::Tape));

        // Only the items that have all words of the search can be used.
        click(&mut window, "tape 1");
        window.get_by_role(Role::TextInput).focus();
        window.run_steps(2);
        type_text(&mut window, "1 TAPE");
        assert!(window.query_by_label("other").is_none());
        window.get_by_label("Insert");
        type_text(&mut window, "s");
        assert!(window.query_by_label("tape 1").is_none());
        assert!(
            window.query_by_label("Insert").is_none() && window.state().emulator.errors.is_empty()
        );

        // A new disk is given a name. Without a disk unit, there is no drive for it, and it waits for one.
        click(&mut window, "Disks");
        click(&mut window, "New disk");
        type_text(&mut window, "data");
        window.key_press(Key::Enter);
        window.run_steps(5);
        assert_eq!(["data"], *labels(&window, ItemKind::Disk));
        window.get_by_label("No disk unit");
        window.key_press(Key::Enter);
        window.run_steps(5);
        window.get_by_label(DISK_UNIT_MISSING);
        click(&mut window, "Settings…");
        assert!(window.state().settings_draft.is_some());
        window.state_mut().close_window(SecondaryWindow::Settings);
        connect_disk_unit(&mut window);
        window.get_by_label("In drive 1");
        assert!(window.state().emulator.errors.is_empty());
    }

    /// "Insert…" opens the library for its drive or for the recorder, where an item is inserted from there or from a
    /// file. The library then closes.
    #[test]
    fn insertions() {
        use hacchi::disk::{d88, Disk};

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        connect_disk_unit(&mut window);
        let library = &mut window.state_mut().emulator.library;
        for name in ["a", "b"] {
            library.add_disk(name, &Disk::unformatted(80)).unwrap();
        }
        let names = |window: &Harness<App>| {
            let images = &window.state().emulator.disk_images[..2];
            [0, 1].map(|drive| images[drive].item.as_ref().map(|item| item.label.clone()))
        };
        let insert = |window: &mut Harness<App>, drive: usize| {
            window.query_all_by_label("Insert…").nth(drive).unwrap().click();
            window.run_steps(5);
        };
        let has_library =
            |window: &Harness<App>| window.state().open_windows.contains(&SecondaryWindow::Library);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::DiskUnit);
        window.run_steps(5);
        insert(&mut window, 1);
        click(&mut window, "b");
        // Only this drive has a button. The lamps have the numbers as well.
        let button = Role::Button;
        assert!(window.query_by_role_and_label(button, "1").is_none());
        window.get_by_role_and_label(button, "2").click();
        window.run_steps(5);
        assert_eq!([None, Some("b".to_string())], names(&window));
        assert!(!has_library(&window));

        // The disk of the drive is selected. Another file is only imported and selected.
        insert(&mut window, 1);
        window.get_by_label("In drive 2");
        let directory = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = directory.path().join(name);
            std::fs::write(&path, d88::write(&Disk::unformatted(80))).unwrap();
            path
        };
        open_files(&mut window, [file("c.d88")], Some(SecondaryWindow::Library));
        assert_eq!([None, Some("b".to_string())], names(&window));
        assert!(has_library(&window));
        window.key_press(Key::Enter);
        window.run_steps(5);
        assert_eq!([None, Some("c".to_string())], names(&window));
        assert!(!has_library(&window));

        // The window of the disk unit fills the first empty drive.
        let both = |names: [&str; 2]| names.map(|name| Some(name.to_string()));
        open_files(&mut window, [file("f.d88")], Some(SecondaryWindow::DiskUnit));
        assert_eq!(both(["f", "c"]), names(&window));
        // A disk that is in a drive already stays there. The others go in the other drives.
        open_files(&mut window, [file("c.d88"), file("d.d88"), file("e.d88")], None);
        assert_eq!(both(["d", "c"]), names(&window));
        insert(&mut window, 0);
        open_files(&mut window, [file("c.d88")], None);
        assert!(has_library(&window));
        assert_eq!(both(["d", "c"]), names(&window));

        // A tape does not go in the list of disks.
        let tape = directory.path().join("tape.cmt");
        std::fs::write(&tape, b"tape").unwrap();
        open_files(&mut window, [file("i.d88"), tape], Some(SecondaryWindow::Library));
        assert_eq!("No tape", window.state().emulator.cassette.name());
        window.key_press(Key::Enter);
        window.run_steps(5);
        assert_eq!(both(["i", "c"]), names(&window));

        // Several files can have the same disk, and others can follow before it is inserted.
        for drive in [0, 1] {
            window.state_mut().emulator.eject_disk(drive);
        }
        std::fs::create_dir(directory.path().join("copy")).unwrap();
        let files = [file("g.d88"), file("copy/g.d88")];
        window.state_mut().open_files(files, Some(SecondaryWindow::DiskUnit));
        open_files(&mut window, [file("h.d88")], Some(SecondaryWindow::DiskUnit));
        assert_eq!(both(["g", "h"]), names(&window));
    }

    /// A disk or a tape from a state is saved in the library with a label that the user chooses. It only takes the
    /// place of another one once the user confirms this.
    #[test]
    fn state_disks() {
        use hacchi::disk::Disk;

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        connect_disk_unit(&mut window);
        let emulator = &mut window.state_mut().emulator;
        let disk = emulator.library.add_disk("game", &Disk::unformatted(80)).unwrap();
        emulator.insert_disk(0, &disk);
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path().join("monday.state");
        std::fs::write(&state, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();
        emulator.eject_disk(0);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::DiskUnit);
        window.run_steps(5);
        assert!(window.query_by_label("Save to library…").is_none());

        for (label, item) in [("game", "game"), ("copy", "copy")] {
            open_files(&mut window, [state.clone()], None);
            window.get_by_label("monday (disk 1)");
            click(&mut window, "Save to library…");
            // The list gives the labels of the other disks, and the field has the keyboard.
            assert!(window.query_by_label("Import…").is_none());
            click(&mut window, "game");
            assert!(window.query_by_label_contains("Insert in drive").is_none());
            window.event(Event::Text(label.into()));
            window.run_steps(5);
            click(&mut window, "Save");
            if label == "game" {
                window.get_by_label("Replace game?");
                click(&mut window, "Cancel");
                window.key_press(Key::Enter);
                window.run_steps(5);
                click(&mut window, "Replace");
            }
            assert!(!window.state().open_windows.contains(&SecondaryWindow::Library));
            assert!(window.query_by_label("Save to library…").is_none());
            let image = &window.state().emulator.disk_images[0];
            assert_eq!(item, image.item.as_ref().unwrap().label);
            window.state_mut().emulator.eject_disk(0);
        }
        let library = &window.state().emulator.library;
        assert_eq!(["copy", "game"], *library.labels(ItemKind::Disk));

        // The recorder has the same button for a tape.
        let emulator = &mut window.state_mut().emulator;
        let tape = Tape::from_intervals(vec![1000; 100]);
        let tape = emulator.library.add_tape("tape", &tape).unwrap();
        emulator.insert_tape(&tape);
        let tape_state = directory.path().join("tape.state");
        std::fs::write(&tape_state, emulator.save_state().unwrap().0).unwrap();
        emulator.cassette.eject();
        window.state_mut().close_window(SecondaryWindow::DiskUnit);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::CassetteRecorder);
        open_files(&mut window, [tape_state], None);
        click(&mut window, "Save to library…");
        window.get_by_label("Save the tape as");
        window.key_press(Key::Enter);
        window.run_steps(5);
        let library = &window.state().emulator.library;
        assert_eq!(["tape", "tape (tape)"], *library.labels(ItemKind::Tape));
        assert!(window.query_by_label("Save to library…").is_none());

        // The library does not wait for a disk that is no longer there.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::DiskUnit);
        open_files(&mut window, [state], None);
        click(&mut window, "Save to library…");
        window.state_mut().emulator.eject_disk(0);
        window.run_steps(5);
        window.get_by_label("Import…");
    }

    /// A disk or a tape whose changes cannot be saved stays until the user accepts to discard them. The program does
    /// not end before either.
    #[test]
    fn unsaved_changes() {
        use hacchi::disk::{Density, Disk, TrackByte};
        use hacchi::tape::Tape;

        let mut window = window(&[Kind::NBasic, Kind::Characters]);
        connect_disk_unit(&mut window);
        window.state_mut().emulator.is_paused = true;

        let library = &mut window.state_mut().emulator.library;
        let disk = library.add_disk("system", &Disk::unformatted(80)).unwrap();
        window.state_mut().insert_items(vec![(disk.clone(), Medium::Disk(0))]);
        let has_disk = |window: &mut Harness<App>| {
            let unit = window.state_mut().emulator.disk_unit();
            unit.is_some_and(|unit| unit.drive(0).unwrap().disk().is_some())
        };
        assert!(has_disk(&mut window));

        // Neither disks nor tapes can be written, as files have taken the places of their folders.
        let directory = tempfile::tempdir().unwrap();
        for folder in ["Disks", "Tapes"] {
            std::fs::write(directory.path().join(folder), []).unwrap();
        }
        window.state_mut().emulator.library = Library::new(directory.path().into());
        let drive = window.state_mut().emulator.disk_unit().unwrap().drive(0).unwrap();
        drive.write(0, Density::Mfm, TrackByte::default());
        while window.state().emulator.errors.is_empty() {
            window.run_steps(1);
        }
        window.run_steps(5);
        window.get_by_label_contains("cannot be created");
        click(&mut window, "Close");
        window.query_all_by_label("Eject").next().unwrap().click();
        window.run_steps(5);
        window.get_by_label_contains("Disk 1 has unsaved changes.");
        // The machine waits for the answer, as do files that would be inserted.
        window.state_mut().open_files(["missing.d88".into()], None);
        let cycles = |window: &mut Harness<App>| {
            window.state().emulator.machine.as_ref().unwrap().pc8001.elapsed_cycles()
        };
        let start = cycles(&mut window);
        window.state_mut().emulator.is_paused = false;
        window.run_steps(5);
        assert_eq!(start, cycles(&mut window));
        window.state_mut().emulator.is_paused = true;
        assert!(window.state_mut().imports.pop_front().is_some());
        click(&mut window, "Cancel");
        assert!(window.query_by_label_contains("unsaved").is_none() && has_disk(&mut window));

        // The disk leaves its drive if it is inserted in another one.
        window.state_mut().insert_items(vec![(disk, Medium::Disk(1))]);
        window.run_steps(5);
        window.get_by_label_contains("Disk 1 has unsaved changes.");
        click(&mut window, "Cancel");
        assert!(has_disk(&mut window));

        // The settings can remove the disk unit, and even the machine if one of its ROM images is missing.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let draft = window.state().settings_draft.clone().unwrap();
        let mut without_unit = draft.clone();
        without_unit.peripherals.has_disk_unit = false;
        let mut without_basic = draft.clone();
        without_basic.model = settings::Model::Pc8001Mk2;
        for draft in [without_unit, without_basic] {
            window.state_mut().settings_draft = Some(draft);
            window.run_steps(5);
            click(&mut window, "OK");
            window.key_press(Key::Escape);
            window.run_steps(5);
            assert!(window.query_by_label_contains("unsaved").is_none() && has_disk(&mut window));
        }
        window.state_mut().settings_draft = Some(draft);
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        remove(&mut draft.roms, Kind::NBasic);
        click(&mut window, "OK");
        assert!(has_disk(&mut window));
        click(&mut window, "Discard");
        assert!(window.state().emulator.machine.is_none());
        assert!(
            window.state().settings_draft.is_none() && window.state().emulator.errors.is_empty()
        );

        // What is recorded on a tape cannot be saved either.
        let recorder = &mut window.state_mut().emulator.cassette.recorder;
        *recorder = hacchi::tape::Recorder::new(Tape::blank(10));
        recorder.set_mode(Mode::Record);
        recorder.advance(u64::from(Tape::RATE), true, true);
        for answer in ["Cancel", "Discard"] {
            assert!(!window.state_mut().quit());
            window.run_steps(5);
            window.get_by_label_contains("The tape has unsaved changes.");
            click(&mut window, answer);
        }
        assert!(window.state().has_quit);
    }

    /// A serial port that listens takes a connection from another program, which then exchanges bytes with the machine,
    /// until the user closes it.
    #[test]
    fn serial_ports() {
        use std::io::Read;
        use std::net::{Shutdown, TcpStream};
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
        let n_basic = rom_image(Kind::NBasic, &program);
        let font = rom_image(Kind::Characters, &[]);
        let paths = vec![n_basic.path().into(), font.path().into()];
        let mut window = harness(paths);

        click(&mut window, "Peripherals");
        click(&mut window, "Show the serial ports…");
        window.get_by_label("Serial port");
        assert!(window.query_by_label("PC-8011 channel 1").is_none());

        // The field of the address is wide enough for one, and can be typed in.
        window.state_mut().emulator.serial_connections[0].settings.mode = serial::Mode::Listen;
        window.run_steps(2);
        let address = window.get_by_role(Role::TextInput);
        assert!(address.rect().width() >= 200.0);
        address.click();
        window.run_steps(2);
        window.get_by_role(Role::TextInput).type_text("0");
        window.run_steps(2);
        assert_eq!("0", window.state().emulator.serial_connections[0].settings.address);
        click(&mut window, "Listen");
        window.get_by_label("Listening on 127.0.0.1:0");
        let port = window.state().emulator.serial_connections[0].listening_port().unwrap();

        let mut other = TcpStream::connect(("127.0.0.1", port)).unwrap();
        other.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
        other.write_all(&[b'O', b'K', 0x80 | b'A']).unwrap();
        window.state_mut().emulator.is_turbo = true;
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
            let machine = window.state_mut().emulator.machine.as_mut().unwrap();
            machine.serial_link(SerialPort::Machine).map(|link| link.pending_len())
        };
        window.state_mut().emulator.is_turbo = false;
        other.write_all(b"The connection is over.").unwrap();
        // Closing it entirely would abort the connection if the machine has sent bytes that were not read.
        other.shutdown(Shutdown::Write).unwrap();
        while window.state().emulator.serial_connections[0].is_connected() {
            assert!(start.elapsed() < Duration::from_secs(30));
            window.run_steps(1);
        }
        assert!(link(&mut window).is_some_and(|pending| pending > 1), "{:?}", link(&mut window));
        window.state_mut().emulator.is_turbo = true;
        while link(&mut window).is_some() {
            assert!(start.elapsed() < Duration::from_secs(30));
            window.run_steps(1);
        }

        click(&mut window, "Disconnect");
        window.get_by_label("Not connected");
        assert!(link(&mut window).is_none());
    }
}

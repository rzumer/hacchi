//! The contents of the windows: the picture of the machine under a menu, the settings, and the peripherals.

use crate::audio::Audio;
use crate::cassette::{self, Cassette};
use crate::controllers::Controllers;
use crate::disks;
use crate::emulator::{Emulator, Medium, SNAPSHOT_EXTENSION, STATE_EXTENSION};
use crate::expansion::{ExpansionUnit, RamCardChoice};
use crate::files;
use crate::graphics;
use crate::keyboard::{HostKeyboard, Input};
use crate::keycaps::Keycaps;
use crate::machine::{Machine, PrinterPort, PrinterSwitch};
use crate::pcg;
use crate::plotter::{self, PlotterWindow};
use crate::printer::Paper;
use crate::roms::Kind;
use crate::serial::{self, SerialPort};
use crate::settings::{self, Settings, SettingsDraft};
use egui::collapsing_header::CollapsingState;
use egui::epaint::{ImageDelta, TextureAtlas};
use egui::{
    vec2, Color32, ColorImage, Context, Event, Key, Rect, TextureHandle, TextureId, TextureOptions,
    Ui, Vec2, ViewportCommand, ViewportId,
};
use egui_wgpu::RenderState;
use gilrs::Button;
use hacchi::disk_unit::Model;
use hacchi::monitor::Monitor;
use hacchi::pc8001::{
    Basic, Mk2SrBasic, Pc8011ResetMode, Ram, RamCard, RamCardJumpers, SerialRate, MK2_SLOTS,
    PC8012_SLOTS, PC8013_SLOTS, RAM_CARD_BANKS,
};
use hacchi::printer::{self, Country, FormLength};
use hacchi::tape::{Mode, MAX_LOAD_LEVEL};
use rfd::{AsyncFileDialog, FileHandle};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::Window;

/// The height that the main window leaves for the menu when it opens. The menu only has a height once it is drawn.
pub const MENU_HEIGHT: f32 = 32.0;

/// The size of the picture when each dot is made of 1x2 pixels.
const PICTURE_SIZE: Vec2 = vec2(Monitor::WIDTH as f32, 2.0 * Monitor::HEIGHT as f32);
/// The pixel aspect ratio of the picture on a monitor, the width of a dot for a height of 1.
///
/// The PC-8001 outputs dots at 4 times the frequency of the color subcarrier of NTSC, 14.318 MHz. A monitor that shows
/// an NTSC picture with its standard size has square dots at 12 3/11 MHz. BT.601 samples it at 13.5 MHz, and the usual
/// ratio between the width and the height of such a sample is 10/11, which SMPTE RP 187 also uses to resample pictures
/// (annex A.4). Dots of the PC-8001 are therefore 6/7 as wide as the lines of an interlaced picture are high, and its
/// lines are twice as high, as it does not interlace them. Its dots are thus 7/3 as high as they are wide, which makes
/// 640x200 dots slightly wider than 4:3. The exact ratio that RP 187 gives, 160/177 (table 2), would make the picture
/// 0.6% higher. The size of a picture also depends on the adjustments of each monitor, which this leaves at the
/// standard.
const PIXEL_ASPECT_RATIO: f32 = 3.0 / 7.0;
/// The ratio by which the picture is stretched vertically to correct its pixel aspect ratio, from that of
/// [`PICTURE_SIZE`], which keeps the dots sharp but makes the picture flatter.
const STRETCH: f32 = (PICTURE_SIZE.x / Monitor::WIDTH as f32)
    / (PICTURE_SIZE.y / Monitor::HEIGHT as f32)
    / PIXEL_ASPECT_RATIO;

const FULL_SCREEN_KEY: Key = Key::F11;
/// How long the printer has to stop printing for what it prints next to open its window again.
const PRINT_PAUSE: Duration = Duration::from_secs(1);

/// A window that opens beside the main one.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum SecondaryWindow {
    Settings,
    KeyboardLayout,
    Printer(PrinterPort),
    Plotter,
    CassetteRecorder,
    DiskUnit,
    SerialPorts,
}

impl SecondaryWindow {
    pub fn title(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::KeyboardLayout => "Keyboard layout",
            Self::Printer(PrinterPort::Machine) => "Printer",
            Self::Printer(PrinterPort::DiskUnit) => "Disk unit printer",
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
            Self::Settings | Self::KeyboardLayout => true,
            Self::Printer(port) => emulator.has_printer(port),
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
    /// Whether the picture is stretched to the pixel aspect ratio of a monitor.
    pub is_aspect_corrected: bool,
    /// Whether the keyboard is shown under the picture.
    pub has_keycaps: bool,
}

/// What to do with the file that the user chooses in a dialog.
type FileAction = Box<dyn FnOnce(&mut App, PathBuf)>;

/// What to do once the user accepts that changes are discarded.
type PendingAction = Box<dyn FnOnce(&mut App)>;

/// A dialog that a window has to open.
pub enum FileRequest {
    /// For the user to choose a file to open.
    Open(AsyncFileDialog),
    /// For the user to choose where to save a file.
    Save(AsyncFileDialog),
}

impl FileRequest {
    /// Opens the dialog in front of a window. Returns the file once the dialog is closed, or `None` if the user has
    /// cancelled.
    pub fn open(self, parent: &Window) -> Pin<Box<dyn Future<Output = Option<FileHandle>> + Send>> {
        match self {
            Self::Open(dialog) => Box::pin(dialog.set_parent(parent).pick_file()),
            Self::Save(dialog) => Box::pin(dialog.set_parent(parent).save_file()),
        }
    }
}

/// A dialog in which the user is choosing a file. The machine keeps running in the meantime.
struct FileDialog {
    /// The request for the dialog, until a window takes it.
    request: Option<FileRequest>,
    action: FileAction,
}

impl FileDialog {
    fn new(request: FileRequest, action: impl FnOnce(&mut App, PathBuf) + 'static) -> Self {
        Self { request: Some(request), action: Box::new(action) }
    }
}

/// What a printer has printed since its paper was last torn off.
#[derive(Default)]
struct Printout {
    paper: Paper,
    /// When the printer last printed something, which opens its window when it begins again after a pause.
    last_print: Option<Instant>,
}

/// The emulator, and the state of its interface.
pub struct App {
    pub emulator: Emulator,
    pub keyboard: HostKeyboard,
    controllers: Controllers,
    /// What the printer of the machine and that of the disk unit have printed, in the order of [`PrinterPort::ALL`].
    printouts: [Printout; 2],
    plotter_window: PlotterWindow,
    pub open_windows: BTreeSet<SecondaryWindow>,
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
    /// What to do if the user accepts to discard the changes that the errors name, if anything. The windows cannot be
    /// used until the user has answered.
    pending_action: Option<PendingAction>,
    /// Whether the program has to end.
    pub has_quit: bool,
    keycaps: Keycaps,
    /// The keyboard of [`SecondaryWindow::KeyboardLayout`].
    layout_keycaps: Keycaps,
    /// A layout that waits for the window to take its new size, so that the picture does not move in between. It comes
    /// with the size of the window when it was asked for, and the number of frames since.
    pending_layout: Option<(Layout, Option<Vec2>, u8)>,
    /// The height of the menu during the last update.
    menu_height: f32,
}

impl App {
    /// Restores the previous state, and starts the machine if its ROM images are available.
    /// The files that are given replace the ones that were last open.
    pub fn new(
        ctx: &Context,
        state: Option<&RenderState>,
        settings: Settings,
        audio: Option<Audio>,
        files: Vec<PathBuf>,
    ) -> Self {
        let black = ColorImage::filled([Monitor::WIDTH, Monitor::HEIGHT], Color32::BLACK);
        crate::keycaps::load_badge_fonts(ctx);
        let mut app = Self {
            emulator: Emulator::new(&settings, audio),
            keyboard: HostKeyboard::default(),
            controllers: Controllers::default(),
            printouts: Default::default(),
            plotter_window: Default::default(),
            open_windows: BTreeSet::new(),
            window_sizes: settings.window_sizes,
            texture: ctx.load_texture("picture", black, TextureOptions::NEAREST),
            layout: Layout {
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
            pending_action: None,
            has_quit: false,
            keycaps: Keycaps::new(),
            layout_keycaps: Keycaps::new(),
            pending_layout: None,
            menu_height: 0.0,
        };
        app.keyboard.set_bindings(settings.key_bindings);
        app.controllers.bindings = settings.button_bindings.into_iter().collect();
        app.controllers.is_eight_way = settings.is_eight_way;
        app.open_files(files);
        app.emulator.restore_disks(settings.disks);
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
        for printout in &mut self.printouts {
            printout.paper.reload_textures();
        }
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
        self.remove_media(|_| true, |app| app.has_quit = true);
        self.has_quit
    }

    /// Opens files, and shows the windows of the cassette recorder and of the disk unit if they take any of them.
    fn open_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let paths: Vec<_> = paths.into_iter().collect();
        let has_tape = paths.iter().any(|path| Cassette::is_image(path));
        let disks = paths.iter().filter(|path| disks::is_image(path)).count();
        // A state comes with its own disks.
        let has_state = paths.iter().any(|path| files::has_extension(path, STATE_EXTENSION));
        let is_removed = |medium| match medium {
            Medium::Tape => has_tape,
            Medium::Disk(drive) => has_state || drive < disks,
        };
        self.remove_media(is_removed, |app| {
            let settings = app.emulator.settings_draft();
            let (has_tape, has_disk) = app.emulator.open_files(paths);
            // The Settings window would otherwise undo what the files have changed.
            if app.settings_draft.is_some() && app.emulator.settings_draft() != settings {
                app.settings_draft = Some(app.emulator.settings_draft());
            }
            app.open_windows.extend(has_tape.then_some(SecondaryWindow::CassetteRecorder));
            app.open_windows.extend(has_disk.then_some(SecondaryWindow::DiskUnit));
            app.update_keycaps();
        });
    }

    /// Gives the model of the machine and its characters to the pictures of its keyboard.
    fn update_keycaps(&mut self) {
        let model = self.emulator.model;
        self.keyboard.has_tab = model != settings::Model::Pc8001;
        self.keycaps.set_model(model);
        self.layout_keycaps.set_model(model);
        if let Some(characters) = self.emulator.characters() {
            self.keycaps.set_characters(characters);
            self.layout_keycaps.set_characters(characters);
        }
    }

    /// Opens a secondary window, or brings it to the front if it is already open.
    fn open_window(&mut self, ctx: &Context, window: SecondaryWindow) {
        if !self.open_windows.insert(window) {
            ctx.send_viewport_cmd_to(window.id(), ViewportCommand::Focus);
        } else if window == SecondaryWindow::Settings {
            self.settings_draft = Some(self.emulator.settings_draft());
        }
    }

    /// Closes a secondary window, and abandons what the user was doing in it.
    pub fn close_window(&mut self, window: SecondaryWindow) {
        self.open_windows.remove(&window);
        match window {
            SecondaryWindow::Settings => self.settings_draft = None,
            SecondaryWindow::KeyboardLayout => {
                self.keyboard.set_capturing(false);
                self.layout_keycaps.deselect();
            }
            _ => {}
        }
    }

    /// Returns the size that a secondary window opens with, which is the one that it had when it was last open, and the
    /// smallest one that its contents fit in.
    pub fn window_size(&mut self, window: SecondaryWindow) -> (Vec2, Vec2) {
        let (size, min_size) = match window {
            SecondaryWindow::Settings => (vec2(560.0, 560.0), vec2(400.0, 160.0)),
            SecondaryWindow::KeyboardLayout => (vec2(900.0, 420.0), vec2(600.0, 320.0)),
            // The window has about the proportions of a sheet of 8.5 by 11 inches under the buttons.
            SecondaryWindow::Printer(_) => (vec2(440.0, 600.0), vec2(300.0, 300.0)),
            // The window has about the proportions of a sheet of A3 under the buttons.
            SecondaryWindow::Plotter => (vec2(660.0, 510.0), vec2(300.0, 250.0)),
            SecondaryWindow::CassetteRecorder => (vec2(360.0, 135.0), vec2(360.0, 135.0)),
            SecondaryWindow::DiskUnit => {
                let drives = self.emulator.disk_unit().map_or(1, |unit| unit.drive_count());
                let size = vec2(420.0, 75.0 * drives as f32);
                (size, size)
            }
            SecondaryWindow::SerialPorts => (vec2(760.0, 130.0), vec2(600.0, 100.0)),
        };
        (self.window_sizes.get(&window).copied().unwrap_or(size).max(min_size), min_size)
    }

    /// Runs the machine until the present. Returns when to call this again, or `None` if the machine does not run.
    pub fn update(&mut self) -> Option<Instant> {
        self.emulator.autosave();
        self.run_machine();
        // The window of what is not connected anymore closes.
        self.open_windows.retain(|window| window.is_available(&mut self.emulator));
        self.emulator.next_run().filter(|_| self.pending_action.is_none())
    }

    /// Presses or releases a button of the controllers. The interface keeps the next one that is pressed while the user
    /// chooses what to bind to a key.
    pub fn set_button(&mut self, button: Button, is_pressed: bool) {
        if is_pressed && self.keyboard.is_capturing {
            self.keyboard.capture(Input::Button(button), true);
        } else if is_pressed {
            self.controllers.pressed.insert(button);
        } else {
            self.controllers.pressed.remove(&button);
        }
    }

    /// Runs the machine until the present, and updates the picture and the paper of the printers and of the plotter. It
    /// is paused while the user is asked about unsaved changes, as it could make others in the meantime.
    fn run_machine(&mut self) {
        if self.pending_action.is_some() {
            self.emulator.machine.iter_mut().for_each(Machine::pause);
            return;
        }
        let mut keys = self.keyboard.next_positions();
        keys.extend(self.keycaps.pressed());
        // The controllers are connected to the machine along with the keyboard. Without the focus, Windows reports some
        // of them as pushed to the top left.
        if !self.keyboard.is_connected {
            self.controllers.pressed.clear();
        }
        if let Some(machine) = &mut self.emulator.machine {
            machine.pc8001.set_joystick(&self.controllers.positions());
        }
        let is_updated = self.emulator.run(&keys);
        if is_updated.is_some() {
            self.update_printouts();
            if let Some(plotter) = self.emulator.plotter() {
                if self.plotter_window.update(plotter) {
                    self.open_windows.insert(SecondaryWindow::Plotter);
                }
            }
        }
        if is_updated == Some(true) {
            self.update_texture();
        }
    }

    /// Adds what the printers have printed since the last call to their paper, on a new sheet for another printer than
    /// before. The window of a printer opens when it begins to print, but stays closed if the user closes it while it
    /// prints.
    fn update_printouts(&mut self) {
        let now = Instant::now();
        for port in PrinterPort::ALL {
            let form_length = self.emulator.printer_configuration(port).form_length;
            let Some(machine) = &mut self.emulator.machine else { return };
            let printout = &mut self.printouts[port as usize];
            let Some((_, y)) = machine.printer_position(port) else { continue };
            let Some((output, is_new_printer)) = machine.take_printed(port) else { continue };
            if is_new_printer {
                // The printer may have fed the paper since its first strike.
                let y = output.strikes.first().map_or(y, |(_, strike)| strike.y);
                printout.paper.start_sheet(y, form_length);
            }
            if !output.strikes.is_empty() {
                if printout.last_print.is_none_or(|time| now - time > PRINT_PAUSE) {
                    self.open_windows.insert(SecondaryWindow::Printer(port));
                }
                printout.last_print = Some(now);
            }
            printout.paper.extend(output);
        }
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
        let picture = machine.pc8001.monitor().picture();
        let pixels = picture.iter().map(|color| colors[usize::from(color & 0b111)]);
        let size = [Monitor::WIDTH, Monitor::HEIGHT];
        let image = Arc::new(ColorImage::new(size, pixels.collect()));
        // Dots cannot all have the same size unless they take up a whole number of pixels, so they are blended with
        // each other otherwise.
        let is_sharp = !self.layout.is_aspect_corrected && self.picture_scale.fract() == 0.0;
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
                        let size = [Monitor::WIDTH, Monitor::HEIGHT];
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
                        if let Some(machine) = &mut self.emulator.machine {
                            let state = machine.pc8001.save_state();
                            self.file_dialog = Some(FileDialog::new(request, move |app, path| {
                                app.emulator.errors.extend(files::write(&path, &state).err());
                            }));
                        }
                    }
                    if ui.button("Load state…").clicked() {
                        let dialog =
                            AsyncFileDialog::new().set_title("Load a state of the machine");
                        let extensions = [STATE_EXTENSION, SNAPSHOT_EXTENSION];
                        let request = FileRequest::Open(dialog.add_filter("State", &extensions));
                        self.file_dialog = Some(FileDialog::new(request, |app, path| {
                            app.open_files([path]);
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
                let has_printer =
                    PrinterPort::ALL.into_iter().any(|port| self.emulator.has_printer(port));
                let has_printer_sound = has_sound && has_printer;
                let has_drives = self.emulator.disk_unit().is_some();
                let has_drive_sound =
                    has_sound && has_drives && self.emulator.drive_sounds.is_some();
                let has_tape_sound = has_sound && self.emulator.peripherals.has_cassette;
                let has_pcg_sound = has_sound && self.emulator.configuration().pcg().is_some();
                let sounds = [
                    ("Printer sound", has_printer_sound, &mut self.emulator.printer_volume),
                    ("Drive sound", has_drive_sound, &mut self.emulator.drive_volume),
                    ("Tape sound", has_tape_sound, &mut self.emulator.tape_volume),
                    ("PCG sound", has_pcg_sound, &mut self.emulator.pcg_volume),
                ];
                for (name, is_enabled, volume) in sounds {
                    ui.add_enabled_ui(is_enabled, |ui| {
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
                // The windows are listed in the order of the peripherals in the settings.
                let printer = SecondaryWindow::Printer(PrinterPort::Machine);
                self.show_window_button(ui, "Show the printer…", printer);
                self.show_window_button(ui, "Show the plotter…", SecondaryWindow::Plotter);
                let pcg = self.emulator.configuration().pcg();
                let has_pcg_switch = matches!(pcg, Some(hacchi::pcg::Model::Pcg8100(_)));
                ui.add_enabled_ui(has_pcg_switch, |ui| {
                    ui.checkbox(&mut self.emulator.is_pcg_switch_on, "PCG-8100 switch");
                });
                let recorder = SecondaryWindow::CassetteRecorder;
                self.show_window_button(ui, "Show the cassette recorder…", recorder);
                self.show_window_button(ui, "Show the disk unit…", SecondaryWindow::DiskUnit);
                let printer = SecondaryWindow::Printer(PrinterPort::DiskUnit);
                self.show_window_button(ui, "Show the disk unit printer…", printer);
                self.show_window_button(ui, "Show the serial ports…", SecondaryWindow::SerialPorts);
            });

            ui.menu_button("Keyboard", |ui| {
                ui.checkbox(&mut self.keyboard.is_kana_locked, "KANA");
                ui.add_enabled_ui(self.emulator.machine.is_some(), |ui| {
                    let mut layout = self.next_layout();
                    if ui.checkbox(&mut layout.has_keycaps, "Show the keyboard").changed() {
                        self.set_layout(ui.ctx(), layout);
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
        let size = main_window_size(scale, self.next_layout(), self.menu_height);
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
        let size = fit_picture(area.size() * pixels_per_point, self.layout.is_aspect_corrected);
        let scale = size.x / PICTURE_SIZE.x;
        if scale != self.picture_scale {
            self.picture_scale = scale;
            // The filter depends on the scale, and a paused machine has no other picture to apply it to.
            self.update_texture();
        }
        // Pixels are blurry if the picture is not aligned with those of the host.
        let corner = ((area.center() * pixels_per_point).to_vec2() - size / 2.0).round();
        let picture = Rect::from_min_size(corner.to_pos2(), size) / pixels_per_point;

        if !self.crt.paint(ui.painter(), picture) {
            let texture_area = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(self.texture.id(), picture, texture_area, Color32::WHITE);
        }
    }

    /// Asks for the ROM images that are missing.
    fn show_missing_roms(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 3.0);
            ui.heading(format!("The ROM images of the {} are missing", self.emulator.model));
            ui.add_space(12.0);
            if ui.button("Settings…").clicked() {
                self.open_window(ui.ctx(), SecondaryWindow::Settings);
            }
        });
    }

    /// Returns whether a dialog has to be closed before the windows can be used.
    fn has_dialog(&self) -> bool {
        self.file_dialog.is_some() || self.pending_action.is_some()
    }

    /// Shows the contents of a secondary window.
    pub fn show_window(&mut self, ui: &mut Ui, window: SecondaryWindow) {
        if self.has_dialog() {
            ui.disable();
        }
        match window {
            SecondaryWindow::Settings => self.show_settings(ui),
            SecondaryWindow::KeyboardLayout => self.show_layout(ui),
            SecondaryWindow::Printer(port) => self.show_printer(ui, port),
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
            configure_machine(ui, &mut draft);
            let is_pc8001 = draft.model == settings::Model::Pc8001;

            ui.add_space(24.0);
            ui.heading("ROM images");
            for (kind, path) in Kind::ALL.into_iter().zip(&mut draft.rom_paths) {
                if !kind.is_for(draft.model) {
                    continue;
                }
                ui.add_space(12.0);
                ui.label(kind.label());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let width = ui.available_width() - 90.0;
                    ui.add(egui::TextEdit::singleline(path).desired_width(width));
                    if ui.button("Browse…").clicked() {
                        let title = format!("Choose the {kind}");
                        let mut dialog = AsyncFileDialog::new().set_title(title);
                        // The dialog starts where the current image is.
                        let directory = std::path::Path::new(path.trim()).parent();
                        if let Some(directory) = directory.filter(|directory| directory.is_dir()) {
                            dialog = dialog.set_directory(directory);
                        }
                        let request = FileRequest::Open(dialog);
                        self.file_dialog = Some(FileDialog::new(request, move |app, path| {
                            if let Some(draft) = &mut app.settings_draft {
                                draft.rom_paths[kind as usize] = path.display().to_string();
                            }
                        }));
                    }
                });
            }

            if is_pc8001 {
                ui.add_space(24.0);
                ui.heading("Expansion unit");
                ui.add_space(8.0);
                configure_expansion(ui, &mut draft);
            }

            ui.add_space(24.0);
            ui.heading("Peripherals");
            ui.add_space(8.0);
            let missing = draft.missing_for_disk_unit();
            let peripherals = &mut draft.peripherals;
            ui.horizontal(|ui| {
                ui.checkbox(&mut peripherals.has_printer, "Printer");
                ui.add_enabled_ui(peripherals.has_printer, |ui| {
                    configure_printer(ui, "printer", &mut peripherals.printer);
                });
            });
            let is_connected = peripherals.has_printer;
            configure_printer_options(ui, "printer", is_connected, &mut peripherals.printer);
            plotter::show_setting(ui, &mut draft);
            if is_pc8001 {
                pcg::show_setting(ui, &mut draft);
            }
            let peripherals = &mut draft.peripherals;
            ui.checkbox(&mut peripherals.has_cassette, "Cassette recorder");
            ui.horizontal(|ui| match missing {
                None => {
                    ui.checkbox(&mut peripherals.has_disk_unit, "Disk unit");
                }
                // The disk unit is shown unchecked, but keeps its setting for when it can be connected.
                Some(reason) => {
                    ui.add_enabled(false, egui::Checkbox::new(&mut false, "Disk unit"));
                    ui.weak(reason);
                }
            });
            ui.add_enabled_ui(missing.is_none() && peripherals.has_disk_unit, |ui| {
                ui.indent("disk unit", |ui| {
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
                    // The PC-80S31 has no printer port.
                    if model == Model::Pc80S31 {
                        return;
                    }
                    let printer = &mut peripherals.disk_unit_printer;
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut peripherals.has_disk_unit_printer, "Printer");
                        ui.add_enabled_ui(peripherals.has_disk_unit_printer, |ui| {
                            configure_printer(ui, "disk unit printer", printer);
                        });
                        ui.weak("On the disk unit's port");
                    });
                    let is_connected = peripherals.has_disk_unit_printer;
                    configure_printer_options(ui, "disk unit printer", is_connected, printer);
                });
            });
        });

        let drives = is_accepted.then(|| self.emulator.drive_count(&draft));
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

    /// Applies the settings that the user has accepted. Their window stays open if a ROM image cannot be used, so that
    /// the user can correct it.
    fn apply_settings(&mut self, ctx: &Context) {
        let Some(draft) = &self.settings_draft else { return };
        if self.emulator.apply_settings(draft) {
            self.close_window(SecondaryWindow::Settings);
        }
        self.update_keycaps();
        // The disk unit may have more drives than before.
        let window = SecondaryWindow::DiskUnit;
        let (_, min_size) = self.window_size(window);
        ctx.send_viewport_cmd_to(window.id(), ViewportCommand::MinInnerSize(min_size));
    }

    /// Shows a keyboard to choose a key from, the keys of the host that stand for it, the option for the diagonals of a
    /// joystick, and a button to undo all changes.
    fn show_layout(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("bindings").exact_size(116.0).show(ui, |ui| {
            ui.add_space(8.0);
            self.layout_keycaps.show_bindings(ui, &mut self.keyboard, &mut self.controllers);
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
                ui.add_space(8.0);
                // The row starts from the right.
                ui.horizontal(|ui| {
                    if ui.button("Reset to defaults").clicked() {
                        self.keyboard.set_bindings([]);
                        self.controllers = Controllers::default();
                    }
                    if self.emulator.model == settings::Model::Pc8001Mk2Sr {
                        ui.checkbox(&mut self.controllers.is_eight_way, "8-way joystick");
                    }
                });
            });
        });
        self.layout_keycaps.show(ui, &mut self.keyboard, true);
    }

    /// Shows what a printer has printed, which can be saved or torn off.
    fn show_printer(&mut self, ui: &mut Ui, port: PrinterPort) {
        let form_length = self.emulator.printer_configuration(port).form_length;
        let machine = self.emulator.machine.as_mut();
        let position =
            machine.and_then(|machine| machine.printer_position(port)).unwrap_or_default();
        ui.horizontal(|ui| {
            // The control panel has a SEL lamp, which is green while the printer is selected, and three switches
            // (PC-8023A-C User's Manual, pp. 7-8).
            if let Some(machine) = &mut self.emulator.machine {
                if let Some(is_selected) = machine.is_printer_selected(port) {
                    let (lamp, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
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
            ui.add_enabled_ui(!self.printouts[port as usize].paper.is_empty(), |ui| {
                if ui.button("Save…").clicked() {
                    self.save_paper(port);
                }
                if ui.button("Tear off").clicked() {
                    self.printouts[port as usize].paper.tear_off(position.1, form_length);
                }
            });
        });
        ui.separator();
        self.printouts[port as usize].paper.show(ui, form_length, position);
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
        ui.horizontal(|ui| {
            let cassette = &self.emulator.cassette;
            let modified = if cassette.has_changes() { " *" } else { "" };
            ui.strong(format!("{}{modified}", cassette.name()));
            if ui.button("Open…").clicked() {
                let dialog = AsyncFileDialog::new().set_title("Open a tape");
                let dialog = dialog.add_filter("Tape images and recordings", &cassette::EXTENSIONS);
                self.file_dialog = Some(FileDialog::new(FileRequest::Open(dialog), |app, path| {
                    let open = move |app: &mut Self| {
                        app.emulator.open_tape(&path);
                    };
                    app.remove_media(|medium| medium == Medium::Tape, open);
                }));
            }
            if ui.button("Save as…").clicked() {
                let dialog = AsyncFileDialog::new().set_title("Save the tape");
                let dialog =
                    dialog.add_filter("T88 image", &["t88"]).add_filter("CSW image", &["csw"]);
                let dialog =
                    dialog.add_filter("CMT image", &["cmt"]).add_filter("WAV recording", &["wav"]);
                let request = FileRequest::Save(dialog.set_file_name("tape.t88"));
                self.file_dialog = Some(FileDialog::new(request, |app, path| {
                    app.emulator.errors.extend(app.emulator.cassette.save(&path).err());
                }));
            }
            if ui.button("New tape").clicked() {
                self.remove_media(|medium| medium == Medium::Tape, |app| app.emulator.eject_tape());
            }
        });
        ui.separator();

        let emulator = &mut self.emulator;
        ui.horizontal(|ui| {
            let recorder = &mut emulator.cassette.recorder;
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
        let is_adjustable = emulator.cassette.is_load_level_adjustable();
        let level = &mut emulator.cassette.load_level;
        let slider = egui::Slider::new(level, 0..=MAX_LOAD_LEVEL).text("Load level");
        let slider = ui.add_enabled(is_adjustable, slider);
        // A long recording takes about a second to read again, so this waits until the slider is released.
        if slider.drag_stopped() || slider.changed() && !slider.dragged() {
            emulator.errors.extend(emulator.cassette.apply_load_level().err());
        }
        let (position, duration) = emulator.cassette.times();
        let time = |seconds: f64| format!("{}:{:02}", seconds as u64 / 60, seconds as u64 % 60);
        // The tape only moves while the machine lets the motor run. The N-BASIC of the PC-8001 does so from the start
        // until its first cassette command ends, and then during each command. The BASICs of the PC-8001mkII leave the
        // motor off when they start.
        let is_motor_on =
            emulator.machine.as_ref().is_some_and(|machine| machine.pc8001.is_tape_motor_on());
        ui.horizontal(|ui| {
            ui.monospace(format!("{} / {}", time(position), time(duration)));
            ui.weak(if is_motor_on { "Motor on" } else { "Motor off" });
        });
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

    /// Shows the drives of the disk unit: the disk in each one, with the buttons to open, save and eject it.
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
            let name = image.name(drive_state);
            let modified = if image.has_changes(drive_state) { " *" } else { "" };
            let has_disk = drive_state.disk().is_some();
            let mut is_protected = drive_state.is_write_protected();
            let is_motor_on = drive_state.is_motor_on();

            ui.horizontal(|ui| {
                show_drive_lamp(ui, drive, self.emulator.lamp_levels[drive]);
                ui.label(format!("Drive {}", drive + 1));
                ui.strong(format!("{name}{modified}"));
                ui.weak(if is_motor_on { "Motor on" } else { "Motor off" });
            });
            ui.horizontal(|ui| {
                if ui.button("Open…").clicked() {
                    self.open_disk(drive);
                }
                ui.add_enabled_ui(has_disk, |ui| {
                    if ui.button("Save as…").clicked() {
                        self.save_disk(drive);
                    }
                    if ui.button("Eject").clicked() {
                        let eject = move |app: &mut Self| app.emulator.eject_disk(drive);
                        self.remove_media(|medium| medium == Medium::Disk(drive), eject);
                    }
                    if ui.checkbox(&mut is_protected, "Write-protected").changed() {
                        let unit = self.emulator.disk_unit();
                        if let Some(drive) = unit.and_then(|unit| unit.drive(drive)) {
                            drive.set_write_protected(is_protected);
                        }
                    }
                });
            });
        }
    }

    /// Opens a disk image that the user selects in a drive.
    fn open_disk(&mut self, drive: usize) {
        let dialog = AsyncFileDialog::new().set_title("Open a disk image");
        let dialog = dialog.add_filter("Disk images", &disks::EXTENSIONS);
        self.file_dialog = Some(FileDialog::new(FileRequest::Open(dialog), move |app, path| {
            let open = move |app: &mut Self| {
                app.emulator.open_disk(drive, &path);
            };
            app.remove_media(|medium| medium == Medium::Disk(drive), open);
        }));
    }

    /// Saves the disk of a drive as an image that the user selects.
    fn save_disk(&mut self, drive: usize) {
        let name = self.emulator.disk_images[drive].saved_name();
        let mut dialog = AsyncFileDialog::new().set_title("Save the disk as an image");
        // The first filter gives the default format.
        let mut extensions = disks::SAVED_EXTENSIONS;
        extensions.sort_by_key(|extension| !files::has_extension(&name, extension));
        for extension in extensions {
            let format = format!("{} image", extension.to_uppercase());
            dialog = dialog.add_filter(format, &[extension]);
        }
        let request = FileRequest::Save(dialog.set_file_name(name.to_string_lossy()));
        self.file_dialog = Some(FileDialog::new(request, move |app, path| {
            app.emulator.save_disk(drive, &path);
        }));
    }

    /// Saves what a printer has printed as a PDF document that the user selects.
    fn save_paper(&mut self, port: PrinterPort) {
        let dialog = AsyncFileDialog::new().set_title("Save what was printed");
        let dialog = dialog.add_filter("PDF document", &["pdf"]).set_file_name("printer.pdf");
        self.file_dialog = Some(FileDialog::new(FileRequest::Save(dialog), move |app, path| {
            let form_length = app.emulator.printer_configuration(port).form_length;
            let document = app.printouts[port as usize].paper.pdf(form_length);
            app.emulator.errors.extend(files::write(&path, &document).err());
        }));
    }

    /// Removes and returns the request for a file dialog that the last contents of a window have made, if any.
    pub fn take_file_request(&mut self) -> Option<FileRequest> {
        self.file_dialog.as_mut().and_then(|dialog| dialog.request.take())
    }

    /// Carries out the action of the file dialog, which the user has closed, unless no file was chosen.
    pub fn close_file_dialog(&mut self, ctx: &Context, file: Option<PathBuf>) {
        if let (Some(dialog), Some(file)) = (self.file_dialog.take(), file) {
            (dialog.action)(self, file);
        }
        // The windows can be used again.
        ctx.request_repaint();
    }

    /// Shows the errors in front of the contents of a window, with the choice to discard the changes that are not saved
    /// if something waits for it. All windows show them, since any of them can be hidden behind another one. If the
    /// window is too small for all of the errors, they scroll above the buttons.
    pub fn show_errors(&mut self, ctx: &Context) {
        /// The space around the text for the margins and the buttons.
        const MARGINS: Vec2 = vec2(20.0, 50.0);

        let errors = &mut self.emulator.errors;
        if errors.is_empty() {
            return;
        }
        // The dialog receives the keys, such as CTRL+C to copy its text, even if the user was choosing one to bind.
        self.keyboard.set_capturing(false);
        // The same error can occur again while it is shown, such as when a disk cannot be saved.
        let mut seen = BTreeSet::new();
        errors.retain(|error| seen.insert(error.clone()));
        let can_discard = self.pending_action.is_some();
        let text_size = ctx.content_rect().size() - MARGINS;
        // Each window has its own clock, which starts when it is opened. If the dialog had the same ID in all of them,
        // egui would compare these times to animate its scroll bars, which would then appear without need, over the
        // last line of the text.
        let id = egui::Id::unique(("errors", ctx.viewport_id()));
        let response = egui::Modal::new(id).show(ctx, |ui| {
            // The dialog would otherwise keep the width that it had in a larger window.
            ui.set_max_width(text_size.x.min(ui.spacing().default_area_size.x));
            let area = egui::ScrollArea::vertical().max_height(text_size.y);
            let area = area.min_scrolled_height(0.0);
            area.show(ui, |ui| ui.label(errors.join("\n")));
            ui.add_space(8.0);
            let buttons = |ui: &mut Ui| {
                if ui.button(if can_discard { "Cancel" } else { "Close" }).clicked() {
                    ui.close();
                }
                can_discard && ui.button("Discard").clicked()
            };
            let (_, is_discarded) = egui::Sides::new().show(ui, |_| (), buttons);
            is_discarded
        });
        let is_discarded = response.inner;
        if !is_discarded && !response.should_close() {
            return;
        }
        let action = self.pending_action.take().filter(|_| is_discarded);
        self.emulator.errors.clear();
        if let Some(action) = action {
            action(self);
        }
    }

    /// Shows the contents of the main window.
    pub fn show(&mut self, ui: &mut Ui) {
        let dropped_files = ui.input(|input| input.raw.dropped_files.clone());
        if !dropped_files.is_empty() {
            self.open_files(dropped_files.into_iter().map(|file| file.path().into()));
        }
        let is_full_screen_key = |event: &Event| {
            matches!(event, Event::Key { key: FULL_SCREEN_KEY, pressed: true, repeat: false, .. })
        };
        if ui.input(|input| input.events.iter().any(is_full_screen_key)) {
            toggle_full_screen(ui.ctx());
        }

        self.update_layout(ui.ctx());
        if !is_full_screen(ui.ctx()) {
            let menu = egui::Panel::top("menu").show(ui, |ui| self.show_menu(ui));
            self.menu_height = menu.response.rect.height();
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
                self.keycaps.show(ui, &mut self.keyboard, false);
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

        // The machine has the keyboard while this window has the focus, unless a menu or an error is open.
        let is_interface_active = !self.emulator.errors.is_empty()
            || ui.ctx().any_popup_open()
            || !ui.input(|input| input.focused);
        self.keyboard.is_connected = self.emulator.machine.is_some() && !is_interface_active;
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
            button_bindings: self.controllers.changed_bindings(),
            is_eight_way: self.controllers.is_eight_way,
            ..self.emulator.settings()
        }
    }
}

/// Shows the choice of the machine, with what can be chosen of its board.
fn configure_machine(ui: &mut Ui, draft: &mut SettingsDraft) {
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
                let label = ui.label("RAM card");
                // The machine has bank 0 of a PC-8012-02 itself.
                let small_card = RamCard::Pc8012_02(RamCardJumpers::bank(1));
                let large_card = RamCard::Pc8801_02 { number: 0 };
                let cards = [
                    (None, "None"),
                    (Some(small_card), "PC-8012-02 (32 KB)"),
                    (Some(large_card), "PC-8801-02 (128 KB)"),
                ];
                let card = &mut draft.pc8001mk2sr.ram_card;
                show_choice(ui, "RAM card", card, &cards).labelled_by(label.id);
            }
        }
        ui.end_row();

        let is_mk2 = draft.model != settings::Model::Pc8001;
        let rates = &mut draft.peripherals.serial_rates;
        configure_serial_rate(ui, "Serial port", SerialPort::Machine, is_mk2, rates);
    });
    match draft.model {
        settings::Model::Pc8001 => {}
        settings::Model::Pc8001Mk2 => {
            let mk2 = &mut draft.pc8001mk2;
            ui.checkbox(&mut mk2.has_memory_wait, "Memory wait");
            configure_ram_cards(ui, &mut mk2.ram_cards, 0, MK2_SLOTS - usize::from(mk2.has_pcg));
            let has_free_slot = mk2.ram_cards.pc8012_02 + mk2.ram_cards.pc8801_02 < MK2_SLOTS;
            ui.add_enabled(has_free_slot, egui::Checkbox::new(&mut mk2.has_pcg, "PCG-8200"));
        }
        settings::Model::Pc8001Mk2Sr => {
            ui.checkbox(&mut draft.pc8001mk2sr.has_memory_wait, "Memory wait");
        }
    }
}

/// Shows the choice of the expansion unit, with what can be chosen of it below.
fn configure_expansion(ui: &mut Ui, draft: &mut SettingsDraft) {
    for unit in ExpansionUnit::ALL {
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
    let has_proms = !draft.rom_paths[Kind::Pc8011Proms as usize].trim().is_empty();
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

/// Shows a choice of the model of a printer and of its country, and the button that unfolds its options. Another model
/// comes with the country that NEC sets it for.
fn configure_printer(ui: &mut Ui, id: &str, configuration: &mut printer::Configuration) {
    let model = configuration.model;
    egui::ComboBox::from_id_salt((id, "model")).selected_text(model.to_string()).show_ui(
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
    egui::ComboBox::from_id_salt((id, "country"))
        .selected_text(configuration.country.to_string())
        .width(0.0)
        .show_ui(ui, |ui| {
            for choice in Country::ALL {
                ui.selectable_value(&mut configuration.country, choice, choice.to_string());
            }
        });
    let mut options = printer_options(ui, id);
    if ui.add(egui::Button::new("Options").selected(options.is_open())).clicked() {
        options.toggle(ui);
        options.store(ui.ctx());
    }
}

/// Returns whether the options of a printer are unfolded, which they are not at first.
fn printer_options(ui: &Ui, id: &str) -> CollapsingState {
    let id = egui::Id::unique((id, "options"));
    CollapsingState::load_with_default_open(ui.ctx(), id, false)
}

/// Shows the options of a printer under its model, if they are unfolded. They only change while it is connected.
fn configure_printer_options(
    ui: &mut Ui,
    id: &str,
    is_connected: bool,
    configuration: &mut printer::Configuration,
) {
    printer_options(ui, id).show_body_unindented(ui, |ui| {
        if !is_connected {
            ui.disable();
        }
        ui.indent((id, "options"), |ui| {
            egui::Grid::new((id, "options")).num_columns(2).show(ui, |ui| {
                ui.label("Page length");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut configuration.form_length, FormLength::Lines66, "66 lines");
                    ui.radio_value(&mut configuration.form_length, FormLength::Lines72, "72 lines");
                });
                ui.end_row();
                ui.label("Zero");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut configuration.has_slashed_zero, true, "Slashed");
                    ui.radio_value(&mut configuration.has_slashed_zero, false, "Plain");
                });
                ui.end_row();
                ui.label("Initial pitch");
                ui.horizontal(|ui| {
                    let is_proportional = &mut configuration.is_initially_proportional;
                    ui.radio_value(is_proportional, false, "Pica");
                    ui.radio_value(is_proportional, true, "Proportional");
                });
                ui.end_row();
                ui.label("Data bits");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut configuration.has_7_bit_codes, false, "8");
                    ui.radio_value(&mut configuration.has_7_bit_codes, true, "7");
                });
                ui.end_row();
                let label = ui.label("Selected by number");
                let numbers =
                    [(None, "No"), (Some(0), "0"), (Some(1), "1"), (Some(2), "2"), (Some(3), "3")];
                show_choice(ui, (id, "number"), &mut configuration.device_number, &numbers)
                    .labelled_by(label.id);
                ui.end_row();
            });
            let label = "Line feed after a carriage return";
            ui.checkbox(&mut configuration.has_return_feed, label);
            ui.checkbox(&mut configuration.has_full_line_feed, "Line feed after a full line");
            let label = "Print the line before a paper feed";
            ui.checkbox(&mut configuration.are_feeds_print_commands, label);
            let label = "Programs can select and deselect the printer";
            ui.checkbox(&mut configuration.has_selection_codes, label);
            ui.checkbox(&mut configuration.is_initially_selected, "Selected at power-on");
        });
    });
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
pub fn main_window_size(scale: f32, layout: Layout, menu_height: f32) -> Vec2 {
    let width = PICTURE_SIZE.x * scale;
    vec2(width, width * content_proportions(layout) + menu_height)
}

/// Returns the height of the picture, and of the keyboard if it is shown, for a width of 1.
fn content_proportions(layout: Layout) -> f32 {
    let stretch = if layout.is_aspect_corrected { STRETCH } else { 1.0 };
    let keycaps = if layout.has_keycaps { Keycaps::PROPORTIONS } else { 0.0 };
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
    use crate::expansion::Pc8011Choice;
    use crate::keyboard::Position;
    use crate::roms::{N80_BASIC_SIZE, N_BASIC_SIZE};
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use hacchi::pc8001::{
        Mk2SrConfiguration, CHARACTER_ROM_SIZE, N80SR_ROM_SIZE, PC8011_PROM_AREA_SIZE,
    };
    use hacchi::pcg::Voices;
    use std::io::{Seek, Write};
    use tempfile::NamedTempFile;
    use winit::keyboard::KeyCode;

    /// Returns a temporary ROM image of the given size, whose contents are blank.
    fn rom_image(size: usize) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(&vec![0; size]).unwrap();
        file
    }

    /// Returns a test harness that runs the application with the given files open. It only has one window, so the
    /// secondary windows are shown inside the main one.
    fn harness(files: Vec<PathBuf>) -> Harness<'static, App> {
        let show = |ui: &mut Ui, app: &mut App| {
            app.update();
            app.show(ui);
            for window in app.open_windows.clone() {
                let (size, min_size) = app.window_size(window);
                // They leave the menu uncovered.
                egui::Window::new(window.title())
                    .default_pos(egui::pos2(0.0, 2.0 * MENU_HEIGHT))
                    .default_size(size)
                    .min_size(min_size)
                    .show(ui.ctx(), |ui| app.show_window(ui, window));
            }
            app.show_errors(ui.ctx());
        };
        let app = App::new(&Context::default(), None, Settings::default(), None, files);
        // The harness has a context of its own, which needs the same fonts, and adds a margin of 8 points.
        let builder = Harness::builder().with_context_setup(crate::keycaps::load_badge_fonts);
        let size = main_window_size(2.0, app.layout, MENU_HEIGHT);
        builder.with_size(size + Vec2::splat(16.0)).build_ui_state(show, app)
    }

    /// Returns a window that opens ROM images of the given sizes.
    fn window(rom_sizes: &[usize]) -> Harness<'static, App> {
        let roms: Vec<_> = rom_sizes.iter().map(|size| rom_image(*size)).collect();
        harness(roms.iter().map(|rom| rom.path().into()).collect())
    }

    /// Opens a ROM image of the given size in an existing window.
    fn open_rom(window: &mut Harness<App>, size: usize) {
        window.state_mut().open_files([rom_image(size).path().into()]);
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
        let mut window = window(&[]);
        let app = window.state_mut();
        let printer = SecondaryWindow::Printer(PrinterPort::Machine);
        assert_eq!((vec2(440.0, 600.0), vec2(300.0, 300.0)), app.window_size(printer));
        app.window_sizes.insert(printer, vec2(200.0, 400.0));
        assert_eq!((vec2(300.0, 400.0), vec2(300.0, 300.0)), app.window_size(printer));
        assert_eq!(app.settings().window_sizes, app.window_sizes);
    }

    /// The picture is displayed at twice its size unless the menu is too high.
    #[test]
    fn default_size() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.run_steps(5);
        assert!(window.state().menu_height <= MENU_HEIGHT);
        assert_eq!(2.0, window.state().picture_scale);
    }

    /// Dots are blended at a fractional scale, even if the window takes its size while the machine is paused.
    #[test]
    fn paused_picture() {
        let context = Context::default();
        let roms = [rom_image(N_BASIC_SIZE), rom_image(CHARACTER_ROM_SIZE)];
        let files = roms.iter().map(|rom| rom.path().into()).collect();
        let settings = Settings { is_aspect_corrected: false, ..Settings::default() };
        let mut app = App::new(&context, None, settings, None, files);
        app.emulator.is_paused = true;
        for (scale, filter) in [(2.0, TextureOptions::NEAREST), (1.5, TextureOptions::LINEAR)] {
            let show = |app: &mut App| {
                let size = main_window_size(scale, app.layout, app.menu_height);
                let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, size));
                let input = egui::RawInput { screen_rect, ..Default::default() };
                context.run_ui(input, |ui| app.show(ui)).textures_delta
            };
            // The height of the menu is only known from the second time on.
            let mut textures = show(&mut app);
            textures.append(show(&mut app));
            assert_eq!(scale, app.picture_scale);
            let picture = textures.set[&app.texture.id()].last().unwrap();
            assert_eq!(filter, picture.options);
            // egui panics if they are dropped, since nothing has drawn them.
            textures.clear();
        }
    }

    /// The machine starts once both images are open. Opening an invalid one does not restart it.
    #[test]
    fn open_roms() {
        let mut window = window(&[N_BASIC_SIZE]);
        assert!(window.state().emulator.machine.is_none());
        window.get_by_label("The ROM images of the PC-8001 are missing");
        // The keyboard is only drawn with a machine.
        click(&mut window, "Keyboard");
        click(&mut window, "Show the keyboard");
        assert!(!window.state().layout.has_keycaps);
        window.key_press(Key::Escape);

        open_rom(&mut window, CHARACTER_ROM_SIZE);
        assert!(window.state().emulator.machine.is_some());
        assert!(window.query_by_label("The ROM images of the PC-8001 are missing").is_none());

        window.state_mut().emulator.is_paused = true;
        open_rom(&mut window, 100);
        assert!(window.state().emulator.is_paused);
        window.get_by_label_contains("has 100 bytes, expected");
        click(&mut window, "Close");
        assert!(window.query_by_label_contains("has 100 bytes, expected").is_none());
    }

    /// Errors are shown in every window, and can be closed even once it is as small as possible, where a long text
    /// scrolls above the button. An error that has occurred several times is only shown once.
    #[test]
    fn errors() {
        for kind in [SecondaryWindow::CassetteRecorder, SecondaryWindow::DiskUnit] {
            let mut app = App::new(&Context::default(), None, Settings::default(), None, vec![]);
            let errors: Vec<_> = (1..=10).map(|disk| format!("Disk {disk} is missing.")).collect();
            app.emulator.errors = [errors.clone(), errors].concat();
            let (_, size) = app.window_size(kind);
            let show = move |ui: &mut Ui, app: &mut App| {
                app.show_window(ui, kind);
                app.show_errors(ui.ctx());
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

    /// The text of an error can be selected and copied while two windows show it. If the user was choosing a key to
    /// bind, CTRL+C is not taken for it.
    #[test]
    fn copied_errors() {
        use egui::{Event, Modifiers, OutputCommand, PointerButton, RawInput, Shape};

        let context = Context::default();
        context.set_embed_viewports(false);
        crate::keycaps::load_badge_fonts(&context);
        let mut app = App::new(&context, None, Settings::default(), None, vec![]);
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
                    app.show_errors(ui.ctx());
                });
                input.viewport_id = layout.id();
                input.viewports = [(layout.id(), Default::default())].into_iter().collect();
                input.time = Some(time);
                input.events.push(event.clone());
                output = context.run_ui(input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.show_window(ui, layout));
                    app.show_errors(ui.ctx());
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
        assert!(app.keyboard.is_capturing);

        let error = "Disk 1 is missing.";
        app.emulator.errors.push(error.to_string());
        let output = draw(&mut app, &[Event::Copy, Event::Copy, Event::Copy]);
        assert!(!app.keyboard.is_capturing);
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

    /// The model and the country of the printer are chosen in the settings, and a printer of another configuration
    /// takes the place of the one that was connected.
    #[test]
    fn printer_configurations() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        let configuration = |window: &mut Harness<App>| {
            window
                .state_mut()
                .emulator
                .machine
                .as_mut()
                .unwrap()
                .printer_configuration(PrinterPort::Machine)
        };
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.has_printer = true;
        window.run_steps(5);
        click(&mut window, "OK");
        assert_eq!(Some(printer::Configuration::default()), configuration(&mut window));

        // Another model comes with its own country. The printer of the disk unit has choices of its own.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        choose(&mut window, "PC-8023", "PC-8023A-C");
        assert_eq!(1, window.query_all_by_value("US").count());
        assert_eq!(1, window.query_all_by_value("PC-8023").count());
        choose(&mut window, "US", "SW");
        click(&mut window, "OK");
        let expected =
            printer::Configuration { country: Country::Sweden, ..printer::Model::Pc8023A_C.into() };
        assert_eq!(Some(expected), configuration(&mut window));
        let peripherals = window.state().emulator.settings_draft().peripherals;
        assert_eq!(expected, peripherals.printer);
        assert_eq!(printer::Configuration::default(), peripherals.disk_unit_printer);
    }

    /// The options of a printer unfold below its model, and another model keeps them. Even in the smallest window, they
    /// scroll above the buttons.
    #[test]
    fn printer_options() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().window_sizes.insert(SecondaryWindow::Settings, Vec2::ZERO);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.has_printer = true;
        window.run_steps(5);
        assert!(window.query_by_label("Page length").is_none());

        // The first button is that of the printer of the machine, and the other one that of the disk unit.
        window.query_all_by_label("Options").next().unwrap().scroll_to_me();
        window.run_steps(20);
        window.query_all_by_label("Options").next().unwrap().click();
        window.run_steps(20);
        for label in [
            "72 lines",
            "Plain",
            "Proportional",
            "7",
            "Line feed after a carriage return",
            "Line feed after a full line",
            "Print the line before a paper feed",
            "Programs can select and deselect the printer",
            "Selected at power-on",
        ] {
            window.get_by_label(label).scroll_to_me();
            window.run_steps(20);
            let bottom = window.get_by_label(label).rect().bottom();
            assert!(bottom <= window.get_by_label("OK").rect().top());
            click(&mut window, label);
        }
        window.get_by_label("Selected by number").scroll_to_me();
        window.run_steps(20);
        window.get_by_value("No").click();
        window.run_steps(5);
        click(&mut window, "2");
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
        let draft = window.state().settings_draft.as_ref().unwrap();
        assert_eq!(expected, draft.peripherals.printer);

        choose(&mut window, "PC-8023", "PC-8023A-C");
        click(&mut window, "OK");
        let peripherals = window.state().emulator.settings_draft().peripherals;
        let expected = printer::Configuration {
            model: printer::Model::Pc8023A_C,
            country: Country::UnitedStates,
            ..expected
        };
        assert_eq!(expected, peripherals.printer);
        assert_eq!(printer::Configuration::default(), peripherals.disk_unit_printer);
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
        let (mut rom, font) = (rom_image(N_BASIC_SIZE), rom_image(CHARACTER_ROM_SIZE));
        rom.rewind().unwrap();
        rom.write_all(&program).unwrap();
        let mut window = window(&[]);
        window.state_mut().emulator.open_files([rom.path().into(), font.path().into()]);
        window.state_mut().emulator.is_turbo = true;

        let set = |window: &mut Harness<App>, change: fn(&mut SettingsDraft)| {
            let emulator = &mut window.state_mut().emulator;
            let mut draft = emulator.settings_draft();
            change(&mut draft);
            assert!(emulator.apply_settings(&draft));
        };
        // Has the program print a line, then returns the number of sheets.
        let print = |window: &mut Harness<App>| {
            let printer = PrinterPort::Machine as usize;
            window.state_mut().printouts[printer].last_print = None;
            window.state_mut().emulator.machine.as_mut().unwrap().reset();
            for _ in 0..1000 {
                window.step();
                if window.state().printouts[printer].last_print.is_some() {
                    break;
                }
            }
            let pdf = window.state().printouts[printer].paper.pdf(FormLength::Lines66);
            String::from_utf8_lossy(&pdf).matches("/Type /Page /Parent").count()
        };
        set(&mut window, |draft| draft.peripherals.has_printer = true);
        assert_eq!(1, print(&mut window));
        assert_eq!(1, print(&mut window));
        set(&mut window, |draft| draft.ram = Ram::Kb32);
        assert_eq!(1, print(&mut window));

        for sheets in 2..5 {
            set(&mut window, |draft| draft.peripherals.printer.has_slashed_zero ^= true);
            assert_eq!(sheets, print(&mut window));
        }
        set(&mut window, |draft| draft.peripherals.has_printer = false);
        set(&mut window, |draft| draft.peripherals.has_printer = true);
        assert_eq!(5, print(&mut window));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("printer.state");
        let emulator = &mut window.state_mut().emulator;
        std::fs::write(&path, emulator.machine.as_mut().unwrap().pc8001.save_state()).unwrap();
        emulator.load_state(&path);
        assert_eq!(6, print(&mut window));
    }

    /// The window of the plotter opens when it begins to draw.
    #[test]
    fn plotter() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        window.get_by_label("Printer port").scroll_to_me();
        window.run_steps(30);
        click(&mut window, "Printer port");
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
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        for is_connected in [false, true] {
            click(&mut window, "Peripherals");
            click(&mut window, "PCG-8100 switch");
            assert_eq!(is_connected, window.state().emulator.is_pcg_switch_on);
            if is_connected {
                break;
            }
            window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
            window.run_steps(5);
            window.get_by_label("PCG-8100").scroll_to_me();
            window.run_steps(30);
            click(&mut window, "PCG-8100");
            click(&mut window, "1 voice");
            click(&mut window, "OK");
            assert_eq!(Some(Voices::One), window.state().emulator.settings_draft().pcg);
        }
    }

    /// The Settings window only changes the machine once its settings are accepted, and stays open if a ROM image
    /// cannot be used.
    #[test]
    fn settings() {
        let mut window = window(&[]);
        let (program, font) = (rom_image(N_BASIC_SIZE), rom_image(CHARACTER_ROM_SIZE));
        let path = |file: &NamedTempFile| file.path().display().to_string();
        let choose = |app: &mut App, kind, file| {
            app.settings_draft.as_mut().unwrap().rom_paths[kind as usize] = path(file);
        };

        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        choose(window.state_mut(), Kind::NBasic, &program);
        choose(window.state_mut(), Kind::Characters, &font);
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.has_printer = true;
        window.run_steps(5);
        click(&mut window, "Cancel");
        assert!(window.state().emulator.machine.is_none());
        assert!(!window.state_mut().emulator.has_printer(PrinterPort::Machine));

        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        choose(window.state_mut(), Kind::NBasic, &font);
        choose(window.state_mut(), Kind::Characters, &font);
        window.state_mut().settings_draft.as_mut().unwrap().peripherals.has_printer = true;
        window.run_steps(5);
        click(&mut window, "OK");
        // The font is not a program, which is reported. The font itself is accepted, as is the printer.
        assert_eq!(1, window.state().emulator.errors.len());
        assert!(window.state().settings_draft.is_some());
        assert!(window.state().emulator.machine.is_none());
        assert!(window.state_mut().emulator.has_printer(PrinterPort::Machine));
        window.state_mut().emulator.errors.clear();

        choose(window.state_mut(), Kind::NBasic, &program);
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state().settings_draft.is_none());
        assert!(window.state().emulator.errors.is_empty());
        assert!(window.state().emulator.machine.is_some());

        // The machine is taken out of a pause when settings are accepted.
        window.state_mut().emulator.is_paused = true;
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.state_mut().settings_draft.as_mut().unwrap().ram = Ram::Kb32;
        window.run_steps(5);
        click(&mut window, "OK");
        assert_eq!(Ram::Kb32, window.state().emulator.settings_draft().ram);
        assert!(!window.state().emulator.is_paused);
    }

    /// Files that are opened while the settings are shown change them there as well. Other files leave the changes that
    /// were not accepted yet.
    #[test]
    fn files_with_settings() {
        use hacchi::tape::Tape;

        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().emulator.peripherals.has_cassette = true;
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.state_mut().settings_draft.as_mut().unwrap().ram = Ram::Kb32;
        let directory = tempfile::tempdir().unwrap();
        let tape = directory.path().join("tape.csw");
        std::fs::write(&tape, Tape::from_intervals(vec![1000; 8]).to_csw()).unwrap();
        window.state_mut().open_files([tape]);
        assert_eq!(Ram::Kb32, window.state().settings_draft.as_ref().unwrap().ram);

        let rom = rom_image(N_BASIC_SIZE);
        window.state_mut().open_files([rom.path().into()]);
        let draft = window.state().settings_draft.as_ref().unwrap();
        assert_eq!(rom.path().display().to_string(), draft.rom_paths[Kind::NBasic as usize]);
    }

    /// The settings only show what the chosen model can have. A serial rate that the other one lacks goes back to that
    /// of a new machine.
    #[test]
    fn models() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        let labels = ["N-BASIC ROM", "PC-8011 PROMs", "32 KB", "PC-8033", "PCG-8100"];
        assert!(labels.iter().all(|label| window.query_by_label(label).is_some()));
        assert!(window.query_by_label("PCG-8200").is_none());
        assert!(!window.state().keyboard.has_tab);

        click(&mut window, "PC-8001mkII");
        assert!(labels.iter().all(|label| window.query_by_label(label).is_none()));
        window.get_by_label("N80-BASIC ROM");
        window.get_by_label("Memory wait");
        window.get_by_label("PC-8801-02 RAM cards");
        // A PCG-8200 needs one of the two slots, which RAM cards can both take.
        let draft = |window: &Harness<App>| window.state().settings_draft.clone().unwrap();
        for (ram_cards, has_pcg) in [(2, false), (1, true)] {
            let mk2 = &mut window.state_mut().settings_draft.as_mut().unwrap().pc8001mk2;
            mk2.ram_cards.pc8801_02 = ram_cards;
            window.run_steps(5);
            click(&mut window, "PCG-8200");
            assert_eq!(has_pcg, draft(&window).pc8001mk2.has_pcg);
        }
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
        window.get_by_label("The ROM images of the PC-8001mkII are missing");

        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        window.run_steps(5);
        click(&mut window, "PC-8001mkIISR");
        let absent = [&labels[..], &["PC-8801-02 RAM cards", "PCG-8200"]].concat();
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
            ram_card: Some(RamCard::Pc8801_02 { number: 0 }),
        };
        assert_eq!(expected, draft(&window).pc8001mk2sr);
        click(&mut window, "OK");
        assert!(window.state().keyboard.has_tab);
        window.get_by_label("The ROM images of the PC-8001mkIISR are missing");
    }

    /// The machine keeps running while a file dialog is open, but the windows cannot be used. The file is then given to
    /// the action of the dialog.
    #[test]
    fn file_dialog() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let action = |app: &mut App, path: PathBuf| {
            app.settings_draft.as_mut().unwrap().rom_paths[0] = path.display().to_string();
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

        window.state_mut().close_file_dialog(&Context::default(), Some("chosen.rom".into()));
        window.run_steps(5);
        let draft = window.state().settings_draft.as_ref().unwrap();
        assert_eq!("chosen.rom", draft.rom_paths[0]);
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
        let roms = [rom_image(N_BASIC_SIZE), rom_image(CHARACTER_ROM_SIZE)];
        let files = roms.iter().map(|rom| rom.path().into()).collect();
        let settings = Settings { has_keycaps: true, ..Settings::default() };
        let state = create_state();
        let mut app = App::new(&context, Some(&state), settings, None, files);
        let strike = hacchi::printer::Strike { x: 0, y: 0, pins: 0xFF };
        let output = hacchi::printer::Output { strikes: vec![(0, strike)], ..Default::default() };
        app.printouts[0].paper.extend(output);

        // Draws the main window and the paper, whose textures all have to be there.
        let draw = |app: &mut App, RenderState { device, queue, renderer, .. }: &RenderState| {
            let output = context.run_ui(Default::default(), |ui| {
                app.show(ui);
                app.show_window(ui, SecondaryWindow::Printer(PrinterPort::Machine));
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
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        window.run_steps(5);
        assert!(window.state().keyboard.is_connected);
        click(&mut window, "Machine");
        assert!(!window.state().keyboard.is_connected);
        window.key_press(Key::Escape);
        window.run_steps(5);
        assert!(window.state().keyboard.is_connected);
    }

    /// A modifier that was left down on the drawn keyboard is released once this keyboard is hidden.
    #[test]
    fn hidden_keycaps() {
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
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
        let mut n80_basic = [0; N80_BASIC_SIZE];
        n80_basic[..program.len()].copy_from_slice(program);
        n80_basic[0x184E..0x1851].copy_from_slice(b"1.6");
        let roms = [&n80_basic[..], &[0x76; N80SR_ROM_SIZE], &[0; 2 * CHARACTER_ROM_SIZE]];
        let roms = roms.map(|contents| {
            let mut file = NamedTempFile::new().unwrap();
            file.write_all(contents).unwrap();
            file
        });
        harness(roms.iter().map(|rom| rom.path().into()).collect())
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
            assert!(!window.state().keyboard.is_connected);
            click(&mut window, "Reset");
            window.run_steps(5);
            assert_eq!(expected, row(&window));
        }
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
        assert_eq!([0xBF, 0xFF], press(&mut window, Button::DPadRight, true));
        assert_eq!([0xBF, 0xBF], press(&mut window, Button::South, true));
        assert_eq!([0xFF, 0xBF], press(&mut window, Button::DPadRight, false));

        // The buttons are released once a menu opens. Those that are pressed then have no effect, even afterwards.
        click(&mut window, "Machine");
        assert_eq!([0xFF; 2], press(&mut window, Button::DPadRight, true));
        window.key_press(Key::Escape);
        window.run_steps(5);
        assert!(window.state().keyboard.is_connected);
        assert_eq!([0xFF; 2], press(&mut window, Button::DPadRight, false));

        // A button can be released while the user chooses what to bind to a key.
        assert_eq!([0xFF, 0xBF], press(&mut window, Button::South, true));
        window.state_mut().keyboard.set_capturing(true);
        assert_eq!([0xFF; 2], press(&mut window, Button::South, false));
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
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);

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

        // The settings tell where each ROM image is, and let the user choose another.
        assert!(window.query_by_label("Browse…").is_none());
        if window.query_by_label("Settings…").is_none() {
            click(&mut window, "Machine");
        }
        click(&mut window, "Settings…");
        let kinds = Kind::ALL.into_iter().filter(|kind| kind.is_for(settings::Model::Pc8001));
        assert_eq!(kinds.count(), window.query_all_by_label("Browse…").count());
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
        (draft.peripherals.has_printer, draft.peripherals.has_cassette) = (true, true);
        window.run_steps(5);
        click(&mut window, "OK");
        assert!(window.state_mut().emulator.has_printer(PrinterPort::Machine));
        assert!(window.state().emulator.peripherals.has_cassette);

        // The printer shows its paper.
        assert!(window.query_by_label("Tear off").is_none());
        click(&mut window, "Peripherals");
        click(&mut window, "Show the printer…");
        window.get_by_label("Tear off");
        // The SEL switch deselects the printer, which is selected once connected, and LF then feeds the paper.
        click(&mut window, "SEL");
        assert_eq!(
            Some(false),
            window
                .state_mut()
                .emulator
                .machine
                .as_mut()
                .unwrap()
                .is_printer_selected(PrinterPort::Machine)
        );
        click(&mut window, "LF");
        click(&mut window, "TOF");
        // What it has printed is drawn on the paper, until the paper is torn off.
        let strike = hacchi::printer::Strike { x: 0, y: 0, pins: 0xFF };
        let output = hacchi::printer::Output { strikes: vec![(0, strike)], ..Default::default() };
        window.state_mut().printouts[PrinterPort::Machine as usize].paper.extend(output);
        window.run_steps(5);
        click(&mut window, "Tear off");
        assert!(window.state().printouts[PrinterPort::Machine as usize].paper.is_empty());
        window.state_mut().close_window(SecondaryWindow::Printer(PrinterPort::Machine));
        window.run_steps(5);

        // The cassette recorder has its buttons.
        if window.query_by_label("Show the cassette recorder…").is_none() {
            click(&mut window, "Peripherals");
        }
        click(&mut window, "Show the cassette recorder…");
        window.get_by_label("Blank tape");
        click(&mut window, "Record");
        assert_eq!(Mode::Record, window.state().emulator.cassette.recorder.mode());
        click(&mut window, "Rewind");
        assert_eq!(Mode::Stop, window.state().emulator.cassette.recorder.mode());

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
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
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
        let mut windows = [window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]), mk2sr_window(&[0x76])]; // HALT
        for window in &mut windows {
            window.state_mut().open_window(&Context::default(), SecondaryWindow::KeyboardLayout);
            window.run_steps(5);
            click(window, "Space");
            press(window, Button::Start);
        }
        let [mut pc8001, mut window] = windows;
        assert!(pc8001.query_by_label_contains("button").is_none());
        assert!(pc8001.state_mut().settings().button_bindings.is_empty());

        // A button cannot press SHIFT along with the key.
        click(&mut window, "Invert SHIFT state");
        press(&mut window, Button::East);
        window.get_by_label("Press a key to bind it.");
        click(&mut window, "Invert SHIFT state");
        window.get_by_label("Press a key or a controller button to bind it.");
        press(&mut window, Button::East);
        window.get_by_label("Right face button is bound to RETURN. Rebind it to Space?");
        click(&mut window, "Yes");
        click(&mut window, "Bottom face button  \u{d7}");
        assert!(window.query_by_label_contains("Bottom face button").is_none());
        for name in ["Space", "Right face button", "Start button"] {
            window.get_by_label(&format!("{name}  \u{d7}"));
        }
        let expected =
            [(Button::South, None), (Button::East, Some(SPACE)), (Button::Start, Some(SPACE))];
        assert_eq!(expected.to_vec(), window.state_mut().settings().button_bindings);
        click(&mut window, "Reset to defaults");
        assert!(window.state_mut().settings().button_bindings.is_empty());
    }

    /// Only the PC-8001mkIISR has the option for eight directions. It is saved, and reset along with the bindings.
    #[test]
    fn eight_way_joystick() {
        let mut window = mk2sr_window(&[0x76]); // HALT
        window.state_mut().open_window(&Context::default(), SecondaryWindow::KeyboardLayout);
        window.run_steps(5);
        click(&mut window, "8-way joystick");
        let settings = window.state_mut().settings();
        assert!(settings.is_eight_way);
        let mut app = App::new(&Context::default(), None, settings, None, Vec::new());
        assert!(app.settings().is_eight_way);
        click(&mut window, "Reset to defaults");
        assert!(!window.state_mut().settings().is_eight_way);

        for model in [settings::Model::Pc8001, settings::Model::Pc8001Mk2] {
            window.state_mut().emulator.model = model;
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
        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        choose(&mut window, "PC-8013");
        window.get_by_label("PC-8012-02 RAM cards");
        window.state_mut().settings_draft.as_mut().unwrap().expansion.pc8013.pc8012_02 = 2;
        click(&mut window, "OK");
        let choice = window.state().emulator.settings_draft().expansion;
        assert_eq!((ExpansionUnit::Pc8013, 2), (choice.unit, choice.pc8013.pc8012_02));

        // The PC-8011 can only start with its PROMs once they have an image.
        choose(&mut window, "PC-8011");
        window.get_by_label("Needs the PC-8011 PROMs");
        let proms = rom_image(PC8011_PROM_AREA_SIZE);
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.rom_paths[Kind::Pc8011Proms as usize] = proms.path().display().to_string();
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

    /// The window of the disk unit shows the disk of each drive, and opens when a disk image is dropped.
    #[test]
    fn disk_unit() {
        use hacchi::disk::{d88, Density, Disk, TrackByte};

        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        let firmware = rom_image(hacchi::disk_unit::ROM_SIZE);
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.rom_paths[Kind::DiskUnit as usize] = firmware.path().display().to_string();
        draft.expansion.unit = ExpansionUnit::Pc8033;
        draft.peripherals.has_disk_unit = true;
        window.run_steps(5);
        click(&mut window, "OK");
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
        window.state_mut().open_files([path]);
        window.run_steps(5);
        assert!(window.state().open_windows.contains(&SecondaryWindow::DiskUnit));
        window.get_by_label("system.d88");
        window.get_by_label("No disk");

        // Its name tells whether it has changes that are not saved.
        let drive = window.state_mut().emulator.disk_unit().unwrap().drive(0).unwrap();
        drive.write(0, Density::Mfm, TrackByte::default());
        window.run_steps(1);
        window.get_by_label("system.d88 *");

        // Each drive has its buttons.
        window.query_all_by_label("Eject").next().unwrap().click();
        window.run_steps(5);
        let unit = window.state_mut().emulator.disk_unit().unwrap();
        assert!(unit.drive(0).unwrap().disk().is_none());
        assert_eq!(2, window.query_all_by_label("No disk").count());

        // A PC-8032-2W adds two drives, which the window shows, and a printer can be connected to the unit.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let draft = window.state_mut().settings_draft.as_mut().unwrap();
        draft.peripherals.has_disk_unit_expansion = true;
        draft.peripherals.has_disk_unit_printer = true;
        window.run_steps(5);
        click(&mut window, "OK");
        window.run_steps(5);
        assert_eq!(4, window.query_all_by_label("No disk").count());
        // The lamp of each drive is in the menu bar and beside its disk.
        assert_eq!(2, window.query_all_by_label("Lamp of drive 4").count());
        assert!(window.state_mut().emulator.has_printer(PrinterPort::DiskUnit));
    }

    /// A disk or a tape whose changes cannot be saved stays until the user accepts to discard them. The program does
    /// not end before either.
    #[test]
    fn unsaved_changes() {
        use hacchi::disk::{d88, Density, Disk, TrackByte};
        use hacchi::tape::Tape;

        let mut window = window(&[N_BASIC_SIZE, CHARACTER_ROM_SIZE]);
        let firmware = rom_image(hacchi::disk_unit::ROM_SIZE);
        let emulator = &mut window.state_mut().emulator;
        let mut draft = emulator.settings_draft();
        draft.rom_paths[Kind::DiskUnit as usize] = firmware.path().display().to_string();
        draft.expansion.unit = ExpansionUnit::Pc8033;
        draft.peripherals.has_disk_unit = true;
        assert!(emulator.apply_settings(&draft));
        emulator.is_paused = true;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("system.d88");
        std::fs::write(&path, d88::write(&Disk::unformatted(84))).unwrap();
        window.state_mut().open_files([path.clone()]);
        let has_disk = |window: &mut Harness<App>| {
            let unit = window.state_mut().emulator.disk_unit();
            unit.is_some_and(|unit| unit.drive(0).unwrap().disk().is_some())
        };
        assert!(has_disk(&mut window));

        // A file cannot take the place of a directory.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let drive = window.state_mut().emulator.disk_unit().unwrap().drive(0).unwrap();
        drive.write(0, Density::Mfm, TrackByte::default());
        window.run_steps(5);
        window.get_by_label_contains("cannot be written");
        click(&mut window, "Close");
        window.query_all_by_label("Eject").next().unwrap().click();
        window.run_steps(5);
        window.get_by_label_contains("Disk 1 has unsaved changes.");
        // The machine waits for the answer.
        let cycles = |window: &mut Harness<App>| {
            window.state().emulator.machine.as_ref().unwrap().pc8001.elapsed_cycles()
        };
        let start = cycles(&mut window);
        window.state_mut().emulator.is_paused = false;
        window.run_steps(5);
        assert_eq!(start, cycles(&mut window));
        window.state_mut().emulator.is_paused = true;
        click(&mut window, "Cancel");
        assert!(window.query_by_label_contains("unsaved").is_none() && has_disk(&mut window));

        // The settings can remove the disk unit, and even the machine if one of its ROM images is missing.
        window.state_mut().open_window(&Context::default(), SecondaryWindow::Settings);
        let draft = window.state().settings_draft.clone().unwrap();
        let mut without_unit = draft.clone();
        without_unit.peripherals.has_disk_unit = false;
        let mut without_basic = draft.clone();
        without_basic.model = settings::Model::Pc8001Mk2;
        without_basic.rom_paths[Kind::N80Basic as usize] = path.display().to_string();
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
        draft.rom_paths[Kind::NBasic as usize].clear();
        click(&mut window, "OK");
        assert!(has_disk(&mut window));
        click(&mut window, "Discard");
        assert!(window.state().emulator.machine.is_none());
        assert!(
            window.state().settings_draft.is_none() && window.state().emulator.errors.is_empty()
        );

        // A blank tape has no image that a recording could be saved to.
        let recorder = &mut window.state_mut().emulator.cassette.recorder;
        recorder.set_mode(Mode::Record);
        recorder.advance(u64::from(Tape::RATE), true, true);
        for answer in ["Cancel", "Discard"] {
            assert!(!window.state_mut().quit());
            window.run_steps(5);
            window.get_by_label("The tape has unsaved changes.");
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
        let mut rom = vec![0; N_BASIC_SIZE];
        rom[..program.len()].copy_from_slice(&program);
        let mut n_basic = NamedTempFile::new().unwrap();
        n_basic.write_all(&rom).unwrap();
        let font = rom_image(CHARACTER_ROM_SIZE);
        let paths = vec![n_basic.path().into(), font.path().into()];
        let mut window = harness(paths);

        click(&mut window, "Peripherals");
        click(&mut window, "Show the serial ports…");
        window.get_by_label("Serial port");
        assert!(window.query_by_label("PC-8011 channel 1").is_none());

        // The field of the address is wide enough for one, and can be typed in.
        window.state_mut().emulator.serial_connections[0].settings.mode = serial::Mode::Listen;
        window.run_steps(2);
        let address = window.get_by_role(egui::accesskit::Role::TextInput);
        assert!(address.rect().width() >= 200.0);
        address.click();
        window.run_steps(2);
        window.get_by_role(egui::accesskit::Role::TextInput).type_text("0");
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

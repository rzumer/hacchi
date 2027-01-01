//! A graphical interface for the emulator.

// Windows opens a console along with the program otherwise.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod app_thread;
mod audio;
mod autosave;
mod cassette;
mod controllers;
mod crt;
mod disks;
mod drive_sounds;
mod emulator;
mod expansion;
mod files;
mod gpu;
mod graphics;
mod hdr;
mod keyboard;
mod keycaps;
#[cfg(feature = "laserdisc")]
mod laserdisc;
mod library;
mod library_window;
mod machine;
mod midi;
mod pcg;
mod plotter;
mod printer;
mod roms;
mod serial;
mod settings;
mod window_manager;

use library::Library;
use settings::Settings;
use std::env;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use window_manager::WindowManager;
use winit::application::ApplicationHandler;
use winit::error::EventLoopError;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

/// The name of the program, which is also the title of its main window and the name of the folder for its settings and
/// its library.
const NAME: &str = env!("PROGRAM_NAME");

/// The program, which opens its main window once the event loop starts.
struct Program {
    /// The file that holds the settings, if the host has a directory for it.
    settings_path: Option<PathBuf>,
    /// The files that are open at launch.
    files: Vec<PathBuf>,
    proxy: EventLoopProxy<window_manager::Event>,
    window_manager: Option<WindowManager>,
    /// The message for the user, if the program ends because it cannot draw its windows.
    error: Option<String>,
    last_save: Instant,
}

impl Program {
    /// Processes an event, then asks for the next frame, and saves the settings regularly, in case the program does not
    /// exit normally.
    fn update(
        &mut self,
        event_loop: &ActiveEventLoop,
        process_event: impl FnOnce(&mut WindowManager),
    ) {
        const SAVE_INTERVAL: Duration = Duration::from_secs(30);

        let Some(manager) = &mut self.window_manager else { return };
        let update = AssertUnwindSafe(|| {
            process_event(manager);
            manager.update()
        });
        // Many functions of egui and wgpu panic once the graphics device is lost. It does not matter what state this
        // leaves the graphics in, as all of them are replaced. The next event draws the windows again, so that another
        // loss is caught as well.
        let next_update = panic::catch_unwind(update)
            .or_else(|_| manager.replace_device(event_loop).map(|()| Some(Instant::now())));
        match next_update {
            Ok(Some(time)) => event_loop.set_control_flow(ControlFlow::WaitUntil(time)),
            Ok(None) => event_loop.set_control_flow(ControlFlow::Wait),
            Err(error) => {
                self.error = Some(format!(
                    "{NAME} has to close because the graphics card has stopped responding: {error}."
                ));
                event_loop.exit();
            }
        }
        if self.last_save.elapsed() >= SAVE_INTERVAL {
            self.save_settings();
        }
    }

    fn save_settings(&mut self) {
        self.last_save = Instant::now();
        if let (Some(manager), Some(path)) = (&mut self.window_manager, &self.settings_path) {
            // Nothing depends on it until the next launch, which then has the previous settings.
            let _ = manager.settings().save(path);
        }
    }
}

impl ApplicationHandler<window_manager::Event> for Program {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window_manager.is_some() {
            return;
        }
        let settings = self.settings_path.as_deref().map(Settings::load).unwrap_or_default();
        let files = std::mem::take(&mut self.files);
        // Without a directory for the settings, the library is in the current one.
        let folder = self.settings_path.as_deref().and_then(Path::parent).unwrap_or(Path::new(""));
        let library = Library::new(folder.into());
        match WindowManager::new(event_loop, self.proxy.clone(), settings, library, files) {
            Ok(manager) => self.window_manager = Some(manager),
            Err(error) => {
                // Without this, a renderer that does not work could never be changed.
                if let Some(path) = &self.settings_path {
                    let _ = Settings { renderer: None, ..Settings::load(path) }.save(path);
                }
                self.error = Some(format!(
                    "The window could not be created: {error}.\nThe driver of the graphics card may be missing."
                ));
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // `about_to_wait` is not called while the user moves or resizes a window on Windows.
        self.update(event_loop, |manager| manager.process_event(event_loop, id, event));
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: window_manager::Event) {
        self.update(event_loop, |manager| manager.process_user_event(event));
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.update(event_loop, |_| ());
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.save_settings();
        // The windows have to be closed before the event loop ends, as their clipboards use its connection to the
        // display on Wayland.
        if let Some(manager) = self.window_manager.take() {
            manager.app.call(|app| {
                // The machine must not write to its disks anymore once they are saved.
                app.emulator.is_paused = true;
                app.emulator.save_changes(true);
                // The notes of the MIDI devices would last after the end of the program.
                app.emulator.midi = Default::default();
            });
        }
    }
}

/// Returns the file that holds the settings, in the directory that the host has for those of the user.
fn settings_path() -> Option<PathBuf> {
    let home = env::home_dir();
    let directory = if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home.map(|home| home.join("Library/Application Support"))
    } else {
        let directory = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        directory.filter(|path| path.is_absolute()).or(home.map(|home| home.join(".config")))
    };
    let directory = directory?.join(NAME);
    std::fs::create_dir_all(&directory).ok()?;
    Some(directory.join("settings.ron"))
}

/// Runs the emulator. ROM images, tapes, disks, and a state or a snapshot can be given as arguments, which opens them
/// like files that are dropped on the window.
fn main() -> Result<(), EventLoopError> {
    let settings_path = settings_path();
    let files = env::args_os().skip(1).map(PathBuf::from).collect();
    let event_loop = EventLoop::with_user_event().build()?;
    let mut program = Program {
        settings_path,
        files,
        proxy: event_loop.create_proxy(),
        window_manager: None,
        error: None,
        last_save: Instant::now(),
    };
    event_loop.run_app(&mut program)?;

    if let Some(error) = program.error {
        // On Linux, the dialog needs zenity, which may not be installed.
        eprintln!("{error}");
        let dialog = rfd::MessageDialog::new().set_title(NAME).set_description(error);
        dialog.set_level(rfd::MessageLevel::Error).show();
        std::process::exit(1);
    }
    Ok(())
}

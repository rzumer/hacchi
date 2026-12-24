//! A graphical interface for the emulator.

// Windows opens a console along with the program otherwise.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod app_thread;
mod audio;
mod autosave;
mod cassette;
mod crt;
mod disks;
mod drive_sounds;
mod emulator;
mod error;
mod expansion;
mod files;
mod fonts;
mod graphics;
mod keyboard;
mod keycaps;
mod machine;
mod multimeter;
mod pcg;
mod plotter;
mod printer;
mod roms;
mod serial;
mod settings;
mod texts;
mod window_manager;

use settings::Settings;
use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use texts::Texts;
use window_manager::WindowManager;
use winit::application::ApplicationHandler;
use winit::error::EventLoopError;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

/// The name of the program, which is also the title of its main window and the name of its settings folder.
const NAME: &str = "Hacchi";

/// The program, which opens its main window once the event loop starts.
struct Program {
    /// The file that holds the settings, if the host has a directory for it.
    settings_path: Option<PathBuf>,
    /// The files that are open at launch.
    files: Vec<PathBuf>,
    proxy: EventLoopProxy<window_manager::Event>,
    window_manager: Option<WindowManager>,
    /// Why the main window could not be opened, if it could not.
    error: Option<String>,
    last_save: Instant,
}

impl Program {
    /// Asks for the next frame, and saves the settings regularly, in case the program does not exit normally.
    fn update(&mut self, event_loop: &ActiveEventLoop) {
        const SAVE_INTERVAL: Duration = Duration::from_secs(30);

        let Some(manager) = &mut self.window_manager else { return };
        event_loop.set_control_flow(match manager.update() {
            Some(time) => ControlFlow::WaitUntil(time),
            None => ControlFlow::Wait,
        });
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
        match WindowManager::new(event_loop, self.proxy.clone(), settings, files) {
            Ok(manager) => self.window_manager = Some(manager),
            Err(error) => {
                self.error = Some(error.to_string());
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(manager) = &mut self.window_manager {
            manager.process_event(event_loop, id, event);
        }
        // `about_to_wait` is not called while the user moves or resizes a window on Windows.
        self.update(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: window_manager::Event) {
        if let Some(manager) = &mut self.window_manager {
            manager.process_user_event(event);
        }
        self.update(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.update(event_loop);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.save_settings();
        // The windows have to be closed before the event loop ends.
        if let Some(manager) = self.window_manager.take() {
            manager.app.call(|app| {
                // The machine must not write to its disks anymore once they are saved.
                app.emulator.is_paused = true;
                app.emulator.save_changes(true);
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

/// Runs the emulator. ROM images, tapes, disks and a state can be given as arguments, and replace those that were last
/// open.
fn main() -> Result<(), EventLoopError> {
    let settings_path = settings_path();
    // The paths are saved, and the program can be launched from another directory the next time.
    let files = env::args_os()
        .skip(1)
        .map(|path| std::path::absolute(&path).unwrap_or_else(|_| path.into()))
        .collect();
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
        let path = program.settings_path.as_deref();
        let mut settings = path.map(Settings::load).unwrap_or_default();
        // Without this, a renderer that does not work could never be changed.
        settings.renderer = None;
        let _ = path.map(|path| settings.save(path));
        let message = (Texts::in_language(settings.language).launch_error)(&error);
        let dialog = rfd::MessageDialog::new().set_title(NAME).set_description(message);
        dialog.set_level(rfd::MessageLevel::Error).show();
        std::process::exit(1);
    }
    Ok(())
}

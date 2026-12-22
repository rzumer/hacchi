//! A graphical interface for the emulator.

// Windows opens a console along with the program otherwise.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod autosave;
mod cassette;
mod crt;
mod disks;
mod emulator;
mod expansion;
mod files;
mod keyboard;
mod keycaps;
mod machine;
mod printer;
mod roms;
mod serial;
mod settings;

use app::App;
use eframe::{egui, EframeWinitApplication, NativeOptions, UserEvent};
use keyboard::HostKeyboard;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::WindowId;

/// Intercepts keyboard events on their way to the interface.
///
/// The interface does not distinguish the numeric keypad from the other digits, nor both SHIFT keys from each other,
/// so it cannot be relied on to emulate a keyboard.
struct Window<'a> {
    interface: EframeWinitApplication<'a>,
    keyboard: Rc<RefCell<HostKeyboard>>,
}

impl ApplicationHandler<UserEvent> for Window<'_> {
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if !self.keyboard.borrow_mut().process_event(&event) {
            self.interface.window_event(event_loop, id, event);
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.interface.new_events(event_loop, cause);
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.interface.resumed(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.interface.user_event(event_loop, event);
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.interface.device_event(event_loop, id, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.interface.about_to_wait(event_loop);
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.interface.suspended(event_loop);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.interface.exiting(event_loop);
    }
}

/// Runs the emulator. ROM images, tapes, disks and a state can be given as arguments, and replace those that were last
/// open.
fn main() -> eframe::Result {
    let options = NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Hacchi")
            .with_inner_size(app::DEFAULT_SIZE)
            // The default icon is that of the GUI library.
            .with_icon(egui::IconData::default()),
        // The window opens with the size that it had when the program last closed, which may be too small.
        window_builder: Some(Box::new(|builder| {
            let size = builder.inner_size.unwrap_or(app::DEFAULT_SIZE).max(app::MIN_SIZE);
            builder.with_inner_size(size)
        })),
        ..NativeOptions::default()
    };
    let event_loop = EventLoop::with_user_event().build()?;
    let keyboard = Rc::new(RefCell::new(HostKeyboard::default()));
    let has_started = Rc::new(Cell::new(false));
    let interface = eframe::create_native(
        "Hacchi",
        options,
        Box::new({
            let keyboard = keyboard.clone();
            let has_started = has_started.clone();
            // The paths are saved, and the program can be launched from another directory the next time.
            let files = std::env::args_os()
                .skip(1)
                .map(|path| std::path::absolute(&path).unwrap_or_else(|_| path.into()))
                .collect();
            move |context| {
                has_started.set(true);
                Ok(Box::new(App::new(context, keyboard, audio::Audio::new(), files)))
            }
        }),
        &event_loop,
    );
    event_loop.run_app(&mut Window { interface, keyboard })?;

    // The GUI library writes why it could not create the window to a log, which the program does not have.
    if !has_started.get() {
        let message =
            "The window could not be created. The driver of the graphics card may be missing.";
        let dialog = rfd::MessageDialog::new().set_title("Hacchi").set_description(message);
        dialog.set_level(rfd::MessageLevel::Error).show();
        return Err(eframe::Error::AppCreation(message.into()));
    }
    Ok(())
}

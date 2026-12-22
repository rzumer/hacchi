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
mod graphics;
mod keyboard;
mod keycaps;
mod machine;
mod printer;
mod roms;
mod serial;
mod settings;

use app::App;
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
use eframe::{egui, EframeWinitApplication, NativeOptions, UserEvent};
use keyboard::HostKeyboard;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Weak};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

/// The application, which the interface and the event loop share. It exists once the window is open.
#[derive(Default, Clone)]
struct SharedApp(Rc<RefCell<Option<App>>>);

impl eframe::App for SharedApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.borrow_mut().iter_mut().for_each(|app| app.logic(ctx, frame));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.0.borrow_mut().iter_mut().for_each(|app| app.ui(ui, frame));
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.0.borrow_mut().iter_mut().for_each(|app| app.save(storage));
    }

    fn on_exit(&mut self) {
        self.0.borrow_mut().iter_mut().for_each(App::on_exit);
    }
}

/// Handles the events of the interface, except for two things that it cannot be relied on for.
///
/// It does not distinguish the numeric keypad from the other digits, nor both SHIFT keys from each other, so the events
/// of the keyboard are intercepted. It is also rarely updated while its window is minimized, during which the event
/// loop runs the machine by itself.
struct Window<'a> {
    interface: EframeWinitApplication<'a>,
    app: SharedApp,
    keyboard: Rc<RefCell<HostKeyboard>>,
    /// The main window, once the interface has created it. It is not owned here, since the program only quits once the
    /// window is destroyed.
    main: Rc<OnceCell<Weak<winit::window::Window>>>,
}

impl Window<'_> {
    /// Makes the main window a pixel taller than the monitor when it becomes as large as it in full screen.
    ///
    /// Windows displays a window that covers a monitor exactly without composing it with the rest of the desktop, and
    /// some monitors go black for about a second when this begins.
    fn extend_full_screen(&self, id: WindowId, size: PhysicalSize<u32>) {
        let window = self.main.get().and_then(Weak::upgrade);
        let Some(window) = window.filter(|window| window.id() == id) else { return };
        let monitor = window.fullscreen().and_then(|_| window.current_monitor());
        if monitor.is_some_and(|monitor| monitor.size() == size) {
            let _ = window.request_inner_size(PhysicalSize::new(size.width, size.height + 1));
        }
    }
}

impl ApplicationHandler<UserEvent> for Window<'_> {
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let (true, WindowEvent::Resized(size)) = (cfg!(windows), &event) {
            self.extend_full_screen(id, *size);
        }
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

        let next_run = self.app.0.borrow_mut().as_mut().and_then(App::run_in_background);
        if let Some(time) = next_run {
            event_loop.set_control_flow(match event_loop.control_flow() {
                ControlFlow::Poll => ControlFlow::Poll,
                ControlFlow::Wait => ControlFlow::WaitUntil(time),
                ControlFlow::WaitUntil(update) => ControlFlow::WaitUntil(update.min(time)),
            });
        }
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
    const NAME: &str = "Hacchi";

    let renderer_path = eframe::storage_dir(NAME).map(|directory| directory.join("renderer"));
    let renderer = graphics::Choice::load(renderer_path.clone());
    let mut wgpu_options = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.native_adapter_selector = renderer.adapter_selector();
    }
    let options = NativeOptions {
        wgpu_options,
        viewport: egui::ViewportBuilder::default()
            .with_title(NAME)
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
    let app = SharedApp::default();
    let main_window = Rc::new(OnceCell::new());
    let interface = eframe::create_native(
        NAME,
        options,
        Box::new({
            let (app, keyboard) = (app.clone(), keyboard.clone());
            let main_window = main_window.clone();
            // The paths are saved, and the program can be launched from another directory the next time.
            let files = std::env::args_os()
                .skip(1)
                .map(|path| std::path::absolute(&path).unwrap_or_else(|_| path.into()))
                .collect();
            move |context| {
                if let Some(window) = context.winit_window() {
                    let _ = main_window.set(Arc::downgrade(window));
                }
                let audio = audio::Audio::new();
                app.0.replace(Some(App::new(context, renderer, keyboard, audio, files)));
                Ok(Box::new(app))
            }
        }),
        &event_loop,
    );
    event_loop.run_app(&mut Window { interface, app, keyboard, main: main_window.clone() })?;

    // The GUI library writes why it could not create the window to a log, which the program does not have.
    if main_window.get().is_none() {
        // Without this, a renderer that does not work could never be changed.
        let _ = graphics::Choice::load(renderer_path).set(None);
        let message =
            "The window could not be created. The driver of the graphics card may be missing.";
        let dialog = rfd::MessageDialog::new().set_title(NAME).set_description(message);
        dialog.set_level(rfd::MessageLevel::Error).show();
        return Err(eframe::Error::AppCreation(message.into()));
    }
    Ok(())
}

//! The windows of the program, which winit opens and egui draws through wgpu, and their events.

use crate::app::{main_window_size, App, SecondaryWindow, MENU_HEIGHT};
use crate::audio::Audio;
use crate::graphics;
use crate::settings::Settings;
use crate::NAME;
use egui::epaint::textures::TexturesDelta;
use egui::{Context, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, ViewportInfo};
use egui_wgpu::winit::Painter;
use egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetupCreateNew};
use egui_winit::accesskit_winit::{self, WindowEvent as AccessibilityEvent};
use egui_winit::WindowSettings;
use std::error::Error;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

/// What all windows draw their contents with.
struct Graphics {
    context: Context,
    painter: Painter,
    /// The changes to the textures since the last frame that was drawn.
    textures: TexturesDelta,
}

/// A window and its state in the interface.
struct AppWindow {
    /// Which secondary window this is, or `None` for the main one.
    kind: Option<SecondaryWindow>,
    id: ViewportId,
    window: Arc<Window>,
    /// Translates the events of the window for egui, and carries out what egui asks of the host.
    state: egui_winit::State,
    info: ViewportInfo,
}

impl AppWindow {
    /// Prepares a window for its contents, which stays hidden for now.
    fn new(
        event_loop: &ActiveEventLoop,
        proxy: &EventLoopProxy<accesskit_winit::Event>,
        graphics: &mut Graphics,
        kind: Option<SecondaryWindow>,
        window: Window,
    ) -> Result<Self, Box<dyn Error>> {
        let Graphics { context, painter, .. } = graphics;
        let id = kind.map_or(ViewportId::ROOT, SecondaryWindow::id);
        let window = Arc::new(window);
        pollster::block_on(painter.set_window(id, Some(window.clone())))?;
        let mut state = egui_winit::State::new(
            context.clone(),
            id,
            event_loop,
            Some(window.scale_factor() as f32),
            event_loop.system_theme(),
            painter.max_texture_side(),
        );
        state.init_accesskit(event_loop, &window, proxy.clone());
        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, context, &window, true);
        Ok(Self { kind, id, window, state, info })
    }

    fn is_visible(&self) -> bool {
        self.window.is_minimized() != Some(true) && self.info.occluded != Some(true)
    }

    /// Draws the window, and returns what its contents ask of this window and of the others.
    fn draw(
        &mut self,
        event_loop: &ActiveEventLoop,
        graphics: &mut Graphics,
        show_contents: impl FnMut(&mut Ui),
    ) -> Vec<(ViewportId, Vec<ViewportCommand>)> {
        let Graphics { context, painter, textures } = graphics;
        egui_winit::update_viewport_info(&mut self.info, context, &self.window, false);
        let mut input = self.state.take_egui_input(&self.window);
        input.viewports = [(self.id, self.info.clone())].into_iter().collect();
        self.info.events.clear();

        let output = context.run_ui(input, show_contents);
        self.state.handle_platform_output_with_event_loop(
            &self.window,
            event_loop,
            output.platform_output,
        );
        textures.append(output.textures_delta);
        painter.paint_and_update_textures(
            self.id,
            output.pixels_per_point,
            [0.0, 0.0, 0.0, 1.0],
            &context.tessellate(output.shapes, output.pixels_per_point),
            textures,
            Vec::new(),
            &self.window,
        );
        output.viewport_output.into_iter().map(|(id, output)| (id, output.commands)).collect()
    }
}

/// The windows that are open, and the application that they show.
pub struct WindowManager {
    pub app: App,
    graphics: Graphics,
    /// The main window, then the others.
    windows: Vec<AppWindow>,
    /// Sends the requests of screen readers to the event loop.
    proxy: EventLoopProxy<accesskit_winit::Event>,
    /// When the windows have to be drawn again, if they do.
    next_frame: Arc<Mutex<Option<Instant>>>,
    /// When the application has to be updated even if no frame is drawn, as when the main window is minimized.
    next_update: Option<Instant>,
    /// The position and the size that the main window was last saved with.
    placement: Option<WindowSettings>,
}

impl WindowManager {
    /// Opens the main window with the size and the position that it last had, and the files that are given.
    pub fn new(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<accesskit_winit::Event>,
        settings: Settings,
        files: Vec<PathBuf>,
    ) -> Result<Self, Box<dyn Error>> {
        let context = Context::default();
        context.set_zoom_factor(settings.zoom);
        context.set_embed_viewports(false);
        let next_frame = Arc::new(Mutex::new(None));
        context.set_request_repaint_callback({
            let next_frame = next_frame.clone();
            move |request| {
                let time = Instant::now().checked_add(request.delay);
                let mut next_frame = next_frame.lock().unwrap();
                *next_frame = [*next_frame, time].into_iter().flatten().min();
            }
        });

        // Some hosts cannot open a window that is larger than their monitors.
        let monitor_sizes = event_loop.available_monitors().map(|monitor| {
            let size = monitor.size().to_logical(f64::from(settings.zoom) * monitor.scale_factor());
            Vec2::new(size.width, size.height)
        });
        let max_size = monitor_sizes.reduce(Vec2::max).unwrap_or(Vec2::INFINITY);
        let mut placement = settings.placement;
        let (is_corrected, has_keycaps) = (settings.is_aspect_corrected, settings.has_keycaps);
        let default_size = main_window_size(2.0, is_corrected, has_keycaps, MENU_HEIGHT);
        let min_size = main_window_size(1.0, is_corrected, has_keycaps, MENU_HEIGHT);
        let mut builder = ViewportBuilder::default().with_title(NAME).with_inner_size(default_size);
        if let Some(placement) = &mut placement {
            placement.clamp_size_to_sane_values(max_size);
            // The monitor that the window was on may not be there anymore.
            placement.clamp_position_to_monitors(settings.zoom, event_loop);
            builder = placement.initialize_viewport_builder(settings.zoom, builder);
        }
        let size = builder.inner_size.unwrap_or(default_size).max(min_size).min(max_size);
        // The window is only shown once its contents are drawn.
        let builder = builder.with_inner_size(size).with_visible(false);
        let window = egui_winit::create_window(&context, event_loop, &builder)?;
        if let Some(placement) = &placement {
            placement.initialize_window(&window);
        }

        let mut setup = WgpuSetupCreateNew::from_display_handle(event_loop.owned_display_handle());
        setup.native_adapter_selector = settings.renderer.map(graphics::adapter_selector);
        let configuration = WgpuConfiguration {
            // A second frame in the queue can delay the picture by a refresh of the display.
            surface: SurfaceConfig::LOW_LATENCY,
            wgpu_setup: setup.into(),
            ..Default::default()
        };
        let painter = Painter::new(context.clone(), configuration, false, Default::default());
        let painter = pollster::block_on(painter);
        let mut graphics = Graphics { context, painter, textures: TexturesDelta::default() };
        let main = AppWindow::new(event_loop, &proxy, &mut graphics, None, window)?;

        let state = graphics.painter.render_state();
        let app = App::new(&graphics.context, state.as_ref(), settings, Audio::new(), files);
        let mut manager = Self {
            app,
            graphics,
            windows: vec![main],
            proxy,
            next_frame,
            next_update: None,
            placement,
        };
        manager.draw(event_loop);
        let main = &manager.windows[0].window;
        if let Some(placement) = &placement {
            placement.before_first_show(main);
        }
        main.set_visible(true);
        if let Some(placement) = &placement {
            placement.after_first_show(main);
        }
        Ok(manager)
    }

    /// Processes an event of a window.
    pub fn process_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.windows.iter_mut().find(|window| window.window.id() == id) else {
            return;
        };
        // egui does not distinguish the numeric keypad from the other digits, nor both SHIFT keys from each other.
        if self.app.keyboard.process_event(&event) {
            return;
        }
        // The frames that are drawn while a window of macOS is resized have to follow its animation.
        let is_resizing = matches!(event, WindowEvent::Resized(_) | WindowEvent::Moved(_));
        if cfg!(target_os = "macos") && !is_resizing {
            self.graphics.painter.on_window_resize_state_change(window.id, false);
        }

        let mut is_urgent = false;
        match &event {
            WindowEvent::RedrawRequested => {
                #[cfg(windows)]
                dispatch_timers();
                self.draw(event_loop);
                return;
            }
            WindowEvent::CloseRequested => match window.kind {
                Some(kind) => self.app.close_window(kind),
                None => event_loop.exit(),
            },
            WindowEvent::Occluded(is_occluded) => window.info.occluded = Some(*is_occluded),
            WindowEvent::Resized(_) => {
                // The size in the event can be outdated. It is 0 for a window of Windows that is minimized.
                let size = window.window.inner_size();
                let sides = (NonZeroU32::new(size.width), NonZeroU32::new(size.height));
                if let (Some(width), Some(height)) = sides {
                    let painter = &mut self.graphics.painter;
                    if cfg!(target_os = "macos") {
                        painter.on_window_resize_state_change(window.id, true);
                    }
                    painter.on_window_resized(window.id, width, height);
                    match window.kind {
                        Some(kind) => {
                            let scale = egui_winit::pixels_per_point(
                                &self.graphics.context,
                                &window.window,
                            );
                            let size = Vec2::new(size.width as f32, size.height as f32) / scale;
                            self.app.window_sizes.insert(kind, size);
                        }
                        None => extend_full_screen(&window.window, size),
                    }
                    // Windows flickers if it has to stretch the previous frame to the new size.
                    is_urgent = cfg!(windows);
                }
            }
            _ => {}
        }
        if window.state.on_window_event(&window.window, &event).repaint {
            *self.next_frame.lock().unwrap() = Some(Instant::now());
        }
        if is_urgent {
            self.draw(event_loop);
        }
    }

    /// Processes a request of a screen reader.
    pub fn process_accessibility_event(&mut self, event: accesskit_winit::Event) {
        let mut windows = self.windows.iter_mut();
        let Some(window) = windows.find(|window| window.window.id() == event.window_id) else {
            return;
        };
        match event.window_event {
            AccessibilityEvent::InitialTreeRequested => self.graphics.context.enable_accesskit(),
            AccessibilityEvent::ActionRequested(request) => {
                window.state.on_accesskit_action_request(request);
            }
            AccessibilityEvent::AccessibilityDeactivated => {
                self.graphics.context.disable_accesskit();
            }
        }
        *self.next_frame.lock().unwrap() = Some(Instant::now());
    }

    /// Asks the host for the next frame once it is due, and updates the application if no frame has done so for a while.
    /// Returns when to call this again, unless there is nothing to wait for but events.
    pub fn update(&mut self) -> Option<Instant> {
        let now = Instant::now();
        if self.next_update.is_some_and(|time| time <= now) {
            self.next_update = self.app.update(&self.graphics.context);
        }
        let mut next_frame = self.next_frame.lock().unwrap();
        if next_frame.is_some_and(|time| time <= now) {
            *next_frame = None;
            // All windows are drawn at once.
            if let Some(window) = self.windows.iter().find(|window| window.is_visible()) {
                window.window.request_redraw();
            }
        }
        [*next_frame, self.next_update].into_iter().flatten().min()
    }

    /// Updates the application, then draws all windows that can be seen.
    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        self.next_update = self.app.update(&self.graphics.context);
        for index in 0..self.windows.len() {
            if self.windows[index].is_visible() {
                self.draw_window(event_loop, index);
            }
        }

        // Closes and opens the secondary windows that the application has closed and opened.
        let app = &self.app;
        self.windows
            .retain(|window| window.kind.is_none_or(|kind| app.open_windows.contains(&kind)));
        self.graphics.painter.gc_viewports(&self.windows.iter().map(|window| window.id).collect());
        for kind in self.app.open_windows.clone() {
            if self.windows.iter().any(|window| window.kind == Some(kind)) {
                continue;
            }
            if let Err(error) = self.open_window(event_loop, kind) {
                self.app.close_window(kind);
                self.app.emulator.error = Some(format!("The window cannot be opened: {error}."));
            }
        }
    }

    /// Draws one of the windows, and carries out what its contents ask for.
    fn draw_window(&mut self, event_loop: &ActiveEventLoop, index: usize) {
        let ids: Vec<_> = self.windows[1..].iter().map(|window| window.id).collect();
        let window = &mut self.windows[index];
        let (kind, parent) = (window.kind, window.window.clone());
        let commands = window.draw(event_loop, &mut self.graphics, |ui| match kind {
            Some(kind) => {
                egui::CentralPanel::default()
                    .show(ui, |ui| self.app.show_window(ui, kind, Some(&parent)));
            }
            None => {
                // egui forgets the state of a window that is not declared each time that the main one is drawn.
                for id in &ids {
                    ui.ctx().show_viewport_deferred(*id, Default::default(), |_, _| ());
                }
                self.app.show(ui, Some(&parent));
            }
        });
        for (id, commands) in commands {
            if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
                egui_winit::process_viewport_commands(
                    &self.graphics.context,
                    &mut window.info,
                    commands,
                    &window.window,
                    &mut Vec::new(),
                );
            }
        }
        if self.windows[0].info.close_requested() {
            event_loop.exit();
        }
    }

    /// Opens a secondary window in the middle of the main one, which it stays above on Windows.
    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        kind: SecondaryWindow,
    ) -> Result<(), Box<dyn Error>> {
        let context = &self.graphics.context;
        let main = &self.windows[0].window;
        let (size, min_size) = self.app.window_size(kind);
        let builder = ViewportBuilder::default().with_title(kind.title()).with_visible(false);
        let builder = builder.with_inner_size(size).with_min_inner_size(min_size);
        let attributes = egui_winit::create_winit_window_attributes(context, builder.clone());
        #[cfg(windows)]
        let attributes = {
            use winit::platform::windows::WindowAttributesExtWindows;
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            match main.window_handle()?.as_raw() {
                RawWindowHandle::Win32(handle) => attributes.with_owner_window(handle.hwnd.get()),
                _ => attributes,
            }
        };
        let window = event_loop.create_window(attributes)?;
        egui_winit::apply_viewport_builder_to_window(context, &window, &builder);
        // Some hosts do not let programs place their windows.
        if let Ok(position) = main.outer_position() {
            let (outer, inner) = (main.outer_size(), window.outer_size());
            let corner = main.current_monitor().map(|monitor| monitor.position());
            let corner = corner.unwrap_or(PhysicalPosition::new(i32::MIN, i32::MIN));
            // The title has to stay on the monitor.
            window.set_outer_position(PhysicalPosition::new(
                (position.x + (outer.width as i32 - inner.width as i32) / 2).max(corner.x),
                (position.y + (outer.height as i32 - inner.height as i32) / 2).max(corner.y),
            ));
        }
        let window =
            AppWindow::new(event_loop, &self.proxy, &mut self.graphics, Some(kind), window)?;
        self.windows.push(window);
        self.draw_window(event_loop, self.windows.len() - 1);
        self.windows[self.windows.len() - 1].window.set_visible(true);
        Ok(())
    }

    /// Returns the settings to be saved.
    pub fn settings(&mut self) -> Settings {
        let zoom = self.graphics.context.zoom_factor();
        let main = &self.windows[0].window;
        // The host gives a position out of its monitors to a window that is minimized.
        if main.is_minimized() != Some(true) {
            let geometry = self.placement.map(|placement| placement.normal_geometry());
            self.placement = Some(WindowSettings::from_window(zoom, main, geometry));
        }
        Settings { placement: self.placement, zoom, ..self.app.settings() }
    }
}

/// Makes the main window a pixel taller than the monitor when it becomes as large as it in full screen.
///
/// Windows displays a window that covers a monitor exactly without composing it with the rest of the desktop, and some
/// monitors go black for about a second when this begins.
fn extend_full_screen(window: &Window, size: PhysicalSize<u32>) {
    let monitor = window.fullscreen().and_then(|_| window.current_monitor());
    if cfg!(windows) && monitor.is_some_and(|monitor| monitor.size() == size) {
        let _ = window.request_inner_size(PhysicalSize::new(size.width, size.height + 1));
    }
}

/// Runs the timers that are due. Windows only does so once no window has to be drawn, which is always the case while the
/// machine runs, and scrolling with a touchpad depends on one of them.
#[cfg(windows)]
fn dispatch_timers() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, MSG, PM_QS_POSTMESSAGE, PM_REMOVE, WM_TIMER,
    };
    /// The largest number of timers that run before a frame.
    const MAX_TIMERS: usize = 16;

    for _ in 0..MAX_TIMERS {
        let mut message = MSG::default();
        let flags = PM_REMOVE | PM_QS_POSTMESSAGE;
        // SAFETY: The message is valid, and this thread is that of the event loop. winit keeps the events that a timer
        // causes until the current one is processed.
        unsafe {
            if PeekMessageW(&mut message, std::ptr::null_mut(), WM_TIMER, WM_TIMER, flags) == 0 {
                break;
            }
            DispatchMessageW(&message);
        }
    }
}

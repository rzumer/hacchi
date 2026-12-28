//! The windows of the program, which winit opens and egui draws through wgpu, and their events.

use crate::app::{main_window_size, App, Layout, SecondaryWindow, MENU_HEIGHT};
use crate::app_thread::AppThread;
use crate::audio::Audio;
use crate::controllers;
use crate::graphics;
use crate::hdr::{display, HdrSurface};
use crate::library::Library;
use crate::settings::Settings;
use crate::NAME;
use egui::epaint::textures::TexturesDelta;
use egui::{
    Context, FullOutput, RawInput, Vec2, ViewportBuilder, ViewportCommand, ViewportId, ViewportInfo,
};
use egui_system_font_provider::SystemFontProvider;
use egui_wgpu::winit::Painter;
use egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetupCreateNew};
use egui_winit::accesskit_winit::{self, WindowEvent as AccessibilityEvent};
use egui_winit::WindowSettings;
use gilrs::Button;
use std::collections::BTreeSet;
use std::error::Error;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wgpu::Backend;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

/// What the event loop receives apart from the events of the host.
pub enum Event {
    /// The windows have to be drawn at the given time.
    Redraw(Instant),
    /// A button of the controllers was pressed (`true`) or released, which winit does not report.
    Button(Button, bool),
    /// A screen reader has made a request.
    Accessibility(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Event {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Accessibility(event)
    }
}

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
    /// The surface that the main window is drawn on while its display is in HDR, instead of that of
    /// [`Graphics::painter`].
    hdr_surface: Option<HdrSurface>,
    /// Translates the events of the window for egui, and carries out what egui asks of the host.
    state: egui_winit::State,
    info: ViewportInfo,
}

impl AppWindow {
    /// Prepares a window for its contents, which stays hidden for now.
    fn new(
        event_loop: &ActiveEventLoop,
        proxy: &EventLoopProxy<Event>,
        graphics: &mut Graphics,
        kind: Option<SecondaryWindow>,
        window: Window,
    ) -> Result<Self, Box<dyn Error>> {
        let Graphics { context, painter, .. } = graphics;
        let id = kind.map_or(ViewportId::ROOT, SecondaryWindow::id);
        #[cfg(windows)]
        {
            use winit::platform::windows::{IconExtWindows, WindowExtWindows};
            use winit::window::Icon;
            let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok();
            window.set_window_icon(icon((16.0 * window.scale_factor()).round() as u32));
            // The taskbar shows icons at 24x24 unless the screen is scaled. Halving this size keeps the dots sharp.
            window.set_taskbar_icon(icon(48));
        }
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
        Ok(Self { kind, id, window, hdr_surface: None, state, info })
    }

    /// Returns whether the window can be seen, or `None` on Wayland, where programs cannot know.
    fn is_visible(&self) -> Option<bool> {
        Some(!self.window.is_minimized()? && self.info.occluded != Some(true))
    }

    /// Returns the input that egui needs for the contents of the window.
    fn take_input(&mut self, context: &Context) -> RawInput {
        egui_winit::update_viewport_info(&mut self.info, context, &self.window, false);
        let mut input = self.state.take_egui_input(&self.window);
        input.viewports = [(self.id, self.info.clone())].into_iter().collect();
        self.info.events.clear();
        input
    }

    /// Draws the contents of the window, and returns what they ask of this window and of the others.
    fn draw(
        &mut self,
        event_loop: &ActiveEventLoop,
        graphics: &mut Graphics,
        output: FullOutput,
    ) -> Vec<(ViewportId, Vec<ViewportCommand>)> {
        let Graphics { context, painter, textures } = graphics;
        self.state.handle_platform_output_with_event_loop(
            &self.window,
            event_loop,
            output.platform_output,
        );
        let scale = output.pixels_per_point;
        let primitives = context.tessellate(output.shapes, scale);
        if let Some(surface) = &mut self.hdr_surface {
            if !surface.paint(&self.window, scale, primitives, textures) {
                // If the display is still in HDR, its next check creates the surface again.
                self.leave_hdr(painter);
                self.window.request_redraw();
            }
        } else {
            painter.paint_and_update_textures(
                self.id,
                scale,
                [0.0, 0.0, 0.0, 1.0],
                &primitives,
                textures,
                Vec::new(),
                &self.window,
            );
        }
        output.viewport_output.into_iter().map(|(id, output)| (id, output.commands)).collect()
    }

    /// Replaces the surface in HDR with one in SDR, since a window can only have one.
    fn leave_hdr(&mut self, painter: &mut Painter) {
        self.hdr_surface = None;
        let surface = painter.set_window(self.id, Some(self.window.clone()));
        pollster::block_on(surface).expect("the window had this surface before");
    }
}

/// The windows that are open, and the application that they show.
pub struct WindowManager {
    pub app: AppThread,
    graphics: Graphics,
    /// The main window, then the others.
    windows: Vec<AppWindow>,
    /// Wakes the event loop up.
    proxy: EventLoopProxy<Event>,
    /// When the windows have to be drawn again, if they do.
    next_frame: Option<Instant>,
    /// The position and the size that the main window was last saved with.
    placement: Option<WindowSettings>,
    /// When to check the display of the main window again, or `None` if the host is not Windows, the only one where HDR
    /// is supported.
    next_display_check: Option<Instant>,
    /// When the graphics device was lost in the last minute.
    losses: Vec<Instant>,
}

impl WindowManager {
    /// The time between two checks of the display of the main window, on which the user can turn HDR on and off or
    /// change the brightness of the windows in SDR at any time. Windows only reports this to programs that use the
    /// Windows Runtime (`DisplayInformation.AdvancedColorInfoChanged`), and a check takes less than 0.1 ms on average.
    const DISPLAY_CHECK_INTERVAL: Duration = Duration::from_millis(500);

    /// Opens the main window with the size and the position that it last had, and the files that are given.
    pub fn new(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        settings: Settings,
        library: Library,
        files: Vec<PathBuf>,
    ) -> Result<Self, Box<dyn Error>> {
        let context = Context::default();
        context.set_zoom_factor(settings.zoom);
        context.set_embed_viewports(false);
        // The default fonts have no Japanese characters, which come from the fonts of the system. A Japanese font comes
        // before Chinese ones, in which many characters have a different shape.
        let fonts = SystemFontProvider::new().with_locale(Some("ja"));
        context.add_font_provider(Arc::new(fonts));
        context.set_request_repaint_callback({
            // Not all proxies can be used by several threads at once.
            let proxy = Mutex::new(proxy.clone());
            move |request| {
                if let Some(time) = Instant::now().checked_add(request.delay) {
                    // The event loop does not draw anything anymore once it has ended.
                    let _ = proxy.lock().unwrap().send_event(Event::Redraw(time));
                }
            }
        });

        // Some hosts cannot open a window that is larger than their monitors.
        let monitor_sizes = event_loop.available_monitors().map(|monitor| {
            let size = monitor.size().to_logical(f64::from(settings.zoom) * monitor.scale_factor());
            Vec2::new(size.width, size.height)
        });
        let max_size = monitor_sizes.reduce(Vec2::max).unwrap_or(Vec2::INFINITY);
        let mut placement = settings.placement;
        let Settings { is_aspect_corrected, has_keycaps, .. } = settings;
        let layout = Layout { is_aspect_corrected, has_keycaps };
        let default_size = main_window_size(2.0, layout, MENU_HEIGHT);
        let min_size = main_window_size(1.0, layout, MENU_HEIGHT);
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

        let painter = create_painter(event_loop, &context, settings.renderer);
        let mut graphics = Graphics { context, painter, textures: TexturesDelta::default() };
        let main = AppWindow::new(event_loop, &proxy, &mut graphics, None, window)?;

        let state = graphics.painter.render_state();
        let app = AppThread::new({
            let context = graphics.context.clone();
            move || App::new(&context, state.as_ref(), settings, library, Audio::new(), files)
        });
        controllers::start(proxy.clone());
        let mut manager = Self {
            app,
            graphics,
            windows: vec![main],
            proxy,
            next_frame: None,
            placement,
            next_display_check: cfg!(windows).then(Instant::now),
            losses: vec![],
        };
        manager.check_display();
        manager.draw(event_loop, 0);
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
        let index = self.windows.iter().position(|window| window.window.id() == id);
        let Some(index) = index else { return };
        let window = &mut self.windows[index];
        // The keyboard of the machine needs the events of winit, as egui takes the digits of the numeric keypad for
        // those of the main keys, and ignores some keys, such as KANA.
        if matches!(event, WindowEvent::KeyboardInput { .. } | WindowEvent::Focused(_)) {
            let event = event.clone();
            if self.app.call(move |app| app.keyboard.process_event(&event)) {
                // The windows that show the keyboard change even while the machine is paused.
                self.next_frame = Some(Instant::now());
                return;
            }
        }
        // On macOS, the frames that are drawn during a resize have to be synchronized with the Core Animation
        // transactions that resize the window. winit does not tell when a resize ends, so any other event is taken for
        // its end. The window also moves while its top or left edge is dragged.
        let is_resizing = matches!(
            event,
            WindowEvent::Resized(_) | WindowEvent::Moved(_) | WindowEvent::RedrawRequested
        );
        if cfg!(target_os = "macos") && !is_resizing {
            self.graphics.painter.on_window_resize_state_change(window.id, false);
        }

        let mut is_urgent = false;
        match &event {
            WindowEvent::RedrawRequested => {
                #[cfg(windows)]
                dispatch_timers();
                self.draw(event_loop, index);
                return;
            }
            WindowEvent::CloseRequested => match window.kind {
                Some(kind) => self.app.call(move |app| app.close_window(kind)),
                None if self.app.call(App::quit) => event_loop.exit(),
                None => {
                    // The user has to see the question that comes first.
                    window.window.set_minimized(false);
                    window.window.focus_window();
                }
            },
            WindowEvent::Occluded(is_occluded) => window.info.occluded = Some(*is_occluded),
            WindowEvent::Resized(_) => {
                // The size in the event can be outdated. That of a minimized window is 0 on Windows.
                let size = window.window.inner_size();
                let sides = (NonZeroU32::new(size.width), NonZeroU32::new(size.height));
                if let (Some(width), Some(height)) = sides {
                    let painter = &mut self.graphics.painter;
                    if cfg!(target_os = "macos") {
                        painter.on_window_resize_state_change(window.id, true);
                    }
                    match &mut window.hdr_surface {
                        Some(surface) => surface.resize(width, height),
                        None => painter.on_window_resized(window.id, width, height),
                    }
                    match window.kind {
                        Some(kind) => {
                            let scale = egui_winit::pixels_per_point(
                                &self.graphics.context,
                                &window.window,
                            );
                            let size = Vec2::new(size.width as f32, size.height as f32) / scale;
                            self.app.call(move |app| app.window_sizes.insert(kind, size));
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
            self.next_frame = Some(Instant::now());
        }
        if is_urgent {
            self.draw(event_loop, index);
        }
    }

    /// Processes an event that does not come from a window.
    pub fn process_user_event(&mut self, event: Event) {
        let event = match event {
            Event::Redraw(time) => {
                self.next_frame = Some(self.next_frame.map_or(time, |next| next.min(time)));
                return;
            }
            Event::Button(button, is_pressed) => {
                self.app.send(move |app| app.set_button(button, is_pressed));
                // The layout window may be waiting for it while the machine is paused.
                self.next_frame = Some(Instant::now());
                return;
            }
            Event::Accessibility(event) => event,
        };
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
        self.next_frame = Some(Instant::now());
    }

    /// Asks the host for the next frame once it is due, and checks the display of the main window regularly. Returns
    /// when to call this again, unless there is nothing to wait for but events.
    pub fn update(&mut self) -> Option<Instant> {
        let now = Instant::now();
        if self.next_display_check.is_some_and(|time| time <= now) {
            self.next_display_check = Some(now + Self::DISPLAY_CHECK_INTERVAL);
            self.check_display();
        }
        if self.next_frame.is_some_and(|time| time <= now) {
            self.next_frame = None;
            // All windows are drawn along with the first one that can be seen, but separately on Wayland.
            for window in &self.windows {
                let is_visible = window.is_visible();
                if is_visible != Some(false) {
                    window.window.request_redraw();
                }
                if is_visible == Some(true) {
                    break;
                }
            }
        }
        [self.next_frame, self.next_display_check].into_iter().flatten().min()
    }

    /// Draws the windows with another graphics device after the last one was lost, which happens when the driver of the
    /// graphics card is updated, or when it resets a card that has stopped responding. The windows stay open, and the
    /// machine keeps running. This fails if no graphics card can draw the windows, or if too many devices were lost
    /// shortly before.
    pub fn replace_device(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Box<dyn Error>> {
        /// The number of devices that can be replaced in a minute, as the update of a driver can take several. If it
        /// is the windows that make the card stop responding, they do so again, and Windows crashes after five resets
        /// in a minute by default (`TdrLimitCount`).
        const MAX_LOSSES: usize = 3;

        self.losses.retain(|time| time.elapsed() < Duration::from_secs(60));
        self.losses.push(Instant::now());
        if self.losses.len() > MAX_LOSSES {
            return Err("this has happened several times in a minute".into());
        }

        let api = self.settings().renderer;
        // Direct3D 12 does not create another device for the same card before the lost one is released.
        self.app.call(|app| {
            // The program may not survive the failure of a driver.
            app.emulator.save_changes(true);
            app.release_graphics();
        });
        self.windows[0].hdr_surface = None;
        let Graphics { context, painter, textures } = &mut self.graphics;
        *painter = create_painter(event_loop, context, api);
        for window in &self.windows {
            pollster::block_on(painter.set_window(window.id, Some(window.window.clone())))?;
            // The device may have been lost while a window was being opened.
            window.window.set_visible(true);
        }

        // The application uploads all textures again.
        textures.clear();
        let context = context.clone();
        let state = painter.render_state().expect("the windows have surfaces");
        self.app.call(move |app| app.set_graphics(&context, &state));
        self.next_frame = Some(Instant::now());
        Ok(())
    }

    /// Gives the main window a surface in HDR while its display is in HDR, and one in SDR otherwise.
    fn check_display(&mut self) {
        let (main, others) = self.windows.split_first_mut().expect("the main window is open");
        let painter = &mut self.graphics.painter;
        match (display::sdr_white(&main.window), &mut main.hdr_surface) {
            (None, None) => return,
            (Some(white), Some(surface)) if surface.white == white => return,
            (Some(white), Some(surface)) => surface.white = white,
            (Some(white), None) => {
                let state = painter.render_state().expect("the window has a surface");
                if !HdrSurface::is_supported(&state, main.window.clone()) {
                    return;
                }
                // A window can only have one surface.
                painter.gc_viewports(&others.iter().map(|window| window.id).collect());
                main.hdr_surface = Some(HdrSurface::new(state, main.window.clone(), white));
            }
            (None, Some(_)) => main.leave_hdr(painter),
        }
        self.next_frame = Some(Instant::now());
    }

    /// Draws all windows that can be seen, then closes and opens the secondary windows that the application has closed
    /// and opened.
    ///
    /// On Wayland, only the window with the given index is drawn, which the compositor has asked for. It does not ask
    /// for the windows that cannot be seen, and presenting a frame in one of them can block.
    fn draw(&mut self, event_loop: &ActiveEventLoop, index: usize) {
        let is_drawn = |other: &usize| self.windows[*other].is_visible().unwrap_or(*other == index);
        let indices = (0..self.windows.len()).filter(is_drawn).collect();
        let open_windows = self.draw_windows(event_loop, indices);
        self.windows.retain(|window| window.kind.is_none_or(|kind| open_windows.contains(&kind)));
        self.graphics.painter.gc_viewports(&self.windows.iter().map(|window| window.id).collect());
        for kind in open_windows {
            if self.windows.iter().any(|window| window.kind == Some(kind)) {
                continue;
            }
            if let Err(error) = self.open_window(event_loop, kind) {
                let error = format!("The window cannot be opened: {error}.");
                self.app.call(move |app| {
                    app.close_window(kind);
                    app.run_in(None, |app| app.emulator.errors.push(error));
                });
            }
        }
    }

    /// Draws the windows with the given indices, and carries out what their contents ask for. Returns the secondary
    /// windows that the application then has open.
    fn draw_windows(
        &mut self,
        event_loop: &ActiveEventLoop,
        indices: Vec<usize>,
    ) -> BTreeSet<SecondaryWindow> {
        let context = self.graphics.context.clone();
        let ids: Vec<_> = self.windows[1..].iter().map(|window| window.id).collect();
        let take_input = |index: &usize| {
            let window = &mut self.windows[*index];
            (window.kind, window.take_input(&context))
        };
        let inputs: Vec<_> = indices.iter().map(take_input).collect();
        // A single call prepares the contents of all windows, since each call may have to wait for a frame of the
        // machine.
        let make_contents = {
            let context = context.clone();
            move |app: &mut App| {
                let mut contents = Vec::new();
                for (kind, input) in inputs {
                    let output = context.run_ui(input, |ui| {
                        if let Some(kind) = kind {
                            egui::CentralPanel::default().show(ui, |ui| app.show_window(ui, kind));
                        } else {
                            // egui forgets the state of a window that is not declared each time that the main one is
                            // drawn.
                            for id in &ids {
                                ui.ctx().show_viewport_deferred(*id, Default::default(), |_, _| ());
                            }
                            app.show(ui);
                        }
                        app.show_dialogs(ui.ctx(), kind);
                        // The contents change with each frame of the machine, and the phosphors of the monitor fade in
                        // between. Every window asks for its next frame, as the main one is not always drawn. The
                        // machine can be paused during an import.
                        if app.emulator.next_run().is_some() || app.is_importing() {
                            ui.ctx().request_repaint();
                        }
                    });
                    contents.push((output, app.take_file_request()));
                }
                (contents, app.open_windows.clone(), app.has_quit)
            }
        };
        let (mut contents, open_windows, has_quit) = self.app.call(make_contents);

        // The contents of any window can enlarge the font texture, which the shapes of all others refer to, so all
        // changes to the textures are uploaded before the first window is drawn.
        for (output, _) in &mut contents {
            self.graphics.textures.append(std::mem::take(&mut output.textures_delta));
        }
        for (index, (output, file_request)) in indices.into_iter().zip(contents) {
            let window = &mut self.windows[index];
            if let Some(request) = file_request {
                let choice = request.open(&window.window);
                let (app, context) = (self.app.clone(), context.clone());
                std::thread::spawn(move || {
                    let files = pollster::block_on(choice);
                    app.call(move |app| app.close_file_dialog(&context, files));
                });
            }
            for (id, commands) in window.draw(event_loop, &mut self.graphics, output) {
                if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
                    egui_winit::process_viewport_commands(
                        &context,
                        &mut window.info,
                        commands,
                        &window.window,
                        &mut Vec::new(),
                    );
                }
            }
        }
        if has_quit || self.windows[0].info.close_requested() && self.app.call(App::quit) {
            event_loop.exit();
        }
        open_windows
    }

    /// Opens a secondary window in the middle of the main one, which it stays above on Windows. It is a bit further
    /// down for each one that is open, so that it does not hide them.
    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        kind: SecondaryWindow,
    ) -> Result<(), Box<dyn Error>> {
        let context = &self.graphics.context;
        let main = &self.windows[0].window;
        let ((size, min_size), is_requested) = self.app.call(move |app| {
            (
                app.window_size(kind),
                app.requested_window.take_if(|window| *window == kind).is_some(),
            )
        });
        let builder = ViewportBuilder::default().with_title(kind.title()).with_visible(false);
        let builder = builder.with_active(is_requested);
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
            let title = window.outer_size().height - window.inner_size().height;
            let offset = title as i32 * (self.windows.len() as i32 - 1);
            // The title has to stay on the monitor.
            window.set_outer_position(PhysicalPosition::new(
                (position.x + (outer.width as i32 - inner.width as i32) / 2).max(corner.x) + offset,
                (position.y + (outer.height as i32 - inner.height as i32) / 2).max(corner.y)
                    + offset,
            ));
        }
        let window =
            AppWindow::new(event_loop, &self.proxy, &mut self.graphics, Some(kind), window)?;
        self.windows.push(window);
        self.draw_windows(event_loop, vec![self.windows.len() - 1]);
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
        let placement = self.placement;
        Settings { placement, zoom, ..self.app.call(|app| app.settings()) }
    }
}

/// Returns what draws the windows, through the given graphics API if there is one. It only creates its device for the
/// first window.
fn create_painter(
    event_loop: &ActiveEventLoop,
    context: &Context,
    api: Option<Backend>,
) -> Painter {
    let mut setup = WgpuSetupCreateNew::from_display_handle(event_loop.owned_display_handle());
    setup.native_adapter_selector = api.map(graphics::adapter_selector);
    let configuration = WgpuConfiguration {
        // A second frame in the queue can delay the picture by a refresh of the display.
        surface: SurfaceConfig::LOW_LATENCY,
        wgpu_setup: setup.into(),
        ..Default::default()
    };
    pollster::block_on(Painter::new(context.clone(), configuration, false, Default::default()))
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

/// Runs the timers that are due. Windows only does so once no window has to be drawn, which never happens while the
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

//! The drawing of the main window while its display is in HDR, where the picture of the monitor can be brighter than
//! the white of the other windows.
//!
//! egui draws all windows in SDR otherwise, through [`egui_wgpu::winit::Painter`], which has no HDR surfaces. Each
//! frame takes three passes here:
//! 1. The CRT draws its light in a floating-point texture (see [`PictureTarget`]).
//! 2. egui draws the interface in another texture, as it does on a surface in SDR, but leaves the picture transparent.
//! 3. `hdr.wgsl` draws the interface over the picture on the surface.

pub mod display;

use crate::gpu::{begin_pass, create_target, create_texture, Program, LIGHT_FORMAT};
use egui::epaint::textures::TexturesDelta;
use egui::epaint::{ClippedPrimitive, Primitive};
use egui_wgpu::{RenderState, ScreenDescriptor, SurfaceConfig};
use std::num::NonZeroU32;
use std::sync::Arc;
use wgpu::{
    Adapter, BindingResource, CurrentSurfaceTexture, Surface, SurfaceColorSpace,
    SurfaceColorSpaces, SurfaceConfiguration, TextureUsages, TextureView,
};
use winit::window::Window;

/// The texture that the CRT draws its light in while the display is in HDR, relative to the white of the interface.
/// It has the size of the window. The callbacks of egui find it in their resources.
///
/// The luminance of the real monitors is not reproduced, as it depends on their brightness control. A color data tube
/// of the time gives about 80 cd/m² for white (Philips, "Electron Tubes", book T8, 1986, p. 759), and the characters of
/// a PC-8001 on a green PC-8050K were set to 65 cd/m² in a study (産業医学 26, 1984, p. 297).
pub struct PictureTarget(pub TextureView);

/// Returns whether the graphics card can draw on a surface in the scRGB space. Some drivers, such as that of AMD for
/// Vulkan, do not offer it while the display is in SDR.
fn supports_scrgb(surface: &Surface, adapter: &Adapter) -> bool {
    let color_spaces = surface.get_capabilities(adapter).color_spaces(LIGHT_FORMAT);
    color_spaces.contains(SurfaceColorSpaces::EXTENDED_SRGB_LINEAR)
}

/// A surface in the scRGB space, which the main window is drawn on instead of the surface of egui.
pub struct HdrSurface {
    surface: Surface<'static>,
    configuration: SurfaceConfiguration,
    painter: Painter,
    /// The luminance of the white of the interface, in cd/m².
    pub white: f32,
}

impl HdrSurface {
    /// Returns whether the graphics card can draw a window in HDR through the current API.
    pub fn is_supported(state: &RenderState, window: Arc<Window>) -> bool {
        let surface = state.instance.create_surface(window);
        surface.is_ok_and(|surface| supports_scrgb(&surface, &state.adapter))
    }

    /// Creates the surface of a window, which must not have another one, with the luminance of the white of the
    /// interface in cd/m².
    ///
    /// # Panics
    ///
    /// Panics if the window cannot have a surface.
    pub fn new(state: RenderState, window: Arc<Window>, white: f32) -> Self {
        // The size is 0 while the window is minimized on Windows.
        let [width, height] = <[u32; 2]>::from(window.inner_size()).map(|side| side.max(1));
        let surface =
            state.instance.create_surface(window).expect("the window had a surface before");
        let SurfaceConfig { present_mode, desired_maximum_frame_latency } =
            SurfaceConfig::LOW_LATENCY;
        let configuration = SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT,
            format: LIGHT_FORMAT,
            color_space: SurfaceColorSpace::ExtendedSrgbLinear,
            width,
            height,
            present_mode,
            desired_maximum_frame_latency: desired_maximum_frame_latency.unwrap_or(2),
            alpha_mode: Default::default(),
            view_formats: vec![],
        };
        surface.configure(&state.device, &configuration);
        let painter = Painter::new(state, [width, height]);
        Self { surface, configuration, painter, white }
    }

    pub fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) {
        self.configuration.width = width.get();
        self.configuration.height = height.get();
        self.configure();
        self.painter.resize([width.get(), height.get()]);
    }

    /// Applies the configuration to the surface if it still supports the scRGB space, as wgpu would panic otherwise.
    /// Returns whether it does.
    fn configure(&self) -> bool {
        let RenderState { adapter, device, .. } = &self.painter.state;
        let is_supported = supports_scrgb(&self.surface, adapter);
        if is_supported {
            self.surface.configure(device, &self.configuration);
        }
        is_supported
    }

    /// Draws the contents of the window, as [`egui_wgpu::winit::Painter::paint_and_update_textures`] does. Returns
    /// false if the surface cannot be used anymore.
    pub fn paint(
        &mut self,
        window: &Window,
        pixels_per_point: f32,
        primitives: Vec<ClippedPrimitive>,
        textures: &mut TexturesDelta,
    ) -> bool {
        let frame = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            CurrentSurfaceTexture::Outdated => {
                window.request_redraw();
                return self.configure();
            }
            // The window cannot be seen, or the frame is late.
            CurrentSurfaceTexture::Occluded | CurrentSurfaceTexture::Timeout => return true,
            // The second one means that the graphics device is lost.
            CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Validation => return false,
        };
        let target = frame.texture.create_view(&Default::default());
        self.painter.paint(&target, self.white / 80.0, pixels_per_point, primitives, textures);
        window.pre_present_notify();
        self.painter.state.queue.present(frame);
        true
    }
}

/// Draws the contents of the window in a texture.
struct Painter {
    state: RenderState,
    program: Program,
    size: [u32; 2],
    interface: TextureView,
    picture: TextureView,
}

impl Painter {
    fn new(state: RenderState, size: [u32; 2]) -> Self {
        let source = concat!(include_str!("../noise.wgsl"), include_str!("hdr.wgsl"));
        let program = Program::new::<f32>(&state.device, source, &[LIGHT_FORMAT]);
        let [interface, picture] = Self::create_targets(&state, size);
        Self { state, program, size, interface, picture }
    }

    /// Creates the textures of the interface and of the picture.
    fn create_targets(state: &RenderState, size: [u32; 2]) -> [TextureView; 2] {
        let RenderState { device, target_format, renderer, .. } = state;
        let picture = create_target(device, size);
        renderer.write().callback_resources.insert(PictureTarget(picture.clone()));
        [create_texture(device, size, *target_format, TextureUsages::RENDER_ATTACHMENT), picture]
    }

    fn resize(&mut self, size: [u32; 2]) {
        self.size = size;
        [self.interface, self.picture] = Self::create_targets(&self.state, size);
    }

    /// Draws a frame in a texture in the scRGB space, where the white of the interface has the given value.
    fn paint(
        &self,
        target: &TextureView,
        white: f32,
        pixels_per_point: f32,
        mut primitives: Vec<ClippedPrimitive>,
        textures: &mut TexturesDelta,
    ) {
        let RenderState { device, queue, renderer, .. } = &self.state;
        let mut renderer = renderer.write();
        for (id, deltas) in textures.set.drain() {
            for delta in deltas {
                renderer.update_texture(device, queue, id, &delta);
            }
        }
        let screen = ScreenDescriptor { size_in_pixels: self.size, pixels_per_point };
        let mut encoder = device.create_command_encoder(&Default::default());
        let commands = renderer.update_buffers(device, queue, &mut encoder, &primitives, &screen);
        for ClippedPrimitive { primitive, .. } in &mut primitives {
            if let Primitive::Callback(callback) = primitive {
                *primitive = Primitive::Clear(callback.rect);
            }
        }
        let mut pass = begin_pass(&mut encoder, &[&self.interface]).forget_lifetime();
        renderer.render(&mut pass, &primitives, &screen);
        drop(pass);

        let bindings = self.program.bind(
            device,
            queue,
            &white,
            &[
                BindingResource::TextureView(&self.interface),
                BindingResource::TextureView(&self.picture),
            ],
        );
        self.program.draw(&mut encoder, &bindings, &[target]);
        queue.submit(commands.into_iter().chain([encoder.finish()]));
        // The textures were still in use until then.
        for id in textures.free.drain() {
            renderer.free_texture(&id);
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        self.state.renderer.write().callback_resources.remove::<PictureTarget>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crt::{Crt, Model};
    use crate::gpu::tests::create_state;

    /// The shaders and the passes of a frame are valid.
    #[test]
    fn frame() {
        let state = create_state();
        let mut painter = Painter::new(state.clone(), [320, 240]);
        painter.resize([800, 600]);
        let target = create_target(&state.device, painter.size);
        let context = egui::Context::default();
        for model in Model::ALL {
            let crt = Crt::new(Some(&state), Some(model));
            let output = context.run_ui(Default::default(), |ui| {
                assert!(crt.paint(ui.painter(), ui.max_rect().shrink(50.0)));
            });
            let primitives = context.tessellate(output.shapes, 1.0);
            let mut textures = output.textures_delta;
            painter.paint(&target, 1.0, 1.0, primitives, &mut textures);
        }
    }
}

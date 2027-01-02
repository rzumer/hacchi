//! The shaders that render the picture as a tube displays it, through wgpu.
//!
//! The picture goes through several passes, each of which draws a triangle that covers its target:
//! 1. `signal` turns the voltages of the picture into the light that the beam makes the phosphors emit. It keeps that
//!    of the last time that each phosphor was struck, and the time since, from which it finds the light that is left.
//!    Its targets have [`SAMPLES`] columns per dot, so that the signal can be filtered.
//! 2. `spot` spreads the light of each line horizontally, by the size of the beam spot, which it also gives.
//! 3. `cells` averages the light of the lines over cells of the screen, and `halation` spreads it by the kernel of the
//!    faceplate, which gives the light that the glass returns to the screen around each cell (see [`Faceplate`]).
//! 4. `screen` spreads the light of the lines vertically, and draws it on the screen through the glass and the mask,
//!    with the light that the glass returns. It draws in the window in SDR, and in a [`PictureTarget`] in HDR.

use super::{Faceplate, Tube};
use crate::gpu::{begin_pass, create_target, create_texture, write_texture, Program, LIGHT_FORMAT};
use crate::hdr::PictureTarget;
use bytemuck::{Pod, Zeroable};
use egui::epaint::ViewportInPixels;
use egui::{ColorImage, Rect};
use egui_wgpu::{RenderState, ScreenDescriptor};
use hacchi::monitor::{Monitor, ScanRate};
use std::sync::Arc;
use std::time::Instant;
use wgpu::{BindingResource, TextureFormat, TextureUsages, TextureView};

/// The number of samples of each line of the signal per dot.
pub const SAMPLES: usize = 4;

const SIGNAL_SHADER: &str = include_str!("signal.wgsl");
const SPOT_SHADER: &str = concat!(include_str!("common.wgsl"), include_str!("spot.wgsl"));
const CELLS_SHADER: &str = include_str!("cells.wgsl");
const HALATION_SHADER: &str = include_str!("halation.wgsl");
const SCREEN_SHADER: &str = concat!(
    include_str!("common.wgsl"),
    include_str!("../noise.wgsl"),
    include_str!("screen.wgsl"),
    include_str!("sdr_screen.wgsl")
);
const HDR_SCREEN_SHADER: &str = concat!(
    include_str!("common.wgsl"),
    include_str!("screen.wgsl"),
    include_str!("hdr_screen.wgsl")
);

/// The programs and the textures of the passes.
pub struct Renderer {
    signal: Program,
    spot: Program,
    cells: Program,
    halation: Program,
    screen: Program,
    /// The program of the screen in HDR, if it has been needed.
    hdr_screen: Option<Program>,
    textures: Textures,
    /// The picture that the next frame uploads to its texture, if it has changed.
    next_picture: Option<Arc<ColorImage>>,
    /// The targets and the kernel of the halation of the last faceplate.
    halation_targets: Option<Halation>,
    /// Reads textures with linear interpolation.
    linear: wgpu::Sampler,
    /// What the program of the screen reads, once the other passes have drawn it.
    screen_bindings: Option<wgpu::BindGroup>,
    /// When the last frame was drawn, which tells how much its light has faded.
    last_time: Instant,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Renderer {
    /// Compiles the programs and creates the textures. Returns none if the graphics card cannot draw in floating-point
    /// textures, or compile the programs.
    pub fn new(state: &RenderState) -> Option<Self> {
        let device = &state.device;
        // An error that no scope catches ends the program.
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);

        let renderer = Self {
            signal: Program::new::<SignalUniforms>(device, SIGNAL_SHADER, &[LIGHT_FORMAT; 3]),
            spot: Program::new::<SpotUniforms>(device, SPOT_SHADER, &[LIGHT_FORMAT; 2]),
            cells: Program::new::<[f32; 2]>(device, CELLS_SHADER, &[LIGHT_FORMAT]),
            halation: Program::new::<[i32; 2]>(device, HALATION_SHADER, &[LIGHT_FORMAT]),
            screen: Program::new::<ScreenUniforms>(device, SCREEN_SHADER, &[state.target_format]),
            hdr_screen: None,
            textures: Textures::new(device, [Monitor::WIDTH, ScanRate::default().height()]),
            next_picture: None,
            halation_targets: None,
            linear: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            screen_bindings: None,
            last_time: Instant::now(),
            device: device.clone(),
            queue: state.queue.clone(),
        };

        let errors = [pollster::block_on(internal.pop()), pollster::block_on(validation.pop())];
        errors.iter().all(Option::is_none).then_some(renderer)
    }

    /// Replaces the picture, whose colors are the voltages of the guns.
    ///
    /// [`Self::prepare`] uploads it with the next frame, since wgpu keeps the data of every upload in memory until the
    /// next submission, which does not come while the window is minimized.
    pub fn set_picture(&mut self, picture: Arc<ColorImage>) {
        self.next_picture = Some(picture);
    }

    /// Prepares the next frame of the screen, which covers the given area of the window. In SDR, [`Self::paint`] then
    /// draws it in the interface. In HDR, this function draws it itself, in the given target.
    pub fn prepare(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        window: &ScreenDescriptor,
        area: Rect,
        tube: &Tube,
        target: Option<&PictureTarget>,
    ) {
        if let Some(picture) = self.next_picture.take() {
            if picture.resolution() != self.textures.size {
                self.textures = Textures::new(&self.device, picture.resolution());
            }
            write_texture(&self.queue, &self.textures.picture, picture.as_raw());
        }
        let textures = &mut self.textures;

        let now = Instant::now();
        let elapsed = now - std::mem::replace(&mut self.last_time, now);

        let [light, age] = &textures.last;
        let bindings = self.signal.bind(
            &self.device,
            &self.queue,
            &tube.signal_uniforms(elapsed.as_secs_f32()),
            &[
                BindingResource::TextureView(&textures.picture),
                BindingResource::TextureView(light),
                BindingResource::TextureView(age),
            ],
        );
        let [light, age] = &textures.next;
        self.signal.draw(encoder, &bindings, &[light, age, &textures.emitted]);
        std::mem::swap(&mut textures.last, &mut textures.next);

        let bindings = self.spot.bind(
            &self.device,
            &self.queue,
            &tube.spot_uniforms(),
            &[
                BindingResource::TextureView(&textures.last[0]),
                BindingResource::TextureView(&textures.emitted),
            ],
        );
        self.spot.draw(encoder, &bindings, &[&textures.lines, &textures.spots]);

        // The targets and the kernel of the halation are prepared again when the faceplate or the screen changes.
        let key = (tube.faceplate, tube.size());
        let halation = match &self.halation_targets {
            Some(halation) if halation.key == key => halation,
            _ => self.halation_targets.insert(Halation::new(&self.device, &self.queue, key)),
        };
        let bindings = self.cells.bind(
            &self.device,
            &self.queue,
            &halation.count.map(|count| count as f32),
            &[BindingResource::TextureView(&textures.lines)],
        );
        self.cells.draw(encoder, &bindings, &[&halation.cells]);
        let bindings = self.halation.bind(
            &self.device,
            &self.queue,
            &halation.radius.map(|radius| radius as i32),
            &[
                BindingResource::TextureView(&halation.cells),
                BindingResource::TextureView(&halation.kernel),
            ],
        );
        self.halation.draw(encoder, &bindings, &[&halation.returned]);

        let program = match target {
            Some(_) => self.hdr_screen.get_or_insert_with(|| {
                Program::new::<ScreenUniforms>(&self.device, HDR_SCREEN_SHADER, &[LIGHT_FORMAT])
            }),
            None => &self.screen,
        };
        let bindings = program.bind(
            &self.device,
            &self.queue,
            &tube.screen_uniforms(area * window.pixels_per_point, halation.total),
            &[
                BindingResource::TextureView(&textures.lines),
                BindingResource::TextureView(&textures.spots),
                BindingResource::TextureView(&halation.returned),
                BindingResource::Sampler(&self.linear),
            ],
        );
        if let Some(PictureTarget(target)) = target {
            let mut pass = begin_pass(encoder, &[target]);
            // This is the viewport that egui sets for the picture in SDR.
            let viewport = ViewportInPixels::from_points(
                &area,
                window.pixels_per_point,
                window.size_in_pixels,
            );
            let [x, y, width, height] =
                [viewport.left_px, viewport.top_px, viewport.width_px, viewport.height_px]
                    .map(|value| value as f32);
            pass.set_viewport(x, y, width, height, 0.0, 1.0);
            program.draw_in(&mut pass, &bindings);
        }
        self.screen_bindings = Some(bindings);
    }

    /// Draws the screen in the viewport of the interface, over what is already there.
    pub fn paint(&self, pass: &mut wgpu::RenderPass) {
        if let Some(bindings) = &self.screen_bindings {
            self.screen.draw_in(pass, bindings);
        }
    }
}

/// The textures whose size depends on that of the picture.
struct Textures {
    /// The size of the picture in dots and lines.
    size: [usize; 2],
    /// The voltage of each gun for each dot.
    picture: TextureView,
    /// The light of the phosphors when they were last struck, and the time since, as of the last frame.
    last: [TextureView; 2],
    /// The same as of the next frame.
    next: [TextureView; 2],
    /// The light that the phosphors emit now.
    emitted: TextureView,
    /// The light of each line after it is spread horizontally.
    lines: TextureView,
    /// The size of the spots that this light comes from, multiplied by it.
    spots: TextureView,
}

impl Textures {
    /// Creates the textures of a picture of the given size, which are black.
    fn new(device: &wgpu::Device, size: [usize; 2]) -> Self {
        let [width, height] = size.map(|size| size as u32);
        let target = || create_target(device, [width * SAMPLES as u32, height]);
        Self {
            size,
            picture: create_texture(
                device,
                [width, height],
                TextureFormat::Rgba8Unorm,
                TextureUsages::COPY_DST,
            ),
            last: [target(), target()],
            next: [target(), target()],
            emitted: target(),
            lines: target(),
            spots: target(),
        }
    }
}

/// The targets and the kernel that draw the halation of a faceplate on a screen.
struct Halation {
    /// The faceplate, and the size of the screen in millimeters.
    key: (Faceplate, [f32; 2]),
    /// The number of cells across the screen and down it.
    count: [u32; 2],
    /// The light of the screen averaged over each cell.
    cells: TextureView,
    /// The light that the glass returns to each cell.
    returned: TextureView,
    /// The light that each cell sends back to the one at the center, in a single channel of 32-bit floating-point
    /// numbers, and the number of cells on each side of the center.
    kernel: TextureView,
    radius: [usize; 2],
    /// The fraction of the light of a large area that the glass adds to it.
    total: f32,
}

impl Halation {
    /// Creates the targets of a grid of cells of about [`Faceplate::CELL`] over the screen, and the kernel.
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, key: (Faceplate, [f32; 2])) -> Self {
        let (faceplate, screen) = key;
        let count = screen.map(|size| (size / Faceplate::CELL).round().max(1.0) as u32);
        let cell = [screen[0] / count[0] as f32, screen[1] / count[1] as f32];
        let (weights, radius) = faceplate.kernel(cell);
        let kernel = create_texture(
            device,
            radius.map(|radius| 2 * radius as u32 + 1),
            TextureFormat::R32Float,
            TextureUsages::COPY_DST,
        );
        write_texture(queue, &kernel, bytemuck::cast_slice(&weights));
        Self {
            key,
            count,
            cells: create_target(device, count),
            returned: create_target(device, count),
            kernel,
            radius,
            total: weights.iter().sum(),
        }
    }
}

/// The afterglow of the phosphors, laid out as in `signal.wgsl`, where a vector of three components takes up the space
/// of four.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct AfterglowUniforms {
    pub level: [f32; 4],
    pub time: [f32; 4],
    pub exponent: [f32; 4],
    pub rate: [f32; 4],
    pub knee: [f32; 4],
    pub tail: [f32; 3],
    pub end: f32,
}

/// The uniforms of `signal.wgsl`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct SignalUniforms {
    pub afterglow: AfterglowUniforms,
    pub elapsed: f32,
    pub gamma: f32,
    pub natural_frequency: f32,
    pub damping: f32,
    pub samples: i32,
    pub padding: [u32; 3],
}

/// The uniforms of `spot.wgsl`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct SpotUniforms {
    pub sigma: f32,
    pub blooming: f32,
}

/// The uniforms of `screen.wgsl`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct ScreenUniforms {
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub glass: [f32; 2],
    pub edges: [f32; 2],
    pub radius: f32,
    pub distance: f32,
    pub sigma: f32,
    pub samples: i32,
    pub mask: i32,
    pub pitch: f32,
    pub coverage: f32,
    pub fill: f32,
    pub slot_height: f32,
    pub penumbra: f32,
    pub halation_total: f32,
    pub padding: u32,
    pub phosphors: [[f32; 4]; 3],
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::naga::{front::wgsl, AddressSpace, TypeInner};

    /// The uniforms take up as much space as in the shaders. wgpu only checks that they are not smaller.
    #[test]
    fn uniforms() {
        for (shader, size) in [
            (SIGNAL_SHADER, size_of::<SignalUniforms>()),
            (SPOT_SHADER, size_of::<SpotUniforms>()),
            (SCREEN_SHADER, size_of::<ScreenUniforms>()),
        ] {
            let module = wgsl::parse_str(shader).unwrap();
            let mut variables = module.global_variables.iter().map(|(_, variable)| variable);
            let uniforms = variables.find(|variable| variable.space == AddressSpace::Uniform);
            let TypeInner::Struct { span, .. } = module.types[uniforms.unwrap().ty].inner else {
                panic!("the uniforms are not in a structure");
            };
            assert_eq!(size, span as usize);
        }
    }
}

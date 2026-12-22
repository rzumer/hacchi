//! The shaders that render the picture as a tube displays it, through wgpu.
//!
//! The picture goes through several passes, each of which draws a triangle that covers its target:
//! 1. `signal` turns the voltages of the picture into the light that the beam makes the phosphors emit. It keeps that
//!    of the last time that each phosphor was struck, and the time since, from which the light that is left is known.
//!    Its targets have [`SAMPLES`] columns per dot, so that the signal can be filtered.
//! 2. `spot` spreads the light of each line horizontally, by the size of the beam spot.
//! 3. `cells` averages the light of the lines over cells of the screen, and `halation` spreads it by the kernel of the
//!    faceplate, which gives the light that the glass returns to the screen around each cell (see [`Faceplate`]).
//! 4. `screen` spreads it vertically, between lines, and draws it on the screen through the glass and the mask, with
//!    the light that the glass returns.
//!
//! Light is kept in floating-point textures, since the phosphors can emit more than the host can display, and the
//! light that persists from one frame to the next fades to levels that 8 bits cannot tell apart.

use super::{Faceplate, Uniforms};
use bytemuck::{Pod, Zeroable};
use eframe::egui::{ColorImage, Rect};
use eframe::egui_wgpu::{RenderState, ScreenDescriptor};
use eframe::wgpu::{self, BindingResource, TextureFormat, TextureUsages, TextureView};
use std::time::Instant;

/// The number of samples of each line of the signal per dot.
pub const SAMPLES: usize = 4;

const VERTEX_SHADER: &str = include_str!("triangle.wgsl");
const COMMON_SHADER: &str = include_str!("common.wgsl");
const SIGNAL_SHADER: &str = include_str!("signal.wgsl");
const SPOT_SHADER: &str = include_str!("spot.wgsl");
const CELLS_SHADER: &str = include_str!("cells.wgsl");
const HALATION_SHADER: &str = include_str!("halation.wgsl");
const SCREEN_SHADER: &str = include_str!("screen.wgsl");

/// The format of the targets of every pass but the last.
const LIGHT_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// The programs and the textures of the passes.
pub struct Renderer {
    signal: Program,
    spot: Program,
    cells: Program,
    halation: Program,
    screen: Program,
    /// The voltage of each gun for each dot.
    picture: TextureView,
    /// The light of the phosphors when they were last struck, and the time since, in the targets of the last frame and
    /// of the next one.
    light: [[TextureView; 2]; 2],
    /// Which of [`Self::light`] holds the last frame.
    last: usize,
    /// The light of each line after it is spread horizontally.
    lines: TextureView,
    /// The targets and the kernel of the halation of the last faceplate.
    returned: Option<Halation>,
    /// Reads textures with linear interpolation.
    linear: wgpu::Sampler,
    /// What the program of the screen reads, once the other passes have drawn it.
    screen_bindings: Option<wgpu::BindGroup>,
    /// When the last frame was drawn, which tells how much its light has faded.
    last_time: Option<Instant>,
    /// The number of frames drawn, from which the noise of each one is made.
    frame: u32,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Renderer {
    /// Compiles the programs and creates the textures for a picture of the given size in dots and lines. This fails
    /// where the graphics card cannot draw in floating-point textures, or compile the programs.
    pub fn new(state: &RenderState, width: usize, height: usize) -> Result<Self, String> {
        let device = &state.device;
        // An error that no scope catches ends the program.
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);

        let [width, height] = [width as u32, height as u32];
        let target = || create_target(device, [width * SAMPLES as u32, height]);
        let renderer = Self {
            signal: Program::new::<SignalUniforms>(device, SIGNAL_SHADER, &[LIGHT_FORMAT; 2]),
            spot: Program::new::<SpotUniforms>(device, SPOT_SHADER, &[LIGHT_FORMAT]),
            cells: Program::new::<[f32; 2]>(device, CELLS_SHADER, &[LIGHT_FORMAT]),
            halation: Program::new::<[i32; 2]>(device, HALATION_SHADER, &[LIGHT_FORMAT]),
            screen: Program::new::<ScreenUniforms>(device, SCREEN_SHADER, &[state.target_format]),
            picture: create_texture(
                device,
                [width, height],
                TextureFormat::Rgba8Unorm,
                TextureUsages::COPY_DST,
            ),
            light: [[target(), target()], [target(), target()]],
            last: 0,
            lines: target(),
            returned: None,
            linear: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            screen_bindings: None,
            last_time: None,
            frame: 0,
            device: device.clone(),
            queue: state.queue.clone(),
        };

        let errors = [pollster::block_on(internal.pop()), pollster::block_on(validation.pop())];
        match errors.into_iter().flatten().next() {
            Some(error) => Err(error.to_string()),
            None => Ok(renderer),
        }
    }

    /// Replaces the picture, whose colors are the voltages of the guns.
    pub fn set_picture(&self, picture: &ColorImage) {
        write_texture(&self.queue, &self.picture, picture.as_raw());
    }

    /// Draws the light of the next frame, which [`Self::paint`] shows in the given area of the interface.
    pub fn prepare(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        window: &ScreenDescriptor,
        area: Rect,
        uniforms: &Uniforms,
    ) {
        let now = Instant::now();
        // A frame that has never been drawn was struck long ago.
        let elapsed = self.last_time.map_or(Uniforms::LONG_AGO, |time| (now - time).as_secs_f32());
        self.last_time = Some(now);

        let next = 1 - self.last;
        let [last_light, last_age] = &self.light[self.last];
        let [light, age] = &self.light[next];
        self.frame = self.frame.wrapping_add(1);
        let bindings = self.signal.bind(
            &self.device,
            &self.queue,
            &uniforms.signal(elapsed, self.frame),
            &[
                BindingResource::TextureView(&self.picture),
                BindingResource::TextureView(last_light),
                BindingResource::TextureView(last_age),
            ],
        );
        self.signal.draw(encoder, &bindings, &[light, age]);
        self.last = next;

        let bindings = self.spot.bind(
            &self.device,
            &self.queue,
            &uniforms.spot(),
            &[BindingResource::TextureView(light), BindingResource::TextureView(age)],
        );
        self.spot.draw(encoder, &bindings, &[&self.lines]);

        // The targets and the kernel of the halation are prepared again when the faceplate or the screen changes.
        let key = (uniforms.halation, uniforms.glass);
        let halation = match &self.returned {
            Some(halation) if halation.key == key => halation,
            _ => self.returned.insert(Halation::new(&self.device, &self.queue, key)),
        };
        let bindings = self.cells.bind(
            &self.device,
            &self.queue,
            &halation.count.map(|count| count as f32),
            &[BindingResource::TextureView(&self.lines)],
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

        let area = area * window.pixels_per_point;
        let height = window.size_in_pixels[1] as f32;
        self.screen_bindings = Some(self.screen.bind(
            &self.device,
            &self.queue,
            &uniforms.screen(area, height, halation.total),
            &[
                BindingResource::TextureView(&self.lines),
                BindingResource::TextureView(&halation.returned),
                BindingResource::Sampler(&self.linear),
            ],
        ));
    }

    /// Draws the screen in the viewport of the interface, over what is already there.
    pub fn paint(&self, pass: &mut wgpu::RenderPass) {
        if let Some(bindings) = &self.screen_bindings {
            self.screen.draw_in(pass, bindings);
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

/// The afterglow of the phosphors, laid out as in `common.wgsl`, where a vector of three components takes up the space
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
    pub noise: f32,
    pub monochrome: u32,
    pub reflection_delay: f32,
    pub reflection_level: f32,
    pub frame: u32,
    pub samples: i32,
    pub padding: [u32; 2],
}

/// The uniforms of `spot.wgsl`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct SpotUniforms {
    pub afterglow: AfterglowUniforms,
    pub sigma: f32,
    pub blooming: f32,
    pub padding: [u32; 2],
}

/// The uniforms of `screen.wgsl`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct ScreenUniforms {
    pub samples: i32,
    pub height: f32,
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub glass: [f32; 2],
    pub edges: [f32; 2],
    pub radius: f32,
    pub distance: f32,
    pub sigma: f32,
    pub blooming: f32,
    pub converged: u32,
    pub offsets_padding: u32,
    pub offsets: [[f32; 4]; 3],
    pub mask: i32,
    pub pitch: f32,
    pub coverage: f32,
    pub fill: f32,
    pub slot_height: f32,
    pub penumbra: f32,
    pub halation_total: f32,
    pub phosphors_padding: u32,
    pub phosphors: [[f32; 4]; 3],
}

/// A pipeline, which draws a triangle that covers its targets with a fragment shader, and the uniforms of that shader.
struct Program {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
}

impl Program {
    /// Compiles the fragment shader whose source and type of uniforms are given, to draw in targets of the given
    /// formats.
    fn new<U: Pod>(device: &wgpu::Device, source: &str, formats: &[TextureFormat]) -> Self {
        let source = format!("{VERTEX_SHADER}\n{COMMON_SHADER}\n{source}");
        let descriptor = wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        };
        // By default, wgpu counts the iterations of each loop to stop those that would never end, which makes a tube
        // take up to 1.4 times as long to draw on an integrated graphics card.
        let checks = wgpu::ShaderRuntimeChecks {
            force_loop_bounding: false,
            ..wgpu::ShaderRuntimeChecks::checked()
        };
        // SAFETY: all the loops of the shaders count up to a bound that they do not change.
        let module = unsafe { device.create_shader_module_trusted(descriptor, checks) };
        let targets: Vec<_> = formats.iter().map(|format| Some((*format).into())).collect();
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size_of::<U>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipeline, uniforms }
    }

    /// Gives the shader its uniforms, and returns what binds them and the resources that are given, in the order of
    /// their numbers in the shader.
    fn bind(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniforms: &impl Pod,
        resources: &[BindingResource],
    ) -> wgpu::BindGroup {
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(uniforms));
        let resources = [self.uniforms.as_entire_binding()].into_iter().chain(resources.to_vec());
        let entries: Vec<_> = (0..)
            .zip(resources)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    /// Draws in the given textures.
    fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        bindings: &wgpu::BindGroup,
        targets: &[&TextureView],
    ) {
        let attachments: Vec<_> = targets
            .iter()
            .map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })
            })
            .collect();
        self.draw_in(
            &mut encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &attachments,
                ..Default::default()
            }),
            bindings,
        );
    }

    /// Draws in the viewport of a pass that has begun.
    fn draw_in(&self, pass: &mut wgpu::RenderPass, bindings: &wgpu::BindGroup) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Creates a black texture that the shaders can read, and that can be used as given besides.
fn create_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    format: TextureFormat,
    usage: TextureUsages,
) -> TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&Default::default())
}

/// Creates a black texture that a pass can draw light in.
fn create_target(device: &wgpu::Device, size: [u32; 2]) -> TextureView {
    create_texture(device, size, LIGHT_FORMAT, TextureUsages::RENDER_ATTACHMENT)
}

/// Replaces all the texels of a texture with those that are given, row by row.
fn write_texture(queue: &wgpu::Queue, texture: &TextureView, texels: &[u8]) {
    let texture = texture.texture();
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(texels.len() as u32 / texture.height()),
        rows_per_image: None,
    };
    queue.write_texture(texture.as_image_copy(), texels, layout, texture.size());
}

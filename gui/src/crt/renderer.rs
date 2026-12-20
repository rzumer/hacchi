//! The shaders that render the picture as a tube displays it, through OpenGL.
//!
//! The picture goes through three passes, each of which draws a triangle that covers its target:
//! 1. `signal` turns the voltages of the picture into the light that the beam makes the phosphors emit. It keeps that
//!    of the last time that each phosphor was struck, and the time since, from which the light that is left is known.
//!    Its targets have [`SAMPLES`] columns per dot, so that the signal can be filtered.
//! 2. `spot` spreads the light of each line horizontally, by the size of the beam spot.
//! 3. `screen` spreads it vertically, between lines, and draws it on the screen through the glass and the mask.
//!
//! Light is kept in floating-point textures, since the phosphors can emit more than the host can display, and the
//! light that persists from one frame to the next fades to levels that 8 bits cannot tell apart.

use super::Uniforms;
use eframe::egui_glow::{self, ShaderVersion};
use eframe::glow::{self, HasContext};
use std::time::Instant;

/// The number of samples of each line of the signal per dot.
pub const SAMPLES: usize = 4;

const VERTEX_SHADER: &str = include_str!("triangle.vert");
const COMMON_SHADER: &str = include_str!("common.glsl");
const SIGNAL_SHADER: &str = include_str!("signal.frag");
const SPOT_SHADER: &str = include_str!("spot.frag");
const SCREEN_SHADER: &str = include_str!("screen.frag");

/// The outputs of the fragment shaders, in the order of the textures of their targets.
const OUTPUTS: [&str; 2] = ["f_light", "f_age"];

/// The programs and the textures of the passes.
pub struct Renderer {
    /// The programs only read the index of each vertex, but OpenGL cannot draw without a vertex array.
    vertex_array: glow::VertexArray,
    signal: Program,
    spot: Program,
    screen: Program,
    /// The light of the phosphors when they were last struck, and the time since, in the targets of the last frame and
    /// of the next one.
    light: [Target; 2],
    /// Which of [`Self::light`] holds the last frame.
    last: usize,
    /// The light of each line after it is spread horizontally.
    lines: Target,
    /// When the last frame was drawn, which tells how much its light has faded.
    last_time: Option<Instant>,
}

impl Renderer {
    /// Compiles the programs and creates the textures for a picture of the given size in dots and lines. This fails
    /// where the version of OpenGL is too old for the programs.
    pub fn new(gl: &glow::Context, width: usize, height: usize) -> Result<Self, String> {
        let version = ShaderVersion::get(gl);
        // The programs use integer operations and `texelFetch`, which need GLSL 1.30 or GLSL ES 3.00.
        if !version.is_new_shader_interface() {
            return Err(format!("{version:?} does not support the shaders of the monitor"));
        }
        // Programs with several outputs give their locations in GLSL ES 3.00, which GLSL 1.40 cannot do. They are
        // bound before the programs are linked there instead.
        let header = if version.is_embedded() {
            "precision highp float;\nprecision highp int;\n#define OUTPUT(location) layout(location = location)\n"
        } else {
            "#define OUTPUT(location)\n"
        };
        let header = format!("{}{header}", version.version_declaration());

        // SAFETY: the objects are only used with the context that created them.
        unsafe {
            let vertex_array = gl.create_vertex_array()?;
            let program = |source| Program::new(gl, &header, source);
            let light_width = width * SAMPLES;
            Ok(Self {
                vertex_array,
                signal: program(SIGNAL_SHADER)?,
                spot: program(SPOT_SHADER)?,
                screen: program(SCREEN_SHADER)?,
                light: [
                    Target::new(gl, light_width, height, 2)?,
                    Target::new(gl, light_width, height, 2)?,
                ],
                last: 0,
                lines: Target::new(gl, light_width, height, 1)?,
                last_time: None,
            })
        }
    }

    /// Draws the picture whose voltages are in the given texture, in the viewport of the painter.
    pub fn paint(
        &mut self,
        info: &eframe::egui::PaintCallbackInfo,
        painter: &egui_glow::Painter,
        picture: glow::Texture,
        uniforms: &Uniforms,
    ) {
        let gl = painter.gl();
        let now = Instant::now();
        // A frame that has never been drawn was struck long ago.
        let elapsed = self.last_time.map_or(Uniforms::LONG_AGO, |time| (now - time).as_secs_f32());
        self.last_time = Some(now);

        let next = 1 - self.last;
        // SAFETY: the objects are only used with the context that created them, and the state that the painter of the
        // interface relies on is restored by it after the callback, but for the framebuffer.
        unsafe {
            gl.bind_vertex_array(Some(self.vertex_array));
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);

            self.light[next].bind(gl);
            self.signal.bind(gl);
            self.signal.texture(gl, "picture", 0, picture);
            self.signal.texture(gl, "previous_light", 1, self.light[self.last].textures[0]);
            self.signal.texture(gl, "previous_age", 2, self.light[self.last].textures[1]);
            self.signal.float(gl, "elapsed", elapsed);
            self.signal.int(gl, "samples", SAMPLES as i32);
            uniforms.set_signal(gl, &self.signal);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            self.last = next;

            self.lines.bind(gl);
            self.spot.bind(gl);
            self.spot.texture(gl, "light", 0, self.light[next].textures[0]);
            self.spot.texture(gl, "age", 1, self.light[next].textures[1]);
            uniforms.set_spot(gl, &self.spot);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            // The screen is drawn where the interface wants it, over what is already there.
            gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
            let viewport = info.viewport_in_pixels();
            gl.viewport(
                viewport.left_px,
                viewport.from_bottom_px,
                viewport.width_px,
                viewport.height_px,
            );
            let clip = info.clip_rect_in_pixels();
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(clip.left_px, clip.from_bottom_px, clip.width_px, clip.height_px);
            self.screen.bind(gl);
            self.screen.texture(gl, "lines", 0, self.lines.textures[0]);
            // The viewport in pixels is cut to the window, unlike the area of the picture.
            let area = info.viewport * info.pixels_per_point;
            let origin = [area.min.x, info.screen_size_px[1] as f32 - area.max.y];
            self.screen.vec2(gl, "origin", origin);
            self.screen.vec2(gl, "size", area.size().into());
            uniforms.set_screen(gl, &self.screen);
            self.screen.int(gl, "samples", SAMPLES as i32);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            gl.bind_vertex_array(None);
            gl.active_texture(glow::TEXTURE0);
        }
    }

    /// Deletes the programs and the textures.
    pub fn destroy(&self, gl: &glow::Context) {
        // SAFETY: the objects are only used with the context that created them, and are not used afterwards.
        unsafe {
            gl.delete_vertex_array(self.vertex_array);
            for program in [&self.signal, &self.spot, &self.screen] {
                gl.delete_program(program.program);
            }
            for target in self.light.iter().chain([&self.lines]) {
                gl.delete_framebuffer(target.framebuffer);
                target.textures.iter().for_each(|texture| gl.delete_texture(*texture));
            }
        }
    }
}

/// A program, which is made of the vertex shader and of a fragment shader.
pub struct Program {
    program: glow::Program,
}

impl Program {
    /// Compiles and links a program with the fragment shader whose source is given, after a header that declares the
    /// version of GLSL.
    unsafe fn new(gl: &glow::Context, header: &str, fragment_source: &str) -> Result<Self, String> {
        // SAFETY: the caller only uses the program with this context.
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = vec![];
            let fragment_source = format!("{COMMON_SHADER}\n{fragment_source}");
            for (kind, source) in
                [(glow::VERTEX_SHADER, VERTEX_SHADER), (glow::FRAGMENT_SHADER, &fragment_source)]
            {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, &format!("{header}{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                shaders.push(shader);
            }
            if !gl.version().is_embedded {
                for (location, output) in OUTPUTS.iter().enumerate() {
                    gl.bind_frag_data_location(program, location as u32, output);
                }
            }
            gl.link_program(program);
            let is_linked = gl.get_program_link_status(program);
            for shader in shaders {
                gl.detach_shader(program, shader);
                gl.delete_shader(shader);
            }
            if !is_linked {
                return Err(gl.get_program_info_log(program));
            }
            Ok(Self { program })
        }
    }

    unsafe fn bind(&self, gl: &glow::Context) {
        // SAFETY: the program belongs to this context.
        unsafe { gl.use_program(Some(self.program)) };
    }

    /// The location of a uniform, whose name is that of the shader without its `u_` prefix. A uniform that the
    /// compiler removed because it is not used has none, and setting it does nothing.
    fn location(&self, gl: &glow::Context, name: &str) -> Option<glow::UniformLocation> {
        // SAFETY: the program belongs to this context.
        unsafe { gl.get_uniform_location(self.program, &format!("u_{name}")) }
    }

    pub unsafe fn float(&self, gl: &glow::Context, name: &str, value: f32) {
        // SAFETY: the program is bound.
        unsafe { gl.uniform_1_f32(self.location(gl, name).as_ref(), value) };
    }

    pub unsafe fn int(&self, gl: &glow::Context, name: &str, value: i32) {
        // SAFETY: the program is bound.
        unsafe { gl.uniform_1_i32(self.location(gl, name).as_ref(), value) };
    }

    pub unsafe fn vec2(&self, gl: &glow::Context, name: &str, [x, y]: [f32; 2]) {
        // SAFETY: the program is bound.
        unsafe { gl.uniform_2_f32(self.location(gl, name).as_ref(), x, y) };
    }

    pub unsafe fn vec3(&self, gl: &glow::Context, name: &str, [x, y, z]: [f32; 3]) {
        // SAFETY: the program is bound.
        unsafe { gl.uniform_3_f32(self.location(gl, name).as_ref(), x, y, z) };
    }

    pub unsafe fn vec2_array(&self, gl: &glow::Context, name: &str, values: &[[f32; 2]]) {
        // SAFETY: the program is bound.
        unsafe { gl.uniform_2_f32_slice(self.location(gl, name).as_ref(), values.as_flattened()) };
    }

    /// Sets a 3x3 matrix from its columns.
    pub unsafe fn mat3(&self, gl: &glow::Context, name: &str, columns: [[f32; 3]; 3]) {
        // SAFETY: the program is bound.
        unsafe {
            gl.uniform_matrix_3_f32_slice(
                self.location(gl, name).as_ref(),
                false,
                columns.as_flattened(),
            )
        };
    }

    /// Binds a texture to a unit, and has a sampler read from it.
    unsafe fn texture(&self, gl: &glow::Context, name: &str, unit: u32, texture: glow::Texture) {
        // SAFETY: the program is bound, and the texture belongs to this context.
        unsafe {
            gl.active_texture(glow::TEXTURE0 + unit);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            self.int(gl, name, unit as i32);
        }
    }
}

/// Textures that a pass draws in, through a framebuffer.
struct Target {
    textures: Vec<glow::Texture>,
    framebuffer: glow::Framebuffer,
    width: i32,
    height: i32,
}

impl Target {
    /// Creates black textures of 16-bit floating-point colors, which are read with linear interpolation.
    unsafe fn new(
        gl: &glow::Context,
        width: usize,
        height: usize,
        count: u32,
    ) -> Result<Self, String> {
        let (width, height) = (width as i32, height as i32);
        let black = vec![0; width as usize * height as usize * 8];
        // SAFETY: the caller only uses the textures with this context.
        unsafe {
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            let mut textures = vec![];
            for index in 0..count {
                let texture = gl.create_texture()?;
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA16F as i32,
                    width,
                    height,
                    0,
                    glow::RGBA,
                    glow::HALF_FLOAT,
                    glow::PixelUnpackData::Slice(Some(&black)),
                );
                for (parameter, value) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, value as i32);
                }
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0 + index,
                    glow::TEXTURE_2D,
                    Some(texture),
                    0,
                );
                textures.push(texture);
            }
            let attachments: Vec<_> =
                (0..count).map(|index| glow::COLOR_ATTACHMENT0 + index).collect();
            gl.draw_buffers(&attachments);
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if status != glow::FRAMEBUFFER_COMPLETE {
                return Err(format!("floating-point textures cannot be drawn in ({status:#x})"));
            }
            Ok(Self { textures, framebuffer, width, height })
        }
    }

    /// Has the next pass draw in these textures.
    unsafe fn bind(&self, gl: &glow::Context) {
        // SAFETY: the framebuffer belongs to this context.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.viewport(0, 0, self.width, self.height);
        }
    }
}

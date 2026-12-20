//! The effects of a cathode-ray tube on the picture of the monitor, which are drawn by shaders.
//!
//! The picture of [`Monitor`] gives the voltage of each gun for each dot. The tube turns it into light, and draws each
//! line with a beam whose spot has a size.
//!
//! The deflection also distorts the raster, as pincushion for instance. Data displays of the time allowed the edges of
//! the raster to bow by 1 to 1.25% of its size (Teleray 10 Series, August 1980, a 12" tube of 90°), or any part of the
//! picture to move by 2% of its height (Ball TV-50/90/120, November 1977), either way. Nothing tells how much these
//! monitors kept, or in which direction, so it is left out. So is the light that the glass scatters around bright
//! areas, which no document measures for tubes of the time.
//!
//! Sources:
//! - BT.1886: ITU-R Recommendation BT.1886 (2011), which gives the response of a tube to the voltage of the signal.
//! - US 6,605,898: Matsushita, "CRT device with improved resolution" (2003), which relates the size of the spot to the
//!   current of the beam.

mod renderer;

use eframe::egui::{self, Rect, TextureId};
use eframe::{egui_glow, glow};
use hacchi::monitor::Monitor;
use renderer::{Program, Renderer};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The effects of the tube, all of which are drawn when a monitor is emulated. The tests draw them one at a time.
#[derive(Clone, Copy, Default, PartialEq)]
struct Effects {
    /// Whether lines are drawn by a beam spot, with gaps between them, rather than as rows of rectangles.
    scan_lines: bool,
    /// Whether the spot grows with the current of the beam.
    blooming: bool,
}

impl Effects {
    const ALL: Self = Self { scan_lines: true, blooming: true };
}

/// The monitors that NEC sold with the PC-8001, all of which have a 12" tube (NEC, 月刊マイコン, October 1979, p. 2).
/// The green one takes the monochrome video output, which is composite, and the color ones take the color output,
/// which is separate digital RGB, and nothing else (NEC's product database).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub enum Model {
    /// The green monitor.
    Pc8041,
    /// The color monitor of standard resolution.
    Pc8042,
    /// The color monitor of high resolution.
    #[default]
    Pc8043,
}

impl Model {
    pub const ALL: [Self; 3] = [Self::Pc8041, Self::Pc8042, Self::Pc8043];

    /// Whether the monitor takes the monochrome video output, rather than the color one.
    pub fn is_monochrome(self) -> bool {
        self == Self::Pc8041
    }
}

/// The name of the monitor, and whether it is monochrome or color.
impl std::fmt::Display for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pc8041 => "PC-8041 (monochrome)",
            Self::Pc8042 => "PC-8042 (color)",
            Self::Pc8043 => "PC-8043 (color)",
        })
    }
}

/// The spot of the beam on the phosphors, whose profile is a gaussian.
#[derive(Clone, Copy)]
pub struct Spot {
    /// The standard deviation of the profile in millimeters, at the largest current of the beam.
    sigma: f32,
    /// The exponent of the power law that relates the size of the spot to the current of the beam, which is in
    /// proportion to the light (US 6,605,898).
    blooming: f32,
}

impl Spot {
    /// The exponent of the power law that relates the size of the spot to the current of the beam. The spot of
    /// US 6,605,898 is about 0.9 mm wide at 0.5 mA and 1.9 mm wide at 3 mA, which is an exponent of
    /// ln(1.9 / 0.9) / ln(6) = 0.42. The patent says nothing of currents below a sixth of the largest one, where the
    /// size of the spot is taken not to change any more, rather than to shrink to nothing.
    fn blooming() -> f32 {
        (1.9f32 / 0.9).ln() / 6f32.ln()
    }

    /// Returns the spot of a monitor that NEC says can display a number of dots across a width in millimeters. No
    /// document gives the size of the spot, so it is taken to be as wide as one of these dots at half of its peak,
    /// which makes dots that are next to each other just distinct.
    fn from_resolution(width: f32, dots: f32) -> Self {
        let full_width_at_half_maximum = 2.0 * (2.0 * 2f32.ln()).sqrt();
        Self { sigma: width / dots / full_width_at_half_maximum, blooming: Self::blooming() }
    }
}

/// A monitor: its tube, and the circuits that drive it.
#[derive(Clone, Copy)]
pub struct Tube {
    /// The size of the area of the screen that the picture covers, in millimeters. The picture of [`Monitor`] is taken
    /// to cover the area that NEC gives.
    size: [f32; 2],
    /// The exponent of the power law that turns the voltage of a gun into the light of the phosphors. BT.1886 gives
    /// 2.4 as a satisfactory match to the tubes that it replaces.
    gamma: f32,
    spot: Spot,
}

impl Tube {
    /// The PC-8041, NEC's green monitor, which takes the monochrome output, and displays 640 dots across its screen of
    /// 210x150 mm (NEC's product database).
    fn pc8041() -> Self {
        Self { size: [210.0, 150.0], gamma: 2.4, spot: Spot::from_resolution(210.0, 640.0) }
    }

    /// The PC-8042, which displays 340 dots across a screen of the same size as that of the PC-8043 (NEC's product
    /// database).
    fn pc8042() -> Self {
        Self { spot: Spot::from_resolution(243.0, 340.0), ..Self::pc8043() }
    }

    /// The PC-8043, which displays 680 dots across its screen of 243x183 mm (NEC's product database).
    fn pc8043() -> Self {
        Self { size: [243.0, 183.0], gamma: 2.4, spot: Spot::from_resolution(243.0, 680.0) }
    }

    /// Returns the tube of the given monitor.
    pub fn new(model: Model) -> Self {
        match model {
            Model::Pc8041 => Self::pc8041(),
            Model::Pc8042 => Self::pc8042(),
            Model::Pc8043 => Self::pc8043(),
        }
    }

    /// The size of a dot and of a line, in millimeters.
    fn dot_size(&self) -> [f32; 2] {
        [self.size[0] / Monitor::WIDTH as f32, self.size[1] / Monitor::HEIGHT as f32]
    }
}

/// The values that the shaders are given to draw a frame.
#[derive(Clone, Copy)]
pub struct Uniforms {
    gamma: f32,
    /// The standard deviation of the spot in dots and in lines, or 0 for rows of rectangles.
    spot: [f32; 2],
    blooming: f32,
    glass: [f32; 2],
}

impl Uniforms {
    /// Returns the values that draw the picture of a tube with the given effects.
    fn new(tube: &Tube, effects: &Effects) -> Self {
        let [dot_width, line_height] = tube.dot_size();
        let spot = if effects.scan_lines {
            [tube.spot.sigma / dot_width, tube.spot.sigma / line_height]
        } else {
            [0.0; 2]
        };
        let blooming = if effects.blooming { tube.spot.blooming } else { 0.0 };
        Self { gamma: tube.gamma, spot, blooming, glass: tube.size }
    }

    /// Sets the uniforms of the program that turns the signal into light.
    unsafe fn set_signal(&self, gl: &glow::Context, program: &Program) {
        // SAFETY: the program is bound.
        unsafe { program.float(gl, "gamma", self.gamma) };
    }

    /// Sets the uniforms of the program that spreads the light horizontally.
    unsafe fn set_spot(&self, gl: &glow::Context, program: &Program) {
        // SAFETY: the program is bound.
        unsafe {
            program.float(gl, "sigma", self.spot[0] * renderer::SAMPLES as f32);
            program.float(gl, "blooming", self.blooming);
        }
    }

    /// Sets the uniforms of the program that draws the screen.
    unsafe fn set_screen(&self, gl: &glow::Context, program: &Program) {
        // SAFETY: the program is bound.
        unsafe {
            program.vec2(gl, "glass", self.glass);
            program.float(gl, "sigma", self.spot[1]);
            program.float(gl, "blooming", self.blooming);
        }
    }
}

/// The effects of the tube, and the shaders that draw them where the host supports them.
pub struct Crt {
    /// The monitor that is emulated, if any, rather than the output of the machine displayed as it is.
    pub monitor: Option<Model>,
    /// The shaders, or why they cannot be used.
    renderer: Result<Arc<Mutex<Renderer>>, String>,
}

impl Crt {
    /// Prepares the shaders with the OpenGL context of the interface, if there is one and it supports them.
    pub fn new(gl: Option<&Arc<glow::Context>>, monitor: Option<Model>) -> Self {
        let renderer = gl
            .ok_or_else(|| "The interface does not use OpenGL.".to_string())
            .and_then(|gl| Renderer::new(gl, Monitor::WIDTH, Monitor::HEIGHT))
            .map(|renderer| Arc::new(Mutex::new(renderer)));
        Self { monitor, renderer }
    }

    /// Returns what draws the picture in the given texture through the tube of the monitor, in the given area, if a
    /// monitor is emulated.
    pub fn callback(&self, rect: Rect, picture: TextureId) -> Option<egui::PaintCallback> {
        let renderer = self.renderer.clone().ok()?;
        let tube = Tube::new(self.monitor?);
        let uniforms = Uniforms::new(&tube, &Effects::ALL);
        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            let Some(picture) = painter.texture(picture) else { return };
            renderer.lock().unwrap().paint(&info, painter, picture, &uniforms);
        });
        Some(egui::PaintCallback { rect, callback: Arc::new(callback) })
    }

    /// Draws the picture in the given texture through the tube of the monitor, if one is emulated. Returns false if
    /// it is left to the caller to display it as it is.
    pub fn paint(&self, painter: &egui::Painter, rect: Rect, picture: TextureId) -> bool {
        let callback = self.callback(rect, picture);
        callback.map(|callback| painter.add(callback)).is_some()
    }

    /// Frees the resources of the shaders.
    pub fn destroy(&self, gl: &glow::Context) {
        if let Ok(renderer) = &self.renderer {
            renderer.lock().unwrap().destroy(gl);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(expected: f32, actual: f32, tolerance: f32) {
        assert!((expected - actual).abs() <= tolerance, "expected {expected}, got {actual}");
    }

    /// The spot is as wide as a dot at half of its peak.
    #[test]
    fn spot() {
        let spot = Spot::from_resolution(243.0, 680.0);
        let half_width = (2.0 * 2f32.ln()).sqrt() * spot.sigma;
        assert_close(0.5, (-half_width * half_width / (2.0 * spot.sigma * spot.sigma)).exp(), 1e-6);
        assert_close(243.0 / 680.0, 2.0 * half_width, 1e-6);
        assert_close(0.418, spot.blooming, 1e-3);
    }

    /// Without effects, the picture is displayed as it is.
    #[test]
    fn plain() {
        let uniforms = Uniforms::new(&Tube::pc8043(), &Effects::default());
        assert_eq!([0.0; 2], uniforms.spot);
    }

    /// The spot is measured in dots and lines.
    #[test]
    fn spot_size() {
        let effects = Effects { scan_lines: true, ..Effects::default() };
        let uniforms = Uniforms::new(&Tube::pc8043(), &effects);
        let sigma = Tube::pc8043().spot.sigma;
        assert_close(sigma / (243.0 / 720.0), uniforms.spot[0], 1e-6);
        assert_close(sigma / (183.0 / 224.0), uniforms.spot[1], 1e-6);
    }
}

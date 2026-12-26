//! The effects of a cathode-ray tube on the picture of the monitor, which are drawn by shaders.
//!
//! The picture of [`Monitor`] gives the voltage of each gun for each dot. The tube turns it into light: each line is
//! drawn by a beam whose spot has a size, the light falls on phosphors through a mask, and it is seen through curved
//! glass, which returns part of it to the screen around bright areas.
//!
//! The deflection also distorts the raster, as pincushion for instance. Data displays of the time allowed the edges of
//! the raster to bow by 1 to 1.25% of its size (Teleray 10 Series, August 1980, a 12" tube of 90°), or any part of the
//! picture to move by 2% of its height (Ball TV-50/90/120, November 1977), either way. Nothing tells how much these
//! monitors kept, or in which direction, so it is left out.
//!
//! Sources:
//! - JB-1201M: the specifications of the PC-8041, which NEC also sold under that name (NEC, "PC-8001B Micro Computer
//!   User's Manual", 1981, p. 5). They are in NEC's "PC-6001A User's Guide", p. 87, and in the manual of the SD426, the
//!   same monitor sold by Scientific-Atlanta, pp. B1-1 to B1-3 (<https://archive.org/details/manualsplus_07010>, 1984).
//! - Product database: NEC's pages with the specifications of the PC-8041 (`d030-1.html`), PC-8042 (`d031-1.html`) and
//!   PC-8043 (`d032-1.html`), which the Wayback Machine has under
//!   <https://support.nec-lavie.jp/support/product/data/spec/dsp/>.
//! - RCA: "RCA Phosphors", TPM-1508A (1961), which gives the decay and the color of standard phosphors.
//! - BT.601: ITU-R Recommendation BT.601-7 (2011), table 2.6.1, which gives the colors of the phosphors of the tubes
//!   of the time for 525-line systems, from SMPTE RP 145.
//! - BT.1886: ITU-R Recommendation BT.1886 (2011), which gives the response of a tube to the voltage of the signal.
//! - Tektronix: C. DeVere, "Circuit Concepts: Cathode-Ray Tubes" (Tektronix, 1967), fig. 11-2, which gives the decay
//!   of P31 from 10 µs to 10 s after a long excitation.
//! - Leverenz: H. W. Leverenz, "An Introduction to Luminescence of Solids" (1950), fig. 138, which gives how the decay
//!   of zinc sulfide phosphors steepens from 10 ms to 10 s.
//! - US 5,825,124: Matsushita, "Cathode-ray tube having activated green and blue phosphors" (1998), table 1, which
//!   gives the light that the phosphors of a color tube still emit 8 and 16 ms after they were last struck.
//! - US 6,605,898: Matsushita, "CRT device with improved resolution" (2003), which relates the size of the spot to the
//!   current of the beam.
//! - Law: R. R. Law, "Contrast in Kinescopes", Proc. IRE, August 1939, pp. 511-524, which models the light that the
//!   glass returns to the screen.
//! - Morrell et al.: A. M. Morrell, H. B. Law, E. G. Ramberg and E. W. Herold, "Color Television Picture Tubes"
//!   (1974), which gives the transmission of the glass and the reflectance of the screen of color tubes.
//! - Compton: K. Compton, "CRT glass—not just sand", Information Display, November 1990, which gives the thickness
//!   and the transmission of the glass of monochrome tubes.

mod renderer;
mod signal;

use egui::{ColorImage, Rect};
use egui_wgpu::{wgpu, CallbackResources, RenderState, ScreenDescriptor};
use hacchi::monitor::Monitor;
use renderer::{AfterglowUniforms, Renderer, ScreenUniforms, SignalUniforms, SpotUniforms};
use serde::{Deserialize, Serialize};
use signal::{Amplifier, Reflection};
use std::sync::{Arc, Mutex};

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

/// The decay of the light of a phosphor after the beam has struck it. The fraction that is left after a time `t` is
/// `level * (t / time)^-exponent * exp(-(t - time) / time_constant)`, as some phosphors decay by a power law and
/// others exponentially (RCA, pp. 13-19). Beyond a later time, the knee, the power law steepens to another exponent,
/// and nothing is left after [`Afterglow::END`].
///
/// The fraction is relative to the light of a phosphor that the beam keeps striking, which is what the eye sees of it.
/// US 5,825,124 gives its afterglow relative to the peak of the light after an excitation, which is longer than that
/// of a point of a raster ("at most 0.5% of the maximum afterglow intensity peak"), and is taken as an upper bound of
/// that fraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Afterglow {
    level: f32,
    /// In seconds.
    time: f32,
    exponent: f32,
    /// In seconds, or infinite for a phosphor that only decays by a power law.
    time_constant: f32,
    /// The time after which the power law steepens, in seconds, or infinite where it does not.
    knee: f32,
    /// The exponent of the power law after the knee.
    tail_exponent: f32,
}

impl Afterglow {
    /// The exponent of the power law of zinc sulfides beyond the last time that US 5,825,124 gives, 16 ms. The
    /// exponents that are fitted to its times, 0.66 and 0.85, would leave light without end, since the light that a
    /// power law leaves over time only converges for exponents above 1. The phosphors that Leverenz gives decay with
    /// exponents of 0.85 to 1.2 from 10 ms to 1 s (fig. 138), the end of the curve of P31 with an exponent of about 1
    /// (RCA, p. 16), and Groner et al. find about 1.3 for P31 ("On the Confounding Effects of Phosphor Persistence in
    /// Oscilloscopic Displays", Vision Research 33, 1993, p. 917). The curves of P31 that Tektronix gives decay with an
    /// exponent of about 1.2 from 8 ms to 100 ms. That exponent, the upper end of the range of Leverenz, is taken.
    const TAIL_EXPONENT: f32 = 1.2;
    /// The time after which nothing is left of the light of a phosphor, in seconds, which no source measures beyond.
    pub const END: f32 = 1.0;

    /// Returns the afterglow of a phosphor that decays by a power law, from the fraction of its light that is left at
    /// two times. Beyond the later one, its decay steepens.
    fn power_law((time, level): (f32, f32), (later_time, later_level): (f32, f32)) -> Self {
        let exponent = (level / later_level).ln() / (later_time / time).ln();
        Self {
            level,
            time,
            exponent,
            time_constant: f32::INFINITY,
            knee: later_time,
            tail_exponent: Self::TAIL_EXPONENT,
        }
    }

    /// Returns the afterglow of a phosphor that decays by a power law of the given exponent, from the fraction of its
    /// light that is left at a given time.
    fn power_law_from((time, level): (f32, f32), exponent: f32) -> Self {
        Self {
            level,
            time,
            exponent,
            time_constant: f32::INFINITY,
            knee: f32::INFINITY,
            tail_exponent: 0.0,
        }
    }

    /// Returns the afterglow of a phosphor that decays exponentially, from the fraction of its light that is left at a
    /// given time.
    fn exponential(time: f32, level: f32) -> Self {
        Self {
            level,
            time,
            exponent: 0.0,
            time_constant: time / -level.ln(),
            knee: f32::INFINITY,
            tail_exponent: 0.0,
        }
    }

    /// Returns the fraction of its light that a phosphor emits a time after it was struck, in seconds. This is the
    /// function of the shaders.
    #[cfg(test)]
    fn remaining(&self, age: f32) -> f32 {
        if age == 0.0 {
            return 1.0;
        }
        if age >= Self::END {
            return 0.0;
        }
        let decay = (age.min(self.knee) / self.time).powf(-self.exponent)
            * (age / self.knee).max(1.0).powf(-self.tail_exponent)
            * (-(age - self.time) / self.time_constant).exp();
        (self.level * decay).min(1.0)
    }
}

/// A phosphor.
#[derive(Clone, Copy)]
pub struct Phosphor {
    /// The chromaticity of its light, in the CIE 1931 space.
    chromaticity: [f32; 2],
    afterglow: Afterglow,
}

impl Phosphor {
    /// Returns the phosphors of a color tube, which make up P22 in red, green and blue. No document gives those of
    /// NEC's monitors. Their colors are those of SMPTE RP 145 (BT.601), which are close to those of the tubes of the
    /// time. Their afterglow is that of the phosphors of US 5,825,124, which are Y2O2S:Eu in red, ZnS:Cu,Al in green
    /// and ZnS:Ag in blue. The red one is gone by 16 ms, which an exponential decay that leaves 0.25% after 8 ms
    /// (1.3 ms to 1/e) accounts for. The others are compounds of zinc sulfide, which decay by a power law (RCA,
    /// p. 13).
    fn p22() -> [Self; 3] {
        [
            Self { chromaticity: [0.630, 0.340], afterglow: Afterglow::exponential(8e-3, 0.0025) },
            Self {
                chromaticity: [0.310, 0.595],
                afterglow: Afterglow::power_law((8e-3, 0.0095), (16e-3, 0.006)),
            },
            Self {
                chromaticity: [0.155, 0.070],
                afterglow: Afterglow::power_law((8e-3, 0.009), (16e-3, 0.005)),
            },
        ]
    }

    /// Returns the green phosphor P31, that of the PC-8041 (JB-1201M). It is ZnS:Cu, and its color is that of RCA
    /// (p. 7).
    ///
    /// RCA only gives the time it takes to fall to 10% after a short excitation, 38 µs. Tektronix gives its decay after
    /// a pulse of 5 ms, which brings it to about its steady light, as it rises to 90% of it in about 500 µs. This is
    /// what is left of a phosphor that the beam stops striking. Read from the figure, it is about 1.3% after 8 ms for a
    /// current of 0.1 µA/cm² and about 0.7% for 10 µA/cm², relative to the light after 10 µs, and it then decays by a
    /// power law whose exponent is about 1.2 up to 100 ms for both. The density of the current of the tube of the
    /// PC-8041 is not known, and 0.9% is taken between them.
    fn p31() -> Self {
        Self {
            chromaticity: [0.245, 0.523],
            afterglow: Afterglow::power_law_from((8e-3, 0.009), Afterglow::TAIL_EXPONENT),
        }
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

/// The kind of the mask of a color tube, which lets the beam of each gun only reach the phosphors of its color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaskKind {
    /// Round holes in front of dots of phosphor, which are arranged in triangles of red, green and blue on rows.
    Dots = 1,
    /// Slots in front of vertical stripes of phosphor, which are offset by half a slot from one triad to the next.
    Slots = 2,
}

/// The mask of a color tube.
#[derive(Clone, Copy)]
pub struct Mask {
    kind: MaskKind,
    /// The pitch in millimeters, which is the distance between two dots of the same color that are next to each other,
    /// or the width of a triad of stripes.
    pitch: f32,
}

impl Mask {
    /// The radius of the dots of phosphor, and the width of the stripes, as a fraction of the space between them and
    /// the next ones. The tubes of the monitors have a black matrix, which fills the rest. No document gives its
    /// proportions, which are chosen.
    const FILL: f32 = 0.8;
    /// The height of a slot, as a fraction of the pitch. The bridge that separates it from the next one takes the
    /// rest. No document gives it either.
    const SLOT_HEIGHT: f32 = 0.9;
    /// The diameter of the beams in the deflection plane, as a fraction of the distance between them. A stripe is as
    /// wide as that distance magnified by q/p, the ratio of the distances from the mask to the screen and to the
    /// deflection plane, and the beam spreads the shadow of an edge of the mask over its diameter times q/p
    /// (Morrell et al., eq. 4.35), so its penumbra is this fraction of the width of a stripe. Guns side by side fill a
    /// neck three times as wide as the distance between them (p. 38), so they are as wide as it, and their beams are
    /// typically 0.3 times as wide as the guns (p. 36). No document gives it for the tubes of the monitors.
    const BEAM: f32 = 0.3;

    /// Returns the fraction of the screen that the phosphors of each color cover.
    fn coverage(&self) -> f32 {
        match self.kind {
            MaskKind::Dots => {
                // The dots of all colors are on a triangular lattice, whose cells have an area of √3 / 2 a², where a
                // is the distance between neighbors, which is the pitch divided by √3.
                let spacing = self.pitch / 3f32.sqrt();
                let radius = Self::FILL * spacing / 2.0;
                std::f32::consts::PI * radius * radius
                    / (3f32.sqrt() / 2.0 * spacing * spacing)
                    / 3.0
            }
            MaskKind::Slots => Self::FILL / 3.0 * Self::SLOT_HEIGHT,
        }
    }

    /// Returns the width of the penumbra of the shadow of an edge of the mask on the screen, in millimeters.
    fn penumbra(&self) -> f32 {
        Self::BEAM * self.pitch / 3.0
    }
}

/// How far the beams of the guns may miss each other, in millimeters, at the center of the screen and at its
/// periphery. The guns are side by side, red on the left and blue on the right, so the beams are taken to miss each
/// other horizontally.
#[derive(Clone, Copy)]
pub struct Convergence {
    center: f32,
    periphery: f32,
}

/// The faceplate of a tube. Its front surface reflects part of the light that the phosphors emit into the glass, which
/// falls on the screen around where it was emitted, and which the screen sends back to the viewer. This is halation,
/// whose model is that of Law (pp. 516-520).
///
/// The phosphors emit light into the glass where they touch it, in all directions, and through the vacuum elsewhere,
/// within the critical angle (eqs. 4-9). Light that the glass returns at a distance `r` from where it was emitted
/// crossed it at an angle `θ` from its normal, where `r = 2ns tan θ` for `n` reflections and a thickness `s`. Beyond
/// the critical angle `θc`, all of the light is reflected, which makes rings that start at `2ns tan θc` (eq. 12). Where
/// it returns, the phosphors that touch the glass take it in and send part of it back, and the rest is reflected again,
/// further away (eqs. 13-15). The glass absorbs light along its path.
///
/// Law leaves the light that is reflected within the critical angle out of these equations, and only estimates its effect
/// on contrast (p. 520). It is included here with Fresnel's equations, as it is all of the halation that is nearer than
/// the first ring.
#[derive(Clone, Copy, PartialEq)]
pub struct Faceplate {
    /// The thickness of the glass at the center of the screen, in millimeters. Compton gives 8.3 mm for the standard
    /// 12" faceplate of monochrome tubes, which is taken for all of these tubes.
    thickness: f32,
    /// The fraction of the light that crosses the glass at the center of the screen that it transmits.
    transmission: f32,
    /// The fraction of the light that the phosphors take in from the glass that the screen sends back into it. The
    /// screen of a color tube without a black matrix reflects 80% of the light that it receives (Morrell et al., fig.
    /// 5.44), which the matrix absorbs where it covers the screen, and the aluminum film behind the phosphors keeps the
    /// rest from being lost (p. 90). That of the green tube is taken to be the same.
    reflectance: f32,
}

impl Faceplate {
    /// The index of refraction of the glass, which Law takes to be "in the neighborhood of 1.5" for the glasses
    /// commonly available (p. 519).
    const INDEX: f32 = 1.5;
    /// The fraction of the glass that the phosphors touch, which Law gives for the screens of his time (p. 519). No
    /// document gives that of later ones.
    const CONTACT: f32 = 0.3;
    /// The fraction of the light that the surface of the glass reflects when it comes from all directions in the
    /// vacuum, which is the mean of [`Self::surface_reflectance`] for them.
    const DIFFUSE_REFLECTANCE: f32 = 0.092;
    /// The reflectance of the phosphors.
    const SCREEN_REFLECTANCE: f32 = 0.8;
    /// The distance from a point of the screen within which the light that it returns is counted, in millimeters,
    /// which covers 98% of that of the color tubes.
    const REACH: f32 = 128.0;
    /// The size of the cells over which the light of the screen is averaged to draw halation, in millimeters. Around the
    /// function keys of N-BASIC, the halation is within 6% of that of cells of 1 mm on 90% of the area with the color
    /// tubes, and within 15% with the green one, whose halation is fainter. Smaller cells take much longer to draw, as
    /// each one adds up the light of all the others.
    pub const CELL: f32 = 4.0;

    /// Returns the faceplate of a tube whose glass transmits the given fraction of light, behind which the phosphors
    /// cover the screen but where the mask has a black matrix.
    fn new(transmission: f32, mask: Option<Mask>) -> Self {
        let phosphors = mask.map_or(1.0, |mask| 3.0 * mask.coverage());
        Self { thickness: 8.3, transmission, reflectance: Self::SCREEN_REFLECTANCE * phosphors }
    }

    /// Returns the fraction of the light in the glass that its surface reflects, from the tangent of the angle of the
    /// light to its normal (Fresnel's equations, for light that is not polarized).
    fn surface_reflectance(tangent: f32) -> f32 {
        let cosine = (1.0 + tangent * tangent).sqrt().recip();
        let refracted_sine = Self::INDEX * tangent * cosine;
        if refracted_sine >= 1.0 {
            return 1.0;
        }
        let refracted_cosine = (1.0 - refracted_sine * refracted_sine).sqrt();
        let perpendicular =
            (Self::INDEX * cosine - refracted_cosine) / (Self::INDEX * cosine + refracted_cosine);
        let parallel =
            (cosine - Self::INDEX * refracted_cosine) / (cosine + Self::INDEX * refracted_cosine);
        (perpendicular * perpendicular + parallel * parallel) / 2.0
    }

    /// Returns the light that the screen sends back to the viewer at a distance from a point that emits light, per
    /// square millimeter, relative to the light of that point that reaches the viewer directly.
    fn halation(&self, distance: f32) -> f32 {
        let squared_index = Self::INDEX * Self::INDEX;
        // The light that the phosphors emit into the glass, relative to what they would emit if they touched all of it.
        // The viewer sees a fraction of it, whether emitted or sent back, so the halation is relative to it.
        let emitted = Self::CONTACT
            + (1.0 - Self::CONTACT) * (1.0 - Self::DIFFUSE_REFLECTANCE) / squared_index;
        let absorption = -self.transmission.ln() / self.thickness;
        let tan_critical = (squared_index - 1.0).sqrt().recip();
        // The reflections whose rings reach that distance, and the next one, whose light is within the critical angle.
        // The light of the ones after it is negligible.
        let orders = (distance / (2.0 * self.thickness * tan_critical)) as i32 + 1;
        let rings: f32 = (1..=orders)
            .map(|order| {
                // A ray returns at a distance `m tan θ`, after a path of `m / cos θ` in the glass. The light of an
                // emitter that follows Lambert's law falls on the screen there with an irradiance of
                // `cos⁴ θ / (π m²)` per unit of light.
                let m = 2.0 * order as f32 * self.thickness;
                let tangent = distance / m;
                let secant = (1.0 + tangent * tangent).sqrt();
                let front = Self::surface_reflectance(tangent);
                // Where the phosphors do not touch the glass, its back surface reflects light as well. The rest of the
                // light goes from the glass to the phosphors, and as much of it from the phosphors to the glass.
                let back = (1.0 - Self::CONTACT) * front;
                (1.0 - back).powi(2)
                    * front.powi(order)
                    * back.powi(order - 1)
                    * (-absorption * m * secant).exp()
                    / (std::f32::consts::PI * m * m * secant.powi(4))
            })
            .sum();
        rings * self.reflectance / emitted
    }

    /// Returns the light that each cell of a grid sends back to the viewer at the cell at the center of the grid,
    /// relative to its own light, row by row, and the number of cells on each side of the center.
    pub fn kernel(&self, cell: [f32; 2]) -> (Vec<f32>, [usize; 2]) {
        const SUBDIVISIONS: usize = 8;
        let radius = cell.map(|size| (Self::REACH / size).ceil() as usize);
        let [width, height] = radius.map(|radius| 2 * radius + 1);
        let area = cell[0] * cell[1] / (SUBDIVISIONS * SUBDIVISIONS) as f32;
        let weights = (0..width * height)
            .map(|index| {
                let offset = [index % width, index / width];
                let center: [f32; 2] = std::array::from_fn(|axis| {
                    (offset[axis] as f32 - radius[axis] as f32) * cell[axis]
                });
                // The light is integrated over the area of the cell, as it changes sharply where the rings start.
                (0..SUBDIVISIONS * SUBDIVISIONS)
                    .map(|sample| {
                        let fraction = [sample % SUBDIVISIONS, sample / SUBDIVISIONS]
                            .map(|position| (position as f32 + 0.5) / SUBDIVISIONS as f32 - 0.5);
                        let x = center[0] + fraction[0] * cell[0];
                        let y = center[1] + fraction[1] * cell[1];
                        let distance = x.hypot(y);
                        if distance > Self::REACH {
                            0.0
                        } else {
                            self.halation(distance) * area
                        }
                    })
                    .sum()
            })
            .collect();
        (weights, radius)
    }
}

/// A monitor: its tube, and the circuits that drive it.
#[derive(Clone, Copy)]
pub struct Tube {
    /// The width of a dot and the distance between two lines on the screen, in millimeters.
    dot: [f32; 2],
    /// The radius of the faceplate, which is a sphere, in millimeters. No document gives that of NEC's monitors. The
    /// standard one at the time was about 1.63 times the diagonal of the tube (US 4,887,001), which is 12".
    radius: f32,
    /// The exponent of the power law that turns the voltage of a gun into the light of the phosphors. BT.1886 gives
    /// 2.4 as a satisfactory match to the tubes that it replaces.
    gamma: f32,
    spot: Spot,
    phosphors: [Phosphor; 3],
    mask: Option<Mask>,
    convergence: Option<Convergence>,
    faceplate: Faceplate,
    amplifier: Amplifier,
}

impl Tube {
    const RADIUS: f32 = 1.63 * 12.0 * 25.4;
    /// The fraction of the light that the glass of the color tubes transmits. Tubes with a black matrix had evolved to
    /// about 85% by 1973, "the highest value it is practical to get without objectionable tint" (Morrell et al., p.
    /// 121). That of NEC's monitors is not known, and they have no filter (NEC's product database).
    const COLOR_TRANSMISSION: f32 = 0.85;

    /// The PC-8041, NEC's green monitor, which takes the monochrome output. NEC gives an area of 210x150 mm (product
    /// database), which is that of 640x200 dots. This agrees with the 231x175 mm of the JB-1201M, which display 48.0 µs
    /// by 14.61 ms of the signal, or 687 dots by 233 lines. A single gun lights all of its phosphor. The glass of 12"
    /// monochrome tubes was tinted, as that of the M31-330 of Philips, a tube of 90° for data displays with the same
    /// phosphor, which transmits about 50% of the light ("Monitor tubes M31-330 series", March 1978, p. 2), and as
    /// Compton's standard tint, which transmits 42% through 10.16 mm, or 49% through 8.3 mm.
    fn pc8041() -> Self {
        Self {
            dot: [210.0 / 640.0, 150.0 / 200.0],
            radius: Self::RADIUS,
            gamma: 2.4,
            spot: Spot::from_resolution(210.0, 640.0),
            phosphors: [Phosphor::p31(); 3],
            mask: None,
            convergence: None,
            faceplate: Faceplate::new(0.5, None),
            amplifier: Amplifier::PC8041,
        }
    }

    /// The PC-8042, which displays 340 dots across a screen of the same size as that of the PC-8043, with a mask of
    /// 0.63 mm (product database). The type of its mask is that of its successor, the PC-8048K, which has slots
    /// (NEC, 月刊ASCII, September 1982, p. 22). Nothing is known of its guns, which are taken to be those of the
    /// PC-8043.
    fn pc8042() -> Self {
        let mask = Mask { kind: MaskKind::Slots, pitch: 0.63 };
        Self {
            spot: Spot::from_resolution(243.0, 340.0),
            mask: Some(mask),
            faceplate: Faceplate::new(Self::COLOR_TRANSMISSION, Some(mask)),
            amplifier: Amplifier::PC8042,
            ..Self::pc8043()
        }
    }

    /// The PC-8043, which displays 680 dots by 230 lines on its screen of 243x183 mm, with a mask of 0.31 mm (product
    /// database). A photograph in an advertisement agrees with this, as it shows about 690 dots by 240 lines between
    /// the edges of the screen (月刊ASCII, October 1980, p. 23). The text on that screen says "PRECISION IN-LINE
    /// ELECTRON GUN", so its guns are side by side. The type of its mask is that of its successor, the PC-8049K, which
    /// has dots (NEC, 月刊ASCII, September 1982, p. 23). Its beams miss each other by 0.5 mm at most at the
    /// center of the screen, and by 1 mm at its periphery, which is what NEC gives for the PC-8049 (NEC's product
    /// database).
    fn pc8043() -> Self {
        let mask = Mask { kind: MaskKind::Dots, pitch: 0.31 };
        Self {
            dot: [243.0 / 680.0, 183.0 / 230.0],
            radius: Self::RADIUS,
            gamma: 2.4,
            spot: Spot::from_resolution(243.0, 680.0),
            phosphors: Phosphor::p22(),
            mask: Some(mask),
            convergence: Some(Convergence { center: 0.5, periphery: 1.0 }),
            faceplate: Faceplate::new(Self::COLOR_TRANSMISSION, Some(mask)),
            amplifier: Amplifier::PC8043,
        }
    }

    /// Returns the tube of the given monitor.
    pub fn new(model: Model) -> Self {
        match model {
            Model::Pc8041 => Self::pc8041(),
            Model::Pc8042 => Self::pc8042(),
            Model::Pc8043 => Self::pc8043(),
        }
    }

    /// Returns the size of the picture of [`Monitor`] on the screen, in millimeters.
    fn size(&self) -> [f32; 2] {
        [self.dot[0] * Monitor::WIDTH as f32, self.dot[1] * Monitor::HEIGHT as f32]
    }
}

/// The distance from the eye of the viewer to the screen, in millimeters. DIN 66234 asks for a distance that can be set
/// between 450 and 600 mm, and sizes characters for 500 mm, as their smallest height of 18 minutes of arc is 2.6 mm (H.
/// Koch, "German standards for display work stations", Displays, July 1984, pp. 132-133). ISO 9241-3 (1992) asks for
/// 400 mm at least.
const VIEWING_DISTANCE: f32 = 500.0;

/// Returns the position on the glass that is seen through a point of the plane that touches the faceplate at its
/// center, in millimeters, for a viewer who looks at that center. This is the function of the shader that draws the
/// screen.
fn glass_position(point: [f32; 2], radius: f32) -> [f32; 2] {
    let distance = VIEWING_DISTANCE;
    let a = point[0] * point[0] + point[1] * point[1] + distance * distance;
    let b = -2.0 * distance * (distance + radius);
    let c = distance * (distance + 2.0 * radius);
    let t = (-b - (b * b - 4.0 * a * c).sqrt()) / (2.0 * a);
    let z = distance * (1.0 - t);
    point.map(|coordinate| radius * (t * coordinate).atan2(z + radius))
}

/// Returns the distances from the center of the plane that touches the faceplate at which the edges of the picture
/// are seen.
fn edges(size: [f32; 2], radius: f32) -> [f32; 2] {
    std::array::from_fn(|axis| {
        // The position on the glass grows with that on the plane, so it is found by bisection.
        let (mut low, mut high) = (0.0, size[axis] / 2.0);
        for _ in 0..40 {
            let middle = (low + high) / 2.0;
            let mut point = [0.0; 2];
            point[axis] = middle;
            if glass_position(point, radius)[axis] < size[axis] / 2.0 {
                low = middle;
            } else {
                high = middle;
            }
        }
        (low + high) / 2.0
    })
}

/// Returns the XYZ coordinates of a chromaticity, for a luminance of 1.
fn xyz([x, y]: [f32; 2]) -> [f32; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// The matrix that converts XYZ coordinates to linear sRGB values, by rows (IEC 61966-2-1).
const SRGB_FROM_XYZ: [[f32; 3]; 3] =
    [[3.2406, -1.5372, -0.4986], [-0.9689, 1.8758, 0.0415], [0.0557, -0.2040, 1.0570]];

fn multiply(matrix: &[[f32; 3]; 3], vector: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row.iter().zip(vector).map(|(a, b)| a * b).sum())
}

/// Returns the color that the light of each phosphor has on the host, in linear sRGB values, as the columns of a
/// matrix. The guns of a color tube are balanced so that they make white together, which is that of sRGB, D65. That
/// of NEC's monitors is not known, and Japanese studio monitors had one of 9300 K (ITU-R BT.470-6, annex 2). A single
/// phosphor has its color, as bright as the host can display it in SDR.
fn phosphor_colors(phosphors: &[Phosphor; 3]) -> [[f32; 3]; 3] {
    let columns = phosphors.map(|phosphor| multiply(&SRGB_FROM_XYZ, xyz(phosphor.chromaticity)));
    if phosphors.iter().all(|phosphor| phosphor.chromaticity == phosphors[0].chromaticity) {
        // The three channels of a monochrome picture carry the same light, which each one brings a third of.
        let peak = columns[0].into_iter().fold(0.0, f32::max);
        return [columns[0].map(|value| value / peak / 3.0); 3];
    }

    // The intensity of each phosphor in white solves columns × intensities = (1, 1, 1), by Cramer's rule.
    let determinant = |[a, b, c]: [[f32; 3]; 3]| {
        a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
            + c[0] * (a[1] * b[2] - a[2] * b[1])
    };
    let whole = determinant(columns);
    std::array::from_fn(|index| {
        let mut replaced = columns;
        replaced[index] = [1.0; 3];
        let intensity = determinant(replaced) / whole;
        columns[index].map(|value| value * intensity)
    })
}

/// The values that the shaders are given to draw a frame.
#[derive(Clone, Copy)]
pub struct Uniforms {
    gamma: f32,
    /// The standard deviation of the spot in dots and in lines.
    spot: [f32; 2],
    blooming: f32,
    afterglow: [Afterglow; 3],
    /// The colors of the phosphors, as the columns of a matrix.
    phosphors: [[f32; 3]; 3],
    glass: [f32; 2],
    edges: [f32; 2],
    /// The radius of the faceplate.
    radius: f32,
    /// The kind of mask, or 0 for none, its pitch, the fraction of the screen that each color covers, and the width of
    /// the penumbra of its shadows.
    mask: (i32, f32, f32, f32),
    /// The offset of the beam of each gun, in millimeters, at the center of the screen and at its corners.
    offsets: [[[f32; 2]; 3]; 2],
    /// The faceplate whose halation is drawn.
    halation: Faceplate,
    /// The natural frequency of the video amplifiers in radians per dot, and their damping ratio.
    amplifier: [f32; 2],
    /// The standard deviation of the noise of the signal.
    noise: f32,
    /// Whether the tube has a single gun.
    is_monochrome: bool,
    reflection: Reflection,
}

impl Uniforms {
    /// An age beyond which nothing is left of the light of a phosphor, in seconds.
    const LONG_AGO: f32 = 1000.0;

    /// Returns the values that draw the picture of a tube with all of its effects.
    fn new(tube: &Tube) -> Self {
        let [dot_width, line_height] = tube.dot;
        let size = tube.size();
        // The red beam is on the left of the green one, and the blue one on its right.
        let offsets = match tube.convergence {
            Some(convergence) => [convergence.center, convergence.periphery]
                .map(|distance| [[-distance / 2.0, 0.0], [0.0; 2], [distance / 2.0, 0.0]]),
            None => [[[0.0; 2]; 3]; 2],
        };
        Self {
            gamma: tube.gamma,
            spot: [tube.spot.sigma / dot_width, tube.spot.sigma / line_height],
            blooming: tube.spot.blooming,
            afterglow: tube.phosphors.map(|phosphor| phosphor.afterglow),
            phosphors: phosphor_colors(&tube.phosphors),
            glass: size,
            edges: edges(size, tube.radius),
            radius: tube.radius,
            mask: match tube.mask {
                Some(mask) => (mask.kind as i32, mask.pitch, mask.coverage(), mask.penumbra()),
                None => (0, 1.0, 1.0, 0.0),
            },
            offsets,
            halation: tube.faceplate,
            amplifier: [tube.amplifier.natural_frequency(), tube.amplifier.damping()],
            noise: signal::NOISE,
            is_monochrome: tube.mask.is_none(),
            reflection: Reflection::default(),
        }
    }

    /// Returns the afterglow of the phosphors, which several shaders need.
    fn afterglow(&self) -> AfterglowUniforms {
        let values = |value: fn(&Afterglow) -> f32| self.afterglow.each_ref().map(value);
        let padded = |value| {
            let [red, green, blue] = values(value);
            [red, green, blue, 0.0]
        };
        AfterglowUniforms {
            level: padded(|afterglow| afterglow.level),
            time: padded(|afterglow| afterglow.time),
            exponent: padded(|afterglow| afterglow.exponent),
            rate: padded(|afterglow| afterglow.time_constant.recip()),
            // The shaders take the largest number of single precision for a knee that is infinite.
            knee: padded(|afterglow| afterglow.knee.min(f32::MAX)),
            tail: values(|afterglow| afterglow.tail_exponent),
            end: Afterglow::END,
        }
    }

    /// Returns the uniforms of the shader that turns the signal into light, for a frame of the given number that is
    /// drawn some time after the last one, in seconds.
    fn signal(&self, elapsed: f32, frame: u32) -> SignalUniforms {
        SignalUniforms {
            afterglow: self.afterglow(),
            elapsed,
            gamma: self.gamma,
            natural_frequency: self.amplifier[0],
            damping: self.amplifier[1],
            noise: self.noise,
            monochrome: self.is_monochrome.into(),
            reflection_delay: self.reflection.delay,
            reflection_level: self.reflection.level,
            frame,
            samples: renderer::SAMPLES as i32,
            padding: Default::default(),
        }
    }

    /// Returns the uniforms of the shader that spreads the light horizontally.
    fn spot(&self) -> SpotUniforms {
        SpotUniforms {
            afterglow: self.afterglow(),
            sigma: self.spot[0] * renderer::SAMPLES as f32,
            blooming: self.blooming,
            padding: Default::default(),
        }
    }

    /// Returns the uniforms of the shader that draws the screen in the given area of a window of the given height, in
    /// pixels, with the fraction of the light of a large area that the halation adds to it.
    fn screen(&self, area: Rect, height: f32, halation_total: f32) -> ScreenUniforms {
        let [center, corner] = self.offsets;
        ScreenUniforms {
            samples: renderer::SAMPLES as i32,
            height,
            origin: [area.min.x, height - area.max.y],
            size: area.size().into(),
            glass: self.glass,
            edges: self.edges,
            radius: self.radius,
            distance: VIEWING_DISTANCE,
            sigma: self.spot[1],
            blooming: self.blooming,
            converged: (self.offsets == [[[0.0; 2]; 3]; 2]).into(),
            offsets_padding: 0,
            offsets: std::array::from_fn(|gun| {
                [center[gun][0], center[gun][1], corner[gun][0], corner[gun][1]]
            }),
            mask: self.mask.0,
            pitch: self.mask.1,
            coverage: self.mask.2,
            fill: Mask::FILL,
            slot_height: Mask::SLOT_HEIGHT,
            penumbra: self.mask.3,
            halation_total,
            white: (1.0 + self.reflection.level).powf(self.gamma),
            phosphors: self.phosphors.map(|[red, green, blue]| [red, green, blue, 0.0]),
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
    /// Prepares the shaders with the graphics card that draws the interface, if there is one and it supports them.
    pub fn new(state: Option<&RenderState>, monitor: Option<Model>) -> Self {
        let renderer = state
            .ok_or_else(|| "The interface does not use wgpu.".to_string())
            .and_then(|state| Renderer::new(state, Monitor::WIDTH, Monitor::HEIGHT))
            .map(|renderer| Arc::new(Mutex::new(renderer)));
        Self { monitor, renderer }
    }

    /// Replaces the picture that the tube displays, whose colors are the voltages of the guns.
    pub fn set_picture(&self, picture: Arc<ColorImage>) {
        // The lock is poisoned if the graphics device was lost while the main thread drew a frame.
        let renderer = self.renderer.as_ref().ok().and_then(|renderer| renderer.lock().ok());
        if let Some(mut renderer) = renderer {
            renderer.set_picture(picture);
        }
    }

    /// Returns what draws the picture through the tube of the monitor, in the given area, if a monitor is emulated.
    pub fn callback(&self, rect: Rect) -> Option<egui::PaintCallback> {
        let renderer = self.renderer.clone().ok()?;
        let uniforms = Uniforms::new(&Tube::new(self.monitor?));
        let callback = Callback { renderer, uniforms, rect };
        Some(egui_wgpu::Callback::new_paint_callback(rect, callback))
    }

    /// Draws the picture through the tube of the monitor, if one is emulated. Returns false if it is left to the
    /// caller to display it as it is.
    pub fn paint(&self, painter: &egui::Painter, rect: Rect) -> bool {
        let callback = self.callback(rect);
        callback.map(|callback| painter.add(callback)).is_some()
    }
}

/// Draws a frame in an area of the interface.
struct Callback {
    renderer: Arc<Mutex<Renderer>>,
    uniforms: Uniforms,
    rect: Rect,
}

impl egui_wgpu::CallbackTrait for Callback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        window: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let mut renderer = self.renderer.lock().unwrap();
        renderer.prepare(encoder, window, self.rect, &self.uniforms, resources.get());
        vec![]
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &CallbackResources,
    ) {
        self.renderer.lock().unwrap().paint(pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{create_target, tests::create_state};
    use crate::hdr::PictureTarget;

    fn assert_close(expected: f32, actual: f32, tolerance: f32) {
        assert!((expected - actual).abs() <= tolerance, "expected {expected}, got {actual}");
    }

    /// The phosphors of US 5,825,124 have the afterglow that it gives at 8 and 16 ms, and the red one has almost none
    /// left after a frame.
    #[test]
    fn afterglow() {
        let [red, green, blue] = Phosphor::p22().map(|phosphor| phosphor.afterglow);
        assert_close(0.0025, red.remaining(8e-3), 1e-6);
        assert!(red.remaining(1.0 / 60.0) < 1e-5);
        for (afterglow, at_8, at_16) in [(green, 0.0095, 0.006), (blue, 0.009, 0.005)] {
            assert_close(at_8, afterglow.remaining(8e-3), 1e-6);
            assert_close(at_16, afterglow.remaining(16e-3), 1e-6);
            // Beyond 16 ms, the light decays with an exponent of 1.2, until nothing is left after 1 s.
            assert_close(at_16 * (100.0f32 / 16.0).powf(-1.2), afterglow.remaining(0.1), 1e-7);
            assert_eq!(0.0, afterglow.remaining(1.0));
        }

        // P31 decays with the exponent of the tails of zinc sulfides from 8 ms, as Tektronix measures it.
        let p31 = Phosphor::p31().afterglow;
        assert_close(0.009, p31.remaining(8e-3), 1e-7);
        assert_close(0.009 * (1000.0f32 / 60.0 / 8.0).powf(-1.2), p31.remaining(1.0 / 60.0), 1e-7);
        assert!((p31.remaining(1.0 / 60.0) - 0.0037).abs() < 1e-4, "{}", p31.remaining(1.0 / 60.0));
        // A phosphor that has just been struck emits all of its light.
        assert_eq!(1.0, green.remaining(0.0));
        assert_eq!(1.0, green.remaining(1e-9));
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

    /// Each color covers less than a third of the screen.
    #[test]
    fn mask_coverage() {
        let dots = Mask { kind: MaskKind::Dots, pitch: 0.31 };
        // Dots of a diameter of 0.8 times the space between them, on a triangular lattice.
        assert_close(
            std::f32::consts::PI * 0.16 / (3f32.sqrt() / 2.0) / 3.0,
            dots.coverage(),
            1e-6,
        );
        assert!(dots.coverage() < 1.0 / 3.0);
        let slots = Mask { kind: MaskKind::Slots, pitch: 0.63 };
        assert_close(0.8 / 3.0 * 0.9, slots.coverage(), 1e-6);
    }

    /// The glass is behind the plane that touches it at its center, and further from the center along its surface
    /// than the point of the plane that it is seen through.
    #[test]
    fn glass() {
        assert_eq!([0.0, 0.0], glass_position([0.0, 0.0], Tube::RADIUS));
        for point in [[50.0, 0.0], [0.0, 50.0], [100.0, 80.0]] {
            let position = glass_position(point, Tube::RADIUS);
            assert!(position[0] >= point[0] && position[1] >= point[1], "{position:?}");
        }
        // A faceplate that is almost flat is almost the plane.
        let position = glass_position([100.0, 80.0], 1e6);
        assert_close(100.0, position[0], 0.01);
        assert_close(80.0, position[1], 0.01);

        // The edges of the picture are seen where they are on the glass.
        let size = Tube::pc8043().size();
        let [width, height] = edges(size, Tube::RADIUS);
        assert!(width < size[0] / 2.0 && height < size[1] / 2.0);
        assert_close(size[0] / 2.0, glass_position([width, 0.0], Tube::RADIUS)[0], 1e-3);
        assert_close(size[1] / 2.0, glass_position([0.0, height], Tube::RADIUS)[1], 1e-3);
    }

    /// The phosphors of a color tube make white together, and those of SMPTE RP 145 are close to the primaries of
    /// sRGB. The phosphor of a green tube is as bright as the host can display it.
    #[test]
    fn colors() {
        let columns = phosphor_colors(&Phosphor::p22());
        for row in 0..3 {
            assert_close(1.0, columns.iter().map(|column| column[row]).sum(), 1e-4);
        }
        // The matrix that converts SMPTE C to sRGB, from its standard construction.
        let expected =
            [[0.9395, 0.0178, -0.0016], [0.0502, 0.9658, -0.0044], [0.0103, 0.0164, 1.0060]];
        for (column, expected) in columns.iter().zip(expected) {
            for (value, expected) in column.iter().zip(expected) {
                assert_close(expected, *value, 2e-3);
            }
        }

        let green = phosphor_colors(&[Phosphor::p31(); 3]);
        let total: [f32; 3] =
            std::array::from_fn(|row| green.iter().map(|column| column[row]).sum());
        assert_close(1.0, total[1], 1e-6);
        assert!(total[0] < 0.5 && total[2] < 0.6, "{total:?}");
    }

    /// At half of its peak, the spot is as wide as a dot, or as two on the PC-8042, which is made for 40 columns.
    #[test]
    fn spot_size() {
        for (tube, width) in [(Tube::pc8041(), 1.0), (Tube::pc8042(), 2.0), (Tube::pc8043(), 1.0)] {
            let [horizontal, vertical] = Uniforms::new(&tube).spot;
            assert_close(width, 2.0 * (2.0 * 2f32.ln()).sqrt() * horizontal, 1e-5);
            assert_close(tube.spot.sigma / tube.dot[1], vertical, 1e-6);
        }
    }

    /// The dots of the PC-8041 have the size that NEC gives for the JB-1201M, within 3%. It displays 48.0 µs (687 dots)
    /// by 14.61 ms (233.5 lines) on 231x175 mm.
    #[test]
    fn dot_size() {
        let [width, height] = Tube::pc8041().dot;
        assert_close(231.0 / 687.0, width, 0.03 * width);
        assert_close(175.0 / 233.5, height, 0.03 * height);
    }

    /// The beams of the outer guns miss the green one by half of the allowed distance each.
    #[test]
    fn convergence() {
        let uniforms = Uniforms::new(&Tube::pc8043());
        assert_eq!([[-0.25, 0.0], [0.0, 0.0], [0.25, 0.0]], uniforms.offsets[0]);
        assert_eq!([[-0.5, 0.0], [0.0, 0.0], [0.5, 0.0]], uniforms.offsets[1]);

        // The green monitor has a single gun.
        let uniforms = Uniforms::new(&Tube::new(Model::Pc8041));
        assert_eq!([[[0.0; 2]; 3]; 2], uniforms.offsets);
    }

    /// The shaders compile, and take the uniforms and the textures that they are given.
    #[test]
    fn shaders() {
        let state = create_state();
        let mut renderer = Renderer::new(&state, Monitor::WIDTH, Monitor::HEIGHT).unwrap();
        let size = [Monitor::WIDTH, Monitor::HEIGHT];
        renderer.set_picture(Arc::new(ColorImage::filled(size, egui::Color32::WHITE)));
        let window = ScreenDescriptor { size_in_pixels: [800, 600], pixels_per_point: 1.0 };
        let area = Rect::from_min_size(egui::pos2(40.0, 30.0), egui::vec2(720.0, 540.0));
        for model in Model::ALL {
            let mut encoder = state.device.create_command_encoder(&Default::default());
            let uniforms = Uniforms::new(&Tube::new(model));
            renderer.prepare(&mut encoder, &window, area, &uniforms, None);
            state.queue.submit([encoder.finish()]);
        }
    }

    /// The first frame in HDR panics if the graphics device is lost, as its shader cannot be compiled. The machine can
    /// still replace the picture.
    #[test]
    fn lost_graphics_device() {
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let state = create_state();
        let crt = Crt::new(Some(&state), Some(Model::ALL[0]));
        let target = PictureTarget(create_target(&state.device, [640, 400]));
        state.device.destroy();
        let draw = AssertUnwindSafe(|| {
            let mut encoder = state.device.create_command_encoder(&Default::default());
            let window = ScreenDescriptor { size_in_pixels: [640, 400], pixels_per_point: 1.0 };
            let area = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0));
            let uniforms = Uniforms::new(&Tube::new(Model::ALL[0]));
            let mut renderer = crt.renderer.as_ref().unwrap().lock().unwrap();
            renderer.prepare(&mut encoder, &window, area, &uniforms, Some(&target));
        });
        assert!(catch_unwind(draw).is_err());
        let size = [Monitor::WIDTH, Monitor::HEIGHT];
        crt.set_picture(Arc::new(ColorImage::filled(size, egui::Color32::WHITE)));
    }

    /// Returns the light that a faceplate returns over the whole screen, relative to that of a point, by integrating
    /// over rings of the given width up to a distance.
    fn halation_total(faceplate: &Faceplate, reach: f32, width: f32) -> f32 {
        (0..(reach / width) as usize)
            .map(|ring| {
                let distance = (ring as f32 + 0.5) * width;
                2.0 * std::f32::consts::PI * distance * faceplate.halation(distance) * width
            })
            .sum()
    }

    /// The reflectance is 4% at normal incidence for an index of 1.5, and complete beyond the critical angle of 41.8°.
    #[test]
    fn surface_reflectance() {
        let reflectance = |angle: f32| Faceplate::surface_reflectance(angle.to_radians().tan());
        assert_close(0.04, reflectance(0.0), 1e-4);
        assert!(reflectance(41.7) < 1.0);
        assert_eq!(1.0, reflectance(41.9));

        // Light from all directions in the vacuum fills the cone within the critical angle once it is in the glass, in
        // proportion to the square of the sine of the angle.
        const STEPS: usize = 100_000;
        let mean: f32 = (0..STEPS)
            .map(|step| {
                let squared_sine = (step as f32 + 0.5) / STEPS as f32 / Faceplate::INDEX.powi(2);
                Faceplate::surface_reflectance((squared_sine / (1.0 - squared_sine)).sqrt())
            })
            .sum::<f32>()
            / STEPS as f32;
        assert_close(Faceplate::DIFFUSE_REFLECTANCE, mean, 1e-3);
    }

    /// Law measures the light next to a bright area of 11 by 17 cm on a screen that is 1 cm thick, absorbs 2% of the
    /// light, touches 30% of the glass and transmits 30% of its light (figs. 13 and 14).
    #[test]
    fn law() {
        // The distances in centimeters from the edge of the area, and the light there relative to that of the area.
        const MEASUREMENTS: [(f32, f32); 12] = [
            (0.0, 0.074),
            (0.55, 0.057),
            (1.1, 0.048),
            (1.55, 0.041),
            (1.75, 0.0335),
            (2.35, 0.027),
            (3.25, 0.020),
            (3.75, 0.0155),
            (4.7, 0.012),
            (5.25, 0.0105),
            (6.7, 0.008),
            (7.3, 0.0075),
        ];
        let faceplate = Faceplate { thickness: 10.0, transmission: 0.98, reflectance: 0.7 };
        for (distance, measured) in MEASUREMENTS {
            let light: f32 = (0..110)
                .flat_map(|y| (0..170).map(move |x| [x, y]))
                .map(|[x, y]| {
                    let x = x as f32 + 0.5 + 10.0 * distance;
                    let y = y as f32 + 0.5 - 55.0;
                    faceplate.halation(x.hypot(y))
                })
                .sum();
            assert!((0.75..1.25).contains(&(light / measured)), "{distance} cm: {light}");
        }
    }

    /// The kernel of a color tube gives about 5% of the light of a large area to the areas around it, most of what the
    /// faceplate returns, and the green tube, whose glass absorbs more, returns much less.
    #[test]
    fn kernel() {
        let faceplate = Tube::pc8043().faceplate;
        let (weights, [x, y]) = faceplate.kernel([Faceplate::CELL; 2]);
        assert_eq!((2 * x + 1) * (2 * y + 1), weights.len());
        let total: f32 = weights.iter().sum();
        let returned = halation_total(&faceplate, 1500.0, 0.05);
        assert_close(0.048, returned, 1e-3);
        assert!(total < returned && total > 0.97 * returned, "{total} {returned}");

        let green = halation_total(&Tube::pc8041().faceplate, 1500.0, 0.05);
        assert!(green < returned / 3.0, "{green}");
    }
}

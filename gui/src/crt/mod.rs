//! The effects of a cathode-ray tube on the picture of the monitor, which are drawn by shaders.
//!
//! The picture of [`Monitor`] gives the voltage of each gun for each dot. The tube turns it into light: each line is
//! drawn by a beam whose spot has a size, the light falls on phosphors through a mask, and it is seen through curved
//! glass, which returns part of it to the screen around bright areas.
//!
//! Two errors of the deflection are left out, since they vary from one monitor to another and only their limits are
//! known:
//! - The raster is distorted, as pincushion for instance. Data displays of the time allowed its edges to bow by 1 to
//!   1.25% of its size (Teleray 10 Series, August 1980, a 12" tube of 90°), or any part of the picture to move by 2% of
//!   its height (Ball TV-50/90/120, November 1977), either way.
//! - The beams of the three guns of a color tube miss each other. NEC allows 0.5 mm at the center of the screen and
//!   1 mm at its periphery for the PC-8049, the successor of the PC-8043 (product database). The photograph of a
//!   monitor in an advertisement for the PC-8042 and the PC-8043 shows much less, as red, green and blue match within
//!   about 0.1 mm (月刊ASCII, October 1980, p. 23).
//!
//! Sources:
//! - JB-1201M: the specifications of the PC-8041, which NEC also sold under that name (NEC, "PC-8001B Micro Computer
//!   User's Manual", 1981, p. 5). They are in NEC's "PC-6001A User's Guide", p. 87, and in the manual of the SD426, the
//!   same monitor sold by Scientific-Atlanta, pp. B1-1 to B1-3 (<https://archive.org/details/manualsplus_07010>, 1984).
//! - Product database: NEC's pages with the specifications of the PC-8041 (`d030-1.html`), PC-8042 (`d031-1.html`),
//!   PC-8043 (`d032-1.html`) and PC-8049 (`d038-1.html`), which the Wayback Machine has under
//!   <https://support.nec-lavie.jp/support/product/data/spec/dsp/>.
//! - JC-1203DHE: NEC, "JC-1203DHE Service Manual" (<https://archive.org/details/manual_JC1203DEH_SM_NEC_EN>), which
//!   describes the circuits and the tube of a later color monitor, with the size and the weight of the PC-8043.
//! - RCA: "RCA Phosphors", TPM-1508A (1961), which gives the decay and the color of standard phosphors.
//! - BT.601: ITU-R Recommendation BT.601-7 (2011), table 2.6.1, which gives the colors of the phosphors of the tubes
//!   of the time for 525-line systems, from SMPTE RP 145.
//! - BT.1886: ITU-R Recommendation BT.1886 (2011), which gives the response of a tube to the voltage of the signal.
//! - Tektronix: C. DeVere, "Circuit Concepts: Cathode-Ray Tubes" (Tektronix, 1967), fig. 11-2, which gives the decay
//!   of P31 after a long excitation, from 10 µs to between 0.3 and 2 s.
//! - Leverenz: H. W. Leverenz, "An Introduction to Luminescence of Solids" (1950), fig. 138, which gives the exponent
//!   of the decay of zinc sulfide and zinc cadmium sulfide screens from 3 ms to 10 s.
//! - US 5,825,124: Matsushita, "Cathode-ray tube having activated green and blue phosphors" (1998), table 1, which
//!   gives the time after which 1% of the light of the phosphors of a color tube is left, and what is left of it 8 and
//!   16 ms after they were last struck.
//! - US 6,605,898: Matsushita, "CRT device with improved resolution" (2003), which relates the size of the spot to the
//!   current of the beam.
//! - Law: R. R. Law, "Contrast in Kinescopes", Proc. IRE, August 1939, pp. 511-524, which models the light that the
//!   glass returns to the screen.
//! - Morrell et al.: A. M. Morrell, H. B. Law, E. G. Ramberg and E. W. Herold, "Color Television Picture Tubes"
//!   (1974), which gives the transmission of the glass, the proportions of the black matrix and the reflectance of the
//!   screen of color tubes.
//! - Compton: K. Compton, "CRT glass—not just sand", Information Display, November 1990, which gives the thickness
//!   and the transmission of the glass of monochrome tubes.

mod renderer;
mod signal;

use egui::{ColorImage, Rect};
use egui_wgpu::{wgpu, CallbackResources, RenderState, ScreenDescriptor};
use hacchi::monitor::{Monitor, ScanRate};
use renderer::{AfterglowUniforms, Renderer, ScreenUniforms, SignalUniforms, SpotUniforms};
use serde::{Deserialize, Serialize};
use signal::Amplifier;
use std::sync::{Arc, Mutex};

/// The monitors that NEC sold with the PC-8001, all of which have a 12" tube (NEC, 月刊マイコン, October 1979, p. 2).
/// The green one takes the monochrome video output, which is composite, and the color ones take the color output,
/// which is separate digital RGB, and nothing else (product database).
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
/// US 5,825,124 gives its afterglow relative to the peak of the light after an excitation whose length it does not
/// give, but which only takes about 0.2 ms to bring the light to that peak (fig. 1). A longer excitation leaves more
/// light, as that of P31 does (see [`Phosphor::p31`]), so the actual fraction may be larger than that of the patent.
#[derive(Clone, Copy)]
struct Afterglow {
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
    /// power law leaves over time only converges for exponents above 1. The screens that Leverenz gives decay with
    /// exponents of 0.8 to 1.25 from 10 ms to 1 s (fig. 138), the end of the curve of P31 with an exponent of about 1
    /// (RCA, p. 16), and Groner et al. find about 1.3 for P31 ("On the Confounding Effects of Phosphor Persistence in
    /// Oscilloscopic Displays", Vision Research 33, 1993, p. 917). The curves of P31 that Tektronix gives decay with an
    /// exponent of about 1.2 from 8 ms to 100 ms, which is taken for all of them.
    const TAIL_EXPONENT: f32 = 1.2;
    /// The time after which nothing is left of the light of a phosphor, in seconds. Less than 0.005% of it is left by
    /// then, a seventh of the first step above black of sRGB with 8 bits per channel.
    const END: f32 = 1.0;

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

    /// Returns the afterglow of a phosphor that decays exponentially, from the fraction of its light that is left at
    /// two times.
    fn exponential((time, level): (f32, f32), (later_time, later_level): (f32, f32)) -> Self {
        Self {
            level,
            time,
            exponent: 0.0,
            time_constant: (later_time - time) / (level / later_level).ln(),
            knee: f32::INFINITY,
            tail_exponent: 0.0,
        }
    }
}

/// A phosphor.
#[derive(Clone, Copy)]
struct Phosphor {
    /// The chromaticity of its light, in the CIE 1931 space.
    chromaticity: [f32; 2],
    afterglow: Afterglow,
}

impl Phosphor {
    /// Returns the phosphors of a color tube, which make up P22 in red, green and blue. No document gives those of
    /// NEC's monitors. Their colors are those of SMPTE RP 145 (BT.601), which are close to those of data tubes such as
    /// the M34EAQ00X (Philips, "Electron Tubes", book T8, 1986, p. 752). Their afterglow is that of the phosphors of
    /// US 5,825,124, which are Y2O2S:Eu in red, ZnS:Cu,Al in green and ZnS:Ag in blue. The red one leaves 1% of its
    /// light after 1.9 ms, 0.25% after 8 ms and nothing after 16 ms. An exponential decay through the first two leaves
    /// 0.04% then. The others are compounds of zinc sulfide, which decay by a power law (RCA, p. 13).
    fn p22() -> [Self; 3] {
        [
            Self {
                chromaticity: [0.630, 0.340],
                afterglow: Afterglow::exponential((1.9e-3, 0.01), (8e-3, 0.0025)),
            },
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
    /// RCA only gives its decay for 600 µs, after an excitation whose length it does not give (p. 16). Tektronix gives
    /// it for 0.3 s or more after a pulse of 5 ms, which brings it to about its steady light, as it rises to 90% of it
    /// in about 500 µs. This is what is left of a phosphor that the beam stops striking. Read from the figure, it is
    /// about 1.3% after 8 ms for a current of 0.1 µA/cm² and about 0.7% for 10 µA/cm², relative to the light after
    /// 10 µs, and it then decays by a power law whose exponent is about 1.2 up to 100 ms for both. The density of the
    /// current of the tube of the PC-8041 is not known, and 0.9% is taken between them.
    fn p31() -> Self {
        Self {
            chromaticity: [0.245, 0.523],
            afterglow: Afterglow::power_law_from((8e-3, 0.009), Afterglow::TAIL_EXPONENT),
        }
    }
}

/// The spot of the beam on the phosphors, whose profile is a gaussian.
#[derive(Clone, Copy)]
struct Spot {
    /// The standard deviation of the profile in millimeters, at the largest current of the beam.
    sigma: f32,
}

impl Spot {
    /// The exponent of the power law that relates the size of the spot to the current of the beam, which is in
    /// proportion to the light. The spot of US 6,605,898 is about 0.9 mm wide at 0.5 mA and 1.9 mm wide at 3 mA, which
    /// is an exponent of ln(1.9 / 0.9) / ln(6). The patent says nothing of currents below a sixth of the largest one,
    /// where the size of the spot is taken not to change any more, rather than to shrink to nothing.
    const BLOOMING: f32 = 0.417;

    /// Returns the spot of a monitor that NEC says can display a number of dots across a width in millimeters. No
    /// document gives the size of the spot, so it is taken to be as wide as one of these dots at half of its peak,
    /// which makes dots that are next to each other just distinct. NEC also gives a resolution of 800 lines at the
    /// center of the screen of the PC-8041 (JB-1201M), which agrees with this spot: the light between lines of that
    /// pitch is only 4% lower than on them.
    fn from_resolution(width: f32, dots: f32) -> Self {
        let full_width_at_half_maximum = 2.0 * (2.0 * 2f32.ln()).sqrt();
        Self { sigma: width / dots / full_width_at_half_maximum }
    }
}

/// The kind of the mask of a color tube, which lets the beam of each gun only reach the phosphors of its color.
#[derive(Clone, Copy)]
enum MaskKind {
    /// Round holes in front of dots of phosphor, which are arranged in triangles of red, green and blue on rows.
    Dots = 1,
    /// Slots in front of vertical stripes of phosphor. The slots of a triad are offset vertically from those of the
    /// next one by half of the distance between two slots.
    Slots = 2,
}

/// The mask of a color tube.
#[derive(Clone, Copy)]
struct Mask {
    kind: MaskKind,
    /// The pitch in millimeters, which is the distance between two dots of the same color that are next to each other,
    /// or the width of a triad of stripes.
    pitch: f32,
}

impl Mask {
    /// The diameter of the dots of phosphor, and the width of the stripes, as a fraction of the distance between the
    /// centers of two neighbors. A black matrix fills the rest. That of NEC's tubes is of the negative type
    /// (JC-1203DHE, p. 5, and NEC, 月刊ASCII, October 1980, p. 23), a typical example of which has dots of 0.36 mm at
    /// 0.46 mm from each other, or 0.78 (Morrell et al., fig. 5.43). The stripes are given the same proportion, which
    /// no document gives.
    const FILL: f32 = 0.8;
    /// The height of a slot, as a fraction of the distance between the tops of two slots, which is taken to be the
    /// pitch of the triads. The bridge between them takes the rest. No document gives either for these tubes. Morrell
    /// et al. only say that the bridges are short next to the slots (p. 38).
    const SLOT_HEIGHT: f32 = 0.9;
    /// The diameter of the beams in the deflection plane, as a fraction of the distance between them. A stripe is as
    /// wide as that distance magnified by q/p, the ratio of the distances from the mask to the screen and to the
    /// deflection plane, and the beam spreads the shadow of an edge of the mask over its diameter times q/p (Morrell et
    /// al., eq. 4.35), so its penumbra is this fraction of the width of a stripe. Guns side by side, as NEC's are
    /// (月刊ASCII, October 1980, p. 23), fill a neck three times as wide as the distance between them (p. 38), so they
    /// are as wide as it, and their beams are typically 0.3 times as wide as the guns (p. 36). No document gives it for
    /// the tubes of the monitors.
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
/// Law leaves the light that is reflected within the critical angle out of these equations, and only estimates its
/// effect on contrast (p. 520). It is included here with Fresnel's equations, as it is all of the halation that is
/// nearer than the first ring.
#[derive(Clone, Copy, PartialEq)]
struct Faceplate {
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
    /// The fraction of the glass that the phosphors touch. Law gives 30% for the usual screens of 1939, on which the
    /// phosphors were sprayed, and 20% for those on which they settled from a liquid (p. 523). No document gives that
    /// of later ones.
    const CONTACT: f32 = 0.3;
    /// The fraction of the light that the surface of the glass reflects when it comes from all directions in the
    /// vacuum, which is the mean of [`Self::surface_reflectance`] for them.
    const DIFFUSE_REFLECTANCE: f32 = 0.092;
    /// The reflectance of the phosphors.
    const SCREEN_REFLECTANCE: f32 = 0.8;
    /// The distance from a point of the screen within which the light that it returns is counted, in millimeters,
    /// which covers 98% of that of the color tubes.
    const REACH: f32 = 128.0;
    /// The size of the cells over which the light of the screen is averaged to draw halation, in millimeters. On the
    /// screen that N-BASIC starts with, where the halation is brighter than a thousandth of white, it is within 6% of
    /// that of cells of 1 mm on 90% of the area. Smaller cells take much longer to draw, as each one adds up the light
    /// of all the others.
    const CELL: f32 = 4.0;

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
                // Where the phosphors do not touch the glass, its back surface reflects light as well. The light
                // crosses that surface twice, from the phosphors to the glass and back, and loses that part each time.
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

    /// Returns the halation at the center of a grid of cells for the light of each cell, relative to that light, row by
    /// row, and the number of cells on each side of the center.
    fn kernel(&self, cell: [f32; 2]) -> (Vec<f32>, [usize; 2]) {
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
struct Tube {
    /// The signals that the monitor is made for.
    scan_rate: ScanRate,
    /// The width of a dot and the distance between two lines on the screen, in millimeters.
    dot: [f32; 2],
    spot: Spot,
    /// The phosphors that the red, green and blue channels of the picture light. Those of a monochrome tube are the
    /// same one, as it has a single gun.
    phosphors: [Phosphor; 3],
    /// The mask, which only color tubes have.
    mask: Option<Mask>,
    faceplate: Faceplate,
    amplifier: Amplifier,
}

impl Tube {
    /// The radius of the faceplate, which is a sphere, in millimeters. No document gives that of NEC's monitors. The
    /// standard one at the time was about 1.63 times the diagonal of the tube (US 4,887,001), which is 12".
    const RADIUS: f32 = 1.63 * 12.0 * 25.4;
    /// The exponent of the power law that turns the voltage of a gun into the light of the phosphors. BT.1886 gives 2.4
    /// as a satisfactory match to the tubes that it replaces. This agrees with the only point of that curve that NEC
    /// gives, about 50% of the brightness for 75% of the swing of the signal (JC-1203DHE, p. 9).
    const GAMMA: f32 = 2.4;
    /// The fraction of the light that the glass of the color tubes transmits. This is that of the JC-1203DHE (p. 5),
    /// which Morrell et al. also give for tubes with a black matrix of the same type (p. 121). The PC-8042 and the
    /// PC-8043 have no filter in front of the glass (product database).
    const COLOR_TRANSMISSION: f32 = 0.85;

    /// The PC-8041, NEC's green monitor, which takes the monochrome output. NEC gives an area of 210x150 mm (product
    /// database), which is that of 640x200 dots. This agrees with the 231x175 mm of the JB-1201M, which display 48.0 µs
    /// by 14.61 ms of the signal, or 687 dots by 233 lines. A single gun lights all of its phosphor. The glass of 12"
    /// monochrome tubes was tinted, as that of the M31-330 of Philips, a tube of 90° for data displays with the same
    /// phosphor, which transmits about 50% of the light ("Monitor tubes M31-330 series", March 1978, p. 2), and as
    /// Compton's standard tint, which transmits 42% through 10.16 mm, or 49% through 8.3 mm. The PC-8041 does not have
    /// the green filter of the SD426 (product database).
    fn pc8041() -> Self {
        Self {
            scan_rate: ScanRate::Khz15,
            dot: [210.0 / 640.0, 150.0 / 200.0],
            spot: Spot::from_resolution(210.0, 640.0),
            phosphors: [Phosphor::p31(); 3],
            mask: None,
            faceplate: Faceplate::new(0.5, None),
            amplifier: Amplifier::PC8041,
        }
    }

    /// The PC-8042, which displays 340 dots across a screen of the same size as that of the PC-8043, with a mask of
    /// 0.63 mm (product database). The type of its mask is that of its successor, the PC-8048K, which has slots
    /// (NEC, 月刊ASCII, September 1982, p. 22).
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
    /// the edges of the screen (月刊ASCII, October 1980, p. 23). The type of its mask is that of its successor, the
    /// PC-8049K, which has dots (NEC, 月刊ASCII, September 1982, p. 23).
    fn pc8043() -> Self {
        let mask = Mask { kind: MaskKind::Dots, pitch: 0.31 };
        Self {
            scan_rate: ScanRate::Khz15,
            dot: [243.0 / 680.0, 183.0 / 230.0],
            spot: Spot::from_resolution(243.0, 680.0),
            phosphors: Phosphor::p22(),
            mask: Some(mask),
            faceplate: Faceplate::new(Self::COLOR_TRANSMISSION, Some(mask)),
            amplifier: Amplifier::PC8043,
        }
    }

    /// Returns the tube of the given monitor.
    fn new(model: Model) -> Self {
        match model {
            Model::Pc8041 => Self::pc8041(),
            Model::Pc8042 => Self::pc8042(),
            Model::Pc8043 => Self::pc8043(),
        }
    }

    /// Returns the size of the picture of [`Monitor`] on the screen, in millimeters.
    fn size(&self) -> [f32; 2] {
        let [width, height] = self.dot;
        [width * Monitor::WIDTH as f32, height * self.scan_rate.height() as f32]
    }

    /// Returns the uniforms of the shader that turns the signal into light, for a frame that is drawn some time after
    /// the last one, in seconds.
    fn signal_uniforms(&self, elapsed: f32) -> SignalUniforms {
        let values = |value: fn(&Afterglow) -> f32| {
            self.phosphors.each_ref().map(|phosphor| value(&phosphor.afterglow))
        };
        let padded = |value| {
            let [red, green, blue] = values(value);
            [red, green, blue, 0.0]
        };
        SignalUniforms {
            afterglow: AfterglowUniforms {
                level: padded(|afterglow| afterglow.level),
                time: padded(|afterglow| afterglow.time),
                exponent: padded(|afterglow| afterglow.exponent),
                rate: padded(|afterglow| afterglow.time_constant.recip()),
                // Shaders may assume that no value is infinite (WGSL, 15.7.2), so they get the largest number of
                // single precision instead.
                knee: padded(|afterglow| afterglow.knee.min(f32::MAX)),
                tail: values(|afterglow| afterglow.tail_exponent),
                end: Afterglow::END,
            },
            elapsed,
            gamma: Self::GAMMA,
            natural_frequency: self
                .amplifier
                .natural_frequency(self.scan_rate.dot_frequency() as f32),
            damping: Amplifier::DAMPING,
            samples: renderer::SAMPLES as i32,
            padding: Default::default(),
        }
    }

    /// Returns the uniforms of the shader that spreads the light horizontally.
    fn spot_uniforms(&self) -> SpotUniforms {
        SpotUniforms {
            sigma: self.spot.sigma / self.dot[0] * renderer::SAMPLES as f32,
            blooming: Spot::BLOOMING,
        }
    }

    /// Returns the uniforms of the shader that draws the screen in the given area of a window, in pixels, with the
    /// fraction of the light of a large area that the halation adds to it.
    fn screen_uniforms(&self, area: Rect, halation_total: f32) -> ScreenUniforms {
        let size = self.size();
        let (kind, pitch, coverage) = match self.mask {
            Some(mask) => (mask.kind as i32, mask.pitch, mask.coverage()),
            None => (0, 1.0, 1.0),
        };
        ScreenUniforms {
            origin: area.min.into(),
            size: area.size().into(),
            glass: size,
            edges: edges(size, Self::RADIUS),
            radius: Self::RADIUS,
            distance: VIEWING_DISTANCE,
            sigma: self.spot.sigma / self.dot[1],
            samples: renderer::SAMPLES as i32,
            mask: kind,
            pitch,
            coverage,
            fill: Mask::FILL,
            slot_height: Mask::SLOT_HEIGHT,
            penumbra: Mask::BEAM * pitch / 3.0,
            halation_total,
            padding: 0,
            phosphors: self.phosphor_colors().map(|[red, green, blue]| [red, green, blue, 0.0]),
        }
    }

    /// Returns the color that the light of each phosphor has on the host, in linear sRGB values, as the columns of a
    /// matrix. The guns of a color tube are balanced so that they make white together, which is that of sRGB, D65. That
    /// of NEC's monitors is not known, and Japanese studio monitors had one of 9300 K (ITU-R BT.470-6, annex 2). A
    /// single phosphor has its color, as bright as the host can display it in SDR.
    fn phosphor_colors(&self) -> [[f32; 3]; 3] {
        let columns = self.phosphors.map(|Phosphor { chromaticity: [x, y], .. }| {
            // The XYZ coordinates of the chromaticity, for a luminance of 1.
            let xyz = [x / y, 1.0, (1.0 - x - y) / y];
            SRGB_FROM_XYZ.map(|row| row.iter().zip(xyz).map(|(a, b)| a * b).sum::<f32>())
        });
        if self.mask.is_none() {
            // The three channels of a monochrome picture carry the same light, which each one brings a third of.
            let peak = columns[0].into_iter().fold(0.0, f32::max);
            return columns.map(|column| column.map(|value| value / peak / 3.0));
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
}

/// The distance from the eye of the viewer to the screen, in millimeters. DIN 66234 asks for a distance that can be set
/// between 450 and 600 mm, and sizes characters for 500 mm, as their smallest height of 18 minutes of arc is 2.6 mm (H.
/// Koch, "German standards for display work stations", Displays, July 1984, pp. 132-133). ISO 9241-3 (1992) asks for
/// 400 mm at least. A study of work with a PC-8001 and a green monitor of NEC also has 500 mm (産業医学 26, 1984,
/// p. 297).
const VIEWING_DISTANCE: f32 = 500.0;

/// Returns the distances from the center of the plane that touches the faceplate at which the edges of the picture
/// are seen, by a viewer who looks at that center.
fn edges(size: [f32; 2], radius: f32) -> [f32; 2] {
    size.map(|size| {
        // The edge is on the sphere at this angle from its center, and is seen where the line from the eye to it
        // crosses the plane.
        let angle = size / 2.0 / radius;
        let depth = radius * (1.0 - angle.cos());
        VIEWING_DISTANCE / (VIEWING_DISTANCE + depth) * radius * angle.sin()
    })
}

/// The matrix that converts XYZ coordinates to linear sRGB values, by rows (IEC 61966-2-1).
const SRGB_FROM_XYZ: [[f32; 3]; 3] =
    [[3.2406, -1.5372, -0.4986], [-0.9689, 1.8758, 0.0415], [0.0557, -0.2040, 1.0570]];

/// The effects of the tube, and the shaders that draw them where the host supports them.
pub struct Crt {
    /// The monitor that is emulated, if any, rather than the output of the machine displayed as it is.
    pub monitor: Option<Model>,
    /// The shaders, if they can be used.
    renderer: Option<Arc<Mutex<Renderer>>>,
}

impl Crt {
    /// Prepares the shaders with the graphics card that draws the interface, if there is one and it supports them.
    pub fn new(state: Option<&RenderState>, monitor: Option<Model>) -> Self {
        let renderer = state.and_then(Renderer::new);
        Self { monitor, renderer: renderer.map(|renderer| Arc::new(Mutex::new(renderer))) }
    }

    /// Replaces the picture that the tube displays, whose colors are the voltages of the guns.
    pub fn set_picture(&self, picture: Arc<ColorImage>) {
        // The lock is poisoned if the graphics device was lost while the main thread drew a frame.
        let renderer = self.renderer.as_ref().and_then(|renderer| renderer.lock().ok());
        if let Some(mut renderer) = renderer {
            renderer.set_picture(picture);
        }
    }

    /// Draws the picture through the tube of the monitor, if one is emulated. Returns false if it is left to the
    /// caller to display it as it is.
    pub fn paint(&self, painter: &egui::Painter, rect: Rect) -> bool {
        let (Some(renderer), Some(model)) = (self.renderer.clone(), self.monitor) else {
            return false;
        };
        let callback = Callback { renderer, tube: Tube::new(model), rect };
        painter.add(egui_wgpu::Callback::new_paint_callback(rect, callback));
        true
    }
}

/// Draws a frame in an area of the interface.
struct Callback {
    renderer: Arc<Mutex<Renderer>>,
    tube: Tube,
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
        renderer.prepare(encoder, window, self.rect, &self.tube, resources.get());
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

    /// Returns the fraction of its light that a phosphor emits a time after it was struck, in seconds, as `signal.wgsl`
    /// computes it.
    fn remaining(afterglow: &Afterglow, age: f32) -> f32 {
        if age == 0.0 {
            return 1.0;
        }
        if age >= Afterglow::END {
            return 0.0;
        }
        let decay = (age.min(afterglow.knee) / afterglow.time).powf(-afterglow.exponent)
            * (age / afterglow.knee).max(1.0).powf(-afterglow.tail_exponent)
            * (-(age - afterglow.time) / afterglow.time_constant).exp();
        (afterglow.level * decay).min(1.0)
    }

    /// The phosphors of US 5,825,124 have the afterglow that it gives at 8 and 16 ms, and at 1.9 ms for the red one.
    #[test]
    fn afterglow() {
        let [red, green, blue] = Phosphor::p22().map(|phosphor| phosphor.afterglow);
        assert_close(0.01, remaining(&red, 1.9e-3), 1e-6);
        assert_close(0.0025, remaining(&red, 8e-3), 1e-6);
        assert_close(0.0, remaining(&red, 16e-3), 5e-4);
        for (afterglow, at_8, at_16) in [(green, 0.0095, 0.006), (blue, 0.009, 0.005)] {
            assert_close(at_8, remaining(&afterglow, 8e-3), 1e-6);
            assert_close(at_16, remaining(&afterglow, 16e-3), 1e-6);
            // Beyond 16 ms, the light decays with an exponent of 1.2, until nothing is left after 1 s.
            assert_close(at_16 * (100.0f32 / 16.0).powf(-1.2), remaining(&afterglow, 0.1), 1e-7);
            assert_eq!(0.0, remaining(&afterglow, 1.0));
        }

        // P31 decays with the exponent of the tails of zinc sulfides from 8 ms, as Tektronix measures it.
        let p31 = Phosphor::p31().afterglow;
        assert_close(0.009, remaining(&p31, 8e-3), 1e-7);
        assert_close(0.009 * (100.0f32 / 8.0).powf(-1.2), remaining(&p31, 0.1), 1e-7);
        assert_close(0.0037, remaining(&p31, 1.0 / 60.0), 1e-4);
        // A phosphor that has just been struck emits all of its light.
        assert_eq!(1.0, remaining(&green, 0.0));
        assert_eq!(1.0, remaining(&green, 1e-9));
    }

    /// The spot is as wide as a dot at half of its peak.
    #[test]
    fn spot() {
        let spot = Spot::from_resolution(243.0, 680.0);
        let half_width = (2.0 * 2f32.ln()).sqrt() * spot.sigma;
        assert_close(0.5, (-half_width * half_width / (2.0 * spot.sigma * spot.sigma)).exp(), 1e-6);
        assert_close(243.0 / 680.0, 2.0 * half_width, 1e-6);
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

    /// The edges of the picture are seen where the shader of the screen finds them on the glass, which is behind the
    /// plane that touches it at its center.
    #[test]
    fn picture_edges() {
        // This is `glass` in `screen.wgsl`, for a point on one of the axes of the plane.
        let glass = |point: f32, radius: f32| {
            let a = point * point + VIEWING_DISTANCE * VIEWING_DISTANCE;
            let b = -2.0 * VIEWING_DISTANCE * (VIEWING_DISTANCE + radius);
            let c = VIEWING_DISTANCE * (VIEWING_DISTANCE + 2.0 * radius);
            let t = (-b - (b * b - 4.0 * a * c).sqrt()) / (2.0 * a);
            radius * (t * point).atan2(VIEWING_DISTANCE * (1.0 - t) + radius)
        };
        let size = Tube::pc8043().size();
        for (size, edge) in size.into_iter().zip(edges(size, Tube::RADIUS)) {
            assert!(edge < size / 2.0);
            assert_close(size / 2.0, glass(edge, Tube::RADIUS), 1e-3);
        }
        // A faceplate that is almost flat is almost the plane.
        for (size, edge) in size.into_iter().zip(edges(size, 1e6)) {
            assert_close(size / 2.0, edge, 0.01);
        }
    }

    /// The phosphors of a color tube make white together, and those of SMPTE RP 145 are close to the primaries of
    /// sRGB. The phosphor of a green tube is as bright as the host can display it.
    #[test]
    fn colors() {
        let columns = Tube::pc8043().phosphor_colors();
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

        let green = Tube::pc8041().phosphor_colors();
        let total: [f32; 3] =
            std::array::from_fn(|row| green.iter().map(|column| column[row]).sum());
        assert_close(1.0, total[1], 1e-6);
        assert!(total[0] < 0.5 && total[2] < 0.6, "{total:?}");
    }

    /// At half of its peak, the spot is as wide as a dot, or as two on the PC-8042, which is made for 40 columns.
    #[test]
    fn spot_size() {
        for (tube, width) in [(Tube::pc8041(), 1.0), (Tube::pc8042(), 2.0), (Tube::pc8043(), 1.0)] {
            let sigma = tube.spot_uniforms().sigma / renderer::SAMPLES as f32;
            assert_close(width, 2.0 * (2.0 * 2f32.ln()).sqrt() * sigma, 1e-5);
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

    /// The shaders compile, and take the uniforms and the textures that they are given.
    #[test]
    fn shaders() {
        let state = create_state();
        let mut renderer = Renderer::new(&state).unwrap();
        let window = ScreenDescriptor { size_in_pixels: [800, 600], pixels_per_point: 1.0 };
        let area = Rect::from_min_size(egui::pos2(40.0, 30.0), egui::vec2(720.0, 540.0));
        // The textures follow the size of the picture.
        let tube = Tube { scan_rate: ScanRate::Khz24, ..Tube::pc8043() };
        for tube in Model::ALL.into_iter().map(Tube::new).chain([tube, Tube::pc8043()]) {
            let size = [Monitor::WIDTH, tube.scan_rate.height()];
            renderer.set_picture(Arc::new(ColorImage::filled(size, egui::Color32::WHITE)));
            let mut encoder = state.device.create_command_encoder(&Default::default());
            renderer.prepare(&mut encoder, &window, area, &tube, None);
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
            let tube = Tube::new(Model::ALL[0]);
            let mut renderer = crt.renderer.as_ref().unwrap().lock().unwrap();
            renderer.prepare(&mut encoder, &window, area, &tube, Some(&target));
        });
        assert!(catch_unwind(draw).is_err());
        let size = [Monitor::WIDTH, ScanRate::Khz15.height()];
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

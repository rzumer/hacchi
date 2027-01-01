//! An emulator of the NEC PC-8045 light pen.
//!
//! A phototransistor in its tip detects the beam as it passes, and the CRT controller then records the position of the
//! character that it outputs. The pen shares the connector for monochrome monitors, where LPEN takes the place of VSYNC
//! on a PC-8001, with jumpers or wires. That of the PC-8001mkII has LPEN as it is (User's Manual, pp. 13-3 and 13-4),
//! and the pen works with color and monochrome monitors (p. 2-5, which calls it PC-8045K).
//!
//! Source: 鈴木雅晴, 月刊マイコン, January 1981, pp. 128-132, who used it with a PC-8043. It detects all colors except red and
//! black on this color monitor, although red is brighter than blue.
//!
//! What a light pen detects is the height of the flash that a phosphor gives when the beam strikes it, rather than its
//! brightness (US 4,565,947, which finds the usual red phosphor too slow for one, but not the blue one). The phosphor
//! of red spreads its light over about a millisecond, whereas the others give off much of it at once.
//!
//! The article leaves out the following, which is assumed:
//! - The tip sees 6 dots on 3 lines. Its opening is about 3/4 of a character wide in the sketch of figure 4, as much as
//!   the height of 2 or 3 lines.
//! - The pen has a delay of one character. With those of the board and of the CRT controller (see [`crate::crtc`]),
//!   columns are 5 too high, as in figure 3.
//! - On a monochrome monitor, the height of the flashes is that of [`monochrome_flash`]. Those of blue and red are then
//!   lower than that of red on a color monitor, so it does not detect them.
//! - The PC-8001mkIISR, which still has this connector, has LPEN on it too.

/// Returns the height of the flash of a dot in each color on a color monitor, relative to that of a white dot.
///
/// M. Kuhn measured the light of each phosphor of a color tube over time, with a white of 6500 K ("Optical Time-Domain
/// Eavesdropping Risks of CRT Displays", IEEE Symposium on Security and Privacy, 2002, equations 8 to 10). This is its
/// peak once the beam has crossed the tip, for a sensor with a time constant of 2 µs and the sensitivity of silicon to
/// each color (0.13 for blue, 0.54 for red and 0.31 for green, after figure 7 of the data sheet of the BPW34). The
/// sensor of the PC-8045 is not known, but red stays the lowest with time constants of 0.5 to 10 µs.
pub(crate) fn color_flashes() -> [f32; 8] {
    // In the order of the bits of a color
    const BLUE_RED_GREEN: [f32; 3] = [0.37, 0.09, 0.54];
    std::array::from_fn(|color| {
        (0..3).filter(|bit| color >> bit & 1 != 0).map(|bit| BLUE_RED_GREEN[bit]).sum()
    })
}

/// Returns the height of the flash of a dot on a monochrome monitor, relative to that of a white dot on a color one,
/// for a level of the video signal from 0 for black to 1 for white.
///
/// White is taken to be as bright on both. The green phosphor of a color tube gives 70% of that brightness, and P31,
/// that of the PC-8041, is a zinc sulfide with copper like it. P31 gives off 1.4 times as much energy as the green
/// sulfide of RCA's color tubes for the same brightness ("RCA Phosphors", TPM-1508A, 1961, pp. 7 and 9), so its flash
/// is taken as 1.1 times that of white. The light follows the signal by a power law, whose exponent is that of BT.1886.
pub(crate) fn monochrome_flash(level: f32) -> f32 {
    1.1 * level.powf(2.4)
}

/// A PC-8045, which is held against a monitor.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Pc8045 {
    /// The column and the line of the picture at the center of the tip, while it is pressed against the screen. A
    /// switch in the pen disables it otherwise.
    pub position: Option<(usize, usize)>,
    /// The sum of the flashes that it has seen on the current line.
    light: f32,
    /// Whether it has detected light since the last edge of the character clock.
    is_lit: bool,
    output: bool,
}

impl Pc8045 {
    /// The sum of flashes that it detects, relative to the flash of a white dot on a color monitor.
    ///
    /// The article sets its limits: the pen detects characters that are 1 dot wide, such as 1 and / (p. 130), but not 6
    /// dots of red, whose flashes add up to 0.54. This is the middle.
    const THRESHOLD: f32 = 0.77;

    /// Detects successive dots of a line of the picture, from the given column, which can be to the left of it, given
    /// the height of the flash of each color.
    pub fn detect(&mut self, colors: &[u8], column: isize, line: usize, flashes: &[f32; 8]) {
        let Some((x, y)) = self.position else { return };
        if line.abs_diff(y) > 1 {
            return;
        }
        let tip = x as isize - 3..x as isize + 3;
        for (column, &color) in (column..).zip(colors) {
            if column < tip.start {
                self.light = 0.0;
            } else if column < tip.end {
                self.light += flashes[usize::from(color)];
                self.is_lit |= self.light >= Self::THRESHOLD;
            }
        }
    }

    /// Returns the level of its output, on an edge of the character clock.
    pub fn clock(&mut self) -> bool {
        let is_lit = std::mem::take(&mut self.is_lit);
        std::mem::replace(&mut self.output, is_lit)
    }
}

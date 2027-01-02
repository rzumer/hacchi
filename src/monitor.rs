//! An emulator of a color monitor with digital inputs, such as those of the NEC PC-8001.
//!
//! The beam is deflected by two oscillators, which run on their own and are only kept in step by the synchronization
//! signals. Programs that alter the timing of the screen therefore move or distort the picture, and the horizontal
//! oscillator takes several lines to follow a change, which makes the picture sway.
//!
//! The circuits of the oscillators are those of NEC's JC-1203DHE, whose service manual shows waveforms measured
//! with a PC-8001. No schematic of the older PC-8042 and PC-8043 was found. The green PC-8041 (JB-1201M) has another
//! circuit (<https://archive.org/details/nec-character-display-model-jb-1201-m-a-schematic>), but the gain of its
//! horizontal loop is not documented.
//! - Manual: JC-1203DHE Service Manual (<https://archive.org/details/manual_JC1203DEH_SM_NEC_EN>).
//! - AN5411: data sheet of the chip that contains the oscillators (1987 Panasonic Linear Integrated Circuits Data
//!   Handbook, ICs for Video, pp. 198-201).
//! - AN921: Motorola application note AN921, "Horizontal APC/AFC Loops" (1984), for the phase detector. That of the
//!   AN5411 is assumed to work like that of the MC1391, as its data sheet does not show it.
//! - Philips: data sheets of the TDA2577A and TDA2654S (Philips data handbook IC02b, 1986), for the lock range of the
//!   vertical oscillator.
//!
//! The author of the j80 emulator reports that the same program makes the picture sway gently on one monitor, and
//! thrash about on others (<http://upd780c1.g1.xrea.com/pc-8001/j80-23.html>). A single set of characteristics cannot
//! account for that.

use crate::light_pen::{self, Pc8045};

/// A monitor, whose inputs are sampled for every dot of the picture.
///
/// Dots are expected at the rate of the PC-8001, 14.31818 MHz. Colors are made of 3 bits: blue (bit 0), red (bit 1) and
/// green (bit 2). This is the order of the color codes of N-BASIC.
///
/// The area covered by the screen is arbitrary, since it depends on the model and on its settings. That of the green
/// JB-1201M is at most 48.0 µs by 14.61 ms (SD425/SD426 manual, p. B3-6), or 687 dots by 233 lines. Here, it is
/// centered on the pictures of N-BASIC as the PC-8001 emulator outputs them: those of 20 rows are 4 lines lower than
/// those of 25 rows, and those of 40 columns are 1 dot to the left of those of 80 columns.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Monitor {
    /// The colors of the picture, from left to right, then from top to bottom.
    picture: Vec<u8>,
    /// The height of the flash of a dot in each color, which a light pen detects. It depends on the phosphors.
    pub(crate) flashes: [f32; 8],
    /// The light pen that is held against the screen.
    pub(crate) light_pen: Pc8045,
    hsync: bool,
    vsync: bool,

    /// The position of the horizontal oscillator within its period in dots, which is that of the beam on its line.
    phase: f64,
    /// The period of the horizontal oscillator in dots.
    period: f64,
    /// The voltage of the capacitor of the loop filter, as the number of Hz by which it slows the horizontal oscillator
    /// down.
    filtered_error: f64,
    /// The number of dots since the loop filter was last updated.
    filter_dots: u32,
    /// Whether HSYNC has begun during the current period of the oscillator.
    is_line_synchronized: bool,

    /// The number of lines displayed since the beginning of the vertical retrace.
    line: usize,
    /// The number of dots since the beginning of the vertical retrace, which is the position of the vertical
    /// oscillator.
    frame_dots: u32,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            picture: vec![0; Self::WIDTH * Self::HEIGHT],
            flashes: light_pen::color_flashes(),
            light_pen: Pc8045::default(),
            hsync: false,
            vsync: false,
            phase: 0.0,
            period: Self::DOT_FREQUENCY / Self::HORIZONTAL_FREQUENCY,
            filtered_error: 0.0,
            filter_dots: 0,
            is_line_synchronized: false,
            line: 0,
            frame_dots: 0,
        }
    }
}

impl Monitor {
    /// The width of the picture in dots.
    pub const WIDTH: usize = 720;
    /// The height of the picture in lines.
    pub const HEIGHT: usize = 224;

    /// The position of the picture from the beginning of the retraces.
    const LEFT: usize = 134;
    const TOP: usize = 31;

    /// The frequency of the dot clock in Hz.
    const DOT_FREQUENCY: f64 = 4.0 * 315_000_000.0 / 88.0;

    /// The frequency of the horizontal oscillator when it is left to itself, in Hz. NEC specifies its color monitors
    /// for 15.75 kHz, "adjusted to 15.909 kHz", which is a period of 900 dots (advertisement for the PC-8042 and
    /// PC-8043, ASCII, October 1980). The PC-8001 normally outputs lines of 896 dots. The JC-1203DHE is adjusted to the
    /// signal itself, with the synchronization cut (Manual, p. 17), which would lower both limits of the loop by 3 or 4
    /// dots.
    const HORIZONTAL_FREQUENCY: f64 = Self::DOT_FREQUENCY / 900.0;

    /// The gain of the horizontal loop: the change of frequency in Hz for a phase error of one radian. It is typically
    /// 6050 when the capacitor of the oscillator is 13.8 nF (AN5411, pp. 199-200), and is inversely proportional to it.
    /// The monitor has 11.5 nF (C504 and C525, which the schematic labels C505 by mistake).
    const LOOP_GAIN: f64 = 6050.0 * 13.8 / 11.5;
    /// The phase error in radians above which the output of the phase detector stops increasing. It is half of a
    /// synchronization pulse (AN921, p. 16), which lasts for 64 dots out of 896 on the PC-8001.
    const DETECTOR_RANGE: f64 = std::f64::consts::PI * 64.0 / 896.0;
    /// The components of the loop filter in Ω and F (Manual, p. 12). The output of the phase detector goes to the
    /// oscillator through R505, and to C508 through R508.
    const R505: f64 = 33e3;
    const R508: f64 = 2.2e3;
    const C508: f64 = 3.3e-6;
    /// The largest reduction of the frequency in Hz. A diode (D502) connects the loop filter to a divider at 2.5 V, so
    /// its voltage cannot exceed the 2.7 V of the oscillator by more than about 0.25 V. With this value, the loop holds
    /// lines of up to 909 dots, as in a simulation of the circuit.
    const MAX_SLOWDOWN: f64 = 170.0;

    /// The period of the vertical oscillator when it is left to itself, in dots. The data sheet gives 55.6 Hz (AN5411,
    /// p. 199). The monitor has a control for it, which is preset for signals of 60 Hz (Manual, p. 4).
    const VERTICAL_PERIOD: u32 = (Self::DOT_FREQUENCY / 55.6) as u32;
    /// The earliest that VSYNC can start the vertical retrace, in dots. The oscillator ignores pulses that come any
    /// sooner. This limit is not known for the AN5411, whose data sheet only gives a pull-in range of at most 50 Hz for
    /// an oscillator set to 48 Hz (p. 199). Similar chips follow frequencies that are up to 22% above their own for the
    /// TDA2577A (Philips, p. 1003), 20% for the µPC1379C (1983 NEC Integrated Circuits for Consumer Use, p. 571) and
    /// 18% for the TDA2654S (Philips, p. 1114).
    const VERTICAL_LOCK_PERIOD: u32 = (Self::VERTICAL_PERIOD as f64 / 1.22) as u32;

    /// Returns the color of each dot of the picture, from left to right, then from top to bottom.
    pub fn picture(&self) -> &[u8] {
        &self.picture
    }

    /// Displays successive dots, for the duration of which the synchronization signals do not change.
    ///
    /// The JC-1203DHE combines both signals first, so that VSYNC hides HSYNC (Manual, p. 10), and the monochrome output
    /// of the PC-8001 inverts HSYNC during VSYNC. This is neglected, since the horizontal oscillator is back in place
    /// before the text begins, according to a simulation of the circuit.
    pub fn display(&mut self, mut colors: &[u8], hsync: bool, vsync: bool) {
        let was_hsync = std::mem::replace(&mut self.hsync, hsync);
        if hsync && !was_hsync {
            self.synchronize_line();
        }
        let was_vsync = std::mem::replace(&mut self.vsync, vsync);
        let is_triggered = vsync && !was_vsync && self.frame_dots >= Self::VERTICAL_LOCK_PERIOD;
        if is_triggered || self.frame_dots >= Self::VERTICAL_PERIOD {
            self.begin_frame();
        }

        self.frame_dots += colors.len() as u32;
        self.filter_dots += colors.len() as u32;
        while !colors.is_empty() {
            // Display dots up to the end of the line at most, which only matters if the last one is past it.
            let remaining = self.period - self.phase;
            let count = if ((colors.len() - 1) as f64) < remaining {
                colors.len()
            } else {
                colors.len().min(remaining.ceil().max(1.0) as usize)
            };
            let (line_colors, rest) = colors.split_at(count);
            self.display_on_line(line_colors);
            colors = rest;

            self.phase += line_colors.len() as f64;
            if self.phase >= self.period {
                self.phase -= self.period;
                self.begin_line();
            }
        }
    }

    /// Displays dots that all fit on the current line.
    fn display_on_line(&mut self, colors: &[u8]) {
        let row = self.line.wrapping_sub(Self::TOP);
        if row >= Self::HEIGHT {
            return;
        }

        let position = self.phase as usize;
        let column = position as isize - Self::LEFT as isize;
        self.light_pen.detect(colors, column, row, &self.flashes);
        // Most of the time, these are the 8 dots of a character in the middle of the picture.
        let column = position.checked_sub(Self::LEFT).filter(|column| column + 8 <= Self::WIDTH);
        if let (Some(column), Ok(colors)) = (column, <&[u8; 8]>::try_from(colors)) {
            self.picture[row * Self::WIDTH + column..][..8].copy_from_slice(colors);
            return;
        }

        // Both ends of the picture may be reached in the middle of these dots.
        let hidden_dots = Self::LEFT.saturating_sub(position).min(colors.len());
        let column = (position + hidden_dots).saturating_sub(Self::LEFT).min(Self::WIDTH);
        let line = &mut self.picture[row * Self::WIDTH + column..(row + 1) * Self::WIDTH];
        line.iter_mut().zip(&colors[hidden_dots..]).for_each(|(dot, color)| *dot = *color);
    }

    /// Starts the horizontal retrace, at the end of a period of the oscillator.
    fn begin_line(&mut self) {
        // The phase detector only outputs a current during a pulse. Without one, C508 discharges through R508 and R505,
        // which is what an error of 0 Hz amounts to, and the oscillator goes back to its own frequency within a few
        // tenths of a second.
        if !std::mem::take(&mut self.is_line_synchronized) {
            self.update_frequency(0.0);
        }
        self.line += 1;
    }

    /// Starts the vertical retrace. The rest of the picture is left black, as the beam does not reach it.
    fn begin_frame(&mut self) {
        let start = self.line.saturating_sub(Self::TOP) * Self::WIDTH;
        if let Some(rest) = self.picture.get_mut(start..) {
            rest.fill(0);
        }
        self.line = 0;
        self.frame_dots = 0;
    }

    /// Compares the phase of the horizontal oscillator with a synchronization pulse that has just begun, and adjusts
    /// its frequency to bring its retrace closer to the pulse.
    fn synchronize_line(&mut self) {
        // The number of dots by which the oscillator is ahead of the pulse.
        let lead =
            if self.phase < self.period / 2.0 { self.phase } else { self.phase - self.period };

        // For the duration of the pulse, the phase detector compares a sawtooth that is made from the retrace of the
        // oscillator with a fixed voltage. Its average output is proportional to the error if the steep side of the
        // sawtooth crosses this voltage during the pulse, and is at its maximum otherwise, whatever the distance
        // (AN921, p. 16). It changes sign at once half a line away from the retrace, although the other side of the
        // sawtooth would spread this over the width of the pulse.
        let radians = std::f64::consts::TAU * lead / self.period;
        let error = Self::LOOP_GAIN * radians.clamp(-Self::DETECTOR_RANGE, Self::DETECTOR_RANGE);

        self.is_line_synchronized = true;
        self.update_frequency(error);
    }

    /// Passes the output of the phase detector in Hz through the loop filter, and sets the frequency of the horizontal
    /// oscillator accordingly.
    fn update_frequency(&mut self, error: f64) {
        let elapsed_time = f64::from(std::mem::take(&mut self.filter_dots)) / Self::DOT_FREQUENCY;
        // The part of the error that the filter lets through at once.
        let ratio = Self::R508 / (Self::R505 + Self::R508);
        // An oscillator that is ahead of the pulses has to slow down.
        let slowdown = self.filtered_error + ratio * (error - self.filtered_error);
        let slowdown = slowdown.min(Self::MAX_SLOWDOWN);
        self.period = Self::DOT_FREQUENCY / (Self::HORIZONTAL_FREQUENCY - slowdown);

        let charge = 1.0 - (-elapsed_time / (Self::R508 * Self::C508)).exp();
        self.filtered_error += charge * (slowdown - self.filtered_error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE_DOTS: usize = 896;
    const FRAME_LINES: usize = 256;
    /// The position of a white dot on each line, from the beginning of HSYNC.
    const MARK: usize = 400;

    /// Displays a line that begins with HSYNC, and that is black but for a white dot.
    fn display_line(monitor: &mut Monitor, dots: usize, vsync: bool) {
        let mut colors = vec![0; dots];
        colors[MARK] = 7;
        monitor.display(&colors[..64], true, vsync);
        monitor.display(&colors[64..], false, vsync);
    }

    /// Displays frames that begin with VSYNC.
    fn display_frames(monitor: &mut Monitor, frames: usize, lines: usize) {
        for _ in 0..frames {
            for line in 0..lines {
                display_line(monitor, LINE_DOTS, line < 8);
            }
        }
    }

    /// Returns the column of the white dot on each row of the picture.
    fn marks(monitor: &Monitor) -> Vec<Option<usize>> {
        monitor
            .picture()
            .chunks(Monitor::WIDTH)
            .map(|row| row.iter().position(|c| *c == 7))
            .collect()
    }

    /// The number of frames after which the horizontal oscillator has locked onto a regular signal. It takes up to
    /// 440 lines, depending on where it starts from.
    const LOCK_FRAMES: usize = 3;

    /// The picture is steady once the oscillators have locked onto regular signals. The horizontal oscillator then runs
    /// 71 Hz above its own frequency, which takes a phase error of 71 / 7260 rad and puts the picture 1.4 dots to the
    /// left.
    #[test]
    fn lock() {
        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        let expected = Some(MARK - Monitor::LEFT - 2);
        assert!(marks(&monitor).iter().all(|mark| *mark == expected), "{:?}", marks(&monitor));
    }

    /// Delays HSYNC for good after a line of the picture, and returns the shift of each of the following lines.
    fn shifts_after_delay(delay: usize) -> Vec<i32> {
        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        for line in 0..FRAME_LINES {
            let dots = if line == 40 { LINE_DOTS + delay } else { LINE_DOTS };
            display_line(&mut monitor, dots, line < 8);
        }

        let marks: Vec<_> = marks(&monitor).iter().map(|mark| mark.unwrap() as i32).collect();
        let shifts = marks.iter().map(|mark| mark - marks[0]);
        shifts.skip_while(|shift| *shift == 0).collect()
    }

    /// After HSYNC is delayed for good, the picture is off by the whole delay on the next line, then returns to its
    /// place. The components of the loop give it a natural frequency of 100 Hz and a damping ratio of 2.3, so the
    /// picture gets there after 1.1 ms, or 18 lines, overshoots by 4% of the delay, and settles. This holds for a delay
    /// that the phase detector can measure in full, which is up to 32 dots.
    #[test]
    fn phase_step() {
        let shifts = shifts_after_delay(25);
        assert_eq!(25, shifts[0]);
        assert!((20..=22).contains(&shifts[1]), "{}", shifts[1]);
        let crossing = shifts.iter().position(|shift| *shift <= 0).unwrap();
        assert!((17..=19).contains(&crossing), "{crossing}");
        assert_eq!(-1, *shifts.iter().min().unwrap());
        assert_eq!(0, *shifts.last().unwrap());
    }

    /// The picture returns at the same speed from any delay that the phase detector cannot measure in full. The output
    /// of the detector goes from the -71 Hz that hold the oscillator onto the signal to 1630 Hz. The loop filter lets
    /// 2.2 / 35.2 of this change through at once, which moves the picture by 6 dots per line, and its capacitor adds
    /// 0.05 dots per line to that on each line. This makes 129 dots after 20 lines.
    #[test_case::test_case(200)]
    #[test_case::test_case(400)]
    fn large_phase_step(delay: usize) {
        let shifts = shifts_after_delay(delay);
        assert_eq!(delay as i32, shifts[0]);
        assert!((128..=130).contains(&(shifts[0] - shifts[20])), "{shifts:?}");
    }

    /// The horizontal oscillator follows a signal whose lines slowly get longer, up to the limit that D502 sets, or
    /// shorter. The largest output of the phase detector corresponds to lines of 816 dots, but the loop already loses
    /// the signal below 821, since the lines get shorter by a whole dot at a time.
    #[test_case::test_case(816, false)]
    #[test_case::test_case(824, true)]
    #[test_case::test_case(907, true)]
    #[test_case::test_case(911, false)]
    fn hold_range(line_dots: i32, is_held: bool) {
        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        for line in 0..22_000 {
            let dots = 896 + (line_dots - 896) * line.min(20_000) / 20_000;
            display_line(&mut monitor, dots as usize, false);
        }
        let marks = marks(&monitor);
        assert_eq!(is_held, marks.iter().all(|mark| *mark == marks[0]), "{marks:?}");
    }

    /// The horizontal oscillator runs at its own frequency without HSYNC, so the lines of the signal drift.
    #[test]
    fn no_horizontal_synchronization() {
        let mut monitor = Monitor::default();
        for _ in 0..2 * FRAME_LINES {
            let mut colors = [0; LINE_DOTS];
            colors[MARK] = 7;
            monitor.display(&colors, false, false);
        }
        // Lines of 896 dots gain 4 dots on a period of 900 dots.
        let marks: Vec<_> = marks(&monitor).into_iter().flatten().collect();
        assert!(marks.len() > 100);
        assert!(marks.windows(2).all(|pair| pair[0] + 896 - 900 == pair[1] || pair[1] > pair[0]));
        assert!(marks.windows(2).any(|pair| pair[0] + 896 - 900 == pair[1]));
    }

    /// VSYNC only starts the vertical retrace if it comes late enough. Otherwise, the oscillator runs at its own
    /// frequency, and the picture rolls.
    #[test_case::test_case(256, true; "62 Hz")]
    #[test_case::test_case(300, false; "53 Hz")]
    #[test_case::test_case(200, false; "80 Hz")]
    fn vertical_lock(lines: usize, is_locked: bool) {
        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        let mut tops = vec![];
        for _ in 0..6 {
            // Only one line has a white dot, near the top of the picture.
            for line in 0..lines {
                let mut colors = vec![0; LINE_DOTS];
                colors[MARK] = if line == 40 { 7 } else { 0 };
                monitor.display(&colors[..64], true, line < 8);
                monitor.display(&colors[64..], false, line < 8);
            }
            tops.push(marks(&monitor).iter().position(|mark| mark.is_some()));
        }
        let is_steady = tops[2..].windows(2).all(|pair| pair[0] == pair[1] && pair[0].is_some());
        assert_eq!(is_locked, is_steady, "{tops:?}");
    }
}

//! An emulator of a color monitor with digital inputs, such as those of the NEC PC-8001.
//!
//! The beam is deflected by two oscillators, which run on their own and are only kept in step by the synchronization
//! signals. Programs that alter the timing of the screen therefore move or distort the picture, and the horizontal
//! oscillator takes many lines to follow a change, which makes the picture sway.
//!
//! No schematic of NEC's monitors was found, so the characteristics of the oscillators are those of typical designs of
//! the time:
//! - AN921: Motorola application note AN921, "Horizontal APC/AFC Loops" (1984), whose standard circuit around the
//!   MC1391 gives the horizontal loop.
//! - Philips: the data sheets of the TDA2577A and TDA2654S (Philips data handbook IC02b, 1986), for the vertical
//!   oscillator.
//!
//! The author of the j80 emulator reports that the same program makes the picture sway gently on one monitor, and
//! thrash about on others (<http://upd780c1.g1.xrea.com/pc-8001/j80-23.html>). A single set of characteristics cannot
//! account for that.

/// A monitor, whose inputs are sampled for every dot of the picture.
///
/// Dots are expected at the rate of the PC-8001, 14.31818 MHz. Colors are made of 3 bits: blue (bit 0), red (bit 1) and
/// green (bit 2). This is the order of the color codes of N-BASIC.
///
/// The area covered by the screen is arbitrary, since it depends on the model and on its settings. Here, it is centered
/// on the pictures of N-BASIC as the PC-8001 emulator outputs them: those of 20 rows are 4 lines lower than those of
/// 25 rows, and those of 40 columns are 1 dot to the left of those of 80 columns.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Monitor {
    /// The colors of the picture, from left to right, then from top to bottom
    picture: Vec<u8>,
    hsync: bool,
    vsync: bool,

    /// The position of the horizontal oscillator within its period in dots, which is that of the beam on its line.
    phase: f64,
    /// The period of the horizontal oscillator in dots.
    period: f64,
    /// The output of the phase detector in Hz, after the capacitor of the loop filter.
    filtered_error: f64,
    /// The number of dots since the loop filter was last updated.
    filter_dots: u32,
    /// Whether HSYNC has begun during the current period of the oscillator.
    is_line_synchronized: bool,

    /// The number of lines displayed since the beginning of the vertical retrace.
    line: usize,
    /// The number of dots since the beginning of the vertical retrace, which is the position of the vertical oscillator.
    frame_dots: u32,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            picture: vec![0; Self::WIDTH * Self::HEIGHT],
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

    /// The frequency of dots in Hz.
    const DOT_FREQUENCY: f64 = 4.0 * 315_000_000.0 / 88.0;

    /// The frequency of the horizontal oscillator when it is left to itself, in Hz. NEC specifies its color monitors
    /// for 15.75 kHz, "adjusted to 15.909 kHz", which is a period of 900 dots (advertisement for the PC-8042 and
    /// PC-8043, ASCII, October 1980). The PC-8001 normally outputs lines of 896 dots.
    const HORIZONTAL_FREQUENCY: f64 = Self::DOT_FREQUENCY / 900.0;

    /// The gain of the horizontal loop: the change of frequency in Hz for a phase error of one radian (AN921).
    const LOOP_GAIN: f64 = 7040.0;
    /// The largest change of frequency that the phase detector can ask for, in Hz. The loop cannot hold onto a signal
    /// that is further away from the frequency of the oscillator (AN921).
    const HOLD_RANGE: f64 = 1000.0;
    /// The width in seconds of the interval around the retrace where the phase detector works as intended. It is that
    /// of a synchronization pulse with the MC1391 (AN921). Elsewhere, its output decreases with the distance instead.
    const DETECTOR_WIDTH: f64 = 4.7e-6;
    /// The time constants of the loop filter in seconds: a capacitor of 1 µF which is charged through 150 kΩ and
    /// 3.3 kΩ, the latter of which lets part of the phase error through at once (AN921). They make the loop resonate
    /// at 85 Hz with a damping ratio of 0.89, whose square is the damping coefficient of 0.8 that AN921 gives
    /// (equation 8).
    const FILTER_TIME: f64 = 1e-6 * (150e3 + 3.3e3);
    const FILTER_LEAD_TIME: f64 = 1e-6 * 3.3e3;

    /// The period of the vertical oscillator when it is left to itself, in dots. After a PC-8001 is turned on in a
    /// video (<https://www.youtube.com/watch?v=i2L8GDUxxgg&t=835s>), the picture of a monochrome NEC monitor rolls up
    /// by 5 to 6 lines per frame until it locks. The signal has 260 lines at 61.5 Hz, so the oscillator runs at about
    /// 60.2 Hz.
    const VERTICAL_PERIOD: u32 = (Self::DOT_FREQUENCY / 60.2) as u32;
    /// The earliest that VSYNC can start the vertical retrace, in dots. The oscillator follows frequencies that are up
    /// to 22% above its own (Philips), and ignores pulses that come any sooner.
    const VERTICAL_LOCK_PERIOD: u32 = (Self::VERTICAL_PERIOD as f64 / 1.22) as u32;

    /// Returns the color of each dot of the picture, from left to right, then from top to bottom.
    pub fn picture(&self) -> &[u8] {
        &self.picture
    }

    /// Displays successive dots, for the duration of which the synchronization signals do not change.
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
            // Display dots up to the end of the line at most.
            let remaining = (self.period - self.phase).ceil().max(1.0) as usize;
            let (line_colors, rest) = colors.split_at(remaining.min(colors.len()));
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
        // The phase detector only outputs a current during a pulse. Without one, the capacitor of the loop filter
        // discharges through its resistors, which is what an error of 0 Hz amounts to, and the oscillator goes back
        // to its own frequency within a few tenths of a second.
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
        // The time by which the oscillator is ahead of the pulse.
        let lead =
            if self.phase < self.period / 2.0 { self.phase } else { self.phase - self.period };
        let lead = lead / Self::DOT_FREQUENCY;
        let line_time = self.period / Self::DOT_FREQUENCY;

        // The phase detector compares the pulse with a sawtooth that is made from the retrace of the oscillator. Its
        // output is proportional to the error on the steep side of the sawtooth, up to a limit. On the other side,
        // which takes up the rest of the line, it goes all the way to the opposite limit (AN921, figure 7).
        let half_width = Self::DETECTOR_WIDTH / 2.0;
        let error = if lead.abs() <= half_width {
            let radians = std::f64::consts::TAU * lead / line_time;
            (Self::LOOP_GAIN * radians).clamp(-Self::HOLD_RANGE, Self::HOLD_RANGE)
        } else {
            let distance = (lead.abs() - half_width) / (line_time - Self::DETECTOR_WIDTH);
            lead.signum() * Self::HOLD_RANGE * (1.0 - 2.0 * distance)
        };

        self.is_line_synchronized = true;
        self.update_frequency(error);
    }

    /// Passes the output of the phase detector in Hz through the loop filter, and sets the frequency of the horizontal
    /// oscillator accordingly.
    fn update_frequency(&mut self, error: f64) {
        let elapsed_time = f64::from(std::mem::take(&mut self.filter_dots)) / Self::DOT_FREQUENCY;
        self.filtered_error +=
            (error - self.filtered_error) * (1.0 - (-elapsed_time / Self::FILTER_TIME).exp());
        let lead = Self::FILTER_LEAD_TIME / Self::FILTER_TIME * (error - self.filtered_error);

        // An oscillator that is ahead of the pulses has to slow down.
        let frequency = Self::HORIZONTAL_FREQUENCY - self.filtered_error - lead;
        self.period = Self::DOT_FREQUENCY / frequency;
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
    /// 1500 lines, depending on where it starts from.
    const LOCK_FRAMES: usize = 8;

    /// The picture is steady once the oscillators have locked onto regular signals.
    #[test]
    fn lock() {
        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        let expected = Some(MARK - Monitor::LEFT - 2);
        assert!(marks(&monitor).iter().all(|mark| *mark == expected), "{:?}", marks(&monitor));
    }

    /// After HSYNC is delayed for good, the picture is off by the whole delay on the next line, then returns to its
    /// place like a loop that resonates at 85 Hz with a damping ratio of 0.89 (AN921): it gets there after 1.9 ms, or
    /// 31 lines, overshoots by 16% of the delay after 3.9 ms, or 62 lines, and settles. This holds for a delay that
    /// the phase detector can measure in full, which is up to 20 dots.
    #[test]
    fn phase_step() {
        const DELAY: i32 = 20;
        const STEP_LINE: usize = 40;

        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        for line in 0..FRAME_LINES {
            let dots = if line == STEP_LINE { LINE_DOTS + DELAY as usize } else { LINE_DOTS };
            display_line(&mut monitor, dots, line < 8);
        }

        let marks = marks(&monitor);
        let steady = marks[0].unwrap() as i32;
        // The shift of the picture, a number of lines after the first one that is delayed.
        let first = marks.iter().position(|mark| *mark != marks[0]).unwrap();
        let shift = |lines: usize| marks[first + lines].unwrap() as i32 - steady;

        assert_eq!(DELAY, shift(0));
        assert!((DELAY - 2..DELAY).contains(&shift(1)), "{}", shift(1));
        let crossing = (0..100).find(|lines| shift(*lines) <= 0).unwrap();
        assert!((29..=33).contains(&crossing), "{crossing}");
        let overshoot = (0..150).map(shift).min().unwrap();
        assert!((-4..=-3).contains(&overshoot), "{overshoot}");
        assert_eq!(overshoot, shift(62));
        assert!(shift(180).abs() <= 1, "{}", shift(180));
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

    /// Displays a frame with a white dot on a single line, and returns the row of the picture that shows it.
    fn display_marked_frame(monitor: &mut Monitor, lines: usize) -> Option<usize> {
        for line in 0..lines {
            let mut colors = vec![0; LINE_DOTS];
            colors[MARK] = if line == 40 { 7 } else { 0 };
            monitor.display(&colors[..64], true, line < 8);
            monitor.display(&colors[64..], false, line < 8);
        }
        marks(monitor).iter().position(|mark| mark.is_some())
    }

    /// VSYNC only starts the vertical retrace if it comes late enough. Otherwise, the oscillator runs at its own
    /// frequency, and the picture rolls.
    #[test_case::test_case(256, true; "62 Hz")]
    #[test_case::test_case(260, true; "61 Hz")]
    #[test_case::test_case(270, false; "59 Hz")]
    #[test_case::test_case(300, false; "53 Hz")]
    #[test_case::test_case(200, false; "80 Hz")]
    fn vertical_lock(lines: usize, is_locked: bool) {
        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        let rows: Vec<_> = (0..6).map(|_| display_marked_frame(&mut monitor, lines)).collect();
        let is_steady = rows[2..].windows(2).all(|pair| pair[0] == pair[1] && pair[0].is_some());
        assert_eq!(is_locked, is_steady, "{rows:?}");
    }

    /// When VSYNC comes in the middle of a period of the vertical oscillator, the picture rolls up by the difference
    /// between both periods on each frame, until VSYNC comes late enough.
    #[test]
    fn roll() {
        let mut monitor = Monitor::default();
        display_frames(&mut monitor, LOCK_FRAMES, FRAME_LINES);
        display_marked_frame(&mut monitor, 130);
        let rows: Vec<_> =
            (0..40).map(|_| display_marked_frame(&mut monitor, 260).unwrap() as i32).collect();
        let steps: Vec<_> = rows.windows(2).map(|pair| pair[0] - pair[1]).collect();
        let rolling = steps.iter().take_while(|step| (5..=6).contains(*step)).count();
        assert!((20..=25).contains(&rolling), "{rows:?}");
        assert!(steps[rolling + 1..].iter().all(|step| *step == 0), "{rows:?}");
    }
}

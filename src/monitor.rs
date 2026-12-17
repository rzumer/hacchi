//! An emulator of a color monitor with digital inputs, such as those of the NEC PC-8001.
//!
//! The position of the beam only depends on the synchronization signals, so programs that alter the timing of the screen
//! move or distort the picture.

/// A monitor, whose inputs are sampled for every dot of the picture.
///
/// Colors are made of 3 bits: blue (bit 0), red (bit 1) and green (bit 2). This is the order of the color codes of
/// N-BASIC.
///
/// The area covered by the screen is arbitrary, since it depends on the model and on its settings. Here, it is centered
/// on the pictures of N-BASIC as the PC-8001 emulator outputs them: those of 20 rows are 4 lines lower than those of
/// 25 rows, and those of 40 columns are 1 dot to the left of those of 80 columns.
pub struct Monitor {
    /// The colors of the picture, from left to right, then from top to bottom
    picture: Vec<u8>,
    /// The number of dots displayed since the beginning of HSYNC
    dot: usize,
    /// The number of lines displayed since the beginning of VSYNC
    line: usize,
    hsync: bool,
    vsync: bool,
}

impl Monitor {
    /// The width of the picture in dots.
    pub const WIDTH: usize = 720;
    /// The height of the picture in lines.
    pub const HEIGHT: usize = 224;

    /// The position of the picture from the beginning of the synchronization signals.
    const LEFT: usize = 136;
    const TOP: usize = 31;

    /// The duration of lines and frames in the absence of synchronization signals. Monitors start the retrace on their
    /// own in that case, after a duration which is longer than usual.
    const MAX_DOTS: usize = 1000;
    const MAX_LINES: usize = 350;

    pub fn new() -> Self {
        Self {
            picture: vec![0; Self::WIDTH * Self::HEIGHT],
            dot: 0,
            line: 0,
            hsync: false,
            vsync: false,
        }
    }

    /// Returns the color of each dot of the picture, from left to right, then from top to bottom.
    pub fn picture(&self) -> &[u8] {
        &self.picture
    }

    /// Displays successive dots, for the duration of which the synchronization signals do not change.
    pub fn display(&mut self, colors: &[u8], hsync: bool, vsync: bool) {
        let was_hsync = std::mem::replace(&mut self.hsync, hsync);
        if hsync && !was_hsync || self.dot >= Self::MAX_DOTS {
            self.begin_line();
        }
        let was_vsync = std::mem::replace(&mut self.vsync, vsync);
        if vsync && !was_vsync || self.line >= Self::MAX_LINES {
            self.begin_frame();
        }

        // The left edge of the picture may be reached in the middle of these dots.
        let hidden_dots = Self::LEFT.saturating_sub(self.dot).min(colors.len());
        self.dot += hidden_dots;
        if let Some(line) = self.beam() {
            line.iter_mut().zip(&colors[hidden_dots..]).for_each(|(dot, color)| *dot = *color);
        }
        self.dot += colors.len() - hidden_dots;
    }

    /// Starts the horizontal retrace. The rest of the line is left black, as the beam does not reach it.
    fn begin_line(&mut self) {
        if let Some(line) = self.beam() {
            line.fill(0);
        }
        self.dot = 0;
        self.line += 1;
    }

    /// Starts the vertical retrace. The rest of the picture is left black, as the beam does not reach it.
    fn begin_frame(&mut self) {
        let start = self.line.saturating_sub(Self::TOP) * Self::WIDTH;
        if let Some(rest) = self.picture.get_mut(start..) {
            rest.fill(0);
        }
        self.line = 0;
    }

    /// Returns the dots from the position of the beam to the end of the line, if it is inside of the picture.
    fn beam(&mut self) -> Option<&mut [u8]> {
        let column = self.dot.wrapping_sub(Self::LEFT);
        let row = self.line.wrapping_sub(Self::TOP);
        if column >= Self::WIDTH || row >= Self::HEIGHT {
            return None;
        }

        let start = row * Self::WIDTH;
        Some(&mut self.picture[start + column..start + Self::WIDTH])
    }
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Displays a white line, which starts with HSYNC, then ends after the given number of dots.
    fn display_line(monitor: &mut Monitor, dots: usize, vsync: bool) {
        monitor.display(&[7; 64], true, vsync);
        for _ in 64..dots {
            monitor.display(&[7], false, vsync);
        }
    }

    /// Displays a white frame, which starts with VSYNC, then ends after the given number of lines.
    fn display_frame(monitor: &mut Monitor, dots: usize, lines: usize) {
        for line in 0..lines {
            display_line(monitor, dots, line < 8);
        }
    }

    /// The beam only reaches part of the screen if lines and frames are too short.
    #[test]
    fn short_frame() {
        const DOTS: usize = 600;
        const LINES: usize = 200;

        let mut monitor = Monitor::new();
        // The first line of a frame lasts until the next HSYNC, so the first frame is one line late.
        display_frame(&mut monitor, 900, 260);
        assert!(monitor.picture().iter().all(|color| *color == 7));
        for _ in 0..2 {
            display_frame(&mut monitor, DOTS, LINES);
        }
        display_line(&mut monitor, DOTS, true);

        for (index, color) in monitor.picture().iter().enumerate() {
            let (column, row) = (index % Monitor::WIDTH, index / Monitor::WIDTH);
            let is_reached = column < DOTS - Monitor::LEFT && row < LINES - Monitor::TOP;
            assert_eq!(if is_reached { 7 } else { 0 }, *color, "column {column}, row {row}");
        }
    }

    /// The beam still goes through the whole screen without synchronization signals.
    #[test]
    fn no_synchronization() {
        let mut monitor = Monitor::new();
        for color in [7, 1] {
            for _ in 0..Monitor::MAX_DOTS * Monitor::MAX_LINES / 8 {
                monitor.display(&[color; 8], false, false);
            }
            assert!(monitor.picture().iter().all(|dot| *dot == color));
        }
    }
}

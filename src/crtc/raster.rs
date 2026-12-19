//! The counters that track the position of the beam.

use super::format::ScreenFormat;

/// The boundary crossed by the raster counters on a character clock.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) enum Boundary {
    None,
    /// A line ended, and the horizontal retrace leading to another line of the same row begins.
    Line,
    /// A row ended, and the horizontal retrace leading to the first line of another row begins.
    Row,
}

/// The character, line and row counters.
///
/// The line counter advances when the horizontal retrace begins, such that each line is made of a retrace interval
/// followed by displayed characters. The Intel 8275, which the chip closely resembles, is documented to work this way,
/// and the PC-8001 relies on it: IC71 latches LC0-3 at the end of HSYNC, for use in the line displayed next.
///
/// The character counter restarts when the retrace begins, as light pen readings show: the HR flag is set
/// past the last character, and the count restarts from 0 (Monthly Micom, January 1981, p. 130).
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Raster {
    /// Character within the line, or within the horizontal retrace interval
    pub character: u8,
    /// Line within the row
    pub line: u8,
    /// Row within the frame, or within the vertical retrace interval
    pub row: u8,
    pub horizontal_retrace: bool,
    pub vertical_retrace: bool,
}

impl Raster {
    /// Advances the counters by one character clock.
    ///
    /// The format may change at any time, so the counters are not assumed to be within its bounds.
    pub fn advance(&mut self, format: &ScreenFormat) -> Boundary {
        self.character += 1;

        if self.horizontal_retrace {
            if self.character >= format.horizontal_retrace {
                self.character = 0;
                self.horizontal_retrace = false;
            }
            return Boundary::None;
        }

        if self.character < format.characters {
            return Boundary::None;
        }
        self.character = 0;
        self.horizontal_retrace = true;

        self.line += 1;
        if self.line < format.lines {
            return Boundary::Line;
        }
        self.line = 0;

        self.row += 1;
        let rows = if self.vertical_retrace { format.vertical_retrace } else { format.rows };
        if self.row >= rows {
            self.row = 0;
            self.vertical_retrace = !self.vertical_retrace;
        }
        Boundary::Row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The number of clocks, line boundaries and row boundaries in a frame of the default format.
    #[test]
    fn frame_boundaries() {
        let format = ScreenFormat::default();
        let mut raster = Raster::default();
        let (mut clocks, mut lines, mut rows) = (0, 0, 0);

        loop {
            let boundary = raster.advance(&format);
            clocks += 1;
            lines += usize::from(boundary != Boundary::None);
            rows += usize::from(boundary == Boundary::Row);
            if (raster.character, raster.line, raster.row) == (0, 0, 0)
                && !raster.horizontal_retrace
                && !raster.vertical_retrace
            {
                break;
            }
        }

        assert_eq!((clocks, lines, rows), (112 * 256, 256, 32));
    }

    /// The counters recover when the format shrinks below their current values.
    #[test]
    fn format_change() {
        let mut format = ScreenFormat::default();
        let mut raster = Raster {
            character: 70,
            line: 7,
            row: 20,
            horizontal_retrace: false,
            vertical_retrace: false,
        };

        format.set_parameter(0, 0x80 | 38);
        format.set_parameter(1, 9);
        format.set_parameter(2, 3);
        assert_eq!(raster.advance(&format), Boundary::Row);
        assert!(raster.horizontal_retrace && raster.vertical_retrace);
        assert_eq!((raster.character, raster.line, raster.row), (0, 0, 0));
    }
}

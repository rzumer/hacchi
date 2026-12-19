//! The screen format, which is programmed by the five parameters of the RESET command.

/// The way in which the bytes of a row are requested from the DMA controller.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) enum DmaMode {
    /// All the bytes of a row are transferred at once.
    Burst,
    /// Each byte of a row is transferred on its own.
    Character,
}

/// The decoded parameters of the RESET command, which Enri names SCREEN FORMAT 1 to 5.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct ScreenFormat {
    pub dma_mode: DmaMode,
    /// Number of characters displayed on each line.
    pub characters: u8,
    /// Number of character clocks in the horizontal retrace interval.
    pub horizontal_retrace: u8,
    /// Number of character rows displayed on each frame.
    pub rows: u8,
    /// Number of character rows in the vertical retrace interval.
    pub vertical_retrace: u8,
    /// Number of lines in each character row.
    pub lines: u8,
    /// Whether every other row is left blank, starting from the second one.
    pub spaced_rows: bool,
    /// Number of frames in each phase of blinking. The blinking cursor is hidden for one phase out of two,
    /// and blinking characters for one phase out of four.
    pub blink_unit: u8,
    pub cursor_blinks: bool,
    /// Whether the cursor covers the whole character, as opposed to underlining it.
    pub block_cursor: bool,
    /// Whether attributes are mixed with the characters (non-transparent), as opposed to following them.
    pub non_transparent: bool,
    /// Whether color attributes are recognized, and output on the line counter pins.
    pub color: bool,
    /// Whether the characters of each row are followed by attributes and special control characters.
    pub special_control: bool,
    /// Number of attributes following the characters of each row, including special control characters.
    pub attributes: u8,
}

impl ScreenFormat {
    /// Sets the fields held by the given parameter, from 0 to 4. Other parameters do not exist, and are ignored.
    ///
    /// The fields come from Enri. Monthly Micom (January 1981) describes the same ones with the values used by N-BASIC.
    pub fn set_parameter(&mut self, index: u8, value: u8) {
        let bit = |n: u8| value >> n & 1 != 0;
        match index {
            0 => {
                self.dma_mode = if bit(7) { DmaMode::Character } else { DmaMode::Burst };
                // More than 80 characters are prohibited, but nothing is known to enforce it.
                self.characters = (value & 0x7F) + 2;
            }
            1 => {
                self.blink_unit = 8 * ((value >> 6) + 1);
                self.rows = (value & 0x3F) + 1;
            }
            2 => {
                self.spaced_rows = bit(7);
                self.block_cursor = bit(6);
                self.cursor_blinks = bit(5);
                self.lines = (value & 0x1F) + 1;
            }
            3 => {
                self.vertical_retrace = (value >> 5) + 1;
                // Enri gives this field as the width minus 1, but lists 32 characters for 1Eh and 33 for 1Fh.
                // The measured frame rates and okuyam2y's line lengths confirm an offset of 2.
                self.horizontal_retrace = (value & 0x1F) + 2;
            }
            4 => {
                // Modes 011, 110 and 111 are prohibited. They are decoded like the others, bit by bit.
                self.non_transparent = bit(7);
                self.color = bit(6);
                self.special_control = !bit(5);
                self.attributes = (value & 0x1F) + 1;
            }
            _ => {}
        }
    }

    /// Returns whether a row is displayed, or left blank by the spaced rows mode.
    pub fn is_row_displayed(&self, row: u8) -> bool {
        !self.spaced_rows || row % 2 == 0
    }

    /// Returns the number of two-byte attributes that follow the characters of each row.
    ///
    /// There are none in the modes without special control characters. Sources disagree on the non-transparent mode
    /// with special control characters: M88 does not expect any either, but CSCP does. The latter agrees with
    /// the technical memo (p. 83), where special control characters take up memory in each row in both attribute modes.
    pub fn attributes_per_row(&self) -> u8 {
        if self.special_control {
            self.attributes
        } else {
            0
        }
    }

    /// Returns the number of bytes transferred for each row.
    ///
    /// Emulators limit this to 20 attributes, like the data sheet, but okuyam2y measured rows of up to 32 attributes
    /// on a PC-8801FH. Attributes that do not fit in the chip are still transferred.
    pub fn bytes_per_row(&self) -> u16 {
        u16::from(self.characters) + 2 * u16::from(self.attributes_per_row())
    }
}

impl Default for ScreenFormat {
    /// The format is undefined until it is programmed. The one that N-BASIC uses for 80x25 characters is chosen,
    /// so that software waiting for the vertical retrace before programming the chip gets a realistic signal.
    fn default() -> Self {
        let mut format = ScreenFormat {
            dma_mode: DmaMode::Character,
            characters: 0,
            horizontal_retrace: 0,
            rows: 0,
            vertical_retrace: 0,
            lines: 0,
            spaced_rows: false,
            blink_unit: 0,
            cursor_blinks: false,
            block_cursor: false,
            non_transparent: false,
            color: false,
            special_control: false,
            attributes: 0,
        };

        for (index, value) in (0..).zip([0xCE, 0x98, 0x67, 0xDE, 0x13]) {
            format.set_parameter(index, value);
        }

        format
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(parameters: [u8; 5]) -> ScreenFormat {
        let mut format = ScreenFormat::default();
        for (index, value) in (0..).zip(parameters) {
            format.set_parameter(index, value);
        }
        format
    }

    /// The values that N-BASIC uses for 25 rows, as listed by Monthly Micom (January 1981, pp. 177-178)
    /// and by the initialization routine of the PC-8001mkII analysis manual II (p. 185).
    #[test]
    fn n_basic_25_rows() {
        let expected = ScreenFormat {
            dma_mode: DmaMode::Character,
            characters: 80,
            horizontal_retrace: 32,
            rows: 25,
            vertical_retrace: 7,
            lines: 8,
            spaced_rows: false,
            blink_unit: 24,
            cursor_blinks: true,
            block_cursor: true,
            non_transparent: false,
            color: false,
            special_control: true,
            attributes: 20,
        };
        assert_eq!(format([0xCE, 0x98, 0x67, 0xDE, 0x13]), expected);
        assert_eq!(expected.bytes_per_row(), 120);
        // Color mode
        assert_eq!(
            format([0xCE, 0x98, 0x67, 0xDE, 0x53]),
            ScreenFormat { color: true, ..expected }
        );
    }

    /// The values that N-BASIC uses for 20 rows, from Monthly Micom (January 1981).
    #[test]
    fn n_basic_20_rows() {
        let format = format([0xCE, 0x93, 0x69, 0xBE, 0x13]);
        assert_eq!((format.characters, format.rows, format.lines), (80, 20, 10));
        assert_eq!((format.horizontal_retrace, format.vertical_retrace), (32, 6));
    }

    /// The lowest and highest values of each field, from Enri.
    #[test]
    fn field_limits() {
        let lowest = format([0; 5]);
        assert_eq!(lowest.dma_mode, DmaMode::Burst);
        // Two characters per row, as noted by Monthly Micom (January 1981).
        assert_eq!((lowest.characters, lowest.rows, lowest.lines), (2, 1, 1));
        assert_eq!((lowest.horizontal_retrace, lowest.vertical_retrace), (2, 1));
        assert_eq!((lowest.blink_unit, lowest.attributes), (8, 1));
        assert!(!lowest.spaced_rows && !lowest.cursor_blinks && !lowest.block_cursor);

        let highest = format([0xFF; 5]);
        assert_eq!((highest.rows, highest.lines), (64, 32));
        assert_eq!((highest.horizontal_retrace, highest.vertical_retrace), (33, 8));
        assert_eq!((highest.blink_unit, highest.attributes), (32, 32));
        assert!(highest.spaced_rows && highest.cursor_blinks && highest.block_cursor);
    }

    /// The attribute modes of SCREEN FORMAT 5, from Enri and Monthly Micom (February 1981, p. 165).
    #[test]
    fn attribute_modes() {
        // (parameter, non-transparent, color, attribute area)
        let modes = [
            (0b000_00000, false, false, true),
            (0b001_00000, false, false, false),
            (0b010_00000, false, true, true),
            (0b100_00000, true, false, true),
            (0b101_00000, true, false, false),
        ];

        for (parameter, non_transparent, color, attribute_area) in modes {
            let format = format([0xCE, 0x98, 0x67, 0xDE, parameter]);
            assert_eq!((format.non_transparent, format.color), (non_transparent, color));
            assert_eq!(format.bytes_per_row(), if attribute_area { 82 } else { 80 });
        }
    }
}

//! The row buffers and the attribute FIFOs, which are filled by DMA.

use super::attributes::SpecialControl;
use super::format::ScreenFormat;

/// Number of characters held by a row buffer.
const COLUMNS: usize = 80;

/// Number of attribute codes held by an attribute FIFO.
const CODES: usize = 20;

/// A character of the row buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Cell {
    pub character: u8,
    /// Whether an attribute code is read from the FIFO at this position
    pub reads_attribute: bool,
}

/// One of the two row buffers of the chip, along with its attribute FIFO.
///
/// The block diagram of the data sheet shows that a row buffer holds 80 words of 9 bits, and a FIFO 20 codes of 8 bits.
/// There is thus no place for the columns of the attributes. Instead, a column sets the ninth bit of a character, which
/// causes an attribute code to be read from the FIFO when the character is displayed (Interface, pp. 116-117). This is
/// the "read flag bit" of the functional description.
///
/// The column of an attribute thus has no relation to the code that follows:
/// - codes take effect in the order in which they are stored, but columns are effectively sorted
/// - attributes set at the same column only consume a single code, which shifts the following ones
/// - characters that precede the first column keep the attributes of the previous row
///
/// This is precisely what is seen on real machines. Monthly Micom (February 1981, p. 169) gives an example of shifted
/// codes on the PC-8001, Koichi Yasuoka describes the columns as a set and the codes as a sequence, after experiments
/// on the same machine, and Akira Kawamata, the author of "PC-8801 Programing" and M88 (cisc) reached the same
/// conclusion for the PC-8801. Other emulators that keep each pair together, such as MAME, require special cases.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct RowBuffer {
    #[cfg_attr(feature = "state", serde(with = "crate::state::array"))]
    cells: [Cell; COLUMNS],
    #[cfg_attr(feature = "state", serde(with = "crate::state::array"))]
    codes: [u8; CODES],
    special_control: SpecialControl,
    /// Whether the last column written identifies a special control character
    special_column: bool,
}

impl RowBuffer {
    /// Stores one byte of a row, given its position in the transfer.
    ///
    /// More than 80 characters or 20 attributes are prohibited (technical memo), and what the chip does with them
    /// is unknown. Here, those that do not fit are lost. The Intel 8275 overwrites the first codes instead, but its
    /// FIFO holds 16 of them, which a pointer of 4 bits goes around by itself. One of 5 bits does not for 20 codes.
    pub fn write(&mut self, position: u16, value: u8, format: &ScreenFormat) {
        if position == 0 {
            self.special_control = SpecialControl::default();
        }

        let characters = u16::from(format.characters);
        if position < characters {
            // The flag is stored along with the character, which resets the one of the previous row.
            if let Some(cell) = self.cells.get_mut(usize::from(position)) {
                *cell = Cell { character: value, reads_attribute: false };
            }
            return;
        }

        let position = position - characters;
        let index = position / 2;
        let is_last = index + 1 == u16::from(format.attributes);

        if position % 2 == 0 {
            // Bit 7 is ignored, as confirmed by okuyam2y on a PC-8801FH. This explains why N88-BASIC is able to mark
            // unused attributes with the column 80h: it is the same as column 0 to the chip. The first code of the row
            // then takes effect at column 0 whatever its own column, which "PC-8801 Programing" describes as a rule,
            // and Akira Kawamata as a consequence of the unused attributes.
            // Columns past the end of the row buffer do not exist, so they can be used for the same purpose.
            if let Some(cell) = self.cells.get_mut(usize::from(value & 0x7F)) {
                cell.reads_attribute = true;
            }
            self.special_column = is_last && SpecialControl::is_special_column(value);
        } else {
            // The data sheet states that special control characters are stored into the FIFO as well.
            if let Some(code) = self.codes.get_mut(usize::from(index)) {
                *code = value;
            }
            if self.special_column {
                self.special_control = value.into();
            }
        }
    }

    /// Returns the character displayed at the given column.
    pub fn cell(&self, column: u8) -> Cell {
        self.cells.get(usize::from(column)).copied().unwrap_or_default()
    }

    /// Returns an attribute code from its position in the FIFO.
    pub fn code(&self, index: usize) -> Option<u8> {
        self.codes.get(index).copied()
    }

    /// Returns the special control character of the row, which has no effect if there was none.
    pub fn special_control(&self) -> SpecialControl {
        self.special_control
    }
}

impl Default for RowBuffer {
    fn default() -> Self {
        RowBuffer {
            cells: [Cell::default(); COLUMNS],
            codes: [0; CODES],
            special_control: SpecialControl::default(),
            special_column: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(bytes: &[u8], format: &ScreenFormat) -> RowBuffer {
        let mut buffer = RowBuffer::default();
        for (position, &value) in (0..).zip(bytes) {
            buffer.write(position, value, format);
        }
        buffer
    }

    /// Characters are followed by columns, which set flags, and codes, which enter the FIFO (data sheet).
    #[test]
    fn row_contents() {
        let format = ScreenFormat::default();
        let mut bytes: Vec<u8> = (0..80).collect();
        bytes.extend([0x05, 0xAA, 0x80, 0xBB, 0x50, 0xCC]);
        let mut buffer = fill(&bytes, &format);

        for column in 0..80 {
            let reads_attribute = column == 0 || column == 5;
            assert_eq!(buffer.cell(column), Cell { character: column, reads_attribute });
        }
        assert_eq!(buffer.cell(80), Cell::default());
        assert_eq!(
            [buffer.code(0), buffer.code(1), buffer.code(2)],
            [Some(0xAA), Some(0xBB), Some(0xCC)]
        );
        assert_eq!(buffer.code(20), None);

        // Writing a character resets the flag.
        buffer.write(5, 5, &format);
        assert_eq!(buffer.cell(5), Cell { character: 5, reads_attribute: false });
    }

    /// Bytes that do not fit in the buffers are ignored.
    #[test]
    fn excess_bytes() {
        let mut format = ScreenFormat::default();
        format.set_parameter(0, 0xFF);
        format.set_parameter(4, 0x1F);

        let buffer = fill(&vec![0xE0; usize::from(format.bytes_per_row())], &format);
        assert_eq!(buffer.cell(79).character, 0xE0);
        assert_eq!(buffer.code(19), Some(0xE0));
    }

    /// Only the last attribute of a row may be a special control character (okuyam2y, PC-8801FH).
    #[test]
    fn special_control_position() {
        let mut format = ScreenFormat::default();
        format.set_parameter(4, 1);

        let mut bytes = vec![0; 80];
        bytes.extend([0x60, 0x07, 0x50, 0x07]);
        assert_eq!(fill(&bytes, &format).special_control(), SpecialControl::default());

        bytes[80..].copy_from_slice(&[0x50, 0x07, 0x60, 0x02]);
        let mut buffer = fill(&bytes, &format);
        assert_eq!(buffer.special_control(), SpecialControl::from(2));

        // It belongs to a single row.
        buffer.write(0, 0, &format);
        assert_eq!(buffer.special_control(), SpecialControl::default());
    }
}

/// The keyboard, which is a matrix of 10 rows of 8 keys (schematic, p. 1).
///
/// Every row corresponds to an I/O port, and every key to a bit of it, which is 0 when the key is pressed. Some keys share
/// a position: both SHIFT keys, and the RETURN keys of the main and of the numeric pads.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Keyboard {
    /// The keys that are pressed in every row, with one bit per column.
    pressed: [u8; Self::ROWS],
}

impl Keyboard {
    /// The row and the column of the RETURN keys.
    pub const RETURN: (usize, usize) = (1, 7);
    /// The row and the column of the GRAPH key.
    pub const GRAPH: (usize, usize) = (8, 4);
    /// The row and the column of the カナ key.
    pub const KANA: (usize, usize) = (8, 5);
    /// The row and the column of the SHIFT keys.
    pub const SHIFT: (usize, usize) = (8, 6);
    /// The row and the column of the CTRL key.
    pub const CTRL: (usize, usize) = (8, 7);
    /// The row and the column of the STOP key.
    pub const STOP: (usize, usize) = (9, 0);

    const ROWS: usize = 10;

    /// The keys that are in series with a diode, which only lets them pull their column down when their row is low:
    /// GRAPH, カナ, SHIFT and CTRL.
    ///
    /// The keyboard of the PC-8001mkII is assumed to have the same ones. The schematic that GORRY traced from a real
    /// one has a diode on I rather than on カナ (<https://github.com/gorry/P8MK2KB>), but comes with a warning that it
    /// was not verified in detail. The PC-8801mkII also has them on these four keys, as they are meant to be held with
    /// others (PC-Techknow 8801mkII, 1985, pp. 67 and 316).
    const DIODES: (usize, u8) = (8, 0b1111_0000);

    /// Presses or releases the key at the given position in the matrix.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside of the matrix.
    pub fn set_key(&mut self, row: usize, column: usize, is_pressed: bool) {
        assert!(row < Self::ROWS && column < 8, "invalid keyboard position ({row}, {column})");
        if is_pressed {
            self.pressed[row] |= 1 << column;
        } else {
            self.pressed[row] &= !(1 << column);
        }
    }

    /// Reads a row, as selected by address lines A0-A3 through a BCD decoder (IC69).
    /// The columns are pulled up, so they are high for addresses that do not select any row.
    ///
    /// The decoder pulls the selected row down, and leaves the other ones floating. A key connects its row to its column,
    /// so a column that is low in turn pulls down the other rows that have a key pressed in it, and with them the columns
    /// of their other keys. This is how three keys at the corners of a rectangle make the fourth one appear as pressed.
    /// The diodes prevent it in one direction: a column cannot pull down a row through them.
    pub(super) fn read(&self, address: u8) -> u8 {
        let selected = usize::from(address & 0x0F);
        if selected >= Self::ROWS {
            return 0xFF;
        }

        // The selected row pulls down the columns of all its keys, including those with a diode.
        let mut low_columns = self.pressed[selected];
        loop {
            let mut columns = low_columns;
            for (row, pressed) in self.pressed.iter().enumerate() {
                let diodes = if row == Self::DIODES.0 { Self::DIODES.1 } else { 0 };
                if pressed & !diodes & low_columns != 0 {
                    columns |= pressed;
                }
            }
            if columns == low_columns {
                return !columns;
            }
            low_columns = columns;
        }
    }
}

impl Default for Keyboard {
    fn default() -> Self {
        Self { pressed: [0; Self::ROWS] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyboard(keys: &[(usize, usize)]) -> Keyboard {
        let mut keyboard = Keyboard::default();
        for &(row, column) in keys {
            keyboard.set_key(row, column, true);
        }
        keyboard
    }

    /// A and C are in row 2, and I is in the same column as A in row 3, so K appears in the column of C in row 3.
    #[test]
    fn phantom_key() {
        let keyboard = keyboard(&[(2, 1), (2, 3), (3, 1)]);
        assert_eq!(!0b1010, keyboard.read(2));
        assert_eq!(!0b1010, keyboard.read(3));
        assert_eq!(0xFF, keyboard.read(4));
    }

    /// Two keys do not affect each other, whether or not they share a row or a column.
    #[test]
    fn two_keys() {
        let keyboard = keyboard(&[(2, 1), (3, 1)]);
        assert_eq!(!0b0010, keyboard.read(2));
        assert_eq!(!0b0010, keyboard.read(3));
    }

    /// SHIFT shares its row with HOME, and its column with F. Without its diode, the column that F pulls down would
    /// reach the row of SHIFT, and HOME would make @ appear next to F.
    #[test]
    fn diode_blocks_column_to_row() {
        let keyboard = keyboard(&[Keyboard::SHIFT, (8, 0), (2, 6)]);
        assert_eq!(!0b0100_0000, keyboard.read(2));
        assert_eq!(!0b0100_0001, keyboard.read(8));
    }

    /// The diode still conducts once another key pulls its row down: H does so through HOME, which is in its column,
    /// so SHIFT makes N appear next to H.
    #[test]
    fn diode_conducts_row_to_column() {
        let keyboard = keyboard(&[(3, 0), (8, 0), Keyboard::SHIFT]);
        assert_eq!(!0b0100_0001, keyboard.read(3));
        assert_eq!(!0b0100_0001, keyboard.read(8));
    }
}

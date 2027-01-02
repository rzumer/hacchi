use crate::circuits::keyboard::{low_columns, Row};

/// The keyboard, which is a matrix of 12 rows of 8 keys (K88 pp. 250-251).
///
/// Every row corresponds to an I/O port, and every key to a bit of it, which is 0 when the key is pressed. The first 10
/// rows are those of the PC-8001. Both SHIFT keys share a position, as do the RETURN keys of the main and of the
/// numeric pads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keyboard {
    /// The keys that are pressed in every row, with one bit per column.
    pressed: [u8; Self::ROWS],
}

impl Keyboard {
    const ROWS: usize = 12;

    /// The keys that are in series with a diode, which only lets them pull their column down when their row is low:
    /// GRAPH, カナ, both SHIFT keys, CTRL and CAPS.
    const DIODES: [u8; Self::ROWS] = [0, 0, 0, 0, 0, 0, 0, 0, 0b1111_0000, 0, 0b1000_0000, 0];

    /// Presses the keys at the given positions, and releases all others.
    ///
    /// # Panics
    ///
    /// Panics if a position is not in the matrix.
    pub fn set_keys(&mut self, keys: &[(usize, usize)]) {
        self.pressed = [0; Self::ROWS];
        keys.iter().for_each(|&(row, column)| self.set_key(row, column, true));
    }

    /// Presses or releases the key at the given position.
    ///
    /// # Panics
    ///
    /// Panics if the position is not in the matrix.
    pub fn set_key(&mut self, row: usize, column: usize, is_pressed: bool) {
        assert!(row < Self::ROWS && column < 8, "invalid keyboard position ({row}, {column})");
        if is_pressed {
            self.pressed[row] |= 1 << column;
        } else {
            self.pressed[row] &= !(1 << column);
        }
    }

    /// Reads a row, as selected by address lines A0-A3 through a decoder in the keyboard. The columns are pulled up, so
    /// they are high for addresses that do not select any row.
    pub(super) fn read(&self, address: u8) -> u8 {
        let columns = *self.pressed.get(usize::from(address & 0x0F)).unwrap_or(&0);
        let rows = self.pressed.iter().zip(Self::DIODES);
        !low_columns(columns, rows.map(|(pressed, diodes)| Row::new(*pressed, diodes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows() {
        let mut keyboard = Keyboard::default();
        for row in 0..Keyboard::ROWS {
            keyboard.set_keys(&[(row, row % 8)]);
            for address in 0..0x10 {
                let expected = if address == row { !(1 << (row % 8)) } else { 0xFF };
                assert_eq!(expected, keyboard.read(address as u8));
            }
        }
    }

    /// Three keys at the corners of a rectangle make the fourth one appear as pressed. The diode of CAPS prevents this
    /// where the current would have to come back through this key.
    #[test]
    fn phantom_keys() {
        let mut keyboard = Keyboard::default();
        keyboard.set_keys(&[(2, 1), (2, 3), (3, 1)]);
        assert_eq!(!0b1010, keyboard.read(3));
        // The key at (0A, 7) is CAPS.
        keyboard.set_keys(&[(10, 7), (10, 0), (7, 7)]);
        assert_eq!(!0b1000_0000, keyboard.read(7));
        assert_eq!(!0b1000_0001, keyboard.read(10));
    }
}

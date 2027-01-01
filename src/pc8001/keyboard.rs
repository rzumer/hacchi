/// A joystick interface only drives the selected row. An external keyboard also connects columns
/// through closed contacts on other rows.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum PortInput {
    #[default]
    None,
    Joystick([u8; 16]),
    Keyboard([u8; 12]),
}

/// The keyboard, which is a matrix of 10 rows of 8 keys (schematic, p. 1).
///
/// Every row corresponds to an I/O port, and every key to a bit of it, which is 0 when the key is pressed. Some keys
/// share a position: both SHIFT keys, and the RETURN keys of the main and of the numeric pads.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Keyboard {
    /// The keys that are pressed in every row, with one bit per column.
    pressed: [u8; Self::ROWS],
    is_tab_pressed: bool,
    /// The flip-flop that lets the TAB key pull down the column of I.
    is_tab_latched: bool,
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
    /// The position that stands for the TAB key of the PC-8001mkII and of the PC-8001mkIISR, which is outside of the
    /// matrix.
    ///
    /// It has the effect of CTRL and I (PC-8001mkII User's Manual, p. 4-5). Gates pull down the columns of these keys
    /// when their rows are read. That of I depends on a flip-flop, which is set at the end of the first read of its row
    /// with TAB pressed, and cleared when the key is released (schematic by GORRY, <https://github.com/gorry/P8MK2KB>).
    /// The text on the same page says that I is only pressed during the first read, but BASIC would never see TAB then,
    /// since it reads a row until it gets the same value twice (N-BASIC 1089). BASIC reads the row of CTRL first, so it
    /// would see I without CTRL if the key was pressed between both reads and there was no flip-flop.
    ///
    /// No source shows what drives the line that enables the clock of the flip-flop. It is assumed to be the read
    /// signal of the keyboard, since any access to an address that ends in 3 could set the flip-flop otherwise.
    ///
    /// The two machines have the same keyboard: photographs of its board show the same number, TC-824 M-694715, and the
    /// three chips of this circuit at the same places (<https://electrelic.com/electrelic/node/201> and
    /// <https://posfie.com/@mucom88/p/VW6Im9D?page=3>). N80SR-BASIC also reads a TAB key at port 0A, which is that of
    /// the PC-8801mkII. The PORT connector of the PC-8001mkIISR takes its keyboard (マイコンBASICマガジン, March 1985,
    /// p. 32).
    pub const TAB: (usize, usize) = (10, 0);

    const I: (usize, usize) = (3, 1);
    const ROWS: usize = 10;

    /// The keys that are in series with a diode, which only lets them pull their column down when their row is low:
    /// GRAPH, カナ, SHIFT and CTRL.
    ///
    /// The keyboard of the PC-8001mkII is assumed to have the same ones. The schematic that GORRY traced from a real
    /// one has a diode on I rather than on カナ (<https://github.com/gorry/P8MK2KB>), but comes with a warning that it
    /// was not verified in detail. The PC-8801mkII also has them on these four keys, as they are meant to be held with
    /// others (PC-Techknow 8801mkII, 1985, pp. 67 and 316). An adapter on the PORT connector of the PC-8001mkIISR,
    /// which has the same keyboard, disables the same four keys (see [`super::mk2::sr`]).
    const DIODES: (usize, u8) = (8, 0b1111_0000);

    /// Presses the keys at the given positions, and releases all others.
    ///
    /// # Panics
    ///
    /// Panics if a position is neither in the matrix nor that of the TAB key.
    pub fn set_keys(&mut self, keys: &[(usize, usize)]) {
        self.pressed = [0; Self::ROWS];
        self.is_tab_pressed = false;
        keys.iter().for_each(|&(row, column)| self.set_key(row, column, true));
        self.is_tab_latched &= self.is_tab_pressed;
    }

    /// Presses or releases the key at the given position.
    ///
    /// # Panics
    ///
    /// Panics if the position is neither in the matrix nor that of the TAB key.
    pub fn set_key(&mut self, row: usize, column: usize, is_pressed: bool) {
        if (row, column) == Self::TAB {
            self.is_tab_pressed = is_pressed;
            self.is_tab_latched &= is_pressed;
            return;
        }
        assert!(row < Self::ROWS && column < 8, "invalid keyboard position ({row}, {column})");
        if is_pressed {
            self.pressed[row] |= 1 << column;
        } else {
            self.pressed[row] &= !(1 << column);
        }
    }

    /// Reads a row, as selected by address lines A0-A3 through a BCD decoder (IC69), including the device on the PORT
    /// connector of a PC-8001mkIISR (see [`super::mk2::sr`]).
    /// The columns are pulled up, so they are high for addresses that do not select any row.
    ///
    /// The decoder pulls the selected row down, and leaves the other ones floating. A key connects its row to its
    /// column, so a column that is low in turn pulls down the other rows that have a key pressed in it, and with them
    /// the columns of their other keys. This is how three keys at the corners of a rectangle make the fourth one appear
    /// as pressed. The diodes prevent it in one direction: a column cannot pull down a row through them.
    ///
    /// The PC-8801mkII keyboard has its own 74159 decoder. Only the eight columns are shared with the internal
    /// keyboard, so each can pull down rows of the other through closed contacts. An unselected row on one keyboard
    /// does not directly pull down the same row on the other.
    ///
    /// PC-Techknow 8801mkII (1985, p. 316, fig. 11) shows diodes on every key of column 7, on GRAPH, カナ, both
    /// SHIFT keys and the numeric minus key. Both RETURN keys share a position, as do both SHIFT keys. The external
    /// TAB key is a normal contact at port 0A, without the gates of the internal one.
    ///
    /// The keyboard of the first PC-8801 has the same keys at the same positions, but only six diodes (川村, PC-8801
    /// N88-BASIC 解析マニュアル, 1982, p. 251). It does not fit the PORT connector, as its plug has 14 pins
    /// (<https://qiita.com/Arei1126/items/e01e8c096786dd07aaac>), and the connector 13
    /// (<https://pasopia700.blogspot.com/2013/11/80srusb.html>).
    pub(super) fn read(&self, address: u8, port: &PortInput) -> u8 {
        // A row that is low pulls down the columns of all its keys, including those with a diode, and that of CTRL or I
        // through the gates of TAB.
        let mut rows = self.pressed;
        rows[Self::CTRL.0] |= u8::from(self.is_tab_pressed) << Self::CTRL.1;
        rows[Self::I.0] |= u8::from(self.is_tab_latched) << Self::I.1;
        let selected = usize::from(address & 0x0F);
        let mut low_columns = *rows.get(selected).unwrap_or(&0);
        let external: &[u8] = match port {
            PortInput::None => &[],
            PortInput::Joystick(contacts) => {
                low_columns |= contacts[selected];
                &[]
            }
            PortInput::Keyboard(keys) => {
                low_columns |= keys.get(selected).unwrap_or(&0);
                keys
            }
        };
        loop {
            let mut columns = low_columns;
            for (row, pressed) in self.pressed.iter().enumerate() {
                let diodes = if row == Self::DIODES.0 { Self::DIODES.1 } else { 0 };
                if pressed & !diodes & low_columns != 0 {
                    columns |= rows[row];
                }
            }
            for (row, pressed) in external.iter().enumerate() {
                let diodes = match row {
                    8 => 0xF0,
                    10 => 0xA0,
                    _ => 0x80,
                };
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

    /// Ends the read of a row, which clocks the flip-flop of the TAB key.
    pub(super) fn end_read(&mut self, address: u8) {
        if usize::from(address & 0x0F) == Self::I.0 {
            self.is_tab_latched = self.is_tab_pressed;
        }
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
        assert_eq!(!0b1010, keyboard.read(2, &PortInput::None));
        assert_eq!(!0b1010, keyboard.read(3, &PortInput::None));
        assert_eq!(0xFF, keyboard.read(4, &PortInput::None));
    }

    /// Two keys do not affect each other, whether or not they share a row or a column.
    #[test]
    fn two_keys() {
        let keyboard = keyboard(&[(2, 1), (3, 1)]);
        assert_eq!(!0b0010, keyboard.read(2, &PortInput::None));
        assert_eq!(!0b0010, keyboard.read(3, &PortInput::None));
    }

    /// SHIFT shares its row with HOME, and its column with F. Without its diode, the column that F pulls down would
    /// reach the row of SHIFT, and HOME would make @ appear next to F.
    #[test]
    fn diode_blocks_column_to_row() {
        let keyboard = keyboard(&[Keyboard::SHIFT, (8, 0), (2, 6)]);
        assert_eq!(!0b0100_0000, keyboard.read(2, &PortInput::None));
        assert_eq!(!0b0100_0001, keyboard.read(8, &PortInput::None));
    }

    /// TAB presses CTRL, and I from the second read of its row on, until it is released. Unlike the contact of I, it
    /// does not connect the column of this key to its row, so A and K do not make C appear. It still reacts when other
    /// keys pull this row down, so C and K make A appear.
    #[test]
    fn tab() {
        let mut keyboard = Keyboard::default();
        for _ in 0..2 {
            keyboard.set_keys(&[Keyboard::TAB]);
            assert_eq!(!0b1000_0000, keyboard.read(8, &PortInput::None));
            assert_eq!(0xFF, keyboard.read(3, &PortInput::None));
            // The other rows do not matter.
            keyboard.end_read(8);
            assert_eq!(0xFF, keyboard.read(3, &PortInput::None));
            keyboard.end_read(3);
            keyboard.set_keys(&[Keyboard::TAB]);
            assert_eq!(!0b0010, keyboard.read(3, &PortInput::None));
            keyboard.set_keys(&[Keyboard::TAB, (2, 1), (3, 3)]);
            assert_eq!([!0b0010, !0b1010], [2, 3].map(|row| keyboard.read(row, &PortInput::None)));
            keyboard.set_keys(&[Keyboard::TAB, (2, 3), (3, 3)]);
            assert_eq!([!0b1010; 2], [2, 3].map(|row| keyboard.read(row, &PortInput::None)));
            keyboard.end_read(3);
            keyboard.set_keys(&[]);
            assert_eq!([0xFF; 2], [3, 8].map(|row| keyboard.read(row, &PortInput::None)));
        }
    }

    /// The diode still conducts once another key pulls its row down: H does so through HOME, which is in its column,
    /// so SHIFT makes N appear next to H.
    #[test]
    fn diode_conducts_row_to_column() {
        let keyboard = keyboard(&[(3, 0), (8, 0), Keyboard::SHIFT]);
        assert_eq!(!0b0100_0001, keyboard.read(3, &PortInput::None));
        assert_eq!(!0b0100_0001, keyboard.read(8, &PortInput::None));
    }
}

//! The matrix of a keyboard, where each key that is pressed connects its row to its column.
//!
//! The decoder of the keyboard pulls the selected row down, and leaves the other ones floating. A column that is low in
//! turn pulls down the other rows that have a key pressed in it, and with them the columns of their other keys. This is
//! how three keys at the corners of a rectangle make the fourth one appear as pressed. A diode in series with a key
//! prevents the column from pulling down the row through it, but not the row from pulling down the column.

/// The keys that are pressed in a row, with one bit per column.
#[derive(Clone, Copy)]
pub struct Row {
    /// The columns that are low once the row is.
    pub columns: u8,
    /// Those that pull the row down, as no diode prevents it.
    pub return_columns: u8,
}

impl Row {
    /// Returns a row with the given keys pressed, some of which are in series with a diode.
    pub fn new(pressed: u8, diodes: u8) -> Self {
        Self { columns: pressed, return_columns: pressed & !diodes }
    }
}

/// Returns the columns that are low, given those that the selected row pulls down, and all the rows that share them.
pub fn low_columns(mut columns: u8, rows: impl Iterator<Item = Row> + Clone) -> u8 {
    loop {
        let low_rows = rows.clone().filter(|row| row.return_columns & columns != 0);
        let low_columns = low_rows.fold(columns, |columns, row| columns | row.columns);
        if low_columns == columns {
            return columns;
        }
        columns = low_columns;
    }
}

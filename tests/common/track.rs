//! Helpers to read the cells of a track.

use hacchi::disk::{Density, TrackByte};

/// Reads the byte whose first cell is at the given position. In FM, the clock and the data of a bit take two cells
/// each, with the transition in the second one.
pub fn read_byte(cells: &[bool], density: Density, position: usize) -> TrackByte {
    let cell = |offset: usize| cells[(position + offset) % cells.len()];
    let (step, first) = if density == Density::Mfm { (1, 0) } else { (2, 1) };
    let bits = |start: usize| {
        (0..8).fold(0, |byte, bit| byte << 1 | u8::from(cell((2 * bit + start) * step + first)))
    };
    let (clock, value) = (bits(0), bits(1));
    // The bytes with missing clock bits and their clock bits (Standard Microsystems, FDC176X, 1983 Data Catalog,
    // p. 352).
    let is_mark = match density {
        Density::Mfm => matches!((value, clock), (0xA1, 0x0A) | (0xC2, 0x14)),
        Density::Fm => {
            matches!((value, clock), (0xFE | 0xFB | 0xF8, 0xC7) | (0xFC, 0xD7))
                && !(0..32).step_by(2).any(cell)
        }
    };
    TrackByte { value, is_mark }
}

//! The cells of a track. A bit takes two cells, one for the clock and one for the data, each with or without a flux
//! transition. Address marks are the only bytes with missing clock bits.

use super::{mark, Density, TrackByte};

/// The number of cells of a byte.
pub const BYTE_CELLS: usize = 16;

/// Returns the bytes of address marks that are recorded with clock bits missing, with their cells (Standard
/// Microsystems, FDC176X, 1983 Data Catalog, p. 352).
fn marks(density: Density) -> &'static [(u8, u16)] {
    match density {
        // The clock bits between bits 3 and 2 of A1 and between bits 4 and 3 of C2 are missing.
        Density::Mfm => &[(mark::MFM_SYNC, 0x4489), (mark::MFM_INDEX_SYNC, 0x5224)],
        // The clock bits are D7 for the index address mark and C7 for the others, rather than FF.
        Density::Fm => &[
            (mark::ID, 0xF57E),
            (mark::DATA, 0xF56F),
            (mark::DELETED_DATA, 0xF56A),
            (mark::INDEX, 0xF77A),
        ],
    }
}

/// Returns the byte that has the given cells, whose even bits are those of the data.
pub fn decode(density: Density, cells: u16) -> TrackByte {
    TrackByte {
        value: (0..8).fold(0, |value, bit| value | (cells >> bit) as u8 & 1 << bit),
        is_mark: marks(density).iter().any(|(_, mark)| *mark == cells),
    }
}

/// Returns the cells of a byte that follows the given data bit.
pub fn encode(density: Density, byte: TrackByte, last_bit: bool) -> u16 {
    let mark = marks(density).iter().find(|(value, _)| byte.is_mark && *value == byte.value);
    if let Some((_, cells)) = mark {
        return *cells;
    }
    let data = (0..8).fold(0, |data, bit| data | u16::from(byte.value & 1 << bit) << bit);
    let clock = match density {
        Density::Fm => 0x5555,
        // The clock bits are those between two bits 0.
        Density::Mfm => !(data | data >> 2 | u16::from(last_bit) << 14) & 0x5555,
    };
    clock << 1 | data
}

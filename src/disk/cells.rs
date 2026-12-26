//! The cells of a track, which last 2 µs at 300 revolutions per minute, each with or without a flux transition. In MFM,
//! a bit takes two cells, one for the clock and one for the data. In FM, both last twice as long, so that each takes
//! two cells, with its transition in the second one. Address marks are the only bytes with missing clock bits.

use super::{mark, Density, TrackByte};

/// Returns the bytes of address marks that are recorded with clock bits missing, with their cells (Standard
/// Microsystems, FDC176X, 1983 Data Catalog, p. 352).
fn marks(density: Density) -> &'static [(u8, u32)] {
    match density {
        // The clock bits between bits 3 and 2 of A1 and between bits 4 and 3 of C2 are missing.
        Density::Mfm => &[(mark::MFM_SYNC, 0x4489), (mark::MFM_INDEX_SYNC, 0x5224)],
        // The clock bits are D7 for the index address mark and C7 for the others, rather than FF.
        Density::Fm => &[
            (mark::ID, 0x5511_1554),
            (mark::DATA, 0x5511_1455),
            (mark::DELETED_DATA, 0x5511_1444),
            (mark::INDEX, 0x5515_1544),
        ],
    }
}

/// Returns the byte that has the given cells, if it lacks clock bits.
pub fn mark(density: Density, cells: u32) -> Option<u8> {
    marks(density).iter().find(|(_, mark)| *mark == cells).map(|(value, _)| *value)
}

/// Returns the byte that has the given cells, of which the last one of each bit is that of the data.
pub fn decode(density: Density, cells: u32) -> TrackByte {
    let bit_cells = density.byte_cells() / 8;
    TrackByte {
        value: (0..8)
            .fold(0, |value, bit| value | (cells >> (bit * (bit_cells - 1))) as u8 & 1 << bit),
        is_mark: mark(density, cells).is_some(),
    }
}

/// Returns the cells of a byte that follows the given data bit.
pub fn encode(density: Density, byte: TrackByte, last_bit: bool) -> u32 {
    let mark = marks(density).iter().find(|(value, _)| byte.is_mark && *value == byte.value);
    if let Some((_, cells)) = mark {
        return *cells;
    }
    let bit_cells = density.byte_cells() / 8;
    let data = (0..8)
        .fold(0, |data, bit| data | u32::from(byte.value & 1 << bit) << (bit * (bit_cells - 1)));
    let clock = match density {
        Density::Fm => 0x4444_4444,
        // The clock bits are those between two bits 0.
        Density::Mfm => !(data << 1 | data >> 1 | u32::from(last_bit) << 15) & 0xAAAA,
    };
    clock | data
}

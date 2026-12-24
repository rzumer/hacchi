//! The cells of a track. A bit takes two cells, one for the clock and one for the data, each with or without a flux
//! transition.
//!
//! Address marks, the only bytes with missing clock bits, give the alignment of the bytes that follow them. A sector
//! whose data field contains the address marks of others, as some copy protections have, is read with the alignment of
//! each mark in turn, while a controller keeps that of the sector.

use super::{Density, Track, TrackByte};

/// The number of cells of a byte.
pub const BYTE_CELLS: usize = 16;

/// Returns whether the cells of a byte are those of an address mark, which lack clock bits.
fn is_mark(density: Density, cells: u16) -> bool {
    match density {
        // A1 without the clock bit between its fifth and sixth bits (Standard Microsystems, FDC179X, 1983 Data
        // Catalog, p. 366).
        Density::Mfm => cells == 0x4489,
        // FE, FB and F8 with the clock bits C7 rather than FF (Intel, "8271", 1981 Peripheral Design Handbook,
        // p. 1-134).
        Density::Fm => matches!(cells, 0xF57E | 0xF56F | 0xF56A),
    }
}

/// Decodes the cells of a revolution of the given length, which are followed by those of the next one. They are the
/// bits of each byte, from the most significant one. Returns `None` if there is no address mark.
pub fn decode(density: Density, cells: &[u8], revolution: usize) -> Option<Track> {
    // The positions of the first cell of each address mark, or of its three bytes A1 in MFM.
    let mut positions = Vec::new();
    let mut last_cells: u64 = 0;
    for (index, &byte) in cells.iter().enumerate().take(revolution / 8 + 3) {
        last_cells = last_cells << 8 | u64::from(byte);
        for bit in (0..8).rev() {
            let cells = last_cells >> bit;
            if is_mark(density, cells as u16) && !is_mark(density, (cells >> BYTE_CELLS) as u16) {
                let position = ((index + 1) * 8 - bit).checked_sub(BYTE_CELLS);
                positions.extend(position.filter(|&position| position < revolution));
            }
        }
    }
    // The bytes after the last mark go on until the first mark comes again.
    let first = *positions.first()?;
    positions.push((cells.len() * 8).min(first + revolution));

    let mut bytes: Vec<TrackByte> = positions
        .windows(2)
        .flat_map(|marks| (marks[0]..marks[1] + 1 - BYTE_CELLS).step_by(BYTE_CELLS))
        .map(|position| {
            let byte = |index| cells.get(position / 8 + index).copied().unwrap_or(0);
            let bits = u32::from_be_bytes([0, byte(0), byte(1), byte(2)]);
            let cells = (bits >> (8 - position % 8)) as u16;
            TrackByte {
                // The data bits are every other cell.
                value: (0..8).fold(0, |value, bit| value | (cells >> bit) as u8 & 1 << bit),
                is_mark: is_mark(density, cells),
            }
        })
        .collect();
    // The index hole comes before the first mark.
    let distance = (first / BYTE_CELLS).min(bytes.len());
    bytes.rotate_right(distance);
    Some(Track { density, bytes })
}

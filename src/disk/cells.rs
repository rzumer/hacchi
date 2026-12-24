//! The cells of a track. A bit takes two cells, one for the clock and one for the data, each with or without a flux
//! transition.
//!
//! Address marks, the only bytes with missing clock bits, give the alignment of the bytes that follow them. A sector
//! whose data field contains the address marks of others, as some copy protections have, is read with the alignment of
//! each mark in turn, while a controller keeps that of the sector.

use super::{mark, Density, Track, TrackByte};

/// The number of cells of a byte.
pub const BYTE_CELLS: usize = 16;

/// Returns the bytes of address marks that are recorded with clock bits missing, with their cells (Standard
/// Microsystems, FDC176X, 1983 Data Catalog, p. 352). The last one is that of the index address mark.
fn marks(density: Density) -> &'static [(u8, u16)] {
    match density {
        // The clock bit between two of the bits 0 is missing.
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

/// Returns the even bits of a number, which are the data bits of the cells of a byte.
pub fn even_bits(bits: u16) -> u8 {
    (0..8).fold(0, |even_bits, bit| even_bits | (bits >> bit) as u8 & 1 << bit)
}

/// Returns a number with the given even bits, and whose odd bits are 0.
pub fn spread_bits(even_bits: u8) -> u16 {
    (0..8).fold(0, |bits, bit| bits | u16::from(even_bits & 1 << bit) << bit)
}

/// Decodes the cells of a revolution of the given length, which are followed by those of the next one. They are the
/// bits of each byte, from the most significant one. Returns `None` if there is no address mark.
pub fn decode(density: Density, cells: &[u8], revolution: usize) -> Option<Track> {
    // A sector that goes past the index hole keeps its alignment, so the index address mark does not give one.
    let (_, aligned_marks) = marks(density).split_last()?;
    let is_aligned = |cells: u16| aligned_marks.iter().any(|(_, mark)| *mark == cells);
    // The positions of the first cell of each address mark, or of its three bytes A1 in MFM.
    let mut positions = Vec::new();
    let mut last_cells: u64 = 0;
    for (index, &byte) in cells.iter().enumerate().take(revolution / 8 + 3) {
        last_cells = last_cells << 8 | u64::from(byte);
        for bit in (0..8).rev() {
            let cells = last_cells >> bit;
            if is_aligned(cells as u16) && !is_aligned((cells >> BYTE_CELLS) as u16) {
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
                value: even_bits(cells),
                is_mark: marks(density).iter().any(|(_, mark)| *mark == cells),
            }
        })
        .collect();
    // The index hole comes before the first mark.
    let distance = (first / BYTE_CELLS).min(bytes.len());
    bytes.rotate_right(distance);
    Some(Track { density, bytes })
}

/// Encodes a track in cells, over one revolution, as [`decode`] takes them.
pub fn encode(track: &Track) -> Vec<u8> {
    let mut last_bit = track.bytes.last().map_or(0, |byte| u16::from(byte.value & 1));
    let mut cells = Vec::with_capacity(track.bytes.len() * BYTE_CELLS / 8);
    for byte in &track.bytes {
        let data = spread_bits(byte.value);
        let clock = match track.density {
            Density::Fm => 0x5555,
            // The clock bits are those between two bits 0.
            Density::Mfm => !(data | data >> 2 | last_bit << 14) & 0x5555,
        };
        last_bit = data & 1;
        let mark =
            marks(track.density).iter().find(|(value, _)| byte.is_mark && *value == byte.value);
        cells.extend(mark.map_or(clock << 1 | data, |(_, cells)| *cells).to_be_bytes());
    }
    cells
}

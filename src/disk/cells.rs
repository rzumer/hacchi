//! The cells of a track, which last 2 µs at 300 revolutions per minute, each with or without a flux transition. In MFM,
//! a bit takes two cells, one for the clock and one for the data. In FM, both last twice as long, so that each takes
//! two cells, with its transition in the second one. Address marks are the only bytes with missing clock bits.

use super::{crc, mark, Density, Id, Sector, TrackByte};

/// Returns the bytes of address marks that are recorded with clock bits missing, with their clock and data bits in turn
/// (Standard Microsystems, FDC176X, 1983 Data Catalog, p. 352).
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

/// Returns the byte that has the given clock and data bits, if it lacks clock bits.
pub fn mark(density: Density, bits: u16) -> Option<u8> {
    marks(density).iter().find(|(_, mark)| *mark == bits).map(|(value, _)| *value)
}

/// Returns the data bits among the clock and data bits of a byte.
pub fn data_bits(bits: u16) -> u8 {
    (0..8).fold(0, |value, bit| value | (bits >> bit) as u8 & 1 << bit)
}

/// Returns the clock and data bits that have the given cells. In FM, each is in the second one of two cells.
fn bits(density: Density, cells: u32) -> u16 {
    match density {
        Density::Mfm => cells as u16,
        Density::Fm => (0..16).fold(0, |bits, bit| bits | (cells >> bit) as u16 & 1 << bit),
    }
}

/// Returns the cells of a byte that follows the given data bit.
pub fn encode(density: Density, byte: TrackByte, last_bit: bool) -> u32 {
    let mark = marks(density).iter().find(|(value, _)| byte.is_mark && *value == byte.value);
    let data = (0..8).fold(0, |data, bit| data | u16::from(byte.value & 1 << bit) << bit);
    let bits = match (mark, density) {
        (Some((_, bits)), _) => *bits,
        (None, Density::Fm) => 0xAAAA | data,
        // The clock bits are those between two bits 0.
        (None, Density::Mfm) => {
            !(data << 1 | data >> 1 | u16::from(last_bit) << 15) & 0xAAAA | data
        }
    };
    match density {
        Density::Mfm => bits.into(),
        Density::Fm => (0..16).fold(0, |cells, bit| cells | u32::from(bits & 1 << bit) << bit),
    }
}

/// Returns a bit of a series of bytes, from the most significant one of the first byte.
fn bit(bits: &[u8], position: usize) -> bool {
    bits[position / 8] & 0x80 >> (position % 8) != 0
}

/// The cells of a track over one revolution, from the index hole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cells {
    /// The cells, as the bits of each byte from the most significant one.
    bits: Vec<u8>,
    /// The number of cells.
    length: usize,
}

impl Cells {
    /// Returns the given cells, each of which is whether it has a transition.
    pub fn new(cells: &[bool]) -> Self {
        let byte = |cells: &[bool]| {
            cells
                .iter()
                .enumerate()
                .fold(0, |bits, (cell, &bit)| bits | u8::from(bit) << (7 - cell))
        };
        Self { bits: cells.chunks(8).map(byte).collect(), length: cells.len() }
    }

    /// Returns whether each cell has a transition.
    pub fn iter(&self) -> impl Iterator<Item = bool> + '_ {
        (0..self.length).map(|position| bit(&self.bits, position))
    }

    /// Returns the number of cells.
    pub fn length(&self) -> usize {
        self.length
    }

    /// Reads the byte whose first cell is at the given position, as the track turns.
    fn read(&self, density: Density, position: usize) -> u8 {
        let position = position % self.length;
        let count = density.byte_cells();
        let cells = match self.bits.get(position / 8..).and_then(<[u8]>::first_chunk) {
            Some(&bits) if position + count <= self.length => {
                (u64::from_be_bytes(bits) << (position % 8) >> (64 - count)) as u32
            }
            _ => (position..position + count).fold(0, |cells, position| {
                cells << 1 | u32::from(bit(&self.bits, position % self.length))
            }),
        };
        data_bits(bits(density, cells))
    }

    /// Returns the sectors that a controller can find on the track, in their order from the index. The data field of
    /// a sector is the one that follows its ID field before the next ID field, even if the µPD765A does not find it
    /// (see `fdc/execution.rs`). It is read with the size that the ID field gives, from the track as it turns. Weak
    /// cells have no transition.
    ///
    /// Each comes with the positions of the address marks of its ID field and of its data field. Without a data field,
    /// the second one is that of the next address mark.
    pub fn sectors(&self) -> Vec<(Sector, [usize; 2])> {
        let track_density = self.density();
        let marks: Vec<_> = self.address_marks().collect();
        let (mut sectors, mut data_end) = (Vec::new(), 0);
        for (index, &(id_position, density, mark)) in marks.iter().enumerate() {
            if mark != mark::ID {
                continue;
            }
            let (id, has_id_error) = self.read_field(density, id_position, 4);
            // The cells of an ID address mark in FM can be the data of an MFM sector.
            if density != track_density && (has_id_error || id_position < data_end) {
                continue;
            }
            let id = Id { c: id[0], h: id[1], r: id[2], n: id[3] };
            // The data field can be after the index hole. With a size code from 8 up, the µPD765A reads 32768 bytes
            // (roudoudou, "A la découverte du FDC", episode 5, 64nops, 2021).
            let mut next_marks = marks[index + 1..].iter().chain(&marks[..=index]);
            let &(position, _, next) = next_marks.find(|mark| mark.1 == density).unwrap();
            let data = matches!(next, mark::DATA | mark::DELETED_DATA)
                .then(|| self.read_field(density, position, 128 << id.n.min(8)));
            if let Some((data, _)) = &data {
                data_end = data_end.max(position + data.len() * density.byte_cells());
            }
            let is_deleted = next == mark::DELETED_DATA;
            let sector = Sector { id, density, is_deleted, has_id_error, data };
            sectors.push((sector, [id_position, position]));
        }
        sectors
    }

    /// Reads the field of the given length whose address mark is at the given position, and returns whether its CRC is
    /// wrong.
    fn read_field(&self, density: Density, position: usize, length: usize) -> (Vec<u8>, bool) {
        let mark_length = if density == Density::Mfm { 4 } else { 1 };
        let bytes = (0..mark_length + length + 2)
            .map(|index| self.read(density, position + index * density.byte_cells()));
        let bytes: Vec<u8> = bytes.collect();
        let has_error = crc(bytes.iter().copied()) != 0;
        (bytes[mark_length..][..length].to_vec(), has_error)
    }

    /// Returns the density of the address marks of the track. If it has some in both, it is MFM, as the data of an MFM
    /// sector can have those in FM: the bytes F5 and 7E have the same cells as an ID address mark.
    pub fn density(&self) -> Density {
        let has_marks = |density| self.address_marks().any(|mark| mark.1 == density);
        if !has_marks(Density::Mfm) && has_marks(Density::Fm) {
            Density::Fm
        } else {
            Density::Mfm
        }
    }

    /// Returns the position, the density and the value of each ID and data address mark. In MFM, the position is that
    /// of the first of the three bytes A1 before the mark.
    pub fn address_marks(&self) -> impl Iterator<Item = (usize, Density, u8)> + '_ {
        let mut last_cells: u64 = 0;
        (0..self.length + 63).filter_map(move |position| {
            last_cells = last_cells << 1 | u64::from(bit(&self.bits, position % self.length));
            let position = position.checked_sub(63)?;
            // The last 64 cells are those of an address mark in MFM, with its three bytes A1. In FM, a mark only has
            // the first 32.
            let (density, mark) = if last_cells >> 16 == 0x4489_4489_4489 {
                (Density::Mfm, data_bits(last_cells as u16))
            } else {
                let cells = (last_cells >> 32) as u32;
                // The first one of each two cells has no transition.
                let bits = (cells & 0xAAAA_AAAA == 0).then(|| bits(Density::Fm, cells))?;
                (Density::Fm, mark(Density::Fm, bits)?)
            };
            matches!(mark, mark::ID | mark::DATA | mark::DELETED_DATA)
                .then_some((position, density, mark))
        })
    }

    /// Returns whether the track has an ID field. In FM, it must be without errors, as its address mark is a single
    /// byte that the noise of an unformatted track can have by chance.
    pub fn is_formatted(&self) -> bool {
        let is_valid =
            |density, position| density == Density::Mfm || !self.read_field(density, position, 4).1;
        let mut marks = self.address_marks();
        self.length > 0
            && marks
                .any(|(position, density, mark)| mark == mark::ID && is_valid(density, position))
    }
}

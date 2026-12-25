//! Floppy disks and the drives that turn them.
//!
//! A disk holds the cells of its tracks (see `cells.rs`), from which a disk controller reads bytes. The bytes can start
//! at any cell, as each write to a track starts wherever the disk is, so that a controller aligns them with the address
//! marks, which it finds because they are recorded with clock bits missing.
//!
//! Weak cells are read differently at each revolution. Copy protections use them, as a copy always reads the same.
//!
//! Disk images in the D88 format ([`d88`]) only hold the fields that a controller reads from each sector. Their tracks
//! are laid out again here with the format of IBM's System 34, which NEC's µPD765A writes in MFM (1984 Microcomputer
//! Catalog, p. 6-13), and the gaps that NEC and the firmware of the PC-8031-2W use on disks of 5¼ inch.

mod cells;
pub mod d88;
mod drive;
pub mod hfe;
pub mod imd;
pub mod scp;
mod weak;

pub use cells::BYTE_CELLS;
pub use drive::Drive;

/// The number of revolutions of a disk per minute, in the drives of the PC-8031 family, as in other drives of 5¼ inch.
pub const ROTATION_SPEED: u32 = 300;

/// The recording density of a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Density {
    /// Single density, or frequency modulation, at 125 kbit/s on drives of 5¼ inch.
    Fm,
    /// Double density, or modified frequency modulation, at 250 kbit/s on drives of 5¼ inch.
    Mfm,
}

impl Density {
    /// Returns the number of bytes that a track holds at 300 revolutions per minute.
    pub fn track_length(self) -> usize {
        match self {
            Density::Fm => 3125,
            Density::Mfm => 6250,
        }
    }
}

/// A byte that is read from the cells of a track, or recorded in them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct TrackByte {
    pub value: u8,
    /// Whether the byte was recorded with clock bits missing, which only happens in address marks: the bytes A1 and C2
    /// that precede them in MFM, or the marks themselves in FM.
    pub is_mark: bool,
}

impl TrackByte {
    fn data(value: u8) -> Self {
        Self { value, is_mark: false }
    }

    fn mark(value: u8) -> Self {
        Self { value, is_mark: true }
    }
}

/// A track over one revolution, from the index hole. Its number of cells depends on the speed of the drive that
/// recorded it, and is that of [`Density::track_length`] bytes at 300 revolutions per minute.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Track {
    pub density: Density,
    /// The cells, as the bits of each byte from the most significant one.
    cells: Vec<u8>,
    /// The number of cells.
    length: usize,
    /// Whether each cell is weak, in the same way as `cells`, where weak cells have no transition. It is empty when
    /// there are none.
    weak_cells: Vec<u8>,
}

/// The number of a track among those of a disk, which is twice its cylinder plus its side.
pub fn track_index(cylinder: u8, head: u8) -> usize {
    usize::from(cylinder) * 2 + usize::from(head & 1)
}

/// A floppy disk.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Disk {
    /// The tracks of each side, interleaved, as numbered by [`track_index`]. A missing track is unformatted.
    pub tracks: Vec<Option<Track>>,
    pub is_write_protected: bool,
}

impl Disk {
    /// Returns a disk that was never formatted, with the given number of tracks.
    pub fn unformatted(tracks: usize) -> Self {
        Self { tracks: vec![None; tracks], is_write_protected: false }
    }

    /// Returns a track, if it is formatted.
    pub fn track(&self, cylinder: u8, head: u8) -> Option<&Track> {
        self.tracks.get(track_index(cylinder, head)).and_then(Option::as_ref)
    }
}

/// The ID field of a sector: its cylinder, head, record number and size code, as they are recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id {
    pub c: u8,
    pub h: u8,
    pub r: u8,
    pub n: u8,
}

/// A sector as a controller reads it, which is what disk images hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sector {
    pub id: Id,
    pub density: Density,
    /// Whether the data field has a deleted data address mark (F8) rather than a data address mark (FB).
    pub is_deleted: bool,
    /// Whether the CRC of the ID field is wrong.
    pub has_id_error: bool,
    /// The data field, if it has one, and whether its CRC is wrong. The data can be longer or shorter than what the
    /// size code calls for: a controller reads as many bytes as the size code of its command calls for, whatever comes
    /// next on the track.
    pub data: Option<(Vec<u8>, bool)>,
}

/// Computes the CRC of the bytes of a field, with its address mark, with the generator polynomial x^16 + x^12 + x^5 + 1
/// and a register initialized to ones (Intel, "8271", 1981 Peripheral Design Handbook, p. 1-134). It is recorded and
/// read with the most significant bit first.
pub fn crc(bytes: impl IntoIterator<Item = u8>) -> u16 {
    bytes.into_iter().fold(0xFFFF, |crc, byte| {
        (0..8).fold(crc ^ u16::from(byte) << 8, |crc, _| {
            if crc & 0x8000 != 0 {
                crc << 1 ^ 0x1021
            } else {
                crc << 1
            }
        })
    })
}

/// The address marks, which are preceded by three bytes A1 with a missing clock in MFM, or are themselves recorded with
/// missing clocks in FM (µPD765A, 1984 Microcomputer Catalog, p. 6-13).
pub mod mark {
    pub const INDEX: u8 = 0xFC;
    pub const ID: u8 = 0xFE;
    pub const DATA: u8 = 0xFB;
    pub const DELETED_DATA: u8 = 0xF8;
    /// The bytes that precede address marks in MFM, and the index address mark in particular.
    pub const MFM_SYNC: u8 = 0xA1;
    pub const MFM_INDEX_SYNC: u8 = 0xC2;
}

/// Returns a bit of a series of bytes, from the most significant one of the first byte.
fn bit(bits: &[u8], position: usize) -> bool {
    bits[position / 8] & 0x80 >> (position % 8) != 0
}

/// The lengths of the gaps of a track, in bytes.
#[derive(Clone, Copy, Debug)]
struct Gaps {
    /// The gap before the index address mark (Gap 4a).
    index: usize,
    /// The gap after it (Gap 1).
    first: usize,
    /// The gap between the ID and data fields of a sector (Gap 2).
    id: usize,
    /// The gap after a sector, by its size code from 0 to 4 (Gap 3).
    data: [usize; 5],
    /// The bytes of zeros (MFM) or ones (FM) before an address mark.
    sync: usize,
    /// The byte that fills the gaps.
    filler: u8,
}

impl Gaps {
    /// Returns the gaps of the µPD765A (1984 Microcomputer Catalog, p. 6-13). Gap 3 is the one that NEC gives for disks
    /// of 5¼ inch (p. 6-11), except for sectors of 256 bytes in MFM, between which the firmware of the PC-8031-2W
    /// writes 51 bytes (its Format routine at 01E7). NEC gives none for sectors of 128 bytes in MFM, for which this one
    /// is assumed too.
    fn new(density: Density) -> Self {
        match density {
            Density::Mfm => {
                let data = [51, 51, 80, 240, 255];
                Gaps { index: 80, first: 50, id: 22, data, sync: 12, filler: 0x4E }
            }
            Density::Fm => {
                let data = [25, 48, 135, 255, 255];
                Gaps { index: 40, first: 26, id: 11, data, sync: 6, filler: 0xFF }
            }
        }
    }
}

impl Track {
    /// Lays out a track with the given sectors, in their order.
    ///
    /// Gap 3 is at most an equal share of the room on the track, down to nothing, and what does not fit after that is
    /// left out. Disk images do not tell where the sectors are, so tracks that only work with sectors that overlap, as
    /// some copy protections have, are not laid out as they are on the original disks.
    pub fn new(density: Density, sectors: &[Sector]) -> Self {
        let gaps = Gaps::new(density);
        let length = density.track_length();
        let mark = if density == Density::Mfm { 4 } else { 1 };
        let sector_length = |sector: &Sector| {
            let data =
                sector.data.as_ref().map_or(0, |(data, _)| gaps.sync + mark + data.len() + 2);
            gaps.sync + mark + 4 + 2 + gaps.id + data
        };
        let start = gaps.index + gaps.sync + mark + gaps.first;
        let room = length.saturating_sub(start + sectors.iter().map(sector_length).sum::<usize>());
        let share = room / sectors.len().max(1);

        let cells = Vec::with_capacity(length * BYTE_CELLS / 8);
        let mut track = Track { density, cells, length: 0, weak_cells: Vec::new() };
        track.gap(gaps.index, gaps.filler);
        track.sync(&gaps);
        match density {
            Density::Mfm => {
                track.extend([TrackByte::mark(mark::MFM_INDEX_SYNC); 3]);
                track.extend([TrackByte::data(mark::INDEX)]);
            }
            Density::Fm => track.extend([TrackByte::mark(mark::INDEX)]),
        }
        track.gap(gaps.first, gaps.filler);
        for sector in sectors {
            track.sync(&gaps);
            let id = [sector.id.c, sector.id.h, sector.id.r, sector.id.n];
            track.field(mark::ID, &id, sector.has_id_error);
            track.gap(gaps.id, gaps.filler);
            if let Some((data, has_error)) = &sector.data {
                track.sync(&gaps);
                let mark = if sector.is_deleted { mark::DELETED_DATA } else { mark::DATA };
                track.field(mark, data, *has_error);
            }
            let gap = gaps.data[usize::from(sector.id.n.min(4))];
            track.gap(gap.min(share), gaps.filler);
        }
        track.gap(length.saturating_sub(track.length / BYTE_CELLS), gaps.filler);
        track.cells.truncate(length * BYTE_CELLS / 8);
        track.length = length * BYTE_CELLS;
        track
    }

    /// Returns a track that is formatted with no sectors.
    pub fn empty(density: Density) -> Self {
        Self::new(density, &[])
    }

    /// Returns a track with the given cells, each of which is whether it has a transition.
    pub fn from_cells(density: Density, cells: &[bool]) -> Self {
        let bits = |cells: &[bool]| {
            cells
                .iter()
                .enumerate()
                .fold(0, |bits, (cell, &bit)| bits | u8::from(bit) << (7 - cell))
        };
        let (cells, length) = (cells.chunks(8).map(bits).collect(), cells.len());
        Self { density, cells, length, weak_cells: Vec::new() }
    }

    /// Returns whether each cell of the track has a transition, which weak cells do not.
    pub fn cells(&self) -> impl Iterator<Item = bool> + '_ {
        (0..self.length).map(|position| self.cell(position))
    }

    /// Returns whether each cell of the track is weak.
    pub fn weak_cells(&self) -> impl Iterator<Item = bool> + '_ {
        let is_weak = |position| self.has_weak_cells() && bit(&self.weak_cells, position);
        (0..self.length).map(is_weak)
    }

    /// Returns whether the track has weak cells.
    pub fn has_weak_cells(&self) -> bool {
        !self.weak_cells.is_empty()
    }

    /// Makes a cell weak, until it is written.
    pub fn set_weak(&mut self, position: usize) {
        let bit = 0x80 >> (position % 8);
        self.weak_cells.resize(self.cells.len(), 0);
        self.weak_cells[position / 8] |= bit;
        self.cells[position / 8] &= !bit;
    }

    /// Returns the number of cells of the track.
    pub fn length(&self) -> usize {
        self.length
    }

    /// Reads the byte whose first cell is at the given position, as the track turns. Weak cells have no transition.
    pub fn read(&self, position: usize) -> TrackByte {
        cells::decode(self.density, self.byte_cells(&self.cells, position))
    }

    /// Reads a byte like [`Self::read`], but as a drive does during the revolution that has the given number: each
    /// weak cell has a transition or not at random, and keeps it until the next revolution, as the bytes that a
    /// controller reads while it looks for an address mark overlap.
    pub fn read_during(&self, revolution: u64, position: usize) -> TrackByte {
        let mut cells = self.byte_cells(&self.cells, position);
        if self.has_weak_cells() {
            let weak_cells = self.byte_cells(&self.weak_cells, position);
            for offset in (0..BYTE_CELLS).filter(|offset| weak_cells & 0x8000 >> offset != 0) {
                let position = position + offset;
                let revolution = revolution + (position / self.length) as u64;
                if weak::noise(revolution, position % self.length) {
                    cells |= 0x8000 >> offset;
                }
            }
        }
        cells::decode(self.density, cells)
    }

    /// Returns the bits of the cells of a byte from the given position on, as the track turns.
    fn byte_cells(&self, bits: &[u8], position: usize) -> u16 {
        let position = position % self.length;
        let index = position / 8;
        match bits.get(index..index + 3) {
            Some(bits) if position + BYTE_CELLS <= self.length => {
                let bits = u32::from_be_bytes([0, bits[0], bits[1], bits[2]]);
                (bits >> (8 - position % 8)) as u16
            }
            _ => (position..position + BYTE_CELLS).fold(0, |cells, position| {
                cells << 1 | u16::from(bit(bits, position % self.length))
            }),
        }
    }

    /// Records a byte from the given position on, as the track turns. Its cells are no longer weak.
    pub fn write(&mut self, position: usize, byte: TrackByte) {
        let last_bit = self.cell(position + self.length - 1);
        let cells = cells::encode(self.density, byte, last_bit);
        for offset in 0..BYTE_CELLS {
            let position = (position + offset) % self.length;
            let bit = 0x80 >> (position % 8);
            if cells & 0x8000 >> offset != 0 {
                self.cells[position / 8] |= bit;
            } else {
                self.cells[position / 8] &= !bit;
            }
            if let Some(cells) = self.weak_cells.get_mut(position / 8) {
                *cells &= !bit;
            }
        }
        if self.weak_cells.iter().all(|&cells| cells == 0) {
            self.weak_cells.clear();
        }
    }

    /// Returns whether a cell has a transition, as the track turns.
    fn cell(&self, position: usize) -> bool {
        bit(&self.cells, position % self.length)
    }

    /// Adds bytes at the end of the track.
    fn extend(&mut self, bytes: impl IntoIterator<Item = TrackByte>) {
        for byte in bytes {
            let last_bit = self.cells.last().is_some_and(|cells| cells & 1 != 0);
            self.cells.extend(cells::encode(self.density, byte, last_bit).to_be_bytes());
            self.length += BYTE_CELLS;
        }
    }

    fn gap(&mut self, length: usize, filler: u8) {
        self.extend((0..length).map(|_| TrackByte::data(filler)));
    }

    /// Records the bytes of zeros that let the data separator synchronize before an address mark, in both densities.
    fn sync(&mut self, gaps: &Gaps) {
        self.gap(gaps.sync, 0x00);
    }

    /// Records a field with its address mark and its CRC, which is made wrong if asked to.
    fn field(&mut self, address_mark: u8, bytes: &[u8], has_error: bool) {
        let prefix: &[u8] = match self.density {
            Density::Mfm => {
                self.extend([TrackByte::mark(mark::MFM_SYNC); 3]);
                self.extend([TrackByte::data(address_mark)]);
                &[mark::MFM_SYNC, mark::MFM_SYNC, mark::MFM_SYNC]
            }
            Density::Fm => {
                self.extend([TrackByte::mark(address_mark)]);
                &[]
            }
        };
        self.extend(bytes.iter().map(|&byte| TrackByte::data(byte)));
        let crc = crc(prefix.iter().copied().chain([address_mark]).chain(bytes.iter().copied()));
        let crc = if has_error { !crc } else { crc };
        self.extend(crc.to_be_bytes().map(TrackByte::data));
    }

    /// Returns the sectors that a controller can find on the track, in their order from the index. The data field of
    /// a sector is the one that follows its ID field before the next ID field, and it is read with the size that the ID
    /// field gives, from the track as it turns. Weak cells have no transition.
    pub fn sectors(&self) -> Vec<Sector> {
        // Reads a field of the given length, whose address mark starts at the given position, and returns whether its
        // CRC is wrong.
        let mark_length = if self.density == Density::Mfm { 4 } else { 1 };
        let field = |position: usize, length: usize| {
            let bytes = (0..mark_length + length + 2)
                .map(|index| self.read(position + index * BYTE_CELLS).value);
            let bytes: Vec<u8> = bytes.collect();
            let has_error = crc(bytes.iter().copied()) != 0;
            (bytes[mark_length..][..length].to_vec(), has_error)
        };
        let marks: Vec<_> = self.address_marks().collect();
        let mut sectors = Vec::new();
        for (index, &(position, mark)) in marks.iter().enumerate() {
            if mark != mark::ID {
                continue;
            }
            let (id, has_id_error) = field(position, 4);
            let id = Id { c: id[0], h: id[1], r: id[2], n: id[3] };
            // The data field can be after the index hole.
            let (position, next) = marks[(index + 1) % marks.len()];
            let data = matches!(next, mark::DATA | mark::DELETED_DATA)
                .then(|| field(position, 128 << id.n.min(7)));
            sectors.push(Sector {
                id,
                density: self.density,
                is_deleted: next == mark::DELETED_DATA,
                has_id_error,
                data,
            });
        }
        sectors
    }

    /// Returns the position and the value of each address mark. In MFM, it starts with three bytes A1.
    fn address_marks(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        let sync = cells::encode(Density::Mfm, TrackByte::mark(mark::MFM_SYNC), false);
        let mut last_cells: u64 = 0;
        (0..self.length + 63)
            .filter_map(move |position| {
                last_cells = last_cells << 1 | u64::from(self.cell(position));
                let position = position.checked_sub(63)?;
                // The cells of 4 bytes, which are those of an address mark in MFM.
                let bytes = [48, 32, 16, 0].map(|shift| (last_cells >> shift) as u16);
                let (is_mark, cells) = match self.density {
                    Density::Mfm => (bytes[..3] == [sync; 3], bytes[3]),
                    Density::Fm => (cells::decode(Density::Fm, bytes[0]).is_mark, bytes[0]),
                };
                is_mark.then(|| (position, cells::decode(self.density, cells).value))
            })
            .filter(|(_, mark)| matches!(*mark, mark::ID | mark::DATA | mark::DELETED_DATA))
    }
}

//! Floppy disks and the drives that turn them.
//!
//! A disk holds the cells of its tracks (see `cells.rs`), from which a disk controller reads bytes. The bytes can start
//! at any cell, as each write to a track starts wherever the disk is, so that a controller aligns them with the address
//! marks, which it finds because they are recorded with clock bits missing.
//!
//! The controller reads the cells in either density, whatever the density in which they were recorded. Some protected
//! disks have a sector in FM on tracks of MFM ones, or an ID field in FM in the data of MFM sectors.
//!
//! Weak cells are read differently at each revolution. Copy protections use them, as a copy always reads the same.
//!
//! Disk images in the HFE ([`hfe`]) and SCP ([`scp`]) formats have the cells of each track, or the flux transitions
//! that give them. Those in the D88 ([`d88`]) and IMD ([`imd`]) formats only have the fields that a controller reads
//! from each sector, so their tracks are laid out again (see `layout.rs`).

mod cells;
pub mod d88;
mod drive;
pub mod hfe;
pub mod imd;
mod layout;
pub mod scp;
mod weak;

pub use drive::Drive;

/// The number of revolutions of a disk per minute, in the drives of the PC-8031 family, as in other drives of 5¼ inch
/// except those for high density, which turn at 360.
pub const ROTATION_SPEED: u32 = 300;

/// The number of cells of a track at 300 revolutions per minute (see `cells.rs`).
const TRACK_CELLS: usize = 100_000;

/// The recording density of a sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Density {
    /// Single density, or frequency modulation, at 125 kbit/s on drives of 5¼ inch.
    Fm,
    /// Double density, or modified frequency modulation, at 250 kbit/s on drives of 5¼ inch.
    Mfm,
}

impl Density {
    /// Returns the number of cells of a byte.
    pub fn byte_cells(self) -> usize {
        match self {
            Density::Fm => 32,
            Density::Mfm => 16,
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
/// recorded it, and is 100000 at 300 revolutions per minute.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Track {
    /// The cells, as the bits of each byte from the most significant one.
    cells: Vec<u8>,
    /// The number of cells.
    length: usize,
    /// The mask of the weak cells, in the order of `cells`, where they have no transition. It is empty when there are
    /// none.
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
    /// Whether the disk has 96 tracks per inch, as those of 80 cylinders (2DD), rather than 48.
    pub is_96_tpi: bool,
    pub is_write_protected: bool,
}

impl Disk {
    /// Returns a disk of 48 tracks per inch that was never formatted, with the given number of tracks.
    pub fn unformatted(tracks: usize) -> Self {
        Self { tracks: vec![None; tracks], is_96_tpi: false, is_write_protected: false }
    }

    /// Lays out a disk of 48 tracks per inch from the sectors of each track. One without sectors is unformatted.
    fn from_sectors(tracks: &[Vec<Sector>]) -> Self {
        let track =
            |sectors: &Vec<Sector>| sectors.first().map(|first| Track::new(first.density, sectors));
        Self { tracks: tracks.iter().map(track).collect(), ..Self::unformatted(0) }
    }

    /// Compares the disk with the sectors of the image that it was read from. Returns those that a program cannot get
    /// from it, or gets with other data, with the index of their track. This happens if the sectors of a track
    /// contradict each other or do not fit on it.
    pub fn compare(&self, tracks: &[Vec<Sector>]) -> Vec<(usize, Id)> {
        let mut differences = Vec::new();
        for (index, sectors) in tracks.iter().enumerate() {
            let track = self.tracks.get(index).and_then(Option::as_ref);
            let read = track.map(Track::sectors).unwrap_or_default();
            let is_lost = |sector: &&Sector| !read.iter().any(|read| read.is_same(sector));
            differences.extend(sectors.iter().filter(is_lost).map(|sector| (index, sector.id)));
        }
        differences
    }

    /// Finds the number of tracks per inch from the tracks, as most formats of images do not give it. Disks with 48
    /// have 40 cylinders, and their images up to 43. If a track beyond cylinder 43 is formatted, a drive with 96 is
    /// taken to have read the disk. It also finds the cylinders of a disk with 48, at every second step.
    fn find_track_pitch(&mut self) {
        self.is_96_tpi = self.tracks.iter().skip(track_index(44, 0)).any(Option::is_some);
    }

    /// Returns a track, if it is formatted.
    pub fn track(&self, cylinder: u8, head: u8) -> Option<&Track> {
        self.tracks.get(track_index(cylinder, head)).and_then(Option::as_ref)
    }
}

/// The ID field of a sector: its cylinder, head, record number and size code, as they are recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id {
    pub c: u8,
    pub h: u8,
    pub r: u8,
    pub n: u8,
}

/// A sector as a controller reads it, which is what D88 and IMD images hold.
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

impl Sector {
    /// Returns whether a controller reads the sector as it is in an image, whose data can have another length. An image
    /// does not always have the data of a sector whose ID field has an error, nor the CRC error of one that goes on
    /// over the next ones.
    fn is_same(&self, image: &Self) -> bool {
        let is_same_data = match (&self.data, &image.data) {
            (Some((bytes, _)), Some((image_bytes, _))) => {
                bytes.iter().zip(image_bytes).all(|(byte, image_byte)| byte == image_byte)
                    && self.is_deleted == image.is_deleted
            }
            (Some(_), None) => image.has_id_error,
            (data, _) => data == &image.data,
        };
        let fields = |sector: &Self| (sector.id, sector.density, sector.has_id_error);
        fields(self) == fields(image) && is_same_data
    }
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

/// The address marks (µPD765A, 1984 Microcomputer Catalog, p. 6-13). In MFM, they follow three bytes with a missing
/// clock bit, which are C2 before the index address mark and A1 before the others. In FM, clock bits are missing in the
/// marks themselves.
pub mod mark {
    pub const INDEX: u8 = 0xFC;
    pub const ID: u8 = 0xFE;
    pub const DATA: u8 = 0xFB;
    pub const DELETED_DATA: u8 = 0xF8;
    /// The byte that precedes ID and data address marks in MFM.
    pub const MFM_SYNC: u8 = 0xA1;
    /// The byte that precedes the index address mark in MFM.
    pub const MFM_INDEX_SYNC: u8 = 0xC2;
}

/// Returns a bit of a series of bytes, from the most significant one of the first byte.
fn bit(bits: &[u8], position: usize) -> bool {
    bits[position / 8] & 0x80 >> (position % 8) != 0
}

impl Track {
    /// Lays out a track with the given sectors, in their order. They overlap where the data of one has the ID field of
    /// another, as on copy-protected disks (see `layout.rs`).
    ///
    /// Gap 3 is at most an equal share of the room on the track, down to a byte. If the sectors do not fit then, the
    /// track is made longer, up to what the PC-8031-2W can read. If this is not enough, it has its usual length, and
    /// the sectors that do not fit are left out.
    ///
    /// The index address mark and the gaps around it have the given density.
    pub fn new(density: Density, sectors: &[Sector]) -> Self {
        Self::from_cells(&layout::cells(density, sectors))
    }

    /// Returns a track with the given cells, each of which is whether it has a transition.
    pub fn from_cells(cells: &[bool]) -> Self {
        let bits = |cells: &[bool]| {
            cells
                .iter()
                .enumerate()
                .fold(0, |bits, (cell, &bit)| bits | u8::from(bit) << (7 - cell))
        };
        let (cells, length) = (cells.chunks(8).map(bits).collect(), cells.len());
        Self { cells, length, weak_cells: Vec::new() }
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
    fn has_weak_cells(&self) -> bool {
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
    pub fn read(&self, density: Density, position: usize) -> TrackByte {
        cells::decode(density, self.byte_cells(density, &self.cells, position))
    }

    /// Reads a byte like [`Self::read`], but as a drive does during the revolution that has the given number: each
    /// weak cell has a transition or not at random, and keeps it until the next revolution, as the bytes that a
    /// controller reads while it looks for an address mark overlap.
    pub fn read_during(&self, density: Density, revolution: u64, position: usize) -> TrackByte {
        let mut cells = self.byte_cells(density, &self.cells, position);
        if self.has_weak_cells() {
            let weak_cells = self.byte_cells(density, &self.weak_cells, position);
            for (offset, cell) in (0..density.byte_cells()).rev().enumerate() {
                let position = position + offset;
                let revolution = revolution + (position / self.length) as u64;
                if weak_cells >> cell & 1 != 0 && weak::noise(revolution, position % self.length) {
                    cells |= 1 << cell;
                }
            }
        }
        cells::decode(density, cells)
    }

    /// Returns the bits of the cells of a byte from the given position on, as the track turns.
    fn byte_cells(&self, density: Density, bits: &[u8], position: usize) -> u32 {
        let position = position % self.length;
        let count = density.byte_cells();
        match bits.get(position / 8..).and_then(<[u8]>::first_chunk) {
            Some(&bits) if position + count <= self.length => {
                (u64::from_be_bytes(bits) << (position % 8) >> (64 - count)) as u32
            }
            _ => (position..position + count).fold(0, |cells, position| {
                cells << 1 | u32::from(bit(bits, position % self.length))
            }),
        }
    }

    /// Records a byte from the given position on, as the track turns. Its cells are no longer weak.
    pub fn write(&mut self, density: Density, position: usize, byte: TrackByte) {
        let last_bit = self.cell(position + self.length - 1);
        let cells = cells::encode(density, byte, last_bit);
        for (offset, cell) in (0..density.byte_cells()).rev().enumerate() {
            let position = (position + offset) % self.length;
            let bit = 0x80 >> (position % 8);
            if cells >> cell & 1 != 0 {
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

    /// Returns the sectors that a controller can find on the track, in their order from the index. The data field of
    /// a sector is the one that follows its ID field before the next ID field, even if the µPD765A does not find it
    /// (see `fdc/execution.rs`). It is read with the size that the ID field gives, from the track as it turns. Weak
    /// cells have no transition.
    pub fn sectors(&self) -> Vec<Sector> {
        self.located_sectors().into_iter().map(|(sector, _)| sector).collect()
    }

    /// Returns the same sectors, each with the positions of the address marks of its ID field and of its data field.
    /// Without a data field, the second one is that of the next address mark.
    fn located_sectors(&self) -> Vec<(Sector, [usize; 2])> {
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
            .map(|index| self.read(density, position + index * density.byte_cells()).value);
        let bytes: Vec<u8> = bytes.collect();
        let has_error = crc(bytes.iter().copied()) != 0;
        (bytes[mark_length..][..length].to_vec(), has_error)
    }

    /// Returns the density of the address marks of the track. If it has some in both, it is MFM, as the data of an MFM
    /// sector can have those in FM: the bytes F5 and 7E have the same cells as an ID address mark.
    fn density(&self) -> Density {
        let has_marks = |density| self.address_marks().any(|mark| mark.1 == density);
        if !has_marks(Density::Mfm) && has_marks(Density::Fm) {
            Density::Fm
        } else {
            Density::Mfm
        }
    }

    /// Returns the position, the density and the value of each ID and data address mark. In MFM, the position is that
    /// of the first of the three bytes A1 before the mark.
    fn address_marks(&self) -> impl Iterator<Item = (usize, Density, u8)> + '_ {
        let mut last_cells: u64 = 0;
        (0..self.length + 63).filter_map(move |position| {
            last_cells = last_cells << 1 | u64::from(self.cell(position));
            let position = position.checked_sub(63)?;
            // The last 64 cells are those of an address mark in MFM, with its three bytes A1. In FM, a mark only has
            // the first 32.
            let (density, mark) = if last_cells >> 16 == 0x4489_4489_4489 {
                (Density::Mfm, cells::decode(Density::Mfm, last_cells as u32 & 0xFFFF).value)
            } else {
                (Density::Fm, cells::mark(Density::Fm, (last_cells >> 32) as u32)?)
            };
            matches!(mark, mark::ID | mark::DATA | mark::DELETED_DATA)
                .then_some((position, density, mark))
        })
    }
}

//! Floppy disks and the drives that turn them.
//!
//! A disk holds the tracks as the data separator of a drive delivers them to the disk controller: a byte at a time,
//! each with a flag for the address marks, which are recorded with clock bits missing so that the controller can find
//! them. This keeps what controllers see of a disk (the bytes, their marks and their positions on the track) and leaves
//! out the encoding of the bits.
//!
//! Disk images in the D88 format ([`d88`]) only hold the fields that a controller reads from each sector. Their tracks
//! are laid out again here with the format of IBM's System 34, which NEC's µPD765A writes in MFM (1984 Microcomputer
//! Catalog, p. 6-13), and the gaps that the firmware of the PC-8031-2W formats disks with.

mod cells;
pub mod d88;
mod drive;
pub mod hfe;
pub mod imd;
pub mod scp;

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

/// A byte of a track, as the data separator delivers it.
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

/// A track over one revolution, from the index hole. Its number of bytes depends on the speed of the drive that
/// recorded it, and is [`Density::track_length`] at 300 revolutions per minute.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Track {
    pub density: Density,
    pub bytes: Vec<TrackByte>,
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

/// The lengths of the gaps of a track, in bytes.
#[derive(Clone, Copy, Debug)]
struct Gaps {
    /// The gap before the index address mark (Gap 4a).
    index: usize,
    /// The gap after it (Gap 1).
    first: usize,
    /// The gap between the ID and data fields of a sector (Gap 2).
    id: usize,
    /// The gap after the data field of a sector (Gap 3).
    data: usize,
    /// The bytes of zeros (MFM) or ones (FM) before an address mark.
    sync: usize,
    /// The byte that fills the gaps.
    filler: u8,
}

impl Gaps {
    /// Returns the gaps of the µPD765A (1984 Microcomputer Catalog, p. 6-13), with the Gap 3 that the firmware of
    /// the PC-8031-2W writes, 51 bytes in MFM (its Format routine at 01E7). FM tracks take half as much in every gap.
    fn new(density: Density) -> Self {
        match density {
            Density::Mfm => Gaps { index: 80, first: 50, id: 22, data: 51, sync: 12, filler: 0x4E },
            Density::Fm => Gaps { index: 40, first: 26, id: 11, data: 27, sync: 6, filler: 0xFF },
        }
    }
}

impl Track {
    /// Lays out a track with the given sectors, in their order.
    ///
    /// When they do not fit in one revolution, Gap 3 is shortened down to nothing, and what does not fit after that is
    /// left out. Disk images do not tell where the sectors are, so tracks that only work with sectors that overlap, as
    /// some copy protections have, are not laid out as they are on the original disks.
    pub fn new(density: Density, sectors: &[Sector]) -> Self {
        let mut gaps = Gaps::new(density);
        let length = density.track_length();
        let sector_length = |sector: &Sector, gaps: &Gaps| {
            let data = sector.data.as_ref().map_or(0, |(data, _)| gaps.sync + 4 + data.len() + 2);
            gaps.sync + 4 + 4 + 2 + gaps.id + data + gaps.data
        };
        let fixed = gaps.index + gaps.sync + 4 + gaps.first;
        let total = |gaps: &Gaps| {
            fixed + sectors.iter().map(|sector| sector_length(sector, gaps)).sum::<usize>()
        };
        if total(&gaps) > length && !sectors.is_empty() {
            let excess = total(&gaps) - length;
            gaps.data = gaps.data.saturating_sub(excess.div_ceil(sectors.len()));
        }

        let mut track = Track { density, bytes: Vec::with_capacity(length) };
        track.gap(gaps.index, gaps.filler);
        track.sync(&gaps);
        match density {
            Density::Mfm => {
                track.bytes.extend([TrackByte::mark(mark::MFM_INDEX_SYNC); 3]);
                track.bytes.push(TrackByte::data(mark::INDEX));
            }
            Density::Fm => track.bytes.push(TrackByte::mark(mark::INDEX)),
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
            track.gap(gaps.data, gaps.filler);
        }
        track.bytes.resize(length, TrackByte::data(gaps.filler));
        track
    }

    /// Returns a track that is formatted with no sectors.
    pub fn empty(density: Density) -> Self {
        Self::new(density, &[])
    }

    fn gap(&mut self, length: usize, filler: u8) {
        self.bytes.extend((0..length).map(|_| TrackByte::data(filler)));
    }

    /// Records the bytes of zeros that let the data separator synchronize before an address mark, in both densities.
    fn sync(&mut self, gaps: &Gaps) {
        self.gap(gaps.sync, 0x00);
    }

    /// Records a field with its address mark and its CRC, which is made wrong if asked to.
    fn field(&mut self, address_mark: u8, bytes: &[u8], has_error: bool) {
        let prefix: &[u8] = match self.density {
            Density::Mfm => {
                self.bytes.extend([TrackByte::mark(mark::MFM_SYNC); 3]);
                self.bytes.push(TrackByte::data(address_mark));
                &[mark::MFM_SYNC, mark::MFM_SYNC, mark::MFM_SYNC]
            }
            Density::Fm => {
                self.bytes.push(TrackByte::mark(address_mark));
                &[]
            }
        };
        self.bytes.extend(bytes.iter().map(|&byte| TrackByte::data(byte)));
        let crc = crc(prefix.iter().copied().chain([address_mark]).chain(bytes.iter().copied()));
        let crc = if has_error { !crc } else { crc };
        self.bytes.extend(crc.to_be_bytes().map(TrackByte::data));
    }

    /// Returns the sectors that a controller can find on the track, in their order from the index. The data field of
    /// a sector is the one that follows its ID field before the next ID field, and it is read with the size that the ID
    /// field gives, from the track as it turns.
    pub fn sectors(&self) -> Vec<Sector> {
        let marks = self.address_marks();
        let mut sectors = Vec::new();
        for (index, &(position, mark)) in marks.iter().enumerate() {
            if mark != mark::ID {
                continue;
            }
            let field = self.read(position, 6);
            let id = Id { c: field[0], h: field[1], r: field[2], n: field[3] };
            let has_id_error = self.crc_at(position, 4) != u16::from_be_bytes([field[4], field[5]]);
            let size = 128usize << id.n.min(7);
            // The data field can be after the index hole.
            let data = marks
                .get((index + 1) % marks.len())
                .filter(|(_, next)| *next == mark::DATA || *next == mark::DELETED_DATA)
                .map(|&(position, next)| {
                    let field = self.read(position, size + 2);
                    let crc = u16::from_be_bytes([field[size], field[size + 1]]);
                    let has_error = self.crc_at(position, size) != crc;
                    (next == mark::DELETED_DATA, field[..size].to_vec(), has_error)
                });
            sectors.push(Sector {
                id,
                density: self.density,
                is_deleted: data.as_ref().is_some_and(|(is_deleted, ..)| *is_deleted),
                has_id_error,
                data: data.map(|(_, data, has_error)| (data, has_error)),
            });
        }
        sectors
    }

    /// Returns the positions of the bytes that follow each address mark, with the mark.
    fn address_marks(&self) -> Vec<(usize, u8)> {
        let length = self.bytes.len();
        let byte = |position: usize| self.bytes[position % length];
        (0..length)
            .filter_map(|position| match self.density {
                Density::Mfm => {
                    let is_mark = (0..3)
                        .all(|offset| byte(position + offset) == TrackByte::mark(mark::MFM_SYNC))
                        && (position == 0 || byte(position - 1) != TrackByte::mark(mark::MFM_SYNC));
                    is_mark.then(|| (position + 4, byte(position + 3).value))
                }
                Density::Fm => byte(position).is_mark.then(|| (position + 1, byte(position).value)),
            })
            .filter(|(_, mark)| [mark::ID, mark::DATA, mark::DELETED_DATA].contains(mark))
            .collect()
    }

    /// Reads bytes from the given position, as the track turns.
    fn read(&self, position: usize, count: usize) -> Vec<u8> {
        (position..position + count)
            .map(|position| self.bytes[position % self.bytes.len()].value)
            .collect()
    }

    /// Computes the CRC of the field of the given length that follows an address mark, from the bytes of the mark.
    fn crc_at(&self, position: usize, count: usize) -> u16 {
        let mark_length = if self.density == Density::Mfm { 4 } else { 1 };
        let start = position + self.bytes.len() - mark_length;
        crc(self.read(start, mark_length + count))
    }
}

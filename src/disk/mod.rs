//! Floppy disks and the drives that turn them.
//!
//! A track is a series of flux transitions, for each of which a drive gives a pulse. A data separator finds in which
//! cell each pulse falls (see `cells.rs`), and a disk controller reads bytes from the cells. The bytes can start at any
//! cell, as each write to a track starts wherever the disk is, so that a controller aligns them with the address marks,
//! which it finds because they are recorded with clock bits missing.
//!
//! The controller reads a track in either density, whatever the density in which it was recorded. Some protected disks
//! have a sector in FM on tracks of MFM ones, or an ID field in FM in the data of MFM sectors.
//!
//! Weak pulses only come in some of the revolutions. Copy protections use them, as a copy always reads the same.
//!
//! Disk images in the SCP format ([`scp`]) have the time of each transition, and those in the HFE format ([`hfe`]) the
//! cells. Those in the D88 ([`d88`]) and IMD ([`imd`]) formats only have the fields that a controller reads from each
//! sector, so their tracks are laid out again (see `layout.rs`).

pub(crate) mod cells;
pub mod d88;
mod drive;
pub mod hfe;
pub mod imd;
mod layout;
pub mod scp;
mod track;
mod weak;

pub use drive::Drive;
pub use track::{Pulse, Track};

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
    /// Whether the tracks are those of a drive with 96 tracks per inch, for disks of 80 cylinders (2DD), rather than
    /// 48.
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

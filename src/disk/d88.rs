//! Disk images in the D88 format, which emulators of the PC-8801 and the PC-8001 use.
//!
//! The format comes from the emulator P88SR, and has no official specification. This follows the description in
//! the documentation of QUASI88 (`doc/format.txt`), which agrees with the implementations of the Common Source Code
//! Project and MAME. A file starts with a header of 688 bytes:
//!
//! | Offset | Size    | Contents                                                                              |
//! |--------|---------|---------------------------------------------------------------------------------------|
//! | 00     | 17      | The name of the disk, ending with a zero                                              |
//! | 1A     | 1       | 10 if the disk is write-protected, 00 otherwise                                       |
//! | 1B     | 1       | The type of disk: 00 for 2D, 10 for 2DD, 20 for 2HD                                   |
//! | 1C     | 4       | The size of the image, header included                                                |
//! | 20     | 4 × 164 | The offset of each track, numbered as by [`track_index`], or 0 if it is not formatted |
//!
//! Each track is a sequence of sectors, in the order in which they were read, each with a header of 16 bytes:
//!
//! | Offset | Size | Contents                                                                     |
//! |--------|------|------------------------------------------------------------------------------|
//! | 00     | 4    | C, H, R and N, as recorded in the ID field                                   |
//! | 04     | 2    | The number of sectors of the track                                           |
//! | 06     | 1    | 40 for FM, 00 for MFM                                                        |
//! | 07     | 1    | 10 for a deleted data address mark, 00 otherwise                             |
//! | 08     | 1    | The status that the BIOS of the PC-9801 returned when the sector was read    |
//! | 0E     | 2    | The size of the data that follows, which can differ from what N calls for    |
//!
//! Of the statuses, only those that describe the disk itself are taken into account, as QUASI88 does: A0 for a CRC
//! error in the ID field, B0 for a CRC error in the data field, E0 for a sector whose ID field cannot be found, which
//! leaves it out, and F0 for a sector without a data field. 10 means that the data address mark is deleted.
//!
//! Positions and gaps are not part of the format, so tracks are laid out with the standard ones (see [`Track::new`]).
//! Files that hold several disks one after the other are read up to the first one.
//!
//! 2HD disks are refused, as the drives cannot read them, and so are the types 30 and 40 of MAME, for disks with one
//! side, whose table has an offset for each cylinder.

use super::{track_index, Density, Disk, Id, Sector, Track};
use crate::bytes;

const TRACKS: usize = 164;
const HEADER_SIZE: usize = 688;
const SECTOR_HEADER_SIZE: usize = 16;

mod status {
    pub const DELETED: u8 = 0x10;
    pub const ID_CRC_ERROR: u8 = 0xA0;
    pub const DATA_CRC_ERROR: u8 = 0xB0;
    pub const NO_ID: u8 = 0xE0;
    pub const NO_DATA: u8 = 0xF0;
}

/// Why an image cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The image ends before the data that its headers announce.
    Truncated,
    /// The disk is of a type that is not supported, such as 2HD.
    DiskType(u8),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("the disk image ends before its data"),
            Self::DiskType(disk_type) => {
                write!(f, "the disk image has an unsupported type of disk ({disk_type:02X})")
            }
        }
    }
}

impl std::error::Error for Error {}

fn u16_at(data: &[u8], offset: usize) -> Result<usize, Error> {
    bytes::u16_at(data, offset).map(usize::from).ok_or(Error::Truncated)
}

fn u32_at(data: &[u8], offset: usize) -> Result<usize, Error> {
    bytes::u32_at(data, offset).map(|number| number as usize).ok_or(Error::Truncated)
}

/// Splits a file after its first disk image. A file usually has only one, but the images of several disks can be joined
/// in the same file, such as those of a game. Only the first one is used.
fn split_first(image: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    Ok(image.split_at(u32_at(image, 0x1C)?.min(image.len())))
}

/// Returns the offset of each track in the image of a disk, or 0 if it is not formatted.
fn track_offsets(image: &[u8]) -> Result<Vec<usize>, Error> {
    let mut offsets =
        (0..TRACKS).map(|track| u32_at(image, 0x20 + track * 4)).collect::<Result<Vec<_>, _>>()?;
    // Older tools made images of 160 tracks, with a header of 672 bytes.
    if offsets.iter().copied().filter(|&offset| offset != 0).min() == Some(672) {
        offsets.truncate(160);
    }
    offsets.iter_mut().filter(|offset| **offset >= image.len()).for_each(|offset| *offset = 0);
    Ok(offsets)
}

/// Reads the first disk of an image.
pub fn read(image: &[u8]) -> Result<Disk, Error> {
    let (image, _) = split_first(image)?;
    let offsets = track_offsets(image)?;
    let disk_type = image[0x1B];
    if !matches!(disk_type, 0x00 | 0x10) {
        return Err(Error::DiskType(disk_type));
    }
    let mut disk = Disk::unformatted(offsets.len());
    disk.is_write_protected = image[0x1A] != 0;
    for (track, &offset) in offsets.iter().enumerate() {
        if offset == 0 {
            continue;
        }
        let count = u16_at(image, offset + 4)?;
        let mut sectors = Vec::with_capacity(count);
        let mut position = offset;
        for _ in 0..count {
            let header =
                image.get(position..position + SECTOR_HEADER_SIZE).ok_or(Error::Truncated)?;
            let length = u16_at(header, 0x0E)?;
            let data =
                image.get(position + SECTOR_HEADER_SIZE..position + SECTOR_HEADER_SIZE + length);
            let data = data.ok_or(Error::Truncated)?.to_vec();
            position += SECTOR_HEADER_SIZE + length;

            let status = header[8];
            if status == status::NO_ID {
                continue;
            }
            sectors.push(Sector {
                id: Id { c: header[0], h: header[1], r: header[2], n: header[3] },
                density: if header[6] & 0x40 != 0 { Density::Fm } else { Density::Mfm },
                is_deleted: header[7] & 0x10 != 0 || status == status::DELETED,
                has_id_error: status == status::ID_CRC_ERROR,
                data: (status != status::NO_DATA && status != status::ID_CRC_ERROR)
                    .then_some((data, status == status::DATA_CRC_ERROR)),
            });
        }
        // A track has a single density here, which is that of its first sector, as in MAME.
        if let Some(first) = sectors.first() {
            disk.tracks[track] = Some(Track::new(first.density, &sectors));
        }
    }
    Ok(disk)
}

/// Writes a disk as an image, with the sectors that a controller can find on each track. Tracks that are formatted
/// without sectors are written as unformatted ones, which the format does not tell apart.
pub fn write(disk: &Disk) -> Vec<u8> {
    let mut image = vec![0; HEADER_SIZE];
    image[0x1A] = if disk.is_write_protected { 0x10 } else { 0x00 };
    // Disks with more than 42 cylinders are double-track ones (2DD).
    let has_80_cylinders = disk.tracks.iter().skip(track_index(42, 0)).any(Option::is_some);
    image[0x1B] = if has_80_cylinders { 0x10 } else { 0x00 };

    let tracks: Vec<_> = disk.tracks.iter().map(|track| track_image(track.as_ref())).collect();
    append_tracks(&mut image, &tracks);
    image
}

/// Returns a file in which the tracks that changed since the disk was read are replaced. The name of the disk, the other
/// tracks and any other disk images in the file are copied as they are.
pub fn update(image: &[u8], disk: &Disk) -> Result<Vec<u8>, Error> {
    let original = read(image)?;
    let (image, others) = split_first(image)?;
    let offsets = track_offsets(image)?;
    let mut tracks = Vec::with_capacity(TRACKS);
    for index in 0..TRACKS {
        let track = disk.tracks.get(index).and_then(Option::as_ref);
        let is_same = track == original.tracks.get(index).and_then(Option::as_ref);
        tracks.push(match offsets.get(index) {
            Some(&offset) if is_same && offset != 0 => {
                let mut end = offset;
                for _ in 0..u16_at(image, offset + 4)? {
                    end += SECTOR_HEADER_SIZE + u16_at(image, end + 0x0E)?;
                }
                image[offset..end].to_vec()
            }
            _ => track_image(track),
        });
    }

    let mut updated = vec![0; HEADER_SIZE];
    updated[..0x20].copy_from_slice(&image[..0x20]);
    append_tracks(&mut updated, &tracks);
    updated.extend(others);
    Ok(updated)
}

/// Returns the sectors of a track as they are in an image, which are empty if it has none.
fn track_image(track: Option<&Track>) -> Vec<u8> {
    let mut image = Vec::new();
    let sectors = track.map(Track::sectors).unwrap_or_default();
    for sector in &sectors {
        let Id { c, h, r, n } = sector.id;
        let (data, status) = match &sector.data {
            _ if sector.has_id_error => (&[][..], status::ID_CRC_ERROR),
            None => (&[][..], status::NO_DATA),
            Some((data, true)) => (&data[..], status::DATA_CRC_ERROR),
            Some((data, false)) if sector.is_deleted => (&data[..], status::DELETED),
            Some((data, false)) => (&data[..], 0),
        };
        image.extend([c, h, r, n]);
        image.extend((sectors.len() as u16).to_le_bytes());
        image.push(if sector.density == Density::Fm { 0x40 } else { 0x00 });
        image.push(if sector.is_deleted { 0x10 } else { 0x00 });
        image.push(status);
        image.extend([0; 5]);
        image.extend((data.len() as u16).to_le_bytes());
        image.extend(data);
    }
    image
}

/// Adds tracks after the header of an image, and sets their offsets and the size of the image in it.
fn append_tracks(image: &mut Vec<u8>, tracks: &[Vec<u8>]) {
    for (index, track) in tracks.iter().enumerate().take(TRACKS) {
        if !track.is_empty() {
            let offset = image.len() as u32;
            image[0x20 + index * 4..0x24 + index * 4].copy_from_slice(&offset.to_le_bytes());
            image.extend(track);
        }
    }
    let size = image.len() as u32;
    image[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
}

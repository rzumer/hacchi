//! Disk images in the D88 format, which emulators of the PC-8801 and the PC-8001 use.
//!
//! The format comes from the emulator P88SR, and has no official specification. This follows the description in
//! the documentation of QUASI88 (`document/FORMAT.TXT`), which agrees with the implementations of the Common Source
//! Code Project and MAME. A file starts with a header of 688 bytes:
//!
//! | Offset | Size    | Contents                                                                              |
//! |--------|---------|---------------------------------------------------------------------------------------|
//! | 00     | 17      | The name of the disk, ending with a zero                                              |
//! | 1A     | 1       | 10 if the disk is write-protected, 00 otherwise                                       |
//! | 1B     | 1       | The type of disk: 00 for 2D, 10 for 2DD, 20 for 2HD                                   |
//! | 1C     | 4       | The size of the image, header included                                                |
//! | 20     | 4 × 164 | The offset of each track, numbered as by [`super::track_index`], or 0 if unformatted  |
//!
//! Each track is a sequence of sectors, in the order in which they were read, each with a header of 16 bytes:
//!
//! | Offset | Size | Contents                                                                     |
//! |--------|------|------------------------------------------------------------------------------|
//! | 00     | 4    | C, H, R and N, as recorded in the ID field                                   |
//! | 04     | 2    | The number of sectors of the track                                           |
//! | 06     | 1    | 40 for FM, 00 for MFM                                                        |
//! | 07     | 1    | 10 for a deleted data address mark, 00 otherwise (see below)                 |
//! | 08     | 1    | The status that the BIOS of the PC-9801 returned when the sector was read    |
//! | 0E     | 2    | The size of the data that follows, which can differ from what N calls for    |
//!
//! Of the statuses (PC-9800シリーズ テクニカルデータブック BIOS編, 1992, p. 232), only those that describe the disk
//! itself are taken into account, as QUASI88 does: A0 for a CRC error in the ID field, B0 for a CRC error in the data
//! field, E0 for a sector whose ID field cannot be found, which leaves it out, and F0 for a sector without a data
//! field. 10 means that the data address mark is deleted. C0, for a sector that was not found, and D0, for a bad
//! cylinder, also concern the disk, but the image has the ID and the data of these sectors, which are read like the
//! others. A sector with the status A0 can have data, which Read A Track still reads (µPD765A, 1984 Microcomputer
//! Catalog, p. 6-10). As a sector has a single status, a CRC error in its data field is not written if its ID field has
//! one.
//!
//! For a deleted data address mark, 41 of 7,247 images have 01 instead of 10. On one of their tracks, the data of other
//! sectors shows the address marks and CRCs of three such sectors, which are those of deleted data. Any value but 0 is
//! taken for one, as in MAME.
//!
//! In some images, sectors with the status A0 or F0 have a size of 0, but 128 << N bytes follow all the same, or 256 if
//! N is over 7. These bytes are skipped if the next header only follows after them. It is recognized by the number of
//! sectors, which is the same in all headers of a track, and by its status, which always ends in 0.
//!
//! Positions and gaps are not part of the format, so tracks are laid out from their sectors (see [`Track::new`]).
//! Files that hold several disks one after the other are read up to the first one, unless they are split (see
//! [`split`]).
//!
//! 2DD disks have 96 tracks per inch, of which the drives only find every second cylinder (see [`Disk::is_96_tpi`]).
//! The ten images of this type for the PC-8801 that were compared hold 2D disks, which were read in a drive for 2DD
//! disks and have their tracks on every second cylinder.
//!
//! 2HD disks are refused, as the drives cannot read them, and so are the types 30 and 40 of MAME, for disks with one
//! side, whose table has an offset for each cylinder.

use super::{Density, Disk, Id, Sector, Track};
use crate::bytes;
use std::collections::HashSet;

const TRACKS: usize = 164;
const HEADER_SIZE: usize = 688;
/// The size of the header of images with 160 tracks.
const MIN_HEADER_SIZE: usize = 672;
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

/// Returns the disk images of a file, which can hold several one after the other. What follows them is left out if it
/// does not begin with the header of another one, with one of the types of disks that MAME knows.
pub fn split(file: &[u8]) -> Vec<&[u8]> {
    let (first, mut rest) = split_first(file).unwrap_or((file, &[]));
    let mut images = vec![first];
    while let Ok((image, others)) = split_first(rest) {
        let is_image = image.len() >= MIN_HEADER_SIZE;
        if !is_image || !matches!(image[0x1B], 0x00 | 0x10 | 0x20 | 0x30 | 0x40) {
            break;
        }
        images.push(image);
        rest = others;
    }
    images
}

/// Splits a file after its first disk image.
fn split_first(image: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    Ok(image.split_at(u32_at(image, 0x1C)?.min(image.len())))
}

/// Returns the sectors of each track in the image of a disk, with their headers. An unformatted track has none.
fn track_sectors(image: &[u8]) -> Result<Vec<Vec<&[u8]>>, Error> {
    let mut offsets =
        (0..TRACKS).map(|track| u32_at(image, 0x20 + track * 4)).collect::<Result<Vec<_>, _>>()?;
    // Some images have 160 tracks, and a header of 672 bytes. As in Greaseweazle, they are recognized from the offset
    // of their first track, which begins where the other entries would be.
    if offsets[..160].iter().filter(|offset| **offset != 0).min() == Some(&MIN_HEADER_SIZE) {
        offsets.truncate(160);
    }
    let sectors = |offset: usize| {
        let mut sectors = Vec::new();
        if offset != 0 && offset < image.len() {
            let mut start = offset;
            let count = u16_at(image, offset + 4)?;
            let is_header = |start| {
                u16_at(image, start + 4) == Ok(count)
                    && image.get(start + 8).is_some_and(|status| status & 0x0F == 0)
            };
            for _ in 0..count {
                let end = start + SECTOR_HEADER_SIZE + u16_at(image, start + 0x0E)?;
                let sector = image.get(start..end).ok_or(Error::Truncated)?;
                sectors.push(sector);
                let unread = if sector[3] < 8 { 128 << sector[3] } else { 256 };
                let has_unread = sector.len() == SECTOR_HEADER_SIZE
                    && matches!(sector[8], status::ID_CRC_ERROR | status::NO_DATA)
                    && !is_header(end)
                    && is_header(end + unread);
                start = if has_unread { end + unread } else { end };
            }
        }
        Ok(sectors)
    };
    offsets.into_iter().map(sectors).collect()
}

/// Reads the first disk of an image.
pub fn read(image: &[u8]) -> Result<Disk, Error> {
    let (image, _) = split_first(image)?;
    let tracks = track_sectors(image)?;
    let disk_type = image[0x1B];
    if !matches!(disk_type, 0x00 | 0x10) {
        return Err(Error::DiskType(disk_type));
    }
    let mut disk = Disk::unformatted(tracks.len());
    disk.is_96_tpi = disk_type == 0x10;
    disk.is_write_protected = image[0x1A] != 0;
    for (track, sectors) in disk.tracks.iter_mut().zip(tracks) {
        let sectors = sectors.into_iter().filter(|sector| sector[8] != status::NO_ID);
        let sectors: Vec<Sector> = sectors.map(read_sector).collect();
        *track = sectors.first().map(|first| Track::new(first.density, &sectors));
    }
    Ok(disk)
}

/// Reads a sector of an image, from its header on.
fn read_sector(sector: &[u8]) -> Sector {
    let (header, data) = sector.split_at(SECTOR_HEADER_SIZE);
    let status = header[8];
    let has_data = match status {
        status::NO_DATA => false,
        status::ID_CRC_ERROR => !data.is_empty(),
        _ => true,
    };
    Sector {
        id: Id { c: header[0], h: header[1], r: header[2], n: header[3] },
        density: if header[6] & 0x40 != 0 { Density::Fm } else { Density::Mfm },
        is_deleted: header[7] != 0x00 || status == status::DELETED,
        has_id_error: status == status::ID_CRC_ERROR,
        data: has_data.then(|| (data.to_vec(), status == status::DATA_CRC_ERROR)),
    }
}

/// Writes a disk as an image, with the sectors that a controller can find on each track. Tracks that are formatted
/// without sectors are written as unformatted ones, which the format does not tell apart.
pub fn write(disk: &Disk) -> Vec<u8> {
    let mut image = vec![0; HEADER_SIZE];
    image[0x1A] = if disk.is_write_protected { 0x10 } else { 0x00 };
    image[0x1B] = if disk.is_96_tpi { 0x10 } else { 0x00 };

    let tracks: Vec<_> = disk.tracks.iter().map(|track| track_image(track.as_ref())).collect();
    append_tracks(&mut image, &tracks);
    image
}

/// Returns a file in which the sectors that were written since the disk was read are replaced. The rest is copied as it
/// is: the header, with the write protection and the type of the disk, the other sectors, even if they are not on the
/// tracks of the disk, and any other disk images in the file.
pub fn update(image: &[u8], disk: &Disk) -> Result<Vec<u8>, Error> {
    let original = read(image)?;
    let (image, others) = split_first(image)?;
    let mut tracks = track_sectors(image)?;
    tracks.resize(TRACKS, Vec::new());
    let tracks = tracks.iter().enumerate().map(|(index, sectors)| {
        let [original, track] = [&original, disk].map(|disk| disk.tracks.get(index)?.as_ref());
        update_track(sectors, original, track)
    });

    let mut updated = vec![0; HEADER_SIZE];
    updated[..0x20].copy_from_slice(&image[..0x20]);
    append_tracks(&mut updated, &tracks.collect::<Vec<_>>());
    updated.extend(others);
    Ok(updated)
}

/// Returns the records of a track of an image, where those of the sectors that were written since the disk was read are
/// replaced. A sector that was written can lie in the data of others, whose records then change with it, as a
/// controller that reads them gets the bytes that were written. If the ID fields are not the same as when the disk was
/// read, the track was formatted, and all of its records are replaced. They also are if several sectors have the same
/// ID, as their records can be copies or in another order (see `layout.rs`).
fn update_track(records: &[&[u8]], original: Option<&Track>, track: Option<&Track>) -> Vec<u8> {
    if track == original {
        return records.concat();
    }
    let (original, current) = (sectors_with_cells(original), sectors_with_cells(track));
    let ids = |sectors: &[(Sector, Vec<bool>)]| -> Vec<_> {
        sectors.iter().map(|(sector, _)| (sector.id, sector.has_id_error)).collect()
    };
    let mut unique = HashSet::new();
    let has_repeated_ids = original.iter().any(|(sector, _)| !unique.insert(sector.id));
    if has_repeated_ids || ids(&original) != ids(&current) {
        return track_image(track);
    }
    let mut sectors = original.iter().zip(&current).peekable();
    let records = records.iter().flat_map(|&record| {
        // The records without an ID field are not on the track, nor those that do not fit.
        let id = Id { c: record[0], h: record[1], r: record[2], n: record[3] };
        let sector = if record[8] == status::NO_ID {
            None
        } else {
            sectors.next_if(|((sector, _), _)| sector.id == id)
        };
        let Some(((old, old_cells), (new, new_cells))) = sector else { return record.to_vec() };
        if old_cells != new_cells {
            return sector_image(new, records.len());
        }
        let mut record = record.to_vec();
        if let (Some((old, _)), Some((new, _))) = (&old.data, &new.data) {
            let bytes = record[SECTOR_HEADER_SIZE..].iter_mut().zip(old).zip(new);
            bytes.filter(|((_, old), new)| old != new).for_each(|((byte, _), new)| *byte = *new);
        }
        record
    });
    records.collect()
}

/// Returns the sectors of a track, each with the cells from its ID address mark to the next one.
fn sectors_with_cells(track: Option<&Track>) -> Vec<(Sector, Vec<bool>)> {
    let Some(track) = track else { return Vec::new() };
    let (sectors, mut starts): (Vec<_>, Vec<_>) =
        track.located_sectors().into_iter().map(|(sector, [start, _])| (sector, start)).unzip();
    if let Some(first) = starts.first() {
        starts.push(first + track.length());
    }
    let cells = |ends: &[usize]| (ends[0]..ends[1]).map(|position| track.cell(position)).collect();
    sectors.into_iter().zip(starts.windows(2).map(cells)).collect()
}

/// Returns the sectors of a track as they are in an image, which are empty if it has none.
fn track_image(track: Option<&Track>) -> Vec<u8> {
    let sectors = track.map(Track::sectors).unwrap_or_default();
    sectors.iter().flat_map(|sector| sector_image(sector, sectors.len())).collect()
}

/// Returns a sector as it is in an image, on a track with the given number of sectors.
fn sector_image(sector: &Sector, count: usize) -> Vec<u8> {
    let Id { c, h, r, n } = sector.id;
    let status = match &sector.data {
        _ if sector.has_id_error => status::ID_CRC_ERROR,
        None => status::NO_DATA,
        Some((_, true)) => status::DATA_CRC_ERROR,
        Some(_) if sector.is_deleted => status::DELETED,
        Some(_) => 0x00,
    };
    let data = sector.data.as_ref().map_or(&[][..], |(data, _)| data);
    let mut image = vec![c, h, r, n];
    image.extend((count as u16).to_le_bytes());
    image.push(if sector.density == Density::Fm { 0x40 } else { 0x00 });
    image.push(if sector.is_deleted { 0x10 } else { 0x00 });
    image.push(status);
    image.extend([0; 5]);
    image.extend((data.len() as u16).to_le_bytes());
    image.extend(data);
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

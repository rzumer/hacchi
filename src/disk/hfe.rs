//! Disk images in the HFE format of the HxC Floppy Emulator, which hardware floppy emulators use, following its
//! specification by Jean-François Del Nero (HFE HxC Floppy Emulator File Format Specifications 3.1, May 2019). They
//! hold the cells of each track (see `cells.rs`). A file starts with a header, whose unused bytes are FF:
//!
//! | Offset | Size   | Contents                                                                                  |
//! |--------|--------|-------------------------------------------------------------------------------------------|
//! | 00     | 8      | `HXCPICFE`, or `HXCHFEV3` in version 3                                                    |
//! | 08     | 1      | 00 in version 1, 01 in version 2                                                          |
//! | 09     | 1      | The number of cylinders                                                                   |
//! | 0A     | 1      | The number of sides                                                                       |
//! | 0B     | 1      | The encoding of the tracks: 00 for MFM, 02 for FM                                         |
//! | 0C     | 2      | The bit rate in kbit/s, which is half the number of cells per millisecond                 |
//! | 0E     | 2      | The speed of rotation, which is not used                                                  |
//! | 10     | 1      | The interface of the drive: 07 for the one of Shugart at double density                   |
//! | 11     | 1      | Reserved, 01 in the files of HxC's software                                               |
//! | 12     | 2      | The offset of the track list, in blocks of 512 bytes                                      |
//! | 14     | 1      | 00 if the disk is write-protected, FF otherwise                                           |
//! | 16     | 2 each | 00 and the encoding of each track of cylinder 0, or FF and FF if it is that of the others |
//!
//! The track list has the offset of each cylinder, in blocks of 512 bytes, and its length in bytes, as numbers of 16
//! bits. The first half of each block belongs to side 0 and the second one to side 1. Each bit is a cell, from the
//! least significant one of each byte.
//!
//! The cells of FM tracks last twice as long as those of MFM ones, so each of them takes two cells of the image, and
//! the transitions are in the second one (`bintofm` in HxC's `libhxcfe`). Images at 125 kbit/s, which only suit FM,
//! have them once.
//!
//! Both sides of a cylinder have the same length. When their tracks do not, the end of the shorter one is repeated, as
//! HxC's software does. Versions 2 and 3, which its author calls experimental, add commands between the cells and are
//! not supported.
//!
//! As in SCP images, a track on which no ID field can be read is unformatted.

use super::cells::{decode, encode, even_bits, spread_bits};
use super::{Density, Disk, Track};
use crate::bytes;

const SIGNATURE: &[u8; 8] = b"HXCPICFE";
const BLOCK_SIZE: usize = 512;

/// Why an image cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The image does not start with the header of the format.
    Header,
    /// The image is in a later version of the format.
    Version(u8),
    /// The image has a bit rate that the drives do not have, such as that of high density.
    BitRate(u16),
    /// The image ends before the data that its headers announce.
    Truncated,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Header => f.write_str("the file is not an HFE image"),
            Self::Version(version) => {
                write!(f, "version {version} of the HFE format is not supported")
            }
            Self::BitRate(rate) => {
                write!(f, "the disk image has an unsupported bit rate ({rate} kbit/s)")
            }
            Self::Truncated => f.write_str("the disk image ends before its data"),
        }
    }
}

impl std::error::Error for Error {}

fn u16_at(data: &[u8], offset: usize) -> Result<usize, Error> {
    bytes::u16_at(data, offset).map(usize::from).ok_or(Error::Truncated)
}

/// Returns the number of cells of an image that a cell of an FM track takes.
fn fm_cell_length(image: &[u8]) -> Result<usize, Error> {
    Ok(if u16_at(image, 0x0C)? < 200 { 1 } else { 2 })
}

/// Reads an image.
pub fn read(image: &[u8]) -> Result<Disk, Error> {
    if image.starts_with(b"HXCHFEV3") {
        return Err(Error::Version(3));
    }
    if !image.starts_with(SIGNATURE) {
        return Err(Error::Header);
    }
    let header = image.get(..0x1A).ok_or(Error::Truncated)?;
    if header[0x08] != 0 {
        return Err(Error::Version(header[0x08].saturating_add(1)));
    }
    // Double density is at 250 kbit/s, or 300 kbit/s if the drive turns at 360 revolutions per minute, and single
    // density at half as much.
    let bit_rate = u16::from_le_bytes([header[0x0C], header[0x0D]]);
    if !(100..400).contains(&bit_rate) {
        return Err(Error::BitRate(bit_rate));
    }
    let fm_cell_length = fm_cell_length(image)?;
    let track_list = u16_at(image, 0x12)? * BLOCK_SIZE;

    let mut disk = Disk::unformatted(usize::from(header[0x09]) * 2);
    disk.is_write_protected = header[0x14] == 0x00;
    for (index, track) in disk.tracks.iter_mut().enumerate() {
        let side = read_side(image, track_list + index / 2 * 4, index % 2)?;
        if index % 2 < usize::from(header[0x0A]) {
            let cells: Vec<u8> = side.iter().map(|byte| byte.reverse_bits()).collect();
            *track = read_track(Density::Mfm, &cells).or_else(|| {
                if fm_cell_length == 1 {
                    return read_track(Density::Fm, &cells);
                }
                let pairs = cells.as_chunks().0.iter().map(|&cells| u16::from_be_bytes(cells));
                let cells: Vec<u8> = pairs.map(|cells| even_bits(cells | cells >> 1)).collect();
                read_track(Density::Fm, &cells)
            });
        }
    }
    Ok(disk)
}

/// Returns the bytes of a side of the cylinder that has the given entry in the track list.
fn read_side(image: &[u8], entry: usize, head: usize) -> Result<Vec<u8>, Error> {
    let offset = u16_at(image, entry)? * BLOCK_SIZE;
    let length = u16_at(image, entry + 2)?;
    image.get(offset..offset + length).ok_or(Error::Truncated)?;
    let blocks = image[offset..].chunks(BLOCK_SIZE / 2).skip(head).step_by(2);
    let mut side: Vec<u8> = blocks.flatten().copied().take(length / 2).collect();
    // The last block of side 1 is cut short at the end of the images of MAME.
    side.resize(length / 2, 0x00);
    Ok(side)
}

/// Returns the track that has the given cells, or nothing if it has no ID field without errors.
fn read_track(density: Density, cells: &[u8]) -> Option<Track> {
    decode(density, &cells.repeat(2), cells.len() * 8)
        .filter(|track| track.sectors().iter().any(|sector| !sector.has_id_error))
}

/// Writes a disk as an image.
pub fn write(disk: &Disk) -> Vec<u8> {
    let mut image = vec![0xFF; 2 * BLOCK_SIZE];
    image[..0x08].copy_from_slice(SIGNATURE);
    let write_allowed = if disk.is_write_protected { 0x00 } else { 0xFF };
    // The speed of rotation is left out, as in the files of HxC's software, since it depends on the length of each
    // track.
    image[0x08..0x15].copy_from_slice(&[0, 0, 2, 0, 250, 0, 0, 0, 7, 1, 1, 0, write_allowed]);
    // Hardware floppy emulators can only format the cylinders of the image, so it has at least the 40 of a 2D disk.
    replace_tracks(image, &Disk::unformatted(0), disk, 40).expect("the header is whole")
}

/// Returns an image in which the tracks that changed since the disk was read are replaced. The rest of the image stays
/// as it is.
pub fn update(image: &[u8], disk: &Disk) -> Result<Vec<u8>, Error> {
    replace_tracks(image.to_vec(), &read(image)?, disk, 0)
}

/// Replaces the tracks of an image that differ from the original ones, and adds cylinders to it if it has fewer than
/// the disk or than the given number.
fn replace_tracks(
    mut image: Vec<u8>,
    original: &Disk,
    disk: &Disk,
    min_cylinders: usize,
) -> Result<Vec<u8>, Error> {
    let fm_cell_length = fm_cell_length(&image)?;
    let track_list = u16_at(&image, 0x12)? * BLOCK_SIZE;
    // The block of the track list has room for 128 cylinders.
    image.resize(image.len().max(track_list + BLOCK_SIZE), 0xFF);
    let old_count = usize::from(image[0x09]);
    let count = disk.tracks.iter().rposition(Option::is_some).map_or(0, |index| index / 2 + 1);
    let count = count.min(BLOCK_SIZE / 4).max(min_cylinders).max(old_count);
    image[0x09] = count as u8;
    // An image with one side may have anything in the place of side 1.
    let adds_side = image[0x0A] < 2 && disk.tracks.iter().skip(1).step_by(2).any(Option::is_some);
    if adds_side {
        image[0x0A] = 2;
    }
    let fields = encodings(disk);
    if fields != encodings(original) {
        image[0x0B] = fields[0];
        image[0x16..0x1A].copy_from_slice(&fields[1..]);
    }

    for cylinder in 0..count {
        let entry = track_list + cylinder * 4;
        if cylinder >= old_count {
            image[entry..entry + 4].fill(0);
        }
        let tracks = [0, 1].map(|head| disk.track(cylinder as u8, head));
        let is_same = [0, 1].map(|head| {
            tracks[head] == original.track(cylinder as u8, head as u8) && !(head == 1 && adds_side)
        });
        if cylinder < old_count && is_same == [true; 2] {
            continue;
        }
        let mut sides = [Vec::new(), Vec::new()];
        for (head, side) in sides.iter_mut().enumerate() {
            if is_same[head] {
                *side = read_side(&image, entry, head)?;
            } else if let Some(track) = tracks[head] {
                *side = track_bytes(track, fm_cell_length);
            }
        }

        // A cylinder without tracks has the length of a revolution at 300 revolutions per minute.
        let length = match sides.iter().map(Vec::len).max() {
            None | Some(0) => Density::Mfm.track_length() * 2,
            Some(length) => length.min(usize::from(u16::MAX) / 2),
        };
        let blocks = length.div_ceil(BLOCK_SIZE / 2);
        // The new tracks take the place of the old ones if there is enough room, or go at the end.
        let mut offset = u16_at(&image, entry)?;
        if blocks > u16_at(&image, entry + 2)?.div_ceil(BLOCK_SIZE) {
            offset = image.len().div_ceil(BLOCK_SIZE);
        }
        image.resize(image.len().max((offset + blocks) * BLOCK_SIZE), 0x00);
        for (head, side) in sides.iter_mut().enumerate() {
            side.truncate(length);
            // An unformatted track has regular transitions, as in the files of Greaseweazle, which cannot turn a track
            // without any into flux.
            while side.len() < blocks * BLOCK_SIZE / 2 {
                side.push(side.len().checked_sub(2).map_or(0x88, |position| side[position]));
            }
            for (block, bytes) in side.chunks(BLOCK_SIZE / 2).enumerate() {
                let start = (offset + block) * BLOCK_SIZE + head * BLOCK_SIZE / 2;
                image[start..start + bytes.len()].copy_from_slice(bytes);
            }
        }
        image[entry..entry + 2].copy_from_slice(&(offset as u16).to_le_bytes());
        image[entry + 2..entry + 4].copy_from_slice(&(length as u16 * 2).to_le_bytes());
    }
    Ok(image)
}

/// Returns the fields of the header that give the encoding of the tracks and of those of cylinder 0.
fn encodings(disk: &Disk) -> [u8; 5] {
    let code = |density| if density == Density::Fm { 0x02 } else { 0x00 };
    let first = disk.tracks.iter().skip(2).chain(&disk.tracks).flatten().next();
    let density = first.map_or(Density::Mfm, |track| track.density);
    let mut fields = [code(density), 0xFF, 0xFF, 0xFF, 0xFF];
    for head in 0..2 {
        if let Some(track) = disk.track(0, head).filter(|track| track.density != density) {
            let field = 1 + usize::from(head) * 2;
            fields[field..field + 2].copy_from_slice(&[0x00, code(track.density)]);
        }
    }
    fields
}

/// Returns the bytes of a side that has the given track.
fn track_bytes(track: &Track, fm_cell_length: usize) -> Vec<u8> {
    let mut cells = encode(track);
    if track.density == Density::Fm && fm_cell_length == 2 {
        cells = cells.iter().flat_map(|&cells| spread_bits(cells).to_be_bytes()).collect();
    }
    cells.iter().map(|byte| byte.reverse_bits()).collect()
}

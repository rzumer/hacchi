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

use super::cells::{decode, even_bits};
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

//! Disk images in the IMD format of ImageDisk, a program by Dave Dunfield that copies disks with the controller of a
//! PC, following its description of the format (`IMD.TXT` of ImageDisk 1.20, section 6). A file starts with a header
//! of text, which ends with 1A, then has a record for each track:
//!
//! | Size          | Contents                                                                          |
//! |---------------|-----------------------------------------------------------------------------------|
//! | 1             | The mode: the transfer rate and the density                                       |
//! | 1             | The cylinder                                                                      |
//! | 1             | The head, with bit 7 set if a map of cylinders follows, and bit 6 if one of heads |
//! | 1             | The number of sectors                                                             |
//! | 1             | The size code of the sectors, or FF if a table of their sizes follows             |
//! | 1 per sector  | The number of each sector, R, in the order in which they were found               |
//! | 1 per sector  | The C of each sector, if it differs from the cylinder                             |
//! | 1 per sector  | The H of each sector, if it differs from the head                                 |
//! | 2 per sector  | The size of each sector, if there is a table                                      |
//! | ...           | A record of the data of each sector                                               |
//!
//! A record of data starts with its type: 00 for a sector whose data could not be read, 01 for data that follows, 02
//! for data that is all the same byte, which follows, and the same plus 2 with a deleted data address mark, plus 4 with
//! an error in the data, and plus 6 with both.
//!
//! Modes 0, 1 and 2 are FM at 500, 300 and 250 kbit/s, and modes 3, 4 and 5 are MFM at the same transfer rates, of
//! which FM has half as much data. Disks of double density are at 250 kbit/s in a drive that turns at 300 revolutions
//! per minute, and at 300 kbit/s in a drive that turns at 360. The track is the same, so both are read, but disks of
//! high density, at 500 kbit/s, are refused. As in D88 images, positions and gaps are not part of the format, so tracks
//! are laid out from their sectors (see [`super::Track::new`]).

use super::{track_index, Density, Disk, Id, Sector};

/// The character that ends the header.
const END_OF_HEADER: u8 = 0x1A;

/// Why an image cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The image does not start with the header of the format.
    Header,
    /// The image ends before the data that its records announce.
    Truncated,
    /// A track was recorded at a transfer rate that the drives do not have, or with an unknown mode.
    Mode(u8),
    /// A track has sectors of an unknown size code.
    SizeCode(u8),
    /// A track has a sector of fewer than 128 bytes.
    SectorSize(usize),
    /// A record of data has an unknown type.
    Record(u8),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Header => f.write_str("the file is not an ImageDisk image"),
            Self::Truncated => f.write_str("the disk image ends before its data"),
            Self::Mode(mode) => {
                write!(f, "the disk image has a track in an unsupported mode ({mode})")
            }
            Self::SizeCode(code) => {
                write!(f, "the disk image has sectors of an unknown size ({code})")
            }
            Self::SectorSize(size) => {
                write!(f, "the disk image has a sector of an unsupported size ({size} bytes)")
            }
            Self::Record(kind) => {
                write!(f, "the disk image has sector data of an unknown type ({kind})")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Reads bytes from an image, in order.
struct Reader<'a> {
    image: &'a [u8],
    position: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, count: usize) -> Result<&[u8], Error> {
        let bytes = self.image.get(self.position..self.position + count).ok_or(Error::Truncated)?;
        self.position += count;
        Ok(bytes)
    }

    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.bytes(1)?[0])
    }
}

/// Reads an image.
pub fn read(image: &[u8]) -> Result<Disk, Error> {
    let mut disk = Disk::from_sectors(&sectors(image)?);
    disk.find_track_pitch();
    Ok(disk)
}

/// Returns the sectors of each track of an image.
pub fn sectors(image: &[u8]) -> Result<Vec<Vec<Sector>>, Error> {
    if !image.starts_with(b"IMD ") {
        return Err(Error::Header);
    }
    let header = image.iter().position(|&byte| byte == END_OF_HEADER).ok_or(Error::Header)?;
    let mut reader = Reader { image, position: header + 1 };

    let mut tracks = Vec::new();
    while reader.position < image.len() {
        let [mode, cylinder, head, count, size] = reader.bytes(5)?.try_into().expect("5 bytes");
        // With its full analysis, ImageDisk writes a record in mode 0 without sectors for a track on which it finds no
        // ID field (`write_null` in `IMD.C`, version 1.20). The track is left unformatted.
        if count == 0 {
            continue;
        }
        let density = match mode {
            1 | 2 => Density::Fm,
            4 | 5 => Density::Mfm,
            _ => return Err(Error::Mode(mode)),
        };
        let count = usize::from(count);
        let numbers = reader.bytes(count)?.to_vec();
        let cylinders =
            if head & 0x80 != 0 { reader.bytes(count)?.to_vec() } else { vec![cylinder; count] };
        let heads =
            if head & 0x40 != 0 { reader.bytes(count)?.to_vec() } else { vec![head & 0x3F; count] };
        let sizes: Vec<usize> = match size {
            0..=6 => vec![128 << size; count],
            0xFF => {
                let table = reader.bytes(count * 2)?.as_chunks().0.iter();
                table.map(|&size| usize::from(u16::from_le_bytes(size))).collect()
            }
            _ => return Err(Error::SizeCode(size)),
        };
        if let Some(&size) = sizes.iter().find(|&&size| size < 128) {
            return Err(Error::SectorSize(size));
        }

        let mut sectors = Vec::with_capacity(count);
        for index in 0..count {
            let size = sizes[index];
            let kind = reader.byte()?;
            let data = match kind {
                0 => None,
                1 | 3 | 5 | 7 => Some(reader.bytes(size)?.to_vec()),
                2 | 4 | 6 | 8 => Some(vec![reader.byte()?; size]),
                _ => return Err(Error::Record(kind)),
            };
            sectors.push(Sector {
                // The size code of a sector of 128 << n bytes is n.
                id: Id {
                    c: cylinders[index],
                    h: heads[index],
                    r: numbers[index],
                    n: (size / 128).ilog2() as u8,
                },
                density,
                is_deleted: matches!(kind, 3 | 4 | 7 | 8),
                has_id_error: false,
                // A sector whose data could not be read is taken to have no data field, as the image does not give the
                // reason. By default, ImageDisk also leaves out data with a CRC error (`IMD.TXT`, section 2.1.10).
                data: data.map(|data| (data, kind >= 5)),
            });
        }

        let index = track_index(cylinder, head);
        if index >= tracks.len() {
            tracks.resize(index + 1, Vec::new());
        }
        tracks[index] = sectors;
    }
    Ok(tracks)
}

//! Disk images in the HFE format of the HxC Floppy Emulator, which hardware floppy emulators use, following its
//! specification by Jean-François Del Nero (HFE HxC Floppy Emulator File Format Specifications 3.1, May 2019). They
//! hold the cells of each track (see `cells.rs`). A file starts with a header, whose unused bytes are FF:
//!
//! | Offset | Size   | Contents                                                                                  |
//! |--------|--------|-------------------------------------------------------------------------------------------|
//! | 00     | 8      | `HXCPICFE`, or `HXCHFEV3` in version 3                                                    |
//! | 08     | 1      | 00 in versions 1 and 3, 01 in version 2                                                   |
//! | 09     | 1      | The number of cylinders                                                                   |
//! | 0A     | 1      | The number of sides                                                                       |
//! | 0B     | 1      | The encoding of the tracks: 00 for MFM, 02 for FM                                         |
//! | 0C     | 2      | The bit rate in kbit/s, which is half the number of cells per millisecond                 |
//! | 0E     | 2      | The speed of rotation, which is not used                                                  |
//! | 10     | 1      | The interface of the drive: 07 for the one of Shugart at double density                   |
//! | 11     | 1      | Reserved, 01 in the files of HxC's software                                               |
//! | 12     | 2      | The offset of the track list, in blocks of 512 bytes                                      |
//! | 14     | 1      | 00 if the disk is write-protected, FF otherwise                                           |
//! | 15     | 1      | The step mode, which is not used: FF for single steps, 00 for double ones                 |
//! | 16     | 2 each | 00 and the encoding of each track of cylinder 0, or FF and FF if it is that of the others |
//!
//! The track list has the offset of each cylinder, in blocks of 512 bytes, and the length of both sides together, in
//! bytes, as numbers of 16 bits. The first half of each block belongs to side 0 and the second one to side 1. Each bit
//! is a cell, from the least significant one of each byte.
//!
//! The cells of FM tracks last twice as long as those of MFM ones, so each of them takes two cells of the image, and
//! the transitions are in the second one (`bintofm` in HxC's `libhxcfe`). Images at 125 kbit/s, which only suit FM,
//! have them once.
//!
//! Both sides of a cylinder have the same length. When their tracks do not, the end of the shorter one is repeated in
//! version 1, as HxC's software does, which breaks a sector that goes past the index hole. In version 3, commands fill
//! the shorter side instead, and leave out the cells after the end of a track in its last byte.
//!
//! Version 3 adds commands between the cells, with the most significant bit first, that mark weak cells and follow the
//! speed of the disk that was dumped. F2 and F4 are given here as HxC's software and Greaseweazle read them, since the
//! specification (p. 7) describes them as a rate and as a command that does nothing:
//!
//! | Command      | Meaning                                                                                        |
//! |--------------|------------------------------------------------------------------------------------------------|
//! | F0           | Nothing, which keeps both sides at the same cell                                               |
//! | F1           | The index pulse starts                                                                         |
//! | F2, a number | The next cells last that many periods of a clock at 36 MHz                                     |
//! | F3, a number | That many cells are left out of the next byte or command, from the first one                   |
//! | F4           | 8 weak cells                                                                                   |
//!
//! Disks are written in version 3, which has weak cells. The specification calls it experimental, but HxC's software,
//! Greaseweazle and the FlashFloppy firmware of floppy emulators read it. MAME only reads version 1. The changes to a
//! disk can also be written to an existing image in version 1, but not to one in version 3, since the durations of its
//! cells are not kept when it is read. Version 2 has other commands, and even HxC's software does not read it.
//!
//! A track without an ID field is unformatted.

use super::{mark, Density, Disk, Track, BYTE_CELLS};
use crate::bytes;
use std::iter::{repeat, repeat_n};

const SIGNATURE: &[u8; 8] = b"HXCPICFE";
const SIGNATURE_V3: &[u8; 8] = b"HXCHFEV3";
const BLOCK_SIZE: usize = 512;

/// The commands of version 3.
mod command {
    pub const NOTHING: u8 = 0xF0;
    pub const INDEX: u8 = 0xF1;
    pub const CELL_DURATION: u8 = 0xF2;
    pub const SKIP: u8 = 0xF3;
    pub const WEAK: u8 = 0xF4;
}

/// Why an image cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The image does not start with the header of the format.
    Header,
    /// The image is in a version of the format that is not read, or to which the disk cannot be written.
    Version(u8),
    /// The image has a bit rate that the drives do not have, such as that of high density.
    BitRate(usize),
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

/// Returns the version of the format that an image is in, or `None` if it does not start with the header of any.
pub fn version(image: &[u8]) -> Option<u8> {
    match image.split_first_chunk()? {
        (SIGNATURE, [0, ..]) => Some(1),
        (SIGNATURE, [1, ..]) => Some(2),
        (SIGNATURE_V3, [0, ..]) => Some(3),
        _ => None,
    }
}

/// Reads an image.
pub fn read(image: &[u8]) -> Result<Disk, Error> {
    let version = version(image).ok_or(Error::Header)?;
    if version == 2 {
        return Err(Error::Version(version));
    }
    let header = image.get(..0x1A).ok_or(Error::Truncated)?;
    // Double density is at 250 kbit/s, or 300 kbit/s if the drive turns at 360 revolutions per minute, and single
    // density at half as much.
    let bit_rate = u16_at(image, 0x0C)?;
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
            let (cells, weak_cells) = if version == 3 {
                run_commands(&side)
            } else {
                let cells = side.iter().flat_map(|byte| (0..8).map(move |cell| byte >> cell & 1));
                (cells.map(|cell| cell != 0).collect(), Vec::new())
            };
            *track = read_track(Density::Mfm, &cells, &weak_cells).or_else(|| {
                let fm_cells = |cells: &[bool]| -> Vec<bool> {
                    cells.chunks(fm_cell_length).map(|cells| cells.contains(&true)).collect()
                };
                read_track(Density::Fm, &fm_cells(&cells), &fm_cells(&weak_cells))
            });
        }
    }
    disk.find_track_pitch();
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

/// Returns the cells of a side of version 3 from the index pulse on, and whether each of them is weak. No byte of cells
/// is a command, as they do not have a transition in 4 cells in a row.
fn run_commands(side: &[u8]) -> (Vec<bool>, Vec<bool>) {
    let (mut cells, mut weak_cells) = (Vec::new(), Vec::new());
    let mut index_pulse = None;
    let mut bytes = side.iter().map(|byte| byte.reverse_bits());
    while let Some(byte) = bytes.next() {
        let (skipped_cells, byte) = match byte {
            command::INDEX => {
                index_pulse.get_or_insert(cells.len());
                continue;
            }
            command::CELL_DURATION => {
                bytes.next();
                continue;
            }
            command::SKIP => (bytes.next().unwrap_or(0) % 8, bytes.next().unwrap_or(0)),
            byte => (0, byte),
        };
        if byte < command::NOTHING || byte == command::WEAK {
            let is_weak = byte == command::WEAK;
            let bits = if is_weak { 0 } else { byte };
            cells.extend((skipped_cells..8).map(|cell| bits & 0x80 >> cell != 0));
            weak_cells.resize(cells.len(), is_weak);
        }
    }
    // The pulse can start anywhere in the image, such as 2.5 ms before the end in those that HxC's software makes from
    // D88 images.
    let index_pulse = index_pulse.unwrap_or(0);
    cells.rotate_left(index_pulse);
    weak_cells.rotate_left(index_pulse);
    (cells, weak_cells)
}

/// Returns the track that has the given cells, or nothing if it is unformatted.
fn read_track(density: Density, cells: &[bool], weak_cells: &[bool]) -> Option<Track> {
    let mut track = Track::from_cells(density, cells);
    let weak_cells = weak_cells.iter().enumerate().filter(|(_, is_weak)| **is_weak);
    weak_cells.for_each(|(position, _)| track.set_weak(position));
    is_formatted(&track).then_some(track)
}

/// Returns whether a track has an ID field. In FM, it must be without errors, as its address mark is a single byte that
/// the noise of an unformatted track can have by chance.
fn is_formatted(track: &Track) -> bool {
    let is_valid = |position| track.density == Density::Mfm || !track.read_field(position, 4).1;
    track.length() > 0
        && track.address_marks().any(|(position, mark)| mark == mark::ID && is_valid(position))
}

/// Writes a disk as an image. The disk that is read from it gives the same image again.
pub fn write(disk: &Disk) -> Vec<u8> {
    let mut disk = disk.clone();
    for track in &mut disk.tracks {
        track.take_if(|track| !is_formatted(track));
    }
    let mut image = vec![0xFF; 2 * BLOCK_SIZE];
    image[..0x08].copy_from_slice(SIGNATURE_V3);
    let write_allowed = if disk.is_write_protected { 0x00 } else { 0xFF };
    // The speed of rotation is left out, as in the files of HxC's software, since it depends on the length of each
    // track.
    image[0x08..0x15].copy_from_slice(&[0, 0, 2, 0, 250, 0, 0, 0, 7, 1, 1, 0, write_allowed]);
    // Hardware floppy emulators can only format the cylinders of the image, so it has at least the 40 of a 2D disk.
    replace_tracks(image, &Disk::unformatted(0), &disk, 40).expect("the header is whole")
}

/// Returns an image in version 1 in which the tracks that changed since the disk was read are replaced. The rest of the
/// image stays as it is, with its write protection. An image in another version, or a disk with weak cells, gives an
/// error.
pub fn update(image: &[u8], disk: &Disk) -> Result<Vec<u8>, Error> {
    let version = version(image).ok_or(Error::Header)?;
    if version != 1 || disk.tracks.iter().flatten().any(Track::has_weak_cells) {
        return Err(Error::Version(version));
    }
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
        let mut weak_sides = [Vec::new(), Vec::new()];
        // The number of cells of each side. Without a track, it goes on until the end of the other one.
        let mut cell_counts = [usize::MAX; 2];
        for (head, side) in sides.iter_mut().enumerate() {
            if is_same[head] {
                *side = read_side(&image, entry, head)?;
            } else if let Some(track) = tracks[head] {
                (*side, weak_sides[head], cell_counts[head]) = track_bytes(track, fm_cell_length);
            }
        }

        // A cylinder without tracks has the length of a revolution at 300 revolutions per minute.
        let mut length = match sides.iter().map(Vec::len).max() {
            None | Some(0) => Density::Mfm.track_length() * 2,
            Some(length) => length.min(usize::from(u16::MAX) / 2),
        };
        // An unformatted track has regular transitions, as in the files of Greaseweazle, which cannot turn a track
        // without any into flux.
        let fill = |side: &mut Vec<u8>, length: usize| {
            while side.len() < length {
                side.push(side.len().checked_sub(2).map_or(0x88, |position| side[position]));
            }
        };
        for side in &mut sides {
            side.truncate(length);
            fill(side, length);
        }
        if version(&image) == Some(3) {
            sides = add_commands(&sides, &weak_sides, cell_counts);
            length = sides[0].len().min(usize::from(u16::MAX) / 2);
        }
        let blocks = length.div_ceil(BLOCK_SIZE / 2);
        // The new tracks take the place of the old ones if there is enough room, or go at the end.
        let mut offset = u16_at(&image, entry)?;
        if blocks > u16_at(&image, entry + 2)?.div_ceil(BLOCK_SIZE) {
            offset = image.len().div_ceil(BLOCK_SIZE);
        }
        image.resize(image.len().max((offset + blocks) * BLOCK_SIZE), 0x00);
        for (head, side) in sides.iter_mut().enumerate() {
            if version(&image) == Some(3) {
                side.resize(blocks * BLOCK_SIZE / 2, command::NOTHING.reverse_bits());
            }
            fill(side, blocks * BLOCK_SIZE / 2);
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

/// Returns the bytes of a side that has the given track, the mask of its weak cells, which is empty if it has none, and
/// its number of cells.
fn track_bytes(track: &Track, fm_cell_length: usize) -> (Vec<u8>, Vec<u8>, usize) {
    let cell_length = if track.density == Density::Fm { fm_cell_length } else { 1 };
    let bytes = |mut cells: Vec<bool>| -> Vec<u8> {
        // The last byte is filled with the cells of the gap.
        while !cells.len().is_multiple_of(8) {
            cells.push(cells[cells.len() - BYTE_CELLS]);
        }
        let cells = cells.as_chunks::<8>().0.iter();
        cells
            .map(|cells| (0..8).fold(0, |byte, cell| byte | u8::from(cells[cell]) << cell))
            .collect()
    };
    let cells = track.cells().flat_map(|cell| repeat_n(false, cell_length - 1).chain([cell]));
    let weak_cells = track.weak_cells().flat_map(|is_weak| repeat_n(is_weak, cell_length));
    let weak_cells = if track.has_weak_cells() { bytes(weak_cells.collect()) } else { Vec::new() };
    (bytes(cells.collect()), weak_cells, track.length() * cell_length)
}

/// Returns the sides of a cylinder in version 3, from those of version 1, the masks of their weak cells, which can be
/// empty, and their numbers of cells.
fn add_commands(
    sides: &[Vec<u8>; 2],
    weak_sides: &[Vec<u8>; 2],
    cell_counts: [usize; 2],
) -> [Vec<u8>; 2] {
    // Cells of 2 µs, and the index pulse.
    let start = [command::CELL_DURATION, 72, command::INDEX];
    let mut output = [start.to_vec(), start.to_vec()];
    let bytes = |head: usize| {
        let weak_cells = weak_sides[head].iter().chain(repeat(&0x00));
        let bytes = sides[head].iter().zip(weak_cells);
        bytes.map(|(cells, weak_cells)| (cells.reverse_bits(), weak_cells.reverse_bits()))
    };
    for (index, (side_0, side_1)) in bytes(0).zip(bytes(1)).enumerate() {
        for (head, (cells, weak_cells)) in [side_0, side_1].into_iter().enumerate() {
            let count = cell_counts[head].saturating_sub(index * 8).min(8);
            add_cells(&mut output[head], cells, weak_cells, count);
        }
        let length = output[0].len().max(output[1].len());
        output.iter_mut().for_each(|side| side.resize(length, command::NOTHING));
    }
    output.map(|side| side.into_iter().map(u8::reverse_bits).collect())
}

/// Adds the first cells of a byte, of which some can be weak, to a side in version 3.
fn add_cells(side: &mut Vec<u8>, cells: u8, weak_cells: u8, count: usize) {
    match (count, weak_cells) {
        (8, 0xFF) => return side.push(command::WEAK),
        (8, 0x00) if cells < command::NOTHING => return side.push(cells),
        _ => {}
    }
    // Each part of the byte is weak or not. A byte of cells that would be read as a command has two parts.
    let is_weak = |cell: usize| weak_cells & 0x80 >> cell != 0;
    let part = |cell: usize| if weak_cells == 0 { cell < 4 } else { is_weak(cell) };
    let mut start = 0;
    while start < count {
        let length = (start..count).take_while(|&cell| part(cell) == part(start)).count();
        let skipped_cells = 8 - length;
        let byte = if is_weak(start) { command::WEAK } else { cells << start >> skipped_cells };
        side.extend([command::SKIP, skipped_cells as u8, byte]);
        start += length;
    }
}

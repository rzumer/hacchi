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
//! At 250 kbit/s, a cell lasts 2 µs (p. 5), as in `cells.rs`, so that the clock and the data of a bit in FM take two of
//! them each. HxC's software puts their transitions in the second one too (`bintofm` in `libhxcfe`). Images at 125
//! kbit/s, which only suit FM, have cells of 4 µs.
//!
//! Both sides of a cylinder have the same length. When their tracks do not, HxC's software repeats the end of the
//! shorter one in version 1, which breaks a sector that goes past the index hole. In version 3, commands fill the
//! shorter side instead, and leave out the cells after the end of a track in its last byte.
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
//! Greaseweazle and the FlashFloppy firmware of floppy emulators read it. MAME only reads version 1. Version 2 has
//! other commands, and even HxC's software does not read it.
//!
//! A track without an ID field is unformatted.

use super::{mark, Density, Disk, Track, TRACK_CELLS};
use crate::bytes;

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
    /// The image is in version 2 of the format, which is not read.
    Version,
    /// The image has a bit rate that the drives do not have, such as that of high density.
    BitRate(usize),
    /// The image ends before the data that its headers announce.
    Truncated,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Header => f.write_str("the file is not an HFE image"),
            Self::Version => f.write_str("version 2 of the HFE format is not supported"),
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

/// Reads an image.
pub fn read(image: &[u8]) -> Result<Disk, Error> {
    let has_commands = match image.split_first_chunk() {
        Some((SIGNATURE, [0, ..])) => false,
        Some((SIGNATURE, [1, ..])) => return Err(Error::Version),
        Some((SIGNATURE_V3, [0, ..])) => true,
        _ => return Err(Error::Header),
    };
    let header = image.get(..0x1A).ok_or(Error::Truncated)?;
    // Double density is at 250 kbit/s, or 300 kbit/s if the drive turns at 360 revolutions per minute, and single
    // density at half as much.
    let bit_rate = u16_at(image, 0x0C)?;
    if !(100..400).contains(&bit_rate) {
        return Err(Error::BitRate(bit_rate));
    }
    let track_list = u16_at(image, 0x12)? * BLOCK_SIZE;

    let mut disk = Disk::unformatted(usize::from(header[0x09]) * 2);
    disk.is_write_protected = header[0x14] == 0x00;
    for (index, track) in disk.tracks.iter_mut().enumerate() {
        let side = read_side(image, track_list + index / 2 * 4, index % 2)?;
        if index % 2 < usize::from(header[0x0A]) {
            let (mut cells, mut weak_cells) = if has_commands {
                run_commands(&side)
            } else {
                let cells = side.iter().flat_map(|byte| (0..8).map(move |cell| byte >> cell & 1));
                (cells.map(|cell| cell != 0).collect(), Vec::new())
            };
            // At 125 kbit/s, a cell lasts 4 µs.
            if bit_rate < 200 {
                cells = cells.iter().flat_map(|cell| [false, *cell]).collect();
                weak_cells = weak_cells.iter().flat_map(|is_weak| [*is_weak; 2]).collect();
            }
            *track = read_track(&cells, &weak_cells);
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
/// is a command, as they do not have a transition in 4 cells in a row, except for bytes FF in FM at 125 kbit/s. No
/// image is known that has those.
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
            // The duration is left out, so that the cells are evenly spaced over a revolution. On 53 recorded disks for
            // the PC-8801, the speed over the length of a sector is within 1.7% of the average.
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
fn read_track(cells: &[bool], weak_cells: &[bool]) -> Option<Track> {
    let mut track = Track::from_cells(cells);
    let weak_cells = weak_cells.iter().enumerate().filter(|(_, is_weak)| **is_weak);
    weak_cells.for_each(|(position, _)| track.set_weak(position));
    is_formatted(&track).then_some(track)
}

/// Returns whether a track has an ID field. In FM, it must be without errors, as its address mark is a single byte that
/// the noise of an unformatted track can have by chance.
fn is_formatted(track: &Track) -> bool {
    let is_valid =
        |density, position| density == Density::Mfm || !track.read_field(density, position, 4).1;
    let mut marks = track.address_marks();
    track.length() > 0
        && marks.any(|(position, density, mark)| mark == mark::ID && is_valid(density, position))
}

/// Writes a disk as an image. The disk that is read from it gives the same image again.
pub fn write(disk: &Disk) -> Vec<u8> {
    let mut disk = disk.clone();
    for track in &mut disk.tracks {
        track.take_if(|track| !is_formatted(track));
    }
    // Hardware floppy emulators can only format the cylinders of the image, so it has at least the 40 of a 2D disk. The
    // block of the track list has room for 128.
    let last_track = disk.tracks.iter().rposition(Option::is_some).unwrap_or(0);
    let cylinders = (last_track / 2 + 1).clamp(40, BLOCK_SIZE / 4) as u8;
    let code = |track: &Track| if track.density() == Density::Fm { 0x02 } else { 0x00 };
    let first_track = disk.tracks.iter().skip(2).chain(&disk.tracks).flatten().next();
    let encoding = first_track.map_or(0x00, code);
    let write_allowed = if disk.is_write_protected { 0x00 } else { 0xFF };

    let mut image = vec![0xFF; 2 * BLOCK_SIZE];
    image[..0x08].copy_from_slice(SIGNATURE_V3);
    // The speed of rotation is left out, as in the files of HxC's software, since it depends on the length of each
    // track.
    let header = [0, cylinders, 2, encoding, 250, 0, 0, 0, 7, 1, 1, 0, write_allowed];
    image[0x08..0x15].copy_from_slice(&header);
    for head in 0..2 {
        if let Some(code) = disk.track(0, head).map(code).filter(|code| *code != encoding) {
            let field = 0x16 + usize::from(head) * 2;
            image[field..field + 2].copy_from_slice(&[0x00, code]);
        }
    }

    for cylinder in 0..cylinders {
        let mut sides = cylinder_bytes([0, 1].map(|head| disk.track(cylinder, head)));
        let length = sides[0].len().min(usize::from(u16::MAX) / 2);
        let entry =
            [image.len() / BLOCK_SIZE, length * 2].map(|field| (field as u16).to_le_bytes());
        image[BLOCK_SIZE + usize::from(cylinder) * 4..][..4].copy_from_slice(entry.as_flattened());
        for side in &mut sides {
            side.resize(length.next_multiple_of(BLOCK_SIZE / 2), command::NOTHING);
        }
        let [side_0, side_1] = sides.each_ref().map(|side| side.chunks(BLOCK_SIZE / 2));
        let bytes = side_0.zip(side_1).flat_map(|(side_0, side_1)| [side_0, side_1]).flatten();
        image.extend(bytes.map(|byte| byte.reverse_bits()));
    }
    image
}

/// Returns the bytes of both sides of a cylinder, which have the same length, with the first cell in the most
/// significant bit.
fn cylinder_bytes(tracks: [Option<&Track>; 2]) -> [Vec<u8>; 2] {
    // The cells of each side, and whether they are weak. An unformatted track is as long as the other one, or as a
    // revolution at 300 revolutions per minute, and has regular transitions, as in the files of Greaseweazle, which
    // cannot turn a track without any into flux.
    let length = tracks.iter().flatten().map(|track| track.length()).max().unwrap_or(TRACK_CELLS);
    let sides = tracks.map(|track| match track {
        Some(track) => track.cells().zip(track.weak_cells()).collect(),
        None => {
            (0..length.next_multiple_of(8)).map(|cell| (cell % 4 == 3, false)).collect::<Vec<_>>()
        }
    });
    // Cells of 2 µs, and the index pulse.
    let mut output = [const { [command::CELL_DURATION, 72, command::INDEX] }; 2].map(Vec::from);
    for start in (0..length).step_by(8) {
        for (side, output) in sides.iter().zip(&mut output) {
            add_cells(output, &side[start.min(side.len())..(start + 8).min(side.len())]);
        }
        let length = output[0].len().max(output[1].len());
        output.iter_mut().for_each(|side| side.resize(length, command::NOTHING));
    }
    output
}

/// Adds up to 8 cells to a side, each of which has a transition or not, and is weak or not.
fn add_cells(side: &mut Vec<u8>, cells: &[(bool, bool)]) {
    let byte =
        |cells: &[(bool, bool)]| cells.iter().fold(0, |byte, cell| byte << 1 | u8::from(cell.0));
    // The weak cells of a byte are apart from the others, and a byte that would be read as a command has two parts.
    let is_command = cells.len() == 8 && byte(cells) >= command::NOTHING;
    let (first, last) = cells.split_at(if is_command { 4 } else { 0 });
    for part in [first, last].into_iter().flat_map(|cells| cells.chunk_by(|a, b| a.1 == b.1)) {
        if part.len() < 8 {
            side.extend([command::SKIP, 8 - part.len() as u8]);
        }
        side.push(if part[0].1 { command::WEAK } else { byte(part) });
    }
}

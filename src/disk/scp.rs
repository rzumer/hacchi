//! Flux images in the SCP format of the SuperCard Pro, which other programs that copy disks also write, following its
//! specification by Jim Drew (SuperCard Pro Image File Specification 2.5, February 2024). They hold the time between
//! the flux transitions of each track, over one or more revolutions. A file starts with a header:
//!
//! | Offset | Size    | Contents                                                                                 |
//! |--------|---------|------------------------------------------------------------------------------------------|
//! | 00     | 3       | `SCP`                                                                                    |
//! | 05     | 1       | The number of revolutions of each track                                                  |
//! | 06     | 1       | The first track, numbered as by [`track_index`](super::track_index)                      |
//! | 07     | 1       | The last track                                                                           |
//! | 10     | 4 × 168 | The offset of each track, or 0 if it is not in the image                                 |
//!
//! Each track has a header, whose offsets are relative to its start:
//!
//! | Offset | Size    | Contents                                                                                 |
//! |--------|---------|------------------------------------------------------------------------------------------|
//! | 00     | 3       | `TRK`                                                                                    |
//! | 04     | 12 each | The duration of each revolution, its number of intervals and the offset of the first one |
//!
//! Intervals are big-endian numbers of 16 bits, unlike the other numbers. An interval of 0 stands for 65536 without a
//! transition, which is added to the next one.
//!
//! # Decoding
//!
//! A bit takes two cells, one for the clock and one for the data, each with or without a transition. A phase-locked
//! loop recovers the cells from the intervals, as NEC recommends for the µPD765 (Application Note 8, 1979, p. 16-22).
//! It is meant to read what was recorded, and is not a model of the data separator of the PC-8031 family. The period
//! of the cells is relative to the duration of the revolution, so neither the speed of the drive that read the disk
//! nor the unit of the intervals matters.
//!
//! Address marks, the only bytes with missing clock bits, give the alignment of the bytes that follow them. A sector
//! whose data field contains the address marks of others, as some copy protections have, is read with the alignment of
//! each mark in turn, while a controller keeps that of the sector.
//!
//! A [`Track`] is the same at every revolution, while weak bits are not. The revolution with the most sectors without
//! errors is kept, as programs try again after an error. A track on which no ID field can be read is unformatted.

use super::{Density, Disk, Track, TrackByte};
use crate::bytes;

/// The number of cells of a byte.
const CELLS: usize = 16;

/// How much of the distance between a transition and the center of its cell the phase-locked loop adds to its phase and
/// to its period. The dumps of 23 disks of the PC-8801 give the same sectors with a phase gain of 0.25 to 0.5 and a
/// period gain of 0.025 to 0.1.
const PHASE_GAIN: f64 = 0.5;
const PERIOD_GAIN: f64 = 0.05;
/// The largest relative deviation of the period from its nominal value, as the speed of drives varies.
const PERIOD_RANGE: f64 = 0.1;

/// Why an image cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The image or one of its tracks does not start with the header of the format.
    Header,
    /// The image ends before the data that its headers announce.
    Truncated,
    /// No sector can be read, such as on a disk of high density.
    NoSectors,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Header => "the file is not a SuperCard Pro image",
            Self::Truncated => "the disk image ends before its data",
            Self::NoSectors => "the disk image has no sectors that can be read",
        })
    }
}

impl std::error::Error for Error {}

fn u32_at(data: &[u8], offset: usize) -> Result<usize, Error> {
    bytes::u32_at(data, offset).map(|number| number as usize).ok_or(Error::Truncated)
}

/// Reads an image.
pub fn read(image: &[u8]) -> Result<Disk, Error> {
    if !image.starts_with(b"SCP") {
        return Err(Error::Header);
    }
    let header = image.get(..0x10).ok_or(Error::Truncated)?;
    let [revolutions, first, last] = [header[5], header[6], header[7]].map(usize::from);

    let mut disk = Disk::unformatted(last + 1);
    for (index, track) in disk.tracks.iter_mut().enumerate().skip(first) {
        let offset = u32_at(image, 0x10 + index * 4)?;
        if offset == 0 {
            continue;
        }
        let data = image.get(offset..).ok_or(Error::Truncated)?;
        if !data.starts_with(b"TRK") {
            return Err(Error::Header);
        }
        let mut flux = Vec::with_capacity(revolutions);
        for revolution in 0..revolutions {
            let count = u32_at(data, 0x08 + revolution * 12)?;
            let offset = u32_at(data, 0x0C + revolution * 12)?;
            let intervals = data.get(offset..).and_then(|flux| flux.get(..count * 2));
            flux.push(intervals.ok_or(Error::Truncated)?.as_chunks().0);
        }
        // A revolution is empty if it has no transition, or if the image has fewer than its header gives.
        flux.retain(|intervals| !intervals.is_empty());
        *track = read_track(Density::Mfm, &flux).or_else(|| read_track(Density::Fm, &flux));
    }
    if disk.tracks.iter().all(Option::is_none) {
        return Err(Error::NoSectors);
    }
    Ok(disk)
}

/// Returns the track from the revolution with the most sectors without errors, then with the most ID fields without
/// errors, or nothing if there are none.
fn read_track(density: Density, revolutions: &[&[[u8; 2]]]) -> Option<Track> {
    let mut best = None;
    let mut best_counts = (0, 0);
    for (index, revolution) in revolutions.iter().enumerate() {
        let next = revolutions[(index + 1) % revolutions.len()];
        let Some(track) = decode(density, revolution, next) else { continue };
        let mut sectors = track.sectors();
        sectors.retain(|sector| !sector.has_id_error);
        let ids = sectors.len();
        sectors.retain(|sector| matches!(sector.data, Some((_, false))));
        let counts = (sectors.len(), ids);
        if counts > best_counts {
            (best, best_counts) = (Some(track), counts);
        }
    }
    best
}

/// Returns whether the cells of a byte, which alternate between clock and data bits, are those of an address mark.
fn is_mark(density: Density, cells: u16) -> bool {
    match density {
        // A1 without the clock bit between its fifth and sixth bits (Standard Microsystems, FDC179X, 1983 Data
        // Catalog, p. 366).
        Density::Mfm => cells == 0x4489,
        // FE, FB and F8 with the clock bits C7 rather than FF (Intel, "8271", 1981 Peripheral Design Handbook,
        // p. 1-134).
        Density::Fm => matches!(cells, 0xF57E | 0xF56F | 0xF56A),
    }
}

/// Decodes the intervals of a revolution, which is followed by another one. Returns `None` if it has no address
/// mark.
fn decode(density: Density, revolution: &[[u8; 2]], next: &[[u8; 2]]) -> Option<Track> {
    let duration = |&interval: &[u8; 2]| match u16::from_be_bytes(interval) {
        0 => 65536.0,
        interval => f64::from(interval),
    };
    let revolution_duration: f64 = revolution.iter().map(duration).sum();
    let nominal_period = revolution_duration / (density.track_length() * CELLS) as f64;
    let min_period = nominal_period * (1.0 - PERIOD_RANGE);
    let max_period = nominal_period * (1.0 + PERIOD_RANGE);

    // The contents of the shift register after each cell, with the last 16 cells, and the number of cells in the
    // revolution.
    let mut cells: Vec<u16> = Vec::new();
    let mut revolution_cells = 0;
    let mut shift_register = 0;
    let (mut time, mut center, mut period) = (0.0, 0.0, nominal_period);
    for interval in revolution.iter().chain(next) {
        time += duration(interval);
        if time > 2.0 * revolution_duration {
            break;
        }
        if *interval == [0, 0] {
            continue;
        }
        let count = ((time - center) / period).round().max(1.0);
        for index in 1..=count as usize {
            shift_register = shift_register << 1 | u16::from(index == count as usize);
            cells.push(shift_register);
        }
        center += count * period;
        let error = time - center;
        center += error * PHASE_GAIN;
        period = (period + error * PERIOD_GAIN).clamp(min_period, max_period);
        if time <= revolution_duration {
            revolution_cells = cells.len();
        }
    }

    // The positions of the last cell of each address mark, or of the first of its three bytes A1 in MFM.
    let ends_mark = |cell: usize| is_mark(density, cells[cell]);
    let mut marks: Vec<usize> = (CELLS - 1..cells.len().min(revolution_cells + CELLS - 1))
        .filter(|&cell| ends_mark(cell) && !(cell >= CELLS && ends_mark(cell - CELLS)))
        .collect();
    // The bytes after the last mark go on until the first mark comes again.
    let first = *marks.first()?;
    marks.push(cells.len().min(first + revolution_cells));

    let mut bytes: Vec<TrackByte> = marks
        .windows(2)
        .flat_map(|marks| (marks[0]..marks[1] + 1 - CELLS).step_by(CELLS))
        .map(|cell| TrackByte {
            value: (0..8).fold(0, |value, bit| value | (cells[cell] >> bit) as u8 & 1 << bit),
            is_mark: ends_mark(cell),
        })
        .collect();
    // The index hole comes before the first mark.
    let distance = ((first + 1 - CELLS) / CELLS).min(bytes.len());
    bytes.rotate_right(distance);
    Some(Track { density, bytes })
}

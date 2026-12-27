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
//! A phase-locked loop recovers the cells (see `cells.rs`) from the intervals, as NEC recommends for the µPD765
//! (Application Note 8, 1979, p. 16-22). It is meant to read what was recorded, and is not a model of the data
//! separator of the PC-8031 family. The period of the cells is relative to the duration of the revolution, so neither
//! the speed of the drive that read the disk nor the unit of the intervals matters.
//!
//! The revolution with the most sectors without errors is kept, as programs try again after an error. The others tell
//! which of its cells are weak (see `weak.rs`). A track on which no ID field can be read is unformatted.
//!
//! The revolutions are taken to start at the index hole. If bit 0 of the byte at 08 is clear, they can start anywhere
//! on the track. The sectors are then the same, but the index hole is not in its place.

use super::{weak, Disk, Track, TRACK_CELLS};
use crate::bytes;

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
        // A revolution has no transition if the track is blank, or if the image has fewer revolutions than its header
        // gives.
        flux.retain(|intervals| intervals.iter().any(|interval| *interval != [0, 0]));
        *track = read_track(&flux);
    }
    if disk.tracks.iter().all(Option::is_none) {
        return Err(Error::NoSectors);
    }
    disk.find_track_pitch();
    Ok(disk)
}

/// Returns the track from the revolution with the most sectors without errors, then with the most ID fields without
/// errors, or nothing if there are none.
fn read_track(revolutions: &[&[[u8; 2]]]) -> Option<Track> {
    let mut tracks = decode(revolutions);
    let counts = |track: &Track| {
        let mut sectors = track.sectors();
        sectors.retain(|sector| !sector.has_id_error);
        let ids = sectors.len();
        sectors.retain(|sector| matches!(sector.data, Some((_, false))));
        (sectors.len(), ids)
    };
    let counts: Vec<_> = tracks.iter().map(counts).collect();
    let best = (0..tracks.len()).rev().max_by_key(|&index| counts[index])?;
    if counts[best] == (0, 0) {
        return None;
    }
    let mut track = tracks.swap_remove(best);
    weak::mark_weak_cells(&mut track, &tracks);
    Some(track)
}

/// Decodes the intervals of consecutive revolutions, and returns the track that each of them gives.
///
/// The index pulse comes a few cells earlier or later in each revolution, so the cells between two pulses are not a
/// whole number of turns. The ends of a track are therefore joined at an address mark that two revolutions have in
/// common. Every byte then follows the last one as on the disk, also in the protected sectors that go on past the index
/// hole and over the first sectors of the track.
fn decode(revolutions: &[&[[u8; 2]]]) -> Vec<Track> {
    let duration = |&interval: &[u8; 2]| match u16::from_be_bytes(interval) {
        0 => 65536.0,
        interval => f64::from(interval),
    };
    let total_duration: f64 = revolutions.iter().copied().flatten().map(duration).sum();
    let nominal_period = total_duration / (revolutions.len() * TRACK_CELLS) as f64;
    let min_period = nominal_period * (1.0 - PERIOD_RANGE);
    let max_period = nominal_period * (1.0 + PERIOD_RANGE);

    let mut cells = Vec::new();
    // The position of the index hole at the start of each revolution and at the end of the last one.
    let mut index_holes = vec![0];
    let (mut time, mut center, mut period) = (0.0, 0.0, nominal_period);
    for revolution in revolutions {
        for interval in *revolution {
            time += duration(interval);
            if *interval == [0, 0] {
                continue;
            }
            let count = ((time - center) / period).round().max(1.0);
            cells.resize(cells.len() + count as usize, false);
            *cells.last_mut().unwrap() = true;
            center += count * period;
            let error = time - center;
            center += error * PHASE_GAIN;
            period = (period + error * PERIOD_GAIN).clamp(min_period, max_period);
        }
        index_holes.push(cells.len());
    }

    let mut tracks: Vec<Track> =
        index_holes.windows(2).map(|ends| Track::from_cells(&cells[ends[0]..ends[1]])).collect();
    let marks: Vec<_> =
        tracks.windows(2).map(|pair| weak::common_marks(&pair[0], &pair[1])).collect();
    let Some(last) = marks.len().checked_sub(1) else { return tracks };
    for (index, track) in tracks.iter_mut().enumerate() {
        // Joined at their first mark, two revolutions give the cells of the first one, except for those before the
        // mark. The last revolution is the second one of its pair, and is joined at their last mark instead.
        let pair = index.min(last);
        let mark = if index == pair { marks[pair].first() } else { marks[pair].last() };
        if let Some(&(mark, next_mark)) = mark {
            let (start, hole) = (index_holes[pair], index_holes[pair + 1]);
            let cells = [&cells[hole..hole + next_mark], &cells[start + mark..hole]].concat();
            *track = Track::from_cells(&cells);
        }
    }
    tracks
}

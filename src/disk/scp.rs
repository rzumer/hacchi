//! Flux images in the SCP format of the SuperCard Pro, which other programs that copy disks also write, following its
//! specification by Jim Drew (SuperCard Pro Image File Specification 2.5, February 2024). They hold the time between
//! the flux transitions of each track, over one or more revolutions. A file starts with a header:
//!
//! | Offset | Size    | Contents                                                                                 |
//! |--------|---------|------------------------------------------------------------------------------------------|
//! | 00     | 3       | `SCP`                                                                                    |
//! | 03     | 1       | The version of the format                                                                |
//! | 04     | 1       | The type of the disk                                                                     |
//! | 05     | 1       | The number of revolutions of each track                                                  |
//! | 06     | 1       | The first track, numbered as by [`track_index`](super::track_index)                      |
//! | 07     | 1       | The last track                                                                           |
//! | 08     | 1       | Flags, of which bit 0 is set if the revolutions start at the index pulse, bit 1 for a    |
//! |        |         | drive with 96 tracks per inch, and bit 3 if the times are not exactly those of the disk  |
//! | 0B     | 1       | The unit of the intervals, which is 25 ns multiplied by one more than this               |
//! | 0C     | 4       | The sum of the bytes from the list of tracks on                                          |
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
//! The format has no weak pulses. The images written here list them in an extension block between the list of tracks
//! and the first track. It comes from g64conv (<https://github.com/markusC64/g64conv>), and the source of Greaseweazle
//! describes it (`image/scp.py`). Programs leave out what they do not know in it. The block begins with `EXTS` and its
//! size, and has chunks, each with its name, its size and its data. The chunk `HACC` begins with 1 if the disk is
//! protected from writes, or 0. Then the index of each track with weak pulses is followed by their number and their
//! times. An image that has this chunk is read exactly, and any other one is decoded.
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
//! on the track. The sectors are then the same, but the index hole is not in its place. Bit 1 is about the drive that
//! read the disk, and is also set for disks with 48 tracks per inch. The track pitch is therefore found from the
//! tracks, except in the images of hacchi.

use super::cells::Cells;
use super::track::{CELL, REVOLUTION};
use super::{weak, Density, Disk, Pulse, Track, TRACK_CELLS};
use crate::bytes;

/// The number of tracks that an image can have.
const TRACKS: usize = 168;
/// The offset of the extension block, after the list of tracks, where the first track is in other images.
const EXTENSION: usize = 0x2B0;
/// The name of the chunk that marks the images of hacchi.
const CHUNK: &[u8] = b"HACC";
/// The version of the format, 2.5.
const VERSION: u8 = 0x25;
/// The type of a disk of 5¼ inch at double density, of an unlisted manufacturer.
const DISK_TYPE: u8 = 0x80;

/// How much earlier and later than after a whole number of cells a transition can come after the last one, in units of
/// 25 ns. This is what the data separator of a disk unit accepts with its usual value, wherever the periods of its
/// clock begin.
const MFM_LIMITS: [u32; 2] = [35, 40];
const FM_LIMITS: [u32; 2] = [65, 80];

/// The flags in the header: the revolutions start at the index pulse, and the image is not an exact recording, and does
/// not come from a SuperCard Pro.
const FLAGS: u8 = 1 << 0 | 1 << 3 | 1 << 7;
/// The flag of a disk with 96 tracks per inch.
const FLAG_96_TPI: u8 = 1 << 1;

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
    let [revolutions, last] = [5, 7].map(|offset| header[offset]);
    // The durations are always in units of 25 ns.
    let unit = u64::from(header[0x0B]) + 1;

    let mut disk = Disk::unformatted(usize::from(last) + 1);
    let chunk = read_chunk(image);
    disk.is_write_protected = chunk.as_ref().is_some_and(|chunk| chunk.0);
    let mut is_blank = true;
    for (index, track) in disk.tracks.iter_mut().enumerate().skip(header[6].into()) {
        let offset = u32_at(image, 0x10 + index * 4)?;
        if offset == 0 {
            continue;
        }
        is_blank = false;
        let data = image.get(offset..).ok_or(Error::Truncated)?;
        if !data.starts_with(b"TRK") {
            return Err(Error::Header);
        }
        let mut flux = Vec::with_capacity(revolutions.into());
        for entry in (4..).step_by(12).take(revolutions.into()) {
            let [duration, count, offset] = [0, 4, 8].map(|field| u32_at(data, entry + field));
            let intervals = data.get(offset?..).and_then(|flux| flux.get(..count.ok()? * 2));
            let intervals = intervals.ok_or(Error::Truncated)?.as_chunks().0;
            flux.push(Revolution { duration: duration? as u64 / unit, intervals });
        }
        *track = match &chunk {
            Some((_, weak_pulses)) => Some(exact_track(flux.first(), weak_pulses.get(index))),
            None => read_track(flux),
        };
    }
    if !is_blank && disk.tracks.iter().all(Option::is_none) {
        return Err(Error::NoSectors);
    }
    if chunk.is_some() {
        disk.is_96_tpi = header[8] & FLAG_96_TPI != 0;
    } else {
        disk.find_track_pitch();
    }
    Ok(disk)
}

/// Returns the contents of the chunk of hacchi, if the image has it: whether the disk is protected from writes, and the
/// times of the weak pulses of each track.
fn read_chunk(image: &[u8]) -> Option<(bool, Vec<Vec<u32>>)> {
    let mut chunks = image.get(EXTENSION..)?.strip_prefix(b"EXTS")?;
    chunks = chunks.get(4..)?.get(..u32_at(chunks, 0).ok()?)?;
    loop {
        let (name, rest) = chunks.split_at_checked(4)?;
        let data = rest.get(4..)?.get(..u32_at(rest, 0).ok()?)?;
        if name == CHUNK {
            let mut numbers = data.as_chunks().0.iter().map(|bytes| u32::from_le_bytes(*bytes));
            let is_write_protected = numbers.next()? != 0;
            let mut weak_pulses = vec![Vec::new(); TRACKS];
            while let Some(index) = numbers.next() {
                let count = numbers.next()? as usize;
                *weak_pulses.get_mut(index as usize)? = numbers.by_ref().take(count).collect();
            }
            return Some((is_write_protected, weak_pulses));
        }
        chunks = &rest[4 + data.len()..];
    }
}

/// The flux of a revolution: its duration, and the interval before each transition, in the unit that the header gives.
struct Revolution<'a> {
    duration: u64,
    intervals: &'a [[u8; 2]],
}

impl Revolution<'_> {
    /// Returns the time of each transition after that of the last one before the revolution.
    fn times(&self, mut last: u64) -> impl Iterator<Item = u64> + '_ {
        self.intervals.iter().filter_map(move |interval| {
            let interval = u16::from_be_bytes(*interval);
            last += if interval == 0 { 0x10000 } else { interval.into() };
            (interval != 0).then_some(last)
        })
    }
}

/// Returns the track of an image that hacchi wrote. The first revolution has all the pulses that are not weak.
fn exact_track(revolution: Option<&Revolution>, weak_pulses: Option<&Vec<u32>>) -> Track {
    let weak = weak_pulses.into_iter().flatten().map(|&time| Pulse { time, is_weak: true });
    let times = revolution.into_iter().flat_map(|revolution| revolution.times(0));
    let others = times.map(|time| Pulse { time: time as u32, is_weak: false });
    Track::from_pulses(weak.chain(others))
}

/// Returns the track from the revolution with the most sectors without errors, then with the most ID fields without
/// errors, or nothing if there are none.
fn read_track(mut revolutions: Vec<Revolution>) -> Option<Track> {
    // A revolution has no transition if the track is blank, or if the image has fewer of them than its header gives. A
    // duration that is much too short would give any number of cells.
    revolutions.retain(|revolution| {
        revolution.times(0).last().is_some_and(|last| last < 2 * revolution.duration)
    });
    let mut decoded = decode(&revolutions);
    let counts = |(cells, _): &(Cells, Vec<u32>)| {
        let mut sectors = cells.sectors();
        sectors.retain(|(sector, _)| !sector.has_id_error);
        let ids = sectors.len();
        sectors.retain(|(sector, _)| matches!(sector.data, Some((_, false))));
        (sectors.len(), ids)
    };
    let counts: Vec<_> = decoded.iter().map(counts).collect();
    let best = (0..decoded.len()).rev().max_by_key(|&index| counts[index])?;
    if counts[best] == (0, 0) {
        return None;
    }
    let (cells, mut times) = decoded.swap_remove(best);
    let others: Vec<_> = decoded.into_iter().map(|(cells, _)| cells).collect();
    let weak_cells = weak::weak_cells(&cells, &others);
    even_out(&cells, &mut times);
    let pulses = cells.iter().zip(weak_cells).zip(times);
    let pulses = pulses.filter(|((has_transition, is_weak), _)| *has_transition || *is_weak);
    Some(Track::from_pulses(pulses.map(|((_, is_weak), time)| Pulse { time, is_weak })))
}

/// Evens out the times of the transitions of each field without errors that the data separator of a disk unit does not
/// read with its usual value, as one of them comes too early or too late after the last one.
///
/// Transitions that are close to each other move apart (peak shift), by an amount that depends on the disk and on the
/// drive that reads it, for which NEC asks for a compensation with this separator (Application Note 8, 1979, p. 22). Of
/// 79472 sectors on recorded disks of the PC-8801, 146 were not read with the usual value, most of them on one side of
/// one disk, and 56 with none of the firmware. The transitions of all other fields keep their times, on which copy
/// protections depend. So do those of a field whose CRC is wrong on purpose, which can then be misread.
fn even_out(cells: &Cells, times: &mut [u32]) {
    // The transitions of two turns, as a field can go past the index hole.
    let transitions = || (0..).zip(cells.iter()).filter(|cell| cell.1).map(|cell| cell.0);
    let turn = |start: usize, time: u32| {
        let times = &*times;
        transitions().map(move |cell| (start + cell, time + times[cell]))
    };
    let transitions: Vec<(usize, u32)> = turn(0, 0).chain(turn(times.len(), REVOLUTION)).collect();
    for field in weak::fields(cells) {
        // The field begins after some bytes of zeros.
        let start = if field.start < 64 { field.start + times.len() } else { field.start } - 64;
        let [first, end] = [start, start + 64 + field.length]
            .map(|position| transitions.partition_point(|(cell, _)| *cell < position));
        let [max_early, max_late] =
            if field.density == Density::Mfm { MFM_LIMITS } else { FM_LIMITS };
        let is_uneven = |pair: &[(usize, u32)]| {
            let interval = pair[1].1 - pair[0].1;
            let expected = (pair[1].0 - pair[0].0) as u32 * CELL;
            interval + max_early < expected || interval > expected + max_late
        };
        if field.has_error || !transitions[first..end].windows(2).any(is_uneven) {
            continue;
        }
        for index in first..end {
            // The place that the transitions around this one give on average.
            let others =
                &transitions[index.saturating_sub(16)..(index + 17).min(transitions.len())];
            let count = others.len() as f64;
            let cell = others.iter().map(|(cell, _)| cell).sum::<usize>() as f64 / count;
            let time = others.iter().map(|(_, time)| f64::from(*time)).sum::<f64>() / count;
            let [first, last] = [others[0], others[others.len() - 1]];
            let period = f64::from(last.1 - first.1) / (last.0 - first.0).max(1) as f64;
            let position = transitions[index].0;
            let time = time + (position as f64 - cell) * period;
            times[position % times.len()] = time.round() as u32 % REVOLUTION;
        }
    }
}

/// Decodes consecutive revolutions, and returns the cells of the track that each of them gives, with the time of each
/// cell in a revolution at the nominal speed.
///
/// The index pulse comes a few cells earlier or later in each revolution, so the cells between two pulses are not a
/// whole number of turns. The ends of a track are therefore joined at an address mark that two revolutions have in
/// common. Every byte then follows the last one as on the disk, also in the protected sectors that go on past the index
/// hole and over the first sectors of the track.
fn decode(revolutions: &[Revolution]) -> Vec<(Cells, Vec<u32>)> {
    let total_duration: u64 = revolutions.iter().map(|revolution| revolution.duration).sum();
    let nominal_period = total_duration as f64 / (revolutions.len() * TRACK_CELLS) as f64;
    let min_period = nominal_period * (1.0 - PERIOD_RANGE);
    let max_period = nominal_period * (1.0 + PERIOD_RANGE);

    // The cells of all revolutions, and their times.
    let (mut cells, mut times) = (Vec::new(), Vec::new());
    // The number of cells before each revolution and after the last one, and the time of its index pulse.
    let mut index_holes = vec![(0, 0.0)];
    let (mut last, mut end) = (0, 0);
    // The loop starts with the first transition in the middle of its cell.
    let first = revolutions.iter().find_map(|revolution| revolution.times(0).next()).unwrap_or(0);
    let mut center =
        first as f64 - (first as f64 / nominal_period).round().max(1.0) * nominal_period;
    let mut period = nominal_period;
    for revolution in revolutions {
        for transition in revolution.times(last) {
            // The index pulse comes before the first transition of the revolution.
            if let Some((_, hole)) =
                index_holes.last_mut().filter(|(count, _)| *count == cells.len())
            {
                *hole = f64::min(*hole, transition as f64);
            }
            let time = transition as f64;
            let count = ((time - center) / period).round().max(1.0);
            let interval = time - last as f64;
            times.extend(
                (1..=count as u32).map(|cell| last as f64 + interval * f64::from(cell) / count),
            );
            cells.resize(cells.len() + count as usize, false);
            *cells.last_mut().unwrap() = true;
            center += count * period;
            let error = time - center;
            center += error * PHASE_GAIN;
            period = (period + error * PERIOD_GAIN).clamp(min_period, max_period);
            last = transition;
        }
        end = last.max(end + revolution.duration);
        index_holes.push((cells.len(), end as f64));
    }

    let revolutions: Vec<Cells> =
        index_holes.windows(2).map(|ends| Cells::new(&cells[ends[0].0..ends[1].0])).collect();
    let marks: Vec<_> =
        revolutions.windows(2).map(|pair| weak::common_marks(&pair[0], &pair[1])).collect();
    let track = |index: usize| {
        // Joined at their first mark, two revolutions give the cells of the first one, except for those before the
        // mark. The last revolution is the second one of its pair, and is joined at their last mark instead.
        let pair = index.min(revolutions.len().saturating_sub(2));
        let marks = marks.get(pair).map_or(&[][..], Vec::as_slice);
        let mark = if index == pair { marks.first() } else { marks.last() };
        // The cells after the index pulse, and those of the revolution before it.
        let (hole, parts, duration) = match mark {
            Some(&(mark, next_mark)) => {
                let (start, hole) = (index_holes[pair].0 + mark, index_holes[pair + 1].0);
                let next = hole + next_mark;
                // The first cell of a mark has no transition, but the second one does.
                (
                    index_holes[pair + 1].1,
                    [hole..next, start..hole],
                    times[next + 1] - times[start + 1],
                )
            }
            None => {
                let [(start, hole), (end, end_time)] = [index_holes[index], index_holes[index + 1]];
                (hole, [start..end, 0..0], end_time - hole)
            }
        };
        let scale = f64::from(REVOLUTION) / duration;
        let nominal = |time: f64| ((time * scale).round() as u32).min(REVOLUTION - 1);
        let [first, second] = parts.clone().map(|part| &times[part]);
        let first = first.iter().map(|time| nominal(time - hole));
        let second = second.iter().map(|time| nominal(time - hole + duration));
        let times = first.chain(second).collect();
        (Cells::new(&parts.map(|part| &cells[part]).concat()), times)
    };
    (0..revolutions.len()).map(track).collect()
}

/// Writes a disk as an image, from which the same disk is read. A pulse that comes a multiple of 65536 units after the
/// last one is 25 ns early, as the format cannot give this interval.
///
/// If the disk has weak pulses, the image has a second revolution, in which some of them come, for the programs that do
/// not read their list.
pub fn write(disk: &Disk) -> Vec<u8> {
    let tracks = (0..TRACKS as u32).zip(&disk.tracks);
    let tracks = tracks.filter_map(|(index, track)| Some((index, track.as_ref()?.pulses())));
    let tracks: Vec<(u32, Vec<Pulse>)> =
        tracks.map(|(index, pulses)| (index, pulses.collect())).collect();
    let mut chunk = vec![u32::from(disk.is_write_protected)];
    for (index, pulses) in &tracks {
        let weak = pulses.iter().filter(|pulse| pulse.is_weak).map(|pulse| pulse.time);
        let weak: Vec<u32> = weak.collect();
        if !weak.is_empty() {
            chunk.extend([*index, weak.len() as u32]);
            chunk.extend(weak);
        }
    }
    let revolutions = if chunk.len() > 1 { 2 } else { 1 };
    // The disk that is read has at least the 40 cylinders of a 2D disk.
    let last = tracks.last().map_or(0, |(index, _)| *index).max(79);

    let flags = if disk.is_96_tpi { FLAGS | FLAG_96_TPI } else { FLAGS };
    let mut image =
        [&b"SCP"[..], &[VERSION, DISK_TYPE, revolutions, 0, last as u8, flags]].concat();
    image.resize(EXTENSION, 0);
    let size = chunk.len() as u32 * 4;
    image.extend([&b"EXTS"[..], &(size + 8).to_le_bytes(), CHUNK, &size.to_le_bytes()].concat());
    image.extend(chunk.into_iter().flat_map(u32::to_le_bytes));

    for (index, pulses) in &tracks {
        let start = image.len();
        image[0x10 + *index as usize * 4..][..4].copy_from_slice(&(start as u32).to_le_bytes());
        image.extend([b'T', b'R', b'K', *index as u8]);
        image.resize(start + 4 + usize::from(revolutions) * 12, 0);
        let mut last = 0;
        for revolution in 0..u32::from(revolutions) {
            let flux = image.len();
            for pulse in pulses {
                if pulse.is_weak && (revolution == 0 || !weak::noise(0, pulse.time as usize)) {
                    continue;
                }
                let mut interval = revolution * REVOLUTION + pulse.time - last;
                if interval % 0x10000 == 0 {
                    interval -= 1;
                }
                last += interval;
                image.resize(image.len() + interval as usize / 0x10000 * 2, 0);
                image.extend((interval as u16).to_be_bytes());
            }
            let count = (image.len() - flux) as u32 / 2;
            let entry = [REVOLUTION, count, (flux - start) as u32].map(u32::to_le_bytes);
            image[start + 4 + revolution as usize * 12..][..12]
                .copy_from_slice(entry.as_flattened());
        }
    }
    let checksum = image[0x10..].iter().fold(0u32, |sum, byte| sum.wrapping_add((*byte).into()));
    image[0x0C..0x10].copy_from_slice(&checksum.to_le_bytes());
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk_unit::Separator;

    /// The limits are those of the data separator with its usual value: every interval within them is read right,
    /// wherever its clock begins, and one beyond them is not.
    #[test]
    fn limits() {
        /// The time of half a clock period of the disk controller, in units of 25 ns.
        const HALF_PERIOD: u32 = 5;

        for (density, cell, [max_early, max_late]) in
            [(Density::Mfm, CELL, MFM_LIMITS), (Density::Fm, 2 * CELL, FM_LIMITS)]
        {
            let is_read = |interval: u32| {
                (0..4 * HALF_PERIOD).all(|start| {
                    let mut separator = Separator::default();
                    separator.set_window(8);
                    let pulses = [start, start + interval].map(|time| time / HALF_PERIOD);
                    let halves = (0..pulses[1] + 32).map(|half| pulses.contains(&half));
                    let halves: Vec<bool> = halves.collect();
                    let cells = halves.as_chunks().0.iter();
                    let cells = cells.filter_map(|halves| separator.follow(density, *halves));
                    let cells: Vec<bool> = cells.collect();
                    let first = cells.iter().position(|has_pulse| *has_pulse).unwrap();
                    cells[first + 1..].iter().position(|has_pulse| *has_pulse) == Some(1)
                })
            };
            for (interval, expected) in [
                (2 * cell - max_early - 1, false),
                (2 * cell - max_early, true),
                (2 * cell + max_late, true),
                (2 * cell + max_late + 1, false),
            ] {
                assert_eq!(expected, is_read(interval), "{density:?} {interval}");
            }
        }
    }
}

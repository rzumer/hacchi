//! Weak cells, which are read differently at each revolution, and how the revolutions of a dump tell where they are.
//!
//! Revolutions also differ where a write started or ended, as the data separator can find a few more or fewer cells
//! there. This happens in the gaps of most tracks, which programs do not read, and in protected sectors that have other
//! ones inside, whose bytes are then no longer aligned in the same way. The cells of two revolutions are therefore
//! compared from one address mark to the next, and lined up again after each difference.
//!
//! A field without errors in the revolution that is kept has no weak cells here: its differences are taken for wear,
//! which a program would get past by reading it again. In a gap, only a long run of cells is weak. The disks of two
//! programs of the PC-8801 have one of 82 to 96 bytes after the first sector of some tracks, which the programs read
//! several times with Read Track, and expect to change.
//!
//! The dumps of 13 disks of the PC-8801 were compared in this way. Those without such protections have no weak cell.
//! One of the others has about 630 in each protected sector. On four disks, 40 to 48% of these cells have a transition,
//! taken here as a half. Two transitions in a row are rarer than this gives, which is left out, as it also depends on
//! the drive that made the dump.

use super::cells::Cells;
use super::Density;

/// The number of cells that have to be the same in two revolutions, between two differences, to line them up.
const MIN_RUN: usize = 64;
/// The largest number of cells by which a revolution is moved to line it up with another one.
const MAX_SHIFT: usize = 64;
/// The largest number of cells by which an address mark can be closer or farther from the last one than in another
/// revolution. In MFM, it is less than half the length of an ID field with its sync bytes, so that marks are not
/// mistaken for one another.
const MAX_MARK_SHIFT: usize = 160;

/// The smallest number of weak cells in a row in a gap. The revolutions of 53 recordings of disks of the PC-8801 differ
/// over at most 112 cells where a write started or ended, and over 1312 to 1538 where a disk is protected.
const MIN_GAP_RUN: usize = 256;

/// Returns whether a weak cell has a transition in the given revolution, from the function that mixes the bits of the
/// SplitMix64 generator (Steele, Lea and Flood, "Fast Splittable Pseudorandom Number Generators", 2014, fig. 16).
pub fn noise(revolution: u64, position: usize) -> bool {
    let seed = (revolution << 32 | position as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let seed = (seed ^ seed >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let seed = (seed ^ seed >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    (seed ^ seed >> 31) & 1 != 0
}

/// Returns whether each cell of a track is weak, which it is where its other revolutions give something else.
pub fn weak_cells(track: &Cells, others: &[Cells]) -> Vec<bool> {
    let length = track.length();
    // Two revolutions in a row, as the last field can go past the index hole.
    let cells = |track: &Cells| track.iter().chain(track.iter()).collect::<Vec<_>>();
    let track_cells = cells(track);
    let mut differs = vec![false; 2 * length];
    for other in others {
        let other_cells = cells(other);
        let mut marks = common_marks(track, other);
        let Some(&(first, other_first)) = marks.first() else { continue };
        marks.push((first + length, other_first + other.length()));
        for ends in marks.windows(2) {
            let [(start, other_start), (end, other_end)] = [ends[0], ends[1]];
            let other_cells = &other_cells[other_start..other_end];
            compare(&track_cells[start..end], other_cells, &mut differs[start..end]);
        }
    }

    // Whether the field that a cell is in has errors, or nothing in a gap.
    let mut has_error = vec![None; length];
    let mut fields = fields(track);
    // A field without errors can be inside one that has some.
    fields.sort_by_key(|field| !field.has_error);
    for field in &fields {
        let cells = field.start..field.start + field.length;
        cells.for_each(|cell| has_error[cell % length] = Some(field.has_error));
    }
    let is_weak =
        |cell: usize| (differs[cell] || differs[cell + length]) && has_error[cell] != Some(false);
    let mut is_weak: Vec<bool> = (0..length).map(is_weak).collect();
    let mut start = 0;
    for run in is_weak.chunk_by_mut(|cell, next| cell == next) {
        let is_gap = has_error[start..start + run.len()].iter().all(Option::is_none);
        start += run.len();
        if is_gap && run.len() < MIN_GAP_RUN {
            run.fill(false);
        }
    }
    is_weak
}

/// A field of a track, from its address mark to its CRC.
pub struct Field {
    /// The position of its first cell, and its number of cells.
    pub start: usize,
    pub length: usize,
    pub density: Density,
    /// Whether it is read with errors.
    pub has_error: bool,
}

/// Returns the fields of a track.
pub fn fields(track: &Cells) -> Vec<Field> {
    let mut fields = Vec::new();
    for (sector, [id_position, position]) in track.sectors() {
        let density = sector.density;
        let mark_length = if density == Density::Mfm { 4 } else { 1 };
        let mut add = |start, length: usize, has_error| {
            let length = (mark_length + length + 2) * density.byte_cells();
            fields.push(Field { start, length, density, has_error });
        };
        add(id_position, 4, sector.has_id_error);
        if let Some((data, has_error)) = sector.data {
            add(position, data.len(), has_error);
        }
    }
    fields
}

/// Returns the positions of the address marks that two revolutions have in common.
pub fn common_marks(track: &Cells, other: &Cells) -> Vec<(usize, usize)> {
    let other_marks: Vec<_> = other.address_marks().collect();
    let mut marks: Vec<(usize, usize)> = Vec::new();
    for (position, density, mark) in track.address_marks() {
        let (last, other_last) = marks.last().copied().unwrap_or_default();
        let expected = other_last + position - last;
        let same = other_marks.iter().filter(|other| (other.1, other.2) == (density, mark));
        let after = same.filter(|(other, ..)| *other > other_last || marks.is_empty());
        let nearest = after.map(|(other, ..)| *other).min_by_key(|other| other.abs_diff(expected));
        marks.extend(
            nearest
                .filter(|other| other.abs_diff(expected) <= MAX_MARK_SHIFT)
                .map(|other| (position, other)),
        );
    }
    marks
}

/// Marks as weak the cells that differ between two revolutions of a part of a track, whose ends match. Cells that only
/// the other one has are left out.
fn compare(cells: &[bool], other: &[bool], is_weak: &mut [bool]) {
    let same = |(cell, other): &(&bool, &bool)| cell == other;
    let start = cells.iter().zip(other).take_while(same).count();
    let (cells, other) = (&cells[start..], &other[start..]);
    let end = cells.iter().rev().zip(other.iter().rev()).take_while(same).count();
    let (cells, other) = (&cells[..cells.len() - end], &other[..other.len() - end]);
    let is_weak = &mut is_weak[start..][..cells.len()];

    let (length, position, other_position) = longest_run(cells, other);
    if length < MIN_RUN {
        is_weak.fill(true);
        return;
    }
    compare(&cells[..position], &other[..other_position], &mut is_weak[..position]);
    let (end, other_end) = (position + length, other_position + length);
    compare(&cells[end..], &other[other_end..], &mut is_weak[end..]);
}

/// Returns the length of the longest run of cells that two revolutions have in common, and its position in each.
fn longest_run(cells: &[bool], other: &[bool]) -> (usize, usize, usize) {
    let mut longest = (0, 0, 0);
    for (start, other_start) in
        (0..=MAX_SHIFT).map(|shift| (shift, 0)).chain((1..=MAX_SHIFT).map(|shift| (0, shift)))
    {
        let mut length = 0;
        let pairs = cells.iter().skip(start).zip(other.iter().skip(other_start));
        for (index, (cell, other)) in pairs.enumerate() {
            length = if cell == other { length + 1 } else { 0 };
            if length > longest.0 {
                let position = index + 1 - length;
                longest = (length, start + position, other_start + position);
            }
        }
    }
    longest
}

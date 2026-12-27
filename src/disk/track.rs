//! The pulses that a drive gives for the flux transitions of a track.

use super::cells::{self, Cells};
use super::{layout, weak, Density, Sector, TrackByte, TRACK_CELLS};
use std::sync::Arc;

/// The duration of a revolution at 300 revolutions per minute, in units of 25 ns.
pub const REVOLUTION: u32 = 8_000_000;
/// The duration of a cell at this speed.
pub const CELL: u32 = REVOLUTION / TRACK_CELLS as u32;
/// The part of a revolution that has room for one pulse, 1 µs. This is about as long as a drive makes its pulses (TEAC,
/// FD-50 series, 1980, p. 21; FD-55 series, 1983, p. 124), and less than a third of the shortest interval between two
/// transitions of a field (ECMA-70, 2nd edition, 1986, p. 15).
const SLOT: u32 = 40;
/// The bit of a slot that is set if its pulse is weak.
const WEAK: u8 = 0x80;

/// A pulse, which a drive gives for a flux transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pulse {
    /// The time since the index hole, in units of 25 ns at 300 revolutions per minute.
    pub time: u32,
    /// Whether the pulse only comes in some of the revolutions, at random.
    pub is_weak: bool,
}

/// A track over one revolution, from the index hole.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "state", serde(from = "Vec<u32>", into = "Vec<u32>"))]
pub struct Track {
    /// The pulse in each µs, as its time since the beginning of the slot plus 1, or 0 if there is none. The copies of a
    /// track share them until one of these is written, so that a disk can be copied at once while it turns.
    slots: Arc<[u8]>,
}

/// The state of a track is the list of the intervals between its pulses, in half units. A weak pulse comes half a unit
/// later, as its time is an odd number.
impl From<Track> for Vec<u32> {
    fn from(track: Track) -> Self {
        let mut last = 0;
        let time = |pulse: Pulse| pulse.time << 1 | u32::from(pulse.is_weak);
        track
            .pulses()
            .map(|pulse| time(pulse) - std::mem::replace(&mut last, time(pulse)))
            .collect()
    }
}

impl From<Vec<u32>> for Track {
    fn from(intervals: Vec<u32>) -> Self {
        let mut time = 0u32;
        Self::from_pulses(intervals.into_iter().map(|interval| {
            time = time.wrapping_add(interval);
            Pulse { time: time >> 1, is_weak: time & 1 != 0 }
        }))
    }
}

impl Track {
    /// Lays out a track with the given sectors, in their order. They overlap where the data of one has the ID field of
    /// another, as on copy-protected disks (see `layout.rs`).
    ///
    /// Gap 3 is at most an equal share of the room on the track, down to a byte. If the sectors do not fit then, the
    /// track is made longer, up to what the PC-8031-2W can read. If this is not enough, it has its usual length, and
    /// the sectors that do not fit are left out.
    ///
    /// The index address mark and the gaps around it have the given density.
    pub fn new(density: Density, sectors: &[Sector]) -> Self {
        Self::from_cells(&layout::cells(density, sectors))
    }

    /// Returns a track with the given pulses. If several fall in the same µs, it only has the first one.
    pub fn from_pulses(pulses: impl IntoIterator<Item = Pulse>) -> Self {
        let mut slots = vec![0; (REVOLUTION / SLOT) as usize];
        pulses.into_iter().for_each(|pulse| add(&mut slots, pulse));
        Self { slots: slots.into() }
    }

    /// Returns a track with the given cells, each of which is whether it has a transition. They are evenly spaced over
    /// a revolution, with their pulses in the middle.
    pub fn from_cells(cells: &[bool]) -> Self {
        Self::from_weak_cells(cells, &vec![false; cells.len()])
    }

    /// Does the same as [`Self::from_cells`] with some weak cells, which have a transition or not at random.
    pub fn from_weak_cells(cells: &[bool], weak_cells: &[bool]) -> Self {
        let time = |cell: usize| (2 * cell + 1) * REVOLUTION as usize / (2 * cells.len());
        let cells = cells.iter().zip(weak_cells).enumerate();
        let cells = cells.filter(|(_, (has_transition, is_weak))| **has_transition || **is_weak);
        Self::from_pulses(
            cells.map(|(cell, (_, &is_weak))| Pulse { time: time(cell) as u32, is_weak }),
        )
    }

    /// Returns the pulses of a revolution.
    pub fn pulses(&self) -> impl Iterator<Item = Pulse> + '_ {
        (0..)
            .step_by(SLOT as usize)
            .zip(&*self.slots)
            .filter_map(|(start, slot)| pulse(start, *slot))
    }

    /// Returns the time of the first pulse that comes between two times of the revolution with the given number, if
    /// any. Each weak pulse comes or not at random in a revolution.
    pub fn pulse_between(&self, start: u32, end: u32, revolution: u64) -> Option<u32> {
        let comes = |time: u32| weak::noise(revolution, time as usize);
        let mut pulses = self.pulses_between(start, end).map(|(_, pulse)| pulse);
        pulses.find(|pulse| !pulse.is_weak || comes(pulse.time)).map(|pulse| pulse.time)
    }

    /// Returns the pulses between two times, as the track turns, each with the index of its slot.
    fn pulses_between(&self, start: u32, end: u32) -> impl Iterator<Item = (usize, Pulse)> + '_ {
        (start / SLOT..end.div_ceil(SLOT)).filter_map(move |slot| {
            let index = slot as usize % self.slots.len();
            let pulse = pulse(slot * SLOT, self.slots[index])?;
            (start..end).contains(&pulse.time).then_some((index, pulse))
        })
    }

    /// Returns whether each cell of the track has a transition, as a data separator finds them that starts a new cell
    /// after each pulse. A pulse right between two cells is in the first one, as with the separator of a disk unit.
    /// Weak pulses are left out.
    pub fn cells(&self) -> Vec<bool> {
        let pulses: Vec<u32> =
            self.pulses().filter(|pulse| !pulse.is_weak).map(|pulse| pulse.time).collect();
        let (Some(first), Some(last)) = (pulses.first(), pulses.last()) else {
            return vec![false; TRACK_CELLS];
        };
        let count = |interval: u32| ((interval + CELL / 2 - 1) / CELL) as usize;
        // The cells between the last pulse and the first one are on both sides of the index hole.
        let interval = count(first + REVOLUTION - last).max(1);
        let start = ((first / CELL) as usize).min(interval - 1);
        let mut cells = vec![false; start];
        cells.push(true);
        for pair in pulses.windows(2) {
            // The second one of two pulses in the same cell is lost.
            cells.resize(cells.len() + count(pair[1] - pair[0]), false);
            *cells.last_mut().unwrap() = true;
        }
        cells.resize(cells.len() - 1 + interval - start, false);
        cells
    }

    /// Returns the sectors that a controller can find on the track, in their order from the index. The data field of
    /// a sector is the one that follows its ID field before the next ID field, even if the µPD765A does not find it
    /// (see `fdc/execution.rs`). It is read with the size that the ID field gives, from the track as it turns.
    pub fn sectors(&self) -> Vec<Sector> {
        let sectors = Cells::new(&self.cells()).sectors();
        sectors.into_iter().map(|(sector, _)| sector).collect()
    }

    /// Records a byte from the given time on, at the nominal speed of the drive.
    pub fn write(&mut self, density: Density, start: u32, byte: TrackByte) {
        let last_bit = self
            .pulses_between(start + REVOLUTION - CELL, start + REVOLUTION)
            .any(|(_, pulse)| !pulse.is_weak);
        let end = start + density.byte_cells() as u32 * CELL;
        let erased: Vec<_> = self.pulses_between(start, end).map(|(index, _)| index).collect();
        let slots = Arc::make_mut(&mut self.slots);
        erased.into_iter().for_each(|index| slots[index] = 0);
        let cells = cells::encode(density, byte, last_bit);
        for (cell, start) in (0..density.byte_cells()).rev().zip((start..).step_by(CELL as usize)) {
            if cells >> cell & 1 != 0 {
                add(slots, Pulse { time: (start + CELL / 2) % REVOLUTION, is_weak: false });
            }
        }
    }
}

/// Adds a pulse to the slots of a track, unless its slot has one. One at the index hole comes 25 ns later, as SCP
/// images cannot give it.
fn add(slots: &mut [u8], pulse: Pulse) {
    let time = pulse.time.max(1);
    if let Some(slot @ 0) = slots.get_mut((time / SLOT) as usize) {
        *slot = ((time % SLOT) as u8 + 1) | if pulse.is_weak { WEAK } else { 0 };
    }
}

/// Returns the pulse of a slot that begins at the given time, if any.
fn pulse(start: u32, slot: u8) -> Option<Pulse> {
    let offset = (slot & !WEAK).checked_sub(1)?;
    Some(Pulse { time: start + u32::from(offset), is_weak: slot & WEAK != 0 })
}

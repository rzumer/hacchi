//! A drive of 5¼ inch with one or two heads, of the kind that the PC-8031 family has.
//!
//! The drives of the PC-8031 family are not documented beyond their tracks and their sides: 40 cylinders for the 2D
//! disks of the PC-8031-2W (PC-Techknow 8801 Vol. 1, p. 154), 35 tracks on one side for the other models (NEC
//! catalogues of the PC-8031-1V, December 1981, and of the PC-8031-1W, June 1982), at 300 revolutions per minute.
//! Users replaced them with YE Data YD-274, Matsushita JK-875 or TEAC FB-50B drives (I/O, September 1985, p. 195).
//! Their signals behave here as follows, which is what drives of that era commonly do, without a source for those of
//! the PC-8031-2W. The PC-80S31 has TEAC FD-55B drives (g-shoes.net; electrelic.com, node 312), whose specification of
//! 1983 is cited below:
//! - The disk turns while the motor is on, and is at full speed at once. NEC gives about 2 seconds for the motor to
//!   start (PC-8031B/32B Mini Disk Unit Reference Manual, section 4), and TEAC at most 400 ms (p. 107). The firmware
//!   waits for 1.7 seconds after it starts the first drive of a unit, and for 0.85 seconds after the second (00F7).
//! - READY is active once the disk has turned past the index hole twice since the motor started, and as long as the
//!   motor is on. The FD-55B counts the two pulses from half its full speed, and is ready within 800 ms (p. 120), which
//!   is before the firmware uses it.
//! - The index pulse lasts 2 ms, from the edge of the hole.
//! - The head stops at cylinder 0. Inward, the head of a drive with one side stops at track 34, the last of the 35
//!   that NEC gives and that DISK BASIC allocates (PC-8001mkII User's Manual, table 8.5), as a drive of the time
//!   could have a stop that kept its head within 35 tracks, which a user removed to use 40 (I/O, September 1985,
//!   p. 195). That of a drive with two sides stops at cylinder 41, two beyond the last one of a 2D disk. No document
//!   gives the inner stop of these drives, but TEAC's next drive lets its head step several tracks past the last one,
//!   until it stops short of the edge of the window of the disk (FD-55 Maintenance Manual, 1983, p. 306), taken here
//!   as two.

use super::{Density, Disk, Track, TrackByte, BYTE_CELLS, ROTATION_SPEED};

/// The duration of the index pulse in milliseconds.
const INDEX_PULSE_MS: u64 = 2;
/// The number of index pulses after which the drive becomes ready.
const READY_PULSES: u8 = 2;

/// A floppy disk drive, which advances on the edges of a clock of the given frequency.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Drive {
    disk: Option<Disk>,
    /// The number of heads, 1 or 2. A drive with one only reads and writes side 0.
    heads: u8,
    /// Whether the disk was written since it was inserted.
    is_modified: bool,
    cylinder: u8,
    is_motor_on: bool,
    /// The position of the disk within a revolution, as a number of clock periods since the index hole.
    angle: u64,
    /// The number of clock periods in a revolution.
    revolution: u64,
    /// The number of revolutions that the drive made, which changes how it reads weak cells.
    revolutions: u64,
    /// The number of index pulses since the motor started, up to the number that makes the drive ready.
    index_pulses: u8,
}

impl Drive {
    /// Returns an empty drive with the given number of heads, 1 or 2, driven by a clock of the given frequency in Hz.
    pub fn new(clock_frequency: u64, heads: u8) -> Self {
        assert!(matches!(heads, 1 | 2), "a drive has one or two heads");
        Self {
            disk: None,
            heads,
            is_modified: false,
            cylinder: 0,
            is_motor_on: false,
            angle: 0,
            revolution: clock_frequency * 60 / u64::from(ROTATION_SPEED),
            revolutions: 0,
            index_pulses: 0,
        }
    }

    /// Inserts a disk, in place of the one that was there, if any.
    pub fn insert(&mut self, disk: Disk) {
        self.disk = Some(disk);
        self.is_modified = false;
        self.index_pulses = 0;
    }

    /// Removes the disk, if any, and returns it.
    pub fn eject(&mut self) -> Option<Disk> {
        self.index_pulses = 0;
        self.disk.take()
    }

    pub fn disk(&self) -> Option<&Disk> {
        self.disk.as_ref()
    }

    /// Returns whether the disk was written since it was inserted, or since [`Self::clear_modified`].
    pub fn is_modified(&self) -> bool {
        self.is_modified
    }

    /// Forgets that the disk was written, once it is saved.
    pub fn clear_modified(&mut self) {
        self.is_modified = false;
    }

    /// Covers or uncovers the notch of the disk, if any, which protects it from writes.
    pub fn set_write_protected(&mut self, is_protected: bool) {
        if let Some(disk) = &mut self.disk {
            disk.is_write_protected = is_protected;
        }
    }

    pub fn set_motor(&mut self, is_on: bool) {
        if !is_on {
            self.index_pulses = 0;
        }
        self.is_motor_on = is_on;
    }

    pub fn is_motor_on(&self) -> bool {
        self.is_motor_on
    }

    /// Advances the drive by a period of its clock.
    pub fn tick(&mut self) {
        if !self.is_motor_on || self.disk.is_none() {
            return;
        }
        self.angle += 1;
        if self.angle == self.revolution {
            self.angle = 0;
            self.revolutions += 1;
            self.index_pulses = (self.index_pulses + 1).min(READY_PULSES);
        }
    }

    /// Moves the head by a cylinder, towards the center of the disk if `is_inward`.
    pub fn step(&mut self, is_inward: bool) {
        self.cylinder = if is_inward {
            (self.cylinder + 1).min(self.last_cylinder())
        } else {
            self.cylinder.saturating_sub(1)
        };
    }

    /// Returns the number of the last cylinder that the head can reach: 34 with one side and 41 with two (see the
    /// module documentation).
    fn last_cylinder(&self) -> u8 {
        if self.heads == 1 {
            34
        } else {
            41
        }
    }

    pub fn cylinder(&self) -> u8 {
        self.cylinder
    }

    pub fn is_ready(&self) -> bool {
        self.is_motor_on && self.disk.is_some() && self.index_pulses == READY_PULSES
    }

    /// Returns whether the index pulse is active.
    pub fn index(&self) -> bool {
        self.is_motor_on
            && self.disk.is_some()
            && self.angle < self.revolution * INDEX_PULSE_MS * u64::from(ROTATION_SPEED) / 60_000
    }

    pub fn is_track_0(&self) -> bool {
        self.cylinder == 0
    }

    pub fn is_write_protected(&self) -> bool {
        self.disk.as_ref().is_some_and(|disk| disk.is_write_protected)
    }

    /// Returns the number of clock periods since the index hole.
    pub fn angle(&self) -> u64 {
        self.angle
    }

    /// Returns the number of clock periods in a revolution.
    pub fn revolution(&self) -> u64 {
        self.revolution
    }

    /// Returns the position of the cell under the given head, at the given density, while the disk turns.
    pub fn position(&self, head: u8, density: Density) -> Option<usize> {
        (self.is_motor_on && self.disk.is_some())
            .then(|| self.position_in(self.track_length(head, density)))
    }

    /// Returns the track under the given head, if the drive has that head and the track is formatted.
    pub fn track(&self, head: u8) -> Option<&Track> {
        let disk = self.disk.as_ref().filter(|_| head < self.heads)?;
        disk.track(self.cylinder, head)
    }

    /// Returns the byte whose first cell is under the given head, if the track is formatted with the given density. A
    /// controller that reads the other density finds no data there.
    pub fn read(&self, head: u8, density: Density) -> Option<TrackByte> {
        let track = self.track(head).filter(|track| track.density == density)?;
        Some(track.read_during(self.revolutions, self.position_in(track.length())))
    }

    /// Records a byte with the given density from the cell under the given head on, which formats the track again if it
    /// had another density. Otherwise, the track keeps its length, although formatting it again would give it the
    /// nominal one.
    pub fn write(&mut self, head: u8, density: Density, byte: TrackByte) {
        let position = self.position_in(self.track_length(head, density));
        let cylinder = self.cylinder;
        let Some(disk) =
            self.disk.as_mut().filter(|disk| !disk.is_write_protected && head < self.heads)
        else {
            return;
        };
        let index = super::track_index(cylinder, head);
        if index >= disk.tracks.len() {
            disk.tracks.resize(index + 1, None);
        }
        let track = &mut disk.tracks[index];
        if track.as_ref().is_none_or(|track| track.density != density) {
            // The rest of the new track has bytes 00.
            let cells = [true, false].repeat(density.track_length() * BYTE_CELLS / 2);
            *track = Some(Track::from_cells(density, &cells));
        }
        track.as_mut().unwrap().write(position, byte);
        self.is_modified = true;
    }

    /// Returns the number of cells of the track under the given head, or that of a new one if it has another density.
    fn track_length(&self, head: u8, density: Density) -> usize {
        let track = self.track(head).filter(|track| track.density == density);
        track.map_or(density.track_length() * BYTE_CELLS, Track::length)
    }

    /// Returns the position of the cell under the head on a track with the given number of cells.
    fn position_in(&self, length: usize) -> usize {
        (self.angle * length as u64 / self.revolution) as usize
    }
}

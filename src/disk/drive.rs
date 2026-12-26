//! A drive of 5¼ inch with one or two heads, of the kind that the PC-8031 family has.
//!
//! Owners of these units found drives of TEAC in them: the FD-50A, with one head, in the PC-8031 (g-shoes.net) and the
//! PC-8031BE (sdfeu.org), the FD-50B, with two, in the PC-8031-2W (leadedsolder.com, 2 July 2024), and the FD-55B, with
//! two, in the PC-80S31 (g-shoes.net; electrelic.com, node 312). Their signals behave here as follows, after the manual
//! of the FD-50 series (<https://archive.org/details/teac_fd-50>) and the specification of the FD-55 series of 1983:
//! - The disk turns at full speed as soon as the motor is on, and is taken to stop at once and to keep its angle until
//!   the motor starts again. The motor takes up to 1 second to start (FD-50, p. 7) or 400 ms (FD-55, p. 107), and the
//!   firmware waits for 2 seconds after it starts the first drive of a unit, and for 1 second after the second (00F7).
//! - READY, which the FD-50 lacks (p. 14), is active while the disk turns, once it has gone past the index hole twice.
//!   The FD-55 counts the two pulses from half its full speed, and is ready within 800 ms (p. 120), which is before the
//!   firmware uses it. The signal is taken to end with the motor, as it does within about 1 ms on a PC-8801MA
//!   (MiSTer-devel/PC88_MiSTer, pull request 140).
//! - INDEX is active for 2 ms from the edge of the hole on, the shortest pulse that TEAC gives (2 to 5.5 ms; FD-50,
//!   p. 21; FD-55, p. 123), and as long as there is no disk (FD-50, p. 18; FD-55, p. 118).
//! - Steps, changes of side and the end of a write take effect at once. TEAC only guarantees data 100 µs after a change
//!   of side and 1 ms after a write (FD-50, p. 80; FD-55, p. 119). The FD-50 takes about 20 ms per step, and changes
//!   TRACK 00 within 23.5 ms (p. 103). The FD-55B changes it within 5.8 ms (p. 118), and gives valid data 21 ms after
//!   the last step (p. 119). The step rates and the head load time that the firmware specifies are longer.
//! - The head stops at cylinder 0. The FD-55 ignores a step outward from there (p. 116), and the stopper of the FD-50
//!   snaps the carriage back (p. 103 and 104). Pages 18 and 65 of its manual say that the head stays outside until the
//!   next step, but describe a drive of 96 tpi whose motor makes 2 steps per track (p. 8) instead of 4 (p. 72).
//! - Inward, the head can go past the last track, until it stops short of the edge of the window of the disk (FD-50,
//!   p. 66; FD-55 Maintenance Manual, 1983, p. 306). TEAC does not say how far that is, which is taken to be two
//!   cylinders beyond the 40 that all these drives have. NEC only gives 35 for those with one side, but the firmware of
//!   the PC-8031BE-1W formats 40 (<https://gitlab.com/retroabandon/pc8001-re>).

use super::{Density, Disk, Track, TrackByte, BYTE_CELLS, ROTATION_SPEED};

/// The duration of the index pulse in milliseconds.
const INDEX_PULSE_MS: u64 = 2;
/// The number of index pulses after which the drive becomes ready.
const READY_PULSES: u8 = 2;
/// The last cylinder that the head can reach, two beyond the last one of a disk.
const LAST_CYLINDER: u8 = 41;

/// A floppy disk drive, which advances by periods of a clock of the given frequency.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Drive {
    disk: Option<Disk>,
    /// The number of heads, 1 or 2. A drive with one ignores the signal that selects the side (FD-50, p. 80 and 111;
    /// FD-55, p. 117), and always reads and writes side 0.
    heads: u8,
    /// Whether the disk was written since it was inserted.
    is_modified: bool,
    cylinder: u8,
    is_motor_on: bool,
    /// The position of the disk within a revolution, as a number of clock periods since the index hole, where it is
    /// taken to start.
    angle: u64,
    /// The number of clock periods in a revolution at the nominal speed, from which TEAC allows a deviation of 1.5%
    /// (FD-50, p. 7; FD-55, p. 107).
    revolution: u64,
    /// The number of revolutions that the drive made, which changes how it reads weak cells.
    revolutions: u64,
    /// The number of index pulses since the disk began to turn, up to the number that makes the drive ready. It is 0
    /// while the motor is off or there is no disk.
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
            (self.cylinder + 1).min(LAST_CYLINDER)
        } else {
            self.cylinder.saturating_sub(1)
        };
    }

    pub fn cylinder(&self) -> u8 {
        self.cylinder
    }

    pub fn is_ready(&self) -> bool {
        self.index_pulses == READY_PULSES
    }

    /// Returns whether light reaches the sensor of the index hole, through the hole or because there is no disk.
    pub fn index(&self) -> bool {
        self.disk.is_none()
            || self.angle < self.revolution * INDEX_PULSE_MS * u64::from(ROTATION_SPEED) / 60_000
    }

    pub fn is_track_0(&self) -> bool {
        self.cylinder == 0
    }

    /// Returns whether the notch of the disk is covered. Without a disk, nothing presses the switch of the FD-50 (p. 65
    /// and 107) or blocks the light of the FD-55 (Maintenance Manual, p. 305).
    pub fn is_write_protected(&self) -> bool {
        self.disk.as_ref().is_some_and(|disk| disk.is_write_protected)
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

    /// Returns the track that is read or written when the given head is selected, if it is formatted.
    pub fn track(&self, head: u8) -> Option<&Track> {
        self.disk.as_ref()?.track(self.disk_cylinder(), head.min(self.heads - 1))
    }

    /// Returns the cylinder of the disk that is under the heads. The drives have 48 tracks per inch. On a disk with 96,
    /// whose cylinder 0 has the same radius, cylinder n of the drive is cylinder 2n (TEAC, table of the FD-55 series;
    /// ECMA-70 and ECMA-78, 2nd editions, 1986, p. 10). Its tracks are 0.155 mm wide and 0.265 mm apart, so that a head
    /// for tracks of 0.300 mm only reads this one, whose weaker signal is taken to be enough. A write also erases the
    /// area between the tracks of the drive, where the next cylinders are. This is left out, as no drive here reads
    /// them.
    fn disk_cylinder(&self) -> u8 {
        let is_96_tpi = self.disk.as_ref().is_some_and(|disk| disk.is_96_tpi);
        self.cylinder << u8::from(is_96_tpi)
    }

    /// Returns the byte whose first cell is under the given head, if the track is formatted with the given density. A
    /// controller that reads the other density finds no data there.
    pub fn read(&self, head: u8, density: Density) -> Option<TrackByte> {
        let track = self.track(head).filter(|track| track.density == density)?;
        Some(track.read_during(self.revolutions, self.position_in(track.length())))
    }

    /// Records a byte with the given density from the cell under the given head on. This formats the track again if it
    /// had another density, while a real one can hold both. Otherwise, the track keeps its length even if the
    /// controller formats it, while a real one would get the nominal length.
    pub fn write(&mut self, head: u8, density: Density, byte: TrackByte) {
        let position = self.position_in(self.track_length(head, density));
        let index = super::track_index(self.disk_cylinder(), head.min(self.heads - 1));
        let Some(disk) = self.disk.as_mut().filter(|disk| !disk.is_write_protected) else {
            return;
        };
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

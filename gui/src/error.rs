//! The errors that the user is told about, which the texts of each language word.

use crate::roms::Kind;
use hacchi::disk::{d88, imd};
use hacchi::pc8001::{SnapshotError, StateError};
use hacchi::tape;
use std::io;
use std::path::PathBuf;

#[derive(Debug)]
pub enum Error {
    /// A file cannot be used.
    File(PathBuf, FileError),
    /// A file cannot be written.
    Write(PathBuf, io::Error),
    /// A ROM image cannot be read.
    Rom(PathBuf, io::Error),
    /// The size of a ROM image, in bytes, is not that of the kind that it was chosen as, or of any kind.
    RomSize {
        path: PathBuf,
        size: usize,
        kind: Option<Kind>,
    },
    /// A state can only be loaded once the ROM images are open, and so can a snapshot.
    StateWithoutRoms,
    SnapshotWithoutRoms,
    /// A disk can only be inserted once the disk unit is connected, and the unit does not have all drives. Drives are
    /// numbered from 0 here.
    MissingDiskUnit,
    MissingDrive(usize),
    /// The image of a disk is already in a drive.
    DiskInDrive(PathBuf, usize),
    /// The disk that was in a drive when the program exited cannot be loaded anymore.
    LostDisk {
        drive: usize,
        path: PathBuf,
        error: FileError,
    },
    /// A connection to an address fails, or it cannot be listened on.
    Connect(String, io::Error),
    Listen(String, io::Error),
    /// The connection to an address cannot be used, or was lost.
    Connection(String, io::Error),
    LostConnection(String, io::Error),
    /// A window cannot be opened. The message comes from the libraries, which only have it in English.
    Window(String),
}

/// The reason why a file cannot be used.
#[derive(Debug)]
pub enum FileError {
    Io(io::Error),
    Tape(tape::FileError),
    D88(d88::Error),
    Imd(imd::Error),
    State(StateError),
    Snapshot(SnapshotError),
    /// The recording of a sound cannot be read, does not have all of its parts, or is empty.
    Sound(hound::Error),
    ShortSound,
    EmptySound,
}

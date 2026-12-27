//! The cassette recorder, whose tape is saved in the library.

use crate::autosave::Autosave;
use crate::library::{Item, Library};
use hacchi::tape::{Mode, Recorder, Tape, NORMAL_LOAD_LEVEL};

/// The label of the first tape that is recorded without being in the library.
const NEW_LABEL: &str = "Tape";

/// A cassette recorder, how it reads recordings, and where its tape is saved.
pub struct Cassette {
    pub recorder: Recorder,
    /// The load level, from 1 to [`hacchi::tape::MAX_LOAD_LEVEL`]. [`Self::apply_load_level`] makes a change take
    /// effect.
    pub load_level: u8,
    /// The tape in the library, if it is there. A blank one is added once something is recorded on it.
    pub item: Option<Item>,
    /// Whether the tape is protected from writes, so that nothing can be recorded on it.
    pub is_write_protected: bool,
    autosave: Autosave,
}

impl Default for Cassette {
    fn default() -> Self {
        Self {
            recorder: Recorder::default(),
            load_level: NORMAL_LOAD_LEVEL,
            item: None,
            is_write_protected: false,
            autosave: Autosave::default(),
        }
    }
}

impl Cassette {
    /// Puts a tape of the library in the recorder, at its beginning.
    pub fn insert(&mut self, item: &Item, library: &Library) -> Result<(), String> {
        let tape = library.read_tape(item, NORMAL_LOAD_LEVEL)?;
        *self = Self {
            recorder: Recorder::new(tape),
            item: Some(item.clone()),
            is_write_protected: library.is_write_protected(item),
            ..Self::default()
        };
        Ok(())
    }

    /// Returns whether the protection of the tape from writes can be changed, which is the case once what was recorded
    /// is saved.
    pub fn is_protection_adjustable(&self) -> bool {
        self.item.is_some() && !self.has_changes() && self.recorder.mode() != Mode::Record
    }

    /// Protects the tape from writes, or removes the protection.
    pub fn set_write_protected(
        &mut self,
        library: &Library,
        is_protected: bool,
    ) -> Result<(), String> {
        if let Some(item) = &self.item {
            library.set_write_protected(item, is_protected)?;
            self.is_write_protected = is_protected;
        }
        Ok(())
    }

    /// Returns whether the load level can be changed. Only recordings depend on it, until something is recorded over
    /// them.
    pub fn is_load_level_adjustable(&self, library: &Library) -> bool {
        self.item.as_ref().is_some_and(|item| library.is_recording(item)) && !self.has_changes()
    }

    /// Reads the recording at the current load level. The tape stays at its position.
    pub fn apply_load_level(&mut self, library: &Library) -> Result<(), String> {
        let Some(item) = &self.item else { return Ok(()) };
        let tape = library.read_tape(item, self.load_level)?;
        let (mode, position) = (self.recorder.mode(), self.recorder.position());
        self.recorder = Recorder::new(tape);
        self.recorder.set_mode(Mode::Play);
        self.recorder.advance(position, true, false);
        self.recorder.set_mode(mode);
        Ok(())
    }

    /// Saves what was recorded on the tape once recording has paused, or at once if `is_urgent`.
    pub fn save_changes(&mut self, library: &mut Library, is_urgent: bool) -> Result<(), String> {
        let is_due = self.autosave.is_due(self.recorder.is_modified(), is_urgent);
        self.recorder.clear_modified();
        if !is_due {
            return Ok(());
        }
        let tape = self.recorder.tape();
        let result = match &self.item {
            Some(item) => library.write_tape(item, &tape),
            None => library.add_tape(NEW_LABEL, &tape).map(|item| self.item = Some(item)),
        };
        self.autosave.set_saved(result.is_ok());
        result
    }

    /// Returns whether the tape has changes that are not saved.
    pub fn has_changes(&self) -> bool {
        self.recorder.is_modified() || self.autosave.has_changes
    }

    /// Replaces the tape with a blank one, which has no length until something is recorded on it.
    pub fn eject(&mut self) {
        *self = Self::default();
    }

    /// Returns the name of the tape.
    pub fn name(&self) -> &str {
        self.item.as_ref().map_or("Blank tape", |item| &item.label)
    }

    /// Returns the position of the tape and its duration, in seconds.
    pub fn times(&self) -> (f64, f64) {
        let seconds = |time: u64| time as f64 / f64::from(Tape::RATE);
        (seconds(self.recorder.position()), seconds(self.recorder.duration()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::convert;
    use hacchi::tape::{InputCircuit, MAX_LOAD_LEVEL};
    use tempfile::{tempdir, TempDir};

    fn library(directory: &TempDir) -> Library {
        Library::new(directory.path().join("library"))
    }

    /// Records a tape over the one that is in a recorder.
    fn record(cassette: &mut Cassette, tape: &Tape) {
        cassette.recorder.set_mode(Mode::Record);
        for (index, interval) in tape.intervals().iter().enumerate() {
            cassette.recorder.advance(*interval, true, index % 2 == 1);
        }
    }

    /// The load level of a recording can be changed while it plays, until something is recorded over it.
    #[test]
    fn load_level() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let tape = Tape::from_cmt(&[0xD3; 10]).unwrap();
        let mut cassette = Cassette::default();
        assert!(!cassette.is_load_level_adjustable(&library));
        cassette.insert(&library.add_tape("tape", &tape).unwrap(), &library).unwrap();
        assert!(!cassette.is_load_level_adjustable(&library));

        let path = directory.path().join("recording.wav");
        std::fs::write(&path, tape.to_wav(44_100)).unwrap();
        let recording = &library.import(&convert(&path, InputCircuit::PC8001).unwrap()[0]).unwrap();
        cassette.insert(recording, &library).unwrap();
        assert_eq!("recording", cassette.name());
        assert!(cassette.is_load_level_adjustable(&library));
        let position = u64::from(Tape::RATE);
        cassette.recorder.set_mode(Mode::Play);
        cassette.recorder.advance(position, true, false);
        for level in [MAX_LOAD_LEVEL, NORMAL_LOAD_LEVEL] {
            cassette.load_level = level;
            cassette.apply_load_level(&library).unwrap();
            assert_eq!(library.read_tape(recording, level), Ok(cassette.recorder.tape()));
            assert_eq!(Mode::Play, cassette.recorder.mode());
            assert_eq!(position, cassette.recorder.position());
        }

        assert!(!cassette.is_write_protected && cassette.is_protection_adjustable());
        record(&mut cassette, &tape);
        assert!(!cassette.is_load_level_adjustable(&library));
        cassette.save_changes(&mut library, true).unwrap();
        assert!(!cassette.is_load_level_adjustable(&library));
        assert!(!library.is_recording(recording));
    }

    /// What is recorded on a tape is saved in the library, to which a blank tape is added.
    #[test]
    fn changes() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let mut cassette = Cassette::default();
        assert_eq!("Blank tape", cassette.name());
        cassette.save_changes(&mut library, true).unwrap();
        for bytes in [[0x5A; 20], [0xA5; 20]] {
            record(&mut cassette, &Tape::from_cmt(&bytes).unwrap());
            assert!(cassette.has_changes());
            cassette.save_changes(&mut library, true).unwrap();
            // The protection cannot be changed while the machine records.
            assert!(!cassette.has_changes() && !cassette.is_protection_adjustable());
            assert_eq!("Tape", cassette.name());
            assert_eq!(["Tape"], *library.labels(crate::library::Kind::Tape));
            let tape = library.read_tape(cassette.item.as_ref().unwrap(), 1).unwrap();
            assert!(tape.to_cmt(InputCircuit::PC8001).ends_with(&bytes[..10]));
            cassette.recorder.rewind();
        }
        // The tape keeps its protection.
        assert!(cassette.is_protection_adjustable());
        for is_protected in [true, false] {
            cassette.set_write_protected(&library, is_protected).unwrap();
            let item = cassette.item.clone().unwrap();
            cassette.insert(&item, &library).unwrap();
            assert_eq!(is_protected, cassette.is_write_protected);
        }
        cassette.eject();
        assert_eq!(0.0, cassette.times().1);
        assert!(!cassette.is_protection_adjustable());
    }
}

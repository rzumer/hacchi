//! The cassette recorder, whose tape is saved in the library.

use crate::autosave::Autosave;
use crate::library::{Item, Kind, Library};
use hacchi::tape::{Check, InputCircuit, Mode, Recorder, Tape, NORMAL_LOAD_LEVEL};

/// The label of the first tape that is recorded without being in the library.
const NEW_LABEL: &str = "Tape";

/// A cassette recorder, how it reads recordings, and where its tape is saved.
pub struct Cassette {
    pub recorder: Recorder,
    /// The load level, from 1 to [`hacchi::tape::MAX_LOAD_LEVEL`]. [`Self::apply_load_level`] makes a change take
    /// effect.
    pub load_level: u8,
    /// What the machine receives from the tape at each load level, through the circuit that it has. This is empty once
    /// something is recorded on the tape.
    checks: Vec<Check>,
    circuit: InputCircuit,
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
            checks: Vec::new(),
            circuit: InputCircuit::PC8001,
            item: None,
            is_write_protected: false,
            autosave: Autosave::default(),
        }
    }
}

impl Cassette {
    /// Puts a tape of the library in the recorder, at its beginning. The load level is the one at which a computer with
    /// the given circuit reads it best, or the closest one to the normal level if there are several.
    pub fn insert(
        &mut self,
        item: &Item,
        library: &Library,
        circuit: InputCircuit,
    ) -> Result<(), String> {
        let (checks, load_level) = library.check_tape(item, circuit);
        *self = Self {
            recorder: Recorder::new(library.read_tape(item, load_level)?),
            load_level,
            checks,
            circuit,
            item: Some(item.clone()),
            is_write_protected: library.is_write_protected(item),
            autosave: Autosave::default(),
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

    /// Checks the tape again if the machine has another circuit. The load level stays.
    pub fn set_circuit(&mut self, library: &Library, circuit: InputCircuit) {
        if let Some(item) = self.item.as_ref().filter(|_| circuit != self.circuit) {
            if !self.checks.is_empty() {
                self.checks = library.check_tape(item, circuit).0;
            }
        }
        self.circuit = circuit;
    }

    /// Returns what the machine receives from the tape at the current load level, unless something was recorded on it.
    pub fn check(&self) -> Option<Check> {
        let check = self.checks.get(usize::from(self.load_level) - 1);
        check.copied().filter(|_| !self.has_changes())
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
        let last = std::mem::replace(&mut self.recorder, Recorder::new(tape));
        self.recorder.set_mode(Mode::Play);
        self.recorder.advance(last.position(), true, false);
        self.recorder.set_mode(last.mode());
        self.recorder.is_paused = last.is_paused;
        Ok(())
    }

    /// Saves what was recorded on the tape once recording has paused, or at once if `is_urgent`.
    pub fn save_changes(&mut self, library: &mut Library, is_urgent: bool) -> Result<(), String> {
        let is_modified = self.recorder.is_modified();
        self.recorder.clear_modified();
        self.autosave.update(is_modified, is_urgent, || {
            self.checks.clear();
            let item = self.item.get_or_insert_with(|| library.new_item(Kind::Tape, NEW_LABEL));
            library.tape_writer(item, self.recorder.tape())
        })
    }

    /// Returns whether the tape has changes that are not saved.
    pub fn has_changes(&self) -> bool {
        self.recorder.is_modified() || self.autosave.has_changes()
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
    use crate::library::{convert, tests::add_tape, tests::recording};
    use hacchi::tape::MAX_LOAD_LEVEL;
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
        let tape = Tape::from_cmt(&[0x5A; 20]).unwrap();
        let mut cassette = Cassette::default();
        assert!(!cassette.is_load_level_adjustable(&library));
        let circuit = InputCircuit::PC8001;
        cassette.insert(&add_tape(&mut library, "tape", &tape), &library, circuit).unwrap();
        let check = Some(Check { bytes: 20, errors: 0 });
        assert_eq!(check, cassette.check());
        assert!(!cassette.is_load_level_adjustable(&library));

        let path = directory.path().join("recording.wav");
        std::fs::write(&path, recording(&[&tape])).unwrap();
        let item = &library.import(&convert(&path, circuit).unwrap()[0]).unwrap();
        cassette.insert(item, &library, circuit).unwrap();
        assert_eq!("recording", cassette.name());
        assert!(cassette.is_load_level_adjustable(&library));
        let position = u64::from(Tape::RATE);
        cassette.recorder.set_mode(Mode::Play);
        cassette.recorder.advance(position, true, false);
        for level in [MAX_LOAD_LEVEL, NORMAL_LOAD_LEVEL] {
            cassette.load_level = level;
            cassette.apply_load_level(&library).unwrap();
            assert_eq!(library.read_tape(item, level), Ok(cassette.recorder.tape()));
            assert_eq!(Mode::Play, cassette.recorder.mode());
            assert_eq!(position, cassette.recorder.position());
        }

        assert!(!cassette.is_write_protected && cassette.is_protection_adjustable());
        // The closest level to the normal one is used if this one is not read as well.
        let folder = directory.path().join("library/Tapes/recording");
        std::fs::write(folder.join("7.csw"), Tape::default().to_csw()).unwrap();
        cassette.insert(item, &library, circuit).unwrap();
        assert_eq!((6, check), (cassette.load_level, cassette.check()));
        cassette.load_level = 7;
        assert_eq!(Some(Check::default()), cassette.check());

        record(&mut cassette, &tape);
        assert!(!cassette.is_load_level_adjustable(&library));
        assert_eq!(None, cassette.check());
        cassette.save_changes(&mut library, true).unwrap();
        assert!(!cassette.is_load_level_adjustable(&library));
        assert!(!library.is_recording(item));
        assert_eq!(None, cassette.check());
    }

    /// The tape is checked again if the machine has another circuit. Only that of the PC-8001mkII receives 1200 baud.
    #[test]
    fn circuits() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        // A 1 for 100 ticks, then 20 bytes at 1200 baud, which take 44 ticks each.
        let mut image = b"PC-8801 Tape Image(T88)\0\x03\x01\x08\0\0\0\0\0\x64\0\0\0".to_vec();
        image.extend(b"\x01\x01\x20\0\x64\0\0\0\x70\x03\0\0\x14\0\xCC\x01");
        image.extend([0x55; 20]);
        image.extend([0; 4]);
        let item = add_tape(&mut library, "tape", &Tape::from_t88(&image).unwrap());
        let mut cassette = Cassette::default();
        cassette.insert(&item, &library, InputCircuit::PC8001).unwrap();
        assert_eq!(Some(Check::default()), cassette.check());
        cassette.set_circuit(&library, InputCircuit::PC8001_MK2);
        assert_eq!(Some(Check { bytes: 20, errors: 0 }), cassette.check());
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
            let tape = Tape::from_cmt(&bytes).unwrap();
            record(&mut cassette, &tape);
            assert!(cassette.has_changes());
            cassette.save_changes(&mut library, true).unwrap();
            // The protection cannot be changed while the machine records.
            assert!(!cassette.has_changes() && !cassette.is_protection_adjustable());
            assert_eq!("Tape", cassette.name());
            assert_eq!(["Tape"], *library.labels(crate::library::Kind::Tape));
            assert_eq!(Ok(tape), library.read_tape(cassette.item.as_ref().unwrap(), 1));
            cassette.recorder.set_mode(Mode::Rewind);
            cassette.recorder.advance(u64::from(Tape::RATE), true, false);
            assert_eq!(0, cassette.recorder.position());
        }
        // The tape keeps its protection.
        assert!(cassette.is_protection_adjustable());
        for is_protected in [true, false] {
            cassette.set_write_protected(&library, is_protected).unwrap();
            let item = cassette.item.clone().unwrap();
            cassette.insert(&item, &library, InputCircuit::PC8001).unwrap();
            assert_eq!(is_protected, cassette.is_write_protected);
        }
        cassette.eject();
        assert_eq!(0.0, cassette.times().1);
        assert!(!cassette.is_protection_adjustable());
    }
}

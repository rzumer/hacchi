//! The cassette recorder, whose tape is saved in the library.

use crate::autosave::Autosave;
use crate::library::{Item, Library};
use hacchi::tape::{Check, InputCircuit, Mode, Recorder, Tape, NORMAL_LOAD_LEVEL};

/// A cassette recorder, how it reads recordings, and where its tape is saved.
pub struct Cassette {
    pub recorder: Recorder,
    /// The load level, from 1 to [`hacchi::tape::MAX_LOAD_LEVEL`]. [`Self::apply_load_level`] makes a change take
    /// effect.
    pub load_level: u8,
    /// What the machine receives from the tape at each load level, through the circuit that it has. This is empty if
    /// the tape is blank, and once something is recorded on it.
    checks: Vec<Check>,
    circuit: InputCircuit,
    /// The tape in the library, if it is there.
    pub item: Option<Item>,
    /// The name of a tape from a saved state, which is only added to the library if the user asks for it, and the label
    /// of the tape whose place it has taken.
    state_name: Option<String>,
    pub last_label: Option<String>,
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
            state_name: None,
            last_label: None,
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
        let (mut checks, load_level) = library.check_tape(item, circuit);
        let tape = library.read_tape(item, load_level)?;
        if tape.intervals().len() == 1 {
            checks.clear();
        }
        *self = Self {
            recorder: Recorder::new(tape),
            load_level,
            checks,
            circuit,
            item: Some(item.clone()),
            is_write_protected: library.is_write_protected(item),
            ..Self::default()
        };
        Ok(())
    }

    /// Takes the recorder of a saved state, if it had a tape. If this is the one that is already here, only its
    /// position changes. The library can have a newer version of any other tape, which therefore only changes here
    /// until the user saves it.
    pub fn restore(&mut self, recorder: Option<Recorder>, state_name: String) {
        let Some(mut recorder) = recorder else { return self.eject() };
        recorder.clear_modified();
        if !self.has_tape() || recorder.tape() != self.recorder.tape() {
            *self = Self {
                circuit: self.circuit,
                state_name: Some(state_name),
                last_label: self.saved_label(),
                ..Self::default()
            };
        }
        self.recorder = recorder;
    }

    /// Returns whether there is a tape in the recorder.
    pub fn has_tape(&self) -> bool {
        self.item.is_some() || self.is_from_state()
    }

    /// Returns whether the tape comes from a saved state, and is not in the library.
    pub fn is_from_state(&self) -> bool {
        self.state_name.is_some()
    }

    /// Returns the label of the tape to insert at the next launch, which is the last one in the library.
    pub fn saved_label(&self) -> Option<String> {
        self.item.as_ref().map(|item| item.label.clone()).or(self.last_label.clone())
    }

    /// Saves a tape from a saved state as an item of the library.
    pub fn save_as(&mut self, item: Item, library: &Library) -> Result<(), String> {
        if library.is_write_protected(&item) {
            return Err(format!("{} is protected from writes.", item.label));
        }
        library.tape_writer(&item, self.recorder.tape())()?;
        if self.is_write_protected {
            library.set_write_protected(&item, true)?;
        }
        self.recorder.clear_modified();
        (self.item, self.state_name) = (Some(item), None);
        Ok(())
    }

    /// Takes note that the user has saved a state with the given tape, which has the changes to one that is not in the
    /// library.
    pub fn set_saved_in_state(&mut self, tape: Option<&Tape>) {
        if self.is_from_state() && Some(&self.recorder.tape()) == tape {
            self.recorder.clear_modified();
        }
    }

    /// Returns whether the protection of the tape from writes can be changed. For a tape of the library, this is the
    /// case once what was recorded is saved.
    pub fn is_protection_adjustable(&self) -> bool {
        let is_saved = self.item.is_some() && !self.has_changes();
        (is_saved || self.is_from_state()) && self.recorder.mode() != Mode::Record
    }

    /// Protects the tape from writes, or removes the protection.
    pub fn set_write_protected(
        &mut self,
        library: &Library,
        is_protected: bool,
    ) -> Result<(), String> {
        if let Some(item) = &self.item {
            library.set_write_protected(item, is_protected)?;
        }
        self.is_write_protected = is_protected;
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

    /// Returns what the machine receives from the tape at the current load level, unless the tape is blank or something
    /// was recorded on it.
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

    /// Saves what was recorded on the tape once recording has paused, or at once if `is_urgent`. Changes to a tape from
    /// a saved state are kept in the recorder.
    pub fn save_changes(&mut self, library: &Library, is_urgent: bool) -> Result<(), String> {
        let Some(item) = &self.item else { return Ok(()) };
        let is_modified = self.recorder.is_modified();
        self.recorder.clear_modified();
        self.autosave.update(is_modified, is_urgent, || {
            self.checks.clear();
            library.tape_writer(item, self.recorder.tape())
        })
    }

    /// Returns whether the tape has changes that are not saved.
    pub fn has_changes(&self) -> bool {
        self.recorder.is_modified() || self.autosave.has_changes()
    }

    /// Takes the tape out.
    pub fn eject(&mut self) {
        *self = Self::default();
    }

    /// Returns the name of the tape.
    pub fn name(&self) -> &str {
        let label = self.item.as_ref().map(|item| &item.label);
        label.or(self.state_name.as_ref()).map_or("No tape", String::as_str)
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
    use crate::library::{convert, tests::recording};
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
        cassette.insert(&library.add_tape("tape", &tape).unwrap(), &library, circuit).unwrap();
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
        cassette.save_changes(&library, true).unwrap();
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
        let item = library.add_tape("tape", &Tape::from_t88(&image).unwrap()).unwrap();
        let mut cassette = Cassette::default();
        cassette.insert(&item, &library, InputCircuit::PC8001).unwrap();
        assert_eq!(Some(Check::default()), cassette.check());
        cassette.set_circuit(&library, InputCircuit::PC8001_MK2);
        assert_eq!(Some(Check { bytes: 20, errors: 0 }), cassette.check());
    }

    /// What is recorded on a tape is saved in the library.
    #[test]
    fn changes() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let mut cassette = Cassette::default();
        assert_eq!("No tape", cassette.name());
        let item = library.add_tape("tape", &Tape::default()).unwrap();
        cassette.insert(&item, &library, InputCircuit::PC8001).unwrap();
        assert_eq!(None, cassette.check());
        for bytes in [[0x5A; 20], [0xA5; 20]] {
            let tape = Tape::from_cmt(&bytes).unwrap();
            record(&mut cassette, &tape);
            assert!(cassette.has_changes());
            cassette.save_changes(&library, true).unwrap();
            // The protection cannot be changed while the machine records.
            assert!(!cassette.has_changes() && !cassette.is_protection_adjustable());
            // The rest of the tape is silent.
            let saved = library.read_tape(&item, 1).unwrap();
            let count = tape.intervals().len() - 1;
            assert_eq!(tape.intervals()[..count], saved.intervals()[..count]);
            assert_eq!(Tape::blank(10).duration(), saved.duration());
            cassette.recorder.set_mode(Mode::Rewind);
            cassette.recorder.advance(u64::from(Tape::RATE), true, false);
            assert_eq!(0, cassette.recorder.position());
        }
        // The tape keeps its protection.
        assert!(cassette.is_protection_adjustable());
        for is_protected in [true, false] {
            cassette.set_write_protected(&library, is_protected).unwrap();
            cassette.insert(&item, &library, InputCircuit::PC8001).unwrap();
            assert_eq!(is_protected, cassette.is_write_protected);
        }
        cassette.eject();
        assert_eq!(0.0, cassette.times().1);
        assert!(!cassette.is_protection_adjustable());
    }
}

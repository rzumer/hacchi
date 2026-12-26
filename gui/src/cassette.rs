//! The cassette recorder, and the tape images and recordings that it opens and saves.

use crate::autosave::Autosave;
use crate::files;
use hacchi::tape::{InputCircuit, Mode, Recorder, Tape, NORMAL_LOAD_LEVEL};
use std::path::{Path, PathBuf};

/// The extensions of the tape images and recordings that can be opened.
pub const EXTENSIONS: [&str; 4] = ["t88", "csw", "cmt", "wav"];
/// The number of samples per second of the recordings that are saved.
const SAMPLE_RATE: u32 = 44_100;

/// A cassette recorder, how it reads recordings, and the image of its tape.
pub struct Cassette {
    pub recorder: Recorder,
    /// The load level, up to [`hacchi::tape::MAX_LOAD_LEVEL`]. [`Self::apply_load_level`] makes a change take effect.
    pub load_level: u8,
    /// The input circuit of the machine, for recordings and for the bytes of T88 and CMT images.
    circuit: InputCircuit,
    /// The image that the tape was read from or last saved to, if any.
    path: Option<PathBuf>,
    autosave: Autosave,
}

impl Default for Cassette {
    fn default() -> Self {
        Self {
            recorder: Recorder::default(),
            load_level: NORMAL_LOAD_LEVEL,
            circuit: InputCircuit::PC8001,
            path: None,
            autosave: Autosave::default(),
        }
    }
}

impl Cassette {
    /// Returns whether a file is a tape image, according to its name.
    pub fn is_image(path: &Path) -> bool {
        EXTENSIONS.iter().any(|extension| files::has_extension(path, extension))
    }

    /// Puts the tape of an image in the recorder, at its beginning.
    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let circuit = self.circuit;
        let tape = files::read(path, |image| {
            Tape::from_file(image, circuit).map_err(|error| error.to_string())
        })?;
        let (recorder, path) = (Recorder::new(tape), Some(path.into()));
        *self = Self { recorder, circuit, path, ..Self::default() };

        Ok(())
    }

    /// Returns whether the load level can be changed. Only WAV files hold the analog signal of the tape, and reading
    /// one again would undo what was recorded over it.
    pub fn is_load_level_adjustable(&self) -> bool {
        let is_recording = self.path.as_ref().is_some_and(|path| files::has_extension(path, "wav"));
        is_recording && !self.has_changes()
    }

    /// Reads the WAV recording again at the current load level. The tape stays at its position.
    pub fn apply_load_level(&mut self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let tape = files::read(path, |file| {
            Tape::from_wav(file, self.circuit, self.load_level).map_err(|error| error.to_string())
        })?;
        let (mode, position) = (self.recorder.mode(), self.recorder.position());
        self.recorder = Recorder::new(tape);
        self.recorder.set_mode(Mode::Play);
        self.recorder.advance(position, true, false);
        self.recorder.set_mode(mode);

        Ok(())
    }

    /// Sets the circuit of the machine. If it is another one, a WAV recording is read again, unless something was
    /// recorded over it.
    pub fn set_circuit(&mut self, circuit: InputCircuit) -> Result<(), String> {
        let is_other = std::mem::replace(&mut self.circuit, circuit) != circuit;
        if is_other && self.is_load_level_adjustable() {
            return self.apply_load_level();
        }
        Ok(())
    }

    /// Saves the tape as a CSW image, a CMT image or a WAV recording if the file has that extension, and as a T88 image
    /// otherwise.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let tape = self.recorder.tape();
        let image = if files::has_extension(path, "csw") {
            tape.to_csw()
        } else if files::has_extension(path, "cmt") {
            tape.to_cmt(self.circuit)
        } else if files::has_extension(path, "wav") {
            tape.to_wav(SAMPLE_RATE)
        } else {
            tape.to_t88(self.circuit)
        };
        files::write(path, &image)?;
        self.path = Some(path.into());
        self.recorder.clear_modified();
        self.autosave.set_saved(true);

        Ok(())
    }

    /// Saves what was recorded on the tape to its image once recording has paused, or at once if `is_urgent`. A WAV
    /// recording is left alone, as saving it would replace the whole of its signal.
    pub fn save_changes(&mut self, is_urgent: bool) -> Result<(), String> {
        let Some(path) = self.path.clone().filter(|path| !files::has_extension(path, "wav")) else {
            return Ok(());
        };
        let is_due = self.autosave.is_due(self.recorder.is_modified(), is_urgent);
        self.recorder.clear_modified();
        if !is_due {
            return Ok(());
        }
        let result = self.save(&path);
        self.autosave.set_saved(result.is_ok());
        result
    }

    /// Returns whether the tape has changes that are not saved.
    pub fn has_changes(&self) -> bool {
        self.recorder.is_modified() || self.autosave.has_changes
    }

    /// Replaces the tape with a blank one, which has no length until something is recorded on it.
    pub fn eject(&mut self) {
        *self = Self { circuit: self.circuit, ..Self::default() };
    }

    /// Returns the name of the tape.
    pub fn name(&self) -> String {
        let name = self.path.as_ref().and_then(|path| path.file_name());
        name.map_or("Blank tape".to_string(), |name| name.to_string_lossy().into_owned())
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
    use hacchi::tape::MAX_LOAD_LEVEL;

    /// A tape that is recorded and saved in any format is found again when the image is opened.
    #[test]
    fn images() {
        let directory = tempfile::tempdir().unwrap();
        let mut cassette = Cassette::default();
        assert_eq!("Blank tape", cassette.name());
        let program =
            [&[0xD3; 10][..], b"name\0\0", &[0x2B, 0xC0, 0x0A, 0x00, 0x91, 0x00], &[0; 11]];
        cassette.recorder = Recorder::new(Tape::from_cmt(&program.concat()).unwrap());

        for name in ["tape.t88", "tape.csw", "tape.CMT", "tape.wav"] {
            let path = directory.path().join(name);
            assert!(Cassette::is_image(&path));
            cassette.save(&path).unwrap();
            let mut other = Cassette::default();
            other.recorder.set_mode(Mode::Play);
            other.open(&path).unwrap();
            assert_eq!(name, other.name());
            assert_eq!(program.concat(), other.recorder.tape().to_cmt(InputCircuit::PC8001));
            assert_eq!(Mode::Stop, other.recorder.mode());
            let (position, duration) = other.times();
            assert_eq!(0.0, position);
            assert!((4.0..6.0).contains(&duration), "{duration}");
        }
        assert!(!Cassette::is_image(Path::new("n80.rom")));

        cassette.eject();
        assert_eq!(0.0, cassette.times().1);
    }

    /// The load level of a recording can be changed while it plays, until something is recorded over it.
    #[test]
    fn load_level() {
        let directory = tempfile::tempdir().unwrap();
        let mut cassette = Cassette::default();
        cassette.recorder = Recorder::new(Tape::from_cmt(&[0xD3; 10]).unwrap());
        cassette.save(&directory.path().join("tape.cmt")).unwrap();
        assert!(!cassette.is_load_level_adjustable());
        let path = directory.path().join("tape.wav");
        cassette.save(&path).unwrap();

        cassette.open(&path).unwrap();
        assert!(cassette.is_load_level_adjustable());
        cassette.recorder.set_mode(Mode::Play);
        cassette.recorder.advance(u64::from(Tape::RATE), true, false);
        for (level, bytes) in [(0, 0), (MAX_LOAD_LEVEL, 10), (NORMAL_LOAD_LEVEL, 10)] {
            cassette.load_level = level;
            cassette.apply_load_level().unwrap();
            assert_eq!(bytes, cassette.recorder.tape().to_cmt(InputCircuit::PC8001).len());
            assert_eq!(Mode::Play, cassette.recorder.mode());
            assert_eq!(u64::from(Tape::RATE), cassette.recorder.position());
        }

        cassette.recorder.set_mode(Mode::Record);
        cassette.recorder.advance(u64::from(Tape::RATE), true, false);
        assert!(!cassette.is_load_level_adjustable());
    }

    /// A tape is converted to an image with the receiver of the machine. That of the PC-8001mkII can read a tape at 85%
    /// of its speed, unlike that of the PC-8001.
    #[test]
    fn receiver() {
        let directory = tempfile::tempdir().unwrap();
        let tape = Tape::from_cmt(b"tape").unwrap();
        let intervals = tape.intervals().iter().map(|interval| interval * 100 / 85).collect();
        let recorder = Recorder::new(Tape::from_intervals(intervals));
        let mut cassette = Cassette { recorder, ..Cassette::default() };
        for (circuit, is_read) in [(InputCircuit::PC8001, false), (InputCircuit::PC8001_MK2, true)]
        {
            cassette.set_circuit(circuit).unwrap();
            for name in ["tape.t88", "tape.cmt"] {
                let path = directory.path().join(name);
                cassette.save(&path).unwrap();
                let mut other = Cassette::default();
                other.open(&path).unwrap();
                assert_eq!(is_read, other.recorder.tape().to_cmt(InputCircuit::PC8001) == b"tape");
            }
        }
    }

    /// Changes made to a tape are saved to its image, except to that of a WAV recording.
    #[test]
    fn changes() {
        let directory = tempfile::tempdir().unwrap();
        let names =
            [("tape.t88", true), ("tape.csw", true), ("tape.cmt", true), ("tape.wav", false)];
        for (name, is_saved) in names {
            let path = directory.path().join(name);
            let recorder = Recorder::new(Tape::from_cmt(&[0xD3; 10]).unwrap());
            let mut cassette = Cassette { recorder, ..Cassette::default() };
            cassette.save(&path).unwrap();
            assert!(!cassette.has_changes());

            // Another tape is recorded over it.
            let other = Tape::from_cmt(&[0x5A; 20]).unwrap();
            cassette.recorder.set_mode(Mode::Record);
            for (index, interval) in other.intervals().iter().enumerate() {
                cassette.recorder.advance(*interval, true, index % 2 == 1);
            }
            assert!(cassette.has_changes());
            cassette.save_changes(true).unwrap();
            assert_eq!(!is_saved, cassette.has_changes());

            let mut cassette = Cassette::default();
            cassette.open(&path).unwrap();
            let expected = if is_saved { 0x5A } else { 0xD3 };
            assert_eq!([expected; 10], cassette.recorder.tape().to_cmt(InputCircuit::PC8001)[..10]);
        }
    }
}

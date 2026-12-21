//! The cassette recorder, and the tape images and recordings that it opens and saves.

use crate::autosave::{self, Autosave};
use hacchi::tape::{Recorder, Tape};
use std::path::{Path, PathBuf};

/// The headers of a T88 image and of a WAV file, which tell them apart from a CMT image.
const T88_HEADER: &[u8] = b"PC-8801 Tape Image(T88)";
const WAV_HEADER: &[u8] = b"RIFF";
/// The extensions of the tape images and recordings that can be opened.
pub const EXTENSIONS: [&str; 3] = ["t88", "cmt", "wav"];
/// The number of samples per second of the recordings that are saved.
const SAMPLE_RATE: u32 = 44_100;

/// A cassette recorder and the name of its tape.
#[derive(Default)]
pub struct Cassette {
    pub recorder: Recorder,
    /// The image that the tape was read from or last saved to, if any.
    path: Option<PathBuf>,
    autosave: Autosave,
}

impl Cassette {
    /// Returns whether a file is a tape image, according to its name.
    pub fn is_image(path: &Path) -> bool {
        let extension = path.extension().and_then(|extension| extension.to_str());
        extension.is_some_and(|extension| EXTENSIONS.contains(&extension.to_lowercase().as_str()))
    }

    /// Puts the tape of an image in the recorder, at its beginning.
    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let tape = std::fs::read(path).map_err(|error| error.to_string()).and_then(|image| {
            if image.starts_with(T88_HEADER) {
                Tape::from_t88(&image).map_err(|error| error.to_string())
            } else if image.starts_with(WAV_HEADER) {
                Tape::from_wav(&image).map_err(|error| error.to_string())
            } else {
                Ok(Tape::from_cmt(&image))
            }
        });
        let tape = tape.map_err(|error| format!("{} cannot be used: {error}.", path.display()))?;
        self.recorder = Recorder::new(tape);
        self.path = Some(path.into());
        self.autosave = Autosave::default();

        Ok(())
    }

    /// Returns whether a file has the given extension.
    fn has_extension(path: &Path, extension: &str) -> bool {
        path.extension().is_some_and(|other| other.eq_ignore_ascii_case(extension))
    }

    /// Saves the tape as a CMT image or a WAV recording if the file has that extension, and as a T88 image otherwise.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let tape = self.recorder.tape();
        let image = if Self::has_extension(path, "cmt") {
            tape.to_cmt()
        } else if Self::has_extension(path, "wav") {
            tape.to_wav(SAMPLE_RATE)
        } else {
            tape.to_t88()
        };
        autosave::write(path, &image)?;
        self.path = Some(path.into());
        self.recorder.clear_modified();
        self.autosave.set_saved(true);

        Ok(())
    }

    /// Saves what was recorded on the tape to its image once recording has paused, or at once if `is_urgent`. A WAV
    /// recording is left alone, as saving it would replace the whole of its signal.
    pub fn save_changes(&mut self, is_urgent: bool) -> Result<(), String> {
        let Some(path) = self.path.clone().filter(|path| !Self::has_extension(path, "wav")) else {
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
        self.recorder.is_modified() || self.autosave.has_changes()
    }

    /// Replaces the tape with a blank one, which has no length until something is recorded on it.
    pub fn eject(&mut self) {
        *self = Self::default();
    }

    /// Returns the name of the tape.
    pub fn name(&self) -> String {
        let name = self.path.as_ref().and_then(|path| path.file_name());
        name.map_or("Blank tape".to_string(), |name| name.to_string_lossy().into_owned())
    }

    /// Returns the position of the tape and its duration, in seconds.
    pub fn times(&self) -> (f64, f64) {
        let seconds = |time: u64| time as f64 / f64::from(Tape::RATE);
        (seconds(self.recorder.position()), seconds(self.recorder.tape().duration()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::tape::Mode;

    /// A tape that is recorded and saved in either format is found again when the image is opened.
    #[test]
    fn images() {
        let directory = tempfile::tempdir().unwrap();
        let mut cassette = Cassette::default();
        assert_eq!("Blank tape", cassette.name());
        let program =
            [&[0xD3; 10][..], b"name\0\0", &[0x2B, 0xC0, 0x0A, 0x00, 0x91, 0x00], &[0; 11]];
        cassette.recorder = Recorder::new(Tape::from_cmt(&program.concat()));

        for name in ["tape.t88", "tape.CMT", "tape.wav"] {
            let path = directory.path().join(name);
            assert!(Cassette::is_image(&path));
            cassette.save(&path).unwrap();
            let mut other = Cassette::default();
            other.recorder.set_mode(Mode::Play);
            other.open(&path).unwrap();
            assert_eq!(name, other.name());
            assert_eq!(program.concat(), other.recorder.tape().to_cmt());
            assert_eq!(Mode::Stop, other.recorder.mode());
            let (position, duration) = other.times();
            assert_eq!(0.0, position);
            assert!((4.0..6.0).contains(&duration), "{duration}");
        }
        assert!(!Cassette::is_image(Path::new("n80.rom")));

        cassette.eject();
        assert_eq!(0.0, cassette.times().1);
    }

    /// Changes made to a tape are saved to its image, except to that of a WAV recording.
    #[test]
    fn changes() {
        let directory = tempfile::tempdir().unwrap();
        for (name, is_saved) in [("tape.t88", true), ("tape.cmt", true), ("tape.wav", false)] {
            let path = directory.path().join(name);
            let recorder = Recorder::new(Tape::from_cmt(&[0xD3; 10]));
            let mut cassette = Cassette { recorder, ..Cassette::default() };
            cassette.save(&path).unwrap();
            assert!(!cassette.has_changes());

            // Another tape is recorded over it.
            let other = Tape::from_cmt(&[0x5A; 20]);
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
            assert_eq!([expected; 10], cassette.recorder.tape().to_cmt()[..10]);
        }
    }
}

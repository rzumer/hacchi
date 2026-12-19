//! The cassette recorder, and the tape images that it opens and saves.

use hacchi::tape::{Recorder, Tape};
use std::path::{Path, PathBuf};

/// The header of a T88 image, which tells it apart from a CMT image.
const T88_HEADER: &[u8] = b"PC-8801 Tape Image(T88)";
/// The extensions of the tape images that can be opened.
pub const EXTENSIONS: [&str; 2] = ["t88", "cmt"];

/// A cassette recorder and the name of its tape.
#[derive(Default)]
pub struct Cassette {
    pub recorder: Recorder,
    /// The image that the tape was read from or last saved to, if any.
    path: Option<PathBuf>,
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
            } else {
                Ok(Tape::from_cmt(&image))
            }
        });
        let tape = tape.map_err(|error| format!("{} cannot be used: {error}.", path.display()))?;
        self.recorder = Recorder::new(tape);
        self.path = Some(path.into());

        Ok(())
    }

    /// Saves the tape as an image, which is a CMT image if its name says so, and a T88 image otherwise.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let is_cmt =
            path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("cmt"));
        let tape = self.recorder.tape();
        let image = if is_cmt { tape.to_cmt() } else { tape.to_t88() };
        std::fs::write(path, image)
            .map_err(|error| format!("{} cannot be written: {error}.", path.display()))?;
        self.path = Some(path.into());

        Ok(())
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

        for name in ["tape.t88", "tape.CMT"] {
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
}

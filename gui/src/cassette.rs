//! The cassette recorder, and the tape images and recordings that it opens and saves.

use crate::autosave::Autosave;
use crate::files;
use hacchi::tape::{Mode, Recorder, Recording, Tape, NORMAL_LOAD_LEVEL};
use std::path::{Path, PathBuf};

/// The extensions of the tape images and recordings that can be opened.
pub const EXTENSIONS: [&str; 3] = ["t88", "cmt", "wav"];
/// The number of samples per second of the recordings that are saved.
const SAMPLE_RATE: u32 = 44_100;

/// A cassette recorder and the name of its tape.
pub struct Cassette {
    pub recorder: Recorder,
    /// The load level, up to [`hacchi::tape::MAX_LOAD_LEVEL`]. [`Self::apply_load_level`] makes a change take effect.
    pub load_level: u8,
    /// The image that the tape was read from or last saved to, if any.
    path: Option<PathBuf>,
    /// The audio of that image if it is a WAV recording, and the position up to which it was heard, in units of
    /// [`Tape::RATE`].
    recording: Option<Recording>,
    heard_position: f64,
    autosave: Autosave,
}

impl Default for Cassette {
    fn default() -> Self {
        Self {
            recorder: Recorder::default(),
            load_level: NORMAL_LOAD_LEVEL,
            path: None,
            recording: None,
            heard_position: 0.0,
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
        let (tape, recording) = files::read(path, |image| {
            if let Ok(recording) = Recording::from_wav(image) {
                return Ok((recording.tape(NORMAL_LOAD_LEVEL), Some(recording)));
            }
            Tape::from_file(image).map(|tape| (tape, None)).map_err(|error| error.to_string())
        })?;
        *self = Self {
            recorder: Recorder::new(tape),
            path: Some(path.into()),
            recording,
            ..Self::default()
        };

        Ok(())
    }

    /// Returns whether the load level can be changed. Only WAV files hold the analog signal of the tape, and reading one
    /// again would undo what was recorded over it.
    pub fn is_load_level_adjustable(&self) -> bool {
        self.recording.is_some() && !self.has_changes()
    }

    /// Reads the WAV recording again at the current load level. The tape stays at its position.
    pub fn apply_load_level(&mut self) {
        let Some(recording) = &self.recording else {
            return;
        };
        let (mode, position) = (self.recorder.mode(), self.recorder.position());
        self.recorder = Recorder::new(recording.tape(self.load_level));
        self.recorder.set_mode(Mode::Play);
        self.recorder.advance(position, true, false);
        self.recorder.set_mode(mode);
    }

    /// Returns the sound of the WAV recording that the tape was read from while it plays from the given position. There
    /// is none for the other formats, nor once something was recorded over it. `motion` is the part of the duration of
    /// each sample during which the tape moved.
    pub fn play_recording(
        &mut self,
        position: u64,
        motion: &[f32],
        sample_rate: u32,
    ) -> Option<Vec<f32>> {
        /// The amplitude of the tones, which is that of a digital signal of 0 and 1.
        const TONE_AMPLITUDE: f64 = 0.5;

        let recording = self.recording.as_ref().filter(|_| !self.has_changes())?;
        let period = f64::from(Tape::RATE) / f64::from(sample_rate);
        // The last sample ended up to a period before this position. The sound goes on from there, unless the tape was
        // rewound or replaced.
        if (self.heard_position - position as f64).abs() > 2.0 * period {
            self.heard_position = position as f64;
        }
        let samples = motion.iter().map(|motion| {
            if *motion == 0.0 {
                return 0.0;
            }
            self.heard_position += f64::from(*motion) * period;
            // Clicks can be over 10 times as loud as the tones.
            let sample = TONE_AMPLITUDE * recording.amplitude(self.heard_position);
            sample.clamp(-1.0, 1.0) as f32
        });
        Some(samples.collect())
    }

    /// Saves the tape as a CMT image or a WAV recording if the file has that extension, and as a T88 image otherwise.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let tape = self.recorder.tape();
        let image = if files::has_extension(path, "cmt") {
            tape.to_cmt()
        } else if files::has_extension(path, "wav") {
            tape.to_wav(SAMPLE_RATE)
        } else {
            tape.to_t88()
        };
        files::write(path, &image)?;
        self.path = Some(path.into());
        self.recording = Recording::from_wav(&image).ok();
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
    use hacchi::tape::MAX_LOAD_LEVEL;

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

    /// The load level of a recording can be changed while it plays, until something is recorded over it.
    #[test]
    fn load_level() {
        let directory = tempfile::tempdir().unwrap();
        let mut cassette = Cassette::default();
        cassette.recorder = Recorder::new(Tape::from_cmt(&[0xD3; 10]));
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
            cassette.apply_load_level();
            assert_eq!(bytes, cassette.recorder.tape().to_cmt().len());
            assert_eq!(Mode::Play, cassette.recorder.mode());
            assert_eq!(u64::from(Tape::RATE), cassette.recorder.position());
        }

        cassette.recorder.set_mode(Mode::Record);
        cassette.recorder.advance(u64::from(Tape::RATE), true, false);
        assert!(!cassette.is_load_level_adjustable());
    }

    /// The sound of a WAV recording is its audio at the position of the tape, without gaps between calls. It is silent
    /// while the tape does not move.
    #[test]
    fn recording_sound() {
        const RATE: u32 = 48_000;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tape.wav");
        // A tone of 100 Hz at a tenth of the range, for a second.
        let specification = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let tone = |time: f64| (std::f64::consts::TAU * 100.0 * time).sin();
        let mut writer = hound::WavWriter::create(&path, specification).unwrap();
        for index in 0..8000 {
            writer.write_sample(0.1 * tone(f64::from(index) / 8000.0) as f32).unwrap();
        }
        writer.finalize().unwrap();

        let mut cassette = Cassette::default();
        assert_eq!(None, cassette.play_recording(0, &[1.0], RATE));
        cassette.open(&path).unwrap();
        cassette.recorder.set_mode(Mode::Play);
        let units = u64::from(Tape::RATE) / 1000;
        for _ in 0..2 {
            // The tape moves for 20 ms at a time, whose first samples also last for a part of the previous ones.
            let mut heard = 0;
            for step in 1..=10 {
                let position = cassette.recorder.position();
                cassette.recorder.advance(20 * units, true, false);
                let count = 960 * step - step % 2 - heard;
                let samples = cassette.play_recording(position, &vec![1.0; count], RATE).unwrap();
                for sample in samples {
                    heard += 1;
                    let expected = 0.5 * tone(heard as f64 / f64::from(RATE)) as f32;
                    assert!((sample - expected).abs() < 0.001, "{sample} {expected}");
                }
            }
            let position = cassette.recorder.position();
            assert_eq!(Some(vec![0.0; 3]), cassette.play_recording(position, &[0.0; 3], RATE));
            cassette.recorder.rewind();
            cassette.recorder.set_mode(Mode::Play);
        }

        cassette.recorder.set_mode(Mode::Record);
        cassette.recorder.advance(units, true, true);
        assert_eq!(None, cassette.play_recording(0, &[1.0], RATE));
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

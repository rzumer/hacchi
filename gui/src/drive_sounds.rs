//! The sounds of the disk drives, which are played from recordings.
//!
//! They come from jsbeeb, a BBC Micro emulator (github.com/mattgodbolt/jsbeeb). Their license is not that of this
//! program, so they stay in separate files, which are read when it starts.

use crate::files;
use hacchi::clock::SECOND;
use hacchi::disk_unit::{Pc8031, StepPulse, MAX_DRIVES};
use hound::WavReader;
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::iter;
use std::path::{Path, PathBuf};

/// The recordings of a drive, at the sample rate of the host.
pub struct Recordings {
    sample_rate: f64,
    /// The motor as it starts, as it runs, which is repeated, and as it stops.
    motor_start: Vec<f32>,
    motor_run: Vec<f32>,
    motor_stop: Vec<f32>,
    /// The head as it moves towards the center of the disk, then away from it.
    inward: Seek,
    outward: Seek,
}

/// The recording of a seek, cut into its steps, and into the sound of the head as it settles after the last one.
struct Seek {
    steps: Vec<Vec<f32>>,
    settling: Vec<f32>,
}

impl Recordings {
    /// The time in which a sound that is cut fades in or out, in seconds.
    const FADE: f64 = 0.002;
    /// What the recordings are multiplied by. Their steps are then about as loud as the speaker of the machine.
    const GAIN: f32 = 3.0;
    /// The number of steps in the recording of a seek, and the time between them in seconds. Each one begins with a
    /// quiet part, the first one after 5 ms (`src/ddnoise.js` in jsbeeb).
    const STEPS: usize = 35;
    const STEP_INTERVAL: f64 = 0.03;
    const FIRST_STEP_TIME: f64 = 0.005;

    /// Returns the folder of the recordings, if there is one. It is next to the program, or else in its sources.
    pub fn folder() -> Option<PathBuf> {
        let program = std::env::current_exe().unwrap_or_default();
        let sources = Path::new(env!("CARGO_MANIFEST_DIR"));
        let folders = [program.with_file_name("drive-sounds"), sources.join("drive-sounds")];
        folders.into_iter().find(|folder| folder.is_dir())
    }

    /// Reads the recordings in a folder for the given sample rate. Returns a message for the user if one of them is
    /// missing or cannot be used.
    pub fn open(folder: &Path, sample_rate: u32) -> Result<Self, String> {
        let read = |name| files::read(&folder.join(name), |file| read_wav(file, sample_rate));
        let read_seek = |name| {
            files::read(&folder.join(name), |file| {
                Self::cut_seek(&read_wav(file, sample_rate)?, f64::from(sample_rate))
            })
        };
        let mut recordings = Self {
            sample_rate: sample_rate.into(),
            motor_start: read("motor-start.wav")?,
            motor_run: read("motor-run.wav")?,
            motor_stop: read("motor-stop.wav")?,
            inward: read_seek("seek-inward.wav")?,
            outward: read_seek("seek-outward.wav")?,
        };
        let fade = (Self::FADE * recordings.sample_rate) as usize;
        fade_in(&mut recordings.motor_start, fade);
        fade_in(&mut recordings.motor_stop, fade);
        fade_out(&mut recordings.motor_stop, fade);
        Ok(recordings)
    }

    /// Cuts the recording of a seek into sounds that overlap for the duration of their fades.
    fn cut_seek(seek: &[f32], sample_rate: f64) -> Result<Seek, String> {
        let fade = (Self::FADE * sample_rate) as usize;
        let start = |step: usize| {
            ((Self::FIRST_STEP_TIME + step as f64 * Self::STEP_INTERVAL) * sample_rate) as usize
        };
        let cut = |start: usize, end: usize| {
            let mut sound = seek[start - fade..end].to_vec();
            fade_in(&mut sound, fade);
            fade_out(&mut sound, fade);
            sound
        };
        if seek.len() <= start(Self::STEPS) {
            return Err("it is too short".to_string());
        }
        Ok(Seek {
            steps: (0..Self::STEPS).map(|step| cut(start(step), start(step + 1))).collect(),
            settling: cut(start(Self::STEPS), seek.len()),
        })
    }

    fn seek(&self, is_inward: bool) -> &Seek {
        if is_inward {
            &self.inward
        } else {
            &self.outward
        }
    }
}

/// The sounds of the drives of a disk unit.
pub struct DriveSounds {
    recordings: Recordings,
    drives: [Playback; MAX_DRIVES],
}

impl DriveSounds {
    pub fn new(recordings: Recordings) -> Self {
        Self { recordings, drives: Default::default() }
    }

    /// Adds the sounds of the drives to the samples. The times of the step pulses are relative to the first sample.
    pub fn add(
        &mut self,
        unit: &mut Pc8031,
        pulses: &[StepPulse],
        volume: f32,
        samples: &mut [f32],
    ) {
        for (index, playback) in self.drives.iter_mut().enumerate() {
            let Some(drive) = unit.drive(index) else { break };
            let pulses = pulses.iter().filter(|pulse| pulse.drive == index);
            playback.add(&self.recordings, drive.is_motor_on(), pulses, volume, samples);
        }
    }
}

/// What is played for a drive, which goes on from one group of samples to the next.
#[derive(Default)]
struct Playback {
    is_motor_on: bool,
    /// The next samples of the motor.
    motor: VecDeque<f32>,
    /// What the other sounds that have begun add to the next samples.
    others: Vec<f32>,
    last_step: Option<Step>,
}

/// A step of the head that has yet to end.
struct Step {
    is_inward: bool,
    /// The index of its recording.
    index: usize,
    /// The number of samples until the head settles, unless there is another step before.
    time_left: usize,
}

impl Playback {
    /// The first step that is played again in a seek with more steps than its recording. Those before it start the head
    /// from rest.
    const REPEATED_STEP: usize = 5;

    /// Adds the sounds of the drive to the samples. The times of its step pulses are relative to the first sample.
    fn add<'a>(
        &mut self,
        recordings: &Recordings,
        is_motor_on: bool,
        pulses: impl Iterator<Item = &'a StepPulse>,
        volume: f32,
        samples: &mut [f32],
    ) {
        self.play_motor(recordings, is_motor_on, samples.len());
        for pulse in pulses {
            let time = pulse.time as f64 / SECOND as f64 * recordings.sample_rate;
            let start = (time.round() as usize).min(samples.len());
            self.play_step(recordings, pulse.is_inward, start);
        }
        if let Some(step) = self.last_step.take_if(|step| step.time_left < samples.len()) {
            mix(&mut self.others, step.time_left, &recordings.seek(step.is_inward).settling);
        }
        if let Some(step) = &mut self.last_step {
            step.time_left -= samples.len();
        }

        let count = samples.len().min(self.motor.len());
        let motor = self.motor.drain(..count).chain(iter::repeat(0.0));
        let count = samples.len().min(self.others.len());
        let others = self.others.drain(..count).chain(iter::repeat(0.0));
        for ((sample, motor), other) in samples.iter_mut().zip(motor).zip(others) {
            *sample += volume * Recordings::GAIN * (motor + other);
        }
    }

    /// Prepares at least the given number of samples of the motor, if it runs.
    fn play_motor(&mut self, recordings: &Recordings, is_on: bool, count: usize) {
        let fade = (Recordings::FADE * recordings.sample_rate) as usize;
        if is_on != self.is_motor_on {
            self.is_motor_on = is_on;
            // What was heard until now fades out.
            let mut last: Vec<_> = self.motor.drain(..).take(fade).collect();
            fade_out(&mut last, fade);
            mix(&mut self.others, 0, &last);
            self.motor.extend(if is_on { &recordings.motor_start } else { &recordings.motor_stop });
        }
        while is_on && self.motor.len() < count + fade {
            self.motor.extend(&recordings.motor_run);
        }
    }

    /// Plays a step from the given sample on. It is the next one of the seek if the last one has not ended.
    fn play_step(&mut self, recordings: &Recordings, is_inward: bool, start: usize) {
        let mut index = 0;
        if let Some(last) = self.last_step.take() {
            if last.time_left < start {
                mix(&mut self.others, last.time_left, &recordings.seek(last.is_inward).settling);
            } else if last.is_inward == is_inward {
                index = last.index + 1;
            }
        }
        if index == Recordings::STEPS {
            index = Self::REPEATED_STEP;
        }
        mix(&mut self.others, start, &recordings.seek(is_inward).steps[index]);
        let interval = (Recordings::STEP_INTERVAL * recordings.sample_rate) as usize;
        self.last_step = Some(Step { is_inward, index, time_left: start + interval });
    }
}

/// Adds a sound to samples from the given one on, and extends them if it is longer.
fn mix(samples: &mut Vec<f32>, start: usize, sound: &[f32]) {
    samples.resize(samples.len().max(start + sound.len()), 0.0);
    for (sample, other) in samples[start..].iter_mut().zip(sound) {
        *sample += other;
    }
}

/// Fades in the given number of samples at the beginning of a sound.
fn fade_in(sound: &mut [f32], count: usize) {
    for (index, sample) in sound.iter_mut().take(count).enumerate() {
        *sample *= index as f32 / count as f32;
    }
}

/// Fades out the given number of samples at the end of a sound.
fn fade_out(sound: &mut [f32], count: usize) {
    for (index, sample) in sound.iter_mut().rev().take(count).enumerate() {
        *sample *= index as f32 / count as f32;
    }
}

/// Returns the sound of a WAV file, which has a single channel of 16-bit samples, at the given sample rate.
fn read_wav(file: &[u8], sample_rate: u32) -> Result<Vec<f32>, String> {
    let reader = WavReader::new(file).map_err(|error| error.to_string())?;
    let factor = f64::from(sample_rate) / f64::from(reader.spec().sample_rate);
    let samples = reader.into_samples::<i16>().map(|sample| Ok(f32::from(sample?) / 32768.0));
    let samples: Result<Vec<_>, hound::Error> = samples.collect();
    let samples = samples.map_err(|error| error.to_string())?;
    if samples.is_empty() {
        return Err("it has no sound".to_string());
    }
    Ok(resample(&samples, factor))
}

/// Changes the number of samples of a sound by the given factor. Each new sample is interpolated from those around it
/// with a low-pass filter, which is a sinc function in a Hann window.
fn resample(samples: &[f32], factor: f64) -> Vec<f32> {
    /// The number of zeros of the sinc function on each side.
    const ZEROS: f32 = 16.0;

    // The filter removes the frequencies that the lower of the two sample rates cannot have.
    let cutoff = factor.min(1.0) as f32;
    let radius = (ZEROS / cutoff) as usize;
    let count = (samples.len() as f64 * factor) as usize;
    let sample_at = |index: usize| {
        let position = index as f64 / factor;
        let first = (position as usize).saturating_sub(radius);
        let last = (position as usize + radius).min(samples.len() - 1);
        (first..=last)
            .map(|index| {
                let x = PI * cutoff * (index as f64 - position) as f32;
                let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
                let window = 0.5 + 0.5 * (x / ZEROS).clamp(-PI, PI).cos();
                cutoff * samples[index] * sinc * window
            })
            .sum()
    };
    (0..count).map(sample_at).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::clock::MILLISECOND;
    use hound::{SampleFormat, WavSpec, WavWriter};
    use tempfile::tempdir;

    const SAMPLE_RATE: u32 = 10_000;

    /// Returns recordings that are easy to recognize. The motor alternates between two opposite levels, which are 0.1
    /// as it starts, 0.2 as it runs and 0.3 as it stops, for 100 ms, 20 ms and 50 ms. Each step of the head has two
    /// opposite samples 10 ms after its beginning. Their level is 0.01 for the first step, and increases by as much
    /// with each step. It is 0.32 as the head settles.
    fn test_recordings() -> Recordings {
        let motor = |level: f32, count| [level, -level].into_iter().cycle().take(count).collect();
        let mut seek = vec![0.0; 11_000];
        for step in 0..=Recordings::STEPS {
            let level = if step == Recordings::STEPS { 0.32 } else { 0.01 * (step + 1) as f32 };
            seek[150 + 300 * step..][..2].copy_from_slice(&[level, -level]);
        }
        let files: [(&str, Vec<f32>); 5] = [
            ("motor-start.wav", motor(0.1, 1000)),
            ("motor-run.wav", motor(0.2, 200)),
            ("motor-stop.wav", motor(0.3, 500)),
            ("seek-inward.wav", seek.clone()),
            ("seek-outward.wav", seek),
        ];
        let folder = tempdir().unwrap();
        for (name, samples) in files {
            let spec = WavSpec {
                channels: 1,
                sample_rate: SAMPLE_RATE,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            };
            let mut writer = WavWriter::create(folder.path().join(name), spec).unwrap();
            for sample in samples {
                writer.write_sample((sample * 32768.0) as i16).unwrap();
            }
            writer.finalize().unwrap();
        }
        Recordings::open(folder.path(), SAMPLE_RATE).unwrap()
    }

    /// Returns the sound of a drive for the given number of milliseconds, with its motor off, as it receives step
    /// pulses at the given times in milliseconds. The samples are made in groups of the given number of milliseconds.
    fn play_steps(
        recordings: &Recordings,
        times: &[(u64, bool)],
        duration: u64,
        group: u64,
    ) -> Vec<f32> {
        let mut sounds = Playback::default();
        let mut samples = Vec::new();
        for start in (0..duration).step_by(group as usize) {
            let pulses: Vec<_> = times
                .iter()
                .filter(|(time, _)| (start..start + group).contains(time))
                .map(|&(time, is_inward)| StepPulse {
                    drive: 0,
                    is_inward,
                    time: (time - start) * MILLISECOND,
                })
                .collect();
            let mut part = vec![0.0; (group * 10) as usize];
            sounds.add(recordings, false, pulses.iter(), 1.0, &mut part);
            samples.extend(part);
        }
        samples
    }

    /// The recordings that come with the program can be used, and the user is told if one of them is missing.
    #[test]
    fn files() {
        let included = Recordings::folder().unwrap();
        assert!(Recordings::open(&included, 48_000).is_ok());

        let folder = tempdir().unwrap();
        for name in ["motor-start.wav", "motor-run.wav", "motor-stop.wav", "seek-inward.wav"] {
            std::fs::copy(included.join(name), folder.path().join(name)).unwrap();
        }
        let error = Recordings::open(folder.path(), 48_000).err().unwrap();
        assert!(error.contains("seek-outward.wav cannot be used"), "{error}");
    }

    /// The steps of a seek are heard when the drive receives them, and the head settles after the last one. The sound
    /// does not depend on how its samples are grouped.
    #[test]
    fn seeks() {
        let recordings = test_recordings();
        // Returns the time and the recording of each sound, where the last one is the settling of the head.
        let play = |times: &[(u64, bool)]| {
            let samples = play_steps(&recordings, times, 2000, 2000);
            assert!(samples == play_steps(&recordings, times, 2000, 8));
            let sounds: Vec<_> = samples
                .iter()
                .enumerate()
                .filter(|(_, sample)| **sample > 0.001)
                .map(|(index, sample)| {
                    (index as u64 / 10, (sample / Recordings::GAIN * 100.0).round() as usize - 1)
                })
                .collect();
            sounds
        };

        // The sound of a step is 12 ms after its pulse, as it fades in for 2 ms before its beginning.
        let seek: Vec<_> = (0..40).map(|step| (27 * step, true)).collect();
        let mut expected: Vec<_> = (0..40).map(|step| (27 * step + 12, step as usize)).collect();
        for (index, (_, step)) in expected[35..].iter_mut().enumerate() {
            *step = 5 + index;
        }
        expected.push((27 * 39 + 30 + 12, 31));
        assert_eq!(expected, play(&seek));

        // The head settles between two steps that are far apart, and starts again when it turns back.
        let steps = [(0, true), (100, true), (120, false), (140, false)];
        let expected = [(12, 0), (42, 31), (112, 0), (132, 0), (152, 1), (182, 31)];
        assert_eq!(expected.as_slice(), play(&steps));
    }

    /// The motor is heard as it starts, for as long as it runs, and as it stops, even if it had not finished starting.
    #[test]
    fn motor() {
        let recordings = test_recordings();
        for (run_time, ends) in [(250, [(50, 0.1), (240, 0.2)]), (50, [(20, 0.1), (40, 0.1)])] {
            let mut sounds = Playback::default();
            let mut samples = vec![];
            for time in (0..400).step_by(10) {
                let mut part = vec![0.0; 100];
                let is_on = time < run_time;
                sounds.add(&recordings, is_on, iter::empty(), 1.0, &mut part);
                samples.extend(part);
            }
            let stop = [(run_time + 25, 0.3), (run_time + 60, 0.0)];
            for (time, level) in ends.into_iter().chain(stop) {
                let sample = samples[time * 10].abs() / Recordings::GAIN;
                assert!((sample - level).abs() < 0.001, "{time} ms: {sample} instead of {level}");
            }
            let peak = samples.iter().fold(0.0, |peak: f32, sample| peak.max(sample.abs()));
            assert!(peak < 0.301 * Recordings::GAIN, "{peak}");
        }
    }

    /// A tone has the same frequency and the same level at another sample rate, unless that rate is too low for it.
    #[test]
    fn sample_rates() {
        let sine = |frequency: f32, sample_rate: f32| -> Vec<f32> {
            (0..2000)
                .map(|index| (2.0 * PI * frequency * index as f32 / sample_rate).sin())
                .collect()
        };
        for (sample_rate, frequency, level) in
            [(48_000.0, 1000.0, 1.0), (22_050.0, 9000.0, 1.0), (22_050.0, 15_000.0, 0.0)]
        {
            let samples = resample(&sine(frequency, 44_100.0), f64::from(sample_rate) / 44_100.0);
            let expected = sine(frequency, sample_rate);
            for index in 100..800 {
                let difference = samples[index] - level * expected[index];
                assert!(difference.abs() < 0.01, "{frequency} Hz: {difference}");
            }
        }
    }
}

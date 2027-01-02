//! An emulator of a speaker, such as that of the NEC PC-8001, which a digital signal turns on and off.

use crate::clock::{Duration, SECOND};
use std::collections::VecDeque;

/// The rate of the audio samples of the machines in Hz, until [`Speaker::set_sample_rate`] changes it.
pub const SAMPLE_RATE: u64 = 48_000;

/// A speaker, which turns its input into audio samples for the host to play. Its input is the sum of one or more
/// channels, such as the voices of a sound generator. Their levels can change at any time, and are 0 or 1 for digital
/// signals.
///
/// The sample of a channel is the average of its level for the duration of the sample. Averaging the input reduces the
/// aliasing that reading it once per sample would cause, and does not model the speaker itself.
///
/// The frequency response of a real speaker is not emulated. In particular, a speaker does not reproduce the DC
/// component of its input, which is left for whoever plays the samples to remove.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Speaker {
    sample_rate: u64,
    channels: Vec<Channel>,
}

#[derive(Clone, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Channel {
    /// The position within the current sample, as a fraction of [`SECOND`].
    phase: u64,
    /// The time since the current sample began, and the integral of the level over this time.
    time: Duration,
    integral: f64,
    samples: VecDeque<f32>,
}

impl Speaker {
    /// The longest duration of sound that the speaker holds for [`Self::take_samples`], in seconds. Once it is reached,
    /// the oldest sample is discarded for every new one.
    const MAX_DURATION: u64 = 1;

    /// Returns a speaker with the given number of channels, which produces samples at `sample_rate`, in Hz.
    ///
    /// # Panics
    ///
    /// Panics if the sample rate is 0, or higher than the frequency of the global clock.
    pub fn new(sample_rate: u64, channels: usize) -> Self {
        assert!(sample_rate > 0 && sample_rate <= SECOND, "invalid sample rate {sample_rate}");
        Self { sample_rate, channels: vec![Channel::default(); channels] }
    }

    /// Changes the rate of the samples, and discards those that were not taken.
    ///
    /// # Panics
    ///
    /// Panics if the sample rate is 0, or higher than the frequency of the global clock.
    pub fn set_sample_rate(&mut self, sample_rate: u64) {
        *self = Self::new(sample_rate, self.channels.len());
    }

    /// Drives a channel, numbered from 0, at a constant level for the given time.
    pub fn drive(&mut self, channel: usize, level: impl Into<f32>, mut duration: Duration) {
        let level = f64::from(level.into());
        let channel = &mut self.channels[channel];
        while duration > 0 {
            // Go up to the end of the current sample at most.
            let remaining = (SECOND - channel.phase).div_ceil(self.sample_rate);
            let elapsed = remaining.min(duration);
            duration -= elapsed;
            channel.time += elapsed;
            channel.integral += level * elapsed as f64;
            channel.phase += elapsed * self.sample_rate;

            if channel.phase >= SECOND {
                channel.phase -= SECOND;
                if channel.samples.len() as u64 >= Self::MAX_DURATION * self.sample_rate {
                    channel.samples.pop_front();
                }
                let sample = channel.integral / channel.time as f64;
                channel.samples.push_back(sample as f32);
                channel.time = 0;
                channel.integral = 0.0;
            }
        }
    }

    /// Removes and returns the samples produced since the last call, from the oldest to the newest. Each one is the sum
    /// of the channels, which must all have been driven for the same time. Whoever plays the sound, such as a graphical
    /// interface, is meant to call this regularly.
    pub fn take_samples(&mut self) -> Vec<f32> {
        let mut samples = Vec::new();
        for channel in &mut self.channels {
            samples.resize(channel.samples.len(), 0.0);
            for (sum, sample) in samples.iter_mut().zip(channel.samples.drain(..)) {
                *sum += sample;
            }
        }
        samples
    }

    /// Takes the two inputs of a sound board separately, before they are added for the speaker.
    pub(crate) fn take_pairs(&mut self) -> Vec<[f32; 2]> {
        let [first, second] = self.channels.as_mut_slice() else {
            unreachable!("a sound board has two chips")
        };
        assert_eq!(first.samples.len(), second.samples.len());
        first.samples.drain(..).zip(second.samples.drain(..)).map(|(a, b)| [a, b]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MILLISECOND;

    /// A sample is the average of the input for its duration.
    #[test]
    fn averaging() {
        let mut speaker = Speaker::new(100, 1);
        for input in 0..30 {
            speaker.drive(0, input < 10 || input % 2 == 0 && input < 20, MILLISECOND);
        }
        speaker.drive(0, -0.5_f32, 4 * MILLISECOND);
        speaker.drive(0, 2.0_f32, 6 * MILLISECOND);
        assert_eq!(vec![1.0, 0.5, 0.0, 1.0], speaker.take_samples());
        assert!(speaker.take_samples().is_empty());
    }

    /// The samples are the sum of the channels, whichever is driven first.
    #[test]
    fn channels() {
        let mut speaker = Speaker::new(100, 3);
        speaker.drive(1, true, 25 * MILLISECOND);
        speaker.drive(1, false, 5 * MILLISECOND);
        speaker.drive(2, false, 30 * MILLISECOND);
        speaker.drive(0, false, 10 * MILLISECOND);
        speaker.drive(0, true, 20 * MILLISECOND);
        assert_eq!(vec![1.0, 2.0, 1.5], speaker.take_samples());
        assert!(speaker.take_samples().is_empty());
    }

    /// The number of samples follows the rate, even when their duration is not an integer.
    #[test]
    fn fractional_duration() {
        let mut speaker = Speaker::new(44_100, 1);
        speaker.drive(0, true, 600 * MILLISECOND);
        speaker.drive(0, true, 400 * MILLISECOND);
        assert_eq!(vec![1.0; 44_100], speaker.take_samples());
    }

    /// Only the last second is kept when samples are not taken.
    #[test]
    fn overflow() {
        let mut speaker = Speaker::new(100, 1);
        speaker.drive(0, false, 2 * SECOND);
        speaker.drive(0, true, SECOND);
        assert_eq!(vec![1.0; 100], speaker.take_samples());
    }

    #[test]
    fn paired_samples() {
        let mut speaker = Speaker::new(100, 2);
        for channel in 0..2 {
            speaker.drive(channel, false, SECOND);
            speaker.drive(channel, channel == 0, SECOND + 5 * MILLISECOND);
        }
        assert_eq!(vec![[1.0, 0.0]; 100], speaker.take_pairs());
        assert!(speaker.take_samples().is_empty());
        speaker.drive(0, false, 5 * MILLISECOND);
        speaker.drive(1, true, 5 * MILLISECOND);
        assert_eq!(vec![[0.5, 0.5]], speaker.take_pairs());
        speaker.drive(0, true, SECOND);
        speaker.set_sample_rate(200);
        assert!(speaker.take_pairs().is_empty());
    }
}

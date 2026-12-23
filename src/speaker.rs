//! An emulator of a speaker that digital signals turn on and off, such as that of the NEC PC-8001.

use crate::clock::{Duration, SECOND};
use std::collections::VecDeque;

/// A speaker, which turns its input into audio samples for the host to play. Its input is the sum of one or more
/// channels, such as the voices of a sound generator, which are each on or off.
///
/// The sample of a channel is the fraction of its duration during which the channel was on, from 0 to 1. This is a
/// matter of sampling, and not of how a speaker behaves: reading the input once per sample would miss the changes in
/// between, and turn them into tones that the signal does not have.
///
/// The response of a real speaker is not emulated. It favors some frequencies over others, and it only reproduces
/// the changes of its input, so removing the constant part of the samples is left to whoever plays them.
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
    /// The time since the current sample began, and how much of it the channel was on for.
    time: Duration,
    active_time: Duration,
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
    pub fn drive(&mut self, channel: usize, is_on: bool, mut duration: Duration) {
        let channel = &mut self.channels[channel];
        while duration > 0 {
            // Go up to the end of the current sample at most.
            let remaining = (SECOND - channel.phase).div_ceil(self.sample_rate);
            let elapsed = remaining.min(duration);
            duration -= elapsed;
            channel.time += elapsed;
            channel.active_time += if is_on { elapsed } else { 0 };
            channel.phase += elapsed * self.sample_rate;

            if channel.phase >= SECOND {
                channel.phase -= SECOND;
                if channel.samples.len() as u64 >= Self::MAX_DURATION * self.sample_rate {
                    channel.samples.pop_front();
                }
                let sample = channel.active_time as f64 / channel.time as f64;
                channel.samples.push_back(sample as f32);
                channel.time = 0;
                channel.active_time = 0;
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
        assert_eq!(vec![1.0, 0.5, 0.0], speaker.take_samples());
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
}

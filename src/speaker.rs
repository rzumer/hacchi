//! An emulator of a speaker that a digital signal turns on and off, such as that of the NEC PC-8001.

use crate::clock::{Duration, SECOND};
use std::collections::VecDeque;

/// A speaker, which turns its input into audio samples for the host to play.
///
/// Each sample is the fraction of its duration during which the speaker was on, from 0 to 1. This is a matter of
/// sampling, and not of how a speaker behaves: reading the input once per sample would miss the changes in between, and
/// turn them into tones that the signal does not have.
///
/// The response of a real speaker is not emulated. It favors some frequencies over others, and it only reproduces
/// the changes of its input, so removing the constant part of the samples is left to whoever plays them.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Speaker {
    sample_rate: u64,
    /// The position within the current sample, as a fraction of [`SECOND`].
    phase: u64,
    /// The time since the current sample began, and how much of it the speaker was on for.
    time: Duration,
    active_time: Duration,
    samples: VecDeque<f32>,
}

impl Speaker {
    /// The longest duration of sound that the speaker holds for [`Self::take_samples`], in seconds. Once it is reached,
    /// the oldest sample is discarded for every new one.
    const MAX_DURATION: u64 = 1;

    /// Returns a speaker which produces samples at `sample_rate`, in Hz.
    ///
    /// # Panics
    ///
    /// Panics if the sample rate is 0, or higher than the frequency of the global clock.
    pub fn new(sample_rate: u64) -> Self {
        assert!(sample_rate > 0 && sample_rate <= SECOND, "invalid sample rate {sample_rate}");
        Self { sample_rate, phase: 0, time: 0, active_time: 0, samples: VecDeque::new() }
    }

    /// Changes the rate of the samples, and discards those that were not taken.
    ///
    /// # Panics
    ///
    /// Panics if the sample rate is 0, or higher than the frequency of the global clock.
    pub fn set_sample_rate(&mut self, sample_rate: u64) {
        *self = Self::new(sample_rate);
    }

    /// Drives the input at a constant level for the given time.
    pub fn drive(&mut self, is_on: bool, mut duration: Duration) {
        while duration > 0 {
            // Go up to the end of the current sample at most.
            let remaining = (SECOND - self.phase).div_ceil(self.sample_rate);
            let elapsed = remaining.min(duration);
            duration -= elapsed;
            self.time += elapsed;
            self.active_time += if is_on { elapsed } else { 0 };
            self.phase += elapsed * self.sample_rate;

            if self.phase >= SECOND {
                self.phase -= SECOND;
                if self.samples.len() as u64 >= Self::MAX_DURATION * self.sample_rate {
                    self.samples.pop_front();
                }
                self.samples.push_back((self.active_time as f64 / self.time as f64) as f32);
                self.time = 0;
                self.active_time = 0;
            }
        }
    }

    /// Removes and returns the samples produced since the last call, from the oldest to the newest. Whoever plays
    /// the sound, such as a graphical interface, is meant to call this regularly.
    pub fn take_samples(&mut self) -> Vec<f32> {
        self.samples.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MILLISECOND;

    /// A sample is the average of the input for its duration.
    #[test]
    fn averaging() {
        let mut speaker = Speaker::new(100);
        for input in 0..30 {
            speaker.drive(input < 10 || input % 2 == 0 && input < 20, MILLISECOND);
        }
        assert_eq!(vec![1.0, 0.5, 0.0], speaker.take_samples());
        assert!(speaker.take_samples().is_empty());
    }

    /// The number of samples follows the rate, even when their duration is not an integer.
    #[test]
    fn fractional_duration() {
        let mut speaker = Speaker::new(44_100);
        speaker.drive(true, 600 * MILLISECOND);
        speaker.drive(true, 400 * MILLISECOND);
        assert_eq!(vec![1.0; 44_100], speaker.take_samples());
    }

    /// Only the last second is kept when samples are not taken.
    #[test]
    fn overflow() {
        let mut speaker = Speaker::new(100);
        speaker.drive(false, 2 * SECOND);
        speaker.drive(true, SECOND);
        assert_eq!(vec![1.0; 100], speaker.take_samples());
    }
}

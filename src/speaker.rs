//! An emulator of a speaker that a digital signal turns on and off, such as that of the NEC PC-8001.

use std::collections::VecDeque;

/// A speaker, which turns its input into audio samples for the host to play.
///
/// The input is given at a fixed rate, which is much higher than that of the samples. Each sample is the fraction of its
/// duration during which the speaker was on, from 0 to 1. This is a matter of sampling, and not of how a speaker
/// behaves: reading the input once per sample would miss the changes in between, and turn them into tones that the
/// signal does not have.
///
/// The response of a real speaker is not emulated. It favors some frequencies over others, and it only reproduces
/// the changes of its input, so removing the constant part of the samples is left to whoever plays them.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Speaker {
    input_rate: u64,
    sample_rate: u64,
    /// The position within the current sample, as a fraction of the input rate.
    phase: u64,
    /// The number of inputs received during the current sample, and of those that were on.
    inputs: u64,
    active_inputs: u64,
    samples: VecDeque<f32>,
}

impl Speaker {
    /// The longest duration of sound that the speaker holds for [`Self::take_samples`], in seconds. Once it is reached,
    /// the oldest sample is discarded for every new one.
    const MAX_DURATION: u64 = 1;

    /// Returns a speaker whose input is given at `input_rate`, and which produces samples at `sample_rate`, both in Hz.
    ///
    /// # Panics
    ///
    /// Panics if the sample rate is 0, or higher than the input rate.
    pub fn new(input_rate: u64, sample_rate: u64) -> Self {
        assert!(sample_rate > 0 && sample_rate <= input_rate, "invalid sample rate {sample_rate}");
        Self {
            input_rate,
            sample_rate,
            phase: 0,
            inputs: 0,
            active_inputs: 0,
            samples: VecDeque::new(),
        }
    }

    /// Changes the rate of the samples, and discards those that were not taken.
    ///
    /// # Panics
    ///
    /// Panics if the sample rate is 0, or higher than the input rate.
    pub fn set_sample_rate(&mut self, sample_rate: u64) {
        *self = Self::new(self.input_rate, sample_rate);
    }

    /// Receives the state of the input for a number of periods of the input rate, during which it does not change.
    pub fn drive(&mut self, is_on: bool, mut periods: u64) {
        while periods > 0 {
            // Go up to the end of the current sample at most.
            let remaining = (self.input_rate - self.phase).div_ceil(self.sample_rate);
            let elapsed = remaining.min(periods);
            periods -= elapsed;
            self.inputs += elapsed;
            self.active_inputs += if is_on { elapsed } else { 0 };
            self.phase += elapsed * self.sample_rate;

            if self.phase >= self.input_rate {
                self.phase -= self.input_rate;
                if self.samples.len() as u64 >= Self::MAX_DURATION * self.sample_rate {
                    self.samples.pop_front();
                }
                self.samples.push_back(self.active_inputs as f32 / self.inputs as f32);
                self.inputs = 0;
                self.active_inputs = 0;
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

    /// 10 inputs make a sample, which is their average.
    #[test]
    fn averaging() {
        let mut speaker = Speaker::new(1000, 100);
        for input in 0..30 {
            speaker.drive(input < 10 || input % 2 == 0 && input < 20, 1);
        }
        assert_eq!(vec![1.0, 0.5, 0.0], speaker.take_samples());
        assert!(speaker.take_samples().is_empty());
    }

    /// The number of samples follows the ratio of the rates, even when it is not an integer.
    #[test]
    fn fractional_ratio() {
        let mut speaker = Speaker::new(1000, 441);
        speaker.drive(true, 600);
        speaker.drive(true, 400);
        assert_eq!(vec![1.0; 441], speaker.take_samples());
    }

    /// Only the last second is kept when samples are not taken.
    #[test]
    fn overflow() {
        let mut speaker = Speaker::new(1000, 100);
        speaker.drive(false, 2000);
        speaker.drive(true, 1000);
        assert_eq!(vec![1.0; 100], speaker.take_samples());
    }
}

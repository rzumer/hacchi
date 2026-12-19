//! The sound of the machine, which is played on the default output device of the host.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// The samples that wait to be played.
///
/// The machine makes them a frame at a time, whenever the window is updated, while the host takes them at its own
/// pace. Some are kept in reserve, so that the host does not run out between two updates.
#[derive(Default)]
struct Queue {
    samples: VecDeque<f32>,
    /// Whether the host is being given samples, which only begins once the reserve is full.
    is_playing: bool,
}

impl Queue {
    /// The duration of the reserve, in seconds. It adds as much delay to the sound.
    const RESERVE: f64 = 0.05;
    /// The longest duration that can wait, in seconds. Older samples are dropped beyond that, which happens if the host
    /// takes them more slowly than the machine makes them.
    const MAX_DURATION: f64 = 0.2;

    fn push(&mut self, samples: &[f32], sample_rate: u32) {
        self.samples.extend(samples);
        let max_length = (Self::MAX_DURATION * f64::from(sample_rate)) as usize;
        let excess = self.samples.len().saturating_sub(max_length);
        self.samples.drain(..excess);
        self.is_playing |= self.samples.len() >= (Self::RESERVE * f64::from(sample_rate)) as usize;
    }

    /// Returns the next sample to play, which is silence if there is none.
    fn pop(&mut self) -> f32 {
        let sample = self.samples.pop_front().filter(|_| self.is_playing);
        self.is_playing &= sample.is_some();
        sample.unwrap_or(0.0)
    }
}

/// The output device of the host.
pub struct Audio {
    /// The stream stops when it is dropped.
    _stream: cpal::Stream,
    queue: Arc<Mutex<Queue>>,
    sample_rate: u32,
    /// The last sample of the speaker, and the last one that was played, for the filter that links them.
    last_input: f32,
    last_output: f32,
}

impl Audio {
    /// How much of the range of the host the sound takes up.
    const VOLUME: f32 = 0.5;
    /// The share of the last sample that the next one keeps. See [`Self::play`].
    const DECAY: f32 = 0.995;

    /// Opens the default output device, if there is one that can be used.
    pub fn new() -> Option<Self> {
        let device = cpal::default_host().default_output_device()?;
        let config = device.default_output_config().ok()?;
        let queue = Arc::new(Mutex::new(Queue::default()));
        let stream = match config.sample_format() {
            SampleFormat::F32 => build_stream::<f32>(&device, config.config(), queue.clone()),
            SampleFormat::I16 => build_stream::<i16>(&device, config.config(), queue.clone()),
            SampleFormat::U16 => build_stream::<u16>(&device, config.config(), queue.clone()),
            SampleFormat::I32 => build_stream::<i32>(&device, config.config(), queue.clone()),
            _ => None,
        }?;
        stream.play().ok()?;

        Some(Self {
            _stream: stream,
            queue,
            sample_rate: config.sample_rate(),
            last_input: 0.0,
            last_output: 0.0,
        })
    }

    /// Returns the number of samples that the device plays per second.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Plays samples of the speaker of the machine, which tell how much of the time its input was on, from 0 to 1.
    ///
    /// A speaker only reproduces the changes of its input, whereas these samples stay at 1 for as long as it is on.
    /// Their constant part is removed by a filter that lets them return to 0 over a few milliseconds.
    pub fn play(&mut self, samples: &[f32]) {
        let filtered: Vec<_> = samples
            .iter()
            .map(|sample| {
                self.last_output = sample - self.last_input + Self::DECAY * self.last_output;
                self.last_input = *sample;
                self.last_output * Self::VOLUME
            })
            .collect();
        self.queue.lock().unwrap().push(&filtered, self.sample_rate);
    }
}

/// Returns a stream that plays the samples of a queue on all the channels of a device.
fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    queue: Arc<Mutex<Queue>>,
) -> Option<cpal::Stream> {
    let channels = usize::from(config.channels);
    let play = move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
        let mut queue = queue.lock().unwrap();
        for frame in output.chunks_mut(channels) {
            frame.fill(T::from_sample(queue.pop()));
        }
    };
    // Errors of the device only interrupt the sound, which the machine does not depend on.
    device.build_output_stream(config, play, |_| {}, None).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples are only played once enough of them are waiting, and silence takes over when they run out.
    #[test]
    fn reserve() {
        let mut queue = Queue::default();
        queue.push(&[1.0; 40], 1000);
        assert_eq!(0.0, queue.pop());
        queue.push(&[1.0; 11], 1000);
        let played: Vec<_> = (0..60).map(|_| queue.pop()).collect();
        assert_eq!([vec![1.0; 50], vec![0.0; 10]].concat(), played);

        queue.push(&[1.0; 10], 1000);
        assert_eq!(0.0, queue.pop());
    }

    /// The oldest samples are dropped when too many are waiting.
    #[test]
    fn overflow() {
        let mut queue = Queue::default();
        queue.push(&[1.0; 150], 1000);
        queue.push(&[2.0; 100], 1000);
        let played: Vec<_> = (0..200).map(|_| queue.pop()).collect();
        assert_eq!([vec![1.0; 100], vec![2.0; 100]].concat(), played);
    }
}

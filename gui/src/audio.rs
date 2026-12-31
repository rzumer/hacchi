//! The sound of the machine, which is played on the default output device of the host.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One instant of sound. All queue lengths, cuts and fades count whole frames.
type Frame = [f32; 2];

/// The complete mix for one playback interval.
pub enum Samples {
    Mono(Vec<f32>),
    Stereo(Vec<Frame>),
}

/// The samples that wait to be played.
///
/// The machine makes them a frame at a time, while the host takes them at its own pace. Some are kept in reserve, so
/// that the host does not run out between two frames.
#[derive(Default)]
struct Queue {
    samples: VecDeque<Frame>,
    /// The number of samples for each channel in the last request of the host. As they leave the queue all at once, the
    /// reserve and the maximum durations below are counted on top of them.
    request: usize,
    /// Whether the host is being given samples, which only begins once the reserve is full.
    is_playing: bool,
    /// The tail of the last sound added in turbo mode, which fades out as the next one starts to avoid clicking.
    tail: Vec<Frame>,
    /// Whether the stream that plays the samples is lost. See [`Audio::reopen`].
    is_lost: bool,
}

impl Queue {
    /// The duration of the reserve, in seconds. It delays the sound by as much, but it has to cover a frame of the
    /// machine, which lasts for 16 ms and can be a few milliseconds late.
    const RESERVE: f64 = 0.03;
    /// The longest duration that can wait, in seconds. It is only reached if the host stops taking samples for a while.
    const MAX_DURATION: f64 = 0.07;
    /// How much the speed of the machine changes for each second of sound that exceeds the reserve, or that it lacks.
    /// See [`Self::machine_speed`].
    const SPEED_CORRECTION: f64 = 0.05;
    /// The duration of sound to keep in the queue in turbo mode, in seconds.
    const COMPRESSED_DURATION: f64 = 0.04;
    /// The duration of the fade between two parts of the sound in turbo mode, in seconds.
    const FADE: f64 = 0.003;

    fn push(&mut self, samples: &[Frame], sample_rate: u32) {
        let length = |duration: f64| self.request + (duration * f64::from(sample_rate)) as usize;
        let (reserve, max_length) = (length(Self::RESERVE), length(Self::MAX_DURATION));
        self.samples.extend(samples);
        // The oldest samples are dropped when more of them wait than needed. When the sound starts or turbo mode ends,
        // all those that exceed the reserve are, as the speed of the machine would take about a minute to make up for
        // them.
        let is_starting = !self.is_playing || !self.tail.is_empty();
        let limit = if is_starting { reserve } else { max_length };
        self.samples.drain(..self.samples.len().saturating_sub(limit));
        self.is_playing |= self.samples.len() >= reserve;
        self.tail.clear();
    }

    /// Adds samples in turbo mode, when the machine makes more of them than the host can play. Only a part of the
    /// samples is kept, as long as there is room for in the queue. It is the loudest part, so that short sounds are
    /// still heard.
    fn push_compressed(&mut self, samples: &[Frame], sample_rate: u32) {
        let length = |duration: f64| (duration * f64::from(sample_rate)) as usize;
        let max_length = self.request + length(Self::COMPRESSED_DURATION);
        let room = max_length.saturating_sub(self.samples.len());
        let count = room.min(samples.len());

        // Find the loudest part, by moving a window of `count` samples over all of them.
        let level = |[left, right]: &Frame| left.abs() + right.abs();
        let mut loudness: f32 = samples[..count].iter().map(level).sum();
        let (mut start, mut highest) = (0, loudness);
        for end in count..samples.len() {
            loudness += level(&samples[end]) - level(&samples[end - count]);
            // The margin ignores differences that only come from rounding.
            if loudness > highest * 1.01 {
                (start, highest) = (end - count + 1, loudness);
            }
        }

        let fade = self.tail.len();
        self.samples.extend(samples[start..start + count].iter().enumerate().map(
            |(index, sample)| match self.tail.get(index) {
                Some(last) => std::array::from_fn(|i| {
                    last[i] + (sample[i] - last[i]) * index as f32 / fade as f32
                }),
                None => *sample,
            },
        ));
        self.tail.clear();
        self.tail.extend(samples[start + count..].iter().take(length(Self::FADE)));
        self.is_playing |= self.samples.len() >= self.request + length(Self::RESERVE);
    }

    /// Returns the speed at which the machine has to run to keep the reserve full, as a factor of its original speed.
    ///
    /// The host plays the sound with the clock of its sound card, which is a little slower or faster than the one that
    /// the machine follows. With a difference of 40 ppm, the delay of the sound would grow by 10 ms every 4 minutes, or
    /// the reserve would run out as fast. The speed changes by about 0.2% at most. Other emulators, which change the
    /// pitch of the sound instead, get satisfactory results with limits of 0.2% to 0.5% (Arntzen, Dynamic Rate Control
    /// for Retro Game Emulators, 2012, p. 7).
    fn machine_speed(&self, sample_rate: u32) -> f64 {
        if self.is_lost {
            return 1.0;
        }
        let length = self.samples.len() as f64 - self.request as f64;
        let excess = length / f64::from(sample_rate) - Self::RESERVE;
        1.0 - Self::SPEED_CORRECTION * excess
    }

    /// Returns the next sample to play, which is silence if there is none.
    fn pop(&mut self) -> Frame {
        let sample = if self.is_playing { self.samples.pop_front() } else { None };
        self.is_playing = sample.is_some();
        sample.unwrap_or_default()
    }

    /// Average the two channels on mono devices. Use the front pair on wider devices.
    fn render<T: SizedSample + FromSample<f32>>(&mut self, output: &mut [T], channels: usize) {
        self.request = output.len() / channels;
        for frame in output.chunks_exact_mut(channels) {
            let pair = self.pop();
            if channels == 1 {
                frame[0] = T::from_sample(((pair[0] + pair[1]) * 0.5).clamp(-1.0, 1.0));
                continue;
            }
            for (dst, sample) in frame.iter_mut().zip(pair) {
                *dst = T::from_sample(sample.clamp(-1.0, 1.0));
            }
            if channels > 2 {
                frame[2..].fill(T::from_sample(0.0));
            }
        }
    }
}

/// The filter that removes the constant part of the sound. A speaker only reproduces the changes of its input, whereas
/// the samples of the machine stay at 1 for as long as it is on.
#[derive(Default)]
struct Filter {
    last_input: Frame,
    last_output: Frame,
}

impl Filter {
    /// The time constant with which the output returns to 0, in seconds. The filter keeps the frequencies above about
    /// 40 Hz, which is a choice, as the response of the speaker is not known.
    const TIME_CONSTANT: f32 = 0.0042;

    fn decay(sample_rate: u32) -> f32 {
        (-1.0 / (Self::TIME_CONSTANT * sample_rate as f32)).exp()
    }

    fn sample(&mut self, channel: usize, input: f32, decay: f32) -> f32 {
        let output = input - self.last_input[channel] + decay * self.last_output[channel];
        self.last_input[channel] = input;
        self.last_output[channel] = output;
        output
    }

    fn apply(&mut self, samples: &mut [Frame], sample_rate: u32) {
        let decay = Self::decay(sample_rate);
        for frame in samples {
            for (i, sample) in frame.iter_mut().enumerate() {
                *sample = self.sample(i, *sample, decay);
            }
        }
    }

    /// Filter a centered signal once. After a switch from LINE OUT the two sides can still have distinct histories.
    fn apply_mono(&mut self, samples: &[f32], sample_rate: u32, frames: &mut Vec<Frame>) {
        frames.clear();
        if self.last_input[0] != self.last_input[1] || self.last_output[0] != self.last_output[1] {
            frames.extend(samples.iter().map(|&sample| [sample; 2]));
            self.apply(frames, sample_rate);
            return;
        }
        let decay = Self::decay(sample_rate);
        frames.extend(samples.iter().map(|&sample| [self.sample(0, sample, decay); 2]));
        self.last_input[1] = self.last_input[0];
        self.last_output[1] = self.last_output[0];
    }
}

/// The output device of the host.
pub struct Audio {
    /// The stream stops when it is dropped.
    _stream: cpal::Stream,
    queue: Arc<Mutex<Queue>>,
    sample_rate: u32,
    has_stereo: bool,
    /// When the device was last opened, or when it last could not be.
    last_attempt: Instant,
    filter: Filter,
    frames: Vec<Frame>,
}

impl Audio {
    /// How much of the range of the host the sound takes up.
    const VOLUME: f32 = 0.5;
    /// The factor for the samples of a PC-8001mkIISR, which go from -1.6 to 3.7 because of its YM2203, and not from 0
    /// to 1 as on the other machines. The highest one is then as loud as the host can play. The filter can turn a jump
    /// from one end to the other into a sample of 5.3, but the loudest chord of BASIC only reaches 2.4.
    pub const MK2SR_LEVEL: f32 = 1.0 / (3.7 * Self::VOLUME);

    /// The delay of the sound in seconds, apart from that of the host.
    pub const DELAY: f64 = Queue::RESERVE;

    /// Opens the default output device, if there is one that can be used.
    pub fn new() -> Option<Self> {
        let device = cpal::default_host().default_output_device()?;
        let config = device.default_output_config().ok()?;
        let queue = Arc::new(Mutex::new(Queue::default()));
        let stream = match config.sample_format() {
            SampleFormat::F32 => build_stream::<f32>(&device, config.config(), queue.clone()),
            SampleFormat::F64 => build_stream::<f64>(&device, config.config(), queue.clone()),
            SampleFormat::I16 => build_stream::<i16>(&device, config.config(), queue.clone()),
            SampleFormat::U16 => build_stream::<u16>(&device, config.config(), queue.clone()),
            SampleFormat::I24 => build_stream::<cpal::I24>(&device, config.config(), queue.clone()),
            SampleFormat::I32 => build_stream::<i32>(&device, config.config(), queue.clone()),
            _ => None,
        }?;
        stream.play().ok()?;

        Some(Self {
            _stream: stream,
            queue,
            sample_rate: config.sample_rate(),
            has_stereo: config.channels() >= 2,
            last_attempt: Instant::now(),
            filter: Filter::default(),
            frames: Vec::new(),
        })
    }

    /// Opens the default output device again if the stream is lost. The stream ends when its device is unplugged, and
    /// on Windows it does not move to another device that becomes the default one. Returns whether the sample rate has
    /// changed.
    pub fn reopen(&mut self) -> bool {
        /// The time between two attempts, since there may be no device until the user connects one.
        const INTERVAL: Duration = Duration::from_secs(1);

        if !self.queue.lock().unwrap().is_lost || self.last_attempt.elapsed() < INTERVAL {
            return false;
        }
        self.last_attempt = Instant::now();
        let Some(audio) = Self::new() else { return false };
        let lost = std::mem::replace(self, audio);
        lost.sample_rate != self.sample_rate
    }

    /// Returns the number of samples that the device plays per second.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Whether the device has at least a left and a right channel.
    pub fn has_stereo(&self) -> bool {
        self.has_stereo
    }

    /// Plays the mixed output of the machine and its peripherals.
    ///
    /// In turbo mode, the sound is shortened to keep up with the machine, without changing its pitch. Otherwise, the
    /// machine has to run at the speed that this returns until the next call, as a factor of its original speed.
    pub fn play(&mut self, mut samples: Samples, is_turbo: bool) -> f64 {
        let frames = match &mut samples {
            Samples::Mono(mono) => {
                self.filter.apply_mono(mono, self.sample_rate, &mut self.frames);
                &mut self.frames
            }
            Samples::Stereo(pairs) => {
                self.filter.apply(pairs, self.sample_rate);
                pairs
            }
        };
        frames.iter_mut().flatten().for_each(|sample| *sample *= Self::VOLUME);
        let mut queue = self.queue.lock().unwrap();
        if is_turbo {
            queue.push_compressed(frames, self.sample_rate);
        } else {
            queue.push(frames, self.sample_rate);
        }
        queue.machine_speed(self.sample_rate)
    }
}

/// Returns a stream that plays the samples of a queue on all the channels of a device.
fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    queue: Arc<Mutex<Queue>>,
) -> Option<cpal::Stream> {
    let error_queue = queue.clone();
    let channels = usize::from(config.channels);
    let play = move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
        queue.lock().unwrap().render(output, channels);
    };
    let report = move |error: cpal::Error| {
        // The stream goes on after an underrun, once the host has moved it to another device, or without the priority
        // of a real-time thread. Any other error can end it, or asks for a new one.
        let is_running = matches!(
            error.kind(),
            ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
        );
        error_queue.lock().unwrap().is_lost |= !is_running;
    };
    device.build_output_stream(config, play, report, None).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_matches_stereo() {
        let mut filter = Filter::default();
        let mut reference = Filter::default();
        let mut frames = Vec::new();
        for input in [None, None, Some([0.75, 0.0]), None] {
            if let Some(pair) = input {
                filter.apply(&mut [pair], 48_000);
                reference.apply(&mut [pair], 48_000);
            }
            let mono = [0.25, -0.5, 0.125];
            let mut expected = mono.map(|sample| [sample; 2]);
            reference.apply(&mut expected, 48_000);
            filter.apply_mono(&mono, 48_000, &mut frames);
            assert_eq!(frames, expected);
        }
    }

    #[test]
    fn output_channels() {
        let mut queue = Queue::default();
        queue.push(&[[0.25, 0.25]; 30], 1000);
        let mut mono = [0.0; 30];
        queue.render(&mut mono, 1);
        assert_eq!([0.25; 30], mono);
        queue.push(&[[0.0, 0.75]; 30], 1000);
        queue.render(&mut mono, 1);
        assert_eq!([0.375; 30], mono);
        queue.push(&[[1.25, -0.5]; 30], 1000);
        let mut stereo = [0.0; 4];
        queue.render(&mut stereo, 2);
        assert_eq!(2, queue.request);
        assert_eq!([1.0, -0.5, 1.0, -0.5], stereo);
        let mut surround = [1.0; 6];
        queue.render(&mut surround, 6);
        assert_eq!(1, queue.request);
        assert_eq!([1.0, -0.5, 0.0, 0.0, 0.0, 0.0], surround);
    }

    /// A short sound on the right chooses the cut for both sides. Both sides crossfade at the same rate.
    #[test]
    fn stereo_compression() {
        let mut queue = Queue::default();
        let mut samples = [[0.25, 0.0]; 100];
        samples[50..90].fill([0.25, 1.0]);
        queue.push_compressed(&samples, 1000);
        for _ in 0..40 {
            assert_eq!([0.25, 1.0], queue.pop());
        }
        queue.push_compressed(&[[1.0, 0.75]; 40], 1000);
        assert_eq!([0.25, 0.0], queue.pop());
        assert_eq!([0.5, 0.25], queue.pop());
        assert_eq!([0.75, 0.5], queue.pop());
        assert_eq!([1.0, 0.75], queue.pop());
    }

    /// Samples are only played once enough of them are waiting, and silence takes over when they run out. Those that
    /// exceed the reserve are dropped when the sound starts.
    #[test]
    fn reserve() {
        for request in [0, 10] {
            let mut queue = Queue { request, ..Queue::default() };
            let reserve = request + 30;
            queue.push(&vec![[1.0; 2]; reserve - 1], 1000);
            assert_eq!([0.0; 2], queue.pop());
            queue.push(&[[2.0; 2]; 25], 1000);
            let played: Vec<_> = (0..reserve + 5).map(|_| queue.pop()).collect();
            assert_eq!(
                [vec![[1.0; 2]; reserve - 25], vec![[2.0; 2]; 25], vec![[0.0; 2]; 5]].concat(),
                played
            );

            queue.push(&[[1.0; 2]; 25], 1000);
            assert_eq!([0.0; 2], queue.pop());
        }
    }

    /// The queue fills up even if the host takes samples as fast as the machine makes them.
    #[test]
    fn steady_rate() {
        let mut queue = Queue::default();
        let mut played = Vec::new();
        for _ in 0..20 {
            queue.push(&[[1.0; 2]; 17], 1000);
            played.extend((0..17).map(|_| queue.pop()));
        }
        assert_eq!([vec![[0.0; 2]; 17], vec![[1.0; 2]; 323]].concat(), played);
    }

    /// The delay of the sound stays the same when the clock of the host is slower or faster than that of the machine.
    #[test]
    fn clock_difference() {
        const RATE: u32 = 8000;
        /// The durations of a frame of the machine and of a request of the host, in samples.
        const FRAME: usize = 130;
        const REQUEST: usize = 80;

        for host_speed in [0.9998, 1.0, 1.0002] {
            let mut queue = Queue { request: REQUEST, ..Queue::default() };
            let reserve = REQUEST + 240;
            queue.push(&vec![[1.0; 2]; reserve], RATE);
            // The clocks drift apart by 120 ms in these 10 minutes.
            let (mut machine_time, mut host_time) = (0.0, 0.0);
            while machine_time < 600.0 * f64::from(RATE) {
                machine_time += FRAME as f64 / queue.machine_speed(RATE);
                while host_time < machine_time {
                    (0..REQUEST).for_each(|_| assert_eq!([1.0; 2], queue.pop()));
                    host_time += REQUEST as f64 / host_speed;
                }
                queue.push(&[[1.0; 2]; FRAME], RATE);
                let difference = queue.samples.len().abs_diff(reserve);
                assert!(difference <= FRAME, "{host_speed}: {difference}");
            }
        }
    }

    /// A constant input fades out at the same speed at any sample rate.
    #[test]
    fn constant_part() {
        for sample_rate in [44_100, 48_000, 192_000] {
            let mut filter = Filter::default();
            let count = (Filter::TIME_CONSTANT * sample_rate as f32) as usize;
            let mut samples = vec![[1.0, 0.0]; count];
            filter.apply(&mut samples, sample_rate);
            assert!(samples.iter().all(|pair| pair[1] == 0.0));
            assert_eq!(1.0, samples[0][0]);
            let last = samples[count - 1][0];
            assert!((last - (-1.0_f32).exp()).abs() < 0.01, "{sample_rate} Hz: {last}");
        }
    }

    /// The highest sample of a PC-8001mkIISR uses the whole range of the host.
    #[test]
    fn mk2sr_level() {
        let mut samples =
            [0.0, 3.7].map(|sample| [[sample * Audio::MK2SR_LEVEL; 2]; 1000]).concat();
        Filter::default().apply(&mut samples, 48_000);
        let peak = samples.iter().flatten().fold(0.0, |peak: f32, sample| peak.max(sample.abs()));
        assert!((0.99..=1.0).contains(&(peak * Audio::VOLUME)), "{peak}");
    }

    /// The machine keeps its original speed while nothing plays the samples that wait.
    #[test]
    fn lost_stream() {
        let mut queue = Queue::default();
        for _ in 0..10 {
            queue.push(&[[1.0; 2]; 17], 1000);
        }
        assert!(queue.machine_speed(1000) < 1.0);
        queue.is_lost = true;
        assert_eq!(1.0, queue.machine_speed(1000));
    }

    /// The oldest samples are dropped when too many are waiting.
    #[test]
    fn overflow() {
        let mut queue = Queue::default();
        queue.push(&[[1.0; 2]; 30], 1000);
        queue.push(&[[2.0; 2]; 50], 1000);
        let played: Vec<_> = (0..70).map(|_| queue.pop()).collect();
        assert_eq!([vec![[1.0; 2]; 20], vec![[2.0; 2]; 50]].concat(), played);
        assert_eq!([0.0; 2], queue.pop());
    }

    /// At five times the normal speed, sounds are five times shorter and stay in order, and short ones are still heard.
    #[test]
    fn compression() {
        let mut queue = Queue::default();
        let mut played = Vec::new();
        let slices = [(1.0, 10), (0.0, 10), (2.0, 5), (0.0, 10), (3.0, 1), (0.0, 20)];
        for (value, count) in slices {
            for _ in 0..count {
                // The sound that has a single slice only lasts for a tenth of that slice.
                let mut samples = [[0.0; 2]; 100];
                samples[if count == 1 { 60..70 } else { 0..100 }].fill([value; 2]);
                queue.push_compressed(&samples, 1000);
                played.extend((0..20).map(|_| queue.pop()));
            }
        }

        let duration = |value: f32| played.iter().filter(|sample| **sample == [value; 2]).count();
        // The first sound also fills the queue.
        assert!((180..=350).contains(&duration(1.0)), "{}", duration(1.0));
        assert!((90..=110).contains(&duration(2.0)), "{}", duration(2.0));
        assert!((8..=10).contains(&duration(3.0)), "{}", duration(3.0));
        let position = |value: f32| played.iter().position(|sample| *sample == [value; 2]).unwrap();
        assert!(position(1.0) < position(2.0) && position(2.0) < position(3.0));
    }

    /// What waits after turbo mode is reduced to the reserve.
    #[test]
    fn end_of_compression() {
        let mut queue = Queue::default();
        queue.push_compressed(&[[1.0; 2]; 100], 1000);
        queue.push(&[[2.0; 2]; 10], 1000);
        let played: Vec<_> = (0..30).map(|_| queue.pop()).collect();
        assert_eq!([vec![[1.0; 2]; 20], vec![[2.0; 2]; 10]].concat(), played);
        assert_eq!([0.0; 2], queue.pop());
    }

    /// In turbo mode, samples are all kept if the queue has room for them.
    #[test]
    fn no_compression() {
        let mut queue = Queue::default();
        let samples: Vec<_> = (0..40).map(|index| [index as f32, -(index as f32)]).collect();
        queue.push_compressed(&samples[..10], 1000);
        queue.push_compressed(&samples[10..], 1000);
        assert_eq!(samples, (0..40).map(|_| queue.pop()).collect::<Vec<_>>());
    }
}

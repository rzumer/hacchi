//! The sounds of a printer.
//!
//! They are synthesized, and tuned to a video of a PC-8023-C (youtube.com/watch?v=hvvIL08EoEs). What the voices and the
//! room hide in it comes from videos of two printers of Apple that reportedly have the same mechanism, which is that of
//! the C.Itoh 8510. The main ones show the Dot Matrix Printer (youtube.com/watch?v=jKnBcM8TsXI) and the first
//! ImageWriter (youtube.com/watch?v=x7Yz2skUFQo, youtube.com/watch?v=RxQX5C9ZMwg).

use hacchi::clock::{Duration, SECOND};
use hacchi::printer::{Movement, Pc8023};
use std::f32::consts::{PI, TAU};

/// An xorshift generator (Marsaglia, Xorshift RNGs, 2003), whose state is never 0.
struct Noise(u32);

impl Noise {
    /// Returns the next value, from 0 to 1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }
}

/// The stepper motor that moves the head or the paper.
struct Motor {
    /// The highest speed, in steps per sample, and how much the speed changes per sample until it gets there.
    max_speed: f32,
    acceleration: f32,
    /// The current speed, which is negative in reverse, and the position between two steps out of two.
    speed: f32,
    position: f32,
}

impl Motor {
    /// Returns a motor with the given number of steps per second, which gets to that speed in the given time.
    fn new(rate: f32, start_time: f32, sample_rate: f32) -> Self {
        let max_speed = rate / sample_rate;
        let acceleration = max_speed / (start_time * sample_rate);
        Self { max_speed, acceleration, speed: 0.0, position: 0.0 }
    }

    /// Turns for the duration of a sample at the given share of the highest speed, which is negative in reverse, or
    /// comes to a stop if it is 0. Returns the force on the case, which changes with each step. One step out of two is
    /// a little stronger, which adds a quiet tone an octave lower.
    fn turn(&mut self, share: f32) -> f32 {
        let change = share * self.max_speed - self.speed;
        self.speed += change.clamp(-self.acceleration, self.acceleration);
        self.position = (self.position + self.speed).rem_euclid(2.0);
        (TAU * self.position).sin() + 0.15 * (PI * self.position).sin()
    }
}

/// The sound of a printer, which goes on from one group of samples to the next.
///
/// Each pin that strikes the paper makes the same click. The motors shake the case, which vibrates the most while the
/// head starts or stops, as the rate of the steps goes through its own frequency then.
pub struct Sound {
    sample_rate: f32,
    noise: Noise,
    click: Vec<f32>,
    /// What the clicks that have begun add to the next samples.
    clicks: Vec<f32>,
    head: Motor,
    paper: Motor,
    /// How far the case is from where it rests, and its speed.
    case: (f32, f32),
}

impl Sound {
    /// The time in which a click fades out, in seconds. The self-test of the Dot Matrix Printer prints a known text,
    /// which makes it possible to compute the sound of a single strike from the video.
    const CLICK_FADE: f32 = 0.002;
    /// The time in which the reverberation of a click fades out, in seconds, and its share of the energy of a strike.
    /// It fades out in 20 to 38 ms in four videos. Its share is a third in that of the Dot Matrix Printer, and between
    /// a half and three quarters in that of the PC-8023-C, which was filmed from farther away. Without it, the gaps
    /// between the characters would make the sound rougher than it is in both.
    const REVERB_FADE: f32 = 0.03;
    const REVERB_SHARE: f32 = 0.5;
    /// The range of the frequencies of a click, in Hz. In the videos, the strikes are about as loud in each third of an
    /// octave from 2.5 to 12 kHz.
    const CLICK_RANGE: [f32; 2] = [2000.0, 12_000.0];
    /// How late a pin may strike, in seconds. In the videos, the sound has peaks at the multiples of the rate of the
    /// columns, up to 11 kHz, which would be weaker if the pins of a column struck less closely together.
    const PIN_DELAY: f32 = 0.000_07;

    /// The number of steps in which the motor moves the head by an inch. The rates of the steps and of the columns of
    /// dots in the recordings have the ratios of 160 to the densities of the ImageWriter, from 96 to 160 per inch.
    const HEAD_STEPS: f32 = 160.0;
    /// The time in which the head gets to its full speed, in seconds, and that of the paper, which is a guess.
    const HEAD_START: f32 = 0.04;
    const PAPER_START: f32 = 0.01;
    /// The frequency at which the case vibrates, in Hz, and how much its vibration is damped.
    const CASE_FREQUENCY: f32 = 500.0;
    const CASE_DAMPING: f32 = 1.0;

    /// The loudness of a click and of the motors.
    const CLICK: f32 = 0.03;
    const HEAD: f32 = 0.075;
    const PAPER: f32 = 0.06;

    /// Returns the sound of a printer that has yet to make any, with the given number of samples per second.
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate as f32;
        // The seed decides how loud each frequency of the click is. Out of the first 1000, this one comes the closest
        // to the strikes in the videos, in each third of an octave and at the multiples of the rate of the columns.
        let mut noise = Noise(101);

        // A click is a burst of noise. The difference between two low-pass filters leaves the frequencies in between.
        let shares =
            Self::CLICK_RANGE.map(|frequency| 1.0 - (-TAU * frequency / sample_rate).exp());
        let mut levels = [0.0; 2];
        let mut click: Vec<_> = (0..(4.0 * Self::REVERB_FADE * sample_rate) as usize)
            .map(|index| {
                // The energies of the direct sound and of its reverberation add up.
                let time = index as f32 / sample_rate;
                let energy = |part: f32, fade: f32| part / fade * (-2.0 * time / fade).exp();
                let direct = energy(1.0 - Self::REVERB_SHARE, Self::CLICK_FADE);
                let reverb = energy(Self::REVERB_SHARE, Self::REVERB_FADE);
                let input = (noise.next() - 0.5) * (direct + reverb).sqrt();
                for (level, share) in levels.iter_mut().zip(shares) {
                    *level += share * (input - *level);
                }
                levels[1] - levels[0]
            })
            .collect();
        // Its loudness is the same at any sample rate.
        let energy = click.iter().map(|sample| sample * sample).sum::<f32>();
        let power = energy / (Self::CLICK_FADE * sample_rate);
        click.iter_mut().for_each(|sample| *sample *= Self::CLICK / power.sqrt());

        let head_rate =
            Self::HEAD_STEPS * Pc8023::HEAD_SPEED as f32 / Pc8023::UNITS_PER_INCH as f32;
        // The paper is taken to move by the shortest line feed at each step.
        let paper_rate =
            Pc8023::LINE_SPACING as f32 * SECOND as f32 / Pc8023::LINE_FEED_DURATION as f32;
        Self {
            sample_rate,
            noise,
            click,
            clicks: Vec::new(),
            head: Motor::new(head_rate, Self::HEAD_START, sample_rate),
            paper: Motor::new(paper_rate, Self::PAPER_START, sample_rate),
            case: (0.0, 0.0),
        }
    }

    /// Adds the sound that a printer has made since its output was last taken to the samples of the same duration.
    pub fn add(&mut self, printer: &Pc8023, volume: f32, samples: &mut [f32]) {
        let output = printer.output();
        let sample_rate = f64::from(self.sample_rate);
        let sample_at = |time: Duration| (time as f64 / SECOND as f64 * sample_rate) as usize;

        let max_delay = Self::PIN_DELAY * self.sample_rate;
        self.clicks.resize(samples.len() + max_delay as usize + self.click.len(), 0.0);
        for (time, strike) in &output.strikes {
            for _ in 0..strike.pins.count_ones() {
                let delay = (self.noise.next() * max_delay) as usize;
                let start = sample_at(*time).min(samples.len()) + delay;
                for (sample, click) in self.clicks[start..].iter_mut().zip(&self.click) {
                    *sample += click;
                }
            }
        }

        let mut movements = output.movements.iter().peekable();
        let mut movement = None;
        let clicks = self.clicks.drain(..samples.len());
        for (index, (sample, clicks)) in samples.iter_mut().zip(clicks).enumerate() {
            while let Some((_, next)) = movements.next_if(|(time, _)| sample_at(*time) <= index) {
                movement = *next;
            }
            let (head, paper) = match movement {
                Some(Movement::Head(speed)) => (speed as f32 / Pc8023::HEAD_SPEED as f32, 0.0),
                Some(Movement::Paper) => (0.0, 1.0),
                None => (0.0, 0.0),
            };
            let force = Self::HEAD * self.head.turn(head) + Self::PAPER * self.paper.turn(paper);
            let (position, speed) = &mut self.case;
            let step = TAU * Self::CASE_FREQUENCY / self.sample_rate;
            *speed += step * (force - *position - Self::CASE_DAMPING * *speed);
            *position += step * *speed;
            *sample += volume * (clicks + *speed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::clock::MILLISECOND;

    /// Returns a printer that has printed the given bytes in 300 ms, and the sound that it made.
    fn print(bytes: &[u8], sample_rate: u32) -> (Pc8023, Vec<f32>) {
        let mut printer = Pc8023::new(Default::default());
        for byte in bytes {
            printer.advance(MILLISECOND, *byte, false);
            printer.advance(0, *byte, true);
        }
        printer.advance(300 * MILLISECOND - printer.output().duration, 0, false);
        let mut samples = vec![0.0; 3 * sample_rate as usize / 10];
        Sound::new(sample_rate).add(&printer, 1.0, &mut samples);
        (printer, samples)
    }

    fn loudness(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|sample| sample * sample).sum();
        (sum / samples.len() as f32).sqrt()
    }

    /// A strike is heard when it is made, then the sound fades out once the printer stops. A printer that does nothing
    /// makes no sound.
    #[test]
    fn strikes() {
        const SAMPLE_RATE: u32 = 48_000;
        assert_eq!(0.0, loudness(&print(b"", SAMPLE_RATE).1));

        let (printer, samples) = print(b"     \x87\r", SAMPLE_RATE);
        let output = printer.output();
        let sample_at = |time| (time * u64::from(SAMPLE_RATE) / SECOND) as usize;
        let start = sample_at(output.strikes[0].0);
        assert!(
            loudness(&samples[start..start + 50]) > 3.0 * loudness(&samples[start - 50..start])
        );

        let (end, movement) = *output.movements.last().unwrap();
        assert_eq!(None, movement);
        let (printing, rest) = samples.split_at(sample_at(end));
        assert!(loudness(&rest[3 * SAMPLE_RATE as usize / 20..]) < 0.001 * loudness(printing));
    }

    /// The sound does not depend on how its samples are grouped.
    #[test]
    fn groups() {
        const SAMPLE_RATE: u32 = 48_000;
        let (mut whole, mut parts) = (vec![], vec![]);
        for (count, samples) in [(1, &mut whole), (10, &mut parts)] {
            let mut printer = Pc8023::new(Default::default());
            let mut sound = Sound::new(SAMPLE_RATE);
            for byte in b"A\r\n" {
                printer.advance(0, *byte, true);
                printer.advance(MILLISECOND, 0, false);
            }
            printer.advance(17 * MILLISECOND, 0, false);
            for _ in 0..count {
                printer.advance(200 * MILLISECOND / count, 0, false);
                let duration = printer.output().duration;
                let mut group = vec![0.0; (duration * u64::from(SAMPLE_RATE) / SECOND) as usize];
                sound.add(&printer, 1.0, &mut group);
                samples.extend(group);
                printer.take_output();
            }
        }
        assert_eq!(whole, parts);
    }

    /// The head makes the tone of its steps, of which there are 1600 per second in the pica pitch, and half as many in
    /// the condensed pitch.
    #[test]
    fn tone() {
        const SAMPLE_RATE: u32 = 48_000;
        let periods = |bytes: &[u8]| {
            let (_, samples) = print(bytes, SAMPLE_RATE);
            let samples = &samples[SAMPLE_RATE as usize / 10..][..SAMPLE_RATE as usize / 20];
            samples.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count()
        };
        let pica = periods(b"                    .\r");
        assert!((79..=81).contains(&pica), "{pica}");
        let condensed = periods(b"\x1BQ                    .\r");
        assert!((39..=41).contains(&condensed), "{condensed}");
    }

    /// Strikes are louder with more pins, and the paper is quieter. The sample rate makes little difference.
    #[test]
    fn loudnesses() {
        let sounds = |sample_rate| {
            [b"\x87\x87\x87\r", b"___\r", b"\n\n\0\0"]
                .map(|bytes| loudness(&print(bytes, sample_rate).1))
        };
        let [block, underscore, paper] = sounds(48_000);
        assert!(block > 2.0 * underscore);
        assert!(block > 2.0 * paper && paper > 0.0);
        for (loudness, other) in sounds(44_100).into_iter().zip(sounds(96_000)) {
            assert!((0.8..1.25).contains(&(loudness / other)), "{loudness} {other}");
        }
    }
}

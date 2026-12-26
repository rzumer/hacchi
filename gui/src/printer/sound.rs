//! The sounds of a printer.
//!
//! They are synthesized, and tuned to a video of a PC-8023-C (youtube.com/watch?v=hvvIL08EoEs). What the voices and the
//! room hide in it comes from videos of two printers of Apple that reportedly have the same mechanism, which is that of
//! the C.Itoh 8510. The main ones show the Dot Matrix Printer (youtube.com/watch?v=jKnBcM8TsXI) and the first
//! ImageWriter (youtube.com/watch?v=x7Yz2skUFQo, youtube.com/watch?v=RxQX5C9ZMwg).

use hacchi::clock::{Duration, SECOND};
use hacchi::printer::{Movement, Pc8023};
use std::f32::consts::TAU;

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
    /// The highest speed by full steps, in steps per sample, and how much the speed changes per sample until it gets
    /// there.
    max_speed: f32,
    acceleration: f32,
    /// The current speed, which is negative in reverse, and the position between two steps.
    speed: f32,
    position: f32,
}

impl Motor {
    /// The time in which a motor starts or stops, in seconds. The firmware of the 8510B starts the head in 31 ms, and
    /// stops it in 20 ms (222Fh). The paper is about as fast in the ImageWriter.
    const START_TIME: f32 = 0.03;
    /// The force of a motor at a constant speed, compared with that of one that starts or stops, which is about 13 dB
    /// louder in the videos.
    const STEADY_FORCE: f32 = 0.2;

    /// Returns a motor with the given number of steps per second.
    fn new(rate: f32, sample_rate: f32) -> Self {
        let max_speed = rate / sample_rate;
        let acceleration = max_speed / (Self::START_TIME * sample_rate);
        Self { max_speed, acceleration, speed: 0.0, position: 0.0 }
    }

    /// Turns for the duration of a sample at the given share of the highest speed, which is negative in reverse, or
    /// comes to a stop if it is 0. Returns the force on the case, which changes with each step.
    fn turn(&mut self, share: f32) -> f32 {
        let change =
            (share * self.max_speed - self.speed).clamp(-self.acceleration, self.acceleration);
        self.speed += change;
        self.position = (self.position + self.speed).rem_euclid(1.0);
        let force = if change == 0.0 { Self::STEADY_FORCE } else { 1.0 };
        force * (TAU * self.position).sin()
    }
}

/// The sound of a printer, which goes on from one group of samples to the next.
///
/// Each pin that strikes the paper makes the same click. The motors shake the case, the most while they start or stop.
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
    /// The time constant of the decay of a click, in seconds. The self-test of the Dot Matrix Printer prints a known
    /// text, which makes it possible to compute the sound of a single strike from the video.
    const CLICK_FADE: f32 = 0.002;
    /// The time constant of the decay of the reverberation of a click, in seconds, and its share of the energy of a
    /// strike. It is 20 to 38 ms in four videos. Its share is a third in that of the Dot Matrix Printer, and between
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

    /// The number of steps in which the motor moves the head by an inch. The PC-8023-C has a tone of 800 Hz whenever
    /// its head moves, which is at 10 inches per second.
    const HEAD_STEPS: f32 = 80.0;
    /// The number of steps per second of the motor of the paper, one every 3.5 ms as in the firmware of the 8510B. In
    /// the ImageWriter, a long feed has the multiples of 71 Hz, which is a cycle of four steps.
    const PAPER_RATE: f32 = 286.0;
    /// The resonant frequency of the case, in Hz, and the inverse of the quality factor of the resonance. The starts
    /// and stops of the head are the loudest from 300 to 1000 Hz in the videos.
    const CASE_FREQUENCY: f32 = 500.0;
    const CASE_DAMPING: f32 = 1.0;

    /// The loudness of a click and of the motors. The tone of the head is 24 dB quieter than the strikes in the
    /// PC-8023-C, and the paper 10 dB quieter than this tone in the ImageWriter.
    const CLICK: f32 = 0.03;
    const HEAD: f32 = 0.033;
    const PAPER: f32 = 0.012;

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
        Self {
            sample_rate,
            noise,
            click,
            clicks: Vec::new(),
            head: Motor::new(head_rate, sample_rate),
            paper: Motor::new(Self::PAPER_RATE, sample_rate),
            case: (0.0, 0.0),
        }
    }

    /// Adds to the given samples the sound that a printer has made since its output was last taken. They have to last
    /// as long as this output.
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
                Some(Movement::Head(speed)) => {
                    // The firmware of the 8510B drives the motor by half steps at the lower speeds. The ImageWriter has
                    // the same tone at 12 and at 6 inches per second.
                    let steps = if speed.unsigned_abs() < Pc8023::HEAD_SPEED { 2 } else { 1 };
                    ((steps * speed) as f32 / Pc8023::HEAD_SPEED as f32, 0.0)
                }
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

    /// The head makes the tone of its steps, of which there are 800 per second in the pica pitch. In the elite pitch,
    /// it is slower, and makes 900 half steps per second.
    #[test]
    fn tone() {
        const SAMPLE_RATE: u32 = 48_000;
        let periods = |bytes: &[u8]| {
            let (_, samples) = print(bytes, SAMPLE_RATE);
            let samples = &samples[SAMPLE_RATE as usize / 10..][..SAMPLE_RATE as usize / 20];
            samples.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count()
        };
        let pica = periods(b"                    .\r");
        assert!((39..=41).contains(&pica), "{pica}");
        let elite = periods(b"\x1BE                    .\r");
        assert!((44..=46).contains(&elite), "{elite}");
    }

    /// Strikes are louder with more pins, and the paper is quieter, as is the head once it has started. The sample rate
    /// makes little difference.
    #[test]
    fn loudnesses() {
        let sounds = |sample_rate| {
            [b"\x87\x87\x87\r", b"___\r", b"\n\n\0\0"]
                .map(|bytes| loudness(&print(bytes, sample_rate).1))
        };
        let [block, underscore, paper] = sounds(48_000);
        assert!(block > 2.0 * underscore);
        assert!(block > 2.0 * paper && paper > 0.0);
        let (_, samples) = print(b"                    .\r", 48_000);
        let [start, tone] = [0, 100].map(|time| loudness(&samples[48 * time..][..2400]));
        assert!(start > 2.0 * tone && tone > 0.0);
        for (loudness, other) in sounds(44_100).into_iter().zip(sounds(96_000)) {
            assert!((0.8..1.25).contains(&(loudness / other)), "{loudness} {other}");
        }
    }
}

//! Audio recordings of tapes, as WAV files.
//!
//! A recording holds the analog signal of a tape, which the cassette interface of the PC-8001 converts to and from
//! the digital signal of the machine (schematic, p. 7, see [`crate::pc8001`], with the values of the parts list in
//! PC-8001活用研究, p. 340). Reading and writing recordings go through its input and output circuits. The PC-8001mkII has
//! another input circuit, see [`InputCircuit`], but nearly the same output circuit.
//!
//! A WAV file does not tell the voltage of its samples, and recordings of tapes have very different levels. They are
//! all brought to the same level, which is set by the load level, as on a data recorder. The diodes of the input (D4
//! and D5) clip the signal well below the normal level, so a recording is still read where it is quieter for a moment.

use super::Tape;
use crate::bytes;
use std::fmt;

/// The highest load level. The load level is the volume of the signal that is sent to the computer, which NEC's
/// PC-DR330 has a control for (データレコーダ PC-DR330、PC-DR311).
pub const MAX_LOAD_LEVEL: u8 = 10;
/// The load level at which recordings of real tapes are read best. A lower one loses bits where the signal is weak, and
/// a higher one turns noise into bits.
pub const NORMAL_LOAD_LEVEL: u8 = 7;
/// The voltage that each load level adds to the signal. At full volume, a real recorder gives a few volts, such as the
/// 500 mW into 8 Ω of Tandy's CCR-81, which is a peak of 2.8 V (Service Manual, p. 3).
///
/// A PC-8001 that was tried loaded best at 0.7 to 0.8 V RMS, and made errors above 1 V (月刊ASCII, September 1982,
/// p. 148). Strong hum gives such errors here as well, as the diodes then clip the signal before the capacitor that
/// takes the hum out. Recent recordings of tapes have little hum, and are read best at a higher level.
const LOAD_LEVEL_VOLTAGE: f64 = 0.5;

/// The supply voltage of the circuits.
const SUPPLY: f64 = 5.0;
/// The voltage at which the diodes of the input clip the signal in both directions (D4 and D5, which are 1S953 silicon
/// diodes).
const DIODE_VOLTAGE: f64 = 0.6;

/// The time constant of the capacitor that rounds the signal sent to the recorder, in seconds: C97 (0.1 µF) with
/// R48 (550 Ω) and the output of IC82 on one side, and R46 and R47 (5.1 kΩ and 33 Ω) on the other. This is a low-pass
/// filter with a cutoff frequency of 2 kHz. The two resistors then divide the signal down to the level of a
/// microphone, which a file does not keep.
///
/// IC82 is a CMOS flip-flop supplied with 5 V (µPD4013C). Its output resistance is taken to be 400 Ω, as that of Texas
/// Instruments typically gives or takes 1 mA for a drop of 0.4 V (CD4013B data sheet, SCHS023E, p. 6).
pub const OUTPUT_TIME_CONSTANT: f64 = 0.1e-6 * (950.0 * 5133.0 / (950.0 + 5133.0));

/// The share of the range of a file that a recording takes up when it is written.
const AMPLITUDE: f64 = 0.5;

/// The circuit that turns the signal of a cassette recorder into that of a [`Tape`], and the latter into the data and
/// the receive clock of the 8251.
///
/// The signal charges a capacitor through a resistor, and two diodes clip the voltage of this capacitor. Another one
/// then brings the signal to the input of a comparator, which two resistors set halfway between the supply and the
/// ground. The capacitors make a low-pass and a high-pass filter with these resistors.
///
/// The reference of the comparator comes from a divider, into which its output feeds back. This hysteresis keeps a weak
/// or noisy signal from changing the output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputCircuit {
    /// The time constants of the two filters, in seconds.
    low_pass: f64,
    high_pass: f64,
    /// The resistors of the divider in ohms: from the supply to a node, from the output of the comparator to this node,
    /// from there to the reference input, and from there to the ground.
    divider: [f64; 4],
    /// Whether each change of an output of the counter that measures the intervals gives a pulse of the receive clock,
    /// as on the PC-8001mkII. On the PC-8001, the clock is an output of this counter (see [`crate::pc8001`]).
    has_clock_pulses: bool,
}

impl InputCircuit {
    /// The circuit of the PC-8001, around IC75, a µPC271C.
    ///
    /// C122 (0.01 µF) with R52 (110 Ω) has a cutoff frequency of 145 kHz, which no recording reaches. C106 (0.1 µF)
    /// with R57 and R58 (8.2 kΩ each) has one of 390 Hz. The divider is made of R53 to R56.
    pub const PC8001: Self = Self {
        low_pass: 0.01e-6 * 110.0,
        high_pass: 0.1e-6 * 4100.0,
        divider: [330.0, 4300.0, 2200.0, 2700.0],
        has_clock_pulses: false,
    };
    /// The circuit of the PC-8001mkII, around a µPC311C. The PC-8001mkIISR is assumed to have the same one.
    ///
    /// Photographs of its board (<https://github.com/pedroskw/NEC-PC8001mkII-Schematic>) show the resistors of the
    /// PC-8801mkII, whose capacitors it is assumed to have as well (PC-Techknow 8801mkII, p. 315). 0.1 µF with 910 Ω,
    /// 22 kΩ and two resistors of 20 kΩ in parallel has a cutoff frequency of 2 kHz. 0.47 µF with the last two has one
    /// of 34 Hz.
    pub const PC8001_MK2: Self = Self {
        low_pass: 0.1e-6 * 804.0,
        high_pass: 0.47e-6 * 10_000.0,
        divider: [430.0, 15_000.0, 2200.0, 2700.0],
        has_clock_pulses: true,
    };

    /// Returns the voltages of the reference of the comparator while its output is high and while it is low, relative
    /// to half the supply voltage.
    ///
    /// The output is an open collector, whose low level of about 0.1 V is neglected (UPC271, UPC311 data sheet, Renesas
    /// R03DS0151EJ0200, p. 5). On the PC-8001, the reference is therefore about 81 mV above the middle while the output
    /// is high, and 92 mV below while it is low. On the PC-8001mkII, it is 33 mV above and 32 mV below.
    fn thresholds(self) -> (f64, f64) {
        let [supply, output, upper, lower] = self.divider;
        let reference = |node: f64| node * lower / (upper + lower) - SUPPLY / 2.0;
        let high = SUPPLY * (upper + lower) / (supply + upper + lower);
        let low = SUPPLY / supply / (1.0 / supply + 1.0 / output + 1.0 / (upper + lower));
        (reference(high), reference(low))
    }

    /// Returns how many times the 8251 samples its data at 600 baud during an interval of the signal, given its length
    /// in periods of the counter: first the data of the last interval, then that of this one, at its end.
    pub(super) fn clocks(self, length: u64) -> (usize, usize) {
        let length = length as usize;
        if self.has_clock_pulses {
            // The output changes every 8 periods, and at the reset of the counter if it is high.
            (length / 8, length / 8 % 2)
        } else {
            // The output rises after 4 periods, then every 8 periods.
            ((length + 4) / 8, 0)
        }
    }
}

/// An error in a WAV file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WavError {
    /// The file is not a WAV file, or it is incomplete.
    Format,
    /// The samples are encoded in a way that is not supported: only integers of 8 to 32 bits and floating-point
    /// numbers of 32 bits are, without compression.
    Unsupported,
    /// The recording lasts for more than 90 minutes.
    TooLong,
}

impl fmt::Display for WavError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            WavError::Format => "it is not a WAV file",
            WavError::Unsupported => "its samples are compressed or of an unusual size",
            WavError::TooLong => "it lasts for more than 90 minutes",
        })
    }
}

impl std::error::Error for WavError {}

/// The identifier that a file begins with, which is that of the RIFF format that contains it.
const HEADER: &[u8] = b"RIFF";

/// Returns whether a file is a WAV file, according to the identifier that it begins with.
pub(super) fn is_wav(file: &[u8]) -> bool {
    file.starts_with(HEADER)
}

/// How the samples of a file are encoded.
struct Encoding {
    is_float: bool,
    bytes: usize,
    channels: usize,
    rate: u32,
}

impl Encoding {
    /// Reads the `fmt ` chunk of a file.
    fn new(chunk: &[u8]) -> Result<Self, WavError> {
        const PCM: u16 = 1;
        const FLOAT: u16 = 3;
        const EXTENSIBLE: u16 = 0xFFFE;

        let u16_at = |offset| bytes::u16_at(chunk, offset).ok_or(WavError::Format);
        // The extensible format has the actual one in the first bytes of an identifier.
        let format = match u16_at(0)? {
            EXTENSIBLE => u16_at(24)?,
            format => format,
        };
        let encoding = Self {
            is_float: format == FLOAT,
            bytes: usize::from(u16_at(14)?.div_ceil(8)),
            channels: u16_at(2)?.into(),
            rate: bytes::u32_at(chunk, 4).ok_or(WavError::Format)?,
        };

        let is_supported = match format {
            PCM => (1..=4).contains(&encoding.bytes),
            FLOAT => encoding.bytes == 4,
            _ => false,
        };
        if !is_supported {
            return Err(WavError::Unsupported);
        }
        if encoding.channels == 0 || encoding.rate == 0 {
            return Err(WavError::Format);
        }
        Ok(encoding)
    }

    /// Returns a sample from -1 to 1.
    fn sample(&self, bytes: &[u8]) -> f64 {
        match (self.is_float, bytes.len()) {
            (true, _) => {
                let sample = f32::from_le_bytes(bytes.try_into().unwrap());
                // A damaged sample can be infinite or not be a number, which would affect all those after it.
                if sample.is_finite() {
                    sample.into()
                } else {
                    0.0
                }
            }
            // Samples of 8 bits are not signed.
            (false, 1) => (f64::from(bytes[0]) - 128.0) / 128.0,
            (false, length) => {
                let mut value = [0; 4];
                value[4 - length..].copy_from_slice(bytes);
                f64::from(i32::from_le_bytes(value)) / 2_147_483_648.0
            }
        }
    }
}

/// The identifier of a chunk of a file, and its contents.
type Chunk<'a> = (&'a [u8], &'a [u8]);

/// Returns the chunks of a file.
fn chunks(file: &[u8]) -> Result<Vec<Chunk<'_>>, WavError> {
    let mut rest = match (file.get(..4), file.get(8..12), file.get(12..)) {
        (Some(HEADER), Some(b"WAVE"), Some(rest)) => rest,
        _ => return Err(WavError::Format),
    };
    let mut chunks = vec![];
    while let Some(length) = bytes::u32_at(rest, 4) {
        let length = length as usize;
        // The last chunk of a file that was cut short is kept as far as it goes.
        let end = (8 + length).min(rest.len());
        chunks.push((&rest[..4], &rest[8..end]));
        // Chunks are padded to an even length.
        rest = rest.get(end + length % 2..).unwrap_or(&[]);
    }
    Ok(chunks)
}

impl Tape {
    /// Reads a tape from a recording, the way a computer gets its signal from a cassette recorder through the given
    /// circuit and with the given load level, up to [`MAX_LOAD_LEVEL`].
    ///
    /// The channels of the recording are mixed. The signal of the tape is the output of the comparator, which is high
    /// while the recording is low.
    pub fn from_wav(file: &[u8], circuit: InputCircuit, load_level: u8) -> Result<Self, WavError> {
        let chunks = chunks(file)?;
        let find = |id: &[u8]| chunks.iter().find(|(other, _)| *other == id).map(|(_, data)| *data);
        let encoding = Encoding::new(find(b"fmt ").ok_or(WavError::Format)?)?;
        let data = find(b"data").ok_or(WavError::Format)?;
        let frame_length = encoding.bytes * encoding.channels;
        if data.len() / frame_length / encoding.rate as usize > Self::MAX_DURATION as usize {
            return Err(WavError::TooLong);
        }
        let mix = |frame: &[u8]| {
            let samples = frame.chunks_exact(encoding.bytes).map(|bytes| encoding.sample(bytes));
            samples.sum::<f64>() / encoding.channels as f64
        };

        // The level of the recording is the 99th percentile of its peaks over 10 ms. The highest peaks are not those of
        // the tones, but clicks that can be over 10 times as loud. Digital silence is left out, as it can take up most
        // of a tape.
        let piece_length = encoding.rate.div_ceil(100) as usize * frame_length;
        let mut peaks: Vec<_> = data
            .chunks(piece_length)
            .map(|piece| {
                piece.chunks_exact(frame_length).fold(0.0, |peak, frame| mix(frame).abs().max(peak))
            })
            .filter(|peak| *peak > 0.0)
            .collect();
        peaks.sort_unstable_by(f64::total_cmp);
        let level = peaks.get(peaks.len() * 99 / 100).copied().unwrap_or(1.0);
        let gain = f64::from(load_level) * LOAD_LEVEL_VOLTAGE / level;

        let (high_threshold, low_threshold) = circuit.thresholds();
        let period = 1.0 / f64::from(encoding.rate);
        let [low_pass_decay, high_pass_decay] =
            [circuit.low_pass, circuit.high_pass].map(|time| (-period / time).exp());

        let mut intervals = vec![0];
        let mut last_edge = 0u64;
        // The capacitors have settled on the level that the recording begins with.
        let (mut last_voltage, mut filtered) = (None, 0.0);
        for (index, frame) in data.chunks_exact(frame_length).enumerate() {
            let sample = mix(frame) * gain;
            let last: f64 = last_voltage.unwrap_or(sample);
            // The first capacitor is charged from the voltage to which the diodes clipped it.
            let last_input = last.clamp(-DIODE_VOLTAGE, DIODE_VOLTAGE);
            let voltage = sample + (last_input - sample) * low_pass_decay;
            last_voltage = Some(voltage);
            let input = voltage.clamp(-DIODE_VOLTAGE, DIODE_VOLTAGE);
            let last_filtered = filtered;
            filtered = (filtered + input - last_input) * high_pass_decay;

            // The output of the comparator is high after an odd number of edges, as the tape begins low. The comparator
            // inverts, so its output falls once its input is above the reference.
            let is_output_high = intervals.len() % 2 == 0;
            let threshold = if is_output_high { high_threshold } else { low_threshold };
            let is_edge = if is_output_high { filtered > threshold } else { filtered < threshold };
            if is_edge {
                // The edge is where the signal crosses the reference, between this sample and the last one. The voltage
                // is not clipped here, as it tells how fast the signal changes.
                let position = (last_input + threshold - last_filtered - last) / (voltage - last);
                let time = (index as f64 - 1.0 + position.clamp(0.0, 1.0)) * period;
                let edge = (time * f64::from(Self::RATE)).round().max(0.0) as u64;
                *intervals.last_mut().unwrap() = edge - last_edge;
                intervals.push(0);
                last_edge = edge;
            }
        }
        let end = (data.len() / frame_length) as f64 * period;
        let end = (end * f64::from(Self::RATE)).round() as u64;
        *intervals.last_mut().unwrap() = end.saturating_sub(last_edge);

        Ok(Self { intervals })
    }

    /// Writes the tape as a recording with the given number of samples per second, the way the PC-8001 sends its
    /// signal to a cassette recorder: its edges are rounded by a capacitor. The recording has one channel of 16 bits.
    pub fn to_wav(&self, sample_rate: u32) -> Vec<u8> {
        let duration = self.duration() as f64 / f64::from(Self::RATE);
        let length = (duration * f64::from(sample_rate)).ceil() as usize;
        let mut samples = Vec::with_capacity(2 * length);

        // The times at which the signal changes, in seconds, from the first rising edge on.
        let mut edges = self.intervals.iter().scan(0u64, |time, interval| {
            *time += interval;
            Some(*time as f64 / f64::from(Self::RATE))
        });
        let mut next_edge = edges.next();
        let (mut level, mut voltage, mut time) = (0.0, 0.0, 0.0);
        let settle = |voltage: &mut f64, level: f64, duration: f64| {
            *voltage = level + (*voltage - level) * (-duration / OUTPUT_TIME_CONSTANT).exp();
        };
        for index in 0..length {
            let sample_time = index as f64 / f64::from(sample_rate);
            while let Some(edge) = next_edge.filter(|edge| *edge <= sample_time) {
                settle(&mut voltage, level, edge - time);
                (level, time) = (1.0 - level, edge);
                next_edge = edges.next();
            }
            settle(&mut voltage, level, sample_time - time);
            time = sample_time;
            let sample = (2.0 * voltage - 1.0) * AMPLITUDE * f64::from(i16::MAX);
            samples.extend((sample.round() as i16).to_le_bytes());
        }

        let mut file = b"RIFF".to_vec();
        file.extend((36 + samples.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt ");
        // The format: 16 bytes, without compression, one channel, the rates in samples and in bytes, then the size of
        // a sample in bytes and in bits.
        file.extend(16u32.to_le_bytes());
        file.extend(1u16.to_le_bytes());
        file.extend(1u16.to_le_bytes());
        file.extend(sample_rate.to_le_bytes());
        file.extend((2 * sample_rate).to_le_bytes());
        file.extend(2u16.to_le_bytes());
        file.extend(16u16.to_le_bytes());
        file.extend(b"data");
        file.extend((samples.len() as u32).to_le_bytes());
        file.extend(samples);
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    use test_case::test_case;

    /// A program and the tones that N-BASIC records around it.
    fn tape() -> Tape {
        let program =
            [&[0xD3; 10][..], b"name\0\0", &[0x2B, 0xC0, 0x0A, 0x00, 0x91, 0x00], &[0; 11]];
        Tape::from_cmt(&program.concat()).unwrap()
    }

    /// Returns a file with the given format and samples.
    fn file(format: u16, channels: u16, bits: u16, samples: &[u8]) -> Vec<u8> {
        let mut file = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        file.extend(16u32.to_le_bytes());
        for value in [format, channels] {
            file.extend(value.to_le_bytes());
        }
        file.extend(8000u32.to_le_bytes());
        file.extend([0; 6]);
        file.extend(bits.to_le_bytes());
        // A chunk of another kind, with an odd length, comes before the samples.
        file.extend(b"LIST\x03\0\0\0abc\0data");
        file.extend((samples.len() as u32).to_le_bytes());
        file.extend(samples);
        file
    }

    /// The reference of the comparator is on either side of the middle of the supply.
    #[test_case(InputCircuit::PC8001, 0.081, -0.092)]
    #[test_case(InputCircuit::PC8001_MK2, 0.033, -0.032)]
    fn comparator(circuit: InputCircuit, expected_high: f64, expected_low: f64) {
        let (high, low) = circuit.thresholds();
        assert!((high - expected_high).abs() < 0.001, "{high}");
        assert!((low - expected_low).abs() < 0.001, "{low}");
    }

    /// A weak signal is only received at the frequencies that the filters let through.
    #[test_case(InputCircuit::PC8001, 50.0, false)]
    #[test_case(InputCircuit::PC8001, 15_000.0, true)]
    #[test_case(InputCircuit::PC8001_MK2, 50.0, true)]
    #[test_case(InputCircuit::PC8001_MK2, 15_000.0, false)]
    fn filters(circuit: InputCircuit, frequency: f32, is_received: bool) {
        const RATE: u32 = 48_000;

        // A second of a tone that sets the level, then one of a tone of 0.14 V at the normal load level.
        let samples = (0..2 * RATE).flat_map(|index| {
            let (amplitude, frequency) =
                if index < RATE { (1.0, 1200.0) } else { (0.04, frequency) };
            let phase = TAU * frequency * index as f32 / RATE as f32;
            (amplitude * phase.sin()).to_le_bytes()
        });
        let mut recording = file(3, 1, 32, &samples.collect::<Vec<u8>>());
        recording[24..28].copy_from_slice(&RATE.to_le_bytes());
        let tape = Tape::from_wav(&recording, circuit, NORMAL_LOAD_LEVEL).unwrap();
        let edges = tape.intervals().len();
        assert_eq!(is_received, edges > 2 * 1200 + 50, "{edges}");
    }

    /// A tape that is written as a recording and read back has the same bytes, at several sample rates, and about the
    /// same intervals between its edges.
    #[test_case(InputCircuit::PC8001)]
    #[test_case(InputCircuit::PC8001_MK2)]
    fn round_trip(circuit: InputCircuit) {
        let tape = tape();
        for rate in [48000, 44100, 22050, 11025] {
            let read = Tape::from_wav(&tape.to_wav(rate), circuit, NORMAL_LOAD_LEVEL).unwrap();
            assert_eq!(tape.to_cmt(circuit), read.to_cmt(circuit), "{rate} Hz");
            // The comparator inverts the signal, so the tape that is read begins with what was the first high level.
            let expected = &tape.intervals()[1..];
            assert_eq!(expected.len(), read.intervals().len(), "{rate} Hz");
            // The edges are all late by about the same time, so the intervals between them are kept.
            let pairs = expected.iter().zip(read.intervals());
            let error =
                pairs.skip(1).map(|(expected, interval)| expected.abs_diff(*interval)).max();
            // The capacitors move each edge by a time that depends on what precedes it, by up to 82 µs on the
            // PC-8001mkII. Half a tick, or 104 µs, separates each tone from the limit between them.
            assert!(error.unwrap() < Tape::TICK / 2, "{rate} Hz: {error:?}");
        }
    }

    /// A recording is read the same whatever the encoding of its samples, and the number of its channels.
    #[test]
    fn encodings() {
        // A square wave of 1000 Hz at 8000 samples per second, at half the range.
        let wave: Vec<f64> =
            (0..800).map(|index| if index / 4 % 2 == 0 { 0.5 } else { -0.5 }).collect();
        let floats: Vec<u8> =
            wave.iter().flat_map(|sample| (*sample as f32).to_le_bytes()).collect();
        let read =
            |file: &[u8]| Tape::from_wav(file, InputCircuit::PC8001, NORMAL_LOAD_LEVEL).unwrap();
        let expected = read(&file(3, 1, 32, &floats));
        assert_eq!(200, expected.intervals().len());

        let integers = |bytes: usize| -> Vec<u8> {
            let samples = wave.iter().map(|sample| (sample * 2_147_483_647.0) as i32);
            samples.flat_map(|sample| sample.to_le_bytes()[4 - bytes..].to_vec()).collect()
        };
        for bytes in 2..=4 {
            let file = file(1, 1, 8 * bytes as u16, &integers(bytes));
            assert_eq!(expected, read(&file), "{bytes} bytes");
        }
        let unsigned: Vec<u8> = wave.iter().map(|sample| (128.0 + sample * 128.0) as u8).collect();
        assert_eq!(expected, read(&file(1, 1, 8, &unsigned)));

        // Two channels with the same signal.
        let stereo: Vec<u8> =
            integers(2).chunks(2).flat_map(|sample| [sample, sample].concat()).collect();
        assert_eq!(expected, read(&file(1, 2, 16, &stereo)));
    }

    /// Recordings of the same signal are read the same whatever their level, unless the load level is 0. A click does
    /// not count as their level.
    #[test]
    fn level() {
        let wave = |amplitude: f32| -> Vec<f32> {
            (0..80_000)
                .map(|index| if index / 4 % 2 == 0 { amplitude } else { -amplitude })
                .collect()
        };
        let read = |wave: Vec<f32>, load_level| {
            let samples: Vec<u8> = wave.iter().flat_map(|sample| sample.to_le_bytes()).collect();
            Tape::from_wav(&file(3, 1, 32, &samples), InputCircuit::PC8001, load_level).unwrap()
        };
        // The amplitudes are powers of 2, so that dividing them by the level gives exactly the same voltages.
        let expected = read(wave(1.0), NORMAL_LOAD_LEVEL);
        assert_eq!(20_000, expected.intervals().len());
        assert_eq!(expected, read(wave(1.0 / 128.0), NORMAL_LOAD_LEVEL));
        assert_eq!(20_000, read(wave(1.0), MAX_LOAD_LEVEL).intervals().len());
        assert_eq!(1, read(wave(1.0), 0).intervals().len());

        // The edges around the click move, but there are as many of them.
        let mut click = wave(1.0 / 128.0);
        click[40_000..40_004].fill(1.0);
        assert_eq!(20_000, read(click, NORMAL_LOAD_LEVEL).intervals().len());

        // This is also the case around a damaged sample, which precedes an edge here.
        for sample in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut damaged = wave(1.0);
            damaged[40_003] = sample;
            let intervals = read(damaged, NORMAL_LOAD_LEVEL).intervals().len();
            assert_eq!(20_000, intervals, "{sample}");
        }
    }

    /// The circuit takes hum out at a low load level. At a high one, the diodes clip the signal before that.
    #[test]
    fn hum() {
        const RATE: u32 = 44_100;

        let tape = tape();
        let mut recording = tape.to_wav(RATE);
        // 50 Hz, at 0.4 times the amplitude of the signal. The samples follow a header of 44 bytes.
        let (samples, _) = recording[44..].as_chunks_mut();
        for (index, sample) in samples.iter_mut().enumerate() {
            let hum = 0.4 * AMPLITUDE as f32 * (TAU * 50.0 * index as f32 / RATE as f32).sin();
            *sample = (i16::from_le_bytes(*sample) + (hum * 32_767.0) as i16).to_le_bytes();
        }
        let read = |load_level| {
            let tape = Tape::from_wav(&recording, InputCircuit::PC8001, load_level).unwrap();
            tape.to_cmt(InputCircuit::PC8001)
        };
        let expected = tape.to_cmt(InputCircuit::PC8001);
        assert_eq!(expected, read(4));
        assert_ne!(expected, read(MAX_LOAD_LEVEL));
    }

    /// Silence can last for longer than 2^32 units of [`Tape::RATE`], which is 18 minutes, before and after an edge.
    #[test]
    fn long_silence() {
        const RATE: u32 = 2000;
        const SECONDS: u32 = 20 * 60;

        let length = (RATE * SECONDS) as usize;
        let mut recording = file(1, 1, 8, &[vec![0x80; length], vec![0x00; length]].concat());
        recording[24..28].copy_from_slice(&RATE.to_le_bytes());
        let tape = Tape::from_wav(&recording, InputCircuit::PC8001, NORMAL_LOAD_LEVEL).unwrap();
        let duration = u64::from(SECONDS) * u64::from(Tape::RATE);
        assert_eq!(2 * duration, tape.duration());
        assert_eq!(2, tape.intervals().len());
        // The edge is located to within a sample.
        assert!(tape.intervals()[0].abs_diff(duration) <= u64::from(Tape::RATE.div_ceil(RATE)));
    }

    #[test]
    fn errors() {
        let read = |file: &[u8]| Tape::from_wav(file, InputCircuit::PC8001, NORMAL_LOAD_LEVEL);
        assert_eq!(Err(WavError::Format), read(b"RIFF"));
        assert_eq!(Err(WavError::Format), read(b"RIFF\0\0\0\0AVI fmt "));
        assert_eq!(Err(WavError::Format), read(b"RIFF\0\0\0\0WAVEdata\0\0\0\0"));
        // Compressed samples, and floating-point numbers of 64 bits.
        assert_eq!(Err(WavError::Unsupported), read(&file(2, 1, 4, &[])));
        assert_eq!(Err(WavError::Unsupported), read(&file(3, 1, 64, &[])));
        assert_eq!(Ok(Tape::from_intervals(vec![0])), read(&file(1, 1, 16, &[])));
        // A damaged sample rate of 1 Hz.
        let mut file = file(1, 1, 8, &[0x80; 2 * 60 * 60]);
        file[24..28].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(Err(WavError::TooLong), read(&file));
    }
}

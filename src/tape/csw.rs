//! CSW (Compressed Square Wave) images, as specified by Ramsoft (CSW format revision 2.00, August 2003).
//!
//! The format holds the durations between the edges of the signal, as a [`Tape`] does, in samples. A file starts with
//! a header, which is shorter in version 1:
//!
//! | Version 1 | Version 2 | Size   | Contents                                                                  |
//! |-----------|-----------|--------|---------------------------------------------------------------------------|
//! | 00        | 00        | 22     | `Compressed Square Wave`                                                  |
//! | 16        | 16        | 1      | 1A                                                                        |
//! | 17        | 17        | 2      | The major and minor version                                               |
//! | 19        | 19        | 2 or 4 | The sample rate, of 16 bits in version 1 and of 32 bits in version 2      |
//! |           | 1D        | 4      | The number of pulses, which are the intervals between two edges           |
//! | 1B        | 21        | 1      | The compression: 01 for RLE, 02 for Z-RLE, which is only in version 2     |
//! | 1C        | 22        | 1      | Flags, of which bit 0 is the level of the first pulse                     |
//! |           | 23        | 1      | The length of an extension of the header, which precedes the pulses       |
//! |           | 24        | 16     | The name of the program that made the file                                |
//! | 20        | 34        |        | The pulses                                                                |
//!
//! In RLE, a pulse is a byte with its length, or 00 followed by its length in 32 bits. Z-RLE compresses this with zlib.

use super::Tape;
use crate::bytes;
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use std::borrow::Cow;
use std::fmt;
use std::io::{Read, Write};

/// An error in a CSW image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CswError {
    /// The image does not begin with a valid header.
    Header,
    /// The version of the format or the compression is unknown.
    Unsupported,
    /// The pulses cannot be decompressed, or the last one is incomplete.
    Damaged,
    /// The tape is longer than a side of a C-120 cassette.
    TooLong,
}

impl fmt::Display for CswError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            CswError::Header => "it is not a CSW image",
            CswError::Unsupported => "its version or its compression is not supported",
            CswError::Damaged => "it is damaged",
            CswError::TooLong => "it is longer than a side of a C-120 cassette",
        })
    }
}

impl std::error::Error for CswError {}

const SIGNATURE: &[u8; 22] = b"Compressed Square Wave";
/// The sample rate of the images that are written. Other programs can expand them into audio, for which this is a
/// common rate. The signal that the PC-8001 records only changes at multiples of 40 samples (1/4800 s), and the edges
/// of recordings of real tapes move by up to 2.6 µs, a fifth of the unit in which the machine measures the time between
/// them.
const SAMPLE_RATE: u32 = 192_000;
const TERMINATOR: u8 = 0x1A;
const RLE: u8 = 1;
const Z_RLE: u8 = 2;

/// Returns whether a file is a CSW image, according to its signature.
pub(super) fn is_csw(file: &[u8]) -> bool {
    file.starts_with(SIGNATURE)
}

impl Tape {
    /// Reads a CSW image.
    pub fn from_csw(image: &[u8]) -> Result<Self, CswError> {
        let byte_at = |offset: usize| image.get(offset).copied().ok_or(CswError::Header);
        if !is_csw(image) || byte_at(0x16)? != TERMINATOR {
            return Err(CswError::Header);
        }
        let (rate, compression, start) = match byte_at(0x17)? {
            1 => (bytes::u16_at(image, 0x19).map(u32::from), 0x1B, 0x20),
            2 => (bytes::u32_at(image, 0x19), 0x21, 0x34 + usize::from(byte_at(0x23)?)),
            _ => return Err(CswError::Unsupported),
        };
        let rate = rate.filter(|rate| *rate != 0).ok_or(CswError::Header)?;
        let mut is_high = byte_at(compression + 1)? & 1 != 0;
        let data = image.get(start..).ok_or(CswError::Header)?;
        let pulses = match byte_at(compression)? {
            RLE => Cow::Borrowed(data),
            Z_RLE => {
                let mut pulses = vec![];
                let result = ZlibDecoder::new(data).read_to_end(&mut pulses);
                result.map_err(|_| CswError::Damaged)?;
                Cow::Owned(pulses)
            }
            _ => return Err(CswError::Unsupported),
        };

        let scale = f64::from(Self::RATE) / f64::from(rate);
        let mut intervals = vec![0];
        // The time in samples, from which each edge is located so that rounding errors do not add up.
        let (mut time, mut last_edge) = (0u64, 0);
        let mut rest = &pulses[..];
        while let Some(length) = rest.first() {
            let (length, size) = match length {
                0 => (bytes::u32_at(rest, 1).ok_or(CswError::Damaged)?, 5),
                length => (u32::from(*length), 1),
            };
            rest = &rest[size..];
            // An empty pulse only joins those around it, which have the same level.
            if length != 0 {
                if is_high != (intervals.len() % 2 == 0) {
                    intervals.push(0);
                }
                time += u64::from(length);
                let edge = (time as f64 * scale).round() as u64;
                *intervals.last_mut().unwrap() += edge - last_edge;
                last_edge = edge;
            }
            is_high = !is_high;
        }

        // The duration is rounded down to a second, as the end of a tape is rounded to a sample.
        if last_edge / u64::from(Self::RATE) > Self::MAX_DURATION.into() {
            return Err(CswError::TooLong);
        }
        Ok(Self { intervals })
    }

    /// Writes the tape as a CSW image in version 2.0 of the format, at 192 kHz.
    pub fn to_csw(&self) -> Vec<u8> {
        let scale = f64::from(SAMPLE_RATE) / f64::from(Self::RATE);
        let mut pulses = vec![];
        let mut count = 0u32;
        // A tape begins with an empty interval if its signal is high from the start, which is a flag in the image.
        let is_high = self.intervals.first() == Some(&0);
        let (mut time, mut last_edge) = (0, 0);
        for interval in &self.intervals[usize::from(is_high)..] {
            time += interval;
            let edge = (time as f64 * scale).round() as u64;
            // Two edges in the same sample are kept apart, as the machine measures the time from each of them.
            let length = edge.saturating_sub(last_edge).clamp(1, u32::MAX.into());
            last_edge += length;
            match u8::try_from(length) {
                Ok(length) => pulses.push(length),
                Err(_) => {
                    pulses.push(0);
                    pulses.extend((length as u32).to_le_bytes());
                }
            }
            count += 1;
        }

        let mut image = SIGNATURE.to_vec();
        image.extend([TERMINATOR, 2, 0]);
        image.extend(SAMPLE_RATE.to_le_bytes());
        image.extend(count.to_le_bytes());
        image.extend([Z_RLE, u8::from(is_high), 0]);
        image.extend(b"hacchi\0\0\0\0\0\0\0\0\0\0");
        // The default compression takes about 10 times as long, up to 0.3 s for long tapes, to save 30% of the size.
        let mut encoder = ZlibEncoder::new(image, Compression::fast());
        encoder
            .write_all(&pulses)
            .and_then(|()| encoder.finish())
            .expect("memory can be written to")
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::areas;
    use super::*;

    /// Returns an image without compression, whose time unit is a tick, with the given version, flags and pulses.
    fn image(version: u8, flags: u8, pulses: &[u8]) -> Vec<u8> {
        let header = match version {
            1 => [&[1, 1, 0xC0, 0x12, RLE, flags][..], &[0; 3]].concat(),
            // The header is extended by 3 bytes.
            _ => [&[2, 0, 0xC0, 0x12, 0, 0, 5, 0, 0, 0, RLE, flags, 3][..], &[0xFF; 19]].concat(),
        };
        [SIGNATURE, &[TERMINATOR][..], &header, pulses].concat()
    }

    /// A tape that the PC-8001 has recorded is exactly the same once it is written to a CSW image and read back.
    #[test]
    fn round_trip() {
        let tape = Tape::from_areas(&areas());
        assert_eq!(0, tape.intervals()[0]);
        for intervals in [tape.intervals(), &tape.intervals()[1..], &[0]] {
            let tape = Tape::from_intervals(intervals.to_vec());
            assert_eq!(Ok(&tape), Tape::from_csw(&tape.to_csw()).as_ref());
        }
    }

    /// The edges of other tapes are rounded to a sample without drifting, and do not move again when the image is
    /// written once more. None is lost, even if some are closer than a sample.
    #[test]
    fn rounding() {
        let positions = |tape: &Tape| -> Vec<u64> {
            let intervals = tape.intervals().iter();
            intervals
                .scan(0, |time, interval| Some(std::mem::replace(time, *time + interval)))
                .collect()
        };
        let intervals: Vec<u64> = (0..10_000).map(|index| 700 + index * 7919 % 1000).collect();
        let tape = Tape::from_intervals(intervals);
        let read = Tape::from_csw(&tape.to_csw()).unwrap();
        assert_eq!(tape.intervals().len(), read.intervals().len());
        let mut pairs = positions(&tape).into_iter().zip(positions(&read));
        // Half a sample is 10.4 units.
        assert!(pairs.all(|(expected, position)| expected.abs_diff(position) <= 11));
        assert_eq!(read, Tape::from_csw(&read.to_csw()).unwrap());

        let tape = Tape::from_intervals(vec![832, 1, 1, 832, 2, 832]);
        let read = Tape::from_csw(&tape.to_csw()).unwrap();
        assert_eq!(tape.intervals().len(), read.intervals().len());
        assert!(tape.duration().abs_diff(read.duration()) <= 11);
    }

    /// Silence can last for longer than 2^32 units of [`Tape::RATE`], which is 18 minutes.
    #[test]
    fn long_silence() {
        let length = 60 * 60 * u64::from(Tape::RATE);
        for intervals in [vec![length, 832, 832], vec![0, length, 832], vec![832, length]] {
            let tape = Tape::from_intervals(intervals);
            assert_eq!(Ok(&tape), Tape::from_csw(&tape.to_csw()).as_ref());
        }
    }

    /// The pulses of the examples of the specification, in both versions of the format.
    #[test]
    fn versions() {
        let pulses = [0x03, 0x05, 0x01, 0x04, 0x07, 0x00, 0xE9, 0xCD, 0x00, 0x00];
        for version in [1, 2] {
            let lengths = [3, 5, 1, 4, 7, 0xCDE9].map(|length| length * Tape::TICK);
            let low = Tape::from_csw(&image(version, 0, &pulses)).unwrap();
            assert_eq!(lengths, low.intervals());
            let high = Tape::from_csw(&image(version, 1, &pulses)).unwrap();
            assert_eq!([&[0], &lengths[..]].concat(), high.intervals());
        }
    }

    /// The edges of an image with another sample rate are rounded without drifting.
    #[test]
    fn sample_rate() {
        let mut image = image(1, 0, &[9; 44_100]);
        image[0x19..0x1B].copy_from_slice(&44_100u16.to_le_bytes());
        let tape = Tape::from_csw(&image).unwrap();
        assert_eq!(9 * u64::from(Tape::RATE), tape.duration());
        // 9 samples last for 815.02 units.
        assert!(tape.intervals().iter().all(|interval| (815..=816).contains(interval)));
    }

    #[test]
    fn errors() {
        let read = |image: &[u8]| Tape::from_csw(image).unwrap_err();
        let image = Tape::from_areas(&areas()).to_csw();
        assert_eq!(CswError::Header, read(b"RIFF"));
        for length in [22, 0x17, 0x1A, 0x22, 0x33] {
            assert_eq!(CswError::Header, read(&image[..length]), "{length} bytes");
        }
        assert_eq!(CswError::Damaged, read(&image[..image.len() - 1]));
        assert_eq!(CswError::Damaged, read(&self::image(1, 0, &[3, 0, 1, 0, 0])));
        assert_eq!(CswError::TooLong, read(&self::image(1, 0, &[3, 0, 0xFF, 0xFF, 0xFF, 0xFF])));

        let with = |offset: usize, value: &[u8]| {
            let mut image = image.clone();
            image[offset..offset + value.len()].copy_from_slice(value);
            image
        };
        assert_eq!(CswError::Header, read(&with(0x16, &[0])));
        assert_eq!(CswError::Header, read(&with(0x19, &[0; 4])));
        assert_eq!(CswError::Unsupported, read(&with(0x17, &[3])));
        assert_eq!(CswError::Unsupported, read(&with(0x21, &[3])));
    }
}

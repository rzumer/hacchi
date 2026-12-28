//! T88 images, as specified by Manuke (<https://quagma.sakura.ne.jp/manuke/t88format.html>).
//!
//! The format describes a tape as a sequence of areas, which are data, tones without data, and silence. Its unit of
//! time is 1/4800 s, which is half a period of the tone of 2400 Hz.

use super::{Area, InputCircuit, Tape};
use crate::bytes;
use std::fmt;

/// An error in a T88 image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum T88Error {
    /// The image does not begin with the header of the format.
    Header,
    /// A tag goes past the end of the image, or is shorter than its type requires.
    Truncated,
    /// The data does not have 8 bits without parity, which is how BASIC records it.
    Unsupported,
    /// The tape is longer than a side of a C-120 cassette.
    TooLong,
}

impl fmt::Display for T88Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            T88Error::Header => "it is not a T88 image",
            T88Error::Truncated => "it is incomplete",
            T88Error::Unsupported => "its data is not recorded with 8 bits and no parity",
            T88Error::TooLong => "it is longer than a side of a C-120 cassette",
        })
    }
}

impl std::error::Error for T88Error {}

const HEADER: &[u8] = b"PC-8801 Tape Image(T88)\0";
const END: u16 = 0x0000;
const VERSION: u16 = 0x0001;
const BLANK: u16 = 0x0100;
const DATA: u16 = 0x0101;
const SPACE: u16 = 0x0102;
const MARK: u16 = 0x0103;
/// The type of data at 600 baud, with 8 bits, no parity and 2 stop bits.
const DATA_TYPE: u16 = 0x00CC;
/// The bit of the data type that is set at 1200 baud.
const FAST: u16 = 0x0100;
/// The bits of the data type that must be the same: the length of the bytes and the parity. The number of stop bits is
/// not checked, and is always 2 on the tape.
const DATA_TYPE_MASK: u16 = 0x001C;
const MAX_BYTES: usize = 32768;

/// Returns whether a file is a T88 image, according to the text of its header. The zero that ends the header is left
/// out, so that an image without it is refused rather than taken for one of another format.
pub(super) fn is_t88(file: &[u8]) -> bool {
    file.starts_with(&HEADER[..HEADER.len() - 1])
}

impl Tape {
    /// Reads a T88 image.
    pub fn from_t88(image: &[u8]) -> Result<Self, T88Error> {
        let mut rest = image.strip_prefix(HEADER).ok_or(T88Error::Header)?;
        let mut areas = vec![];
        // The time that the areas read so far take up, in ticks.
        let mut time = 0;

        loop {
            let (id, data) = take_tag(&mut rest)?;
            let u32_at = |offset| bytes::u32_at(data, offset).ok_or(T88Error::Truncated);
            let u16_at = |offset| bytes::u16_at(data, offset).ok_or(T88Error::Truncated);

            let area = match id {
                END => break,
                BLANK => Area::Blank(u32_at(4)?),
                SPACE => Area::Space(u32_at(4)?),
                MARK => Area::Mark(u32_at(4)?),
                DATA => {
                    let data_type = u16_at(10)?;
                    if data_type & DATA_TYPE_MASK != DATA_TYPE & DATA_TYPE_MASK {
                        return Err(T88Error::Unsupported);
                    }
                    let length = usize::from(u16_at(8)?);
                    let bytes = data.get(12..12 + length).ok_or(T88Error::Truncated)?;
                    if data_type & FAST != 0 {
                        Area::FastData(bytes.to_vec())
                    } else {
                        Area::Data(bytes.to_vec())
                    }
                }
                // Other tags are to be skipped, as the format may be extended.
                _ => continue,
            };

            // An area gives the time at which it starts. The time between two areas is silence, and an area that starts
            // before the end of the last one is recorded after it.
            let start = u64::from(u32_at(0)?);
            if start > time {
                areas.push(Area::Blank((start - time) as u32));
            }
            time = start.max(time) + area.ticks();
            // The time is rounded down to a second, since a tape can be slightly longer once its intervals are rounded
            // to ticks.
            if time / u64::from(Self::TICK_RATE) > Self::MAX_DURATION.into() {
                return Err(T88Error::TooLong);
            }
            areas.push(area);
        }

        Ok(Self::from_areas(&areas))
    }

    /// Writes the tape as a T88 image, with the bytes that a computer with the given circuit receives.
    pub fn to_t88(&self, circuit: InputCircuit) -> Vec<u8> {
        let mut image = HEADER.to_vec();
        let mut tag = |id: u16, data: &[u8]| {
            image.extend(id.to_le_bytes());
            image.extend((data.len() as u16).to_le_bytes());
            image.extend(data);
        };
        tag(VERSION, &0x0100u16.to_le_bytes());

        let mut time = 0u32;
        let mut areas = self.areas(circuit);
        // The silence at the end only comes from the length of the cassette.
        areas.pop_if(|area| matches!(area, Area::Blank(_)));
        for area in areas {
            let ticks = area.ticks() as u32;
            let times = [time.to_le_bytes(), ticks.to_le_bytes()].concat();
            match area {
                Area::Blank(_) => tag(BLANK, &times),
                Area::Space(_) => tag(SPACE, &times),
                Area::Mark(_) => tag(MARK, &times),
                Area::Data(ref bytes) | Area::FastData(ref bytes) => {
                    let (data_type, byte_ticks) = match area {
                        Area::FastData(_) => (DATA_TYPE | FAST, Self::FAST_BYTE_TICKS),
                        _ => (DATA_TYPE, Self::BYTE_TICKS),
                    };
                    let mut start = time;
                    for bytes in bytes.chunks(MAX_BYTES) {
                        let ticks = (bytes.len() * byte_ticks) as u32;
                        let header = [
                            &start.to_le_bytes()[..],
                            &ticks.to_le_bytes(),
                            &(bytes.len() as u16).to_le_bytes(),
                            &data_type.to_le_bytes(),
                        ];
                        tag(DATA, &[&header.concat(), bytes].concat());
                        start += ticks;
                    }
                }
            }
            time += ticks;
        }
        tag(END, &[]);

        image
    }
}

/// Reads the tag at the beginning of what is left of a T88 image, and moves past it. Returns its identifier and its
/// data.
fn take_tag<'a>(rest: &mut &'a [u8]) -> Result<(u16, &'a [u8]), T88Error> {
    let id = bytes::u16_at(rest, 0).ok_or(T88Error::Truncated)?;
    let length = usize::from(bytes::u16_at(rest, 2).ok_or(T88Error::Truncated)?);
    let data = rest.get(4..4 + length).ok_or(T88Error::Truncated)?;
    *rest = &rest[4 + length..];

    Ok((id, data))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{areas, assert_same_areas, bytes};
    use super::*;

    /// A tape that is written to a T88 image and read back has the same areas.
    #[test]
    fn t88() {
        // The silence at the end is left out.
        let areas = areas();
        let image = Tape::from_areas(&areas).to_t88(InputCircuit::PC8001);
        let read = Tape::from_t88(&image).unwrap().areas(InputCircuit::PC8001);
        assert_same_areas(&areas[..areas.len() - 1], &read);

        // The example of the specification: "ABCDEF" after 5 s, at 1200 baud.
        let example = [
            HEADER,
            &[
                0x01, 0x01, 0x12, 0x00, 0xC0, 0x5D, 0x00, 0x00, 0x08, 0x01, 0x00, 0x00, 0x06, 0x00,
                0xCC, 0x01,
            ],
            b"ABCDEF",
            &[0x00, 0x00, 0x00, 0x00],
        ]
        .concat();
        let expected = [Area::Blank(24000), Area::FastData(b"ABCDEF".to_vec())];
        let tape = Tape::from_areas(&expected);
        assert_eq!(Ok(&tape), Tape::from_t88(&example).as_ref());
        assert_eq!(Ok(&tape), Tape::from_t88(&tape.to_t88(InputCircuit::PC8001)).as_ref());
        assert_eq!(b"ABCDEF"[..], bytes(&tape, InputCircuit::PC8001));
    }

    /// Silence can last for longer than 2^32 units of [`Tape::RATE`], which is 18 minutes.
    #[test]
    fn long_silence() {
        const MINUTE: u32 = 60 * Tape::TICK_RATE;

        let areas = [Area::Blank(20 * MINUTE), Area::Space(400), Area::Blank(30 * MINUTE)];
        let tape = Tape::from_areas(&areas);
        assert_same_areas(&areas, &tape.areas(InputCircuit::PC8001));
        let tape = Tape::from_t88(&tape.to_t88(InputCircuit::PC8001)).unwrap();
        assert_eq!(20 * 60 * u64::from(Tape::RATE), tape.intervals()[0]);
    }

    #[test]
    fn t88_errors() {
        assert_eq!(Err(T88Error::Header), Tape::from_t88(b"PC-8801 Tape Image"));
        let image = Tape::from_areas(&areas()).to_t88(InputCircuit::PC8001);
        assert_eq!(Err(T88Error::Truncated), Tape::from_t88(&image[..image.len() - 1]));
        // Data with parity.
        let mut image = image;
        let data_type = image.windows(2).position(|bytes| bytes == [0xCC, 0x00]).unwrap();
        image[data_type] |= 0x10;
        assert_eq!(Err(T88Error::Unsupported), Tape::from_t88(&image));

        // Tags whose start or duration is damaged.
        let too_long = (Tape::MAX_DURATION + 1) * Tape::TICK_RATE;
        for id in [BLANK, SPACE, MARK] {
            for (start, duration) in [(0, u32::MAX), (u32::MAX, 1), (0, too_long)] {
                let mut image = HEADER.to_vec();
                image.extend([id.to_le_bytes(), [8, 0]].concat());
                image.extend([start.to_le_bytes(), duration.to_le_bytes()].concat());
                assert_eq!(Err(T88Error::TooLong), Tape::from_t88(&image));
            }
        }
    }
}

//! Cassette tapes, and a recorder that plays and records them for the cassette interface of a computer such as the NEC
//! PC-8001.
//!
//! Tapes can be read from and written to T88 images, as specified by Manuke
//! (<https://quagma.sakura.ne.jp/manuke/t88format.html>). This format describes a tape as a sequence of areas: data,
//! tones without data, and silence. Its unit of time is 1/4800 s, which is half a period of the higher tone.

use std::fmt;

/// The signal of a tape, which is either low or high.
///
/// Data is recorded as a tone of 2400 Hz for a 1, which is also called a mark, and as a tone of 1200 Hz for a 0, or
/// space. A byte is made of a start bit at 0, its bits from the lowest one, and stop bits at 1.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tape {
    /// The durations for which the signal is alternately low and high, starting with low, in units of [`Tape::RATE`].
    intervals: Vec<u32>,
}

/// An area of a tape.
#[derive(Clone, Debug, PartialEq)]
enum Area {
    /// No signal, for a number of ticks.
    Blank(u32),
    /// The tone of a 0, for a number of ticks.
    Space(u32),
    /// The tone of a 1, for a number of ticks.
    Mark(u32),
    /// Bytes, each with one start bit, 8 data bits and 2 stop bits at 600 baud, which is how the PC-8001 records them.
    Data(Vec<u8>),
}

/// An error in a T88 image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum T88Error {
    /// The image does not begin with the header of the format.
    Header,
    /// A tag goes past the end of the image, or is shorter than its type requires.
    Truncated,
    /// The data is recorded in a way that the PC-8001 cannot read: only 600 baud, 8 bits without parity are supported.
    Unsupported,
}

impl fmt::Display for T88Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            T88Error::Header => "it is not a T88 image",
            T88Error::Truncated => "it is incomplete",
            T88Error::Unsupported => {
                "its data is not recorded at 600 baud with 8 bits and no parity"
            }
        })
    }
}

impl std::error::Error for T88Error {}

mod t88 {
    pub const HEADER: &[u8] = b"PC-8801 Tape Image(T88)\0";
    pub const END: u16 = 0x0000;
    pub const VERSION: u16 = 0x0001;
    pub const BLANK: u16 = 0x0100;
    pub const DATA: u16 = 0x0101;
    pub const SPACE: u16 = 0x0102;
    pub const MARK: u16 = 0x0103;
    /// The type of data at 600 baud, with 8 bits, no parity and 2 stop bits.
    pub const DATA_TYPE: u16 = 0x00CC;
    /// The bits of the data type that matter: the rate, the length of the bytes and the parity.
    pub const DATA_TYPE_MASK: u16 = 0x011C;
    pub const MAX_BYTES: usize = 32768;
}

impl Tape {
    /// The number of units of time of the signal in a second, which is the frequency of the CPU clock of the PC-8001.
    /// The signal of its cassette interface only changes every 832 units, or a multiple of that.
    pub const RATE: u32 = 3_993_600;

    /// The duration of a tick of the T88 format, which is half a period of 2400 Hz.
    const TICK: u32 = Self::RATE / 4800;
    /// The number of ticks in a bit at 600 baud, and in a byte with its start bit and 2 stop bits.
    const BIT_TICKS: usize = 8;
    const BYTE_TICKS: usize = 11 * Self::BIT_TICKS;

    /// Returns a tape whose signal is alternately low and high for the given durations, starting with low, in units
    /// of [`Tape::RATE`].
    pub fn from_intervals(intervals: Vec<u32>) -> Self {
        Self { intervals }
    }

    /// Returns the durations for which the signal is alternately low and high, starting with low.
    pub fn intervals(&self) -> &[u32] {
        &self.intervals
    }

    /// Returns the duration of the tape in units of [`Tape::RATE`].
    pub fn duration(&self) -> u64 {
        self.intervals.iter().map(|interval| u64::from(*interval)).sum()
    }

    /// Returns the bytes recorded on the tape, without the tones and silences in between. This is what CMT images
    /// are made of.
    pub fn bytes(&self) -> Vec<u8> {
        let data = self.areas().into_iter().filter_map(|area| match area {
            Area::Data(bytes) => Some(bytes),
            _ => None,
        });
        data.flatten().collect()
    }

    /// Reads a T88 image.
    pub fn from_t88(image: &[u8]) -> Result<Self, T88Error> {
        let mut rest = image.strip_prefix(t88::HEADER).ok_or(T88Error::Header)?;
        let mut areas = vec![];
        // The time that the areas read so far take up, in ticks.
        let mut time = 0;

        loop {
            let (id, data) = take_tag(&mut rest)?;
            let field = |index: usize, size: usize| {
                data.get(index..index + size).ok_or(T88Error::Truncated)
            };
            let u32_at =
                |index| field(index, 4).map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()));
            let u16_at =
                |index| field(index, 2).map(|bytes| u16::from_le_bytes(bytes.try_into().unwrap()));

            let area = match id {
                t88::END => break,
                t88::BLANK => Area::Blank(u32_at(4)?),
                t88::SPACE => Area::Space(u32_at(4)?),
                t88::MARK => Area::Mark(u32_at(4)?),
                t88::DATA => {
                    if u16_at(10)? & t88::DATA_TYPE_MASK != t88::DATA_TYPE & t88::DATA_TYPE_MASK {
                        return Err(T88Error::Unsupported);
                    }
                    Area::Data(field(12, u16_at(8)?.into())?.to_vec())
                }
                // Other tags are to be skipped, as the format may be extended.
                _ => continue,
            };

            // Areas give the time at which they start. Nothing is recorded in between.
            let start = u32_at(0)?;
            if start > time {
                areas.push(Area::Blank(start - time));
            }
            time = start.max(time) + area.ticks();
            areas.push(area);
        }

        Ok(Self::from_areas(&areas))
    }

    /// Writes the tape as a T88 image.
    pub fn to_t88(&self) -> Vec<u8> {
        let mut image = t88::HEADER.to_vec();
        let mut tag = |id: u16, data: &[u8]| {
            image.extend(id.to_le_bytes());
            image.extend((data.len() as u16).to_le_bytes());
            image.extend(data);
        };
        tag(t88::VERSION, &0x0100u16.to_le_bytes());

        let mut time = 0u32;
        for area in self.areas() {
            let ticks = area.ticks();
            let times = [time.to_le_bytes(), ticks.to_le_bytes()].concat();
            match area {
                Area::Blank(_) => tag(t88::BLANK, &times),
                Area::Space(_) => tag(t88::SPACE, &times),
                Area::Mark(_) => tag(t88::MARK, &times),
                Area::Data(bytes) => {
                    let mut start = time;
                    for bytes in bytes.chunks(t88::MAX_BYTES) {
                        let ticks = (bytes.len() * Self::BYTE_TICKS) as u32;
                        let header = [
                            &start.to_le_bytes()[..],
                            &ticks.to_le_bytes(),
                            &(bytes.len() as u16).to_le_bytes(),
                            &t88::DATA_TYPE.to_le_bytes(),
                        ];
                        tag(t88::DATA, &[&header.concat(), bytes].concat());
                        start += ticks;
                    }
                }
            }
            time += ticks;
        }
        tag(t88::END, &[]);

        image
    }

    /// Returns a tape on which the given areas are recorded, with the signal that the PC-8001 makes for them.
    ///
    /// The signal changes at the beginning of every even tick, counted from the start of the tape, which makes a tone
    /// of 1200 Hz for a 0. For a 1, it also goes high at the beginning of every odd tick, which makes 2400 Hz. Both
    /// tones follow the same clock, so one takes over from the other without a shorter or longer interval in between.
    fn from_areas(areas: &[Area]) -> Self {
        // What each tick carries: a mark, a space, or nothing.
        let mut ticks: Vec<Option<bool>> = vec![];
        for area in areas {
            match area {
                Area::Blank(length) => ticks.extend(std::iter::repeat_n(None, *length as usize)),
                Area::Space(length) => {
                    ticks.extend(std::iter::repeat_n(Some(false), *length as usize))
                }
                Area::Mark(length) => {
                    ticks.extend(std::iter::repeat_n(Some(true), *length as usize))
                }
                Area::Data(bytes) => {
                    for byte in bytes {
                        // The start bit, the data bits from the lowest one, and 2 stop bits.
                        let frame = u16::from(*byte) << 1 | 0b11 << 9;
                        let bits = (0..11).map(|bit| frame >> bit & 1 != 0);
                        ticks.extend(bits.flat_map(|bit| [Some(bit); Self::BIT_TICKS]));
                    }
                }
            }
        }

        let mut intervals = vec![0];
        let mut level = false;
        for (index, tick) in ticks.iter().enumerate() {
            let next_level = match tick {
                // Without a tone, the signal stays where it is.
                None => level,
                // The clock of 2400 Hz rises on even ticks, where the signal changes.
                Some(_) if index % 2 == 0 => !level,
                // It falls on odd ticks, where a 1 forces the signal to be high.
                Some(is_mark) => level || *is_mark,
            };
            if next_level != level {
                level = next_level;
                intervals.push(0);
            }
            *intervals.last_mut().unwrap() += Self::TICK;
        }

        Self { intervals }
    }

    /// Splits the signal into areas, which are runs of bytes, of either tone, and of silence.
    ///
    /// The signal is read like the PC-8001 does: an interval of less than 1.5 ticks between two changes is a 1, and a
    /// longer one is a 0, as long as it does not exceed 3 ticks.
    fn areas(&self) -> Vec<Area> {
        // What each tick carries, as in `from_areas`.
        let mut ticks: Vec<Option<bool>> = vec![];
        for interval in &self.intervals {
            let length = ((interval + Self::TICK / 2) / Self::TICK) as usize;
            let tick = match length {
                0 | 1 => Some(true),
                2 => Some(false),
                _ => None,
            };
            ticks.extend(std::iter::repeat_n(tick, length));
        }

        let mut areas = vec![];
        let mut position = 0;
        while position < ticks.len() {
            let tick = ticks[position];
            // A byte begins with a start bit after a 1, and ends with stop bits.
            let is_start = tick == Some(false) && position > 0 && ticks[position - 1] == Some(true);
            let byte = is_start.then(|| Self::byte_at(&ticks[position..])).flatten();
            if let Some(byte) = byte {
                match areas.last_mut() {
                    Some(Area::Data(bytes)) => bytes.push(byte),
                    _ => areas.push(Area::Data(vec![byte])),
                }
                position += Self::BYTE_TICKS;
                continue;
            }

            // Anything else is a tone or silence, which lasts for as long as it does not change.
            let length = ticks[position..].iter().take_while(|other| **other == tick).count();
            areas.push(match tick {
                None => Area::Blank(length as u32),
                Some(false) => Area::Space(length as u32),
                Some(true) => Area::Mark(length as u32),
            });
            position += length;
        }

        areas
    }

    /// Returns the byte that begins with the given ticks, if they make a start bit, 8 data bits and 2 stop bits. Each
    /// bit is read in its middle.
    fn byte_at(ticks: &[Option<bool>]) -> Option<u8> {
        let bit = |index: usize| {
            ticks.get(index * Self::BIT_TICKS + Self::BIT_TICKS / 2).copied().flatten()
        };
        let is_framed = !bit(0)? && bit(9)? && bit(10)?;
        let byte =
            (0..8).try_fold(0, |byte, index| Some(byte | u8::from(bit(index + 1)?) << index))?;
        is_framed.then_some(byte)
    }
}

/// Reads the tag at the beginning of what is left of a T88 image, and moves past it. Returns its identifier and its
/// data.
fn take_tag<'a>(rest: &mut &'a [u8]) -> Result<(u16, &'a [u8]), T88Error> {
    let header = rest.get(..4).ok_or(T88Error::Truncated)?;
    let id = u16::from_le_bytes([header[0], header[1]]);
    let length = usize::from(u16::from_le_bytes([header[2], header[3]]));
    let data = rest.get(4..4 + length).ok_or(T88Error::Truncated)?;
    *rest = &rest[4 + length..];

    Ok((id, data))
}

impl Area {
    /// Returns the duration of the area in ticks.
    fn ticks(&self) -> u32 {
        match self {
            Area::Blank(ticks) | Area::Space(ticks) | Area::Mark(ticks) => *ticks,
            Area::Data(bytes) => (bytes.len() * Tape::BYTE_TICKS) as u32,
        }
    }
}

/// What a cassette recorder does with its tape.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Stop,
    Play,
    /// Records over the tape from its current position, for as long as it lasts. What comes after on the tape stays.
    Record,
}

/// A cassette recorder, which plays a tape to the cassette interface of a computer, or records its signal on it.
///
/// The tape only moves while the computer lets the motor run, through the remote control plug.
#[derive(Default)]
pub struct Recorder {
    tape: Tape,
    mode: Mode,
    /// The position of the head: the interval of the tape that it is on, and the time since the beginning of it.
    interval: usize,
    time: u32,
    /// While recording, the intervals of the tape that the head has yet to reach, from the farthest one to the next
    /// one, and the level of the next one. The recording replaces them as it goes.
    ahead: Vec<u32>,
    is_ahead_high: bool,
}

impl Recorder {
    /// Returns a recorder with the given tape, at its beginning.
    pub fn new(tape: Tape) -> Self {
        Self { tape, ..Self::default() }
    }

    /// Returns a copy of the tape.
    pub fn tape(&self) -> Tape {
        let mut tape = self.tape.clone();
        Self::join(&mut tape.intervals, &self.ahead, self.is_ahead_high);
        tape
    }

    /// Puts the intervals that a recording has not reached back after those that it has made.
    fn join(intervals: &mut Vec<u32>, ahead: &[u32], is_ahead_high: bool) {
        let Some((next, rest)) = ahead.split_last() else {
            return;
        };
        // Intervals are alternately low and high, so the next one extends the last one if they have the same level.
        let is_last_high = intervals.len() % 2 == 0;
        match intervals.last_mut() {
            Some(last) if is_ahead_high == is_last_high => *last += next,
            _ => intervals.push(*next),
        }
        intervals.extend(rest.iter().rev());
    }

    /// Goes back to the beginning of the tape, and stops.
    pub fn rewind(&mut self) {
        self.set_mode(Mode::Stop);
        self.interval = 0;
        self.time = 0;
    }

    /// Returns what the recorder is doing.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Changes what the recorder is doing.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }

        let intervals = &mut self.tape.intervals;
        if self.mode == Mode::Record {
            Self::join(intervals, &self.ahead, self.is_ahead_high);
            self.ahead.clear();
        }
        if mode == Mode::Record {
            // The signal is recorded from here on, as an interval that starts with the level of the current one. The
            // rest of that one and those that follow are set aside.
            let next = (self.interval + 1).min(intervals.len());
            self.ahead = intervals.split_off(next);
            self.ahead.reverse();
            intervals.resize(self.interval + 1, 0);
            self.ahead.push(intervals[self.interval].saturating_sub(self.time));
            self.is_ahead_high = self.interval % 2 == 1;
            intervals[self.interval] = self.time;
        }
        self.mode = mode;
    }

    /// Lets time pass, in units of [`Tape::RATE`], with the given state of the motor control and of the signal that
    /// the computer sends. Returns the signal that the recorder sends to the computer.
    pub fn advance(&mut self, duration: u32, is_motor_on: bool, input: bool) -> bool {
        if !is_motor_on {
            return false;
        }

        match self.mode {
            Mode::Stop => {}
            Mode::Play => {
                self.time += duration;
                while let Some(interval) = self.tape.intervals.get(self.interval) {
                    if self.time < *interval {
                        break;
                    }
                    self.time -= interval;
                    self.interval += 1;
                }
            }
            Mode::Record => {
                // Intervals are alternately low and high.
                if input != (self.interval % 2 == 1) {
                    self.interval += 1;
                    self.time = 0;
                    self.tape.intervals.push(0);
                }
                self.time += duration;
                self.tape.intervals[self.interval] = self.time;

                // The recording takes the place of what was there for as long as it lasts.
                let mut erased = duration;
                while let Some(next) = self.ahead.last_mut() {
                    if *next > erased {
                        *next -= erased;
                        break;
                    }
                    erased -= *next;
                    self.ahead.pop();
                    self.is_ahead_high = !self.is_ahead_high;
                }
            }
        }

        self.mode == Mode::Play
            && self.interval < self.tape.intervals.len()
            && self.interval % 2 == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn areas() -> Vec<Area> {
        vec![
            Area::Space(400),
            Area::Mark(100),
            Area::Data(b"\xD3\xD3\xD3name\x00\xFF".to_vec()),
            Area::Mark(40),
            Area::Data(vec![0x55, 0xAA]),
            Area::Mark(30),
            Area::Blank(1000),
        ]
    }

    /// The signal only changes after one or two ticks while there is a tone, and bytes take 88 ticks.
    #[test]
    fn signal() {
        let tape = Tape::from_areas(&[Area::Mark(4), Area::Data(vec![0x00]), Area::Mark(4)]);
        let ticks: Vec<_> = tape.intervals().iter().map(|interval| interval / Tape::TICK).collect();
        // The signal rises at once, so the low level that every tape begins with does not last, and the first half
        // period is twice as long, as the signal is already high where a 1 would force it to be. A byte of zeros is
        // then 9 bits of the lower tone, between the higher tone of the marks and of its own stop bits.
        let expected = [vec![0, 2, 1, 1], vec![2; 36], vec![1; 16 + 4]].concat();
        assert_eq!(expected, ticks);
        assert_eq!(u64::from(96 * Tape::TICK), tape.duration());
    }

    /// Asserts that areas are the same, but for the tick where a tone begins or ends. That depends on the level of the
    /// signal at that point, which may only change a tick or two later.
    fn assert_same_areas(expected: &[Area], areas: &[Area]) {
        assert_eq!(expected.len(), areas.len(), "{areas:?}");
        for (expected, area) in expected.iter().zip(areas) {
            match (expected, area) {
                (Area::Data(expected), Area::Data(bytes)) => assert_eq!(expected, bytes),
                _ => {
                    assert_eq!(
                        std::mem::discriminant(expected),
                        std::mem::discriminant(area),
                        "{areas:?}"
                    );
                    assert!(expected.ticks().abs_diff(area.ticks()) <= 2, "{areas:?}");
                }
            }
        }
        let duration = |areas: &[Area]| areas.iter().map(Area::ticks).sum::<u32>();
        assert_eq!(duration(expected), duration(areas));
    }

    /// The areas that make a signal are found again in it.
    #[test]
    fn areas_from_signal() {
        let tape = Tape::from_areas(&areas());
        assert_same_areas(&areas(), &tape.areas());
        assert_eq!(b"\xD3\xD3\xD3name\x00\xFF\x55\xAA".to_vec(), tape.bytes());
    }

    /// A tape that is written to a T88 image and read back has the same areas.
    #[test]
    fn t88() {
        let image = Tape::from_areas(&areas()).to_t88();
        assert_same_areas(&areas(), &Tape::from_t88(&image).unwrap().areas());

        // The example of the specification, but for the rate: "ABCDEF" from the fifth second.
        let example = [
            &t88::HEADER[..],
            &[
                0x01, 0x01, 0x12, 0x00, 0xC0, 0x5D, 0x00, 0x00, 0x10, 0x02, 0x00, 0x00, 0x06, 0x00,
                0xCC, 0x00,
            ],
            b"ABCDEF",
            &[0x00, 0x00, 0x00, 0x00],
        ]
        .concat();
        let expected = [Area::Blank(24000), Area::Data(b"ABCDEF".to_vec())];
        assert_eq!(Ok(Tape::from_areas(&expected)), Tape::from_t88(&example));
    }

    #[test]
    fn t88_errors() {
        assert_eq!(Err(T88Error::Header), Tape::from_t88(b"PC-8801 Tape Image"));
        let image = Tape::from_areas(&areas()).to_t88();
        assert_eq!(Err(T88Error::Truncated), Tape::from_t88(&image[..image.len() - 1]));
        // Data at 1200 baud, which is a rate of the PC-8801.
        let mut image = image;
        let data_type = image.windows(2).position(|bytes| bytes == [0xCC, 0x00]).unwrap();
        image[data_type + 1] = 0x01;
        assert_eq!(Err(T88Error::Unsupported), Tape::from_t88(&image));
    }

    /// A recorder plays back what it has recorded, and only while the motor is on.
    #[test]
    fn recorder() {
        let signal = Tape::from_areas(&areas());
        let levels = |tape: &Tape| -> Vec<bool> {
            let intervals = tape.intervals().iter().enumerate();
            intervals.flat_map(|(index, n)| vec![index % 2 == 1; (n / 16) as usize]).collect()
        };

        let mut recorder = Recorder::default();
        recorder.set_mode(Mode::Record);
        for level in levels(&signal) {
            recorder.advance(16, true, level);
            recorder.advance(16, false, !level);
        }
        assert_eq!(signal, recorder.tape());

        recorder.rewind();
        recorder.set_mode(Mode::Play);
        let played: Vec<_> =
            levels(&signal).iter().map(|_| recorder.advance(16, true, false)).collect();
        // The level of an interval is played from its second step on, as the first one moves the head onto it.
        assert_eq!(levels(&signal)[1..], played[..played.len() - 1]);
    }

    /// A recording replaces what was on the tape for as long as it lasts, and leaves what comes after.
    #[test]
    fn record_over() {
        // Low for 100, high for 100, and so on.
        let mut recorder = Recorder::new(Tape::from_intervals(vec![100; 6]));
        recorder.set_mode(Mode::Play);
        recorder.advance(150, true, false);

        // The recording begins in the middle of a high interval, and ends in the middle of the next high one.
        recorder.set_mode(Mode::Record);
        assert_eq!(vec![100; 6], recorder.tape().intervals());
        recorder.advance(30, true, false);
        recorder.advance(170, true, true);
        assert_eq!(vec![100, 50, 30, 220, 100, 100], recorder.tape().intervals());
        recorder.set_mode(Mode::Stop);
        assert_eq!(vec![100, 50, 30, 220, 100, 100], recorder.tape().intervals());

        // Playing goes on from where the recording ended.
        recorder.set_mode(Mode::Play);
        assert!(recorder.advance(49, true, false));
        assert!(!recorder.advance(1, true, false));

        // A recording that ends where the tape has the same level, which it extends, then one that goes past the end of
        // the tape.
        recorder.rewind();
        recorder.set_mode(Mode::Record);
        recorder.advance(120, true, true);
        assert_eq!(vec![0, 150, 30, 220, 100, 100], recorder.tape().intervals());
        recorder.advance(1000, true, false);
        assert_eq!(vec![0, 120, 1000], recorder.tape().intervals());
    }
}
